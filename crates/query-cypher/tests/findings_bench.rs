//! Step counts of the open findings of #411 (batch 4), before and after their fixes; not a CI test (`#[ignore]`).
//!
//! `cargo test --profile fast -p arqlet-query-cypher --test findings_bench -- --ignored --nocapture`
//!
//! Two graphs: the cliff graph of the coverage tests (components of twenty nodes, two out-edges per node; `MemStore::components`)
//! at 1000 and 10000 nodes, and a seeded pseudo-random graph with three out-edges per node (splitmix64 in `u64`, the same on
//! every platform) at 100000 nodes. Steps are the executor's deterministic work counter; a query that runs out of
//! 5M steps prints `budget`. Each line: finding, graph size, plan (the first words of `EXPLAIN`'s step line) and steps.

#[path = "coverage/store.rs"]
mod store;

use arqlet_query::{execute_counted, explain, Limits};
use arqlet_query_cypher::lower;
use std::collections::BTreeMap;
use store::MemStore;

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

/// A random graph of `n` nodes with three out-edges each, labels `A` and `B`, types `K` and `L`.
fn random(n: usize, seed: u64) -> MemStore {
    let mut rng = Rng(seed);
    let labels = (0..n).map(|i| if i % 3 == 1 { "B" } else { "A" }).collect();
    let w = (0..n).map(|i| (i % 3) as i64).collect();
    let edges = (0..n * 3)
        .map(|i| {
            (
                (i / 3) as u32,
                rng.below(n as u64) as u32,
                if rng.below(3) == 0 { "L" } else { "K" },
            )
        })
        .collect();
    MemStore::new(labels, w, edges)
}

fn measure(name: &str, g: &MemStore, q: &str) {
    // `ARQLET_BENCH_ONLY=text` runs the lines whose name contains the text.
    if std::env::var("ARQLET_BENCH_ONLY").is_ok_and(|only| !name.contains(&only)) {
        return;
    }
    let plan = match lower(q) {
        Ok(p) => p,
        Err(e) => {
            println!("{name:34} {:>7} refused: {}", g.labels.len(), e.message);
            return;
        }
    };
    let text = explain(&plan, g, &BTreeMap::new());
    let kind = [
        "first path",
        "bfs-edges",
        "breadth-first",
        "path walk",
        "shortest",
    ]
    .iter()
    .find(|k| text.contains(**k))
    .copied()
    .unwrap_or("-");
    let limits = Limits {
        max_steps: 5_000_000,
        max_rows: 2_000_000,
        ..Limits::default()
    };
    let (r, steps) = execute_counted(&plan, g, &BTreeMap::new(), limits, false);
    let shown = match &r {
        Ok((set, ..)) => format!("{steps} steps, {} rows", set.rows.len()),
        Err(e) if e.class == arqlet_query::ErrorClass::Limit => "budget".to_string(),
        Err(e) => format!("error {}", e.message),
    };
    println!("{name:34} {:>7} {kind:14} {shown}", g.labels.len());
}

#[test]
#[ignore]
fn findings() {
    let on_cliff = [
        (
            "min2 unbounded, distinct end id",
            "MATCH (a)-[r*2..]->(b) WHERE b.w >= 1 RETURN DISTINCT b.id AS v",
        ),
        (
            "min2 unbounded, size(r)",
            "MATCH (a)-[r:K*2..]-(b:B) WHERE 1 = 1 WITH a, b, r RETURN DISTINCT size(r) AS v",
        ),
        (
            "unwind r after end filter",
            "MATCH (a)-[r*0..]->(b) WHERE NOT EXISTS { MATCH (b)<--() } UNWIND r AS e RETURN DISTINCT e.id AS v",
        ),
        (
            "unwind r after end property",
            "MATCH (a)-[r*1..]->(b) WHERE b.w >= 1 UNWIND r AS e RETURN DISTINCT e.id AS v",
        ),
        (
            "unwind r, no filter (reference)",
            "MATCH (a)-[r*0..]->(b) UNWIND r AS e RETURN DISTINCT e.id AS v",
        ),
        (
            "optional unwind relationships(p)",
            "MATCH (a:A) OPTIONAL MATCH p = (a)-[r:K|L*0..]->(b) UNWIND relationships(p) AS e RETURN DISTINCT e.id AS v ORDER BY v DESC SKIP 1 LIMIT 1",
        ),
        (
            "optional unwind r",
            "MATCH (a:A) OPTIONAL MATCH (a)-[r:K|L*1..]->(b) UNWIND r AS e RETURN DISTINCT e.id AS v",
        ),
        (
            "limit 3, distinct ids",
            "MATCH (a)-[r*1..3]->(b) RETURN DISTINCT b.id AS v LIMIT 3",
        ),
        (
            "no limit, distinct ids",
            "MATCH (a)-[r*1..3]->(b) RETURN DISTINCT b.id AS v",
        ),
        (
            "limit 3, distinct size(r) (g188)",
            "MATCH (a:A)<-[r:K*0..2]-(b:B) WHERE 1 = 1 WITH a, b, r RETURN DISTINCT size(r) AS v LIMIT 3",
        ),
        (
            "no limit, distinct size(r) (g188)",
            "MATCH (a:A)<-[r:K*0..2]-(b:B) WHERE 1 = 1 WITH a, b, r RETURN DISTINCT size(r) AS v",
        ),
        (
            "limit 1, not exists (g299)",
            "MATCH (a)-[r*2..3]->(b) WHERE NOT EXISTS { MATCH (b)<--() } RETURN DISTINCT b.id AS v LIMIT 1",
        ),
        (
            "no limit, not exists (g299)",
            "MATCH (a)-[r*2..3]->(b) WHERE NOT EXISTS { MATCH (b)<--() } RETURN DISTINCT b.id AS v",
        ),
        (
            "limit 5, walk with filter",
            "MATCH (a)-[r*1..3]->(b) WHERE size(r) >= 0 AND b.w = 2 RETURN a.id AS s, b.id AS v LIMIT 5",
        ),
        (
            "no limit, walk with filter",
            "MATCH (a)-[r*1..3]->(b) WHERE size(r) >= 0 AND b.w = 2 RETURN a.id AS s, b.id AS v",
        ),
        (
            "limit 1, rare end",
            "MATCH (a)-[r]->(b {id: 'n77'}) RETURN a.id AS s LIMIT 1",
        ),
        (
            "no limit, rare end",
            "MATCH (a)-[r]->(b {id: 'n77'}) RETURN a.id AS s",
        ),
        (
            "limit 1, path ends",
            "MATCH (a:A)-[r*0..2]->(b:B) RETURN a.id AS s, b.id AS v LIMIT 1",
        ),
        (
            "no limit, path ends",
            "MATCH (a:A)-[r*0..2]->(b:B) RETURN a.id AS s, b.id AS v",
        ),
    ];
    for n in [1_000, 10_000] {
        let g = MemStore::components(n);
        for (name, q) in &on_cliff {
            measure(name, &g, q);
        }
    }
    let g = random(100_000, 11);
    let far = "MATCH p = (a {id: 'n7'})-[*]->(b {id: 'n99999'}) RETURN length(p) AS l LIMIT 1";
    measure("first path n7 -> n99999", &g, far);
    measure(
        "first path, free end label",
        &g,
        "MATCH p = (a {id: 'n7'})-[*]->(b:B) RETURN length(p) AS l LIMIT 1",
    );
    measure(
        "shortestPath n7 -> n99999 (reference)",
        &g,
        "MATCH p = shortestPath((a {id: 'n7'})-[*]->(b {id: 'n99999'})) RETURN length(p) AS l",
    );
}
