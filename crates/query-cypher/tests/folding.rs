//! `WHERE` conditions that are constants (#411, batch 4): the lowering drops the ones that are always true and folds `NOT`,
//! `OR` and `XOR` of boolean constants. The rows must be those of the same query with an opaque spelling of the constant
//! (`size([1]) = 1`, which the lowering does not fold), in `MATCH`, in `OPTIONAL MATCH` (where a false condition gives the
//! null row) and after a `WITH`, and the folded spelling must keep the fast plan of the query without the condition.

#[path = "coverage/store.rs"]
mod store;

use arqlet_query::{execute, explain, Limits, Value};
use arqlet_query_cypher::lower;
use std::collections::BTreeMap;
use store::MemStore;

const TRUE: &[&str] = &[
    "1 = 1",
    "NOT 1 = 2",
    "NOT (1 = 2)",
    "NOT NOT 1 = 1",
    "1 = 2 OR 1 = 1",
    "1 = 1 XOR 1 = 2",
    "1 = 2 XOR 1 = 2 OR 3 = 3",
    "NOT (1 = 1 XOR 1 = 1)",
    "(1 = 1 AND NOT 1 = 2) AND 'a' <> 'b'",
    "NOT NOT NOT 1 = 2",
];
const FALSE: &[&str] = &[
    "1 = 2",
    "NOT 1 = 1",
    "NOT (1 = 1 OR 2 = 3)",
    "1 = 1 XOR 1 = 1",
    "1 = 2 OR 3 = 4",
    "NOT NOT 1 = 2",
    "true XOR true",
    "NOT true",
];
const OPAQUE_TRUE: &str = "size([1]) = 1";
const OPAQUE_FALSE: &str = "size([1]) = 2";

const TEMPLATES: &[&str] = &[
    "MATCH (a)-[r:K*1..3]->(b) WHERE {C} RETURN a.id AS s, b.id AS v ORDER BY s, v",
    "MATCH (a:A) OPTIONAL MATCH (a)-[:K]->(b) WHERE {C} RETURN a.id AS s, b.id AS v ORDER BY s, v",
    "MATCH (a:A) OPTIONAL MATCH (a)-[r:K|L*1..2]->(b:B) WHERE {C} RETURN a.id AS s, count(b) AS n ORDER BY s",
    "MATCH (a)-[r]->(b) WITH a, b WHERE {C} RETURN a.id AS s, b.id AS v ORDER BY s, v",
    "MATCH (a:A) WHERE {C} AND a.w >= 1 RETURN a.id AS s ORDER BY s",
    "MATCH (a:A) WHERE a.w >= 1 OR {C} RETURN a.id AS s ORDER BY s",
    "MATCH (a:A) WHERE a.w >= 1 XOR {C} RETURN a.id AS s ORDER BY s",
    "MATCH (a:A) WHERE NOT ({C}) RETURN a.id AS s ORDER BY s",
];

fn rows(q: &str, g: &MemStore) -> Vec<Vec<Value>> {
    let plan = lower(q).unwrap_or_else(|e| panic!("{q}: {e:?}"));
    execute(&plan, g, &BTreeMap::new(), Limits::default())
        .unwrap_or_else(|e| panic!("{q}: {e:?}"))
        .rows
}

#[test]
fn constant_conditions_give_the_rows_of_their_opaque_spelling() {
    let mut checked = 0;
    for seed in 0..12 {
        let g = MemStore::small(seed);
        for template in TEMPLATES {
            for (constants, opaque) in [(TRUE, OPAQUE_TRUE), (FALSE, OPAQUE_FALSE)] {
                let want = rows(&template.replace("{C}", &format!("({opaque})")), &g);
                for c in constants {
                    let q = template.replace("{C}", &format!("({c})"));
                    assert_eq!(rows(&q, &g), want, "{q} on seed {seed}");
                    checked += 1;
                }
            }
        }
    }
    assert!(checked > 1000);
}

#[test]
fn a_folded_constant_keeps_the_fast_plan() {
    let g = MemStore::small(1);
    let plan_of = |c: &str| {
        let q = format!("MATCH (a)-[r:K*1..3]->(b) WHERE {c} RETURN DISTINCT b.id AS v");
        explain(&lower(&q).unwrap(), &g, &BTreeMap::new())
    };
    let none = explain(
        &lower("MATCH (a)-[r:K*1..3]->(b) RETURN DISTINCT b.id AS v").unwrap(),
        &g,
        &BTreeMap::new(),
    );
    assert!(none.contains("breadth-first reach"));
    for c in TRUE {
        assert_eq!(plan_of(c), none, "{c}");
    }
    // The opaque spelling is a filter the step cannot fold, and a false condition stays a filter.
    assert_ne!(plan_of(OPAQUE_TRUE), none);
    assert_ne!(plan_of("NOT 1 = 1"), none);
}
