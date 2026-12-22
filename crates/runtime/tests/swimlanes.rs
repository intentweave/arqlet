//! Provisional (#1115): the option `swimlanes`. The lanes of a pool are parallel stripes across its flow, in a fixed order,
//! over one rank grid: every lane has the pool's extent along the flow, the stripes do not overlap, the nodes of every lane
//! are ranked together (a rank has one place along the flow for all lanes), and the drawing is as valid as before. The
//! requests and answers go through `dispatch`, on a benchmark input (`bpmn-pools`) and a small graph with a cycle, a
//! self-loop and parallel edges. The expected stripes come from the source graph's containers, not from the layout.
use arqlet_model::Snapshot;
use arqlet_runtime::dispatch;
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn bpmn() -> Value {
    let path = format!(
        "{}/../../benchmarks/inputs/bpmn-pools.json",
        env!("CARGO_MANIFEST_DIR")
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// Two pools: `pool:p` with three lanes (a cycle across them, a self-loop and parallel edges), and `pool:q` with two plain
/// nodes. The lanes carry a `tb` direction, which a stripe does not use.
fn small() -> Value {
    let node = |id: &str, kind: &str, parent: Option<&str>| json!({"id": id, "kind": kind, "label": id, "parentId": parent});
    let edge =
        |id: &str, s: &str, t: &str| json!({"id": id, "kind": "flow", "source": s, "target": t});
    json!({
        "defaultDirection": "lr",
        "containerDirections": {"pool:p": "lr", "pool:q": "lr", "lane:a": "tb"},
        "nodes": [
            node("pool:p", "container", None), node("lane:a", "container", Some("pool:p")),
            node("lane:b", "container", Some("pool:p")), node("lane:c", "container", Some("pool:p")),
            node("pool:q", "container", None),
            node("a1", "task", Some("lane:a")), node("a2", "task", Some("lane:a")), node("a3", "task", Some("lane:a")),
            node("b1", "task", Some("lane:b")), node("b2", "task", Some("lane:b")),
            node("c1", "task", Some("lane:c")), node("c2", "task", Some("lane:c")),
            node("q1", "task", Some("pool:q")), node("q2", "task", Some("pool:q"))
        ],
        "edges": [
            edge("e1", "a1", "b1"), edge("e2", "b1", "c1"), edge("e3", "c1", "a2"), edge("e4", "a2", "a1"),
            edge("e5", "a1", "a1"), edge("e6", "b1", "b2"), edge("e7", "b1", "b2"), edge("e8", "a3", "c2"),
            edge("e9", "b2", "q1"), edge("e10", "q1", "q2")
        ]
    })
}

fn import(graph: &Value, swimlanes: Option<Value>) -> Snapshot {
    let options = swimlanes.map_or(json!({}), |s| json!({"swimlanes": s}));
    let r = call(json!({"op": "import", "graph": graph, "limit": 100, "options": options}));
    assert_eq!(r["ok"], true, "{r}");
    serde_json::from_value(r["snapshot"].clone()).unwrap()
}

/// The pools and their lanes as the source graph has them, in the data's order: (pool, lanes), every lane a container
/// whose id is in `lanes`.
fn pools(graph: &Value, lanes: &[&str]) -> Vec<(String, Vec<String>)> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for n in graph["nodes"].as_array().unwrap() {
        let id = n["id"].as_str().unwrap();
        if lanes.contains(&id) {
            out.entry(n["parentId"].as_str().unwrap().to_string())
                .or_default()
                .push(id.to_string());
        }
    }
    out.into_iter().collect()
}

fn scene_lanes(s: &Snapshot) -> Vec<Value> {
    let r = call(json!({"op": "scene", "snapshot": s}));
    assert_eq!(r["ok"], true, "{r}");
    r["scene"]["membershipLanes"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// The stripes of a pool, in the order they stand across the flow, as (id, along-lo, along-hi, across-lo, across-hi).
fn stripes(lanes: &[Value], pool: &str) -> Vec<(String, f64, f64, f64, f64)> {
    let mut out: Vec<_> = lanes
        .iter()
        .filter(|l| l["area"] == pool)
        .map(|l| {
            let r = &l["rect"];
            let f = |k: &str| r[k].as_f64().unwrap();
            assert_eq!(l["vertical"], false, "the pools flow from left to right");
            (
                l["group"].as_str().unwrap().to_string(),
                f("x"),
                f("x") + f("width"),
                f("y"),
                f("y") + f("height"),
            )
        })
        .collect();
    out.sort_by(|a, b| a.3.total_cmp(&b.3));
    out
}

fn check(graph: &Value, s: &Snapshot, lanes: &[&str], expected: &BTreeMap<String, Vec<String>>) {
    let at = arqlet_layout::absolute_all(&s.graph, &s.boxes);
    let scene = scene_lanes(s);
    for (pool, _) in pools(graph, lanes) {
        let order = &expected[&pool];
        let found = stripes(&scene, &pool);
        // The stripes stand in the given order, and no other lane is there.
        assert_eq!(
            found.iter().map(|f| f.0.clone()).collect::<Vec<_>>(),
            *order,
            "{pool}"
        );
        // Every stripe spans the pool's full extent along the flow, the same one for all, inside the pool's box.
        let p = &at[pool.as_str()];
        for f in &found {
            assert!(
                (f.1 - found[0].1).abs() < 1e-6 && (f.2 - found[0].2).abs() < 1e-6,
                "{f:?}"
            );
            assert!(
                f.1 >= p.x - 1e-6 && f.2 <= p.x + p.width + 1e-6,
                "{f:?} in {p:?}"
            );
        }
        // They do not overlap across the flow, and hold the boxes of the nodes the source graph puts in the lane.
        for pair in found.windows(2) {
            assert!(pair[0].4 <= pair[1].3 + 1e-6, "{pair:?}");
        }
        for f in &found {
            for n in graph["nodes"].as_array().unwrap() {
                if n["parentId"] == f.0.as_str() {
                    let b = &at[n["id"].as_str().unwrap()];
                    assert!(
                        b.y >= f.3 - 1e-6 && b.y + b.height <= f.4 + 1e-6,
                        "{} outside {}",
                        n["id"],
                        f.0
                    );
                }
            }
        }
    }
}

/// The nodes of one rank of a pool's plan stand at one place along the flow (left sides, the flow runs along x), whatever
/// their lane.
fn check_grid(s: &Snapshot, pool: &str) {
    let at = arqlet_layout::absolute_all(&s.graph, &s.boxes);
    let plan = &s.layered_plans[pool];
    assert!(!plan.vertical);
    let mut shared = 0;
    for rank in &plan.ranks {
        let xs: Vec<f64> = rank
            .iter()
            .filter_map(|id| at.get(id))
            .map(|b| b.x + b.width / 2.)
            .collect();
        if xs.len() > 1 {
            shared += 1;
            assert!(
                xs.windows(2).all(|w| (w[0] - w[1]).abs() < 1.),
                "{rank:?}: {xs:?}"
            );
        }
    }
    assert!(shared > 0, "a rank with nodes of several lanes");
}

/// The shared metrics of a snapshot's drawing (`op: "metrics"`): its absolute boxes and its routes.
fn measured(s: &Snapshot) -> Value {
    let at = arqlet_layout::absolute_all(&s.graph, &s.boxes);
    let parents: std::collections::BTreeSet<&str> = s
        .graph
        .nodes
        .iter()
        .filter_map(|n| n.parent_id.as_deref())
        .collect();
    let nodes: Vec<Value> = s.graph.nodes.iter().map(|n| {
        let b = &at[&n.id];
        json!({"id": n.id, "parentId": n.parent_id, "container": parents.contains(n.id.as_str()),
            "x": b.x, "y": b.y, "width": b.width, "height": b.height})
    }).collect();
    let edges: Vec<Value> = s
        .graph
        .edges
        .iter()
        .map(|e| {
            let r = s.routes.iter().find(|r| r.id == e.id).unwrap();
            json!({"id": e.id, "source": e.source, "target": e.target, "points": r.points})
        })
        .collect();
    let m = call(json!({"op": "metrics", "drawing": {"nodes": nodes, "edges": edges}}));
    assert_eq!(m["ok"], true, "{m}");
    m["metrics"].clone()
}

fn check_valid(s: &Snapshot) {
    assert!(s.geometry_issues.is_empty(), "{:?}", s.geometry_issues);
    assert_eq!(measured(s)["lineNodeHits"], 0);
    // Every edge keeps its logical direction: its route starts at the source's box and ends at the target's.
    let at = arqlet_layout::absolute_all(&s.graph, &s.boxes);
    for e in &s.graph.edges {
        let r = s
            .routes
            .iter()
            .find(|r| r.id == e.id)
            .unwrap_or_else(|| panic!("no route for {}", e.id));
        let near = |p: &arqlet_model::Point, id: &str| {
            let b = &at[id];
            p.x >= b.x - 2.
                && p.x <= b.x + b.width + 2.
                && p.y >= b.y - 2.
                && p.y <= b.y + b.height + 2.
        };
        assert!(
            near(&r.points[0], &e.source),
            "{} starts away from its source",
            e.id
        );
        assert!(
            near(r.points.last().unwrap(), e.target.as_ref().unwrap()),
            "{} ends away from its target",
            e.id
        );
    }
}

#[test]
fn the_lanes_of_bpmn_pools_are_stripes_in_the_data_order() {
    let g = bpmn();
    let lanes = ["lane:sales", "lane:fulfilment"];
    let s = import(&g, Some(json!({"containers": lanes})));
    let expected = BTreeMap::from([("pool:shop".to_string(), lanes.map(String::from).to_vec())]);
    check(&g, &s, &lanes, &expected);
    check_grid(&s, "pool:shop");
    check_valid(&s);
    // The source graph is not changed: the lanes are still its containers.
    let source = s.source_graph.as_ref().unwrap();
    assert!(source.nodes.iter().any(|n| n.id == "lane:sales"));
}

#[test]
fn a_small_graph_with_a_cycle_a_self_loop_and_parallel_edges_in_a_given_order() {
    let g = small();
    let lanes = ["lane:a", "lane:b", "lane:c"];
    // The data's order first, then an explicit order.
    let s = import(&g, Some(json!({"kinds": [], "containers": lanes})));
    check(
        &g,
        &s,
        &lanes,
        &BTreeMap::from([("pool:p".to_string(), lanes.map(String::from).to_vec())]),
    );
    check_grid(&s, "pool:p");
    check_valid(&s);
    let order = ["lane:c", "lane:a", "lane:b"];
    let s = import(
        &g,
        Some(json!({"containers": lanes, "order": {"pool:p": order}})),
    );
    check(
        &g,
        &s,
        &lanes,
        &BTreeMap::from([("pool:p".to_string(), order.map(String::from).to_vec())]),
    );
    check_grid(&s, "pool:p");
    check_valid(&s);
}

#[test]
fn lanes_are_found_by_kind_and_the_drawing_is_the_same() {
    let mut g = small();
    for n in g["nodes"].as_array_mut().unwrap() {
        if n["id"].as_str().unwrap().starts_with("lane:") {
            n["kind"] = json!("lane");
        }
    }
    let by_kind = import(&g, Some(json!({"kinds": ["lane"]})));
    let by_id = import(
        &g,
        Some(json!({"containers": ["lane:a", "lane:b", "lane:c"]})),
    );
    assert_eq!(by_kind.boxes, by_id.boxes);
    assert_eq!(
        serde_json::to_value(&by_kind.routes).unwrap(),
        serde_json::to_value(&by_id.routes).unwrap()
    );
}

#[test]
fn the_pool_is_one_layered_area_and_the_option_survives_a_change_of_options() {
    let g = small();
    let lanes = json!({"containers": ["lane:a", "lane:b", "lane:c"]});
    let s = import(&g, Some(lanes.clone()));
    // The lanes are not areas of their own: their nodes are children of the pool in the view.
    assert!(s.graph.nodes.iter().all(|n| !n.id.starts_with("lane:")));
    // Configured away, the lanes are ordinary containers again; configured back, the stripes return.
    let off = call(
        json!({"op": "configure", "snapshot": s, "expectedRevision": s.revision,
        "expectedLayoutVersion": s.layout_version, "options": {"swimlanes": null}}),
    );
    assert_eq!(off["ok"], true, "{off}");
    let plain: Snapshot = serde_json::from_value(off["snapshot"].clone()).unwrap();
    assert!(plain.options.swimlanes.is_none());
    assert!(plain.graph.nodes.iter().any(|n| n.id == "lane:a"));
    assert!(scene_lanes(&plain).is_empty());
    let on = call(
        json!({"op": "configure", "snapshot": plain, "expectedRevision": plain.revision,
        "expectedLayoutVersion": plain.layout_version, "options": {"swimlanes": lanes}}),
    );
    assert_eq!(on["ok"], true, "{on}");
    let back: Snapshot = serde_json::from_value(on["snapshot"].clone()).unwrap();
    let all = ["lane:a", "lane:b", "lane:c"];
    check(
        &g,
        &back,
        &all,
        &BTreeMap::from([("pool:p".to_string(), all.map(String::from).to_vec())]),
    );
}

#[test]
fn an_edge_that_ends_at_a_lane_is_refused_and_off_the_option_is_not_written() {
    let mut g = small();
    g["edges"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "bad", "kind": "flow", "source": "a1", "target": "lane:b"}));
    let r = call(
        json!({"op": "import", "graph": g, "limit": 100, "options": {"swimlanes": {"containers": ["lane:b"]}}}),
    );
    assert_eq!(r["ok"], false, "{r}");
    assert!(r["error"].as_str().unwrap().contains("lane:b"), "{r}");
    let off = serde_json::to_value(import(&small(), None).options).unwrap();
    assert!(off.get("swimlanes").is_none());
}

#[test]
fn a_patch_and_a_refinement_keep_the_stripes() {
    let g = small();
    let lanes = ["lane:a", "lane:b", "lane:c"];
    let expected = BTreeMap::from([("pool:p".to_string(), lanes.map(String::from).to_vec())]);
    let s = import(&g, Some(json!({"containers": lanes})));
    // A node into a lane, with edges to the other lanes: the lane of the source graph is where it stands.
    let patched = call(
        json!({"op": "patch", "snapshot": s, "expectedRevision": s.revision, "expectedLayoutVersion": s.layout_version,
        "patch": {"nodes": [{"id": "c3", "kind": "task", "label": "c3", "parentId": "lane:c"}],
            "edges": [{"id": "e11", "kind": "flow", "source": "b2", "target": "c3"}, {"id": "e12", "kind": "flow", "source": "c3", "target": "a3"}]}}),
    );
    assert_eq!(patched["ok"], true, "{patched}");
    let p: Snapshot = serde_json::from_value(patched["snapshot"].clone()).unwrap();
    assert!(p.boxes.contains_key("c3"));
    let mut grown = g.clone();
    grown["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "c3", "kind": "task", "label": "c3", "parentId": "lane:c"}));
    check(&grown, &p, &lanes, &expected);
    let refined = call(
        json!({"op": "refine", "snapshot": p, "expectedRevision": p.revision, "expectedLayoutVersion": p.layout_version}),
    );
    assert_eq!(refined["ok"], true, "{refined}");
    let r: Snapshot = serde_json::from_value(refined["snapshot"].clone()).unwrap();
    check(&grown, &r, &lanes, &expected);
}
