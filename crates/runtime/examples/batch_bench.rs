//! Measurement driver for the batch writer (#493, ADR 0041 section 6, MVP; provisional, measures only).
//!
//!   cargo run --release -p arqlet-runtime --example batch_bench [--features query] -- SIZE [PIPELINES] [BULK]
//!
//! SIZE: nodes of the synthetic graph (`100000`, `1000000`). PIPELINES: comma list of pipeline sizes in writes (default
//! `1000,10000`). BULK: comma list of entity counts of the bulk property patch (default `10000,100000`).
//! Environment: `SAMPLES` (writes one by one per kind, default 200; deletes use a tenth), `CAP_S` (stop one-by-one sampling of a
//! kind after this many seconds, default 120), `FULL_ONE_BY_ONE=1` (also run the whole first pipeline one by one on a second
//! session and compare the two graphs by digest).
//!
//! The graph is that of `tests/cypher_writes_bench.rs` (seed `SEED`): ten modules, the rest leaves of ten kinds under them, 2.2
//! edges per leaf, every node with `uid` and `name` in the content; imported with `limit 1000` and `levelOfDetail depth 0` (the
//! bounded import: the source graph is the session's `fullGraph`). One JSON line per measure on stdout.
use arqlet_model::{Graph, LayoutOptions, LevelOfDetail};
use arqlet_runtime::engine_session::EngineSession;
use arqlet_runtime::shared_sessions::SharedSessionStore;
use serde_json::{json, Value};
use std::time::Instant;

const SEED: u64 = 493;
const KINDS: usize = 10;

/// The session of the measurement: alone, or inside a `SharedSessionStore` (`SHARED=1`, ADR 0041 (a): the request goes through the
/// store's `run`, so a batch write is a non-write request of a shared session and a commit publishes the new revision).
enum Host {
    Plain(EngineSession),
    Shared(SharedSessionStore, u64),
}

impl Host {
    fn new(session: EngineSession) -> Host {
        if std::env::var_os("SHARED").is_none() {
            return Host::Plain(session);
        }
        let store = SharedSessionStore::default();
        let id = store.open();
        store
            .with_session(id, |slot| *slot = session)
            .expect("session");
        Host::Shared(store, id)
    }

    fn run_value(&mut self, request: &Value) -> Value {
        match self {
            Host::Plain(s) => s.run_value(request),
            Host::Shared(store, id) => {
                serde_json::from_str(&store.run(*id, &request.to_string())).expect("answer")
            }
        }
    }

    fn digest(&mut self) -> String {
        let digest = |s: &mut EngineSession| {
            arqlet_model::source_digest(s.snapshot().unwrap().whole_graph())
        };
        match self {
            Host::Plain(s) => digest(s),
            Host::Shared(store, id) => store.with_session(*id, digest).expect("session").0,
        }
    }
}

fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

fn round(x: f64) -> f64 {
    (x * 1000.).round() / 1000.
}

fn graph_text(n: usize) -> String {
    let mut rng = SEED;
    let mut out = String::with_capacity(n * 140 + n * 22 / 10 * 110);
    out.push_str("{\"nodes\":[");
    for k in 0..KINDS {
        if k > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{{\"id\":\"c{k}\",\"kind\":\"module\",\"label\":\"module {k}\"}}"
        ));
    }
    for i in 0..n {
        let k = i % KINDS;
        out.push_str(&format!(
            ",{{\"id\":\"n{i}\",\"kind\":\"kind{k}\",\"label\":\"node {i}\",\"parentId\":\"c{k}\"}}"
        ));
    }
    out.push_str("],\"edges\":[");
    for e in 0..n * 22 / 10 {
        let a = next(&mut rng) as usize % n;
        let b = next(&mut rng) as usize % n;
        if e > 0 {
            out.push(',');
        }
        out.push_str(&format!(
            "{{\"id\":\"e{e}\",\"kind\":\"{}\",\"source\":\"n{a}\",\"target\":\"n{b}\"}}",
            if e % 3 == 0 { "uses" } else { "calls" }
        ));
    }
    out.push_str("]}");
    out
}

fn setup(n: usize) -> EngineSession {
    let t = Instant::now();
    let text = graph_text(n);
    let gen_ms = ms(t);
    let t = Instant::now();
    let graph: Graph = serde_json::from_str(&text).expect("graph");
    drop(text);
    let parse_ms = ms(t);
    let options = LayoutOptions {
        level_of_detail: Some(LevelOfDetail {
            depth: Some(0),
            ..LevelOfDetail::default()
        }),
        ..LayoutOptions::default()
    };
    let t = Instant::now();
    let snapshot = arqlet_runtime::import_graph_with(graph, 1000, &options).expect("import");
    let import_ms = ms(t);
    let mut s = EngineSession::new();
    s.load(snapshot);
    let t = Instant::now();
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
        let a = s.run_value(&json!({"op": "payload", "set": {"nodes": nodes}, "scene": false}));
        assert_eq!(a["ok"], true, "{a}");
    }
    println!(
        "{}",
        json!({"size": n, "measure": "setup", "generateMs": round(gen_ms), "parseMs": round(parse_ms),
            "importMs": round(import_ms), "propertiesMs": round(ms(t))})
    );
    s
}

fn edges(n: usize) -> usize {
    n * 22 / 10
}

/// The write of kind `kind` number `i` (a `batch write` body, also what `patch` / `payload` take), ids made from `tag`.
/// Delete targets use even edge numbers when `odd` is false and odd ones when it is true, so two runs never meet.
fn body(kind: &str, i: usize, n: usize, tag: &str, odd: bool) -> Value {
    let a = (i * 7919 + 13) % n;
    let b = (i * 104_729 + 7) % n;
    match kind {
        "add_node" => json!({"patch": {"nodes": [{"id": format!("{tag}x{i}"), "kind": "kind1",
            "label": "x", "parentId": format!("c{}", i % KINDS)}]}}),
        "add_node_payload" => {
            json!({"patch": {"nodes": [{"id": format!("{tag}x{i}"), "kind": "kind1",
            "label": "x", "parentId": format!("c{}", i % KINDS)}]},
            "payload": {"nodes": {format!("{tag}x{i}"): {"uid": i as i64, "hash": format!("{:016x}", i * 2_654_435_761)}}}})
        }
        "add_edge" => json!({"patch": {"edges": [{"id": format!("{tag}e{i}"), "kind": "calls",
            "source": format!("n{a}"), "target": format!("n{b}")}]}}),
        "set_property" => json!({"payload": {"nodes": {format!("n{a}"): {"rank": i as i64}}}}),
        "delete_edge" => {
            let half = edges(n) / 2;
            let e = 2 * ((i * 97) % half) + usize::from(odd);
            json!({"patch": {"removeEdges": [format!("e{e}")]}})
        }
        "relabel" => {
            json!({"patch": {"changeNodes": [{"id": format!("n{a}"), "label": format!("l{i}")}]}})
        }
        _ => unreachable!(),
    }
}

fn batch_request(mut b: Value) -> Value {
    b["op"] = json!("batch");
    b["action"] = json!("write");
    b
}

/// The same write as a request of today.
fn one_by_one_request(kind: &str, b: &Value) -> Value {
    match kind {
        "set_property" => {
            let mut nodes = serde_json::Map::new();
            for (id, p) in b["payload"]["nodes"].as_object().unwrap() {
                nodes.insert(id.clone(), p.clone());
            }
            json!({"op": "payload", "set": {"nodes": nodes}, "scene": false})
        }
        "add_node_payload" => {
            json!({"op": "change", "patch": b["patch"], "payload": {"set": b["payload"]["nodes"].as_object().map(|n| json!({"nodes": n})).unwrap()}, "scene": false})
        }
        _ => json!({"op": "patch", "patch": b["patch"], "scene": false}),
    }
}

fn line(size: usize, measure: &str, kind: &str, count: usize, total_ms: f64) {
    println!(
        "{}",
        json!({"size": size, "measure": measure, "kind": kind, "writes": count, "totalMs": round(total_ms),
            "perWriteUs": round(total_ms * 1000. / count.max(1) as f64)})
    );
}

fn ok(a: Value) -> Value {
    assert_eq!(a["ok"], true, "{a}");
    a
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let n: usize = args.first().expect("SIZE").parse().unwrap();
    let list = |i: usize, default: &str| -> Vec<usize> {
        args.get(i)
            .map_or(default, String::as_str)
            .split(',')
            .map(|x| x.parse().unwrap())
            .collect()
    };
    let pipelines = list(1, "1000,10000");
    let bulks = list(2, "10000,100000");
    let samples: usize = std::env::var("SAMPLES")
        .ok()
        .and_then(|x| x.parse().ok())
        .unwrap_or(200);
    let cap_s: f64 = std::env::var("CAP_S")
        .ok()
        .and_then(|x| x.parse().ok())
        .unwrap_or(120.);
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now);
    arqlet_model::clock::install(|| START.get().unwrap().elapsed().as_secs_f64() * 1e3);
    println!(
        "{}",
        json!({"measure": "environment", "size": n, "seed": SEED, "samples": samples, "pipelines": pipelines, "bulks": bulks})
    );
    let mut s = Host::new(setup(n));

    // 1. The cost of one write inside a batch, by kind (the batch is aborted: nothing is committed).
    let per_kind = 10_000;
    for kind in ["add_node", "add_edge", "set_property", "delete_edge"] {
        let requests: Vec<Value> = (0..per_kind)
            .map(|i| batch_request(body(kind, i, n, "b", false)))
            .collect();
        let t = Instant::now();
        ok(s.run_value(&json!({"op": "batch", "action": "begin"})));
        let begin_ms = ms(t);
        let t = Instant::now();
        for r in &requests {
            let a = s.run_value(r);
            assert_eq!(a["ok"], true, "{a}");
        }
        let total = ms(t);
        let t = Instant::now();
        ok(s.run_value(&json!({"op": "batch", "action": "abort"})));
        line(n, "batch_write", kind, per_kind, total);
        println!(
            "{}",
            json!({"size": n, "measure": "batch_begin_abort", "kind": kind, "beginMs": round(begin_ms), "abortMs": round(ms(t))})
        );
    }

    // 2. The pipelines: a mix of writes in one batch, then one commit.
    let mix = |i: usize| match i % 10 {
        0..=2 => "add_node_payload",
        3 | 4 => "add_edge",
        5..=7 => "set_property",
        8 => "delete_edge",
        _ => "relabel",
    };
    for (pi, &count) in pipelines.iter().enumerate() {
        let tag = format!("p{pi}");
        // Another range of numbers for each pipeline, so that the edges they delete are not the same.
        let shift = pi * 20_000;
        let writes: Vec<Value> = (0..count)
            .map(|i| body(mix(i), i + shift, n, &tag, false))
            .collect();
        let requests: Vec<Value> = writes.iter().cloned().map(batch_request).collect();
        let before = ok(s.run_value(&json!({"op": "export", "omitSource": true})))["snapshot"]
            ["revision"]
            .clone();
        ok(s.run_value(&json!({"op": "batch", "action": "begin"})));
        let t = Instant::now();
        for r in &requests {
            let a = s.run_value(r);
            assert_eq!(a["ok"], true, "{a}");
        }
        let write_ms = ms(t);
        let t = Instant::now();
        let a = ok(s.run_value(
            &json!({"op": "batch", "action": "commit", "scene": false, "timings": true}),
        ));
        let commit_ms = ms(t);
        let t = Instant::now();
        let net_text = a["batch"]["net"].to_string();
        let serialise_ms = ms(t);
        println!(
            "{}",
            json!({"size": n, "measure": "pipeline", "writes": count, "writeLoopMs": round(write_ms),
                "perWriteUs": round(write_ms * 1000. / count as f64), "commitMs": round(commit_ms),
                "phasesMs": {"net": a["timings"]["batchNet"], "change": a["timings"]["batchChange"]}, "netCounts": a["batch"]["net"]["counts"],
                "netBytes": net_text.len(), "netSerialiseMs": round(serialise_ms),
                "revisionBefore": before, "revisionAfter": a["batch"]["revision"],
                "phases": arqlet_runtime::patch::phases::take().iter().filter(|(_, t)| *t >= 2.).map(|(k, t)| format!("{k} {t:.1}")).collect::<Vec<_>>()})
        );
        if pi == 0 && std::env::var_os("FULL_ONE_BY_ONE").is_some() {
            // The same writes one by one on a second session built alike.
            let mut other = setup(n);
            let t = Instant::now();
            for (i, w) in writes.iter().enumerate() {
                let a = other.run_value(&one_by_one_request(mix(i), w));
                assert_eq!(a["ok"], true, "{a}");
            }
            let one_ms = ms(t);
            let (da, db) = (s.digest(), Host::Plain(other).digest());
            println!(
                "{}",
                json!({"size": n, "measure": "pipeline_one_by_one", "writes": count, "totalMs": round(one_ms),
                    "perWriteUs": round(one_ms * 1000. / count as f64), "sameGraph": da == db})
            );
        }
    }

    // 3. The bulk property patch: batch `properties`, `payload` rows and `payload` columns, each with keys of its own.
    for &k in &bulks {
        let k = k.min(n);
        let hash = |i: usize| format!("{:016x}", i as u64 * 2_654_435_761);
        let vec = |i: usize| json!([i as f64 * 0.5, i as f64 * 0.25, 1.5, -2.0]);
        let merge: serde_json::Map<String, Value> = (0..k)
            .map(|i| (format!("n{i}"), json!({"hashA": hash(i), "vecA": vec(i)})))
            .collect();
        let rows: serde_json::Map<String, Value> = (0..k)
            .map(|i| (format!("n{i}"), json!({"hashB": hash(i), "vecB": vec(i)})))
            .collect();
        let ids: Vec<String> = (0..k).map(|i| format!("n{i}")).collect();
        let columns = json!({"hashC": (0..k).map(hash).collect::<Vec<_>>(),
            "vecC": (0..k).map(vec).collect::<Vec<_>>()});
        let requests = [
            (
                "batch_properties",
                json!({"op": "batch", "action": "properties", "merge": {"nodes": merge}}),
            ),
            (
                "payload_rows",
                json!({"op": "payload", "set": {"nodes": rows}, "scene": false}),
            ),
            (
                "payload_columns",
                json!({"op": "payload", "set": {"nodes": {"ids": ids, "columns": columns}}, "scene": false}),
            ),
        ];
        for (name, r) in requests {
            let before = ok(s.run_value(&json!({"op": "export", "omitSource": true})))["snapshot"]
                ["revision"]
                .clone();
            let t = Instant::now();
            let a = ok(s.run_value(&r));
            let total = ms(t);
            let after = ok(s.run_value(&json!({"op": "export", "omitSource": true})))["snapshot"]
                ["revision"]
                .clone();
            println!(
                "{}",
                json!({"size": n, "measure": "bulk", "kind": name, "entities": k, "totalMs": round(total),
                    "perEntityUs": round(total * 1000. / k as f64), "snapshotRevisionMoved": before != after,
                    "contentRevision": a["contentRevision"]})
            );
        }
    }

    // 4. The same kinds of write one by one, as today.
    let kinds = [
        "add_node",
        "add_edge",
        "set_property",
        "delete_edge",
        "relabel",
    ];
    for kind in kinds {
        let count = if kind == "delete_edge" {
            (samples / 10).max(5)
        } else {
            samples
        };
        let started = Instant::now();
        let mut done = 0;
        let mut times = Vec::new();
        for i in 0..count {
            let b = body(kind, i, n, "o", true);
            let r = one_by_one_request(kind, &b);
            let t = Instant::now();
            let a = s.run_value(&r);
            let took = ms(t);
            assert_eq!(a["ok"], true, "{a}");
            times.push(took);
            done += 1;
            if started.elapsed().as_secs_f64() > cap_s {
                break;
            }
        }
        times.sort_by(|a, b| a.partial_cmp(b).unwrap());
        println!(
            "{}",
            json!({"size": n, "measure": "one_by_one", "route": if kind == "set_property" { "payload" } else { "patch" },
                "kind": kind, "writes": done, "meanMs": round(times.iter().sum::<f64>() / done as f64),
                "p50Ms": round(times[times.len() / 2]), "maxMs": round(*times.last().unwrap())})
        );
    }

    // 5. And through `queryWrite` (the Cypher text applied as a change).
    #[cfg(feature = "query")]
    {
        let queries = [
            (
                "add_node",
                "CREATE (:kind1 {id: $id, label: 'x', parentId: $p})",
            ),
            (
                "add_edge",
                "MATCH (a {id: $a}), (b {id: $b}) CREATE (a)-[:calls {id: $id}]->(b)",
            ),
            ("set_property", "MATCH (n {id: $id}) SET n.rank = $r"),
            ("delete_edge", "MATCH ()-[r {id: $id}]->() DELETE r"),
        ];
        let first = Instant::now();
        let a = s.run_value(&json!({"op": "queryWrite", "apply": true, "scene": false,
            "query": "CREATE (:kind1 {id: 'qwarm', label: 'x', parentId: 'c1'})"}));
        println!(
            "{}",
            json!({"size": n, "measure": "query_write_first", "ok": a["ok"], "ms": round(ms(first)), "error": a.get("error")})
        );
        for (kind, q) in queries {
            let count = if kind == "delete_edge" {
                (samples / 10).max(5)
            } else {
                samples
            };
            let started = Instant::now();
            let mut times = Vec::new();
            for i in 0..count {
                let a = (i * 7919 + 13) % n;
                let b = (i * 104_729 + 7) % n;
                let params = match kind {
                    "add_node" => json!({"id": format!("qx{i}"), "p": format!("c{}", i % KINDS)}),
                    "add_edge" => {
                        json!({"id": format!("qe{i}"), "a": format!("n{a}"), "b": format!("n{b}")})
                    }
                    "set_property" => json!({"id": format!("n{a}"), "r": i as i64}),
                    _ => {
                        let half = edges(n) / 2;
                        json!({"id": format!("e{}", 2 * ((i * 97 + 5000) % half) + 1)})
                    }
                };
                let r = json!({"op": "queryWrite", "apply": true, "scene": false, "query": q, "params": params,
                    "idPrefix": format!("qw{kind}{i}")});
                let t = Instant::now();
                let a = s.run_value(&r);
                times.push(ms(t));
                if a["ok"] != true {
                    println!(
                        "{}",
                        json!({"size": n, "measure": "query_write", "kind": kind, "error": a["error"]})
                    );
                    break;
                }
                if started.elapsed().as_secs_f64() > cap_s {
                    break;
                }
            }
            if !times.is_empty() {
                times.sort_by(|a, b| a.partial_cmp(b).unwrap());
                println!(
                    "{}",
                    json!({"size": n, "measure": "query_write", "kind": kind, "writes": times.len(),
                        "meanMs": round(times.iter().sum::<f64>() / times.len() as f64),
                        "p50Ms": round(times[times.len() / 2]), "maxMs": round(*times.last().unwrap())})
                );
            }
        }
    }
}
