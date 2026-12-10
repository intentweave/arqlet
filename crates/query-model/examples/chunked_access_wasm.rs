//! Measurement driver for #521 step (d2), WASM side (provisional, measures only): the operations of `chunked_access` in a module
//! that Node times (`tools/chunked-access-wasm.mjs`). Built as a `cdylib` for `wasm32-unknown-unknown`; on other targets it is empty.
//!
//!   cargo build --profile fast -p arqlet-query-model --example chunked_access_wasm --target wasm32-unknown-unknown
#![allow(unexpected_cfgs)]

#[cfg(target_arch = "wasm32")]
#[path = "common/chunked.rs"]
mod chunked;

#[cfg(target_arch = "wasm32")]
mod wasm {
    use super::chunked::{graph_text, probes_of, run_op, Chunks};
    use arqlet_model::Graph;
    use arqlet_query_model::ModelIndex;
    use std::cell::RefCell;

    struct State {
        graph: Box<Graph>,
        k256: Box<Chunks<256>>,
        k1024: Box<Chunks<1024>>,
        k4096: Box<Chunks<4096>>,
        indexes: [ModelIndex; 4],
        probes: Vec<u32>,
        names: Vec<String>,
    }

    thread_local! {
        static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    }

    /// Makes the graph of `size` leaves, its three chunked forms and their indexes. Returns the node and edge counts packed
    /// (the nodes).
    #[no_mangle]
    pub extern "C" fn setup(size: u32) -> u32 {
        let graph: Box<Graph> = Box::new(serde_json::from_str(&graph_text(size as usize)).unwrap());
        let (probes, names) = probes_of(&graph);
        let (k256, k1024, k4096) = (
            Box::new(Chunks::<256>::of(&graph)),
            Box::new(Chunks::<1024>::of(&graph)),
            Box::new(Chunks::<4096>::of(&graph)),
        );
        let indexes = [
            ModelIndex::new(&graph),
            ModelIndex::new(&k256),
            ModelIndex::new(&k1024),
            ModelIndex::new(&k4096),
        ];
        let nodes = graph.nodes.len() as u32;
        STATE.with(|s| {
            *s.borrow_mut() = Some(State {
                graph,
                k256,
                k1024,
                k4096,
                indexes,
                probes,
                names,
            })
        });
        nodes
    }

    /// One run of measure `op` (see `chunked::OPS`) over variant 0 flat, 1 K = 256, 2 K = 1024, 3 K = 4096; a checksum.
    #[no_mangle]
    pub extern "C" fn run(variant: u32, op: u32) -> u32 {
        STATE.with(|s| {
            let s = s.borrow();
            let s = s.as_ref().expect("setup first");
            let (op, i) = (op as usize, variant as usize);
            let (p, n) = (&s.probes[..], &s.names[..]);
            (match variant {
                0 => run_op(op, &s.graph, &s.indexes[i], p, n),
                1 => run_op(op, &s.k256, &s.indexes[i], p, n),
                2 => run_op(op, &s.k1024, &s.indexes[i], p, n),
                _ => run_op(op, &s.k4096, &s.indexes[i], p, n),
            }) as u32
        })
    }
}
