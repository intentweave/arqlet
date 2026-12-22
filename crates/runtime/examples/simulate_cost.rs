//! Measurement driver for the force simulation (ADR 0060, slice 5, #888; provisional, measures only).
//!
//!   cargo run --profile fast -p arqlet-runtime --example simulate_cost -- NAME=PATH|ladder:N ...
//!
//! One JSON line per view. A view is a graph file (`NAME=PATH`, imported as organic) or a seeded organic ladder of N nodes
//! (`ladder:N`, the shape of `benchmarks/generate.py`'s `organic_ladder`, an own seeded generator). `STEPS` (default 100) is
//! the number of single-step calls timed.
//!
//! Per view: the stepper alone (`Simulation::step(1)`): milliseconds per step (median, p95, mean), instructions retired per
//! step (macOS only), allocator calls per step, steps to `cooled`; and, up to the bound of the operation (`maxNodes`), the
//! session path: the first frame's and a step's answer in JSON bytes, milliseconds per `simulate step` call of 1 and 10 steps,
//! `rest` (milliseconds, boxes moved, farthest move) and the quality of the rest drawing beside organic import's (the
//! `DEFAULT_OBJECTIVES` counters). The 1-minute load average is recorded at the start and the end of each view.
use arqlet_layout::simulation::{node_spacing, SimOptions, Simulation, State};
use arqlet_model::Snapshot;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

static CALLS: AtomicU64 = AtomicU64::new(0);
struct Counting;
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        CALLS.fetch_add(1, Relaxed);
        System.alloc(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        System.dealloc(p, l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        CALLS.fetch_add(1, Relaxed);
        System.realloc(p, l, size)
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
    // SAFETY: `buffer` is larger than the `rusage_info_v4` struct flavor 4 fills (`<libproc.h>`); `getpid` has no preconditions.
    let ok = unsafe { proc_pid_rusage(getpid(), 4, buffer.as_mut_ptr()) } == 0;
    ok.then(|| buffer[2 + 29])
}
#[cfg(not(target_os = "macos"))]
fn instructions() -> Option<u64> {
    None
}
#[cfg(unix)]
fn load_average() -> f64 {
    extern "C" {
        fn getloadavg(averages: *mut f64, count: i32) -> i32;
    }
    let mut a = [0f64; 3];
    // SAFETY: `a` has room for the 3 averages that are requested (`getloadavg(3)`).
    unsafe { getloadavg(a.as_mut_ptr(), 3) };
    a[0]
}
#[cfg(not(unix))]
fn load_average() -> f64 {
    0.
}

/// A connected organic graph of `n` nodes: a chain and a chord from every fifth node (own seeded generator).
fn ladder(n: usize) -> Value {
    let mut s: u64 = 20261027 + n as u64;
    let mut next = |m: u64| {
        s = s
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (s >> 33) % m
    };
    let nodes: Vec<Value> = (0..n)
        .map(|i| json!({"id": format!("o{i}"), "kind": "symbol", "label": format!("node {i}")}))
        .collect();
    let mut edges = Vec::new();
    let mut edge = |a: usize, b: usize| {
        let k = edges.len();
        edges.push(json!({"id": format!("e{k}"), "kind": "calls", "source": format!("o{a}"), "target": format!("o{b}")}));
    };
    for i in 0..n - 1 {
        edge(i, i + 1);
    }
    for i in (0..n.saturating_sub(2)).step_by(5) {
        let d = 2 + next(8) as usize;
        edge(i, (i + d).min(n - 1));
    }
    let mut g = json!({"nodes": nodes, "edges": edges, "defaultStrategy": "organic", "defaultRouting": "straight"});
    if std::env::var("ROUTING").as_deref() == Ok("default") {
        g.as_object_mut().unwrap().remove("defaultRouting");
    }
    g
}

fn session_of(graph: &Value) -> (EngineSession, f64) {
    let mut s = EngineSession::new();
    let started = Instant::now();
    let limit = graph["nodes"].as_array().unwrap().len().max(100);
    let answer =
        s.run_value(&json!({"op": "import", "graph": graph, "limit": limit, "scene": false}));
    assert_eq!(answer["ok"], true, "{answer}");
    (s, started.elapsed().as_secs_f64() * 1e3)
}

fn snapshot_of(s: &mut EngineSession) -> Snapshot {
    let answer = s.run_value(&json!({"op": "export"}));
    serde_json::from_value(answer["snapshot"].clone()).unwrap()
}

/// The `DEFAULT_OBJECTIVES` counters of a drawing, in their order, and its size.
fn quality(snapshot: &Snapshot) -> Value {
    let m = arqlet_layout::published_metrics(snapshot).unwrap();
    json!({"siblingOverlaps": m.sibling_overlaps, "lineNodeHits": m.line_node_hits, "sharedLinePairs": m.shared_line_pairs,
        "crossingPairs": m.crossing_pairs, "crossings": m.crossings, "hugPairs": m.hug_pairs, "bends": m.bends,
        "length": (m.length * 10.).round() / 10., "area": m.area.round(),
        "issues": snapshot.routing_issues.len(), "issueSample": snapshot.routing_issues.iter().take(3).collect::<Vec<_>>()})
}

fn stats(mut ms: Vec<f64>) -> Value {
    ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mean = ms.iter().sum::<f64>() / ms.len() as f64;
    let at = |q: f64| ms[((ms.len() - 1) as f64 * q).round() as usize];
    json!({"median": at(0.5), "p95": at(0.95), "mean": mean})
}

/// `SIM_OPTIONS` (a JSON object) is sent as the `options` of the session path's `start`.
fn start_request() -> Value {
    let mut v = json!({"op": "simulate", "action": "start"});
    if let Ok(o) = std::env::var("SIM_OPTIONS") {
        v["options"] = serde_json::from_str(&o).unwrap();
    }
    v
}

fn measure(name: &str, graph: &Value, timed: usize) -> Value {
    let load_start = load_average();
    let (mut s, organic_ms) = session_of(graph);
    let snapshot = snapshot_of(&mut s);
    let ids: Vec<&String> = snapshot.boxes.keys().collect();
    let extent: Vec<(f64, f64)> = snapshot
        .boxes
        .values()
        .map(|b| (b.width, b.height))
        .collect();
    let positions: Vec<Vec<f64>> = snapshot
        .boxes
        .values()
        .map(|b| vec![b.x + b.width / 2., b.y + b.height / 2.])
        .collect();
    let index = |id: &str| ids.binary_search_by(|k| k.as_str().cmp(id)).ok();
    let edges: Vec<(usize, usize)> = snapshot
        .graph
        .edges
        .iter()
        .filter_map(|e| Some((index(&e.source)?, index(e.target.as_deref()?)?)))
        .collect();
    let options = SimOptions::organic(node_spacing(&extent));
    let new = || Simulation::new(&positions, &extent, &edges, &[], options.clone()).unwrap();
    // The stepper alone: single steps from the start, each timed; the instructions and allocator calls over all of them.
    let mut sim = new();
    let (mut times, calls0, ins0) = (
        Vec::with_capacity(timed),
        CALLS.load(Relaxed),
        instructions(),
    );
    for _ in 0..timed {
        let t = Instant::now();
        sim.step(1, &[]).unwrap();
        times.push(t.elapsed().as_secs_f64() * 1e3);
    }
    let (calls1, ins1) = (CALLS.load(Relaxed), instructions());
    let per = |a: u64, b: u64| a.saturating_sub(b) as f64 / timed as f64;
    let mut cooled = new();
    let mut steps = 0u64;
    while cooled.state() == State::Running && steps < 100_000 {
        cooled.step(1, &[]).unwrap();
        steps += 1;
    }
    let mut out = json!({
        "view": name, "linkDistance": options.link_distance, "nodes": positions.len(), "edges": edges.len(), "organicImportMs": organic_ms,
        "stepMs": stats(times), "timedSteps": timed,
        "instructionsPerStep": ins0.zip(ins1).map(|(a, b)| per(b, a).round()),
        "allocCallsPerStep": per(calls1, calls0).round(),
        "stepsToCooled": steps,
    });
    // The session path, up to the bound of the operation.
    if positions.len() <= arqlet_runtime::SIMULATE_MAX_NODES {
        let call = |s: &mut EngineSession, v: Value| {
            let t = Instant::now();
            let a = s.run_value(&v);
            (a, t.elapsed().as_secs_f64() * 1e3)
        };
        let (first, start_ms) = call(&mut s, start_request());
        assert_eq!(first["ok"], true, "{first}");
        let id = first["id"].clone();
        let (frame, _) = call(
            &mut s,
            json!({"op": "simulate", "action": "step", "id": id, "steps": 1}),
        );
        let one: Vec<f64> = (0..timed)
            .map(|_| {
                call(
                    &mut s,
                    json!({"op": "simulate", "action": "step", "id": id, "steps": 1}),
                )
                .1
            })
            .collect();
        let ten: Vec<f64> = (0..(timed / 10).max(5))
            .map(|_| {
                call(
                    &mut s,
                    json!({"op": "simulate", "action": "step", "id": id, "steps": 10}),
                )
                .1
            })
            .collect();
        while call(
            &mut s,
            json!({"op": "simulate", "action": "step", "id": id, "steps": 100}),
        )
        .0["state"]
            == "running"
        {}
        let (rest, rest_ms) = call(
            &mut s,
            json!({"op": "simulate", "action": "rest", "id": id, "scene": false}),
        );
        assert_eq!(rest["ok"], true, "{rest}");
        let after = snapshot_of(&mut s);
        out["session"] = json!({
            "startMs": start_ms, "firstFrameBytes": first.to_string().len(), "frameBytes": frame.to_string().len(),
            "callMs1": stats(one), "callMs10": stats(ten),
            "restMs": rest_ms, "rest": rest["rest"],
            "qualityOrganicImport": quality(&snapshot), "qualityRest": quality(&after),
        });
    }
    out["loadStart"] = json!(load_start);
    out["loadEnd"] = json!(load_average());
    out
}

fn main() {
    let timed: usize = std::env::var("STEPS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(100);
    for arg in std::env::args().skip(1) {
        let (name, graph) = match arg.strip_prefix("ladder:") {
            Some(n) => (format!("ladder-{n}"), ladder(n.parse().unwrap())),
            None => {
                let (name, path) = arg.split_once('=').expect("NAME=PATH or ladder:N");
                let mut g: Value =
                    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
                g["defaultStrategy"] = json!("organic");
                // `ROUTING=default` drops the file's routing style (the default routes are orthogonal).
                if std::env::var("ROUTING").as_deref() == Ok("default") {
                    g.as_object_mut().unwrap().remove("defaultRouting");
                }
                (name.to_string(), g)
            }
        };
        println!("{}", measure(&name, &graph, timed));
    }
}
