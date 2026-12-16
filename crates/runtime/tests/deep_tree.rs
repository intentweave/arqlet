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

/// A chain of `depth` nested containers, each holding one leaf that links to the next container (#806; the reproducer of the
/// record `benchmarks/results/tree-scans-806-20261216.md`).
fn nested_chain(depth: usize) -> Value {
    let mut nodes = Vec::with_capacity(2 * depth);
    let mut edges = Vec::with_capacity(depth);
    for i in 0..depth {
        let parent = if i == 0 {
            Value::Null
        } else {
            json!(format!("c{}", i - 1))
        };
        nodes.push(json!({"id": format!("c{i}"), "kind": "directory", "label": format!("c{i}"), "parentId": parent}));
        nodes.push(json!({"id": format!("l{i}"), "kind": "symbol", "label": format!("l{i}"), "parentId": format!("c{i}")}));
        if i + 1 < depth {
            edges.push(json!({"id": format!("e{i}"), "kind": "calls", "source": format!("l{i}"), "target": format!("c{}", i + 1)}));
        }
    }
    json!({"nodes": nodes, "edges": edges, "defaultStrategy": "tree"})
}

/// Nested containers three thousand deep import on the thread of the test: no recursion along the containment uses the stack
/// (a test thread has a smaller stack than the main thread, 2 MiB unless `RUST_MIN_STACK` says otherwise). Asserts that the
/// answer is complete: every node has a box, every edge a route, and there is no geometry issue.
#[test]
fn nested_containers_three_thousand_deep_import_on_a_test_thread() {
    const DEPTH: usize = 3_000;
    let request = json!({"op": "import", "graph": nested_chain(DEPTH), "limit": 10_000});
    let answer: Value = serde_json::from_str(&dispatch(&request.to_string())).unwrap();
    assert_eq!(answer["ok"], json!(true), "{}", answer["error"]);
    let snapshot = &answer["snapshot"];
    assert_eq!(snapshot["boxes"].as_object().unwrap().len(), 2 * DEPTH);
    assert_eq!(snapshot["routes"].as_array().unwrap().len(), DEPTH - 1);
    assert_eq!(snapshot["geometryIssues"], json!([]));
}
