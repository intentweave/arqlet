//! Measurement driver for #528 (provisional, measures only): deferred writes to an unbounded session with communities, on the graph
//! of `regress_551` (a containment tree of mixed fan-out, edges mostly local). The session is a direct `EngineSession`, whose
//! snapshot nothing else holds, so a write can edit the source graph and the structure where they stand.
//!
//!   cargo run --profile fast -p arqlet-runtime --example inplace_unbounded_528 -- NODES EDGES [REPS] [COMMUNITIES] [STRETCHES]
//!
//! With the argument STRETCHES `removals` (#1046) the driver measures removals instead: `removeEdges` of 10 edges and `removeNodes` of 10
//! leaves on the copying path (what a flat session does today), and the floor of an order-preserving removal in place: the time and
//! allocator bytes of taking 10 edges out of the flat edge list and of the positional `ends` list (O(E) moves, nothing renumbered else).
//!
//! With STRETCHES (a list such as `1,4,10,100`) the driver measures stretches instead: W deferred writes (10 nodes and 10 edges each)
//! and then the layout, REPS times for each W; one line per W with the bytes, calls and instructions of the writes and of the layout.
//!
//! One JSON line per operation: the allocator's bytes and calls per request (p50; they do not depend on the load), the instructions
//! retired (macOS), the time and the 1-minute load. The last line is a digest of the answers and of the state after the next layout
//! (snapshot export, rows, content), which two builds must give alike.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::alloc::{GlobalAlloc, Layout, System};
use std::fmt::Write;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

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

#[cfg(target_os = "macos")]
fn instructions() -> Option<u64> {
    extern "C" {
        fn getpid() -> i32;
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut u64) -> i32;
    }
    let mut buffer = [0u64; 64];
    let ok = unsafe { proc_pid_rusage(getpid(), 4, buffer.as_mut_ptr()) } == 0;
    ok.then(|| buffer[2 + 29])
}
#[cfg(not(target_os = "macos"))]
fn instructions() -> Option<u64> {
    None
}

#[cfg(unix)]
fn load() -> f64 {
    extern "C" {
        fn getloadavg(averages: *mut f64, count: i32) -> i32;
    }
    let mut a = [0f64; 3];
    unsafe { getloadavg(a.as_mut_ptr(), 3) };
    a[0]
}
#[cfg(not(unix))]
fn load() -> f64 {
    0.
}

struct Rng(u64);
impl Rng {
    fn next(&mut self, bound: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % bound.max(1)
    }
}

const KINDS: [&str; 5] = ["calls", "uses", "imports", "reads", "owns"];

/// Containment tree: roots, each container with fan-out 0..12 while nodes remain; edges mostly local, a quarter far.
fn graph(nodes: usize, edges: usize, drop_edges: &[usize]) -> String {
    let mut rng = Rng(551);
    let mut parent: Vec<Option<usize>> = Vec::with_capacity(nodes);
    let mut frontier: Vec<usize> = Vec::new();
    while parent.len() < nodes {
        let root = parent.len();
        parent.push(None);
        frontier.push(root);
        let mut budget = 300 + rng.next(1200);
        while let Some(p) = frontier.pop() {
            let fan = if frontier.len() < 64 { rng.next(13) } else { 0 };
            for _ in 0..fan {
                if parent.len() >= nodes || budget == 0 {
                    break;
                }
                budget -= 1;
                let id = parent.len();
                parent.push(Some(p));
                if rng.next(3) == 0 {
                    frontier.push(id);
                }
            }
        }
    }
    let mut t = String::with_capacity(nodes * 90 + edges * 70);
    t.push_str("{\"nodes\":[");
    for (i, p) in parent.iter().enumerate() {
        if i > 0 {
            t.push(',');
        }
        match p {
            None => write!(t, "{{\"id\":\"n{i}\",\"kind\":\"package\",\"label\":\"package {i}\"}}"),
            Some(p) => write!(
                t,
                "{{\"id\":\"n{i}\",\"kind\":\"fn{}\",\"label\":\"node {i}\",\"parentId\":\"n{p}\"}}",
                i % 7
            ),
        }
        .unwrap();
    }
    t.push_str("],\"edges\":[");
    let mut first = true;
    for e in 0..edges {
        let a = rng.next(nodes);
        let b = if rng.next(100_000) == 0 {
            rng.next(nodes)
        } else {
            (a + 1 + rng.next(8)) % nodes
        };
        if drop_edges.contains(&e) {
            continue;
        }
        if !first {
            t.push(',');
        }
        first = false;
        write!(
            t,
            "{{\"id\":\"e{e}\",\"kind\":\"{}\",\"source\":\"n{a}\",\"target\":\"n{b}\"}}",
            KINDS[e % 5]
        )
        .unwrap();
    }
    t.push_str("]}");
    t
}

static DIGEST: AtomicU64 = AtomicU64::new(0xcbf29ce484222325);

fn fold(text: &str) {
    let mut h = DIGEST.load(Relaxed);
    for b in text.bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x100000001b3);
    }
    DIGEST.store(h, Relaxed);
}

fn run(s: &mut EngineSession, request: &Value) -> Value {
    let text = s.run(&request.to_string());
    fold(&text);
    let a: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        a["ok"],
        true,
        "{}",
        a.to_string().chars().take(300).collect::<String>()
    );
    a
}

fn p50<T: Ord + Copy>(mut v: Vec<T>) -> T {
    v.sort();
    v[v.len() / 2]
}

/// Runs `reps` requests made by `make` and prints the p50 of their allocator bytes and calls, instructions and time.
fn measure(name: &str, s: &mut EngineSession, reps: usize, mut make: impl FnMut(usize) -> Value) {
    let (mut bytes, mut calls, mut instr, mut micros) = (vec![], vec![], vec![], vec![]);
    let mut phases: std::collections::BTreeMap<&'static str, f64> = Default::default();
    let _ = arqlet_runtime::patch::phases::take();
    for r in 0..reps {
        let request = make(r);
        let (b0, c0, i0, t0) = (
            BYTES.load(Relaxed),
            CALLS.load(Relaxed),
            instructions(),
            Instant::now(),
        );
        run(s, &request);
        let t = t0.elapsed().as_micros() as u64;
        for (name, ms) in arqlet_runtime::patch::phases::take() {
            *phases.entry(name).or_default() += ms / reps as f64;
        }
        let i = instructions().zip(i0).map(|(a, b)| a - b).unwrap_or(0);
        bytes.push(BYTES.load(Relaxed) - b0);
        calls.push(CALLS.load(Relaxed) - c0);
        instr.push(i);
        micros.push(t);
    }
    println!(
        "{}",
        json!({"op": name, "reps": reps, "allocBytesP50": p50(bytes), "allocCallsP50": p50(calls),
            "minstrP50": p50(instr) / 1_000_000, "msP50": p50(micros) as f64 / 1000., "load": load(),
            "phasesMeanMs": phases.iter().map(|(k, v)| (k.to_string(), (v * 1000.).round() / 1000.)).collect::<std::collections::BTreeMap<_, _>>()})
    );
}

/// Runs `reps` stretches of `w` deferred writes and one layout, and prints the p50 of the writes (all of a stretch) and of the layout.
fn stretch(s: &mut EngineSession, w: usize, reps: usize, counter: &mut usize) {
    let mut writes: Vec<(u64, u64, u64, u64)> = vec![];
    let mut layouts: Vec<(u64, u64, u64, u64)> = vec![];
    let now = || {
        (
            BYTES.load(Relaxed),
            CALLS.load(Relaxed),
            instructions().unwrap_or(0),
            Instant::now(),
        )
    };
    for _ in 0..reps {
        let (b0, c0, i0, t0) = now();
        for _ in 0..w {
            *counter += 1;
            let k = *counter;
            let nodes: Vec<Value> = (0..10)
                .map(|i| json!({"id": format!("s{k}_{i}"), "kind": "fn", "label": "a", "parentId": format!("n{}", (i * 37 + k) % 50)}))
                .collect();
            let edges: Vec<Value> = (0..10)
                .map(|i| json!({"id": format!("se{k}_{i}"), "kind": "calls", "source": format!("s{k}_{i}"), "target": format!("n{}", (i * 37 + k) % 50)}))
                .collect();
            run(
                s,
                &json!({"op": "patch", "patch": {"nodes": nodes, "edges": edges}, "layout": "defer", "scene": false}),
            );
        }
        let (b1, c1, i1, t1) = now();
        run(s, &json!({"op": "layout", "scene": false}));
        let (b2, c2, i2, t2) = now();
        writes.push((b1 - b0, c1 - c0, i1 - i0, (t1 - t0).as_micros() as u64));
        layouts.push((b2 - b1, c2 - c1, i2 - i1, (t2 - t1).as_micros() as u64));
    }
    let p = |v: &[(u64, u64, u64, u64)], f: fn(&(u64, u64, u64, u64)) -> u64| {
        p50(v.iter().map(f).collect())
    };
    println!(
        "{}",
        json!({"stretch": w, "reps": reps,
            "writesAllocBytesP50": p(&writes, |x| x.0), "writesAllocCallsP50": p(&writes, |x| x.1),
            "writesMinstrP50": p(&writes, |x| x.2) / 1_000_000, "writesMsP50": p(&writes, |x| x.3) as f64 / 1000.,
            "layoutAllocBytesP50": p(&layouts, |x| x.0), "layoutAllocCallsP50": p(&layouts, |x| x.1),
            "layoutMinstrP50": p(&layouts, |x| x.2) / 1_000_000, "layoutMsP50": p(&layouts, |x| x.3) as f64 / 1000.,
            "load": load()})
    );
}

/// The floor of an order-preserving removal of 10 edges in place: the list of edges and the list of their ends, compacted.
fn removal_floor(s: &mut EngineSession, reps: usize) {
    let snapshot = s.snapshot_copy_for_measurement().unwrap();
    let source = snapshot.source_graph.as_ref().unwrap();
    let mut times = vec![];
    let mut bytes = vec![];
    let mut calls = vec![];
    for r in 0..reps {
        let mut edges: Vec<arqlet_model::Edge> = source.edges.iter().cloned().collect();
        let mut ends: Vec<(Option<usize>, Option<usize>)> = (0..edges.len())
            .map(|i| (Some(i % 1000), Some(i % 777)))
            .collect();
        let dead: Vec<usize> = (1..=10).map(|i| edges.len() / 11 * i + r).collect();
        let (b0, c0, t0) = (BYTES.load(Relaxed), CALLS.load(Relaxed), Instant::now());
        let mut at = 0;
        edges.retain(|_| {
            at += 1;
            !dead.contains(&(at - 1))
        });
        let mut at = 0;
        ends.retain(|_| {
            at += 1;
            !dead.contains(&(at - 1))
        });
        times.push(t0.elapsed().as_micros() as u64);
        bytes.push(BYTES.load(Relaxed) - b0);
        calls.push(CALLS.load(Relaxed) - c0);
        assert_eq!(edges.len() + 10, source.edges.len());
        assert_eq!(ends.len(), edges.len());
    }
    println!(
        "{}",
        json!({"op": "floor_in_place_removal_of_10_edges_from_the_lists", "reps": reps, "edges": source.edges.len(),
            "allocBytesP50": p50(bytes), "allocCallsP50": p50(calls), "msP50": p50(times) as f64 / 1000., "load": load()})
    );
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let nodes: usize = args[1].parse().unwrap();
    let edges: usize = args[2].parse().unwrap();
    let reps: usize = args.get(3).and_then(|r| r.parse().ok()).unwrap_or(5);
    let communities: usize = args.get(4).and_then(|r| r.parse().ok()).unwrap_or(40);
    let text = graph(nodes, edges, &[]);
    let import = format!("{{\"op\":\"import\",\"graph\":{text},\"limit\":10000,\"options\":{{\"levelOfDetail\":{{\"depth\":0}},\"communities\":{communities}}},\"layout\":\"defer\",\"scene\":false}}");
    drop(text);
    println!(
        "{}",
        json!({"measure": "environment", "nodes": nodes, "edges": edges, "reps": reps, "communities": communities, "load": load()})
    );
    arqlet_model::clock::install(|| {
        use std::sync::OnceLock;
        static T: OnceLock<Instant> = OnceLock::new();
        T.get_or_init(Instant::now).elapsed().as_secs_f64() * 1e3
    });
    let mut s = EngineSession::new();
    let a: Value = serde_json::from_str(&s.run(&import)).unwrap();
    assert_eq!(a["ok"], true);
    drop(import);
    run(&mut s, &json!({"op": "layout", "scene": false}));
    // One immediate write: the session keeps the structure of its source graph from then on.
    run(
        &mut s,
        &json!({"op": "patch", "layout": "now", "scene": false,
        "patch": {"nodes": [{"id": "warm", "kind": "fn", "label": "warm", "parentId": "n1"}]}}),
    );
    if args.get(5).is_some_and(|a| a == "removals") {
        let edge_ids = |r: usize, base: usize| -> Vec<Value> {
            (0..10)
                .map(|i| json!(format!("e{}", base + r * 10 + i)))
                .collect()
        };
        for r in 0..reps {
            let nodes: Vec<Value> = (0..10)
                .map(|i| json!({"id": format!("a{r}_{i}"), "kind": "fn", "label": "a", "parentId": format!("n{}", (i * 37) % 50)}))
                .collect();
            run(
                &mut s,
                &json!({"op": "patch", "layout": "defer", "scene": false, "patch": {"nodes": nodes}}),
            );
        }
        measure(
            "defer_remove_10_edges",
            &mut s,
            reps,
            |r| json!({"op": "patch", "layout": "defer", "scene": false, "patch": {"removeEdges": edge_ids(r, 1000)}}),
        );
        measure("defer_remove_10_edges_and_10_leaves", &mut s, reps, |r| {
            json!({"op": "patch", "layout": "defer", "scene": false, "patch": {"removeEdges": edge_ids(r, 200_000),
                "removeNodes": (0..10).map(|i| json!(format!("a{r}_{i}"))).collect::<Vec<_>>()}})
        });
        removal_floor(&mut s, reps);
        return;
    }
    if let Some(list) = args.get(5) {
        let mut counter = 0;
        for w in list.split(',') {
            stretch(&mut s, w.parse().unwrap(), reps, &mut counter);
        }
        for request in [json!({"op": "export"}), json!({"op": "content"})] {
            run(&mut s, &request);
        }
        println!(
            "{}",
            json!({"measure": "digest", "answersAndState": format!("{:016x}", DIGEST.load(Relaxed))})
        );
        return;
    }
    let defer =
        |patch: Value| json!({"op": "patch", "patch": patch, "layout": "defer", "scene": false});
    measure("defer_add_10_nodes_10_edges", &mut s, reps, |r| {
        let nodes: Vec<Value> = (0..10)
            .map(|i| json!({"id": format!("a{r}_{i}"), "kind": "fn", "label": "a", "parentId": format!("n{}", (i * 37) % 50)}))
            .collect();
        let edges: Vec<Value> = (0..10)
            .map(|i| json!({"id": format!("ae{r}_{i}"), "kind": "calls", "source": format!("a{r}_{i}"), "target": format!("n{}", (i * 37) % 50)}))
            .collect();
        defer(json!({"nodes": nodes, "edges": edges}))
    });
    measure("defer_change_10_labels", &mut s, reps, |r| {
        let c: Vec<Value> = (0..10)
            .map(|i| json!({"id": format!("n{}", 100 + i * 13), "label": format!("x{r}_{i}")}))
            .collect();
        defer(json!({"changeNodes": c}))
    });
    measure("defer_add_10_edges", &mut s, reps, |r| {
        let e: Vec<Value> = (0..10)
            .map(|i| json!({"id": format!("w{r}_{i}"), "kind": "uses", "source": format!("n{}", 200 + i * 7), "target": format!("n{}", 900 + i * 11)}))
            .collect();
        defer(json!({"edges": e}))
    });
    measure("change_defer_add_node_with_payload", &mut s, reps, |r| {
        json!({"op": "change", "layout": "defer", "scene": false,
            "patch": {"nodes": [{"id": format!("c{r}"), "kind": "fn", "label": "c", "parentId": "n3"}]},
            "payload": {"set": {"nodes": {format!("c{r}"): {"owner": "ann"}}}}})
    });
    run(&mut s, &json!({"op": "layout", "scene": false}));
    for request in [json!({"op": "export"}), json!({"op": "content"})] {
        run(&mut s, &request);
    }
    println!(
        "{}",
        json!({"measure": "digest", "answersAndState": format!("{:016x}", DIGEST.load(Relaxed))})
    );
}
