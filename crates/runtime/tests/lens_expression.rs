//! ADR 0050 (proposed), step 1, provisional: `openScope` with `scope: {kind: "expression", seeds, expand}`. Requests and answers
//! through `dispatch` and a session, the expected answer from a straightforward evaluation on the whole graph (not the engine's
//! code), and the rewrites: the old kinds and their spelling as an expression give the same session and the same answer.
//!
//! The acceptance items of the ADR that this step covers are 1 (query seed with one hop), 2 (subtree), 4 (an id list as a query),
//! 5 (bound with ordering), 8 (old kinds keep working; their other tests are unchanged) and 9 (a bound is not incompleteness).
//! Not yet: 3 (community needs #531), 6 (paged level: `openScope` has no page token yet), 7 (the lens key `subgraph`), and the
//! frontier demand of a query seed on a scope session. The seeds of a `query` need the cargo feature `query`.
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

fn edge(id: &str, kind: &str, s: &str, t: Option<&str>, weight: Option<u32>) -> Value {
    let mut e = json!({"id": id, "kind": kind, "source": s});
    if let Some(t) = t {
        e["target"] = json!(t);
    }
    if let Some(w) = weight {
        e["weight"] = json!(w);
    }
    e
}

/// A hub with six neighbours of different degrees (n3 has 5 edges, n4 one), a parallel edge, a self-loop, a cycle (a b c and
/// z1 n3), a container with children, an edge to an id the store lacks and an edge without a target.
fn graph() -> Value {
    json!({
        "nodes": [
            node("m", "mod", None), node("a", "fn", Some("m")), node("b", "fn", Some("m")), node("c", "fn", Some("m")),
            node("hub", "svc", None), node("n1", "svc", None), node("n2", "svc", None), node("n3", "fn", None),
            node("n4", "fn", None), node("n5", "fn", None), node("n6", "fn", None),
            node("z1", "fn", None), node("z2", "fn", None), node("z3", "fn", None), node("far", "fn", None),
        ],
        "edges": [
            edge("h1", "calls", "hub", Some("n1"), Some(5)), edge("h2", "calls", "hub", Some("n2"), Some(1)),
            edge("h3", "calls", "hub", Some("n3"), Some(3)), edge("h4", "uses", "hub", Some("n4"), None),
            edge("h5", "calls", "hub", Some("n5"), None), edge("h6", "calls", "hub", Some("n6"), None),
            edge("p1", "calls", "n1", Some("hub"), None),
            edge("n3z1", "calls", "n3", Some("z1"), None), edge("n3z2", "calls", "n3", Some("z2"), None),
            edge("n3z3", "calls", "n3", Some("z3"), None), edge("z1n3", "calls", "z1", Some("n3"), None),
            edge("n5z1", "calls", "n5", Some("z1"), None), edge("n2z2", "calls", "n2", Some("z2"), None),
            edge("n6n6", "calls", "n6", Some("n6"), None), edge("z3far", "calls", "z3", Some("far"), None),
            edge("ab", "calls", "a", Some("b"), None), edge("bc", "calls", "b", Some("c"), None),
            edge("ca", "calls", "c", Some("a"), None), edge("ahub", "owns", "a", Some("hub"), None),
            edge("bghost", "calls", "b", Some("nowhere"), None), edge("copen", "calls", "c", None, None),
        ]
    })
}

/// Opens a session on the scope, answering each demand from the reference adapter, as a host would from a store. `tamper` changes
/// the blocks each round brings (their order, for the tests of determinism). Returns the session, the answer and the ids the
/// rounds demanded, in order.
fn serve(
    session: &mut EngineSession,
    request: Value,
    graph: &Value,
    tamper: &dyn Fn(&mut Vec<Value>),
) -> (Value, Vec<Vec<String>>) {
    let mut blocks: Vec<Value> = Vec::new();
    let mut demanded = Vec::new();
    for round in 0..40 {
        let mut r = request.clone();
        r["blocks"] = json!(blocks);
        r["round"] = json!(round);
        let answer = session.run_value(&r);
        if answer["error"] != "demand" {
            return (answer, demanded);
        }
        for b in answer["demand"]["blocks"].as_array().unwrap() {
            demanded.push(
                b["ids"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|i| i.as_str().unwrap().to_string())
                    .collect(),
            );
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

fn open_request(scope: &Value) -> Value {
    json!({"op": "openScope", "open": true, "scope": scope, "revision": 7})
}

/// A session that holds the whole graph (what a query seed reads), without the edges an import leaves out (the store keeps them:
/// they come back as open ends of the scope).
fn whole(graph: &Value) -> EngineSession {
    let mut session = EngineSession::default();
    let known: BTreeSet<&str> = graph["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap())
        .collect();
    let edges: Vec<&Value> = graph["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["target"].as_str().is_some_and(|t| known.contains(t)))
        .collect();
    let resolved = json!({"nodes": graph["nodes"], "edges": edges});
    let a = session.run_value(&json!({"op": "import", "graph": resolved, "limit": 1000}));
    assert_eq!(a["ok"], true, "{a}");
    session
}

fn expression(seeds: Value, expand: Option<Value>) -> Value {
    let mut s = json!({"kind": "expression", "seeds": seeds});
    if let Some(e) = expand {
        s["expand"] = e;
    }
    s
}

fn open_expression(graph: &Value, scope: &Value) -> (EngineSession, Value, Vec<Vec<String>>) {
    let mut session = whole(graph);
    let (mut answer, demanded) = serve(&mut session, open_request(scope), graph, &|_| {});
    if answer["ok"] == true {
        // The members and their edges as the session holds them (the answer of an import does not list them).
        let e = session.run_value(&json!({"op": "export"}));
        let g = &e["snapshot"]["sourceGraph"];
        let g = if g.is_null() {
            &e["snapshot"]["graph"]
        } else {
            g
        };
        answer["members"] = json!({"nodes": g["nodes"], "edges": g["edges"]});
    }
    (session, answer, demanded)
}

fn ids(v: &Value) -> BTreeSet<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_string())
        .collect()
}

/// The members and the induced edges of an answer.
fn shape(answer: &Value) -> (BTreeSet<String>, BTreeSet<String>) {
    (
        ids(&answer["members"]["nodes"]),
        ids(&answer["members"]["edges"]),
    )
}

struct Rule<'a> {
    hops: usize,
    out: bool,
    inn: bool,
    edge_types: Option<&'a [&'a str]>,
    node_kinds: Option<&'a [&'a str]>,
    /// `degree` or `weight`, and whether it is descending.
    order: Option<(&'a str, bool)>,
    limit: Option<usize>,
}

impl Default for Rule<'_> {
    fn default() -> Self {
        Rule {
            hops: 1,
            out: true,
            inn: true,
            edge_types: None,
            node_kinds: None,
            order: None,
            limit: None,
        }
    }
}

/// The members of a rule, straight from the whole graph (breadth first by level, ties by id), and the candidates of the cut level
/// that were not taken.
fn evaluate(g: &Value, seeds: &[&str], rule: &Rule) -> (BTreeSet<String>, usize) {
    let kind: BTreeMap<&str, &str> = g["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| (n["id"].as_str().unwrap(), n["kind"].as_str().unwrap()))
        .collect();
    let edges = g["edges"].as_array().unwrap();
    let degree = |id: &str| {
        edges
            .iter()
            .filter(|e| e["source"] == id || e["target"] == id)
            .filter(|e| e["target"].as_str().is_some_and(|t| kind.contains_key(t)))
            .count()
    };
    let mut members: BTreeSet<String> = seeds.iter().map(|s| s.to_string()).collect();
    let mut level: BTreeSet<String> = members.clone();
    let (mut added, mut left) = (0usize, 0usize);
    for _ in 0..rule.hops {
        // Candidate and the best weight of the edges that lead to it.
        let mut found: BTreeMap<String, u64> = BTreeMap::new();
        for e in edges {
            if rule
                .edge_types
                .is_some_and(|t| !t.contains(&e["kind"].as_str().unwrap()))
            {
                continue;
            }
            let (s, t) = (e["source"].as_str().unwrap(), e["target"].as_str());
            let w = e["weight"].as_u64().unwrap_or(1);
            let desc = rule.order.is_none_or(|(_, d)| d);
            let mut take = |from: &str, to: Option<&str>| {
                let Some(to) = to else { return };
                if level.contains(from)
                    && kind.contains_key(to)
                    && !members.contains(to)
                    && rule.node_kinds.is_none_or(|k| k.contains(&kind[to]))
                {
                    let b = found.entry(to.to_string()).or_insert(w);
                    *b = if desc { (*b).max(w) } else { (*b).min(w) };
                }
            };
            if rule.out {
                take(s, t);
            }
            if rule.inn {
                if let Some(t) = t {
                    take(t, Some(s));
                }
            }
        }
        let mut order: Vec<(String, u64)> = found.into_iter().collect();
        if let Some((by, desc)) = rule.order {
            let key = |(id, w): &(String, u64)| {
                if by == "degree" {
                    degree(id) as u64
                } else {
                    *w
                }
            };
            order.sort_by(|a, b| {
                let c = key(a).cmp(&key(b));
                (if desc { c.reverse() } else { c }).then(a.0.cmp(&b.0))
            });
        }
        let room = rule.limit.map_or(usize::MAX, |l| l - added);
        left = order.len().saturating_sub(room);
        order.truncate(room);
        added += order.len();
        level = order.into_iter().map(|(id, _)| id).collect();
        members.extend(level.iter().cloned());
        if left > 0 {
            break;
        }
    }
    (members, left)
}

/// The edges of the graph whose two ends are in `members`, by id.
fn induced(g: &Value, members: &BTreeSet<String>) -> BTreeSet<String> {
    g["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| {
            members.contains(e["source"].as_str().unwrap())
                && e["target"].as_str().is_some_and(|t| members.contains(t))
        })
        .map(|e| e["id"].as_str().unwrap().to_string())
        .collect()
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn same_session_but_spelling(old: &Value, new: &Value) {
    let strip = |v: &Value| {
        let mut v = v.clone();
        for k in ["scope", "scopeKey", "q"] {
            v.as_object_mut().unwrap().remove(k);
        }
        v
    };
    assert_eq!(strip(old), strip(new));
}

// 2. Subtree: the expression is the subtree scope, the session and the answer are the same, byte for byte.
#[test]
fn a_subtree_expression_is_the_subtree_scope() {
    let g = graph();
    for depth in [None, Some(0), Some(1)] {
        let mut old = json!({"kind": "subtree", "root": "m"});
        let mut seeds = json!({"subtree": "m"});
        if let Some(d) = depth {
            old["depth"] = json!(d);
            seeds["depth"] = json!(d);
        }
        let (_, a, _) = open_expression(&g, &old);
        let (_, b, _) = open_expression(&g, &expression(seeds, None));
        assert_eq!(a["ok"], true, "{a}");
        assert_eq!(a.to_string(), b.to_string(), "depth {depth:?}");
    }
}

#[test]
fn a_subtree_expression_with_an_expansion_adds_the_neighbours_of_the_subtree() {
    let g = graph();
    let scope = expression(json!({"subtree": "m"}), Some(json!({"hops": 1})));
    let (_, answer, _) = open_expression(&g, &scope);
    assert_eq!(answer["ok"], true, "{answer}");
    let (want, _) = evaluate(&g, &["m", "a", "b", "c"], &Rule::default());
    let (members, edges) = shape(&answer);
    assert_eq!(members, want);
    assert_eq!(edges, induced(&g, &want));
    assert_eq!(members, set(&["m", "a", "b", "c", "hub"]));
    // The children of the seed members are certified, so nothing of the subtree is a stub.
    assert_eq!(answer["scope"]["kind"], "expression");
    assert_eq!(answer["q"].as_str().unwrap().len(), 16);
}

// 1. A query seed with one hop: the rows' nodes and their neighbours, induced edges; only the adjacency of the rows is demanded
// first, then that of what they reach.
#[cfg(feature = "query")]
#[test]
fn a_query_seed_with_one_hop() {
    let g = graph();
    let scope = expression(
        json!({"query": "MATCH (n) WHERE n.kind = 'svc' RETURN n"}),
        Some(json!({"hops": 1})),
    );
    let (_, answer, demanded) = open_expression(&g, &scope);
    assert_eq!(answer["ok"], true, "{answer}");
    let (want, _) = evaluate(&g, &["hub", "n1", "n2"], &Rule::default());
    let (members, edges) = shape(&answer);
    assert_eq!(members, want);
    assert_eq!(edges, induced(&g, &want));
    // The first demand is for the rows only; the whole graph was never asked for.
    assert_eq!(demanded[0], vec!["hub", "n1", "n2"]);
    let asked: BTreeSet<String> = demanded.into_iter().flatten().collect();
    assert!(asked.is_subset(&want), "{asked:?}");
    assert!(!asked.contains("far") && !asked.contains("m"));
    // The rewrite is not Cypher's: the same members as the same expression on a whole-graph answer of the query operation.
    let mut full = whole(&g);
    let q =
        full.run_value(&json!({"op": "query", "query": "MATCH (n) WHERE n.kind = 'svc' RETURN n"}));
    assert_eq!(q["nodes"], json!(["hub", "n1", "n2"]));
}

// 4. An id list is a query. The neighbourhood of hops 0 is the same scope; its answer differs in its spelling only.
#[cfg(feature = "query")]
#[test]
fn an_id_list_as_a_query_is_a_neighbourhood_of_no_hops() {
    let g = graph();
    let by_query = expression(
        json!({"query": "MATCH (n) WHERE n.id IN $ids RETURN n", "params": {"ids": ["a", "b"]}}),
        Some(json!({"hops": 0})),
    );
    let old = json!({"kind": "neighbourhood", "anchors": ["a", "b"], "hops": 0});
    let (_, new, _) = open_expression(&g, &by_query);
    let (_, old, _) = open_expression(&g, &old);
    assert_eq!(new["ok"], true, "{new}");
    same_session_but_spelling(&old, &new);
    assert_eq!(shape(&new).0, set(&["a", "b"]));
}

// 8. The rewrite of the neighbourhood: the old kind and its spelling as an expression give the same members, boundary and state.
#[cfg(feature = "query")]
#[test]
fn a_neighbourhood_and_its_expression_agree() {
    let g = graph();
    for (direction, types, hops) in [
        ("both", None, 2),
        ("out", Some(json!(["calls"])), 2),
        ("in", None, 1),
    ] {
        let mut old = json!({"kind": "neighbourhood", "anchors": ["hub", "z1"], "hops": hops, "direction": direction});
        let mut expand = json!({"hops": hops, "direction": direction});
        if let Some(t) = types {
            old["edgeTypes"] = t.clone();
            expand["edgeTypes"] = t;
        }
        let by_query = expression(
            json!({"query": "MATCH (n) WHERE n.id IN $ids RETURN n", "params": {"ids": ["hub", "z1"]}}),
            Some(expand),
        );
        let (_, a, _) = open_expression(&g, &old);
        let (_, b, _) = open_expression(&g, &by_query);
        assert_eq!(a["ok"], true, "{a}");
        same_session_but_spelling(&a, &b);
    }
}

// 5. A bound with an ordering: breadth first by level, highest degree first within a level, ties by id, and the count that was left.
#[cfg(feature = "query")]
#[test]
fn a_bound_with_an_order_takes_the_busiest_first() {
    let g = graph();
    let seed = json!({"query": "MATCH (n) WHERE n.id = 'hub' RETURN n"});
    for (limit, hops) in [(2, 1), (3, 2), (4, 2), (6, 1), (7, 1), (100, 3)] {
        let scope = expression(
            seed.clone(),
            Some(json!({"hops": hops, "order": {"by": "degree", "dir": "desc"}, "limit": limit})),
        );
        let (_, answer, _) = open_expression(&g, &scope);
        assert_eq!(answer["ok"], true, "{answer}");
        let rule = Rule {
            hops,
            order: Some(("degree", true)),
            limit: Some(limit),
            ..Rule::default()
        };
        let (want, left) = evaluate(&g, &["hub"], &rule);
        let (members, edges) = shape(&answer);
        assert_eq!(members, want, "limit {limit} hops {hops}");
        assert_eq!(edges, induced(&g, &want));
        assert_eq!(
            answer["bound"],
            json!({"limit": limit, "reached": want.len() - 1 == limit, "left": left}),
            "limit {limit} hops {hops}"
        );
    }
    // n3 (5 edges) first, then a (3), then the ones with 2 by id.
    let scope = expression(
        seed.clone(),
        Some(json!({"order": {"by": "degree", "dir": "desc"}, "limit": 3})),
    );
    let (_, answer, _) = open_expression(&g, &scope);
    assert_eq!(shape(&answer).0, set(&["hub", "n3", "a", "n1"]));
    assert_eq!(
        answer["bound"],
        json!({"limit": 3, "reached": true, "left": 4})
    );
    // Ascending, and by the weight of the edge that leads there.
    let scope = expression(
        seed.clone(),
        Some(json!({"order": {"by": "degree", "dir": "asc"}, "limit": 2})),
    );
    let (_, answer, _) = open_expression(&g, &scope);
    assert_eq!(shape(&answer).0, set(&["hub", "n4", "n1"]));
    let scope = expression(
        seed,
        Some(json!({"order": {"by": {"edgeProperty": "weight"}, "dir": "desc"}, "limit": 2})),
    );
    let (_, answer, _) = open_expression(&g, &scope);
    assert_eq!(shape(&answer).0, set(&["hub", "n1", "n3"]));
}

// 5, determinism: the members are the same for any block order.
#[cfg(feature = "query")]
#[test]
fn the_members_do_not_depend_on_the_order_of_the_blocks() {
    let g = graph();
    let scope = expression(
        json!({"query": "MATCH (n) WHERE n.id = 'hub' RETURN n"}),
        Some(json!({"hops": 2, "order": {"by": "degree", "dir": "desc"}, "limit": 4})),
    );
    let mut straight = whole(&g);
    let (a, _) = serve(&mut straight, open_request(&scope), &g, &|_| {});
    let mut reversed = whole(&g);
    let (b, _) = serve(&mut reversed, open_request(&scope), &g, &|blocks| {
        blocks.reverse()
    });
    assert_eq!(a["ok"], true, "{a}");
    assert_eq!(a.to_string(), b.to_string());
}

// The rule's other keys, against the evaluation on the whole graph.
#[cfg(feature = "query")]
#[test]
fn direction_edge_types_and_node_kinds_narrow_the_expansion() {
    let g = graph();
    let seed = json!({"query": "MATCH (n) WHERE n.id = 'hub' RETURN n"});
    let cases: Vec<(Value, Rule)> = vec![
        (
            json!({"hops": 2, "direction": "out"}),
            Rule {
                hops: 2,
                inn: false,
                ..Rule::default()
            },
        ),
        (
            json!({"hops": 3, "direction": "in"}),
            Rule {
                hops: 3,
                out: false,
                ..Rule::default()
            },
        ),
        (
            json!({"hops": 2, "edgeTypes": ["uses"]}),
            Rule {
                hops: 2,
                edge_types: Some(&["uses"]),
                ..Rule::default()
            },
        ),
        (
            json!({"hops": 3, "nodeKinds": ["svc"]}),
            Rule {
                hops: 3,
                node_kinds: Some(&["svc"]),
                ..Rule::default()
            },
        ),
        (
            json!({"hops": 0}),
            Rule {
                hops: 0,
                ..Rule::default()
            },
        ),
        (json!({}), Rule::default()),
        (
            json!({"hops": 16}),
            Rule {
                hops: 16,
                ..Rule::default()
            },
        ),
    ];
    for (expand, rule) in cases {
        let (_, answer, _) = open_expression(&g, &expression(seed.clone(), Some(expand.clone())));
        assert_eq!(answer["ok"], true, "{expand}: {answer}");
        let (want, _) = evaluate(&g, &["hub"], &rule);
        let (members, edges) = shape(&answer);
        assert_eq!(members, want, "{expand}");
        assert_eq!(edges, induced(&g, &want), "{expand}");
        // Cycles, a self-loop and parallel edges stay, in their direction.
        for e in answer["members"]["edges"].as_array().unwrap() {
            let original = g["edges"]
                .as_array()
                .unwrap()
                .iter()
                .find(|o| o["id"] == e["id"])
                .unwrap();
            assert_eq!(original["source"], e["source"]);
            assert_eq!(original["target"], e["target"]);
        }
    }
}

// 9. A bound is not incompleteness: `bound` is its own key; `completeness` says what it always said.
#[cfg(feature = "query")]
#[test]
fn a_bound_is_reported_apart_from_completeness() {
    let g = graph();
    let seed = json!({"query": "MATCH (n) WHERE n.id = 'hub' RETURN n"});
    let rule = |limit: Option<u64>| {
        let mut e = json!({"hops": 1});
        if let Some(l) = limit {
            e["limit"] = json!(l);
        }
        expression(seed.clone(), Some(e))
    };
    let (_, bounded, _) = open_expression(&g, &rule(Some(2)));
    let (_, loose, _) = open_expression(&g, &rule(Some(100)));
    let (_, unbounded, _) = open_expression(&g, &rule(None));
    assert_eq!(
        bounded["bound"],
        json!({"limit": 2, "reached": true, "left": 5})
    );
    assert_eq!(
        loose["bound"],
        json!({"limit": 100, "reached": false, "left": 0})
    );
    assert!(unbounded.get("bound").is_none());
    // The members of a rule that did not cut are those of the rule without a limit.
    assert_eq!(shape(&loose), shape(&unbounded));
    assert_eq!(bounded["completeness"]["complete"], false);
    assert_eq!(bounded["completeness"]["reason"], "frontier");
    // A bound is never a reason of `completeness` (decision of 2026-12-13).
    for a in [&bounded, &loose, &unbounded] {
        assert_ne!(a["completeness"]["reason"], "bound", "{a}");
    }
}

// 5, the degree: edges as stored (parallel edges each), a self-loop once, an unresolved edge (no target, or a target the store
// lacks) not at all. Counted by hand from the graph below, with the edge to the hub included.
#[cfg(feature = "query")]
#[test]
fn the_degree_counts_stored_edges_a_self_loop_once_and_no_unresolved_edge() {
    let nodes = ["hub", "p", "q", "r", "s", "x"].map(|id| node(id, "fn", None));
    let g = json!({
        "nodes": nodes,
        "edges": [
            edge("hp", "calls", "hub", Some("p"), None), edge("hq", "calls", "hub", Some("q"), None),
            edge("hr", "calls", "hub", Some("r"), None), edge("hs", "calls", "hub", Some("s"), None),
            // p: hub edge and two parallel edges to x: 3.
            edge("px1", "calls", "p", Some("x"), None), edge("px2", "calls", "p", Some("x"), None),
            // q: hub edge and a self-loop: 2.
            edge("qq", "calls", "q", Some("q"), None),
            // r: hub edge; an edge without a target and an edge to an id the store lacks do not count: 1.
            edge("ropen", "calls", "r", None, None), edge("rghost", "calls", "r", Some("nowhere"), None),
            // s: hub edge and one edge to x: 2.
            edge("sx", "calls", "s", Some("x"), None),
        ]
    });
    let seed = json!({"query": "MATCH (n) WHERE n.id = 'hub' RETURN n"});
    for (dir, limit, want) in [
        ("desc", 2, set(&["hub", "p", "q"])),
        ("desc", 3, set(&["hub", "p", "q", "s"])),
        ("asc", 1, set(&["hub", "r"])),
        ("asc", 2, set(&["hub", "r", "q"])),
    ] {
        let scope = expression(
            seed.clone(),
            Some(json!({"order": {"by": "degree", "dir": dir}, "limit": limit})),
        );
        let (_, answer, _) = open_expression(&g, &scope);
        assert_eq!(answer["ok"], true, "{answer}");
        assert_eq!(shape(&answer).0, want, "{dir} {limit}");
    }
}

// Refusals: what the form does not take yet says so, and nothing is guessed.
#[test]
fn what_the_form_does_not_take_is_refused() {
    let g = graph();
    let refused = |scope: Value, needle: &str| {
        let (_, answer, _) = open_expression(&g, &scope);
        assert_eq!(answer["ok"], false, "{scope}: {answer}");
        assert_eq!(answer["error"], "scope", "{answer}");
        assert!(
            answer["message"].as_str().unwrap().contains(needle),
            "{scope}: {answer}"
        );
    };
    refused(expression(json!({"community": "c7"}), None), "community");
    refused(
        expression(json!({"search": {"mode": "keyword", "text": "x"}}), None),
        "search",
    );
    refused(expression(json!({"ids": ["a"]}), None), "subtree and query");
    refused(
        expression(json!({"subtree": "m", "query": "RETURN 1"}), None),
        "query",
    );
    refused(
        expression(json!({"subtree": "m"}), Some(json!({"hops": 17}))),
        "limit of 16",
    );
    refused(
        expression(json!({"subtree": "m"}), Some(json!({"hop": 1}))),
        "hop",
    );
    refused(
        expression(json!({"subtree": "m"}), Some(json!({"direction": "up"}))),
        "direction",
    );
    refused(
        expression(json!({"subtree": "m"}), Some(json!({"where": "x"}))),
        "where",
    );
    refused(
        expression(
            json!({"subtree": "m"}),
            Some(json!({"order": {"by": {"property": "t"}, "dir": "asc"}})),
        ),
        "property",
    );
    refused(
        expression(
            json!({"subtree": "m"}),
            Some(json!({"order": {"by": "degree"}})),
        ),
        "{by, dir}",
    );
    refused(
        expression(json!({"subtree": "m"}), Some(json!({"limit": -1}))),
        "limit",
    );
    let mut with_union = expression(json!({"subtree": "m"}), None);
    with_union["union"] = json!([]);
    refused(with_union, "union");
}

#[test]
fn a_query_seed_needs_a_session_that_holds_a_graph() {
    let g = graph();
    let scope = expression(json!({"query": "MATCH (n) RETURN n"}), None);
    // The stateless operation has no graph to query.
    let stateless = call(json!({"op": "openScope", "scope": scope, "revision": 7}));
    assert_eq!(stateless["ok"], false, "{stateless}");
    assert_eq!(stateless["error"], "scope", "{stateless}");
    // A session without a graph.
    let mut empty = EngineSession::default();
    let (answer, _) = serve(&mut empty, open_request(&scope), &g, &|_| {});
    assert_eq!(answer["ok"], false, "{answer}");
    assert_eq!(answer["error"], "scope", "{answer}");
}

#[cfg(feature = "query")]
#[test]
fn a_query_seed_that_cannot_seed_is_refused() {
    let g = graph();
    let refused = |query: &str, column: Option<&str>, error: &str| {
        let mut seeds = json!({"query": query});
        if let Some(c) = column {
            seeds["column"] = json!(c);
        }
        let (_, answer, _) = open_expression(&g, &expression(seeds, None));
        assert_eq!(answer["ok"], false, "{query}: {answer}");
        assert_eq!(answer["error"], error, "{query}: {answer}");
    };
    // No row, several columns without a name, a column that is not there, a query that does not run.
    refused(
        "MATCH (n) WHERE n.id = 'nobody' RETURN n",
        None,
        "emptySeeds",
    );
    refused("MATCH (a)-[r]->(b) RETURN a, b", None, "scope");
    refused("MATCH (a) RETURN a", Some("b"), "scope");
    refused("MATCH (a RETURN", None, "scope");
    // With a column, the nodes of that column.
    let (_, answer, _) = open_expression(
        &g,
        &expression(
            json!({"query": "MATCH (a)-[r:uses]->(b) RETURN a AS s, b AS t", "column": "t"}),
            None,
        ),
    );
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(shape(&answer).0, set(&["n4"]));
}

// A column that is not a set of nodes is not an empty one: the refusal says so.
#[cfg(feature = "query")]
#[test]
fn a_column_that_holds_no_nodes_or_a_mix_is_refused() {
    let g = graph();
    let refused = |query: &str, needle: &str| {
        let (_, answer, _) = open_expression(&g, &expression(json!({"query": query}), None));
        assert_eq!(answer["ok"], false, "{query}: {answer}");
        assert_eq!(answer["error"], "scope", "{query}: {answer}");
        assert!(
            answer["message"].as_str().unwrap().contains(needle),
            "{query}: {answer}"
        );
    };
    refused("MATCH (n:svc) RETURN n.id", "holds no nodes");
    refused("MATCH (n:svc) RETURN n.kind", "holds no nodes");
    refused(
        "MATCH (n) WHERE n.id IN ['hub', 'n1'] RETURN CASE n.id WHEN 'hub' THEN n ELSE n.id END",
        "not nodes",
    );
}

#[cfg(feature = "query")]
#[test]
fn a_scope_session_does_not_read_a_query_seed_yet() {
    let g = graph();
    let mut session = EngineSession::default();
    let (opened, _) = serve(
        &mut session,
        open_request(&json!({"kind": "neighbourhood", "anchors": ["hub"], "hops": 1})),
        &g,
        &|_| {},
    );
    assert_eq!(opened["ok"], true, "{opened}");
    let scope = expression(json!({"query": "MATCH (n) RETURN n"}), None);
    let (answer, _) = serve(&mut session, open_request(&scope), &g, &|_| {});
    assert_eq!(answer["ok"], false, "{answer}");
    assert!(answer["message"]
        .as_str()
        .unwrap()
        .contains("scope session"));
}

// An expression scope is opened again, not grown: the operations that read the declared scope say so.
#[test]
fn an_expression_scope_is_not_expanded_or_evicted_yet() {
    let g = graph();
    let scope = expression(json!({"subtree": "m"}), Some(json!({"hops": 1})));
    let (mut session, answer, _) = open_expression(&g, &scope);
    assert_eq!(answer["ok"], true, "{answer}");
    let (grown, _) = serve(
        &mut session,
        json!({"op": "expandScope", "at": ["hub"], "hops": 1}),
        &g,
        &|_| {},
    );
    assert_eq!(grown["ok"], false, "{grown}");
    assert!(grown["message"]
        .as_str()
        .unwrap()
        .contains("expression scope"));
}

// ADR 0050 section 3 and log 4: the golden test for the `labels` rewrite. The old kind and its spelling as an expression give the
// same members, boundary, stubs, completeness and scene (the scope kind is the oracle). One field differs by design: `rounds`, the
// number of demand rounds (the `labels` resolver certifies a kind with a block of its own, the query seed reads the session's whole
// graph), so it is dropped from the comparison. Per decision 4 the code of `labels` is not changed here.
#[cfg(feature = "query")]
#[test]
fn labels_and_its_expression_agree() {
    let same = |a: &Value, b: &Value, what: &Value| {
        let (mut a, mut b) = (a.clone(), b.clone());
        for v in [&mut a, &mut b] {
            v.as_object_mut().unwrap().remove("rounds");
        }
        for k in ["scope", "scopeKey", "q"] {
            for v in [&mut a, &mut b] {
                v.as_object_mut().unwrap().remove(k);
            }
        }
        for (k, v) in a.as_object().unwrap() {
            assert_eq!(v, &b[k], "key {k} of {what}");
        }
        assert_eq!(a, b);
    };
    let g = graph();
    let kinds_query = "MATCH (n) WHERE n.kind IN $kinds RETURN n";
    let ids_query = "MATCH (n) WHERE n.id IN $ids RETURN n";
    // labels {kinds}: all nodes of the kinds, no expansion.
    for kinds in [json!(["svc"]), json!(["fn"]), json!(["svc", "mod"])] {
        let old = json!({"kind": "labels", "kinds": kinds});
        let new = expression(
            json!({"query": kinds_query, "params": {"kinds": kinds}}),
            None,
        );
        let (_, a, _) = open_expression(&g, &old);
        let (_, b, _) = open_expression(&g, &new);
        assert_eq!(a["ok"], true, "{a}");
        assert_eq!(b["ok"], true, "{b}");
        same(&a, &b, &old);
    }
    // labels {kinds, anchors, hops} with anchors of the kinds. (Anchors outside the kinds, as hub with kinds fn, differ in `boundary`: ADR 0050 log 4.)
    for (anchors, hops, kinds) in [
        (json!(["hub"]), 1, json!(["svc"])),
        (json!(["n3"]), 2, json!(["fn", "svc"])),
    ] {
        let old = json!({"kind": "labels", "kinds": kinds, "anchors": anchors, "hops": hops});
        let new = expression(
            json!({"query": ids_query, "params": {"ids": anchors}}),
            Some(json!({"hops": hops, "nodeKinds": kinds})),
        );
        let (_, a, _) = open_expression(&g, &old);
        let (_, b, _) = open_expression(&g, &new);
        assert_eq!(a["ok"], true, "{a}");
        assert_eq!(b["ok"], true, "{b}");
        same(&a, &b, &old);
    }
}
