//! A graph file (kind 1): the typed, compact and in-place readers and the id index.
#![no_main]
use arqlet_fuzz::{both, LIMITS};
use arqlet_model::binary::{self, GraphView, KIND_GRAPH};
use arqlet_model::compact::CompactBuilder;
use libfuzzer_sys::fuzz_target;

fn walk(view: &GraphView<'_>) {
    let _ = view.validate();
    let _ = (view.repeated_node_id(), view.repeated_edge_id());
    for node in view.nodes() {
        assert!(view.node_by_id(node.id).is_some());
    }
    for edge in view.edges() {
        assert!(view.edge_by_id(edge.id).is_some());
    }
}

fuzz_target!(|data: &[u8]| {
    both(data, KIND_GRAPH, |bytes| {
        let _ = binary::claimed_graph(bytes, &LIMITS);
        let typed = binary::decode_graph(bytes, &LIMITS);
        let mut builder = CompactBuilder::new();
        if let Ok(Some(_)) = binary::decode_graph_compact(bytes, &LIMITS, &mut builder) {
            assert!(typed.is_ok());
        }
        if let Ok(view) = GraphView::open(bytes, &LIMITS) {
            assert!(typed.is_ok());
            walk(&view);
        }
        if let Ok(indexed) = binary::add_lookup(bytes, &LIMITS) {
            if let Ok(view) = GraphView::open(&indexed, &LIMITS) {
                walk(&view);
            }
        }
    });
});
