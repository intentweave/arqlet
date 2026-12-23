//! Provisional (#1094, `keepPortsOffCorners`): requests and answers through `dispatch` on the benchmark inputs `network-vlan`
//! (subnets as containers, wide switches whose top ports sat at the corner) and `org-chart`. Ports closer than the corner margin
//! to a corner of a side that has room move away from it; no crossing, bend or line-node hit is added, every route still ends
//! at its port and every port keeps its side. `import` starts from the drawing before 0.21 (the four options of #1072 and #1094
//! set to `false`) and applies the options of the test; `import_default` takes the defaults (on since 0.21).
use arqlet_model::Snapshot;
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

/// The drawing before 0.21 plus the given options.
fn import(name: &str, options: Value, threads: u64) -> Snapshot {
    let mut merged = json!({"keepPortsOffCorners": false, "spreadPorts": false, "alignPorts": false, "separateTracks": false});
    merged
        .as_object_mut()
        .unwrap()
        .extend(options.as_object().unwrap().clone());
    import_default(name, merged, threads)
}

fn import_default(name: &str, options: Value, threads: u64) -> Snapshot {
    let path = format!(
        "{}/../../benchmarks/inputs/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let graph: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let r: Value = serde_json::from_str(&dispatch(
        &json!({"op": "import", "graph": graph, "limit": 100, "threads": threads, "options": options}).to_string(),
    ))
    .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    serde_json::from_value(r["snapshot"].clone()).unwrap()
}

#[test]
fn ports_leave_the_corners_and_nothing_gets_worse() {
    for name in ["network-vlan", "org-chart"] {
        let off = import(name, json!({}), 1);
        let on = import(name, json!({"keepPortsOffCorners": true}), 1);
        let (a, b) = (
            arqlet_layout::published_metrics(&off).unwrap(),
            arqlet_layout::published_metrics(&on).unwrap(),
        );
        assert!(a.corner_ports > 0, "{name}: the input has corner ports");
        assert!(
            b.corner_ports < a.corner_ports,
            "{name}: corner ports {} -> {}",
            a.corner_ports,
            b.corner_ports
        );
        assert!(b.crossings <= a.crossings, "{name}");
        assert!(
            b.shared_endpoint_crossings <= a.shared_endpoint_crossings,
            "{name}"
        );
        assert!(
            b.bends <= a.bends,
            "{name}: bends {} -> {}",
            a.bends,
            b.bends
        );
        assert_eq!(b.line_node_hits, 0, "{name}");
        assert_eq!(on.geometry_issues.len(), off.geometry_issues.len());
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
                let (port, was) = (find(&on), find(&off));
                assert_eq!(&port.position, point, "{name} {} {endpoint}", e.id);
                assert_eq!(port.side, was.side, "a port keeps its side");
            }
        }
    }
}

#[test]
fn the_result_is_the_same_for_any_thread_count() {
    let options = json!({"keepPortsOffCorners": true, "spreadPorts": true, "alignPorts": true});
    let (one, four) = (
        import("network-vlan", options.clone(), 1),
        import("network-vlan", options, 4),
    );
    assert_eq!(
        serde_json::to_value(&one.routes).unwrap(),
        serde_json::to_value(&four.routes).unwrap()
    );
    assert_eq!(
        serde_json::to_value(&one.resolved_ports).unwrap(),
        serde_json::to_value(&four.resolved_ports).unwrap()
    );
}

#[test]
fn on_is_the_default_and_off_is_written() {
    let text = |s: &Snapshot| serde_json::to_string(&s.options).unwrap();
    let s = import_default("network-vlan", json!({}), 1);
    assert!(s.options.keep_ports_off_corners);
    assert!(!text(&s).contains("keepPortsOffCorners"));
    let off = import_default("network-vlan", json!({"keepPortsOffCorners": false}), 1);
    assert!(!off.options.keep_ports_off_corners);
    assert!(text(&off).contains("\"keepPortsOffCorners\":false"));
    let options: arqlet_model::LayoutOptions = serde_json::from_str("{}").unwrap();
    assert!(options.keep_ports_off_corners);
}
