//! #552: a whole-graph reach list that finishes past the work budget (`overBudget: "answer"`, `execute_partial_report`)
//! against the same query with enough budget. The test compares rows and steps; the ignored timing prints both.
//!
//! `cargo test --release -p arqlet-query --test overbudget_552 -- --ignored --nocapture timing`
//!
//! The graph is a seeded multigraph (an LCG in `u64`, the same on every platform): a spanning tree (every node attaches to
//! an earlier one, some preferentially, so it is connected) and extra edges with skewed ends (mixed fan-out).

use arqlet_query::plan::{AggFunc, Aggregate, Column, Expand, Expr, Op};
use arqlet_query::{
    execute_counted, Direction, EdgeId, EdgeRef, GraphStore, Limits, NodeId, Plan, Value,
};
use std::collections::BTreeMap;
use std::time::Instant;

struct Graph {
    nodes: u32,
    edges: Vec<(u32, u32)>,
    adj: Vec<Vec<u32>>,
}

impl Graph {
    fn new(seed: u64, nodes: u32, extra: u32) -> Self {
        let mut state = seed;
        let mut next = |m: u32| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((state >> 33) % u64::from(m)) as u32
        };
        let mut edges: Vec<(u32, u32)> = Vec::new();
        for n in 1..nodes {
            let r = u64::from(next(n));
            // Half of the nodes attach to a low-numbered (hub) node, half to a uniform earlier one.
            let to = if n % 2 == 0 {
                ((r * r) / u64::from(n)) as u32
            } else {
                r as u32
            };
            edges.push((n, to));
        }
        for _ in 0..extra {
            let s = next(nodes);
            let r = u64::from(next(nodes));
            edges.push((s, ((r * r) / u64::from(nodes)) as u32));
        }
        let mut adj = vec![Vec::new(); nodes as usize];
        for (i, (s, t)) in edges.iter().enumerate() {
            adj[*s as usize].push(i as u32);
            if s != t {
                adj[*t as usize].push(i as u32);
            }
        }
        Graph { nodes, edges, adj }
    }
}

impl GraphStore for Graph {
    fn node_count(&self) -> usize {
        self.nodes as usize
    }
    fn node_label(&self, _: NodeId) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::from("K")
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
    fn edge_type(&self, _: EdgeId) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::from("R")
    }
    fn edge_property(&self, _: EdgeId, _: &str) -> Value {
        Value::Null
    }
    fn edges_of(&self, node: NodeId, direction: Direction) -> Vec<EdgeRef> {
        self.adj[node.0 as usize]
            .iter()
            .filter_map(|&e| {
                let (s, t) = self.edges[e as usize];
                let other = if s == node.0 { t } else { s };
                let keep = match direction {
                    Direction::Both => true,
                    Direction::Out => s == node.0,
                    Direction::In => t == node.0,
                };
                keep.then_some(EdgeRef {
                    edge: EdgeId(e),
                    other: NodeId(other),
                })
            })
            .collect()
    }
}

/// `MATCH (a {id: $start})-[*0..50]-(b) RETURN DISTINCT b.id` (`list`), or `RETURN count(DISTINCT b)`.
fn plan(start: &str, list: bool) -> Plan {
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
            direction: Direction::Both,
            types: vec![],
            props: vec![],
            to_bound: false,
            rel_bound: false,
            to_label: None,
            to_props: vec![],
            distinct_from: vec![],
            hops: Some((0, Some(50))),
        }),
    ];
    if list {
        ops.push(Op::Project {
            items: vec![(Expr::Property(Box::new(Expr::Slot(2)), "id".into()), 4)],
            distinct: true,
        });
        Plan {
            slots: 5,
            ops,
            columns: vec![Column {
                name: "id".into(),
                slot: 4,
            }],
        }
    } else {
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
            slots: 5,
            ops,
            columns: vec![Column {
                name: "n".into(),
                slot: 3,
            }],
        }
    }
}

type Answer = Option<(Vec<Vec<Value>>, bool, bool)>;

fn run(p: &Plan, g: &Graph, max_steps: u64) -> (Answer, u64) {
    let limits = Limits {
        max_steps,
        ..Limits::default()
    };
    let (r, steps) = execute_counted(p, g, &BTreeMap::new(), limits, true);
    (r.ok().map(|(r, t, e)| (r.rows, t, e)), steps)
}

/// A smaller graph so that the debug build is quick: budgets from just under the whole cost down to the expansion alone.
#[test]
fn over_budget_answer_equals_the_run_with_enough_budget() {
    let g = Graph::new(11, 6_000, 12_000);
    for list in [true, false] {
        let p = plan("n0", list);
        let (full, full_steps) = run(&p, &g, 100_000_000);
        let (rows, t, e) = full.expect("enough budget");
        assert!(!t && !e);
        let mut exceeded_seen = false;
        for per_mille in [990u64, 900, 700, 500, 350] {
            let max_steps = full_steps / 1000 * per_mille;
            let (over, steps) = run(&p, &g, max_steps);
            let (over_rows, over_t, over_e) = over.expect("answer within the allowance");
            assert!(!(over_t && over_e), "budget {max_steps}");
            if over_e {
                exceeded_seen = true;
                assert_eq!(rows, over_rows, "list {list} budget {max_steps}");
                assert!(
                    steps <= full_steps.saturating_mul(3),
                    "steps {steps} against {full_steps}"
                );
            } else if over_t {
                assert!(over_rows.len() <= rows.len());
            }
        }
        assert!(
            exceeded_seen,
            "list {list}: no budget gave a complete answer past the budget"
        );
    }
}

#[test]
#[ignore = "a timing, run by hand (see the module comment)"]
fn timing() {
    let g = Graph::new(11, 180_000, 220_000);
    for list in [true, false] {
        let p = plan("n0", list);
        for max_steps in [1_000_000u64, 3_000_000] {
            // The least of five runs: the machine is not idle.
            let mut ms = f64::MAX;
            let mut last = None;
            for _ in 0..5 {
                let t = Instant::now();
                last = Some(run(&p, &g, max_steps));
                ms = ms.min(t.elapsed().as_secs_f64() * 1000.0);
            }
            let (r, steps) = last.expect("ran");
            let what = match &r {
                Some((rows, t, e)) => format!("{} rows truncated={t} exceeded={e}", rows.len()),
                None => "error".into(),
            };
            println!("list={list} maxSteps={max_steps}: {what}, {steps} steps, {ms:.0} ms");
        }
    }
}
