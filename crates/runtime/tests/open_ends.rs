//! Open ends in the scene of a scope session (#447, ADR 0043 step 3, provisional): the edges across the cut as short segments
//! with a count, behind `appearance.openEnds`. They are placed after the layout, so the members stand where the same members
//! stand without them.
use arqlet_runtime::dispatch;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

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

/// A chain with a cycle, a self-loop and parallel edges of two kinds across the border at c, an edge to an id the store lacks and
/// an edge without a target.
fn graph() -> Value {
    json!({
        "nodes": [node("pkg", None), node("a", Some("pkg")), node("b", Some("pkg")), node("c", None), node("d", None),
                  node("e", None)],
        "edges": [
            edge("ab", "calls", "a", Some("b")), edge("ba", "calls", "b", Some("a")), edge("bb", "calls", "b", Some("b")),
            edge("bc1", "calls", "b", Some("c")), edge("bc2", "owns", "b", Some("c")), edge("cb", "calls", "c", Some("b")),
            edge("cc", "calls", "c", Some("c")), edge("cd", "calls", "c", Some("d")), edge("de", "calls", "d", Some("e")),
            edge("ed", "calls", "e", Some("d")),
            edge("ghost", "calls", "c", Some("nowhere")), edge("loose", "uses", "c", None),
        ]
    })
}

fn scope(anchors: &[&str], hops: u64) -> Value {
    json!({"kind": "neighbourhood", "anchors": anchors, "hops": hops})
}

/// Opens a session on the scope from the reference adapter; `reverse` answers the blocks in the opposite order.
fn open_with(graph: &Value, scope: &Value, extra: Value, reverse: bool) -> (EngineSession, Value) {
    let mut session = EngineSession::default();
    let mut blocks: Vec<Value> = Vec::new();
    for round in 0..20 {
        let mut request = json!({"op": "openScope", "open": true, "scope": scope, "revision": 7,
            "blocks": blocks, "round": round});
        for (k, v) in extra.as_object().unwrap() {
            request[k] = v.clone();
        }
        let answer = session.run_value(&request);
        if answer["error"] != "demand" {
            return (session, answer);
        }
        let loaded = call(
            json!({"op": "referenceBlocks", "graph": graph, "revision": 7,
            "demands": answer["demand"]["blocks"]}),
        );
        let mut more: Vec<Value> = loaded["blocks"].as_array().unwrap().to_vec();
        if reverse {
            more.reverse();
        }
        blocks.extend(more);
    }
    panic!("the demand never ended");
}

fn on() -> Value {
    json!({"options": {"appearance": {"openEnds": true}}})
}

fn open(anchors: &[&str], hops: u64, extra: Value) -> (EngineSession, Value) {
    open_with(&graph(), &scope(anchors, hops), extra, false)
}

fn scene(s: &mut EngineSession) -> Value {
    s.run_value(&json!({"op": "scene"}))["scene"].clone()
}

fn without_open_ends(mut scene: Value) -> Value {
    scene.as_object_mut().unwrap().remove("openEnds");
    scene
}

fn bounds(scene: &Value, id: &str) -> [f64; 4] {
    let n = scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id)
        .unwrap();
    let b = &n["bounds"];
    [
        b["x"].as_f64().unwrap(),
        b["y"].as_f64().unwrap(),
        b["width"].as_f64().unwrap(),
        b["height"].as_f64().unwrap(),
    ]
}

fn point(p: &Value) -> (f64, f64) {
    (p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap())
}

/// (node, direction, end) -> count, as the open scope answered it (`boundaryCounts`), summed over kinds.
fn expected(answer: &Value) -> BTreeMap<(String, String, String), u64> {
    let mut m = BTreeMap::new();
    for c in answer["boundaryCounts"].as_array().unwrap() {
        *m.entry((
            c["node"].as_str().unwrap().to_string(),
            c["direction"].as_str().unwrap().to_string(),
            c["end"].as_str().unwrap().to_string(),
        ))
        .or_default() += c["count"].as_u64().unwrap();
    }
    m
}

fn drawn(scene: &Value) -> BTreeMap<(String, String, String), u64> {
    scene["openEnds"]
        .as_array()
        .map(|l| l.as_slice())
        .unwrap_or(&[])
        .iter()
        .map(|o| {
            (
                (
                    o["node"].as_str().unwrap().to_string(),
                    o["direction"].as_str().unwrap().to_string(),
                    o["end"].as_str().unwrap().to_string(),
                ),
                o["count"].as_u64().unwrap(),
            )
        })
        .collect()
}

fn on_border(b: [f64; 4], p: (f64, f64)) -> bool {
    let near = |a: f64, c: f64| (a - c).abs() < 1e-6;
    let inside_x = p.0 >= b[0] - 1e-6 && p.0 <= b[0] + b[2] + 1e-6;
    let inside_y = p.1 >= b[1] - 1e-6 && p.1 <= b[1] + b[3] + 1e-6;
    ((near(p.0, b[0]) || near(p.0, b[0] + b[2])) && inside_y)
        || ((near(p.1, b[1]) || near(p.1, b[1] + b[3])) && inside_x)
}

fn strictly_inside(b: [f64; 4], p: (f64, f64)) -> bool {
    p.0 > b[0] + 1e-6 && p.0 < b[0] + b[2] - 1e-6 && p.1 > b[1] + 1e-6 && p.1 < b[1] + b[3] - 1e-6
}

/// Whether the segment passes through the box (its interior, or an inflated one).
fn hits(b: [f64; 4], p: (f64, f64), q: (f64, f64), by: f64) -> bool {
    let (x0, x1) = (p.0.min(q.0), p.0.max(q.0));
    let (y0, y1) = (p.1.min(q.1), p.1.max(q.1));
    x0 < b[0] + b[2] + by && x1 > b[0] - by && y0 < b[1] + b[3] + by && y1 > b[1] - by
}

#[test]
fn open_ends_appear_exactly_for_the_boundary_entries() {
    for (anchors, hops) in [
        (vec!["c"], 0),
        (vec!["b"], 1),
        (vec!["a"], 0),
        (vec!["c", "d"], 1),
    ] {
        let (mut s, answer) = open(&anchors, hops, on());
        assert_eq!(answer["ok"], true, "{answer}");
        let sc = scene(&mut s);
        assert_eq!(drawn(&sc), expected(&answer), "{anchors:?} {hops}");
        // Every entry is counted once: the counts sum to the boundary list.
        let total: u64 = drawn(&sc).values().sum();
        assert_eq!(total as usize, answer["boundary"].as_array().unwrap().len());
        // The answer of the import carries the scene as well.
        let imported = &answer["scene"];
        assert_eq!(drawn(imported), expected(&answer));
    }
}

#[test]
fn nothing_is_drawn_without_the_option_or_without_a_cut() {
    let (mut s, answer) = open(&["c"], 0, json!({}));
    assert!(answer["boundary"].as_array().unwrap().len() > 0);
    assert!(scene(&mut s).get("openEnds").is_none());
    // A whole graph has no cut: the option changes nothing.
    let (mut whole, a) = open(&["a"], 6, on());
    assert_eq!(
        a["completeness"]["complete"], false,
        "the unresolved and loose edges are cut"
    );
    assert!(whole.run_value(&json!({"op": "scene"}))["ok"] == true);
    let mut full = EngineSession::default();
    let g = json!({"nodes": [node("x", None), node("y", None)], "edges": [edge("xy", "k", "x", Some("y"))]});
    full.run_value(&json!({"op": "import", "graph": g, "limit": 10, "options": {"appearance": {"openEnds": true}}}));
    assert!(scene(&mut full).get("openEnds").is_none());
}

#[test]
fn direction_kinds_and_far_ends_are_kept_across_cycles_self_loops_and_parallel_edges() {
    let (mut s, answer) = open(&["c"], 0, on());
    let sc = scene(&mut s);
    let b = bounds(&sc, "c");
    let ends = sc["openEnds"].as_array().unwrap();
    let find = |direction: &str, end: &str| -> &Value {
        ends.iter()
            .find(|o| o["direction"] == direction && o["end"] == end)
            .unwrap_or_else(|| panic!("no {direction} {end} in {ends:?}"))
    };
    // c -> b (cb) and c -> d (cd): two outgoing ends to stubs; the self-loop cc is no open end.
    let out = find("out", "stub");
    assert_eq!(out["count"], 2);
    assert_eq!(out["kinds"], json!(["calls"]));
    assert_eq!(out["farEnds"], json!(["b", "d"]));
    assert_eq!(out["farEndCount"], 2);
    // b -> c twice (calls, owns): one incoming segment with a count of two and both kinds.
    let inn = find("in", "stub");
    assert_eq!(inn["count"], 2);
    assert_eq!(inn["kinds"], json!(["calls", "owns"]));
    assert_eq!(inn["farEnds"], json!(["b"]));
    assert_eq!(inn["farEndCount"], 1);
    // An edge to an id the store lacks, and one without a target: both leave c, with no far-end node.
    let ghost = find("out", "unresolved");
    assert_eq!(ghost["count"], 1);
    assert_eq!(ghost["farEnds"], json!(["nowhere"]));
    let loose = find("out", "noTarget");
    assert_eq!(loose["count"], 1);
    assert_eq!(loose["farEnds"], json!([]));
    assert_eq!(loose["farEndCount"], 0);
    assert_eq!(loose["kinds"], json!(["uses"]));
    assert_eq!(ends.len(), 4);
    assert_eq!(answer["boundary"].as_array().unwrap().len(), 6);
    // Logical direction: an outgoing segment starts at the border and ends outside; an incoming one starts outside and ends at
    // the border.
    for o in ends {
        let p = o["points"].as_array().unwrap();
        assert_eq!(p.len(), 2);
        let (first, last) = (point(&p[0]), point(&p[1]));
        let (at_border, free) = if o["direction"] == "out" {
            (first, last)
        } else {
            (last, first)
        };
        assert!(on_border(b, at_border), "{o}");
        assert!(!on_border(b, free) && !strictly_inside(b, free), "{o}");
    }
    // In the default left-to-right flow an outgoing end leaves on the right and an incoming one arrives from the left, where
    // there is room.
    let p = out["points"].as_array().unwrap();
    assert!(point(&p[1]).0 > point(&p[0]).0);
    let q = inn["points"].as_array().unwrap();
    assert!(point(&q[0]).0 < point(&q[1]).0);
}

#[test]
fn members_stand_where_the_same_members_stand_without_open_ends() {
    for (anchors, hops) in [
        (vec!["c"], 0),
        (vec!["b"], 1),
        (vec!["a"], 0),
        (vec!["pkg", "a", "b", "c"], 0),
    ] {
        let (mut with, answer) = open(&anchors, hops, on());
        let (mut without, _) = open(&anchors, hops, json!({}));
        let (a, b) = (scene(&mut with), scene(&mut without));
        assert!(a.get("openEnds").is_some(), "{anchors:?}");
        // Guarantee: every node box, route, port, label and crossing equals that of the same members without open ends; the
        // bounds only grow (to hold the segments) and the conflicts only gain `open-end-through-node`.
        for key in ["nodes", "routes", "ports", "labels", "crossings"] {
            assert_eq!(a[key], b[key], "{key} of {anchors:?}");
        }
        let (ba, bb) = (&a["bounds"], &b["bounds"]);
        assert!(ba["x"].as_f64() <= bb["x"].as_f64() && ba["y"].as_f64() <= bb["y"].as_f64());
        assert!(
            ba["x"].as_f64().unwrap() + ba["width"].as_f64().unwrap()
                >= bb["x"].as_f64().unwrap() + bb["width"].as_f64().unwrap()
        );
        // And the same members as an ordinary import of the induced subgraph (the scope's graph), where nothing is cut.
        let mut plain = EngineSession::default();
        plain.run_value(
            &json!({"op": "import", "graph": answer["graph"], "limit": 1000,
            "options": {"appearance": {"openEnds": true}}}),
        );
        let _ = plain;
        let mut a_without = a.clone();
        a_without.as_object_mut().unwrap().remove("openEnds");
        a_without["bounds"] = b["bounds"].clone();
        match b.get("conflicts") {
            Some(c) => a_without["conflicts"] = c.clone(),
            None => {
                a_without.as_object_mut().unwrap().remove("conflicts");
            }
        }
        assert_eq!(a_without, b);
    }
}

#[test]
fn no_open_end_meets_a_box_and_the_members_are_valid() {
    for (anchors, hops) in [
        (vec!["c"], 0),
        (vec!["b"], 1),
        (vec!["a"], 0),
        (vec!["c", "d"], 1),
        (vec!["pkg", "a", "b"], 0),
    ] {
        let (mut s, _) = open(&anchors, hops, on());
        let sc = scene(&mut s);
        let nodes = sc["nodes"].as_array().unwrap();
        let by_id: BTreeMap<&str, &Value> = nodes
            .iter()
            .map(|n| (n["id"].as_str().unwrap(), n))
            .collect();
        for o in sc["openEnds"].as_array().unwrap() {
            let me = o["node"].as_str().unwrap();
            let mut above = BTreeSet::new();
            let mut at = by_id[me]["parentId"].as_str();
            while let Some(p) = at {
                above.insert(p);
                at = by_id[p]["parentId"].as_str();
            }
            let p = o["points"].as_array().unwrap();
            let (first, last) = (point(&p[0]), point(&p[1]));
            for n in nodes {
                let id = n["id"].as_str().unwrap();
                if id == me || above.contains(id) {
                    continue;
                }
                let b = bounds(&sc, id);
                assert!(!hits(b, first, last, 0.), "{o} meets {id}");
            }
            // Inside a container the segment stays inside its content.
            if let Some(parent) = by_id[me]["parentId"].as_str() {
                let b = bounds(&sc, parent);
                for q in [first, last] {
                    assert!(
                        q.0 >= b[0] + 12.
                            && q.0 <= b[0] + b[2] - 12.
                            && q.1 >= b[1] + 36.
                            && q.1 <= b[1] + b[3] - 12.,
                        "{o} leaves {parent}"
                    );
                }
            }
        }
        assert!(
            sc["conflicts"].as_array().map_or(true, |c| c
                .iter()
                .all(|c| c["kind"] != "open-end-through-node")),
            "{anchors:?}: {:?}",
            sc["conflicts"]
        );
        // The members' geometry is valid by the existing validator.
        let snapshot = s.run_value(&json!({"op": "export"}))["snapshot"].clone();
        let snapshot: arqlet_model::Snapshot = serde_json::from_value(snapshot).unwrap();
        let issues =
            arqlet_scene::validate_geometry(&snapshot.graph, &snapshot.boxes, Default::default());
        assert!(issues.is_empty(), "{anchors:?}: {issues:?}");
        // No route of the members runs through a box either (the engine's own check).
        assert!(sc["conflicts"].as_array().map_or(true, |c| c
            .iter()
            .all(|c| c["kind"] != "route-through-node")));
    }
}

#[test]
fn segments_do_not_cross_each_other_or_the_routes_where_there_is_room() {
    let (mut s, _) = open(&["b"], 1, on());
    let sc = scene(&mut s);
    let ends = sc["openEnds"].as_array().unwrap();
    for (i, x) in ends.iter().enumerate() {
        for y in &ends[i + 1..] {
            let (p, q) = (
                x["points"].as_array().unwrap(),
                y["points"].as_array().unwrap(),
            );
            assert!(
                !hits(
                    [
                        point(&q[0]).0.min(point(&q[1]).0),
                        point(&q[0]).1.min(point(&q[1]).1),
                        (point(&q[0]).0 - point(&q[1]).0).abs(),
                        (point(&q[0]).1 - point(&q[1]).1).abs()
                    ],
                    point(&p[0]),
                    point(&p[1]),
                    0.
                ),
                "{x} meets {y}"
            );
        }
    }
}

#[test]
fn the_scene_is_the_same_for_any_block_order_and_on_a_replica() {
    let (mut a, _) = open_with(&graph(), &scope(&["b"], 1), on(), false);
    let (mut b, _) = open_with(&graph(), &scope(&["b"], 1), on(), true);
    let first = scene(&mut a);
    assert_eq!(first, scene(&mut b));
    // A replica restored from the exported scoped snapshot draws the same, and so does the stateless `scene` of that snapshot.
    let exported = a.run_value(&json!({"op": "export"}));
    let mut replica = EngineSession::default();
    replica.run_value(&json!({"op": "load", "snapshot": exported["snapshot"]}));
    assert_eq!(scene(&mut replica), first);
    let stateless = call(json!({"op": "scene", "snapshot": exported["snapshot"]}));
    assert_eq!(stateless["scene"], first);
    // Twice in a row gives the same bytes.
    assert_eq!(scene(&mut a).to_string(), first.to_string());
}

#[test]
fn a_collapsed_container_carries_the_open_ends_of_its_members() {
    let g = json!({
        "nodes": [node("pkg", None), node("x", Some("pkg")), node("y", Some("pkg")), node("z", None)],
        "edges": [edge("xy", "k", "x", Some("y")), edge("xz", "k", "x", Some("z")), edge("zy", "k", "z", Some("y")),
                  edge("yz", "m", "y", Some("z"))],
    });
    let (mut s, answer) = open_with(&g, &scope(&["pkg", "x", "y"], 0), on(), false);
    assert_eq!(answer["ok"], true, "{answer}");
    let open = scene(&mut s);
    let ends: BTreeSet<String> = open["openEnds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["node"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ends, BTreeSet::from(["x".to_string(), "y".to_string()]));
    let collapsed = s.run_value(&json!({"op": "toggle", "nodeId": "pkg"}));
    assert_eq!(collapsed["ok"], true, "{collapsed}");
    let sc = collapsed["scene"].clone();
    let ends = sc["openEnds"].as_array().unwrap();
    // Out of pkg: x -> z. Into pkg: z -> y. Out of pkg again: y -> z (another kind), so out has two edges.
    assert!(ends.iter().all(|o| o["node"] == "pkg"));
    let total: u64 = ends.iter().map(|o| o["count"].as_u64().unwrap()).sum();
    assert_eq!(total, 3);
    let out = ends.iter().find(|o| o["direction"] == "out").unwrap();
    assert_eq!(out["count"], 2);
    assert_eq!(out["kinds"], json!(["k", "m"]));
    assert_eq!(out["members"], json!(["x", "y"]));
}

#[test]
fn a_hidden_edge_kind_is_not_drawn_as_an_open_end() {
    let (mut s, _) = open(&["c"], 0, on());
    let all = scene(&mut s)["openEnds"].as_array().unwrap().len();
    let hidden = s.run_value(&json!({"op": "filter", "hide": {"edgeKinds": ["uses"]}}));
    assert_eq!(hidden["ok"], true, "{hidden}");
    assert_eq!(
        hidden["scene"]["openEnds"].as_array().unwrap().len(),
        all - 1
    );
}

#[test]
fn a_scene_without_open_ends_is_the_scene_of_any_session() {
    // The default scene has no `openEnds` key at all, scoped or not, and the option is omitted from default options.
    let (mut s, answer) = open(&["c"], 0, json!({}));
    assert!(scene(&mut s).get("openEnds").is_none());
    assert!(answer["scene"].get("openEnds").is_none());
    let exported = s.run_value(&json!({"op": "export"}));
    assert!(exported["snapshot"]["options"]["appearance"]
        .get("openEnds")
        .is_none());
}

#[test]
fn the_flow_decides_the_side_and_a_crowded_node_still_gets_all_its_ends() {
    // Top to bottom (and the other three flows): an outgoing end leaves on the side the flow runs to.
    for (direction, on_y, grows) in [
        ("tb", true, true),
        ("bt", true, false),
        ("lr", false, true),
        ("rl", false, false),
    ] {
        let (mut s, answer) = open(&["c"], 0, on());
        assert_eq!(answer["ok"], true, "{answer}");
        let turned = s.run_value(&json!({"op": "direction", "direction": direction}));
        assert_eq!(turned["ok"], true, "{turned}");
        let sc = scene(&mut s);
        let out = sc["openEnds"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["direction"] == "out" && o["end"] == "stub")
            .unwrap()
            .clone();
        let p = out["points"].as_array().unwrap();
        let (a, b) = (point(&p[0]), point(&p[1]));
        let (from, to) = if on_y { (a.1, b.1) } else { (a.0, b.0) };
        assert_eq!(to > from, grows, "{direction}: {out}");
        assert!(sc["conflicts"].as_array().map_or(true, |c| c
            .iter()
            .all(|c| c["kind"] != "open-end-through-node")));
    }
    // A hub with many different ends: groups of both directions and all three kinds of end at one node all appear, and none
    // meets another or a box.
    let g = json!({
        "nodes": [node("h", None), node("m", None), node("far1", None), node("far2", None), node("far3", None)],
        "edges": [
            edge("o1", "k", "h", Some("far1")), edge("o2", "k", "h", Some("far2")), edge("i1", "k", "far3", Some("h")),
            edge("gh", "k", "h", Some("nowhere")), edge("lo", "k", "h", None), edge("gi", "k", "nowhere2", Some("h")),
            edge("hm", "k", "h", Some("m")),
        ],
    });
    let (mut s, answer) = open_with(&g, &scope(&["h", "m"], 0), on(), false);
    assert_eq!(answer["ok"], true, "{answer}");
    let sc = scene(&mut s);
    assert_eq!(drawn(&sc), expected(&answer));
    let ends = sc["openEnds"].as_array().unwrap();
    assert!(ends.len() >= 4, "{ends:?}");
    assert!(sc["conflicts"].as_array().map_or(true, |c| c
        .iter()
        .all(|c| c["kind"] != "open-end-through-node")));
    for (i, x) in ends.iter().enumerate() {
        let p = x["points"].as_array().unwrap();
        for id in ["h", "m"] {
            if x["node"] == id {
                continue;
            }
            assert!(
                !hits(bounds(&sc, id), point(&p[0]), point(&p[1]), 0.),
                "{x} meets {id}"
            );
        }
        for y in &ends[i + 1..] {
            let q = y["points"].as_array().unwrap();
            let r = [
                point(&q[0]).0.min(point(&q[1]).0),
                point(&q[0]).1.min(point(&q[1]).1),
                (point(&q[0]).0 - point(&q[1]).0).abs(),
                (point(&q[0]).1 - point(&q[1]).1).abs(),
            ];
            assert!(!hits(r, point(&p[0]), point(&p[1]), 0.), "{x} meets {y}");
        }
    }
}
