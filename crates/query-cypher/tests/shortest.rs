//! shortestPath, allShortestPaths and path values (#427) against a brute-force reference, over small random graphs with
//! cycles, self-loops and parallel edges (a fixed seed, so the run is deterministic).
//!
//! Properties: `shortestPath` has the length of the breadth-first distance (no row when there is no path); the paths of
//! `allShortestPaths` are exactly the edge-simple paths of that length, each once; the one path of `shortestPath` is the first
//! of the paths of `allShortestPaths`; the answer and the steps counted are the same on every run; a path reads its nodes and
//! edges consistently in the direction of the pattern; a larger budget never changes the answer it gave.
use arqlet_query::{
    execute_counted, explain, Direction, EdgeId, EdgeRef, ErrorClass, GraphStore, Limits, NodeId,
    Value,
};
use arqlet_query_cypher::{lower, run};
use std::collections::{BTreeMap, BTreeSet};

struct MemStore {
    nodes: usize,
    /// source, target, type
    edges: Vec<(u32, u32, &'static str)>,
}

impl GraphStore for MemStore {
    fn node_count(&self) -> usize {
        self.nodes
    }
    fn node_label(&self, _: NodeId) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::from("N")
    }
    fn node_property(&self, node: NodeId, key: &str) -> Value {
        match key {
            "id" => Value::String(format!("n{}", node.0)),
            _ => Value::Null,
        }
    }
    fn edge_count(&self) -> usize {
        self.edges.len()
    }
    fn edge_type(&self, edge: EdgeId) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::from(self.edges[edge.0 as usize].2)
    }
    fn edge_property(&self, edge: EdgeId, key: &str) -> Value {
        match key {
            "id" => Value::String(format!("e{}", edge.0)),
            _ => Value::Null,
        }
    }
    fn edges_of(&self, node: NodeId, direction: Direction) -> Vec<EdgeRef> {
        let mut out = Vec::new();
        for (i, (s, t, _)) in self.edges.iter().enumerate() {
            let (outgoing, incoming) = (*s == node.0, *t == node.0);
            let wanted = match direction {
                Direction::Out => outgoing,
                Direction::In => incoming,
                Direction::Both => outgoing || incoming,
            };
            if wanted {
                let other = if outgoing && direction != Direction::In {
                    *t
                } else {
                    *s
                };
                out.push(EdgeRef {
                    edge: EdgeId(i as u32),
                    other: NodeId(other),
                });
            }
        }
        out
    }
}

/// A small generator (xorshift): the same sequence on every platform.
struct Rng(u64);
impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

fn graph(seed: u64) -> MemStore {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let nodes = 2 + rng.below(7) as usize;
    let count = nodes as u64 + rng.below(2 * nodes as u64 + 1);
    let edges = (0..count)
        .map(|_| {
            (
                rng.below(nodes as u64) as u32,
                rng.below(nodes as u64) as u32,
                if rng.below(3) == 0 { "B" } else { "A" },
            )
        })
        .collect();
    MemStore { nodes, edges }
}

#[derive(Clone, Copy, Debug)]
enum Dir {
    Out,
    In,
    Both,
}

/// The steps of the reference: (edge, from, to), edges in order; a self-loop is one step.
fn steps(g: &MemStore, dir: Dir, types: &[&str]) -> Vec<(u32, u32, u32)> {
    let mut out = Vec::new();
    for (i, (s, t, kind)) in g.edges.iter().enumerate() {
        if !types.is_empty() && !types.contains(kind) {
            continue;
        }
        let i = i as u32;
        if matches!(dir, Dir::Out | Dir::Both) {
            out.push((i, *s, *t));
        }
        if matches!(dir, Dir::In | Dir::Both) && !(matches!(dir, Dir::Both) && s == t) {
            out.push((i, *t, *s));
        }
    }
    out
}

/// The breadth-first distance, by levels (a different loop from the engine's: a set per level).
fn distance(g: &MemStore, st: &[(u32, u32, u32)], a: u32, b: u32) -> Option<usize> {
    let mut seen = BTreeSet::from([a]);
    let mut level = BTreeSet::from([a]);
    let mut d = 0;
    while !level.contains(&b) {
        let next: BTreeSet<u32> = st
            .iter()
            .filter(|(_, f, t)| level.contains(f) && !seen.contains(t))
            .map(|(_, _, t)| *t)
            .collect();
        if next.is_empty() {
            return None;
        }
        seen.extend(&next);
        level = next;
        d += 1;
        let _ = g;
    }
    Some(d)
}

/// Every edge-simple path of exactly `len` edges from `a` to `b`, as (nodes, edges).
fn paths_of_length(
    st: &[(u32, u32, u32)],
    a: u32,
    b: u32,
    len: usize,
) -> BTreeSet<(Vec<u32>, Vec<u32>)> {
    fn go(
        st: &[(u32, u32, u32)],
        at: u32,
        b: u32,
        left: usize,
        nodes: &mut Vec<u32>,
        edges: &mut Vec<u32>,
        out: &mut BTreeSet<(Vec<u32>, Vec<u32>)>,
    ) {
        if left == 0 {
            if at == b {
                out.insert((nodes.clone(), edges.clone()));
            }
            return;
        }
        for &(e, f, t) in st {
            if f == at && !edges.contains(&e) {
                nodes.push(t);
                edges.push(e);
                go(st, t, b, left - 1, nodes, edges, out);
                nodes.pop();
                edges.pop();
            }
        }
    }
    let mut out = BTreeSet::new();
    go(st, a, b, len, &mut vec![a], &mut Vec::new(), &mut out);
    out
}

fn pattern(dir: Dir, types: &str, range: &str) -> String {
    let (l, r) = match dir {
        Dir::Out => ("-", "->"),
        Dir::In => ("<-", "-"),
        Dir::Both => ("-", "-"),
    };
    format!("{l}[{types}*{range}]{r}")
}

fn as_path(v: &Value) -> (Vec<u32>, Vec<u32>) {
    match v {
        Value::Path(p) => (
            p.nodes.iter().map(|n| n.0).collect(),
            p.edges.iter().map(|e| e.0).collect(),
        ),
        other => panic!("not a path: {other:?}"),
    }
}

type Found = (Vec<u32>, Vec<u32>);

fn paths(g: &MemStore, query: &str, limits: Limits) -> Result<Vec<Found>, (ErrorClass, String)> {
    run(query, g, &BTreeMap::new(), limits)
        .map(|r| r.rows.iter().map(|row| as_path(&row[0])).collect())
        .map_err(|e| (e.class, e.message))
}

#[test]
fn shortest_and_all_shortest_paths_match_the_brute_force_reference() {
    let mut checked = 0;
    let mut with_ties = 0;
    for seed in 1..=40u64 {
        let g = graph(seed);
        for dir in [Dir::Out, Dir::In, Dir::Both] {
            for (types, kinds) in [("", vec![]), (":A", vec!["A"]), (":A|B", vec!["A", "B"])] {
                // The search runs from the left node; the reference reads the steps in the same direction.
                let st = steps(&g, dir, &kinds);
                for a in 0..g.nodes as u32 {
                    for b in 0..g.nodes as u32 {
                        let q = |name: &str, range: &str| {
                            format!(
                                "MATCH p = {name}((a {{id: 'n{a}'}}){}(b {{id: 'n{b}'}})) RETURN p",
                                pattern(dir, types, range)
                            )
                        };
                        let lo = 1;
                        let want = if a == b {
                            None
                        } else {
                            distance(&g, &st, a, b)
                        };
                        let one = paths(&g, &q("shortestPath", ""), Limits::default()).unwrap();
                        let all = paths(&g, &q("allShortestPaths", ""), Limits::default()).unwrap();
                        let again =
                            paths(&g, &q("allShortestPaths", ""), Limits::default()).unwrap();
                        assert_eq!(
                            all, again,
                            "seed {seed} {dir:?} {types} {a}->{b}: not repeatable"
                        );
                        let _ = lo;
                        match want {
                            None => {
                                assert!(
                                    one.is_empty() && all.is_empty(),
                                    "seed {seed} {dir:?} {types} {a}->{b}"
                                );
                            }
                            Some(d) => {
                                let expected = paths_of_length(&st, a, b, d);
                                assert_eq!(one.len(), 1, "seed {seed} {dir:?} {types} {a}->{b}");
                                assert_eq!(one[0].1.len(), d);
                                let got: BTreeSet<_> = all.iter().cloned().collect();
                                assert_eq!(got.len(), all.len(), "a path twice, seed {seed}");
                                assert_eq!(got, expected, "seed {seed} {dir:?} {types} {a}->{b}");
                                assert_eq!(
                                    one[0], all[0],
                                    "the one path is the first of all, seed {seed}"
                                );
                                if all.len() > 1 {
                                    with_ties += 1;
                                }
                                // The maximum: the path is found within `d` edges and not within `d - 1`.
                                let within = paths(
                                    &g,
                                    &q("shortestPath", &format!("..{d}")),
                                    Limits::default(),
                                )
                                .unwrap();
                                assert_eq!(within, one);
                                let below = paths(
                                    &g,
                                    &q("shortestPath", &format!("..{}", d - 1)),
                                    Limits::default(),
                                );
                                if d > 1 {
                                    assert!(below.unwrap().is_empty());
                                } else {
                                    // `*..0` is a zero maximum: nothing but the path of no edges, which needs min 0.
                                    assert!(below.unwrap().is_empty());
                                }
                            }
                        }
                        checked += 1;
                    }
                }
            }
        }
    }
    assert!(checked > 2000, "{checked} pairs");
    assert!(
        with_ties > 100,
        "only {with_ties} pairs with several shortest paths"
    );
}

#[test]
fn a_path_reads_its_nodes_and_edges_in_the_direction_of_the_pattern() {
    for seed in 1..=15u64 {
        let g = graph(seed);
        for (dir, dir_name) in [(Dir::Out, "out"), (Dir::In, "in")] {
            let q = format!(
                "MATCH p = (a){}(b) RETURN p, nodes(p), relationships(p), length(p)",
                pattern(dir, "", "1..3")
            );
            let result = run(&q, &g, &BTreeMap::new(), Limits::default()).unwrap();
            for row in &result.rows {
                let (nodes, edges) = as_path(&row[0]);
                assert_eq!(nodes.len(), edges.len() + 1);
                assert_eq!(row[3], Value::Int(edges.len() as i64));
                let ids = |l: &Value| -> Vec<u32> {
                    match l {
                        Value::List(items) => items
                            .iter()
                            .map(|i| match i {
                                Value::Node(n) => n.0,
                                Value::Edge(e) => e.0,
                                other => panic!("{other:?}"),
                            })
                            .collect(),
                        other => panic!("{other:?}"),
                    }
                };
                assert_eq!(ids(&row[1]), nodes);
                assert_eq!(ids(&row[2]), edges);
                for (i, e) in edges.iter().enumerate() {
                    let (s, t, _) = g.edges[*e as usize];
                    // `(a)-->(b)` takes an edge from the left node to the right one; `(a)<--(b)` the other way.
                    let (from, to) = if dir_name == "out" { (s, t) } else { (t, s) };
                    assert_eq!(
                        (nodes[i], nodes[i + 1]),
                        (from, to),
                        "seed {seed} {dir_name}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_search_follows_the_graph_not_the_scan_and_the_steps_are_deterministic() {
    let g = graph(7);
    let q = "MATCH p = allShortestPaths((a {id: 'n0'})-[*]->(b {id: 'n1'})) RETURN p";
    let plan = lower(q).unwrap();
    let (first, steps) = execute_counted(&plan, &g, &BTreeMap::new(), Limits::default(), false);
    let (second, again) = execute_counted(&plan, &g, &BTreeMap::new(), Limits::default(), false);
    assert_eq!(steps, again);
    assert_eq!(first.unwrap().0, second.unwrap().0);
    // Two scans of the nodes, then at most every edge looked at once per level from each side, plus the paths read off.
    assert!(
        steps < 4 * (g.nodes + 2 * g.edges.len()) as u64 * 2 + 200,
        "{steps} steps"
    );
    // A budget that is too small is a limit error, never a partial path list; a larger one gives the answer unchanged.
    let tiny = Limits {
        max_steps: 3,
        ..Limits::default()
    };
    let (class, _) = paths(&g, q, tiny).unwrap_err();
    assert_eq!(class, ErrorClass::Limit);
    let full = paths(&g, q, Limits::default()).unwrap();
    let bigger = Limits {
        max_steps: steps,
        ..Limits::default()
    };
    assert_eq!(paths(&g, q, bigger).unwrap(), full);
}

#[test]
fn a_dense_ladder_has_exponentially_many_shortest_paths_and_the_budget_stops_the_listing() {
    // n rungs of two parallel edges: 2^n shortest paths from the first node to the last.
    let n = 24u32;
    let edges: Vec<(u32, u32, &'static str)> = (0..n)
        .flat_map(|i| [(i, i + 1, "A"), (i, i + 1, "A")])
        .collect();
    let g = MemStore {
        nodes: n as usize + 1,
        edges,
    };
    let one = format!(
        "MATCH p = shortestPath((a {{id: 'n0'}})-[*]->(b {{id: 'n{n}'}})) RETURN length(p)"
    );
    assert_eq!(
        run(&one, &g, &BTreeMap::new(), Limits::default())
            .unwrap()
            .rows,
        vec![vec![Value::Int(n as i64)]]
    );
    // The search is linear: the single path costs a few hundred steps although 2^24 paths exist.
    let (result, steps) = execute_counted(
        &lower(&one).unwrap(),
        &g,
        &BTreeMap::new(),
        Limits::default(),
        false,
    );
    result.unwrap();
    assert!(steps < 500, "{steps} steps for one shortest path");
    let all =
        format!("MATCH p = allShortestPaths((a {{id: 'n0'}})-[*]->(b {{id: 'n{n}'}})) RETURN p");
    let few = Limits {
        max_rows: 1000,
        ..Limits::default()
    };
    let (class, message) = paths(&g, &all, few).unwrap_err();
    assert_eq!(class, ErrorClass::Limit, "{message}");
}

#[test]
fn explain_names_the_operator() {
    let g = graph(3);
    let text = |q: &str| explain(&lower(q).unwrap(), &g, &BTreeMap::new());
    let one = text("MATCH p = shortestPath((a)-[:A*..5]->(b)) RETURN p");
    assert!(one.contains("ShortestPath"), "{one}");
    assert!(
        one.contains("shortest path (breadth-first, parents"),
        "{one}"
    );
    let all = text("MATCH p = allShortestPaths((a)-[*]-(b)) RETURN p");
    assert!(all.contains("AllShortestPaths"), "{all}");
}

#[test]
fn paths_are_values_that_compare_group_and_sort() {
    let g = MemStore {
        nodes: 3,
        edges: vec![(0, 1, "A"), (0, 1, "A"), (1, 2, "A")],
    };
    let rows = |q: &str| {
        run(q, &g, &BTreeMap::new(), Limits::default())
            .unwrap()
            .rows
    };
    // Two paths over the parallel edges are different values; the same path twice is one.
    assert_eq!(
        rows("MATCH p = (a)-[*1..2]->(b) RETURN count(DISTINCT p)"),
        vec![vec![Value::Int(5)]]
    );
    assert_eq!(
        rows("MATCH p0 = (a {id: 'n0'})-[*1]->(b) WITH p0 AS q MATCH p = (a {id: 'n0'})-[*1]->(b) WHERE p = q RETURN count(*)"),
        vec![vec![Value::Int(2)]]
    );
    assert_eq!(
        rows("MATCH p = (a)-[*1..2]->(b) RETURN p ORDER BY p LIMIT 1").len(),
        1
    );
    // `nodes`, `relationships` and `length` take a path, and null gives null.
    assert_eq!(rows("RETURN length(null) AS l"), vec![vec![Value::Null]]);
    let e = run(
        "MATCH (n) RETURN nodes(n.id) AS x",
        &g,
        &BTreeMap::new(),
        Limits::default(),
    )
    .unwrap_err();
    assert_eq!(e.class, ErrorClass::Runtime);
    // A zero-length path.
    assert_eq!(
        rows("MATCH p = (a {id: 'n2'})-[*0..1]->(b) RETURN length(p), size(nodes(p))"),
        vec![vec![Value::Int(0), Value::Int(1)]]
    );
}

#[test]
fn an_unbounded_search_obeys_the_hop_limit_and_path_building_is_charged() {
    // A chain of 10 edges: with a hop limit of 5 the unbounded search that cannot reach the end is a limit error, a maximum is not.
    let edges: Vec<(u32, u32, &'static str)> = (0..10).map(|i| (i, i + 1, "A")).collect();
    let g = MemStore { nodes: 11, edges };
    let q = "MATCH p = shortestPath((a {id: 'n0'})-[*]->(b {id: 'n10'})) RETURN length(p)";
    let short = Limits {
        max_hops: 5,
        ..Limits::default()
    };
    let (class, message) = paths(&g, q, short).unwrap_err();
    assert_eq!(class, ErrorClass::Limit);
    assert!(message.contains("hop limit"), "{message}");
    assert!(run(q, &g, &BTreeMap::new(), Limits::default()).is_ok());
    let bounded =
        "MATCH p = shortestPath((a {id: 'n0'})-[*..10]->(b {id: 'n10'})) RETURN length(p)";
    assert!(run(bounded, &g, &BTreeMap::new(), short).is_ok());
    // A hub: building the path searches the hub's neighbours, and the budget counts them.
    let hub: Vec<(u32, u32, &'static str)> = (1..=2000).map(|i| (0, i, "A")).collect();
    let g = MemStore {
        nodes: 2001,
        edges: hub,
    };
    let q = "MATCH p = (a {id: 'n0'})-[r]->(b {id: 'n2000'}) RETURN length(p)";
    let (result, steps) = execute_counted(
        &lower(q).unwrap(),
        &g,
        &BTreeMap::new(),
        Limits::default(),
        false,
    );
    result.unwrap();
    assert!(
        steps > 2000,
        "{steps} steps: the neighbours looked at are charged"
    );
    let tight = Limits {
        max_steps: 1500,
        ..Limits::default()
    };
    let (class, _) = paths(&g, &q.replace("RETURN length(p)", "RETURN p"), tight).unwrap_err();
    assert_eq!(class, ErrorClass::Limit);
}
