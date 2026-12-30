//! HTTP API server for the Words.ninja frontend (and the Discord bot / MCP
//! clients). It replaces the Python FastAPI tier that spawned a `find-expr`
//! process per request.
//!
//! Improvements over the process-per-request design:
//! * indexes are memory-mapped once and shared by every request,
//! * a search is a resumable *session*: paging with `offset` continues the
//!   same search instead of recomputing from scratch,
//! * compiled expressions are bounded in size, and searches are bounded in
//!   steps, wall-clock time and memory, so a pathological query cannot take
//!   the service down,
//! * concurrency is limited so the machine is not oversubscribed.

mod mcp;
mod routes;
mod session;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use serde::Serialize;
use tokio::sync::Semaphore;
use tower_http::cors::{Any, CorsLayer};

use crate::expr::Limits;
use crate::index::Index;

pub use session::{Hit, SearchOutcome, Session, SessionCache, SessionKey, SharedSession, Stop, Syntax};

/// Default for `--max-states`, chosen to keep compiling an expression to a
/// few seconds and half a gigabyte; the limits on searching don't cover that.
/// Anagrams of plain letters may have four times as many (see `anagram.rs`).
pub const DEFAULT_MAX_STATES: usize = 400_000;

/// Command-line / environment configuration for `rustomatic serve`.
#[derive(clap::Args, Clone, Debug)]
pub struct ServeArgs {
    /// Address to listen on.
    #[arg(long, env = "RUSTOMATIC_LISTEN", default_value = "0.0.0.0:8000")]
    pub listen: SocketAddr,
    /// Directory containing `*.index` files.
    #[arg(long, env = "RUSTOMATIC_DATA_DIR", default_value = "/data")]
    pub data_dir: PathBuf,
    /// Default search-step budget per query (clients may lower it).
    #[arg(long, env = "NUTRIMATIC_MAX_COMPUTATION", default_value_t = 1_000_000)]
    pub max_computation: u64,
    /// Wall-clock limit for a single request's search work, in seconds.
    #[arg(long, env = "NUTRIMATIC_CPU_LIMIT", default_value_t = 30)]
    pub time_limit_secs: u64,
    /// Maximum number of automaton states when compiling an expression.
    #[arg(long, env = "RUSTOMATIC_MAX_STATES", default_value_t = DEFAULT_MAX_STATES)]
    pub max_states: usize,
    /// Approximate memory cap for a single search's working set, in bytes.
    #[arg(long, env = "RUSTOMATIC_MAX_SEARCH_MEMORY", default_value_t = 512 * 1024 * 1024)]
    pub max_search_memory: usize,
    /// Number of recent searches kept resumable for paging.
    #[arg(long, env = "RUSTOMATIC_CACHE_ENTRIES", default_value_t = 32)]
    pub cache_entries: usize,
    /// Approximate total memory the session cache may hold, in bytes.
    #[arg(long, env = "RUSTOMATIC_MAX_CACHE_MEMORY", default_value_t = 1024 * 1024 * 1024)]
    pub max_cache_memory: usize,
    /// Maximum number of searches running at once.
    #[arg(long, env = "RUSTOMATIC_CONCURRENCY", default_value_t = 4)]
    pub concurrency: usize,
    /// Maximum results a single page may request.
    #[arg(long, default_value_t = 1000)]
    pub max_page: usize,
}

/// Static metadata about a dictionary, in the shape the frontend expects.
#[derive(Clone, Debug, Serialize)]
pub struct DictionaryInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub default: bool,
    pub available: bool,
    pub scale_mapping: ScaleMapping,
}

/// How to map raw scores to the frontend's 1-10 frequency dots.
#[derive(Clone, Debug, Serialize)]
pub struct ScaleMapping {
    pub thresholds: Vec<f64>,
    pub max_expected: f64,
}

pub struct Dictionary {
    pub info: DictionaryInfo,
    pub file: PathBuf,
    pub index: Option<Arc<Index>>,
}

pub struct AppState {
    pub dictionaries: Vec<Dictionary>,
    pub config: ServeArgs,
    pub limits: Limits,
    pub sessions: SessionCache,
    pub semaphore: Arc<Semaphore>,
}

impl AppState {
    pub fn dictionary(&self, id: &str) -> Option<&Dictionary> {
        self.dictionaries.iter().find(|d| d.info.id == id)
    }

    pub fn time_limit(&self) -> Duration {
        Duration::from_secs(self.config.time_limit_secs)
    }
}

/// The dictionary searched when a request doesn't name one.
pub const DEFAULT_DICTIONARY: &str = "12dicts";

fn known_dictionaries() -> Vec<(&'static str, &'static str, &'static str, ScaleMapping)> {
    vec![
        (
            "wikipedia",
            "Wikipedia",
            "Large comprehensive dictionary from Wikipedia text",
            ScaleMapping {
                thresholds: vec![1.0, 10.0, 50.0, 100.0, 500.0, 1000.0, 2000.0, 5000.0, 10000.0, 50000.0],
                max_expected: 100000.0,
            },
        ),
        (
            "12dicts",
            "12Dicts",
            "Curated word list with high-quality entries",
            ScaleMapping {
                thresholds: vec![0.1, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 25.0, 35.0, 45.0],
                max_expected: 50.0,
            },
        ),
    ]
}

/// Discover and open the dictionaries in `data_dir`. Known dictionaries keep
/// their curated metadata; any other `*.index` file is added with generic
/// metadata.
pub fn load_dictionaries(data_dir: &Path) -> Vec<Dictionary> {
    let mut out = Vec::new();
    for (id, name, description, scale) in known_dictionaries() {
        let file = data_dir.join(format!("{}.index", id));
        let index = open_or_warn(&file);
        out.push(Dictionary {
            info: DictionaryInfo {
                id: id.to_string(),
                name: name.to_string(),
                description: description.to_string(),
                default: id == DEFAULT_DICTIONARY,
                available: index.is_some(),
                scale_mapping: scale,
            },
            file,
            index,
        });
    }
    if let Ok(entries) = std::fs::read_dir(data_dir) {
        let mut extra: Vec<PathBuf> = entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().map(|x| x == "index").unwrap_or(false))
            .collect();
        extra.sort();
        for file in extra {
            let id = file.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
            if id.is_empty() || out.iter().any(|d| d.info.id == id) {
                continue;
            }
            let index = open_or_warn(&file);
            out.push(Dictionary {
                info: DictionaryInfo {
                    id: id.clone(),
                    name: id.clone(),
                    description: format!("Index file {}", file.display()),
                    default: false,
                    available: index.is_some(),
                    scale_mapping: ScaleMapping {
                        thresholds: vec![1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1000.0],
                        max_expected: 2000.0,
                    },
                },
                file,
                index,
            });
        }
    }
    out
}

fn open_or_warn(file: &Path) -> Option<Arc<Index>> {
    if !file.is_file() {
        tracing::warn!("dictionary file {} not found", file.display());
        return None;
    }
    match Index::open(file) {
        Ok(index) => {
            tracing::info!("loaded {} ({} entries, {} bytes)", file.display(), index.total(), index.len());
            Some(index)
        }
        Err(e) => {
            tracing::error!("failed to open {}: {}", file.display(), e);
            None
        }
    }
}

/// Build the application state from configuration.
pub fn build_state(config: ServeArgs) -> Arc<AppState> {
    let dictionaries = load_dictionaries(&config.data_dir);
    Arc::new(AppState {
        dictionaries,
        limits: Limits { max_states: config.max_states },
        sessions: SessionCache::new(config.cache_entries, config.max_cache_memory),
        semaphore: Arc::new(Semaphore::new(config.concurrency.max(1))),
        config,
    })
}

/// Build the router (used by both `run` and the tests).
pub fn router(state: Arc<AppState>) -> Router {
    let cors = CorsLayer::new().allow_origin(Any).allow_methods(Any).allow_headers(Any);
    routes::router()
        .merge(mcp::router())
        .layer(cors)
        .layer(tower_http::trace::TraceLayer::new_for_http())
        .with_state(state)
}

/// Run the server until interrupted.
pub fn run(args: ServeArgs) -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async {
        let listen = args.listen;
        let state = build_state(args);
        let app = router(state);
        let listener = tokio::net::TcpListener::bind(listen).await?;
        tracing::info!("listening on {}", listen);
        axum::serve(listener, app).with_graceful_shutdown(shutdown_signal()).await?;
        Ok::<(), Box<dyn std::error::Error>>(())
    })
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    tracing::info!("shutting down");
}
