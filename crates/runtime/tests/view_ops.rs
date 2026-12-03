//! #396: sources, views and the view cache as protocol requests (`shared_views::ops`), through a store and through the session
//! process's line protocol. The answers are those of the store's methods, byte for byte; time comes from the request.
use arqlet_runtime::session_store::SessionStore;
use arqlet_runtime::shared_views::SharedViewStore;
use serde_json::{json, Value};

fn graph() -> Value {
    let nodes: Vec<Value> = (0..12)
        .map(|i| json!({"id": format!("n{i}"), "kind": "file", "label": format!("f{i}")}))
        .collect();
    let edges: Vec<Value> = (0..12)
        .map(|i| json!({"id": format!("e{i}"), "kind": "calls", "source": format!("n{i}"), "target": format!("n{}", (i * 5 + 1) % 12)}))
        .collect();
    json!({"nodes": nodes, "edges": edges})
}

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

#[test]
fn requests_answer_as_the_store_methods_do() {
    let (direct, ops) = (SharedViewStore::default(), SharedViewStore::default());
    let a = direct.open_source(&json!({"graph": graph()}).to_string());
    let b = ops
        .dispatch(&json!({"op": "openSource", "graph": graph()}).to_string())
        .unwrap();
    assert_eq!(a, b);
    let r = json!({"limit": 8});
    assert_eq!(
        direct.open_view(1, &r.to_string()),
        ops.dispatch(&json!({"op": "openView", "source": 1, "request": r}).to_string())
            .unwrap()
    );
    let scene = json!({"op": "scene"});
    assert_eq!(
        direct.view_run(1, &scene.to_string()),
        ops.dispatch(&json!({"op": "viewRun", "view": 1, "request": scene}).to_string())
            .unwrap()
    );
    let cache = json!({"limit": 8, "now": 10, "lease": {"ttlMs": 100}, "request": scene});
    assert_eq!(
        direct.cache_request_text(1, &cache.to_string()),
        ops.dispatch(&json!({"op": "viewCache", "source": 1, "cache": cache}).to_string())
            .unwrap()
    );
    assert_eq!(
        direct.cache_stats(),
        ops.dispatch(r#"{"op":"cacheStats"}"#).unwrap()
    );
    assert_eq!(direct.list(), ops.dispatch(r#"{"op":"views"}"#).unwrap());
    // The lease ends by the time the host passes.
    let swept = parse(&ops.dispatch(r#"{"op":"cacheSweep","now":1000}"#).unwrap());
    assert_eq!(swept, json!({"ok": true, "expired": 1}));
    assert!(ops.dispatch(r#"{"op":"layout"}"#).is_none());
}

#[test]
fn a_request_without_what_it_needs_is_refused() {
    let store = SharedViewStore::default();
    for bad in [
        r#"{"op":"openView","request":{}}"#,
        r#"{"op":"viewRun","view":1}"#,
        r#"{"op":"cacheSweep"}"#,
        r#"{"op":"viewCache","source":1,"cache":{"limit":3}}"#,
    ] {
        let answer = parse(&store.dispatch(bad).unwrap());
        assert_eq!(answer["ok"], json!(false), "{bad}");
    }
    let closed = parse(&store.dispatch(r#"{"op":"closeView","view":9}"#).unwrap());
    assert_eq!(closed, json!({"ok": true, "closed": false}));
}

#[test]
fn the_session_process_routes_them_and_keeps_sessions_apart() {
    let mut process = SessionStore::default();
    let direct = SharedViewStore::default();
    let mut ask = |message: Value| process.handle_line(&message.to_string());
    let opened = ask(json!({"request": {"op": "openSource", "graph": graph()}}));
    assert_eq!(parse(&opened)["ok"], json!(true));
    assert_eq!(
        opened,
        direct.open_source(&json!({"graph": graph()}).to_string())
    );
    let cache = json!({"limit": 8, "now": 5, "request": {"op": "scene"}});
    let line = ask(json!({"request": {"op": "viewCache", "source": 1, "cache": cache}}));
    assert_eq!(line, direct.cache_request_text(1, &cache.to_string()));
    // A write publishes revision 2; the view catches up on its next request (the store's stale check, unchanged).
    let patch = json!({"op": "patch", "patch": {"nodes": [{"id": "x", "kind": "file", "label": "x"}], "edges": []}});
    let w = ask(json!({"request": {"op": "sourceRun", "source": 1, "request": patch}}));
    assert_eq!(w, direct.source_run(1, &patch.to_string()));
    let again = ask(json!({"request": {"op": "viewCache", "source": 1, "cache": cache}}));
    assert_eq!(again, direct.cache_request_text(1, &cache.to_string()));
    assert_eq!(parse(&again)["sourceRevision"], json!(2), "{again}");
    // A refused lease token comes through unchanged (`conflict: "lease"`).
    let lease = |dir: &str| json!({"limit": 8, "now": 6, "lease": {"ttlMs": 50, "token": "t"}, "request": {"op": "direction", "direction": dir}});
    let first = ask(json!({"request": {"op": "viewCache", "source": 1, "cache": lease("tb")}}));
    assert_eq!(parse(&first)["ok"], json!(true), "{first}");
    let second = ask(json!({"request": {"op": "viewCache", "source": 1, "cache": lease("lr")}}));
    assert_eq!(parse(&second)["conflict"], json!("lease"), "{second}");
    // A session is another thing: its requests are unchanged.
    let s = parse(&ask(json!({"session": "open"})))["session"]
        .as_u64()
        .unwrap();
    let imported = parse(&ask(
        json!({"session": s, "request": {"op": "import", "graph": graph(), "limit": 8}}),
    ));
    assert_eq!(imported["ok"], json!(true));
    let closed = parse(&ask(json!({"request": {"op": "closeSource", "source": 1}})));
    assert_eq!(closed, json!({"ok": true, "closed": true}));
    let gone = parse(&ask(
        json!({"request": {"op": "viewRun", "view": 1, "request": {"op": "scene"}}}),
    ));
    assert_eq!(gone["unknown"], json!("view"));
}

#[test]
fn sessions_and_views_share_one_byte_budget() {
    let import = json!({"session": 1, "request": {"op": "import", "graph": graph(), "limit": 12}});
    let open = json!({"request": {"op": "openSource", "graph": graph()}});
    // Unlimited: what the session and one source weigh.
    let mut free = SessionStore::default();
    free.handle_line(&json!({"session": "open"}).to_string());
    free.handle_line(&import.to_string());
    free.handle_line(&open.to_string());
    let (sessions, one) = (free.bytes(), free.views().bytes());
    assert!(sessions > 0 && one > 0);
    // Room beside the session for one source and a half: the second source does not stay beside the first.
    let limit = sessions + one * 3 / 2;
    let mut process = SessionStore::with_limit(Some(limit));
    process.handle_line(&json!({"session": "open"}).to_string());
    process.handle_line(&import.to_string());
    for _ in 0..2 {
        let opened = process.handle_line(&open.to_string());
        assert_eq!(parse(&opened)["ok"], json!(true));
    }
    assert!(
        process.views().bytes() < 2 * one,
        "{} for two sources",
        process.views().bytes()
    );
    assert_eq!(process.bytes(), sessions, "the session stays");
    // Without the budget, both stay.
    free.handle_line(&open.to_string());
    assert!(free.views().bytes() >= 2 * one - 8);
}

/// #366: a `query` needs no view. The source answers it from its own store, as a view of the whole graph does, and sees its
/// own writes at once.
#[cfg(feature = "query")]
#[test]
fn a_source_answers_a_query_without_a_view() {
    let store = SharedViewStore::default();
    store.open_source(&json!({"graph": graph()}).to_string());
    let q = json!({"op": "query", "query": "MATCH (n:file) RETURN count(n) AS c"});
    let ask = |op: &str| {
        parse(
            &store
                .dispatch(&json!({"op": op, "source": 1, "request": q}).to_string())
                .unwrap(),
        )
    };
    let first = ask("sourceRead");
    assert_eq!(first["ok"], true, "{first}");
    assert_eq!(first["sourceRevision"], 1);
    assert_eq!(first["rows"], json!([[12]]));
    // Again (now from the shared path), and the same as a view of the whole graph gives.
    assert_eq!(ask("sourceRead"), first);
    store.open_view(1, &json!({"limit": 100}).to_string());
    let via_view = parse(&store.view_run(1, &q.to_string()));
    assert_eq!(via_view["rows"], first["rows"]);
    // A write publishes revision 2; the next read of the source sees it.
    let w = json!({"op": "patch", "patch": {"nodes": [{"id": "x", "kind": "file", "label": "x"}]}});
    let wrote = parse(&store.source_run(1, &w.to_string()));
    assert_eq!(wrote["ok"], true, "{wrote}");
    let after = ask("sourceRead");
    assert_eq!(after["sourceRevision"], 2);
    assert_eq!(after["rows"], json!([[13]]));
    // Other reads and unknown sources are refused, not answered wrongly.
    assert_eq!(
        parse(&store.source_read(1, r#"{"op":"scene"}"#))["ok"],
        false
    );
    assert_eq!(parse(&store.source_read(99, &q.to_string()))["ok"], false);
}
