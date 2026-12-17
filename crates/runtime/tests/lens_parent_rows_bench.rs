//! #908, #909: measurement driver for the payload and the `setLenses` time of a lens given as full paths, as parent rows and as a delta.
//! Ignored by default; one process per measurement:
//! `NODES=200000 cargo test --release -p arqlet-runtime --test all lens_parent_rows_bench -- --ignored --nocapture`.
//!
//! A source of `NODES` nodes without edges (the lenses do not read them) and three lenses, each a hierarchy of host containers of depth 4
//! (10 top containers, 10 below each, 10 below those, 10 below those; the nodes are dealt over the 10,000 leaves, a different way in each
//! lens). Prints one JSON line per measurement: the bytes of the request text and the median of `RUNS` calls of `setLenses` in ms.
//! The delta moves 1 % of the nodes of each lens and renames one container.
use arqlet_runtime::shared_views::SharedViewStore;
use serde_json::{json, Value};
use std::time::Instant;

fn container(depth: usize, index: usize) -> String {
    format!("c{depth}-{index}")
}

/// The container of leaf `leaf` (0..10000) at `depth` (1..=4).
fn ancestor(leaf: usize, depth: usize) -> usize {
    leaf / 10usize.pow(4 - depth as u32)
}

fn containers(lens: usize) -> Vec<Value> {
    let mut rows = Vec::new();
    for depth in 1..=4usize {
        for index in 0..10usize.pow(depth as u32) {
            let parent = (depth > 1).then(|| container(depth - 1, index / 10));
            rows.push(json!([
                format!("L{lens}:{}", container(depth, index)),
                parent.map(|p| format!("L{lens}:{p}")),
                format!("Container {depth}.{index}")
            ]));
        }
    }
    rows
}

fn leaf_of(lens: usize, node: usize) -> usize {
    (node * (lens * 2 + 3) + lens) % 10_000
}

fn rows_of(lens: usize, nodes: usize, moved: bool) -> Vec<Value> {
    (0..nodes)
        .filter(|n| !moved || n % 100 == 0)
        .map(|n| {
            let leaf = if moved {
                (leaf_of(lens, n) + 1) % 10_000
            } else {
                leaf_of(lens, n)
            };
            json!([format!("n{n}"), format!("L{lens}:{}", container(4, leaf))])
        })
        .collect()
}

fn paths_of(lens: usize, nodes: usize) -> Value {
    let mut groups = serde_json::Map::new();
    for n in 0..nodes {
        let leaf = leaf_of(lens, n);
        let path: Vec<Value> = (1..=4)
            .map(|d| json!({"id": format!("L{lens}:{}", container(d, ancestor(leaf, d))), "label": format!("Container {d}.{}", ancestor(leaf, d))}))
            .collect();
        groups.insert(format!("n{n}"), Value::Array(path));
    }
    Value::Object(groups)
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

#[test]
#[ignore]
fn lens_parent_rows_bench() {
    let nodes: usize = std::env::var("NODES").unwrap().parse().unwrap();
    let runs: usize = std::env::var("RUNS").ok().map_or(5, |r| r.parse().unwrap());
    let graph = json!({"nodes": (0..nodes).map(|i| json!({"id": format!("n{i}"), "kind": "fn", "label": format!("l{i}"), "parentId": null})).collect::<Vec<_>>(), "edges": []});
    let store = SharedViewStore::default();
    let opened: Value =
        serde_json::from_str(&store.open_source(&json!({"graph": graph}).to_string())).unwrap();
    let source = opened["source"].as_u64().unwrap();
    let full_paths = json!({"op": "lenses", "lenses": (0..3).map(|l| (format!("lens{l}"), json!({"groups": paths_of(l, nodes)}))).collect::<serde_json::Map<_, _>>()});
    let full_rows = json!({"op": "lenses", "lenses": (0..3).map(|l| (format!("lens{l}"), json!({"parents": {"nodes": rows_of(l, nodes, false), "containers": containers(l)}}))).collect::<serde_json::Map<_, _>>()});
    let delta = json!({"op": "lenses", "lenses": (0..3).map(|l| (format!("lens{l}"), json!({"parentsDelta": {"nodes": rows_of(l, nodes, true), "containers": [[format!("L{l}:c1-0"), null, "Renamed"]]}}))).collect::<serde_json::Map<_, _>>()});
    let report = |what: &str, request: &Value, reset: Option<&Value>| {
        let text = request.to_string();
        let mut times = Vec::new();
        for _ in 0..runs {
            if let Some(reset) = reset {
                let _ = store.source_run(source, &reset.to_string());
            }
            let start = Instant::now();
            let answer = store.source_run(source, &text);
            times.push(start.elapsed().as_secs_f64() * 1000.0);
            assert!(
                answer.contains("\"ok\":true"),
                "{}",
                &answer[..answer.len().min(300)]
            );
        }
        println!(
            "{}",
            json!({"what": what, "nodes": nodes, "requestBytes": text.len(), "setLensesMs": (median(times) * 10.0).round() / 10.0, "runs": runs})
        );
    };
    report("full groups (paths)", &full_paths, None);
    report("full parent rows", &full_rows, None);
    // The delta is applied to the rows' definition each time (reset to the full rows first, outside the timing).
    report(
        "parentsDelta, 1 % of the nodes moved",
        &delta,
        Some(&full_rows),
    );
}
