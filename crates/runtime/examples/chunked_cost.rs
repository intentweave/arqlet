//! Measurement driver for #521 (ADR 0041 addendum, provisional, measures only): what the chunked list (`arqlet_model::chunked`) costs on
//! reads (a full scan, random access by position) and what it saves on writes beside a revision that another holder keeps (append of
//! a few entries, change of one entry), against a `Vec` of the same `Node`s and `Edge`s.
//!
//!   cargo run --profile fast -p arqlet-runtime --example chunked_cost -- SIZE
//!
//! SIZE nodes and 2.2 SIZE edges of the shapes of `revisions_take_out` (ids like `n123`, `e456`). `REPS` (default 7) repetitions per
//! measure, p50 reported with the instructions retired where the platform tells (macOS), and the 1-minute load. One JSON line each.
use arqlet_model::chunked::ChunkedVec;
use arqlet_model::{Edge, Node};
use serde_json::json;
use std::hint::black_box;
use std::time::Instant;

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

fn round(x: f64) -> f64 {
    (x * 1000.).round() / 1000.
}

fn report(n: usize, reps: usize, name: &str, f: &mut dyn FnMut()) {
    f();
    let mut times = Vec::new();
    let a = instructions();
    for _ in 0..reps {
        let t = Instant::now();
        f();
        times.push(t.elapsed().as_secs_f64() * 1e3);
    }
    let b = instructions();
    times.sort_by(|x, y| x.partial_cmp(y).unwrap());
    let mut line = json!({"size": n, "measure": name, "reps": reps, "p50Ms": round(times[times.len() / 2]), "load": round(load())});
    if let (Some(a), Some(b)) = (a, b) {
        line["instructions"] = json!((b - a) / reps as u64);
    }
    println!("{line}");
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

fn node(i: usize) -> Node {
    Node {
        apex: Default::default(),
        points: None,
        id: format!("n{i}"),
        kind: format!("kind{}", i % 10),
        label: format!("node {i}"),
        parent_id: Some(format!("c{}", i % 10)),
        shape: Default::default(),
    }
}

fn main() {
    let n: usize = std::env::args()
        .nth(1)
        .and_then(|x| x.parse().ok())
        .expect("SIZE");
    let reps: usize = std::env::var("REPS")
        .ok()
        .and_then(|x| x.parse().ok())
        .unwrap_or(7);
    let nodes: Vec<Node> = (0..n).map(node).collect();
    let mut rng = Rng(493);
    let edges: Vec<Edge> = (0..n * 22 / 10)
        .map(|e| Edge {
            id: format!("e{e}"),
            kind: if e % 3 == 0 { "uses" } else { "calls" }.into(),
            source: format!("n{}", rng.next() as usize % n),
            target: Some(format!("n{}", rng.next() as usize % n)),
            weight: None,
        })
        .collect();
    println!(
        "{}",
        json!({"measure": "environment", "size": n, "nodes": nodes.len(), "edges": edges.len(), "reps": reps,
            "chunk": arqlet_model::chunked::CHUNK, "load": round(load()), "counters": instructions().is_some()})
    );
    let c_nodes: ChunkedVec<Node> = ChunkedVec::from_vec(nodes.clone());
    let c_edges: ChunkedVec<Edge> = ChunkedVec::from_vec(edges.clone());
    println!(
        "{}",
        json!({"measure": "layout", "nodeChunks": c_nodes.chunk_count(), "edgeChunks": c_edges.chunk_count(),
            "nodeSpineBytes": c_nodes.spine_bytes(), "edgeSpineBytes": c_edges.spine_bytes()})
    );

    // ---- reads ----
    report(n, reps, "scan_nodes_vec (sum of id lengths)", &mut || {
        black_box(nodes.iter().map(|x| x.id.len()).sum::<usize>());
    });
    report(n, reps, "scan_nodes_chunked_by_chunk (slices)", &mut || {
        black_box(
            c_nodes
                .chunks()
                .map(|c| c.iter().map(|x| x.id.len()).sum::<usize>())
                .sum::<usize>(),
        );
    });
    report(n, reps, "scan_nodes_chunked_iter (flat_map)", &mut || {
        black_box(c_nodes.iter().map(|x| x.id.len()).sum::<usize>());
    });
    report(
        n,
        reps,
        "scan_nodes_chunked_by_position (shift, mask)",
        &mut || {
            let mut s = 0usize;
            for i in 0..c_nodes.len() {
                s += c_nodes[i].id.len();
            }
            black_box(s);
        },
    );
    report(n, reps, "scan_nodes_vec_by_position", &mut || {
        let mut s = 0usize;
        for i in 0..nodes.len() {
            s += nodes[i].id.len();
        }
        black_box(s);
    });
    let probes: Vec<usize> = (0..n).map(|_| rng.next() as usize % n).collect();
    report(n, reps, "random_access_nodes_vec (n probes)", &mut || {
        black_box(probes.iter().map(|&i| nodes[i].id.len()).sum::<usize>());
    });
    report(
        n,
        reps,
        "random_access_nodes_chunked (n probes)",
        &mut || {
            black_box(probes.iter().map(|&i| c_nodes[i].id.len()).sum::<usize>());
        },
    );
    let eprobes: Vec<usize> = (0..n).map(|_| rng.next() as usize % edges.len()).collect();
    report(n, reps, "random_access_edges_vec (n probes)", &mut || {
        black_box(
            eprobes
                .iter()
                .map(|&i| edges[i].source.len())
                .sum::<usize>(),
        );
    });
    report(
        n,
        reps,
        "random_access_edges_chunked (n probes)",
        &mut || {
            black_box(
                eprobes
                    .iter()
                    .map(|&i| c_edges[i].source.len())
                    .sum::<usize>(),
            );
        },
    );

    // ---- writes beside a revision that another holder keeps ----
    // Vec: the holder keeps `nodes`, the writer copies it to extend it. Chunked: the holder keeps `c_nodes`, the writer clones (a
    // count) and appends. `k` entries appended, then one entry changed.
    for k in [1usize, 10, 100] {
        report(
            n,
            reps,
            &format!("beside_append_{k}_nodes_vec (copy, push)"),
            &mut || {
                let mut next = nodes.clone();
                for j in 0..k {
                    next.push(node(n + j));
                }
                black_box(next);
            },
        );
        report(
            n,
            reps,
            &format!("beside_append_{k}_nodes_chunked (clone, push)"),
            &mut || {
                let mut next = c_nodes.clone();
                for j in 0..k {
                    next.push(node(n + j));
                }
                black_box(next);
            },
        );
    }
    report(n, reps, "beside_append_1_node_and_1_edge_vec", &mut || {
        let mut nn = nodes.clone();
        nn.push(node(n));
        let mut ee = edges.clone();
        ee.push(edges[0].clone());
        black_box((nn, ee));
    });
    report(
        n,
        reps,
        "beside_append_1_node_and_1_edge_chunked",
        &mut || {
            let mut nn = c_nodes.clone();
            nn.push(node(n));
            let mut ee = c_edges.clone();
            ee.push(edges[0].clone());
            black_box((nn, ee));
        },
    );
    report(n, reps, "beside_change_1_node_vec (copy, set)", &mut || {
        let mut next = nodes.clone();
        next[n / 2].label = "changed".into();
        black_box(next);
    });
    report(
        n,
        reps,
        "beside_change_1_node_chunked (clone, set)",
        &mut || {
            let mut next = c_nodes.clone();
            next.get_mut(n / 2).unwrap().label = "changed".into();
            black_box(next);
        },
    );
    // The writer is the only holder (nobody reads the old revision): Vec pushes in place, chunked pushes in place too.
    let mut sole_vec = nodes.clone();
    report(n, reps, "alone_append_1_node_vec (sole owner)", &mut || {
        sole_vec.push(node(0));
    });
    let mut sole = c_nodes.clone();
    drop(c_nodes);
    report(
        n,
        reps,
        "alone_append_1_node_chunked (sole owner)",
        &mut || {
            sole.push(node(0));
        },
    );
}
