//! #247, #263: requests are read into their types from text, without a JSON value of the whole request. The answers
//! are those of the way through a value, for the store's lines, a snapshot's edits, overviews and timings.
use arqlet_runtime::engine_session::EngineSession;
use arqlet_runtime::session_store::SessionStore;
use serde_json::{json, Value};

fn graph(n: usize) -> Value {
    let mut nodes = vec![json!({"id": "pkg", "kind": "package", "label": "pkg"})];
    let mut edges = Vec::new();
    for i in 0..n {
        nodes.push(json!({"id": format!("n{i}"), "kind": "fn", "label": format!("function {i}"), "parentId": "pkg"}));
        if i > 0 {
            edges.push(json!({"id": format!("e{i}"), "kind": "call", "source": format!("n{i}"), "target": format!("n{}", i / 2)}));
        }
    }
    json!({"nodes": nodes, "edges": edges})
}

/// The messages of a session, as lines, in the order a host sends them.
fn lines() -> Vec<String> {
    let import = json!({"op": "import", "graph": graph(60), "limit": 100, "options": {"levelOfDetail": {"depth": 0}}});
    let line = |session: Value, request: Value| {
        json!({"session": session, "request": request}).to_string()
    };
    vec![
        json!({"session": "open"}).to_string(),
        line(json!(1), import),
        line(json!(1), json!({"op": "toggle", "nodeId": "pkg"})),
        line(json!(1), json!({"op": "columns"})),
        line(json!(1), json!({"op": "overview", "graph": graph(60)})),
        line(
            json!(1),
            json!({"op": "overview", "workBudget": 1000000, "start": {}}),
        ),
        line(
            json!(1),
            json!({"op": "estimate", "request": {"op": "toggle", "nodeId": "pkg"}}),
        ),
        // Spaces and another order of the keys, as a host may write them.
        "{ \"request\" : { \"op\" : \"scene\" } , \"session\" : 1 }".to_string(),
        line(json!(1), json!({"op": "nothing"})),
        line(json!(2), json!({"op": "scene"})),
        // Without a session: the request alone.
        line(Value::Null, json!({"op": "optionDefaults"})),
        line(
            Value::Null,
            json!({"op": "import", "graph": graph(10), "limit": 20}),
        ),
        line(
            Value::Null,
            json!({"op": "estimate", "request": {"op": "overview", "graph": graph(5)}}),
        ),
        json!({"request": {"op": "optionDefaults"}}).to_string(),
        json!({"sessions": "list"}).to_string(),
        // What no object reading accepts: the errors are those of the value route. Arrays are read by serde as structs, field
        // by field, so they must not reach a typed reading.
        "[\"open\"]".to_string(),
        "[1, \"x\", true, {\"op\": \"scene\"}]".to_string(),
        "[null, null, null, {\"op\": \"optionDefaults\"}]".to_string(),
        "  [1, null, null, {\"op\": \"scene\"}]".to_string(),
        "42".to_string(),
        "\"open\"".to_string(),
        "null".to_string(),
        "true".to_string(),
        "[1, 2]".to_string(),
        "not json".to_string(),
        "{\"session\": 1, \"request\": {\"op\": \"scene\"}, \"request\": {\"op\": \"export\"}}"
            .to_string(),
        "{\"session\": 1, \"request\": }".to_string(),
        json!({"session": 1}).to_string(),
        json!({"session": 1, "request": null}).to_string(),
        json!({"session": "other"}).to_string(),
        json!({"session": 1, "close": true}).to_string(),
        json!({"session": 1, "request": {"op": "scene"}}).to_string(),
    ]
}

#[test]
fn a_line_is_answered_as_its_value_is() {
    let (mut by_line, mut by_value) = (
        SessionStore::with_limit(None),
        SessionStore::with_limit(None),
    );
    for line in lines() {
        let mut value = match serde_json::from_str::<Value>(&line) {
            Err(e) => json!({"ok": false, "error": e.to_string()}).to_string(),
            Ok(message) => by_value.handle(&message),
        };
        let mut answer = by_line.handle_line(&line);
        // The weight of the sessions is estimated from the room their lists hold: a graph read from text is trimmed, so
        // it weighs less than one read from a value. Everything else is the same.
        let (mut answer_value, mut value_value) = (
            serde_json::from_str::<Value>(&answer).unwrap(),
            serde_json::from_str::<Value>(&value).unwrap(),
        );
        if line.contains("\"list\"") {
            for v in [&mut answer_value, &mut value_value] {
                v.as_object_mut().unwrap().remove("bytes");
            }
            answer = answer_value.to_string();
            value = value_value.to_string();
        }
        assert_eq!(answer, value, "line: {line}");
    }
}

#[test]
fn the_limit_drops_sessions_the_same_way_for_a_line() {
    let run = |text: bool| {
        let mut store = SessionStore::with_limit(Some(1));
        let mut ask = |message: Value| {
            if text {
                store.handle_line(&message.to_string())
            } else {
                store.handle(&message)
            }
        };
        let mut answers = vec![
            ask(json!({"session": "open"})),
            ask(json!({"session": "open"})),
        ];
        for id in 1..=2 {
            answers.push(ask(json!({"session": id, "request": {"op": "import", "graph": graph(30), "limit": 50}})));
        }
        answers
    };
    let answers = run(true);
    assert_eq!(answers, run(false));
    assert!(
        answers.iter().any(|a| a.contains("evictedSessions")),
        "{answers:?}"
    );
}

/// The same request, as text in a session and as a value in another: the same answers, with `timings` asked or not.
#[test]
fn a_session_reads_text_and_value_alike() {
    let import = json!({"op": "import", "graph": graph(80), "limit": 100, "options": {"levelOfDetail": {"depth": 0}}});
    let requests = [
        import.clone(),
        {
            let mut i = import.clone();
            i["timings"] = json!(true);
            i
        },
        json!({"op": "toggle", "nodeId": "pkg", "timings": true}),
        json!({"op": "overview", "graph": graph(80), "timings": true}),
        json!({"op": "overview", "graph": graph(80), "threads": 2, "columns": true}),
        json!({"op": "overview", "start": {"carry": true}, "graph": graph(70)}),
        json!({"op": "overview", "graph": null}),
        json!({"op": "overview", "graph": 3}),
        json!({"op": "overview", "graph": {"nodes": 1}}),
        json!({"op": "overview"}),
        // Arrays read as structs, field by field: refused as ever, never taken for an import, a timed request or a load.
        json!(["import", null, null]),
        json!(["import", graph(5), 20]),
        json!([true, "timings"]),
        json!(["load", {"nodes": []}]),
        json!(["overview", graph(5)]),
        json!(["estimate", {"op": "toggle"}]),
    ];
    let (mut text, mut value) = (EngineSession::new(), EngineSession::new());
    for request in requests {
        let by_text = text.run(&request.to_string());
        let by_value = value.run_value(&request).to_string();
        assert_eq!(
            by_text,
            by_value,
            "request: {}",
            &request.to_string()[..request.to_string().len().min(120)]
        );
    }
}

/// An import through text drops what `keep` kept, as the general way does.
#[test]
fn an_import_from_text_drops_the_kept_snapshots() {
    let import = json!({"op": "import", "graph": graph(20), "limit": 50}).to_string();
    let mut session = EngineSession::new();
    session.run(&import);
    let kept: Value = serde_json::from_str(&session.run("{\"op\":\"keep\"}")).unwrap();
    assert_eq!(kept["ok"], json!(true), "{kept}");
    session.run(&import);
    let recalled: Value = serde_json::from_str(
        &session.run(&json!({"op": "recall", "mark": kept["mark"]}).to_string()),
    )
    .unwrap();
    assert_eq!(recalled["evicted"], json!(true), "{recalled}");
}

/// A request that carries the whole snapshot (a stateless host): read into its types in one pass, the same as through a
/// value; a snapshot without its source (`sourceDigest`) and requests the one pass refuses go the general way.
#[test]
fn an_edit_with_its_snapshot_is_answered_as_ever() {
    let imported: Value = serde_json::from_str(&arqlet_runtime::dispatch(
        &json!({"op": "import", "graph": graph(40), "limit": 100, "options": {"levelOfDetail": {"depth": 0}}}).to_string(),
    ))
    .unwrap();
    let snapshot = imported["snapshot"].clone();
    let at = json!({"expectedRevision": snapshot["revision"], "expectedLayoutVersion": snapshot["layoutVersion"]});
    let with = |mut request: Value| {
        request["snapshot"] = snapshot.clone();
        for key in ["expectedRevision", "expectedLayoutVersion"] {
            request[key] = at[key].clone();
        }
        request
    };
    let requests = [
        with(json!({"op": "toggle", "nodeId": "pkg"})),
        with(json!({"op": "toggle", "nodeId": "missing"})),
        with(json!({"op": "direction", "direction": "tb"})),
        with(
            json!({"op": "patch", "patch": {"nodes": [{"id": "new", "kind": "fn", "label": "new", "parentId": "pkg"}]}}),
        ),
        with(json!({"op": "toggle", "nodeId": "pkg", "timings": true})),
        with(json!({"op": "toggle", "nodeId": "pkg", "timings": false})),
        with(json!({"op": "toggle"})),
        {
            let mut stale = with(json!({"op": "toggle", "nodeId": "pkg"}));
            stale["expectedRevision"] = json!(99);
            stale
        },
        json!({"op": "toggle", "nodeId": "pkg", "snapshot": {"nodes": 1}}),
        json!({"op": "toggle", "nodeId": "pkg", "snapshot": null}),
        json!({"op": "toggle", "nodeId": "pkg"}),
        with(json!({"op": "scene"})),
        with(json!({"op": "trace", "from": "n1", "to": "n2"})),
    ];
    // The answers themselves, not only their agreement: an edit changed the view, a stale one was refused.
    let toggled: Value =
        serde_json::from_str(&arqlet_runtime::dispatch(&requests[0].to_string())).unwrap();
    assert_eq!(toggled["ok"], json!(true), "{toggled}");
    let stale: Value =
        serde_json::from_str(&arqlet_runtime::dispatch(&requests[7].to_string())).unwrap();
    assert_eq!(stale["ok"], json!(false), "{stale}");
    for request in requests {
        let text = request.to_string();
        // The same request with its snapshot written twice: the one pass refuses a field twice, so this is read the
        // general way, through a value (the last one counts, and it is the same).
        let Some(snapshot) = request.get("snapshot") else {
            continue;
        };
        let twice = format!("{},\"snapshot\":{}}}", &text[..text.len() - 1], snapshot);
        assert_eq!(
            arqlet_runtime::dispatch(&text),
            arqlet_runtime::dispatch(&twice),
            "request: {}",
            &text[..text.len().min(100)]
        );
    }
}

/// #247: a snapshot that left its source out, with the source graph beside it (a host without sessions), is read into its
/// types in one pass; the answers (and the refusals) are those of the general way through a value.
#[test]
fn an_edit_with_a_lean_snapshot_is_answered_as_ever() {
    let source = graph(40);
    let lean: Value = serde_json::from_str(&arqlet_runtime::dispatch(
        &json!({"op": "import", "graph": source, "limit": 100, "omitSource": true, "options": {"levelOfDetail": {"depth": 0}}})
            .to_string(),
    ))
    .unwrap();
    let snapshot = lean["snapshot"].clone();
    assert!(snapshot["sourceGraph"].is_null(), "{snapshot}");
    let with = |mut request: Value, source: Option<&Value>| {
        request["snapshot"] = snapshot.clone();
        request["expectedRevision"] = snapshot["revision"].clone();
        request["expectedLayoutVersion"] = snapshot["layoutVersion"].clone();
        if let Some(source) = source {
            request["source"] = source.clone();
        }
        request
    };
    let mut other = source.clone();
    other["nodes"][2]["label"] = json!("changed");
    let requests = [
        with(json!({"op": "toggle", "nodeId": "pkg"}), Some(&source)),
        with(json!({"op": "toggle", "nodeId": "missing"}), Some(&source)),
        with(json!({"op": "direction", "direction": "tb"}), Some(&source)),
        with(
            json!({"op": "patch", "patch": {"nodes": [{"id": "new", "kind": "fn", "label": "new", "parentId": "pkg"}]}}),
            Some(&source),
        ),
        with(
            json!({"op": "toggle", "nodeId": "pkg", "timings": true}),
            Some(&source),
        ),
        with(json!({"op": "toggle", "nodeId": "pkg"}), Some(&other)),
        with(json!({"op": "toggle", "nodeId": "pkg"}), None),
        with(
            json!({"op": "toggle", "nodeId": "pkg"}),
            Some(&json!({"nodes": 1})),
        ),
        with(json!({"op": "toggle"}), Some(&source)),
        with(json!({"op": "scene"}), Some(&source)),
    ];
    let toggled: Value =
        serde_json::from_str(&arqlet_runtime::dispatch(&requests[0].to_string())).unwrap();
    assert_eq!(toggled["ok"], json!(true), "{toggled}");
    assert!(
        toggled["snapshot"]["sourceGraph"].is_null(),
        "left out again"
    );
    let refused: Value =
        serde_json::from_str(&arqlet_runtime::dispatch(&requests[5].to_string())).unwrap();
    assert!(
        refused["error"].as_str().unwrap().contains("sourceDigest"),
        "{refused}"
    );
    for request in requests {
        let text = request.to_string();
        // The snapshot written twice: the one pass refuses a field twice, so this is read through a value.
        let twice = format!(
            "{},\"snapshot\":{}}}",
            &text[..text.len() - 1],
            request["snapshot"]
        );
        assert_eq!(
            arqlet_runtime::dispatch(&text),
            arqlet_runtime::dispatch(&twice),
            "request: {}",
            &text[..text.len().min(100)]
        );
    }
}
