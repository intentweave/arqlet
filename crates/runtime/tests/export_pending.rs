//! #827 (provisional): `export` with `layout: "pending"` leaves a pending first layout pending (JSON and binary file). The session
//! that loads it lays out on first use, and its answers equal those of a session that laid out before the export. The graph is
//! larger than the view limit (a bounded view) and has containers, a cycle, a self-loop and parallel edges.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], true, "{answer}");
    answer
}

fn graph() -> Value {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for c in 0..8 {
        nodes.push(json!({"id": format!("c{c}"), "kind": "group", "label": format!("c{c}")}));
        for f in 0..9 {
            nodes.push(json!({"id": format!("c{c}f{f}"), "kind": "file", "label": format!("f{f}"), "parentId": format!("c{c}")}));
            edges.push(json!({"id": format!("in{c}-{f}"), "kind": "calls", "source": format!("c{c}f{f}"), "target": format!("c{c}f{}", (f + 1) % 9)}));
        }
        edges.push(json!({"id": format!("x{c}"), "kind": "calls", "source": format!("c{c}f0"), "target": format!("c{}f1", (c + 1) % 8)}));
        edges.push(json!({"id": format!("p{c}"), "kind": "owns", "source": format!("c{c}f0"), "target": format!("c{}f1", (c + 1) % 8)}));
        edges.push(json!({"id": format!("s{c}"), "kind": "calls", "source": format!("c{c}f2"), "target": format!("c{c}f2")}));
    }
    json!({"nodes": nodes, "edges": edges})
}

fn open(limit: u64, defer: bool) -> EngineSession {
    let mut s = EngineSession::new();
    if defer {
        ok(s.run_value(&json!({"op": "layoutMode", "mode": "onDemand"})));
    }
    ok(s.run_value(&json!({"op": "import", "graph": graph(), "limit": limit, "scene": false})));
    s
}

fn framed(s: &mut EngineSession, request: Value, bytes: &[u8]) -> (Value, Option<Vec<u8>>) {
    let (answer, out) = s.run_framed(&request.to_string(), bytes);
    (serde_json::from_str(&answer).unwrap(), out)
}

/// What a host reads: the drawing, a search and the whole snapshot (without what only says that a layout was made).
fn reads(s: &mut EngineSession) -> Vec<Value> {
    [
        json!({"op": "scene"}),
        json!({"op": "find", "query": "f1"}),
        json!({"op": "export"}),
    ]
    .iter()
    .map(|request| {
        let mut answer = ok(s.run_value(request));
        if let Some(map) = answer.as_object_mut() {
            map.remove("laidOut");
            map.remove("layoutState");
        }
        answer
    })
    .collect()
}

fn check(limit: u64) {
    let mut laid = open(limit, false);
    let expected = reads(&mut laid);
    let mut pending = open(limit, true);
    // The export leaves the layout pending, in the answer and in the exporting session.
    let exported = ok(pending.run_value(&json!({"op": "export", "layout": "pending"})));
    assert_eq!(exported["layoutPending"], true);
    // The digest is what `digest` answers once the layout is made, and the loading session says it.
    let digest = ok(laid.run_value(&json!({"op": "digest"})))["digest"].clone();
    assert_eq!(exported["digest"], digest);
    assert_eq!(
        exported["snapshot"]["graph"]["nodes"],
        json!([]),
        "no drawing is written"
    );
    assert_eq!(
        ok(pending.run_value(&json!({"op": "layout", "compute": false})))["layoutPending"],
        true
    );
    let (answer, file) = framed(
        &mut pending,
        json!({"op": "export", "format": "binary", "layout": "pending"}),
        &[],
    );
    assert_eq!(ok(answer)["layoutPending"], true);
    let file = file.unwrap();

    let mut from_json = EngineSession::new();
    let loaded = ok(from_json
        .run_value(&json!({"op": "load", "snapshot": exported["snapshot"], "scene": false})));
    assert_eq!(loaded["layoutPending"], true, "{loaded}");
    assert_eq!(loaded["digest"], digest);
    assert_eq!(reads(&mut from_json), expected);

    let mut from_file = EngineSession::new();
    let (answer, _) = framed(
        &mut from_file,
        json!({"op": "load", "bytes": true, "scene": false}),
        &file,
    );
    assert_eq!(ok(answer)["layoutPending"], true);
    assert_eq!(reads(&mut from_file), expected);

    // The exporting session itself still lays out on first use, with the same answers.
    assert_eq!(reads(&mut pending), expected);
}

#[test]
fn a_session_loaded_from_a_pending_export_answers_as_one_laid_out_before() {
    check(40);
}

#[test]
fn the_same_holds_for_a_view_with_everything_in_it() {
    check(1000);
}

#[test]
fn a_pending_layout_with_patches_is_made_first() {
    let mut s = open(40, true);
    ok(s.run_value(&json!({"op": "patch", "patch": {"nodes": [{"id": "z", "kind": "file", "label": "z"}], "edges": []}})));
    let exported = ok(s.run_value(&json!({"op": "export", "layout": "pending"})));
    assert!(exported.get("layoutPending").is_none(), "{exported}");
    assert_eq!(exported["laidOut"], true);
    assert_eq!(
        ok(s.run_value(&json!({"op": "layout", "compute": false})))["layoutPending"],
        false
    );
}

#[test]
fn refusals() {
    let mut s = open(40, true);
    assert_eq!(
        s.run_value(&json!({"op": "export", "layout": "now"}))["ok"],
        false
    );
    assert_eq!(
        s.run_value(&json!({"op": "export", "layout": "pending", "omitSource": true}))["ok"],
        false
    );
}

/// A snapshot with its layout pending holds no drawing: only a session's `load` rebuilds it, a stateless request refuses it by name.
#[test]
fn a_stateless_request_refuses_a_pending_snapshot() {
    let mut s = open(40, true);
    let exported = ok(s.run_value(&json!({"op": "export", "layout": "pending"})));
    for request in [
        json!({"op": "scene", "snapshot": exported["snapshot"]}),
        json!({"op": "patch", "snapshot": exported["snapshot"], "patch": {"nodes": [], "edges": []}, "expectedRevision": 0, "expectedLayoutVersion": 0}),
        json!({"op": "digest", "snapshot": exported["snapshot"]}),
    ] {
        let answer: Value =
            serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap();
        assert_eq!(answer["ok"], false, "{answer}");
        assert_eq!(answer["error"], "layoutPending", "{answer}");
    }
}

/// `load` answers the import the snapshot was made by (its options, view limit and node count), for a host that checks them.
#[test]
fn load_answers_the_import_the_snapshot_was_made_by() {
    let mut s = open(40, true);
    let exported = ok(s.run_value(&json!({"op": "export", "layout": "pending"})));
    let mut loaded = EngineSession::new();
    let answer =
        ok(loaded
            .run_value(&json!({"op": "load", "snapshot": exported["snapshot"], "scene": false})));
    assert_eq!(answer["limit"], 40);
    assert_eq!(answer["nodes"], 80);
    assert!(answer["options"].is_object(), "{answer}");
    // A laid-out, unbounded snapshot does not know its limit.
    let mut laid = open(1000, false);
    let whole = ok(laid.run_value(&json!({"op": "export"})));
    let answer =
        ok(loaded.run_value(&json!({"op": "load", "snapshot": whole["snapshot"], "scene": false})));
    assert!(answer["limit"].is_null(), "{answer}");
}
