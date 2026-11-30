//! #313: measurement driver for `EXISTS` and pattern predicates against the `OPTIONAL MATCH … count(x)` workaround, on the
//! resident session. Ignored by default; run it with
//! `QE_SIZES=10000,50000,200000 cargo test --release -p arqlet-runtime --features query --test all query_exists_bench -- --ignored --nocapture`.
//!
//! The graph is that of `query_store_bench.rs` (seed fixed in `SEED`): 10 node kinds, about 2.2 edges per node from a seeded
//! generator (every third a `uses`, the others `calls`), imported with `levelOfDetail: {depth: 0}`; no payload. Each query
//! runs `QE_RUNS` times (default 15) after one warm-up; the p50 in ms is printed, with the rows (both forms must agree).
#![cfg(feature = "query")]
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::time::Instant;

const SEED: u64 = 313;
const KINDS: usize = 10;

fn next(state: &mut u64) -> u64 {
    // splitmix64
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn graph(n: usize) -> Value {
    let mut rng = SEED;
    let mut nodes: Vec<Value> = (0..KINDS)
        .map(|k| json!({"id": format!("c{k}"), "kind": "module", "label": format!("module {k}")}))
        .collect();
    for i in 0..n {
        let k = i % KINDS;
        nodes.push(json!({"id": format!("n{i}"), "kind": format!("kind{k}"),
            "label": format!("node {i}"), "parentId": format!("c{k}")}));
    }
    let edges: Vec<Value> = (0..n * 22 / 10)
        .map(|e| {
            let a = next(&mut rng) as usize % n;
            let b = next(&mut rng) as usize % n;
            json!({"id": format!("e{e}"), "kind": if e % 3 == 0 {"uses"} else {"calls"},
                "source": format!("n{a}"), "target": format!("n{b}")})
        })
        .collect();
    json!({"nodes": nodes, "edges": edges})
}

fn p50(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

#[test]
#[ignore]
fn query_exists_bench() {
    let sizes: Vec<usize> = std::env::var("QE_SIZES")
        .unwrap_or_else(|_| "10000,50000,200000".into())
        .split(',')
        .map(|s| s.trim().parse().unwrap())
        .collect();
    let runs: usize = std::env::var("QE_RUNS")
        .ok()
        .and_then(|r| r.parse().ok())
        .unwrap_or(15);
    let pairs = [
        (
            "kind0 without an incoming `uses`",
            "MATCH (n:kind0) WHERE NOT (n)<-[:uses]-() RETURN n.id ORDER BY n.id",
            "MATCH (n:kind0) OPTIONAL MATCH (n)<-[:uses]-(x) WITH n, count(x) AS k WHERE k = 0 RETURN n.id ORDER BY n.id",
        ),
        (
            "kind0 with an incoming `uses`",
            "MATCH (n:kind0) WHERE (n)<-[:uses]-() RETURN n.id ORDER BY n.id",
            "MATCH (n:kind0) OPTIONAL MATCH (n)<-[:uses]-(x) WITH n, count(x) AS k WHERE k > 0 RETURN n.id ORDER BY n.id",
        ),
        (
            "kind0 without any `calls` edge, either way",
            "MATCH (n:kind0) WHERE NOT EXISTS { MATCH (n)-[:calls]-() } RETURN n.id ORDER BY n.id",
            "MATCH (n:kind0) OPTIONAL MATCH (n)-[:calls]-(x) WITH n, count(x) AS k WHERE k = 0 RETURN n.id ORDER BY n.id",
        ),
        (
            "kind0 reaching kind1 in 1..3 `calls`",
            "MATCH (n:kind0) WHERE EXISTS { MATCH (n)-[:calls*1..3]->(m:kind1) } RETURN n.id ORDER BY n.id",
            "MATCH (n:kind0) OPTIONAL MATCH (n)-[:calls*1..3]->(m:kind1) WITH n, count(m) AS k WHERE k > 0 RETURN n.id ORDER BY n.id",
        ),
    ];
    for n in sizes {
        let mut s = EngineSession::new();
        let a = s.run_value(&json!({"op": "import", "graph": graph(n), "limit": 1000,
            "options": {"levelOfDetail": {"depth": 0}}, "scene": false}));
        assert_eq!(a["ok"], true, "{a}");
        println!("nodes {n}: edges {}", n * 22 / 10);
        for (name, exists, optional) in pairs {
            let mut measured = Vec::new();
            for q in [exists, optional] {
                let request = json!({"op": "query", "query": q});
                let first = Instant::now();
                let warm = s.run_value(&request);
                let first_ms = first.elapsed().as_secs_f64() * 1e3;
                assert_eq!(warm["ok"], true, "{name}: {warm}");
                let times: Vec<f64> = (0..runs)
                    .map(|_| {
                        let t = Instant::now();
                        let a = s.run_value(&request);
                        let ms = t.elapsed().as_secs_f64() * 1e3;
                        assert_eq!(a["rows"], warm["rows"]);
                        ms
                    })
                    .collect();
                measured.push((
                    first_ms,
                    p50(times),
                    warm["rows"].clone(),
                    warm["rowCount"].clone(),
                ));
            }
            assert_eq!(
                measured[0].2, measured[1].2,
                "{name}: the two forms disagree"
            );
            println!(
                "  {name:42} EXISTS first {:8.2} p50 {:8.2} ms | OPTIONAL first {:8.2} p50 {:8.2} ms | rows {}",
                measured[0].0, measured[0].1, measured[1].0, measured[1].1, measured[0].3
            );
        }
    }
}
