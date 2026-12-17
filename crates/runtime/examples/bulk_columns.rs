//! Measurement driver for #913 (a full reload as a bulk import): one load of a synthetic graph in one process, by one way. Provisional;
//! measures only. Results: `benchmarks/results/bulk-columns-913-20261217.md`; the loop that records them, `benchmarks/bulk_columns.py`.
//!
//! ```sh
//! cargo build --profile fast -p arqlet-runtime --example bulk_columns --locked
//! target/fast/examples/bulk_columns MODE NODES [BATCH]    # MODE: import | json-rows | json-columns | frame | rust
//! ```
//!
//! The graph is deterministic (no seed): `NODES / 50` containers, `NODES` nodes (every second one in a container), `2 * NODES` edges
//! (every twentieth without a target), ids that sort the same as numbers, so every mode loads the same graph in id order.
//! `import` writes the JSON text of the whole graph first (what a host does that has one array of the whole source) and sends it as one
//! request; the other modes make a batch of `BATCH` rows (default 50000), send it and drop it, so the source is never whole: `json-rows`
//! the rows as JSON text, `json-columns` the columns as JSON text, `frame` the binary frame of the columns (a framed call), `rust` the
//! columns through `EngineSession::build_append_columns`. Every mode ends with the same import options (`limit` 10000, `layout:
//! "defer"`, `scene: false`) and prints one JSON line: seconds to make the rows (`makeS`), seconds inside the engine (`engineS`, the calls
//! and the seal), and a hash of the seal's answer without its `build` field (the same in every mode when the sessions are the same).
//! The peak memory is the maximum resident set size of the process (`/usr/bin/time -l`, outside this program).
use arqlet_model::GraphColumns;
use arqlet_runtime::build_frame;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::hash::{Hash, Hasher};
use std::time::Instant;

struct Rows {
    node_ids: Vec<String>,
    node_kinds: Vec<String>,
    node_labels: Vec<String>,
    node_parents: Vec<Option<String>>,
    edge_ids: Vec<String>,
    edge_kinds: Vec<String>,
    edge_sources: Vec<String>,
    edge_targets: Vec<Option<String>>,
}

/// The rows `[from, to)` of the nodes (containers first) and of the edges.
fn rows(nodes: usize, from: usize, to: usize) -> Rows {
    let containers = nodes / 50;
    let mut r = Rows {
        node_ids: vec![],
        node_kinds: vec![],
        node_labels: vec![],
        node_parents: vec![],
        edge_ids: vec![],
        edge_kinds: vec![],
        edge_sources: vec![],
        edge_targets: vec![],
    };
    for i in from..to.min(containers + nodes) {
        if i < containers {
            r.node_ids.push(format!("c{i:07}"));
            r.node_kinds.push("group".into());
            r.node_labels.push(format!("module {i}"));
            r.node_parents.push(None);
        } else {
            let k = i - containers;
            r.node_ids.push(format!("n{k:07}"));
            r.node_kinds.push("fn".into());
            r.node_labels.push(format!("function {k}"));
            r.node_parents
                .push((k % 2 == 0).then(|| format!("c{:07}", (k * 7919) % containers.max(1))));
        }
    }
    for j in from..to.min(2 * nodes) {
        r.edge_ids.push(format!("e{j:08}"));
        r.edge_kinds
            .push(if j % 3 == 0 { "owns" } else { "calls" }.into());
        r.edge_sources.push(format!("n{:07}", (j * 31) % nodes));
        r.edge_targets
            .push((j % 20 != 0).then(|| format!("n{:07}", (j * 17 + 5) % nodes)));
    }
    r
}

fn node_row(r: &Rows, i: usize) -> Value {
    json!({"id": r.node_ids[i], "kind": r.node_kinds[i], "label": r.node_labels[i], "parentId": r.node_parents[i]})
}

fn edge_row(r: &Rows, j: usize) -> Value {
    json!({"id": r.edge_ids[j], "kind": r.edge_kinds[j], "source": r.edge_sources[j], "target": r.edge_targets[j]})
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (mode, nodes) = (
        args.get(1).map_or("", String::as_str),
        args.get(2)
            .and_then(|n| n.parse::<usize>().ok())
            .unwrap_or(0),
    );
    let batch: usize = args.get(3).and_then(|n| n.parse().ok()).unwrap_or(50_000);
    if nodes < 100 || !["import", "json-rows", "json-columns", "frame", "rust"].contains(&mode) {
        eprintln!(
            "usage: bulk_columns import|json-rows|json-columns|frame|rust NODES(>=100) [BATCH]"
        );
        std::process::exit(2);
    }
    let total = nodes + nodes / 50;
    let options = json!({"limit": 10000, "layout": "defer", "scene": false});
    let mut session = EngineSession::new();
    let (mut make, mut engine) = (0.0f64, 0.0f64);
    let answer: Value;
    if mode == "import" {
        let t = Instant::now();
        let r = rows(nodes, 0, total.max(2 * nodes));
        let mut text = String::from("{\"op\":\"import\",\"graph\":{\"nodes\":[");
        for i in 0..r.node_ids.len() {
            if i > 0 {
                text.push(',');
            }
            text.push_str(&node_row(&r, i).to_string());
        }
        text.push_str("],\"edges\":[");
        for j in 0..r.edge_ids.len() {
            if j > 0 {
                text.push(',');
            }
            text.push_str(&edge_row(&r, j).to_string());
        }
        text.push_str("]},\"limit\":10000,\"layout\":\"defer\",\"scene\":false}");
        drop(r);
        make += t.elapsed().as_secs_f64();
        let t = Instant::now();
        answer = serde_json::from_str(&session.run(&text)).unwrap();
        engine += t.elapsed().as_secs_f64();
    } else {
        let t = Instant::now();
        let id = session.run_value(&json!({"op": "build", "action": "begin"}))["build"]["buildId"]
            .as_u64()
            .unwrap();
        engine += t.elapsed().as_secs_f64();
        let (mut at, mut seq) = (0, 0u64);
        while at < total.max(2 * nodes) {
            let t = Instant::now();
            let r = rows(nodes, at, at + batch);
            let head = json!({"op": "build", "action": "append", "buildId": id, "seq": seq});
            let weights: Vec<Option<u32>> = Vec::new();
            let cols = GraphColumns {
                node_ids: &r.node_ids,
                node_kinds: &r.node_kinds,
                node_labels: &r.node_labels,
                node_parents: &r.node_parents,
                edge_ids: &r.edge_ids,
                edge_kinds: &r.edge_kinds,
                edge_sources: &r.edge_sources,
                edge_targets: &r.edge_targets,
                edge_weights: &weights,
            };
            let sent = match mode {
                "json-rows" => {
                    let mut h = head.clone();
                    h["nodes"] = (0..r.node_ids.len()).map(|i| node_row(&r, i)).collect();
                    h["edges"] = (0..r.edge_ids.len()).map(|j| edge_row(&r, j)).collect();
                    Some((h.to_string(), Vec::new()))
                }
                "json-columns" => {
                    let mut h = head.clone();
                    h["columns"] = json!({"nodeIds": r.node_ids, "nodeKinds": r.node_kinds, "nodeLabels": r.node_labels,
                        "nodeParents": r.node_parents, "edgeIds": r.edge_ids, "edgeKinds": r.edge_kinds,
                        "edgeSources": r.edge_sources, "edgeTargets": r.edge_targets});
                    Some((h.to_string(), Vec::new()))
                }
                "frame" => {
                    let mut h = head.clone();
                    h["bytes"] = json!(true);
                    Some((h.to_string(), build_frame::encode(&cols).unwrap()))
                }
                _ => None,
            };
            make += t.elapsed().as_secs_f64();
            let t = Instant::now();
            let a = match (mode, &sent) {
                ("frame", Some((text, bytes))) => {
                    serde_json::from_str::<Value>(&session.run_framed(text, bytes).0).unwrap()
                }
                (_, Some((text, _))) => serde_json::from_str(&session.run(text)).unwrap(),
                _ => session.build_append_columns(id, seq, cols, vec![], vec![]),
            };
            engine += t.elapsed().as_secs_f64();
            assert_eq!(a["ok"], true, "{a}");
            at += batch;
            seq += 1;
        }
        let t = Instant::now();
        let mut sealed = session.run_value(
            &json!({"op": "build", "action": "seal", "buildId": id, "limit": 10000, "layout": "defer", "scene": false}),
        );
        engine += t.elapsed().as_secs_f64();
        assert_eq!(sealed["ok"], true, "{sealed}");
        sealed.as_object_mut().unwrap().remove("build");
        answer = sealed;
    }
    assert_eq!(answer["ok"], true, "{answer}");
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    answer.to_string().hash(&mut hasher);
    println!(
        "{}",
        json!({"mode": mode, "nodes": nodes, "batch": batch, "makeS": make, "engineS": engine,
            "answerHash": format!("{:016x}", hasher.finish())})
    );
}
