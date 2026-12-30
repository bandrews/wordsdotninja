use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::get;
use axum::Router;
use futures::stream::Stream;
use serde::{Deserialize, Serialize};

use super::session::{Hit, Session, SessionKey, SharedSession, Stop, Syntax};
use super::{AppState, DictionaryInfo, DEFAULT_DICTIONARY};
use crate::tea::TeaOptions;

pub fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/health", get(health))
        .route("/dictionaries", get(dictionaries))
        .route("/search", get(search))
        .route("/search/stream", get(search_stream))
}

/// An error response in FastAPI's `{"detail": "..."}` shape.
pub struct ApiError(pub StatusCode, pub String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({ "detail": self.1 }))).into_response()
    }
}

async fn health(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    let dicts: BTreeMap<&str, bool> =
        state.dictionaries.iter().map(|d| (d.info.id.as_str(), d.index.is_some())).collect();
    Json(serde_json::json!({
        "status": "healthy",
        "engine": "rustomatic",
        "version": env!("CARGO_PKG_VERSION"),
        // Kept for clients that checked the old field names.
        "find_expr_binary": "builtin",
        "binary_exists": true,
        "dictionaries": dicts,
        "sessions_cached": state.sessions.len(),
    }))
}

#[derive(Serialize)]
struct DictionariesResponse {
    dictionaries: Vec<DictionaryInfo>,
}

async fn dictionaries(State(state): State<Arc<AppState>>) -> Json<DictionariesResponse> {
    Json(DictionariesResponse { dictionaries: state.dictionaries.iter().map(|d| d.info.clone()).collect() })
}

#[derive(Deserialize)]
pub struct SearchParams {
    q: String,
    #[serde(default = "default_dictionary")]
    dictionary: String,
    #[serde(default = "default_limit")]
    limit: usize,
    #[serde(default)]
    offset: usize,
    max_computation: Option<u64>,
    /// `nutrimatic` (default) or `tea`. The remaining parameters are TEA's
    /// options and only apply to it; see [`TeaOptions`].
    syntax: Option<String>,
    macro_at: Option<String>,
    macro_hash: Option<String>,
    exclusive: Option<bool>,
    min_length: Option<usize>,
    max_length: Option<usize>,
    phrases: Option<bool>,
}

fn default_dictionary() -> String {
    DEFAULT_DICTIONARY.into()
}

fn default_limit() -> usize {
    100
}

#[derive(Serialize)]
struct SearchResponse {
    query: String,
    dictionary: String,
    /// The language the query was read as.
    syntax: &'static str,
    results: Vec<Hit>,
    total_results: usize,
    /// True when the search stopped because of a budget (steps, time or
    /// memory) rather than because it was exhausted. The results returned
    /// are still valid, just possibly incomplete.
    computation_limit_reached: bool,
    /// Which budget stopped the search, when one did.
    limit_reason: Option<String>,
    /// Set only for real failures (e.g. an unparseable expression).
    error: Option<String>,
    /// Remarks on how the query was interpreted.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    notes: Vec<String>,
    /// Server-side timing, for comparing backends.
    timing: Timing,
}

#[derive(Serialize)]
struct Timing {
    /// Search work done for this request, in milliseconds (0 when the page
    /// was served entirely from the cached session).
    request_ms: f64,
    /// Total search work spent on this query's session so far.
    session_ms: f64,
    /// Search steps performed on the session so far.
    steps: u64,
    /// Whether the session already existed before this request.
    cached: bool,
}

/// Resolve the request's dictionary and query, returning the session.
fn resolve(
    state: &Arc<AppState>,
    q: &str,
    dictionary: &str,
    syntax: Syntax,
) -> Result<(SessionKey, SharedSession), ApiError> {
    let query = q.trim();
    if query.is_empty() {
        return Err(ApiError(StatusCode::BAD_REQUEST, "Query cannot be empty".into()));
    }
    let dict = state
        .dictionary(dictionary)
        .ok_or_else(|| ApiError(StatusCode::BAD_REQUEST, format!("Unknown dictionary: {}", dictionary)))?;
    let index = dict
        .index
        .clone()
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, format!("Dictionary file not found: {}", dict.info.name)))?;
    let key = SessionKey { dictionary: dictionary.to_string(), query: query.to_string(), syntax };
    let session = state.sessions.get_or_create(key.clone(), || {
        Session::for_key(index, key.clone(), &state.limits, state.config.max_search_memory)
    });
    Ok((key, session))
}

/// Advance `session` on the blocking pool (under the concurrency limit).
async fn advance(
    state: &Arc<AppState>,
    key: &SessionKey,
    session: SharedSession,
    wanted: usize,
    max_steps: u64,
    time_limit: Duration,
) -> Result<(), ApiError> {
    // First the session, then the permit: waiting for another request to
    // finish with the same query must not use up a search slot.
    let mut session = session.lock_owned().await;
    let permit = state
        .semaphore
        .clone()
        .acquire_owned()
        .await
        .map_err(|_| ApiError(StatusCode::SERVICE_UNAVAILABLE, "server shutting down".into()))?;
    let max_memory = state.config.max_search_memory;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        session.advance(wanted, max_steps, time_limit, max_memory);
    })
    .await
    .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("search task failed: {}", e)))?;
    state.sessions.enforce_memory(key);
    Ok(())
}

async fn search(
    State(state): State<Arc<AppState>>,
    Query(p): Query<SearchParams>,
) -> Result<Json<SearchResponse>, ApiError> {
    if p.limit < 1 || p.limit > state.config.max_page {
        return Err(ApiError(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("limit must be between 1 and {}", state.config.max_page),
        ));
    }
    let (key, session) = resolve(&state, &p.q, &p.dictionary, syntax_of!(p)?)?;
    let max_steps = p.max_computation.unwrap_or(state.config.max_computation).min(state.config.max_computation);
    let wanted = p.offset.saturating_add(p.limit);
    let (cached, before_ms) = {
        let s = session.lock().await;
        (s.steps > 0 || s.stop.is_some(), s.elapsed.as_secs_f64() * 1000.0)
    };
    advance(&state, &key, session.clone(), wanted, max_steps, state.time_limit()).await?;
    let (outcome, notes, timing) = {
        let s = session.lock().await;
        let session_ms = s.elapsed.as_secs_f64() * 1000.0;
        (
            s.outcome(p.offset, p.limit),
            s.notes.clone(),
            Timing { request_ms: (session_ms - before_ms).max(0.0), session_ms, steps: s.steps, cached },
        )
    };
    let (limit_reached, limit_reason, error) = match outcome.stop {
        Some(Stop::ComputationLimit(n)) => (true, Some(format!("search step budget reached ({} steps)", n)), None),
        // A time or memory cap is a budget too: keep the results found so
        // far rather than turning them into an error.
        Some(Stop::ResourceLimit(msg)) => (true, Some(msg), None),
        Some(Stop::Error(msg)) => (false, None, Some(msg)),
        Some(Stop::Exhausted) | None => (false, None, None),
    };
    Ok(Json(SearchResponse {
        syntax: match key.syntax {
            Syntax::Nutrimatic => "nutrimatic",
            Syntax::Tea(_) => "tea",
        },
        query: key.query,
        dictionary: p.dictionary,
        results: outcome.results,
        total_results: outcome.total_so_far,
        computation_limit_reached: limit_reached,
        limit_reason,
        error,
        notes,
        timing,
    }))
}

#[derive(Deserialize)]
pub struct StreamParams {
    q: String,
    #[serde(default = "default_dictionary")]
    dictionary: String,
    max_computation: Option<u64>,
    /// `nutrimatic` (default) or `tea`. The remaining parameters are TEA's
    /// options and only apply to it; see [`TeaOptions`].
    syntax: Option<String>,
    macro_at: Option<String>,
    macro_hash: Option<String>,
    exclusive: Option<bool>,
    min_length: Option<usize>,
    max_length: Option<usize>,
    phrases: Option<bool>,
}

/// Read the query language from [`SearchParams`] or [`StreamParams`]. (Not a
/// shared, flattened struct: query strings can't deserialize numbers there.)
macro_rules! syntax_of {
    ($p:expr) => {
        match $p.syntax.as_deref() {
            None | Some("nutrimatic") => Ok(Syntax::Nutrimatic),
            Some("tea") => {
                let default = TeaOptions::default();
                Ok(Syntax::Tea(TeaOptions {
                    macro_at: $p.macro_at.clone().unwrap_or(default.macro_at),
                    macro_hash: $p.macro_hash.clone().unwrap_or(default.macro_hash),
                    exclusive: $p.exclusive.unwrap_or(default.exclusive),
                    min_length: $p.min_length,
                    max_length: $p.max_length,
                    phrases: $p.phrases.unwrap_or(default.phrases),
                }))
            }
            Some(other) => Err(ApiError(StatusCode::BAD_REQUEST, format!("Unknown syntax: {}", other))),
        }
    };
}
use syntax_of;

/// Server-sent events: one JSON object per event, `{"type": ...}` with
/// `result`, `limit_reached`, `error` and `done` variants.
async fn search_stream(
    State(state): State<Arc<AppState>>,
    Query(p): Query<StreamParams>,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    let (key, session) = resolve(&state, &p.q, &p.dictionary, syntax_of!(p)?)?;
    let max_steps = p.max_computation.unwrap_or(state.config.max_computation).min(state.config.max_computation);
    let (tx, rx) = tokio::sync::mpsc::channel::<serde_json::Value>(64);
    let state2 = state.clone();
    tokio::spawn(async move {
        let mut sent = 0usize;
        let deadline = tokio::time::Instant::now() + state2.time_limit();
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                let _ = tx
                    .send(serde_json::json!({"type": "error", "message": "Query timed out (too much CPU time)"}))
                    .await;
                break;
            }
            // Fetch results in batches of 50.
            if advance(&state2, &key, session.clone(), sent + 50, max_steps, remaining).await.is_err() {
                let _ = tx.send(serde_json::json!({"type": "error", "message": "search task failed"})).await;
                break;
            }
            let outcome = session.lock().await.outcome(sent, 50);
            for hit in &outcome.results {
                if tx.send(serde_json::json!({"type": "result", "data": hit})).await.is_err() {
                    return;
                }
            }
            sent += outcome.results.len();
            match outcome.stop {
                Some(Stop::ComputationLimit(n)) => {
                    let _ = tx.send(serde_json::json!({"type": "limit_reached", "computation": n})).await;
                    break;
                }
                Some(Stop::ResourceLimit(msg)) => {
                    let _ = tx.send(serde_json::json!({"type": "limit_reached", "reason": msg})).await;
                    break;
                }
                Some(Stop::Error(msg)) => {
                    let _ = tx.send(serde_json::json!({"type": "error", "message": msg})).await;
                    break;
                }
                Some(Stop::Exhausted) => break,
                None => {
                    if outcome.results.is_empty() {
                        // No progress and no stop: should not happen, but
                        // avoid spinning forever.
                        break;
                    }
                }
            }
        }
        let _ = tx.send(serde_json::json!({"type": "done"})).await;
    });
    let stream = futures::stream::unfold(rx, |mut rx| async move {
        let value = rx.recv().await?;
        let event = Event::default().data(value.to_string());
        Some((Ok::<Event, Infallible>(event), rx))
    });
    Ok(Sse::new(stream).keep_alive(KeepAlive::default()))
}
