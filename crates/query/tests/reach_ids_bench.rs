//! A reproducible timing of the id queries of #351 on a generated graph (not a CI test: `#[ignore]`).
//!
//! `cargo test --release -p arqlet-query --test reach_ids_bench -- --ignored --nocapture`
//!
//! The graph is a seeded pseudo-random multigraph (an LCG in `u64`, so the same on every platform) with string ids `n<i>`,
//! in both directions. The queries start at the nodes of highest degree and go `*1..6`:
//! `RETURN DISTINCT id(b) AS i ORDER BY i`, and `RETURN count(DISTINCT id(b))`, with the default limits. On a build
//! without the breadth-first path for ids the first stops with the work-budget error (the time to that error is printed);
//! the second is the earlier fast path. The partial answer (`execute_partial`) is printed for a walk that cannot go
//! breadth first. Time is wall clock on whatever machine runs it, so record the machine and its load beside any number.

use arqlet_query::plan::{AggFunc, Aggregate, Column, Expand, Expr, Function, Op, SortKey};
use arqlet_query::{
    execute, execute_partial, Direction, EdgeId, EdgeRef, GraphStore, Limits, NodeId, Plan, Value,
};
use std::collections::BTreeMap;
use std::time::Instant;

struct Random {
    nodes: u32,
    edges: Vec<(u32, u32)>,
    out: Vec<Vec<u32>>,
    inn: Vec<Vec<u32>>,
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
        // Skewed targets (the square of a uniform number) so that some nodes have a high degree.
        let edges: Vec<(u32, u32)> = (0..nodes * degree)
            .map(|_| {
                let s = next(nodes);
                let r = u64::from(next(nodes));
                (s, ((r * r) / u64::from(nodes)) as u32)
            })
            .collect();
        let mut out = vec![Vec::new(); nodes as usize];
        let mut inn = vec![Vec::new(); nodes as usize];
        for (i, (s, t)) in edges.iter().enumerate() {
            out[*s as usize].push(i as u32);
            inn[*t as usize].push(i as u32);
        }
        Random {
            nodes,
            edges,
            out,
            inn,
        }
    }

    fn degree(&self, node: u32) -> usize {
        self.out[node as usize].len() + self.inn[node as usize].len()
    }
}

impl GraphStore for Random {
    fn node_count(&self) -> usize {
        self.nodes as usize
    }
    fn node_label(&self, _: NodeId) -> &str {
        "K"
    }
    fn node_property(&self, node: NodeId, key: &str) -> Value {
        if key == "id" {
            Value::String(format!("n{}", node.0))
        } else {
            Value::Null
        }
    }
    fn nodes_by_id(&self, id: &str) -> Option<Vec<NodeId>> {
        let n: u32 = id.strip_prefix('n')?.parse().ok()?;
        Some(if n < self.nodes {
            vec![NodeId(n)]
        } else {
            vec![]
        })
    }
    fn edge_count(&self) -> usize {
        self.edges.len()
    }
    fn edge_type(&self, _: EdgeId) -> &str {
        "R"
    }
    fn edge_property(&self, _: EdgeId, _: &str) -> Value {
        Value::Null
    }
    fn edges_of(&self, node: NodeId, direction: Direction) -> Vec<EdgeRef> {
        let n = node.0 as usize;
        let mut ids: Vec<u32> = match direction {
            Direction::Out => self.out[n].clone(),
            Direction::In => self.inn[n].clone(),
            Direction::Both => {
                let mut all = self.out[n].clone();
                all.extend(&self.inn[n]);
                all.sort_unstable();
                all.dedup(); // a self-loop is one edge
                all
            }
        };
        ids.sort_unstable();
        ids.iter()
            .map(|&e| {
                let (s, t) = self.edges[e as usize];
                let other = if s == node.0 && direction != Direction::In {
                    t
                } else {
                    s
                };
                EdgeRef {
                    edge: EdgeId(e),
                    other: NodeId(other),
                }
            })
            .collect()
    }
}

/// `MATCH (a {id: $start})-[r*1..H]<dir>(b) <tail>`; `observed` adds a filter that reads `r`, which keeps the walk.
fn plan(start: &str, hops: u32, direction: Direction, tail: &str, observed: bool) -> Plan {
    let mut ops = vec![
        Op::ScanNodes {
            slot: 0,
            label: None,
            props: vec![("id".into(), Expr::Literal(Value::String(start.into())))],
        },
        Op::Expand(Expand {
            from: 0,
            rel: 1,
            to: 2,
            direction,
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
    let id = Expr::Call(Function::Id, vec![Expr::Slot(2)]);
    match tail {
        "ids" => {
            ops.push(Op::Project {
                items: vec![(id, 4)],
                distinct: true,
            });
            ops.push(Op::Sort(vec![SortKey {
                expr: Expr::Slot(4),
                descending: false,
            }]));
            ops.push(Op::Distinct(vec![4]));
            Plan {
                slots: 5,
                ops,
                columns: vec![Column {
                    name: "i".into(),
                    slot: 4,
                }],
            }
        }
        _ => {
            // "count" is `count(DISTINCT id(b))`; "collect" is `WITH id(b) AS i ORDER BY i RETURN collect(DISTINCT i)`.
            if tail == "collect" {
                ops.push(Op::Project {
                    items: vec![(id.clone(), 4)],
                    distinct: false,
                });
                ops.push(Op::Sort(vec![SortKey {
                    expr: Expr::Slot(4),
                    descending: false,
                }]));
            }
            ops.push(Op::Aggregate {
                keys: vec![],
                aggregates: vec![Aggregate {
                    func: if tail == "collect" {
                        AggFunc::Collect
                    } else {
                        AggFunc::Count
                    },
                    arg: Some(if tail == "collect" { Expr::Slot(4) } else { id }),
                    distinct: true,
                    slot: 3,
                }],
            });
            Plan {
                slots: 5,
                ops,
                columns: vec![Column {
                    name: "n".into(),
                    slot: 3,
                }],
            }
        }
    }
}

fn shape(r: &arqlet_query::ResultSet) -> String {
    match r.rows.first().and_then(|row| row.first()) {
        Some(Value::Int(n)) if r.rows.len() == 1 => format!("count {n}"),
        Some(Value::List(l)) if r.rows.len() == 1 => format!("{} ids", l.len()),
        _ => format!("{} rows", r.rows.len()),
    }
}

#[test]
#[ignore = "a timing, run by hand (see the module comment)"]
fn id_query_timings() {
    for nodes in [200_000u32, 1_000_000] {
        let degree = 4;
        let started = Instant::now();
        let graph = Random::new(7, nodes, degree);
        let mut by_degree: Vec<u32> = (0..nodes).collect();
        by_degree.sort_by_key(|n| std::cmp::Reverse(graph.degree(*n)));
        println!(
            "graph: {nodes} nodes, {} edges (seed 7, skewed targets), built in {:.1} s; highest degrees {:?}",
            graph.edges.len(),
            started.elapsed().as_secs_f64(),
            by_degree[..3]
                .iter()
                .map(|n| graph.degree(*n))
                .collect::<Vec<_>>()
        );
        for (dir_name, direction) in [
            ("out", Direction::Out),
            ("in", Direction::In),
            ("both", Direction::Both),
        ] {
            // The two nodes of highest degree in this direction.
            let mut best: Vec<u32> = (0..nodes).collect();
            let deg = |n: u32| match direction {
                Direction::Out => graph.out[n as usize].len(),
                Direction::In => graph.inn[n as usize].len(),
                Direction::Both => graph.degree(n),
            };
            best.sort_by_key(|n| std::cmp::Reverse(deg(*n)));
            for start in &best[..2] {
                let degree = deg(*start);
                let start = format!("n{start}");
                for tail in ["ids", "collect", "count"] {
                    let p = plan(&start, 6, direction, tail, false);
                    let t = Instant::now();
                    let answer = execute(&p, &graph, &BTreeMap::new(), Limits::default());
                    let ms = t.elapsed().as_secs_f64() * 1000.0;
                    let what = match &answer {
                        Ok(r) => shape(r),
                        Err(e) => format!("error: {}", e.message),
                    };
                    println!(
                        "{nodes} {dir_name} start {start} (degree {degree}) *1..6 {tail}: {what} in {ms:.0} ms"
                    );
                }
                // The walk (the path is observed): the partial answer at the default limits.
                let p = plan(&start, 6, direction, "ids", true);
                let t = Instant::now();
                match execute_partial(&p, &graph, &BTreeMap::new(), Limits::default()) {
                    Ok((r, truncated)) => println!(
                        "{nodes} {dir_name} start {start} *1..6 ids, path observed, execute_partial: {} truncated={truncated} in {:.0} ms",
                        shape(&r),
                        t.elapsed().as_secs_f64() * 1000.0
                    ),
                    Err(e) => println!(
                        "{nodes} {dir_name} start {start} *1..6 ids, path observed, execute_partial: error {} in {:.0} ms",
                        e.message,
                        t.elapsed().as_secs_f64() * 1000.0
                    ),
                }
            }
        }
    }
}
