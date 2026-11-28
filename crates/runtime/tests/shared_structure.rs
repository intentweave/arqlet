//! #263: one copy of the source graph. The structure's view shares the source graph itself when the structure adds
//! nothing, and its edges when it adds communities; its index keeps no copy of the ids.
use arqlet_model::{Graph, LayoutOptions, NodeLookup};
use std::sync::Arc;

fn graph(n: usize) -> Graph {
    let mut nodes = vec![serde_json::json!({"id": "pkg", "kind": "package", "label": "pkg"})];
    let mut edges = Vec::new();
    for i in 0..n {
        nodes.push(serde_json::json!({"id": format!("n{i}"), "kind": "fn", "label": format!("f{i}"), "parentId": "pkg"}));
        if i > 0 {
            edges.push(serde_json::json!({"id": format!("e{i}"), "kind": "call", "source": format!("n{i}"), "target": format!("n{}", i / 3)}));
        }
    }
    serde_json::from_value(serde_json::json!({"nodes": nodes, "edges": edges})).unwrap()
}

#[test]
fn without_communities_the_structure_is_the_source() {
    let snapshot = arqlet_runtime::import_graph_with(
        graph(40),
        100,
        &LayoutOptions {
            level_of_detail: Some(arqlet_model::LevelOfDetail {
                depth: Some(0),
                ..Default::default()
            }),
            ..LayoutOptions::default()
        },
    )
    .unwrap();
    let source = snapshot.source_graph.as_ref().expect("a source");
    let structure = snapshot.structure.as_ref().expect("a structure");
    assert!(
        Arc::ptr_eq(source, &structure.view),
        "the view is the source"
    );
    assert!(matches!(structure.index.node, NodeLookup::Shared { .. }));
}

#[test]
fn with_communities_the_view_shares_the_edges_and_a_reveal_shares_them_too() {
    let options = LayoutOptions {
        communities: 4,
        ..LayoutOptions::default()
    };
    let snapshot = arqlet_runtime::import_graph_with(graph(60), 100, &options).unwrap();
    let source = snapshot.source_graph.as_ref().expect("a source");
    let structure = snapshot.structure.as_ref().expect("a structure");
    assert!(
        !Arc::ptr_eq(source, &structure.view),
        "communities are containers of the view"
    );
    assert!(structure.view.nodes.len() > source.nodes.len());
    assert!(
        source.edges.ptr_eq(&structure.view.edges),
        "the edges are one list"
    );
    // The index answers as one that keeps the ids would.
    let owned = arqlet_model::GraphIndex::of(&structure.view);
    for node in &structure.view.nodes {
        assert_eq!(structure.index.node.get(&node.id), owned.node.get(&node.id));
    }
    assert_eq!(structure.index.node.get("missing"), None);
    assert_eq!(
        structure.index.node.values().collect::<Vec<_>>(),
        owned.node.values().collect::<Vec<_>>(),
        "ids in the same order"
    );
    assert_eq!(structure.index.parent, owned.parent);
    assert_eq!(structure.index.ends, owned.ends);
    // A reveal derives a view with a rest from the structure: it shares the edges as well.
    let revealed_snapshot = arqlet_runtime::reveal_nodes(
        &snapshot,
        snapshot.revision,
        snapshot.layout_version,
        &["n3".to_string()],
        false,
    )
    .unwrap();
    let derived = revealed_snapshot.structure.as_ref().expect("a structure");
    assert!(
        derived
            .view
            .edges
            .ptr_eq(&revealed_snapshot.source_graph.as_ref().unwrap().edges),
        "the view a reveal derives shares the edges"
    );
    let revealed = arqlet_runtime::dispatch(
        &serde_json::json!({"op": "reveal", "nodeIds": ["n3"], "snapshot": snapshot,
            "expectedRevision": snapshot.revision, "expectedLayoutVersion": snapshot.layout_version})
        .to_string(),
    );
    assert!(
        revealed.contains("\"ok\":true"),
        "{}",
        &revealed[..revealed.len().min(300)]
    );
}

#[test]
fn a_shared_list_is_copied_when_one_holder_changes_it() {
    let mut a = graph(5);
    let b = a.clone();
    assert!(a.edges.ptr_eq(&b.edges));
    a.edges.pop();
    assert!(!a.edges.ptr_eq(&b.edges));
    assert_eq!(a.edges.len() + 1, b.edges.len());
}
