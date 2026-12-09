//! The cost of a `LIMIT` (#411, batch 4): a first-k run that stops at a cap and finds too few rows is run again with a larger
//! cap, so a `LIMIT` that cannot be satisfied (the rows run out, or `DISTINCT` and a filter drop them) used to cost up to twice
//! what the query without it costs (15304 steps against 7670, 119400 against 59660 on 1000 nodes). Once eight times the cap
//! reaches the nodes of the first scan, and the plan is a scan, expansions, projections, `DISTINCT` and filters without
//! `EXISTS` whose count (rows times the largest degree in the direction followed) fits an eighth of the budget, the run is the
//! whole one, so the attempts add a tenth or so (g188: 8085 against 7670). Every other plan (a second scan, `UNWIND`, `EXISTS`)
//! keeps the cap and costs what it did before, up to twice. A `LIMIT` that is satisfied early still stops early.

#[path = "coverage/store.rs"]
mod store;

use arqlet_query::{execute_counted, Limits};
use arqlet_query_cypher::lower;
use std::collections::BTreeMap;
use store::MemStore;

fn steps(q: &str, g: &MemStore) -> (u64, usize) {
    let plan = lower(q).unwrap_or_else(|e| panic!("{q}: {}", e.message));
    let limits = Limits {
        max_steps: 50_000_000,
        ..Limits::default()
    };
    let (r, steps) = execute_counted(&plan, g, &BTreeMap::new(), limits, false);
    let rows = r
        .unwrap_or_else(|e| panic!("{q}: {}", e.message))
        .0
        .rows
        .len();
    (steps, rows)
}

#[test]
fn a_limit_that_cannot_be_satisfied_costs_at_most_a_quarter_more_than_no_limit() {
    let g = MemStore::components(1000);
    for (limited, plain) in [
        (
            "MATCH (a:A)<-[r:K*0..2]-(b:B) WHERE 1 = 1 WITH a, b, r RETURN DISTINCT size(r) AS v LIMIT 3",
            "MATCH (a:A)<-[r:K*0..2]-(b:B) WHERE 1 = 1 WITH a, b, r RETURN DISTINCT size(r) AS v",
        ),
        (
            "MATCH (a)-[r]->(b) WHERE b.w = 7 RETURN a.id AS s LIMIT 2",
            "MATCH (a)-[r]->(b) WHERE b.w = 7 RETURN a.id AS s",
        ),
    ] {
        let ((with, rows_with), (without, rows_without)) = (steps(limited, &g), steps(plain, &g));
        assert!(rows_with <= rows_without, "{limited}");
        assert!(
            with <= without + without / 4 + 200,
            "{limited}: {with} steps against {without}"
        );
    }
}

/// A filter with `EXISTS` is work the whole-run estimate does not count, so the run keeps its cap (see
/// `a_limit_over_work_the_estimate_does_not_count_keeps_the_cap`): a `LIMIT` that cannot be satisfied then costs what the
/// capped attempts add, up to twice the query without it (119400 steps against 59660 on 1000 nodes), as on `origin/main`.
#[test]
fn a_limit_that_cannot_be_satisfied_after_an_exists_filter_costs_at_most_twice_no_limit() {
    let g = MemStore::components(1000);
    let limited = "MATCH (a)-[r*2..3]->(b) WHERE NOT EXISTS { MATCH (b)<--() } RETURN DISTINCT b.id AS v LIMIT 1";
    let plain =
        "MATCH (a)-[r*2..3]->(b) WHERE NOT EXISTS { MATCH (b)<--() } RETURN DISTINCT b.id AS v";
    let ((with, rows_with), (without, rows_without)) = (steps(limited, &g), steps(plain, &g));
    assert!(rows_with <= rows_without);
    assert!(with <= 2 * without + 200, "{with} steps against {without}");
}

#[test]
fn a_limit_that_is_satisfied_early_stops_early() {
    let g = MemStore::components(10_000);
    for q in [
        "MATCH (a)-[r*1..3]->(b) WHERE size(r) >= 0 AND b.w = 2 RETURN a.id AS s, b.id AS v LIMIT 5",
        "MATCH (a)-[r*1..3]->(b) RETURN DISTINCT b.id AS v LIMIT 3",
        "MATCH (a:A)-[r]->(b:B) RETURN a.id AS s LIMIT 2",
    ] {
        let (with, rows) = steps(q, &g);
        assert!(rows > 0, "{q}");
        assert!(with < 1_000, "{q}: {with} steps");
    }
}

/// A ring of `n` nodes (edge `i -> i + 1`).
fn ring(n: usize) -> MemStore {
    let edges = (0..n)
        .map(|i| (i as u32, ((i + 1) % n) as u32, "K"))
        .collect();
    MemStore::new(
        vec!["A"; n],
        (0..n).map(|i| (i % 3) as i64).collect(),
        edges,
    )
}

/// A star of `n` nodes: node 0 and every other node point at each other. The average degree is 2, the degree of node 0 is `n - 1`.
fn star(n: usize) -> MemStore {
    let edges = (1..n)
        .flat_map(|i| [(i as u32, 0, "K"), (0, i as u32, "K")])
        .collect();
    MemStore::new(
        vec!["A"; n],
        (0..n).map(|i| (i % 3) as i64).collect(),
        edges,
    )
}

/// The estimate that lets a `LIMIT` run uncapped (`whole_run_fits`) counts one scan and the expansions after it. A second scan
/// (a cartesian product), an `UNWIND` and an `EXISTS` filter are work it does not count, so those runs keep the cap: with
/// 3000 nodes the uncapped run of `MATCH (a) MATCH (b)` builds 9M rows and runs into the row limit, where the capped run
/// stops after the first rows. Rows and steps of `origin/main` (before the whole-run switch) are the reference.
#[test]
fn a_limit_over_work_the_estimate_does_not_count_keeps_the_cap() {
    let ring3000 = ring(3000);
    let hubs = star(3000);
    let list = (1..=500)
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let unwind = format!("MATCH (a) UNWIND [{list}] AS x RETURN a.id AS s, x LIMIT 1000");
    // (graph, query, rows, steps on origin/main)
    let cases: [(&MemStore, &str, usize, u64); 6] = [
        (&ring3000, "MATCH (a) MATCH (b) RETURN a.id AS s, b.id AS t LIMIT 1000", 1000, 6000),
        (&ring3000, "MATCH (a) MATCH (b) RETURN a.id AS s, b.id AS t LIMIT 3000", 3000, 15000),
        (&ring3000, &unwind, 1000, 2002000),
        (&ring3000, "MATCH (a)-[r]->(b) WHERE EXISTS { MATCH (b)-[]->()-[]->() } RETURN a.id AS s LIMIT 1000", 1000, 14000),
        (&hubs, "MATCH (a)-[r]->(b)-[q]->(c) RETURN a.id AS s, c.id AS t LIMIT 1000", 1000, 8000),
        (&hubs, "MATCH (a)-[*1..3]->(b) RETURN a.id AS s, b.id AS t LIMIT 1000", 1000, 8001),
    ];
    for (g, q, expect_rows, main_steps) in cases {
        let (with, rows) = steps(q, g);
        eprintln!("STEPS {with} {rows} {}", &q[..q.len().min(60)]);
        assert_eq!(rows, expect_rows, "{q}");
        assert!(
            with <= main_steps + main_steps / 4 + 200,
            "{q}: {with} steps against {main_steps} on origin/main"
        );
    }
}
