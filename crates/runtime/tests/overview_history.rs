//! Provisional (#906): an overview depends on the graph, the start and the options, not on the history of the session that
//! holds the graph. A source patched from an earlier graph gives the same bytes as a source opened at the graph itself.
use arqlet_runtime::shared_views::SharedViewStore;
use serde_json::{json, Value};

fn node(id: &str, parent: Option<&str>) -> Value {
    let mut n = json!({"id": id, "kind": "fn", "label": id});
    if let Some(p) = parent {
        n["parentId"] = json!(p);
    }
    n
}

fn edge(id: &str, s: &str, t: &str) -> Value {
    json!({"id": id, "kind": "call", "source": s, "target": t})
}

/// Folders with leaves, a ring in each and links between them; `extra` adds later leaves, `without` drops nodes.
fn graph(extra: bool, without: &[&str]) -> Value {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for f in 0..4 {
        let dir = format!("d{f}");
        nodes.push(node(&dir, None));
        for l in 0..6 {
            nodes.push(node(&format!("{dir}/n{l}"), Some(&dir)));
            edges.push(edge(
                &format!("{dir}/e{l}"),
                &format!("{dir}/n{l}"),
                &format!("{dir}/n{}", (l + 1) % 6),
            ));
        }
        edges.push(edge(
            &format!("x{f}"),
            &format!("{dir}/n0"),
            &format!("d{}/n3", (f + 1) % 4),
        ));
    }
    if extra {
        nodes.push(node("d1/late", Some("d1")));
        nodes.push(node("d2/late", Some("d2")));
        edges.push(edge("l1", "d1/late", "d0/n2"));
        edges.push(edge("l2", "d3/n1", "d2/late"));
    }
    let gone = |id: &str| {
        without
            .iter()
            .any(|w| id == *w || id.starts_with(&format!("{w}/")))
    };
    nodes.retain(|n| !gone(n["id"].as_str().unwrap()));
    edges.retain(|e| !gone(e["source"].as_str().unwrap()) && !gone(e["target"].as_str().unwrap()));
    json!({"nodes": nodes, "edges": edges})
}

fn ok(v: Value) -> Value {
    assert_eq!(v["ok"], json!(true), "{v}");
    v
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

struct Open {
    store: SharedViewStore,
    source: u64,
    view: u64,
}

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

/// A source with a view on it: through the lens `lens`, or none.
fn opened(g: &Value, lens: Option<&str>) -> Open {
    let store = SharedViewStore::default();
    let lenses = json!({"dirs": {"groups": groups(g)}, "plain": {"groups": {}}});
    let a = ok(parse(
        &store.open_source(&json!({"graph": g, "lenses": lenses}).to_string()),
    ));
    let source = a["source"].as_u64().unwrap();
    let request = lens.map_or(json!({"limit": 10000}), |l| json!({"lens": l}));
    let a = ok(parse(&store.open_view(source, &request.to_string())));
    Open {
        view: a["view"].as_u64().unwrap(),
        source,
        store,
    }
}

/// A lens that groups the leaves by their first path part, the same for every graph that has them.
fn groups(_g: &Value) -> Value {
    let mut m = serde_json::Map::new();
    for f in 0..4 {
        for l in 0..6 {
            m.insert(format!("d{f}/n{l}"), json!([format!("g{}", (f + l) % 3)]));
        }
        m.insert(format!("d{f}/late"), json!(["g1"]));
    }
    Value::Object(m)
}

fn overview(o: &Open, options: &Value, start: Option<&Value>) -> Value {
    let mut r = json!({"op": "overview", "options": options});
    if let Some(s) = start {
        r["start"] = json!({"nodes": s});
    }
    ok(parse(&o.store.view_run(o.view, &r.to_string())))["overview"].clone()
}

fn ids(g: &Value, k: &str) -> Vec<String> {
    g[k].as_array()
        .unwrap()
        .iter()
        .map(|x| x["id"].as_str().unwrap().to_string())
        .collect()
}

/// Patches the source from `from` to `to`; the graph it has now, in the order a patch leaves it (what stays, then what is added).
fn patch_to(e: &Open, from: &Value, to: &Value) -> Value {
    let (fnodes, fedges) = (ids(from, "nodes"), ids(from, "edges"));
    let (tnodes, tedges) = (ids(to, "nodes"), ids(to, "edges"));
    let added = |g: &Value, k: &str, have: &[String]| -> Vec<Value> {
        g[k].as_array()
            .unwrap()
            .iter()
            .filter(|x| !have.contains(&x["id"].as_str().unwrap().to_string()))
            .cloned()
            .collect()
    };
    let patch = json!({
        "removeNodes": fnodes.iter().filter(|i| !tnodes.contains(i)).collect::<Vec<_>>(),
        "removeEdges": fedges.iter().filter(|i| !tedges.contains(i)).collect::<Vec<_>>(),
        "nodes": added(to, "nodes", &fnodes), "edges": added(to, "edges", &fedges)});
    ok(parse(&e.store.source_run(
        e.source,
        &json!({"op": "patch", "patch": patch}).to_string(),
    )));
    let kept = |g: &Value, k: &str, to: &[String]| -> Vec<Value> {
        let mut all: Vec<Value> = g[k]
            .as_array()
            .unwrap()
            .iter()
            .filter(|x| to.contains(&x["id"].as_str().unwrap().to_string()))
            .cloned()
            .collect();
        all.extend(added(to_graph(&patch), k, &[]));
        all
    };
    json!({"nodes": kept(from, "nodes", &tnodes), "edges": kept(from, "edges", &tedges)})
}

fn to_graph(patch: &Value) -> &Value {
    patch
}

#[test]
fn a_patched_source_and_a_source_opened_at_the_graph_give_the_same_overview() {
    let option_sets = [
        json!({"communities": 0}),
        json!({}),
        json!({"communities": 0, "satellites": 0.3}),
    ];
    for lens in [Some("plain"), Some("dirs")] {
        for options in &option_sets {
            // History: grow, remove, re-add, in several patches. An overview in between must not leave a trace either.
            let steps = [
                graph(false, &[]),
                graph(true, &["d1/n2"]),
                graph(true, &["d1/late", "d2/n5"]),
                graph(false, &["d3"]),
                graph(true, &[]),
            ];
            let patched = opened(&steps[0], lens);
            let mut current = steps[0].clone();
            for w in steps.windows(2) {
                current = patch_to(&patched, &current, &w[1]);
                overview(&patched, options, None);
            }
            // The graph opened anew has the node and edge lists in the order the patches left them.
            let target = current;
            let start = places(&overview(&opened(&target, lens), options, None));
            for use_start in [false, true] {
                let start = use_start.then_some(&start);
                let want = overview(&opened(&target, lens), options, start);
                let got = overview(&patched, options, start);
                assert_eq!(
                    got.to_string(),
                    want.to_string(),
                    "lens {lens:?}, options {options}, start {use_start}"
                );
            }
        }
    }
}

/// With `canonicalOrder` the lists' order is the ids' order: a source patched in steps and one opened at the host's order of the same
/// content give the same bytes. Without it the two may differ (the pinning test above holds for equal lists only).
#[test]
fn canonical_order_gives_the_same_overview_for_any_history() {
    for lens in [Some("plain"), Some("dirs")] {
        for base in [json!({"communities": 0}), json!({})] {
            let mut options = base.clone();
            options["canonicalOrder"] = json!(true);
            let steps = [
                graph(false, &[]),
                graph(true, &["d1/n2"]),
                graph(false, &["d3"]),
                graph(true, &[]),
            ];
            let patched = opened(&steps[0], lens);
            let mut current = steps[0].clone();
            for w in steps.windows(2) {
                current = patch_to(&patched, &current, &w[1]);
                overview(&patched, &options, None);
            }
            let fresh = opened(&steps[3], lens);
            let start = places(&overview(&fresh, &options, None));
            for use_start in [false, true] {
                let start = use_start.then_some(&start);
                assert_eq!(
                    overview(&patched, &options, start).to_string(),
                    overview(&fresh, &options, start).to_string(),
                    "lens {lens:?}, options {options}, start {use_start}"
                );
            }
        }
    }
    let r = parse(&opened(&graph(false, &[]), None).store.view_run(
        opened(&graph(false, &[]), None).view,
        &json!({"op": "overview", "options": {"canonicalOrder": 1}}).to_string(),
    ));
    assert_ne!(r["ok"], json!(true));
}
