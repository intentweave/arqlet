//! #600 step 5: measurement of a query on a graph file, import then query against a query in place (`GraphView`). Ignored by default:
//! `NODES=200000 EDGES=400000 ROUNDS=3 cargo test --profile fast -p arqlet-runtime --features query --test graph_view_bench -- --ignored --nocapture`.
//!
//! A binary of its own: it counts the bytes the allocator hands out (live and peak above the start of each step; the file itself
//! is held before the step starts and is not counted). Steps, each from the file's bytes to the first answer:
//! `decode` (`decode_graph`, then the query on the owned graph), `session` (an `import` of the file into a session with
//! `layout: "defer"`, then `query`), `view` (`dispatch_with`, `query` with `bytes: true`, the file with `LKUP`) and `viewNoLkup`
//! (the same without `LKUP`). Two queries: a point query by id and an aggregate over all nodes. `ROUNDS` interleaved rounds; one JSON line.
#![cfg(feature = "query")]
use arqlet_model::binary::{add_lookup, decode_graph, encode_graph, DecodeLimits};
use arqlet_model::Graph;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
struct Counting;
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = System.alloc(l);
        if !p.is_null() {
            let now = LIVE.fetch_add(l.size(), Relaxed) + l.size();
            PEAK.fetch_max(now, Relaxed);
        }
        p
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        let p = System.alloc_zeroed(l);
        if !p.is_null() {
            let now = LIVE.fetch_add(l.size(), Relaxed) + l.size();
            PEAK.fetch_max(now, Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        System.dealloc(p, l);
        LIVE.fetch_sub(l.size(), Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        let q = System.realloc(p, l, size);
        if !q.is_null() {
            let now = LIVE.fetch_add(size, Relaxed) + size - l.size();
            LIVE.fetch_sub(l.size(), Relaxed);
            PEAK.fetch_max(now, Relaxed);
        }
        q
    }
}
#[global_allocator]
static ALLOCATOR: Counting = Counting;

const SEED: u64 = 600;

fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

/// Seconds and the bytes allocated at the peak above the start, for `step`, which gives the answer.
fn measure(step: impl FnOnce() -> Value) -> (f64, usize, Value) {
    let start = LIVE.load(Relaxed);
    PEAK.store(start, Relaxed);
    let t = Instant::now();
    let answer = step();
    let seconds = t.elapsed().as_secs_f64();
    (seconds, PEAK.load(Relaxed).saturating_sub(start), answer)
}

#[test]
#[ignore]
fn graph_view_bench() {
    let var = |k: &str, d: usize| std::env::var(k).ok().map_or(d, |v| v.parse().unwrap());
    let (n, e, rounds) = (
        var("NODES", 200_000),
        var("EDGES", 400_000),
        var("ROUNDS", 3),
    );
    let mut rng = SEED;
    let nodes: Vec<Value> = (0..n)
        .map(|i| json!({"id": format!("n{i:07}"), "kind": if i % 4 == 0 { "type" } else { "fn" }, "label": format!("label of node {i}")}))
        .collect();
    let edges: Vec<Value> = (0..e)
        .map(|i| {
            let (a, b) = (next(&mut rng) as usize % n, next(&mut rng) as usize % n);
            json!({"id": format!("e{i:07}"), "kind": if i % 3 == 0 {"uses"} else {"calls"},
                "source": format!("n{a:07}"), "target": format!("n{b:07}")})
        })
        .collect();
    let graph: Graph = serde_json::from_value(json!({"nodes": nodes, "edges": edges})).unwrap();
    let plain = encode_graph(&graph).unwrap();
    let indexed = add_lookup(&plain, &DecodeLimits::default()).unwrap();
    drop(graph);
    let queries = [
        (
            "point",
            format!(
                "MATCH (n {{id: 'n{:07}'}})-[r]->(m) RETURN r.id, m.id ORDER BY r.id",
                n / 3
            ),
        ),
        (
            "aggregate",
            "MATCH (n) RETURN n.kind, count(*) ORDER BY n.kind".to_string(),
        ),
    ];
    let steps = ["decode", "session", "view", "viewNoLkup"];
    // seconds[step][query] over the rounds, and the peak of the rounds.
    let mut seconds = vec![vec![Vec::<f64>::new(); queries.len()]; steps.len()];
    let mut peaks = vec![vec![0usize; queries.len()]; steps.len()];
    let mut answers: Vec<Vec<Value>> = vec![vec![Value::Null; queries.len()]; steps.len()];
    for _ in 0..rounds {
        for (qi, (_, query)) in queries.iter().enumerate() {
            let request = json!({"op": "query", "query": query});
            let mut bytes_request = request.clone();
            bytes_request["bytes"] = json!(true);
            for (si, step) in steps.iter().enumerate() {
                let (s, peak, answer) = measure(|| match *step {
                    "decode" => {
                        let graph = decode_graph(&plain, &DecodeLimits::default()).unwrap();
                        let payload = arqlet_query_model::Payload::default();
                        arqlet_query_json::run_stoppable(&graph, &payload, &request, None)
                            .unwrap()
                            .answer
                    }
                    "session" => {
                        let mut session = EngineSession::new();
                        let (imported, _) = session.run_framed(
                            &json!({"op": "import", "bytes": true, "limit": 1000, "scene": false, "layout": "defer"}).to_string(),
                            &plain,
                        );
                        assert!(imported.contains("\"ok\":true"), "{imported}");
                        session.run_value(&request)
                    }
                    "view" => serde_json::from_str(
                        &arqlet_runtime::dispatch_with(&bytes_request.to_string(), &indexed).0,
                    )
                    .unwrap(),
                    _ => serde_json::from_str(
                        &arqlet_runtime::dispatch_with(&bytes_request.to_string(), &plain).0,
                    )
                    .unwrap(),
                });
                assert_eq!(answer["ok"], true, "{step}: {answer}");
                seconds[si][qi].push(s);
                peaks[si][qi] = peaks[si][qi].max(peak);
                answers[si][qi] = answer;
            }
        }
    }
    // The same answers from every step.
    for qi in 0..queries.len() {
        for si in 1..steps.len() {
            assert_eq!(
                answers[si][qi]["rows"], answers[0][qi]["rows"],
                "{} {}",
                steps[si], queries[qi].0
            );
        }
    }
    let mut out = json!({"nodes": n, "edges": e, "rounds": rounds, "fileBytes": plain.len(), "fileBytesWithLookup": indexed.len()});
    for (si, step) in steps.iter().enumerate() {
        for (qi, (name, _)) in queries.iter().enumerate() {
            let mut s = seconds[si][qi].clone();
            let min = s.iter().cloned().fold(f64::MAX, f64::min);
            out[*step][*name] = json!({"minS": min, "medianS": median(&mut s), "peakBytes": peaks[si][qi],
                "rows": answers[si][qi]["rowCount"]});
        }
    }
    println!("{out}");
}
