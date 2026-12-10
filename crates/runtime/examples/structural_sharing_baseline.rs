//! Measurement driver for #521 (structural sharing between revisions; ADR 0041 addendum; provisional, measures only).
//!
//!   cargo run --profile fast -p arqlet-runtime --example structural_sharing_baseline -- SIZE
//!
//! Part A: how often a write on a shared session copies and validates the whole source graph (`stage.whole`), under mixes of one
//! writer and readers that hold the published revision (the default store, and `set_in_place_from(0)`, which takes the edit out when
//! nobody holds the revision), for writes with the layout (`change`) and with a deferred layout (`patch`, `layout: "defer"`).
//! Part B: how the copy splits, on the source graph itself (clone of the node and the edge array, the id tables, validation, the
//! index of the view structure, shrink), with instructions retired and the load. The graph and the bounded import are those of
//! `revisions_take_out` (10 modules, SIZE leaves, 2.2 edges per leaf, `limit 1000`, seed 493). One JSON line per measure.
use arqlet_model::{Edge, Graph, GraphIndex, Node};
use arqlet_runtime::shared_sessions::SharedSessionStore;
use serde_json::json;
use std::hint::black_box;
use std::time::{Duration, Instant};

const SEED: u64 = 493;
const KINDS: usize = 10;

fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn graph_text(n: usize) -> String {
    let mut rng = SEED;
    let mut out = String::with_capacity(n * 140 + n * 22 / 10 * 110);
    out.push_str("{\"nodes\":[");
    for k in 0..KINDS {
        if k > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{{\"id\":\"c{k}\",\"kind\":\"module\",\"label\":\"module {k}\"}}"
        ));
    }
    for i in 0..n {
        let k = i % KINDS;
        out.push_str(&format!(
            ",{{\"id\":\"n{i}\",\"kind\":\"kind{k}\",\"label\":\"node {i}\",\"parentId\":\"c{k}\"}}"
        ));
    }
    out.push_str("],\"edges\":[");
    for e in 0..n * 22 / 10 {
        let a = next(&mut rng) as usize % n;
        let b = next(&mut rng) as usize % n;
        if e > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{{\"id\":\"e{e}\",\"kind\":\"{}\",\"source\":\"n{a}\",\"target\":\"n{b}\"}}",
            if e % 3 == 0 { "uses" } else { "calls" }
        ));
    }
    out.push_str("]}");
    out
}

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

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

fn round(x: f64) -> f64 {
    (x * 1000.).round() / 1000.
}

fn p50(times: &mut [f64]) -> f64 {
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    times[times.len() / 2]
}

fn change(i: usize, tag: &str, scene: bool) -> String {
    format!(
        "{{\"op\":\"change\",\"scene\":{scene},\"patch\":{{\"nodes\":[{{\"id\":\"{tag}{i}\",\"kind\":\"kind1\",\"label\":\"w\",\"parentId\":\"c{}\"}}],\"edges\":[{{\"id\":\"{tag}e{i}\",\"kind\":\"calls\",\"source\":\"n{}\",\"target\":\"{tag}{i}\"}}]}}}}",
        i % KINDS,
        i % 900
    )
}

fn deferred(i: usize, tag: &str) -> String {
    format!(
        "{{\"op\":\"patch\",\"layout\":\"defer\",\"scene\":false,\"patch\":{{\"nodes\":[{{\"id\":\"{tag}{i}\",\"kind\":\"kind1\",\"label\":\"w\",\"parentId\":\"c{}\"}}],\"edges\":[{{\"id\":\"{tag}e{i}\",\"kind\":\"calls\",\"source\":\"n{}\",\"target\":\"{tag}{i}\"}}]}}}}",
        i % KINDS,
        i % 900
    )
}

fn run_ok(store: &SharedSessionStore, id: u64, request: &str) -> f64 {
    let t = Instant::now();
    let answer = store.run(id, request);
    let took = ms(t.elapsed());
    assert!(
        answer.contains("\"ok\":true"),
        "{}",
        &answer[..answer.len().min(300)]
    );
    took
}

fn new_session(text: &str) -> (SharedSessionStore, u64) {
    let store = SharedSessionStore::default();
    let id = store.open();
    let import = format!("{{\"op\":\"import\",\"graph\":{text},\"limit\":1000,\"scene\":false}}");
    run_ok(&store, id, &import);
    (store, id)
}

/// Part A. One writer on this thread, `readers` threads that each read (`neighbourhood`) with `pause_ms` between reads until the
/// writer is done. Per write: whether the phases show the copy of the whole graph (`stage.whole`).
#[allow(clippy::too_many_arguments)]
fn mix(
    n: usize,
    text: &str,
    name: &str,
    take_out: bool,
    defer: bool,
    readers: usize,
    pause_ms: u64,
    writes: usize,
) {
    let (store, id) = new_session(text);
    store.set_in_place_from(if take_out { 0 } else { usize::MAX });
    // Warm: the first write and the first read build one-off things.
    let warm = if defer {
        deferred(0, "wm")
    } else {
        change(0, "wm", false)
    };
    run_ok(&store, id, &warm);
    run_ok(&store, id, "{\"op\":\"neighbourhood\",\"nodeId\":\"n5\"}");
    let _ = arqlet_runtime::patch::phases::take();
    let taken_before = store.publish_stats(id).unwrap().1;
    let stop = std::sync::atomic::AtomicBool::new(false);
    let reads = std::sync::atomic::AtomicUsize::new(0);
    let read_ms = std::sync::Mutex::new(0f64);
    let mut copied = 0usize;
    let mut times = Vec::new();
    let mut whole_ms = 0f64;
    let before = counters();
    std::thread::scope(|scope| {
        for r in 0..readers {
            let (store, stop, reads, read_ms) = (&store, &stop, &reads, &read_ms);
            scope.spawn(move || {
                let mut k = r;
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    let t = Instant::now();
                    let a = store.run(
                        id,
                        &format!("{{\"op\":\"neighbourhood\",\"nodeId\":\"n{}\"}}", k % 500),
                    );
                    assert!(a.contains("\"ok\":true"), "{}", &a[..a.len().min(200)]);
                    *read_ms.lock().unwrap() += ms(t.elapsed());
                    reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    k += 7;
                    if pause_ms > 0 {
                        std::thread::sleep(Duration::from_millis(pause_ms));
                    }
                }
            });
        }
        // Let the readers start.
        std::thread::sleep(Duration::from_millis(50));
        for i in 0..writes {
            let request = if defer {
                deferred(i + 1, "w")
            } else {
                change(i + 1, "w", false)
            };
            let t = Instant::now();
            let _ = arqlet_runtime::patch::phases::take();
            run_ok(&store, id, &request);
            times.push(ms(t.elapsed()));
            let phases = arqlet_runtime::patch::phases::take();
            let whole: f64 = phases
                .iter()
                .filter(|(k, _)| *k == "stage.whole")
                .map(|(_, v)| *v)
                .sum();
            if whole > 0. {
                copied += 1;
                whole_ms += whole;
            }
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    let after = counters();
    let taken = store.publish_stats(id).unwrap().1 - taken_before;
    let nreads = reads.load(std::sync::atomic::Ordering::Relaxed);
    let mut line = json!({"size": n, "measure": "mix", "name": name, "takeOut": take_out, "deferredLayout": defer,
        "readers": readers, "pauseMs": pause_ms, "writes": writes, "writesCopyingWholeGraph": copied,
        "writesTakenOut": taken, "copyShare": round(copied as f64 / writes as f64),
        "writeMsP50": round(p50(&mut times.clone())), "stageWholeMsMeanOverCopies": round(whole_ms / copied.max(1) as f64),
        "readsDuringWrites": nreads,
        "readMsMean": round(*read_ms.lock().unwrap() / nreads.max(1) as f64),
        "load": round(load())});
    if let (Some(a), Some(b)) = (before, after) {
        line["instructionsPerWrite"] = json!((b.0 - a.0) / writes as u64);
    }
    println!("{line}");
}

fn main() {
    let n: usize = std::env::args()
        .nth(1)
        .and_then(|x| x.parse().ok())
        .expect("SIZE");
    let writes: usize = std::env::var("WRITES")
        .ok()
        .and_then(|x| x.parse().ok())
        .unwrap_or(if n >= 1_000_000 { 6 } else { 20 });
    let reps: usize = std::env::var("REPS")
        .ok()
        .and_then(|x| x.parse().ok())
        .unwrap_or(5);
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now);
    arqlet_model::clock::install(|| START.get().unwrap().elapsed().as_secs_f64() * 1e3);
    println!(
        "{}",
        json!({"measure": "environment", "size": n, "seed": SEED, "writes": writes, "reps": reps, "load": round(load()),
            "counters": counters().is_some()})
    );
    let text = graph_text(n);

    // ---- Part A ----
    let fast = writes.max(10) * 3;
    for (name, take_out, defer, readers, pause) in [
        ("default_alone", false, false, 0, 0),
        ("default_reader_continuous", false, false, 1, 0),
        ("takeout_alone", true, false, 0, 0),
        ("takeout_reader_continuous", true, false, 1, 0),
        ("takeout_reader_paced_50ms", true, false, 1, 50),
        ("takeout_reader_paced_500ms", true, false, 1, 500),
        ("takeout_4_readers_paced_200ms", true, false, 4, 200),
        ("default_alone_deferred", false, true, 0, 0),
        ("takeout_alone_deferred", true, true, 0, 0),
        ("takeout_reader_continuous_deferred", true, true, 1, 0),
        ("takeout_reader_paced_50ms_deferred", true, true, 1, 50),
        ("takeout_reader_paced_500ms_deferred", true, true, 1, 500),
        ("takeout_4_readers_paced_200ms_deferred", true, true, 4, 200),
    ] {
        let w = if defer { fast } else { writes };
        mix(n, &text, name, take_out, defer, readers, pause, w);
    }

    // ---- Part B: the parts of the copy, on the source graph ----
    let graph: Graph = serde_json::from_str(&text).expect("graph");
    drop(text);
    println!(
        "{}",
        json!({"size": n, "measure": "graph", "nodes": graph.nodes.len(), "edges": graph.edges.len(),
            "heapBytes": arqlet_runtime::memory::graph(&graph),
            "sizeofNode": std::mem::size_of::<Node>(), "sizeofEdge": std::mem::size_of::<Edge>()})
    );
    let part = |name: &str, f: &mut dyn FnMut()| {
        f(); // warm
        let a = counters();
        let mut times = Vec::new();
        for _ in 0..reps {
            let t = Instant::now();
            f();
            times.push(ms(t.elapsed()));
        }
        let b = counters();
        let mut line = json!({"size": n, "measure": "part", "name": name, "reps": reps,
            "p50Ms": round(p50(&mut times.clone())), "load": round(load())});
        if let (Some(a), Some(b)) = (a, b) {
            line["instructions"] = json!((b.0 - a.0) / (reps as u64));
        }
        println!("{line}");
    };
    part("node_array_clone", &mut || {
        black_box(graph.nodes.clone());
    });
    part("edge_array_clone", &mut || {
        black_box(graph.edges.iter().cloned().collect::<Vec<Edge>>());
    });
    part(
        "graph_clone_then_edge_push (stage.whole.clone)",
        &mut || {
            let mut g = graph.clone();
            g.edges.push(graph.edges[0].clone());
            black_box(g);
        },
    );
    part("node_id_table (IdIndex::unique)", &mut || {
        black_box(
            arqlet_model::ids::IdIndex::unique(graph.nodes.iter().map(|x| x.id.as_str())).ok(),
        );
    });
    part("edge_id_table (IdIndex::unique)", &mut || {
        black_box(
            arqlet_model::ids::IdIndex::unique(graph.edges.iter().map(|x| x.id.as_str())).ok(),
        );
    });
    part("validate (all)", &mut || {
        arqlet_model::validate(&graph).unwrap();
    });
    part("validate_resolved (all, positions kept)", &mut || {
        black_box(arqlet_model::validate_resolved(&graph).unwrap());
    });
    part("shrink_to_fit (of a clone's extended lists)", &mut || {
        let mut g = graph.clone();
        g.nodes.push(graph.nodes[0].clone());
        g.shrink_to_fit();
        black_box(g);
    });
    let shared = std::sync::Arc::new(graph.clone());
    part("graph_index_of_shared (view structure index)", &mut || {
        black_box(GraphIndex::of_shared(std::sync::Arc::clone(&shared)));
    });
    // What one write needs of a chunked layout, for the estimate: a node chunk, an edge chunk and both spines.
    for k in [1024usize, 4096] {
        let chunks_n = graph.nodes.len().div_ceil(k);
        let chunks_e = graph.edges.len().div_ceil(k);
        part(
            &format!("chunk_copy_k{k} (one node chunk, one edge chunk, both spines)"),
            &mut || {
                let a = graph.nodes[..k.min(graph.nodes.len())].to_vec();
                let b: Vec<Edge> = graph.edges[..k.min(graph.edges.len())].to_vec();
                let sa: Vec<usize> = (0..chunks_n).collect();
                let sb: Vec<usize> = (0..chunks_e).collect();
                black_box((a, b, sa, sb));
            },
        );
    }
}
