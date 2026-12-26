//! The starting files of the fuzz targets (#982, `fuzz/run.sh`): one of each kind the readers take, written by the writers
//! and read back. With `ARQLET_FUZZ_SEEDS` set they are written there, one folder per target; nothing is committed.
use arqlet_model::binary::*;
use arqlet_model::lookup::{Entry, LookupIndex};
use arqlet_model::{Graph, Snapshot, SourceGraph, ENGINE_VERSION};
use serde_json::json;
use std::sync::Arc;

#[test]
fn every_seed_is_read_by_its_reader() {
    let graph: Graph = serde_json::from_value(json!({
        "nodes": [
            {"id": "m", "kind": "module", "label": "module", "parentId": null},
            {"id": "a", "kind": "fn", "label": "é", "parentId": "m"},
            {"id": "b", "kind": "fn", "label": "b", "parentId": "m", "shape": "circle"}
        ],
        "edges": [
            {"id": "e1", "kind": "calls", "source": "a", "target": "b", "weight": 3},
            {"id": "e2", "kind": "calls", "source": "a", "target": "a"},
            {"id": "u", "kind": "calls", "source": "b", "target": null}
        ]
    }))
    .unwrap();
    let mut snapshot: Snapshot = serde_json::from_value(json!({
        "schemaVersion": 1, "engineVersion": ENGINE_VERSION, "revision": 4,
        "graph": {"nodes": [], "edges": []}, "boxes": {"a": {"x": 0.0, "y": 0.0, "width": 10.0, "height": 5.0}},
        "routes": [], "recomputedContainers": [], "omittedUnresolvedEdges": 0
    }))
    .unwrap();
    snapshot.graph = graph.clone();
    let index = LookupIndex::build(graph.nodes.iter().map(|n| Entry {
        id: &n.id,
        kind: &n.kind,
        name: Some(&n.label),
        qualified: n.parent_id.as_deref(),
    }))
    .unwrap();
    let limits = DecodeLimits::default();

    let plain = encode_snapshot(&snapshot, Some(br#"{"nodes":{}}"#)).unwrap();
    snapshot.source_graph = Some(Arc::new(graph.clone()));
    snapshot.full_graph = Some(Arc::new(SourceGraph::from_graph(graph.clone())));
    let overviews = OverviewSet::from_places(&[OverviewPlaces {
        lens: "l".into(),
        ids: vec!["m".into(), "a".into()],
        x: vec![0.0, 1.0],
        y: vec![0.0, 1.0],
        r: vec![2.0, 1.0],
        parent: vec![-1, 0],
    }])
    .unwrap();
    let lens = LensSections {
        lenses: Some(br#"{"l":{}}"#.to_vec()),
        overviews,
        lookup: Some(Arc::new(index.clone())),
    };
    let full = encode_snapshot_with(&snapshot, None, lens).unwrap();
    for file in [&plain, &full] {
        decode_snapshot(file, &limits).unwrap();
    }

    let file = encode_graph(&graph).unwrap();
    let indexed = add_lookup(&file, &limits).unwrap();
    let back = decode_graph(&indexed, &limits).unwrap();
    assert_eq!((&back.nodes, &back.edges), (&graph.nodes, &graph.edges));

    let alone = encode_index(&index).unwrap();
    assert!(decode_index(&alone, &limits).unwrap().is_some());

    let checkpoint = encode_checkpoint(
        &graph,
        graph.nodes.iter(),
        graph.edges.iter(),
        Some(br#"{"nodes":{},"edges":{}}"#.to_vec()),
        Some("host text"),
    )
    .unwrap();
    decode_checkpoint(&checkpoint, &limits).unwrap();

    let row = |rank, id: &str, body| PageRow {
        op: PageOp::Row,
        rank,
        id: id.into(),
        hash: [7; 16],
        from: None,
        body,
        properties: Some([("owner".to_string(), json!("ann"))].into()),
    };
    let page = Page {
        diff: false,
        revision: 4,
        content_revision: 1,
        next: Some("next".into()),
        rows: vec![
            row(0, "a", PageBody::Node(graph.nodes[1].clone())),
            row(1, "e1", PageBody::Edge(graph.edges[0].clone())),
            row(2, "zone\0z\0a", PageBody::Member),
            row(4, "u", PageBody::Open(graph.edges[2].clone())),
        ],
    };
    let page = encode_page(&page, false).unwrap();
    decode_page(&page, &limits).unwrap();

    let Some(folder) = std::env::var_os("ARQLET_FUZZ_SEEDS") else {
        return;
    };
    let folder = std::path::PathBuf::from(folder);
    for (target, name, bytes) in [
        ("record", "plain", &plain),
        ("record", "full", &full),
        ("graph", "plain", &file),
        ("graph", "indexed", &indexed),
        ("lookup", "alone", &alone),
        ("lookup", "record", &full),
        ("checkpoint", "one", &checkpoint),
        ("page", "one", &page),
    ] {
        std::fs::create_dir_all(folder.join(target)).unwrap();
        std::fs::write(folder.join(target).join(name), bytes).unwrap();
    }
}
