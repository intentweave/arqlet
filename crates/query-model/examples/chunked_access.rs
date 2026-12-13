//! Measurement driver for #521 step (d2) (provisional, measures only): what reading a graph in chunks costs the query store
//! against reading it flat. The store (`ModelStore`) and the index build are generic over `GraphRead`; the same code runs over a
//! flat `Graph` and over lists in chunks of K entries (256, 1024 = the default `CHUNK`, 4096).
//!
//!   cargo run --profile fast -p arqlet-query-model --example chunked_access -- SIZE [REPS]
//!
//! The graph is the one of `structural_sharing_d1` (10 modules, SIZE leaves, 2.2 edges per leaf, seed 493). One JSON line per
//! measure and variant: median time of REPS runs (default 5) and instructions retired (macOS) of one run, and the load.
#[path = "common/chunked.rs"]
mod chunked;

use arqlet_model::Graph;
use arqlet_query_model::ModelIndex;
use chunked::{ops_of, probes_of, run_op, Chunks, OPS, SEED};
use serde_json::json;
use std::time::Instant;

/// (instructions retired, cycles) of this process so far, on macOS.
#[cfg(target_os = "macos")]
fn counters() -> Option<(u64, u64)> {
    extern "C" {
        fn getpid() -> i32;
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut u64) -> i32;
    }
    let mut buffer = [0u64; 64];
    // RUSAGE_INFO_V4: ri_uuid (16 bytes), then u64 fields; ri_instructions is the 30th and ri_cycles the 31st of them.
    let ok = unsafe { proc_pid_rusage(getpid(), 4, buffer.as_mut_ptr()) } == 0;
    ok.then(|| (buffer[2 + 29], buffer[2 + 30]))
}

#[cfg(not(target_os = "macos"))]
fn counters() -> Option<(u64, u64)> {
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

fn round(x: f64) -> f64 {
    (x * 1000.).round() / 1000.
}

/// Runs `f` `reps` times: (median ms, instructions of the last run).
fn measure<T>(reps: usize, mut f: impl FnMut() -> T) -> (f64, Option<u64>) {
    let mut times = Vec::new();
    let mut instructions = None;
    for _ in 0..reps {
        let before = counters();
        let t = Instant::now();
        std::hint::black_box(f());
        times.push(t.elapsed().as_secs_f64() * 1e3);
        if let (Some(a), Some(b)) = (before, counters()) {
            instructions = Some(b.0 - a.0);
        }
    }
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    (times[times.len() / 2], instructions)
}

fn run<G: arqlet_model::read::GraphRead>(
    size: usize,
    variant: &str,
    graph: &G,
    probes: &[u32],
    names: &[String],
    reps: usize,
) {
    let index = ModelIndex::new(graph);
    let payload = arqlet_query_model::Payload::default();
    let edges = {
        use arqlet_query::GraphStore;
        arqlet_query_model::ModelStore::with_index(graph, &index, &payload, 0).edge_count()
    };
    for (op, name) in OPS.iter().enumerate() {
        let ops = ops_of(op, graph.node_count(), edges, probes.len(), names.len());
        let (ms, instructions) = measure(if op == 0 { reps.min(3) } else { reps }, || {
            run_op(op, graph, &index, probes, names)
        });
        let mut v = json!({"size": size, "variant": variant, "measure": name, "ops": ops, "msP50": round(ms),
            "nsPerOp": round(ms * 1e6 / ops as f64), "load": round(load())});
        if let Some(i) = instructions {
            v["instructions"] = json!(i);
            v["instructionsPerOp"] = json!(round(i as f64 / ops as f64));
        }
        println!("{v}");
    }
}

fn main() {
    let n: usize = std::env::args()
        .nth(1)
        .and_then(|x| x.parse().ok())
        .expect("SIZE");
    let reps: usize = std::env::args()
        .nth(2)
        .and_then(|x| x.parse().ok())
        .unwrap_or(5);
    println!(
        "{}",
        json!({"measure": "environment", "size": n, "seed": SEED, "reps": reps, "load": round(load()), "counters": counters().is_some()})
    );
    let graph: Graph = serde_json::from_str(&chunked::graph_text(n)).unwrap();
    let (probes, names) = probes_of(&graph);
    run(n, "flat", &graph, &probes, &names, reps);
    // The handle the runtime reads through (#550): `Whole::Chunked` over a `SourceGraph` (K = 1024).
    let whole = arqlet_model::Whole::Chunked(std::sync::Arc::new(
        arqlet_model::SourceGraph::from_graph(graph.clone()),
    ));
    run(n, "whole", &whole, &probes, &names, reps);
    run(n, "k256", &Chunks::<256>::of(&graph), &probes, &names, reps);
    run(
        n,
        "k1024",
        &Chunks::<1024>::of(&graph),
        &probes,
        &names,
        reps,
    );
    run(
        n,
        "k4096",
        &Chunks::<4096>::of(&graph),
        &probes,
        &names,
        reps,
    );
}
