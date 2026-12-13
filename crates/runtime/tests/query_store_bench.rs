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
        // Only the engine is timed: the request text of each chunk of 10 000 nodes is built (and parsed by `run`, which is
        // part of the engine) outside the timed section.
        let mut payload_ms = 0.0;
        for chunk in (0..n).collect::<Vec<_>>().chunks(10_000) {
            let nodes: serde_json::Map<String, Value> = chunk
                .iter()
                .map(|&i| (format!("n{i}"), properties(i, &mut rng)))
                .collect();
            let text =
                json!({"op": "payload", "set": {"nodes": nodes}, "scene": false}).to_string();
            let t = Instant::now();
            let a = s.run(&text);
            payload_ms += t.elapsed().as_secs_f64() * 1e3;
            assert!(a.contains("\"ok\":true"), "{a}");
        }
        let heap_before = s.heap_estimate();
        let queries: [(&str, String, Value); 15] = [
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
                "property equality (string, unique)",
                format!("MATCH (n) WHERE n.name = 'name{}' RETURN n.id", n / 2),
                json!({}),
            ),
            (
                "property equality (string, no match)",
                "MATCH (n {owner: 'abcdefghij'}) RETURN count(n)".into(),
                json!({}),
            ),
            (
                "label + property equality + count",
                format!("MATCH (n:kind3) WHERE n.loc = {} RETURN count(n)", 1234),
                json!({}),
            ),
            (
                "ORDER BY uid DESC LIMIT 50 (typed int)",
                "MATCH (n:kind3) RETURN n.id ORDER BY n.uid DESC LIMIT 50".into(),
                json!({}),
            ),
            // #344: range seeks on typed columns.
            (
                "range, no label: loc > 4990 (int) + count",
                "MATCH (n) WHERE n.loc > 4990 RETURN count(n)".into(),
                json!({}),
            ),
            (
                "range, no label: loc > 4000 (int) + count",
                "MATCH (n) WHERE n.loc > 4000 RETURN count(n)".into(),
                json!({}),
            ),
            (
                "range: score >= 99.5 (float) + ids",
                "MATCH (n) WHERE n.score >= 99.5 RETURN n.id".into(),
                json!({}),
            ),
            (
                "STARTS WITH on name (string) + count",
                "MATCH (n) WHERE n.name STARTS WITH 'name12345' RETURN count(n)".into(),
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

/// #314: the first query after a small patch, with the kept index rebuilt (what a patch did before: it dropped the index)
/// and carried over the patch; and the queries that walk the graph. Ignored by default; run it with
/// `QS_SIZES=50000,200000,1000000 QS_RUNS=5 cargo test --release -p arqlet-runtime --features query --test all query_patch_bench -- --ignored --nocapture`.
/// The graph is the one of `query_store_bench` (seed `SEED`) without properties. A patch of `k` adds `k` nodes with one edge
/// each (to seeded random nodes) and changes the kind of `k` nodes. "rebuild" drops the index before the patch (the operation
/// `dropQueryStore` is unknown, and an unknown operation drops it), "carry" keeps it; the times are p50 over `QS_RUNS`.
#[test]
#[ignore]
fn query_patch_bench() {
    let sizes: Vec<usize> = std::env::var("QS_SIZES")
        .unwrap_or_else(|_| "50000,200000".into())
        .split(',')
        .map(|s| s.trim().parse().unwrap())
        .collect();
    let runs: usize = std::env::var("QS_RUNS")
        .ok()
        .and_then(|r| r.parse().ok())
        .unwrap_or(5);
    let first = "MATCH (a {id: 'n7'})-[]-(b) RETURN count(b)";
    for n in sizes {
        let mut s = EngineSession::new();
        let t = Instant::now();
        let a = s.run_value(&json!({"op": "import", "graph": graph(n), "limit": 1000,
            "options": {"levelOfDetail": {"depth": 0}}, "scene": false}));
        assert_eq!(a["ok"], true, "{a}");
        println!(
            "nodes {n}: import {:.0} ms, heap estimate {:.1} MB",
            t.elapsed().as_secs_f64() * 1e3,
            s.heap_estimate() as f64 / 1e6
        );
        let before = s.heap_estimate();
        let t = Instant::now();
        let a = s.run_value(&json!({"op": "query", "query": first}));
        assert_eq!(a["ok"], true, "{a}");
        println!(
            "  first query (builds the index) {:.1} ms; index {:.1} MB = {:.1} bytes per node",
            t.elapsed().as_secs_f64() * 1e3,
            (s.heap_estimate() - before) as f64 / 1e6,
            (s.heap_estimate() - before) as f64 / n as f64
        );
        let mut rng = SEED + 2;
        let mut serial = 0usize;
        for k in [1usize, 100, 1000] {
            for mode in ["rebuild", "carry"] {
                let (mut patch_ms, mut query_ms) = (Vec::new(), Vec::new());
                for _ in 0..runs {
                    if mode == "rebuild" {
                        let _ = s.run_value(&json!({"op": "dropQueryStore"}));
                    } else {
                        // The index is there (a query before), as a session that queries between patches has it.
                        let _ = s.run_value(&json!({"op": "query", "query": first}));
                    }
                    let new_nodes: Vec<Value> = (0..k)
                        .map(|_| {
                            serial += 1;
                            json!({"id": format!("p{serial}"), "kind": format!("kind{}", serial % KINDS),
                                "label": "added", "parentId": format!("c{}", serial % KINDS)})
                        })
                        .collect();
                    let new_edges: Vec<Value> = new_nodes
                        .iter()
                        .map(|node| {
                            let b = next(&mut rng) as usize % n;
                            json!({"id": format!("q{}", node["id"].as_str().unwrap()), "kind": "calls",
                                "source": node["id"], "target": format!("n{b}")})
                        })
                        .collect();
                    let changes: Vec<Value> = (0..k)
                        .map(|_| {
                            json!({"id": format!("n{}", next(&mut rng) as usize % n),
                                "kind": format!("kind{}", next(&mut rng) as usize % KINDS)})
                        })
                        .collect::<Vec<_>>()
                        .into_iter()
                        // One change per node.
                        .fold(Vec::new(), |mut all: Vec<Value>, c| {
                            if !all.iter().any(|x| x["id"] == c["id"]) {
                                all.push(c);
                            }
                            all
                        });
                    let t = Instant::now();
                    let a = s.run_value(&json!({"op": "patch", "scene": false,
                        "patch": {"nodes": new_nodes, "edges": new_edges, "changeNodes": changes}}));
                    patch_ms.push(t.elapsed().as_secs_f64() * 1e3);
                    assert_eq!(a["ok"], true, "{a}");
                    let t = Instant::now();
                    let a = s.run_value(&json!({"op": "query", "query": first}));
                    query_ms.push(t.elapsed().as_secs_f64() * 1e3);
                    assert_eq!(a["ok"], true, "{a}");
                }
                println!(
                    "  patch of {k:4} (+nodes, +edges, ~kinds), {mode:7}: patch p50 {:8.2} ms, first query p50 {:8.2} ms, together {:8.2} ms",
                    p50(patch_ms.clone()),
                    p50(query_ms.clone()),
                    p50(patch_ms.iter().zip(&query_ms).map(|(a, b)| a + b).collect())
                );
            }
        }
        println!("  index stats {:?}", s.query_index_stats());
        let walks: [(&str, String); 3] = [
            (
                "anchored *1..3",
                format!(
                    "MATCH (a {{id: 'n{}'}})-[*1..3]->(b) RETURN count(DISTINCT b)",
                    n / 3
                ),
            ),
            (
                "reachability *1..6 (undirected)",
                format!(
                    "MATCH (a {{id: 'n{}'}})-[*1..6]-(b) RETURN count(DISTINCT b)",
                    n / 3
                ),
            ),
            (
                "anchored 1 hop + count",
                format!("MATCH (a {{id: 'n{}'}})-[]-(b) RETURN count(b)", n / 3),
            ),
        ];
        for (name, q) in walks {
            let request = json!({"op": "query", "query": q});
            let warm = s.run_value(&request);
            assert_eq!(warm["ok"], true, "{name}: {warm}");
            let times: Vec<f64> = (0..runs.max(5))
                .map(|_| {
                    let t = Instant::now();
                    let a = s.run_value(&request);
                    assert_eq!(a["rows"], warm["rows"]);
                    t.elapsed().as_secs_f64() * 1e3
                })
                .collect();
            println!(
                "  {name:34} p50 {:9.2} ms   rows {}",
                p50(times),
                warm["rows"]
            );
        }
    }
}

/// #304: what a small patch costs a session that holds content, and the first query after it (property equality and an
/// ORDER BY page), with the content of `query_store_bench`. Ignored by default; run it with
/// `QS_SIZES=200000 cargo test --release -p arqlet-runtime --features query --test all query_columns_patch_bench -- --ignored --nocapture --exact --test-threads=1`
/// (the exact name is `query_store_bench::query_columns_patch_bench`). A payload of `k` properties is measured too.
#[test]
#[ignore]
fn query_columns_patch_bench() {
    let sizes: Vec<usize> = std::env::var("QS_SIZES")
        .unwrap_or_else(|_| "200000".into())
        .split(',')
        .map(|s| s.trim().parse().unwrap())
        .collect();
    let runs: usize = std::env::var("QS_RUNS")
        .ok()
        .and_then(|r| r.parse().ok())
        .unwrap_or(7);
    for n in sizes {
        let mut s = EngineSession::new();
        let a = s.run_value(&json!({"op": "import", "graph": graph(n), "limit": 1000,
            "options": {"levelOfDetail": {"depth": 0}}, "scene": false}));
        assert_eq!(a["ok"], true, "{a}");
        let mut rng = SEED + 1;
        for chunk in (0..n).collect::<Vec<_>>().chunks(10_000) {
            let nodes: serde_json::Map<String, Value> = chunk
                .iter()
                .map(|&i| (format!("n{i}"), properties(i, &mut rng)))
                .collect();
            s.run_value(&json!({"op": "payload", "set": {"nodes": nodes}, "scene": false}));
        }
        let eq =
            json!({"op": "query", "query": format!("MATCH (n {{uid: {}}}) RETURN n.id", n / 2)});
        let page = json!({"op": "query", "query":
            "MATCH (n) WHERE n.name IS NOT NULL RETURN n.id ORDER BY n.name SKIP 5000 LIMIT 50"});
        let _ = s.run_value(&eq);
        let _ = s.run_value(&page);
        println!("nodes {n}:");
        let (mut patch_ms, mut eq_ms, mut page_ms, mut small_ms, mut steady_ms) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut serial = 0usize;
        for _ in 0..runs {
            serial += 1;
            // A payload of 100 properties on existing nodes.
            let small: serde_json::Map<String, Value> = (0..100)
                .map(|i| {
                    (
                        format!("n{}", (serial * 100 + i) % n),
                        json!({"uid": (serial * 100 + i) as i64}),
                    )
                })
                .collect();
            let t = Instant::now();
            let a = s.run_value(&json!({"op": "payload", "set": {"nodes": small}, "scene": false}));
            small_ms.push(t.elapsed().as_secs_f64() * 1e3);
            assert_eq!(a["ok"], true, "{a}");
            // The same again, with no patch in between.
            let again: serde_json::Map<String, Value> = (0..100)
                .map(|i| {
                    (
                        format!("n{}", (serial * 100 + i + 50) % n),
                        json!({"uid": (serial * 100 + i) as i64 + 7}),
                    )
                })
                .collect();
            let t = Instant::now();
            let a = s.run_value(&json!({"op": "payload", "set": {"nodes": again}, "scene": false}));
            steady_ms.push(t.elapsed().as_secs_f64() * 1e3);
            assert_eq!(a["ok"], true, "{a}");
            // A patch: one node added, one kind changed.
            let patch = json!({"nodes": [{"id": format!("p{serial}"), "kind": "kind1", "label": "added",
                "parentId": "c1"}], "changeNodes": [{"id": format!("n{serial}"), "kind": "kind2"}]});
            let t = Instant::now();
            let a = s.run_value(&json!({"op": "patch", "patch": patch, "scene": false}));
            patch_ms.push(t.elapsed().as_secs_f64() * 1e3);
            assert_eq!(a["ok"], true, "{a}");
            let t = Instant::now();
            assert_eq!(s.run_value(&eq)["ok"], true);
            eq_ms.push(t.elapsed().as_secs_f64() * 1e3);
            let t = Instant::now();
            assert_eq!(s.run_value(&page)["ok"], true);
            page_ms.push(t.elapsed().as_secs_f64() * 1e3);
        }
        println!(
            "  payload of 100 values p50 {:.2} ms (the first after a patch), the next with no patch between {:.2} ms; patch p50 {:.2} ms; then first equality query p50 {:.2} ms, first ORDER BY page p50 {:.2} ms",
            p50(small_ms), p50(steady_ms), p50(patch_ms), p50(eq_ms), p50(page_ms)
        );
    }
}

/// #262 step 3: cost of a small `patch` on a resident session, without a query index (nothing queries). Ignored by default:
/// `PB_SIZES=200000,1000000 PB_RUNS=5 PB_MODE=immediate,onDemand cargo test --release -p arqlet-runtime --features query --test all patch_cost_bench -- --ignored --nocapture`.
/// The graph and the patches are those of `query_patch_bench` (k new nodes with one edge each, kinds of k nodes changed);
/// `PB_MODE=onDemand` defers the layout (#297), so only the graph work stays. p50 over `PB_RUNS` in ms; a fingerprint of the
/// source graph's size after the runs is printed so a run can be compared with another revision.
#[test]
#[ignore]
fn patch_cost_bench() {
    let sizes: Vec<usize> = std::env::var("PB_SIZES")
        .unwrap_or_else(|_| "50000".into())
        .split(',')
        .map(|s| s.trim().parse().unwrap())
        .collect();
    let runs: usize = std::env::var("PB_RUNS")
        .ok()
        .and_then(|r| r.parse().ok())
        .unwrap_or(5);
    let modes: Vec<String> = std::env::var("PB_MODE")
        .unwrap_or_else(|_| "immediate,onDemand".into())
        .split(',')
        .map(|s| s.trim().to_string())
        .collect();
    for n in sizes {
        let g = graph(n);
        for mode in &modes {
            let mut s = EngineSession::new();
            let t = Instant::now();
            let a = s.run_value(&json!({"op": "import", "graph": g.clone(), "limit": 1000,
                "options": {"levelOfDetail": {"depth": 0}}, "scene": false}));
            assert_eq!(a["ok"], true, "{a}");
            println!(
                "nodes {n} {mode}: import {:.0} ms",
                t.elapsed().as_secs_f64() * 1e3
            );
            let a = s.run_value(&json!({"op": "layoutMode", "mode": mode}));
            assert_eq!(a["ok"], true, "{a}");
            let mut rng = SEED + 2;
            let mut serial = 0usize;
            for k in [1usize, 100, 1000] {
                let mut times = Vec::new();
                for _ in 0..runs {
                    let new_nodes: Vec<Value> = (0..k)
                        .map(|_| {
                            serial += 1;
                            json!({"id": format!("p{serial}"), "kind": format!("kind{}", serial % KINDS),
                                "label": "added", "parentId": format!("c{}", serial % KINDS)})
                        })
                        .collect();
                    let new_edges: Vec<Value> = new_nodes
                        .iter()
                        .map(|node| {
                            let b = next(&mut rng) as usize % n;
                            json!({"id": format!("q{}", node["id"].as_str().unwrap()), "kind": "calls",
                                "source": node["id"], "target": format!("n{b}")})
                        })
                        .collect();
                    let mut seen = std::collections::BTreeSet::new();
                    let changes: Vec<Value> = (0..k)
                        .map(|_| (next(&mut rng) as usize % n, next(&mut rng) as usize % KINDS))
                        .filter(|(i, _)| seen.insert(*i))
                        .map(|(i, kind)| json!({"id": format!("n{i}"), "kind": format!("kind{kind}")}))
                        .collect();
                    let t = Instant::now();
                    let a = s.run_value(&json!({"op": "patch", "scene": false,
                        "patch": {"nodes": new_nodes, "edges": new_edges, "changeNodes": changes}}));
                    times.push(t.elapsed().as_secs_f64() * 1e3);
                    assert_eq!(a["ok"], true, "{a}");
                }
                println!(
                    "  patch of {k:4}: p50 {:8.2} ms  (runs {:?})",
                    p50(times.clone()),
                    times.iter().map(|x| x.round()).collect::<Vec<_>>()
                );
            }
            if mode == "onDemand" {
                let t = Instant::now();
                let a = s.run_value(&json!({"op": "layout", "scene": false}));
                println!(
                    "  layout now (all pending): {:.0} ms ok={}",
                    t.elapsed().as_secs_f64() * 1e3,
                    a["ok"]
                );
            }
        }
    }
}

/// #344: the first query after a patch that leaves the content alone, with the property indexes carried over it (or, on a
/// revision before the change, made again): a point equality, an ORDER BY page and a range filter, all on indexes the session
/// held before the patch. `QS_SIZES=200000,1000000 QS_RUNS=5 cargo test --release -p arqlet-runtime --features query --test all query_store_bench::query_carry_bench -- --ignored --nocapture --exact --test-threads=1`.
/// A patch adds one node and changes one kind (`add`), or also removes one node (`remove`).
#[test]
#[ignore]
fn query_carry_bench() {
    let sizes: Vec<usize> = std::env::var("QS_SIZES")
        .unwrap_or_else(|_| "200000".into())
        .split(',')
        .map(|s| s.trim().parse().unwrap())
        .collect();
    let runs: usize = std::env::var("QS_RUNS")
        .ok()
        .and_then(|r| r.parse().ok())
        .unwrap_or(5);
    for n in sizes {
        let mut s = EngineSession::new();
        let a = s.run_value(&json!({"op": "import", "graph": graph(n), "limit": 1000,
            "options": {"levelOfDetail": {"depth": 0}}, "scene": false}));
        assert_eq!(a["ok"], true, "{a}");
        let mut rng = SEED + 1;
        for chunk in (0..n).collect::<Vec<_>>().chunks(10_000) {
            let nodes: serde_json::Map<String, Value> = chunk
                .iter()
                .map(|&i| (format!("n{i}"), properties(i, &mut rng)))
                .collect();
            let text =
                json!({"op": "payload", "set": {"nodes": nodes}, "scene": false}).to_string();
            let a = s.run(&text);
            assert!(a.contains("\"ok\":true"), "{a}");
        }
        let queries = [
            (
                "equality uid",
                format!("MATCH (n {{uid: {}}}) RETURN n.id", n / 2),
            ),
            (
                "ORDER BY name page",
                "MATCH (n) WHERE n.name IS NOT NULL RETURN n.id ORDER BY n.name SKIP 5000 LIMIT 50"
                    .into(),
            ),
            (
                "range loc > 4990 count",
                "MATCH (n) WHERE n.loc > 4990 RETURN count(n)".into(),
            ),
        ];
        println!("nodes {n}:");
        let mut serial = 0usize;
        for mode in ["add", "remove"] {
            let mut patch_ms = Vec::new();
            let mut first: Vec<Vec<f64>> = vec![Vec::new(); queries.len()];
            for _ in 0..runs {
                for (_, q) in &queries {
                    assert_eq!(s.run_value(&json!({"op": "query", "query": q}))["ok"], true);
                }
                serial += 1;
                let mut patch = json!({"nodes": [{"id": format!("p{serial}"), "kind": "kind1", "label": "added",
                    "parentId": "c1"}], "changeNodes": [{"id": format!("n{}", serial + 3), "kind": "kind2"}]});
                if mode == "remove" {
                    patch["removeNodes"] = json!([format!("n{}", n - serial)]);
                }
                let t = Instant::now();
                let a = s.run_value(&json!({"op": "patch", "patch": patch, "scene": false}));
                patch_ms.push(t.elapsed().as_secs_f64() * 1e3);
                assert_eq!(a["ok"], true, "{a}");
                for (k, (_, q)) in queries.iter().enumerate() {
                    let t = Instant::now();
                    assert_eq!(s.run_value(&json!({"op": "query", "query": q}))["ok"], true);
                    first[k].push(t.elapsed().as_secs_f64() * 1e3);
                }
            }
            print!(
                "  patch ({mode}) p50 {:.2} ms; first query after it, p50:",
                p50(patch_ms)
            );
            for (k, (name, _)) in queries.iter().enumerate() {
                print!(" {name} {:.2} ms;", p50(first[k].clone()));
            }
            println!();
        }
        println!("  stats {:?}", s.query_index_stats());
    }
}

/// #314: traversal queries on a resident session, before and after the executor reads the index's CSR in place. The graph of
/// `graph(n)` plus a hub (`n0`, 5 000 more edges, half out and half in). Ignored; run it with
/// `QS_SIZES=100000,200000 QS_RUNS=7 cargo test --release -p arqlet-runtime --features query --test all query_store_bench::query_traversal_bench -- --ignored --nocapture --exact --test-threads=1`.
/// Prints the p50 in ms and the answer rows (the same before and after a change that must keep answers).
#[test]
#[ignore]
fn query_traversal_bench() {
    let sizes: Vec<usize> = std::env::var("QS_SIZES")
        .unwrap_or_else(|_| "100000,200000".into())
        .split(',')
        .map(|s| s.trim().parse().unwrap())
        .collect();
    let runs: usize = std::env::var("QS_RUNS")
        .ok()
        .and_then(|r| r.parse().ok())
        .unwrap_or(7);
    for n in sizes {
        let mut g = graph(n);
        let mut rng = SEED + 7;
        for h in 0..5000 {
            let a = next(&mut rng) as usize % n;
            let (s, t) = if h % 2 == 0 {
                ("n0".to_string(), format!("n{a}"))
            } else {
                (format!("n{a}"), "n0".to_string())
            };
            g["edges"]
                .as_array_mut()
                .unwrap()
                .push(json!({"id": format!("h{h}"),
                "kind": if h % 3 == 0 {"uses"} else {"calls"}, "source": s, "target": t}));
        }
        let mut s = EngineSession::new();
        let a = s.run_value(&json!({"op": "import", "graph": g, "limit": 1000,
            "options": {"levelOfDetail": {"depth": 0}}, "scene": false}));
        assert_eq!(a["ok"], true, "{a}");
        let queries: [(&str, String); 10] = [
            (
                "anchored 1 hop",
                format!("MATCH (a {{id: 'n{}'}})-[]-(b) RETURN count(b)", n / 3),
            ),
            (
                "hub 1 hop typed out",
                "MATCH (a {id: 'n0'})-[:calls]->(b) RETURN count(b)".into(),
            ),
            (
                "hub 2 hops",
                "MATCH (a {id: 'n0'})-[]->(b)-[]->(c) RETURN count(c)".into(),
            ),
            (
                "hub undirected 2 hops",
                "MATCH (a {id: 'n0'})-[]-(b)-[]-(c) RETURN count(DISTINCT c)".into(),
            ),
            (
                "all edges, count",
                "MATCH (a)-[]->(b) RETURN count(*)".into(),
            ),
            (
                "all edges undirected, count",
                "MATCH (a)-[]-(b) RETURN count(*)".into(),
            ),
            (
                "typed 2-hop over all nodes",
                "MATCH (a)-[:calls]->(b)-[:uses]->(c) RETURN count(*)".into(),
            ),
            (
                "typed *1..3 anchored",
                format!(
                    "MATCH (a {{id: 'n{}'}})-[:calls*1..3]->(b) RETURN count(DISTINCT b)",
                    n / 3
                ),
            ),
            (
                "undirected *1..4 reach",
                "MATCH (a {id: 'n7'})-[*1..4]-(b) RETURN count(DISTINCT b)".into(),
            ),
            (
                "shortest path",
                format!(
                    "MATCH p = shortestPath((a {{id: 'n1'}})-[*]-(b {{id: 'n{}'}})) RETURN length(p)",
                    n / 2
                ),
            ),
        ];
        println!("nodes {n}:");
        // `QS_ONLY=text` runs the queries whose name contains the text (one process per query, for instruction counts).
        let only = std::env::var("QS_ONLY").unwrap_or_default();
        for (name, q) in queries {
            if !name.contains(&only) {
                continue;
            }
            let request = json!({"op": "query", "query": q});
            let warm = s.run_value(&request);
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
                "  {name:32} p50 {:9.2} ms   rows {} {}",
                p50(times),
                warm["rowCount"],
                warm["rows"]
            );
        }
    }
}
