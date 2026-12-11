//! #575: `x IN $list` (a parameter or a long literal list) is a set lookup per row, not a clone and a scan of the list per row.
//! The answers keep the three-valued logic of Cypher (null in the list or as the needle, `1 = 1.0`), and the steps a query
//! counts do not depend on the list's size. The timing against the `UNWIND` spelling is `#[ignore]` (wall clock, not a CI test):
//!
//! `cargo test --profile fast -p arqlet-query-model --test in_list -- --ignored --nocapture`
use arqlet_model::Graph;
use arqlet_query::{execute_counted, Limits, Value};
use arqlet_query_cypher::{lower, run};
use arqlet_query_model::{ModelStore, Payload};
use std::collections::BTreeMap;
use std::time::Instant;

fn graph(n: usize) -> (Graph, Payload) {
    let nodes: Vec<_> = (0..n)
        .map(|i| serde_json::json!({"id": format!("n{i}"), "kind": "a", "label": format!("l{i}")}))
        .collect();
    let graph: Graph =
        serde_json::from_value(serde_json::json!({"nodes": nodes, "edges": []})).unwrap();
    let mut payload = Payload::default();
    for (i, node) in graph.nodes.iter().enumerate() {
        let mut props = BTreeMap::new();
        props.insert("score".to_string(), Value::Int((i % 7) as i64));
        payload.nodes.insert(node.id.clone(), props);
    }
    (graph, payload)
}

fn ids(range: std::ops::Range<usize>) -> Value {
    Value::List(range.map(|i| Value::String(format!("n{i}"))).collect())
}

fn one(q: &str, list: Value) -> Value {
    let (g, p) = graph(3);
    let store = ModelStore::new(&g, &p);
    let params = BTreeMap::from([("l".to_string(), list)]);
    let rows = run(q, &store, &params, Limits::default()).unwrap().rows;
    assert_eq!(rows.len(), 1);
    rows[0][0].clone()
}

#[test]
fn membership_keeps_the_null_rules_and_numeric_equality() {
    let b = Value::Bool;
    let i = Value::Int;
    let f = Value::Float;
    let s = |t: &str| Value::String(t.into());
    // A list of at least 16 items takes the set path; the same list in a literal takes the same path.
    let pad: Vec<Value> = (100..120).map(Value::Int).collect();
    let with = |mut v: Vec<Value>| {
        v.extend(pad.clone());
        Value::List(v)
    };
    let cases: Vec<(Value, Value, Value)> = vec![
        (i(1), with(vec![f(1.0)]), b(true)),
        (f(1.0), with(vec![i(1)]), b(true)),
        (f(1.5), with(vec![f(1.5)]), b(true)),
        (i(2), with(vec![f(1.5)]), b(false)),
        (i(2), with(vec![Value::Null, i(1)]), Value::Null),
        (i(1), with(vec![Value::Null, i(1)]), b(true)),
        (Value::Null, with(vec![i(1)]), Value::Null),
        (Value::Null, Value::List(vec![]), b(false)),
        (s("a"), with(vec![s("a")]), b(true)),
        (s("b"), with(vec![s("a"), Value::Null]), Value::Null),
        (s("b"), with(vec![s("a")]), b(false)),
        (b(true), with(vec![b(true)]), b(true)),
        (b(false), with(vec![b(true)]), b(false)),
        (i(1), with(vec![s("1")]), b(false)),
        (
            Value::List(vec![i(1)]),
            with(vec![Value::List(vec![f(1.0)])]),
            b(true),
        ),
        (
            Value::List(vec![i(1)]),
            with(vec![Value::List(vec![Value::Null])]),
            Value::Null,
        ),
        (i(1 << 53), with(vec![f((1u64 << 53) as f64)]), b(true)),
        (
            i((1 << 53) + 1),
            with(vec![f((1u64 << 53) as f64)]),
            b(true),
        ),
        // The integer 2^53 + 1 equals the float 2^53 (compared as f64): neither may be keyed apart (#578 review).
        (
            f((1u64 << 53) as f64),
            with(vec![i((1 << 53) + 1)]),
            b(true),
        ),
        (
            f(-((1u64 << 53) as f64)),
            with(vec![i(-(1 << 53) - 1)]),
            b(true),
        ),
        (f(0.5), with(vec![Value::Null]), Value::Null),
        (i(i64::MAX), with(vec![i(i64::MAX - 1)]), b(false)),
        (f(f64::NAN), with(vec![f(f64::NAN)]), b(false)),
    ];
    for (needle, list, want) in cases {
        let params = BTreeMap::from([("n".to_string(), needle.clone()), ("l".to_string(), list)]);
        let (g, p) = graph(1);
        let store = ModelStore::new(&g, &p);
        let got = run("RETURN $n IN $l AS r", &store, &params, Limits::default()).unwrap();
        assert_eq!(got.rows[0][0], want, "{needle:?}");
    }
    // The short form (below the literal threshold) and a parameter that is not a list.
    assert_eq!(
        one("RETURN 1 IN [1.0, null] AS r", Value::Null),
        Value::Bool(true)
    );
    assert_eq!(one("RETURN 2 IN $l AS r", Value::Null), Value::Null);
}

#[test]
fn an_id_list_gives_the_rows_and_steps_of_the_scan_whatever_its_length() {
    let (g, p) = graph(400);
    let store = ModelStore::new(&g, &p);
    let q = lower("MATCH (n) WHERE id(n) IN $l RETURN n.id AS i").unwrap();
    let mut mixed: Vec<Value> = (0..400)
        .step_by(2)
        .map(|i| Value::String(format!("n{i}")))
        .collect();
    mixed.reverse();
    let params = BTreeMap::from([("l".to_string(), Value::List(mixed))]);
    let (result, steps) = execute_counted(&q, &store, &params, Limits::default(), false);
    let rows = result.unwrap().0.rows;
    // The rows are the nodes of the list in the order of the scan.
    let want: Vec<Vec<Value>> = (0..400)
        .step_by(2)
        .map(|i| vec![Value::String(format!("n{i}"))])
        .collect();
    assert_eq!(rows, want);
    // One step for the lookup, then three for each of the 200 candidates: as before the set (pinned from the scan it replaces).
    assert_eq!(steps, 1 + 3 * 200, "steps");
    // A list with a null and a number among the ids: the seek does not apply, the filter does, for every node.
    let params = BTreeMap::from([(
        "l".to_string(),
        Value::List(vec![Value::Null, Value::String("n3".into()), Value::Int(1)]),
    )]);
    let rows = run(
        "MATCH (n) WHERE id(n) IN $l RETURN n.id AS i",
        &store,
        &params,
        Limits::default(),
    )
    .unwrap()
    .rows;
    assert_eq!(rows, vec![vec![Value::String("n3".into())]]);
}

#[test]
fn a_property_list_over_numbers_matches_one_and_one_point_zero() {
    let (g, p) = graph(50);
    let store = ModelStore::new(&g, &p);
    let list: Vec<Value> = (0..20)
        .map(|k| {
            if k == 3 {
                Value::Float(3.0)
            } else {
                Value::Int(100 + k)
            }
        })
        .collect();
    let params = BTreeMap::from([("l".to_string(), Value::List(list))]);
    let rows = run(
        "MATCH (n) WHERE n.score IN $l RETURN count(*) AS c",
        &store,
        &params,
        Limits::default(),
    )
    .unwrap()
    .rows;
    // Scores are i % 7: those equal to 3 among 50 nodes are i = 3, 10, ..., 45 (7 of them).
    assert_eq!(rows, vec![vec![Value::Int(7)]]);
}

/// 10 000 ids over a 176 000 node graph: `IN $ids` against `UNWIND $ids AS i MATCH (n {id: i})`. Wall clock: record the machine
/// and the build beside any number printed.
#[test]
#[ignore]
fn timing_of_ten_thousand_ids() {
    let (g, p) = graph(176_000);
    let store = ModelStore::new(&g, &p);
    let params = BTreeMap::from([("ids".to_string(), ids(0..10_000))]);
    let time = |q: &str| {
        let plan = lower(q).unwrap();
        let mut best = f64::MAX;
        let mut steps = 0;
        for _ in 0..5 {
            let t = Instant::now();
            let (r, s) = execute_counted(&plan, &store, &params, Limits::default(), false);
            r.unwrap();
            steps = s;
            best = best.min(t.elapsed().as_secs_f64() * 1000.0);
        }
        (best, steps)
    };
    let (a, sa) = time("MATCH (n) WHERE id(n) IN $ids RETURN n.id");
    let (b, sb) = time("UNWIND $ids AS i MATCH (n {id: i}) RETURN n.id");
    println!("IN $ids: {a:.1} ms ({sa} steps); UNWIND: {b:.1} ms ({sb} steps)");
}
