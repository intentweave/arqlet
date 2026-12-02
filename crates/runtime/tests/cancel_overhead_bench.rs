//! #353: what the cancel check costs a long query. Ignored by default; run it with
//! `CO_RUNS=11 cargo test --release -p arqlet-runtime --features query --test all cancel_overhead_bench -- --ignored --nocapture`.
//!
//! One graph (seeded, 3000 nodes, 4500 edges, as the node test's) and one query that takes several million steps of the executor
//! (`MATCH (a)-[*1..6]-(b) RETURN count(b)`), run through `arqlet_query_json` directly in three forms, interleaved `CO_RUNS`
//! times each (default 11) after one warm-up; the p50 in ms is printed, with the steps the answer reports as rows:
//!   - `none`: no stop function (what the executor was before #353: one test of an `Option` per step, nothing called);
//!   - `idle`: `guard::stopped`, no flag installed (what a host without cancel runs: a call every 1024 steps that finds none);
//!   - `armed`: `guard::stopped` inside `guard::scope` of a flag nobody sets (what a host with an `AbortSignal` runs).
#![cfg(feature = "query")]
use arqlet_model::Graph;
use arqlet_query_model::Payload;
use arqlet_runtime::guard::{self, CancelFlag};
use serde_json::json;
use std::time::Instant;

fn graph(n: usize) -> Graph {
    let mut s: u64 = 1;
    let mut next = || {
        s = (s.wrapping_mul(1_103_515_245).wrapping_add(12345)) % 2_147_483_648;
        s as usize
    };
    let nodes: Vec<_> = (0..n)
        .map(|i| json!({"id": format!("n{i}"), "kind": "service", "label": format!("Node {i}")}))
        .collect();
    let edges: Vec<_> = (0..n * 3 / 2)
        .map(|i| json!({"id": format!("e{i}"), "kind": "calls", "source": format!("n{}", next() % n), "target": format!("n{}", next() % n)}))
        .collect();
    serde_json::from_value(json!({"nodes": nodes, "edges": edges})).unwrap()
}

fn p50(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

#[test]
#[ignore]
fn cancel_overhead_bench() {
    let runs: usize = std::env::var("CO_RUNS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(11);
    let g = graph(3000);
    let payload = Payload::default();
    let request = json!({"query": "MATCH (a)-[*1..6]-(b) RETURN count(b) AS n", "maxSteps": 4_000_000_000u64, "maxRows": 1_000_000_000u64});
    let run = |stop: Option<arqlet_query_json::Stop>| {
        let start = Instant::now();
        let out = arqlet_query_json::run_stoppable(&g, &payload, &request, stop).unwrap();
        (
            start.elapsed().as_secs_f64() * 1000.,
            out.answer["rows"].clone(),
        )
    };
    let flag: CancelFlag = Default::default();
    let (mut none, mut idle, mut armed) = (vec![], vec![], vec![]);
    let (_, rows) = run(None);
    for _ in 0..runs {
        let (a, r1) = run(None);
        let (b, r2) = run(Some(guard::stopped));
        let (c, r3) = guard::scope(Some(flag.clone()), || run(Some(guard::stopped)));
        assert!(r1 == rows && r2 == rows && r3 == rows);
        none.push(a);
        idle.push(b);
        armed.push(c);
    }
    let (n, i, a) = (p50(none), p50(idle), p50(armed));
    println!("rows {rows}  runs {runs}");
    println!("none  p50 {n:8.1} ms");
    println!("idle  p50 {i:8.1} ms  ({:+.1}%)", (i / n - 1.) * 100.);
    println!("armed p50 {a:8.1} ms  ({:+.1}%)", (a / n - 1.) * 100.);
}
