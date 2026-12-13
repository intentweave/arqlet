//! Edge labels beyond the layered import (#714, provisional): `options.edgeLabels` on scope sessions (after open, expand and
//! refresh), on `overview`, and the scene's `labelsOmitted`. Requests go through `dispatch` / a session, as a host sends them.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn call(request: Value) -> Value {
    serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap()
}

fn node(id: &str) -> Value {
    json!({"id": id, "kind": "k", "label": id})
}

fn edge(id: &str, s: &str, t: &str) -> Value {
    json!({"id": id, "kind": "calls", "source": s, "target": t})
}

/// A chain a-b-c-d-e-f.
fn chain(extra: bool) -> Value {
    let mut edges = vec![
        edge("ab", "a", "b"),
        edge("bc", "b", "c"),
        edge("cd", "c", "d"),
        edge("de", "d", "e"),
        edge("ef", "e", "f"),
    ];
    if extra {
        edges.push(edge("ac", "a", "c"));
    }
    json!({"nodes": nodes(&["a", "b", "c", "d", "e", "f"]), "edges": edges})
}

fn nodes(ids: &[&str]) -> Vec<Value> {
    ids.iter().map(|id| node(id)).collect()
}

/// Labels for every edge, among them ones that are not resident at first and one for no edge at all.
fn all_labels() -> Value {
    let mut m = serde_json::Map::new();
    for id in ["ab", "bc", "cd", "de", "ef", "ac", "nowhere"] {
        m.insert(id.into(), json!({"text": id, "width": 30, "height": 14}));
    }
    Value::Object(m)
}

fn serve(session: &mut EngineSession, request: Value, graph: &Value, revision: u64) -> Value {
    let mut blocks: Vec<Value> = Vec::new();
    for round in 0..20 {
        let mut r = request.clone();
        r["blocks"] = json!(blocks);
        r["round"] = json!(round);
        let answer = session.run_value(&r);
        if answer["error"] != "demand" {
            return answer;
        }
        let loaded = call(
            json!({"op": "referenceBlocks", "graph": graph, "revision": revision,
            "demands": answer["demand"]["blocks"]}),
        );
        blocks.extend(loaded["blocks"].as_array().unwrap().iter().cloned());
    }
    panic!("the demand never ended");
}

fn label_ids(session: &mut EngineSession) -> BTreeSet<String> {
    let scene = session.run_value(&json!({"op": "scene"}));
    assert_eq!(scene["ok"], true, "{scene}");
    scene["scene"]["labels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["id"].as_str().unwrap().to_string())
        .collect()
}

fn set(ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(|s| s.to_string()).collect()
}

#[test]
fn scope_session_places_labels_after_open_expand_and_refresh() {
    let graph = chain(false);
    let mut s = EngineSession::default();
    let opened = serve(
        &mut s,
        json!({"op": "openScope", "open": true, "revision": 7,
            "scope": {"kind": "neighbourhood", "anchors": ["a"], "hops": 1},
            "options": {"edgeLabels": all_labels()}}),
        &graph,
        7,
    );
    assert_eq!(opened["ok"], true, "{opened}");
    // The labels of edges that are not resident (cd, de, ef, ac, nowhere) are kept and placed once the edge is resident.
    assert_eq!(label_ids(&mut s), set(&["ab"]));

    let expanded = serve(
        &mut s,
        json!({"op": "expandScope", "moreHops": 2}),
        &graph,
        7,
    );
    assert_eq!(expanded["ok"], true, "{expanded}");
    assert_eq!(label_ids(&mut s), set(&["ab", "bc", "cd"]));

    // An eviction takes the label of the evicted member's edge with it (and keeps it for a later expansion).
    let evicted = serve(
        &mut s,
        json!({"op": "evictScope", "drop": ["d"]}),
        &graph,
        7,
    );
    assert_eq!(evicted["ok"], true, "{evicted}");
    assert_eq!(label_ids(&mut s), set(&["ab", "bc"]));

    // A refresh to a newer store revision that brings a new edge: its label (sent at the start) is placed.
    let newer = chain(true);
    let refreshed = serve(
        &mut s,
        json!({"op": "refreshScope", "storeRevision": 8}),
        &newer,
        8,
    );
    assert_eq!(refreshed["ok"], true, "{refreshed}");
    assert_eq!(label_ids(&mut s), set(&["ab", "ac", "bc"]));
}

#[test]
fn a_scope_without_edge_labels_has_no_labels_and_no_omitted_list() {
    let graph = chain(false);
    let mut s = EngineSession::default();
    let opened = serve(
        &mut s,
        json!({"op": "openScope", "open": true, "revision": 7,
            "scope": {"kind": "neighbourhood", "anchors": ["a"], "hops": 2}}),
        &graph,
        7,
    );
    assert_eq!(opened["ok"], true, "{opened}");
    let scene = s.run_value(&json!({"op": "scene"}));
    assert_eq!(scene["scene"]["labels"], json!([]));
    assert!(scene["scene"].get("labelsOmitted").is_none(), "{scene}");
}

#[test]
fn a_label_that_cannot_be_placed_is_named_in_the_scene() {
    // A dense graph with big labels: some find no place. Placed and omitted together are the labelled edges, with nothing twice.
    let (left, right): (Vec<String>, Vec<String>) = (
        (0..7).map(|i| format!("l{i}")).collect(),
        (0..7).map(|i| format!("r{i}")).collect(),
    );
    let ids: Vec<&str> = left.iter().chain(&right).map(String::as_str).collect();
    let mut edges = Vec::new();
    let mut labels = serde_json::Map::new();
    for l in &left {
        for r in &right {
            let id = format!("{l}-{r}");
            labels.insert(id.clone(), json!({"text": id, "width": 140, "height": 60}));
            edges.push(edge(&id, l, r));
        }
    }
    let mut s = EngineSession::default();
    let answer = s.run_value(
        &json!({"op": "import", "graph": {"nodes": nodes(&ids), "edges": edges},
        "limit": 20, "options": {"edgeLabels": labels}}),
    );
    assert_eq!(answer["ok"], true, "{answer}");
    let scene = s.run_value(&json!({"op": "scene"}));
    let omitted: Vec<String> = serde_json::from_value(scene["scene"]["labelsOmitted"].clone())
        .unwrap_or_else(|_| panic!("nothing omitted in a dense graph: {scene}"));
    let placed = label_ids(&mut s);
    assert!(!omitted.is_empty() && !placed.is_empty());
    assert!(omitted.windows(2).all(|w| w[0] < w[1]), "ascending");
    assert!(omitted.iter().all(|id| !placed.contains(id)));
    assert_eq!(omitted.len() + placed.len(), 49);
}

#[test]
fn the_scene_filter_narrows_the_omitted_labels_to_what_is_drawn() {
    let ids: Vec<String> = (0..7)
        .map(|i| format!("l{i}"))
        .chain((0..7).map(|i| format!("r{i}")))
        .collect();
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    let mut edges = Vec::new();
    let mut labels = serde_json::Map::new();
    for l in 0..7 {
        for r in 0..7 {
            let id = format!("l{l}-r{r}");
            labels.insert(id.clone(), json!({"text": id, "width": 140, "height": 60}));
            edges.push(edge(&id, &format!("l{l}"), &format!("r{r}")));
        }
    }
    let imported = call(
        json!({"op": "import", "graph": {"nodes": nodes(&ids), "edges": edges},
        "limit": 20, "options": {"edgeLabels": labels}}),
    );
    assert_eq!(imported["ok"], true, "{imported}");
    let snapshot = imported["snapshot"].clone();
    let before = call(json!({"op": "scene", "snapshot": snapshot}));
    assert!(before["scene"]["labelsOmitted"].is_array(), "{before}");
    let filtered = call(
        json!({"op": "filter", "snapshot": snapshot, "hide": {"edgeKinds": ["calls"]},
        "expectedRevision": snapshot["revision"], "expectedLayoutVersion": snapshot["layoutVersion"]}),
    );
    assert_eq!(filtered["ok"], true, "{filtered}");
    let after = call(json!({"op": "scene", "snapshot": filtered["snapshot"]}));
    assert!(after["scene"].get("labelsOmitted").is_none(), "{after}");
}

fn overview_graph() -> Value {
    // Two triangles joined by one edge, so that the overview has plain edges between leaves.
    json!({"nodes": nodes(&["a", "b", "c", "d", "e"]),
        "edges": [edge("ab", "a", "b"), edge("bc", "b", "c"), edge("ca", "c", "a"), edge("cd", "c", "d"), edge("de", "d", "e")]})
}

fn overview_request(labels: Value) -> Value {
    json!({"op": "overview", "graph": overview_graph(),
        "options": {"communities": 0, "gap": 80, "edgeLabels": labels}})
}

#[test]
fn overview_accepts_edge_labels_and_answers_a_box_per_labelled_drawn_edge() {
    let labels = json!({
        "ab": {"text": "ab", "width": 20, "height": 10},
        "de": {"text": "de", "width": 20, "height": 10},
        "nowhere": {"text": "x", "width": 20, "height": 10}});
    let answer = call(overview_request(labels));
    assert_eq!(answer["ok"], true, "{answer}");
    let o = &answer["overview"];
    let ids: BTreeSet<String> = o["placedLabels"]
        .as_array()
        .unwrap_or_else(|| panic!("no labels: {answer}"))
        .iter()
        .map(|l| l["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids, set(&["ab", "de"]));
    for l in o["placedLabels"].as_array().unwrap() {
        assert_eq!(l["kind"], "edge");
        for k in ["x", "y", "width", "height"] {
            assert!(l["bounds"][k].is_number(), "{l}");
        }
        assert_eq!(l["bounds"]["width"], 20.0);
    }
}

#[test]
fn overview_without_edge_labels_is_unchanged() {
    let answer = call(json!({"op": "overview", "graph": overview_graph(),
        "options": {"communities": 0}}));
    assert_eq!(answer["ok"], true, "{answer}");
    assert!(answer["overview"].get("placedLabels").is_none(), "{answer}");
    assert!(
        answer["overview"].get("labelsOmitted").is_none(),
        "{answer}"
    );
}

#[test]
fn overview_names_a_label_it_cannot_place_and_refuses_a_bad_size() {
    // Two nodes whose discs touch (no gap): there is no visible segment to put the label on.
    let answer = call(json!({"op": "overview",
        "graph": {"nodes": nodes(&["a", "b"]), "edges": [edge("ab", "a", "b")]},
        "options": {"communities": 0, "nodeRadius": 10, "gap": 0,
            "edgeLabels": {"ab": {"text": "ab", "width": 20, "height": 10}}}}));
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(
        answer["overview"]["labelsOmitted"],
        json!(["ab"]),
        "{answer}"
    );
    assert_eq!(answer["overview"]["placedLabels"], json!([]), "{answer}");
    let bad = call(overview_request(
        json!({"ab": {"text": "x", "width": -1, "height": 5}}),
    ));
    assert_eq!(bad["ok"], false, "{bad}");
}
