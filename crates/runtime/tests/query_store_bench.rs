//! #318: measurement driver for the query store of a resident session. Ignored by default; run it with
//! `QS_SIZES=10000,50000,200000 cargo test --release -p arqlet-runtime --features query --test all query_store_bench -- --ignored --nocapture`.
//!
//! A synthetic graph (seed fixed in `SEED`): one container per node kind (10 kinds), the rest leaves spread over the kinds,
//! about 2.2 edges per leaf from a seeded generator, and about 800 bytes of scalar properties per leaf set with `payload`,
//! imported with `levelOfDetail: {depth: 0}` so the whole source graph is kept. Each query runs `QS_RUNS` times (default 15)
//! on the resident session after one warm-up; the p50 in ms is printed. The same file runs on the revision before the change.
#![cfg(feature = "query")]
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::time::Instant;

const SEED: u64 = 318;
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

fn properties(i: usize, rng: &mut u64) -> Value {
    let word = |rng: &mut u64, len: usize| -> String {
        (0..len)
            .map(|_| (b'a' + (next(rng) % 26) as u8) as char)
            .collect()
    };
    // About 800 bytes of JSON: 12 scalar properties.
    json!({
        "name": format!("name{i}"),
        "uid": i as i64,
        "path": format!("src/{}/{}.rs", word(rng, 8), word(rng, 12)),
        "owner": word(rng, 10),
        "doc": word(rng, 240),
        "signature": word(rng, 160),
        "hash": word(rng, 64),
        "loc": (next(rng) % 5000) as i64,
        "score": (next(rng) % 10_000) as f64 / 100.0,
        "public": next(rng) % 2 == 0,
        "tag": word(rng, 100),
        "note": word(rng, 130),
    })
}

fn p50(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

#[test]
#[ignore]
fn query_store_bench() {
    let sizes: Vec<usize> = std::env::var("QS_SIZES")
        .unwrap_or_else(|_| "10000,50000,200000".into())
        .split(',')
        .map(|s| s.trim().parse().unwrap())
        .collect();
    let runs: usize = std::env::var("QS_RUNS")
        .ok()
        .and_then(|r| r.parse().ok())
        .unwrap_or(15);
    for n in sizes {
        let mut s = EngineSession::new();
        let t = Instant::now();
        let a = s.run_value(&json!({"op": "import", "graph": graph(n), "limit": 1000,
            "options": {"levelOfDetail": {"depth": 0}}, "scene": false}));
        assert_eq!(a["ok"], true, "{a}");
        let import_ms = t.elapsed().as_secs_f64() * 1e3;
        let mut rng = SEED + 1;
        let t = Instant::now();
        for chunk in (0..n).collect::<Vec<_>>().chunks(10_000) {
            let nodes: serde_json::Map<String, Value> = chunk
                .iter()
                .map(|&i| (format!("n{i}"), properties(i, &mut rng)))
                .collect();
            let a = s.run_value(&json!({"op": "payload", "set": {"nodes": nodes}, "scene": false}));
            assert_eq!(a["ok"], true, "{a}");
        }
        let payload_ms = t.elapsed().as_secs_f64() * 1e3;
        let heap_before = s.heap_estimate();
        let queries: [(&str, String, Value); 7] = [
            ("return 1", "RETURN 1".into(), json!({})),
            (
                "count by label top 5",
                "MATCH (n) RETURN n.kind AS k, count(*) AS c ORDER BY c DESC, k LIMIT 5".into(),
                json!({}),
            ),
            (
                "property equality (unique key)",
                format!("MATCH (n {{uid: {}}}) RETURN n.id", n / 2),
                json!({}),
            ),
            (
                "anchored 1 hop + count",
                format!("MATCH (a {{id: 'n{}'}})-[]-(b) RETURN count(b)", n / 3),
                json!({}),
            ),
            (
                "anchored *1..3",
                format!(
                    "MATCH (a {{id: 'n{}'}})-[*1..3]->(b) RETURN count(DISTINCT b)",
                    n / 3
                ),
                json!({}),
            ),
            (
                "label + property filter + count",
                "MATCH (n:kind3) WHERE n.loc > 4000 RETURN count(n)".into(),
                json!({}),
            ),
            (
                "ORDER BY name SKIP 5000 LIMIT 50",
                "MATCH (n) WHERE n.name IS NOT NULL RETURN n.id ORDER BY n.name SKIP 5000 LIMIT 50"
                    .into(),
                json!({}),
            ),
        ];
        println!(
            "nodes {n}: import {import_ms:.0} ms, payload {payload_ms:.0} ms, heap estimate {:.1} MB",
            heap_before as f64 / 1e6
        );
        for (name, q, params) in queries {
            let request = json!({"op": "query", "query": q, "params": params});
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
            println!(
                "  {name:34} first {first_ms:9.2} ms   p50 {:9.2} ms   rows {}",
                p50(times),
                warm["rowCount"]
            );
        }
        println!(
            "  heap estimate after queries {:.1} MB (delta {:.1} MB)",
            s.heap_estimate() as f64 / 1e6,
            (s.heap_estimate() as f64 - heap_before as f64) / 1e6
        );
    }
}
