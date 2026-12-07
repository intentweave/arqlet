//! Provisional (#460, #469): the first view of a division was a handful of boxes when Louvain's clusters were too dense to open
//! within `edges` (the 1M synthetic source: five clusters of 474 to 1,046 packages). Such a cluster is now divided again into
//! nested communities (`communityLinks`, set from `edges` by the search), recursively. Seeded, small: a flat graph of uniformly
//! random edges (the cross edges of the 1M synthetic source at package level), where Louvain finds a few clusters of about
//! equal size whatever the threshold.
use arqlet_runtime::{dispatch, structured, take_prepared_candidates};
use serde_json::{json, Value};

struct Rng(u64);
impl Rng {
    fn next(&mut self, bound: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % bound.max(1)
    }
}

fn random_flat(n: usize, degree: usize, seed: u64) -> Value {
    let mut rng = Rng(seed);
    let nodes: Vec<Value> = (0..n)
        .map(|p| json!({"id": format!("p{p:04}"), "kind": "package", "label": format!("p{p}")}))
        .collect();
    let mut edges = Vec::new();
    for p in 0..n {
        for k in 0..degree {
            let q = (p + 1 + rng.next(n - 1)) % n;
            edges.push(json!({"id": format!("e{p}-{k}"), "kind": "calls", "source": format!("p{p:04}"), "target": format!("p{q:04}")}));
        }
    }
    json!({"nodes": nodes, "edges": edges})
}

fn import(graph: &Value, options: &Value) -> Value {
    let answer = dispatch(
        &json!({"op": "import", "graph": graph, "limit": 10_000, "options": options}).to_string(),
    );
    serde_json::from_str(&answer).expect("json")
}

/// The first view of an import with `nodes` and `edges` budgets and `edgesBindCommunities`: (boxes, routes, candidates prepared).
fn first_view(graph: &Value, nodes: usize, edges: usize) -> (usize, usize, usize) {
    let options = json!({"levelOfDetail": {"nodes": nodes, "edges": edges, "edgesBindCommunities": true}, "liftEdges": true});
    take_prepared_candidates();
    let answer = import(graph, &options);
    let prepared = take_prepared_candidates();
    assert_eq!(answer["ok"], json!(true), "{:.300}", answer.to_string());
    let snapshot = &answer["snapshot"];
    let boxes = snapshot["boxes"].as_object().expect("boxes").len();
    let routes = snapshot["graph"]["edges"].as_array().expect("edges").len();
    (boxes, routes, prepared)
}

/// An import with the budgets: the options its snapshot stores and the answer.
fn stored_options(graph: &Value, nodes: usize, edges: usize) -> (Value, Value) {
    let options = json!({"levelOfDetail": {"nodes": nodes, "edges": edges, "edgesBindCommunities": true}, "liftEdges": true});
    let answer = import(graph, &options);
    assert_eq!(answer["ok"], json!(true));
    (answer["snapshot"]["options"].clone(), answer)
}

#[test]
fn a_dense_cluster_is_divided_again_so_that_the_first_view_opens_within_the_edge_budget() {
    // The case #460 pinned as 5 boxes (600 packages, `nodes` 300): Louvain's few clusters hold far more links than `edges`
    // allows, so each is divided again into nested communities, and the first view shows many more boxes, with at most
    // `edges` routes. The first candidate is still the only one prepared.
    let graph = random_flat(600, 10, 11);
    let mut last = 0;
    for (edges, at_least) in [(60, 15), (150, 40), (300, 100), (600, 200)] {
        let (boxes, routes, prepared) = first_view(&graph, 300, edges);
        assert_eq!(prepared, 1, "edges {edges}");
        assert!(routes <= edges, "edges {edges}: {routes} routes");
        assert!(boxes >= at_least, "edges {edges}: {boxes} boxes");
        assert!(boxes >= last, "more room, no fewer boxes");
        last = boxes;
    }
    // With room for the routes the clusters open as before.
    let (open_boxes, open_routes, _) = first_view(&graph, 300, 3000);
    assert!(open_boxes > 250 && open_routes > 600, "{open_boxes} boxes");
}

#[test]
fn the_nested_communities_hold_every_package_once_and_the_stored_choice_reproduces_them() {
    let graph = random_flat(600, 10, 11);
    let (options, answer) = stored_options(&graph, 300, 150);
    // The engine stored the budget the clusters were divided by, and the threshold it chose.
    assert_eq!(options["communityLinks"], json!(150), "{options}");
    assert!(options["communities"].as_u64().unwrap() > 0);
    let source: arqlet_model::Graph = serde_json::from_value(graph.clone()).unwrap();
    let layout_options: arqlet_model::LayoutOptions =
        serde_json::from_value(options.clone()).unwrap();
    let view = structured(&source, &layout_options).unwrap();
    let packages = view.nodes.iter().filter(|n| n.kind == "package").count();
    assert_eq!(packages, 600);
    let ids: std::collections::BTreeSet<&str> = view.nodes.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(ids.len(), view.nodes.len(), "ids are unique");
    let parent: std::collections::BTreeMap<&str, Option<&str>> = view
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let mut deepest = 0;
    for node in &view.nodes {
        let mut at = node.parent_id.as_deref();
        let mut depth = 0;
        while let Some(p) = at {
            assert!(ids.contains(p), "the parent {p} exists");
            depth += 1;
            at = parent[p];
        }
        deepest = deepest.max(depth);
    }
    assert!(deepest >= 2, "communities nest: {deepest} levels");
    // Importing again with the stored options gives the same structure and the same first view, without a search.
    take_prepared_candidates();
    let again = import(&graph, &options);
    assert_eq!(take_prepared_candidates(), 0);
    assert_eq!(again["snapshot"]["graph"], answer["snapshot"]["graph"]);
    assert_eq!(again["snapshot"]["options"], options);
}

#[test]
fn the_nested_structure_is_the_same_on_every_run() {
    let graph = random_flat(600, 10, 11);
    let first = stored_options(&graph, 300, 150).1;
    let second = stored_options(&graph, 300, 150).1;
    assert_eq!(first["snapshot"]["graph"], second["snapshot"]["graph"]);
    assert_eq!(first["snapshot"]["options"], second["snapshot"]["options"]);
}

/// (id, parent) of every node of a snapshot's view, community nodes included.
fn structure(snapshot: &Value) -> Vec<(String, Option<String>)> {
    snapshot["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            (
                n["id"].as_str().unwrap().to_string(),
                n["parentId"].as_str().map(str::to_string),
            )
        })
        .collect()
}

#[test]
fn a_patch_that_changes_the_nested_partition_gives_the_structure_of_a_fresh_import_for_any_thread_count(
) {
    let graph = random_flat(600, 10, 11);
    let (options, answer) = stored_options(&graph, 300, 150);
    let snapshot = answer["snapshot"].clone();
    // Edges between packages of different clusters, enough to move members between the nested communities.
    let mut rng = Rng(5);
    let fresh_edges: Vec<Value> = (0..60)
        .map(|k| {
            let (a, b) = (rng.next(600), rng.next(600));
            json!({"id": format!("x{k}"), "kind": "calls", "source": format!("p{a:04}"), "target": format!("p{b:04}")})
        })
        .collect();
    let run = |threads: u64| -> Value {
        let mut r = json!({"op": "patch", "snapshot": snapshot, "threads": threads,
            "patch": {"edges": fresh_edges},
            "expectedRevision": snapshot["revision"], "expectedLayoutVersion": snapshot["layoutVersion"]});
        r["options"] = options.clone();
        serde_json::from_str(&dispatch(&r.to_string())).unwrap()
    };
    let (one, four) = (run(1), run(4));
    assert_eq!(one["ok"], json!(true), "{:.300}", one.to_string());
    assert_eq!(one, four, "the answer depends on the thread count");
    // The communities the patched view shows are those the structure of the patched graph has, nested ones included.
    let mut patched = graph.clone();
    patched["edges"]
        .as_array_mut()
        .unwrap()
        .extend(fresh_edges.iter().cloned());
    assert_eq!(one["snapshot"]["options"]["communityLinks"], json!(150));
    let source: arqlet_model::Graph = serde_json::from_value(patched).unwrap();
    let layout_options: arqlet_model::LayoutOptions =
        serde_json::from_value(options.clone()).unwrap();
    let view = structured(&source, &layout_options).unwrap();
    let expected: std::collections::BTreeMap<&str, Option<&str>> = view
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let shown = structure(&one["snapshot"]);
    assert!(shown.iter().any(|(id, _)| id.contains("community:")));
    for (id, parent) in &shown {
        assert_eq!(
            expected.get(id.as_str()).copied(),
            Some(parent.as_deref()),
            "{id}"
        );
    }
}

fn nested_ids(snapshot: &Value) -> usize {
    snapshot["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["id"].as_str().unwrap().contains('/'))
        .count()
}

#[test]
fn a_division_the_user_chose_stays_flat_with_a_search_and_nests_only_by_a_hand_set_budget() {
    let graph = random_flat(600, 10, 11);
    // Their own `communities` with the budgets: the search runs but divides nothing it did not choose, so no `communityLinks`.
    for options in [
        json!({"communities": 60, "levelOfDetail": {"nodes": 300, "edges": 150, "edgesBindCommunities": true}, "liftEdges": true}),
        json!({"communities": 60, "levelOfDetail": {"detail": "auto", "detailTargetMs": 5}, "liftEdges": true}),
    ] {
        let answer = import(&graph, &options);
        assert_eq!(answer["ok"], json!(true));
        let stored = &answer["snapshot"]["options"];
        assert!(stored.get("communityLinks").is_none(), "{stored}");
        assert_eq!(nested_ids(&answer["snapshot"]), 0);
        assert!(stored["levelOfDetail"]["detailChosen"]
            .get("communityLinks")
            .is_none());
    }
    // By hand, with `communities` and no search at all: the clusters nest.
    let by_hand = import(
        &graph,
        &json!({"communities": 300, "communityLinks": 100, "liftEdges": true}),
    );
    let source: arqlet_model::Graph = serde_json::from_value(graph.clone()).unwrap();
    let count = |options: Value| {
        let o: arqlet_model::LayoutOptions = serde_json::from_value(options).unwrap();
        structured(&source, &o)
            .unwrap()
            .nodes
            .iter()
            .filter(|n| n.id.contains('/'))
            .count()
    };
    assert_eq!(count(json!({"communities": 300})), 0);
    assert!(count(json!({"communities": 300, "communityLinks": 100})) > 0);
    assert_eq!(by_hand["snapshot"]["options"]["communityLinks"], json!(100));
}

#[test]
fn a_chain_of_patches_keeps_the_nested_structure_of_a_fresh_one() {
    let graph = random_flat(600, 10, 11);
    let (options, answer) = stored_options(&graph, 300, 150);
    let source: arqlet_model::Graph = serde_json::from_value(graph.clone()).unwrap();
    let layout_options: arqlet_model::LayoutOptions =
        serde_json::from_value(options.clone()).unwrap();
    assert!(
        structured(&source, &layout_options)
            .unwrap()
            .nodes
            .iter()
            .any(|n| n.id.contains('/')),
        "the source structure nests"
    );
    let mut snapshot = answer["snapshot"].clone();
    let mut edges = graph["edges"].as_array().unwrap().clone();
    let mut rng = Rng(9);
    for round in 0..3 {
        let fresh: Vec<Value> = (0..25)
            .map(|k| {
                let (a, b) = (rng.next(600), rng.next(600));
                json!({"id": format!("c{round}-{k}"), "kind": "calls", "source": format!("p{a:04}"), "target": format!("p{b:04}")})
            })
            .collect();
        let request = json!({"op": "patch", "snapshot": snapshot, "patch": {"edges": fresh},
            "expectedRevision": snapshot["revision"], "expectedLayoutVersion": snapshot["layoutVersion"]});
        let answer: Value = serde_json::from_str(&dispatch(&request.to_string())).unwrap();
        assert_eq!(answer["ok"], json!(true), "{:.300}", answer.to_string());
        snapshot = answer["snapshot"].clone();
        edges.extend(fresh);
        let patched = json!({"nodes": graph["nodes"], "edges": edges});
        let source: arqlet_model::Graph = serde_json::from_value(patched).unwrap();
        let expected: std::collections::BTreeMap<String, Option<String>> =
            structured(&source, &layout_options)
                .unwrap()
                .nodes
                .iter()
                .map(|n| (n.id.clone(), n.parent_id.clone()))
                .collect();
        for node in snapshot["graph"]["nodes"].as_array().unwrap() {
            let id = node["id"].as_str().unwrap();
            let parent = node["parentId"].as_str().map(str::to_string);
            assert_eq!(expected.get(id), Some(&parent), "round {round}: {id}");
        }
        assert_eq!(snapshot["options"]["communityLinks"], json!(150));
    }
}

#[test]
fn a_divided_import_is_the_same_for_one_and_four_threads() {
    let graph = random_flat(600, 10, 11);
    let options = json!({"levelOfDetail": {"nodes": 300, "edges": 150, "edgesBindCommunities": true}, "liftEdges": true});
    let run = |threads: u64| -> Value {
        let request = json!({"op": "import", "graph": graph, "limit": 10_000, "options": options, "threads": threads});
        serde_json::from_str(&dispatch(&request.to_string())).unwrap()
    };
    let (one, four) = (run(1), run(4));
    assert_eq!(one["ok"], json!(true));
    assert_eq!(one["snapshot"]["options"]["communityLinks"], json!(150));
    assert_eq!(one, four);
}
