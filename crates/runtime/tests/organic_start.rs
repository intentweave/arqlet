//! Provisional (#723, ADR 0056 section 6): `start` on an organic `import` continues from earlier places. Acceptance through
//! `dispatch`: the earlier answer's positions are the reference.
use arqlet_model::Snapshot;
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

/// An organic area: a ring and two chords from every node.
fn ring(n: usize) -> Value {
    let nodes: Vec<_> = (0..n)
        .map(|i| json!({"id": format!("n{i}"), "kind": "node", "label": format!("n{i}")}))
        .collect();
    let mut edges: Vec<_> = (0..n)
        .map(|i| json!({"id": format!("r{i}"), "kind": "ring", "source": format!("n{i}"), "target": format!("n{}", (i + 1) % n)}))
        .collect();
    for i in 0..n {
        for (k, step) in [7usize, 13].into_iter().enumerate() {
            edges.push(json!({"id": format!("c{i}-{k}"), "kind": "chord", "source": format!("n{i}"), "target": format!("n{}", (i * step + 3) % n)}));
        }
    }
    edges.retain(|e| e["source"] != e["target"]);
    json!({"defaultStrategy": "organic", "nodes": nodes, "edges": edges})
}

/// The same graph with one more aspect: six nodes (kind `award`), each linked to two old nodes, and one link among them.
fn with_aspect(mut graph: Value) -> Value {
    for k in 0..6 {
        graph["nodes"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": format!("a{k}"), "kind": "award", "label": format!("a{k}")}));
        for (j, old) in [(2 * k + 1) * 3 % 60, (k * 11 + 5) % 60]
            .into_iter()
            .enumerate()
        {
            graph["edges"].as_array_mut().unwrap().push(
                json!({"id": format!("e{k}-{j}"), "kind": "won", "source": format!("n{old}"), "target": format!("a{k}")}),
            );
        }
    }
    graph["edges"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "ea", "kind": "won", "source": "a0", "target": "a1"}));
    graph
}

fn answer(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn import_request(graph: &Value) -> Value {
    let limit = graph["nodes"].as_array().unwrap().len();
    json!({"op": "import", "graph": graph, "limit": limit, "scene": false})
}

fn import(graph: &Value) -> Snapshot {
    let r = answer(import_request(graph));
    assert_eq!(r["ok"], true, "{r}");
    serde_json::from_value(r["snapshot"].clone()).unwrap()
}

fn with_start(graph: &Value, start: Value) -> Value {
    let mut request = import_request(graph);
    request["start"] = start;
    request
}

fn from_snapshot(s: &Snapshot) -> Value {
    json!({"carry": true, "snapshot": s, "expectedRevision": s.revision})
}

fn centre(s: &Snapshot, id: &str) -> (f64, f64) {
    let r = &s.boxes[id];
    (r.x + r.width / 2., r.y + r.height / 2.)
}

/// Displacements of the nodes both drawings have, as a share of the earlier drawing's box (the larger side of its bounding
/// box of centres), sorted; and the share of node pairs whose order along x and along y is the same in both.
fn displacement(before: &Snapshot, after: &Snapshot) -> (Vec<f64>, f64) {
    let ids: Vec<&String> = before
        .boxes
        .keys()
        .filter(|id| after.boxes.contains_key(*id))
        .collect();
    let all: Vec<(f64, f64)> = before.boxes.keys().map(|id| centre(before, id)).collect();
    let span = |f: fn(&(f64, f64)) -> f64| {
        all.iter().map(f).fold(f64::MIN, f64::max) - all.iter().map(f).fold(f64::MAX, f64::min)
    };
    let size = span(|p| p.0).max(span(|p| p.1));
    let mut d: Vec<f64> = ids
        .iter()
        .map(|id| {
            let (a, b) = (centre(before, id), centre(after, id));
            (a.0 - b.0).hypot(a.1 - b.1) / size
        })
        .collect();
    d.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let (mut same, mut pairs) = (0usize, 0usize);
    for (i, a) in ids.iter().enumerate() {
        for b in &ids[i + 1..] {
            let (p, q) = (centre(before, a), centre(before, b));
            let (r, s) = (centre(after, a), centre(after, b));
            for (u, v) in [(p.0 - q.0, r.0 - s.0), (p.1 - q.1, r.1 - s.1)] {
                pairs += 1;
                if u.signum() == v.signum() {
                    same += 1;
                }
            }
        }
    }
    (d, same as f64 / pairs as f64)
}

#[test]
fn shared_nodes_stay_and_new_nodes_stand_near_their_neighbours() {
    let a = import(&ring(60));
    let b_graph = with_aspect(ring(60));
    // The reference: a fresh import of the larger graph moves nearly everything.
    let fresh = import(&b_graph);
    let (fresh_d, _) = displacement(&a, &fresh);
    let fresh_median = fresh_d[fresh_d.len() / 2];
    assert!(fresh_median > 0.1, "fresh median {fresh_median}");

    let r = answer(with_start(&b_graph, from_snapshot(&a)));
    assert_eq!(r["ok"], true, "{r}");
    let b: Snapshot = serde_json::from_value(r["snapshot"].clone()).unwrap();
    assert_eq!(
        (b.revision, b.layout_version, b.base_revision),
        (0, 0, None)
    );
    assert_eq!(b.boxes.len(), 66);
    // The measure: displacement of the 60 shared centres relative to the earlier drawing's extent (larger side of its centres'
    // bounding box). At least 57 of 60 are within 0.5 % (the repair may move a held box to resolve a conflict: here two move,
    // by 28 and 42 %), and the order along x and y of the node pairs is kept in at least 97 % of the pairs.
    let (d, order) = displacement(&a, &b);
    assert_eq!(d.len(), 60);
    assert!(d[56] <= 0.005, "57th displacement {}", d[56]);
    assert!(order >= 0.97, "order kept in {order}");
    // The report: the shared nodes are kept or moved, the new ones added, none removed.
    assert_eq!(r["added"].as_array().unwrap().len(), 6);
    assert_eq!(r["removed"].as_array().unwrap().len(), 0);
    assert_eq!(
        r["kept"].as_array().unwrap().len() + r["moved"].as_array().unwrap().len(),
        60
    );
    assert!(r["kept"].as_array().unwrap().len() >= 54);
    // New nodes stand within three node sizes of a neighbour, and the drawing is valid.
    for k in 0..6 {
        let id = format!("a{k}");
        let near = b
            .graph
            .edges
            .iter()
            .filter_map(|e| {
                let t = e.target.as_deref()?;
                if e.source == id {
                    Some(t)
                } else if t == id {
                    Some(e.source.as_str())
                } else {
                    None
                }
            })
            .map(|n| {
                let (p, q) = (centre(&b, &id), centre(&b, n));
                (p.0 - q.0).hypot(p.1 - q.1)
            })
            .fold(f64::MAX, f64::min);
        let r = &b.boxes[&id];
        assert!(
            near < 3. * (r.width + r.height),
            "{id} is {near} from its nearest neighbour"
        );
    }
    let metrics = arqlet_layout::published_metrics(&b).unwrap();
    assert_eq!(metrics.sibling_overlaps + metrics.cross_branch_overlaps, 0);
    assert_eq!(b.routes.len(), b.graph.edges.len());
    // The option stays as the request gave it.
    assert!(!b.options.organic_warm_start);
}

#[test]
fn start_nodes_do_the_same_as_the_snapshot_they_come_from() {
    let a = import(&ring(60));
    let b_graph = with_aspect(ring(60));
    let nodes: serde_json::Map<String, Value> = a
        .boxes
        .keys()
        .map(|id| {
            let (x, y) = centre(&a, id);
            (id.clone(), json!({"x": x, "y": y}))
        })
        .collect();
    let by_nodes = answer(with_start(&b_graph, json!({"nodes": nodes})));
    let by_snapshot = answer(with_start(&b_graph, from_snapshot(&a)));
    assert_eq!(by_nodes["ok"], true, "{by_nodes}");
    assert_eq!(
        by_nodes["snapshot"]["boxes"],
        by_snapshot["snapshot"]["boxes"]
    );
}

#[test]
fn a_place_of_a_node_the_graph_does_not_have_is_ignored_and_named() {
    let a = import(&with_aspect(ring(60)));
    // The earlier drawing had the aspect; the new graph is without it: the six ids are not in the graph.
    let r = answer(with_start(&ring(60), from_snapshot(&a)));
    assert_eq!(r["ok"], true, "{r}");
    let mut removed: Vec<String> = r["removed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    removed.sort();
    assert_eq!(removed, ["a0", "a1", "a2", "a3", "a4", "a5"]);
    let b: Snapshot = serde_json::from_value(r["snapshot"].clone()).unwrap();
    assert_eq!(b.boxes.len(), 60);
    assert!(!b.boxes.contains_key("a0"));
    // By id in `start.nodes`: the same.
    let r = answer(with_start(
        &ring(60),
        json!({"nodes": {"n1": {"x": 0, "y": 0}, "ghost": {"x": 5, "y": 5}}}),
    ));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["removed"], json!(["ghost"]));
}

#[test]
fn the_same_request_gives_the_same_answer_for_any_thread_count() {
    let a = import(&ring(60));
    let graph = with_aspect(ring(60));
    let at = |threads: u64| {
        let mut request = with_start(&graph, from_snapshot(&a));
        request["threads"] = json!(threads);
        dispatch(&request.to_string())
    };
    let first = at(1);
    assert_eq!(first, at(1));
    assert_eq!(first, at(4));
}

#[test]
fn a_stale_start_is_refused() {
    let a = import(&ring(60));
    let graph = with_aspect(ring(60));
    // The snapshot is revision 0, the host expected 1.
    let mut start = from_snapshot(&a);
    start["expectedRevision"] = json!(a.revision + 1);
    let r = answer(with_start(&graph, start));
    assert_eq!(r["ok"], false, "{r}");
    assert!(r["error"].as_str().unwrap().contains("Stale start"), "{r}");
    // No expectation at all is refused too.
    let r = answer(with_start(&graph, json!({"snapshot": a})));
    assert_eq!(r["ok"], false, "{r}");
    // Places by id from another revision.
    let r = answer(with_start(
        &graph,
        json!({"nodes": {"n1": {"x": 0, "y": 0}}, "revision": 3, "expectedRevision": 4}),
    ));
    assert_eq!(r["ok"], false, "{r}");
    assert!(r["error"].as_str().unwrap().contains("Stale start"), "{r}");
    // A stateless `carry` without places has nothing to continue from.
    let r = answer(with_start(&graph, json!({"carry": true})));
    assert_eq!(r["ok"], false, "{r}");
}

#[test]
fn an_import_without_start_is_unchanged() {
    let graph = with_aspect(ring(60));
    let plain = dispatch(&import_request(&graph).to_string());
    let mut request = import_request(&graph);
    request["start"] = Value::Null;
    assert_eq!(plain, dispatch(&request.to_string()));
}

// Review of #1015.

fn refused(request: Value, words: &[&str]) {
    let r = answer(request);
    assert_eq!(r["ok"], false, "{r}");
    let error = r["error"].as_str().unwrap_or_default();
    for word in words {
        assert!(error.contains(word), "{word} not in {error}");
    }
}

#[test]
fn a_session_refuses_start_by_name() {
    let graph = ring(30);
    let mut session = arqlet_runtime::engine_session::EngineSession::new();
    let first: Value =
        serde_json::from_str(&session.run(&import_request(&graph).to_string())).unwrap();
    assert_eq!(first["ok"], true, "{first}");
    let request = with_start(&graph, json!({"nodes": {"n1": {"x": 0, "y": 0}}}));
    let r: Value = serde_json::from_str(&session.run(&request.to_string())).unwrap();
    assert_eq!(r["ok"], false, "{r}");
    let error = r["error"].as_str().unwrap();
    assert!(
        error.contains("start") && error.contains("session"),
        "{error}"
    );
    // The typed-value path of a session says the same, and the session still holds its first import.
    let v = session.run_value(&request);
    assert_eq!(v["ok"], false, "{v}");
    let again: Value =
        serde_json::from_str(&session.run(&json!({"op": "scene"}).to_string())).unwrap();
    assert_eq!(again["ok"], true, "{again}");
    // A null `start` is no start.
    let mut null = import_request(&graph);
    null["start"] = Value::Null;
    let r: Value = serde_json::from_str(&session.run(&null.to_string())).unwrap();
    assert_eq!(r["ok"], true, "{r}");
}

#[test]
fn coordinates_beyond_the_cap_are_refused() {
    let graph = ring(30);
    for big in [1e308, -1e308, 2e9] {
        refused(
            with_start(&graph, json!({"nodes": {"n1": {"x": big, "y": 0}}})),
            &["start", "1e9"],
        );
    }
    let a = import(&graph);
    for field in ["x", "y", "width", "height"] {
        let mut s = serde_json::to_value(&a).unwrap();
        s["boxes"]["n1"][field] = json!(1e308);
        refused(
            with_start(
                &graph,
                json!({"carry": true, "snapshot": s, "expectedRevision": 0}),
            ),
            &["start", "1e9"],
        );
    }
    // Inside the cap: accepted.
    let r = answer(with_start(
        &graph,
        json!({"nodes": {"n1": {"x": 5e8, "y": -5e8}}}),
    ));
    assert_eq!(r["ok"], true, "{r}");
}

#[test]
fn a_snapshot_with_its_layout_pending_is_refused_in_start() {
    let graph = ring(30);
    let a = import(&graph);
    let mut s = serde_json::to_value(&a).unwrap();
    s["pendingLimit"] = json!(10);
    refused(
        with_start(
            &graph,
            json!({"carry": true, "snapshot": s, "expectedRevision": 0}),
        ),
        &["layoutPending"],
    );
}

#[test]
fn the_second_gate_retry_is_refused_with_start() {
    let graph = ring(30);
    let mut request = with_start(&graph, json!({"nodes": {"n1": {"x": 0, "y": 0}}}));
    request["options"] =
        json!({"levelOfDetail": {"detail": "auto", "detailSecondGate": "simplify"}});
    refused(request, &["detailSecondGate"]);
}

#[test]
fn removed_is_only_what_the_graph_lacks_and_the_answer_is_a_partition() {
    let big = with_aspect(ring(60));
    let earlier = import(&big);
    let ids = |v: &Value| -> std::collections::BTreeSet<String> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|i| i.as_str().unwrap().to_string())
            .collect()
    };
    // The new graph lacks the six award nodes; the view limit cuts it further, so nodes the graph has are not drawn.
    let graph = ring(60);
    let in_graph: std::collections::BTreeSet<String> = graph["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect();
    let mut request = with_start(&graph, from_snapshot(&earlier));
    request["limit"] = json!(40);
    let r = answer(request);
    assert_eq!(r["ok"], true, "{r}");
    let b: Snapshot = serde_json::from_value(r["snapshot"].clone()).unwrap();
    assert!(
        b.boxes.len() < 60 && b.boxes.len() >= 40,
        "{} boxes",
        b.boxes.len()
    );
    // The oracle: sets computed here, from the request and the answer's boxes only.
    let start: std::collections::BTreeSet<String> = earlier.boxes.keys().cloned().collect();
    let drawn: std::collections::BTreeSet<String> = b.boxes.keys().cloned().collect();
    let expected_removed: std::collections::BTreeSet<String> = start
        .iter()
        .filter(|i| !in_graph.contains(*i))
        .cloned()
        .collect();
    assert_eq!(ids(&r["removed"]), expected_removed);
    assert_eq!(expected_removed.len(), 6);
    let expected_added: std::collections::BTreeSet<String> =
        drawn.difference(&start).cloned().collect();
    assert_eq!(ids(&r["added"]), expected_added);
    // kept and moved: the boxes of the answer that had a place; together they are exactly those, and are disjoint.
    let kept = ids(&r["kept"]);
    let moved: std::collections::BTreeSet<String> = r["moved"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap().to_string())
        .collect();
    assert!(kept.is_disjoint(&moved));
    let both: std::collections::BTreeSet<String> = kept.union(&moved).cloned().collect();
    assert_eq!(both, drawn.intersection(&start).cloned().collect());
    // A start id the graph has but the view leaves out is in none of the four lists.
    let left_out: Vec<&String> = in_graph.difference(&drawn).collect();
    assert!(!left_out.is_empty());
    for id in left_out {
        assert!(
            !r["removed"].to_string().contains(&format!("\"{id}\"")),
            "{id} listed as removed"
        );
    }
}

#[test]
fn an_import_that_asks_to_omit_its_source_is_refused_with_start() {
    let graph = ring(30);
    let mut request = with_start(&graph, json!({"nodes": {"n1": {"x": 0, "y": 0}}}));
    request["omitSource"] = json!(true);
    refused(request, &["omitSource"]);
}

#[test]
fn start_without_an_organic_area_is_refused() {
    let mut graph = ring(30);
    graph.as_object_mut().unwrap().remove("defaultStrategy");
    refused(
        with_start(&graph, json!({"nodes": {"n1": {"x": 0, "y": 0}}})),
        &["start", "organic"],
    );
}
