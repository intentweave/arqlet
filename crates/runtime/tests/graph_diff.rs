//! #277: the operation `diff` (provisional). A new revision of the source graph (and the properties) is compared with the
//! session's by id; the answer is the patch, and with `apply` it is applied as a change. Applying the diff must give the
//! snapshot that applying the same changes by hand gives, byte for byte, and the source graph of an import of the revision
//! (as a set of nodes and edges).
use arqlet_runtime::dispatch;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], true, "{answer}");
    answer
}

/// Three packages of five functions, a chain inside each and edges between the packages.
fn revision() -> Value {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for p in 0..3 {
        nodes.push(json!({"id": format!("p{p}"), "kind": "package", "label": format!("p{p}")}));
        for f in 0..5 {
            nodes.push(json!({"id": format!("p{p}/f{f}"), "kind": "fn", "label": format!("f{f}"), "parentId": format!("p{p}")}));
            if f > 0 {
                edges.push(json!({"id": format!("e{p}.{f}"), "kind": "calls", "source": format!("p{p}/f{}", f - 1), "target": format!("p{p}/f{f}")}));
            }
        }
    }
    for p in 0..3 {
        edges.push(json!({"id": format!("x{p}"), "kind": "uses", "source": format!("p{p}/f4"), "target": format!("p{}/f0", (p + 1) % 3)}));
    }
    json!({"nodes": nodes, "edges": edges})
}

fn session(graph: &Value) -> EngineSession {
    let mut s = EngineSession::new();
    ok(s.run_value(&json!({"op": "import", "graph": graph, "limit": 1000, "scene": false})));
    s
}

fn export(s: &mut EngineSession) -> String {
    s.run_value(&json!({"op": "export"}))["snapshot"].to_string()
}

fn node_of(graph: &Value, id: &str) -> usize {
    graph["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .position(|n| n["id"] == id)
        .unwrap()
}

fn nodes_mut(graph: &mut Value) -> &mut Vec<Value> {
    graph["nodes"].as_array_mut().unwrap()
}

fn edges_mut(graph: &mut Value) -> &mut Vec<Value> {
    graph["edges"].as_array_mut().unwrap()
}

/// The nodes and edges of a session's source graph, sorted by id (the diff keeps the earlier order, an import the new one).
fn source_set(s: &mut EngineSession) -> (Vec<String>, Vec<String>) {
    let snapshot = s.run_value(&json!({"op": "export"}))["snapshot"].clone();
    let source = &snapshot["sourceGraph"];
    let mut nodes: Vec<String> = source["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n.to_string())
        .collect();
    let mut edges: Vec<String> = source["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n.to_string())
        .collect();
    nodes.sort();
    edges.sort();
    (nodes, edges)
}

/// The diff applied to a session, a session that applies `hand` instead, and an import of the revision: the patch is the
/// hand patch, the snapshots are the same bytes, and the source graph is the revision's.
fn check(before: &Value, after: &Value, hand: Value) -> Value {
    let mut diffed = session(before);
    let mut by_hand = session(before);
    let answer =
        ok(diffed.run_value(&json!({"op": "diff", "graph": after, "apply": true, "scene": false})));
    assert_eq!(answer["patch"], hand, "{answer}");
    ok(by_hand.run_value(&json!({"op": "patch", "patch": hand, "scene": false})));
    // The hand-applied snapshot has no omitted-edge count to set beyond the patch's own.
    assert_eq!(
        export(&mut diffed),
        export(&mut by_hand),
        "diff and hand patch"
    );
    assert_eq!(
        source_set(&mut diffed),
        source_set(&mut session(after)),
        "the revision's graph"
    );
    answer
}

#[test]
fn a_revision_equal_to_the_graph_is_an_empty_diff() {
    let g = revision();
    let mut s = session(&g);
    let before = export(&mut s);
    let a = ok(s.run_value(&json!({"op": "diff", "graph": g, "apply": true})));
    assert_eq!(a["patch"], json!({}));
    assert_eq!(a["empty"], true);
    assert_eq!(a["applied"], false);
    assert_eq!(export(&mut s), before);
}

#[test]
fn added_nodes_and_edges() {
    let before = revision();
    let mut after = before.clone();
    nodes_mut(&mut after)
        .push(json!({"id": "p0/new", "kind": "fn", "label": "new", "parentId": "p0"}));
    nodes_mut(&mut after).push(json!({"id": "top", "kind": "package", "label": "top"}));
    edges_mut(&mut after).push(
        json!({"id": "enew", "kind": "calls", "source": "p0/new", "target": "p1/f2", "weight": 3}),
    );
    let hand = json!({"nodes": [{"id": "p0/new", "kind": "fn", "label": "new", "parentId": "p0"},
        {"id": "top", "kind": "package", "label": "top", "parentId": null}],
        "edges": [{"id": "enew", "kind": "calls", "source": "p0/new", "target": "p1/f2", "weight": 3}]});
    let a = check(&before, &after, hand);
    assert_eq!(a["nodes"]["added"], 2);
    assert_eq!(a["edges"]["added"], 1);
}

#[test]
fn removed_nodes_take_what_they_hold_and_their_edges() {
    let before = revision();
    let mut after = before.clone();
    // The package p2 with its five functions and the edges at them; and the edge e0.1 on its own.
    nodes_mut(&mut after).retain(|n| !n["id"].as_str().unwrap().starts_with("p2"));
    edges_mut(&mut after).retain(|e| {
        let (s, t) = (e["source"].as_str().unwrap(), e["target"].as_str().unwrap());
        !s.starts_with("p2") && !t.starts_with("p2") && e["id"] != "e0.1"
    });
    let hand = json!({"removeNodes": ["p2"], "removeEdges": ["e0.1"]});
    let a = check(&before, &after, hand);
    assert_eq!(a["nodes"]["removed"], 6);
    // The four chain edges of p2, the two edges between packages at it, and e0.1.
    assert_eq!(a["edges"]["removed"], 7);
}

#[test]
fn a_changed_leaf_is_changed_in_place_with_its_edges() {
    let before = revision();
    let mut after = before.clone();
    let at = node_of(&after, "p1/f2");
    after["nodes"][at]["label"] = json!("renamed");
    after["nodes"][at]["kind"] = json!("method");
    // #292: the node keeps its place and its two edges (e1.2 in, e1.3 out); only the fields that differ are said.
    let hand = json!({"changeNodes": [{"id": "p1/f2", "kind": "method", "label": "renamed"}]});
    let a = check(&before, &after, hand);
    assert_eq!(a["nodes"]["changed"], 1);
    assert_eq!(a["nodes"]["rewritten"], 0);
    assert_eq!(a["edges"]["rewritten"], 0);
}

#[test]
fn a_reparented_container_is_moved_with_its_subtree_in_place() {
    let before = revision();
    let mut after = before.clone();
    // p1/f1 moves under p2 (a leaf), and p0 moves under p2 as well (a container with five functions).
    let at = node_of(&after, "p1/f1");
    after["nodes"][at]["parentId"] = json!("p2");
    let at = node_of(&after, "p0");
    after["nodes"][at]["parentId"] = json!("p2");
    let a = ok(session(&before).run_value(&json!({"op": "diff", "graph": after})));
    assert_eq!(
        a["patch"],
        json!({"changeNodes": [{"id": "p0", "parentId": "p2"}, {"id": "p1/f1", "parentId": "p2"}]})
    );
    assert_eq!(a["nodes"]["changed"], 2);
    // Nothing is written again: the functions below p0 go along in place.
    assert_eq!(a["nodes"]["rewritten"], 0);
    let mut diffed = session(&before);
    ok(diffed.run_value(&json!({"op": "diff", "graph": after, "apply": true, "scene": false})));
    let (nodes, edges) = source_set(&mut diffed);
    let (want_nodes, want_edges) = source_set(&mut session(&after));
    assert_eq!(nodes, want_nodes);
    assert_eq!(edges, want_edges);
}

#[test]
fn changed_edges_are_changed_in_place() {
    let before = revision();
    let mut after = before.clone();
    let at = after["edges"]
        .as_array()
        .unwrap()
        .iter()
        .position(|e| e["id"] == "e0.2")
        .unwrap();
    after["edges"][at]["target"] = json!("p0/f4");
    let at = after["edges"]
        .as_array()
        .unwrap()
        .iter()
        .position(|e| e["id"] == "x1")
        .unwrap();
    after["edges"][at]["weight"] = json!(7);
    after["edges"][at]["kind"] = json!("depends");
    let hand = json!({"changeEdges": [{"id": "e0.2", "target": "p0/f4"},
        {"id": "x1", "kind": "depends", "weight": 7}]});
    let a = check(&before, &after, hand);
    assert_eq!(a["edges"]["changed"], 2);
}

#[test]
fn what_the_revision_keeps_of_a_removed_container_is_moved_out_before_the_removal() {
    // #292: p0 goes, but its function p0/f1 stays (under p1, with its self-loop) and so does the edge x0 (its source
    // p0/f4 is replaced by p1/f4, and p0/f4 goes). Changes apply first, so nothing is written again.
    let mut before = revision();
    edges_mut(&mut before)
        .push(json!({"id": "loop", "kind": "calls", "source": "p0/f1", "target": "p0/f1"}));
    let mut after = before.clone();
    nodes_mut(&mut after).retain(|n| {
        !["p0", "p0/f0", "p0/f2", "p0/f3", "p0/f4"].contains(&n["id"].as_str().unwrap())
    });
    let at = node_of(&after, "p0/f1");
    after["nodes"][at]["parentId"] = json!("p1");
    edges_mut(&mut after).retain(|e| {
        let id = e["id"].as_str().unwrap();
        !id.starts_with("e0.") && id != "x2"
    });
    let at = after["edges"]
        .as_array()
        .unwrap()
        .iter()
        .position(|e| e["id"] == "x0")
        .unwrap();
    after["edges"][at]["source"] = json!("p1/f4");
    let hand = json!({"changeNodes": [{"id": "p0/f1", "parentId": "p1"}],
        "changeEdges": [{"id": "x0", "source": "p1/f4"}], "removeNodes": ["p0"]});
    let a = check(&before, &after, hand);
    assert_eq!(
        (
            a["nodes"]["rewritten"].clone(),
            a["edges"]["rewritten"].clone()
        ),
        (json!(0), json!(0))
    );
    assert_eq!(
        (a["nodes"]["changed"].clone(), a["nodes"]["removed"].clone()),
        (json!(1), json!(5))
    );
    // The graph after the diff keeps p0/f1 and the self-loop.
    let mut s = session(&before);
    ok(s.run_value(&json!({"op": "diff", "graph": after, "apply": true, "scene": false})));
    let kept = s.run_value(&json!({"op": "export"}))["snapshot"]["sourceGraph"].clone();
    assert!(kept["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n["id"] == "p0/f1" && n["parentId"] == "p1"));
    assert!(kept["edges"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["id"] == "loop"));
}

#[test]
fn an_id_can_come_back_after_its_removal() {
    let g1 = revision();
    let mut g2 = g1.clone();
    nodes_mut(&mut g2).retain(|n| n["id"] != "p0/f3");
    edges_mut(&mut g2).retain(|e| e["source"] != "p0/f3" && e["target"] != "p0/f3");
    let mut g3 = g2.clone();
    nodes_mut(&mut g3)
        .push(json!({"id": "p0/f3", "kind": "other", "label": "back", "parentId": "p1"}));
    edges_mut(&mut g3)
        .push(json!({"id": "e0.3", "kind": "calls", "source": "p0/f2", "target": "p0/f3"}));
    let mut s = session(&g1);
    ok(s.run_value(&json!({"op": "diff", "graph": g2, "apply": true, "scene": false})));
    ok(s.run_value(&json!({"op": "diff", "graph": g3, "apply": true, "scene": false})));
    assert_eq!(source_set(&mut s), source_set(&mut session(&g3)));
}

#[test]
fn unresolved_edges_are_left_out_and_counted_as_an_import_does() {
    let before = revision();
    let mut after = before.clone();
    edges_mut(&mut after)
        .push(json!({"id": "dangling", "kind": "calls", "source": "p0/f0", "target": null}));
    edges_mut(&mut after)
        .push(json!({"id": "fine", "kind": "calls", "source": "p0/f0", "target": "p0/f4"}));
    let mut s = session(&before);
    let a = ok(s.run_value(&json!({"op": "diff", "graph": after, "apply": true, "scene": false})));
    assert_eq!(a["patch"]["edges"].as_array().unwrap().len(), 1);
    assert_eq!(a["omittedUnresolvedEdges"], 1);
    let snapshot = s.run_value(&json!({"op": "export"}))["snapshot"].clone();
    let imported = session(&after).run_value(&json!({"op": "export"}))["snapshot"].clone();
    assert_eq!(
        snapshot["omittedUnresolvedEdges"],
        imported["omittedUnresolvedEdges"]
    );
    assert_eq!(source_set(&mut s), source_set(&mut session(&after)));
}

#[test]
fn properties_alone_change_content_and_not_the_view() {
    let g = revision();
    let mut s = session(&g);
    ok(s.run_value(&json!({"op": "payload", "set": {"nodes": {"p0": {"owner": "a", "tier": 1}, "gone": {"x": 1}}, "edges": {"x0": {"w": 2}}}})));
    let view = ok(s.run_value(&json!({"op": "export"})))["snapshot"]["revision"].clone();
    let wanted =
        json!({"nodes": {"p0": {"owner": "b"}, "p1": {"owner": "c"}}, "edges": {"x0": {"w": 2}}});
    let a = ok(s.run_value(&json!({"op": "diff", "graph": g, "payload": wanted})));
    assert_eq!(a["applied"], false);
    assert_eq!(
        a["payload"],
        json!({
        "set": {"nodes": {"p0": {"owner": "b"}, "p1": {"owner": "c"}}},
        "unset": {"nodes": {"p0": ["tier"], "gone": ["x"]}}})
    );
    assert_eq!(a["patch"], json!({}));
    let a = ok(s.run_value(&json!({"op": "diff", "graph": g, "payload": wanted, "apply": true})));
    assert_eq!(a["applied"], true);
    assert_eq!(
        s.run_value(&json!({"op": "export"}))["snapshot"]["revision"],
        view,
        "no patch, no new revision"
    );
    let content = ok(s.run_value(&json!({"op": "content"})));
    assert_eq!(content["nodes"], wanted["nodes"]);
    assert_eq!(content["edges"], wanted["edges"]);
    // Equal again: nothing to do.
    let again =
        ok(s.run_value(&json!({"op": "diff", "graph": g, "payload": wanted, "apply": true})));
    assert_eq!(again["empty"], true);
    // No payload given: the properties stay.
    let none = ok(s.run_value(&json!({"op": "diff", "graph": g, "apply": true})));
    assert_eq!(none["empty"], true);
    assert_eq!(
        ok(s.run_value(&json!({"op": "content"})))["nodes"],
        wanted["nodes"]
    );
}

#[test]
fn structure_and_properties_apply_as_one_logged_change() {
    let before = revision();
    let mut after = before.clone();
    nodes_mut(&mut after).push(json!({"id": "n", "kind": "fn", "label": "n", "parentId": "p0"}));
    let mut s = session(&before);
    let a = ok(s.run_value(&json!({"op": "diff", "graph": after, "payload": {"nodes": {"n": {"k": 1}}}, "apply": true, "scene": false})));
    assert_eq!(a["applied"], true);
    assert_eq!(a["sequence"], 1);
    let log = ok(s.run_value(&json!({"op": "changesSince", "sequence": 0})));
    assert_eq!(log["changes"].as_array().unwrap().len(), 1);
    assert_eq!(log["changes"][0]["patch"]["nodes"][0]["id"], "n");
    assert_eq!(log["changes"][0]["payload"]["set"]["nodes"]["n"]["k"], 1);
    // A property of the model's own name is refused before anything changes.
    let refused = s.run_value(&json!({"op": "diff", "graph": after, "payload": {"nodes": {"n": {"label": "x"}}}, "apply": true}));
    assert_eq!(refused["ok"], false);
    assert!(
        refused["error"].as_str().unwrap().contains("label"),
        "{refused}"
    );
}

#[test]
fn what_a_patch_cannot_carry_is_reported_and_nothing_changes() {
    let before = revision();
    let mut s = session(&before);
    let snapshot = export(&mut s);
    let mut ports = before.clone();
    ports["ports"] = json!([{"id": "pt", "nodeId": "p0/f0", "side": "left", "offset": 0.5}]);
    let mut direction = before.clone();
    direction["defaultDirection"] = json!("tb");
    let mut buses = before.clone();
    buses["buses"] = json!([{"id": "b", "edges": ["x0", "x1"]}]);
    for (what, after) in [
        ("ports", ports),
        ("constraints", direction),
        ("buses", buses),
    ] {
        let a = ok(s.run_value(&json!({"op": "diff", "graph": after, "apply": true})));
        assert_eq!(a["expressible"], false, "{what}: {a}");
        assert_eq!(a["applied"], false);
        assert_eq!(a["reasons"].as_array().unwrap().len(), 1, "{a}");
        assert_eq!(export(&mut s), snapshot, "{what}: nothing applied");
    }
    // A removal takes the ports of the node on its own, so that is a plain removal.
    let mut with_ports = before.clone();
    with_ports["ports"] = json!([{"id": "pt", "nodeId": "p0/f0", "side": "left", "offset": 0.5}]);
    let mut s = session(&with_ports);
    let mut after = before.clone();
    nodes_mut(&mut after).retain(|n| n["id"] != "p0/f0");
    edges_mut(&mut after).retain(|e| e["source"] != "p0/f0" && e["target"] != "p0/f0");
    let a = ok(s.run_value(&json!({"op": "diff", "graph": after, "apply": true, "scene": false})));
    assert_eq!(a["expressible"], true, "{a}");
    assert_eq!(a["applied"], true);
}

#[test]
fn memberships_change_by_dimension() {
    let before = revision();
    let mut with = before.clone();
    with["memberships"] = json!({"dimensions": [{"id": "team", "groups": [{"id": "a", "members": ["p0/f0", "p0/f1"]}]}]});
    let mut changed = before.clone();
    changed["memberships"] = json!({"dimensions": [{"id": "team", "groups": [{"id": "a", "members": ["p0/f0"]}, {"id": "b", "members": ["p1/f0"]}]},
        {"id": "kind", "groups": [{"id": "k", "members": ["p2/f0"]}]}]});
    let mut s = session(&before);
    let a = ok(s.run_value(&json!({"op": "diff", "graph": with, "apply": true, "scene": false})));
    assert_eq!(a["memberships"], true);
    let a =
        ok(s.run_value(&json!({"op": "diff", "graph": changed, "apply": true, "scene": false})));
    assert_eq!(a["applied"], true, "{a}");
    let mut fresh = session(&changed);
    let held = |s: &mut EngineSession| {
        s.run_value(&json!({"op": "export"}))["snapshot"]["sourceGraph"]["memberships"].clone()
    };
    assert_eq!(held(&mut s), held(&mut fresh));
    // Back to none.
    let a = ok(s.run_value(&json!({"op": "diff", "graph": before, "apply": true, "scene": false})));
    assert_eq!(a["applied"], true);
    assert_eq!(held(&mut s), Value::Null);
}

#[test]
fn a_revision_with_large_changes_applies_too() {
    let before = revision();
    let mut after = json!({"nodes": [], "edges": []});
    for p in 0..4 {
        nodes_mut(&mut after)
            .push(json!({"id": format!("q{p}"), "kind": "package", "label": format!("q{p}")}));
        for f in 0..6 {
            nodes_mut(&mut after).push(json!({"id": format!("q{p}/f{f}"), "kind": "fn", "label": "g", "parentId": format!("q{p}")}));
            if f > 0 {
                edges_mut(&mut after).push(json!({"id": format!("c{p}.{f}"), "kind": "calls", "source": format!("q{p}/f{}", f - 1), "target": format!("q{p}/f{f}")}));
            }
        }
    }
    // One survivor, changed.
    nodes_mut(&mut after).push(json!({"id": "p0", "kind": "package", "label": "kept"}));
    let mut s = session(&before);
    let a = ok(s.run_value(&json!({"op": "diff", "graph": after, "apply": true, "scene": false})));
    assert_eq!(a["applied"], true, "{a}");
    assert_eq!(source_set(&mut s), source_set(&mut session(&after)));
}

#[test]
fn a_stale_revision_is_refused_and_the_diff_alone_changes_nothing() {
    let before = revision();
    let mut after = before.clone();
    nodes_mut(&mut after).push(json!({"id": "z", "kind": "fn", "label": "z", "parentId": "p0"}));
    let mut s = session(&before);
    let snapshot = export(&mut s);
    ok(s.run_value(&json!({"op": "diff", "graph": after})));
    assert_eq!(export(&mut s), snapshot);
    let stale =
        s.run_value(&json!({"op": "diff", "graph": after, "apply": true, "expectedRevision": 99}));
    assert_eq!(stale["ok"], false);
    assert!(
        stale["error"].as_str().unwrap().contains("Stale"),
        "{stale}"
    );
    assert_eq!(export(&mut s), snapshot);
}

#[test]
fn through_dispatch_with_a_snapshot_the_diff_equals_the_session() {
    let before = revision();
    let mut after = before.clone();
    nodes_mut(&mut after).push(json!({"id": "z", "kind": "fn", "label": "z", "parentId": "p0"}));
    edges_mut(&mut after)
        .push(json!({"id": "ez", "kind": "calls", "source": "z", "target": "p1/f0"}));
    let mut s = session(&before);
    let snapshot = s.run_value(&json!({"op": "export"}))["snapshot"].clone();
    let peek: Value = serde_json::from_str(&dispatch(
        &json!({"op": "diff", "snapshot": snapshot, "graph": after}).to_string(),
    ))
    .unwrap();
    assert_eq!(peek["ok"], true, "{peek}");
    assert_eq!(peek["applied"], false);
    assert!(peek.get("snapshot").is_none());
    let applied: Value = serde_json::from_str(&dispatch(
        &json!({"op": "diff", "snapshot": snapshot, "graph": after, "apply": true}).to_string(),
    ))
    .unwrap();
    assert_eq!(applied["applied"], true, "{applied}");
    ok(s.run_value(&json!({"op": "diff", "graph": after, "apply": true, "scene": false})));
    assert_eq!(applied["snapshot"].to_string(), export(&mut s));
    // The properties live in a session.
    let refused: Value = serde_json::from_str(&dispatch(
        &json!({"op": "diff", "snapshot": snapshot, "graph": after, "payload": {}}).to_string(),
    ))
    .unwrap();
    assert_eq!(refused["ok"], false);
}

struct Rng(u64);
impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// Seeded sequences of revisions, each applied as a diff: the session's source graph is always the revision's (as a set), and
/// the session after the sequence equals one that took the last revision by import, in its graph.
#[test]
fn seeded_revisions_reach_the_graph_an_import_gives() {
    for seed in 1..=6u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut g = revision();
        let mut s = session(&g);
        for step in 0..8 {
            for _ in 0..1 + rng.below(4) {
                let ids: Vec<String> = g["nodes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|n| n["id"].as_str().unwrap().to_string())
                    .collect();
                match rng.below(6) {
                    0 => {
                        let id = ids[rng.below(ids.len() as u64) as usize].clone();
                        let at = node_of(&g, &id);
                        g["nodes"][at]["label"] = json!(format!("l{step}.{}", rng.below(100)));
                    }
                    1 if ids.len() > 8 => {
                        // Remove a node with everything below it, and the edges at them.
                        let id = ids[rng.below(ids.len() as u64) as usize].clone();
                        let mut gone = vec![id];
                        loop {
                            let more: Vec<String> = g["nodes"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .filter(|n| {
                                    n["parentId"]
                                        .as_str()
                                        .is_some_and(|p| gone.iter().any(|x| x == p))
                                        && !gone.iter().any(|x| n["id"] == *x)
                                })
                                .map(|n| n["id"].as_str().unwrap().to_string())
                                .collect();
                            if more.is_empty() {
                                break;
                            }
                            gone.extend(more);
                        }
                        nodes_mut(&mut g).retain(|n| !gone.iter().any(|x| n["id"] == *x));
                        edges_mut(&mut g).retain(|e| {
                            !gone.iter().any(|x| e["source"] == *x || e["target"] == *x)
                        });
                    }
                    2 => {
                        let parent = ids[rng.below(ids.len() as u64) as usize].clone();
                        let id = format!("s{seed}.{step}.{}", rng.below(1000));
                        if !ids.contains(&id) {
                            nodes_mut(&mut g).push(
                                json!({"id": id, "kind": "fn", "label": "s", "parentId": parent}),
                            );
                            let to = ids[rng.below(ids.len() as u64) as usize].clone();
                            edges_mut(&mut g).push(json!({"id": format!("se{}", id), "kind": "calls", "source": id, "target": to}));
                        }
                    }
                    3 => {
                        // Reparent a function under another package (never below itself: only leaves named f*).
                        let leaves: Vec<&String> =
                            ids.iter().filter(|i| i.contains("/f")).collect();
                        let id = leaves[rng.below(leaves.len() as u64) as usize].clone();
                        let to = format!("p{}", rng.below(3));
                        let at = node_of(&g, &id);
                        if g["nodes"][at]["parentId"] != json!(to) && ids.contains(&to) {
                            g["nodes"][at]["parentId"] = json!(to);
                        }
                    }
                    4 if !g["edges"].as_array().unwrap().is_empty() => {
                        let at = rng.below(g["edges"].as_array().unwrap().len() as u64) as usize;
                        g["edges"][at]["target"] =
                            json!(ids[rng.below(ids.len() as u64) as usize].clone());
                        g["edges"][at]["weight"] = json!(1 + rng.below(5));
                    }
                    _ => {
                        let at =
                            rng.below(g["edges"].as_array().unwrap().len().max(1) as u64) as usize;
                        if at < g["edges"].as_array().unwrap().len() {
                            edges_mut(&mut g).remove(at);
                        }
                    }
                }
            }
            let a =
                ok(s.run_value(&json!({"op": "diff", "graph": g, "apply": true, "scene": false})));
            assert!(a["expressible"] == true, "seed {seed} step {step}: {a}");
            assert_eq!(
                source_set(&mut s),
                source_set(&mut session(&g)),
                "seed {seed} step {step}"
            );
            // Equal now: the next diff is empty.
            let again = ok(s.run_value(&json!({"op": "diff", "graph": g})));
            assert_eq!(again["empty"], true, "seed {seed} step {step}: {again}");
        }
    }
}

fn dispatch_json(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

/// A chain of 30 functions in one package.
fn chain() -> Value {
    let mut nodes = vec![json!({"id": "pkg", "kind": "package", "label": "pkg"})];
    let mut edges = Vec::new();
    for i in 0..30 {
        nodes.push(json!({"id": format!("n{i}"), "kind": "fn", "label": format!("n{i}"), "parentId": "pkg"}));
        if i > 0 {
            edges.push(json!({"id": format!("e{i}"), "kind": "calls", "source": format!("n{}", i - 1), "target": format!("n{i}")}));
        }
    }
    json!({"nodes": nodes, "edges": edges})
}

#[test]
fn a_bounded_import_is_diffed_against_its_whole_graph() {
    // #349: the session of a bounded import holds the whole graph, so a revision of it is compared with that.
    let g = chain();
    let mut s = EngineSession::new();
    ok(s.run_value(&json!({"op": "import", "graph": g, "limit": 10, "scene": false})));
    let snapshot = s.run_value(&json!({"op": "export"}))["snapshot"].clone();
    assert!(
        snapshot["sourceBounded"].as_u64().is_some_and(|n| n > 0),
        "the import says it was bounded"
    );
    assert_eq!(snapshot["fullGraph"]["nodes"].as_array().unwrap().len(), 31);
    let same = ok(s.run_value(&json!({"op": "diff", "graph": g})));
    assert_eq!(same["empty"], true, "{same}");
    let mut next = g.clone();
    nodes_mut(&mut next).push(json!({"id": "x", "kind": "fn", "label": "x", "parentId": "pkg"}));
    let a = ok(s.run_value(&json!({"op": "diff", "graph": next, "apply": true, "scene": false})));
    assert_eq!(a["applied"], true, "{a}");
    assert!(s.run_value(&json!({"op": "export"}))["snapshot"]["sourceBounded"].is_u64());
    let again = ok(s.run_value(&json!({"op": "diff", "graph": next})));
    assert_eq!(again["empty"], true);
    // A snapshot of an earlier version has only the selection: not expressible, as before.
    let mut old = snapshot.clone();
    old.as_object_mut().unwrap().remove("fullGraph");
    for apply in [false, true] {
        let d = dispatch_json(json!({"op": "diff", "snapshot": old, "graph": g, "apply": apply}));
        assert_eq!(d["expressible"], false, "{d}");
        assert!(
            d["reasons"][0].as_str().unwrap().contains("bounded import"),
            "{d}"
        );
        assert!(d.get("snapshot").is_none());
    }
    // A whole import has no mark.
    let mut whole = session(&g);
    assert!(whole.run_value(&json!({"op": "export"}))["snapshot"]
        .get("sourceBounded")
        .is_none());
    let same = ok(whole.run_value(&json!({"op": "diff", "graph": g})));
    assert_eq!(same["empty"], true);
}

#[test]
fn expectations_are_checked_in_every_case() {
    let before = revision();
    let mut after = before.clone();
    nodes_mut(&mut after).push(json!({"id": "z", "kind": "fn", "label": "z", "parentId": "p0"}));
    let props = json!({"nodes": {"p0": {"k": 1}}});
    let mut s = session(&before);
    let snapshot = export(&mut s);
    // Structure, payload only, empty: each refused when stale, and nothing changes.
    let cases = [
        ("structure", after.clone(), None),
        ("payload only", before.clone(), Some(props.clone())),
        ("empty", before.clone(), None),
    ];
    for (what, graph, payload) in cases {
        for stale in [
            json!({"expectedRevision": 99}),
            json!({"expectedLayoutVersion": 99}),
            json!({"expectedSequence": 99}),
        ] {
            let mut request = json!({"op": "diff", "graph": graph, "apply": true});
            if let Some(p) = &payload {
                request["payload"] = p.clone();
            }
            request
                .as_object_mut()
                .unwrap()
                .extend(stale.as_object().unwrap().clone());
            let a = s.run_value(&request);
            assert_eq!(a["ok"], false, "{what}: {a}");
            assert!(
                a["error"].as_str().unwrap().contains("Stale"),
                "{what}: {a}"
            );
        }
        assert_eq!(export(&mut s), snapshot, "{what}: nothing applied");
        assert_eq!(
            ok(s.run_value(&json!({"op": "content"})))["nodes"],
            json!({}),
            "{what}: no content"
        );
    }
    // Current expectations on an empty diff succeed and change nothing (no group, no new revision).
    let a = ok(
        s.run_value(&json!({"op": "diff", "graph": before, "apply": true,
        "expectedRevision": 0, "expectedLayoutVersion": 0, "expectedSequence": 0})),
    );
    assert_eq!(a["applied"], false);
    assert_eq!(a["empty"], true);
    assert_eq!(export(&mut s), snapshot);
    // The same through dispatch.
    let snap: Value = serde_json::from_str(&snapshot).unwrap();
    let d = dispatch_json(
        json!({"op": "diff", "snapshot": snap, "graph": after, "apply": true, "expectedRevision": 99}),
    );
    assert_eq!(d["ok"], false);
    let d = dispatch_json(
        json!({"op": "diff", "snapshot": snap, "graph": before, "apply": true, "expectedRevision": 0}),
    );
    assert_eq!(d["ok"], true, "{d}");
}

#[test]
fn the_count_of_unresolved_edges_travels_in_the_log_and_makes_a_diff_not_empty() {
    let before = revision();
    let mut s = session(&before);
    let start = s.run_value(&json!({"op": "export"}))["snapshot"].clone();
    // Only unresolved edges change: not empty, applied, counted, logged.
    let mut one = before.clone();
    edges_mut(&mut one)
        .push(json!({"id": "d1", "kind": "calls", "source": "p0/f0", "target": null}));
    edges_mut(&mut one)
        .push(json!({"id": "d2", "kind": "calls", "source": "p0/f1", "target": null}));
    let a = ok(s.run_value(&json!({"op": "diff", "graph": one, "apply": true, "scene": false})));
    assert_eq!(a["empty"], false, "{a}");
    assert_eq!(a["applied"], true);
    assert_eq!(a["patch"], json!({"omittedUnresolvedEdges": 2}));
    // A structural change with the count at 1, then back to none.
    let mut two = before.clone();
    edges_mut(&mut two)
        .push(json!({"id": "d1", "kind": "calls", "source": "p0/f0", "target": null}));
    nodes_mut(&mut two).push(json!({"id": "z", "kind": "fn", "label": "z", "parentId": "p0"}));
    ok(s.run_value(&json!({"op": "diff", "graph": two, "apply": true, "scene": false})));
    ok(s.run_value(&json!({"op": "diff", "graph": before, "apply": true, "scene": false})));
    let log = ok(s.run_value(&json!({"op": "changesSince", "sequence": 0})));
    assert_eq!(log["changes"].as_array().unwrap().len(), 3);
    let mut replica = EngineSession::new();
    ok(replica.run_value(&json!({"op": "load", "snapshot": start})));
    for group in log["changes"].as_array().unwrap() {
        let mut request = json!({"op": "change", "scene": false});
        for part in ["patch", "payload"] {
            if let Some(x) = group.get(part) {
                request[part] = x.clone();
            }
        }
        ok(replica.run_value(&request));
    }
    assert_eq!(
        export(&mut s),
        export(&mut replica),
        "the replica holds the same snapshot, omitted count included"
    );
    assert_eq!(
        s.run_value(&json!({"op": "export"}))["snapshot"]["omittedUnresolvedEdges"],
        0
    );
    // The same final state as an import of the last revision.
    assert_eq!(source_set(&mut s), source_set(&mut session(&before)));
}

#[test]
fn ports_buses_and_edge_ports_under_a_changed_container() {
    let port = json!([{"id": "pt", "nodeId": "p0/f0", "side": "left", "offset": 0.5}]);
    let bindings = json!([{"edgeId": "e0.1", "sourcePort": "pt", "targetPort": null}]);
    let mut base = revision();
    base["ports"] = port.clone();
    base["edgePorts"] = bindings.clone();
    base["buses"] = json!([{"id": "b", "edges": ["x0", "x1", "e0.1"]}]);
    // The container p0 is renamed: since #292 that is a change in place, so the port of its function, the binding and the
    // bus stay (before, the removal took the port, which could not be said).
    let mut after = base.clone();
    let at = node_of(&after, "p0");
    after["nodes"][at]["label"] = json!("renamed");
    let mut s = session(&base);
    let a = ok(s.run_value(&json!({"op": "diff", "graph": after, "apply": true, "scene": false})));
    assert_eq!(a["expressible"], true, "{a}");
    assert_eq!(a["applied"], true);
    assert_eq!(
        s.run_value(&json!({"op": "export"}))["snapshot"]["sourceGraph"]["ports"],
        port
    );
    // Without ports the same rename is expressible, and the binding and the bus come out as an import's.
    let mut plain = base.clone();
    plain["ports"] = json!([]);
    plain["edgePorts"] = json!([]);
    plain["buses"] = json!([{"id": "b", "edges": ["x0", "x1", "e0.1"]}]);
    let mut renamed = plain.clone();
    let at = node_of(&renamed, "p0");
    renamed["nodes"][at]["label"] = json!("renamed");
    let mut s = session(&plain);
    let a =
        ok(s.run_value(&json!({"op": "diff", "graph": renamed, "apply": true, "scene": false})));
    assert_eq!(a["applied"], true, "{a}");
    let held = |s: &mut EngineSession| {
        let g = s.run_value(&json!({"op": "export"}))["snapshot"]["sourceGraph"].clone();
        (
            g["buses"].clone(),
            g["edgePorts"].clone(),
            g["ports"].clone(),
        )
    };
    assert_eq!(held(&mut s), held(&mut session(&renamed)));
    // What the patch has no place for is reported: a new binding, a new bus, a new port elsewhere.
    for (what, key, value) in [
        (
            "edge ports",
            "edgePorts",
            json!([{"edgeId": "e0.2", "sourcePort": null, "targetPort": null}]),
        ),
        (
            "buses",
            "buses",
            json!([{"id": "b", "edges": ["x0", "x1", "e0.1"]}, {"id": "b2", "edges": ["x2"]}]),
        ),
        (
            "ports",
            "ports",
            json!([{"id": "pt2", "nodeId": "p1/f0", "side": "left", "offset": 0.5}]),
        ),
    ] {
        let mut changed = renamed.clone();
        changed[key] = value;
        let a = ok(s.run_value(&json!({"op": "diff", "graph": changed})));
        assert_eq!(a["expressible"], false, "{what}: {a}");
        assert!(
            a["reasons"].to_string().contains(&format!("{what} differ")),
            "{what}: {a}"
        );
    }
}

#[test]
fn self_loops_parallel_edges_and_cycles_diff_like_any_other() {
    let mut g = json!({"nodes": [
        {"id": "a", "kind": "k", "label": "a"}, {"id": "b", "kind": "k", "label": "b"}, {"id": "c", "kind": "k", "label": "c"}],
        "edges": [
        {"id": "l", "kind": "e", "source": "a", "target": "a"},
        {"id": "p1", "kind": "e", "source": "a", "target": "b"}, {"id": "p2", "kind": "e", "source": "a", "target": "b"},
        {"id": "c1", "kind": "e", "source": "b", "target": "c"}, {"id": "c2", "kind": "e", "source": "c", "target": "a"}]});
    let mut s = session(&g);
    // Rename a node that has a self-loop, parallel edges and cycle edges: its edges stay as they are.
    g["nodes"][0]["label"] = json!("renamed");
    let a = ok(s.run_value(&json!({"op": "diff", "graph": g, "apply": true, "scene": false})));
    assert_eq!(a["nodes"]["changed"], 1);
    assert_eq!(a["edges"]["rewritten"], 0, "{a}");
    assert_eq!(
        a["patch"],
        json!({"changeNodes": [{"id": "a", "label": "renamed"}]})
    );
    assert_eq!(source_set(&mut s), source_set(&mut session(&g)));
    // Changed ends of a self-loop and of a parallel edge are changes in place, with the other of the pair left alone.
    edges_mut(&mut g).iter_mut().for_each(|e| {
        if e["id"] == "l" {
            e["target"] = json!("b");
        }
        if e["id"] == "p2" {
            e["target"] = json!("c");
            e["source"] = json!("c");
        }
    });
    let a = ok(s.run_value(&json!({"op": "diff", "graph": g, "apply": true, "scene": false})));
    assert_eq!(
        a["patch"],
        json!({"changeEdges": [{"id": "l", "target": "b"}, {"id": "p2", "source": "c", "target": "c"}]})
    );
    assert_eq!(source_set(&mut s), source_set(&mut session(&g)));
    // Add a parallel edge, a second self-loop, and close another cycle; drop one parallel edge.
    edges_mut(&mut g).push(json!({"id": "p3", "kind": "e", "source": "b", "target": "a"}));
    edges_mut(&mut g).push(json!({"id": "l2", "kind": "e", "source": "c", "target": "c"}));
    edges_mut(&mut g).retain(|e| e["id"] != "p1");
    ok(s.run_value(&json!({"op": "diff", "graph": g, "apply": true, "scene": false})));
    assert_eq!(source_set(&mut s), source_set(&mut session(&g)));
    assert_eq!(
        ok(s.run_value(&json!({"op": "diff", "graph": g})))["empty"],
        true
    );
}

#[test]
fn an_edge_weight_of_one_is_no_change_and_absent_tables_leave_properties_alone() {
    let mut g = revision();
    let mut s = session(&g);
    let at = g["edges"]
        .as_array()
        .unwrap()
        .iter()
        .position(|e| e["id"] == "x0")
        .unwrap();
    g["edges"][at]["weight"] = json!(1);
    let a = ok(s.run_value(&json!({"op": "diff", "graph": g})));
    assert_eq!(a["empty"], true, "{a}");
    assert_eq!(a["edges"]["changed"], 0);
    // `payload` with nodes only: the edge properties stay; a present table is complete.
    ok(s.run_value(&json!({"op": "payload", "set": {"nodes": {"p0": {"a": 1}, "p1": {"b": 2}}, "edges": {"x0": {"w": 2}}}})));
    let a = ok(s.run_value(
        &json!({"op": "diff", "graph": g, "payload": {"nodes": {"p0": {"a": 1}}}, "apply": true}),
    ));
    assert_eq!(a["payload"], json!({"unset": {"nodes": {"p1": ["b"]}}}));
    let content = ok(s.run_value(&json!({"op": "content"})));
    assert_eq!(content["edges"], json!({"x0": {"w": 2}}));
    let a = ok(
        s.run_value(&json!({"op": "diff", "graph": g, "payload": {"edges": {}}, "apply": true}))
    );
    assert_eq!(a["payload"], json!({"unset": {"edges": {"x0": ["w"]}}}));
}

/// #354: a host's `revisionKey` for the content of the source graph. A `diff` that names the key and no graph is answered
/// from the session when it holds that key for its source graph, as a `diff` of the same graph would be, and is refused
/// otherwise (the host sends the graph). The key is bound to the source graph: a change of it drops the key.
#[test]
fn a_revision_key_stands_for_the_graph_it_was_recorded_for() {
    let graph = revision();
    let mut s = session(&graph);
    // No key held: a graph-less diff is refused, whatever the key.
    let refused = s.run_value(&json!({"op": "diff", "revisionKey": "r1"}));
    assert_eq!(refused["ok"], false);
    assert_eq!(
        refused["error"],
        arqlet_runtime::engine_session::REVISION_KEY_UNKNOWN
    );
    assert_eq!(
        ok(s.run_value(&json!({"op": "revisionKey"})))["revisionKey"],
        Value::Null
    );
    assert_eq!(
        ok(s.run_value(&json!({"op": "revisionKey", "set": "r1"})))["revisionKey"],
        "r1"
    );
    // The same answer as a diff of the graph itself.
    let by_key = ok(s.run_value(&json!({"op": "diff", "revisionKey": "r1", "scene": false})));
    let by_graph = ok(s.run_value(&json!({"op": "diff", "graph": graph, "scene": false})));
    assert_eq!(by_key, by_graph);
    assert_eq!(by_key["empty"], true);
    // Another key: refused, nothing changed.
    let refused = s.run_value(&json!({"op": "diff", "revisionKey": "r2"}));
    assert_eq!(
        refused["error"],
        arqlet_runtime::engine_session::REVISION_KEY_UNKNOWN
    );
    // A view edit leaves the source graph alone: the key stays.
    let snapshot = s.run_value(&json!({"op": "export"}));
    assert_eq!(snapshot["ok"], true);
    // A diff of the graph with its key records it; a changed revision with a new key, once applied, holds the new key only.
    ok(s.run_value(&json!({"op": "diff", "graph": graph, "revisionKey": "r1b"})));
    assert_eq!(
        ok(s.run_value(&json!({"op": "revisionKey"})))["revisionKey"],
        "r1b"
    );
    let mut next = graph.clone();
    nodes_mut(&mut next).push(json!({"id": "p0/g", "kind": "fn", "label": "g", "parentId": "p0"}));
    // Not applied: the source graph is the earlier revision, so the key stays that of the earlier one.
    let preview = ok(s.run_value(&json!({"op": "diff", "graph": next, "revisionKey": "r2"})));
    assert_eq!(preview["applied"], false);
    assert_eq!(
        ok(s.run_value(&json!({"op": "revisionKey"})))["revisionKey"],
        "r1b"
    );
    let applied = ok(s.run_value(
        &json!({"op": "diff", "graph": next, "revisionKey": "r2", "apply": true, "scene": false}),
    ));
    assert_eq!(applied["applied"], true);
    assert_eq!(
        ok(s.run_value(&json!({"op": "revisionKey"})))["revisionKey"],
        "r2"
    );
    let same =
        ok(s.run_value(&json!({"op": "diff", "revisionKey": "r2", "apply": true, "scene": false})));
    assert_eq!(same["empty"], true);
    assert_eq!(same["applied"], false);
    // Any other change of the source graph drops the key.
    ok(s.run_value(&json!({"op": "patch", "patch": {"nodes": [{"id": "p0/h", "kind": "fn", "label": "h", "parentId": "p0"}]}, "scene": false})));
    assert_eq!(
        ok(s.run_value(&json!({"op": "revisionKey"})))["revisionKey"],
        Value::Null
    );
    let refused = s.run_value(&json!({"op": "diff", "revisionKey": "r2"}));
    assert_eq!(
        refused["error"],
        arqlet_runtime::engine_session::REVISION_KEY_UNKNOWN
    );
    // A graph-less diff still checks the expectations (a stale one is refused before anything is compared).
    ok(s.run_value(&json!({"op": "revisionKey", "set": "r3"})));
    let stale = s.run_value(&json!({"op": "diff", "revisionKey": "r3", "expectedSequence": 9999}));
    assert_eq!(stale["ok"], false);
    // As text, the way a host sends it.
    let text = s.run(&json!({"op": "diff", "revisionKey": "r3"}).to_string());
    let text: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(text["empty"], true);
}

/// #387: `revisionKey` right after a deferred import records the key without a layout (the placeholder shares its source graph), and the key stands for the graph through the first layout.
#[test]
fn a_revision_key_is_recorded_right_after_a_deferred_import() {
    let flat = json!({"nodes": [{"id": "a", "kind": "m", "label": "a"}, {"id": "b", "kind": "m", "label": "b"}],
        "edges": [{"id": "e", "kind": "k", "source": "a", "target": "b"}]});
    for graph in [flat, revision()] {
        check_deferred_key(&graph);
    }
}

fn check_deferred_key(graph: &Value) {
    let mut s = EngineSession::new();
    ok(s.run_value(&json!({"op": "import", "graph": graph, "limit": 1000, "layout": "defer"})));
    assert_eq!(
        ok(s.run_value(&json!({"op": "revisionKey", "set": "k1"})))["revisionKey"],
        "k1"
    );
    // Recording the key makes no layout: the deferred import stays deferred.
    assert!(s.layout_pending(), "revisionKey made the first layout");
    assert_eq!(
        ok(s.run_value(&json!({"op": "revisionKey"})))["revisionKey"],
        "k1"
    );
    assert!(s.layout_pending());
    // The first layout (a request that needs it) keeps the source graph, so the key survives it.
    ok(s.run_value(&json!({"op": "scene"})));
    assert!(!s.layout_pending());
    assert_eq!(
        ok(s.run_value(&json!({"op": "revisionKey"})))["revisionKey"],
        "k1"
    );
    ok(s.run_value(&json!({"op": "diff", "revisionKey": "k1", "scene": false})));
}
