//! Provisional (#1048): the cost and the output hash of an import with `uncrossTracks` off and on.
//!
//! ```sh
//! cargo run --release -p arqlet-runtime --example uncross_tracks_cost -- GRAPH.json [LIMIT] [REPS] [THREADS]
//! ```
//!
//! One JSON line: per arm (off, on) the FNV-1a hash (64 bit) of the answer's snapshot (to compare before and after a change),
//! the median time of REPS, the allocator's calls and bytes, and on macOS the instructions of the request. Measures only.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};
use std::alloc::{GlobalAlloc, Layout, System};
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

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325u64, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    })
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let graph: Value = serde_json::from_str(&std::fs::read_to_string(&args[1]).unwrap()).unwrap();
    let limit: u64 = args.get(2).and_then(|b| b.parse().ok()).unwrap_or(100);
    let reps: usize = args.get(3).and_then(|b| b.parse().ok()).unwrap_or(3);
    let threads: u64 = args.get(4).and_then(|b| b.parse().ok()).unwrap_or(1);
    let load_start = load();
    let mut out = json!({"graph": args[1].rsplit('/').next(), "limit": limit, "reps": reps, "threads": threads});
    for (arm, options) in [("off", json!({})), ("on", json!({"uncrossTracks": true}))] {
        let request =
            json!({"op": "import", "graph": graph, "limit": limit, "threads": threads, "options": options}).to_string();
        let mut runs: Vec<(f64, u64, u64, Option<u64>)> = Vec::new();
        let mut hash = 0;
        for _ in 0..=reps {
            let (c0, b0, i0) = (CALLS.load(Relaxed), BYTES.load(Relaxed), instructions());
            let t = Instant::now();
            let answer = dispatch(&request);
            let ms = t.elapsed().as_secs_f64() * 1000.;
            let (c1, b1, i1) = (CALLS.load(Relaxed), BYTES.load(Relaxed), instructions());
            let a: Value = serde_json::from_str(&answer).unwrap();
            assert_eq!(a["ok"], true, "{answer}");
            hash = fnv(a["snapshot"].to_string().as_bytes());
            runs.push((ms, c1 - c0, b1 - b0, i0.zip(i1).map(|(a, b)| b - a)));
        }
        runs.remove(0); // warm-up
        runs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let m = runs[runs.len() / 2];
        out[arm] = json!({"hash": format!("{hash:016x}"), "ms": (m.0 * 10.).round() / 10., "allocCalls": m.1,
            "allocBytes": m.2, "instructions": m.3});
    }
    out["loadStart"] = json!(load_start);
    out["loadEnd"] = json!(load());
    println!("{out}");
}
