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
fn made_again(snapshot: &Value) -> Option<usize> {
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
