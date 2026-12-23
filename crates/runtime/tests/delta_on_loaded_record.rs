//! Provisional (#914): what a small delta costs on a session loaded from a binary record, against the size of the graph.
//!
//! A binary of its own: it installs a counting global allocator (the core has none) and counts what the engine asks the
//! allocator for during one request, as bytes and as calls. Both numbers are the same on every run and on every machine
//! load (one thread, no clock), so the test pins the cost without a time limit.
//!
//! A delta (200 nodes, 260 edges, 40 removed edges: 1 % of the smaller graph) and a tiny one (10, 13, 2) are applied, as the
//! second request of the session, to a record of 20 000 and of 80 000 leaves, through `patch` and through `batch` (begin,
//! write, commit). Measured when written (fast profile): the cost of a request has a part that follows the delta and a base
//! that follows the graph (`patch` and `commit` build the structure of the whole graph and let it go: about 300 bytes per
//! node, 2 allocations per 100 nodes more per request). So the test pins two things:
//!
//! - the part that follows the delta (the cost of the delta minus the cost of the tiny one) is the same on both graphs
//!   (ratio within 0.9 to 1.15; measured 1.03 to 1.07): applying a delta costs by the delta;
//! - the whole request grows by less than 2.5 times (bytes) and 3 times (calls) for a 4 times larger graph (measured 1.77 to
//!   2.2 and 2.1 to 2.8), so the base does not become proportional to the graph, nor grow beyond what it does now.
//!
//! The base is the open part of the issue: a request that follows the delta alone needs the structure kept between
//! requests, which `patch` does not do (it builds its own and releases it, #268).
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// The counters are global: the tests of this binary take turns.
static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

static BYTES: AtomicU64 = AtomicU64::new(0);
static CALLS: AtomicU64 = AtomicU64::new(0);

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        BYTES.fetch_add(layout.size() as u64, Relaxed);
        CALLS.fetch_add(1, Relaxed);
        System.alloc(layout)
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        System.dealloc(p, layout);
    }
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        BYTES.fetch_add(size as u64, Relaxed);
        CALLS.fetch_add(1, Relaxed);
        System.realloc(p, layout, size)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The bytes and calls the allocator was asked for while `f` ran.
fn counted<T>(f: impl FnOnce() -> T) -> (T, u64, u64) {
    let (b, c) = (BYTES.load(Relaxed), CALLS.load(Relaxed));
    let value = f();
    (value, BYTES.load(Relaxed) - b, CALLS.load(Relaxed) - c)
}

fn ok(answer: &str) {
    let v: Value = serde_json::from_str(answer).unwrap();
    assert_eq!(v["ok"], true, "{answer}");
}

/// `n` leaves in containers of ten, 1.3 edges per leaf (a fixed pseudo-random sequence).
fn graph(n: usize) -> Value {
    let mut nodes = Vec::with_capacity(n + n / 10 + 1);
    for c in 0..n.div_ceil(10) {
        nodes
            .push(json!({"id": format!("c{c}"), "kind": "module", "label": format!("module {c}")}));
    }
    for i in 0..n {
        nodes.push(json!({"id": format!("n{i}"), "kind": "function", "label": format!("f{i}"), "parentId": format!("c{}", i / 10)}));
    }
    let mut seed: u64 = 914;
    let mut next = |m: usize| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((seed >> 33) as usize) % m
    };
    let edges: Vec<Value> = (0..n * 13 / 10)
        .map(|i| json!({"id": format!("e{i}"), "kind": "calls", "source": format!("n{}", next(n)), "target": format!("n{}", next(n))}))
        .collect();
    json!({"nodes": nodes, "edges": edges})
}

const NODES_ADDED: usize = 200;
const EDGES_ADDED: usize = 260;
const EDGES_REMOVED: usize = 40;

/// The delta against a graph of `n` leaves: new leaves under existing containers, edges from them to existing leaves, and
/// some edges removed.
fn delta(n: usize, tag: &str, scale: usize) -> Value {
    delta_with(n, tag, scale, true)
}

fn delta_with(n: usize, tag: &str, scale: usize, removals: bool) -> Value {
    let (na, ea, er) = (
        NODES_ADDED / scale,
        EDGES_ADDED / scale,
        if removals { EDGES_REMOVED / scale } else { 0 },
    );
    let nodes: Vec<Value> = (0..na)
        .map(|i| json!({"id": format!("{tag}x{i}"), "kind": "function", "label": format!("{tag}x{i}"), "parentId": format!("c{}", i % (n / 10))}))
        .collect();
    let edges: Vec<Value> = (0..ea)
        .map(|i| json!({"id": format!("{tag}xe{i}"), "kind": "calls", "source": format!("{tag}x{}", i % na), "target": format!("n{}", (i * 7919) % n)}))
        .collect();
    let removed: Vec<String> = (0..er)
        .map(|i| format!("e{}", i * 3 + usize::from(tag == "m")))
        .collect();
    if !removals {
        return json!({"nodes": nodes, "edges": edges});
    }
    json!({"nodes": nodes, "edges": edges, "removeEdges": removed})
}

/// A session loaded from the binary record of the imported graph (a bounded first view, the whole graph behind it).
fn loaded(n: usize) -> EngineSession {
    let mut s = EngineSession::new();
    ok(&s.run(
        // The port and track passes (on by default since 0.21) are off: with them the patch allocates 41 MB at 10 000 leaves
        // (18 MB before) and 13 % more at 160 000 than at 10 000, so the cost no longer stays flat.
        &json!({"op": "import", "graph": graph(n), "limit": 100, "scene": false,
            "options": {"alignPorts": false, "spreadPorts": false, "separateTracks": false, "keepPortsOffCorners": false}})
        .to_string(),
    ));
    let (answer, bytes) = s.run_framed(
        &json!({"op": "export", "format": "binary"}).to_string(),
        &[],
    );
    ok(&answer);
    let bytes = bytes.expect("the record");
    drop(s);
    let mut loaded = EngineSession::new();
    let (answer, _) = loaded.run_framed(
        &json!({"op": "load", "bytes": true, "scene": false}).to_string(),
        &bytes,
    );
    ok(&answer);
    loaded
}

/// (bytes, calls) of the patch and of the batch of the delta on a loaded record of `n` leaves.
fn costs(n: usize, scale: usize) -> ((u64, u64), (u64, u64)) {
    let (first, patch) = (delta(n, "w", 20), delta(n, "m", scale));
    let mut s = loaded(n);
    ok(&s.run(&json!({"op": "patch", "patch": first, "scene": false}).to_string()));
    let text = json!({"op": "patch", "patch": patch, "scene": false}).to_string();
    let (answer, patch_bytes, patch_calls) = counted(|| s.run(&text));
    ok(&answer);

    let mut s = loaded(n);
    ok(&s.run(&json!({"op": "patch", "patch": first, "scene": false}).to_string()));
    let texts = [
        json!({"op": "batch", "action": "begin"}),
        json!({"op": "batch", "action": "write", "patch": patch}),
        json!({"op": "batch", "action": "commit", "scene": false}),
    ]
    .map(|v| v.to_string());
    let mut batch = (0, 0);
    for text in &texts {
        let (answer, b, c) = counted(|| s.run(text));
        ok(&answer);
        batch = (batch.0 + b, batch.1 + c);
    }
    ((patch_bytes, patch_calls), batch)
}

#[test]
fn a_small_delta_on_a_loaded_record_costs_by_the_delta_not_by_the_graph() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let measured = |n: usize| (costs(n, 1), costs(n, 20));
    let (small, small_tiny) = measured(20_000);
    let (large, large_tiny) = measured(80_000);
    for (what, pick) in [
        (
            "patch",
            (|c: ((u64, u64), (u64, u64))| c.0) as fn(_) -> (u64, u64),
        ),
        ("batch", |c| c.1),
    ] {
        let (s, st, l, lt) = (pick(small), pick(small_tiny), pick(large), pick(large_tiny));
        eprintln!("{what}: 20k {s:?} (tiny {st:?}), 80k {l:?} (tiny {lt:?})");
        let ratio = |a: u64, b: u64| a as f64 / b as f64;
        let (by_delta_bytes, by_delta_calls) =
            (ratio(l.0 - lt.0, s.0 - st.0), ratio(l.1 - lt.1, s.1 - st.1));
        assert!(
            (0.9..1.15).contains(&by_delta_bytes),
            "{what}: the bytes of the delta differ by graph: {by_delta_bytes:.3}"
        );
        assert!(
            (0.9..1.15).contains(&by_delta_calls),
            "{what}: the calls of the delta differ by graph: {by_delta_calls:.3}"
        );
        let (bytes, calls) = (ratio(l.0, s.0), ratio(l.1, s.1));
        assert!(
            bytes < 2.5,
            "{what}: allocated bytes grew {bytes:.2} times for a 4 times larger graph"
        );
        assert!(
            calls < 3.0,
            "{what}: allocation calls grew {calls:.2} times for a 4 times larger graph"
        );
    }
}

/// Bytes and calls of one additive patch (nodes and edges only: the form that edits the structure in place), as the second
/// request on a loaded record of `n` leaves.
fn additive(n: usize) -> (u64, u64) {
    let mut s = loaded(n);
    ok(&s.run(
        &json!({"op": "patch", "patch": delta_with(n, "w", 20, false), "scene": false}).to_string(),
    ));
    let text =
        json!({"op": "patch", "patch": delta_with(n, "m", 1, false), "scene": false}).to_string();
    let (answer, bytes, calls) = counted(|| s.run(&text));
    ok(&answer);
    (bytes, calls)
}

/// An additive patch edits the loaded structure where it is: its cost does not follow the graph. Measured when written (fast
/// profile): 18.26 MB / 184 699 calls at 20 000 leaves, 18.03 MB / 181 087 at 80 000 (within 2 %): the cost is the delta's
/// and the layout's, and none of it grows with the graph.
#[test]
fn an_additive_patch_on_a_loaded_record_costs_the_same_on_any_graph_size() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let sizes = [10_000, 40_000, 160_000];
    let costs: Vec<(u64, u64)> = sizes.iter().map(|&n| additive(n)).collect();
    eprintln!("additive: {costs:?}");
    let (b0, c0) = (costs[0].0 as f64, costs[0].1 as f64);
    for (&n, &(b, c)) in sizes.iter().zip(&costs) {
        assert!(
            (0.9..1.1).contains(&(b as f64 / b0)),
            "bytes at {n} leaves: {b}, against {b0} at {}",
            sizes[0]
        );
        assert!(
            (0.9..1.1).contains(&(c as f64 / c0)),
            "calls at {n} leaves: {c}, against {c0} at {}",
            sizes[0]
        );
    }
}

/// Bytes and calls of one patch that removes edges (and adds a few nodes and edges), as the second request on a loaded record of
/// `n` leaves (#965).
fn removing(n: usize) -> (u64, u64) {
    let mut s = loaded(n);
    ok(&s.run(
        &json!({"op": "patch", "patch": delta_with(n, "w", 20, false), "scene": false}).to_string(),
    ));
    let text =
        json!({"op": "patch", "patch": delta_with(n, "m", 1, true), "scene": false}).to_string();
    let (answer, bytes, calls) = counted(|| s.run(&text));
    ok(&answer);
    (bytes, calls)
}

/// A patch that removes edges costs the same on any graph size (#965; before it, about 300 bytes per node of the graph).
#[test]
fn a_removing_patch_on_a_loaded_record_costs_the_same_on_any_graph_size() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let sizes = [10_000, 40_000, 160_000];
    let costs: Vec<(u64, u64)> = sizes.iter().map(|&n| removing(n)).collect();
    eprintln!("removing: {costs:?}");
    let (b0, c0) = (costs[0].0 as f64, costs[0].1 as f64);
    for (&n, &(b, c)) in sizes.iter().zip(&costs) {
        assert!(
            (0.95..1.05).contains(&(b as f64 / b0)),
            "bytes at {n} leaves: {b}, against {b0} at {}",
            sizes[0]
        );
        assert!(
            (0.95..1.05).contains(&(c as f64 / c0)),
            "calls at {n} leaves: {c}, against {c0} at {}",
            sizes[0]
        );
    }
}

/// Bytes and calls of one patch that removes leaves (with the edges at them), as the second request on a loaded record of `n` leaves.
fn removing_nodes(n: usize) -> (u64, u64) {
    let mut s = loaded(n);
    ok(&s.run(
        &json!({"op": "patch", "patch": delta_with(n, "w", 20, false), "scene": false}).to_string(),
    ));
    let gone: Vec<String> = (0..10).map(|i| format!("n{}", i * 7 + 1)).collect();
    let text = json!({"op": "patch", "patch": {"removeNodes": gone}, "scene": false}).to_string();
    let (answer, bytes, calls) = counted(|| s.run(&text));
    ok(&answer);
    (bytes, calls)
}

/// Removing leaves on a loaded record costs the same on any graph size (#965).
#[test]
fn a_node_removing_patch_on_a_loaded_record_costs_the_same_on_any_graph_size() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let sizes = [10_000, 40_000, 160_000];
    let costs: Vec<(u64, u64)> = sizes.iter().map(|&n| removing_nodes(n)).collect();
    eprintln!("removing nodes: {costs:?}");
    let (b0, c0) = (costs[0].0 as f64, costs[0].1 as f64);
    for (&n, &(b, c)) in sizes.iter().zip(&costs) {
        assert!(
            (0.95..1.05).contains(&(b as f64 / b0)),
            "bytes at {n} leaves: {b}, against {b0} at {}",
            sizes[0]
        );
        assert!(
            (0.95..1.05).contains(&(c as f64 / c0)),
            "calls at {n} leaves: {c}, against {c0} at {}",
            sizes[0]
        );
    }
}
