//! #292: `changeNodes` and `changeEdges` (provisional): nodes and edges changed in place by a patch, instead of removed and
//! added again with their subtree and edges. The whole-graph path and the incremental structure give the same answers
//! (tested beside the code, in `patch/incremental.rs`); here the contract: serialization, each field, moves with subtrees,
//! what is refused, the change log, the view state, the local layout, and the equivalence with remove and add.
use arqlet_model::GraphPatch;
use arqlet_runtime::dispatch;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], true, "{answer}");
    answer
}

/// Three packages of five functions, a chain inside each, edges between the packages, a self-loop and a parallel pair.
fn graph() -> Value {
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
    edges.push(json!({"id": "loop", "kind": "calls", "source": "p0/f1", "target": "p0/f1"}));
    edges.push(json!({"id": "par1", "kind": "calls", "source": "p1/f1", "target": "p2/f1"}));
    edges.push(json!({"id": "par2", "kind": "calls", "source": "p1/f1", "target": "p2/f1"}));
    json!({"nodes": nodes, "edges": edges})
}

fn session() -> EngineSession {
    let mut s = EngineSession::new();
    ok(s.run_value(&json!({"op": "import", "graph": graph(), "limit": 1000, "scene": false})));
    s
}

fn source(s: &mut EngineSession) -> Value {
    s.run_value(&json!({"op": "export"}))["snapshot"]["sourceGraph"].clone()
}

fn ids(list: &Value) -> Vec<String> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect()
}

fn find(list: &Value, id: &str) -> Value {
    list.as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id)
        .unwrap_or_else(|| panic!("{id} missing"))
        .clone()
}

fn patch(s: &mut EngineSession, patch: Value) -> Value {
    s.run_value(&json!({"op": "patch", "patch": patch, "scene": false}))
}

fn sorted(list: &Value) -> Vec<String> {
    let mut v: Vec<String> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n.to_string())
        .collect();
    v.sort();
    v
}

#[test]
fn the_new_fields_are_omitted_when_empty_so_existing_patches_serialize_as_before() {
    // Defaults omitted: an empty patch is `{}`, and a patch with only the old fields has no trace of the new ones.
    assert_eq!(serde_json::to_string(&GraphPatch::default()).unwrap(), "{}");
    let old = json!({"nodes": [{"id": "a", "kind": "k", "label": "a", "parentId": null}],
        "edges": [{"id": "e", "kind": "k", "source": "a", "target": "a"}], "removeNodes": ["b"], "removeEdges": ["c"]});
    let patch: GraphPatch = serde_json::from_value(old.clone()).unwrap();
    assert_eq!(serde_json::to_value(&patch).unwrap(), old);
    assert!(!serde_json::to_string(&patch).unwrap().contains("change"));
    // A patch with changes writes only the fields given; `parentId: null` and an absent `parentId` stay different.
    let with = json!({"changeNodes": [{"id": "a", "label": "x"}, {"id": "b", "parentId": null}, {"id": "c", "parentId": "d", "shape": "circle"}],
        "changeEdges": [{"id": "e", "weight": null}, {"id": "f", "source": "a", "target": "b", "kind": "k", "weight": 3}]});
    let patch: GraphPatch = serde_json::from_value(with.clone()).unwrap();
    assert_eq!(serde_json::to_value(&patch).unwrap(), with);
    assert_eq!(patch.change_nodes[0].parent_id, None);
    assert_eq!(patch.change_nodes[1].parent_id, Some(None));
    assert_eq!(patch.change_edges[0].weight, Some(None));
    assert!(!patch.is_empty());
    assert!(!patch.memberships_only() && !patch.omitted_only());
    // `null` is refused where a field cannot be unset, and unknown fields are refused.
    for bad in [
        json!({"changeNodes": [{"id": "a", "label": null}]}),
        json!({"changeNodes": [{"id": "a", "kind": null}]}),
        json!({"changeNodes": [{"id": "a", "shape": null}]}),
        json!({"changeEdges": [{"id": "e", "source": null}]}),
        json!({"changeEdges": [{"id": "e", "target": null}]}),
        json!({"changeEdges": [{"id": "e", "kind": null}]}),
        json!({"changeNodes": [{"id": "a", "colour": "red"}]}),
        json!({"changeNodes": [{"label": "x"}]}),
    ] {
        assert!(
            serde_json::from_value::<GraphPatch>(bad.clone()).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn each_node_field_alone_changes_only_that_field_and_keeps_the_list_order() {
    let mut s = session();
    let before = source(&mut s);
    for (change, field, value) in [
        (
            json!({"id": "p1/f2", "label": "renamed"}),
            "label",
            json!("renamed"),
        ),
        (
            json!({"id": "p1/f2", "kind": "method"}),
            "kind",
            json!("method"),
        ),
        (
            json!({"id": "p1/f3", "shape": "circle"}),
            "shape",
            json!("circle"),
        ),
        (json!({"id": "p1/f3", "label": ""}), "label", json!("")),
    ] {
        ok(patch(&mut s, json!({"changeNodes": [change.clone()]})));
        let after = source(&mut s);
        let node = find(&after["nodes"], change["id"].as_str().unwrap());
        assert_eq!(node[field], value, "{change}");
        // Every other node and every edge is as it was; the order of the lists is kept.
        assert_eq!(ids(&after["nodes"]), ids(&before["nodes"]));
        assert_eq!(after["edges"], before["edges"]);
    }
    let after = source(&mut s);
    let node = find(&after["nodes"], "p1/f2");
    assert_eq!(
        (node["label"].clone(), node["kind"].clone()),
        (json!("renamed"), json!("method"))
    );
    // Moving a node: a parent, the top, and back.
    ok(patch(
        &mut s,
        json!({"changeNodes": [{"id": "p1/f2", "parentId": "p2"}]}),
    ));
    assert_eq!(find(&source(&mut s)["nodes"], "p1/f2")["parentId"], "p2");
    ok(patch(
        &mut s,
        json!({"changeNodes": [{"id": "p1/f2", "parentId": null}]}),
    ));
    assert!(find(&source(&mut s)["nodes"], "p1/f2")["parentId"].is_null());
    ok(patch(
        &mut s,
        json!({"changeNodes": [{"id": "p1/f2", "parentId": "p1"}]}),
    ));
    assert_eq!(ids(&source(&mut s)["nodes"]), ids(&before["nodes"]));
}

#[test]
fn each_edge_field_alone_and_changed_ends_keep_the_id_and_the_place() {
    let mut s = session();
    let before = source(&mut s);
    ok(patch(
        &mut s,
        json!({"changeEdges": [{"id": "e0.2", "kind": "imports"}]}),
    ));
    let e = find(&source(&mut s)["edges"], "e0.2");
    assert_eq!(e["kind"], "imports");
    assert_eq!(
        (e["source"].clone(), e["target"].clone()),
        (json!("p0/f1"), json!("p0/f2"))
    );
    ok(patch(
        &mut s,
        json!({"changeEdges": [{"id": "e0.2", "weight": 5}]}),
    ));
    assert_eq!(find(&source(&mut s)["edges"], "e0.2")["weight"], 5);
    ok(patch(
        &mut s,
        json!({"changeEdges": [{"id": "e0.2", "weight": null}]}),
    ));
    assert!(find(&source(&mut s)["edges"], "e0.2")
        .get("weight")
        .is_none());
    ok(patch(
        &mut s,
        json!({"changeEdges": [{"id": "e0.2", "target": "p0/f4"}]}),
    ));
    let e = find(&source(&mut s)["edges"], "e0.2");
    assert_eq!(
        (e["source"].clone(), e["target"].clone()),
        (json!("p0/f1"), json!("p0/f4"))
    );
    ok(patch(
        &mut s,
        json!({"changeEdges": [{"id": "e0.2", "source": "p2/f2"}]}),
    ));
    assert_eq!(find(&source(&mut s)["edges"], "e0.2")["source"], "p2/f2");
    // Both ends at once, to a self-loop; a parallel edge keeps its twin; a self-loop gets two ends.
    ok(patch(
        &mut s,
        json!({"changeEdges": [{"id": "e0.2", "source": "p1/f0", "target": "p1/f0"},
        {"id": "par1", "target": "p0/f0"}, {"id": "loop", "source": "p0/f2", "target": "p0/f3"}]}),
    ));
    let now = source(&mut s);
    assert_eq!(
        find(&now["edges"], "e0.2")["source"],
        find(&now["edges"], "e0.2")["target"]
    );
    assert_eq!(find(&now["edges"], "par2")["target"], "p2/f1");
    assert_eq!(find(&now["edges"], "loop")["target"], "p0/f3");
    // The edge list keeps its order and its ids; nodes are untouched.
    assert_eq!(ids(&now["edges"]), ids(&before["edges"]));
    assert_eq!(now["nodes"], before["nodes"]);
}

/// The patch the engine had to write before #292: the node and everything below it removed, then added again with the
/// changed field, and the edges at them written again.
fn remove_and_add(graph: &Value, moved: &str, new_parent: Value) -> Value {
    let nodes = graph["nodes"].as_array().unwrap();
    let below = |id: &str| -> bool {
        let mut at = Some(id.to_string());
        while let Some(x) = at {
            if x == moved {
                return true;
            }
            at = nodes
                .iter()
                .find(|n| n["id"] == x)
                .and_then(|n| n["parentId"].as_str().map(String::from));
        }
        false
    };
    let readded: Vec<Value> = nodes
        .iter()
        .filter(|n| below(n["id"].as_str().unwrap()))
        .map(|n| {
            let mut n = n.clone();
            if n["id"] == moved {
                n["parentId"] = new_parent.clone();
            }
            n
        })
        .collect();
    let edges: Vec<Value> = graph["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| below(e["source"].as_str().unwrap()) || below(e["target"].as_str().unwrap()))
        .cloned()
        .collect();
    json!({"removeNodes": [moved], "nodes": readded, "edges": edges})
}

#[test]
fn a_reparented_container_gives_the_graph_of_remove_and_add_with_its_order_kept() {
    let g = graph();
    for (moved, to) in [
        ("p0", json!("p2")),
        ("p1/f1", json!("p2")),
        ("p1/f1", json!(null)),
    ] {
        let mut a = session();
        let mut b = session();
        ok(patch(
            &mut a,
            json!({"changeNodes": [{"id": moved, "parentId": to}]}),
        ));
        ok(patch(&mut b, remove_and_add(&g, moved, to.clone())));
        let (sa, sb) = (source(&mut a), source(&mut b));
        // The same nodes and edges with the same content ...
        assert_eq!(sorted(&sa["nodes"]), sorted(&sb["nodes"]), "{moved}");
        assert_eq!(sorted(&sa["edges"]), sorted(&sb["edges"]), "{moved}");
        // ... but the change keeps the order of the lists; remove and add moves the subtree and its edges to the end.
        assert_eq!(
            ids(&sa["nodes"]),
            ids(&source(&mut session())["nodes"]),
            "{moved}"
        );
        assert_ne!(ids(&sb["nodes"]), ids(&sa["nodes"]), "{moved}");
        // The drawing of the view is valid in both: every node is placed, no geometry issue.
        let snap = a.run_value(&json!({"op": "export"}))["snapshot"].clone();
        assert!(
            snap["geometryIssues"]
                .as_array()
                .is_none_or(|i| i.is_empty()),
            "{moved}"
        );
        assert_eq!(
            snap["boxes"].as_object().unwrap().len(),
            snap["graph"]["nodes"].as_array().unwrap().len()
        );
    }
}

#[test]
fn edges_into_and_out_of_a_moved_subtree_keep_their_ids_and_routes_exist() {
    let mut s = session();
    let before = source(&mut s);
    let a = ok(s.run_value(
        &json!({"op": "patch", "patch": {"changeNodes": [{"id": "p1", "parentId": "p0"}]}}),
    ));
    // Every edge is still there in its direction, and drawn (including the ones that cross the moved container's border).
    assert_eq!(source(&mut s)["edges"], before["edges"]);
    let routes = a["scene"]["routes"].as_array().unwrap();
    assert_eq!(routes.len(), before["edges"].as_array().unwrap().len());
    for r in routes {
        let e = find(&before["edges"], r["id"].as_str().unwrap());
        assert_eq!(
            (r["source"].clone(), r["target"].clone()),
            (e["source"].clone(), e["target"].clone())
        );
    }
    assert_eq!(a["scene"]["nodes"].as_array().unwrap().len(), 18);
}

#[test]
fn a_containment_cycle_a_missing_parent_and_the_ids_of_other_operations_are_refused() {
    for (change, message) in [
        (
            json!({"changeNodes": [{"id": "p0", "parentId": "p0/f1"}]}),
            "Containment cycle",
        ),
        (
            json!({"changeNodes": [{"id": "p0", "parentId": "p0"}]}),
            "Containment cycle",
        ),
        (
            json!({"changeNodes": [{"id": "p0", "parentId": "p1"}, {"id": "p1", "parentId": "p0"}]}),
            "Containment cycle",
        ),
        (
            json!({"changeNodes": [{"id": "p0/f1", "parentId": "nowhere"}]}),
            "Missing parent: nowhere",
        ),
        (
            json!({"changeNodes": [{"id": "ghost", "label": "x"}]}),
            "Unknown node: ghost",
        ),
        (
            json!({"changeEdges": [{"id": "ghost", "kind": "x"}]}),
            "Unknown edge: ghost",
        ),
        (
            json!({"changeNodes": [{"id": "p0/f1", "label": "a"}, {"id": "p0/f1", "label": "b"}]}),
            "Duplicate node change: p0/f1",
        ),
        (
            json!({"changeEdges": [{"id": "e0.1", "kind": "a"}, {"id": "e0.1", "kind": "b"}]}),
            "Duplicate edge change: e0.1",
        ),
        (
            json!({"changeEdges": [{"id": "e0.1", "source": "ghost"}]}),
            "Missing source: e0.1",
        ),
        (
            json!({"changeEdges": [{"id": "e0.1", "target": "ghost"}]}),
            "Missing target: e0.1",
        ),
        (
            json!({"changeEdges": [{"id": "e0.1", "weight": 0}]}),
            "Edge weight must be at least 1: e0.1",
        ),
        // Change and removal of the same id: refused. What a removal only takes along (a node below a removed one) is
        // changed first and removed with its container, so that is not refused.
        (
            json!({"changeNodes": [{"id": "p0/f1", "label": "x"}], "removeNodes": ["p0/f1"]}),
            "Change of a removed node: p0/f1",
        ),
        (
            json!({"changeEdges": [{"id": "e0.1", "kind": "x"}], "removeEdges": ["e0.1"]}),
            "Change of a removed edge: e0.1",
        ),
        // An id the same patch adds is not there to change: changes come before additions.
        (
            json!({"changeNodes": [{"id": "new", "label": "x"}], "nodes": [{"id": "new", "kind": "k", "label": "n"}]}),
            "Unknown node: new",
        ),
        (
            json!({"changeEdges": [{"id": "ne", "kind": "x"}], "edges": [{"id": "ne", "kind": "k", "source": "p0", "target": "p1"}]}),
            "Unknown edge: ne",
        ),
    ] {
        let mut s = session();
        let before = s.run_value(&json!({"op": "export"}))["snapshot"].to_string();
        let a = patch(&mut s, change.clone());
        assert_eq!(a["ok"], false, "{change}: {a}");
        assert!(
            a["error"].as_str().unwrap().contains(message),
            "{change}: {a}"
        );
        // Nothing changed, and the log has no group.
        assert_eq!(
            s.run_value(&json!({"op": "export"}))["snapshot"].to_string(),
            before
        );
    }
}

#[test]
fn changes_come_before_removals_and_additions() {
    let mut s = session();
    // A node moves out of a container that the same patch removes: it stays. A node moves into a container the patch adds.
    // An edge at a removed node is given new ends first: it stays.
    ok(patch(
        &mut s,
        json!({
            "changeNodes": [{"id": "p2/f2", "parentId": "p1"}, {"id": "p1/f3", "parentId": "newbox"}],
            "changeEdges": [{"id": "e2.2", "source": "p1/f0"}, {"id": "e2.3", "kind": "later"}],
            "removeNodes": ["p2"],
            "nodes": [{"id": "newbox", "kind": "package", "label": "new"}],
            "edges": [{"id": "ne", "kind": "calls", "source": "newbox", "target": "p1/f3"}]
        }),
    ));
    let now = source(&mut s);
    let node_ids = ids(&now["nodes"]);
    assert!(node_ids.contains(&"p2/f2".to_string()));
    assert!(!node_ids.contains(&"p2".to_string()) && !node_ids.contains(&"p2/f0".to_string()));
    assert_eq!(find(&now["nodes"], "p2/f2")["parentId"], "p1");
    assert_eq!(find(&now["nodes"], "p1/f3")["parentId"], "newbox");
    // e2.2 (p2/f1 to p2/f2) had its source moved to p1/f0 before p2/f1 was removed: it stays; e2.3 (p2/f2 to p2/f3) lost
    // its end p2/f3 with the removal; e2.3's change was applied and removed with it.
    let edge_ids = ids(&now["edges"]);
    assert!(edge_ids.contains(&"e2.2".to_string()));
    assert_eq!(find(&now["edges"], "e2.2")["source"], "p1/f0");
    assert!(!edge_ids.contains(&"e2.3".to_string()));
    assert!(edge_ids.contains(&"ne".to_string()));
}

#[test]
fn ports_edge_ports_and_buses_follow_the_ends_that_change() {
    let mut g = graph();
    g["ports"] = json!([{"id": "pa", "nodeId": "p0/f0", "side": "left", "offset": 0.5},
        {"id": "pb", "nodeId": "p0/f1", "side": "right", "offset": 0.5}]);
    g["edgePorts"] = json!([{"edgeId": "e0.1", "sourcePort": "pa", "targetPort": "pb"},
        {"edgeId": "e0.2", "sourcePort": "pb", "targetPort": null}]);
    for (k, t) in ["p1/f0", "p1/f1", "p1/f2"].iter().enumerate() {
        g["edges"].as_array_mut().unwrap().push(
            json!({"id": format!("b{}", k + 1), "kind": "calls", "source": "p0/f0", "target": t}),
        );
    }
    g["buses"] = json!([{"id": "fan", "edges": ["b1", "b2", "b3"]}]);
    let mut s = EngineSession::new();
    ok(s.run_value(&json!({"op": "import", "graph": g, "limit": 1000, "scene": false})));
    // The ports belong to their nodes, which keep their ids when they move; so does every binding and bus.
    ok(patch(
        &mut s,
        json!({"changeNodes": [{"id": "p0/f0", "parentId": "p1"}, {"id": "p0/f1", "label": "x"}]}),
    ));
    let now = source(&mut s);
    assert_eq!(now["ports"], g["ports"]);
    assert_eq!(now["edgePorts"], g["edgePorts"]);
    assert_eq!(now["buses"], g["buses"]);
    // A changed target drops the target port (it belongs to the old end) and keeps the source port; a changed source drops
    // the source port; a binding left without a port goes.
    ok(patch(
        &mut s,
        json!({"changeEdges": [{"id": "e0.1", "target": "p0/f4"}, {"id": "e0.2", "source": "p0/f4"}]}),
    ));
    let now = source(&mut s);
    assert_eq!(
        now["edgePorts"],
        json!([{"edgeId": "e0.1", "sourcePort": "pa", "targetPort": null}])
    );
    // A change that keeps the ends (the same value) keeps the binding.
    ok(patch(
        &mut s,
        json!({"changeEdges": [{"id": "e0.1", "source": "p0/f0"}]}),
    ));
    assert_eq!(source(&mut s)["edgePorts"], now["edgePorts"]);
    // A bus member whose end changed stays while the members still share an end: b2 gets another target, the source stays
    // shared.
    ok(patch(
        &mut s,
        json!({"changeEdges": [{"id": "b2", "target": "p2/f0"}]}),
    ));
    assert_eq!(
        find(&source(&mut s)["buses"], "fan")["edges"],
        json!(["b1", "b2", "b3"])
    );
    // b3 gets another source: the members share no end any more, so the changed one leaves the bus.
    ok(patch(
        &mut s,
        json!({"changeEdges": [{"id": "b3", "source": "p1/f4"}]}),
    ));
    assert_eq!(
        find(&source(&mut s)["buses"], "fan")["edges"],
        json!(["b1", "b2"])
    );
    // The last two leave when no end is shared; a bus left without edges goes.
    ok(patch(
        &mut s,
        json!({"changeEdges": [{"id": "b1", "source": "p2/f2", "target": "p2/f3"}, {"id": "b2", "source": "p2/f4"}]}),
    ));
    assert!(source(&mut s)["buses"]
        .as_array()
        .is_none_or(|b| b.is_empty()));
}

#[test]
fn replicas_following_the_log_apply_changes_identically() {
    let mut primary = session();
    let start = primary.run_value(&json!({"op": "export"}))["snapshot"].clone();
    let at = ok(primary.run_value(&json!({"op": "changesSince", "sequence": 0})))["sequence"]
        .as_u64()
        .unwrap();
    let groups = [
        json!({"changeNodes": [{"id": "p0/f2", "label": "r", "kind": "m"}], "changeEdges": [{"id": "e0.2", "kind": "k"}]}),
        json!({"changeNodes": [{"id": "p1", "parentId": "p2"}]}),
        json!({"changeEdges": [{"id": "x0", "source": "p0/f0", "target": "p1/f3", "weight": 4}, {"id": "loop", "weight": null}]}),
        json!({"changeNodes": [{"id": "p2/f2", "parentId": null}], "nodes": [{"id": "n", "kind": "fn", "label": "n", "parentId": "p2/f2"}],
            "edges": [{"id": "ne", "kind": "calls", "source": "n", "target": "p0"}], "removeEdges": ["e1.1"]}),
        json!({"changeNodes": [{"id": "n", "shape": "circle"}]}),
    ];
    for group in &groups {
        ok(primary.run_value(&json!({"op": "change", "patch": group, "scene": false})));
    }
    let log = ok(primary.run_value(&json!({"op": "changesSince", "sequence": at})));
    let changes = log["changes"].as_array().unwrap().clone();
    assert_eq!(changes.len(), groups.len());
    // The log carries the new fields as they were sent.
    assert_eq!(
        changes[1]["patch"]["changeNodes"],
        json!([{"id": "p1", "parentId": "p2"}])
    );
    let mut replica = EngineSession::new();
    ok(replica.run_value(&json!({"op": "load", "snapshot": start})));
    for group in &changes {
        ok(replica.run_value(&json!({"op": "change", "patch": group["patch"], "scene": false})));
    }
    let a = ok(primary.run_value(&json!({"op": "export"})))["snapshot"].to_string();
    let b = ok(replica.run_value(&json!({"op": "export"})))["snapshot"].to_string();
    assert_eq!(a, b, "the same snapshot, byte for byte");
    // A refused change is not logged.
    let refused = primary.run_value(
        &json!({"op": "change", "patch": {"changeNodes": [{"id": "ghost", "label": "x"}]}}),
    );
    assert_eq!(refused["ok"], false);
    assert_eq!(
        ok(primary.run_value(&json!({"op": "changesSince", "sequence": at})))["changes"]
            .as_array()
            .unwrap()
            .len(),
        groups.len()
    );
}

#[test]
fn the_view_state_of_a_changed_node_stays_and_properties_stay_with_the_id() {
    let mut s = EngineSession::new();
    ok(s.run_value(
        &json!({"op": "import", "graph": graph(), "limit": 1000, "scene": false,
        "options": {"pins": {"p0/f0": {"x": 10.0, "y": 20.0}, "p1/f1": {"x": 30.0, "y": 40.0}}}}),
    ));
    ok(s.run_value(&json!({"op": "toggle", "nodeId": "p2", "scene": false})));
    ok(s.run_value(&json!({"op": "payload", "set": {"nodes": {"p0/f0": {"owner": "ann"}, "p1": {"owner": "bob"}},
        "edges": {"e0.1": {"w": 1}}}})));
    let before = s.run_value(&json!({"op": "export"}))["snapshot"].clone();
    assert_eq!(before["collapsedIds"], json!(["p2"]));
    ok(patch(
        &mut s,
        json!({"changeNodes": [{"id": "p0/f0", "label": "renamed", "parentId": "p1"}, {"id": "p1", "parentId": "p0"}],
        "changeEdges": [{"id": "e0.1", "target": "p0/f3"}]}),
    ));
    let after = s.run_value(&json!({"op": "export"}))["snapshot"].clone();
    // The pin of the moved node (p0/f0) meant an offset in its old container and is dropped; the pin of a descendant of a
    // moved container (p1/f1 below p1) is relative to its unchanged parent and stays.
    assert_eq!(
        after["options"]["pins"],
        json!({"p1/f1": {"x": 30.0, "y": 40.0}})
    );
    assert_eq!(after["collapsedIds"], json!(["p2"]));
    // Properties stay with their ids; a removal and re-add would have been a new node.
    let c = ok(s.run_value(&json!({"op": "content"})));
    assert_eq!(c["nodes"]["p0/f0"]["owner"], "ann");
    assert_eq!(c["nodes"]["p1"]["owner"], "bob");
    assert_eq!(c["edges"]["e0.1"]["w"], 1);
}

#[test]
fn the_change_is_a_graph_change_with_revision_checks() {
    let mut s = session();
    let before = s.run_value(&json!({"op": "export"}))["snapshot"].clone();
    let a = ok(s.run_value(&json!({"op": "patch", "scene": false, "patch": {"changeNodes": [{"id": "p0", "label": "x"}]},
        "expectedRevision": before["revision"], "expectedLayoutVersion": before["layoutVersion"]})));
    assert_eq!(
        a["revision"].as_u64().unwrap(),
        before["revision"].as_u64().unwrap() + 1
    );
    // A stale request is refused.
    let stale = s.run_value(&json!({"op": "patch", "scene": false, "patch": {"changeNodes": [{"id": "p0", "label": "y"}]},
        "expectedRevision": before["revision"], "expectedLayoutVersion": before["layoutVersion"]}));
    assert_eq!(stale["ok"], false);
    // A change that changes nothing is a patch all the same (it names a node), and leaves the source as it was.
    let source_before = source(&mut s);
    ok(patch(&mut s, json!({"changeNodes": [{"id": "p0"}]})));
    assert_eq!(source(&mut s), source_before);
}

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

/// Twelve containers of six children each in an organic view (as `incremental_patch.rs`).
fn organic() -> Value {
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

fn organic_view() -> Value {
    ok(call(json!({"op": "import", "graph": organic(), "limit": 1000, "options": {"incrementalPatch": true}})))["snapshot"].clone()
}

fn apply(snapshot: &Value, patch: Value) -> Value {
    let a = call(json!({"op": "patch", "snapshot": snapshot, "patch": patch,
        "expectedRevision": snapshot["revision"], "expectedLayoutVersion": snapshot["layoutVersion"]}));
    ok(a)["snapshot"].clone()
}

fn diagnostics(s: &Value) -> Vec<String> {
    s["layoutDiagnostics"]
        .as_array()
        .map(|a| a.iter().map(|d| d.as_str().unwrap().to_string()).collect())
        .unwrap_or_default()
}

#[test]
fn a_relabel_or_a_kind_change_is_a_local_redraw_that_moves_nothing() {
    let before = organic_view();
    for change in [
        json!({"changeNodes": [{"id": "c3f2", "label": "renamed"}, {"id": "c5", "kind": "package"}]}),
        json!({"changeEdges": [{"id": "in3-2", "kind": "imports", "weight": 3}]}),
    ] {
        let after = apply(&before, change.clone());
        assert!(
            diagnostics(&after)
                .iter()
                .any(|d| d == "incrementalPatch: local"),
            "{change}: {:?}",
            diagnostics(&after)
        );
        // Not one box or route moved.
        assert_eq!(before["boxes"], after["boxes"], "{change}");
        let points = |s: &Value| -> BTreeMap<String, Value> {
            s["routes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| (r["id"].as_str().unwrap().to_string(), r["points"].clone()))
                .collect()
        };
        assert_eq!(points(&before), points(&after), "{change}");
    }
    let after = apply(
        &before,
        json!({"changeNodes": [{"id": "c3f2", "label": "renamed"}]}),
    );
    let node = after["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == "c3f2")
        .unwrap()
        .clone();
    assert_eq!(node["label"], "renamed");
}

#[test]
fn a_move_places_the_subtree_in_its_new_container_and_keeps_its_content_where_it_was() {
    let before = organic_view();
    // A container with its six files moves into another container; a leaf moves to another container.
    for change in [
        json!({"changeNodes": [{"id": "c1", "parentId": "c2"}]}),
        json!({"changeNodes": [{"id": "c4f3", "parentId": "c7"}]}),
        json!({"changeNodes": [{"id": "c4f3", "parentId": null}]}),
    ] {
        let after = apply(&before, change.clone());
        // A valid drawing: no geometry issue, every node placed, every edge drawn in its direction.
        assert!(
            after["geometryIssues"]
                .as_array()
                .is_none_or(|i| i.is_empty()),
            "{change}: {}",
            after["geometryIssues"]
        );
        assert_eq!(after["boxes"].as_object().unwrap().len(), 84, "{change}");
        assert_eq!(after["routes"].as_array().unwrap().len(), 84, "{change}");
        let moved = change["changeNodes"][0]["id"].as_str().unwrap();
        // What is in the moved container is relative to it, and stays as it was.
        for n in before["graph"]["nodes"].as_array().unwrap() {
            if n["parentId"] == moved {
                assert_eq!(
                    before["boxes"][n["id"].as_str().unwrap()],
                    after["boxes"][n["id"].as_str().unwrap()],
                    "{change}"
                );
            }
        }
        // The local or the full layout says which it was.
        assert!(
            diagnostics(&after)
                .iter()
                .any(|d| d.starts_with("incrementalPatch:")),
            "{change}: {:?}",
            diagnostics(&after)
        );
    }
    // The leaf move is local.
    let after = apply(
        &before,
        json!({"changeNodes": [{"id": "c4f3", "parentId": "c7"}]}),
    );
    assert!(
        diagnostics(&after)
            .iter()
            .any(|d| d == "incrementalPatch: local"),
        "{:?}",
        diagnostics(&after)
    );
}

#[test]
fn changed_ends_are_routed_again_in_their_direction() {
    let before = organic_view();
    let after = apply(
        &before,
        json!({"changeEdges": [{"id": "in2-1", "target": "c9f4"}, {"id": "x5", "source": "c5f3", "target": "c5f3"}]}),
    );
    assert!(after["geometryIssues"]
        .as_array()
        .is_none_or(|i| i.is_empty()));
    let edge = |id: &str| {
        let edges = after["graph"]["edges"].as_array().unwrap();
        edges.iter().find(|e| e["id"] == id).unwrap().clone()
    };
    let moved = edge("in2-1");
    assert_eq!(
        (moved["source"].clone(), moved["target"].clone()),
        (json!("c2f1"), json!("c9f4"))
    );
    assert_eq!(edge("x5")["source"], edge("x5")["target"]);
    let drawn = after["routes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == "in2-1")
        .unwrap()
        .clone();
    assert!(drawn["points"].as_array().unwrap().len() >= 2);
    // Routes of edges that did not change are the ones before.
    let route = |s: &Value, id: &str| {
        s["routes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .unwrap()["points"]
            .clone()
    };
    assert_eq!(route(&before, "in8-3"), route(&after, "in8-3"));
}

#[test]
fn a_patch_that_gives_many_edges_new_ends_is_laid_out_in_full() {
    let before = organic_view();
    // 30 of 84 edges re-ended: past the 20 % limit, although no id was added or removed.
    let changes: Vec<Value> = (0..12)
        .flat_map(|c| (0..3).map(move |f| json!({"id": format!("in{c}-{f}"), "target": format!("c{}f5", (c + 1) % 12)})))
        .take(30)
        .collect();
    let after = apply(&before, json!({"changeEdges": changes}));
    assert!(
        diagnostics(&after)
            .iter()
            .any(|d| d.starts_with("incrementalPatch: full layout") && d.contains("edges")),
        "{:?}",
        diagnostics(&after)
    );
    // A few re-ended edges stay local.
    let few = apply(
        &before,
        json!({"changeEdges": [{"id": "in1-1", "target": "c1f5"}, {"id": "in2-1", "target": "c2f5"}]}),
    );
    assert!(
        diagnostics(&few)
            .iter()
            .any(|d| d == "incrementalPatch: local"),
        "{:?}",
        diagnostics(&few)
    );
}
