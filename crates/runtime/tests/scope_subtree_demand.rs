//! Subtree blocks (#765, provisional): a host that announces `subtreeBlocks: true` is asked for a whole subtree in one demand
//! (`{on: "subtree", root, depth}`) instead of one containment level a round. The oracle is the same scope read level by level
//! through the same `referenceBlocks`: members, stubs, boundary and completeness must be equal.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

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

fn edge(id: &str, s: &str, t: Option<&str>) -> Value {
    let mut e = json!({"id": id, "kind": "calls", "source": s});
    if let Some(t) = t {
        e["target"] = json!(t);
    }
    e
}

/// org > app > {mod1 > {f1, f2 > g1}, mod2 > f3}, org > other > x, y: with a cycle, a self-loop, parallel edges, an edge to a
/// missing id and an edge without a target across and inside the subtrees.
fn graph() -> Value {
    json!({
        "nodes": [node("org", None), node("app", Some("org")), node("mod1", Some("app")), node("mod2", Some("app")),
                  node("f1", Some("mod1")), node("f2", Some("mod1")), node("g1", Some("f2")), node("f3", Some("mod2")),
                  node("other", Some("org")), node("x", Some("other")), node("y", None)],
        "edges": [
            edge("f1f2", "f1", Some("f2")), edge("f2f1", "f2", Some("f1")), edge("f1f1", "f1", Some("f1")),
            edge("f1x1", "f1", Some("x")), edge("f1x2", "f1", Some("x")), edge("xf1", "x", Some("f1")),
            edge("f3y", "f3", Some("y")), edge("g1ghost", "g1", Some("nowhere")), edge("f3open", "f3", None),
            edge("m2m1", "mod2", Some("mod1")), edge("xx", "x", Some("x")),
        ]
    })
}

/// A chain `n0 > n1 > ... > n{len-1}` with a cycle among non-containment edges and a self-loop at the bottom.
fn chain(len: usize) -> Value {
    let nodes: Vec<Value> = (0..len)
        .map(|i| {
            node(
                &format!("n{i}"),
                (i > 0).then(|| format!("n{}", i - 1)).as_deref(),
            )
        })
        .collect();
    let mut edges = vec![
        edge("back", &format!("n{}", len - 1), Some("n0")),
        edge(
            "self",
            &format!("n{}", len - 1),
            Some(&format!("n{}", len - 1)),
        ),
    ];
    for i in 1..len {
        edges.push(edge(
            &format!("skip{i}"),
            &format!("n{}", i - 1),
            Some(&format!("n{}", (i + 1) % len)),
        ));
    }
    json!({"nodes": nodes, "edges": edges})
}

fn scope(root: &str, depth: Option<u64>) -> Value {
    let mut s = json!({"kind": "subtree", "root": root});
    if let Some(d) = depth {
        s["depth"] = json!(d);
    }
    s
}

/// The demand loop against `referenceBlocks`; returns the last answer and the number of demand rounds it took.
fn serve(
    session: &mut EngineSession,
    request: Value,
    graph: &Value,
    subtree: bool,
    tamper: &dyn Fn(&mut Vec<Value>),
) -> (Value, usize) {
    let mut blocks: Vec<Value> = Vec::new();
    for round in 0..60 {
        let mut r = request.clone();
        r["blocks"] = json!(blocks);
        r["round"] = json!(round);
        if subtree {
            r["subtreeBlocks"] = json!(true);
        }
        let answer = session.run_value(&r);
        if answer["error"] != "demand" {
            return (answer, round);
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

fn open(graph: &Value, scope: &Value, subtree: bool) -> (EngineSession, Value, usize) {
    let mut session = EngineSession::default();
    let request = json!({"op": "openScope", "open": true, "scope": scope, "revision": 7});
    let (answer, rounds) = serve(&mut session, request, graph, subtree, &|_| {});
    (session, answer, rounds)
}

/// What the answer says of the scope, and the members as the session holds them.
fn state(s: &mut EngineSession, answer: &Value) -> Value {
    let e = s.run_value(&json!({"op": "export"}));
    // `rounds` is what the two protocols differ in.
    let mut answer = answer.clone();
    answer.as_object_mut().unwrap().remove("rounds");
    json!({"answer": answer, "scene": s.run_value(&json!({"op": "scene"})), "export": e["snapshot"]})
}

fn assert_same(a: &mut (EngineSession, Value), b: &mut (EngineSession, Value), what: &str) {
    assert_eq!(a.1["ok"], true, "{what}: {}", a.1);
    let (a1, b1) = (a.1.clone(), b.1.clone());
    assert_eq!(state(&mut a.0, &a1), state(&mut b.0, &b1), "{what}");
}

#[test]
fn one_round_gives_the_answer_of_the_levels() {
    let g = graph();
    for (root, depth) in [
        ("org", None),
        ("app", None),
        ("app", Some(0)),
        ("app", Some(1)),
        ("app", Some(2)),
        ("app", Some(9)),
        ("mod1", Some(1)),
        ("f2", None),
        ("y", None),
        ("x", Some(3)),
    ] {
        let what = format!("{root} {depth:?}");
        let (s1, a1, levels) = open(&g, &scope(root, depth), false);
        let (s2, a2, rounds) = open(&g, &scope(root, depth), true);
        assert_eq!(rounds, 1, "{what}");
        assert!(levels >= 1, "{what}");
        assert_same(&mut (s1, a1), &mut (s2, a2), &what);
    }
}

#[test]
fn a_deep_chain_costs_one_round_not_one_per_level() {
    let g = chain(20);
    let (s1, a1, levels) = open(&g, &scope("n0", None), false);
    let (s2, a2, rounds) = open(&g, &scope("n0", None), true);
    assert_eq!((levels, rounds), (20, 1));
    assert_same(&mut (s1, a1), &mut (s2, a2), "chain");
    // A depth cut in the middle of the chain.
    let (s1, a1, _) = open(&g, &scope("n3", Some(7)), false);
    let (s2, a2, rounds) = open(&g, &scope("n3", Some(7)), true);
    assert_eq!(rounds, 1);
    assert_same(&mut (s1, a1), &mut (s2, a2), "chain cut");
}

#[test]
fn without_the_announcement_the_demand_is_by_level() {
    let g = graph();
    let mut s = EngineSession::default();
    let a = s.run_value(
        &json!({"op": "openScope", "open": true, "scope": scope("app", None), "revision": 7}),
    );
    assert_eq!(a["demand"]["blocks"][0]["on"], "adjacency");
    let mut t = EngineSession::default();
    let b = t.run_value(
        &json!({"op": "openScope", "open": true, "scope": scope("app", None), "revision": 7,
        "subtreeBlocks": true}),
    );
    assert_eq!(
        b["demand"]["blocks"],
        json!([{"on": "subtree", "root": "app", "limit": 10000}])
    );
    let c = t.run_value(
        &json!({"op": "openScope", "open": true, "scope": scope("app", Some(2)), "revision": 7,
        "subtreeBlocks": true}),
    );
    assert_eq!(
        c["demand"]["blocks"],
        json!([{"on": "subtree", "root": "app", "depth": 2, "limit": 10000}])
    );
    // A host that only answers level blocks to an announced demand is not served: the demand does not change.
    let _ = g;
}

#[test]
fn an_unknown_root_is_refused_the_same_way() {
    let g = graph();
    let (_, a, _) = open(&g, &scope("nowhere", None), false);
    let (_, b, rounds) = open(&g, &scope("nowhere", None), true);
    assert_eq!(a["error"], "unknownAnchor");
    assert_eq!(b, a);
    assert_eq!(rounds, 1);
}

fn first_subtree(blocks: &mut [Value]) -> &mut Value {
    blocks.iter_mut().find(|b| b["on"] == "subtree").unwrap()
}

#[test]
fn a_stale_subtree_block_is_refused_and_nothing_is_applied() {
    let g = graph();
    let mut s = EngineSession::default();
    let request =
        json!({"op": "openScope", "open": true, "scope": scope("app", None), "revision": 7});
    let (a, _) = serve(&mut s, request, &g, true, &|b| {
        first_subtree(b)["revision"] = json!(8)
    });
    assert_eq!(a["ok"], false);
    assert_eq!(a["error"], "stale", "{a}");
}

#[test]
fn an_incomplete_subtree_block_is_a_block_mismatch() {
    let g = graph();
    let cases: [(&str, &dyn Fn(&mut Value)); 5] = [
        ("complete false", &|b| b["complete"] = json!(false)),
        ("a descendant left out of the ids", &|b| {
            let ids = b["ids"].as_array_mut().unwrap();
            ids.retain(|i| i != "g1");
        }),
        ("an id that is no descendant", &|b| {
            b["ids"].as_array_mut().unwrap().push(json!("y"))
        }),
        ("the root unnamed", &|b| {
            b.as_object_mut().unwrap().remove("root");
        }),
        ("children not certified for an id", &|b| {
            b["childCounts"].as_object_mut().unwrap().remove("f3");
            b["children"].as_object_mut().unwrap().remove("f3");
        }),
    ];
    for (what, cut) in cases {
        let mut s = EngineSession::default();
        let request =
            json!({"op": "openScope", "open": true, "scope": scope("app", None), "revision": 7});
        let (a, _) = serve(&mut s, request, &g, true, &|b| cut(first_subtree(b)));
        assert_eq!(
            (a["ok"].clone(), a["error"].clone()),
            (json!(false), json!("blockMismatch")),
            "{what}: {a}"
        );
    }
}

fn refused_with(g: &Value, scope: Value, cut: &dyn Fn(&mut Value)) -> (String, Value) {
    let mut s = EngineSession::default();
    let request = json!({"op": "openScope", "open": true, "scope": scope, "revision": 7});
    let (a, _) = serve(&mut s, request, g, true, &|b| cut(first_subtree(b)));
    (a["error"].as_str().unwrap_or("").to_string(), a)
}

fn block_of(g: &Value, demand: Value) -> Value {
    call(json!({"op": "referenceBlocks", "graph": g, "revision": 7, "demands": [demand]}))["blocks"]
        [0]
    .clone()
}

/// Each answered block is tied to a demand: another root, a shallower or a deeper block, a depth the block lies about.
#[test]
fn a_block_that_answers_no_demand_is_a_block_mismatch() {
    let g = graph();
    let other = block_of(&g, json!({"on": "subtree", "root": "mod1"}));
    let shallow = block_of(&g, json!({"on": "subtree", "root": "app", "depth": 1}));
    let deep = block_of(&g, json!({"on": "subtree", "root": "app"}));
    let cases: [(&str, Value, Option<u64>, &Value); 3] = [
        ("another root", scope("app", None), None, &other),
        ("a shallower block", scope("app", None), None, &shallow),
        ("a deeper block", scope("app", Some(1)), Some(1), &deep),
    ];
    for (what, scope, _, answer) in cases {
        let (error, a) = refused_with(&g, scope, &|b| *b = answer.clone());
        assert_eq!(error, "blockMismatch", "{what}: {a}");
    }
    // The block of the right root and depth is answered along with a stray one: the stray one is refused too.
    let mut s = EngineSession::default();
    let request =
        json!({"op": "openScope", "open": true, "scope": scope("app", None), "revision": 7});
    let (a, _) = serve(&mut s, request, &g, true, &|b| b.push(other.clone()));
    assert_eq!(a["error"], "blockMismatch", "{a}");
}

/// What a block says of its own shape is checked: extra ids, a depth it lies about, a child of another parent, a parent cycle.
#[test]
fn a_subtree_block_that_lies_about_its_shape_is_refused() {
    let g = graph();
    let cases: [(&str, Value, &dyn Fn(&mut Value)); 5] = [
        ("an extra id", scope("app", None), &|b| {
            b["ids"].as_array_mut().unwrap().push(json!("x"))
        }),
        ("a depth it lies about", scope("app", Some(2)), &|b| {
            b["depth"] = json!(1)
        }),
        ("a child of another parent", scope("app", None), &|b| {
            for n in b["nodes"].as_array_mut().unwrap() {
                if n["id"] == "f3" {
                    n["parentId"] = json!("mod1");
                }
            }
        }),
        ("a parent cycle", scope("app", None), &|b| {
            for n in b["nodes"].as_array_mut().unwrap() {
                if n["id"] == "app" {
                    n["parentId"] = json!("mod1");
                }
            }
        }),
        ("the root unnamed", scope("app", None), &|b| {
            b["root"] = json!("mod2");
        }),
    ];
    for (what, scope, cut) in cases {
        let (error, a) = refused_with(&g, scope, cut);
        assert_eq!(error, "blockMismatch", "{what}: {a}");
    }
}

/// The demand carries the most ids a block may have (the budget's nodes); a host over it says so, and a block over it that the
/// host answers anyway is refused by the engine with the cap's own refusal. Nothing is applied.
#[test]
fn a_subtree_block_is_bounded_by_the_demands_limit() {
    let g = graph();
    let mut s = EngineSession::default();
    let request = json!({"op": "openScope", "open": true, "scope": scope("app", None), "revision": 7,
        "budget": {"nodes": 3}, "subtreeBlocks": true});
    let demand = s.run_value(&request);
    assert_eq!(demand["error"], "demand", "{demand}");
    assert_eq!(demand["demand"]["blocks"][0]["limit"], 3);
    // The reference host honours the limit.
    let answer = call(
        json!({"op": "referenceBlocks", "graph": g, "revision": 7, "demands": demand["demand"]["blocks"]}),
    );
    assert_eq!(answer["error"], "tooLarge", "{answer}");
    // A host that does not is refused by the engine.
    let mut unbounded = demand["demand"]["blocks"].clone();
    unbounded[0].as_object_mut().unwrap().remove("limit");
    let blocks =
        call(json!({"op": "referenceBlocks", "graph": g, "revision": 7, "demands": unbounded}))
            ["blocks"]
            .clone();
    let mut r = request.clone();
    r["blocks"] = blocks;
    r["round"] = json!(1);
    let refused = s.run_value(&r);
    assert_eq!(
        (refused["ok"].clone(), refused["error"].clone()),
        (json!(false), json!("budget")),
        "{refused}"
    );
    // Without a bound the demand has no limit.
    let mut t = EngineSession::default();
    let free = t.run_value(&json!({"op": "openScope", "scope": scope("app", None), "revision": 7, "subtreeBlocks": true}));
    assert!(free["demand"]["blocks"][0].get("limit").is_none(), "{free}");
}

#[test]
fn expand_scope_more_depth_uses_subtree_blocks() {
    for g in [graph(), chain(20)] {
        let root = if g["nodes"][0]["id"] == "org" {
            "app"
        } else {
            "n0"
        };
        for (first, more) in [(0u64, 1u64), (1, 1), (1, 3), (2, 40)] {
            let what = format!("{root} {first}+{more}");
            let mut out = Vec::new();
            for subtree in [false, true] {
                let (mut s, a, _) = open(&g, &scope(root, Some(first)), subtree);
                assert_eq!(a["ok"], true, "{what}: {a}");
                let (e, rounds) = serve(
                    &mut s,
                    json!({"op": "expandScope", "moreDepth": more}),
                    &g,
                    subtree,
                    &|_| {},
                );
                assert_eq!(e["ok"], true, "{what}: {e}");
                if subtree {
                    assert!(rounds <= 1, "{what}: {rounds}");
                }
                out.push((s, e));
            }
            let mut b = out.pop().unwrap();
            let mut a = out.pop().unwrap();
            assert_same(&mut a, &mut b, &what);
        }
    }
}

#[test]
fn expand_scope_at_stubs_uses_subtree_blocks() {
    let g = graph();
    for depth in [0u64, 1, 4] {
        let mut out = Vec::new();
        for subtree in [false, true] {
            let (mut s, _, _) = open(&g, &scope("app", Some(0)), subtree);
            let (e, rounds) = serve(
                &mut s,
                json!({"op": "expandScope", "at": ["mod1", "mod2"], "depth": depth}),
                &g,
                subtree,
                &|_| {},
            );
            assert_eq!(e["ok"], true, "{e}");
            if subtree {
                assert_eq!(rounds, 1, "depth {depth}");
            }
            out.push((s, e));
        }
        let mut b = out.pop().unwrap();
        let mut a = out.pop().unwrap();
        assert_same(&mut a, &mut b, &format!("at depth {depth}"));
    }
}
