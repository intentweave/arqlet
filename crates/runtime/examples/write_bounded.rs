//! Measurement driver for the write path of a bounded view (ADR 0041 step e, #487; provisional, measures only).
//!
//!   cargo run --release -p arqlet-runtime --example write_bounded [--features query] -- SIZE
//!
//! The graph and the bounded import are those of `batch_bench` (10 modules, SIZE leaves, 2.2 edges per leaf, `limit 1000`,
//! `levelOfDetail depth 0`; every node with `uid` and `name` in the content), so the session's source graph is the `fullGraph`.
//! Each kind of write is run `SAMPLES` times (default 30; `CAP_S` seconds per kind, default 60) as `patch`, `patch_defer`
//! (`layout: "defer"`), `change` and `queryWrite`, `scene: false`. `ONLY=route` or `ONLY=route.kind` runs one. One JSON line per
//! kind with the mean and median and the mean time of each phase the engine recorded (`arqlet_runtime::patch::phases`; nested
//! phases are inside their parents). `OUT_DIGEST=1` adds the digest of the source graph after all writes, to compare two builds.
use arqlet_model::{Graph, LayoutOptions, LevelOfDetail};
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Instant;

const SEED: u64 = 493;
const KINDS: usize = 10;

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
    // The plain bounded import (`limit 1000`, the selection is the first 1000 nodes and their containers); `DETAIL=1` makes it the
    // import of `batch_bench` (a level-of-detail view, which this size does not bound).
    let options = if std::env::var_os("DETAIL").is_some() {
        LayoutOptions {
            level_of_detail: Some(LevelOfDetail {
                depth: Some(0),
                ..LevelOfDetail::default()
            }),
            ..LayoutOptions::default()
        }
    } else {
        LayoutOptions::default()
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

/// The write of `kind` number `i` on `route`. The first 990 leaves are in the view (the import takes the first 1000 nodes).
fn request(kind: &str, route: &str, i: usize, n: usize) -> Value {
    let a = (i * 7919 + 13) % n;
    let b = (i * 104_729 + 7) % n;
    let (ia, ib) = (i % 990, (i * 31 + 5) % 990);
    let half = edges(n) / 2;
    let patch = match kind {
        "add_node" => {
            json!({"nodes": [{"id": format!("{route}x{i}"), "kind": "kind1", "label": "x", "parentId": format!("c{}", i % KINDS)}]})
        }
        "add_edge" => {
            json!({"edges": [{"id": format!("{route}e{i}"), "kind": "calls", "source": format!("n{a}"), "target": format!("n{b}")}]})
        }
        "add_edge_in_view" => {
            json!({"edges": [{"id": format!("{route}v{i}"), "kind": "calls", "source": format!("n{ia}"), "target": format!("n{ib}")}]})
        }
        "delete_edge" => {
            json!({"removeEdges": [format!("e{}", 2 * ((i * 97) % half) + usize::from(route == "change"))]})
        }
        "relabel" => {
            json!({"changeNodes": [{"id": format!("n{a}"), "label": format!("{route}l{i}")}]})
        }
        "relabel_in_view" => {
            json!({"changeNodes": [{"id": format!("n{ia}"), "label": format!("{route}l{i}")}]})
        }
        // #477: removing a leaf with its edges, moving a leaf, giving an edge other ends, a group of a new dimension. The nodes are
        // from the end of the list (outside the view), one pool per route.
        "remove_node" => {
            let ri = ["patch", "patch_defer", "change"]
                .iter()
                .position(|r| *r == route)
                .unwrap();
            json!({"removeNodes": [format!("n{}", n - 1 - (i % (n / 4) + ri * (n / 4)))]})
        }
        "move_node" => {
            json!({"changeNodes": [{"id": format!("n{a}"), "parentId": format!("c{}", (i + 3) % KINDS)}]})
        }
        "move_node_in_view" => {
            json!({"changeNodes": [{"id": format!("n{ia}"), "parentId": format!("c{}", (i + 3) % KINDS)}]})
        }
        "change_edge" => {
            json!({"changeEdges": [{"id": format!("e{}", 2 * ((i * 89 + 3) % half) + 1), "target": format!("n{b}")}]})
        }
        "set_membership" => {
            json!({"memberships": {"dimensions": [{"id": format!("{route}d{i}"), "groups": [{"id": "g", "members": [format!("n{a}"), format!("n{b}")]}]}]}})
        }
        "set_property" => Value::Null,
        // What the batch commit applies (#493): 1000 writes in one patch, 3 nodes, 2 edges, 1 deleted edge, 1 relabel per 10.
        "mixed" => {
            let at = |j: usize| (i * 1000 + j) * 7919 % n;
            json!({
                "nodes": (0..300).map(|j| json!({"id": format!("{route}m{i}_{j}"), "kind": "kind1", "label": "x", "parentId": format!("c{}", j % KINDS)})).collect::<Vec<_>>(),
                "edges": (0..200).map(|j| json!({"id": format!("{route}me{i}_{j}"), "kind": "calls", "source": format!("n{}", at(j)), "target": format!("n{}", at(j + 500))})).collect::<Vec<_>>(),
                "removeEdges": (0..100).map(|j| format!("e{}", 2 * ((i * 100 + j) * 97 % half) + 1)).collect::<Vec<_>>(),
                "changeNodes": (0..100).map(|j| json!({"id": format!("n{}", at(j + 900)), "label": format!("m{i}_{j}")})).collect::<Vec<_>>(),
            })
        }
        _ => unreachable!(),
    };
    let payload = json!({"nodes": {format!("n{a}"): {"rank": i as i64}}});
    match (route, kind) {
        ("patch", "set_property") => json!({"op": "payload", "set": payload, "scene": false}),
        ("patch", _) => json!({"op": "patch", "patch": patch, "scene": false}),
        ("patch_defer", _) => {
            json!({"op": "patch", "patch": patch, "layout": "defer", "scene": false})
        }
        ("change", "set_property") => {
            json!({"op": "change", "payload": {"set": payload}, "scene": false})
        }
        ("change", "add_node") => {
            let id = format!("{route}x{i}");
            json!({"op": "change", "patch": patch, "payload": {"set": {"nodes": {id: {"uid": i as i64}}}}, "scene": false})
        }
        ("change", "mixed") => {
            // The payload of the batch commit: the created nodes with theirs, and merge patches of set property writes.
            let mut nodes = serde_json::Map::new();
            for j in 0..300 {
                nodes.insert(format!("{route}m{i}_{j}"), json!({"uid": j as i64}));
            }
            for j in 0..300 {
                let at = (i * 1000 + j + 1500) * 7919 % n;
                nodes.insert(format!("n{at}"), json!({"rank": (i + j) as i64}));
            }
            json!({"op": "change", "patch": patch, "payload": {"set": {"nodes": nodes}}, "scene": false})
        }
        ("change", _) => json!({"op": "change", "patch": patch, "scene": false}),
        _ => unreachable!(),
    }
}

#[cfg(feature = "query")]
fn query_request(kind: &str, i: usize, n: usize) -> Value {
    let a = (i * 7919 + 13) % n;
    let b = (i * 104_729 + 7) % n;
    let half = edges(n) / 2;
    let (q, params) = match kind {
        "add_node" => (
            "CREATE (:kind1 {id: $id, label: 'x', parentId: $p})",
            json!({"id": format!("qx{i}"), "p": format!("c{}", i % KINDS)}),
        ),
        "add_edge" => (
            "MATCH (a {id: $a}), (b {id: $b}) CREATE (a)-[:calls {id: $id}]->(b)",
            json!({"id": format!("qe{i}"), "a": format!("n{a}"), "b": format!("n{b}")}),
        ),
        "set_property" => (
            "MATCH (n {id: $id}) SET n.rank = $r",
            json!({"id": format!("n{a}"), "r": i as i64}),
        ),
        "delete_edge" => (
            "MATCH ()-[r {id: $id}]->() DELETE r",
            json!({"id": format!("e{}", 2 * ((i * 97 + 5000) % half) + 1)}),
        ),
        _ => unreachable!(),
    };
    json!({"op": "queryWrite", "apply": true, "scene": false, "query": q, "params": params, "idPrefix": format!("qw{kind}{i}")})
}

fn phases_of(all: &mut BTreeMap<&'static str, f64>) {
    for (name, t) in arqlet_runtime::patch::phases::take() {
        *all.entry(name).or_default() += t;
    }
}

type Maker = Box<dyn Fn(usize) -> Value>;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let n: usize = args.first().expect("SIZE").parse().unwrap();
    let samples: usize = std::env::var("SAMPLES")
        .ok()
        .and_then(|x| x.parse().ok())
        .unwrap_or(30);
    let cap_s: f64 = std::env::var("CAP_S")
        .ok()
        .and_then(|x| x.parse().ok())
        .unwrap_or(60.);
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now);
    arqlet_model::clock::install(|| START.get().unwrap().elapsed().as_secs_f64() * 1e3);
    println!(
        "{}",
        json!({"measure": "environment", "size": n, "seed": SEED, "samples": samples})
    );
    let mut s = setup(n);
    {
        let snap = s.snapshot().unwrap();
        println!(
            "{}",
            json!({"measure": "view", "bounded": snap.full_graph.is_some(), "sourceBounded": snap.source_bounded,
                "viewNodes": snap.source_graph.as_deref().unwrap_or(&snap.graph).nodes.len(),
                "viewEdges": snap.source_graph.as_deref().unwrap_or(&snap.graph).edges.len(),
                "wholeNodes": snap.whole_graph().nodes.len()})
        );
    }
    let only = std::env::var("ONLY").ok();
    let mut plan: Vec<(String, String, Maker)> = Vec::new();
    for route in ["patch", "patch_defer", "change"] {
        for kind in [
            "add_node",
            "add_edge",
            "add_edge_in_view",
            "delete_edge",
            "relabel",
            "relabel_in_view",
            "remove_node",
            "move_node",
            "move_node_in_view",
            "change_edge",
            "set_membership",
            "set_property",
            "mixed",
        ] {
            if route != "change" && kind == "mixed" {
                continue;
            }
            if route == "patch_defer" && kind == "set_property" {
                continue;
            }
            let (route_s, kind_s) = (route.to_string(), kind.to_string());
            plan.push((
                route.into(),
                kind.into(),
                Box::new(move |i| request(&kind_s, &route_s, i, n)),
            ));
        }
    }
    #[cfg(feature = "query")]
    for kind in ["add_node", "add_edge", "set_property", "delete_edge"] {
        let kind_s = kind.to_string();
        plan.push((
            "queryWrite".into(),
            kind.into(),
            Box::new(move |i| query_request(&kind_s, i, n)),
        ));
    }
    for (route, kind, make) in &plan {
        if only
            .as_deref()
            .is_some_and(|o| o != route && o != format!("{route}.{kind}"))
        {
            continue;
        }
        // A pending deferred layout is made before the next kind is timed.
        let a = s.run_value(&json!({"op": "layout", "scene": false}));
        assert_eq!(a["ok"], true, "{a}");
        let _ = arqlet_runtime::patch::phases::take();
        let mut times = Vec::new();
        let mut phases: BTreeMap<&'static str, f64> = BTreeMap::new();
        let started = Instant::now();
        for i in 0..samples {
            let r = make(i + 1000 * (route.len() + kind.len()));
            let t = Instant::now();
            let a = s.run_value(&r);
            let took = ms(t);
            if a["ok"] != true {
                println!(
                    "{}",
                    json!({"size": n, "route": route, "kind": kind, "error": a["error"]})
                );
                break;
            }
            times.push(took);
            phases_of(&mut phases);
            if started.elapsed().as_secs_f64() > cap_s {
                break;
            }
        }
        if times.is_empty() {
            continue;
        }
        let count = times.len() as f64;
        // The first write of the kind (the session's first write of all, for the first kind of a run, builds the id tables).
        let first = times[0];
        times.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let phases: BTreeMap<&str, f64> = phases
            .into_iter()
            .map(|(k, v)| (k, round(v / count)))
            .collect();
        println!(
            "{}",
            json!({"size": n, "measure": "write", "route": route, "kind": kind, "writes": times.len(),
                "meanMs": round(times.iter().sum::<f64>() / count), "p50Ms": round(times[times.len() / 2]),
                "maxMs": round(*times.last().unwrap()), "firstMs": round(first), "phasesMeanMs": phases})
        );
    }
    let a = s.run_value(&json!({"op": "layout", "scene": false}));
    assert_eq!(a["ok"], true, "{a}");
    if std::env::var_os("OUT_DIGEST").is_some() {
        let snap = s.snapshot().unwrap();
        println!(
            "{}",
            json!({"size": n, "measure": "digest", "source": arqlet_model::source_digest(snap.whole_graph()),
                "revision": snap.revision, "layoutVersion": snap.layout_version})
        );
    }
}
