//! The `subtree` scope (#448, step 5a, provisional): the root, its descendants (down to `depth`), the ancestor chain as stubs,
//! complete adjacency of the members, the containment children certified like edges.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn call(request: Value) -> Value {
    serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap()
}

fn node(id: &str, parent: Option<&str>) -> Value {
    let mut n = json!({"id": id, "kind": "k", "label": id});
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

/// org > app > {mod1 > {f1, f2 > g1}, mod2 > f3}, org > other > x, and a top-level y. Across the borders of the subtrees: a
/// cycle (f1, f2, x), a self-loop (f1), parallel edges (f1 to x), an edge to an id the store lacks and an edge without a target.
fn graph() -> Value {
    json!({
        "nodes": [node("org", None), node("app", Some("org")), node("mod1", Some("app")), node("mod2", Some("app")),
                  node("f1", Some("mod1")), node("f2", Some("mod1")), node("g1", Some("f2")), node("f3", Some("mod2")),
                  node("other", Some("org")), node("x", Some("other")), node("y", None)],
        "edges": [
            edge("f1f2", "calls", "f1", Some("f2")), edge("f2f1", "calls", "f2", Some("f1")), edge("f1f1", "calls", "f1", Some("f1")),
            edge("f2g1", "calls", "f2", Some("g1")),
            edge("f1x1", "calls", "f1", Some("x")), edge("f1x2", "owns", "f1", Some("x")), edge("xf1", "calls", "x", Some("f1")),
            edge("f3y", "calls", "f3", Some("y")), edge("g1ghost", "calls", "g1", Some("nowhere")), edge("f3open", "calls", "f3", None),
            edge("m2m1", "calls", "mod2", Some("mod1")), edge("appother", "calls", "app", Some("other")),
            edge("xx", "calls", "x", Some("x")),
        ]
    })
}

fn scope(root: &str, depth: Option<u64>) -> Value {
    let mut s = json!({"kind": "subtree", "root": root});
    if let Some(d) = depth {
        s["depth"] = json!(d);
    }
    s
}

fn serve_with(
    session: &mut EngineSession,
    request: Value,
    graph: &Value,
    tamper: &dyn Fn(&mut Vec<Value>),
) -> Value {
    let mut blocks: Vec<Value> = Vec::new();
    for round in 0..40 {
        let mut r = request.clone();
        r["blocks"] = json!(blocks);
        r["round"] = json!(round);
        let answer = session.run_value(&r);
        if answer["error"] != "demand" {
            return answer;
        }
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
    assert_eq!(answer["ok"], true, "{answer}");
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

/// An independent evaluator: the members of a subtree scope straight from the graph's parent links.
fn members_of(g: &Value, root: &str, depth: Option<usize>) -> BTreeSet<String> {
    let parent: BTreeMap<&str, Option<&str>> = g["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| (n["id"].as_str().unwrap(), n["parentId"].as_str()))
        .collect();
    let mut out = BTreeSet::new();
    for id in parent.keys() {
        let mut at = Some(*id);
        let mut level = 0usize;
        while let Some(a) = at {
            if a == root {
                if depth.is_none_or(|d| level <= d) {
                    out.insert(id.to_string());
                }
                break;
            }
            level += 1;
            at = parent[a];
        }
    }
    out
}

/// What the scope must say of itself, computed from the whole graph without the engine.
fn expected(
    g: &Value,
    members: &BTreeSet<String>,
) -> (BTreeSet<String>, BTreeSet<String>, BTreeSet<String>) {
    let parent: BTreeMap<&str, Option<&str>> = g["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| (n["id"].as_str().unwrap(), n["parentId"].as_str()))
        .collect();
    let all: BTreeSet<&str> = parent.keys().copied().collect();
    let mut inner = BTreeSet::new();
    let mut boundary = BTreeSet::new();
    let mut stubs = BTreeSet::new();
    for e in g["edges"].as_array().unwrap() {
        let s = e["source"].as_str().unwrap();
        let t = e["target"].as_str();
        let (si, ti) = (members.contains(s), t.is_some_and(|t| members.contains(t)));
        let name = e["id"].as_str().unwrap().to_string();
        if si && ti {
            inner.insert(name);
        } else if si || ti {
            boundary.insert(name);
            for end in [Some(s), t].into_iter().flatten() {
                if !members.contains(end) && all.contains(end) {
                    stubs.insert(end.to_string());
                }
            }
        }
    }
    // The ancestors of members and of stubs, and the children of members that are not members.
    for (id, p) in &parent {
        if p.is_some_and(|p| members.contains(p)) && !members.contains(*id) {
            stubs.insert(id.to_string());
        }
    }
    let mut chain: Vec<String> = members.iter().cloned().collect();
    chain.extend(stubs.iter().cloned());
    for id in chain {
        let mut at = parent[id.as_str()];
        while let Some(a) = at {
            if !members.contains(a) {
                stubs.insert(a.to_string());
            }
            at = parent[a];
        }
    }
    (inner, boundary, stubs)
}

/// A subtree scope equals a full session over the induced subgraph, plus the flags.
#[test]
fn a_subtree_is_the_induced_subgraph_plus_the_flags() {
    let g = graph();
    for (root, depth) in [
        ("app", None),
        ("app", Some(0)),
        ("app", Some(1)),
        ("app", Some(2)),
        ("mod1", None),
        ("mod1", Some(0)),
        ("f2", None),
        ("org", None),
        ("y", None),
        ("x", Some(5)),
    ] {
        let what = format!("{root} {depth:?}");
        let (mut s, answer) = open(&g, &scope(root, depth.map(|d| d as u64)), json!({}));
        let members = members_of(&g, root, depth);
        let (inner, boundary, stubs) = expected(&g, &members);
        let exported = snapshot_graph(&mut s);
        assert_eq!(ids(&exported["nodes"]), members, "{what}");
        assert_eq!(ids(&exported["edges"]), inner, "{what}");
        let listed: BTreeSet<String> = answer["boundary"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b["edge"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(listed, boundary, "{what}");
        assert_eq!(ids(&answer["stubs"]), stubs, "{what}");
        let counted: u64 = answer["boundaryCounts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["count"].as_u64().unwrap())
            .sum();
        assert_eq!(counted as usize, boundary.len(), "{what}");
        // The flags: partial exactly when there is a stub or a boundary edge.
        let complete = stubs.is_empty() && boundary.is_empty();
        assert_eq!(answer["completeness"]["complete"], complete, "{what}");
        // The scope's layout is the layout of an ordinary import of the same members.
        let mut plain = EngineSession::default();
        let imported = plain
            .run_value(&json!({"op": "import", "graph": exported, "limit": members.len().max(1)}));
        assert_eq!(imported["ok"], true, "{what}: {imported}");
        assert_eq!(
            s.run_value(&json!({"op": "scene"})),
            plain.run_value(&json!({"op": "scene"})),
            "{what}"
        );
        // Reads of a member are flagged at the border.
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

/// The depth cut is told by stubs of reason `child`; the ancestor chain is stubs of reason `ancestor`; the root's true parent
/// is `reparented`.
#[test]
fn depth_cuts_and_the_ancestor_chain_are_stubs() {
    let g = graph();
    let (_, a) = open(&g, &scope("app", Some(1)), json!({}));
    let reasons = |a: &Value, id: &str| -> Value {
        a["stubs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == id)
            .map(|s| s["reasons"].clone())
            .unwrap_or(Value::Null)
    };
    assert_eq!(reasons(&a, "org"), json!(["ancestor"]));
    assert_eq!(reasons(&a, "f1"), json!(["child"]));
    assert_eq!(reasons(&a, "f3"), json!(["child"]));
    // `other` is a far end of an edge, `x` is not named (no member holds an edge to it).
    assert_eq!(reasons(&a, "other"), json!(["boundary"]));
    assert_eq!(reasons(&a, "x"), Value::Null);
    assert_eq!(a["reparented"], json!([{"id": "app", "parentId": "org"}]));
    assert_eq!(a["completeness"]["complete"], false);
    // A depth of 0 is the root alone; no depth is everything below it, so only the ancestors and far ends remain.
    let (mut root, _) = open(&g, &scope("app", Some(0)), json!({}));
    assert_eq!(
        ids(&snapshot_graph(&mut root)["nodes"]),
        BTreeSet::from(["app".to_string()])
    );
    let (_, all) = open(&g, &scope("app", None), json!({}));
    assert!(all["stubs"]
        .as_array()
        .unwrap()
        .iter()
        .all(|s| !s["reasons"].as_array().unwrap().contains(&json!("child"))));
    // A subtree with nothing outside it is complete.
    let mut whole = g.clone();
    whole["edges"] = json!([edge("e", "calls", "f1", Some("f2"))]);
    let (_, complete) = open(&whole, &scope("org", None), json!({}));
    assert_eq!(complete["completeness"]["complete"], true, "{complete}");
}

/// The key is canonical: sorted keys, the default (no depth) left out.
#[test]
fn the_scope_key_is_canonical() {
    let g = graph();
    let (_, a) = open(&g, &scope("app", Some(1)), json!({}));
    assert_eq!(
        a["scopeKey"],
        r#"{"depth":1,"kind":"subtree","root":"app"}"#
    );
    let (_, b) = open(
        &g,
        &json!({"root": "app", "depth": null, "kind": "subtree"}),
        json!({}),
    );
    assert_eq!(b["scopeKey"], r#"{"kind":"subtree","root":"app"}"#);
    // The stateless operation gives the same answer for the same blocks.
    let stateless = |scope: Value| {
        let mut blocks: Vec<Value> = Vec::new();
        for round in 0..40 {
            let r = call(
                json!({"op": "openScope", "scope": scope, "revision": 7, "blocks": blocks, "round": round}),
            );
            if r["error"] != "demand" {
                return r;
            }
            let loaded = call(json!({"op": "referenceBlocks", "graph": g, "revision": 7,
                "demands": r["demand"]["blocks"]}));
            blocks.extend(loaded["blocks"].as_array().unwrap().iter().cloned());
        }
        panic!("never ended")
    };
    let r = stateless(scope("app", Some(1)));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["scopeKey"], a["scopeKey"]);
    assert_eq!(
        r["graph"],
        json!({"nodes": r["graph"]["nodes"], "edges": r["graph"]["edges"]})
    );
}

/// The demand carries `children: true` and one level per round; an old block (no `childCounts`) stays valid for the other
/// kinds, and a block without them does not satisfy a subtree.
#[test]
fn the_demand_asks_for_children_and_old_blocks_stay_valid() {
    let g = graph();
    let first = call(json!({"op": "openScope", "scope": scope("app", None), "revision": 7}));
    assert_eq!(first["error"], "demand");
    assert_eq!(
        first["demand"]["blocks"],
        json!([{"on": "adjacency", "ids": ["app"], "direction": "both", "children": true}])
    );
    // The reference adapter without `children` gives the old block shape.
    let old = call(json!({"op": "referenceBlocks", "graph": g, "revision": 7,
        "demands": [{"on": "adjacency", "ids": ["app"]}]}));
    assert!(old["blocks"][0].get("childCounts").is_none());
    assert!(old["blocks"][0].get("children").is_none());
    let again = call(
        json!({"op": "openScope", "scope": scope("app", None), "revision": 7,
        "blocks": old["blocks"], "round": 1}),
    );
    assert_eq!(again["error"], "demand", "the children are still needed");
    // With them the block certifies the children of the ids.
    let new = call(json!({"op": "referenceBlocks", "graph": g, "revision": 7,
        "demands": first["demand"]["blocks"]}));
    assert_eq!(
        new["blocks"][0]["children"],
        json!({"app": ["mod1", "mod2"]})
    );
    assert_eq!(new["blocks"][0]["childCounts"], json!({"app": 2}));
    // A neighbourhood scope is served by blocks with or without them.
    for blocks in [&old["blocks"], &new["blocks"]] {
        let r = call(
            json!({"op": "openScope", "scope": {"kind": "neighbourhood", "anchors": ["app"], "hops": 0},
            "revision": 7, "blocks": blocks, "round": 1}),
        );
        assert_eq!(r["ok"], true, "{r}");
    }
    // An unknown root, and a root that is not a string.
    let mut s = EngineSession::default();
    let r = serve(
        &mut s,
        json!({"op": "openScope", "open": true, "scope": scope("nope", None), "revision": 7}),
        &g,
    );
    assert_eq!(r["error"], "unknownAnchor", "{r}");
    let r = call(json!({"op": "openScope", "scope": {"kind": "subtree"}}));
    assert_eq!(r["error"], "scope");
    let r =
        call(json!({"op": "openScope", "scope": {"kind": "subtree", "root": "app", "depth": -1}}));
    assert_eq!(r["error"], "scope");
}

/// A host that drops a child, or states children it does not have, is refused with `blockMismatch`; nothing is applied.
#[test]
fn a_host_that_drops_a_child_is_refused() {
    let g = graph();
    let tampers: Vec<(&str, Box<dyn Fn(&mut Vec<Value>)>)> = vec![
        // The list drops f2, the count stays: the count is the host's statement of how many children there are.
        (
            "list only",
            Box::new(|blocks| {
                for b in blocks {
                    if let Some(l) = b["children"]["mod1"].as_array_mut() {
                        l.retain(|c| c != "f2");
                    }
                }
            }),
        ),
        // The list and the count drop f2, but the block still carries f2 as a node with that parent (an edge ends at it).
        (
            "list and count",
            Box::new(|blocks| {
                for b in blocks {
                    if let Some(l) = b["children"]["mod1"].as_array_mut() {
                        l.retain(|c| c != "f2");
                        b["childCounts"]["mod1"] = json!(l.len());
                    }
                }
            }),
        ),
        // A child that does not exist, or has another parent.
        (
            "invented child",
            Box::new(|blocks| {
                for b in blocks {
                    if let Some(l) = b["children"]["mod2"].as_array_mut() {
                        l.push(json!("y"));
                        b["childCounts"]["mod2"] = json!(l.len());
                    }
                }
            }),
        ),
        // Children listed without a count.
        (
            "no count",
            Box::new(|blocks| {
                for b in blocks {
                    if b["childCounts"].get("mod1").is_some() {
                        b["childCounts"].as_object_mut().unwrap().remove("mod1");
                    }
                }
            }),
        ),
    ];
    for (what, tamper) in tampers {
        let mut s = EngineSession::default();
        let before = s.run_value(&json!({"op": "export"}));
        let r = serve_with(
            &mut s,
            json!({"op": "openScope", "open": true, "scope": scope("app", None), "revision": 7}),
            &g,
            &*tamper,
        );
        assert_eq!(r["ok"], false, "{what}: {r}");
        assert_eq!(r["error"], "blockMismatch", "{what}: {r}");
        assert_eq!(s.run_value(&json!({"op": "export"})), before, "{what}");
    }
    // The same on an expansion: the session is unchanged.
    let (mut s, _) = open(&g, &scope("app", Some(1)), json!({}));
    let before = s.run_value(&json!({"op": "export"}));
    let r = serve_with(
        &mut s,
        json!({"op": "expandScope"}),
        &g,
        &|blocks: &mut Vec<Value>| {
            for b in blocks {
                if let Some(l) = b["children"]["mod1"].as_array_mut() {
                    l.retain(|c| c != "f2");
                }
            }
        },
    );
    assert_eq!(r["error"], "blockMismatch", "{r}");
    assert_eq!(s.run_value(&json!({"op": "export"})), before);
}

/// Blocks of two revisions, or of another than the request's, are `stale` for a subtree as for the other kinds.
#[test]
fn a_block_of_another_revision_is_stale() {
    let g = graph();
    let first = call(json!({"op": "openScope", "scope": scope("app", Some(1)), "revision": 7}));
    let block = call(json!({"op": "referenceBlocks", "graph": g, "revision": 8,
        "demands": first["demand"]["blocks"]}));
    let r = call(
        json!({"op": "openScope", "scope": scope("app", Some(1)), "revision": 7,
        "blocks": block["blocks"], "round": 1}),
    );
    assert_eq!(r["error"], "stale", "{r}");
}

/// Expanding a subtree scope equals opening the larger scope at once.
#[test]
fn expanding_equals_opening_the_larger_scope() {
    let g = graph();
    let cases: Vec<(Value, Value, Value)> = vec![
        // (opened, expansion, scope opened at once)
        (scope("app", Some(0)), json!({}), scope("app", Some(1))),
        (scope("app", Some(1)), json!({}), scope("app", Some(2))),
        (
            scope("app", Some(0)),
            json!({"moreDepth": 2}),
            scope("app", Some(2)),
        ),
        (
            scope("app", Some(1)),
            json!({"moreDepth": 5}),
            scope("app", Some(6)),
        ),
        (
            scope("mod1", Some(0)),
            json!({"at": ["f1", "f2"]}),
            scope("mod1", Some(1)),
        ),
        (
            scope("mod2", Some(0)),
            json!({"at": ["f3"], "depth": 3}),
            scope("mod2", Some(5)),
        ),
        (
            scope("app", Some(0)),
            json!({"depth": 1, "at": ["app"]}),
            scope("app", Some(1)),
        ),
        (
            scope("app", Some(0)),
            json!({"at": ["app"], "depth": 20}),
            scope("app", None),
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
            assert_eq!(answer["scope"], opened);
            assert_eq!(answer["scopeKey"], first["scopeKey"]);
            assert_eq!(
                snapshot_graph(&mut s),
                snapshot_graph(&mut direct),
                "{what}"
            );
            let members = ids(&snapshot_graph(&mut direct)["nodes"]);
            for id in &members {
                for request in [
                    json!({"op": "details", "nodeId": id}),
                    json!({"op": "neighbourhood", "nodeId": id, "hops": 2}),
                ] {
                    // Through the patch path the drawing is the patch path's, so positions may differ.
                    fn strip(mut v: Value) -> Value {
                        match &mut v {
                            Value::Object(m) => {
                                m.remove("bounds");
                                m.remove("length");
                                m.values_mut().for_each(|x| *x = strip(x.take()));
                            }
                            Value::Array(l) => l.iter_mut().for_each(|x| *x = strip(x.take())),
                            _ => {}
                        }
                        v
                    }
                    assert_eq!(
                        strip(s.run_value(&request)),
                        strip(direct.run_value(&request)),
                        "{what} {request}"
                    );
                }
            }
            let ids_of = |v: &Value, k: &str| ids(&v["scene"][k]);
            let (se, de) = (
                s.run_value(&json!({"op": "scene"})),
                direct.run_value(&json!({"op": "scene"})),
            );
            if fresh {
                assert_eq!(se, de, "{what}");
            } else {
                assert_eq!(ids_of(&se, "nodes"), ids_of(&de, "nodes"), "{what}");
                assert!(
                    se["conflicts"].as_array().is_none_or(Vec::is_empty),
                    "{what}: {}",
                    se["conflicts"]
                );
            }
        }
    }
}

/// An expansion at an ancestor stub or at a far end: the members are what the independent evaluator says, the children of the
/// new members are cut as stubs, and a member that waited for its parent gets it.
#[test]
fn expanding_at_an_ancestor_or_a_far_end() {
    let g = graph();
    let (mut s, _) = open(&g, &scope("app", Some(1)), json!({}));
    let a = expand(&mut s, &g, json!({"at": ["org"], "layout": "fresh"}));
    assert_eq!(a["ok"], true, "{a}");
    let mut want = members_of(&g, "app", Some(1));
    want.insert("org".to_string());
    assert_eq!(ids(&snapshot_graph(&mut s)["nodes"]), want);
    let (inner, boundary, stubs) = expected(&g, &want);
    assert_eq!(ids(&snapshot_graph(&mut s)["edges"]), inner);
    assert_eq!(
        a["boundary"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b["edge"].as_str().unwrap().to_string())
            .collect::<BTreeSet<_>>(),
        boundary
    );
    assert_eq!(ids(&a["stubs"]), stubs);
    // app has its parent back, and `other` (the other child of org) is a stub of reason child.
    assert_eq!(a["reparented"], json!([]));
    let other = a["stubs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "other")
        .unwrap();
    assert!(other["reasons"]
        .as_array()
        .unwrap()
        .contains(&json!("child")));
    // A far end joins as a node and brings its children as stubs.
    let b = expand(&mut s, &g, json!({"at": ["other"]}));
    assert_eq!(b["ok"], true, "{b}");
    assert!(ids(&b["stubs"]).contains("x"));
    let c = expand(&mut s, &g, json!({"at": ["nope"]}));
    assert_eq!(c["error"], "unknownAnchor", "{c}");
    // Nothing new: nothing changes.
    let rev = s.run_value(&json!({"op": "export"}));
    let none = expand(&mut s, &g, json!({"at": ["org"]}));
    assert_eq!(none["expanded"], false, "{none}");
    assert_eq!(s.run_value(&json!({"op": "export"})), rev);
}

/// Parameters that belong to the other kind are refused, not guessed.
#[test]
fn expansion_parameters_of_the_other_kind_are_refused() {
    let g = graph();
    let (mut s, _) = open(&g, &scope("app", Some(1)), json!({}));
    let before = s.run_value(&json!({"op": "export"}));
    for request in [
        json!({"op": "expandScope", "hops": 1}),
        json!({"op": "expandScope", "moreHops": 1}),
        json!({"op": "expandScope", "direction": "out"}),
        json!({"op": "expandScope", "moreDepth": 1, "depth": 1}),
        json!({"op": "expandScope", "moreDepth": "x"}),
    ] {
        let r = s.run_value(&request);
        assert_eq!(r["error"], "scope", "{request}: {r}");
    }
    assert_eq!(s.run_value(&json!({"op": "export"})), before);
    let (mut unbounded, _) = open(&g, &scope("app", None), json!({}));
    let r = unbounded.run_value(&json!({"op": "expandScope", "moreDepth": 1}));
    assert_eq!(r["error"], "scope", "{r}");
    let (mut hood, _) = open(
        &g,
        &json!({"kind": "neighbourhood", "anchors": ["app"], "hops": 1}),
        json!({}),
    );
    for request in [
        json!({"op": "expandScope", "depth": 1}),
        json!({"op": "expandScope", "moreDepth": 1}),
    ] {
        let r = hood.run_value(&request);
        assert_eq!(r["error"], "scope", "{request}: {r}");
    }
}

/// Text and value paths give the same answers and the same session.
#[test]
fn the_text_path_and_the_value_path_agree() {
    let g = graph();
    let go = |text: bool| {
        let mut s = EngineSession::default();
        let mut blocks: Vec<Value> = Vec::new();
        let mut last = Value::Null;
        for round in 0..40 {
            let r = json!({"op": "openScope", "open": true, "scope": scope("app", Some(1)), "revision": 7,
                "blocks": blocks, "round": round});
            last = if text {
                serde_json::from_str(&s.run(&r.to_string())).unwrap()
            } else {
                s.run_value(&r)
            };
            if last["error"] != "demand" {
                break;
            }
            let loaded = call(json!({"op": "referenceBlocks", "graph": g, "revision": 7,
                "demands": last["demand"]["blocks"]}));
            blocks.extend(loaded["blocks"].as_array().unwrap().iter().cloned());
        }
        assert_eq!(last["ok"], true, "{last}");
        let mut more = Value::Null;
        let mut blocks: Vec<Value> = Vec::new();
        for round in 0..40 {
            let r = json!({"op": "expandScope", "moreDepth": 2, "blocks": blocks, "round": round});
            more = if text {
                serde_json::from_str(&s.run(&r.to_string())).unwrap()
            } else {
                s.run_value(&r)
            };
            if more["error"] != "demand" {
                break;
            }
            let loaded = call(json!({"op": "referenceBlocks", "graph": g, "revision": 7,
                "demands": more["demand"]["blocks"]}));
            blocks.extend(loaded["blocks"].as_array().unwrap().iter().cloned());
        }
        (last, more, s.run_value(&json!({"op": "export"})))
    };
    assert_eq!(go(true), go(false));
}

/// Blocks given in any order and padded with more than was asked give the same answer.
#[test]
fn block_order_and_padding_do_not_matter() {
    let g = graph();
    let (_, plain) = open(&g, &scope("app", Some(1)), json!({}));
    let mut s = EngineSession::default();
    let r = serve_with(
        &mut s,
        json!({"op": "openScope", "open": true, "scope": scope("app", Some(1)), "revision": 7}),
        &g,
        &|blocks: &mut Vec<Value>| {
            blocks.reverse();
            // One block that also covers every other id (a host that answers with more than was asked).
            let all: Vec<&str> = vec![
                "app", "mod1", "mod2", "f1", "f2", "f3", "g1", "x", "other", "y", "org",
            ];
            let wide = call(
                json!({"op": "referenceBlocks", "graph": graph(), "revision": 7,
                "demands": [{"on": "adjacency", "ids": all, "children": true}]}),
            );
            blocks.push(wide["blocks"][0].clone());
        },
    );
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(state(&r), state(&plain));
}

/// Completeness, open ends, snapshots and writes behave as for a neighbourhood scope.
#[test]
fn completeness_snapshots_and_writes() {
    let g = graph();
    let (mut s, _) = open(
        &g,
        &scope("mod1", None),
        json!({"options": {"appearance": {"openEnds": "unresolved"}}}),
    );
    let d = s.run_value(&json!({"op": "details", "nodeId": "f1"}));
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
    // A request for another store revision is stale.
    let r = s.run_value(&json!({"op": "find", "query": "f1", "storeRevision": 9}));
    assert_eq!(r["ok"], false, "{r}");
    // Writes stay refused.
    let r = s.run_value(&json!({"op": "patch", "patch": {"nodes": [node("zz", None)]}}));
    assert_eq!(r["ok"], false);
    assert!(
        r["error"].as_str().unwrap().contains("scope session"),
        "{r}"
    );
    // Export and load round trip; a replica expands further and the expansion is recorded.
    let (mut e, _) = open(&g, &scope("app", Some(0)), json!({}));
    assert_eq!(expand(&mut e, &g, json!({}))["ok"], true);
    let exported = e.run_value(&json!({"op": "export"}));
    assert_eq!(
        exported["snapshot"]["partial"]["expansions"],
        json!([{"at": ["mod1", "mod2"], "depth": 0}])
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
        let more = expand(&mut replica, &g, json!({}));
        assert_eq!(more["ok"], true, "{more}");
        let (mut direct, d) = open(&g, &scope("app", Some(2)), json!({}));
        assert_eq!(state(&more), state(&d));
        assert_eq!(snapshot_graph(&mut replica), snapshot_graph(&mut direct));
    }
    // A subtree scope never expanded exports as a scope without `expansions`.
    let (mut plain, _) = open(&g, &scope("app", Some(1)), json!({}));
    let p = plain.run_value(&json!({"op": "export"}));
    assert!(p["snapshot"]["partial"].get("expansions").is_none());
}

/// A subtree at the top of a deep chain: one level per round, and the host's cap on rounds is the host's.
#[test]
fn a_deep_chain_takes_a_round_per_level() {
    let mut nodes = vec![node("n0", None)];
    for i in 1..30 {
        nodes.push(node(&format!("n{i}"), Some(&format!("n{}", i - 1))));
    }
    let g = json!({"nodes": nodes, "edges": []});
    let (_s, a) = open(&g, &scope("n0", None), json!({}));
    assert_eq!(a["rounds"], 30);
    assert_eq!(a["completeness"]["complete"], true);
    let (mut d_s, d) = open(&g, &scope("n0", Some(4)), json!({}));
    assert_eq!(d["rounds"], 5);
    assert_eq!(ids(&snapshot_graph(&mut d_s)["nodes"]).len(), 5);
}

// ---- #573: the follow-ups of the review of subtree scopes ----

/// The blocks the reference adapter answers for one demand with `children: true`.
fn blocks_for(g: &Value, ids: &[&str]) -> Vec<Value> {
    let loaded = call(json!({"op": "referenceBlocks", "graph": g, "revision": 7,
        "demands": [{"on": "adjacency", "ids": ids, "direction": "both", "children": true}]}));
    loaded["blocks"].as_array().unwrap().clone()
}

/// The stateless `openScope` of a subtree with the blocks given: the refusal of a torn set, whatever the rounds.
fn open_with(scope: &Value, blocks: &[Value]) -> Value {
    call(json!({"op": "openScope", "scope": scope, "revision": 7, "blocks": blocks, "round": 3}))
}

#[test]
fn blocks_that_disagree_on_the_children_of_an_id_are_refused() {
    let g = graph();
    let a = blocks_for(&g, &["mod1"]).remove(0);
    // A second block of the same id that is complete in itself but lists one child fewer (f2 is neither listed nor carried).
    let mut b = a.clone();
    b["children"]["mod1"] = json!(["f1"]);
    b["childCounts"]["mod1"] = json!(1);
    b["nodes"]
        .as_array_mut()
        .unwrap()
        .retain(|n| n["id"] != "f2");
    let r = open_with(&scope("mod1", None), &[a, b]);
    assert_eq!(r["error"], "blockMismatch", "{r}");
    assert!(
        r["message"]
            .as_str()
            .unwrap()
            .contains("children of node mod1"),
        "{r}"
    );
}

#[test]
fn a_child_that_is_also_declared_missing_is_refused() {
    let g = graph();
    let mut a = blocks_for(&g, &["mod1"]).remove(0);
    a["missing"].as_array_mut().unwrap().push(json!("f1"));
    let r = open_with(&scope("mod1", None), &[a]);
    assert_eq!(r["error"], "blockMismatch", "{r}");
    assert!(
        r["message"].as_str().unwrap().contains("declared missing"),
        "{r}"
    );
}

/// A node another block carries names a parent whose children the store certified without it.
#[test]
fn a_child_another_block_carries_but_the_parent_does_not_list_is_refused() {
    let g = graph();
    let a = blocks_for(&g, &["mod1"]).remove(0);
    // A block for `y` that also carries a node `f9` under mod1 (with its parent chain), which mod1's list lacks.
    let mut b = blocks_for(&g, &["y"]).remove(0);
    let nodes = b["nodes"].as_array_mut().unwrap();
    for n in [
        json!({"id": "org", "kind": "k", "label": "org"}),
        json!({"id": "app", "kind": "k", "label": "app", "parentId": "org"}),
        json!({"id": "mod1", "kind": "k", "label": "mod1", "parentId": "app"}),
        json!({"id": "f9", "kind": "k", "label": "f9", "parentId": "mod1"}),
    ] {
        if !nodes.iter().any(|x| x["id"] == n["id"]) {
            nodes.push(n);
        }
    }
    let r = open_with(&scope("mod1", None), &[a, b]);
    assert_eq!(r["error"], "blockMismatch", "{r}");
    let m = r["message"].as_str().unwrap();
    assert!(m.contains("f9") && m.contains("mod1"), "{r}");
}

/// A parent cycle among the nodes of a level below the root never ends: refused, with nothing applied to a session.
#[test]
fn a_parent_cycle_inside_a_subtree_is_refused() {
    let g = graph();
    // The second level's block gives f2 and g1 as each other's parents.
    let first = blocks_for(&g, &["mod1"]).remove(0);
    let mut second = blocks_for(&g, &["f2"]).remove(0);
    for n in second["nodes"].as_array_mut().unwrap() {
        match n["id"].as_str().unwrap() {
            "f2" => n["parentId"] = json!("g1"),
            "g1" => n["parentId"] = json!("f2"),
            _ => {}
        }
    }
    let r = open_with(&scope("mod1", None), &[first, second.clone()]);
    assert_eq!(r["error"], "blockMismatch", "{r}");
    assert!(r["message"].as_str().unwrap().contains("cycle"), "{r}");
    // On a session (an expansion) the same block leaves it unchanged.
    let (mut s, _) = open(&g, &scope("app", Some(1)), json!({}));
    let before = s.run_value(&json!({"op": "export"}));
    let r =
        s.run_value(&json!({"op": "expandScope", "at": ["f2"], "blocks": [second], "round": 3}));
    assert_eq!(r["error"], "blockMismatch", "{r}");
    assert_eq!(s.run_value(&json!({"op": "export"})), before);
}

/// `depth` and `moreDepth` are read as `u64` and capped, so that a 32-bit build (WASM) answers as a 64-bit one.
#[test]
fn depth_is_capped_the_same_on_every_platform() {
    let g = graph();
    let huge = 1u64 << 40;
    let r = call(
        json!({"op": "openScope", "scope": {"kind": "subtree", "root": "app", "depth": huge}, "revision": 7}),
    );
    assert_eq!(r["error"], "scope", "{r}");
    assert!(r["message"].as_str().unwrap().contains("limit"), "{r}");
    // At the limit the scope is read (and asks for blocks).
    let r = call(
        json!({"op": "openScope", "scope": {"kind": "subtree", "root": "app", "depth": 65_536}, "revision": 7}),
    );
    assert_eq!(r["error"], "demand", "{r}");
    let (mut s, _) = open(&g, &scope("app", Some(1)), json!({}));
    for request in [
        json!({"op": "expandScope", "depth": huge}),
        json!({"op": "expandScope", "moreDepth": huge}),
        json!({"op": "expandScope", "moreDepth": 65_536}),
        json!({"op": "expandScope", "at": ["mod1"], "depth": u64::MAX}),
    ] {
        let r = s.run_value(&request);
        assert_eq!(r["error"], "scope", "{request}: {r}");
        assert!(
            r["message"].as_str().unwrap().contains("limit"),
            "{request}: {r}"
        );
    }
}
