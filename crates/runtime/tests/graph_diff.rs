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
fn a_changed_leaf_is_removed_and_added_with_its_edges() {
    let before = revision();
    let mut after = before.clone();
    let at = node_of(&after, "p1/f2");
    after["nodes"][at]["label"] = json!("renamed");
    after["nodes"][at]["kind"] = json!("method");
    let moved = after["nodes"][at].clone();
    // The node goes to the end of the list in the patch order; its two edges (e1.2 in, e1.3 out) are written again, in the
    // new revision's order.
    let edges: Vec<Value> = before["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["source"] == "p1/f2" || e["target"] == "p1/f2")
        .cloned()
        .collect();
    let hand = json!({"nodes": [moved], "edges": edges, "removeNodes": ["p1/f2"]});
    let a = check(&before, &after, hand);
    assert_eq!(a["nodes"]["changed"], 1);
    assert_eq!(a["edges"]["rewritten"], 2);
}

#[test]
fn a_reparented_container_takes_its_subtree_along() {
    let before = revision();
    let mut after = before.clone();
    // p1/f1 moves under p2 (a leaf), and p0 moves under p2 as well (a container with five functions).
    let at = node_of(&after, "p1/f1");
    after["nodes"][at]["parentId"] = json!("p2");
    let at = node_of(&after, "p0");
    after["nodes"][at]["parentId"] = json!("p2");
    let a = ok(session(&before).run_value(&json!({"op": "diff", "graph": after})));
    assert_eq!(a["patch"]["removeNodes"], json!(["p0", "p1/f1"]));
    assert_eq!(a["nodes"]["changed"], 2);
    // p0 and its five functions, p1/f1: the functions below p0 are written again.
    assert_eq!(a["nodes"]["rewritten"], 5);
    let mut diffed = session(&before);
    ok(diffed.run_value(&json!({"op": "diff", "graph": after, "apply": true, "scene": false})));
    let (nodes, edges) = source_set(&mut diffed);
    let (want_nodes, want_edges) = source_set(&mut session(&after));
    assert_eq!(nodes, want_nodes);
    assert_eq!(edges, want_edges);
}

#[test]
fn changed_edges_are_removed_and_added() {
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
    let hand = json!({"edges": [after["edges"][after["edges"].as_array().unwrap().iter().position(|e| e["id"] == "e0.2").unwrap()].clone(),
        after["edges"][at].clone()], "removeEdges": ["e0.2", "x1"]});
    let a = check(&before, &after, hand);
    assert_eq!(a["edges"]["changed"], 2);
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
