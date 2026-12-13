//! #351: a variable-length step whose end nodes are returned as ids (`DISTINCT id(b)`, `b.id`, `collect(DISTINCT id(b))`
//! after a sort, `count(DISTINCT id(b))`) goes breadth first. Each query is run as it is and again with a `WHERE` that reads
//! the list of edges (which keeps the path-by-path walk, the reference); the rows, and their order, must be the same on
//! seeded random graphs with self-loops, parallel edges, cycles and ids that repeat. A dense graph shows which path ran:
//! it fits a small budget only breadth first. Then the opt-in partial answer at the step limit.

use arqlet_query::{
    execute_partial, execute_partial_report, one_sided_shortest_reference, Direction, EdgeId,
    EdgeRef, ErrorClass, GraphStore, Limits, NodeId, Value,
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
    fn node_label(&self, _: NodeId) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::from("A")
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
    // The ids of the end nodes, each once (#411): breadth first, in the order of the search.
    let q = query(
        "",
        1,
        Some(8),
        "out",
        "RETURN collect(DISTINCT id(b)) AS ids",
        false,
    );
    assert!(rows(&store, &q, small).is_ok(), "{q}");
    // Shapes in which the order or the number of rows shows keep the walk.
    for tail in [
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

/// #405: the same shapes without `ORDER BY` go breadth first too. Their order is that of the search, not the walk's, so the
/// rows are compared as sets, the order only with itself (run twice).
const UNSORTED: &[&str] = &[
    "RETURN DISTINCT id(b) AS i",
    "RETURN DISTINCT id(b) AS i LIMIT 3",
    "RETURN DISTINCT a.id AS s, id(b) AS i",
    "RETURN DISTINCT b AS n",
];

fn sorted(rows: Vec<Vec<Value>>) -> Vec<String> {
    let mut out: Vec<String> = rows.iter().map(|r| format!("{r:?}")).collect();
    out.sort();
    out
}

#[test]
fn distinct_ids_without_order_by_equal_the_path_walk_as_a_set_and_fit_a_small_budget() {
    for seed in 0..6u64 {
        let store = Random::new(seed + 700, 9, 4 + 2 * seed as u32);
        for dir in ["out", "in", "both"] {
            for min in 0..=1 {
                for max in [Some(1), Some(2), Some(3)] {
                    for tail in UNSORTED.iter().filter(|t| !t.contains("LIMIT")) {
                        let fast = query("", min, max, dir, tail, false);
                        let slow = query("", min, max, dir, tail, true);
                        let a = rows(&store, &fast, Limits::default()).unwrap();
                        assert_eq!(a, rows(&store, &fast, Limits::default()).unwrap());
                        assert_eq!(
                            sorted(a),
                            sorted(rows(&store, &slow, Limits::default()).unwrap()),
                            "seed {seed}: {fast}"
                        );
                    }
                }
            }
        }
    }
    let store = Random::complete(10);
    let small = Limits {
        max_steps: 20_000,
        ..Limits::default()
    };
    for tail in UNSORTED {
        let fast = query("", 1, Some(8), "out", tail, false);
        assert!(rows(&store, &fast, small).is_ok(), "{fast}");
        let slow = query("", 1, Some(8), "out", tail, true);
        if tail.contains("LIMIT") && !tail.contains("ORDER BY") {
            // #413: a LIMIT without ORDER BY stops the walk early, so the walk answers where it used to run out of budget.
            assert!(rows(&store, &slow, small).is_ok(), "{slow}");
        } else {
            assert_eq!(
                rows(&store, &slow, small).unwrap_err().class,
                ErrorClass::Limit,
                "{slow}"
            );
        }
    }
    // min 2 on a complete graph (#313): every start is walked back to, so the layered check fails and the walk runs out of
    // budget as before.
    let q = "MATCH (a)-[r*2..8]->(b) RETURN DISTINCT id(b) AS i";
    assert_eq!(
        rows(&store, q, small).unwrap_err().class,
        ErrorClass::Limit,
        "{q}"
    );
    // A property of the end node (#414) goes breadth first, with a run again on the walk only when `1` and `1.0` meet.
    let q = "MATCH (a)-[r*1..8]->(b) RETURN DISTINCT b.name AS i";
    assert!(rows(&store, q, small).is_ok(), "{q}");
}

#[test]
fn a_larger_budget_never_answers_less_when_the_sort_or_distinct_runs_out_after_the_expansion() {
    let store = Random::new(31, 14, 40);
    let params = BTreeMap::new();
    for q in [
        "MATCH (a)-[r*1..4]-(b) WHERE size(r) >= 0 RETURN DISTINCT id(b) AS i ORDER BY i",
        "MATCH (a)-[r*1..4]-(b) WHERE size(r) >= 0 RETURN id(b) AS i ORDER BY i",
        "MATCH (a)-[r*1..4]-(b) WHERE size(r) >= 0 RETURN DISTINCT id(b) AS i",
        "MATCH (a)-[r*1..4]-(b) WITH id(b) AS i ORDER BY i RETURN collect(i) AS ids",
        "MATCH (a)-[r*1..4]-(b) RETURN DISTINCT id(b) AS i",
        "MATCH (a)-[r*1..4]-(b) RETURN DISTINCT id(b) AS i ORDER BY i",
    ] {
        let plan = lower(q).unwrap();
        let mut last: Option<usize> = None;
        let mut partial_after_expansion = false;
        for max_steps in (40..8_000u64).step_by(97) {
            let limits = Limits {
                max_steps,
                ..Limits::default()
            };
            match execute_partial_report(&plan, &store, &params, limits) {
                Ok((r, truncated, exceeded)) => {
                    let n = match r.rows.as_slice() {
                        [row] => match &row[0] {
                            Value::List(l) => l.len(),
                            _ => 1,
                        },
                        rows => rows.len(),
                    };
                    assert!(
                        last.is_none_or(|b| n >= b),
                        "{q}: {n} at {max_steps} after {last:?}"
                    );
                    last = Some(n);
                    assert!(!(truncated && exceeded), "{q}");
                    partial_after_expansion |=
                        (truncated || exceeded) && run(q, &store, &params, limits).is_err();
                }
                Err(e) => {
                    assert_eq!(e.class, ErrorClass::Limit);
                    assert!(last.is_none(), "{q}: error at {max_steps} after an answer");
                }
            }
        }
        assert!(partial_after_expansion, "{q}");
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

/// #411: the rows as sorted text, the lists inside them sorted (the order of a `collect` is the plan's business).
fn canonical(rows: Vec<Vec<Value>>) -> Vec<String> {
    let mut out: Vec<String> = rows
        .into_iter()
        .map(|mut row| {
            for cell in &mut row {
                if let Value::List(items) = cell {
                    items.sort_by_key(|v| format!("{v:?}"));
                }
            }
            format!("{row:?}")
        })
        .collect();
    out.sort();
    out
}

#[test]
fn shortest_paths_with_a_free_end_equal_the_search_per_pair_of_nodes() {
    let mut compared = 0;
    for seed in 0..8u64 {
        let store = Random::new(seed + 900, 8, 4 + 2 * seed as u32);
        for selector in ["shortestPath", "allShortestPaths"] {
            for rel in [
                "-[:K*..3]->",
                "<-[:K|L*0..3]-",
                "-[*..4]-",
                "-[*0..]->",
                "<-[*]-",
            ] {
                // `shortestPath` keeps one path of the minimal length, and the language does not say which (a search from
                // the start, from the end or from both ends keeps another). The pair form is the one-sided search per
                // pair here (`one_sided_shortest_reference`), which keeps the free form's path, so the edges are compared
                // where the free form searches from the start (the first two cases); the third searches from the end.
                let with_edges =
                    "RETURN a.id AS s, b.id AS v, length(p) AS l, [e IN relationships(p) | id(e)] AS es";
                let lengths = "RETURN a.id AS s, b.id AS v, length(p) AS l";
                let tail = with_edges;
                let tail3 = if selector == "shortestPath" {
                    lengths
                } else {
                    with_edges
                };
                for (free, pair) in [
                    (
                        format!("MATCH p = {selector}((a){rel}(b)) {tail}"),
                        format!("MATCH (a) MATCH (b) MATCH p = {selector}((a){rel}(b)) {tail}"),
                    ),
                    (
                        format!("MATCH p = {selector}((a {{id: 'n1'}}){rel}(b:b)) {tail}"),
                        format!(
                            "MATCH (a {{id: 'n1'}}) MATCH (b:b) MATCH p = {selector}((a){rel}(b)) {tail}"
                        ),
                    ),
                    (
                        format!("MATCH p = {selector}((a){rel}(b {{id: 'n2'}})) {tail3}"),
                        format!(
                            "MATCH (a) MATCH (b {{id: 'n2'}}) MATCH p = {selector}((a){rel}(b)) {tail3}"
                        ),
                    ),
                ] {
                    let got = rows(&store, &free, Limits::default())
                        .unwrap_or_else(|e| panic!("{free}: {e}"));
                    one_sided_shortest_reference(true);
                    let want = rows(&store, &pair, Limits::default())
                        .unwrap_or_else(|e| panic!("{pair}: {e}"));
                    one_sided_shortest_reference(false);
                    assert_eq!(canonical(got), canonical(want), "seed {seed}: {free}");
                    compared += 1;
                }
            }
        }
    }
    assert_eq!(compared, 8 * 2 * 5 * 3);
}

#[test]
fn a_pattern_written_from_its_pinned_right_end_equals_the_mirrored_one() {
    for seed in 0..8u64 {
        let store = Random::new(seed + 950, 8, 4 + 2 * seed as u32);
        for (right, left) in [
            (
                "MATCH (b)<-[:K*1..3]-(a {id: 'n1'}) RETURN a.id AS s, count(DISTINCT b.id) AS n",
                "MATCH (a {id: 'n1'})-[:K*1..3]->(b) RETURN a.id AS s, count(DISTINCT b.id) AS n",
            ),
            (
                "MATCH (a)-[:K|L*0..3]->(b {id: 'n2'}) RETURN DISTINCT a.id AS s",
                "MATCH (b {id: 'n2'})<-[:K|L*0..3]-(a) RETURN DISTINCT a.id AS s",
            ),
            (
                "MATCH (a)-[r:K]->(b:b {id: 'n2'}) RETURN a.id AS s, b.id AS v",
                "MATCH (b:b {id: 'n2'})<-[r:K]-(a) RETURN a.id AS s, b.id AS v",
            ),
        ] {
            let got =
                rows(&store, right, Limits::default()).unwrap_or_else(|e| panic!("{right}: {e}"));
            let want =
                rows(&store, left, Limits::default()).unwrap_or_else(|e| panic!("{left}: {e}"));
            assert_eq!(canonical(got), canonical(want), "seed {seed}: {right}");
        }
    }
}

#[test]
fn a_step_in_optional_match_and_collect_distinct_equal_the_path_walk() {
    for seed in 0..8u64 {
        let store = Random::new(seed + 970, 9, 3 + 2 * seed as u32);
        for (l, r) in [("-", "->"), ("<-", "-"), ("-", "-")] {
            for hops in ["*1..3", "*0..4", "*"] {
                let fast = format!(
                    "MATCH (a) OPTIONAL MATCH (a){l}[{hops}]{r}(b) WHERE b.id <> 'n0' \
                     RETURN a.id AS s, count(DISTINCT b.id) AS n, collect(DISTINCT b.id) AS l"
                );
                let walk = format!(
                    "MATCH (a) OPTIONAL MATCH (a){l}[r{hops}]{r}(b) WHERE b.id <> 'n0' AND size(r) >= 0 \
                     RETURN a.id AS s, count(DISTINCT b.id) AS n, collect(DISTINCT b.id) AS l"
                );
                let got = rows(&store, &fast, Limits::default())
                    .unwrap_or_else(|e| panic!("{fast}: {e}"));
                let want = rows(&store, &walk, Limits::default())
                    .unwrap_or_else(|e| panic!("{walk}: {e}"));
                assert_eq!(canonical(got), canonical(want), "seed {seed}: {fast}");
            }
        }
    }
}

/// The rows as sorted text, the order inside a list kept (the lists of edges and nodes of a path have an order).
fn by_row(rows: Vec<Vec<Value>>) -> Vec<String> {
    let mut out: Vec<String> = rows.iter().map(|row| format!("{row:?}")).collect();
    out.sort();
    out
}

#[test]
fn a_named_list_and_the_path_of_a_pattern_searched_from_its_right_end_read_left_to_right() {
    // `(b)<-[r*]-(a {id: 'n1'})` starts at the pinned right node; the list `r`, `nodes(p)` and `relationships(p)` still read
    // from the left node `b`, as when `b` is bound first and the search starts there (the reference).
    for seed in 0..8u64 {
        let store = Random::new(seed + 1100, 8, 5 + 2 * seed as u32);
        for (l, r) in [("<-", "-"), ("-", "-"), ("-", "->")] {
            for hops in ["*1..3", "*2", "*0..2"] {
                let tail = "RETURN b.id AS b, a.id AS a, [x IN r | id(x)] AS r, [n IN nodes(p) | n.id] AS ns, \
                            [x IN relationships(p) | id(x)] AS rs, length(p) AS len";
                let pinned = format!("MATCH p = (b){l}[r{hops}]{r}(a {{id: 'n1'}}) {tail}");
                let reference =
                    format!("MATCH (b) MATCH p = (b){l}[r{hops}]{r}(a {{id: 'n1'}}) {tail}");
                let got = rows(&store, &pinned, Limits::default())
                    .unwrap_or_else(|e| panic!("{pinned}: {e}"));
                let want = rows(&store, &reference, Limits::default())
                    .unwrap_or_else(|e| panic!("{reference}: {e}"));
                assert_eq!(by_row(got), by_row(want), "seed {seed}: {pinned}");
            }
        }
    }
}

#[test]
fn point_to_point_shortest_paths_between_two_pinned_ends_search_per_pair() {
    // Both ends are pinned by an id: the target is bound and the search stops at its level, as before the free end node.
    let q = "MATCH p = shortestPath((a {id: 'n1'})-[*]->(b {id: 'n2'})) RETURN length(p) AS l";
    let plan = lower(q).unwrap();
    let shortest = plan.ops.iter().find_map(|op| match op {
        arqlet_query::plan::Op::Shortest(s) => Some(s),
        _ => None,
    });
    assert!(shortest.expect("a Shortest").expand.to_bound, "{plan:?}");
    // A free end, or an end that only has a label, is one search over everything the start reaches.
    for q in [
        "MATCH p = shortestPath((a {id: 'n1'})-[*]->(b)) RETURN length(p) AS l",
        "MATCH p = shortestPath((a {id: 'n1'})-[*]->(b:b)) RETURN length(p) AS l",
    ] {
        let plan = lower(q).unwrap();
        let shortest = plan.ops.iter().find_map(|op| match op {
            arqlet_query::plan::Op::Shortest(s) => Some(s),
            _ => None,
        });
        assert!(!shortest.expect("a Shortest").expand.to_bound, "{q}");
    }
}

#[test]
fn a_where_that_is_always_true_is_dropped_and_no_other_is() {
    fn any_filter(ops: &[arqlet_query::plan::Op]) -> bool {
        use arqlet_query::plan::Op;
        ops.iter().any(|op| match op {
            Op::Filter(_) => true,
            Op::Optional(inner) => any_filter(inner),
            _ => false,
        })
    }
    let has_filter = |q: &str| any_filter(&lower(q).unwrap().ops);
    // Dropped: a constant, and the condition of a variable the pattern binds.
    assert!(!has_filter("MATCH (a) WHERE 1 = 1 RETURN a.id"));
    assert!(!has_filter(
        "MATCH (a)-[r]->(b) WHERE b IS NOT NULL AND 1 = 1 RETURN a.id"
    ));
    // Kept: in an OPTIONAL MATCH the variable may be null, and a `WITH ... WHERE` follows a projection.
    assert!(has_filter(
        "MATCH (a) OPTIONAL MATCH (a)-[:K]->(b) WHERE b IS NOT NULL RETURN a.id"
    ));
    assert!(has_filter(
        "MATCH (a) OPTIONAL MATCH (a)-[:K]->(b) WITH a, b WHERE b IS NOT NULL RETURN a.id"
    ));
    let store = Random::new(77, 7, 12);
    let count = |q: &str| rows(&store, q, Limits::default()).unwrap();
    // `WITH a, b WHERE b IS NOT NULL` keeps only the rows that have a `b`.
    let with = count(
        "MATCH (a) OPTIONAL MATCH (a)-[:K]->(b) WITH a, b WHERE b IS NOT NULL RETURN count(*) AS n",
    );
    let hop = count("MATCH (a)-[:K]->(b) RETURN count(*) AS n");
    assert_eq!(with, hop);
    // `1 = 1 AND null` is null: no row. `1 = 2 OR a IS NOT NULL` holds for every node.
    assert_eq!(
        count("MATCH (a) WHERE 1 = 1 AND null RETURN count(*) AS n"),
        vec![vec![Value::Int(0)]]
    );
    assert_eq!(
        count("MATCH (a) WHERE 1 = 2 OR a IS NOT NULL RETURN count(*) AS n"),
        vec![vec![Value::Int(7)]]
    );
}
