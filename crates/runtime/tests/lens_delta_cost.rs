//! #1134: what a small `parentsDelta` costs as the rows grow. Counts the bytes it asks the allocator for, so a binary of its own.
//!
//! The test compares 10,000 and 80,000 rows. The ignored measurement runs `DELTAS` deltas at `NODES` nodes and prints the bytes per
//! delta; instructions are the difference of two processes (`/usr/bin/time -l`, `DELTAS=0` and `DELTAS=200`):
//! `NODES=100000 DELTAS=200 /usr/bin/time -l <this binary> --ignored --nocapture lens_delta_measurement`.
use arqlet_runtime::shared_views::SharedViewStore;
use serde_json::{json, Value};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Counting;
static ASKED: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ASKED.fetch_add(layout.size(), Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new: usize) -> *mut u8 {
        ASKED.fetch_add(new, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// A source of `nodes` nodes with one lens of parent rows: one container per 20 nodes, under 10 top containers.
fn source(nodes: usize) -> (SharedViewStore, u64) {
    let graph = json!({"nodes": (0..nodes).map(|i| json!({"id": format!("n{i}"), "kind": "fn", "label": format!("l{i}"), "parentId": null})).collect::<Vec<_>>(), "edges": []});
    let leaves = nodes / 20;
    let mut containers: Vec<Value> = (0..10)
        .map(|t| json!([format!("t{t}"), null, "Top"]))
        .collect();
    containers
        .extend((0..leaves).map(|l| json!([format!("c{l}"), format!("t{}", l % 10), "Leaf"])));
    let rows: Vec<Value> = (0..nodes)
        .map(|i| json!([format!("n{i}"), format!("c{}", i % leaves)]))
        .collect();
    let store = SharedViewStore::default();
    let opened: Value = serde_json::from_str(&store.open_source(
        &json!({"graph": graph, "lenses": {"l": {"parents": {"nodes": rows, "containers": containers}}}}).to_string(),
    ))
    .unwrap();
    let source = opened["source"].as_u64().unwrap();
    (store, source)
}

/// Delta `k`: ten nodes spread over the rows move, one container is renamed and one is added or removed.
fn delta(k: usize, nodes: usize) -> String {
    let moved: Vec<Value> = (0..10)
        .map(|j| {
            json!([
                format!("n{}", (j * (nodes / 10) + k) % nodes),
                format!("c{}", (j + k) % 7)
            ])
        })
        .collect();
    let mut containers = vec![json!([
        format!("c{}", k % 50),
        format!("t{}", k % 50 % 10),
        format!("Renamed {k}")
    ])];
    let mut removed: Vec<String> = Vec::new();
    if k % 2 == 0 {
        containers.push(json!(["extra", "t0", "Extra"]));
    } else {
        removed.push("extra".into());
    }
    json!({"op": "lenses", "lenses": {"l": {"parentsDelta": {"nodes": moved, "containers": containers, "removeContainers": removed}}}})
        .to_string()
}

/// The bytes asked for per delta, over `deltas` deltas after a first one (which makes what is made once per graph).
fn bytes_per_delta(nodes: usize, deltas: usize) -> usize {
    let (store, id) = source(nodes);
    let run = |k: usize| {
        let request = delta(k, nodes);
        let answer = store.source_run(id, &request);
        assert!(answer.contains("\"ok\":true"), "{answer}");
    };
    if deltas == 0 {
        return 0;
    }
    run(0);
    let before = ASKED.load(Ordering::Relaxed);
    for k in 1..=deltas {
        run(k);
    }
    (ASKED.load(Ordering::Relaxed) - before) / deltas
}

#[test]
fn a_small_delta_asks_for_bytes_that_do_not_follow_the_rows() {
    let small = bytes_per_delta(10_000, 8);
    let large = bytes_per_delta(80_000, 8);
    println!("bytes per delta: {small} at 10,000 rows, {large} at 80,000 rows");
    assert!(
        large < small * 2,
        "{small} at 10,000 rows, {large} at 80,000 rows"
    );
}

#[test]
#[ignore]
fn lens_delta_measurement() {
    let env = |name: &str| std::env::var(name).unwrap().parse::<usize>().unwrap();
    let (nodes, deltas) = (env("NODES"), env("DELTAS"));
    let bytes = bytes_per_delta(nodes, deltas);
    println!(
        "{}",
        json!({"nodes": nodes, "deltas": deltas, "allocatedBytesPerDelta": bytes})
    );
}
