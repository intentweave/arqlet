//! #882 (provisional): a route that stands for several edges (collapsed containers, lens groups) carries how many of them there
//! are of each edge kind (`kinds`, sorted by kind); the counts add up to the route's `weight`. A route that stands for one edge
//! has no `kinds`, so an answer without aggregated routes is as before. The expected counts are made here from the graph alone
//! (own code for where an edge ends in the drawing), not by the engine, and compared route by route.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn node(id: &str, kind: &str, parent: Option<&str>) -> Value {
    json!({"id": id, "kind": kind, "label": id, "parentId": parent})
}

fn edge(id: &str, kind: &str, s: &str, t: &str) -> Value {
    json!({"id": id, "kind": kind, "source": s, "target": t})
}

/// Three packages. Between p0 and p1: calls, reads and writes both ways (a cycle), parallel edges of two kinds; p0 to p2: one
/// edge; inside p0 and p1: an edge and a self-loop each (they vanish when the package is closed); p2's leaf has two self-loops
/// of different kinds, which stay drawn.
fn graph() -> Value {
    let mut nodes = vec![];
    for (p, leaves) in [("p0", 3), ("p1", 3), ("p2", 1)] {
        nodes.push(node(p, "package", None));
        for i in 0..leaves {
            let leaf = format!("{p}/{i}");
            nodes.push(node(&leaf, "file", Some(p)));
        }
    }
    json!({"nodes": nodes, "edges": [
        edge("c1", "calls", "p0/0", "p1/0"),
        edge("r1", "reads_from", "p0/1", "p1/0"),
        edge("c2", "calls", "p0/0", "p1/0"),
        edge("w1", "writes", "p1/1", "p0/0"),
        edge("c3", "calls", "p0/2", "p1/2"),
        edge("w2", "writes", "p1/2", "p0/1"),
        edge("one", "calls", "p0/0", "p2/0"),
        edge("in0", "calls", "p0/0", "p0/1"),
        edge("loop0", "calls", "p0/2", "p0/2"),
        edge("in1", "reads_from", "p1/0", "p1/1"),
        edge("loop1", "writes", "p1/0", "p1/0"),
        edge("loopa", "calls", "p2/0", "p2/0"),
        edge("loopb", "reads_from", "p2/0", "p2/0"),
    ]})
}

fn by_kind(edges: &[&Value]) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for e in edges {
        *out.entry(e["kind"].as_str().unwrap().to_string())
            .or_insert(0) += 1;
    }
    out
}

/// The routes of `scene` checked against the edges of `graph`. `up` maps a graph node to the id of the box that shows it: the
/// node itself, or a box (a collapsed container, a lens group) that holds it; the parents of the boxes are the scene's.
/// Where the two ends of an edge are shown by boxes that are not siblings, both go up to the children of their lowest common
/// box (the lifting), and the edges that did not end where they were drawn are merged by pair.
fn check(scene: &Value, graph: &Value, up: &dyn Fn(&str) -> String) {
    let parent: BTreeMap<String, Option<String>> = scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            (
                n["id"].as_str().unwrap().to_string(),
                n["parentId"].as_str().map(str::to_string),
            )
        })
        .collect();
    let path = |b: &str| -> Vec<String> {
        let mut out = vec![b.to_string()];
        while let Some(Some(p)) = parent.get(out.last().unwrap()) {
            out.push(p.clone());
        }
        out.reverse();
        out
    };
    // (source box, target box, edge) for every aggregated edge, by unordered pair, in the graph's order.
    let mut pairs: BTreeMap<(String, String), Vec<(String, String, &Value)>> = BTreeMap::new();
    for e in graph["edges"].as_array().unwrap() {
        let (s, t) = (e["source"].as_str().unwrap(), e["target"].as_str().unwrap());
        let (mut a, mut b) = (up(s), up(t));
        let moved = a != s || b != t;
        let (pa, pb) = (path(&a), path(&b));
        if parent[&a] != parent[&b] {
            let common = pa.iter().zip(&pb).take_while(|(x, y)| x == y).count();
            if common != pa.len() && common != pb.len() {
                a = pa[common].clone();
                b = pb[common].clone();
            }
        }
        let aggregated = a != s || b != t;
        if a == b && moved {
            continue; // inside one box: not drawn
        }
        if aggregated && a != b {
            let key = (a.clone().min(b.clone()), a.clone().max(b.clone()));
            pairs.entry(key).or_default().push((a, b, e));
        }
    }
    let routes = scene["routes"].as_array().unwrap();
    let mut seen = 0;
    for r in routes {
        let id = r["id"].as_str().unwrap();
        let (rs, rt) = (r["source"].as_str().unwrap(), r["target"].as_str().unwrap());
        let weight = r["weight"].as_u64().unwrap() as usize;
        let merged = pairs
            .values()
            .find(|list| list[0].2["id"] == id)
            .filter(|list| list.len() > 1);
        match merged {
            Some(list) => {
                seen += 1;
                // The route keeps the logical direction of its first edge.
                assert_eq!((rs, rt), (list[0].0.as_str(), list[0].1.as_str()), "{r}");
                let forward: Vec<&Value> = list.iter().filter(|x| x.0 == rs).map(|x| x.2).collect();
                let want = by_kind(&forward);
                let got: BTreeMap<String, usize> = r["kinds"]
                    .as_object()
                    .unwrap_or_else(|| panic!("a route of several edges has kinds: {r}"))
                    .iter()
                    .map(|(k, v)| (k.clone(), v.as_u64().unwrap() as usize))
                    .collect();
                assert_eq!(got, want, "{r}");
                assert_eq!(got.values().sum::<usize>(), weight, "{r}");
                assert_eq!(weight, forward.len(), "{r}");
                let keys: Vec<&String> = r["kinds"].as_object().unwrap().keys().collect();
                assert!(keys.windows(2).all(|w| w[0] < w[1]), "sorted: {r}");
                let backward: Vec<&Value> =
                    list.iter().filter(|x| x.0 != rs).map(|x| x.2).collect();
                let back = backward.len();
                assert_eq!(r["backWeight"].as_u64().unwrap_or(0) as usize, back, "{r}");
                // The other direction is counted by kind too, and has no key when there is none.
                if back == 0 {
                    assert!(r.get("backKinds").is_none(), "{r}");
                } else {
                    let got: BTreeMap<String, usize> = r["backKinds"]
                        .as_object()
                        .unwrap_or_else(|| panic!("edges both ways have backKinds: {r}"))
                        .iter()
                        .map(|(k, v)| (k.clone(), v.as_u64().unwrap() as usize))
                        .collect();
                    assert_eq!(got, by_kind(&backward), "{r}");
                    assert_eq!(got.values().sum::<usize>(), back, "{r}");
                }
            }
            None => assert!(
                r.get("kinds").is_none() && r.get("backKinds").is_none(),
                "a route of one edge has no kinds: {r}"
            ),
        }
    }
    let wanted = pairs.values().filter(|l| l.len() > 1).count();
    assert_eq!(seen, wanted, "every merged route is drawn: {routes:?}");
    assert!(wanted > 0, "the case has merged routes");
}

fn scene_of(snapshot: &Value) -> Value {
    let response = call(json!({"op": "scene", "snapshot": snapshot}));
    assert_eq!(response["ok"], true, "{response}");
    response["scene"].clone()
}

fn closed() -> Value {
    let imported = call(json!({"op": "import", "graph": graph(), "limit": 100,
        "options": {"levelOfDetail": {"depth": 0}}}));
    assert_eq!(imported["ok"], true, "{imported}");
    imported["snapshot"].clone()
}

#[test]
fn closed_packages_count_their_edges_by_kind() {
    let g = graph();
    let scene = scene_of(&closed());
    // Only the packages are drawn at depth 0.
    check(&scene, &g, &|n| n.split('/').next().unwrap().to_string());
    // Forward p0 to p1: c1, c2, c3 (calls) and r1 (reads_from); back: w1, w2.
    let route = scene["routes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == "c1")
        .unwrap();
    assert_eq!(route["kinds"], json!({"calls": 3, "reads_from": 1}));
    assert_eq!(route["weight"], 4);
    assert_eq!(route["backWeight"], 2);
    assert_eq!(route["backKinds"], json!({"writes": 2}));
}

#[test]
fn an_open_view_has_no_kinds_and_a_single_edge_route_omits_them() {
    let open = call(json!({"op": "import", "graph": graph(), "limit": 100}));
    let text = serde_json::to_string(&scene_of(&open["snapshot"])).unwrap();
    assert!(!text.contains("kinds"), "{text}");
    // Closed: the route of the single edge p0 to p2 has none.
    let scene = scene_of(&closed());
    let one = scene["routes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == "one")
        .unwrap();
    assert!(one.get("kinds").is_none(), "{one}");
}

#[test]
fn kinds_follow_a_filter() {
    let snapshot = closed();
    // Without calls: p0 to p1 stands for r1 (reads_from) forward and w1, w2 the other way.
    let filtered = call(
        json!({"op": "filter", "snapshot": snapshot, "hide": {"edgeKinds": ["calls"]},
        "expectedRevision": snapshot["revision"], "expectedLayoutVersion": snapshot["layoutVersion"]}),
    );
    assert_eq!(filtered["ok"], true, "{filtered}");
    let scene = scene_of(&filtered["snapshot"]);
    let routes = scene["routes"].as_array().unwrap();
    let route = routes
        .iter()
        .find(|r| r["source"] != r["target"] && r["backWeight"].as_u64().unwrap_or(0) > 0)
        .unwrap_or_else(|| panic!("a route of several edges: {routes:?}"));
    let total = route["weight"].as_u64().unwrap() + route["backWeight"].as_u64().unwrap();
    assert_eq!(total, 3, "{route}");
    let sum: u64 = route["kinds"]
        .as_object()
        .unwrap()
        .values()
        .map(|v| v.as_u64().unwrap())
        .sum();
    assert_eq!(sum, route["weight"].as_u64().unwrap(), "{route}");
    assert_eq!(route["backKinds"], json!({"writes": 2}), "{route}");
}

/// A lens that groups by node kind: the routes between the groups. Members of one kind: `fn`, of the other: `tbl`.
#[test]
fn a_lens_route_between_groups_counts_its_edges_by_kind() {
    let nodes: Vec<Value> = ["f1", "f2", "f3"]
        .iter()
        .map(|i| node(i, "fn", None))
        .chain(["t1", "t2"].iter().map(|i| node(i, "tbl", None)))
        .collect();
    let g = json!({"nodes": nodes, "edges": [
        edge("e1", "calls", "f1", "t1"),
        edge("e2", "reads_from", "f2", "t1"),
        edge("e3", "calls", "f1", "t2"),
        edge("e4", "writes", "t2", "f3"),
        edge("e5", "calls", "f1", "f2"),
        edge("e6", "calls", "f2", "f1"),
        edge("e7", "calls", "f3", "f3"),
        edge("e8", "reads_from", "t1", "t1"),
    ]});
    let lens = json!({"grouping": [{"by": "kind"}], "render": {"strategy": "layered", "as": "containers"}});
    let answer = call(json!({"op": "lens", "graph": g, "lens": lens}));
    assert_eq!(answer["ok"], true, "{answer}");
    let scene = &answer["scene"];
    let boxes: BTreeSet<String> = scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect();
    assert!(
        boxes.contains("kind:fn") && boxes.contains("kind:tbl"),
        "{boxes:?}"
    );
    // The edges between groups are lifted to the groups.
    check(scene, &g, &|n| n.to_string());
    let route = scene["routes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == "e1")
        .unwrap();
    assert_eq!(route["source"], "kind:fn");
    assert_eq!(route["kinds"], json!({"calls": 2, "reads_from": 1}));
    assert_eq!(route["weight"], 3);
    assert_eq!(route["backWeight"], 1);
    assert_eq!(route["backKinds"], json!({"writes": 1}));
}
