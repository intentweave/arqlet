//! #313: pattern predicates and `EXISTS { … }` against the `OPTIONAL MATCH … WITH n, count(x) AS k WHERE k = 0` formulation
//! on seeded random graphs (with self-loops, parallel edges and cycles), and the budget: an existence test stops at the first
//! match and counts the steps it takes.

use arqlet_query::{Direction, EdgeId, EdgeRef, ErrorClass, GraphStore, Limits, NodeId, Value};
use arqlet_query_cypher::run;
use std::collections::BTreeMap;

/// Nodes of kind `A` or `B` with an integer `x` (missing on some), edges of type `K` or `L`; ends are random, so loops,
/// parallel edges and cycles occur.
struct Random {
    nodes: Vec<(&'static str, Option<i64>)>,
    edges: Vec<(&'static str, u32, u32)>,
}

fn next(state: &mut u64) -> u64 {
    // splitmix64
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

impl Random {
    fn new(seed: u64, nodes: u32, edges: u32) -> Random {
        let mut s = seed;
        Random {
            nodes: (0..nodes)
                .map(|_| {
                    let kind = if next(&mut s) % 2 == 0 { "A" } else { "B" };
                    let x = (next(&mut s) % 4 != 0).then(|| (next(&mut s) % 3) as i64);
                    (kind, x)
                })
                .collect(),
            edges: (0..edges)
                .map(|_| {
                    let kind = if next(&mut s) % 3 == 0 { "L" } else { "K" };
                    (
                        kind,
                        (next(&mut s) % u64::from(nodes)) as u32,
                        (next(&mut s) % u64::from(nodes)) as u32,
                    )
                })
                .collect(),
        }
    }
}

impl GraphStore for Random {
    fn node_count(&self) -> usize {
        self.nodes.len()
    }
    fn node_label(&self, node: NodeId) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::from(self.nodes[node.0 as usize].0)
    }
    fn node_property(&self, node: NodeId, key: &str) -> Value {
        match key {
            "id" => Value::String(format!("n{}", node.0)),
            "x" => self.nodes[node.0 as usize]
                .1
                .map_or(Value::Null, Value::Int),
            _ => Value::Null,
        }
    }
    fn edge_count(&self) -> usize {
        self.edges.len()
    }
    fn edge_type(&self, edge: EdgeId) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::from(self.edges[edge.0 as usize].0)
    }
    fn edge_property(&self, edge: EdgeId, key: &str) -> Value {
        match key {
            "id" => Value::String(format!("e{}", edge.0)),
            _ => Value::Null,
        }
    }
    fn edges_of(&self, node: NodeId, direction: Direction) -> Vec<EdgeRef> {
        let mut out = Vec::new();
        for (i, (_, s, t)) in self.edges.iter().enumerate() {
            let edge = EdgeId(i as u32);
            let (from, to) = (*s == node.0, *t == node.0);
            let other = |a: u32, b: u32| NodeId(if a == node.0 { b } else { a });
            match direction {
                Direction::Out if from => out.push(EdgeRef {
                    edge,
                    other: NodeId(*t),
                }),
                Direction::In if to => out.push(EdgeRef {
                    edge,
                    other: NodeId(*s),
                }),
                Direction::Both if from || to => out.push(EdgeRef {
                    edge,
                    other: other(*s, *t),
                }),
                _ => {}
            }
        }
        out
    }
}

fn ids(store: &Random, query: &str) -> Vec<Value> {
    let mut rows: Vec<Value> = run(query, store, &BTreeMap::new(), Limits::default())
        .unwrap_or_else(|e| panic!("{query}: {e}"))
        .rows
        .into_iter()
        .map(|mut r| r.remove(0))
        .collect();
    rows.sort_by_key(|v| format!("{v:?}"));
    rows
}

/// `(pattern predicate or EXISTS body, the same as the pattern of an OPTIONAL MATCH, the variable that is counted)`.
const FORMS: &[(&str, &str, &str)] = &[
    ("(n)<-[:K]-()", "(n)<-[:K]-(x)", ""),
    ("(n)-[:K]->()", "(n)-[:K]->(x)", ""),
    ("(n)-[:K]-()", "(n)-[:K]-(x)", ""),
    ("(n)-->(:B {x: 1})", "(n)-->(x:B {x: 1})", ""),
    ("(n)-[:K]->(n)", "(n)-[:K]->(x) WHERE x = n", ""),
    (
        "(n)-[:K]->()-[:K]->(n)",
        "(n)-[:K]->(y)-[:K]->(x) WHERE x = n",
        "",
    ),
    (
        "(n)-[:K]->(n)-[:K]->(n)",
        "(n)-[:K]->(y)-[:K]->(x) WHERE x = n AND y = n",
        "",
    ),
    ("(n)-[:K*1..3]->(:B)", "(n)-[:K*1..3]->(x:B)", ""),
    ("(n)-[:K*2]->(n)", "(n)-[:K*2]->(x) WHERE x = n", ""),
    ("(n)-[:K|L]->()-[:L]->()", "(n)-[:K|L]->(y)-[:L]->(x)", ""),
];

#[test]
fn exists_equals_the_optional_match_count_on_random_graphs() {
    let mut checked = 0;
    for seed in 0..25u64 {
        let store = Random::new(seed, 9, 20 + seed as u32 % 7);
        for (pattern, optional, _) in FORMS {
            // `WHERE` in the optional pattern is written after it, so a form with one is split at its first `WHERE`.
            let (path, filter) = match optional.split_once(" WHERE ") {
                Some((p, f)) => (p, format!(" WHERE {f}")),
                None => (*optional, String::new()),
            };
            // The formulation under test: every form binds `x` (the far end, null when nothing matched), so `count(x) > 0`
            // means at least one match; for the forms with `y` in the middle `x` is still the far end.
            let optional_query = |positive: bool| {
                format!(
                    "MATCH (n:A) OPTIONAL MATCH {path}{filter} WITH n, count(x) AS k WHERE {} RETURN n.id AS i",
                    if positive { "k > 0" } else { "k = 0" }
                )
            };
            for positive in [true, false] {
                let predicate = format!("{}{pattern}", if positive { "" } else { "NOT " });
                let want = ids(&store, &optional_query(positive));
                let direct = ids(
                    &store,
                    &format!("MATCH (n:A) WHERE {predicate} RETURN n.id AS i"),
                );
                let subquery = ids(
                    &store,
                    &format!(
                        "MATCH (n:A) WHERE {}EXISTS {{ MATCH {pattern} }} RETURN n.id AS i",
                        if positive { "" } else { "NOT " }
                    ),
                );
                let function = ids(
                    &store,
                    &format!(
                        "MATCH (n:A) WHERE {}exists({pattern}) RETURN n.id AS i",
                        if positive { "" } else { "NOT " }
                    ),
                );
                assert_eq!(direct, want, "seed {seed}: {predicate}");
                assert_eq!(subquery, want, "seed {seed}: EXISTS {pattern}");
                assert_eq!(function, want, "seed {seed}: exists({pattern})");
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 25 * FORMS.len() * 2);
}

#[test]
fn exists_with_a_filter_equals_the_optional_match_with_the_same_filter() {
    for seed in 0..25u64 {
        let store = Random::new(seed, 9, 24);
        let want = ids(
            &store,
            "MATCH (n) OPTIONAL MATCH (n)-[:K]->(m) WHERE m.x > 0 WITH n, count(m) AS k WHERE k > 0 RETURN n.id AS i",
        );
        let got = ids(
            &store,
            "MATCH (n) WHERE EXISTS { MATCH (n)-[:K]->(m) WHERE m.x > 0 } RETURN n.id AS i",
        );
        assert_eq!(got, want, "seed {seed}");
        // NOT of a test over a property that is null for some nodes: the filter drops them inside, so NOT keeps the node.
        let want = ids(
            &store,
            "MATCH (n) OPTIONAL MATCH (n)-[:K]->(m) WHERE m.x > 0 WITH n, count(m) AS k WHERE k = 0 RETURN n.id AS i",
        );
        let got = ids(
            &store,
            "MATCH (n) WHERE NOT EXISTS { MATCH (n)-[:K]->(m) WHERE m.x > 0 } RETURN n.id AS i",
        );
        assert_eq!(got, want, "seed {seed}");
    }
}

/// A hub with `n` outgoing edges, and a few small nodes.
fn hub(n: u32) -> Random {
    let mut nodes = vec![("A", Some(1))];
    nodes.extend((0..n).map(|_| ("B", Some(1))));
    let edges = (1..=n).map(|i| ("K", 0, i)).collect();
    Random { nodes, edges }
}

#[test]
fn an_existence_test_stops_at_the_first_match_and_counts_its_steps() {
    let store = hub(10_000);
    let tight = Limits {
        max_steps: 15_000,
        ..Limits::default()
    };
    let exists = "MATCH (n:A) WHERE (n)-[:K]->() RETURN count(*) AS c";
    let result = run(exists, &store, &BTreeMap::new(), tight).unwrap();
    assert_eq!(result.rows, vec![vec![Value::Int(1)]]);
    // The same question as an `OPTIONAL MATCH` looks at every edge and runs out of budget.
    let optional = "MATCH (n:A) OPTIONAL MATCH (n)-[:K]->(x) WITH n, count(x) AS k WHERE k > 0 RETURN count(*) AS c";
    let e = run(optional, &store, &BTreeMap::new(), tight).unwrap_err();
    assert_eq!(e.class, ErrorClass::Limit, "{e}");
    // Not finding anything looks at every candidate: the budget then stops it, deterministically and with the same text.
    let none = "MATCH (n:A) WHERE (n)-[:L]->() RETURN count(*) AS c";
    let first = run(none, &store, &BTreeMap::new(), tight).unwrap_err();
    let second = run(none, &store, &BTreeMap::new(), tight).unwrap_err();
    assert_eq!(first.class, ErrorClass::Limit);
    assert_eq!(first.message, second.message);
    // A budget that fits gives the answer, and the answer does not depend on the budget.
    let wide = run(none, &store, &BTreeMap::new(), Limits::default()).unwrap();
    assert_eq!(wide.rows, vec![vec![Value::Int(0)]]);
    // One step per node scanned, per edge looked at and per row: the same on every run.
    let steps = |limit: u64| {
        let limits = Limits {
            max_steps: limit,
            ..Limits::default()
        };
        run(none, &store, &BTreeMap::new(), limits).is_ok()
    };
    let needed = (1..).find(|n| steps(*n)).unwrap();
    assert!(needed > 20_000 && needed < 20_100, "{needed}");
    assert!(steps(needed) && !steps(needed - 1));
}

#[test]
fn a_variable_length_existence_test_stops_at_the_first_end_node() {
    // A chain `n0 -> n1 -> … ` of 2000 nodes: reaching anything takes one edge, so the test costs a handful of steps.
    let nodes: Vec<_> = (0..2000).map(|_| ("A", Some(1))).collect();
    let edges = (0..1999).map(|i| ("K", i, i + 1)).collect();
    let store = Random { nodes, edges };
    let tight = Limits {
        max_steps: 20_000,
        ..Limits::default()
    };
    let q = "MATCH (n) WHERE (n)-[:K*]->() RETURN count(*) AS c";
    let r = run(q, &store, &BTreeMap::new(), tight).unwrap();
    assert_eq!(r.rows, vec![vec![Value::Int(1999)]]);
}

#[test]
fn a_null_variable_matches_nothing_and_the_test_is_never_null() {
    let store = hub(3);
    let r = run(
        "MATCH (n:A) OPTIONAL MATCH (n)<-[:K]-(m) RETURN EXISTS { (m)-[:K]->() } AS a, NOT EXISTS { (m)-->() } AS b, \
         EXISTS { (m)-->() } IS NULL AS c",
        &store,
        &BTreeMap::new(),
        Limits::default(),
    )
    .unwrap();
    assert_eq!(
        r.rows,
        vec![vec![
            Value::Bool(false),
            Value::Bool(true),
            Value::Bool(false)
        ]]
    );
}

#[test]
fn a_pattern_predicate_names_only_variables_in_scope() {
    let store = hub(3);
    let run_q = |q: &str| run(q, &store, &BTreeMap::new(), Limits::default());
    // `a` is not projected: the predicate cannot name it (the rows would read a stale slot).
    let e = run_q("MATCH (a) WITH a.id AS i WHERE (a)-->() RETURN count(*) AS c").unwrap_err();
    assert_eq!(e.class, ErrorClass::Syntax, "{e}");
    assert!(e.message.contains("not defined here"), "{e}");
    // After an aggregation decypher refuses it as unresolved.
    let e = run_q("MATCH (a) WITH a.id AS i, count(*) AS k WHERE (a)-->() RETURN i").unwrap_err();
    assert_eq!(e.class, ErrorClass::Syntax, "{e}");
    // A projected name is in scope.
    let r = run_q("MATCH (a) WITH a AS n WHERE (n)-->() RETURN count(*) AS c").unwrap();
    assert_eq!(r.rows, vec![vec![Value::Int(1)]]);
    // In `EXISTS { }` a name that is out of scope is a new variable of the subquery.
    let r = run_q("MATCH (a) WITH a AS n WHERE EXISTS { MATCH (n)-->(a) } RETURN count(*) AS c")
        .unwrap();
    assert_eq!(r.rows, vec![vec![Value::Int(1)]]);
    // A subquery that reads an outer variable that is out of scope as a value is refused, not read as null.
    let e = run_q("MATCH (a) WITH a.id AS i WHERE EXISTS { MATCH (x) WHERE x.id = a.id } RETURN i")
        .unwrap_err();
    assert_eq!(e.class, ErrorClass::Unsupported, "{e}");
    // A bare node pattern on a null variable inside the body matches nothing.
    let r = run_q(
        "MATCH (n:A) OPTIONAL MATCH (n)<-[:K]-(m) WITH n, m \
         RETURN EXISTS { MATCH (m) } AS a, EXISTS { UNWIND [1] AS u MATCH (m), (k) } AS b",
    )
    .unwrap();
    assert_eq!(r.rows, vec![vec![Value::Bool(false), Value::Bool(false)]]);
}
