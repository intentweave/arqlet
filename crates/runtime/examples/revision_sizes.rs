//! Sizes of the structures of a revision (ADR 0041, provisional; sizes and counts only, no timings). A generated graph (the
//! generator of `bounded_edits`: 10 nodes and 20 edges per root, seed 1) is parsed and the heap of what a session keeps
//! of it is counted: the node and edge lists, the id tables, the graph index, the query index, the patch cache's
//! per-node arrays; then, for chunk sizes of 1 024, 4 096 and 16 384 entries, how many chunks each array has and what one
//! chunk costs to copy. With `SESSION=1` the graph is also imported bounded (limit 10 000) and the session's own estimate
//! and the size of the view are printed.
//!
//!   cargo run --release -p arqlet-runtime --example revision_sizes -- NODES
//!
//! Prints one JSON line.
use arqlet_runtime::memory;
use serde_json::json;
use std::fmt::Write;
use std::mem::size_of;
use std::sync::Arc;

fn graph_text(nodes: usize, variant: u32) -> (String, usize, usize) {
    let roots = nodes / 10;
    let mut seed: u64 = 1;
    let mut next = move |bound: usize| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((seed >> 33) as usize) % bound
    };
    let mut text = String::with_capacity(nodes * 140);
    text.push_str("{\"nodes\":[");
    let mut count = 0;
    for r in 0..roots {
        if r > 0 {
            text.push(',');
        }
        write!(
            text,
            "{{\"id\":\"r{r}\",\"kind\":\"package\",\"label\":\"package {r}\"}}"
        )
        .unwrap();
        count += 1;
        for f in 0..9 {
            write!(
                text,
                ",{{\"id\":\"r{r}n{f}\",\"kind\":\"fn\",\"label\":\"fn {r}.{f}{tag}\",\"parentId\":\"r{r}\"}}",
                tag = if variant > 0 && (r * 10 + f) % 100 == 0 { format!(" v{variant}") } else { String::new() }
            )
            .unwrap();
            count += 1;
        }
    }
    text.push_str("],\"edges\":[");
    let mut edges = 0;
    let mut edge = |text: &mut String, a: String, b: String| {
        if edges > 0 {
            text.push(',');
        }
        write!(
            text,
            "{{\"id\":\"e{edges}\",\"kind\":\"calls\",\"source\":\"{a}\",\"target\":\"{b}\"}}"
        )
        .unwrap();
        edges += 1;
    };
    for r in 0..roots {
        for f in 1..9 {
            edge(&mut text, format!("r{r}n{}", f - 1), format!("r{r}n{f}"));
        }
        edge(
            &mut text,
            format!("r{r}n0"),
            format!("r{}n1", (r + 1) % roots),
        );
        let near = (r + 1 + next(50)) % roots;
        edge(
            &mut text,
            format!("r{r}n{}", next(9)),
            format!("r{near}n{}", next(9)),
        );
        for _ in 0..10 {
            edge(
                &mut text,
                format!("r{r}n{}", next(9)),
                format!("r{r}n{}", next(9)),
            );
        }
    }
    text.push_str("]}");
    (text, count, edges)
}

fn main() {
    let nodes: usize = std::env::args()
        .nth(1)
        .and_then(|n| n.parse().ok())
        .expect("NODES");
    let (text, node_count, edge_count) = graph_text(nodes, 0);
    let graph: arqlet_model::Graph = serde_json::from_str(&text).unwrap();
    let session_text = std::env::var("SESSION").is_ok().then(|| text.clone());
    drop(text);
    let total = memory::graph(&graph);
    let mut nodes_graph = graph.shell();
    nodes_graph.nodes = graph.nodes.clone();
    let nodes_only = memory::graph(&nodes_graph);
    drop(nodes_graph);
    let edges_bytes = total - nodes_only;
    let graph = Arc::new(graph);
    let index = arqlet_model::GraphIndex::of_shared(graph.clone());
    let index_total = memory::index(&index);
    let arrays = json!({
        "nodeStructBytes": size_of::<arqlet_model::Node>(),
        "edgeStructBytes": size_of::<arqlet_model::Edge>(),
        "nodeList": nodes_only,
        "edgeList": edges_bytes,
        "graphIndex": {"total": index_total,
            "parent": index.parent.capacity() * size_of::<Option<usize>>(),
            "container": index.container.capacity(),
            "ends": index.ends.capacity() * size_of::<(Option<usize>, Option<usize>)>(),
            "nodeIdTable": index_total
                - index.parent.capacity() * size_of::<Option<usize>>()
                - index.container.capacity()
                - index.ends.capacity() * size_of::<(Option<usize>, Option<usize>)>()},
    });
    let query_index = arqlet_query_model::ModelIndex::new(&graph);
    let query_bytes = query_index.heap_bytes();
    // The per-node arrays of the patch cache (`children` u32, `degree` u64) and its edge-id table.
    let (edge_table, _) =
        arqlet_model::ids::Table::first(graph.edges.len(), |p| graph.edges[p].id.as_str());
    let patch_cache = json!({
        "children": node_count * size_of::<u32>(),
        "degree": node_count * size_of::<u64>(),
        "edgeTable": edge_table.heap_bytes(),
    });
    let mut chunks = vec![];
    for size in [1024usize, 4096, 16384] {
        let per_node = nodes_only / node_count.max(1);
        let per_edge = edges_bytes / edge_count.max(1);
        let row = |len: usize| len.div_ceil(size);
        chunks.push(json!({
            "chunk": size,
            "nodeChunks": row(node_count), "nodeChunkBytes": size * per_node,
            "edgeChunks": row(edge_count), "edgeChunkBytes": size * per_edge,
            "indexEndsChunkBytes": size * size_of::<(Option<usize>, Option<usize>)>(),
            "degreeChunkBytes": size * size_of::<u64>(),
            // The spine: one pointer per chunk, copied on every write that publishes a revision.
            "nodeSpineBytes": row(node_count) * size_of::<usize>(),
            "edgeSpineBytes": row(edge_count) * size_of::<usize>(),
        }));
    }
    let mut out = json!({"nodes": node_count, "edges": edge_count, "bytes": arrays,
        "queryIndex": query_bytes, "patchCache": patch_cache, "chunks": chunks});
    if let Some(text) = session_text {
        let request = format!(
            "{{\"op\":\"import\",\"graph\":{text},\"limit\":10000,\"options\":{{}},\"scene\":false}}"
        );
        drop(text);
        let mut session = arqlet_runtime::engine_session::EngineSession::new();
        let answer: serde_json::Value = serde_json::from_str(&session.run(&request)).unwrap();
        assert_eq!(answer["ok"], true, "{answer}");
        let heap = session.heap_estimate();
        let snapshot = session.snapshot().expect("a snapshot");
        out["session"] = json!({"heapEstimate": heap,
            "viewNodes": snapshot.graph.nodes.len(), "viewEdges": snapshot.graph.edges.len(),
            "boxes": snapshot.boxes.len(), "routes": snapshot.routes.len(),
            "boundedSource": snapshot.full_graph.is_some()});
    }
    println!("{out}");
}
