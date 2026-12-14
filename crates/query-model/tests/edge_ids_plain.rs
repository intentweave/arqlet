//! #768: the plain spellings of the edge ids of a variable-length path take the plan of `UNWIND r AS e RETURN DISTINCT id(e)`
//! (the breadth-first reach of the edges, #404): the same rows, and a cost that stays below a step limit that the path walk
//! of the same query runs into. The graph is generated (seeded, three out-edges per node, so a walk of 6 or more hops holds
//! hundreds of thousands of paths); the walk is the reference, on a graph small enough for it.
use arqlet_model::Graph;
use arqlet_query::{explain, ErrorClass, Limits};
use arqlet_query_cypher::{lower, run};
use arqlet_query_model::{ModelStore, Payload};
use std::collections::BTreeMap;

fn next(state: &mut u64) -> u64 {
    // splitmix64
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn graph(nodes: u64, out: u64, seed: u64) -> Graph {
    let mut s = seed;
    let n: Vec<_> = (0..nodes)
        .map(|i| serde_json::json!({"id": format!("n{i}"), "kind": "a", "label": format!("l{i}")}))
        .collect();
    let mut e = Vec::new();
    for i in 0..nodes {
        for k in 0..out {
            e.push(serde_json::json!({"id": format!("e{i}_{k}"), "kind": "K",
                "source": format!("n{i}"), "target": format!("n{}", next(&mut s) % nodes)}));
        }
    }
    serde_json::from_value(serde_json::json!({"nodes": n, "edges": e})).unwrap()
}

/// The plain spellings, each with the rows of the `UNWIND r AS e` form (`{h}` is the number of hops).
const SPELLINGS: [&str; 6] = [
    "MATCH p = (a)-[*1..{h}]->(b) UNWIND [x IN relationships(p) | id(x)] AS i RETURN DISTINCT i ORDER BY i",
    "MATCH (a)-[r*1..{h}]->(b) UNWIND [x IN r | id(x)] AS i RETURN DISTINCT i ORDER BY i",
    "MATCH p = (a)-[*1..{h}]->(b) WITH relationships(p) AS rs UNWIND rs AS e RETURN DISTINCT id(e) AS i ORDER BY i",
    "MATCH (a)-[r*1..{h}]->(b) WITH r AS rs UNWIND rs AS e RETURN DISTINCT id(e) AS i ORDER BY i",
    "MATCH p = (a)-[*1..{h}]->(b) WITH p UNWIND relationships(p) AS e RETURN DISTINCT id(e) AS i ORDER BY i",
    "MATCH p = (a)-[*1..{h}]->(b) UNWIND relationships(p) AS e RETURN DISTINCT id(e) AS i ORDER BY i",
];
const UNWIND_FORM: &str =
    "MATCH (a)-[r*1..{h}]->(b) UNWIND r AS e RETURN DISTINCT id(e) AS i ORDER BY i";
/// The same question forced onto the path walk (a condition on the list of edges).
const WALK_FORM: &str =
    "MATCH (a)-[r*1..{h}]->(b) WHERE size(r) >= 0 UNWIND r AS e RETURN DISTINCT id(e) AS i ORDER BY i";

fn rows(store: &ModelStore, text: &str, steps: u64) -> Result<Vec<String>, String> {
    let limits = Limits {
        max_steps: steps,
        ..Limits::default()
    };
    match run(text, store, &BTreeMap::new(), limits) {
        Ok(r) => Ok(r.rows.iter().map(|r| format!("{r:?}")).collect()),
        Err(e) if e.class == ErrorClass::Limit => Err(e.message),
        Err(e) => panic!("{text}: {e:?}"),
    }
}

#[test]
fn the_plain_spellings_take_the_plan_of_the_unwind_form_and_give_its_rows() {
    let graph = graph(300, 3, 7);
    let payload = Payload::default();
    let store = ModelStore::new(&graph, &payload);
    for h in [2, 6, 8] {
        let hops = h.to_string();
        let want = rows(&store, &UNWIND_FORM.replace("{h}", &hops), 10_000_000).unwrap();
        assert!(!want.is_empty());
        for spelling in SPELLINGS {
            let text = spelling.replace("{h}", &hops);
            let plan = explain(&lower(&text).unwrap(), &store, &BTreeMap::new());
            assert!(
                plan.contains("breadth-first reach of the edges"),
                "{text}\n{plan}"
            );
            assert!(!plan.contains("path walk"), "{text}\n{plan}");
            assert_eq!(rows(&store, &text, 10_000_000).unwrap(), want, "{text}");
        }
    }
}

#[test]
fn the_plain_spellings_stay_below_the_step_limit_where_the_walk_runs_out() {
    let graph = graph(300, 3, 7);
    let payload = Payload::default();
    let store = ModelStore::new(&graph, &payload);
    // The walk of 8 hops holds some 3^8 paths per start node: far over the limit; the reach of the edges is linear.
    let steps = 2_000_000;
    let walk = rows(&store, &WALK_FORM.replace("{h}", "8"), steps);
    assert!(
        walk.as_ref().is_err_and(|m| m.contains("steps")),
        "the walk fits: {walk:?}"
    );
    let want = rows(&store, &UNWIND_FORM.replace("{h}", "8"), steps).expect("the unwind form fits");
    for spelling in SPELLINGS {
        let text = spelling.replace("{h}", "8");
        assert_eq!(rows(&store, &text, steps).as_ref(), Ok(&want), "{text}");
    }
}

#[test]
fn a_spelling_that_reads_more_than_the_edge_keeps_the_walk() {
    // The list itself is returned, or a later projection reads the path: the walk stays (and answers the same as before).
    let graph = graph(30, 2, 3);
    let payload = Payload::default();
    let store = ModelStore::new(&graph, &payload);
    for text in [
        "MATCH p = (a)-[*1..3]->(b) UNWIND relationships(p) AS e RETURN DISTINCT id(e) AS i, length(p) AS n",
        "MATCH (a)-[r*1..3]->(b) WITH r AS rs UNWIND rs AS e RETURN DISTINCT id(e) AS i, size(rs) AS n",
        "MATCH p = (a)-[*1..3]->(b) UNWIND [x IN relationships(p) | id(x)] AS i RETURN DISTINCT i, b.id AS t",
    ] {
        let plan = explain(&lower(text).unwrap(), &store, &BTreeMap::new());
        assert!(plan.contains("path walk"), "{text}\n{plan}");
    }
}
