//! Path predicates on `shortestPath` and `allShortestPaths` (#518), against a reference that applies them during the search,
//! over seeded random multigraphs with self-loops, parallel edges and cycles, edge property `w` (0 to 2, sometimes null) and
//! node property `c` (0 to 2, sometimes null).
//!
//! The reference does not read the plan. For a set of conjuncts of the `WHERE`:
//! - `all(r IN relationships(p) WHERE …)` and `none(…)`, and the same over `nodes(p)`, are per element: an edge (node) may be
//!   on the path only when the predicate is true (false for `none`) for it; the paths are those of the subgraph of the edges
//!   and nodes that pass, the shortest of them (the ends must pass too);
//! - every other conjunct (`any`, `single`, `length(p) >= 2`, …) is tested on each shortest path of the subgraph, with
//!   three-valued logic, and only a true keeps the path. `allShortestPaths` returns those paths; `shortestPath` returns one of
//!   them (which one is the engine's documented order, tested elsewhere), or no row when none passes.
//!
//! The answers must also be the same on every run, and the same as the walk that applies the whole `WHERE` after a search with
//! `allShortestPaths` over the full graph when no per-element conjunct is present (the filter after the search is right then).

use arqlet_query::{Direction, EdgeId, EdgeRef, GraphStore, Limits, NodeId, Value};
use arqlet_query_cypher::run;
use std::collections::{BTreeMap, BTreeSet};

struct PStore {
    nodes: usize,
    c: Vec<Option<i64>>,
    /// source, target, type, w
    edges: Vec<(u32, u32, &'static str, Option<i64>)>,
}

impl GraphStore for PStore {
    fn node_count(&self) -> usize {
        self.nodes
    }
    fn node_label(&self, _: NodeId) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::from("N")
    }
    fn node_property(&self, node: NodeId, key: &str) -> Value {
        match key {
            "id" => Value::String(format!("n{}", node.0)),
            "c" => self.c[node.0 as usize].map_or(Value::Null, Value::Int),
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
            "w" => self.edges[edge.0 as usize]
                .3
                .map_or(Value::Null, Value::Int),
            _ => Value::Null,
        }
    }
    fn edges_of(&self, node: NodeId, direction: Direction) -> Vec<EdgeRef> {
        let mut out = Vec::new();
        for (i, (s, t, _, _)) in self.edges.iter().enumerate() {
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

struct Rng(u64);
impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

fn graph(seed: u64) -> PStore {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let nodes = 3 + rng.below(6) as usize;
    let count = nodes as u64 + rng.below(2 * nodes as u64 + 1);
    let edges = (0..count)
        .map(|_| {
            (
                rng.below(nodes as u64) as u32,
                rng.below(nodes as u64) as u32,
                if rng.below(3) == 0 { "B" } else { "A" },
                if rng.below(4) == 0 {
                    None
                } else {
                    Some(rng.below(3) as i64)
                },
            )
        })
        .collect();
    let c = (0..nodes)
        .map(|_| {
            if rng.below(6) == 0 {
                None
            } else {
                Some(rng.below(3) as i64)
            }
        })
        .collect();
    PStore { nodes, c, edges }
}

#[derive(Clone, Copy, Debug)]
enum Dir {
    Out,
    In,
    Both,
}

type Path = (Vec<u32>, Vec<u32>);

/// One conjunct of the `WHERE`: its text, and how the reference reads it.
enum Conjunct {
    /// `all` (wanted true) or `none` (wanted false) over the edges: the predicate on the edge's `w`.
    Edge(&'static str, bool, fn(Option<i64>) -> Option<bool>),
    /// The same over the nodes, on `c`.
    Node(&'static str, bool, fn(Option<i64>) -> Option<bool>),
    /// Any other predicate over the whole path.
    Whole(&'static str, fn(&PStore, &Path) -> Option<bool>),
}

/// `all`, `any`, `none`, `single` by the definition: every reading of the nulls as booleans must agree.
fn quant(kind: &str, values: &[Option<bool>]) -> Option<bool> {
    let holes: Vec<usize> = (0..values.len()).filter(|i| values[*i].is_none()).collect();
    let mut answers = BTreeSet::new();
    for mask in 0..(1u32 << holes.len()) {
        let mut full: Vec<bool> = values.iter().map(|v| v.unwrap_or(false)).collect();
        for (k, i) in holes.iter().enumerate() {
            full[*i] = mask >> k & 1 == 1;
        }
        let t = full.iter().filter(|b| **b).count();
        answers.insert(match kind {
            "all" => t == full.len(),
            "any" => t > 0,
            "none" => t == 0,
            _ => t == 1,
        });
    }
    if answers.len() == 1 {
        answers.into_iter().next()
    } else {
        None
    }
}

fn w_eq(v: i64) -> impl Fn(&PStore, &u32) -> Option<bool> {
    move |g, e| g.edges[*e as usize].3.map(|w| w == v)
}

fn catalog() -> Vec<Conjunct> {
    vec![
        Conjunct::Edge("all(r IN relationships(p) WHERE r.w > 0)", true, |w| {
            w.map(|w| w > 0)
        }),
        Conjunct::Edge("none(r IN relationships(p) WHERE r.w = 1)", false, |w| {
            w.map(|w| w == 1)
        }),
        Conjunct::Edge(
            "all(r IN relationships(p) WHERE r.w IS NOT NULL)",
            true,
            |w| Some(w.is_some()),
        ),
        Conjunct::Node("all(n IN nodes(p) WHERE n.c <> 2)", true, |c| {
            c.map(|c| c != 2)
        }),
        Conjunct::Node("none(n IN nodes(p) WHERE n.c = 0)", false, |c| {
            c.map(|c| c == 0)
        }),
        Conjunct::Whole("any(r IN relationships(p) WHERE r.w = 2)", |g, p| {
            quant(
                "any",
                &p.1.iter().map(|e| w_eq(2)(g, e)).collect::<Vec<_>>(),
            )
        }),
        Conjunct::Whole("single(r IN relationships(p) WHERE r.w = 1)", |g, p| {
            quant(
                "single",
                &p.1.iter().map(|e| w_eq(1)(g, e)).collect::<Vec<_>>(),
            )
        }),
        Conjunct::Whole("length(p) >= 2", |_, p| Some(p.1.len() >= 2)),
        Conjunct::Whole(
            "size([r IN relationships(p) WHERE r.w = 0]) <= 1",
            |g, p| Some(p.1.iter().filter(|e| w_eq(0)(g, e) == Some(true)).count() <= 1),
        ),
        Conjunct::Whole("any(n IN nodes(p) WHERE n.c = 1)", |g, p| {
            quant(
                "any",
                &p.0.iter()
                    .map(|n| g.c[*n as usize].map(|c| c == 1))
                    .collect::<Vec<_>>(),
            )
        }),
    ]
}

/// The steps of the reference: (edge, from, to), edges in order; a self-loop is one step.
fn steps(g: &PStore, dir: Dir, types: &[&str]) -> Vec<(u32, u32, u32)> {
    let mut out = Vec::new();
    for (i, (s, t, kind, _)) in g.edges.iter().enumerate() {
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

/// Every shortest path from `a` to `b` over `st`, as (nodes, edges): the levels first, then every walk that rises by one level
/// and ends at `b`.
fn shortest_of(st: &[(u32, u32, u32)], a: u32, b: u32) -> BTreeSet<Path> {
    let mut dist = BTreeMap::from([(a, 0usize)]);
    let mut level = 0;
    while !dist.contains_key(&b) {
        level += 1;
        let new: BTreeSet<u32> = st
            .iter()
            .filter(|(_, f, t)| dist.get(f) == Some(&(level - 1)) && !dist.contains_key(t))
            .map(|(_, _, t)| *t)
            .collect();
        if new.is_empty() {
            return BTreeSet::new();
        }
        for t in new {
            dist.insert(t, level);
        }
    }
    fn walk(
        st: &[(u32, u32, u32)],
        dist: &BTreeMap<u32, usize>,
        at: u32,
        b: u32,
        nodes: &mut Vec<u32>,
        edges: &mut Vec<u32>,
        out: &mut BTreeSet<Path>,
    ) {
        if at == b {
            out.insert((nodes.clone(), edges.clone()));
            return;
        }
        for &(e, f, t) in st {
            if f == at && dist.get(&t) == Some(&(dist[&at] + 1)) && dist[&t] <= dist[&b] {
                nodes.push(t);
                edges.push(e);
                walk(st, dist, t, b, nodes, edges, out);
                nodes.pop();
                edges.pop();
            }
        }
    }
    let mut out = BTreeSet::new();
    walk(st, &dist, a, b, &mut vec![a], &mut Vec::new(), &mut out);
    out
}

/// What the reference says of the pair: the paths that pass, with `None` when no shortest path exists at all.
fn expected(
    g: &PStore,
    dir: Dir,
    types: &[&str],
    conjuncts: &[&Conjunct],
    a: u32,
    b: u32,
) -> BTreeSet<Path> {
    let edge_ok = |e: u32| {
        conjuncts.iter().all(|c| match c {
            Conjunct::Edge(_, wanted, f) => f(g.edges[e as usize].3) == Some(*wanted),
            _ => true,
        })
    };
    let node_ok = |n: u32| {
        conjuncts.iter().all(|c| match c {
            Conjunct::Node(_, wanted, f) => f(g.c[n as usize]) == Some(*wanted),
            _ => true,
        })
    };
    if a == b || !node_ok(a) || !node_ok(b) {
        return BTreeSet::new();
    }
    let st: Vec<_> = steps(g, dir, types)
        .into_iter()
        .filter(|(e, f, t)| edge_ok(*e) && node_ok(*f) && node_ok(*t))
        .collect();
    shortest_of(&st, a, b)
        .into_iter()
        .filter(|p| {
            conjuncts.iter().all(|c| match c {
                Conjunct::Whole(_, f) => f(g, p) == Some(true),
                _ => true,
            })
        })
        .collect()
}

fn as_path(v: &Value) -> Path {
    match v {
        Value::Path(p) => (
            p.nodes.iter().map(|n| n.0).collect(),
            p.edges.iter().map(|e| e.0).collect(),
        ),
        other => panic!("not a path: {other:?}"),
    }
}

fn paths(g: &PStore, query: &str) -> Vec<Path> {
    run(query, g, &BTreeMap::new(), Limits::default())
        .unwrap_or_else(|e| panic!("{query}: {e:?}"))
        .rows
        .iter()
        .map(|row| as_path(&row[0]))
        .collect()
}

fn arrow(dir: Dir, types: &str) -> String {
    let (l, r) = match dir {
        Dir::Out => ("-", "->"),
        Dir::In => ("<-", "-"),
        Dir::Both => ("-", "-"),
    };
    format!("{l}[{types}*]{r}")
}

fn text(conjuncts: &[&Conjunct]) -> String {
    conjuncts
        .iter()
        .map(|c| match c {
            Conjunct::Edge(t, ..) | Conjunct::Node(t, ..) | Conjunct::Whole(t, _) => *t,
        })
        .collect::<Vec<_>>()
        .join(" AND ")
}

/// Sets of conjuncts to try: every one alone, and seeded pairs and triples.
fn sets(seed: u64, catalog: &[Conjunct]) -> Vec<Vec<usize>> {
    let mut rng = Rng(seed.wrapping_mul(0xD1B5_4A32_D192_ED03) | 1);
    let mut out: Vec<Vec<usize>> = (0..catalog.len()).map(|i| vec![i]).collect();
    for _ in 0..6 {
        let n = 2 + rng.below(2) as usize;
        let mut set = BTreeSet::new();
        while set.len() < n {
            set.insert(rng.below(catalog.len() as u64) as usize);
        }
        out.push(set.into_iter().collect());
    }
    out
}

#[test]
fn path_predicates_give_the_shortest_path_among_those_that_pass() {
    let catalog = catalog();
    let (mut checked, mut with_rows, mut longer, mut rescued) = (0, 0, 0, 0);
    for seed in 1..=12u64 {
        let g = graph(seed);
        for dir in [Dir::Out, Dir::In, Dir::Both] {
            for (types, kinds) in [("", vec![]), (":A", vec!["A"])] {
                for set in sets(seed + 1000 * (types.len() as u64), &catalog) {
                    let conjuncts: Vec<&Conjunct> = set.iter().map(|i| &catalog[*i]).collect();
                    let wh = text(&conjuncts);
                    for a in 0..g.nodes as u32 {
                        for b in 0..g.nodes as u32 {
                            let want = expected(&g, dir, &kinds, &conjuncts, a, b);
                            let q = |name: &str| {
                                format!(
                                    "MATCH p = {name}((a {{id: 'n{a}'}}){}(b {{id: 'n{b}'}})) WHERE {wh} RETURN p",
                                    arrow(dir, types)
                                )
                            };
                            let all = paths(&g, &q("allShortestPaths"));
                            let again = paths(&g, &q("allShortestPaths"));
                            assert_eq!(
                                all,
                                again,
                                "seed {seed}: not repeatable: {}",
                                q("allShortestPaths")
                            );
                            let got: BTreeSet<Path> = all.iter().cloned().collect();
                            assert_eq!(
                                got.len(),
                                all.len(),
                                "a path twice: {}",
                                q("allShortestPaths")
                            );
                            assert_eq!(got, want, "seed {seed} {dir:?}: {}", q("allShortestPaths"));
                            let one = paths(&g, &q("shortestPath"));
                            if want.is_empty() {
                                assert!(one.is_empty(), "seed {seed}: {}", q("shortestPath"));
                            } else {
                                assert_eq!(one.len(), 1, "seed {seed}: {}", q("shortestPath"));
                                assert!(
                                    want.contains(&one[0]),
                                    "seed {seed}: {}: {:?} is not one of {want:?}",
                                    q("shortestPath"),
                                    one[0]
                                );
                                assert_eq!(one, paths(&g, &q("shortestPath")), "not repeatable");
                                with_rows += 1;
                                // The shortest path among those that pass can be longer than the one without the predicate.
                                let plain = expected(&g, dir, &kinds, &[], a, b);
                                if let (Some(p), Some(w)) =
                                    (plain.iter().next(), want.iter().next())
                                {
                                    if w.1.len() > p.1.len() {
                                        longer += 1;
                                    }
                                    // The first shortest path of all fails but another passes.
                                    if !plain.contains(&one[0]) || plain.len() > want.len() {
                                        rescued += 1;
                                    }
                                }
                            }
                            checked += 1;
                        }
                    }
                }
            }
        }
    }
    assert!(checked > 9000, "{checked} cases");
    assert!(with_rows > 600, "only {with_rows} cases with a path");
    assert!(
        longer > 50,
        "only {longer} cases where the path that passes is longer"
    );
    assert!(rescued > 50, "only {rescued} cases with a tie rescued");
}

#[test]
fn a_free_end_gets_the_same_rows_as_one_search_per_pair() {
    let catalog = catalog();
    let mut rows_seen = 0;
    for seed in 1..=10u64 {
        let g = graph(seed);
        for dir in [Dir::Out, Dir::Both] {
            for set in sets(seed, &catalog) {
                let conjuncts: Vec<&Conjunct> = set.iter().map(|i| &catalog[*i]).collect();
                let wh = text(&conjuncts);
                for a in 0..g.nodes as u32 {
                    for name in ["allShortestPaths", "shortestPath"] {
                        let q = format!(
                            "MATCH p = {name}((a {{id: 'n{a}'}}){}(b)) WHERE {wh} RETURN p",
                            arrow(dir, "")
                        );
                        let got = paths(&g, &q);
                        assert_eq!(got, paths(&g, &q), "not repeatable: {q}");
                        let mut by_end: BTreeMap<u32, BTreeSet<Path>> = BTreeMap::new();
                        let mut rows_by_end: BTreeMap<u32, usize> = BTreeMap::new();
                        for p in &got {
                            by_end
                                .entry(*p.0.last().unwrap())
                                .or_default()
                                .insert(p.clone());
                            *rows_by_end.entry(*p.0.last().unwrap()).or_default() += 1;
                        }
                        for b in 0..g.nodes as u32 {
                            let want = expected(&g, dir, &[], &conjuncts, a, b);
                            let have = by_end.remove(&b).unwrap_or_default();
                            if name == "allShortestPaths" {
                                assert_eq!(have, want, "seed {seed} {dir:?} {a}->{b}: {q}");
                                rows_seen += have.len();
                            } else if want.is_empty() {
                                assert!(have.is_empty(), "seed {seed} {a}->{b}: {q}");
                            } else {
                                assert_eq!(rows_by_end[&b], 1, "seed {seed} {a}->{b}: {q}");
                                assert!(want.contains(have.iter().next().unwrap()), "{q}");
                                rows_seen += 1;
                            }
                        }
                        assert!(
                            by_end.is_empty(),
                            "paths to nodes the reference never reaches: {q}"
                        );
                    }
                }
            }
        }
    }
    assert!(rows_seen > 300, "{rows_seen} rows");
}

#[test]
fn quantifiers_follow_three_valued_logic_on_every_list_of_booleans_and_nulls() {
    use arqlet_query::{execute, Limits};
    // Every list of up to four items of true, false and null, through the four quantifiers.
    let store = graph(1);
    let items = [("true", Some(true)), ("false", Some(false)), ("null", None)];
    let mut lists: Vec<Vec<usize>> = vec![vec![]];
    for len in 1..=4usize {
        let mut next = Vec::new();
        for l in lists.iter().filter(|l| l.len() == len - 1) {
            for i in 0..3 {
                let mut m = l.clone();
                m.push(i);
                next.push(m);
            }
        }
        lists.extend(next);
    }
    let _ = execute;
    for list in &lists {
        let literal = list
            .iter()
            .map(|i| items[*i].0)
            .collect::<Vec<_>>()
            .join(", ");
        let values: Vec<Option<bool>> = list.iter().map(|i| items[*i].1).collect();
        let q = format!(
            "RETURN all(x IN [{literal}] WHERE x) AS a, any(x IN [{literal}] WHERE x) AS b, none(x IN [{literal}] WHERE x) AS c, single(x IN [{literal}] WHERE x) AS d"
        );
        let rows = run(&q, &store, &BTreeMap::new(), Limits::default())
            .unwrap()
            .rows;
        let want: Vec<Value> = ["all", "any", "none", "single"]
            .iter()
            .map(|k| quant(k, &values).map_or(Value::Null, Value::Bool))
            .collect();
        assert_eq!(rows, vec![want], "{q}");
    }
    // A predicate that is not a boolean is an error, not a guess.
    let q = "RETURN all(x IN [1, 2] WHERE x) AS a";
    let e = run(q, &store, &BTreeMap::new(), Limits::default()).unwrap_err();
    assert!(e.message.contains("Boolean"), "{}", e.message);
}
