//! HTTP API tests against an in-memory index.

use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use rustomatic::index::IndexWriter;
use rustomatic::server::{build_state, router, ServeArgs};
use serde_json::Value;
use tower::ServiceExt;

/// Write a small index to a temp dir and build the app around it.
fn app() -> (axum::Router, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let mut entries: Vec<(&str, i64)> = vec![
        ("silent ", 30),
        ("listen ", 20),
        ("enlist ", 10),
        ("tinsel ", 5),
        ("inlets ", 2),
        ("cat ", 100),
        ("cot ", 50),
        ("cut ", 25),
        ("the cat ", 40),
        ("the ", 500),
        ("hello ", 7),
        ("world ", 7),
    ];
    entries.sort();
    for name in ["wikipedia", "12dicts", "custom"] {
        let mut w = IndexWriter::new(Vec::new());
        for (s, c) in &entries {
            w.next(s.as_bytes(), 0, *c).unwrap();
        }
        std::fs::write(dir.path().join(format!("{}.index", name)), w.finish().unwrap()).unwrap();
    }
    let args = ServeArgs {
        listen: "127.0.0.1:0".parse().unwrap(),
        data_dir: PathBuf::from(dir.path()),
        max_computation: 1_000_000,
        time_limit_secs: 30,
        max_states: 100_000,
        max_search_memory: 64 * 1024 * 1024,
        cache_entries: 4,
        max_cache_memory: 64 * 1024 * 1024,
        concurrency: 2,
        max_page: 1000,
    };
    let state = build_state(args);
    (router(state), dir)
}

async fn get_json(app: &axum::Router, uri: &str) -> (StatusCode, Value) {
    let resp = app.clone().oneshot(Request::get(uri).body(Body::empty()).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let json: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json)
}

async fn post_json(app: &axum::Router, uri: &str, body: Value) -> (StatusCode, Value) {
    let resp = app
        .clone()
        .oneshot(
            Request::post(uri).header("content-type", "application/json").body(Body::from(body.to_string())).unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let json: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json)
}

#[tokio::test]
async fn health_and_dictionaries() {
    let (app, _dir) = app();
    let (status, json) = get_json(&app, "/health").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["status"], "healthy");
    assert_eq!(json["dictionaries"]["wikipedia"], true);
    assert_eq!(json["dictionaries"]["12dicts"], true);
    assert_eq!(json["dictionaries"]["custom"], true);

    let (status, json) = get_json(&app, "/dictionaries").await;
    assert_eq!(status, StatusCode::OK);
    let dicts = json["dictionaries"].as_array().unwrap();
    assert_eq!(dicts.len(), 3);
    let wiki = dicts.iter().find(|d| d["id"] == "wikipedia").unwrap();
    assert_eq!(wiki["default"], false);
    assert_eq!(wiki["available"], true);
    assert_eq!(wiki["name"], "Wikipedia");
    assert_eq!(wiki["scale_mapping"]["thresholds"].as_array().unwrap().len(), 10);
    let custom = dicts.iter().find(|d| d["id"] == "custom").unwrap();
    assert_eq!(custom["default"], false);
    assert!(custom["scale_mapping"]["thresholds"].is_array());

    // The dictionary advertised as the default is the one that's used.
    let default: Vec<&Value> = dicts.iter().filter(|d| d["default"] == true).map(|d| &d["id"]).collect();
    assert_eq!(default, ["12dicts"]);
    let (_, json) = get_json(&app, "/search?q=cat").await;
    assert_eq!(json["dictionary"], "12dicts");
    let (_, json) =
        post_json(&app, "/mcp", serde_json::json!({"jsonrpc": "2.0", "method": "tools/list", "id": 1})).await;
    assert_eq!(json["result"]["tools"][0]["inputSchema"]["properties"]["dictionary"]["default"], "12dicts");
}

#[tokio::test]
async fn search_returns_ranked_results() {
    let (app, _dir) = app();
    let (status, json) = get_json(&app, "/search?q=c_t&dictionary=wikipedia").await;
    assert_eq!(status, StatusCode::OK, "{}", json);
    assert_eq!(json["query"], "c_t");
    assert_eq!(json["dictionary"], "wikipedia");
    assert_eq!(json["computation_limit_reached"], false);
    assert!(json["error"].is_null());
    let results = json["results"].as_array().unwrap();
    let texts: Vec<&str> = results.iter().map(|r| r["text"].as_str().unwrap()).collect();
    assert_eq!(texts, vec!["cat", "cot", "cut"]);
    assert_eq!(results[0]["score"], 100.0);
    assert_eq!(results[0]["rank"], 0);
    assert_eq!(results[2]["rank"], 2);
    assert_eq!(json["total_results"], 3);
    assert_eq!(json["timing"]["cached"], false);
    assert!(json["timing"]["steps"].as_u64().unwrap() > 0);
    assert!(json["timing"]["request_ms"].as_f64().unwrap() >= 0.0);
    // Second identical request is served from the cached session.
    let (_, again) = get_json(&app, "/search?q=c_t&dictionary=wikipedia").await;
    assert_eq!(again["timing"]["cached"], true);
    assert_eq!(again["timing"]["request_ms"], 0.0);
}

#[tokio::test]
async fn search_pagination_resumes_the_same_session() {
    let (app, _dir) = app();
    let (_, page1) = get_json(&app, "/search?q=%3Clisten%3E&limit=2&offset=0").await;
    let t1: Vec<&str> = page1["results"].as_array().unwrap().iter().map(|r| r["text"].as_str().unwrap()).collect();
    assert_eq!(t1, vec!["silent", "listen"]);
    let (_, page2) = get_json(&app, "/search?q=%3Clisten%3E&limit=2&offset=2").await;
    let t2: Vec<&str> = page2["results"].as_array().unwrap().iter().map(|r| r["text"].as_str().unwrap()).collect();
    assert_eq!(t2, vec!["enlist", "tinsel"]);
    assert_eq!(page2["results"][0]["rank"], 2);
    let (_, page3) = get_json(&app, "/search?q=%3Clisten%3E&limit=2&offset=4").await;
    let t3: Vec<&str> = page3["results"].as_array().unwrap().iter().map(|r| r["text"].as_str().unwrap()).collect();
    assert_eq!(t3, vec!["inlets"]);
    assert_eq!(page3["total_results"], 5);
    // Beyond the end: empty page, not an error.
    let (status, page4) = get_json(&app, "/search?q=%3Clisten%3E&limit=2&offset=10").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page4["results"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn search_validation_errors() {
    let (app, _dir) = app();
    let (status, json) = get_json(&app, "/search?q=%20%20").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(json["detail"], "Query cannot be empty");
    let (status, json) = get_json(&app, "/search?q=cat&dictionary=nope").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(json["detail"].as_str().unwrap().contains("Unknown dictionary"));
    let (status, _) = get_json(&app, "/search?q=cat&limit=0").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = get_json(&app, "/search?q=cat&limit=5000").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn bad_expression_is_reported_in_body() {
    let (app, _dir) = app();
    let (status, json) = get_json(&app, "/search?q=cat)").await;
    assert_eq!(status, StatusCode::OK);
    assert!(json["error"].as_str().unwrap().contains("can't parse"), "{}", json);
    assert_eq!(json["results"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn computation_limit_is_honoured() {
    let (app, _dir) = app();
    // A tiny budget cannot even reach the first result.
    let (status, json) = get_json(&app, "/search?q=c_t&max_computation=1").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["computation_limit_reached"], true);
    assert!(json["limit_reason"].as_str().unwrap().contains("step"), "{}", json);
    assert_eq!(json["results"].as_array().unwrap().len(), 0);
}

#[test]
fn memory_cap_stops_the_search_but_keeps_results() {
    use rustomatic::expr::Limits;
    use rustomatic::index::Index;
    use rustomatic::server::{Session, Stop};
    use std::time::Duration;
    // An index large enough that a search runs past the first 20k-step
    // chunk boundary, where the soft limits are checked.
    let mut w = IndexWriter::new(Vec::new());
    for i in 0..40_000 {
        w.next(format!("w{:05} ", i).as_bytes(), 0, 1).unwrap();
    }
    let index = Index::from_bytes(w.finish().unwrap()).unwrap();
    let mut s = Session::new(index, "w#####", &Limits::default());
    s.advance(1_000_000, 1_000_000, Duration::from_secs(30), 1);
    assert!(matches!(s.stop, Some(Stop::ResourceLimit(_))), "{:?}", s.stop);
    assert!(!s.results.is_empty());
    assert!(s.results.len() < 40_000);
}

#[tokio::test]
async fn tea_syntax_is_opt_in() {
    let (app, _dir) = app();
    let texts = |json: &Value| -> Vec<String> {
        json["results"].as_array().unwrap().iter().map(|r| r["text"].as_str().unwrap().to_string()).collect()
    };

    // `;listen` is only an anagram in TEA syntax.
    let (status, json) = get_json(&app, "/search?q=%3Blisten&syntax=tea").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["syntax"], "tea");
    assert_eq!(texts(&json), ["silent", "listen", "enlist", "tinsel", "inlets"]);
    assert!(json.get("notes").is_none() && json["results"][0].get("balance").is_none());
    let (_, json) = get_json(&app, "/search?q=%3Blisten").await;
    assert_eq!(json["syntax"], "nutrimatic");
    assert!(json["error"].as_str().unwrap().contains("can't parse"));

    // The same text in the two languages must not share a cached session.
    let (_, json) = get_json(&app, "/search?q=c*t").await;
    assert_eq!(texts(&json), Vec::<String>::new());
    let (_, json) = get_json(&app, "/search?q=c*t&syntax=tea").await;
    assert_eq!(texts(&json), ["cat", "cot", "cut"]);
    let (_, json) = get_json(&app, "/search?q=c*t&syntax=tea&min_length=4").await;
    assert_eq!(texts(&json), Vec::<String>::new());

    // Entries are looked up, not combined into new phrases.
    let (_, json) = get_json(&app, "/search?q=helloworld&syntax=tea").await;
    assert_eq!(texts(&json), Vec::<String>::new());

    let (_, json) = get_json(&app, "/search?q=*%3Bcatz&syntax=tea").await;
    assert_eq!(json["results"][0]["balance"], "-Z");
    let (_, json) = get_json(&app, "/search?q=...-...&syntax=tea").await;
    assert_eq!(texts(&json), ["the cat"]);
    assert!(json["notes"][0].as_str().unwrap().contains("'-'"));
    let (_, json) = get_json(&app, "/search?q=.1.2.1&syntax=tea&exclusive=false").await;
    assert_eq!(texts(&json), Vec::<String>::new());

    let (_, json) = get_json(&app, "/search?q=%23@t&syntax=tea&macro_at=o&phrases=false").await;
    assert_eq!(texts(&json), ["cot"]);
    let (_, json) = get_json(&app, "/search?q=%28cat&syntax=tea").await;
    assert!(json["error"].as_str().unwrap().contains("as a TEA pattern: this '(' is never closed"));
    let (status, _) = get_json(&app, "/search?q=cat&syntax=qat").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn tea_syntax_works_when_streaming() {
    let (app, _dir) = app();
    let uri = "/search/stream?q=1.1%20%7C%20h1221o%20%7C%20t*&syntax=tea&max_length=3";
    let resp = app.clone().oneshot(Request::get(uri).body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    assert!(text.contains(r#""text":"the""#) && !text.contains("the cat"), "{}", text);
}

#[tokio::test]
async fn phrases_across_restarts_are_found() {
    let (app, _dir) = app();
    let (_, json) = get_json(&app, "/search?q=hello%20world").await;
    let results = json["results"].as_array().unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0]["text"], "hello world");
    assert!(results[0]["score"].as_f64().unwrap() < 1.0);
}

#[tokio::test]
async fn missing_dictionary_file_is_reported() {
    let (app, dir) = app();
    // Remove a file after the fact: the dictionary was loaded already, so it
    // still works (the mapping is held open). Test the unavailable path via
    // a state built without the file instead.
    std::fs::remove_file(dir.path().join("12dicts.index")).unwrap();
    let args = ServeArgs {
        listen: "127.0.0.1:0".parse().unwrap(),
        data_dir: PathBuf::from(dir.path()),
        max_computation: 1000,
        time_limit_secs: 5,
        max_states: 1000,
        max_search_memory: 1 << 20,
        cache_entries: 2,
        max_cache_memory: 1 << 20,
        concurrency: 1,
        max_page: 100,
    };
    let app2 = router(build_state(args));
    let (status, json) = get_json(&app2, "/search?q=cat&dictionary=12dicts").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(json["detail"].as_str().unwrap().contains("not found"));
    let (_, dicts) = get_json(&app2, "/dictionaries").await;
    let d = dicts["dictionaries"].as_array().unwrap().iter().find(|d| d["id"] == "12dicts").unwrap();
    assert_eq!(d["available"], false);
    drop(app);
}

#[tokio::test]
async fn stream_emits_results_then_done() {
    let (app, _dir) = app();
    let resp = app.clone().oneshot(Request::get("/search/stream?q=c_t").body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(resp.headers()["content-type"].to_str().unwrap().starts_with("text/event-stream"));
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let events: Vec<Value> =
        text.lines().filter_map(|l| l.strip_prefix("data: ")).map(|d| serde_json::from_str(d).unwrap()).collect();
    assert_eq!(events.len(), 4, "{}", text);
    assert_eq!(events[0]["type"], "result");
    assert_eq!(events[0]["data"]["text"], "cat");
    assert_eq!(events[2]["data"]["rank"], 2);
    assert_eq!(events[3]["type"], "done");
}

#[tokio::test]
async fn mcp_manifest_and_rpc() {
    let (app, _dir) = app();
    let (status, json) = get_json(&app, "/mcp").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["tools"][0]["name"], "nutrimatic_search");
    assert!(json["description"].as_str().unwrap().contains("Anagram"));

    let (status, json) =
        post_json(&app, "/mcp", serde_json::json!({"jsonrpc": "2.0", "method": "initialize", "id": 1})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["id"], 1);
    assert_eq!(json["result"]["protocolVersion"], "2024-11-05");

    let (_, json) =
        post_json(&app, "/mcp", serde_json::json!({"jsonrpc": "2.0", "method": "tools/list", "id": "a"})).await;
    assert_eq!(json["result"]["tools"][0]["name"], "nutrimatic_search");

    let (_, json) = post_json(
        &app,
        "/mcp",
        serde_json::json!({"jsonrpc": "2.0", "method": "tools/call", "id": 2,
            "params": {"name": "nutrimatic_search", "arguments": {"pattern": "<listen>", "max_results": 2}}}),
    )
    .await;
    let text = json["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.starts_with("Found 2 results:"), "{}", text);
    assert!(text.contains("- silent (score: 30.00)"), "{}", text);

    // Direct method form, and score filtering (< 1.0 results are dropped).
    let (_, json) = post_json(
        &app,
        "/mcp",
        serde_json::json!({"jsonrpc": "2.0", "method": "nutrimatic_search", "id": 3, "params": {"pattern": "hello world"}}),
    )
    .await;
    let text = json["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.starts_with("No results found"), "{}", text);

    let (_, json) = post_json(&app, "/mcp", serde_json::json!({"jsonrpc": "2.0", "method": "bogus", "id": 4})).await;
    assert_eq!(json["error"]["code"], -32601);

    let (status, _) =
        post_json(&app, "/mcp", serde_json::json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).await;
    assert_eq!(status, StatusCode::ACCEPTED);
}

/// Compiling a big anagram takes a while (here, a few hundred milliseconds in
/// a release build). Nothing else may have to wait for it. The test runtime
/// has a single thread, so any compiling done outside the blocking pool, and
/// any lock held meanwhile, shows up as the other requests finishing last.
#[tokio::test]
async fn slow_compiles_do_not_hold_up_other_requests() {
    let (app, _dir) = app();
    let slow = |uri: &'static str| {
        let app = app.clone();
        tokio::spawn(async move { get_json(&app, uri).await })
    };
    // Two of the same, which is as many searches as may run at once: the
    // second has to wait for the first without using up the other slot.
    let first = slow("/search?q=%3Cabcdefghijklmnop%3E");
    let second = slow("/search?q=%3Cabcdefghijklmnop%3E&limit=10");
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;

    let (_, json) = get_json(&app, "/search?q=%3Clisten%3E").await;
    assert_eq!(json["results"].as_array().unwrap().len(), 5);
    let (_, json) = post_json(
        &app,
        "/mcp",
        serde_json::json!({"jsonrpc": "2.0", "method": "nutrimatic_search", "id": 1, "params": {"pattern": "c_t"}}),
    )
    .await;
    assert!(json["result"]["content"][0]["text"].as_str().unwrap().starts_with("Found 3"));
    // This is also what Kubernetes checks to see whether we are alive.
    let (status, _) = get_json(&app, "/health").await;
    assert_eq!(status, StatusCode::OK);
    assert!(!first.is_finished() && !second.is_finished(), "the quick requests had to wait for the slow ones");

    for response in [first.await.unwrap(), second.await.unwrap()] {
        assert_eq!(response.0, StatusCode::OK);
        assert_eq!(response.1["error"], Value::Null);
    }
    // They shared one session, so it was only compiled once.
    let (_, json) = get_json(&app, "/health").await;
    assert_eq!(json["sessions_cached"], 3);
}

#[tokio::test]
async fn session_cache_evicts_oldest() {
    let (app, _dir) = app();
    for q in ["cat", "cot", "cut", "the", "hello", "world"] {
        let (status, _) = get_json(&app, &format!("/search?q={}", q)).await;
        assert_eq!(status, StatusCode::OK);
    }
    let (_, json) = get_json(&app, "/health").await;
    assert!(json["sessions_cached"].as_u64().unwrap() <= 4);
}

#[allow(dead_code)]
fn _state_is_send(_: Arc<rustomatic::server::AppState>) {}
