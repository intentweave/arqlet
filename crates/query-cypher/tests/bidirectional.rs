//! Faster shortest paths (#429): point-to-point `shortestPath` and `allShortestPaths` search from both ends; rows that share a
//! start or an end are read off one search; an end pinned by `WHERE b.id = $y` is a point-to-point search like `{id: $y}`.
//!
//! The references are kept in the tests: the one-sided search (the end left free, with a condition the lowering does not
//! turn into a seek: `WHERE b.id IN ['n3']`) and the walk (every edge-unique path up to a bound, the shortest of them).
//! Seeded random multigraphs with self-loops, parallel edges and cycles; `->`, `<-` and `-`, type filters, `*0..n`,
//! `*1..n`, `*..n` and unbounded; ends pinned by a map, by `WHERE` and by a parameter. Then step counts on larger graphs.

use arqlet_query::{
    execute_counted, one_sided_shortest_reference, Direction, EdgeId, EdgeRef, GraphStore, Limits,
    NodeId, QueryError, Value,
};
use arqlet_query_cypher::{lower, run};
use std::collections::{BTreeMap, BTreeSet};

/// A graph with its adjacency built once, so that a large one is cheap to walk.
struct Csr {
    nodes: usize,
    edges: Vec<(u32, u32, &'static str)>,
    out: Vec<Vec<EdgeRef>>,
    inc: Vec<Vec<EdgeRef>>,
    both: Vec<Vec<EdgeRef>>,
}

impl Csr {
    fn new(nodes: usize, edges: Vec<(u32, u32, &'static str)>) -> Csr {
        let mut out = vec![Vec::new(); nodes];
        let mut inc = vec![Vec::new(); nodes];
        let mut both = vec![Vec::new(); nodes];
        for (i, (s, t, _)) in edges.iter().enumerate() {
            let edge = EdgeId(i as u32);
            out[*s as usize].push(EdgeRef {
                edge,
                other: NodeId(*t),
            });
            inc[*t as usize].push(EdgeRef {
                edge,
                other: NodeId(*s),
            });
            both[*s as usize].push(EdgeRef {
                edge,
                other: NodeId(*t),
            });
            if s != t {
                both[*t as usize].push(EdgeRef {
                    edge,
                    other: NodeId(*s),
                });
            }
        }
        Csr {
            nodes,
            edges,
            out,
            inc,
            both,
        }
    }
}

impl GraphStore for Csr {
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
    fn nodes_by_id(&self, id: &str) -> Option<Vec<NodeId>> {
        Some(
            id.strip_prefix('n')
                .and_then(|n| n.parse::<u32>().ok())
                .filter(|n| (*n as usize) < self.nodes)
                .map(NodeId)
                .into_iter()
                .collect(),
        )
    }
    fn edge_count(&self) -> usize {
        self.edges.len()
    }
    fn edge_type(&self, edge: EdgeId) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::from(self.edges[edge.0 as usize].2)
    }
    fn edge_property(&self, _: EdgeId, _: &str) -> Value {
        Value::Null
    }
    fn edges_of(&self, node: NodeId, direction: Direction) -> Vec<EdgeRef> {
        match direction {
            Direction::Out => self.out[node.0 as usize].clone(),
            Direction::In => self.inc[node.0 as usize].clone(),
            Direction::Both => self.both[node.0 as usize].clone(),
        }
    }
}

struct Rng(u64);
impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) % n
    }
}

fn random_graph(seed: u64) -> Csr {
    let mut rng = Rng(seed.wrapping_mul(0x2545_F491_4F6C_DD1D) | 1);
    let nodes = 6 + rng.below(9) as usize;
    let count = nodes as u64 + rng.below(nodes as u64 + 4);
    let edges = (0..count)
        .map(|_| {
            (
                rng.below(nodes as u64) as u32,
                rng.below(nodes as u64) as u32,
                if rng.below(3) == 0 { "B" } else { "A" },
            )
        })
        .collect();
    Csr::new(nodes, edges)
}

/// A random graph of `nodes` nodes with about `degree` out-edges each (an expander: short distances).
fn big_random(nodes: usize, degree: usize, seed: u64) -> Csr {
    let mut rng = Rng(seed | 1);
    let edges = (0..nodes * degree)
        .map(|i| {
            (
                (i / degree) as u32,
                rng.below(nodes as u64) as u32,
                if i % 3 == 0 { "B" } else { "A" },
            )
        })
        .collect();
    Csr::new(nodes, edges)
}

fn grid(side: usize) -> Csr {
    let mut edges = Vec::new();
    for y in 0..side {
        for x in 0..side {
            let n = (y * side + x) as u32;
            if x + 1 < side {
                edges.push((n, n + 1, "A"));
            }
            if y + 1 < side {
                edges.push((n, n + side as u32, "A"));
            }
        }
    }
    Csr::new(side * side, edges)
}

type Found = (Vec<u32>, Vec<u32>);

fn as_path(v: &Value) -> Found {
    match v {
        Value::Path(p) => (
            p.nodes.iter().map(|n| n.0).collect(),
            p.edges.iter().map(|e| e.0).collect(),
        ),
        other => panic!("not a path: {other:?}"),
    }
}

fn paths(g: &Csr, q: &str, params: &BTreeMap<String, Value>) -> Result<Vec<Found>, QueryError> {
    run(q, g, params, Limits::default())
        .map(|r| r.rows.iter().map(|row| as_path(&row[0])).collect())
}

fn arrows(dir: usize) -> (&'static str, &'static str) {
    [("-", "->"), ("<-", "-"), ("-", "-")][dir]
}

const TYPES: [&str; 3] = ["", ":A", ":A|B"];
const RANGES: [&str; 6] = ["*", "*..4", "*0..4", "*1..3", "*0..", "*..1"];

#[test]
fn bidirectional_search_equals_the_one_sided_search_and_the_walk() {
    let params = BTreeMap::from([("y".to_string(), Value::String(String::new()))]);
    let (mut compared, mut with_ties, mut walked) = (0, 0, 0);
    for seed in 1..=44u64 {
        let g = random_graph(seed);
        let mut rng = Rng(seed + 9000);
        for _ in 0..4 {
            let (a, b) = (rng.below(g.nodes as u64), rng.below(g.nodes as u64));
            for dir in 0..3 {
                let (l, r) = arrows(dir);
                for types in TYPES {
                    for range in RANGES {
                        let pat =
                            |end: &str| format!("(a {{id: 'n{a}'}}){l}[{types}{range}]{r}{end}");
                        for f in ["shortestPath", "allShortestPaths"] {
                            let map = format!(
                                "MATCH p = {f}({}) RETURN p",
                                pat(&format!("(b {{id: 'n{b}'}})"))
                            );
                            let wher = format!(
                                "MATCH p = {f}({}) WHERE b.id = 'n{b}' RETURN p",
                                pat("(b)")
                            );
                            let flipped = format!(
                                "MATCH p = {f}({}) WHERE 'n{b}' = b.id AND 1 = 1 RETURN p",
                                pat("(b)")
                            );
                            let param =
                                format!("MATCH p = {f}({}) WHERE b.id = $y RETURN p", pat("(b)"));
                            let reference = format!(
                                "MATCH p = {f}({}) WHERE b.id IN ['n{b}'] RETURN p",
                                pat("(b)")
                            );
                            let by_map = paths(&g, &map, &params).unwrap();
                            let tag = format!("seed {seed} {a}->{b} {f} {l}{types}{range}{r}");
                            assert_eq!(by_map, paths(&g, &wher, &params).unwrap(), "where: {tag}");
                            assert_eq!(
                                by_map,
                                paths(&g, &flipped, &params).unwrap(),
                                "flipped: {tag}"
                            );
                            let mut with_param = params.clone();
                            with_param.insert("y".into(), Value::String(format!("n{b}")));
                            assert_eq!(
                                by_map,
                                paths(&g, &param, &with_param).unwrap(),
                                "param: {tag}"
                            );
                            let one_sided = paths(&g, &reference, &params).unwrap();
                            // The per-pair one-sided search of before: the same answer (for `shortestPath` a path of
                            // the same length, possibly another).
                            one_sided_shortest_reference(true);
                            let per_pair = paths(&g, &map, &params).unwrap();
                            one_sided_shortest_reference(false);
                            assert_eq!(per_pair.len(), by_map.len(), "{tag}");
                            if f == "allShortestPaths" {
                                assert_eq!(
                                    per_pair.iter().collect::<BTreeSet<_>>(),
                                    by_map.iter().collect::<BTreeSet<_>>(),
                                    "per pair: {tag}"
                                );
                            } else if let (Some(x), Some(y)) = (per_pair.first(), by_map.first()) {
                                assert_eq!(x.1.len(), y.1.len(), "per pair: {tag}");
                            }
                            if f == "shortestPath" {
                                assert_eq!(by_map.len(), one_sided.len(), "{tag}");
                                if let (Some(x), Some(y)) = (by_map.first(), one_sided.first()) {
                                    assert_eq!(x.1.len(), y.1.len(), "length: {tag}");
                                    // A real path of the pattern: the edges join the nodes in order.
                                    assert_eq!(x.0.len(), x.1.len() + 1, "{tag}");
                                }
                            } else {
                                let got: BTreeSet<_> = by_map.iter().cloned().collect();
                                assert_eq!(got.len(), by_map.len(), "a path twice: {tag}");
                                assert_eq!(got, one_sided.iter().cloned().collect(), "all: {tag}");
                                assert_eq!(by_map.len(), one_sided.len(), "{tag}");
                                if by_map.len() > 1 {
                                    with_ties += 1;
                                }
                            }
                            compared += 1;
                        }
                        // The walk: every edge-unique path of up to 5 edges between two different nodes; the shortest of them.
                        if range == "*..4" && a != b {
                            let walk = format!(
                                "MATCH p = (a {{id: 'n{a}'}}){l}[r{types}*1..4]{r}(b {{id: 'n{b}'}}) WHERE size(r) >= 0 RETURN p"
                            );
                            let all = paths(&g, &walk, &params).unwrap();
                            let best = all.iter().map(|p| p.1.len()).min();
                            let want: BTreeSet<Found> = all
                                .into_iter()
                                .filter(|p| Some(p.1.len()) == best)
                                .collect();
                            let q = |f: &str| {
                                format!(
                                    "MATCH p = {f}({}) RETURN p",
                                    pat(&format!("(b {{id: 'n{b}'}})"))
                                )
                            };
                            let got: BTreeSet<Found> = paths(&g, &q("allShortestPaths"), &params)
                                .unwrap()
                                .into_iter()
                                .collect();
                            assert_eq!(got, want, "walk: seed {seed} {a}->{b} {l}{types}{r}");
                            let one = paths(&g, &q("shortestPath"), &params).unwrap();
                            assert_eq!(one.len(), usize::from(best.is_some()));
                            if let Some(one) = one.first() {
                                assert!(want.contains(one), "one of the shortest: seed {seed}");
                            }
                            walked += 1;
                        }
                    }
                }
            }
        }
    }
    assert!(compared > 9000, "{compared}");
    assert!(walked > 1000, "{walked}");
    assert!(with_ties > 200, "only {with_ties} cases with several paths");
}

#[test]
fn rows_that_share_a_start_or_an_end_equal_the_rows_of_one_pair_at_a_time() {
    let mut grouped = 0;
    for seed in 1..=44u64 {
        let g = random_graph(seed);
        let mut rng = Rng(seed + 31_000);
        let ids: Vec<u64> = (0..7).map(|_| rng.below(g.nodes as u64)).collect();
        let list = ids
            .iter()
            .map(|i| format!("'n{i}'"))
            .collect::<Vec<_>>()
            .join(", ");
        let hub = rng.below(g.nodes as u64);
        for (l, r) in [("-", "->"), ("<-", "-"), ("-", "-")] {
            for f in ["shortestPath", "allShortestPaths"] {
                for range in ["*", "*..3", "*0.."] {
                    // Many ends of one start: the group search (the budget of one search per pair is spent at once on
                    // these small graphs), against the pair-at-a-time answers.
                    let forward = format!(
                        "MATCH (a {{id: 'n{hub}'}}) UNWIND [{list}] AS y MATCH (b {{id: y}}) \
                         MATCH p = {f}((a){l}[{range}]{r}(b)) RETURN y, p"
                    );
                    // Many starts of one end: a batch.
                    let backward = format!(
                        "UNWIND [{list}] AS x MATCH (a {{id: x}}) MATCH (b {{id: 'n{hub}'}}) \
                         MATCH p = {f}((a){l}[{range}]{r}(b)) RETURN x, p"
                    );
                    for (q, one_pair) in [(&forward, true), (&backward, false)] {
                        let rows = run(q, &g, &BTreeMap::new(), Limits::default())
                            .unwrap()
                            .rows;
                        let mut want: Vec<(Value, BTreeSet<Found>)> = Vec::new();
                        for id in &ids {
                            let (from, to) = if one_pair { (hub, *id) } else { (*id, hub) };
                            let single = format!(
                                "MATCH p = {f}((a {{id: 'n{from}'}}){l}[{range}]{r}(b {{id: 'n{to}'}})) RETURN p"
                            );
                            let key = Value::String(format!("n{id}"));
                            want.push((
                                key,
                                paths(&g, &single, &BTreeMap::new())
                                    .unwrap()
                                    .into_iter()
                                    .collect(),
                            ));
                        }
                        // Rows come in the order of the unwound list; the paths of one id are a set (the order of the
                        // paths of one pair is not specified).
                        let mut at = 0;
                        for (key, set) in &want {
                            let n = set.len();
                            let chunk = &rows[at..at + n];
                            assert!(chunk.iter().all(|row| &row[0] == key), "seed {seed}: {q}");
                            let got: BTreeSet<Found> =
                                chunk.iter().map(|row| as_path(&row[1])).collect();
                            assert_eq!(got.len(), n, "a path twice: seed {seed}: {q}");
                            if f == "allShortestPaths" {
                                assert_eq!(&got, set, "seed {seed}: {q}");
                            } else {
                                // One path of the minimal length: the same length as the pair's.
                                assert_eq!(
                                    got.iter().map(|p| p.1.len()).collect::<Vec<_>>(),
                                    set.iter().map(|p| p.1.len()).collect::<Vec<_>>(),
                                    "seed {seed}: {q}"
                                );
                            }
                            at += n;
                            grouped += 1;
                        }
                        assert_eq!(at, rows.len(), "seed {seed}: {q}");
                    }
                }
            }
        }
    }
    assert!(grouped > 5000, "{grouped}");
}

#[test]
fn a_start_that_repeats_with_a_free_end_is_searched_once_and_gives_the_same_rows() {
    for seed in 1..=44u64 {
        let g = random_graph(seed);
        let (a, b) = (seed % g.nodes as u64, (seed * 7) % g.nodes as u64);
        let batch = format!(
            "UNWIND ['n{a}', 'n{b}', 'n{a}', 'n{a}'] AS x MATCH (s {{id: x}}) \
             MATCH p = allShortestPaths((s)-[*..3]-(t)) RETURN x, id(t), length(p), p"
        );
        let rows = run(&batch, &g, &BTreeMap::new(), Limits::default())
            .unwrap()
            .rows;
        let mut want = Vec::new();
        for x in [a, b, a, a] {
            let one = format!(
                "MATCH (s {{id: 'n{x}'}}) MATCH p = allShortestPaths((s)-[*..3]-(t)) RETURN '{x}', id(t), length(p), p"
            );
            want.extend(
                run(&one, &g, &BTreeMap::new(), Limits::default())
                    .unwrap()
                    .rows,
            );
        }
        assert_eq!(rows.len(), want.len(), "seed {seed}");
        for (got, want) in rows.iter().zip(&want) {
            assert_eq!(got[1..], want[1..], "seed {seed}");
        }
    }
}

fn steps(g: &Csr, q: &str) -> (usize, u64) {
    let (result, steps) = execute_counted(
        &lower(q).unwrap(),
        g,
        &BTreeMap::new(),
        Limits::default(),
        false,
    );
    (result.unwrap().0.rows.len(), steps)
}

#[test]
fn meeting_in_the_middle_looks_at_a_small_part_of_what_the_one_sided_search_does() {
    for (nodes, factor) in [(10_000usize, 10u64), (100_000, 30)] {
        let g = big_random(nodes, 3, 7);
        let mut rng = Rng(11);
        let (mut two, mut one) = (0u64, 0u64);
        for _ in 0..6 {
            let (a, b) = (rng.below(nodes as u64), rng.below(nodes as u64));
            for f in ["shortestPath", "allShortestPaths"] {
                let pinned = format!(
                    "MATCH p = {f}((a {{id: 'n{a}'}})-[*]-(b {{id: 'n{b}'}})) RETURN length(p)"
                );
                let seeked = format!("MATCH p = {f}((a {{id: 'n{a}'}})-[*]-(b)) WHERE b.id = 'n{b}' RETURN length(p)");
                let (rows, s_two) = steps(&g, &pinned);
                let (rows_seek, s_seek) = steps(&g, &seeked);
                one_sided_shortest_reference(true);
                let (rows_one, s_one) = steps(&g, &pinned);
                one_sided_shortest_reference(false);
                assert_eq!(rows, rows_one);
                // `WHERE b.id = …` is the same search; its filter looks at the one row.
                assert_eq!(rows, rows_seek);
                assert!(
                    s_seek >= s_two && s_seek <= s_two + rows as u64 + 2,
                    "{s_two} against {s_seek}"
                );
                two += s_two;
                one += s_one;
            }
        }
        println!("{nodes} nodes: bidirectional {two} steps, one-sided {one}");
        assert!(two * factor < one, "{nodes} nodes: {two} against {one}");
    }
}

#[test]
fn on_a_grid_meeting_in_the_middle_looks_at_about_half_the_nodes() {
    // From the middle of the grid, 40 columns to the right: the one-sided search covers a diamond of radius 40, the two
    // searches two of radius 20 (corner to corner there would be nothing to gain, both cover the whole grid).
    let g = grid(100);
    let q = "MATCH p = shortestPath((a {id: 'n5030'})-[*..250]-(b {id: 'n5070'})) RETURN length(p)";
    let (_, two) = steps(&g, q);
    one_sided_shortest_reference(true);
    let (_, one) = steps(&g, q);
    one_sided_shortest_reference(false);
    println!("grid 100x100, 40 apart: bidirectional {two} steps, one-sided {one}");
    assert!(two * 3 < one * 2, "{two} against {one}");
}

#[test]
fn rows_that_share_a_start_cost_no_more_than_twice_the_cheaper_search() {
    // One start, many ends, on an expander: per pair the meeting search is cheap, so the group keeps to it until the
    // searches cost as much as the whole graph; either way the total stays near the cheaper of the two.
    let g = big_random(20_000, 3, 5);
    let ends: Vec<String> = (0..400).map(|i| format!("'n{}'", 100 + i * 37)).collect();
    let q = format!(
        "MATCH (a {{id: 'n1'}}) UNWIND [{}] AS y MATCH (b {{id: y}}) \
         MATCH p = shortestPath((a)-[*]-(b)) RETURN length(p)",
        ends.join(", ")
    );
    let (rows, grouped) = steps(&g, &q);
    one_sided_shortest_reference(true);
    let (_, per_pair) = steps(&g, &q);
    one_sided_shortest_reference(false);
    println!("400 ends of one start: {grouped} steps (one-sided per pair: {per_pair})");
    assert!(rows >= 390, "{rows}");
    assert!(grouped < per_pair, "{grouped} against {per_pair}");
    assert!(grouped <= 4 * g.edges.len() as u64, "{grouped}");
}
