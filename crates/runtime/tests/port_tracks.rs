//! Provisional (#1072): the options `alignPorts`, `orderPortsByApproach`, `spreadPorts` and `separateTracks`. Requests and
//! answers through `dispatch` on the benchmark inputs `bpmn-pools` and `workflow-dag`: routes that step a few units sideways in
//! front of their port run straight into a port moved to their track (two bends less per jog); ports whose routes cross at the
//! node exchange places; close ports move apart; tracks that run side by side move apart. None gets crossings, line-node hits
//! or bends worse. `import` starts from the drawing before 0.21 (`alignPorts` set to `false`) and applies the options of the test;
//! `import_default` takes the defaults (`alignPorts`, `spreadPorts` and `keepPortsOffCorners` are on since 0.21, omitted; off is written).
use arqlet_model::Snapshot;
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

fn graph(name: &str) -> Value {
    let path = format!(
        "{}/../../benchmarks/inputs/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// The drawing before 0.21 plus the given options: `alignPorts`, `spreadPorts` and `keepPortsOffCorners` are on by default now.
fn import(name: &str, options: Value, threads: u64) -> Snapshot {
    let mut merged =
        json!({"alignPorts": false, "spreadPorts": false, "keepPortsOffCorners": false});
    merged
        .as_object_mut()
        .unwrap()
        .extend(options.as_object().unwrap().clone());
    import_default(name, merged, threads)
}

fn import_default(name: &str, options: Value, threads: u64) -> Snapshot {
    let r: Value = serde_json::from_str(&dispatch(
        &json!({"op": "import", "graph": graph(name), "limit": 100, "threads": threads, "options": options}).to_string(),
    ))
    .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    serde_json::from_value(r["snapshot"].clone()).unwrap()
}

/// Crossings with and without a shared end node, bends and line-node hits of the published drawing.
fn quality(s: &Snapshot) -> (usize, usize, usize) {
    let m = arqlet_layout::published_metrics(s).unwrap();
    (
        m.crossings + m.shared_endpoint_crossings,
        m.bends,
        m.line_node_hits,
    )
}

/// Every edge still runs from its source's port to its target's port, each port lies where its route ends and keeps its side.
fn assert_ports_and_routes_agree(on: &Snapshot, off: &Snapshot) {
    for e in &on.graph.edges {
        let route = on.routes.iter().find(|r| r.id == e.id).unwrap();
        for (endpoint, point) in [
            ("source", route.points.first().unwrap()),
            ("target", route.points.last().unwrap()),
        ] {
            let find = |s: &Snapshot| {
                s.resolved_ports
                    .iter()
                    .find(|p| p.edge_id == e.id && p.endpoint == endpoint)
                    .cloned()
                    .unwrap()
            };
            let (port, off_port) = (find(on), find(off));
            assert_eq!(&port.position, point, "{} {endpoint}", e.id);
            assert_eq!(port.side, off_port.side, "a port keeps its side");
        }
    }
    assert_eq!(on.geometry_issues.len(), off.geometry_issues.len());
}

#[test]
fn ports_move_to_their_tracks_and_the_jogs_and_their_bends_are_gone() {
    let off = import("bpmn-pools", json!({}), 1);
    let on = import("bpmn-pools", json!({"alignPorts": true}), 1);
    let (a, b) = (
        arqlet_layout::published_metrics(&off).unwrap(),
        arqlet_layout::published_metrics(&on).unwrap(),
    );
    assert!(a.port_jogs > 0, "the input has jogs to remove");
    assert_eq!(b.port_jogs, 0, "jogs {} -> {}", a.port_jogs, b.port_jogs);
    assert_eq!(
        b.bends + 2 * (a.port_jogs - b.port_jogs),
        a.bends,
        "two bends less per removed jog"
    );
    assert_eq!(b.crossings, a.crossings);
    assert_eq!(b.shared_endpoint_crossings, a.shared_endpoint_crossings);
    assert_eq!(b.line_node_hits, 0);
    assert!(b.close_port_pairs <= a.close_port_pairs);
    assert_ports_and_routes_agree(&on, &off);
}

#[test]
fn close_ports_move_apart() {
    let off = import("bpmn-pools", json!({}), 1);
    let on = import("bpmn-pools", json!({"spreadPorts": true}), 1);
    let (a, b) = (
        arqlet_layout::published_metrics(&off).unwrap(),
        arqlet_layout::published_metrics(&on).unwrap(),
    );
    assert!(
        b.close_port_pairs < a.close_port_pairs,
        "close port pairs {} -> {}",
        a.close_port_pairs,
        b.close_port_pairs
    );
    assert!(quality(&on).0 <= quality(&off).0);
    assert!(quality(&on).1 <= quality(&off).1);
    assert_eq!(quality(&on).2, 0);
    assert_ports_and_routes_agree(&on, &off);
}

#[test]
fn ports_whose_routes_cross_at_the_node_exchange_places() {
    let off = import("workflow-dag", json!({}), 1);
    let on = import("workflow-dag", json!({"orderPortsByApproach": true}), 1);
    let (a, b) = (quality(&off), quality(&on));
    assert!(b.0 < a.0, "crossings {} -> {}", a.0, b.0);
    assert!(b.1 <= a.1, "bends {} -> {}", a.1, b.1);
    assert_eq!(b.2, 0);
    assert_ports_and_routes_agree(&on, &off);
}

#[test]
fn tracks_that_run_side_by_side_move_apart() {
    let off = import("bpmn-pools", json!({}), 1);
    let on = import("bpmn-pools", json!({"separateTracks": true}), 1);
    let (a, b) = (
        arqlet_layout::published_metrics(&off).unwrap(),
        arqlet_layout::published_metrics(&on).unwrap(),
    );
    assert!(
        b.near_parallel_runs < a.near_parallel_runs,
        "runs {} -> {}",
        a.near_parallel_runs,
        b.near_parallel_runs
    );
    assert!(quality(&on).0 <= quality(&off).0);
    assert!(quality(&on).1 <= quality(&off).1);
    assert_eq!(quality(&on).2, 0);
    assert_ports_and_routes_agree(&on, &off);
}

#[test]
fn all_four_together_are_the_same_for_any_thread_count_and_no_worse() {
    let options = json!({"orderPortsByApproach": true, "spreadPorts": true, "alignPorts": true, "separateTracks": true});
    let run = |threads| import("bpmn-pools", options.clone(), threads);
    let (one, four) = (run(1), run(4));
    assert_eq!(
        serde_json::to_value(&one.routes).unwrap(),
        serde_json::to_value(&four.routes).unwrap()
    );
    assert_eq!(
        serde_json::to_value(&one.resolved_ports).unwrap(),
        serde_json::to_value(&four.resolved_ports).unwrap()
    );
    let off = import("bpmn-pools", json!({}), 1);
    let (a, b) = (quality(&off), quality(&one));
    assert!(b.0 <= a.0 && b.1 < a.1 && b.2 == 0, "{a:?} -> {b:?}");
    assert_ports_and_routes_agree(&one, &off);
}

#[test]
fn three_options_are_on_by_default_and_off_is_written() {
    let text = |s: &Snapshot| serde_json::to_string(&s.options).unwrap();
    let s = import_default("bpmn-pools", json!({}), 1);
    assert!(s.options.align_ports && s.options.spread_ports && s.options.keep_ports_off_corners);
    assert!(!s.options.separate_tracks && !s.options.order_ports_by_approach);
    for name in [
        "alignPorts",
        "orderPortsByApproach",
        "spreadPorts",
        "separateTracks",
        "keepPortsOffCorners",
    ] {
        assert!(!text(&s).contains(name), "{name}");
    }
    let s = import_default(
        "bpmn-pools",
        json!({"alignPorts": false, "spreadPorts": false, "separateTracks": true}),
        1,
    );
    assert!(!s.options.align_ports && s.options.separate_tracks);
    assert!(text(&s).contains("\"alignPorts\":false"));
    assert!(text(&s).contains("\"separateTracks\":true"));
    assert!(text(&s).contains("\"spreadPorts\":false"));
    assert!(!text(&s).contains("keepPortsOffCorners"));
    // A snapshot's options without the fields mean on.
    let options: arqlet_model::LayoutOptions = serde_json::from_str("{}").unwrap();
    assert!(options.align_ports && options.spread_ports && options.keep_ports_off_corners);
    assert!(!options.separate_tracks);
}
