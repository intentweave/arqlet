//! #539: measurement driver for the edge property seek of a resident session. Ignored by default; one process per measurement:
//! `EDGES=100000 OP='=' RUNS=20 cargo test --release -p arqlet-runtime --features query --test all edge_seek_bench -- --ignored --nocapture`.
//!
//! A graph of `EDGES / 2` nodes and `EDGES` edges from a seeded generator (seed fixed in `SEED`), the integer edge property
//! `since` set with `payload` to a value in `0..1000` (so `= 7` and `> 998` each select about 0.1%). `RUNS` runs of the query
//! on the resident session after one warm-up; prints one JSON line (p50 in ms of the runs, the steps of one run, the rows).
//! With `RUNS=0` only the setup runs, so that two processes (`RUNS=0` and `RUNS=k`) give the instructions of the runs by difference.
#![cfg(feature = "query")]
use arqlet_runtime::engine_session::EngineSession;
use serde_json::json;
use std::time::Instant;

const SEED: u64 = 539;

fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[test]
#[ignore]
fn edge_seek_bench() {
    let edges: usize = std::env::var("EDGES").unwrap().parse().unwrap();
    let runs: usize = std::env::var("RUNS").unwrap().parse().unwrap();
    let op = std::env::var("OP").unwrap();
    let n = edges / 2;
    let mut rng = SEED;
    let nodes: Vec<_> = (0..n)
        .map(|i| json!({"id": format!("n{i}"), "kind": "fn", "label": format!("l{i}")}))
        .collect();
    let list: Vec<_> = (0..edges)
        .map(|e| {
            let a = next(&mut rng) as usize % n;
            let b = next(&mut rng) as usize % n;
            json!({"id": format!("e{e}"), "kind": if e % 3 == 0 {"uses"} else {"calls"},
                "source": format!("n{a}"), "target": format!("n{b}")})
        })
        .collect();
    let content: serde_json::Map<String, serde_json::Value> = (0..edges)
        .map(|e| (format!("e{e}"), json!({"since": next(&mut rng) % 1000})))
        .collect();
    let mut s = EngineSession::new();
    let a = s.run_value(&json!({"op": "import", "graph": {"nodes": nodes, "edges": list}, "limit": 10, "scene": false, "levelOfDetail": {"depth": 0}}));
    assert_eq!(a["ok"], true, "{a}");
    let a = s.run_value(&json!({"op": "payload", "set": {"edges": content}}));
    assert_eq!(a["ok"], true, "{a}");
    // `SCAN=1`: the same rows by a condition no index serves (`r.since + 0`), the plan the revision before the seek ran.
    let lhs = if std::env::var("SCAN").is_ok() {
        "r.since + 0"
    } else {
        "r.since"
    };
    let q = if op == "=" {
        format!("MATCH (a)-[r]->(b) WHERE {lhs} = 7 RETURN a.id, r.id, b.id")
    } else {
        format!("MATCH (a)-[r]->(b) WHERE {lhs} > 998 RETURN a.id, r.id, b.id")
    };
    let req = json!({"op": "query", "query": q, "plan": true});
    let (mut steps, mut rows) = (0, 0);
    let mut times = Vec::new();
    if runs > 0 {
        for i in 0..=runs {
            let t = Instant::now();
            let a = s.run_value(&req);
            let ms = t.elapsed().as_secs_f64() * 1e3;
            assert_eq!(a["ok"], true, "{a}");
            steps = a["steps"].as_u64().unwrap();
            rows = a["rowCount"].as_u64().unwrap();
            if i > 0 {
                times.push(ms);
            }
        }
        times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    }
    let p50 = times.get(times.len() / 2).copied().unwrap_or(0.0);
    println!(
        "RESULT {}",
        json!({"edges": edges, "op": op, "runs": runs, "p50_ms": p50, "steps": steps, "rows": rows})
    );
}
