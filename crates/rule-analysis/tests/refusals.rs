//! Refusals, limits and odd graphs (#1203): each refusal has a code and a message that names what to change.
use arqlet_model::Graph;
use arqlet_query_model::{ModelStore, Payload};
use arqlet_rule_analysis::{
    decision_table, rule_dependencies, Constraint, ConstraintType, Refusal, RulesRequest,
    TableRequest,
};
use serde_json::json;

/// `nodes`: `id:kind` or `id:kind:label`; `edges`: `(kind, source, target)`.
fn graph(nodes: &[&str], edges: &[(&str, &str, &str)]) -> Graph {
    let nodes: Vec<_> = nodes
        .iter()
        .map(|n| {
            let mut parts = n.split(':');
            let (id, kind) = (parts.next().unwrap(), parts.next().unwrap());
            json!({"id": id, "kind": kind, "label": parts.next().unwrap_or(id)})
        })
        .collect();
    let edges: Vec<_> = edges
        .iter()
        .enumerate()
        .map(|(i, (kind, source, target))| json!({"id": format!("e{i}"), "kind": kind, "source": source, "target": target}))
        .collect();
    serde_json::from_value(json!({"nodes": nodes, "edges": edges})).unwrap()
}

fn table(graph: &Graph, request: TableRequest) -> Result<usize, Refusal> {
    let payload = Payload::default();
    decision_table(&ModelStore::new(graph, &payload), &request).map(|t| t.columns.len())
}

fn rules(graph: &Graph, request: RulesRequest) -> Result<usize, Refusal> {
    let payload = Payload::default();
    rule_dependencies(&ModelStore::new(graph, &payload), &request).map(|r| r.findings.len())
}

fn refused<T: std::fmt::Debug>(result: Result<T, Refusal>, code: &str, part: &str) {
    let refusal = result.unwrap_err();
    assert_eq!(refusal.code, code, "{refusal}");
    assert!(refusal.message.contains(part), "{refusal}");
}

fn causes(n: usize) -> Graph {
    let nodes: Vec<String> = (0..n).map(|i| format!("C{i}:cause")).collect();
    let mut nodes: Vec<&str> = nodes.iter().map(String::as_str).collect();
    nodes.push("E:effect");
    graph(&nodes, &[("flow", "C0", "E")])
}

#[test]
fn the_table_is_bounded() {
    assert_eq!(table(&causes(12), TableRequest::default()), Ok(4096));
    refused(
        table(&causes(13), TableRequest::default()),
        "limit",
        "13 causes",
    );
    let raised = TableRequest {
        max_causes: Some(13),
        ..Default::default()
    };
    assert_eq!(table(&causes(13), raised), Ok(8192));
    let beyond = TableRequest {
        max_causes: Some(17),
        ..Default::default()
    };
    refused(table(&causes(3), beyond), "request", "at most 16");
    let effects: Vec<String> = (0..600).map(|i| format!("E{i}:effect")).collect();
    let causes12: Vec<String> = (0..12).map(|i| format!("C{i}:cause")).collect();
    let nodes: Vec<&str> = effects
        .iter()
        .chain(&causes12)
        .map(String::as_str)
        .collect();
    refused(
        table(&graph(&nodes, &[]), TableRequest::default()),
        "limit",
        "cells",
    );
    // The reduced table of one effect works back from it: one cause, two columns, whatever the graph holds.
    let reduced = TableRequest {
        effect: Some("E".into()),
        ..Default::default()
    };
    assert_eq!(table(&causes(40), reduced), Ok(2));
    let unknown = TableRequest {
        effect: Some("C0".into()),
        ..Default::default()
    };
    refused(
        table(&causes(3), unknown),
        "request",
        "`C0` is not an effect",
    );
}

#[test]
fn a_graph_that_is_not_a_rule_graph_is_refused() {
    let ask = |g: &Graph| table(g, TableRequest::default());
    let cycle = graph(
        &["A:gate:AND", "B:gate:OR", "E:effect"],
        &[("flow", "A", "B"), ("flow", "B", "A"), ("flow", "A", "E")],
    );
    refused(ask(&cycle), "graph", "cycle");
    let itself = graph(&["A:gate:AND"], &[("flow", "A", "A")]);
    refused(ask(&itself), "graph", "cycle");
    let empty = graph(&["A:gate:AND"], &[]);
    refused(ask(&empty), "graph", "no input");
    let not = graph(
        &["a:cause", "N:gate:NOT"],
        &[("flow", "a", "N"), ("flow", "a", "N")],
    );
    refused(ask(&not), "graph", "exactly one");
    let odd = graph(&["a:cause", "G:gate:XOR"], &[("flow", "a", "G")]);
    refused(ask(&odd), "graph", "`XOR`");
    let into_cause = graph(&["a:cause", "b:cause"], &[("flow", "a", "b")]);
    refused(ask(&into_cause), "graph", "a cause");
    let from_effect = graph(&["E:effect", "G:gate:AND"], &[("flow", "E", "G")]);
    refused(ask(&from_effect), "graph", "`E`");
    let clears = graph(&["a:cause", "G:gate:AND"], &[("clears", "a", "G")]);
    refused(ask(&clears), "graph", "clears");
}

#[test]
fn constraints_are_checked() {
    let g = graph(&["a:cause", "b:cause", "E:effect"], &[("flow", "a", "E")]);
    let with = |kind, members: &[&str]| TableRequest {
        constraints: vec![Constraint {
            kind,
            members: members.iter().map(|m| m.to_string()).collect(),
        }],
        ..Default::default()
    };
    assert_eq!(table(&g, with(ConstraintType::O, &["a", "b"])), Ok(2));
    assert_eq!(table(&g, with(ConstraintType::I, &["a", "b"])), Ok(3));
    // The first member requires the others.
    assert_eq!(table(&g, with(ConstraintType::R, &["a", "b"])), Ok(3));
    refused(
        table(&g, with(ConstraintType::E, &["a", "E"])),
        "request",
        "`E`",
    );
    refused(table(&g, with(ConstraintType::E, &["a"])), "request", "two");
    refused(
        table(&g, with(ConstraintType::M, &["a", "b"])),
        "request",
        "M",
    );
}

#[test]
fn rules_self_loops_parallel_edges_and_refusals() {
    let ask = |g: &Graph| rules(g, RulesRequest::default());
    // A rule that reads what it writes, with parallel edges both ways: one cycle, one writer, so no conflict.
    let own = graph(
        &["R:rule", "x:field"],
        &[
            ("writes", "R", "x"),
            ("writes", "R", "x"),
            ("reads", "x", "R"),
            ("reads", "x", "R"),
        ],
    );
    assert_eq!(ask(&own), Ok(1));
    // An edge without a target is not in the store.
    let unresolved = serde_json::from_value::<Graph>(json!({
        "nodes": [{"id": "R", "kind": "rule", "label": "R"}],
        "edges": [{"id": "e", "kind": "writes", "source": "R", "target": null}]
    }))
    .unwrap();
    assert_eq!(ask(&unresolved), Ok(0));
    let rule_to_rule = graph(&["R:rule"], &[("writes", "R", "R")]);
    refused(ask(&rule_to_rule), "graph", "writes");
    let read_from_rule = graph(&["R:rule", "S:rule"], &[("reads", "R", "S")]);
    refused(ask(&read_from_rule), "graph", "reads");
    let two_conditions = graph(
        &["a:cause", "b:cause", "R:rule"],
        &[("flow", "a", "R"), ("flow", "b", "R")],
    );
    refused(ask(&two_conditions), "graph", "one condition");
}

#[test]
fn a_long_chain_of_rules_and_of_gates_does_not_recurse() {
    let n = 50_000;
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for i in 0..n {
        nodes.push(json!({"id": format!("R{i}"), "kind": "rule", "label": "r"}));
        nodes.push(json!({"id": format!("x{i}"), "kind": "field", "label": "x"}));
        nodes.push(json!({"id": format!("G{i}"), "kind": "gate", "label": "OR"}));
        let edge = |k: &str, s: String, t: String| json!({"id": format!("{k}{s}{t}"), "kind": k, "source": s, "target": t});
        edges.push(edge("writes", format!("R{i}"), format!("x{i}")));
        edges.push(edge("reads", format!("x{i}"), format!("R{}", (i + 1) % n)));
        let input = if i == 0 {
            "c".to_string()
        } else {
            format!("G{}", i - 1)
        };
        edges.push(edge("flow", input, format!("G{i}")));
    }
    nodes.push(json!({"id": "c", "kind": "cause", "label": "c"}));
    let graph: Graph = serde_json::from_value(json!({"nodes": nodes, "edges": edges})).unwrap();
    let limited = RulesRequest {
        max_pairs: Some(n),
        ..Default::default()
    };
    // One cycle through all rules.
    assert_eq!(rules(&graph, limited), Ok(1));
    refused(rules(&graph, RulesRequest::default()), "limit", "10000");
}

#[test]
fn many_writers_are_refused_and_too_many_causes_leave_a_possible_conflict() {
    let names: Vec<String> = (0..150).map(|i| format!("R{i}:rule")).collect();
    let mut nodes: Vec<&str> = names.iter().map(String::as_str).collect();
    nodes.push("x:field");
    let edges: Vec<(&str, &str, &str)> = names
        .iter()
        .map(|n| ("writes", n.split(':').next().unwrap(), "x"))
        .collect();
    refused(
        rules(&graph(&nodes, &edges), RulesRequest::default()),
        "limit",
        "pairs",
    );

    // Two rules over 13 causes: more than the limit, so the overlap is not decided.
    let mut nodes: Vec<String> = (0..13).map(|i| format!("C{i}:cause")).collect();
    nodes.extend(["G:gate:AND", "R:rule", "S:rule", "x:field", "I:invariant"].map(String::from));
    let nodes: Vec<&str> = nodes.iter().map(String::as_str).collect();
    let inputs: Vec<String> = (0..13).map(|i| format!("C{i}")).collect();
    let mut edges: Vec<(&str, &str, &str)> =
        inputs.iter().map(|c| ("flow", c.as_str(), "G")).collect();
    edges.extend([
        ("flow", "G", "R"),
        ("negated", "G", "S"),
        ("writes", "R", "x"),
        ("writes", "S", "x"),
        ("reads", "x", "I"),
    ]);
    let g = graph(&nodes, &edges);
    let payload = Payload::default();
    let report =
        rule_dependencies(&ModelStore::new(&g, &payload), &RulesRequest::default()).unwrap();
    assert!(report.findings[0].possible && report.findings[0].text.contains("limit"));
    let raised = RulesRequest {
        max_causes: Some(13),
        ..Default::default()
    };
    // Decided: G and not G never hold together.
    assert_eq!(rules(&g, raised), Ok(0));
}

#[test]
fn an_invariant_alone_may_be_the_check() {
    let g = graph(
        &["R:rule", "S:rule", "x:field"],
        &[("writes", "R", "x"), ("reads", "x", "S")],
    );
    assert_eq!(rules(&g, RulesRequest::default()), Ok(0));
    let strict = RulesRequest {
        checkers: Some(vec!["invariant".into()]),
        ..Default::default()
    };
    assert_eq!(rules(&g, strict), Ok(1));
}
