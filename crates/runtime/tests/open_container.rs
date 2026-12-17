//! #917 (provisional): opening a large collapsed container with `start.carry` costs about what the fresh import of the opened view
//! costs. The cost is compared by deterministic counts (the routes the toggle made again, as its diagnostic names them) and by
//! the places: the boxes inside the container are those of the fresh import. Requests and answers through `dispatch`.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn ok(request: Value) -> Value {
    let a = call(request);
    assert_eq!(a["ok"], true, "{a}");
    a
}

/// A bus network (the generator of `benchmarks/bus_network.py`, shortened): `buses` bars of six to ten units each, two units of
/// the previous bus also on the next one, everything in the container `C`; with `neighbours` four small containers wired to
/// twelve units of `C`.
fn network(buses: usize, neighbours: bool) -> Value {
    let mut nodes = vec![json!({"id": "C", "kind": "group", "label": "C"})];
    let mut edges: Vec<Value> = vec![];
    let edge = |s: &str, t: &str, edges: &mut Vec<Value>| {
        let id = format!("e{}", edges.len() + 1);
        edges.push(json!({"id": id, "kind": "connects", "source": s, "target": t}));
    };
    let (mut previous, mut ecu) = (Vec::<String>::new(), 0);
    for k in 0..buses {
        let bus = format!("bus-{k}");
        nodes.push(
            json!({"id": bus, "kind": "bus", "label": bus, "parentId": "C", "shape": "busLine"}),
        );
        let mut mine = Vec::new();
        for _ in 0..(6 + k % 5) {
            let id = format!("ecu-{ecu}");
            nodes.push(json!({"id": id, "kind": "ecu", "label": id, "parentId": "C"}));
            edge(&id, &bus, &mut edges);
            mine.push(id);
            ecu += 1;
        }
        for p in previous.iter().take(2) {
            edge(p, &bus, &mut edges);
        }
        previous = mine;
    }
    if neighbours {
        for d in 0..4 {
            let id = format!("D{d}");
            nodes.push(json!({"id": id, "kind": "group", "label": id}));
            for j in 0..3 {
                let leaf = format!("{id}-n{j}");
                nodes.push(json!({"id": leaf, "kind": "ecu", "label": leaf, "parentId": id}));
                edge(&leaf, &format!("ecu-{}", (d * 3 + j) * 5), &mut edges);
            }
        }
    }
    json!({"defaultDirection": "tb", "nodes": nodes, "edges": edges})
}

/// The routes the toggle made again, from its diagnostic ("Local toggle: made room, N of M boxes moved, R routes made again").
pub fn made_again(snapshot: &Value) -> Option<usize> {
    snapshot["layoutDiagnostics"]
        .as_array()?
        .iter()
        .filter_map(|d| d.as_str()?.strip_prefix("Local toggle: made room, "))
        .find_map(|d| d.split(", ").nth(1)?.split(' ').next()?.parse().ok())
}

/// The answer of opening `C` with `start.carry` and the fresh import of the same opened view.
fn open(buses: usize, neighbours: bool) -> (Value, Value) {
    let graph = network(buses, neighbours);
    let n = graph["nodes"].as_array().unwrap().len();
    let closed = ok(json!({"op": "import", "graph": graph, "limit": n,
        "options": {"levelOfDetail": {"depth": 0}}}))["snapshot"]
        .clone();
    let opened = ok(
        json!({"op": "toggle", "snapshot": closed, "nodeId": "C", "start": {"carry": true},
        "expectedRevision": closed["revision"], "expectedLayoutVersion": closed["layoutVersion"]}),
    );
    // A view that starts abstract lifts its edges; the fresh import of the same view says so.
    let options = if neighbours {
        json!({"liftEdges": true})
    } else {
        json!({})
    };
    let fresh = ok(json!({"op": "import", "graph": graph, "limit": n, "options": options}))
        ["snapshot"]
        .clone();
    (opened, fresh)
}

#[test]
fn opening_a_container_of_a_bus_network_makes_few_routes_again() {
    let (opened, fresh) = open(30, false);
    assert!(opened.get("declined").is_none(), "{}", opened["declined"]);
    let snapshot = &opened["snapshot"];
    // The routes of the area layout are the routes of the opened container: at most a few percent are routed again.
    let routes = network(30, false)["edges"].as_array().unwrap().len();
    let again =
        made_again(snapshot).unwrap_or_else(|| panic!("{:?}", snapshot["layoutDiagnostics"]));
    assert!(
        again * 20 <= routes,
        "{again} routes made again of {routes}"
    );
    // Every box sits where the fresh import puts it, relative to its container.
    for (id, b) in fresh["boxes"].as_object().unwrap() {
        if id != "C" {
            assert_eq!(&snapshot["boxes"][id], b, "{id}");
        }
    }
    assert_eq!(
        snapshot["routes"].as_array().unwrap().len(),
        fresh["routes"].as_array().unwrap().len()
    );
}

#[test]
fn opening_with_neighbours_routes_again_only_the_edges_that_cross() {
    let (opened, _) = open(30, true);
    assert!(opened.get("declined").is_none(), "{}", opened["declined"]);
    let snapshot = &opened["snapshot"];
    let crossing = 12;
    let again =
        made_again(snapshot).unwrap_or_else(|| panic!("{:?}", snapshot["layoutDiagnostics"]));
    assert!(
        again <= 2 * crossing,
        "{again} routes made again for {crossing} crossing edges"
    );
}

/// The geometry of an answer (#917 review): no geometry issue, no route over a leaf box, no two routes on one line, every route
/// from its source's box to its target's box (logical direction), and the same of the fresh import of the opened view.
pub fn assert_geometry(snapshot: &Value, what: &str) {
    let s: arqlet_model::Snapshot = serde_json::from_value(snapshot.clone()).unwrap();
    assert!(
        s.geometry_issues.is_empty(),
        "{what}: {:?}",
        s.geometry_issues
    );
    let m = arqlet_layout::published_metrics(&s).unwrap();
    assert_eq!(m.line_node_hits, 0, "{what}: route over a box");
    assert_eq!(m.shared_line_pairs, 0, "{what}: routes share a line");
    assert_eq!(m.sibling_overlaps + m.cross_branch_overlaps, 0, "{what}");
    let abs = arqlet_layout::absolute_all(&s.graph, &s.boxes);
    let on_border = |p: &arqlet_model::Point, id: &str| {
        let b = &abs[id];
        let inside = p.x >= b.x - 0.5
            && p.x <= b.x + b.width + 0.5
            && p.y >= b.y - 0.5
            && p.y <= b.y + b.height + 0.5;
        let border = (p.x - b.x).abs() < 0.5
            || (p.x - b.x - b.width).abs() < 0.5
            || (p.y - b.y).abs() < 0.5
            || (p.y - b.y - b.height).abs() < 0.5;
        inside && border
    };
    for e in s.graph.edges.iter().filter(|e| e.target.is_some()) {
        let Some(r) = s.routes.iter().find(|r| r.id == e.id) else {
            continue; // a tap of a bus line is drawn by the bar
        };
        let t = e.target.as_ref().unwrap();
        assert!(
            on_border(&r.points[0], &e.source),
            "{what}: {} source",
            e.id
        );
        assert!(
            on_border(r.points.last().unwrap(), t),
            "{what}: {} target",
            e.id
        );
    }
}

/// Opens `C` of `graph` (closed at depth 0) with `start.carry`; the geometry of the answer is checked, and a declined open is
/// not one that the test accepts.
fn open_checked(graph: Value, what: &str) -> Value {
    let n = graph["nodes"].as_array().unwrap().len();
    let closed = ok(json!({"op": "import", "graph": graph, "limit": n,
        "options": {"levelOfDetail": {"depth": 0}}}))["snapshot"]
        .clone();
    let opened = ok(
        json!({"op": "toggle", "snapshot": closed, "nodeId": "C", "start": {"carry": true},
        "expectedRevision": closed["revision"], "expectedLayoutVersion": closed["layoutVersion"]}),
    );
    assert!(
        opened.get("declined").is_none(),
        "{what}: {}",
        opened["declined"]
    );
    assert!(
        made_again(&opened["snapshot"]).is_some(),
        "{what}: not opened by making room: {:?}",
        opened["snapshot"]["layoutDiagnostics"]
    );
    assert_geometry(&opened["snapshot"], what);
    opened["snapshot"].clone()
}

fn node(id: &str, parent: Option<&str>) -> Value {
    match parent {
        Some(p) => json!({"id": id, "kind": "k", "label": id, "parentId": p}),
        None => json!({"id": id, "kind": "k", "label": id}),
    }
}

fn graph(nodes: Vec<Value>, edges: &[(&str, &str)]) -> Value {
    let edges: Vec<Value> = edges
        .iter()
        .enumerate()
        .map(|(i, (s, t))| json!({"id": format!("e{i}"), "kind": "connects", "source": s, "target": t}))
        .collect();
    json!({"defaultDirection": "tb", "nodes": nodes, "edges": edges})
}

/// Four small containers around `C` (as in `network`), wired to the leaves `leaves` of `C`.
fn around(mut nodes: Vec<Value>, edges: &mut Vec<(String, String)>, leaves: &[&str]) -> Vec<Value> {
    for (d, leaf) in leaves.iter().enumerate() {
        let id = format!("D{d}");
        nodes.push(node(&id, None));
        for j in 0..2 {
            nodes.push(node(&format!("{id}-n{j}"), Some(&id)));
            edges.push((format!("{id}-n{j}"), leaf.to_string()));
        }
    }
    nodes
}

fn with(nodes: Vec<Value>, mut edges: Vec<(String, String)>) -> Value {
    let pairs: Vec<(&str, &str)> = edges
        .iter_mut()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    graph(nodes, &pairs)
}

fn inside_c(ids: &[&str]) -> Vec<Value> {
    let mut nodes = vec![node("C", None)];
    nodes.extend(ids.iter().map(|i| node(i, Some("C"))));
    nodes
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

#[test]
fn the_bus_network_opens_with_clean_geometry() {
    for neighbours in [false, true] {
        let (opened, fresh) = open(12, neighbours);
        assert_geometry(&opened["snapshot"], &format!("bus network {neighbours}"));
        assert_geometry(&fresh, "fresh bus network");
    }
}

#[test]
fn nested_containers_inside_the_opened_one_open_clean() {
    let mut nodes = inside_c(&["a", "b", "c", "N"]);
    nodes.extend(["n1", "n2", "n3"].map(|i| node(i, Some("N"))));
    let mut edges = pairs(&[
        ("a", "b"),
        ("b", "c"),
        ("a", "n1"),
        ("n1", "n2"),
        ("n2", "n3"),
        ("n3", "c"),
        ("a", "N"),
        ("b", "n3"),
    ]);
    edges.retain(|(_, t)| t != "N");
    let nodes = around(nodes, &mut edges, &["a", "n2", "c"]);
    open_checked(with(nodes, edges), "nested");
}

#[test]
fn a_self_loop_and_parallel_edges_open_clean() {
    let nodes = inside_c(&["a", "b", "c", "d"]);
    let mut edges = pairs(&[
        ("a", "a"),
        ("a", "b"),
        ("a", "b"),
        ("a", "b"),
        ("b", "c"),
        ("c", "c"),
        ("c", "d"),
        ("d", "c"),
    ]);
    let nodes = around(nodes, &mut edges, &["a", "d"]);
    open_checked(with(nodes, edges), "self-loop and parallel");
}

#[test]
fn an_edge_against_the_layer_direction_opens_clean() {
    let nodes = inside_c(&["a", "b", "c", "d"]);
    let mut edges = pairs(&[("a", "b"), ("b", "c"), ("c", "d"), ("d", "a"), ("c", "a")]);
    let nodes = around(nodes, &mut edges, &["b", "c"]);
    let snapshot = open_checked(with(nodes, edges), "cycle");
    for id in ["e3", "e4"] {
        let r = snapshot["routes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .unwrap();
        let (from, to) = if id == "e3" { ("d", "a") } else { ("c", "a") };
        let abs = |n: &str| snapshot["boxes"][n].clone();
        let (p0, p1) = (
            &r["points"][0],
            r["points"].as_array().unwrap().last().unwrap(),
        );
        // The route starts at the source's box (relative frames of C: both are children of C).
        let near = |p: &Value, b: Value| {
            let (x, y) = (p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap());
            let c = &snapshot["boxes"]["C"];
            let (ox, oy) = (c["x"].as_f64().unwrap(), c["y"].as_f64().unwrap());
            let (bx, by) = (b["x"].as_f64().unwrap() + ox, b["y"].as_f64().unwrap() + oy);
            x >= bx - 0.5
                && x <= bx + b["width"].as_f64().unwrap() + 0.5
                && y >= by - 0.5
                && y <= by + b["height"].as_f64().unwrap() + 0.5
        };
        assert!(near(p0, abs(from)), "{id} starts at {from}");
        assert!(near(p1, abs(to)), "{id} ends at {to}");
    }
}

#[test]
fn a_bus_with_taps_and_edges_across_the_border_opens_clean() {
    let mut nodes = inside_c(&["u1", "u2", "u3", "u4", "x"]);
    nodes.push(
        json!({"id": "bus", "kind": "bus", "label": "bus", "parentId": "C", "shape": "busLine"}),
    );
    let mut edges = pairs(&[
        ("u1", "bus"),
        ("u2", "bus"),
        ("u3", "bus"),
        ("u4", "bus"),
        ("x", "bus"),
        ("u1", "x"),
        ("x", "u4"),
    ]);
    let nodes = around(nodes, &mut edges, &["u1", "u4", "x"]);
    open_checked(with(nodes, edges), "bus");
}
