//! Provisional (#460, 1M bug hunt): the first view of a division can be a handful of boxes when Louvain's clusters are larger
//! than the node budget. Seeded, small: a flat graph of uniformly random edges (the cross edges of the 1M synthetic source at
//! package level), where Louvain finds a few clusters of about equal size whatever the threshold.
use arqlet_runtime::{dispatch, take_prepared_candidates};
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

#[test]
fn a_tight_edge_budget_leaves_the_clusters_closed_and_the_search_does_not_look_further() {
    // The cause of the 5-box views at a 1M source (`levelOfDetail {nodes 1000, edges 3000}` over 4,329 packages: Louvain finds
    // five clusters of 474 to 1,046 packages, every one of which draws far more than 3,000 routes once opened, so the budget
    // closes them again): 600 packages with random links, `nodes` 300 divides the root (communities = 300), and Louvain's
    // clusters cannot be opened within `edges` 60. The first view is the top clusters with few routes, far under the node
    // budget; the first candidate fits `edges` (a view that opened nothing draws few routes), so no finer division is tried:
    // the thresholds only choose which containers are divided, Louvain's clusters of the root are the same for each.
    let graph = random_flat(600, 10, 11);
    let (boxes, routes, prepared) = first_view(&graph, 300, 60);
    assert_eq!(prepared, 1);
    assert!(boxes <= 40, "{boxes} boxes");
    assert!(routes <= 60, "{routes} routes");
    // The control: with room for the routes the same division opens, so the edge budget (not the node budget, 300) kept it closed.
    let (open_boxes, open_routes, _) = first_view(&graph, 300, 3000);
    assert!(open_boxes > 3 * boxes, "{open_boxes} against {boxes}");
    assert!(open_routes > 3 * routes, "{open_routes} against {routes}");
}
