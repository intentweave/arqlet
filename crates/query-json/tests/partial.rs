//! ADR 0044, stage 8a: the open flag of the executor's adjacency and the structure demand of `run_partial`, on a graph whose
//! nodes `open` name as open ends. The session-level behaviour (blocks, overlay, completeness against the full graph) is
//! tested in `crates/runtime/tests/scope_query_demand.rs`.
use arqlet_model::Graph;
use arqlet_query::Value;
use arqlet_query_json::{run, run_partial, PartialEnds};
use arqlet_query_model::{Payload, PayloadSource};
use serde_json::{json, Value as Json};
use std::cell::RefCell;
use std::collections::BTreeSet;

/// a -> b -> c -> d, a -> c, and a parallel edge and a self-loop on b.
fn graph() -> Graph {
    let node = |id: &str| json!({"id": id, "kind": "k", "label": id});
    let edge =
        |id: &str, s: &str, t: &str| json!({"id": id, "kind": "e", "source": s, "target": t});
    serde_json::from_value(json!({
        "nodes": [node("a"), node("b"), node("c"), node("d")],
        "edges": [edge("ab", "a", "b"), edge("ab2", "a", "b"), edge("bb", "b", "b"), edge("bc", "b", "c"),
                  edge("cd", "c", "d"), edge("ac", "a", "c")],
    }))
    .unwrap()
}

fn ends(open: &[&str], absent: &[&str]) -> PartialEnds {
    PartialEnds {
        open: open.iter().map(|s| s.to_string()).collect(),
        absent: absent.iter().map(|s| s.to_string()).collect(),
    }
}

fn request(query: &str) -> Json {
    json!({"query": query, "demand": {"structure": true}})
}

fn ids(answer: &Json) -> Vec<String> {
    answer["demand"]["blocks"][0]["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn a_run_that_reads_an_open_end_answers_the_demand_and_not_rows() {
    let g = graph();
    let payload = Payload::default();
    let q = request("MATCH ({id: 'a'})-[*]->(m) RETURN DISTINCT m.id ORDER BY m.id");
    let a = run_partial(&g, &payload, &ends(&["c"], &[]), &q, None)
        .unwrap()
        .answer;
    assert_eq!(a["ok"], false, "{a}");
    assert_eq!(a["error"], "demand");
    assert_eq!(a["demand"]["blocks"][0]["on"], "adjacency");
    assert_eq!(a["demand"]["blocks"][0]["direction"], "both");
    assert_eq!(a["demand"]["round"], 1);
    assert_eq!(ids(&a), vec!["c"]);
    assert!(a["steps"].as_u64().unwrap() > 0);
    // The round is the request's plus one.
    let mut q2 = q.clone();
    q2["round"] = json!(4);
    let a = run_partial(&g, &payload, &ends(&["c"], &[]), &q2, None)
        .unwrap()
        .answer;
    assert_eq!(a["demand"]["round"], 5);
}

#[test]
fn a_node_read_by_two_steps_or_in_two_directions_is_demanded_once_and_the_ids_are_sorted() {
    let g = graph();
    let payload = Payload::default();
    // `b` is read by both steps and by the walk; `c` by the second step.
    let q = request(
        "MATCH ({id: 'a'})-[]->(x)-[]->(y), ({id: 'a'})-[]-(x) RETURN x.id, y.id ORDER BY x.id, y.id",
    );
    let a = run_partial(&g, &payload, &ends(&["c", "b"], &[]), &q, None)
        .unwrap()
        .answer;
    assert_eq!(ids(&a), vec!["b", "c"], "{a}");
    assert_eq!(a["demandSize"], 2);
}

#[test]
fn a_run_that_reads_no_open_end_gives_the_answer_of_run() {
    let g = graph();
    let payload = Payload::default();
    let text = "MATCH ({id: 'a'})-[r]->(m) RETURN r.id, m.id ORDER BY r.id";
    let plain = run(&g, &payload, &json!({"query": text})).unwrap().answer;
    // `d` is open and never read; `a` is anchored by id, so the answer is complete.
    let a = run_partial(&g, &payload, &ends(&["d"], &[]), &request(text), None)
        .unwrap()
        .answer;
    assert_eq!(a["rows"], plain["rows"]);
    assert_eq!(a["completeness"], json!({"complete": true}));
    // No open end at all: the same.
    let a = run_partial(&g, &payload, &ends(&[], &[]), &request(text), None)
        .unwrap()
        .answer;
    assert_eq!(a["rows"], plain["rows"]);
    // A scan is of the nodes the graph holds.
    let scan = "MATCH (n:k) RETURN n.id ORDER BY n.id";
    let a = run_partial(&g, &payload, &ends(&["d"], &[]), &request(scan), None)
        .unwrap()
        .answer;
    assert_eq!(
        a["completeness"],
        json!({"complete": false, "rows": "subset", "reason": "scan"})
    );
}

#[test]
fn an_id_the_plan_names_is_demanded_until_the_graph_has_it_or_a_block_certified_its_absence() {
    let g = graph();
    let payload = Payload::default();
    let q = request("MATCH ({id: 'zzz'})-[r]->(m) RETURN r.id");
    let a = run_partial(&g, &payload, &ends(&[], &[]), &q, None)
        .unwrap()
        .answer;
    assert_eq!(ids(&a), vec!["zzz"], "{a}");
    let a = run_partial(&g, &payload, &ends(&[], &["zzz"]), &q, None)
        .unwrap()
        .answer;
    assert_eq!(a["ok"], true, "{a}");
    assert_eq!(a["rowCount"], 0);
    // A parameter names it the same.
    let mut q = request("MATCH ({id: $x})-[r]->(m) RETURN r.id");
    q["params"] = json!({"x": "zzz"});
    let a = run_partial(&g, &payload, &ends(&[], &[]), &q, None)
        .unwrap()
        .answer;
    assert_eq!(ids(&a), vec!["zzz"]);
}

#[test]
fn an_error_of_a_run_that_read_an_open_end_is_not_an_answer() {
    let g = graph();
    let payload = Payload::default();
    // The step budget is spent on the part; what the whole would cost is not said.
    let mut q = request("MATCH ({id: 'a'})-[*]->(m) RETURN DISTINCT m.id");
    q["maxSteps"] = json!(3);
    let a = run_partial(&g, &payload, &ends(&["a"], &[]), &q, None)
        .unwrap()
        .answer;
    assert_eq!(a["error"], "demand", "{a}");
    // Without an open end read, the same error is the error of ADR 0021.
    let e = run_partial(&g, &payload, &ends(&["d"], &[]), &q, None)
        .err()
        .expect("the work budget is spent");
    assert!(e.contains("limit"), "{e}");
}

#[test]
fn the_request_takes_the_keys_of_this_stage() {
    let g = graph();
    let payload = Payload::default();
    let mut q = request("RETURN 1");
    q["demand"] = json!({"structure": true, "maxOverlay": {"nodes": 10}});
    let e = run_partial(&g, &payload, &ends(&[], &[]), &q, None)
        .err()
        .expect("refused");
    assert!(e.contains("maxOverlay"), "{e}");
    q["demand"] = json!({"structure": true, "maxDemand": 1});
    let q2 = {
        let mut q2 = q.clone();
        q2["query"] = json!("MATCH ({id: 'a'})-[*]->(m) RETURN m.id");
        q2
    };
    let a = run_partial(&g, &payload, &ends(&["b", "c"], &[]), &q2, None)
        .unwrap()
        .answer;
    assert_eq!(a["error"], "demandTooLarge", "{a}");
    assert_eq!(a["maxDemand"], 1);
}

/// Properties that load on demand: the structure is asked for first, the properties of what is resident after.
struct Cold {
    all: Payload,
    loaded: RefCell<BTreeSet<String>>,
}

impl PayloadSource for Cold {
    fn on_demand(&self) -> bool {
        true
    }
    fn node_known(&self, id: &str, _: &str, _: &str) -> bool {
        self.loaded.borrow().contains(id)
    }
    fn node_property(&self, id: &str, key: &str) -> Value {
        self.all.node_property(id, key)
    }
    fn edge_property(&self, id: &str, key: &str) -> Value {
        self.all.edge_property(id, key)
    }
    fn unknown(&self, a: &dyn Fn(&str) -> bool, b: &dyn Fn(&str) -> bool) -> usize {
        self.all.unknown(a, b)
    }
}

#[test]
fn the_structure_is_demanded_before_the_properties_of_a_source_that_loads_on_demand() {
    let g = graph();
    let payload = Cold {
        all: Payload::from_json(&json!({"nodes": {"b": {"w": 1}, "c": {"w": 2}}})).unwrap(),
        loaded: RefCell::new(BTreeSet::new()),
    };
    let q = request("MATCH ({id: 'a'})-[]->()-[]->(m) RETURN m.id, m.w ORDER BY m.id");
    // `b` is open: its edges are read first; a property demand would be for what the run read after it.
    let a = run_partial(&g, &payload, &ends(&["b"], &[]), &q, None)
        .unwrap()
        .answer;
    assert_eq!(a["error"], "demand", "{a}");
    assert_eq!(ids(&a), vec!["b"], "{a}");
    assert!(a["demand"]["blocks"].is_array(), "{a}");
    assert!(a["demand"].get("columns").is_none(), "{a}");
    // With no open end the property demand is the usual one.
    let a = run_partial(&g, &payload, &ends(&[], &[]), &q, None)
        .unwrap()
        .answer;
    assert!(a["demand"]["columns"].is_array(), "{a}");
}
