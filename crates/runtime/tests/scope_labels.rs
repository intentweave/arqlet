//! The `labels` scope (#587, step 5b, provisional): the nodes of some kinds, all of them or those reachable from anchors, certified
//! by blocks `on: "kind"` (counts and lists) like edges and children.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn call(request: Value) -> Value {
    serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap()
}

fn node(id: &str, kind: &str, parent: Option<&str>) -> Value {
    let mut n = json!({"id": id, "kind": kind, "label": id});
    if let Some(p) = parent {
        n["parentId"] = json!(p);
    }
    n
}

fn edge(id: &str, kind: &str, s: &str, t: Option<&str>) -> Value {
    let mut e = json!({"id": id, "kind": kind, "source": s});
    if let Some(t) = t {
        e["target"] = json!(t);
    }
    e
}

/// pkg > {m1, m2 (modules), f1 (flow)}, m1 > s1, m2 > s2 (signals), top level: m3 (module), s3 (signal), f2 (flow), h1, h2 (hw).
/// Among the kinds: a cycle (m1, m2, m3), a self-loop (m1, s3), parallel edges (m1 to m2), an edge to an id the store lacks and an
/// edge without a target.
fn graph() -> Value {
    json!({
        "nodes": [node("pkg", "pkg", None), node("m1", "module", Some("pkg")), node("m2", "module", Some("pkg")),
                  node("m3", "module", None), node("s1", "signal", Some("m1")), node("s2", "signal", Some("m2")),
                  node("s3", "signal", None), node("f1", "flow", Some("pkg")), node("f2", "flow", None),
                  node("h1", "hw", None), node("h2", "hw", None)],
        "edges": [
            edge("m1m2a", "calls", "m1", Some("m2")), edge("m1m2b", "owns", "m1", Some("m2")), edge("m2m3", "calls", "m2", Some("m3")),
            edge("m3m1", "calls", "m3", Some("m1")), edge("m1m1", "calls", "m1", Some("m1")),
            edge("m1s1", "has", "m1", Some("s1")), edge("s1s2", "drives", "s1", Some("s2")), edge("s2s3", "drives", "s2", Some("s3")),
            edge("s3s3", "drives", "s3", Some("s3")), edge("s3h1", "drives", "s3", Some("h1")), edge("h1m3", "reads", "h1", Some("m3")),
            edge("m2h2", "reads", "m2", Some("h2")), edge("h1h2", "reads", "h1", Some("h2")),
            edge("s1ghost", "drives", "s1", Some("nowhere")), edge("m3open", "calls", "m3", None),
            edge("f1m1", "uses", "f1", Some("m1")), edge("f1f2", "uses", "f1", Some("f2")), edge("pkgm1", "has", "pkg", Some("m1")),
        ]
    })
}

fn labels(kinds: &[&str], anchors: Option<&[&str]>, hops: Option<u64>) -> Value {
    let mut s = json!({"kind": "labels", "kinds": kinds});
    if let Some(a) = anchors {
        s["anchors"] = json!(a);
    }
    if let Some(h) = hops {
        s["hops"] = json!(h);
    }
    s
}

fn serve_with(
    session: &mut EngineSession,
    request: Value,
    graph: &Value,
    tamper: &dyn Fn(&mut Vec<Value>),
) -> Value {
    serve_counting(session, request, graph, tamper).0
}

/// Also the demands the host was asked.
fn serve_counting(
    session: &mut EngineSession,
    request: Value,
    graph: &Value,
    tamper: &dyn Fn(&mut Vec<Value>),
) -> (Value, Vec<Value>) {
    let mut blocks: Vec<Value> = Vec::new();
    let mut demands: Vec<Value> = Vec::new();
    for round in 0..80 {
        let mut r = request.clone();
        r["blocks"] = json!(blocks);
        r["round"] = json!(round);
        let answer = session.run_value(&r);
        if answer["error"] != "demand" {
            return (answer, demands);
        }
        demands.extend(
            answer["demand"]["blocks"]
                .as_array()
                .unwrap()
                .iter()
                .cloned(),
        );
        let loaded = call(
            json!({"op": "referenceBlocks", "graph": graph, "revision": 7,
            "demands": answer["demand"]["blocks"]}),
        );
        let mut new: Vec<Value> = loaded["blocks"].as_array().unwrap().clone();
        tamper(&mut new);
        blocks.extend(new);
    }
    panic!("the demand never ended");
}

fn serve(session: &mut EngineSession, request: Value, graph: &Value) -> Value {
    serve_with(session, request, graph, &|_| {})
}

fn open(graph: &Value, scope: &Value, extra: Value) -> (EngineSession, Value) {
    let mut session = EngineSession::default();
    let mut request = json!({"op": "openScope", "open": true, "scope": scope, "revision": 7});
    for (k, v) in extra.as_object().unwrap() {
        request[k] = v.clone();
    }
    let answer = serve(&mut session, request, graph);
    assert_eq!(answer["ok"], true, "{scope}: {answer}");
    (session, answer)
}

fn expand(s: &mut EngineSession, g: &Value, request: Value) -> Value {
    let mut r = json!({"op": "expandScope"});
    for (k, v) in request.as_object().unwrap() {
        r[k] = v.clone();
    }
    serve(s, r, g)
}

fn ids(v: &Value) -> BTreeSet<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_string())
        .collect()
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn state(v: &Value) -> Value {
    json!({"stubs": v["stubs"], "boundary": v["boundary"], "boundaryCounts": v["boundaryCounts"],
        "reparented": v["reparented"], "completeness": v["completeness"], "storeRevision": v["storeRevision"]})
}

fn snapshot_graph(s: &mut EngineSession) -> Value {
    let e = s.run_value(&json!({"op": "export"}));
    let g = &e["snapshot"]["sourceGraph"];
    let g = if g.is_null() {
        &e["snapshot"]["graph"]
    } else {
        g
    };
    let mut nodes: Vec<Value> = g["nodes"].as_array().unwrap().clone();
    let mut edges: Vec<Value> = g["edges"].as_array().unwrap().clone();
    nodes.sort_by_key(|n| n["id"].as_str().unwrap().to_string());
    edges.sort_by_key(|n| n["id"].as_str().unwrap().to_string());
    json!({"nodes": nodes, "edges": edges})
}

/// An independent evaluator of the scope: the nodes of the kinds; with anchors, those within `hops` edges (either direction) of an
/// anchor along paths whose nodes after the anchor are of the kinds.
fn members_of(
    g: &Value,
    kinds: &[&str],
    anchors: Option<&[&str]>,
    hops: usize,
) -> BTreeSet<String> {
    let kind_of: BTreeMap<&str, &str> = g["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| (n["id"].as_str().unwrap(), n["kind"].as_str().unwrap()))
        .collect();
    let wanted = |id: &str| kind_of.get(id).is_some_and(|k| kinds.contains(k));
    let Some(anchors) = anchors else {
        return kind_of
            .keys()
            .filter(|i| wanted(i))
            .map(|i| i.to_string())
            .collect();
    };
    let mut seen: BTreeSet<&str> = anchors
        .iter()
        .copied()
        .filter(|a| kind_of.contains_key(a))
        .collect();
    for _ in 0..hops {
        let mut add = Vec::new();
        for e in g["edges"].as_array().unwrap() {
            let s = e["source"].as_str().unwrap();
            let Some(t) = e["target"].as_str() else {
                continue;
            };
            if seen.contains(s) && wanted(t) && !seen.contains(t) {
                add.push(t);
            }
            if seen.contains(t) && wanted(s) && !seen.contains(s) {
                add.push(s);
            }
        }
        seen.extend(add);
    }
    seen.into_iter()
        .filter(|i| wanted(i))
        .map(str::to_string)
        .collect()
}

/// Any members' neighbourhood over any edge (what `at` with `hops` adds).
fn around(g: &Value, at: &[&str], hops: usize) -> BTreeSet<String> {
    let all: BTreeSet<&str> = g["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap())
        .collect();
    let mut seen: BTreeSet<&str> = at.iter().copied().filter(|a| all.contains(a)).collect();
    for _ in 0..hops {
        let mut add = Vec::new();
        for e in g["edges"].as_array().unwrap() {
            let s = e["source"].as_str().unwrap();
            let Some(t) = e["target"].as_str() else {
                continue;
            };
            if !all.contains(s) || !all.contains(t) {
                continue;
            }
            if seen.contains(s) && !seen.contains(t) {
                add.push(t);
            }
            if seen.contains(t) && !seen.contains(s) {
                add.push(s);
            }
        }
        seen.extend(add);
    }
    seen.into_iter().map(str::to_string).collect()
}

struct Expected {
    inner: BTreeSet<String>,
    boundary: BTreeSet<String>,
    stubs: BTreeSet<String>,
    reparented: BTreeSet<String>,
}

/// What the scope must say of itself, from the whole graph and the member set alone.
fn expected(g: &Value, members: &BTreeSet<String>) -> Expected {
    let parent: BTreeMap<&str, Option<&str>> = g["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| (n["id"].as_str().unwrap(), n["parentId"].as_str()))
        .collect();
    let mut x = Expected {
        inner: BTreeSet::new(),
        boundary: BTreeSet::new(),
        stubs: BTreeSet::new(),
        reparented: BTreeSet::new(),
    };
    for e in g["edges"].as_array().unwrap() {
        let s = e["source"].as_str().unwrap();
        let t = e["target"].as_str();
        let (si, ti) = (members.contains(s), t.is_some_and(|t| members.contains(t)));
        let name = e["id"].as_str().unwrap().to_string();
        if si && ti {
            x.inner.insert(name);
        } else if si || ti {
            x.boundary.insert(name);
            for end in [Some(s), t].into_iter().flatten() {
                if !members.contains(end) && parent.contains_key(end) {
                    x.stubs.insert(end.to_string());
                }
            }
        }
    }
    let mut chain: Vec<String> = members.iter().cloned().collect();
    chain.extend(x.stubs.iter().cloned());
    for id in chain {
        let mut at = parent[id.as_str()];
        while let Some(a) = at {
            if !members.contains(a) {
                x.stubs.insert(a.to_string());
            }
            at = parent[a];
        }
    }
    for m in members {
        if parent[m.as_str()].is_some_and(|p| !members.contains(p)) {
            x.reparented.insert(m.clone());
        }
    }
    x
}

/// The answer of a state (`openScope` or `expandScope`) against the independent evaluator and the exported graph of the session.
fn check_state(
    what: &str,
    g: &Value,
    s: &mut EngineSession,
    answer: &Value,
    members: &BTreeSet<String>,
) {
    let x = expected(g, members);
    let exported = snapshot_graph(s);
    assert_eq!(&ids(&exported["nodes"]), members, "{what}");
    assert_eq!(ids(&exported["edges"]), x.inner, "{what}");
    let listed: BTreeSet<String> = answer["boundary"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["edge"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(listed, x.boundary, "{what}");
    assert_eq!(ids(&answer["stubs"]), x.stubs, "{what}");
    let counted: u64 = answer["boundaryCounts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["count"].as_u64().unwrap())
        .sum();
    assert_eq!(counted as usize, x.boundary.len(), "{what}");
    let parentless: BTreeSet<String> = answer["reparented"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(parentless, x.reparented, "{what}");
    let complete = x.stubs.is_empty() && x.boundary.is_empty();
    assert_eq!(answer["completeness"]["complete"], complete, "{what}");
}

fn plain_scene(exported: &Value, n: usize) -> Value {
    let mut plain = EngineSession::default();
    let imported = plain.run_value(&json!({"op": "import", "graph": exported, "limit": n.max(1)}));
    assert_eq!(imported["ok"], true, "{imported}");
    plain.run_value(&json!({"op": "scene"}))
}

#[test]
fn members_edges_boundary_and_stubs_equal_the_independent_evaluator() {
    let g = graph();
    #[allow(clippy::type_complexity)]
    let cases: Vec<(Vec<&str>, Option<Vec<&str>>, Option<u64>)> = vec![
        (vec!["module"], None, None),
        (vec!["module", "signal"], None, None),
        (vec!["signal"], None, None),
        (vec!["pkg"], None, None),
        (vec!["hw", "flow"], None, None),
        (vec!["module"], Some(vec!["m1"]), Some(1)),
        (vec!["module"], Some(vec!["m1"]), None),
        (vec!["module"], Some(vec!["m1"]), Some(0)),
        (vec!["module"], Some(vec!["m1"]), Some(2)),
        (vec!["module", "signal"], Some(vec!["s1"]), Some(3)),
        (vec!["module", "signal"], Some(vec!["m3"]), Some(5)),
        // An anchor of another kind is no member: its neighbours of the kinds are.
        (vec!["module"], Some(vec!["pkg"]), Some(1)),
        (vec!["module"], Some(vec!["h1"]), Some(1)),
        (vec!["module"], Some(vec!["h1", "f1"]), Some(2)),
        (vec!["signal"], Some(vec!["m1"]), Some(1)),
        (vec!["signal"], Some(vec!["h1"]), Some(2)),
        // Another kind between the anchor and the member is not crossed.
        (vec!["signal"], Some(vec!["m3"]), Some(3)),
        (
            vec!["module", "signal"],
            Some(vec!["m1", "m2", "m3"]),
            Some(0),
        ),
        (vec!["hw"], Some(vec!["f2"]), Some(4)),
    ];
    for (kinds, anchors, hops) in cases {
        let what = format!("{kinds:?} {anchors:?} {hops:?}");
        let scope = labels(&kinds, anchors.as_deref(), hops);
        let (mut s, answer) = open(&g, &scope, json!({}));
        let members = members_of(&g, &kinds, anchors.as_deref(), hops.unwrap_or(1) as usize);
        check_state(&what, &g, &mut s, &answer, &members);
        // The drawing is that of an ordinary import of the same members.
        let exported = snapshot_graph(&mut s);
        assert_eq!(
            s.run_value(&json!({"op": "scene"})),
            plain_scene(&exported, members.len()),
            "{what}"
        );
        // A read at a member is partial exactly where an edge was cut.
        for id in &members {
            let d = s.run_value(&json!({"op": "details", "nodeId": id}));
            let cut = answer["boundary"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|b| b["member"] == *id)
                .count();
            assert_eq!(d["completeness"]["complete"], cut == 0, "{what} {id}");
        }
    }
}

/// Edges to nodes of other kinds are boundary entries with stubs, and every special edge across the border is told.
#[test]
fn the_border_tells_cycles_self_loops_parallel_unresolved_and_open_edges() {
    let g = graph();
    let (mut s, a) = open(&g, &labels(&["module"], None, None), json!({}));
    let by_edge: BTreeMap<String, &Value> = a["boundary"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["edge"].as_str().unwrap().to_string(), b))
        .collect();
    assert_eq!(by_edge["m3open"]["end"], "noTarget");
    assert_eq!(by_edge["m1s1"]["end"], "stub");
    assert_eq!(by_edge["m1s1"]["direction"], "out");
    assert_eq!(by_edge["h1m3"]["direction"], "in");
    assert_eq!(
        ids(&snapshot_graph(&mut s)["edges"]),
        set(&["m1m2a", "m1m2b", "m1m1", "m2m3", "m3m1"])
    );
    // The unresolved edge belongs to s1: it is across the border once the signals are members.
    let (_, b) = open(&g, &labels(&["signal"], None, None), json!({}));
    let unresolved = b["boundary"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["edge"] == "s1ghost")
        .unwrap();
    assert_eq!(unresolved["end"], "unresolved");
    assert!(b["boundaryCounts"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["end"] == "unresolved" && c["count"] == 1));
    // Ancestors are stubs of reason ancestor; the reparented members name their true parent.
    let reasons = |id: &str| {
        a["stubs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == id)
            .map(|s| s["reasons"].clone())
    };
    assert_eq!(reasons("pkg"), Some(json!(["ancestor", "boundary"])));
    assert_eq!(reasons("s1"), Some(json!(["boundary"])));
    assert_eq!(
        a["reparented"],
        json!([{"id": "m1", "parentId": "pkg"}, {"id": "m2", "parentId": "pkg"}])
    );
    // The members of no kind: an empty scope, complete.
    let r = call(
        json!({"op": "openScope", "scope": labels(&["nothing"], None, None), "revision": 7,
        "blocks": call(json!({"op": "referenceBlocks", "graph": g, "revision": 7,
            "demands": [{"on": "kind", "kinds": ["nothing"]}]}))["blocks"], "round": 1}),
    );
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["graph"], json!({"nodes": [], "edges": []}));
    // A session on it holds nothing, is complete, and can grow by kinds.
    let (mut empty, a) = open(&g, &labels(&["nothing"], None, None), json!({}));
    assert_eq!(a["completeness"]["complete"], true, "{a}");
    let more = expand(
        &mut empty,
        &g,
        json!({"moreKinds": ["flow"], "layout": "fresh"}),
    );
    assert_eq!(more["ok"], true, "{more}");
    assert_eq!(
        ids(&snapshot_graph(&mut empty)["nodes"]),
        set(&["f1", "f2"])
    );
}

#[test]
fn the_scope_key_is_canonical_and_bad_scopes_are_refused() {
    let g = graph();
    let key = |scope: Value| open(&g, &scope, json!({})).1["scopeKey"].clone();
    assert_eq!(
        key(labels(&["signal", "module", "module"], None, None)),
        r#"{"kind":"labels","kinds":["module","signal"]}"#
    );
    assert_eq!(
        key(labels(&["module"], None, None)),
        key(json!({"kinds": ["module"], "kind": "labels", "anchors": null, "hops": null}))
    );
    assert_eq!(
        key(labels(&["module"], Some(&["m2", "m1", "m1"]), None)),
        r#"{"anchors":["m1","m2"],"hops":1,"kind":"labels","kinds":["module"]}"#
    );
    assert_eq!(
        key(labels(&["module"], Some(&["m1"]), Some(1))),
        key(labels(&["module"], Some(&["m1"]), None))
    );
    for bad in [
        json!({"kind": "labels"}),
        json!({"kind": "labels", "kinds": []}),
        json!({"kind": "labels", "kinds": "module"}),
        json!({"kind": "labels", "kinds": [1]}),
        json!({"kind": "labels", "kinds": ["module"], "hops": 1}),
        json!({"kind": "labels", "kinds": ["module"], "anchors": []}),
        json!({"kind": "labels", "kinds": ["module"], "anchors": ["m1"], "hops": 17}),
        json!({"kind": "labels", "kinds": ["module"], "anchors": ["m1"], "hops": -1}),
        json!({"kind": "labels", "kinds": ["module"], "direction": "out"}),
    ] {
        let r = call(json!({"op": "openScope", "scope": bad, "revision": 7}));
        assert_eq!(r["error"], "scope", "{bad}: {r}");
    }
    let mut s = EngineSession::default();
    let r = serve(
        &mut s,
        json!({"op": "openScope", "open": true, "scope": labels(&["module"], Some(&["nope"]), None), "revision": 7}),
        &g,
    );
    assert_eq!(r["error"], "unknownAnchor", "{r}");
}

/// The demand is on kind (then on adjacency); the block answers with counts and ids; old adjacency blocks stay byte-identical.
#[test]
fn the_demand_and_the_block_and_old_blocks() {
    let g = graph();
    let first = call(
        json!({"op": "openScope", "scope": labels(&["signal", "module"], None, None), "revision": 7}),
    );
    assert_eq!(first["error"], "demand");
    assert_eq!(
        first["demand"]["blocks"],
        json!([{"on": "kind", "kinds": ["module", "signal"], "limit": 10000}])
    );
    let kinds = call(
        json!({"op": "referenceBlocks", "graph": g, "revision": 7, "demands": first["demand"]["blocks"]}),
    );
    let b = &kinds["blocks"][0];
    assert_eq!(b["kindCounts"], json!({"module": 3, "signal": 3}));
    assert_eq!(
        b["byKind"],
        json!({"module": ["m1", "m2", "m3"], "signal": ["s1", "s2", "s3"]})
    );
    assert!(b.get("more").is_none() && b["complete"] == true);
    let ids_of_nodes = ids(&b["nodes"]);
    assert!(ids_of_nodes.is_superset(&set(&["m1", "m2", "m3", "s1", "s2", "s3", "pkg"])));
    // The second round asks for the adjacency of the members.
    let second = call(
        json!({"op": "openScope", "scope": labels(&["signal", "module"], None, None), "revision": 7,
        "blocks": kinds["blocks"], "round": 1}),
    );
    assert_eq!(second["error"], "demand");
    assert_eq!(
        second["demand"]["blocks"],
        json!([{"on": "adjacency", "ids": ["m1", "m2", "m3", "s1", "s2", "s3"], "direction": "both"}])
    );
    // The adjacency block of the reference adapter has the old shape, with none of the new fields.
    let old = call(
        json!({"op": "referenceBlocks", "graph": g, "revision": 7, "demands": [{"on": "adjacency", "ids": ["m1"]}]}),
    );
    let keys: BTreeSet<&str> = old["blocks"][0]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        [
            "complete",
            "counts",
            "direction",
            "edges",
            "ids",
            "missing",
            "nodes",
            "on",
            "revision"
        ]
        .into_iter()
        .collect()
    );
    // A neighbourhood scope is served by the same blocks as before, and a labels scope by blocks that carry the new fields too.
    let r = call(
        json!({"op": "openScope", "scope": {"kind": "neighbourhood", "anchors": ["m1"], "hops": 0},
        "revision": 7, "blocks": old["blocks"], "round": 1}),
    );
    assert_eq!(r["ok"], true, "{r}");
    // An anchored labels scope asks for the adjacency of the anchors only (it needs no list of the kind).
    let anchored = call(
        json!({"op": "openScope", "scope": labels(&["module"], Some(&["m1"]), None), "revision": 7}),
    );
    assert_eq!(
        anchored["demand"]["blocks"],
        json!([{"on": "adjacency", "ids": ["m1"], "direction": "both"}])
    );
    // The stateless operation and a session give the same answer.
    let mut blocks: Vec<Value> = Vec::new();
    let stateless = (0..40)
        .find_map(|round| {
            let r = call(json!({"op": "openScope", "scope": labels(&["module"], None, None), "revision": 7, "blocks": blocks, "round": round}));
            if r["error"] != "demand" {
                return Some(r);
            }
            let loaded = call(json!({"op": "referenceBlocks", "graph": g, "revision": 7, "demands": r["demand"]["blocks"]}));
            blocks.extend(loaded["blocks"].as_array().unwrap().iter().cloned());
            None
        })
        .unwrap();
    let (_, session) = open(&g, &labels(&["module"], None, None), json!({}));
    assert_eq!(stateless["scopeKey"], session["scopeKey"]);
    assert_eq!(stateless["stubs"], session["stubs"]);
    assert_eq!(stateless["boundary"], session["boundary"]);
    assert_eq!(stateless["completeness"], session["completeness"]);
    // A request that names a kind of a block it does not answer, or no kinds at all.
    for demand in [
        json!({"on": "kind"}),
        json!({"on": "kind", "kinds": [1]}),
        json!({"on": "kind", "kinds": ["module"], "limit": "x"}),
    ] {
        let r =
            call(json!({"op": "referenceBlocks", "graph": g, "revision": 7, "demands": [demand]}));
        assert_eq!(r["error"], "demands", "{r}");
    }
}

/// Paging: the demand names at most `maxDemand` ids a round; the pages and chunks give the same answer as one block.
#[test]
fn large_kinds_are_paged_within_max_demand() {
    let g = graph();
    let scope = labels(&["module", "signal"], None, None);
    let (_, whole) = open(&g, &scope, json!({}));
    for limit in [1u64, 2, 3, 4] {
        let mut s = EngineSession::default();
        let (answer, demands) = serve_counting(
            &mut s,
            json!({"op": "openScope", "open": true, "scope": scope, "revision": 7, "maxDemand": limit}),
            &g,
            &|_| {},
        );
        assert_eq!(answer["ok"], true, "{limit}: {answer}");
        assert_eq!(state(&answer), state(&whole), "{limit}");
        for d in &demands {
            match d["on"].as_str().unwrap() {
                "kind" => assert_eq!(d["limit"], limit),
                _ => assert!(
                    d["ids"].as_array().unwrap().len() as u64 <= limit,
                    "{limit}: {d}"
                ),
            }
        }
        assert!(
            answer["rounds"].as_u64().unwrap() > 2 || limit >= 3,
            "{limit}: {}",
            answer["rounds"]
        );
    }
    // A page that continues has `more`, names a cursor in the next demand, and the last page ends the kind.
    let first = call(
        json!({"op": "openScope", "scope": labels(&["module"], None, None), "revision": 7, "maxDemand": 2}),
    );
    let page = call(
        json!({"op": "referenceBlocks", "graph": g, "revision": 7, "demands": first["demand"]["blocks"]}),
    );
    assert_eq!(page["blocks"][0]["byKind"], json!({"module": ["m1", "m2"]}));
    assert_eq!(page["blocks"][0]["more"], json!(["module"]));
    assert_eq!(page["blocks"][0]["kindCounts"], json!({"module": 3}));
    let next = call(
        json!({"op": "openScope", "scope": labels(&["module"], None, None), "revision": 7, "maxDemand": 2,
        "blocks": page["blocks"], "round": 1}),
    );
    assert_eq!(
        next["demand"]["blocks"],
        json!([{"on": "kind", "kinds": ["module"], "limit": 2, "after": {"module": "m2"}}])
    );
    // A host that says a page continues and lists nothing, or ends a kind short of its count, is refused.
    let mut empty = page["blocks"].clone();
    empty[0]["byKind"] = json!({"module": []});
    let r = call(
        json!({"op": "openScope", "scope": labels(&["module"], None, None), "revision": 7, "blocks": empty, "round": 1}),
    );
    assert_eq!(r["error"], "blockMismatch", "{r}");
    let mut short = page["blocks"].clone();
    short[0].as_object_mut().unwrap().remove("more");
    let r = call(
        json!({"op": "openScope", "scope": labels(&["module"], None, None), "revision": 7, "blocks": short, "round": 1}),
    );
    assert_eq!(r["error"], "blockMismatch", "{r}");
    assert!(r["message"].as_str().unwrap().contains("counts 3"), "{r}");
    // A host that answers the next page with the page it gave before (it ignored the cursor `after`) is refused, instead of being
    // asked for the same page for ever.
    let mut again = page["blocks"].as_array().unwrap().clone();
    again.push(again[0].clone());
    let r = call(
        json!({"op": "openScope", "scope": labels(&["module"], None, None), "revision": 7, "maxDemand": 2, "blocks": again, "round": 2}),
    );
    assert_eq!(r["error"], "blockMismatch", "{r}");
    assert!(
        r["message"].as_str().unwrap().contains("beyond the cursor"),
        "{r}"
    );
    // The same through the loop of a host that ignores `after`.
    let mut s = EngineSession::default();
    let mut request = json!({"op": "openScope", "open": true, "scope": labels(&["module"], None, None), "revision": 7, "maxDemand": 2});
    let mut blocks: Vec<Value> = Vec::new();
    let mut refused = None;
    for round in 0..6 {
        request["round"] = json!(round);
        request["blocks"] = json!(blocks);
        let r = s.run_value(&request);
        if r["error"] != "demand" {
            refused = Some(r);
            break;
        }
        let mut stale = r["demand"]["blocks"].clone();
        for d in stale.as_array_mut().unwrap() {
            d.as_object_mut().unwrap().remove("after");
        }
        let loaded =
            call(json!({"op": "referenceBlocks", "graph": g, "revision": 7, "demands": stale}));
        blocks.extend(loaded["blocks"].as_array().unwrap().iter().cloned());
    }
    let r = refused.expect("the loop ended");
    assert_eq!(r["error"], "blockMismatch", "{r}");
}

/// A block that is not on a kind and has no `ids` is malformed, as it was before blocks on kinds existed.
#[test]
fn an_adjacency_block_without_ids_is_malformed() {
    let r = call(
        json!({"op": "openScope", "scope": {"kind": "neighbourhood", "anchors": ["m1"], "hops": 1}, "revision": 7,
        "blocks": [{"on": "adjacency", "revision": 7}], "round": 1}),
    );
    assert_eq!(r["error"], "blockMismatch", "{r}");
    assert!(
        r["message"]
            .as_str()
            .unwrap()
            .contains("missing field `ids`"),
        "{r}"
    );
}

/// A host that lies about a kind is refused with `blockMismatch`, and nothing is applied.
#[test]
fn a_host_that_tampers_with_the_kind_blocks_is_refused() {
    let g = graph();
    let s1 = node("s1", "signal", Some("m1"));
    let m1 = node("m1", "module", Some("pkg"));
    let pkg = node("pkg", "pkg", None);
    let tampers: Vec<(&str, Box<dyn Fn(&mut Vec<Value>)>)> = vec![
        (
            "count above the list",
            Box::new(|b| each_kind(b, |k| k["kindCounts"]["module"] = json!(4))),
        ),
        (
            "count below the list",
            Box::new(|b| each_kind(b, |k| k["kindCounts"]["module"] = json!(2))),
        ),
        (
            "list drops a node, count stays",
            Box::new(|b| each_kind(b, |k| k["byKind"]["module"] = json!(["m1", "m2"]))),
        ),
        (
            "list and count drop a node that other blocks carry",
            Box::new(|b| {
                each_kind(b, |k| {
                    k["byKind"]["module"] = json!(["m1", "m2"]);
                    k["kindCounts"]["module"] = json!(2);
                })
            }),
        ),
        (
            "a node of another kind listed",
            Box::new(move |b| {
                let s1 = s1.clone();
                each_kind(b, move |k| {
                    k["nodes"].as_array_mut().unwrap().push(s1.clone());
                    k["byKind"]["module"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!("s1"));
                    k["kindCounts"]["module"] = json!(4);
                })
            }),
        ),
        (
            "an invented id",
            Box::new(|b| {
                each_kind(b, |k| {
                    k["byKind"]["module"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!("zz"));
                    k["kindCounts"]["module"] = json!(4);
                })
            }),
        ),
        (
            "a node listed twice",
            Box::new(|b| {
                each_kind(b, |k| {
                    k["byKind"]["module"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!("m1"));
                    k["kindCounts"]["module"] = json!(4);
                })
            }),
        ),
        (
            "edges in a kind block",
            Box::new(|b| {
                each_kind(b, |k| {
                    k["edges"] = json!([edge("e", "x", "m1", Some("m2"))])
                })
            }),
        ),
        (
            "a count for a kind that was not asked",
            Box::new(|b| each_kind(b, |k| k["kindCounts"]["hw"] = json!(2))),
        ),
        (
            "no count",
            Box::new(|b| {
                each_kind(b, |k| {
                    k["kindCounts"].as_object_mut().unwrap().remove("module");
                })
            }),
        ),
        (
            "two blocks disagree on the count",
            Box::new(|b| {
                let copy = b.iter().find(|x| x["on"] == "kind").cloned();
                if let Some(mut copy) = copy {
                    copy["kindCounts"]["module"] = json!(5);
                    b.push(copy);
                }
            }),
        ),
        (
            "a page with more to come that lists nothing",
            Box::new(|b| {
                each_kind(b, |k| {
                    k["more"] = json!(["module"]);
                    k["byKind"]["module"] = json!([]);
                })
            }),
        ),
        (
            "a node that is not of the block's own parent chain",
            Box::new(move |b| {
                let (m1, pkg) = (m1.clone(), pkg.clone());
                each_kind(b, move |k| {
                    let nodes = k["nodes"].as_array_mut().unwrap();
                    nodes.retain(|n| n["id"] != "pkg");
                    assert!(m1["parentId"] == "pkg" && pkg["id"] == "pkg");
                })
            }),
        ),
    ];
    for (what, tamper) in tampers {
        let mut s = EngineSession::default();
        let before = s.run_value(&json!({"op": "export"}));
        let r = serve_with(
            &mut s,
            json!({"op": "openScope", "open": true, "scope": labels(&["module"], None, None), "revision": 7}),
            &g,
            &*tamper,
        );
        assert_eq!(r["ok"], false, "{what}: {r}");
        assert_eq!(r["error"], "blockMismatch", "{what}: {r}");
        assert_eq!(s.run_value(&json!({"op": "export"})), before, "{what}");
    }
    // On an expansion by kind: the session is unchanged, and a node the session holds that the list lacks is told.
    let (mut s, _) = open(&g, &labels(&["module"], None, None), json!({}));
    let before = s.run_value(&json!({"op": "export"}));
    for tamper in [
        Box::new(|b: &mut Vec<Value>| each_kind(b, |k| k["kindCounts"]["signal"] = json!(5)))
            as Box<dyn Fn(&mut Vec<Value>)>,
        Box::new(|b| {
            each_kind(b, |k| {
                k["byKind"]["signal"] = json!(["s2", "s3"]);
                k["kindCounts"]["signal"] = json!(2);
            })
        }),
    ] {
        let r = serve_with(
            &mut s,
            json!({"op": "expandScope", "moreKinds": ["signal"]}),
            &g,
            &*tamper,
        );
        assert_eq!(r["error"], "blockMismatch", "{r}");
        assert_eq!(s.run_value(&json!({"op": "export"})), before);
    }
    // The session holds the signal s1 (it joined by `at`), the host's list lacks it and the blocks do not carry it.
    let (mut held, _) = open(&g, &labels(&["module"], None, None), json!({}));
    assert_eq!(expand(&mut held, &g, json!({"at": ["s1"]}))["ok"], true);
    let before = held.run_value(&json!({"op": "export"}));
    let r = serve_with(
        &mut held,
        json!({"op": "expandScope", "moreKinds": ["signal"]}),
        &g,
        &|b| {
            each_kind(b, |k| {
                k["byKind"]["signal"] = json!(["s3"]);
                k["kindCounts"]["signal"] = json!(1);
                k["nodes"]
                    .as_array_mut()
                    .unwrap()
                    .retain(|n| n["id"] != "s1" && n["id"] != "s2");
            })
        },
    );
    assert_eq!(r["error"], "blockMismatch", "{r}");
    assert!(r["message"].as_str().unwrap().contains("s1"), "{r}");
    assert_eq!(held.run_value(&json!({"op": "export"})), before);
}

fn each_kind(blocks: &mut [Value], f: impl Fn(&mut Value)) {
    for b in blocks.iter_mut().filter(|b| b["on"] == "kind") {
        f(b);
    }
}

#[test]
fn a_block_of_another_revision_is_stale() {
    let g = graph();
    let first =
        call(json!({"op": "openScope", "scope": labels(&["module"], None, None), "revision": 7}));
    let block = call(
        json!({"op": "referenceBlocks", "graph": g, "revision": 8, "demands": first["demand"]["blocks"]}),
    );
    let r = call(
        json!({"op": "openScope", "scope": labels(&["module"], None, None), "revision": 7, "blocks": block["blocks"], "round": 1}),
    );
    assert_eq!(r["error"], "stale", "{r}");
    // On an expansion, also for a request that names another store revision.
    let (mut s, _) = open(&g, &labels(&["module"], None, None), json!({}));
    let before = s.run_value(&json!({"op": "export"}));
    let r = s.run_value(&json!({"op": "expandScope", "moreKinds": ["signal"], "storeRevision": 9}));
    assert_eq!(r["error"], "stale", "{r}");
    let first = s.run_value(&json!({"op": "expandScope", "moreKinds": ["signal"]}));
    assert_eq!(first["demand"]["blocks"][0]["on"], "kind");
    let old = call(
        json!({"op": "referenceBlocks", "graph": g, "revision": 6, "demands": first["demand"]["blocks"]}),
    );
    let r = s.run_value(
        &json!({"op": "expandScope", "moreKinds": ["signal"], "blocks": old["blocks"], "round": 1}),
    );
    assert_eq!(r["error"], "stale", "{r}");
    assert_eq!(s.run_value(&json!({"op": "export"})), before);
}

/// Expanding by kinds equals opening the scope with those kinds at once (state, graph and, with a fresh layout, the scene).
#[test]
fn expanding_by_kinds_equals_opening_the_larger_scope() {
    let g = graph();
    let cases: Vec<(Value, Value, Value)> = vec![
        (
            labels(&["module"], None, None),
            json!({"moreKinds": ["signal"]}),
            labels(&["module", "signal"], None, None),
        ),
        (
            labels(&["module"], None, None),
            json!({"moreKinds": ["signal", "hw", "flow"]}),
            labels(&["module", "signal", "hw", "flow"], None, None),
        ),
        (
            labels(&["module"], None, None),
            json!({"moreKinds": ["module", "pkg"]}),
            labels(&["module", "pkg"], None, None),
        ),
        (
            labels(&["module"], Some(&["m1"]), Some(1)),
            json!({"moreKinds": ["signal"]}),
            labels(&["module", "signal"], Some(&["m1"]), Some(1)),
        ),
        (
            labels(&["module"], Some(&["m1"]), Some(2)),
            json!({"moreKinds": ["signal"]}),
            labels(&["module", "signal"], Some(&["m1"]), Some(2)),
        ),
        (
            labels(&["module"], Some(&["h1"]), Some(2)),
            json!({"moreKinds": ["signal", "hw"]}),
            labels(&["module", "signal", "hw"], Some(&["h1"]), Some(2)),
        ),
        (
            labels(&["signal"], Some(&["m1"]), Some(2)),
            json!({"moreKinds": ["module"]}),
            labels(&["signal", "module"], Some(&["m1"]), Some(2)),
        ),
        (
            labels(&["module"], Some(&["pkg"]), Some(3)),
            json!({"moreKinds": ["flow", "signal"]}),
            labels(&["module", "flow", "signal"], Some(&["pkg"]), Some(3)),
        ),
    ];
    for (opened, expansion, larger) in cases {
        for fresh in [true, false] {
            let what = format!("{opened} + {expansion} fresh={fresh}");
            let (mut s, first) = open(&g, &opened, json!({}));
            let mut request = expansion.clone();
            if fresh {
                request["layout"] = json!("fresh");
            }
            let answer = expand(&mut s, &g, request);
            assert_eq!(answer["ok"], true, "{what}: {answer}");
            let (mut direct, d) = open(&g, &larger, json!({}));
            assert_eq!(state(&answer), state(&d), "{what}");
            assert_eq!(answer["scope"], opened, "{what}");
            assert_eq!(answer["scopeKey"], first["scopeKey"], "{what}");
            assert_eq!(
                snapshot_graph(&mut s),
                snapshot_graph(&mut direct),
                "{what}"
            );
            let se = s.run_value(&json!({"op": "scene"}));
            let de = direct.run_value(&json!({"op": "scene"}));
            if fresh {
                assert_eq!(se, de, "{what}");
            } else {
                assert_eq!(
                    ids(&se["scene"]["nodes"]),
                    ids(&de["scene"]["nodes"]),
                    "{what}"
                );
                assert!(
                    se["conflicts"].as_array().is_none_or(Vec::is_empty),
                    "{what}"
                );
            }
        }
    }
    // Nothing new, or only kinds the scope declares: nothing changes, not even the revision.
    let (mut s, _) = open(&g, &labels(&["module"], None, None), json!({}));
    let before = s.run_value(&json!({"op": "export"}));
    for request in [
        json!({"moreKinds": ["module"]}),
        json!({"moreKinds": ["module", "nothing"]}),
        json!({"at": ["m1"]}),
    ] {
        let r = expand(&mut s, &g, request.clone());
        assert_eq!(r["ok"], true, "{request}: {r}");
        assert_eq!(r["expanded"], false, "{request}: {r}");
    }
    assert_eq!(s.run_value(&json!({"op": "export"})), before);
}

/// Kinds added in several steps equal opening the scope with all of them at once: a node reachable only through the kinds of an
/// earlier step is found by a later one (also after an export and a load, which keep the earlier `moreKinds`).
#[test]
fn expanding_by_kinds_in_steps_equals_opening_the_larger_scope() {
    let g = graph();
    // (declared, anchors, hops, the steps of moreKinds): signal nodes are reached through module m1 from the flow f1, hw nodes
    // through signal s3 or module m3.
    let cases: Vec<(Vec<&str>, Vec<&str>, u64, Vec<Vec<&str>>)> = vec![
        (
            vec!["flow"],
            vec!["f1"],
            3,
            vec![vec!["module"], vec!["signal"]],
        ),
        (
            vec!["flow"],
            vec!["f1"],
            4,
            vec![vec!["module"], vec!["signal"], vec!["hw"]],
        ),
        (
            vec!["flow"],
            vec!["f1"],
            5,
            vec![vec!["module"], vec!["signal"], vec!["hw"], vec!["pkg"]],
        ),
        (
            vec!["module"],
            vec!["m1"],
            4,
            vec![vec!["signal"], vec!["hw"], vec!["signal"]],
        ),
    ];
    for (kinds, anchors, hops, steps) in cases {
        for fresh in [true, false] {
            for reload in [false, true] {
                let what =
                    format!("{kinds:?} {anchors:?} {hops} {steps:?} fresh={fresh} reload={reload}");
                let opened = labels(&kinds, Some(&anchors), Some(hops));
                let (mut s, _) = open(&g, &opened, json!({}));
                let mut all: Vec<&str> = kinds.clone();
                let mut last = Value::Null;
                for (i, step) in steps.iter().enumerate() {
                    if reload && i > 0 {
                        let exported = s.run_value(&json!({"op": "export"}));
                        let mut replica = EngineSession::default();
                        let loaded = replica
                            .run_value(&json!({"op": "load", "snapshot": exported["snapshot"]}));
                        assert_eq!(loaded["ok"], true, "{what}: {loaded}");
                        s = replica;
                    }
                    let mut request = json!({"moreKinds": step});
                    if fresh {
                        request["layout"] = json!("fresh");
                    }
                    let answer = expand(&mut s, &g, request);
                    assert_eq!(answer["ok"], true, "{what} step {i}: {answer}");
                    if answer["expanded"] != false {
                        last = answer;
                    }
                    for k in step {
                        if !all.contains(k) {
                            all.push(k);
                        }
                    }
                }
                let (mut direct, d) =
                    open(&g, &labels(&all, Some(&anchors), Some(hops)), json!({}));
                assert_eq!(state(&last), state(&d), "{what}");
                assert_eq!(
                    snapshot_graph(&mut s),
                    snapshot_graph(&mut direct),
                    "{what}"
                );
                if fresh {
                    assert_eq!(
                        s.run_value(&json!({"op": "scene"})),
                        direct.run_value(&json!({"op": "scene"})),
                        "{what}"
                    );
                }
                let exported = s.run_value(&json!({"op": "export"}));
                let recorded: Vec<Value> = exported["snapshot"]["partial"]["expansions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|e| e.get("moreKinds").cloned())
                    .collect();
                assert!(!recorded.is_empty(), "{what}: the record carries moreKinds");
            }
        }
    }
}

/// Expanding at nodes with hops (any kind, as for a neighbourhood), and by kinds together with it, equals the independent evaluator.
#[test]
fn expanding_at_nodes_equals_the_evaluator() {
    let g = graph();
    #[allow(clippy::type_complexity)]
    let cases: Vec<(Value, Value, Vec<&str>, Option<(Vec<&str>, usize)>)> = vec![
        // (opened, expansion, the kinds of the opened scope with anchors, at and hops)
        (
            labels(&["module"], None, None),
            json!({"at": ["f1"]}),
            vec!["module"],
            Some((vec!["f1"], 0)),
        ),
        (
            labels(&["module"], None, None),
            json!({"at": ["f1"], "hops": 1}),
            vec!["module"],
            Some((vec!["f1"], 1)),
        ),
        (
            labels(&["module"], None, None),
            json!({"at": ["h1", "s3"], "hops": 2}),
            vec!["module"],
            Some((vec!["h1", "s3"], 2)),
        ),
        (
            labels(&["module"], None, None),
            json!({}),
            vec!["module"],
            Some((vec!["pkg", "s1", "f1", "h1", "h2"], 0)),
        ),
        (
            labels(&["signal"], None, None),
            json!({"at": ["s3"], "hops": 1, "direction": "out"}),
            vec!["signal"],
            Some((vec!["s3"], 1)),
        ),
        (
            labels(&["module"], Some(&["m1"]), Some(1)),
            json!({"at": ["m3"], "hops": 1}),
            vec!["module"],
            Some((vec!["m3"], 1)),
        ),
    ];
    for (opened, expansion, _, at) in cases {
        for fresh in [true, false] {
            let what = format!("{opened} + {expansion} fresh={fresh}");
            let kinds: Vec<&str> = opened["kinds"]
                .as_array()
                .unwrap()
                .iter()
                .map(|k| k.as_str().unwrap())
                .collect();
            let anchors: Option<Vec<&str>> = opened["anchors"]
                .as_array()
                .map(|a| a.iter().map(|k| k.as_str().unwrap()).collect());
            let hops = opened["hops"].as_u64().unwrap_or(1) as usize;
            let (mut s, _) = open(&g, &opened, json!({}));
            let mut request = expansion.clone();
            if fresh {
                request["layout"] = json!("fresh");
            }
            let answer = expand(&mut s, &g, request);
            assert_eq!(answer["ok"], true, "{what}: {answer}");
            let mut members = members_of(&g, &kinds, anchors.as_deref(), hops);
            let (at, h) = at.clone().unwrap();
            let mut add = around(&g, &at, h);
            if expansion["direction"] == "out" {
                add = BTreeSet::new();
                let mut seen: BTreeSet<String> = at.iter().map(|a| a.to_string()).collect();
                for e in g["edges"].as_array().unwrap() {
                    if seen.contains(e["source"].as_str().unwrap()) {
                        if let Some(t) = e["target"].as_str() {
                            add.insert(t.to_string());
                        }
                    }
                }
                add.append(&mut seen);
            }
            members.extend(add);
            check_state(&what, &g, &mut s, &answer, &members);
            if fresh {
                let exported = snapshot_graph(&mut s);
                assert_eq!(
                    s.run_value(&json!({"op": "scene"})),
                    plain_scene(&exported, members.len()),
                    "{what}"
                );
            }
        }
    }
    // Both at once: the union.
    let (mut s, _) = open(&g, &labels(&["module"], None, None), json!({}));
    let answer = expand(
        &mut s,
        &g,
        json!({"at": ["h1"], "hops": 1, "moreKinds": ["flow"], "layout": "fresh"}),
    );
    assert_eq!(answer["ok"], true, "{answer}");
    let mut members = members_of(&g, &["module", "flow"], None, 0);
    members.extend(around(&g, &["h1"], 1));
    check_state("at and moreKinds", &g, &mut s, &answer, &members);
    let exported = s.run_value(&json!({"op": "export"}));
    assert_eq!(
        exported["snapshot"]["partial"]["expansions"],
        json!([{"at": ["h1"], "hops": 1, "moreKinds": ["flow"]}])
    );
}

#[test]
fn expansion_parameters_of_the_other_kinds_are_refused() {
    let g = graph();
    let (mut s, _) = open(&g, &labels(&["module"], None, None), json!({}));
    let before = s.run_value(&json!({"op": "export"}));
    for request in [
        json!({"op": "expandScope", "depth": 1}),
        json!({"op": "expandScope", "moreDepth": 1}),
        json!({"op": "expandScope", "moreHops": 1}),
        json!({"op": "expandScope", "moreKinds": []}),
        json!({"op": "expandScope", "moreKinds": "signal"}),
        json!({"op": "expandScope", "moreKinds": [1]}),
        json!({"op": "expandScope", "moreKinds": ["signal"], "hops": 1}),
        json!({"op": "expandScope", "moreKinds": ["signal"], "direction": "out"}),
        json!({"op": "expandScope", "hops": 17, "at": ["m1"]}),
        json!({"op": "expandScope", "at": [1]}),
    ] {
        let r = s.run_value(&request);
        assert_eq!(r["error"], "scope", "{request}: {r}");
    }
    assert_eq!(s.run_value(&json!({"op": "export"})), before);
    let r = s.run_value(&json!({"op": "expandScope", "at": ["nope"]}));
    assert_eq!(r["error"], "demand");
    let r = expand(&mut s, &g, json!({"at": ["nope"]}));
    assert_eq!(r["error"], "unknownAnchor", "{r}");
    // The other kinds of scope refuse moreKinds.
    let (mut hood, _) = open(
        &g,
        &json!({"kind": "neighbourhood", "anchors": ["m1"], "hops": 1}),
        json!({}),
    );
    let (mut tree, _) = open(
        &g,
        &json!({"kind": "subtree", "root": "pkg", "depth": 0}),
        json!({}),
    );
    for session in [&mut hood, &mut tree] {
        let r = session.run_value(&json!({"op": "expandScope", "moreKinds": ["signal"]}));
        assert_eq!(r["error"], "scope", "{r}");
    }
}

/// Eviction on a labels scope: the declared scope is pinned; what an expansion brought goes, and the state is that of the declared
/// scope opened at once; a session with a budget makes room.
#[test]
fn eviction_on_a_labels_scope() {
    let g = graph();
    for (declared, expansion) in [
        (
            labels(&["module"], None, None),
            vec![
                json!({"moreKinds": ["signal", "flow"]}),
                json!({"at": ["h1"], "hops": 1}),
            ],
        ),
        (
            labels(&["module"], Some(&["h1"]), Some(1)),
            vec![json!({"moreKinds": ["signal"]}), json!({"at": ["f1"]})],
        ),
        (
            labels(&["module", "signal"], Some(&["m1"]), Some(1)),
            vec![json!({"at": ["h1"], "hops": 2})],
        ),
    ] {
        for fresh in [false, true] {
            let what = format!("{declared} fresh={fresh}");
            let layout = if fresh { "fresh" } else { "patch" };
            let (mut s, _) = open(&g, &declared, json!({}));
            let (mut base, d) = open(&g, &declared, json!({}));
            for e in &expansion {
                let mut e = e.clone();
                e["layout"] = json!(layout);
                assert_eq!(expand(&mut s, &g, e)["ok"], true, "{what}");
            }
            let bigger = snapshot_graph(&mut s);
            assert!(
                bigger["nodes"].as_array().unwrap().len()
                    > snapshot_graph(&mut base)["nodes"].as_array().unwrap().len(),
                "{what}"
            );
            let r = s.run_value(&json!({"op": "evictScope", "keep": [], "layout": layout}));
            assert_eq!(r["ok"], true, "{what}: {r}");
            assert_eq!(r["changed"], true, "{what}");
            assert_eq!(state(&r), state(&d), "{what}");
            assert_eq!(snapshot_graph(&mut s), snapshot_graph(&mut base), "{what}");
            if fresh {
                assert_eq!(
                    s.run_value(&json!({"op": "scene"})),
                    base.run_value(&json!({"op": "scene"})),
                    "{what}"
                );
            }
            // The declared members are pinned; dropping one is refused.
            let declared_members = ids(&snapshot_graph(&mut s)["nodes"]);
            let one = declared_members.iter().next().unwrap().clone();
            let r = s.run_value(&json!({"op": "evictScope", "drop": [one]}));
            assert_eq!(r["error"], "pinned", "{what}: {r}");
            // Evicting again is nothing, and expanding again gives back what was evicted (state equality).
            let again = s.run_value(&json!({"op": "evictScope", "keep": []}));
            assert_eq!(again["changed"], false, "{what}");
            for e in &expansion {
                assert_eq!(expand(&mut s, &g, e.clone())["ok"], true, "{what}");
            }
            assert_eq!(snapshot_graph(&mut s), bigger, "{what}");
        }
    }
    // A budget in nodes: the declared three modules and the flow f1 (4); then the three signals come (7 > 6): f1 is the farthest
    // unpinned member and goes in the same change.
    let (mut s, _) = open(
        &g,
        &labels(&["module"], None, None),
        json!({"budget": {"nodes": 6}}),
    );
    let a = expand(&mut s, &g, json!({"at": ["f1"]}));
    assert_eq!(a["ok"], true, "{a}");
    assert!(a.get("evicted").is_none(), "{a}");
    let b = expand(&mut s, &g, json!({"moreKinds": ["signal"]}));
    assert_eq!(b["ok"], true, "{b}");
    assert_eq!(b["evicted"], json!(["f1"]));
    assert_eq!(b["scopeSize"]["nodes"], 6);
    assert_eq!(
        ids(&snapshot_graph(&mut s)["nodes"]),
        members_of(&g, &["module", "signal"], None, 0)
    );
    // A budget that cannot hold the declared scope, or the pinned part of an expansion, is refused.
    let mut small = EngineSession::default();
    let r = serve(
        &mut small,
        json!({"op": "openScope", "open": true, "scope": labels(&["module"], None, None), "revision": 7, "budget": {"nodes": 2}}),
        &g,
    );
    assert_eq!(r["error"], "budget", "{r}");
    let (mut tight, _) = open(
        &g,
        &labels(&["module"], None, None),
        json!({"budget": {"nodes": 5}}),
    );
    let before = tight.run_value(&json!({"op": "export"}));
    let r = expand(&mut tight, &g, json!({"moreKinds": ["signal"]}));
    assert_eq!(r["error"], "budget", "{r}");
    assert_eq!(tight.run_value(&json!({"op": "export"})), before);
}

/// Text path against value path, block order and padding, and the state of a session that is exported and loaded again.
#[test]
fn text_and_value_paths_block_order_padding_export_and_load() {
    let g = graph();
    for scope in [
        labels(&["module", "signal"], None, None),
        labels(&["module"], Some(&["h1"]), Some(2)),
    ] {
        let go = |text: bool| {
            let mut s = EngineSession::default();
            let mut blocks: Vec<Value> = Vec::new();
            let mut last = Value::Null;
            for round in 0..40 {
                let r = json!({"op": "openScope", "open": true, "scope": scope, "revision": 7, "blocks": blocks, "round": round});
                last = if text {
                    serde_json::from_str(&s.run(&r.to_string())).unwrap()
                } else {
                    s.run_value(&r)
                };
                if last["error"] != "demand" {
                    break;
                }
                let loaded = call(
                    json!({"op": "referenceBlocks", "graph": g, "revision": 7, "demands": last["demand"]["blocks"]}),
                );
                blocks.extend(loaded["blocks"].as_array().unwrap().iter().cloned());
            }
            assert_eq!(last["ok"], true, "{last}");
            let mut more = Value::Null;
            let mut blocks: Vec<Value> = Vec::new();
            for round in 0..40 {
                let r = json!({"op": "expandScope", "moreKinds": ["hw", "flow"], "blocks": blocks, "round": round});
                more = if text {
                    serde_json::from_str(&s.run(&r.to_string())).unwrap()
                } else {
                    s.run_value(&r)
                };
                if more["error"] != "demand" {
                    break;
                }
                let loaded = call(
                    json!({"op": "referenceBlocks", "graph": g, "revision": 7, "demands": more["demand"]["blocks"]}),
                );
                blocks.extend(loaded["blocks"].as_array().unwrap().iter().cloned());
            }
            assert_eq!(more["ok"], true, "{more}");
            (last, more, s.run_value(&json!({"op": "export"})))
        };
        assert_eq!(go(true), go(false), "{scope}");
    }
    // Reversed blocks, a block repeated, and blocks that carry more than was asked give the same answer.
    let scope = labels(&["module", "signal"], None, None);
    let (_, plain) = open(&g, &scope, json!({}));
    let mut s = EngineSession::default();
    let r = serve_with(
        &mut s,
        json!({"op": "openScope", "open": true, "scope": scope, "revision": 7}),
        &g,
        &|blocks: &mut Vec<Value>| {
            blocks.reverse();
            let again = blocks.clone();
            blocks.extend(again);
            let all = [
                "pkg", "m1", "m2", "m3", "s1", "s2", "s3", "f1", "f2", "h1", "h2",
            ];
            let wide = call(
                json!({"op": "referenceBlocks", "graph": graph(), "revision": 7,
                "demands": [{"on": "adjacency", "ids": all}, {"on": "kind", "kinds": ["module", "signal", "hw"]}]}),
            );
            blocks.extend(wide["blocks"].as_array().unwrap().iter().cloned());
        },
    );
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(state(&r), state(&plain));
    // Export and load: the scope, the key and the expansions come back; the replica expands on.
    let (mut e, _) = open(&g, &scope, json!({}));
    assert_eq!(
        expand(&mut e, &g, json!({"moreKinds": ["flow"], "at": ["h1"]}))["ok"],
        true
    );
    let exported = e.run_value(&json!({"op": "export"}));
    assert_eq!(
        exported["snapshot"]["partial"]["scope"],
        scope["kinds"]
            .as_array()
            .map(|_| json!({"kind": "labels", "kinds": ["module", "signal"]}))
            .unwrap()
    );
    assert_eq!(
        exported["snapshot"]["partial"]["expansions"],
        json!([{"at": ["h1"], "hops": 0, "moreKinds": ["flow"]}])
    );
    for text in [true, false] {
        let mut replica = EngineSession::default();
        let load = json!({"op": "load", "snapshot": exported["snapshot"]});
        let loaded: Value = if text {
            serde_json::from_str(&replica.run(&load.to_string())).unwrap()
        } else {
            replica.run_value(&load)
        };
        assert_eq!(loaded["ok"], true, "{loaded}");
        assert_eq!(replica.run_value(&json!({"op": "export"})), exported);
        // The declared scope is read again from the members after a load: the eviction pins the same members.
        let r = replica.run_value(&json!({"op": "evictScope", "keep": []}));
        let (mut direct, d) = open(&g, &scope, json!({}));
        assert_eq!(state(&r), state(&d));
        assert_eq!(snapshot_graph(&mut replica), snapshot_graph(&mut direct));
        let more = expand(&mut replica, &g, json!({"moreKinds": ["hw"]}));
        assert_eq!(more["ok"], true, "{more}");
    }
    // A damaged `partial` is refused on both paths, before the session changes.
    let bad = |edit: &dyn Fn(&mut Value)| {
        let mut snapshot = exported["snapshot"].clone();
        edit(&mut snapshot["partial"]);
        snapshot
    };
    let damaged = vec![
        bad(&|p| p["expansions"][0]["moreKinds"] = json!("flow")),
        bad(&|p| p["expansions"][0]["moreKinds"] = json!([])),
        bad(&|p| p["scope"] = json!({"kind": "labels", "kinds": []})),
        bad(&|p| p["scope"] = json!({"kind": "labels", "kinds": ["module"], "hops": 2})),
        // A stub of a kind that the scope holds entirely.
        bad(&|p| {
            p["stubs"]
                .as_array_mut()
                .unwrap()
                .push(json!({"id": "zz", "kind": "module", "label": "zz", "reasons": ["boundary"]}))
        }),
        // `moreKinds` in a scope that has none.
        bad(&|p| p["scope"] = json!({"kind": "neighbourhood", "anchors": ["m1"], "hops": 1})),
    ];
    for snapshot in damaged {
        for text in [true, false] {
            let mut replica = EngineSession::default();
            let before = replica.run_value(&json!({"op": "export"}));
            let load = json!({"op": "load", "snapshot": snapshot});
            let r: Value = if text {
                serde_json::from_str(&replica.run(&load.to_string())).unwrap()
            } else {
                replica.run_value(&load)
            };
            assert_eq!(r["ok"], false, "{}: {}", snapshot["partial"], r);
            assert_eq!(replica.run_value(&json!({"op": "export"})), before);
        }
    }
}

/// Completeness, open ends and refused writes as for the other kinds.
#[test]
fn completeness_open_ends_and_writes() {
    let g = graph();
    let (mut s, _) = open(
        &g,
        &labels(&["module"], None, None),
        json!({"options": {"appearance": {"openEnds": "unresolved"}}}),
    );
    let d = s.run_value(&json!({"op": "details", "nodeId": "m1"}));
    assert_eq!(d["completeness"]["complete"], false, "{d}");
    assert_eq!(d["completeness"]["openEnds"], 3);
    let sc = s.run_value(&json!({"op": "scene"}));
    let ends: u64 = sc["scene"]["openEnds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["count"].as_u64().unwrap())
        .sum();
    let boundary = s.run_value(&json!({"op": "export"}))["snapshot"]["partial"]["boundary"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|b| b["end"] != "stub") // the stubs are not segments at this level
        .count() as u64;
    assert_eq!(ends, boundary);
    let r = s.run_value(&json!({"op": "find", "query": "m1", "storeRevision": 9}));
    assert_eq!(r["ok"], false, "{r}");
    let r = s.run_value(&json!({"op": "patch", "patch": {"nodes": [node("zz", "module", None)]}}));
    assert_eq!(r["ok"], false);
    assert!(
        r["error"].as_str().unwrap().contains("scope session"),
        "{r}"
    );
    // A scope that holds everything it names and has nothing across its border is complete.
    let mut whole = g.clone();
    whole["edges"] = json!([edge("e", "calls", "m1", Some("m2"))]);
    let (_, complete) = open(&whole, &labels(&["module"], None, None), json!({}));
    assert_eq!(
        complete["completeness"]["complete"], false,
        "the parents of the modules are stubs"
    );
    let flat = json!({"nodes": [node("a", "module", None), node("b", "module", None), node("c", "signal", None)],
        "edges": [edge("ab", "calls", "a", Some("b"))]});
    let (_, complete) = open(&flat, &labels(&["module"], None, None), json!({}));
    assert_eq!(complete["completeness"]["complete"], true, "{complete}");
    // An unexpanded labels scope exports without `expansions`.
    let p = s.run_value(&json!({"op": "export"}));
    assert!(p["snapshot"]["partial"].get("expansions").is_none());
}
