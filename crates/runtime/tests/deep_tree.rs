//! A long chain of children laid out as a tree or radial tree, through `dispatch` (#529): an end-to-end check that the
//! import takes the chain. The view limit of `import` is 10,000, so the chain is that long; the stack-overflow test is the
//! one of `tree.rs` (a million children through the placement functions).

use arqlet_runtime::dispatch;
use serde_json::{json, Value};

const CHAIN: usize = 10_000;

fn chain(strategy: &str) -> Value {
    let nodes: Vec<Value> = (0..CHAIN)
        .map(|i| json!({"id": format!("n{i:06}"), "kind": "node", "label": "n", "parentId": null}))
        .collect();
    let edges: Vec<Value> = (1..CHAIN)
        .map(|i| json!({"id": format!("e{i}"), "kind": "flow", "source": format!("n{:06}", i - 1), "target": format!("n{i:06}")}))
        .collect();
    json!({"nodes": nodes, "edges": edges, "defaultDirection": "auto", "defaultStrategy": strategy, "defaultRouting": "straight"})
}

#[test]
fn a_long_chain_lays_out_as_a_tree_and_as_a_radial_tree_without_overflowing_the_stack() {
    for strategy in ["tree", "radial"] {
        let request = json!({"op": "import", "graph": chain(strategy), "limit": CHAIN});
        let answer: Value = serde_json::from_str(&dispatch(&request.to_string())).unwrap();
        assert!(
            answer.get("error").is_none(),
            "{strategy}: {}",
            answer["error"]
        );
        assert!(answer.is_object(), "{strategy}");
    }
}
