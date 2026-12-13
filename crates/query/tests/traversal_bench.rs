//! A reproducible timing of variable-length steps on a generated graph (not a CI test: `#[ignore]`).
//!
//! `cargo test --release -p arqlet-query --test traversal_bench -- --ignored --nocapture`
//!
//! The graph is a seeded pseudo-random multigraph (an LCG in `u64`, so the same on every platform). The query is
//! `MATCH (a {id: 0})-[*1..H]->(b) RETURN count(DISTINCT b)`: once as written, and once with the list of edges read by a
//! filter that is always true, which keeps the path-by-path walk. Time is wall clock on whatever machine runs it, so
//! record the machine and its load beside any number taken from it.

use arqlet_query::plan::{AggFunc, Aggregate, Column, Expand, Expr, Op, SortKey};
use arqlet_query::{execute, Direction, EdgeId, EdgeRef, GraphStore, Limits, NodeId, Plan, Value};
use std::collections::BTreeMap;
use std::time::Instant;

struct Random {
    nodes: u32,
    edges: Vec<(u32, u32)>,
    out: Vec<Vec<u32>>,
}

impl Random {
    fn new(seed: u64, nodes: u32, degree: u32) -> Self {
        let mut state = seed;
        let mut next = |m: u32| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((state >> 33) % u64::from(m)) as u32
        };
        let edges: Vec<(u32, u32)> = (0..nodes * degree)
            .map(|_| (next(nodes), next(nodes)))
            .collect();
        let mut out = vec![Vec::new(); nodes as usize];
        for (i, (s, _)) in edges.iter().enumerate() {
            out[*s as usize].push(i as u32);
        }
        Random { nodes, edges, out }
    }
}

impl GraphStore for Random {
    fn node_count(&self) -> usize {
        self.nodes as usize
    }
    fn node_label(&self, _: NodeId) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::from("K")
    }
    fn node_property(&self, node: NodeId, key: &str) -> Value {
        if key == "id" {
            Value::Int(i64::from(node.0))
        } else {
            Value::Null
        }
    }
    fn edge_count(&self) -> usize {
        self.edges.len()
    }
    fn edge_type(&self, _: EdgeId) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::from("R")
    }
    fn edge_property(&self, _: EdgeId, _: &str) -> Value {
        Value::Null
    }
    fn edges_of(&self, node: NodeId, direction: Direction) -> Vec<EdgeRef> {
        assert_eq!(direction, Direction::Out);
        self.out[node.0 as usize]
            .iter()
            .map(|&e| EdgeRef {
                edge: EdgeId(e),
                other: NodeId(self.edges[e as usize].1),
            })
            .collect()
    }
}

/// `RETURN DISTINCT b ORDER BY b` as the front end lowers it, when `distinct`; else `RETURN count(DISTINCT b)`.
fn plan(hops: u32, observed: bool, distinct: bool) -> Plan {
    let mut ops = vec![
        Op::ScanNodes {
            slot: 0,
            label: None,
            props: vec![("id".into(), Expr::Literal(Value::Int(0)))],
        },
        Op::Expand(Expand {
            from: 0,
            rel: 1,
            to: 2,
            direction: Direction::Out,
            types: vec![],
            props: vec![],
            to_bound: false,
            rel_bound: false,
            to_label: None,
            to_props: vec![],
            distinct_from: vec![],
            hops: Some((1, Some(hops))),
        }),
    ];
    if observed {
        ops.push(Op::Filter(Expr::IsNull(Box::new(Expr::Slot(1)), true)));
    }
    if distinct {
        ops.push(Op::Project {
            items: vec![(Expr::Slot(2), 4)],
            distinct: true,
        });
        ops.push(Op::Sort(vec![SortKey {
            expr: Expr::Slot(4),
            descending: false,
        }]));
        ops.push(Op::Distinct(vec![4]));
        return Plan {
            slots: 5,
            ops,
            columns: vec![Column {
                name: "b".into(),
                slot: 4,
            }],
        };
    }
    ops.push(Op::Aggregate {
        keys: vec![],
        aggregates: vec![Aggregate {
            func: AggFunc::Count,
            arg: Some(Expr::Slot(2)),
            distinct: true,
            slot: 3,
        }],
    });
    Plan {
        slots: 4,
        ops,
        columns: vec![Column {
            name: "n".into(),
            slot: 3,
        }],
    }
}

#[test]
#[ignore = "a timing, run by hand (see the module comment)"]
fn variable_length_step_timings() {
    let (nodes, degree) = (20_000, 6);
    let graph = Random::new(7, nodes, degree);
    let limits = Limits {
        max_steps: u64::MAX,
        max_rows: usize::MAX,
        ..Limits::default()
    };
    println!(
        "graph: {nodes} nodes, {} edges (seed 7), start node 0",
        graph.edges.len()
    );
    for (title, distinct) in [
        ("count(DISTINCT b)", false),
        ("DISTINCT b ORDER BY b", true),
    ] {
        println!("{title}");
        for hops in 3..=8 {
            let mut line = format!("*1..{hops}:");
            for (name, observed) in [("as written", false), ("path observed", true)] {
                let started = Instant::now();
                let answer = execute(
                    &plan(hops, observed, distinct),
                    &graph,
                    &BTreeMap::new(),
                    limits,
                )
                .unwrap();
                let ms = started.elapsed().as_secs_f64() * 1000.0;
                let size = if distinct {
                    format!("{} rows", answer.rows.len())
                } else {
                    format!("{:?}", answer.rows[0][0])
                };
                line += &format!("  {name} = {size} in {ms:.1} ms;");
            }
            println!("{line}");
        }
    }
}
