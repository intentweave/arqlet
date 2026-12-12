//! Provisional (#590, ADR 0045 stage 1): the opt-in byte cap of a session (`maxBytes`, `sessionLimit`): a growing request that would
//! take the session over it is refused with `tooLarge` and the session stays exactly as it was; a session without a cap is
//! unchanged.
use arqlet_runtime::engine_session::EngineSession;
use arqlet_runtime::session_store::SessionStore;
use arqlet_runtime::shared_sessions::{SharedSessionStore, Writes};
use serde_json::{json, Value};

fn graph(n: usize) -> Value {
    let mut nodes = vec![json!({"id": "pkg", "kind": "package", "label": "pkg"})];
    let mut edges = Vec::new();
    for i in 0..n {
        nodes.push(json!({"id": format!("n{i}"), "kind": "fn", "label": format!("n{i}"), "parentId": "pkg"}));
        if i > 0 {
            edges.push(json!({"id": format!("e{i}"), "kind": "calls", "source": format!("n{}", i - 1), "target": format!("n{i}")}));
        }
    }
    // A cycle and a self-loop, as everywhere.
    edges.push(
        json!({"id": "back", "kind": "calls", "source": format!("n{}", n - 1), "target": "n0"}),
    );
    edges.push(json!({"id": "loop", "kind": "calls", "source": "n0", "target": "n0"}));
    json!({"nodes": nodes, "edges": edges})
}

fn import(s: &mut EngineSession, n: usize) -> Value {
    s.run_value(&json!({"op": "import", "graph": graph(n), "limit": 1000, "scene": false}))
}

fn text(s: &mut EngineSession, request: Value) -> String {
    s.run(&request.to_string())
}

fn json_of(t: &str) -> Value {
    serde_json::from_str(t).unwrap()
}

/// Everything a host can see of a session's state: its export, content, change log and memory-independent counters.
fn fingerprint(s: &mut EngineSession) -> Vec<String> {
    vec![
        text(s, json!({"op": "export"})),
        text(s, json!({"op": "content"})),
        text(s, json!({"op": "changesSince", "sequence": 0})),
    ]
}

fn assert_too_large(answer: &Value, cap: u64) {
    assert_eq!(answer["ok"], false, "{answer}");
    assert_eq!(answer["error"], "tooLarge", "{answer}");
    assert_eq!(answer["cap"], cap, "{answer}");
    assert!(answer["bytes"].as_u64().unwrap() > cap, "{answer}");
    assert!(answer["held"].as_u64().is_some(), "{answer}");
}

fn capped(n: usize, headroom: u64) -> (EngineSession, u64) {
    let mut s = EngineSession::new();
    assert_eq!(import(&mut s, n)["ok"], true);
    let cap = s.model_bytes() + headroom;
    assert!(s.set_max_bytes(Some(cap)).is_none());
    (s, cap)
}

#[test]
fn a_session_without_a_cap_is_unchanged_and_a_high_cap_answers_the_same_bytes() {
    let script = vec![
        json!({"op": "import", "graph": graph(12), "limit": 1000}),
        json!({"op": "patch", "patch": {"nodes": [{"id": "x", "kind": "fn", "label": "x"}], "edges": [{"id": "ex", "kind": "calls", "source": "x", "target": "n1"}]}}),
        json!({"op": "payload", "set": {"nodes": {"x": {"owner": "a", "tags": [1, 2]}}}}),
        json!({"op": "change", "patch": {"removeNodes": ["x"]}, "payload": {"set": {"nodes": {"n1": {"k": 1}}}}}),
        json!({"op": "batch", "action": "begin"}),
        json!({"op": "batch", "action": "write", "payload": {"nodes": {"n2": {"z": 1}}}}),
        json!({"op": "batch", "action": "commit", "scene": false}),
        json!({"op": "export"}),
    ];
    let mut plain = EngineSession::new();
    let mut high = EngineSession::new();
    assert!(high.set_max_bytes(Some(u64::MAX / 2)).is_none());
    for request in &script {
        // `batch` answers carry nothing of the cap; the text must be the same byte for byte, as value and as text.
        assert_eq!(
            plain.run(&request.to_string()),
            high.run(&request.to_string()),
            "{request}"
        );
    }
    assert_eq!(plain.max_bytes(), None);
}

#[test]
fn an_import_over_the_cap_applies_nothing() {
    let (mut s, cap) = capped(10, 2_000);
    let before = fingerprint(&mut s);
    let revision = json_of(&before[0])["snapshot"]["revision"].clone();
    let answer = import(&mut s, 400);
    assert_too_large(&answer, cap);
    assert_eq!(fingerprint(&mut s), before);
    assert_eq!(
        json_of(&text(&mut s, json!({"op": "export"})))["snapshot"]["revision"],
        revision
    );
    // The same request again: the same refusal, the same state.
    let again = s.run(
        &json!({"op": "import", "graph": graph(400), "limit": 1000, "scene": false}).to_string(),
    );
    assert_too_large(&json_of(&again), cap);
    assert_eq!(fingerprint(&mut s), before);
    // A graph that fits replaces the session.
    assert_eq!(import(&mut s, 12)["ok"], true);
}

#[test]
fn an_import_into_an_empty_capped_session_leaves_it_empty() {
    let mut s = EngineSession::new();
    assert!(s.set_max_bytes(Some(500)).is_none());
    let answer = import(&mut s, 50);
    assert_too_large(&answer, 500);
    assert_eq!(
        text(&mut s, json!({"op": "export"})).contains("no view"),
        true
    );
    assert_eq!(s.model_bytes(), 0);
}

#[test]
fn a_patch_over_the_cap_applies_nothing_before_and_after_the_build() {
    let (mut s, cap) = capped(10, 1_500);
    let before = fingerprint(&mut s);
    // Only additions: refused from the request alone.
    let many: Vec<Value> = (0..200)
        .map(|i| json!({"id": format!("m{i}"), "kind": "fn", "label": format!("m{i}")}))
        .collect();
    let answer = s.run_value(&json!({"op": "patch", "patch": {"nodes": many}, "scene": false}));
    assert_too_large(&answer, cap);
    assert_eq!(fingerprint(&mut s), before);
    // With a removal the request alone does not say: built, measured, dropped.
    let many: Vec<Value> = (0..200)
        .map(|i| json!({"id": format!("m{i}"), "kind": "fn", "label": format!("m{i}")}))
        .collect();
    let answer = s.run_value(
        &json!({"op": "patch", "patch": {"nodes": many, "removeNodes": ["n9"]}, "scene": false}),
    );
    assert_too_large(&answer, cap);
    assert_eq!(fingerprint(&mut s), before);
    // A small one still applies, and a removal frees room.
    let answer = s.run_value(&json!({"op": "patch", "patch": {"nodes": [{"id": "ok", "kind": "fn", "label": "ok"}]}, "scene": false}));
    assert_eq!(answer["ok"], true, "{answer}");
    assert_ne!(fingerprint(&mut s), before);
}

#[test]
fn a_change_and_a_payload_over_the_cap_apply_nothing() {
    let (mut s, cap) = capped(10, 1_000);
    let before = fingerprint(&mut s);
    let big = "x".repeat(5_000);
    let answer = s.run_value(&json!({"op": "payload", "set": {"nodes": {"n1": {"blob": big}}}}));
    assert_too_large(&answer, cap);
    assert_eq!(fingerprint(&mut s), before);
    let answer = s.run_value(&json!({"op": "change", "scene": false,
        "patch": {"nodes": [{"id": "ch", "kind": "fn", "label": "ch"}], "removeNodes": ["n9"]},
        "payload": {"set": {"nodes": {"n1": {"blob": big}}}}}));
    assert_too_large(&answer, cap);
    assert_eq!(fingerprint(&mut s), before);
    // The same request as text.
    let t = s.run(&json!({"op": "payload", "set": {"nodes": {"n1": {"blob": big}}}}).to_string());
    assert_too_large(&json_of(&t), cap);
    assert_eq!(fingerprint(&mut s), before);
    // Property loads are payloads: a load of rows with values is held to the cap too (`loaded` marks count in the model).
    let rows: Vec<String> = (0..300).map(|i| format!("n{}", i % 10)).collect();
    let answer = s.run_value(&json!({"op": "payload", "set": {"nodes": {"n2": {"blob": "y".repeat(2_000)}}}, "loaded": {"rows": {"nodes": rows}}}));
    assert_too_large(&answer, cap);
    assert_eq!(fingerprint(&mut s), before);
    // Within the cap it works, and the log moved on.
    let answer = s.run_value(&json!({"op": "payload", "set": {"nodes": {"n1": {"owner": "a"}}}}));
    assert_eq!(answer["ok"], true, "{answer}");
}

#[test]
fn the_open_batch_counts_and_a_refused_write_changes_nothing() {
    let (mut s, cap) = capped(10, 3_000);
    assert_eq!(
        s.run_value(&json!({"op": "batch", "action": "begin"}))["ok"],
        true
    );
    let held = s.model_bytes();
    let w = s.run_value(
        &json!({"op": "batch", "action": "write", "payload": {"nodes": {"n1": {"owner": "a"}}}}),
    );
    assert_eq!(w["ok"], true, "{w}");
    assert!(s.model_bytes() > held, "the batch's writes count");
    let before = s.model_bytes();
    let writes = w["batch"]["writes"].clone();
    let big = "z".repeat(4_000);
    let refused = s.run_value(
        &json!({"op": "batch", "action": "write", "payload": {"nodes": {"n2": {"blob": big}}}}),
    );
    assert_too_large(&refused, cap);
    assert_eq!(s.model_bytes(), before);
    // The batch is still open and holds what it held: another write counts on.
    let w2 = s.run_value(
        &json!({"op": "batch", "action": "write", "payload": {"nodes": {"n3": {"owner": "b"}}}}),
    );
    assert_eq!(w2["batch"]["writes"], json!(writes.as_u64().unwrap() + 1));
    let c = s.run_value(&json!({"op": "batch", "action": "commit", "scene": false}));
    assert_eq!(c["ok"], true, "{c}");
    assert!(s.model_bytes() <= cap);
    // An open batch that is aborted gives its bytes back.
    s.run_value(&json!({"op": "batch", "action": "begin"}));
    s.run_value(
        &json!({"op": "batch", "action": "write", "payload": {"nodes": {"n4": {"owner": "c"}}}}),
    );
    let inside = s.model_bytes();
    s.run_value(&json!({"op": "batch", "action": "abort"}));
    assert!(s.model_bytes() < inside);
}

#[test]
fn a_batch_commit_that_is_over_the_cap_is_put_back_with_the_batch_open() {
    // A write that the model counts at the size of its text, whose net change takes more: the fixed cost of a box and a route.
    let (mut s, cap) = capped(10, 2_500);
    assert_eq!(
        s.run_value(&json!({"op": "batch", "action": "begin"}))["ok"],
        true
    );
    let mut written = 0;
    for i in 0..40 {
        let w = s.run_value(&json!({"op": "batch", "action": "write",
            "patch": {"nodes": [{"id": format!("b{i}"), "kind": "fn", "label": "b"}]}}));
        if w["ok"] != true {
            assert_too_large(&w, cap);
            break;
        }
        written += 1;
    }
    assert!(
        written > 0 && written < 40,
        "the cap stops the batch ({written})"
    );
    // Nothing of the batch is in the session before the commit.
    let before = fingerprint(&mut s);
    assert!(!before[0].contains("\"b0\""));
    // The writes are counted by what they record; the commit also lays the new nodes out again (routes move), which only the
    // built revision shows. Over the cap it is dropped, and the batch stays open.
    let c = s.run_value(&json!({"op": "batch", "action": "commit", "scene": false}));
    assert_too_large(&c, cap);
    assert_eq!(fingerprint(&mut s), before);
    let again = s.run_value(&json!({"op": "batch", "action": "begin"}));
    assert_eq!(again["ok"], false, "the batch is still open: {again}");
    assert_eq!(
        s.run_value(&json!({"op": "batch", "action": "abort"}))["ok"],
        true
    );
    assert_eq!(fingerprint(&mut s), before);
}

#[test]
fn the_cap_can_be_set_read_and_removed_through_dispatch() {
    let mut s = EngineSession::new();
    import(&mut s, 10);
    let held = s.model_bytes();
    let a = s.run_value(&json!({"op": "sessionLimit"}));
    assert_eq!(a, json!({"ok": true, "maxBytes": null, "bytes": held}));
    // Below what the session holds: refused, nothing set.
    let a = s.run_value(&json!({"op": "sessionLimit", "maxBytes": held - 1}));
    assert_too_large(&a, held - 1);
    assert_eq!(s.max_bytes(), None);
    let a = s.run_value(&json!({"op": "sessionLimit", "maxBytes": held + 10}));
    assert_eq!(a["maxBytes"], held + 10);
    assert_eq!(s.max_bytes(), Some(held + 10));
    for bad in [json!(0), json!(-1), json!("x"), json!(1.5)] {
        let a = s.run_value(&json!({"op": "sessionLimit", "maxBytes": bad}));
        assert_eq!(a["ok"], false, "{bad}");
    }
    assert_eq!(s.max_bytes(), Some(held + 10));
    let a = s.run_value(&json!({"op": "sessionLimit", "maxBytes": null}));
    assert_eq!(a["maxBytes"], Value::Null);
    assert_eq!(import(&mut s, 200)["ok"], true);
}

#[test]
fn the_stores_take_the_cap_on_open_and_refuse_alike() {
    // The line protocol of `layout-command --sessions`.
    let mut store = SessionStore::default();
    let opened: Value = json_of(&store.handle(&json!({"session": "open", "maxBytes": 2_000})));
    assert_eq!(opened["ok"], true);
    let id = opened["session"].clone();
    let request = json!({"op": "import", "graph": graph(100), "limit": 1000, "scene": false});
    let by_value = json_of(&store.handle(&json!({"session": id, "request": request})));
    let by_line =
        json_of(&store.handle_line(&json!({"session": id, "request": request}).to_string()));
    assert_too_large(&by_value, 2_000);
    assert_eq!(by_value, by_line);
    let bad = json_of(&store.handle(&json!({"session": "open", "maxBytes": 0})));
    assert_eq!(bad["ok"], false);

    // The shared store of the Node adapter.
    let shared = SharedSessionStore::default();
    let id = shared.open_with_cap(Writes::Copy, Some(2_000));
    let answer = json_of(&shared.run(id, &request.to_string()));
    assert_eq!(answer, by_value);
    let id = shared.open_with_cap(Writes::InPlace, None);
    assert_eq!(json_of(&shared.run(id, &request.to_string()))["ok"], true);
    // A capped shared session answers a write the same as an uncapped one, and refuses past the cap with nothing published.
    let id = shared.open_with_cap(Writes::Copy, Some(60_000));
    assert_eq!(
        json_of(&shared.run(
            id,
            &json!({"op": "import", "graph": graph(20), "limit": 1000, "scene": false}).to_string()
        ))["ok"],
        true
    );
    let export = shared.run(id, r#"{"op":"export"}"#);
    let many: Vec<Value> = (0..600)
        .map(|i| json!({"id": format!("m{i}"), "kind": "fn", "label": format!("m{i}")}))
        .collect();
    let refused = json_of(&shared.run(id, &json!({"op": "patch", "patch": {"nodes": many, "removeNodes": ["n1"]}, "scene": false}).to_string()));
    assert_eq!(refused["error"], "tooLarge", "{refused}");
    assert_eq!(shared.run(id, r#"{"op":"export"}"#), export);
}

#[test]
fn an_expansion_over_the_cap_applies_nothing() {
    let nodes: Vec<Value> = (0..30)
        .map(|i| json!({"id": format!("s{i}"), "kind": "k", "label": format!("s{i}")}))
        .collect();
    let edges: Vec<Value> = (1..30).map(|i| json!({"id": format!("t{i}"), "kind": "calls", "source": format!("s{}", i - 1), "target": format!("s{i}")})).collect();
    let g = json!({"nodes": nodes, "edges": edges});
    let serve = |s: &mut EngineSession, request: Value| -> Value {
        let mut blocks: Vec<Value> = Vec::new();
        for round in 0..40 {
            let mut r = request.clone();
            r["blocks"] = json!(blocks);
            r["round"] = json!(round);
            let answer = s.run_value(&r);
            if answer["error"] != "demand" {
                return answer;
            }
            let loaded: Value = json_of(&arqlet_runtime::dispatch(
                &json!({"op": "referenceBlocks", "graph": g, "revision": 7, "demands": answer["demand"]["blocks"]}).to_string(),
            ));
            blocks.extend(loaded["blocks"].as_array().unwrap().clone());
        }
        panic!("the demand never ended");
    };
    let mut s = EngineSession::default();
    let opened = serve(
        &mut s,
        json!({"op": "openScope", "open": true, "revision": 7,
        "scope": {"kind": "neighbourhood", "anchors": ["s0"], "hops": 1}}),
    );
    assert_eq!(opened["ok"], true, "{opened}");
    let cap = s.model_bytes() + 1_000;
    assert!(s.set_max_bytes(Some(cap)).is_none());
    let before = fingerprint(&mut s);
    let answer = serve(&mut s, json!({"op": "expandScope", "moreHops": 12}));
    assert_too_large(&answer, cap);
    assert_eq!(fingerprint(&mut s), before);
    // A small expansion fits.
    let answer = serve(&mut s, json!({"op": "expandScope", "moreHops": 1}));
    assert_eq!(answer["ok"], true, "{answer}");
    assert!(s.model_bytes() <= cap);
}

#[test]
fn a_load_over_the_cap_applies_nothing() {
    let mut donor = EngineSession::new();
    import(&mut donor, 300);
    let snapshot = json_of(&text(&mut donor, json!({"op": "export"})))["snapshot"].clone();
    let (mut s, cap) = capped(5, 1_000);
    let before = fingerprint(&mut s);
    let request = json!({"op": "load", "snapshot": snapshot, "scene": false});
    assert_too_large(&s.run_value(&request), cap);
    assert_too_large(&json_of(&s.run(&request.to_string())), cap);
    assert_eq!(fingerprint(&mut s), before);
}

#[test]
fn the_model_is_within_a_small_factor_of_the_counted_heap() {
    let mut s = EngineSession::new();
    import(&mut s, 2_000);
    let model = s.model_bytes() as f64;
    let heap = s.heap_estimate_fresh() as f64;
    let ratio = model / heap;
    assert!(
        (0.25..=4.0).contains(&ratio),
        "model {model} heap {heap} ratio {ratio}"
    );
}

/// The layout counters of a session, apart: its snapshot's `layoutVersion` and revision, and whether a layout is pending.
fn layout_state(s: &mut EngineSession) -> (Value, Value, bool) {
    let export = json_of(&text(s, json!({"op": "export"})));
    (
        export["snapshot"]["layoutVersion"].clone(),
        export["snapshot"]["revision"].clone(),
        s.layout_pending(),
    )
}

#[test]
fn a_session_over_its_cap_through_an_uncapped_request_can_shrink() {
    // A bounded view of 40 nodes showing 4: `add` brings more of them into the drawing, which no cap holds it to.
    let mut s = EngineSession::new();
    let a = s.run_value(&json!({"op": "import", "graph": graph(40), "limit": 4, "scene": false}));
    assert_eq!(a["ok"], true, "{a}");
    let cap = s.model_bytes() + 400;
    assert!(s.set_max_bytes(Some(cap)).is_none());
    let mut added = 0;
    for _ in 0..200 {
        let a = s.run_value(&json!({"op": "add", "sourceId": "pkg", "scene": false}));
        assert_eq!(a["ok"], true, "{a}");
        added += 1;
        if s.model_bytes() > cap + 3_000 {
            break;
        }
    }
    assert!(
        s.model_bytes() > cap,
        "add is not held to the cap (after {added} adds)"
    );
    let held = s.model_bytes();
    // Another addition is refused, the session unchanged.
    let before = fingerprint(&mut s);
    let more = s.run_value(&json!({"op": "patch", "scene": false,
        "patch": {"nodes": [{"id": "z", "kind": "fn", "label": "z"}]}}));
    assert_too_large(&more, cap);
    assert_eq!(fingerprint(&mut s), before);
    // Removals shrink it, though it is still over the cap: a patch, a change, a batch commit.
    let a = s.run_value(&json!({"op": "patch", "scene": false, "patch": {"removeNodes": ["n39"]}}));
    assert_eq!(a["ok"], true, "{a}");
    assert!(s.model_bytes() < held);
    let held = s.model_bytes();
    let a =
        s.run_value(&json!({"op": "change", "scene": false, "patch": {"removeNodes": ["n38"]}}));
    assert_eq!(a["ok"], true, "{a}");
    assert!(s.model_bytes() < held);
    assert!(s.model_bytes() > cap, "still over");
    s.run_value(&json!({"op": "batch", "action": "begin"}));
    s.run_value(&json!({"op": "batch", "action": "write", "patch": {"removeNodes": ["n37"]}}));
    let c = s.run_value(&json!({"op": "batch", "action": "commit", "scene": false}));
    assert_eq!(c["ok"], true, "{c}");
}

#[test]
fn a_refusal_puts_back_every_kind_of_request_and_the_counters() {
    let big = "x".repeat(6_000);
    let requests = vec![
        json!({"op": "diff", "apply": true, "scene": false, "graph": graph(300)}),
        json!({"op": "batch", "action": "properties", "merge": {"nodes": {"n1": {"blob": big}}}}),
        json!({"op": "payload", "set": {"nodes": {"n1": {"blob": big}}}}),
    ];
    #[cfg(feature = "query")]
    let requests = {
        let mut requests = requests;
        let value = "v".repeat(2_000);
        requests.push(
            json!({"op": "queryWrite", "scene": false, "idPrefix": "q", "apply": true,
            "query": format!("MATCH (n) SET n.blob = '{value}'")}),
        );
        requests
    };
    for request in requests {
        let (mut s, cap) = capped(10, 800);
        let before = fingerprint(&mut s);
        let state = layout_state(&mut s);
        let answer = s.run_value(&request);
        assert_too_large(&answer, cap);
        assert_eq!(fingerprint(&mut s), before, "{request}");
        assert_eq!(layout_state(&mut s), state, "{request}");
    }
    // A pending deferred layout stays pending, with the patches it coalesced, and the layout version does not move.
    let (mut s, cap) = capped(10, 1_500);
    assert_eq!(
        s.run_value(&json!({"op": "layoutMode", "mode": "onDemand"}))["ok"],
        true
    );
    let a = s.run_value(&json!({"op": "patch", "scene": false,
        "patch": {"nodes": [{"id": "d1", "kind": "fn", "label": "d1"}]}}));
    assert_eq!(a["layoutPending"], true, "{a}");
    // The twin ran the same requests but the refused one. (An export lays a pending layout out, so only `layout_pending` and
    // the answer of `layout` with `compute: false` are read before the twin is compared.)
    let (mut twin, _) = capped(10, 1_500);
    twin.run_value(&json!({"op": "layoutMode", "mode": "onDemand"}));
    twin.run_value(&json!({"op": "patch", "scene": false,
        "patch": {"nodes": [{"id": "d1", "kind": "fn", "label": "d1"}]}}));
    assert!(s.layout_pending());
    let pending = s.run_value(&json!({"op": "layout", "compute": false, "scene": false}));
    let many: Vec<Value> = (0..300)
        .map(|i| json!({"id": format!("m{i}"), "kind": "fn", "label": format!("m{i}")}))
        .collect();
    let answer = s.run_value(&json!({"op": "patch", "scene": false,
        "patch": {"nodes": many, "removeNodes": ["n9"]}}));
    assert_too_large(&answer, cap);
    assert!(s.layout_pending(), "the deferred layout is still pending");
    assert_eq!(
        s.run_value(&json!({"op": "layout", "compute": false, "scene": false})),
        pending
    );
    assert_eq!(fingerprint(&mut s), fingerprint(&mut twin));
    assert_eq!(layout_state(&mut s), layout_state(&mut twin));
}

#[test]
fn a_refused_load_puts_a_partial_scope_back() {
    let mut donor = EngineSession::new();
    import(&mut donor, 300);
    let snapshot = json_of(&text(&mut donor, json!({"op": "export"})))["snapshot"].clone();
    let g = graph(30);
    let mut s = EngineSession::default();
    let mut blocks: Vec<Value> = Vec::new();
    let opened = loop {
        let answer = s.run_value(
            &json!({"op": "openScope", "open": true, "revision": 7, "blocks": blocks,
            "scope": {"kind": "neighbourhood", "anchors": ["n0"], "hops": 1}}),
        );
        if answer["error"] != "demand" {
            break answer;
        }
        let loaded = json_of(&arqlet_runtime::dispatch(
            &json!({"op": "referenceBlocks", "graph": g, "revision": 7, "demands": answer["demand"]["blocks"]}).to_string(),
        ));
        blocks.extend(loaded["blocks"].as_array().unwrap().clone());
    };
    assert_eq!(opened["ok"], true, "{opened}");
    let cap = s.model_bytes() + 500;
    assert!(s.set_max_bytes(Some(cap)).is_none());
    let before = fingerprint(&mut s);
    assert!(
        before[0].contains("\"partial\""),
        "the export names the scope"
    );
    let state = layout_state(&mut s);
    assert_too_large(
        &s.run_value(&json!({"op": "load", "snapshot": snapshot, "scene": false})),
        cap,
    );
    assert_eq!(fingerprint(&mut s), before);
    assert_eq!(layout_state(&mut s), state);
}

#[test]
fn a_refusal_publishes_nothing_in_the_shared_store() {
    let shared = SharedSessionStore::default();
    let id = shared.open_with_cap(Writes::Copy, Some(60_000));
    let a = json_of(&shared.run(
        id,
        &json!({"op": "import", "graph": graph(20), "limit": 1000, "scene": false}).to_string(),
    ));
    assert_eq!(a["ok"], true, "{a}");
    let stats = shared.publish_stats(id).unwrap();
    let export = shared.run(id, r#"{"op":"export"}"#);
    let many: Vec<Value> = (0..600)
        .map(|i| json!({"id": format!("m{i}"), "kind": "fn", "label": format!("m{i}")}))
        .collect();
    for request in [
        json!({"op": "patch", "patch": {"nodes": many, "removeNodes": ["n1"]}, "scene": false}),
        json!({"op": "import", "graph": graph(3_000), "limit": 1000, "scene": false}),
    ] {
        let refused = json_of(&shared.run(id, &request.to_string()));
        assert_eq!(refused["error"], "tooLarge", "{refused}");
        assert_eq!(shared.publish_stats(id).unwrap(), stats, "{request}");
        assert_eq!(shared.run(id, r#"{"op":"export"}"#), export);
    }
}
