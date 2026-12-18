//! #838 item 7: measurement driver for the size of a delta above which a host reloads (`import` of the head) instead of applying the
//! delta (`change` on the session that holds the base). Ignored by default; one process per size:
//! `NODES=50000 LAYOUT=defer RUNS=3 cargo test --release -p arqlet-runtime --test all reload_threshold_bench -- --ignored --nocapture`.
//!
//! A base of `NODES` nodes (every 50th a container holding the next 49) and `2 * NODES` edges from a seeded generator. For each
//! fraction (per mille of the rows, `nodes + edges`) the head differs from the base by that many rows: a third relabelled nodes, a
//! third removed edges, a third added nodes with one edge each (the added edges count in it). Both paths end in the same
//! session (`exportRows` of both is compared before the first time is taken). `LAYOUT=defer` leaves the drawing out of both (the data path
//! only), `LAYOUT=now` draws the bounded view (`limit` 200) in both. Prints one JSON line per fraction: the median in ms of
//! `RUNS` runs of `change` and of `import`, and their ratio.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::time::Instant;

const SEED: u64 = 838;

fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

fn import(s: &mut EngineSession, graph: &Value, defer: bool) -> f64 {
    let mut request = json!({"op": "import", "graph": graph, "limit": 200, "scene": false});
    if defer {
        request["layout"] = json!("defer");
    }
    let t = Instant::now();
    let a = s.run_value(&request);
    let ms = t.elapsed().as_secs_f64() * 1e3;
    assert_eq!(a["ok"], true, "{a}");
    ms
}

fn rows(s: &mut EngineSession) -> Vec<Value> {
    let mut all = Vec::new();
    let mut cursor = Value::Null;
    loop {
        let a = s.run_value(&json!({"op": "exportRows", "limit": 5000, "cursor": cursor}));
        assert_eq!(a["ok"], true, "{a}");
        all.extend(a["rows"].as_array().unwrap().iter().cloned());
        cursor = a["next"].clone();
        if cursor.is_null() {
            return all;
        }
    }
}

#[test]
#[ignore]
fn reload_threshold_bench() {
    let n: usize = std::env::var("NODES").unwrap().parse().unwrap();
    let runs: usize = std::env::var("RUNS").unwrap().parse().unwrap();
    let defer = std::env::var("LAYOUT").map_or(true, |l| l == "defer");
    let mut rng = SEED;
    let node = |i: usize, label: &str| {
        let parent = (i % 50 != 0).then(|| format!("n{}", i / 50 * 50));
        json!({"id": format!("n{i}"), "kind": "fn", "label": label, "parentId": parent})
    };
    let nodes: Vec<Value> = (0..n).map(|i| node(i, &format!("l{i}"))).collect();
    let edges: Vec<Value> = (0..2 * n)
        .map(|e| {
            let a = next(&mut rng) as usize % n;
            let b = next(&mut rng) as usize % n;
            json!({"id": format!("e{e}"), "kind": "calls", "source": format!("n{a}"), "target": format!("n{b}")})
        })
        .collect();
    let total = 3 * n;
    for per_mille in [1usize, 10, 50, 200, 500] {
        let k = (total * per_mille / 1000).max(3) / 3;
        // The delta: `k` relabelled nodes, `k` removed edges, `k` new nodes (plain, no parent) each with one new edge.
        let relabelled: Vec<Value> = (0..k)
            .map(
                |j| json!({"id": format!("n{}", (j * 7 + 1) % n), "label": format!("changed {j}")}),
            )
            .collect();
        let removed: Vec<String> = (0..k)
            .map(|j| format!("e{}", (j * 11 + 2) % (2 * n)))
            .collect();
        let added_nodes: Vec<Value> = (0..k).map(|j| json!({"id": format!("new{j}"), "kind": "fn", "label": format!("new {j}"), "parentId": null})).collect();
        let added_edges: Vec<Value> = (0..k).map(|j| json!({"id": format!("newe{j}"), "kind": "calls", "source": format!("new{j}"), "target": format!("n{}", (j * 13) % n)})).collect();
        let patch = json!({"changeNodes": relabelled, "removeEdges": removed, "nodes": added_nodes, "edges": added_edges});
        // The head, as a graph, for the reload.
        let mut head_nodes = nodes.clone();
        for c in &relabelled {
            let i: usize = c["id"].as_str().unwrap()[1..].parse().unwrap();
            head_nodes[i]["label"] = c["label"].clone();
        }
        head_nodes.extend(added_nodes.iter().cloned());
        let gone: std::collections::HashSet<&str> = removed.iter().map(String::as_str).collect();
        let mut head_edges: Vec<Value> = edges
            .iter()
            .filter(|e| !gone.contains(e["id"].as_str().unwrap()))
            .cloned()
            .collect();
        head_edges.extend(added_edges.iter().cloned());
        let base = json!({"nodes": nodes, "edges": edges});
        let head = json!({"nodes": head_nodes, "edges": head_edges});

        let (mut apply, mut reload) = (Vec::new(), Vec::new());
        for run in 0..runs {
            let mut s = EngineSession::new();
            import(&mut s, &base, defer);
            let mut request = json!({"op": "change", "scene": false, "patch": patch});
            if defer {
                request["layout"] = json!("defer");
            }
            let t = Instant::now();
            let a = s.run_value(&request);
            apply.push(t.elapsed().as_secs_f64() * 1e3);
            assert_eq!(a["ok"], true, "{a}");
            let mut fresh = EngineSession::new();
            reload.push(import(&mut fresh, &head, defer));
            if run == 0 {
                // Both paths end in the same rows (the sort order of the export is by id).
                assert_eq!(rows(&mut s), rows(&mut fresh));
            }
        }
        let (apply, reload) = (median(apply), median(reload));
        println!(
            "{}",
            json!({"nodes": n, "rows": total, "layout": if defer {"defer"} else {"now"}, "deltaPerMille": per_mille,
            "deltaRows": 3 * k + k, "applyMs": apply, "reloadMs": reload, "applyOverReload": apply / reload, "runs": runs, "seed": SEED})
        );
    }
}
