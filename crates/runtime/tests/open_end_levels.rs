//! The levels of `appearance.openEnds` (#447, ADR 0032 addendum A1, ADR 0043 step 3, provisional): `"hidden"` (the default),
//! `"unresolved"` (edges to an id the graph lacks, and edges without a target, as short segments) and `"all"` (additionally the
//! stubs of a scope session as greyed nodes at their place in the hierarchy). All requests go through `dispatch` or a session.
use arqlet_runtime::dispatch;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn node(id: &str, parent: Option<&str>) -> Value {
    let mut n = json!({"id": id, "kind": "k", "label": id});
    if let Some(p) = parent {
        n["parentId"] = json!(p);
    }
    n
}

fn edge(id: &str, kind: &str, s: &str, t: Option<&str>) -> Value {
    let mut e = json!({"id": id, "kind": kind, "source": s});
    if let Some(t) = t {
        e["target"] = json!(t);
    }
    e
}

/// A cycle (ab, ba), a self-loop (bb), parallel edges of two kinds (bc1, bc2), an edge to an id the graph lacks (ghost, pghost)
/// and an edge without a target (loose); `pkg` holds a and b.
fn graph() -> Value {
    json!({
        "nodes": [node("pkg", None), node("a", Some("pkg")), node("b", Some("pkg")), node("c", None), node("d", None)],
        "edges": [
            edge("ab", "calls", "a", Some("b")), edge("ba", "calls", "b", Some("a")), edge("bb", "calls", "b", Some("b")),
            edge("bc1", "calls", "b", Some("c")), edge("bc2", "owns", "b", Some("c")), edge("cb", "calls", "c", Some("b")),
            edge("cc", "calls", "c", Some("c")), edge("cd", "calls", "c", Some("d")),
            edge("ghost", "calls", "c", Some("nowhere")), edge("loose", "uses", "c", None),
            edge("pghost", "calls", "a", Some("gone")),
        ]
    })
}

/// The same graph without the edges to an id it lacks: the default level refuses those (`Missing target`).
fn resolved_graph() -> Value {
    let mut g = graph();
    g["edges"]
        .as_array_mut()
        .unwrap()
        .retain(|e| e["target"] != "nowhere" && e["target"] != "gone");
    g
}

fn level(name: &str) -> Value {
    json!({"appearance": {"openEnds": name}})
}

fn import(level_name: Option<&str>) -> Value {
    let given = if level_name.is_some() {
        graph()
    } else {
        resolved_graph()
    };
    let mut request = json!({"op": "import", "graph": given, "limit": 100});
    if let Some(l) = level_name {
        request["options"] = level(l);
    }
    let answer = call(request);
    assert_eq!(answer["ok"], true, "{answer}");
    // `dispatch` answers an import with the snapshot; the scene is a request of its own.
    let scene = call(json!({"op": "scene", "snapshot": answer["snapshot"]}));
    assert_eq!(scene["ok"], true, "{scene}");
    scene["scene"].clone()
}

fn open(anchors: &[&str], hops: u64, level_name: Option<&str>) -> (EngineSession, Value) {
    let scope = json!({"kind": "neighbourhood", "anchors": anchors, "hops": hops});
    let mut session = EngineSession::default();
    let mut blocks: Vec<Value> = Vec::new();
    for round in 0..20 {
        let mut request = json!({"op": "openScope", "open": true, "scope": scope, "revision": 7,
            "blocks": blocks, "round": round});
        if let Some(l) = level_name {
            request["options"] = level(l);
        }
        let answer = session.run_value(&request);
        if answer["error"] != "demand" {
            assert_eq!(answer["ok"], true, "{answer}");
            return (session, answer);
        }
        let loaded = call(
            json!({"op": "referenceBlocks", "graph": graph(), "revision": 7,
            "demands": answer["demand"]["blocks"]}),
        );
        blocks.extend(loaded["blocks"].as_array().unwrap().iter().cloned());
    }
    panic!("the demand never ended");
}

fn ids(scene: &Value, key: &str) -> BTreeSet<String> {
    scene[key]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect()
}

/// The ids the scene marks as not loaded (`stubs`): the hosts' way to find the nodes it can load.
fn stub_ids(scene: &Value) -> BTreeSet<String> {
    scene["stubs"]
        .as_array()
        .map(|l| l.iter().map(|v| v.as_str().unwrap().to_string()).collect())
        .unwrap_or_default()
}

fn find<'a>(scene: &'a Value, key: &str, id: &str) -> &'a Value {
    scene[key]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id)
        .unwrap_or_else(|| panic!("no {id} in {key}"))
}

fn open_end<'a>(scene: &'a Value, node: &str, direction: &str, end: &str) -> &'a Value {
    scene["openEnds"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["node"] == node && o["direction"] == direction && o["end"] == end)
        .unwrap_or_else(|| panic!("no {direction} {end} end at {node}: {}", scene["openEnds"]))
}

fn bounds(scene: &Value, id: &str) -> [f64; 4] {
    let b = &find(scene, "nodes", id)["bounds"];
    ["x", "y", "width", "height"].map(|k| b[k].as_f64().unwrap())
}

fn inside(outer: [f64; 4], inner: [f64; 4]) -> bool {
    inner[0] >= outer[0] - 1e-6
        && inner[1] >= outer[1] - 1e-6
        && inner[0] + inner[2] <= outer[0] + outer[2] + 1e-6
        && inner[1] + inner[3] <= outer[1] + outer[3] + 1e-6
}

#[test]
fn hidden_is_the_default_and_changes_no_byte() {
    let request = |options: Option<Value>| {
        let mut r = json!({"op": "import", "graph": resolved_graph(), "limit": 100});
        if let Some(o) = options {
            r["options"] = o;
        }
        dispatch(&r.to_string())
    };
    let plain = request(None);
    assert!(plain.contains("\"ok\":true"), "{plain}");
    assert_eq!(plain, request(Some(level("hidden"))));
    assert!(!plain.contains("openEnds"), "{plain}");
    // A scope session answers the same bytes, and exports an option that is not there.
    let (mut a, answer_a) = open(&["c"], 0, None);
    let (mut b, answer_b) = open(&["c"], 0, Some("hidden"));
    assert_eq!(answer_a.to_string(), answer_b.to_string());
    assert_eq!(
        a.run_value(&json!({"op": "scene"})).to_string(),
        b.run_value(&json!({"op": "scene"})).to_string()
    );
    assert!(!answer_a.to_string().contains("openEnds"));
    let exported = b.run_value(&json!({"op": "export"}));
    assert!(exported["snapshot"]["options"]["appearance"]
        .get("openEnds")
        .is_none());
}

#[test]
fn an_unknown_level_is_refused() {
    for bad in [json!("everything"), json!(true), json!(1)] {
        let answer = call(json!({"op": "import", "graph": graph(), "limit": 100,
            "options": {"appearance": {"openEnds": bad}}}));
        assert_eq!(answer["ok"], false, "{answer}");
    }
}

#[test]
fn unresolved_draws_a_stub_segment_for_edges_without_a_known_target() {
    let hidden = import(None);
    let scene = import(Some("unresolved"));
    // Only the open ends are new: nodes, routes, ports and labels stand where they stand without them.
    for key in ["nodes", "routes", "ports", "labels"] {
        assert_eq!(scene[key], hidden[key], "{key}");
    }
    let ends = scene["openEnds"].as_array().unwrap();
    assert_eq!(ends.len(), 3, "{ends:?}");
    let ghost = open_end(&scene, "c", "out", "unresolved");
    assert_eq!(ghost["count"], 1);
    assert_eq!(ghost["farEnds"], json!(["nowhere"]));
    assert_eq!(ghost["kinds"], json!(["calls"]));
    let loose = open_end(&scene, "c", "out", "noTarget");
    assert_eq!(loose["count"], 1);
    assert_eq!(loose["farEnds"], json!([]));
    assert_eq!(loose["farEndCount"], 0);
    // A node inside a container has its own end, drawn inside the container.
    let inner = open_end(&scene, "a", "out", "unresolved");
    assert_eq!(inner["farEnds"], json!(["gone"]));
    let pkg = bounds(&scene, "pkg");
    for p in inner["points"].as_array().unwrap() {
        assert!(
            inside(
                pkg,
                [p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap(), 0., 0.]
            ),
            "{inner}"
        );
    }
    // Logical direction: the points run from the known node's border outwards, the free end is last, and the flow is left to
    // right, so it lies to the right of the border.
    for o in [ghost, loose, inner] {
        let p = o["points"].as_array().unwrap();
        assert_eq!(p.len(), 2);
        assert!(
            p[1]["x"].as_f64().unwrap() > p[0]["x"].as_f64().unwrap(),
            "{o}"
        );
    }
    // No stub node and no route for an open end; the resolved edges keep their logical direction, also the cycle, the
    // self-loop and the parallel edges.
    assert_eq!(ids(&scene, "nodes"), ids(&hidden, "nodes"));
    let routes = ids(&scene, "routes");
    for gone in ["ghost", "loose", "pghost"] {
        assert!(!routes.contains(gone));
    }
    for (id, s, t) in [
        ("ab", "a", "b"),
        ("ba", "b", "a"),
        ("bb", "b", "b"),
        ("bc1", "b", "c"),
        ("bc2", "b", "c"),
        ("cb", "c", "b"),
    ] {
        let r = find(&scene, "routes", id);
        assert_eq!(
            (r["source"].as_str(), r["target"].as_str()),
            (Some(s), Some(t)),
            "{id}"
        );
    }
}

#[test]
fn all_on_a_whole_graph_equals_unresolved_and_the_graph_of_the_snapshot_is_unchanged() {
    assert_eq!(import(Some("all")), import(Some("unresolved")));
    let export = |options: Option<Value>| {
        let mut s = EngineSession::default();
        let mut request = json!({"op": "import", "graph": graph(), "limit": 100});
        if let Some(o) = options {
            request["options"] = o;
        }
        // A graph with an edge to an id it lacks is an error at the default level.
        let answer = s.run_value(&request);
        (answer["ok"] == true).then(|| s.run_value(&json!({"op": "export"}))["snapshot"].clone())
    };
    assert!(
        export(None).is_none(),
        "a missing target is refused by default"
    );
    let all = export(Some(level("all"))).unwrap();
    let mut s = EngineSession::default();
    s.run_value(&json!({"op": "import", "graph": resolved_graph(), "limit": 100}));
    let plain = s.run_value(&json!({"op": "export"}))["snapshot"].clone();
    // The graph the snapshot keeps is that of the import without the option; the open edges are beside it.
    assert_eq!(all["sourceGraph"], plain["sourceGraph"]);
    assert_eq!(all["graph"], plain["graph"]);
    let kept: BTreeSet<&str> = all["openEdges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["id"].as_str().unwrap())
        .collect();
    assert_eq!(kept, BTreeSet::from(["ghost", "loose", "pghost"]));
}

#[test]
fn a_scope_at_unresolved_draws_neither_stub_nodes_nor_stub_segments() {
    let (mut s, answer) = open(&["c"], 0, Some("unresolved"));
    assert!(!answer["stubs"].as_array().unwrap().is_empty());
    let scene = s.run_value(&json!({"op": "scene"}))["scene"].clone();
    assert_eq!(ids(&scene, "nodes"), BTreeSet::from(["c".to_string()]));
    let kinds: BTreeSet<&str> = scene["openEnds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["end"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, BTreeSet::from(["unresolved", "noTarget"]));
    assert!(scene.get("stubs").is_none());
}

#[test]
fn a_scope_at_all_draws_the_stubs_as_greyed_nodes_at_their_place_in_the_hierarchy() {
    for (anchors, hops) in [(vec!["c"], 0), (vec!["b"], 0), (vec!["a", "c"], 0)] {
        let (mut s, answer) = open(&anchors, hops, Some("all"));
        let scene = s.run_value(&json!({"op": "scene"}))["scene"].clone();
        assert_eq!(scene, answer["scene"], "{anchors:?}");
        let stubs: BTreeSet<String> = answer["stubs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["id"].as_str().unwrap().to_string())
            .collect();
        assert!(!stubs.is_empty());
        // The members are the anchors (hops 0) and nothing else.
        let members: BTreeSet<String> = anchors.iter().map(|a| a.to_string()).collect();
        // Exactly the stubs are listed in `stubs`, and every member and stub is a node of the scene.
        let marked = stub_ids(&scene);
        assert_eq!(marked, stubs, "{anchors:?}");
        assert_eq!(ids(&scene, "nodes"), &stubs | &members, "{anchors:?}");
        // Their place in the hierarchy is the store's: every node's parent is its parent in the full graph, and sits inside it.
        let full = graph();
        for n in scene["nodes"].as_array().unwrap() {
            let id = n["id"].as_str().unwrap();
            let original = full["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|o| o["id"] == id)
                .unwrap();
            let parent = |v: &Value| v.get("parentId").filter(|p| !p.is_null()).cloned();
            assert_eq!(parent(n), parent(original), "{id}");
            if let Some(p) = n["parentId"].as_str() {
                assert!(inside(bounds(&scene, p), bounds(&scene, id)), "{id} in {p}");
            }
        }
        // Boundary edges to stubs are edges of the drawing, in their logical direction; the others are segments.
        for b in answer["boundary"].as_array().unwrap() {
            let id = b["edge"].as_str().unwrap();
            if b["end"] == "stub" {
                let r = find(&scene, "routes", id);
                assert_eq!(r["source"], b["source"], "{id}");
                assert_eq!(r["target"], b["target"], "{id}");
            } else {
                assert!(!ids(&scene, "routes").contains(id), "{id}");
            }
        }
        assert!(scene["openEnds"]
            .as_array()
            .is_none_or(|l| l.iter().all(|o| o["end"] != "stub")));
        let clean = scene["conflicts"].as_array().is_none_or(|c| c.is_empty());
        assert!(clean, "{:?}", scene["conflicts"]);
    }
    // The unresolved and target-less edges of the members keep their segments.
    let (mut s, _) = open(&["c"], 0, Some("all"));
    let scene = s.run_value(&json!({"op": "scene"}))["scene"].clone();
    assert_eq!(
        open_end(&scene, "c", "out", "unresolved")["farEnds"],
        json!(["nowhere"])
    );
    open_end(&scene, "c", "out", "noTarget");
    // b is a stub inside the stub pkg, and c's edges to it run in their direction.
    assert_eq!(find(&scene, "nodes", "b")["parentId"], "pkg");
    assert!(stub_ids(&scene).contains("pkg"));
    assert!(!stub_ids(&scene).contains("c"));
}

#[test]
fn the_scene_at_all_is_the_same_for_a_replica_and_the_stateless_scene() {
    let (mut s, _) = open(&["b"], 0, Some("all"));
    let first = s.run_value(&json!({"op": "scene"}))["scene"].clone();
    let exported = s.run_value(&json!({"op": "export"}));
    let mut replica = EngineSession::default();
    replica.run_value(&json!({"op": "load", "snapshot": exported["snapshot"]}));
    assert_eq!(replica.run_value(&json!({"op": "scene"}))["scene"], first);
    assert_eq!(
        call(json!({"op": "scene", "snapshot": exported["snapshot"]}))["scene"],
        first
    );
}

#[test]
fn a_stub_that_is_loaded_becomes_a_member_and_loses_its_marker() {
    let (mut s, _) = open(&["c"], 0, Some("all"));
    let before = s.run_value(&json!({"op": "scene"}))["scene"].clone();
    assert!(stub_ids(&before).contains("d"));
    let mut blocks: Vec<Value> = Vec::new();
    let mut done = Value::Null;
    for round in 0..20 {
        let answer = s.run_value(
            &json!({"op": "expandScope", "at": ["d"], "hops": 0, "blocks": blocks, "round": round}),
        );
        if answer["error"] != "demand" {
            done = answer;
            break;
        }
        let loaded = call(
            json!({"op": "referenceBlocks", "graph": graph(), "revision": 7,
            "demands": answer["demand"]["blocks"]}),
        );
        blocks.extend(loaded["blocks"].as_array().unwrap().iter().cloned());
    }
    assert_eq!(done["ok"], true, "{done}");
    let after = s.run_value(&json!({"op": "scene"}))["scene"].clone();
    assert!(!stub_ids(&after).contains("d"));
    assert!(stub_ids(&after).contains("b"));
}

// ---- Review of PR #700: what the open ends do under edits and other operations -------------------------------------------

fn imported(level_name: &str) -> EngineSession {
    let mut s = EngineSession::default();
    let answer = s.run_value(
        &json!({"op": "import", "graph": graph(), "limit": 100, "options": level(level_name)}),
    );
    assert_eq!(answer["ok"], true, "{answer}");
    s
}

/// The ids of the edges the snapshot keeps as open edges, and the `openEnds` of its scene as (node, end, count).
fn kept(s: &mut EngineSession) -> (BTreeSet<String>, BTreeSet<String>) {
    let exported = s.run_value(&json!({"op": "export"}));
    let edges = exported["snapshot"]["openEdges"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|e| e["id"].as_str().unwrap().to_string())
                .collect()
        })
        .unwrap_or_default();
    let scene = s.run_value(&json!({"op": "scene"}));
    let ends = scene["scene"]["openEnds"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|e| format!("{}:{}:{}", e["node"], e["end"], e["count"]))
                .collect()
        })
        .unwrap_or_default();
    (edges, ends)
}

#[test]
fn every_operation_that_makes_a_snapshot_keeps_the_open_edges() {
    let mut base = imported("unresolved");
    let (edges, ends) = kept(&mut base);
    assert_eq!(
        edges,
        BTreeSet::from(["ghost", "loose", "pghost"].map(String::from))
    );
    assert_eq!(ends.len(), 3, "{ends:?}");
    let ops = [
        json!({"op": "toggle", "nodeId": "pkg"}),
        json!({"op": "strategy", "nodeId": null, "strategy": "auto"}),
        json!({"op": "direction", "direction": "tb"}),
        json!({"op": "routing", "nodeId": null, "routing": "orthogonal"}),
        json!({"op": "configure", "options": {"appearance": {"showPorts": false, "openEnds": "unresolved"}}}),
        json!({"op": "filter", "hide": {"edgeKinds": ["owns"]}}),
        json!({"op": "reveal", "nodeIds": ["a"]}),
        json!({"op": "settle"}),
        json!({"op": "refine"}),
        json!({"op": "refine", "threads": 2}),
        json!({"op": "move", "gestureId": "g", "seq": 1, "phase": "begin", "node": "c", "position": {"x": 5.0, "y": 5.0}}),
        json!({"op": "pin", "nodeId": "c"}),
    ];
    for op in ops {
        let mut s = imported("unresolved");
        let answer = s.run_value(&op);
        assert_eq!(answer["ok"], true, "{op}: {answer}");
        // A collapsed container takes the ends of what it holds, so the ends are compared by their number.
        let (now, drawn) = kept(&mut s);
        assert_eq!((&now, drawn.len()), (&edges, ends.len()), "after {op}");
        // Through a snapshot that left the session and came back.
        let exported = s.run_value(&json!({"op": "export"}))["snapshot"].clone();
        let mut again = EngineSession::default();
        let loaded = again.run_value(&json!({"op": "load", "snapshot": exported}));
        assert_eq!(loaded["ok"], true, "{loaded}");
        assert_eq!(
            kept(&mut again),
            (now, drawn),
            "after {op} and export, load"
        );
    }
}

#[test]
fn the_stateless_operations_carry_the_open_edges_too() {
    let imported = call(
        json!({"op": "import", "graph": graph(), "limit": 100, "options": level("unresolved")}),
    );
    let snapshot = imported["snapshot"].clone();
    let (r, l) = (
        snapshot["revision"].clone(),
        snapshot["layoutVersion"].clone(),
    );
    let edit = |op: Value| {
        let mut request =
            json!({"snapshot": snapshot, "expectedRevision": r, "expectedLayoutVersion": l});
        for (k, v) in op.as_object().unwrap() {
            request[k] = v.clone();
        }
        call(request)
    };
    for op in [
        json!({"op": "toggle", "nodeId": "pkg"}),
        json!({"op": "direction", "direction": "tb"}),
        json!({"op": "strategy", "nodeId": null, "strategy": "auto"}),
        json!({"op": "configure", "options": {"appearance": {"showPorts": false, "openEnds": "unresolved"}}}),
        json!({"op": "filter", "hide": {"edgeKinds": ["owns"]}}),
        json!({"op": "refine"}),
        json!({"op": "settle"}),
    ] {
        let answer = edit(op.clone());
        assert_eq!(answer["ok"], true, "{op}: {answer}");
        assert_eq!(
            answer["snapshot"]["openEdges"].as_array().map(Vec::len),
            Some(3),
            "{op}"
        );
        let scene = call(json!({"op": "scene", "snapshot": answer["snapshot"]}));
        assert_eq!(
            scene["scene"]["openEnds"].as_array().map(Vec::len),
            Some(3),
            "{op}"
        );
    }
}

#[test]
fn a_patch_that_touches_an_open_edge_is_refused_with_the_reason() {
    let touching = [
        json!({"removeEdges": ["ghost"]}),
        json!({"removeEdges": ["loose"]}),
        json!({"removeNodes": ["c"]}),
        json!({"removeNodes": ["pkg"]}),
        json!({"nodes": [node("nowhere", None)]}),
        json!({"edges": [edge("ghost", "calls", "a", Some("b"))]}),
        json!({"changeEdges": [{"id": "ghost", "target": "d"}]}),
    ];
    for patch in touching {
        let mut s = imported("unresolved");
        let before = kept(&mut s);
        let answer = s.run_value(&json!({"op": "patch", "patch": patch}));
        assert_eq!(answer["ok"], false, "{patch}: {answer}");
        let message = answer["error"].to_string();
        assert!(
            message.contains("open edge") && message.contains("openEnds"),
            "{patch}: the refusal names the reason: {answer}"
        );
        assert_eq!(
            kept(&mut s),
            before,
            "{patch}: a refused patch changes nothing"
        );
    }
}

#[test]
fn a_patch_that_touches_no_open_edge_applies_and_the_open_edges_stay() {
    let mut s = imported("unresolved");
    let before = kept(&mut s);
    let answer = s.run_value(&json!({"op": "patch", "patch": {
        "nodes": [node("e", None)], "edges": [edge("de", "calls", "d", Some("e"))], "removeEdges": ["cd"]}}));
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(kept(&mut s), before);
}

#[test]
fn an_edge_with_neither_end_in_the_graph_is_refused_at_every_level() {
    for l in ["hidden", "unresolved", "all"] {
        let mut g = resolved_graph();
        g["edges"]
            .as_array_mut()
            .unwrap()
            .push(edge("orphan", "calls", "nobody", Some("nowhere")));
        let answer = call(json!({"op": "import", "graph": g, "limit": 100, "options": level(l)}));
        assert_eq!(answer["ok"], false, "{l}: {answer}");
        assert!(
            answer.to_string().contains("Missing source"),
            "{l}: {answer}"
        );
        // Also with a source that is missing and no target: the same refusal as by default.
        let mut g = resolved_graph();
        g["edges"]
            .as_array_mut()
            .unwrap()
            .push(edge("orphan", "calls", "nobody", None));
        let answer = call(json!({"op": "import", "graph": g, "limit": 100, "options": level(l)}));
        assert_eq!(answer["ok"], false, "{l}: {answer}");
    }
}

#[test]
fn the_boolean_form_names_the_levels_in_its_refusal() {
    for bad in [json!(true), json!(false), json!(null), json!("all ")] {
        let answer = call(
            json!({"op": "import", "graph": resolved_graph(), "limit": 100,
            "options": {"appearance": {"openEnds": bad}}}),
        );
        assert_eq!(answer["ok"], false, "{bad}: {answer}");
        let text = answer.to_string();
        assert!(
            text.contains("openEnds")
                && text.contains("hidden")
                && text.contains("unresolved")
                && text.contains("all"),
            "{bad}: {text}"
        );
    }
}

#[test]
fn export_and_load_round_trip_the_open_edges() {
    let mut s = imported("all");
    let before = kept(&mut s);
    let exported = s.run_value(&json!({"op": "export"}))["snapshot"].clone();
    assert_eq!(exported["openEdges"].as_array().map(Vec::len), Some(3));
    let mut other = EngineSession::default();
    let loaded = other.run_value(&json!({"op": "load", "snapshot": exported}));
    assert_eq!(loaded["ok"], true, "{loaded}");
    assert_eq!(kept(&mut other), before);
    // Without the option nothing is added to the snapshot.
    let mut plain = EngineSession::default();
    plain.run_value(&json!({"op": "import", "graph": resolved_graph(), "limit": 100}));
    let snapshot = plain.run_value(&json!({"op": "export"}))["snapshot"].clone();
    assert!(snapshot.get("openEdges").is_none());
}
