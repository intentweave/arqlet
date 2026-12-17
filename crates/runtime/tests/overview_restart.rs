//! Provisional (#915): an overview restarted from the previous revision (`start.nodes`) is deterministic for the same graph,
//! start and options, history-independent with `canonicalOrder: true` (#906), and says per lens what became of the earlier
//! places: `continuation.{continued, anew, ignored}`. Requests and answers through `dispatch`, and through a lens view of a
//! shared source (`SharedViewStore`).
use arqlet_runtime::dispatch;
use arqlet_runtime::shared_views::SharedViewStore;
use serde_json::{json, Value};
use std::collections::BTreeSet;

const N: usize = 600;
const GONE: [usize; 3] = [17, 230, 411];

fn call(request: Value) -> Value {
    let v: Value = serde_json::from_str(&dispatch(&request.to_string())).unwrap();
    assert_eq!(v["ok"], json!(true), "{v}");
    v
}

/// The graph at revision 0 (`n0..n599`), or at revision 1: three nodes removed, three added (1 % of the nodes).
fn graph(revision: u32) -> Value {
    let mut ids: Vec<usize> = (0..N)
        .filter(|i| revision == 0 || !GONE.contains(i))
        .collect();
    if revision == 1 {
        ids.extend(N..N + 3);
    }
    let nodes: Vec<Value> = ids
        .iter()
        .map(|i| json!({"id": format!("n{i}"), "kind": "fn", "label": format!("n{i}")}))
        .collect();
    let have: BTreeSet<usize> = ids.iter().copied().collect();
    let mut edges = Vec::new();
    for &i in &ids {
        for (k, step) in [1usize, 7, 31].iter().enumerate() {
            let t = if i < N {
                (i + step) % N
            } else {
                (i * 3 + step) % N
            };
            if have.contains(&t) {
                edges.push(json!({"id": format!("e{i}_{k}"), "kind": "call",
                    "source": format!("n{i}"), "target": format!("n{t}")}));
            }
        }
    }
    json!({"nodes": nodes, "edges": edges})
}

/// Three lenses over the same nodes (the ids of the three added ones included).
fn lenses() -> Value {
    let by = |f: &dyn Fn(usize) -> Value| -> Value {
        Value::Object((0..N + 3).map(|i| (format!("n{i}"), f(i))).collect())
    };
    json!({
        "mod5": {"groups": by(&|i| json!([format!("a{}", i % 5)]))},
        "mod9": {"groups": by(&|i| json!([format!("b{}", i % 9)]))},
        "deep": {"groups": by(&|i| json!([format!("c{}", i % 3), format!("d{}", i % 12)]))},
    })
}

fn places(o: &Value) -> Value {
    let mut map = serde_json::Map::new();
    for (i, id) in o["ids"].as_array().unwrap().iter().enumerate() {
        let mut p = json!({"x": o["x"][i], "y": o["y"][i], "r": o["r"][i]});
        if let Some(q) = o["parent"][i].as_i64().filter(|q| *q >= 0) {
            p["parent"] = o["ids"][q as usize].clone();
        }
        map.insert(id.as_str().unwrap().to_string(), p);
    }
    Value::Object(map)
}

fn ids_of(o: &Value) -> BTreeSet<String> {
    o["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect()
}

fn overview(g: &Value, lens: &str, extra: Value) -> Value {
    let mut r = json!({"op": "overview", "graph": g, "lenses": lenses(), "lens": lens,
        "options": {"communities": 0}});
    for (k, v) in extra.as_object().unwrap() {
        r[k] = v.clone();
    }
    call(r)["overview"].clone()
}

/// The entries of a start.
fn starts_len(start: &Value) -> usize {
    start.as_object().unwrap().len()
}

fn reversed(g: &Value) -> Value {
    let mut g = g.clone();
    for k in ["nodes", "edges"] {
        g[k].as_array_mut().unwrap().reverse();
    }
    g
}

#[test]
fn a_restart_reports_continued_anew_and_ignored_per_lens() {
    let (g0, g1) = (graph(0), graph(1));
    for lens in ["mod5", "mod9", "deep"] {
        let before = overview(&g0, lens, json!({}));
        assert!(
            before.get("continuation").is_none(),
            "no start, no continuation: {lens}"
        );
        let after = overview(&g1, lens, json!({"start": {"nodes": places(&before)}}));
        let c = &after["continuation"];
        // The expected counts come from the two graphs, not from the engine: the nodes of the second graph that the first
        // had stay, the three new ones are placed anew, the three removed ones are ignored.
        let first = ids_of(&before);
        let g0_nodes: BTreeSet<String> = g0["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["id"].as_str().unwrap().to_string())
            .collect();
        let graph_nodes: BTreeSet<String> = g1["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["id"].as_str().unwrap().to_string())
            .collect();
        // The groups of the lens are counted like nodes (they keep their ids and have entries): the ids of the first
        // answer that are no node of the first graph.
        let groups = first.iter().filter(|id| !g0_nodes.contains(*id)).count() as u64;
        let continued = graph_nodes.iter().filter(|n| first.contains(*n)).count() as u64 + groups;
        assert_eq!(c["continued"].as_u64().unwrap(), continued, "{lens}");
        assert_eq!(c["anew"].as_u64().unwrap(), 3, "{lens}");
        assert_eq!(
            c["continued"].as_u64().unwrap() + c["anew"].as_u64().unwrap(),
            graph_nodes.len() as u64 + groups,
            "{lens}"
        );
        assert_eq!(c["ignored"], json!(["n17", "n230", "n411"]), "{lens}");
    }
}

#[test]
fn a_restart_is_deterministic_and_canonical_order_makes_it_independent_of_the_lists() {
    let (g0, g1) = (graph(0), graph(1));
    for lens in ["mod5", "mod9", "deep"] {
        let start = json!({"nodes": places(&overview(&g0, lens, json!({})))});
        let a = overview(&g1, lens, json!({"start": start}));
        let b = overview(&g1, lens, json!({"start": start}));
        assert_eq!(
            a.to_string(),
            b.to_string(),
            "same graph, start, options: {lens}"
        );
        let canon = |g: &Value| {
            overview(
                g,
                lens,
                json!({"start": start, "options": {"communities": 0, "canonicalOrder": true}}),
            )
        };
        assert_eq!(
            canon(&g1).to_string(),
            canon(&reversed(&g1)).to_string(),
            "{lens}"
        );
    }
}

#[test]
fn a_lens_view_of_a_source_reports_the_continuation_too() {
    let (g0, g1) = (graph(0), graph(1));
    let store = SharedViewStore::default();
    let parse = |t: String| -> Value { serde_json::from_str(&t).unwrap() };
    let source = parse(store.open_source(&json!({"graph": g0, "lenses": lenses()}).to_string()));
    let source = source["source"].as_u64().unwrap();
    let mut views = Vec::new();
    for lens in ["mod5", "mod9", "deep"] {
        let v = parse(store.open_view(source, &json!({"lens": lens}).to_string()));
        views.push((lens, v["view"].as_u64().unwrap()));
    }
    let request = |start: Option<&Value>| {
        let mut r = json!({"op": "overview", "options": {"communities": 0}});
        if let Some(s) = start {
            r["start"] = json!({"nodes": s});
        }
        r.to_string()
    };
    let mut starts = Vec::new();
    for (_, view) in &views {
        let a = parse(store.view_run(*view, &request(None)));
        assert_eq!(a["ok"], json!(true), "{a}");
        starts.push(places(&a["overview"]));
    }
    let gone: Vec<String> = GONE.iter().map(|i| format!("n{i}")).collect();
    let touches = |e: &Value| {
        gone.iter()
            .any(|n| e["source"] == json!(n) || e["target"] == json!(n))
    };
    let patch = json!({"removeNodes": gone,
        "removeEdges": g0["edges"].as_array().unwrap().iter().filter(|e| touches(e))
            .map(|e| e["id"].clone()).collect::<Vec<_>>(),
        "nodes": g1["nodes"].as_array().unwrap().iter()
            .filter(|n| n["id"].as_str().unwrap()[1..].parse::<usize>().unwrap() >= N).collect::<Vec<_>>(),
        "edges": g1["edges"].as_array().unwrap().iter()
            .filter(|e| e["source"].as_str().unwrap()[1..].parse::<usize>().unwrap() >= N).collect::<Vec<_>>()});
    let done = parse(store.source_run(source, &json!({"op": "patch", "patch": patch}).to_string()));
    assert_eq!(done["ok"], json!(true), "{done}");
    for ((lens, view), start) in views.iter().zip(&starts) {
        let a = parse(store.view_run(*view, &request(Some(start))));
        assert_eq!(a["ok"], json!(true), "{lens}: {a}");
        let c = &a["overview"]["continuation"];
        assert_eq!(c["anew"], json!(3), "{lens}: {a}");
        assert_eq!(c["ignored"], json!(["n17", "n230", "n411"]), "{lens}");
        let groups = starts_len(start) - N;
        assert_eq!(c["continued"], json!(N - 3 + groups), "{lens}");
    }
}
