//! The cost of a `LIMIT` (#411, batch 4): a first-k run that stops at a cap and finds too few rows is run again with a larger
//! cap, so a `LIMIT` that cannot be satisfied (the rows run out, or `DISTINCT` and a filter drop them) used to cost up to twice
//! what the query without it costs (15304 steps against 7670, 119400 against 59660 on 1000 nodes). Once eight times the cap
//! reaches the nodes of the first scan the run is the whole one, so the attempts add a tenth or so. And a `LIMIT`
//! that is satisfied early still stops early.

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
            "MATCH (a)-[r*2..3]->(b) WHERE NOT EXISTS { MATCH (b)<--() } RETURN DISTINCT b.id AS v LIMIT 1",
            "MATCH (a)-[r*2..3]->(b) WHERE NOT EXISTS { MATCH (b)<--() } RETURN DISTINCT b.id AS v",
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
