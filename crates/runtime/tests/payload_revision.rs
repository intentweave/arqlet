//! #647 (ADR 0049 section 3a, provisional): the payload's revision is its own. A property write moves `contentRevision` and
//! nothing of the structure; a read that pins `expectedContentRevision` gets that revision's values or the refusal `stale`.
use arqlet_runtime::engine_session::EngineSession;
use arqlet_runtime::shared_sessions::SharedSessionStore;
use serde_json::{json, Value};

fn graph() -> Value {
    json!({
        "nodes": [
            {"id": "pkg", "kind": "package", "label": "pkg"},
            {"id": "a", "kind": "fn", "label": "parse", "parentId": "pkg"},
            {"id": "x", "kind": "fn", "label": "main"},
        ],
        "edges": [{"id": "xa", "kind": "calls", "source": "x", "target": "a"}],
    })
}

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], true, "{answer}");
    answer
}

#[test]
fn a_property_write_moves_only_the_payload_revision_and_a_pinned_read_is_never_mixed() {
    let mut s = EngineSession::new();
    ok(s.run_value(&json!({"op": "import", "graph": graph(), "limit": 100})));
    let see = |s: &mut EngineSession| {
        let scene = ok(s.run_value(&json!({"op": "scene"})));
        let export = ok(s.run_value(&json!({"op": "export"})))["snapshot"].to_string();
        (scene.to_string(), export)
    };
    let first = ok(s.run_value(&json!({"op": "payload", "set": {"nodes": {"a": {"loc": 1}}}})));
    assert_eq!(first["contentRevision"], 1);
    let structure = see(&mut s);
    let reads = [
        json!({"op": "details", "nodeId": "a"}),
        json!({"op": "find", "query": "1", "key": "loc"}),
        json!({"op": "query", "query": "MATCH (n) WHERE n.loc = 1 RETURN n.id"}),
        json!({"op": "content"}),
    ];
    // Pinned at the current revision: answered.
    for r in &reads {
        let mut r = r.clone();
        r["expectedContentRevision"] = json!(1);
        let a = s.run_value(&r);
        if a["ok"] != true {
            // `query` is an optional feature of the runtime.
            assert_eq!(r["op"], "query", "{r}: {a}");
        }
    }
    // A write: the payload revision advances; the structure, the layout and the scene do not.
    let second = ok(s.run_value(&json!({"op": "payload", "set": {"nodes": {"a": {"loc": 2}}}})));
    assert_eq!(second["contentRevision"], 2);
    assert_eq!(see(&mut s), structure);
    // A reader still at revision 1 is refused, with the current revision and no values.
    for r in &reads {
        let mut r = r.clone();
        r["expectedContentRevision"] = json!(1);
        let a = s.run_value(&r);
        assert_eq!(
            (
                a["ok"].clone(),
                a["error"].clone(),
                a["contentRevision"].clone()
            ),
            (json!(false), json!("stale"), json!(2)),
            "{r}: {a}"
        );
        assert!(a.get("node").is_none() && a.get("rows").is_none(), "{a}");
    }
    // At revision 2 it reads the new value; without a pin, the current one.
    let now =
        ok(s.run_value(&json!({"op": "details", "nodeId": "a", "expectedContentRevision": 2})));
    assert_eq!(now["node"]["properties"], json!({"loc": 2}));
    let plain = ok(s.run_value(&json!({"op": "details", "nodeId": "a"})));
    assert_eq!(plain["contentRevision"], 2);
}

/// The same through the shared session store (readers on a published revision) as through a lone session.
#[test]
fn a_shared_reader_gets_the_same_stale_refusal() {
    let store = SharedSessionStore::default();
    let id = store.open();
    let mut alone = EngineSession::new();
    for request in [
        json!({"op": "import", "graph": graph(), "limit": 100, "scene": false}),
        json!({"op": "payload", "set": {"nodes": {"a": {"loc": 1}}}}),
        json!({"op": "details", "nodeId": "a", "expectedContentRevision": 1}),
        json!({"op": "payload", "set": {"nodes": {"a": {"loc": 2}}}}),
        json!({"op": "details", "nodeId": "a", "expectedContentRevision": 1}),
        json!({"op": "find", "query": "1", "key": "loc", "expectedContentRevision": 1}),
        json!({"op": "details", "nodeId": "a", "expectedContentRevision": 2}),
    ] {
        let request = request.to_string();
        assert_eq!(store.run(id, &request), alone.run(&request), "{request}");
    }
    let stale: Value = serde_json::from_str(
        &store.run(
            id,
            &json!({"op": "find", "query": "1", "key": "loc", "expectedContentRevision": 1})
                .to_string(),
        ),
    )
    .unwrap();
    assert_eq!(stale["error"], "stale", "{stale}");
}
