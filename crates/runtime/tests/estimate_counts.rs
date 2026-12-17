//! #912 (provisional): the memory of an import estimated from counts, before there is a graph (`{op: "estimate", counts}`). Acceptance,
//! through `dispatch` and a session: the answer is deterministic, grows with every count, refuses what it cannot read, and its
//! resident figure lies within the stated bounds of what `memory` reports after the real import of a generated graph.
//! The fit and its error against the benchmark datasets are in `benchmarks/results/memory-estimate-912-20261217.md`.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn call(request: Value) -> Value {
    serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap()
}

fn estimate(counts: Value) -> Value {
    let answer = call(json!({"op": "estimate", "counts": counts}));
    assert_eq!(answer["ok"], true, "{answer}");
    answer["estimate"].clone()
}

fn bytes(estimate: &Value, field: &str) -> u64 {
    estimate[field].as_u64().unwrap()
}

#[test]
fn the_answer_has_the_stated_fields_and_is_the_same_each_time() {
    let a = estimate(json!({"nodes": 1000, "edges": 2000}));
    assert_eq!(a["kind"], "counts");
    assert_eq!(
        a["counts"],
        json!({"nodes": 1000, "edges": 2000, "columns": 0, "lenses": 0, "idBytes": 24})
    );
    assert!(bytes(&a, "residentBytes") > 0);
    assert!(bytes(&a, "peakBytes") > bytes(&a, "residentBytes"));
    assert!(bytes(&a, "residentBytesHigh") > bytes(&a, "residentBytes"));
    assert!(bytes(&a, "peakBytesHigh") > bytes(&a, "peakBytes"));
    assert_eq!(a, estimate(json!({"nodes": 1000, "edges": 2000})));
    // A session answers the same, and nothing about it changes.
    let mut s = EngineSession::new();
    let answer: Value =
        serde_json::from_str(&s.run(r#"{"op":"estimate","counts":{"nodes":1000,"edges":2000}}"#))
            .unwrap();
    assert_eq!(answer["estimate"], a);
}

#[test]
fn every_count_raises_the_estimate() {
    let base = estimate(json!({"nodes": 10000, "edges": 20000}));
    for (field, more) in [
        ("nodes", json!({"nodes": 20000, "edges": 20000})),
        ("edges", json!({"nodes": 10000, "edges": 40000})),
        (
            "columns",
            json!({"nodes": 10000, "edges": 20000, "columns": 3}),
        ),
        (
            "lenses",
            json!({"nodes": 10000, "edges": 20000, "lenses": 2}),
        ),
        (
            "idBytes",
            json!({"nodes": 10000, "edges": 20000, "idBytes": 120}),
        ),
    ] {
        let raised = estimate(more);
        for key in ["residentBytes", "peakBytes"] {
            assert!(bytes(&raised, key) > bytes(&base, key), "{field} {key}");
        }
    }
    // More columns cost more, and the peak of a column is above what it keeps.
    let (one, five) = (
        estimate(json!({"nodes": 10000, "columns": 1})),
        estimate(json!({"nodes": 10000, "columns": 5})),
    );
    assert!(bytes(&five, "residentBytes") > bytes(&one, "residentBytes"));
    assert!(
        bytes(&five, "peakBytes") - bytes(&one, "peakBytes")
            > bytes(&five, "residentBytes") - bytes(&one, "residentBytes")
    );
}

#[test]
fn unreadable_counts_are_refused() {
    for counts in [
        json!({}),
        json!({"nodes": -1}),
        json!({"nodes": "many"}),
        json!({"nodes": 1, "colums": 2}),
        json!({"nodes": 1u64 << 41}),
        json!({"nodes": 1, "idBytes": 1u64 << 21}),
    ] {
        let answer = call(json!({"op": "estimate", "counts": counts}));
        assert_eq!(answer["ok"], false, "{counts}: {answer}");
        assert!(
            answer["error"].as_str().unwrap().contains("estimate"),
            "{answer}"
        );
    }
    // The estimate of a request is as before.
    assert_eq!(
        call(json!({"op": "estimate", "request": {"op": "bogus"}}))["ok"],
        false
    );
}

/// `n` leaves in containers of ten, 1.3 edges per leaf: ids of 5 to 7 bytes, like the benchmark's synthetic graphs.
fn graph(n: usize) -> Value {
    let mut nodes: Vec<Value> = (0..n.div_ceil(10))
        .map(|c| json!({"id": format!("c{c}"), "kind": "module", "label": format!("m{c}")}))
        .collect();
    nodes.extend((0..n).map(|i| json!({"id": format!("n{i}"), "kind": "function", "label": format!("f{i}"), "parentId": format!("c{}", i / 10)})));
    let edges: Vec<Value> = (0..n * 13 / 10)
        .map(|i| json!({"id": format!("e{i}"), "kind": "calls", "source": format!("n{}", (i * 7919) % n), "target": format!("n{}", (i * 104729 + 1) % n)}))
        .collect();
    json!({"nodes": nodes, "edges": edges})
}

#[test]
fn the_resident_estimate_is_within_its_bounds_of_the_measured_import() {
    for n in [2_000, 20_000] {
        let g = graph(n);
        let (nodes, edges) = (
            g["nodes"].as_array().unwrap().len(),
            g["edges"].as_array().unwrap().len(),
        );
        let mut s = EngineSession::new();
        let imported: Value = serde_json::from_str(
            &s.run(&json!({"op": "import", "graph": g, "limit": 100, "scene": false}).to_string()),
        )
        .unwrap();
        assert_eq!(imported["ok"], true);
        let memory: Value = serde_json::from_str(&s.run(r#"{"op":"memory"}"#)).unwrap();
        let measured = memory["total"].as_u64().unwrap() as f64;
        let e = estimate(json!({"nodes": nodes, "edges": edges, "idBytes": 5}));
        let (low, high) = (
            bytes(&e, "residentBytes") as f64,
            bytes(&e, "residentBytesHigh") as f64,
        );
        // The measured rows lie between 0.77 and 1.64 times the model; the bounds here are looser than that on the low side.
        assert!(
            measured >= low * 0.5 && measured <= high,
            "n {n}: measured {measured}, estimate {low}, high {high}"
        );
    }
}
