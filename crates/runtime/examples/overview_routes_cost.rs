//! Provisional (#1067): the cost and the fingerprint of the routes of an overview (`options.edgeRoutes: "detour"`).
//!
//! ```sh
//! cargo run --profile fast -p arqlet-runtime --example overview_routes_cost -- GRAPH.json [NODE_BUDGET] [REPS]
//! ```
//!
//! One JSON line: the FNV-1a hash (64 bit) of the `routes` of the answer (to compare before and after a change of the router), and
//! per request (median of REPS) the time, the allocator's calls and bytes, and on macOS the instructions of the request. The load
//! is read at the start and the end. Measures only. Machine and revision are recorded by the caller.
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
    let budget: u64 = args.get(2).and_then(|b| b.parse().ok()).unwrap_or(0);
    let reps: usize = args.get(3).and_then(|b| b.parse().ok()).unwrap_or(3);
    let mut request = json!({"op": "overview", "graph": graph, "threads": 1});
    if budget > 0 {
        request["nodeBudget"] = json!(budget);
    }
    let plain = request.to_string();
    request["options"] = json!({"edgeRoutes": "detour"});
    let with = request.to_string();
    let load_start = load();
    let mut runs: Vec<(f64, u64, u64, Option<u64>)> = Vec::new();
    let mut hash = 0;
    let mut plain_ms = Vec::new();
    for _ in 0..reps {
        let t = Instant::now();
        let a: Value = serde_json::from_str(&dispatch(&plain)).unwrap();
        assert_eq!(a["ok"], true);
        plain_ms.push(t.elapsed().as_secs_f64() * 1000.);
        let (c0, b0, i0) = (CALLS.load(Relaxed), BYTES.load(Relaxed), instructions());
        let t = Instant::now();
        let answer = dispatch(&with);
        let ms = t.elapsed().as_secs_f64() * 1000.;
        let (c1, b1, i1) = (CALLS.load(Relaxed), BYTES.load(Relaxed), instructions());
        let a: Value = serde_json::from_str(&answer).unwrap();
        assert_eq!(a["ok"], true, "{answer}");
        hash = fnv(a["overview"]["routes"].to_string().as_bytes());
        runs.push((ms, c1 - c0, b1 - b0, i0.zip(i1).map(|(a, b)| b - a)));
    }
    runs.sort_by(|a, b| a.0.total_cmp(&b.0));
    plain_ms.sort_by(f64::total_cmp);
    let m = runs[runs.len() / 2];
    println!(
        "{}",
        json!({"graph": args[1].rsplit('/').next(), "nodeBudget": budget, "reps": reps,
            "routesHash": format!("{hash:016x}"), "plainMs": plain_ms[plain_ms.len() / 2].round(), "routesMs": m.0.round(),
            "allocCalls": m.1, "allocBytes": m.2, "instructions": m.3,
            "loadStart": load_start, "loadEnd": load()})
    );
}
