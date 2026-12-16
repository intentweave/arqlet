//! #731: a line of the overview that stands for several edges (parallel edges of one direction under `leafShape: "box"`)
//! names them: `mergedEdges: [{edge, edgeIds, kinds, count}]`. The lines a `nodeBudget` aggregates are not named. The expected answers are
//! written by hand from the graphs below; the counts are checked against the layered scene of the same graph. An answer without
//! a merged line has no `mergedEdges` and is as before.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn run(request: &Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn node(id: &str, parent: Option<&str>) -> Value {
    json!({"id": id, "kind": "fn", "label": id, "parentId": parent})
}

fn edge(id: &str, kind: &str, s: &str, t: &str) -> Value {
    json!({"id": id, "kind": kind, "source": s, "target": t})
}

/// `a -> b` three times in two kinds, `b -> a` once (the other direction), `a -> a` twice in two kinds, `a -> c` once.
fn parallel() -> Value {
    json!({
        "nodes": [node("a", None), node("b", None), node("c", None), node("d", None)],
        "edges": [edge("p1", "calls", "a", "b"), edge("p2", "imports", "a", "b"), edge("p3", "calls", "a", "b"),
                  edge("q", "calls", "b", "a"), edge("s1", "calls", "a", "a"), edge("s2", "imports", "a", "a"),
                  edge("r", "calls", "a", "c")],
    })
}

fn overview(graph: &Value, extra: Value) -> Value {
    let mut r = json!({"op": "overview", "graph": graph, "options": {"communities": 0}});
    for (k, v) in extra.as_object().unwrap() {
        r[k] = v.clone();
    }
    let response = run(&r);
    assert_eq!(response["ok"], true, "{response}");
    response["overview"].clone()
}

/// (source, target) of line `k`.
fn pair(o: &Value, k: u64) -> (String, String) {
    let at = |i: usize| {
        let node = o["edges"][2 * k as usize + i].as_u64().unwrap() as usize;
        o["ids"][node].as_str().unwrap().to_string()
    };
    (at(0), at(1))
}

/// The merged lines as (source, target) -> (edge ids, kinds, count).
fn merged(o: &Value) -> BTreeMap<(String, String), (Vec<String>, Vec<String>, u64)> {
    let strings = |v: &Value| -> Vec<String> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|s| s.as_str().unwrap().to_string())
            .collect()
    };
    o["mergedEdges"]
        .as_array()
        .map(|l| l.as_slice())
        .unwrap_or_default()
        .iter()
        .map(|m| {
            (
                pair(o, m["edge"].as_u64().unwrap()),
                (
                    strings(&m["edgeIds"]),
                    strings(&m["kinds"]),
                    m["count"].as_u64().unwrap(),
                ),
            )
        })
        .collect()
}

fn entry(ids: &[&str], kinds: &[&str]) -> (Vec<String>, Vec<String>, u64) {
    (
        ids.iter().map(|s| s.to_string()).collect(),
        kinds.iter().map(|s| s.to_string()).collect(),
        ids.len() as u64,
    )
}

fn key(a: &str, b: &str) -> (String, String) {
    (a.to_string(), b.to_string())
}

#[test]
fn a_line_that_merges_parallel_edges_names_their_ids_and_kinds() {
    let g = parallel();
    let o = overview(&g, json!({"leafShape": "box"}));
    // Four lines for seven edges; the lines of one edge are not named.
    assert_eq!(o["edges"].as_array().unwrap().len(), 8, "{o}");
    let m = merged(&o);
    assert_eq!(
        m,
        BTreeMap::from([
            (
                key("a", "b"),
                entry(&["p1", "p2", "p3"], &["calls", "imports"])
            ),
            (key("a", "a"), entry(&["s1", "s2"], &["calls", "imports"])),
        ]),
        "{o}"
    );
    // The counts agree with the layered scene of the same graph: every edge is drawn once, and the weights add up to them.
    let imported = run(&json!({"op": "import", "graph": g, "limit": 100}));
    let scene = run(&json!({"op": "scene", "snapshot": imported["snapshot"]}));
    let routes = scene["scene"]["routes"].as_array().unwrap().len() as u64;
    let weights: u64 = o["edgeWeight"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_u64().unwrap())
        .sum();
    assert_eq!(routes, 7);
    assert_eq!(weights, routes);
    let named: u64 = merged(&o).values().map(|e| e.2).sum();
    let counted: u64 = (0..4)
        .filter(|k| m.contains_key(&pair(&o, *k)))
        .map(|k| o["edgeWeight"][k as usize].as_u64().unwrap())
        .sum();
    assert_eq!(named, counted);
    // The opposite direction and the single edges stay lines of their own.
    assert!(!m.contains_key(&key("b", "a")) && !m.contains_key(&key("a", "c")));
}

#[test]
fn an_answer_without_a_merged_line_is_as_before() {
    let g = parallel();
    // No leaf shape: nothing merges, nothing is named.
    assert!(overview(&g, json!({})).get("mergedEdges").is_none());
    // A box answer over a graph without parallel edges.
    let simple = json!({"nodes": [node("a", None), node("b", None)],
        "edges": [edge("x", "calls", "a", "b"), edge("y", "calls", "b", "a")]});
    let o = overview(&simple, json!({"leafShape": "box"}));
    assert!(o.get("mergedEdges").is_none(), "{o}");
}

#[test]
fn edges_a_node_budget_aggregates_below_a_shut_container_are_not_named() {
    // A line for the edges below a shut container is an aggregate (counted by `edgeWeight`), not a parallel merge: it is not
    // named, so the answers of a budget stay as they were.
    let g = json!({
        "nodes": [node("g", None), node("a", Some("g")), node("b", Some("g")), node("o", None)],
        "edges": [edge("x1", "calls", "a", "o"), edge("x2", "imports", "b", "o")],
    });
    for extra in [
        json!({"nodeBudget": 2}),
        json!({"nodeBudget": 2, "leafShape": "box"}),
    ] {
        let o = overview(&g, extra.clone());
        assert!(o.get("mergedEdges").is_none(), "{extra}: {o}");
        assert_eq!(o["stats"]["edges"], 1);
    }
}

#[test]
fn a_merged_line_counts_its_edges_by_kind() {
    // #882: the counts per kind add up to `count`; checked against the graph's edges of that pair.
    let o = overview(&parallel(), json!({"leafShape": "box"}));
    let lines = o["mergedEdges"].as_array().unwrap();
    assert_eq!(lines.len(), 2);
    for line in lines {
        let counts = line["kindCounts"].as_object().unwrap();
        assert_eq!(
            counts.values().map(|v| v.as_u64().unwrap()).sum::<u64>(),
            line["count"].as_u64().unwrap()
        );
    }
    let ab = lines
        .iter()
        .find(|l| pair(&o, l["edge"].as_u64().unwrap()) == key("a", "b"))
        .unwrap();
    assert_eq!(ab["kindCounts"], json!({"calls": 2, "imports": 1}));
}
