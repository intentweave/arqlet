//! Measurement driver for the chunk-size sweep of ADR 0053 (decision 3), provisional, measures only: nothing in the library changes.
//! `ChunkedVec<T, K>` is generic over K, so the sweep instantiates it at K = 256 ... 8192 (and 128 as an extra point; the default `CHUNK` is 1 024).
//!
//!   cargo run --release -p arqlet-query-model --example chunk_size_sweep -- LEAVES K|flat [REPS]
//!
//! One process per K (so allocator state does not carry over). The graph is the one of `chunked_access` (10 modules, LEAVES leaves,
//! 2.2 edges per leaf, seed 493). One JSON line per measure: instructions retired (macOS, `proc_pid_rusage`) and CPU time of the
//! thread, both of one run (median of REPS), and the load. Measures:
//!   scan_nodes_idx, scan_edges_idx: every entry by index, the hot loops of #550 (the store's per-index scans)
//!   scan_nodes_iter, scan_edges_iter: a pass over `iter()`
//!   write_node: a node update (`get_mut`) beside a held revision, the new revision dropped again (copies the spine and one chunk)
//!   write_edge: an edge add (`push`) beside a held revision, the last chunk half full (the average case), new revision dropped
//!   materialise: the flat lists made from the chunks (`to_vec` of nodes and edges: the O(N) first flat read after a write)
//!   memory: live bytes (requested sizes) of the chunked lists beside flat `Vec`s of the same entries, per element
use arqlet_model::chunked::ChunkedVec;
use arqlet_model::{Edge, Graph, Node};
use serde_json::json;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

#[allow(dead_code)]
#[path = "common/chunked.rs"]
mod chunked;

struct Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        LIVE.fetch_add(l.size(), Relaxed);
        System.alloc(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), Relaxed);
        System.dealloc(p, l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        LIVE.fetch_add(n, Relaxed);
        LIVE.fetch_sub(l.size(), Relaxed);
        System.realloc(p, l, n)
    }
}
#[global_allocator]
static A: Counting = Counting;

#[cfg(target_os = "macos")]
fn instructions() -> u64 {
    extern "C" {
        fn getpid() -> i32;
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut u64) -> i32;
    }
    let mut b = [0u64; 64];
    unsafe { proc_pid_rusage(getpid(), 4, b.as_mut_ptr()) };
    b[2 + 29]
}
#[cfg(not(target_os = "macos"))]
fn instructions() -> u64 {
    0
}

#[cfg(unix)]
fn thread_cpu_ns() -> u64 {
    #[repr(C)]
    struct Ts {
        s: i64,
        ns: i64,
    }
    extern "C" {
        fn clock_gettime(id: i32, ts: *mut Ts) -> i32;
    }
    // CLOCK_THREAD_CPUTIME_ID: 16 on macOS, 3 on Linux.
    let id = if cfg!(target_os = "macos") { 16 } else { 3 };
    let mut t = Ts { s: 0, ns: 0 };
    unsafe { clock_gettime(id, &mut t) };
    t.s as u64 * 1_000_000_000 + t.ns as u64
}
#[cfg(not(unix))]
fn thread_cpu_ns() -> u64 {
    0
}

#[cfg(unix)]
fn load() -> f64 {
    extern "C" {
        fn getloadavg(a: *mut f64, n: i32) -> i32;
    }
    let mut a = [0f64; 3];
    unsafe { getloadavg(a.as_mut_ptr(), 3) };
    a[0]
}
#[cfg(not(unix))]
fn load() -> f64 {
    0.0
}

/// (instructions, cpu ns) of one run of `f`, median of `reps` for each.
fn measure<T>(reps: usize, mut f: impl FnMut() -> T) -> (u64, u64) {
    let (mut ins, mut cpu) = (Vec::new(), Vec::new());
    for _ in 0..reps {
        let (i0, t0) = (instructions(), thread_cpu_ns());
        std::hint::black_box(f());
        cpu.push(thread_cpu_ns() - t0);
        ins.push(instructions() - i0);
    }
    ins.sort();
    cpu.sort();
    (ins[reps / 2], cpu[reps / 2])
}

struct Out<'a> {
    leaves: usize,
    variant: &'a str,
}

impl Out<'_> {
    fn line(&self, measure: &str, ops: usize, (ins, cpu): (u64, u64)) {
        println!(
            "{}",
            json!({"leaves": self.leaves, "variant": self.variant, "measure": measure, "ops": ops, "instr": ins,
                "instrPerOp": (ins as f64 / ops as f64 * 100.).round() / 100., "cpuNs": cpu,
                "cpuNsPerOp": (cpu as f64 / ops as f64 * 100.).round() / 100., "load": load()})
        );
    }
}

fn pick(i: usize, len: usize) -> usize {
    let mut s = i as u64;
    (chunked::next(&mut s) % len as u64) as usize
}

fn sweep<const K: usize>(out: &Out, graph: &Graph, reps: usize) {
    let live0 = LIVE.load(Relaxed);
    let flat_nodes: Vec<Node> = graph.nodes.to_vec();
    let flat_edges: Vec<Edge> = graph.edges.to_vec();
    let live_flat = LIVE.load(Relaxed) - live0;
    let nodes: ChunkedVec<Node, K> = ChunkedVec::from_vec(flat_nodes.clone());
    let edges: ChunkedVec<Edge, K> = ChunkedVec::from_vec(flat_edges.clone());
    // The two clones above are flat copies of the same size as `flat_*`, and `from_vec` consumed them into chunks.
    let live_chunked = LIVE.load(Relaxed) - live0 - live_flat;
    let (n, e) = (nodes.len(), edges.len());
    let overhead = live_chunked as f64 - live_flat as f64;
    println!(
        "{}",
        json!({"leaves": out.leaves, "variant": out.variant, "measure": "memory", "nodes": n, "edges": e,
            "flatBytes": live_flat, "chunkedBytes": live_chunked,
            "overheadBytesPerElement": (overhead / (n + e) as f64 * 1000.).round() / 1000.,
            "spineBytesNodes": nodes.spine_bytes(), "spineBytesEdges": edges.spine_bytes(),
            "chunksNodes": nodes.chunk_count(), "chunksEdges": edges.chunk_count()})
    );
    drop((flat_nodes, flat_edges));

    out.line(
        "scan_nodes_idx",
        n,
        measure(reps, || (0..n).map(|i| nodes[i].kind.len()).sum::<usize>()),
    );
    out.line(
        "scan_edges_idx",
        e,
        measure(reps, || (0..e).map(|i| edges[i].kind.len()).sum::<usize>()),
    );
    out.line(
        "scan_nodes_iter",
        n,
        measure(reps, || nodes.iter().map(|x| x.kind.len()).sum::<usize>()),
    );
    out.line(
        "scan_edges_iter",
        e,
        measure(reps, || edges.iter().map(|x| x.kind.len()).sum::<usize>()),
    );

    // Writes beside a held revision (`nodes` stays alive): the copy of the spine and of the touched chunk, then the drop of the new
    // revision (which frees the copy). W writes per run, at positions spread over the list.
    const W: usize = 64;
    out.line(
        "write_node",
        W,
        measure(reps, || {
            for i in 0..W {
                let mut w = nodes.clone();
                w.get_mut(pick(i, n)).unwrap().label.push('!');
                std::hint::black_box(&w);
            }
        }),
    );
    // The last chunk half full: the average over the fill of the last chunk.
    let half = if e % K >= K / 2 {
        e - e % K + K / 2
    } else {
        e - e % K - K / 2
    };
    let base: ChunkedVec<Edge, K> = ChunkedVec::from_vec(graph.edges[..half].to_vec());
    let template = graph.edges[0].clone();
    out.line(
        "write_edge",
        W,
        measure(reps, || {
            for i in 0..W {
                let mut w = base.clone();
                let mut x = template.clone();
                x.id = format!("new{i}");
                w.push(x);
                std::hint::black_box(&w);
            }
        }),
    );
    drop(base);

    // The flat lists made from the chunks: O(N); dropped outside the measure.
    let mut kept = Vec::new();
    let m = measure(reps, || {
        kept.push((nodes.to_vec(), edges.to_vec()));
    });
    drop(kept);
    out.line("materialise", 1, m);
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let leaves: usize = a[1].parse().expect("LEAVES");
    let variant = a[2].as_str();
    let reps: usize = a.get(3).and_then(|x| x.parse().ok()).unwrap_or(5);
    let graph: Graph = serde_json::from_str(&chunked::graph_text(leaves)).unwrap();
    let out = Out { leaves, variant };
    println!(
        "{}",
        json!({"measure": "environment", "leaves": leaves, "variant": variant, "reps": reps, "load": load(), "counters": instructions() > 0})
    );
    match variant {
        "128" => sweep::<128>(&out, &graph, reps),
        "256" => sweep::<256>(&out, &graph, reps),
        "512" => sweep::<512>(&out, &graph, reps),
        "1024" => sweep::<1024>(&out, &graph, reps),
        "2048" => sweep::<2048>(&out, &graph, reps),
        "4096" => sweep::<4096>(&out, &graph, reps),
        "8192" => sweep::<8192>(&out, &graph, reps),
        "flat" => {
            let (n, e) = (graph.nodes.len(), graph.edges.len());
            let scan = |name: &str, ops: usize, f: &dyn Fn() -> usize| {
                out.line(name, ops, measure(reps, f));
            };
            scan("scan_nodes_idx", n, &|| {
                (0..n).map(|i| graph.nodes[i].kind.len()).sum()
            });
            scan("scan_edges_idx", e, &|| {
                (0..e).map(|i| graph.edges[i].kind.len()).sum()
            });
            scan("scan_nodes_iter", n, &|| {
                graph.nodes.iter().map(|x| x.kind.len()).sum()
            });
            scan("scan_edges_iter", e, &|| {
                graph.edges.iter().map(|x| x.kind.len()).sum()
            });
            // The flat comparator of a node write beside a held revision: the whole list copied.
            out.line(
                "write_node",
                1,
                measure(reps, || {
                    let mut w = graph.nodes.to_vec();
                    w[pick(0, n)].label.push('!');
                    std::hint::black_box(&w);
                }),
            );
        }
        _ => panic!("K must be 128, 256, 512, 1024, 2048, 4096, 8192 or flat"),
    }
}
