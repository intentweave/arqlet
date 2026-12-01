//! #351: a variable-length step whose end nodes are returned as ids (`DISTINCT id(b)`, `b.id`, `collect(DISTINCT id(b))`
//! after a sort, `count(DISTINCT id(b))`) goes breadth first. Each query is run as it is and again with a `WHERE` that reads
//! the list of edges (which keeps the path-by-path walk, the reference); the rows, and their order, must be the same on
//! seeded random graphs with self-loops, parallel edges, cycles and ids that repeat. A dense graph shows which path ran:
//! it fits a small budget only breadth first. Then the opt-in partial answer at the step limit.

use arqlet_query::{
    execute_partial, Direction, EdgeId, EdgeRef, ErrorClass, GraphStore, Limits, NodeId, Value,
};
use arqlet_query_cypher::{lower, run};
use std::collections::BTreeMap;

struct Random {
    nodes: usize,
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
            nodes: nodes as usize,
            edges: (0..edges)
                .map(|_| {
                    let kind = ["K", "L", "K"][(next(&mut s) % 3) as usize];
                    (
                        kind,
                        (next(&mut s) % u64::from(nodes)) as u32,
                        (next(&mut s) % u64::from(nodes)) as u32,
                    )
                })
                .collect(),
        }
    }

    fn complete(nodes: u32) -> Random {
        let mut edges = Vec::new();
        for a in 0..nodes {
            for b in 0..nodes {
                if a != b {
                    edges.push(("K", a, b));
                }
            }
        }
        Random {
            nodes: nodes as usize,
            edges,
        }
    }
}

impl GraphStore for Random {
    fn node_count(&self) -> usize {
        self.nodes
    }
    fn node_label(&self, _: NodeId) -> &str {
        "A"
    }
    fn node_property(&self, node: NodeId, key: &str) -> Value {
        match key {
            // Nodes 8 and up repeat the ids of the first ones.
            "id" => Value::String(format!("n{}", node.0 % 8)),
            _ => Value::Null,
        }
    }
    fn edge_count(&self) -> usize {
        self.edges.len()
    }
    fn edge_type(&self, edge: EdgeId) -> &str {
        self.edges[edge.0 as usize].0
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
                    other: NodeId(if from { *t } else { *s }),
                }),
                _ => {}
            }
        }
        out
    }
}

/// The query shapes: the tail after `MATCH <pattern> {W}`; `{W}` is empty, or reads the list of edges.
const TAILS: &[&str] = &[
    "RETURN DISTINCT id(b) AS i ORDER BY i",
    "RETURN DISTINCT b.id AS i ORDER BY i DESC",
    "RETURN DISTINCT a.id AS s, id(b) AS i ORDER BY i, s",
    "WITH DISTINCT id(b) AS i ORDER BY i RETURN collect(i) AS ids",
    "WITH id(b) AS i ORDER BY i RETURN collect(DISTINCT i) AS ids",
    "WITH id(b) AS i ORDER BY i DESC RETURN count(DISTINCT i) AS n",
    "RETURN count(DISTINCT id(b)) AS n",
    "RETURN DISTINCT id(b) AS i ORDER BY i SKIP 1 LIMIT 3",
];

fn query(types: &str, min: u32, max: Option<u32>, dir: &str, tail: &str, observed: bool) -> String {
    let hops = match max {
        Some(m) => format!("*{min}..{m}"),
        None => format!("*{min}.."),
    };
    let (l, r) = match dir {
        "out" => ("-", "->"),
        "in" => ("<-", "-"),
        _ => ("-", "-"),
    };
    let watch = if observed { "WHERE size(r) >= 0" } else { "" };
    format!("MATCH (a){l}[r{types}{hops}]{r}(b) {watch} {tail}")
}

fn rows(
    store: &Random,
    q: &str,
    limits: Limits,
) -> Result<Vec<Vec<Value>>, arqlet_query::QueryError> {
    run(q, store, &BTreeMap::new(), limits).map(|r| r.rows)
}

#[test]
fn ids_of_the_end_nodes_equal_the_path_walk_on_random_multigraphs() {
    let mut compared = 0;
    for seed in 0..8u64 {
        let store = Random::new(seed + 500, 9 + (seed as u32 % 2), 3 + 2 * seed as u32);
        for dir in ["out", "in", "both"] {
            for types in ["", ":K", ":K|L"] {
                for min in 0..=1 {
                    for max in [Some(1), Some(3), Some(5), None] {
                        for tail in TAILS {
                            let fast = query(types, min, max, dir, tail, false);
                            let slow = query(types, min, max, dir, tail, true);
                            assert_eq!(
                                rows(&store, &fast, Limits::default()).unwrap(),
                                rows(&store, &slow, Limits::default()).unwrap(),
                                "seed {seed}: {fast}"
                            );
                            compared += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(compared, 8 * 3 * 3 * 2 * 4 * TAILS.len());
}

#[test]
fn only_the_breadth_first_path_fits_a_small_budget_on_a_dense_graph() {
    // Ten nodes, every ordered pair joined: *1..8 has far more paths than the budget has steps.
    let store = Random::complete(10);
    let small = Limits {
        max_steps: 20_000,
        ..Limits::default()
    };
    for tail in TAILS {
        let fast = query("", 1, Some(8), "out", tail, false);
        assert!(rows(&store, &fast, small).is_ok(), "{fast}");
        let slow = query("", 1, Some(8), "out", tail, true);
        let e = rows(&store, &slow, small).unwrap_err();
        assert_eq!(e.class, ErrorClass::Limit, "{slow}");
    }
    // Shapes in which the order or the number of rows shows keep the walk.
    for tail in [
        "RETURN DISTINCT id(b) AS i",
        "RETURN collect(DISTINCT id(b)) AS ids",
        "WITH id(b) AS i ORDER BY i RETURN collect(i) AS ids",
        "RETURN id(b) AS i",
    ] {
        let q = query("", 1, Some(8), "out", tail, false);
        assert_eq!(
            rows(&store, &q, small).unwrap_err().class,
            ErrorClass::Limit,
            "{q}"
        );
    }
}

#[test]
fn the_ids_come_sorted_each_once_where_two_nodes_share_an_id() {
    let store = Random::complete(10);
    let q = query(
        "",
        1,
        None,
        "both",
        "RETURN DISTINCT id(b) AS i ORDER BY i",
        false,
    );
    let got = rows(&store, &q, Limits::default()).unwrap();
    let want: Vec<Vec<Value>> = (0..8)
        .map(|i| vec![Value::String(format!("n{i}"))])
        .collect();
    assert_eq!(got, want);
}

#[test]
fn at_the_step_limit_the_partial_answer_is_what_was_found_and_the_default_is_the_error() {
    let store = Random::complete(10);
    let q = "MATCH (a {id: 'n0'})-[r*1..8]->(b) WITH id(b) AS i ORDER BY i RETURN collect(DISTINCT i) AS ids";
    let plan = lower(q).unwrap();
    let params = BTreeMap::new();
    let limits = Limits {
        max_steps: 20,
        ..Limits::default()
    };
    // The default: the error, as before.
    let e = run(q, &store, &params, limits).unwrap_err();
    assert_eq!(e.class, ErrorClass::Limit);
    assert!(
        e.message.starts_with("stopped after 21 steps"),
        "{}",
        e.message
    );
    // Opted in: the ids the breadth-first search had found, the same every time.
    let first = execute_partial(&plan, &store, &params, limits).unwrap();
    assert_eq!(
        first,
        execute_partial(&plan, &store, &params, limits).unwrap()
    );
    let (found, truncated) = first;
    assert!(truncated);
    let Value::List(ids) = &found.rows[0][0] else {
        panic!("a list");
    };
    assert!(!ids.is_empty() && ids.len() < 8, "{ids:?}");
    // Within the budget: the whole answer, not truncated.
    let (whole, truncated) = execute_partial(&plan, &store, &params, Limits::default()).unwrap();
    assert!(!truncated);
    let Value::List(all) = &whole.rows[0][0] else {
        panic!("a list");
    };
    assert_eq!(all.len(), 8);
    assert!(ids.iter().all(|i| all.contains(i)));
}
