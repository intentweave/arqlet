//! Measurement driver for ADR 0057 D3 (#788): a repeated `diffRows` against a held base, before and after the row-hash cache.
//! Provisional; measures only, changes no behaviour. Results: `benchmarks/results/revision-caches-0057-20261218.md`.
//!
//! ```sh
//! cargo build --release -p arqlet-runtime --example revision_caches
//! target/release/examples/revision_caches [nodes=100000] [repeats=5]
//! ```
//!
//! It imports a generated graph (nodes in a tree, about 2.2 edges a node, seed fixed by the formulas below), holds the revision, writes
//! one node, holds the revision after it as well, then times `exportRows` and `diffRows` (a page of 1000 rows; the head live, and the head held) against the holds, `repeats` times each. The answers are
//! fingerprinted (FNV-1a over the answer text) so that runs of two builds can be compared byte for byte. It uses only `run`, so it
//! builds on the revision before the cache too.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::json;
use std::time::Instant;

fn fnv(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let n: u64 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(100_000);
    let repeats: usize = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(5);
    let nodes: Vec<_> = (0..n)
        .map(|i| {
            let parent = (i > 0).then(|| format!("n{}", (i - 1) / 8));
            json!({"id": format!("n{i}"), "kind": "fn", "label": format!("n{i}"), "parentId": parent})
        })
        .collect();
    let mut edges = Vec::new();
    for i in 0..n * 22 / 10 {
        let (a, b) = ((i * 7919) % n, (i * 104_729 + 1 + i / n) % n);
        edges.push(json!({"id": format!("e{i}"), "kind": "calls", "source": format!("n{a}"), "target": format!("n{b}")}));
    }
    let mut s = EngineSession::new();
    let t = Instant::now();
    let imported = s.run(
        &json!({"op": "import", "graph": {"nodes": nodes, "edges": edges}, "limit": 100, "scene": false})
            .to_string(),
    );
    println!(
        "import {n} nodes, {} edges: {:.0} ms, ok={}",
        edges.len(),
        t.elapsed().as_secs_f64() * 1e3,
        imported.contains("\"ok\":true")
    );
    let budget = s.run(&json!({"op": "holdBudget", "count": 2}).to_string());
    assert!(budget.contains("\"ok\":true"), "{budget}");
    let held: serde_json::Value = serde_json::from_str(&s.run(r#"{"op":"hold"}"#)).unwrap();
    let key = held["hold"].as_str().expect("a hold key").to_string();
    let wrote = s.run(
        &json!({"op": "patch", "scene": false, "patch": {"nodes": [{"id": "x1", "kind": "fn", "label": "x1", "parentId": null}], "edges": []}})
            .to_string(),
    );
    assert!(wrote.contains("\"ok\":true"), "{wrote}");
    let head: serde_json::Value = serde_json::from_str(&s.run(r#"{"op":"hold"}"#)).unwrap();
    let head_key = head["hold"].as_str().expect("a hold key").to_string();
    for (name, request) in [
        (
            "diffRows (base: hold)",
            json!({"op": "diffRows", "limit": 1000, "base": {"hold": key}}),
        ),
        (
            "diffRows (base: hold, head: hold)",
            json!({"op": "diffRows", "limit": 1000, "base": {"hold": key}, "head": {"hold": head_key}}),
        ),
        (
            "exportRows (hold)",
            json!({"op": "exportRows", "limit": 1000, "hold": key}),
        ),
    ] {
        let text = request.to_string();
        let mut ms = Vec::new();
        let mut prints = Vec::new();
        for _ in 0..repeats {
            let t = Instant::now();
            let answer = s.run(&text);
            ms.push(t.elapsed().as_secs_f64() * 1e3);
            assert!(answer.contains("\"ok\":true"), "{answer}");
            prints.push(fnv(&answer));
        }
        let all_same = prints.windows(2).all(|w| w[0] == w[1]);
        println!(
            "{name}: calls ms {:?}, answers identical: {all_same}, fingerprint {:016x}",
            ms.iter()
                .map(|m| (m * 10.0).round() / 10.0)
                .collect::<Vec<_>>(),
            prints[0]
        );
    }
}
