//! Provisional (#929): time and peak memory of the column import against the JSON import, on a generated graph.
//!
//! `column_import_bench <none|json|columns> <nodes> [limit]`: the source arrays are generated first (the host's own data),
//! then the graph is handed to a session either as JSON text (a `serde_json::Value` per node and edge, written to text, read
//! by `Session::run`) or from the columns (`Graph::from_columns`, `Session::handle`). Prints one JSON line; the peak
//! resident size comes from the shell (`/usr/bin/time -l`). Results: `benchmarks/results/rust-column-import-929-20261217.md`.
use arqlet::model::{Graph, GraphColumns};
use arqlet::protocol::Request;
use std::time::Instant;

struct Source {
    node_ids: Vec<String>,
    node_kinds: Vec<String>,
    node_labels: Vec<String>,
    node_parents: Vec<Option<String>>,
    edge_ids: Vec<String>,
    edge_kinds: Vec<String>,
    edge_sources: Vec<String>,
    edge_targets: Vec<Option<String>>,
}

/// Containers of 100 members at the top level; two edges a node: one to the next node (a ring), one to a node a fixed
/// generator picks (seed 1, a 64-bit linear congruential generator), so cycles, parallel edges and self-loops occur.
fn generate(n: usize) -> Source {
    let groups = n.div_ceil(100);
    let total = n + groups;
    let mut s = Source {
        node_ids: Vec::with_capacity(total),
        node_kinds: Vec::with_capacity(total),
        node_labels: Vec::with_capacity(total),
        node_parents: Vec::with_capacity(total),
        edge_ids: Vec::new(),
        edge_kinds: Vec::new(),
        edge_sources: Vec::new(),
        edge_targets: Vec::new(),
    };
    for g in 0..groups {
        s.node_ids.push(format!("g{g}"));
        s.node_kinds.push("group".into());
        s.node_labels.push(format!("Group {g}"));
        s.node_parents.push(None);
    }
    for i in 0..n {
        s.node_ids.push(format!("n{i}"));
        s.node_kinds.push("fn".into());
        s.node_labels.push(format!("Function {i}"));
        s.node_parents.push(Some(format!("g{}", i / 100)));
    }
    let mut state: u64 = 1;
    for i in 0..n {
        s.edge_ids.push(format!("r{i}"));
        s.edge_kinds.push("calls".into());
        s.edge_sources.push(format!("n{i}"));
        s.edge_targets.push(Some(format!("n{}", (i + 1) % n)));
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let t = (state >> 33) as usize % n;
        s.edge_ids.push(format!("x{i}"));
        s.edge_kinds.push("uses".into());
        s.edge_sources.push(format!("n{i}"));
        s.edge_targets.push(Some(format!("n{t}")));
    }
    s
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mode = args.get(1).map_or("none", String::as_str);
    let n: usize = args.get(2).and_then(|n| n.parse().ok()).unwrap_or(100_000);
    let limit: u64 = args.get(3).and_then(|n| n.parse().ok()).unwrap_or(500);
    let s = generate(n);
    let started = Instant::now();
    let mut session = arqlet::Session::new();
    let (build, answer) = match mode {
        "json" => {
            let nodes: Vec<serde_json::Value> = (0..s.node_ids.len())
                .map(|i| {
                    serde_json::json!({"id": s.node_ids[i], "kind": s.node_kinds[i],
                        "label": s.node_labels[i], "parentId": s.node_parents[i]})
                })
                .collect();
            let edges: Vec<serde_json::Value> = (0..s.edge_ids.len())
                .map(|i| {
                    serde_json::json!({"id": s.edge_ids[i], "kind": s.edge_kinds[i],
                        "source": s.edge_sources[i], "target": s.edge_targets[i]})
                })
                .collect();
            let text = serde_json::json!({"op": "import", "limit": limit,
                "graph": {"nodes": nodes, "edges": edges}})
            .to_string();
            drop((nodes, edges));
            let build = started.elapsed();
            (build, session.run(&text))
        }
        "columns" => {
            let graph = Graph::from_columns(
                GraphColumns {
                    node_ids: &s.node_ids,
                    node_kinds: &s.node_kinds,
                    node_labels: &s.node_labels,
                    node_parents: &s.node_parents,
                    edge_ids: &s.edge_ids,
                    edge_kinds: &s.edge_kinds,
                    edge_sources: &s.edge_sources,
                    edge_targets: &s.edge_targets,
                    edge_weights: &[],
                },
                Vec::new(),
                Vec::new(),
            )
            .expect("equal columns");
            let build = started.elapsed();
            let answer = session
                .handle(Request::Import {
                    graph: Box::new(graph),
                    limit,
                    options: None,
                })
                .to_json();
            (build, answer)
        }
        _ => (started.elapsed(), String::new()),
    };
    let total = started.elapsed();
    println!(
        "{{\"mode\":\"{mode}\",\"nodes\":{n},\"limit\":{limit},\"buildMs\":{:.0},\"totalMs\":{:.0},\"answerBytes\":{},\"ok\":{}}}",
        build.as_secs_f64() * 1e3,
        total.as_secs_f64() * 1e3,
        answer.len(),
        answer.contains("\"ok\":true"),
    );
}
