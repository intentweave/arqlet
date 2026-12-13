//! A reproducible measurement of point-to-point `shortestPath` and `allShortestPaths`, one-sided against bidirectional (#429);
//! not a CI test (`#[ignore]`).
//!
//! `cargo test --profile fast -p arqlet-query-cypher --test shortest_bench -- --ignored --nocapture`
//!
//! `ARQLET_BENCH_OUT=path` appends one JSON line per measurement. The graph is a seeded pseudo-random multigraph (splitmix64 in
//! `u64`, the same on every platform) with three out-edges per node and string ids `n<i>`. Pairs are drawn from the same
//! seed. Steps are the executor's deterministic work counter; time is wall clock of one run per pair on whatever machine
//! runs it (record the machine and its load beside any number). "One-sided" is `one_sided_shortest_reference`: one search
//! from the start per pair, the search of before; the work budget is raised to 400M steps so that it finishes.

use arqlet_query::{
    execute_counted, one_sided_shortest_reference, Direction, EdgeId, EdgeRef, GraphStore, Limits,
    NodeId, Value,
};
use arqlet_query_cypher::lower;
use std::collections::BTreeMap;
use std::io::Write;
use std::time::Instant;

struct Graph {
    nodes: usize,
    types: Vec<&'static str>,
    out: Vec<Vec<EdgeRef>>,
    inc: Vec<Vec<EdgeRef>>,
    both: Vec<Vec<EdgeRef>>,
}

struct Rng(u64);
impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) % n
    }
}

impl Graph {
    fn new(nodes: usize, degree: usize, seed: u64) -> Graph {
        let mut rng = Rng(seed);
        let edges = (0..nodes * degree)
            .map(|i| (i / degree, rng.below(nodes as u64) as usize))
            .collect();
        Graph::from_edges(nodes, edges)
    }

    /// A path graph: `i -> i + 1`.
    fn chain(nodes: usize) -> Graph {
        Graph::from_edges(nodes, (0..nodes - 1).map(|i| (i, i + 1)).collect())
    }

    fn from_edges(nodes: usize, edges: Vec<(usize, usize)>) -> Graph {
        let mut out = vec![Vec::new(); nodes];
        let mut inc = vec![Vec::new(); nodes];
        let mut both = vec![Vec::new(); nodes];
        let mut types = Vec::new();
        for (i, (s, t)) in edges.into_iter().enumerate() {
            let edge = EdgeId(i as u32);
            types.push("A");
            out[s].push(EdgeRef {
                edge,
                other: NodeId(t as u32),
            });
            inc[t].push(EdgeRef {
                edge,
                other: NodeId(s as u32),
            });
            both[s].push(EdgeRef {
                edge,
                other: NodeId(t as u32),
            });
            if s != t {
                both[t].push(EdgeRef {
                    edge,
                    other: NodeId(s as u32),
                });
            }
        }
        Graph {
            nodes,
            types,
            out,
            inc,
            both,
        }
    }
}

impl GraphStore for Graph {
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
        self.types.len()
    }
    fn edge_type(&self, edge: EdgeId) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::from(self.types[edge.0 as usize])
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

fn run(g: &Graph, q: &str, one_sided: bool) -> (usize, u64, f64) {
    let plan = lower(q).unwrap();
    let limits = Limits {
        max_steps: 400_000_000,
        ..Limits::default()
    };
    one_sided_shortest_reference(one_sided);
    let t = Instant::now();
    let (result, steps) = execute_counted(&plan, g, &BTreeMap::new(), limits, false);
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    one_sided_shortest_reference(false);
    (result.unwrap().0.rows.len(), steps, ms)
}

fn emit(line: String) {
    println!("{line}");
    if let Ok(path) = std::env::var("ARQLET_BENCH_OUT") {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        writeln!(f, "{line}").unwrap();
    }
}

#[test]
#[ignore]
fn point_to_point_one_sided_against_bidirectional() {
    for nodes in [10_000usize, 100_000, 1_000_000] {
        let g = Graph::new(nodes, 3, 42);
        let mut rng = Rng(7);
        let pairs: Vec<(u64, u64)> = (0..10)
            .map(|_| (rng.below(nodes as u64), rng.below(nodes as u64)))
            .collect();
        for (name, arrows) in [("undirected", ("-", "-")), ("directed", ("-", "->"))] {
            for f in ["shortestPath", "allShortestPaths"] {
                let (mut s2, mut s1, mut t2, mut t1, mut paths) = (0u64, 0u64, 0f64, 0f64, 0usize);
                let mut found = 0;
                for (a, b) in &pairs {
                    let q = format!(
                        "MATCH p = {f}((a {{id: 'n{a}'}}){}[*]{}(b {{id: 'n{b}'}})) RETURN length(p)",
                        arrows.0, arrows.1
                    );
                    let (rows, two, ms2) = run(&g, &q, false);
                    let (rows1, one, ms1) = run(&g, &q, true);
                    assert_eq!(rows, rows1);
                    found += usize::from(rows > 0);
                    paths += rows;
                    (s2, s1, t2, t1) = (s2 + two, s1 + one, t2 + ms2, t1 + ms1);
                }
                emit(format!(
                    "{{\"nodes\":{nodes},\"degree\":3,\"direction\":\"{name}\",\"function\":\"{f}\",\"pairs\":{},\"pairsWithPath\":{found},\"paths\":{paths},\"stepsOneSided\":{s1},\"stepsBidirectional\":{s2},\"msOneSided\":{t1:.2},\"msBidirectional\":{t2:.2}}}",
                    pairs.len()
                ));
            }
        }
        // 200 starts of one end (a batch), and one start with 200 ends, on this graph.
        let mut rng = Rng(99);
        let ids: Vec<String> = (0..200)
            .map(|_| format!("'n{}'", rng.below(nodes as u64)))
            .collect();
        let hub = rng.below(nodes as u64);
        let list = ids.join(", ");
        for (shape, q) in [
            (
                "200-starts-one-end",
                format!("UNWIND [{list}] AS x MATCH (a {{id: x}}) MATCH (b {{id: 'n{hub}'}}) MATCH p = shortestPath((a)-[*]-(b)) RETURN length(p)"),
            ),
            (
                "one-start-200-ends",
                format!("MATCH (a {{id: 'n{hub}'}}) UNWIND [{list}] AS y MATCH (b {{id: y}}) MATCH p = shortestPath((a)-[*]-(b)) RETURN length(p)"),
            ),
        ] {
            let (rows, two, ms2) = run(&g, &q, false);
            let (rows1, one, ms1) = run(&g, &q, true);
            assert_eq!(rows, rows1);
            emit(format!(
                "{{\"nodes\":{nodes},\"degree\":3,\"shape\":\"{shape}\",\"rows\":{rows},\"stepsOneSided\":{one},\"stepsBidirectionalAndGrouped\":{two},\"msOneSided\":{ms1:.2},\"msBidirectionalAndGrouped\":{ms2:.2}}}"
            ));
        }
        // The end given in a WHERE: one search over everything the start reaches before (a condition on a free end), now
        // the point-to-point search. The old spelling is the `IN` form, which the lowering does not turn into a seek.
        let (a, b) = pairs[0];
        let pinned = format!("MATCH p = shortestPath((a {{id: 'n{a}'}})-[*]-(b)) WHERE b.id = 'n{b}' RETURN length(p)");
        let free = format!("MATCH p = shortestPath((a {{id: 'n{a}'}})-[*]-(b)) WHERE b.id IN ['n{b}'] RETURN length(p)");
        let (rows, two, ms2) = run(&g, &pinned, false);
        let (rows1, one, ms1) = run(&g, &free, false);
        assert_eq!(rows, rows1);
        emit(format!(
            "{{\"nodes\":{nodes},\"degree\":3,\"shape\":\"where-end\",\"rows\":{rows},\"stepsFreeEndFilter\":{one},\"stepsPinnedByWhere\":{two},\"msFreeEndFilter\":{ms1:.2},\"msPinnedByWhere\":{ms2:.2}}}"
        ));
    }
}

/// The worst case of the meeting search: a path graph, where every search has to cover the whole way and nothing is gained
/// by meeting in the middle (the two sides look at about as many edges as the one side does).
#[test]
#[ignore]
fn chain_is_the_worst_case_for_the_bidirectional_search() {
    for nodes in [10_000usize, 100_000] {
        let g = Graph::chain(nodes);
        let last = nodes - 1;
        for (name, arrows) in [("undirected", ("-", "-")), ("directed", ("-", "->"))] {
            for f in ["shortestPath", "allShortestPaths"] {
                let q = format!(
                    "MATCH p = {f}((a {{id: 'n0'}}){}[*..{}]{}(b {{id: 'n{last}'}})) RETURN length(p)",
                    arrows.0, nodes, arrows.1
                );
                let (rows, two, ms2) = run(&g, &q, false);
                let (rows1, one, ms1) = run(&g, &q, true);
                assert_eq!(rows, rows1);
                emit(format!(
                    "{{\"graph\":\"chain\",\"nodes\":{nodes},\"direction\":\"{name}\",\"function\":\"{f}\",\"pairs\":1,\"stepsOneSided\":{one},\"stepsBidirectional\":{two},\"msOneSided\":{ms1:.2},\"msBidirectional\":{ms2:.2}}}"
                ));
            }
        }
    }
}
