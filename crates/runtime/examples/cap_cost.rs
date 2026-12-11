//! Measurement driver for #590 review item 2 (provisional, measures only): the cost of the byte cap's bookkeeping on a patch
//! loop of a resident session, capped (a cap that is never reached) against uncapped, on the same graph, interleaved.
//!
//!   cargo run --release -p arqlet-runtime --example cap_cost -- NODES [REPS]
//!
//! One JSON line per operation and session: p50 and min wall time, instructions retired per call in millions (macOS), the
//! 1-minute load.
use arqlet_runtime::shared_sessions::{SharedSessionStore, Writes};
use serde_json::{json, Value};
use std::fmt::Write;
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

/// Roots of 1 000 nodes each (containers of fan-out 8), two edges per node, mostly local; seeded.
fn graph(nodes: usize) -> String {
    let mut t = String::new();
    t.push_str("{\"nodes\":[");
    for i in 0..nodes {
        if i > 0 {
            t.push(',');
        }
        if i % 1000 == 0 {
            write!(
                t,
                "{{\"id\":\"n{i}\",\"kind\":\"package\",\"label\":\"package {i}\"}}"
            )
            .unwrap();
        } else {
            let parent = i - i % 1000 + (i % 1000 - 1) / 8;
            write!(
                t,
                "{{\"id\":\"n{i}\",\"kind\":\"fn{}\",\"label\":\"node {i}\",\"parentId\":\"n{parent}\"}}",
                i % 7
            )
            .unwrap();
        }
    }
    t.push_str("],\"edges\":[");
    let mut x = 590u64;
    for e in 0..nodes * 2 {
        x = x
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let a = ((x >> 33) as usize) % nodes;
        let b = if (x >> 20) % 100 == 0 {
            ((x >> 40) as usize) % nodes
        } else {
            (a + 1 + ((x >> 50) as usize) % 8) % nodes
        };
        if e > 0 {
            t.push(',');
        }
        write!(
            t,
            "{{\"id\":\"e{e}\",\"kind\":\"calls\",\"source\":\"n{a}\",\"target\":\"n{b}\"}}"
        )
        .unwrap();
    }
    t.push_str("]}");
    t
}

fn run(store: &SharedSessionStore, id: u64, request: &str) -> Value {
    let a: Value = serde_json::from_str(&store.run(id, request)).unwrap();
    assert_eq!(
        a["ok"],
        true,
        "{}",
        a.to_string().chars().take(300).collect::<String>()
    );
    a
}

fn patch_add(p: usize, k: usize, layout: &str) -> String {
    let mut nodes_t = String::new();
    for i in 0..k {
        if i > 0 {
            nodes_t.push(',');
        }
        write!(
            nodes_t,
            "{{\"id\":\"p{p}_{i}\",\"kind\":\"fn\",\"label\":\"p{p}_{i}\",\"parentId\":\"n{}\"}}",
            (i * 37) % 50
        )
        .unwrap();
    }
    format!("{{\"op\":\"patch\",\"patch\":{{\"nodes\":[{nodes_t}]}},\"layout\":\"{layout}\",\"scene\":false}}")
}

fn patch_labels(p: usize) -> String {
    let c: Vec<String> = (0..10)
        .map(|i| format!("{{\"id\":\"n{}\",\"label\":\"x{p}_{i}\"}}", 100 + i * 13))
        .collect();
    format!(
        "{{\"op\":\"patch\",\"patch\":{{\"changeNodes\":[{}]}},\"layout\":\"now\",\"scene\":false}}",
        c.join(",")
    )
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let nodes: usize = args[1].parse().unwrap();
    let reps: usize = args.get(2).and_then(|r| r.parse().ok()).unwrap_or(9);
    let text = graph(nodes);
    let import = format!("{{\"op\":\"import\",\"graph\":{text},\"limit\":10000,\"options\":{{\"levelOfDetail\":{{\"depth\":0}}}},\"layout\":\"defer\",\"scene\":false}}");
    let store = SharedSessionStore::with_limit(None);
    let plain = store.open_with_cap(Writes::Copy, None);
    let capped = store.open_with_cap(Writes::Copy, Some(u64::MAX / 4));
    println!(
        "{}",
        json!({"measure": "environment", "nodes": nodes, "reps": reps, "load": load(), "counters": instructions().is_some()})
    );
    for id in [plain, capped] {
        run(&store, id, &import);
        run(&store, id, "{\"op\":\"layout\",\"scene\":false}");
    }
    let mut p = 0usize;
    type Make = fn(usize) -> String;
    let cases: Vec<(&str, Make)> = vec![
        ("patch_add_10_now", |p| patch_add(p, 10, "now")),
        ("patch_add_10_defer", |p| patch_add(p, 10, "defer")),
        ("patch_add_1000_now", |p| patch_add(p, 1000, "now")),
        ("patch_change_10_labels_now", patch_labels),
    ];
    for (name, make) in &cases {
        let mut t = [Vec::new(), Vec::new()];
        let mut ins = [Vec::new(), Vec::new()];
        for _ in 0..reps {
            p += 1;
            let request = make(p);
            // Interleaved, the order alternating, so that neither side always runs after the other.
            let order = if p % 2 == 0 { [0, 1] } else { [1, 0] };
            for side in order {
                let id = [plain, capped][side];
                let a = instructions();
                let start = Instant::now();
                run(&store, id, &request);
                t[side].push(start.elapsed().as_secs_f64() * 1e3);
                if let (Some(a), Some(b)) = (a, instructions()) {
                    ins[side].push((b - a) / 1_000_000);
                }
            }
            for id in [plain, capped] {
                run(&store, id, "{\"op\":\"layout\",\"scene\":false}");
            }
        }
        for (side, label) in ["uncapped", "capped"].iter().enumerate() {
            t[side].sort_by(|x, y| x.partial_cmp(y).unwrap());
            ins[side].sort();
            println!(
                "{}",
                json!({"op": name, "session": label, "reps": reps,
                    "p50Ms": (t[side][reps / 2] * 10.).round() / 10., "minMs": (t[side][0] * 10.).round() / 10.,
                    "p50MInstr": ins[side].get(reps / 2), "load": load()})
            );
        }
    }
}
