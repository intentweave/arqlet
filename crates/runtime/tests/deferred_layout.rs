//! #294: deferred layout (provisional, ADR 0029 addendum). A patch with `layout: "defer"` (or a session in the mode
//! `onDemand`) changes the source graph, the revision and the change log at once and leaves the layout for the next request
//! that needs the drawing; several deferred patches are laid out once. The source graph is the one step-by-step patches give;
//! the layout is the one the coalesced patch gives.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], true, "{answer}");
    answer
}

/// Twelve containers of six children each in an organic view (the incremental patch's usual fixture), a ring in each.
fn view() -> Value {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for c in 0..12 {
        nodes.push(json!({"id": format!("c{c}"), "kind": "group", "label": format!("c{c}")}));
        for f in 0..6 {
            nodes.push(json!({"id": format!("c{c}f{f}"), "kind": "file", "label": format!("f{f}"), "parentId": format!("c{c}")}));
            edges.push(json!({"id": format!("in{c}-{f}"), "kind": "calls", "source": format!("c{c}f{f}"), "target": format!("c{c}f{}", (f + 1) % 6)}));
        }
        edges.push(json!({"id": format!("x{c}"), "kind": "calls", "source": format!("c{c}f0"), "target": format!("c{}f1", (c + 1) % 12)}));
    }
    json!({"nodes": nodes, "edges": edges, "defaultStrategy": "organic"})
}

fn session() -> EngineSession {
    let mut s = EngineSession::new();
    ok(
        s.run_value(&json!({"op": "import", "graph": view(), "limit": 1000,
        "options": {"incrementalPatch": true}, "scene": false})),
    );
    s
}

/// A new file in container `c` with an edge to one of its files.
fn add(tag: &str, c: usize) -> Value {
    json!({"nodes": [{"id": format!("n{tag}"), "kind": "file", "label": tag, "parentId": format!("c{c}")}],
        "edges": [{"id": format!("ne{tag}"), "kind": "calls", "source": format!("n{tag}"), "target": format!("c{c}f2")}]})
}

fn patch(s: &mut EngineSession, p: Value, extra: Value) -> Value {
    let mut r = json!({"op": "patch", "patch": p});
    for (k, v) in extra.as_object().unwrap() {
        r[k] = v.clone();
    }
    s.run_value(&r)
}

fn defer(s: &mut EngineSession, p: Value) -> Value {
    ok(patch(s, p, json!({"layout": "defer"})))
}

fn export(s: &mut EngineSession) -> Value {
    s.run_value(&json!({"op": "export"}))["snapshot"].clone()
}

fn diagnostics(snapshot: &Value) -> Vec<String> {
    snapshot["layoutDiagnostics"]
        .as_array()
        .map(|a| a.iter().map(|d| d.as_str().unwrap().to_string()).collect())
        .unwrap_or_default()
}

fn source_of(snapshot: &Value) -> String {
    snapshot["sourceGraph"].to_string()
}

#[test]
fn a_deferred_patch_answers_at_once_and_makes_no_layout() {
    let mut s = session();
    let before = export(&mut s);
    let answer = defer(&mut s, add("1", 3));
    assert_eq!(answer["layoutPending"], true);
    assert_eq!(answer["revision"], before["revision"].as_u64().unwrap() + 1);
    assert_eq!(answer["layoutVersion"], before["layoutVersion"]);
    assert_eq!(answer["layoutRevision"], before["revision"]);
    assert_eq!(answer["pendingPatches"], 1);
    assert!(
        answer.get("scene").is_none(),
        "no scene is given for an older layout"
    );
    assert_eq!(answer["sequence"], 1);
    // The source graph has it, so a structure query sees it, and nothing laid out yet.
    let status = ok(s.run_value(&json!({"op": "layout", "compute": false})));
    assert_eq!(status["layoutPending"], true);
    assert!(status.get("scene").is_none());
    assert_eq!(status["layoutVersion"], before["layoutVersion"]);
}

#[test]
fn a_patch_without_the_option_answers_as_it_always_did() {
    let mut s = session();
    let answer = ok(patch(&mut s, add("1", 3), json!({})));
    let mut keys: Vec<&str> = answer
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "collapsedIds",
            "layoutVersion",
            "ok",
            "revision",
            "scene",
            "sequence"
        ]
    );
    let status = ok(s.run_value(&json!({"op": "layout", "compute": false})));
    assert_eq!(status["layoutPending"], false);
}

#[test]
fn one_deferred_patch_then_a_scene_is_the_plain_patch() {
    let mut deferred = session();
    let mut plain = session();
    defer(&mut deferred, add("1", 3));
    let scene = ok(deferred.run_value(&json!({"op": "scene"})));
    assert!(scene["scene"].is_object());
    ok(patch(&mut plain, add("1", 3), json!({"scene": false})));
    assert_eq!(
        export(&mut deferred).to_string(),
        export(&mut plain).to_string()
    );
}

#[test]
fn several_deferred_patches_are_one_layout_and_the_source_is_the_step_by_step_one() {
    let mut deferred = session();
    let mut steps = session();
    let start = export(&mut deferred);
    for (i, c) in [(1, 3), (2, 5), (3, 3)] {
        let answer = defer(&mut deferred, add(&i.to_string(), c));
        assert_eq!(answer["layoutVersion"], start["layoutVersion"]);
        assert_eq!(answer["pendingPatches"], i);
        ok(patch(
            &mut steps,
            add(&i.to_string(), c),
            json!({"scene": false}),
        ));
    }
    // A removal and an edge removal in the same stretch.
    defer(
        &mut deferred,
        json!({"removeNodes": ["c7f5"], "removeEdges": ["x2"]}),
    );
    ok(patch(
        &mut steps,
        json!({"removeNodes": ["c7f5"], "removeEdges": ["x2"]}),
        json!({"scene": false}),
    ));
    let laid = ok(deferred.run_value(&json!({"op": "layout"})));
    assert_eq!(laid["layoutPending"], false);
    assert_eq!(laid["laidOut"], true);
    assert_eq!(laid["coalescedPatches"], 4);
    assert!(laid["scene"].is_object());
    // One layout for the four patches, the revisions of four.
    assert_eq!(laid["revision"], start["revision"].as_u64().unwrap() + 4);
    assert_eq!(
        laid["layoutVersion"],
        start["layoutVersion"].as_u64().unwrap() + 1
    );
    let (a, b) = (export(&mut deferred), export(&mut steps));
    assert_eq!(
        source_of(&a),
        source_of(&b),
        "the source graph is the step-by-step one"
    );
    assert_eq!(a["revision"], b["revision"]);
    assert_eq!(
        b["layoutVersion"],
        start["layoutVersion"].as_u64().unwrap() + 4
    );
    assert_eq!(a["baseRevision"], start["revision"]);
    // The coalesced change was small: the local path ran, once.
    let notes = diagnostics(&a);
    assert_eq!(
        notes
            .iter()
            .filter(|d| d.starts_with("incrementalPatch"))
            .count(),
        1,
        "{notes:?}"
    );
    assert!(
        notes.iter().any(|d| d == "incrementalPatch: local"),
        "{notes:?}"
    );
    // The view holds every node the graph has.
    let shown: Vec<&str> = a["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap())
        .collect();
    for id in ["n1", "n2", "n3"] {
        assert!(shown.contains(&id), "{id}");
    }
    assert!(!shown.contains(&"c7f5"));
    assert_eq!(a["geometryIssues"].as_array().map_or(0, Vec::len), 0);
}

#[test]
fn a_large_coalesced_change_is_laid_out_from_the_start() {
    let mut s = session();
    // Each patch is small, together they pass the share limit of the local path.
    for i in 0..30 {
        defer(&mut s, add(&format!("b{i}"), i % 12));
    }
    ok(s.run_value(&json!({"op": "layout", "scene": false})));
    let notes = diagnostics(&export(&mut s));
    assert!(
        notes
            .iter()
            .any(|d| d.starts_with("incrementalPatch: full layout")),
        "{notes:?}"
    );
}

#[test]
fn an_id_removed_and_added_again_across_deferred_patches() {
    let mut deferred = session();
    let mut steps = session();
    let remove = json!({"removeNodes": ["c4f3"]});
    let again = json!({"nodes": [{"id": "c4f3", "kind": "file", "label": "again", "parentId": "c4"}],
        "edges": [{"id": "re", "kind": "calls", "source": "c4f3", "target": "c4f1"}]});
    for p in [remove, again] {
        defer(&mut deferred, p.clone());
        ok(patch(&mut steps, p, json!({"scene": false})));
    }
    ok(deferred.run_value(&json!({"op": "layout", "scene": false})));
    assert_eq!(
        source_of(&export(&mut deferred)),
        source_of(&export(&mut steps))
    );
}

#[test]
fn stale_expectations_keep_their_meaning() {
    let mut s = session();
    let start = export(&mut s);
    let (r, l) = (
        start["revision"].as_u64().unwrap(),
        start["layoutVersion"].as_u64().unwrap(),
    );
    let answer = defer(&mut s, add("1", 3));
    // A deferred patch against an older revision is refused, and nothing changes.
    let stale = patch(
        &mut s,
        add("2", 4),
        json!({"layout": "defer", "expectedRevision": r}),
    );
    assert_eq!(stale["ok"], false);
    assert_eq!(stale["error"], "Stale edit revision");
    let status = ok(s.run_value(&json!({"op": "layout", "compute": false})));
    assert_eq!(status["pendingPatches"], 1);
    assert_eq!(status["revision"], answer["revision"]);
    // A view request with the versions the host was told (the revision of the graph, the layout version of the drawing
    // before) makes the layout; one with the drawing's revision is stale.
    let old = s.run_value(
        &json!({"op": "toggle", "nodeId": "c1", "expectedRevision": r, "expectedLayoutVersion": l}),
    );
    assert_eq!(old["ok"], false);
    assert_eq!(old["error"], "Stale edit revision");
    assert_eq!(
        ok(s.run_value(&json!({"op": "layout", "compute": false})))["layoutPending"],
        true
    );
    let toggled = ok(s.run_value(&json!({"op": "toggle", "nodeId": "c1", "expectedRevision": r + 1, "expectedLayoutVersion": l})));
    assert!(toggled.get("layoutPending").is_none());
    assert!(toggled["scene"].is_object());
    assert_eq!(
        toggled["layoutVersion"],
        l + 2,
        "the layout, then the toggle"
    );
    assert_eq!(toggled["revision"], r + 1);
    // The versions of the answer to the deferred patch are now stale for a patch.
    let late = patch(
        &mut s,
        add("3", 5),
        json!({"expectedRevision": r + 1, "expectedLayoutVersion": l}),
    );
    assert_eq!(late["error"], "Stale edit revision");
    // A layout request with an old expectation is refused while pending, too.
    defer(&mut s, add("4", 6));
    let refused = s.run_value(&json!({"op": "layout", "expectedRevision": r}));
    assert_eq!(refused["ok"], false);
}

#[test]
fn view_operations_make_the_layout_and_structure_operations_do_not() {
    let structure = [
        json!({"op": "memory"}),
        json!({"op": "changesSince", "sequence": 0}),
        json!({"op": "content"}),
        json!({"op": "payload", "set": {"nodes": {"c1": {"k": 1}}}}),
        json!({"op": "estimate", "request": {"op": "toggle", "nodeId": "c1"}}),
        json!({"op": "layoutMode"}),
        json!({"op": "layout", "compute": false}),
        json!({"op": "release", "parts": ["columns"]}),
    ];
    for request in structure {
        let mut s = session();
        defer(&mut s, add("1", 3));
        let answer = s.run_value(&request);
        assert_eq!(answer["ok"], true, "{request}: {answer}");
        let status = s.run_value(&json!({"op": "layout", "compute": false}));
        assert_eq!(status["layoutPending"], true, "{request} made the layout");
    }
    let view = [
        json!({"op": "scene"}),
        json!({"op": "columns"}),
        json!({"op": "export"}),
        json!({"op": "keep"}),
        json!({"op": "toggle", "nodeId": "c1"}),
        json!({"op": "reveal", "nodeIds": ["c1f1"]}),
        json!({"op": "direction", "nodeId": "c2", "direction": "tb"}),
        json!({"op": "refine"}),
        json!({"op": "find", "query": "n1"}),
        json!({"op": "details", "nodeId": "n1"}),
        json!({"op": "trace", "from": "c3f2", "to": "c3f3"}),
        json!({"op": "intent"}),
    ];
    for request in view {
        let mut s = session();
        defer(&mut s, add("1", 3));
        let answer = s.run_value(&request);
        assert_eq!(answer["ok"], true, "{request}: {answer}");
        let status = s.run_value(&json!({"op": "layout", "compute": false}));
        assert_eq!(
            status["layoutPending"], false,
            "{request} did not make the layout"
        );
        assert!(status["layoutVersion"].as_u64().unwrap() >= 1, "{request}");
    }
}

#[test]
fn a_view_request_sees_the_new_node() {
    let mut s = session();
    defer(&mut s, add("1", 3));
    let found = ok(s.run_value(&json!({"op": "find", "query": "n1"})));
    assert!(found.to_string().contains("\"n1\""), "{found}");
}

#[test]
fn estimate_and_memory_say_that_the_layout_is_pending() {
    let mut s = session();
    defer(&mut s, add("1", 3));
    defer(&mut s, add("2", 4));
    let memory = ok(s.run_value(&json!({"op": "memory"})));
    assert_eq!(memory["layoutPending"], true);
    assert_eq!(memory["pendingPatches"], 2);
    assert!(memory["parts"]["pendingLayout"].as_u64().unwrap() > 0);
    let total: u64 = memory["parts"]
        .as_object()
        .unwrap()
        .values()
        .filter_map(Value::as_u64)
        .sum();
    assert_eq!(memory["total"], total);
    let estimate =
        ok(s.run_value(&json!({"op": "estimate", "request": {"op": "toggle", "nodeId": "c1"}})));
    assert_eq!(estimate["layoutPending"], true);
    s.run_value(&json!({"op": "scene"}));
    let memory = ok(s.run_value(&json!({"op": "memory"})));
    assert!(memory.get("layoutPending").is_none());
    assert!(memory["parts"].get("pendingLayout").is_none());
}

#[test]
fn a_refused_patch_changes_nothing_while_pending() {
    let mut s = session();
    defer(&mut s, add("1", 3));
    let before = ok(s.run_value(&json!({"op": "layout", "compute": false})));
    for bad in [
        json!({"removeNodes": ["nope"]}),
        json!({"nodes": [{"id": "n1", "kind": "file", "label": "again", "parentId": "c3"}]}),
        json!({"edges": [{"id": "z", "kind": "calls", "source": "ghost", "target": "c3f2"}]}),
    ] {
        let refused = patch(&mut s, bad, json!({"layout": "defer"}));
        assert_eq!(refused["ok"], false, "{refused}");
        let after = ok(s.run_value(&json!({"op": "layout", "compute": false})));
        assert_eq!(after, before);
    }
    // A refused patch on a session with nothing pending leaves it so.
    let mut fresh = session();
    let refused = patch(
        &mut fresh,
        json!({"removeNodes": ["nope"]}),
        json!({"layout": "defer"}),
    );
    assert_eq!(refused["ok"], false);
    assert_eq!(
        ok(fresh.run_value(&json!({"op": "layout", "compute": false})))["layoutPending"],
        false
    );
    // The log has the one patch that was accepted.
    let log = ok(s.run_value(&json!({"op": "changesSince", "sequence": 0})));
    assert_eq!(log["changes"].as_array().unwrap().len(), 1);
}

#[test]
fn a_patch_without_the_option_finishes_the_pending_layout_for_all() {
    let mut s = session();
    let start = export(&mut s);
    defer(&mut s, add("1", 3));
    defer(&mut s, add("2", 4));
    let answer = ok(patch(&mut s, add("3", 5), json!({})));
    assert!(answer.get("layoutPending").is_none());
    assert!(answer["scene"].is_object());
    assert_eq!(
        answer["layoutVersion"],
        start["layoutVersion"].as_u64().unwrap() + 1
    );
    assert_eq!(answer["revision"], start["revision"].as_u64().unwrap() + 3);
}

#[test]
fn the_session_mode_defers_and_now_overrides_it() {
    let mut s = session();
    let mode = ok(s.run_value(&json!({"op": "layoutMode", "mode": "onDemand"})));
    assert_eq!(mode["layoutMode"], "onDemand");
    let answer = ok(patch(&mut s, add("1", 3), json!({})));
    assert_eq!(answer["layoutPending"], true);
    let now = ok(patch(&mut s, add("2", 4), json!({"layout": "now"})));
    assert!(now.get("layoutPending").is_none());
    assert!(now["scene"].is_object());
    assert_eq!(
        s.run_value(&json!({"op": "layoutMode", "mode": "x"}))["ok"],
        false
    );
    ok(s.run_value(&json!({"op": "layoutMode", "mode": "immediate"})));
    assert!(ok(patch(&mut s, add("3", 5), json!({})))
        .get("layoutPending")
        .is_none());
    assert_eq!(
        patch(&mut s, add("4", 5), json!({"layout": "later"}))["ok"],
        false
    );
}

#[test]
fn change_defers_and_a_refused_payload_puts_everything_back() {
    let mut s = session();
    let answer = ok(s.run_value(
        &json!({"op": "change", "layout": "defer", "patch": add("1", 3),
        "payload": {"set": {"nodes": {"n1": {"k": 1}}}}}),
    ));
    assert_eq!(answer["layoutPending"], true);
    assert!(answer.get("scene").is_none());
    assert_eq!(answer["sequence"], 1);
    let before = ok(s.run_value(&json!({"op": "layout", "compute": false})));
    // A payload that names a stale content revision is refused with the patch of the same change.
    let refused = s.run_value(
        &json!({"op": "change", "layout": "defer", "patch": add("2", 4),
        "payload": {"set": {"nodes": {"c1": {"k": 1}}}, "expectedContentRevision": 999}}),
    );
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(
        ok(s.run_value(&json!({"op": "layout", "compute": false}))),
        before
    );
    let source = source_of(&export(&mut s));
    assert!(source.contains("\"n1\"") && !source.contains("\"n2\""));
    // The same on a session with nothing pending: it stays so.
    let mut fresh = session();
    let refused = fresh.run_value(
        &json!({"op": "change", "layout": "defer", "patch": add("2", 4),
        "payload": {"set": {"nodes": {"c1": {"k": 1}}}, "expectedContentRevision": 999}}),
    );
    assert_eq!(refused["ok"], false);
    assert_eq!(
        ok(fresh.run_value(&json!({"op": "layout", "compute": false})))["layoutPending"],
        false
    );
}

#[test]
fn diff_applies_with_deferral_and_compares_against_the_pending_graph() {
    let mut s = session();
    let mut next = view();
    next["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "d1", "kind": "file", "label": "d1", "parentId": "c2"}));
    next["edges"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "de1", "kind": "calls", "source": "d1", "target": "c2f1"}));
    let answer =
        ok(s.run_value(&json!({"op": "diff", "graph": next, "apply": true, "layout": "defer"})));
    assert_eq!(answer["applied"], true);
    assert_eq!(answer["layoutPending"], true);
    assert!(answer.get("scene").is_none());
    // The diff against the same revision finds nothing: the source graph is current without a layout.
    let again = ok(s.run_value(&json!({"op": "diff", "graph": next})));
    assert_eq!(again["empty"], true, "{again}");
    assert_eq!(
        ok(s.run_value(&json!({"op": "layout", "compute": false})))["layoutPending"],
        true
    );
    // A second revision on top of the pending one.
    next["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "d2", "kind": "file", "label": "d2", "parentId": "c5"}));
    let second =
        ok(s.run_value(&json!({"op": "diff", "graph": next, "apply": true, "layout": "defer"})));
    assert_eq!(second["pendingPatches"], 2);
    ok(s.run_value(&json!({"op": "layout", "scene": false})));
    let source = source_of(&export(&mut s));
    assert!(source.contains("\"d1\"") && source.contains("\"d2\""));
    // Without the option a diff lays out as before.
    let mut plain = session();
    let answer = ok(plain.run_value(&json!({"op": "diff", "graph": next, "apply": true})));
    assert!(answer.get("layoutPending").is_none());
    assert!(answer["scene"].is_object());
}

#[test]
fn a_replica_defers_the_same_way_and_arrives_at_the_same_drawing() {
    let mut primary = session();
    let mut replica = session();
    for (i, c) in [(1, 3), (2, 8), (3, 3)] {
        defer(&mut primary, add(&i.to_string(), c));
    }
    ok(primary.run_value(&json!({"op": "payload", "set": {"nodes": {"n2": {"k": 2}}}})));
    let log = ok(primary.run_value(&json!({"op": "changesSince", "sequence": 0})));
    for group in log["changes"].as_array().unwrap() {
        let change = group;
        if let Some(p) = change.get("patch") {
            let answer = ok(patch(&mut replica, p.clone(), json!({"layout": "defer"})));
            assert_eq!(answer["layoutPending"], true);
        } else {
            let mut r = change["payload"].clone();
            r["op"] = json!("payload");
            ok(replica.run_value(&r));
        }
    }
    ok(primary.run_value(&json!({"op": "layout", "scene": false})));
    ok(replica.run_value(&json!({"op": "layout", "scene": false})));
    assert_eq!(
        export(&mut primary).to_string(),
        export(&mut replica).to_string()
    );
}

#[test]
fn kept_snapshots_and_recall_across_a_deferred_change() {
    let mut s = session();
    let mark = ok(s.run_value(&json!({"op": "keep"})))["mark"].clone();
    defer(&mut s, add("1", 3));
    // The graph changed since the mark, as with any patch: the recall is refused, and nothing is laid out for it.
    let recalled = s.run_value(&json!({"op": "recall", "mark": mark}));
    assert_eq!(recalled["ok"], false);
    assert_eq!(recalled["changed"], true);
    assert_eq!(
        ok(s.run_value(&json!({"op": "layout", "compute": false})))["layoutPending"],
        true
    );
    // A keep makes the layout first, so a mark never holds a drawing of an older graph.
    let kept = ok(s.run_value(&json!({"op": "keep"})));
    let status = ok(s.run_value(&json!({"op": "layout", "compute": false})));
    assert_eq!(status["layoutPending"], false);
    let moved = ok(s.run_value(&json!({"op": "toggle", "nodeId": "c1", "scene": false})));
    let back = ok(s.run_value(&json!({"op": "recall", "mark": kept["mark"], "scene": false})));
    assert_eq!(back["revision"], moved["revision"]);
    assert_eq!(back["collapsedIds"], status["collapsedIds"]);
}

#[test]
fn a_load_and_an_import_drop_what_is_pending() {
    let mut s = session();
    defer(&mut s, add("1", 3));
    let snapshot = {
        let mut other = session();
        export(&mut other)
    };
    ok(s.run_value(&json!({"op": "load", "snapshot": snapshot, "scene": false})));
    assert_eq!(
        ok(s.run_value(&json!({"op": "layout", "compute": false})))["layoutPending"],
        false
    );
    defer(&mut s, add("1", 3));
    ok(s.run_value(&json!({"op": "import", "graph": view(), "limit": 1000, "scene": false})));
    assert_eq!(
        ok(s.run_value(&json!({"op": "layout", "compute": false})))["layoutPending"],
        false
    );
}

#[test]
fn a_patch_that_moves_nothing_runs_at_once_even_when_deferred() {
    let mut s = session();
    let answer = ok(patch(
        &mut s,
        json!({"omittedUnresolvedEdges": 4}),
        json!({"layout": "defer", "scene": false}),
    ));
    assert!(answer.get("layoutPending").is_none(), "{answer}");
    // Pending already, it is deferred with the rest and the count is there when the layout is made.
    defer(&mut s, add("1", 3));
    defer(&mut s, json!({"omittedUnresolvedEdges": 7}));
    ok(s.run_value(&json!({"op": "layout", "scene": false})));
    assert_eq!(export(&mut s)["omittedUnresolvedEdges"], 7);
}

#[test]
fn the_phases_of_the_session_are_deterministic() {
    let run = || {
        let mut s = session();
        for (i, c) in [(1, 3), (2, 8), (3, 3)] {
            defer(&mut s, add(&i.to_string(), c));
        }
        ok(s.run_value(&json!({"op": "layout", "scene": false})));
        export(&mut s).to_string()
    };
    assert_eq!(run(), run());
}

#[test]
fn a_read_that_makes_the_layout_says_what_the_state_is_and_the_next_change_is_not_stale() {
    let mut s = session();
    let start = export(&mut s);
    let (r, l) = (
        start["revision"].as_u64().unwrap(),
        start["layoutVersion"].as_u64().unwrap(),
    );
    let deferred = defer(&mut s, add("1", 3));
    assert_eq!(deferred["revision"], r + 1);
    for request in [
        json!({"op": "find", "query": "n1"}),
        json!({"op": "keep"}),
        json!({"op": "export"}),
        json!({"op": "columns"}),
    ] {
        let mut s = session();
        defer(&mut s, add("1", 3));
        let answer = ok(s.run_value(&request));
        assert_eq!(answer["laidOut"], true, "{request}");
        assert_eq!(answer["layoutState"]["revision"], r + 1, "{request}");
        assert_eq!(answer["layoutState"]["layoutVersion"], l + 1, "{request}");
        assert!(answer.get("layoutPending").is_none());
        // The host's next change names the state this says.
        let toggled = ok(s.run_value(&json!({"op": "toggle", "nodeId": "c1",
            "expectedRevision": answer["layoutState"]["revision"],
            "expectedLayoutVersion": answer["layoutState"]["layoutVersion"]})));
        assert_eq!(toggled["layoutVersion"], l + 2);
        assert!(toggled.get("layoutState").is_none());
    }
    // The real sequence: deferred patch, a read, then a change with the versions of the deferred answer is refused only
    // because the read made the layout; with the read's state it goes through (above). Without a layout pending nothing is added.
    assert_eq!(
        ok(s.run_value(&json!({"op": "find", "query": "n1"})))["laidOut"],
        true
    );
    let plain = ok(s.run_value(&json!({"op": "find", "query": "n1"})));
    assert!(plain.get("laidOut").is_none());
    assert!(plain.get("layoutState").is_none());
    let _ = (r, l);
}

#[test]
fn a_view_request_that_is_refused_makes_no_layout() {
    let mut s = session();
    defer(&mut s, add("1", 3));
    let before = ok(s.run_value(&json!({"op": "layout", "compute": false})));
    for bad in [
        json!({"op": "toggle", "nodeId": "nope"}),
        json!({"op": "direction", "nodeId": "c2", "direction": "sideways"}),
        json!({"op": "reveal", "nodeIds": ["ghost"]}),
    ] {
        let refused = s.run_value(&bad);
        assert_eq!(refused["ok"], false, "{bad}: {refused}");
        assert_eq!(
            ok(s.run_value(&json!({"op": "layout", "compute": false}))),
            before,
            "{bad}"
        );
    }
    // A request with stale expectations does not make it either.
    let stale = s.run_value(&json!({"op": "toggle", "nodeId": "c1", "expectedRevision": 0}));
    assert_eq!(stale["ok"], false);
    assert_eq!(
        ok(s.run_value(&json!({"op": "layout", "compute": false}))),
        before
    );
    // And the session still lays out for a good one.
    ok(s.run_value(&json!({"op": "toggle", "nodeId": "c1", "scene": false})));
    assert_eq!(
        ok(s.run_value(&json!({"op": "layout", "compute": false})))["layoutPending"],
        false
    );
}

#[test]
fn the_snapshot_accessor_never_gives_a_hybrid() {
    let mut s = session();
    let start = export(&mut s);
    defer(&mut s, add("1", 3));
    assert!(s.layout_pending());
    let snapshot = s.snapshot().unwrap();
    assert_eq!(snapshot.revision, start["revision"].as_u64().unwrap() + 1);
    assert_eq!(
        snapshot.layout_version,
        start["layoutVersion"].as_u64().unwrap() + 1
    );
    assert!(
        snapshot.graph.nodes.iter().any(|n| n.id == "n1"),
        "the drawing has the new node"
    );
    assert!(!s.layout_pending());
}

#[test]
fn the_option_is_checked_on_every_request_that_reads_it() {
    let mut s = session();
    let bad = s.run_value(&json!({"op": "diff", "graph": view(), "layout": "later"}));
    assert_eq!(bad["ok"], false);
    ok(s.run_value(&json!({"op": "diff", "graph": view(), "layout": "defer"})));
    // Through dispatch there is nothing to defer in: refused, not ignored.
    for request in [
        json!({"op": "diff", "graph": view(), "snapshot": export(&mut s), "layout": "defer"}),
        json!({"op": "patch", "snapshot": export(&mut s), "patch": add("1", 3), "layout": "defer",
            "expectedRevision": 0, "expectedLayoutVersion": 0}),
    ] {
        let answer: Value =
            serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap();
        assert_eq!(answer["ok"], false, "{answer}");
        assert!(
            answer["error"]
                .as_str()
                .unwrap()
                .contains("resident session"),
            "{answer}"
        );
    }
    let now: Value = serde_json::from_str(&arqlet_runtime::dispatch(
        &json!({"op": "patch", "snapshot": export(&mut s), "patch": add("1", 3), "layout": "now",
            "expectedRevision": 0, "expectedLayoutVersion": 0})
        .to_string(),
    ))
    .unwrap();
    assert_eq!(now["ok"], true, "{now}");
    // A session patch that needs no layout and says "defer" is answered by the plain path, which is not given the option.
    let quick = patch(
        &mut s,
        json!({"omittedUnresolvedEdges": 2}),
        json!({"layout": "defer", "scene": false}),
    );
    assert_eq!(quick["ok"], true, "{quick}");
}

/// #292 patches: a node relabelled and moved to another container, an edge given another target.
fn changes() -> Value {
    json!({"changeNodes": [{"id": "c3f1", "label": "renamed"}, {"id": "c4f2", "parentId": "c6"}],
        "changeEdges": [{"id": "in3-0", "target": "c3f3"}]})
}

#[test]
fn one_deferred_change_patch_then_a_scene_is_the_plain_patch() {
    let mut deferred = session();
    let mut plain = session();
    let answer = defer(&mut deferred, changes());
    assert_eq!(answer["layoutPending"], true);
    ok(deferred.run_value(&json!({"op": "scene"})));
    ok(patch(&mut plain, changes(), json!({"scene": false})));
    assert_eq!(
        export(&mut deferred).to_string(),
        export(&mut plain).to_string()
    );
    let source = export(&mut deferred)["sourceGraph"].clone();
    let node = |id: &str| {
        source["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(node("c3f1")["label"], "renamed");
    assert_eq!(node("c4f2")["parentId"], "c6");
}

#[test]
fn a_node_moved_across_a_deferred_stretch_forgets_its_pin_and_the_source_is_the_step_by_step_one() {
    let mut deferred = session();
    let mut steps = session();
    for s in [&mut deferred, &mut steps] {
        ok(s.run_value(&json!({"op": "pin", "nodeId": "c4f2", "position": {"x": 10.0, "y": 10.0}, "scene": false})));
    }
    let stretch = [
        add("1", 3),
        json!({"changeNodes": [{"id": "c4f2", "parentId": "c6"}]}),
        json!({"changeNodes": [{"id": "c0f1", "label": "other"}], "removeNodes": ["c9f5"]}),
    ];
    for p in stretch {
        defer(&mut deferred, p.clone());
        ok(patch(&mut steps, p, json!({"scene": false})));
    }
    ok(deferred.run_value(&json!({"op": "layout", "scene": false})));
    let (a, b) = (export(&mut deferred), export(&mut steps));
    assert_eq!(source_of(&a), source_of(&b));
    assert_eq!(a["revision"], b["revision"]);
    // The pin of the moved node is gone in both, and it is drawn in its new container.
    for snapshot in [&a, &b] {
        assert!(
            snapshot["options"]["pins"].get("c4f2").is_none(),
            "{}",
            snapshot["options"]["pins"]
        );
        let node = snapshot["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == "c4f2")
            .unwrap();
        assert_eq!(node["parentId"], "c6");
    }
    assert_eq!(a["geometryIssues"].as_array().map_or(0, Vec::len), 0);
    // A node moved and removed afterwards leaves nothing pending behind.
    let mut s = session();
    defer(
        &mut s,
        json!({"changeNodes": [{"id": "c4f2", "parentId": "c6"}]}),
    );
    defer(&mut s, json!({"removeNodes": ["c4f2"]}));
    ok(s.run_value(&json!({"op": "layout", "scene": false})));
    assert!(!source_of(&export(&mut s)).contains("\"c4f2\""));
}

#[test]
fn re_ended_edges_count_in_the_share_across_a_deferred_stretch() {
    // 84 edges: twelve re-ended ones are 14 % (the local path), twenty-four are 29 % (laid out in full).
    let re_end = |from: usize| -> Value {
        let list: Vec<Value> = (0..12)
            .map(|c| json!({"id": format!("in{c}-{from}"), "target": format!("c{c}f{}", from + 3)}))
            .collect();
        json!({"changeEdges": list})
    };
    let mut one = session();
    defer(&mut one, re_end(0));
    ok(one.run_value(&json!({"op": "layout", "scene": false})));
    let notes = diagnostics(&export(&mut one));
    assert!(
        !notes
            .iter()
            .any(|d| d.starts_with("incrementalPatch: full layout: the patch changes")),
        "{notes:?}"
    );
    let mut two = session();
    defer(&mut two, re_end(0));
    defer(&mut two, re_end(1));
    ok(two.run_value(&json!({"op": "layout", "scene": false})));
    let notes = diagnostics(&export(&mut two));
    assert!(
        notes
            .iter()
            .any(|d| d.contains("the patch changes 24 of 84 edges")),
        "{notes:?}"
    );
    // The same two patches one by one: each is small, each takes the local path, the pending set did the counting.
    let mut steps = session();
    ok(patch(&mut steps, re_end(0), json!({"scene": false})));
    ok(patch(&mut steps, re_end(1), json!({"scene": false})));
    assert_eq!(source_of(&export(&mut two)), source_of(&export(&mut steps)));
}
