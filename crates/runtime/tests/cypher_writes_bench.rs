//! Measurements for the Cypher-writes spike (ADR 0039 draft). Ignored by default:
//! `CW_SIZES=10000,100000 CW_RUNS=7 cargo test --release -p arqlet-runtime --features query --test all cypher_writes_bench -- --ignored --nocapture --test-threads=1`
//!
//! Synthetic graph (seed `SEED`): ten modules, the rest leaves spread over ten kinds, 2.2 edges per leaf (the graph of
//! `query_store_bench`); every node has `uid` and `name`. Times are p50 over `CW_RUNS` runs, in ms.
#![cfg(feature = "query")]
use arqlet_model::Graph;
use arqlet_query_model::{ModelIndex, Payload};
use arqlet_runtime::engine_session::EngineSession;
use arqlet_runtime::shared_views::SharedViewStore;
use serde_json::{json, Value};
use std::time::Instant;

const SEED: u64 = 288;
const KINDS: usize = 10;

fn next(state: &mut u64) -> u64 {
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

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

fn load_properties(s: &mut EngineSession, n: usize) {
    for chunk in (0..n).collect::<Vec<_>>().chunks(10_000) {
        let nodes: serde_json::Map<String, Value> = chunk
            .iter()
            .map(|&i| {
                (
                    format!("n{i}"),
                    json!({"uid": i as i64, "name": format!("name{}", (i * 7919) % n)}),
                )
            })
            .collect();
        let a =
            s.run(&json!({"op": "payload", "set": {"nodes": nodes}, "scene": false}).to_string());
        assert!(a.contains("\"ok\":true"), "{a}");
    }
}

fn run_probe(s: &mut EngineSession, q: &str) -> f64 {
    let t = Instant::now();
    let a = s.run_value(&json!({"op": "query", "query": q}));
    assert_eq!(a["ok"], true, "{a}");
    ms(t)
}

#[test]
#[ignore]
fn cypher_writes_bench() {
    let sizes: Vec<usize> = std::env::var("CW_SIZES")
        .unwrap_or_else(|_| "10000,100000".into())
        .split(',')
        .map(|s| s.trim().parse().unwrap())
        .collect();
    let runs: usize = std::env::var("CW_RUNS")
        .ok()
        .and_then(|r| r.parse().ok())
        .unwrap_or(7);
    for n in sizes {
        println!("== nodes {n}, edges {} ==", n * 22 / 10);
        let g = graph(n);
        let model: Graph = serde_json::from_value(g.clone()).unwrap();
        let empty = Payload::default();

        // 1. What the prototype costs to describe a change: standalone (it builds the structural index per call) and over a
        // kept index (as a session holds it).
        let t = Instant::now();
        let index = ModelIndex::new(&model);
        println!("model index build (once): {:.1} ms", ms(t));
        let describe: [(&str, &str); 3] = [
            (
                "create node+edge",
                "MATCH (a {id: 'n7'}) CREATE (:kind1 {id: $id, label: 'x', parentId: 'c1', uid: 5})-[:calls]->(a)",
            ),
            ("set 1 property", "MATCH (n {id: 'n7'}) SET n.rank = $rank"),
            ("detach delete 1 node", "MATCH (n {id: $id}) DETACH DELETE n"),
        ];
        for (name, q) in describe {
            let req = |k: usize| {
                let params = match name {
                    "create node+edge" => json!({"id": format!("x{k}")}),
                    "set 1 property" => json!({"rank": k as i64}),
                    _ => json!({"id": format!("n{}", 11 + k * 10)}),
                };
                json!({"query": q, "params": params, "idPrefix": format!("w{k}")})
            };
            let standalone: Vec<f64> = (0..runs)
                .map(|k| {
                    let t = Instant::now();
                    let a = arqlet_query_json::write(&model, &empty, &req(k)).unwrap();
                    assert_eq!(a["applied"], false);
                    ms(t)
                })
                .collect();
            let kept: Vec<f64> = (0..runs)
                .map(|k| {
                    let t = Instant::now();
                    arqlet_query_json::write_indexed(&model, &index, 0, &empty, &req(k)).unwrap();
                    ms(t)
                })
                .collect();
            println!(
                "  describe `{name}`: standalone p50 {:.2} ms, over a kept index p50 {:.2} ms",
                p50(standalone),
                p50(kept)
            );
        }

        // 2. Apply, then the first query after it (cold) against the same query again (warm), with the indexes carried over
        // the change and with them dropped before it (what a session did before the carry-over).
        let mut s = EngineSession::new();
        let a = s.run_value(&json!({"op": "import", "graph": g.clone(), "limit": 1000,
            "options": {"levelOfDetail": {"depth": 0}}, "scene": false}));
        assert_eq!(a["ok"], true, "{a}");
        load_properties(&mut s, n);
        let probes: [(&str, String); 3] = [
            (
                "id seek + 1 hop",
                "MATCH (a {id: 'n7'})-[]-(b) RETURN count(b)".into(),
            ),
            (
                "equality on uid",
                format!("MATCH (n {{uid: {}}}) RETURN n.id", n / 2),
            ),
            (
                "ORDER BY name page",
                "MATCH (n) WHERE n.name IS NOT NULL RETURN n.id ORDER BY n.name SKIP 500 LIMIT 50"
                    .into(),
            ),
        ];
        for (_, q) in &probes {
            run_probe(&mut s, q);
        }
        let mut serial = 0usize;
        for (kind, mode) in [
            ("create node+edge (patch+payload)", "create"),
            ("set 1 property (payload only)", "set"),
            ("set 1 label (patch changeNodes)", "label"),
            ("detach delete 1 node (patch)", "delete"),
        ] {
            for carry in [true, false] {
                let mut apply_ms = Vec::new();
                let mut cold: Vec<Vec<f64>> = vec![Vec::new(); probes.len()];
                let mut warm: Vec<Vec<f64>> = vec![Vec::new(); probes.len()];
                for _ in 0..runs {
                    serial += 1;
                    for (_, q) in &probes {
                        run_probe(&mut s, q);
                    }
                    let change = match mode {
                        "create" => {
                            json!({"patch": {"nodes": [{"id": format!("x{serial}"), "kind": "kind1", "label": "x", "parentId": "c1"}],
                            "edges": [{"id": format!("xe{serial}"), "kind": "calls", "source": format!("x{serial}"), "target": "n7"}]},
                            "payload": {"set": {"nodes": {format!("x{serial}"): {"uid": 5}}}}})
                        }
                        "set" => {
                            json!({"payload": {"set": {"nodes": {"n7": {"rank": serial as i64}}}}})
                        }
                        "label" => {
                            json!({"patch": {"changeNodes": [{"id": "n7", "label": format!("l{serial}")}]}})
                        }
                        _ => json!({"patch": {"removeNodes": [format!("n{}", n - 1 - serial)]}}),
                    };
                    if !carry {
                        // An unknown operation drops the kept query structures.
                        let _ = s.run_value(&json!({"op": "dropQueryStore"}));
                    }
                    let mut request = json!({"op": "change", "scene": false});
                    for part in ["patch", "payload"] {
                        if let Some(p) = change.get(part) {
                            request[part] = p.clone();
                        }
                    }
                    let t = Instant::now();
                    let a = s.run_value(&request);
                    apply_ms.push(ms(t));
                    assert_eq!(a["ok"], true, "{a}");
                    for (k, (_, q)) in probes.iter().enumerate() {
                        cold[k].push(run_probe(&mut s, q));
                        warm[k].push(run_probe(&mut s, q));
                    }
                }
                print!(
                    "  {kind:34} {}: apply p50 {:8.2} ms; cold/warm query p50:",
                    if carry { "carried" } else { "dropped" },
                    p50(apply_ms)
                );
                for (k, (name, _)) in probes.iter().enumerate() {
                    print!(
                        " {name} {:.2}/{:.2} ms;",
                        p50(cold[k].clone()),
                        p50(warm[k].clone())
                    );
                }
                println!();
            }
        }
        println!("  index stats {:?}", s.query_index_stats());
        drop(s);

        // 3. Views catching up. The shared store's views are built again on a graph change (`caughtUp.rebuilt`); a session
        // that holds one bounded view patches it in place.
        let store = SharedViewStore::default();
        let t = Instant::now();
        let opened = parse(&store.open_source(&json!({"graph": g.clone()}).to_string()));
        let source = opened["source"].as_u64().unwrap();
        println!("source open (whole graph) {:.0} ms", ms(t));
        let mut views = Vec::new();
        let mut open_ms = Vec::new();
        for l in [200usize, 300, 400, 500] {
            let t = Instant::now();
            let v =
                parse(&store.open_view(source, &json!({"limit": l, "scene": false}).to_string()));
            assert_eq!(v["ok"], true, "{v}");
            open_ms.push(ms(t));
            views.push(v["view"].as_u64().unwrap());
        }
        println!(
            "  open a view (the redraw), limits 200/300/400/500: {:.0}/{:.0}/{:.0}/{:.0} ms",
            open_ms[0], open_ms[1], open_ms[2], open_ms[3]
        );
        for (kind, mode) in [
            ("create node+edge", "create"),
            ("set 1 property (content only)", "set"),
        ] {
            let (mut write_ms, mut one, mut more, mut rebuilt) =
                (Vec::new(), Vec::new(), Vec::new(), Vec::new());
            for _ in 0..runs.min(5) {
                serial += 1;
                let body = match mode {
                    "create" => json!({"op": "patch", "scene": false, "patch":
                        {"nodes": [{"id": format!("v{serial}"), "kind": "kind1", "label": "x", "parentId": "c1"}],
                         "edges": [{"id": format!("ve{serial}"), "kind": "calls", "source": format!("v{serial}"), "target": "n7"}]}}),
                    _ => {
                        json!({"op": "payload", "scene": false, "set": {"nodes": {"n7": {"rank": serial as i64}}}})
                    }
                };
                let t = Instant::now();
                let w = parse(&store.source_run(source, &body.to_string()));
                write_ms.push(ms(t));
                assert_eq!(w["ok"], true, "{w}");
                let t = Instant::now();
                let a = parse(&store.view_run(views[0], &json!({"op": "descriptor"}).to_string()));
                one.push(ms(t));
                assert_eq!(a["ok"], true, "{a}");
                rebuilt.push(a["caughtUp"]["rebuilt"].as_bool().unwrap_or(false));
                let t = Instant::now();
                for v in &views[1..] {
                    let a = parse(&store.view_run(*v, &json!({"op": "descriptor"}).to_string()));
                    assert_eq!(a["ok"], true, "{a}");
                }
                more.push(ms(t));
            }
            println!(
                "  {kind:30} source write p50 {:.1} ms; first view catches up p50 {:.1} ms (rebuilt: {:?}); three more views together p50 {:.1} ms",
                p50(write_ms),
                p50(one),
                rebuilt,
                p50(more)
            );
        }
        // The in-place patch of one bounded view (a session with the same view), against the redraw from scratch (the import).
        let mut v = EngineSession::new();
        let t = Instant::now();
        let a =
            v.run_value(&json!({"op": "import", "graph": g.clone(), "limit": 400, "scene": false}));
        assert_eq!(a["ok"], true, "{a}");
        println!(
            "  session import with a view of limit 400 (from scratch, includes reading the whole graph): {:.0} ms",
            ms(t)
        );
        let mut patch_ms = Vec::new();
        for _ in 0..runs.min(5) {
            serial += 1;
            let t = Instant::now();
            let a = v.run_value(&json!({"op": "patch", "scene": false, "patch":
                {"nodes": [{"id": format!("y{serial}"), "kind": "kind1", "label": "x", "parentId": "c1"}],
                 "edges": [{"id": format!("ye{serial}"), "kind": "calls", "source": format!("y{serial}"), "target": "n7"}]}}));
            patch_ms.push(ms(t));
            assert_eq!(a["ok"], true, "{a}");
        }
        println!(
            "  patch of that view in place (layout immediate, no scene answer): p50 {:.1} ms",
            p50(patch_ms)
        );
    }
}
