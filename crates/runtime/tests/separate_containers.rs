//! `separateContainers` (provisional, ADR 0038, spike): every container is laid out on its own, the containers of a level
//! concurrently, and the level above places them as blocks with ports. Off by default, and then nothing changes.
use arqlet_model::{Graph, LayoutOptions, Rect, Snapshot};
use arqlet_runtime::{dispatch, layout_separate};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

/// Four packages of three files of four functions: calls in a file, between files of a package, from each package to the
/// next and back (a cycle across containers), a self-loop, and two parallel edges across packages.
fn view() -> Value {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    let mut n = 0;
    let mut edge = |edges: &mut Vec<Value>, a: &str, b: &str| {
        n += 1;
        edges.push(json!({"id": format!("e{n}"), "kind": "calls", "source": a, "target": b}));
    };
    for p in 0..4 {
        nodes.push(json!({"id": format!("p{p}"), "kind": "package", "label": format!("p{p}")}));
        for f in 0..3 {
            let file = format!("p{p}f{f}");
            nodes.push(
                json!({"id": file, "kind": "file", "label": file, "parentId": format!("p{p}")}),
            );
            for s in 0..4 {
                nodes.push(json!({"id": format!("{file}s{s}"), "kind": "fn", "label": format!("s{s}"), "parentId": file}));
                if s > 0 {
                    edge(
                        &mut edges,
                        &format!("{file}s{}", s - 1),
                        &format!("{file}s{s}"),
                    );
                }
            }
            if f > 0 {
                edge(
                    &mut edges,
                    &format!("p{p}f{}s3", f - 1),
                    &format!("{file}s0"),
                );
            }
        }
        let next = (p + 1) % 4;
        edge(&mut edges, &format!("p{p}f0s1"), &format!("p{next}f1s2"));
    }
    // A cycle across containers, a self-loop and parallel edges.
    edge(&mut edges, "p1f1s2", "p0f0s1");
    edge(&mut edges, "p2f0s0", "p2f0s0");
    edge(&mut edges, "p0f2s3", "p3f2s3");
    edge(&mut edges, "p0f2s3", "p3f2s3");
    edge(&mut edges, "p3f2s3", "p0f2s3");
    json!({"nodes": nodes, "edges": edges})
}

fn import(graph: Value, options: Value) -> Value {
    let r = call(json!({"op": "import", "graph": graph, "limit": 1000, "options": options}));
    assert_eq!(r["ok"], true, "{r}");
    r["snapshot"].clone()
}

fn separate() -> Value {
    import(view(), json!({"separateContainers": true}))
}

fn absolute(s: &Snapshot) -> BTreeMap<String, Rect> {
    arqlet_layout::absolute_all(&s.graph, &s.boxes)
}

fn typed(graph: Value) -> Graph {
    serde_json::from_value(graph).unwrap()
}

fn options() -> LayoutOptions {
    LayoutOptions {
        separate_containers: true,
        ..Default::default()
    }
}

#[test]
fn off_by_default_and_omitted_when_off() {
    let default = import(view(), json!({}));
    assert!(default["options"].get("separateContainers").is_none());
    let off = import(view(), json!({"separateContainers": false}));
    assert!(off["options"].get("separateContainers").is_none());
    assert_eq!(default["routes"], off["routes"]);
    assert_eq!(default["boxes"], off["boxes"]);
    let on = separate();
    assert_eq!(on["options"]["separateContainers"], true);
    let diagnostics = on["layoutDiagnostics"].to_string();
    assert!(
        diagnostics.contains("separateContainers: every container laid out on its own"),
        "{diagnostics}"
    );
}

#[test]
fn one_thread_and_eight_give_the_same_drawing() {
    let graph = typed(view());
    let one = layout_separate(&graph, &options(), 1).unwrap();
    let eight = layout_separate(&graph, &options(), 8).unwrap();
    assert_eq!(
        serde_json::to_string(&one).unwrap(),
        serde_json::to_string(&eight).unwrap()
    );
    // And the import path with the process-wide thread count.
    arqlet_runtime::set_import_threads(8);
    let imported = separate();
    arqlet_runtime::set_import_threads(1);
    assert_eq!(
        imported["routes"],
        serde_json::to_value(&one.routes).unwrap()
    );
}

#[test]
fn routes_run_from_source_to_target_in_logical_direction() {
    let graph = typed(view());
    let s = layout_separate(&graph, &options(), 2).unwrap();
    let rects = absolute(&s);
    let on = |r: &Rect, p: &arqlet_model::Point| {
        p.x >= r.x - 1.
            && p.x <= r.x + r.width + 1.
            && p.y >= r.y - 1.
            && p.y <= r.y + r.height + 1.
    };
    let routes: BTreeMap<&str, &arqlet_model::Route> =
        s.routes.iter().map(|r| (r.id.as_str(), r)).collect();
    assert_eq!(s.routes.len(), s.graph.edges.len());
    for e in s.graph.edges.iter() {
        let route = routes[e.id.as_str()];
        let (first, last) = (route.points.first().unwrap(), route.points.last().unwrap());
        let (source, target) = (&rects[&e.source], &rects[e.target.as_ref().unwrap()]);
        if e.source == *e.target.as_ref().unwrap() {
            assert!(route.points.len() >= 2, "self-loop {}", e.id);
        }
        assert!(on(source, first), "{} starts away from its source", e.id);
        assert!(on(target, last), "{} ends away from its target", e.id);
        assert!(
            route.points.windows(2).all(|w| w[0] != w[1]),
            "{} repeats a point",
            e.id
        );
        // Orthogonal pieces joined at the ports: no diagonal segment.
        for w in route.points.windows(2) {
            assert!(
                (w[0].x - w[1].x).abs() < 1e-6 || (w[0].y - w[1].y).abs() < 1e-6,
                "{} has a diagonal segment {:?} {:?}",
                e.id,
                w[0],
                w[1]
            );
        }
    }
    // Parallel edges keep their own routes.
    let parallel: Vec<&str> = s
        .graph
        .edges
        .iter()
        .filter(|e| e.source == "p0f2s3" && e.target.as_deref() == Some("p3f2s3"))
        .map(|e| e.id.as_str())
        .collect();
    assert_eq!(parallel.len(), 2);
    assert_ne!(
        routes[parallel[0]].points, routes[parallel[1]].points,
        "parallel edges drawn on each other"
    );
}

#[test]
fn geometry_is_valid_and_routes_stay_off_foreign_nodes() {
    let graph = typed(view());
    let s = layout_separate(&graph, &options(), 2).unwrap();
    assert!(s.geometry_issues.is_empty(), "{:?}", s.geometry_issues);
    let m = arqlet_layout::published_metrics(&s).unwrap();
    assert_eq!(m.line_node_hits, 0);
    assert_eq!(m.sibling_overlaps, 0);
    assert_eq!(m.cross_branch_overlaps, 0);
    assert_eq!(m.container_traversals, 0);
    assert!(
        s.routing_issues
            .iter()
            .all(|m| !m.contains("passes through")),
        "{:?}",
        s.routing_issues
    );
}

#[test]
fn what_it_does_not_support_falls_back_with_a_diagnostic() {
    let cases = [
        ("an edge at a container", {
            let mut g = view();
            g["edges"]
                .as_array_mut()
                .unwrap()
                .push(json!({"id": "ec", "kind": "calls", "source": "p0", "target": "p1f0s0"}));
            (g, json!({"separateContainers": true}))
        }),
        ("mixed axes", {
            let mut g = view();
            g["containerDirections"] = json!({"p1": "tb"});
            (g, json!({"separateContainers": true}))
        }),
        (
            "pins",
            (
                view(),
                json!({"separateContainers": true, "pins": {"p0f0s0": {"x": 0, "y": 0}}}),
            ),
        ),
        ("buses", {
            let mut g = view();
            g["buses"] = json!([{"id": "b1", "label": "bus", "edges": ["e1"]}]);
            (g, json!({"separateContainers": true}))
        }),
    ];
    let mut checked = 0;
    for (name, (graph, options)) in cases {
        let r = call(json!({"op": "import", "graph": graph, "limit": 1000, "options": options}));
        if r["ok"] != true {
            // A request the whole layout refuses too is refused with the same reason, never half applied.
            continue;
        }
        let s = &r["snapshot"];
        let diagnostics = s["layoutDiagnostics"].to_string();
        assert!(
            diagnostics.contains("separateContainers: off"),
            "{name}: {diagnostics}"
        );
        assert!(
            !diagnostics.contains("laid out on its own"),
            "{name}: {diagnostics}"
        );
        assert!(
            s["routes"].as_array().is_some_and(|r| !r.is_empty()),
            "{name}"
        );
        checked += 1;
    }
    assert!(checked >= 3, "only {checked} fallbacks were drawn");
}

#[test]
fn flat_graph_and_empty_containers_work() {
    let flat = json!({"nodes": [{"id": "a", "kind": "fn", "label": "a"}, {"id": "b", "kind": "fn", "label": "b"}],
        "edges": [{"id": "e", "kind": "calls", "source": "a", "target": "b"}, {"id": "f", "kind": "calls", "source": "b", "target": "a"}]});
    let s = import(flat, json!({"separateContainers": true}));
    assert!(s["layoutDiagnostics"]
        .to_string()
        .contains("laid out on its own"));
    assert_eq!(s["routes"].as_array().unwrap().len(), 2);
}

/// The versions of the layout of a container: the layout pipeline with the global order (the default of the option), without the
/// pipeline (`simple`), and with hybrid containers.
fn variants() -> Vec<(&'static str, arqlet_layout::separate::Variant)> {
    use arqlet_layout::separate::Variant;
    vec![
        ("pipeline", Variant::default()),
        (
            "plain-order",
            Variant {
                plain_order: true,
                ..Default::default()
            },
        ),
        (
            "simple",
            Variant {
                simple: true,
                ..Default::default()
            },
        ),
        (
            "hybrid",
            Variant {
                hybrid: Some((0, 2)),
                ..Default::default()
            },
        ),
        (
            "hybrid-small",
            Variant {
                hybrid: Some((5, 1000)),
                ..Default::default()
            },
        ),
    ]
}

#[test]
fn every_version_is_identical_for_one_and_eight_threads_and_valid() {
    let graph = typed(view());
    for (name, variant) in variants() {
        let one = arqlet_runtime::layout_separate_variant(&graph, &options(), 1, variant)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let eight =
            arqlet_runtime::layout_separate_variant(&graph, &options(), 8, variant).unwrap();
        assert_eq!(
            serde_json::to_string(&one).unwrap(),
            serde_json::to_string(&eight).unwrap(),
            "{name}"
        );
        assert!(
            one.geometry_issues.is_empty(),
            "{name}: {:?}",
            one.geometry_issues
        );
        let m = arqlet_layout::published_metrics(&one).unwrap();
        assert_eq!(m.line_node_hits, 0, "{name}");
        assert_eq!(m.sibling_overlaps, 0, "{name}");
        // Every edge from its source to its target, in logical direction.
        let rects = absolute(&one);
        let routes: BTreeMap<&str, &arqlet_model::Route> =
            one.routes.iter().map(|r| (r.id.as_str(), r)).collect();
        assert_eq!(one.routes.len(), one.graph.edges.len(), "{name}");
        let on = |r: &Rect, p: &arqlet_model::Point| {
            p.x >= r.x - 1.
                && p.x <= r.x + r.width + 1.
                && p.y >= r.y - 1.
                && p.y <= r.y + r.height + 1.
        };
        for e in one.graph.edges.iter() {
            let r = routes[e.id.as_str()];
            assert!(
                on(&rects[&e.source], r.points.first().unwrap()),
                "{name}: {} start",
                e.id
            );
            assert!(
                on(&rects[e.target.as_ref().unwrap()], r.points.last().unwrap()),
                "{name}: {} end",
                e.id
            );
        }
    }
}
