//! A record written from a small arbitrary graph reads back to the same graph.
#![no_main]
use arbitrary::Arbitrary;
use arqlet_fuzz::LIMITS;
use arqlet_model::binary::{self, SnapshotReader};
use arqlet_model::lookup::{Entry, LookupIndex};
use arqlet_model::{Edge, Graph, Node, NodeShape, Snapshot, SourceGraph, ENGINE_VERSION};
use libfuzzer_sys::fuzz_target;
use std::sync::Arc;

#[derive(Arbitrary, Debug)]
struct N {
    id: String,
    kind: String,
    label: String,
    parent: Option<String>,
    shape: u8,
}

#[derive(Arbitrary, Debug)]
struct E {
    id: String,
    kind: String,
    source: String,
    target: Option<String>,
    weight: Option<u32>,
}

#[derive(Arbitrary, Debug)]
struct Input {
    nodes: Vec<N>,
    edges: Vec<E>,
    meta: Option<String>,
    revision: u64,
    piece: u16,
}

fn assert_same(back: &Graph, graph: &Graph) {
    assert_eq!((&back.nodes, &back.edges), (&graph.nodes, &graph.edges));
}

fuzz_target!(|input: Input| {
    let mut graph: Graph = serde_json::from_str(r#"{"nodes":[],"edges":[]}"#).unwrap();
    graph.nodes = input
        .nodes
        .iter()
        .map(|n| Node {
            id: n.id.clone(),
            kind: n.kind.clone(),
            label: n.label.clone(),
            parent_id: n.parent.clone(),
            shape: NodeShape::from_number(n.shape % 6).unwrap(),
            apex: Default::default(),
            points: None,
        })
        .collect::<Vec<_>>()
        .into();
    graph.edges = input
        .edges
        .iter()
        .map(|e| Edge {
            id: e.id.clone(),
            kind: e.kind.clone(),
            source: e.source.clone(),
            target: e.target.clone(),
            weight: e.weight,
        })
        .collect::<Vec<_>>()
        .into();
    // A polygon has points, which the binary form does not carry: the writer says so.
    let polygon = graph.nodes.iter().any(|n| n.shape == NodeShape::Polygon);

    let file = binary::encode_graph(&graph);
    assert_eq!(file.is_err(), polygon);
    let Ok(file) = file else { return };
    if file.len() as u64 > LIMITS.max_bytes {
        return;
    }
    assert_same(&binary::decode_graph(&file, &LIMITS).unwrap(), &graph);
    let indexed = binary::add_lookup(&file, &LIMITS).unwrap();
    assert_same(&binary::decode_graph(&indexed, &LIMITS).unwrap(), &graph);

    let mut snapshot: Snapshot = serde_json::from_value(serde_json::json!({
        "schemaVersion": 1, "engineVersion": ENGINE_VERSION, "revision": input.revision,
        "graph": {"nodes": [], "edges": []}, "boxes": {}, "routes": [], "recomputedContainers": [],
        "omittedUnresolvedEdges": 0
    }))
    .unwrap();
    snapshot.graph = graph.clone();
    snapshot.full_graph = Some(Arc::new(SourceGraph::from_graph(graph.clone())));
    let record = binary::encode_snapshot(&snapshot, None).unwrap();
    if record.len() as u64 <= LIMITS.max_bytes {
        let mut reader = SnapshotReader::new(LIMITS);
        for piece in record.chunks(1 + usize::from(input.piece)) {
            reader.feed(piece).unwrap();
        }
        for back in [
            binary::decode_snapshot(&record, &LIMITS).unwrap(),
            reader.finish().unwrap(),
        ] {
            assert_same(&back.snapshot.graph, &graph);
            assert_eq!(back.snapshot.revision, input.revision);
            let full = back.snapshot.full_graph.unwrap();
            assert!(full.nodes().iter().eq(graph.nodes.iter()));
            assert!(full.edges().iter().eq(graph.edges.iter()));
        }
    }

    let meta = input.meta.as_deref();
    let checkpoint =
        binary::encode_checkpoint(&graph, graph.nodes.iter(), graph.edges.iter(), None, meta);
    assert_eq!(
        checkpoint.is_err(),
        meta.is_some_and(|m| m.len() > binary::CHECKPOINT_META_MAX)
    );
    if let Ok(checkpoint) = checkpoint.as_deref() {
        if checkpoint.len() as u64 <= LIMITS.max_bytes {
            let back = binary::decode_checkpoint(checkpoint, &LIMITS).unwrap();
            assert_same(&back.graph, &graph);
            assert_eq!(back.meta.as_deref(), meta);
        }
    }

    let index = LookupIndex::build(graph.nodes.iter().map(|n| Entry {
        id: &n.id,
        kind: &n.kind,
        name: Some(&n.label),
        qualified: n.parent_id.as_deref(),
    }));
    if let Ok(index) = index {
        let bytes = binary::encode_index(&index).unwrap();
        if bytes.len() as u64 <= LIMITS.max_bytes {
            assert_eq!(binary::decode_index(&bytes, &LIMITS).unwrap(), Some(index));
        }
    }
});
