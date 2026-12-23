//! `crossingEdges` (provisional, ADR 0038 round 3): the edges between two containers as one trunk with a shared border port
//! per container (`bundled`), on their own (`individual`), or by the size of the pair (`auto`). The drawing is valid, every edge
//! complete and in logical direction, and the same for any thread count.
use arqlet_model::{CrossingEdges, Graph, LayoutOptions, Rect, Snapshot};
use arqlet_runtime::{dispatch, layout_separate, take_separate_stats};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Four packages of three files of four functions, a top-level node, and many edges between two packages: forward and back
/// (a cycle across containers), a self-loop, parallel edges, and a leaf at the top that calls into a package.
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
        }
    }
    nodes.push(json!({"id": "top", "kind": "fn", "label": "top"}));
    // Six edges from p0 to p1 (different files and functions at both ends), two back, a cycle through p2.
    for (a, b) in [
        ("p0f0s0", "p1f0s1"),
        ("p0f0s1", "p1f1s2"),
        ("p0f1s0", "p1f1s0"),
        ("p0f1s3", "p1f2s3"),
        ("p0f2s2", "p1f0s3"),
        ("p0f2s2", "p1f2s0"),
        ("p1f0s0", "p0f1s1"),
        ("p1f2s1", "p0f0s3"),
        ("p1f1s1", "p2f0s0"),
        ("p2f0s2", "p3f1s1"),
        ("p3f1s0", "p0f0s2"),
        ("p0f0s2", "p2f1s1"),
    ] {
        edge(&mut edges, a, b);
    }
    edge(&mut edges, "p2f0s0", "p2f0s0");
    edge(&mut edges, "p0f2s3", "p3f2s3");
    edge(&mut edges, "p0f2s3", "p3f2s3");
    edge(&mut edges, "top", "p1f0s0");
    edge(&mut edges, "top", "p1f1s1");
    edge(&mut edges, "top", "p1f2s2");
    edge(&mut edges, "top", "p1f2s2");
    json!({"nodes": nodes, "edges": edges})
}

fn typed(graph: Value) -> Graph {
    serde_json::from_value(graph).unwrap()
}

fn options(mode: Option<CrossingEdges>, from: Option<usize>) -> LayoutOptions {
    LayoutOptions {
        separate_containers: true,
        crossing_edges: mode,
        bundle_from: from,
        // The port and track passes are on by default since 0.21; this test pins the drawing before them.
        align_ports: false,
        spread_ports: false,
        separate_tracks: false,
        keep_ports_off_corners: false,
        ..Default::default()
    }
}

fn absolute(s: &Snapshot) -> BTreeMap<String, Rect> {
    arqlet_layout::absolute_all(&s.graph, &s.boxes)
}

/// Valid geometry, no hits, every edge complete (a route from its source's box to its target's, orthogonal).
fn check(s: &Snapshot, name: &str) {
    assert!(
        s.geometry_issues.is_empty(),
        "{name}: {:?}",
        s.geometry_issues
    );
    let m = arqlet_layout::published_metrics(s).unwrap();
    assert_eq!(m.line_node_hits, 0, "{name}");
    assert_eq!(m.sibling_overlaps, 0, "{name}");
    assert_eq!(m.cross_branch_overlaps, 0, "{name}");
    assert_eq!(m.container_traversals, 0, "{name}");
    assert!(
        s.routing_issues
            .iter()
            .all(|m| !m.contains("passes through")),
        "{name}: {:?}",
        s.routing_issues
    );
    let rects = absolute(s);
    let routes: BTreeMap<&str, &arqlet_model::Route> =
        s.routes.iter().map(|r| (r.id.as_str(), r)).collect();
    assert_eq!(s.routes.len(), s.graph.edges.len(), "{name}");
    let on = |r: &Rect, p: &arqlet_model::Point| {
        p.x >= r.x - 1.
            && p.x <= r.x + r.width + 1.
            && p.y >= r.y - 1.
            && p.y <= r.y + r.height + 1.
    };
    for e in s.graph.edges.iter() {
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
        for w in r.points.windows(2) {
            assert!(
                (w[0].x - w[1].x).abs() < 1e-6 || (w[0].y - w[1].y).abs() < 1e-6,
                "{name}: {} has a diagonal segment {:?} {:?}",
                e.id,
                w[0],
                w[1]
            );
        }
    }
}

fn modes() -> Vec<(&'static str, Option<CrossingEdges>, Option<usize>)> {
    vec![
        ("individual", Some(CrossingEdges::Individual), None),
        ("bundled", Some(CrossingEdges::Bundled), None),
        ("auto", Some(CrossingEdges::Auto), None),
        ("auto-3", Some(CrossingEdges::Auto), Some(3)),
        ("auto-100", Some(CrossingEdges::Auto), Some(100)),
    ]
}

#[test]
fn every_mode_is_valid_complete_and_the_same_for_one_and_eight_threads() {
    let graph = typed(view());
    for (name, mode, from) in modes() {
        let one = layout_separate(&graph, &options(mode, from), 1)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let eight = layout_separate(&graph, &options(mode, from), 8).unwrap();
        assert_eq!(
            serde_json::to_string(&one).unwrap(),
            serde_json::to_string(&eight).unwrap(),
            "{name}"
        );
        check(&one, name);
    }
}

#[test]
fn bundled_edges_share_a_trunk_and_individual_ones_do_not() {
    let graph = typed(view());
    let shared = |mode, from| {
        let s = layout_separate(&graph, &options(mode, from), 1).unwrap();
        let stats = take_separate_stats().unwrap();
        let m = arqlet_layout::published_metrics(&s).unwrap();
        (stats.bundles, stats.bundled_edges, m.shared_line_pairs)
    };
    let (b, e, shared_pairs) = shared(Some(CrossingEdges::Individual), None);
    assert_eq!((b, e, shared_pairs), (0, 0, 0));
    let (b, e, shared_pairs) = shared(Some(CrossingEdges::Bundled), None);
    assert!(b >= 3 && e >= 8, "bundles {b}, edges {e}");
    assert!(shared_pairs > 0, "bundled edges share their trunk");
    // `auto`: the pair of six edges (p0 to p1, with the reverse ones in the same bundle by the direction of the layout) is
    // bundled from 4 on, the pairs of two and three not; from 100 nothing is.
    let (b4, e4, _) = shared(Some(CrossingEdges::Auto), None);
    assert!(b4 >= 1 && b4 < b, "auto bundles {b4} of {b}");
    assert!(e4 < e);
    let (b100, e100, shared_100) = shared(Some(CrossingEdges::Auto), Some(100));
    assert_eq!((b100, e100, shared_100), (0, 0, 0));
}

#[test]
fn the_option_is_omitted_when_unset_and_read_by_name() {
    let r: Value = serde_json::from_str(&dispatch(
        &json!({"op": "import", "graph": view(), "limit": 1000, "options": {}}).to_string(),
    ))
    .unwrap();
    assert!(r["snapshot"]["options"].get("crossingEdges").is_none());
    assert!(r["snapshot"]["options"].get("bundleFrom").is_none());
    let r: Value = serde_json::from_str(&dispatch(
        &json!({"op": "import", "graph": view(), "limit": 1000,
            "options": {"separateContainers": true, "crossingEdges": "bundled", "bundleFrom": 3}})
        .to_string(),
    ))
    .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["snapshot"]["options"]["crossingEdges"], "bundled");
    assert_eq!(r["snapshot"]["options"]["bundleFrom"], 3);
    let diagnostics = r["snapshot"]["layoutDiagnostics"].to_string();
    assert!(diagnostics.contains("laid out on its own"), "{diagnostics}");
    // `lifted` is the old behaviour: the layout declines (lifted edges) and lays the view out as a whole.
    let r: Value = serde_json::from_str(&dispatch(
        &json!({"op": "import", "graph": view(), "limit": 1000,
            "options": {"separateContainers": true, "crossingEdges": "lifted"}})
        .to_string(),
    ))
    .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    assert!(r["snapshot"]["layoutDiagnostics"]
        .to_string()
        .contains("lifted edges"));
}

#[test]
fn a_bundle_is_one_trunk_between_two_ports() {
    // Two packages, one function in each file; five edges from p0 to p1 form one bundle: they share the part of the route
    // between the two packages.
    let graph = typed(view());
    let s = layout_separate(&graph, &options(Some(CrossingEdges::Bundled), None), 1).unwrap();
    let routes: BTreeMap<&str, &arqlet_model::Route> =
        s.routes.iter().map(|r| (r.id.as_str(), r)).collect();
    let ids: Vec<&str> = s
        .graph
        .edges
        .iter()
        .filter(|e| {
            e.source.starts_with("p0") && e.target.as_deref().is_some_and(|t| t.starts_with("p1"))
        })
        .map(|e| e.id.as_str())
        .collect();
    assert_eq!(ids.len(), 6);
    let segments = |id: &str| -> Vec<((i64, i64), (i64, i64))> {
        routes[id]
            .points
            .windows(2)
            .map(|w| {
                let a = (
                    (w[0].x * 100.).round() as i64,
                    (w[0].y * 100.).round() as i64,
                );
                let b = (
                    (w[1].x * 100.).round() as i64,
                    (w[1].y * 100.).round() as i64,
                );
                if a <= b {
                    (a, b)
                } else {
                    (b, a)
                }
            })
            .collect()
    };
    let first = segments(ids[0]);
    for id in &ids[1..] {
        let other = segments(id);
        assert!(
            first.iter().any(|s| other.contains(s)),
            "{} and {} share no segment of the trunk",
            ids[0],
            id
        );
    }
}

/// A toggle with `localToggle` takes the containers whose input did not change from the earlier layout, and draws what a layout
/// of the new view without the cache draws.
#[test]
fn a_local_toggle_draws_what_a_whole_layout_of_the_view_draws() {
    use arqlet_model::LevelOfDetail;
    for mode in [
        CrossingEdges::Bundled,
        CrossingEdges::Individual,
        CrossingEdges::Auto,
    ] {
        let options = LayoutOptions {
            separate_containers: true,
            local_toggle: true,
            crossing_edges: Some(mode),
            level_of_detail: Some(LevelOfDetail {
                depth: Some(1),
                ..LevelOfDetail::default()
            }),
            ..Default::default()
        };
        let mut current = arqlet_runtime::import_graph_with(typed(view()), 1000, &options).unwrap();
        assert!(current.separate_cache.is_some(), "{mode:?}");
        let mut reused_somewhere = false;
        for id in ["p0f0", "p1f1", "p0f0", "p1f1", "p2", "p2"] {
            let next = arqlet_runtime::toggle_container(
                &current,
                current.revision,
                current.layout_version,
                id,
            )
            .unwrap_or_else(|e| panic!("{mode:?} {id}: {e}"));
            let local = next
                .layout_diagnostics
                .iter()
                .find(|d| d.starts_with("Local toggle: separate containers"))
                .unwrap_or_else(|| panic!("{mode:?} {id}: {:?}", next.layout_diagnostics));
            reused_somewhere |= !local.ends_with(" 0 taken over");
            let mut fresh_options = next.options.clone();
            fresh_options.continue_toggle = false;
            let fresh = layout_separate(&next.graph, &fresh_options, 1).unwrap();
            assert_eq!(next.boxes, fresh.boxes, "{mode:?} {id}: boxes");
            assert_eq!(
                serde_json::to_string(&next.routes).unwrap(),
                serde_json::to_string(&fresh.routes).unwrap(),
                "{mode:?} {id}: routes"
            );
            check(&next, &format!("{mode:?} {id}"));
            current = next;
        }
        assert!(reused_somewhere, "{mode:?}: no container was taken over");
    }
}

/// `carryToggle` (round 4): a container whose edges and ports are the earlier ones and in which only a child changed its size is
/// pushed, not laid out. The drawing is not the one a whole layout draws, but it is valid and complete, and the same for a
/// toggle of the same view made twice.
#[test]
fn a_carried_toggle_is_valid_complete_and_carries() {
    use arqlet_model::LevelOfDetail;
    for mode in [CrossingEdges::Bundled, CrossingEdges::Auto] {
        let options = LayoutOptions {
            separate_containers: true,
            local_toggle: true,
            carry_toggle: true,
            crossing_edges: Some(mode),
            bundle_from: Some(2),
            level_of_detail: Some(LevelOfDetail {
                depth: Some(1),
                ..LevelOfDetail::default()
            }),
            ..Default::default()
        };
        let start = arqlet_runtime::import_graph_with(typed(view()), 1000, &options).unwrap();
        let mut current = start.clone();
        let mut carried_somewhere = false;
        for id in ["p0f0", "p1f1", "p0f0", "p1f1", "p2", "p2", "p2", "p0f1"] {
            let next = arqlet_runtime::toggle_container(
                &current,
                current.revision,
                current.layout_version,
                id,
            )
            .unwrap_or_else(|e| panic!("{mode:?} {id}: {e}"));
            let local = next
                .layout_diagnostics
                .iter()
                .find(|d| d.starts_with("Local toggle: separate containers"))
                .unwrap_or_else(|| panic!("{mode:?} {id}: {:?}", next.layout_diagnostics));
            carried_somewhere |= !local.ends_with(" 0 carried");
            check(&next, &format!("{mode:?} carried {id}"));
            current = next;
        }
        assert!(carried_somewhere, "{mode:?}: no container was carried");
        // The same sequence again gives the same drawing (no state outside the cache).
        let mut again = start;
        for id in ["p0f0", "p1f1", "p0f0", "p1f1", "p2", "p2", "p2", "p0f1"] {
            again =
                arqlet_runtime::toggle_container(&again, again.revision, again.layout_version, id)
                    .unwrap();
        }
        assert_eq!(
            serde_json::to_string(&again.routes).unwrap(),
            serde_json::to_string(&current.routes).unwrap(),
            "{mode:?}"
        );
    }
}
