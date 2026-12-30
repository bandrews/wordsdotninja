//! Model Context Protocol endpoint (`GET /mcp` manifest, `POST /mcp`
//! JSON-RPC), compatible with the previous Python implementation.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Json, Response};
use axum::routing::get;
use axum::Router;
use serde::Deserialize;
use serde_json::{json, Value};

use super::session::{Session, SessionKey, Stop, Syntax};
use super::{AppState, DEFAULT_DICTIONARY};

pub fn router() -> Router<Arc<AppState>> {
    Router::new().route("/mcp", get(manifest).post(rpc))
}

pub const PROTOCOL_VERSION: &str = "2024-11-05";

pub const PATTERN_SYNTAX_DOCS: &str = r#"
Nutrimatic Pattern Syntax Quick Reference:

QUERY TYPES:
- <abc>: Anagram (e.g., <cat> → act, tac)
- "text": Exact phrase (e.g., "the cat")
- A & B: Both patterns must match (e.g., C*t & *a*)
- A | B: Either pattern matches (e.g., cat|dog)
- (): Group patterns (e.g., (cat|dog)s)

CHARACTER CLASSES:
- .: Any character (e.g., c.t → cat, cut, cot)
- _: Letter or number (e.g., c_t → cat, c3t)
- #: Any digit (e.g., room #)
- A: Any letter (e.g., cAt → cat, cbt)
- C: Consonant including y (e.g., CaC → cat, bay)
- V: Vowel a,e,i,o,u only (e.g., cVt → cat, cut)
- [abc]: Any of these characters (e.g., [aeiou])
- [^abc]: None of these characters (e.g., [^aeiou])
- [a-z]: Character range (e.g., [a-m])
- -: Optional space (e.g., cat-dog)

REPETITION:
- *: Zero or more (e.g., cat.* → cat, cats, caterpillar)
- +: One or more (e.g., cat.+ → cats, caterpillar)
- ?: Optional (e.g., cats? → cat, cats)
- {3}: Exactly 3 times (e.g., A{3} → cat, dog)
- {2,5}: 2 to 5 times (e.g., C{2,5} → cc,ddd,fffff)
- {3,}: 3 or more times (e.g., V{3,} → ooo, aaa)

TIPS:
- Start patterns are faster: "the.*" vs ".*ing"
- Use quotes for exact phrases: "the cat"
- Y is treated as a consonant, not vowel
- Combine with &: "C*t & *a*"
- Scores indicate frequency/commonality in the corpus
"#;

fn tool_definition(state: &AppState) -> Value {
    let ids: Vec<&str> = state.dictionaries.iter().map(|d| d.info.id.as_str()).collect();
    json!({
        "name": "nutrimatic_search",
        "description": "Search Nutrimatic word databases. Supports anagrams, wildcards, boolean logic, etc. See main manifest description for full syntax.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "pattern": {"type": "string", "description": "The search pattern (e.g., '<listen>', 'c*t')."},
                "dictionary": {"type": "string", "enum": ids, "default": DEFAULT_DICTIONARY, "description": "Dictionary to search."},
                "max_results": {"type": "integer", "default": 10, "minimum": 1, "maximum": 100, "description": "Max results (1-100)."}
            },
            "required": ["pattern"]
        },
        "outputSchema": {
            "type": "object",
            "properties": {
                "content": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {"type": {"type": "string", "enum": ["text"]}, "text": {"type": "string"}},
                        "required": ["type", "text"]
                    }
                }
            },
            "required": ["content"]
        }
    })
}

async fn manifest(State(state): State<Arc<AppState>>) -> Json<Value> {
    Json(json!({
        "schemaVersion": PROTOCOL_VERSION,
        "vendor": "Nutrimatic",
        "name": "nutrimatic-search",
        "version": env!("CARGO_PKG_VERSION"),
        "description": PATTERN_SYNTAX_DOCS,
        "tools": [tool_definition(&state)],
    }))
}

#[derive(Deserialize)]
pub struct RpcRequest {
    #[serde(default)]
    #[allow(dead_code)]
    jsonrpc: Option<String>,
    method: String,
    #[serde(default)]
    params: Option<Value>,
    #[serde(default)]
    id: Option<Value>,
}

fn ok(id: Option<Value>, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "result": result, "id": id})
}

fn err(id: Option<Value>, code: i64, message: &str, data: Option<Value>) -> Value {
    let mut e = json!({"code": code, "message": message});
    if let Some(d) = data {
        e["data"] = d;
    }
    json!({"jsonrpc": "2.0", "error": e, "id": id})
}

#[derive(Deserialize)]
struct SearchArgs {
    pattern: String,
    #[serde(default = "default_dictionary")]
    dictionary: String,
    #[serde(default = "default_max_results")]
    max_results: usize,
}

fn default_dictionary() -> String {
    DEFAULT_DICTIONARY.into()
}

fn default_max_results() -> usize {
    10
}

async fn run_search(state: &Arc<AppState>, args: &SearchArgs) -> Result<Value, (i64, String)> {
    if args.max_results < 1 || args.max_results > 100 {
        return Err((-32602, "max_results must be between 1 and 100".into()));
    }
    let query = args.pattern.trim();
    if query.is_empty() {
        return Err((-32602, "Pattern cannot be empty".into()));
    }
    let dict =
        state.dictionary(&args.dictionary).ok_or((-32602, format!("Unknown dictionary: {}", args.dictionary)))?;
    let index = dict.index.clone().ok_or((-32000, format!("Dictionary file not found: {}", dict.info.name)))?;
    let key = SessionKey { dictionary: args.dictionary.clone(), query: query.to_string(), syntax: Syntax::Nutrimatic };
    let session = state.sessions.get_or_create(key.clone(), || {
        Session::for_key(index, key.clone(), &state.limits, state.config.max_search_memory)
    });

    // As in the search route: wait for the session before taking a permit.
    let mut s = session.lock_owned().await;
    let permit =
        state.semaphore.clone().acquire_owned().await.map_err(|_| (-32000, "server shutting down".to_string()))?;
    let max_steps = state.config.max_computation;
    let time_limit: Duration = state.time_limit();
    let max_memory = state.config.max_search_memory;
    let max_results = args.max_results;
    let hits = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        // Only results with score >= 1.0 count; fetch pages until enough.
        let mut wanted = max_results;
        loop {
            s.advance(wanted, max_steps, time_limit, max_memory);
            let good = s.results.iter().filter(|h| h.score >= 1.0).count();
            let below = s.results.iter().any(|h| h.score < 1.0);
            if good >= max_results || s.stop.is_some() || below {
                break;
            }
            wanted = s.results.len() + max_results;
        }
        if let Some(Stop::Error(msg)) = &s.stop {
            return Err((-32000, format!("Search backend error: {}", msg)));
        }
        Ok(s.results.iter().filter(|h| h.score >= 1.0).take(max_results).cloned().collect::<Vec<_>>())
    })
    .await
    .map_err(|e| (-32000, format!("search task failed: {}", e)))??;
    state.sessions.enforce_memory(&key);

    let mut markdown = if hits.is_empty() {
        "No results found matching the criteria (score >= 1.0).".to_string()
    } else {
        format!("Found {} results:\n", hits.len())
    };
    for h in &hits {
        markdown.push_str(&format!("- {} (score: {:.2})\n", h.text, h.score));
    }
    Ok(json!({"content": [{"type": "text", "text": markdown}]}))
}

async fn rpc(State(state): State<Arc<AppState>>, Json(req): Json<RpcRequest>) -> Response {
    tracing::info!("MCP RPC call: method={} id={:?}", req.method, req.id);
    let id = req.id.clone();
    // Notifications carry no id and expect no response body.
    if id.is_none() && req.method.starts_with("notifications/") {
        return StatusCode::ACCEPTED.into_response();
    }
    let response = match req.method.as_str() {
        "initialize" => ok(
            id,
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "serverInfo": {"name": "Nutrimatic MCP Server", "version": env!("CARGO_PKG_VERSION")},
                "capabilities": {"tools": {}},
            }),
        ),
        "tools/list" => ok(id, json!({"tools": [tool_definition(&state)]})),
        "nutrimatic_search" => match req.params.and_then(|p| serde_json::from_value::<SearchArgs>(p).ok()) {
            None => err(id, -32602, "Invalid parameters for nutrimatic_search.", None),
            Some(args) => match run_search(&state, &args).await {
                Ok(result) => ok(id, result),
                Err((code, msg)) => err(id, code, "Tool execution failed.", Some(Value::String(msg))),
            },
        },
        "tools/call" => {
            let params = req.params.unwrap_or(Value::Null);
            let name = params.get("name").and_then(|n| n.as_str()).unwrap_or("");
            let arguments = params.get("arguments").cloned();
            match (name, arguments) {
                ("nutrimatic_search", Some(a)) => match serde_json::from_value::<SearchArgs>(a) {
                    Err(_) => err(id, -32602, "Invalid parameters for nutrimatic_search.", None),
                    Ok(args) => match run_search(&state, &args).await {
                        Ok(result) => ok(id, result),
                        Err((code, msg)) => {
                            err(id, code, "Tool execution failed for nutrimatic_search.", Some(Value::String(msg)))
                        }
                    },
                },
                ("", _) | (_, None) => err(
                    id,
                    -32602,
                    "Invalid params: 'name' and 'arguments' (object) are required for tools/call.",
                    None,
                ),
                (other, _) => err(id, -32601, &format!("Tool '{}' not found within tools/call.", other), None),
            }
        }
        _ => err(id, -32601, "Method not found.", None),
    };
    Json(response).into_response()
}
