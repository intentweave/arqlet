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

// Collapsing a lane (#1115): `toggle` of a lane id (or of its box) under `swimlanes`. The lane's stripe stays in its place
// in the pool as a thin stripe that holds one aggregate node, its members' edges to other lanes are aggregated routes to it
// with weight and members, and a second toggle opens the lane again (the answer a fresh import gives).

const LANES: [&str; 3] = ["lane:a", "lane:b", "lane:c"];

fn open_small() -> Snapshot {
    import(&small(), Some(json!({"containers": LANES})))
}

fn toggled(s: &Snapshot, id: &str) -> Snapshot {
    let r = call(
        json!({"op": "toggle", "nodeId": id, "snapshot": s, "expectedRevision": s.revision, "expectedLayoutVersion": s.layout_version}),
    );
    assert_eq!(r["ok"], true, "{r}");
    serde_json::from_value(r["snapshot"].clone()).unwrap()
}

fn boxed(lane: &str) -> String {
    format!("membership:swimlanes/{lane}")
}

/// The oracle: the edges of `graph` with the members of the collapsed lanes replaced by the box of their lane, the edges
/// inside a collapsed lane dropped, as the number of edges per (source, target) pair, the logical direction kept.
fn expected_pairs(graph: &Value, collapsed: &[&str]) -> BTreeMap<(String, String), usize> {
    let parent: BTreeMap<&str, &str> = graph["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|n| Some((n["id"].as_str()?, n["parentId"].as_str()?)))
        .collect();
    let stand = |n: &str| match parent.get(n) {
        Some(l) if collapsed.contains(l) => boxed(l),
        _ => n.to_string(),
    };
    let mut out = BTreeMap::new();
    for e in graph["edges"].as_array().unwrap() {
        let (s, t) = (
            stand(e["source"].as_str().unwrap()),
            stand(e["target"].as_str().unwrap()),
        );
        if !(s == t && s.starts_with("membership:")) {
            *out.entry((s, t)).or_insert(0) += 1;
        }
    }
    out
}

/// The scene's routes as the total weight per (source, target) pair, and the members every one carries.
fn scene_pairs(s: &Snapshot) -> BTreeMap<(String, String), usize> {
    let r = call(json!({"op": "scene", "snapshot": s}));
    assert_eq!(r["ok"], true, "{r}");
    let mut out = BTreeMap::new();
    for route in r["scene"]["routes"].as_array().unwrap() {
        let weight = route["weight"].as_u64().unwrap_or(1) as usize;
        let members = route["members"].as_array().map_or(weight, Vec::len);
        assert_eq!(members, weight, "{route}");
        *out.entry((
            route["source"].as_str().unwrap().to_string(),
            route["target"].as_str().unwrap().to_string(),
        ))
        .or_insert(0) += weight;
    }
    out
}

/// The stripes of the pool: in the data's order, the same extent along the flow, no overlap; the box of every node of the
/// view that stands in a lane lies in its stripe. Returns the stripes.
fn check_stripes(s: &Snapshot, pool: &str, order: &[&str]) -> Vec<(String, f64, f64, f64, f64)> {
    let found = stripes(&scene_lanes(s), pool);
    assert_eq!(
        found.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(),
        order
    );
    for f in &found {
        assert!(
            (f.1 - found[0].1).abs() < 1e-6 && (f.2 - found[0].2).abs() < 1e-6,
            "{f:?}"
        );
    }
    for pair in found.windows(2) {
        assert!(pair[0].4 <= pair[1].3 + 1e-6, "{pair:?}");
    }
    let at = arqlet_layout::absolute_all(&s.graph, &s.boxes);
    for f in &found {
        let group = s.graph.memberships.dimension("swimlanes").unwrap();
        let g = group.groups.iter().find(|g| g.id == f.0).unwrap();
        for m in &g.members {
            let b = &at[m.as_str()];
            assert!(
                b.y >= f.3 - 1e-6 && b.y + b.height <= f.4 + 1e-6,
                "{m} outside {}",
                f.0
            );
        }
    }
    found
}

#[test]
fn collapsing_a_lane_keeps_its_stripe_and_aggregates_its_edges() {
    let g = small();
    let open = open_small();
    let before = check_stripes(&open, "pool:p", &LANES);
    let c = toggled(&open, "lane:b");
    assert_eq!(c.options.collapsed_lanes, vec!["lane:b".to_string()]);
    // The lane is one aggregate node (its members hidden); the stripe keeps its place and its extent along the flow.
    let b = c
        .graph
        .nodes
        .iter()
        .find(|n| n.id == boxed("lane:b"))
        .unwrap();
    assert_eq!(b.parent_id.as_deref(), Some("pool:p"));
    assert!(c.collapsed_ids.contains(&boxed("lane:b")));
    assert!(c.graph.nodes.iter().all(|n| n.id != "b1" && n.id != "b2"));
    let after = check_stripes(&c, "pool:p", &LANES);
    assert!(after[1].4 - after[1].3 <= before[1].4 - before[1].3 + 1e-6);
    // Aggregated routes in the logical direction, with weight, against the oracle from the source graph.
    assert_eq!(scene_pairs(&c), expected_pairs(&g, &["lane:b"]));
    assert!(scene_pairs(&c).contains_key(&("a1".into(), boxed("lane:b"))));
    assert!(scene_pairs(&c).contains_key(&(boxed("lane:b"), "c1".into())));
    check_valid(&c);
    check_grid(&c, "pool:p");
    // The box names the lane as well as the lane's id; the source graph is unchanged.
    let by_box = toggled(&open, &boxed("lane:b"));
    assert_eq!(by_box.boxes, c.boxes);
    assert!(c
        .source_graph
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .any(|n| n.id == "lane:b"));
    // Open again: the drawing a fresh import gives, and no trace in the options.
    let back = toggled(&c, "lane:b");
    assert!(back.options.collapsed_lanes.is_empty());
    assert_eq!(back.boxes, open.boxes);
    assert_eq!(
        serde_json::to_value(&back.routes).unwrap(),
        serde_json::to_value(&open.routes).unwrap()
    );
    assert!(serde_json::to_value(&back.options)
        .unwrap()
        .get("collapsedLanes")
        .is_none());
}

#[test]
fn several_lanes_collapse_at_once_with_a_cycle_a_self_loop_and_parallel_edges() {
    let g = small();
    let open = open_small();
    for set in [
        &["lane:a"][..],
        &["lane:c"],
        &["lane:a", "lane:c"],
        &LANES[..],
    ] {
        let mut s = open.clone();
        for l in set {
            s = toggled(&s, l);
        }
        assert_eq!(s.options.collapsed_lanes.len(), set.len());
        assert_eq!(scene_pairs(&s), expected_pairs(&g, set), "{set:?}");
        check_stripes(&s, "pool:p", &LANES);
        check_valid(&s);
        // The other pool is not touched.
        assert!(s.boxes.contains_key("q1") && s.boxes.contains_key("q2"));
        // Opened in another order: the same as the open lane.
        for l in set.iter().rev() {
            s = toggled(&s, l);
        }
        assert_eq!(s.boxes, open.boxes, "{set:?}");
    }
}

#[test]
fn an_empty_lane_is_no_container_and_a_pool_collapses_as_before() {
    let mut g = small();
    g["nodes"].as_array_mut().unwrap().push(
        json!({"id": "lane:empty", "kind": "container", "label": "empty", "parentId": "pool:p"}),
    );
    let s = import(
        &g,
        Some(json!({"containers": ["lane:a", "lane:b", "lane:c", "lane:empty"]})),
    );
    let r = call(
        json!({"op": "toggle", "nodeId": "lane:empty", "snapshot": s, "expectedRevision": s.revision, "expectedLayoutVersion": s.layout_version}),
    );
    assert_eq!(r["ok"], false, "{r}");
    assert_eq!(r["error"], "Not a container");
    // A pool still collapses as the container it is; its lanes are in it.
    let p = toggled(&s, "pool:q");
    assert!(p.collapsed_ids.contains(&"pool:q".to_string()));
    assert!(p.options.collapsed_lanes.is_empty());
}

#[test]
fn a_collapsed_lane_survives_a_patch_a_refinement_and_a_change_of_options() {
    let g = small();
    let c = toggled(&open_small(), "lane:b");
    let patched = call(
        json!({"op": "patch", "snapshot": c, "expectedRevision": c.revision, "expectedLayoutVersion": c.layout_version,
        "patch": {"nodes": [{"id": "b3", "kind": "task", "label": "b3", "parentId": "lane:b"},
                            {"id": "c3", "kind": "task", "label": "c3", "parentId": "lane:c"}],
            "edges": [{"id": "e11", "kind": "flow", "source": "b3", "target": "c3"}, {"id": "e12", "kind": "flow", "source": "c3", "target": "b2"},
                      {"id": "e13", "kind": "flow", "source": "b3", "target": "b1"}]}}),
    );
    assert_eq!(patched["ok"], true, "{patched}");
    let p: Snapshot = serde_json::from_value(patched["snapshot"].clone()).unwrap();
    let mut grown = g.clone();
    grown["nodes"].as_array_mut().unwrap().extend([
        json!({"id": "b3", "kind": "task", "label": "b3", "parentId": "lane:b"}),
        json!({"id": "c3", "kind": "task", "label": "c3", "parentId": "lane:c"}),
    ]);
    grown["edges"].as_array_mut().unwrap().extend([
        json!({"id": "e11", "kind": "flow", "source": "b3", "target": "c3"}),
        json!({"id": "e12", "kind": "flow", "source": "c3", "target": "b2"}),
        json!({"id": "e13", "kind": "flow", "source": "b3", "target": "b1"}),
    ]);
    assert_eq!(p.options.collapsed_lanes, vec!["lane:b".to_string()]);
    assert!(p.graph.nodes.iter().all(|n| n.id != "b3"));
    assert_eq!(scene_pairs(&p), expected_pairs(&grown, &["lane:b"]));
    check_stripes(&p, "pool:p", &LANES);
    check_valid(&p);
    let refined = call(
        json!({"op": "refine", "snapshot": p, "expectedRevision": p.revision, "expectedLayoutVersion": p.layout_version}),
    );
    assert_eq!(refined["ok"], true, "{refined}");
    let r: Snapshot = serde_json::from_value(refined["snapshot"].clone()).unwrap();
    assert_eq!(r.options.collapsed_lanes, vec!["lane:b".to_string()]);
    assert_eq!(scene_pairs(&r), expected_pairs(&grown, &["lane:b"]));
    check_stripes(&r, "pool:p", &LANES);
    check_valid(&r);
    // Swimlanes off: the collapsed lane is no state any more; the lanes are containers again.
    let off = call(
        json!({"op": "configure", "snapshot": r, "expectedRevision": r.revision,
        "expectedLayoutVersion": r.layout_version, "options": {"swimlanes": null}}),
    );
    assert_eq!(off["ok"], true, "{off}");
    let plain: Snapshot = serde_json::from_value(off["snapshot"].clone()).unwrap();
    assert!(plain.options.collapsed_lanes.is_empty());
    assert!(plain.graph.nodes.iter().any(|n| n.id == "b3"));
}

#[test]
fn a_lane_of_bpmn_pools_collapses_and_opens_again() {
    let g = bpmn();
    let lanes = ["lane:sales", "lane:fulfilment"];
    let open = import(&g, Some(json!({"containers": lanes})));
    let c = toggled(&open, "lane:sales");
    check_stripes(&c, "pool:shop", &lanes);
    check_valid(&c);
    assert_eq!(scene_pairs(&c), expected_pairs(&g, &["lane:sales"]));
    let back = toggled(&c, "lane:sales");
    assert_eq!(back.boxes, open.boxes);
}
