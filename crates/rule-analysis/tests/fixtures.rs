//! The crate against the hand-written answers (`examples/rule-analysis/hand.json`), the independent oracle
//! (`cases.json`, written by `oracle.py`) and the Cypher queries a host would use for the simple findings (#1203).
use arqlet_model::Graph;
use arqlet_query::{Limits, Value};
use arqlet_query_cypher::run;
use arqlet_query_model::{ModelStore, Payload};
use arqlet_rule_analysis::{decision_table, rule_dependencies, RulesRequest, TableRequest};
use serde_json::{json, Value as Json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

fn fixture(name: &str) -> Json {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/rule-analysis")
        .join(name);
    let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap()
}

fn graph_of(case: &Json) -> Graph {
    let json = match case["graphFile"].as_str() {
        Some(file) => fixture(file),
        None => case["graph"].clone(),
    };
    serde_json::from_value(json).unwrap()
}

fn request<T: serde::de::DeserializeOwned>(case: &Json) -> T {
    let mut map = case.as_object().unwrap().clone();
    for key in ["name", "op", "graph", "graphFile", "expected", "findings"] {
        map.remove(key);
    }
    serde_json::from_value(Json::Object(map)).unwrap()
}

/// The answer as JSON, the findings without their texts (the crate's own wording).
fn answer(case: &Json) -> Json {
    let graph = graph_of(case);
    let payload = Payload::default();
    let store = ModelStore::new(&graph, &payload);
    let mut out = match case["op"].as_str().unwrap() {
        "rules" => {
            serde_json::to_value(rule_dependencies(&store, &request::<RulesRequest>(case)).unwrap())
        }
        _ => serde_json::to_value(decision_table(&store, &request::<TableRequest>(case)).unwrap()),
    }
    .unwrap();
    for finding in out["findings"].as_array_mut().unwrap() {
        let text = finding.as_object_mut().unwrap().remove("text").unwrap();
        assert!(!text.as_str().unwrap().is_empty());
    }
    out
}

#[test]
fn the_hand_written_findings() {
    let cases = fixture("hand.json");
    for case in cases.as_array().unwrap() {
        assert_eq!(
            answer(case)["findings"],
            case["findings"],
            "{}",
            case["name"]
        );
    }
}

#[test]
fn every_case_agrees_with_the_oracle() {
    let cases = fixture("cases.json");
    let cases = cases.as_array().unwrap();
    assert!(cases.len() >= 100);
    for case in cases {
        assert_eq!(answer(case), case["expected"], "{}", case["name"]);
    }
}

fn rows(store: &ModelStore<'_, Graph>, query: &str) -> BTreeSet<Vec<String>> {
    let result = run(query, store, &BTreeMap::new(), Limits::default())
        .unwrap_or_else(|e| panic!("{query}: {e:?}"));
    result
        .rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    other => panic!("not a string: {other:?}"),
                })
                .collect()
        })
        .collect()
}

#[test]
fn the_simple_findings_agree_with_the_cypher_queries() {
    let hand = fixture("hand.json");
    let cases = fixture("cases.json");
    let all = hand
        .as_array()
        .unwrap()
        .iter()
        .chain(cases.as_array().unwrap());
    let (mut pairs_seen, mut cycles_seen, mut unchecked_seen) = (0, 0, 0);
    for case in all.filter(|c| c["op"] == "rules") {
        let name = &case["name"];
        let graph = graph_of(case);
        let payload = Payload::default();
        let store = ModelStore::new(&graph, &payload);
        let report = rule_dependencies(&store, &request::<RulesRequest>(case)).unwrap();

        let triggers: BTreeSet<Vec<String>> = report
            .triggers
            .iter()
            .map(|t| vec![t.from.clone(), t.to.clone()])
            .collect();
        assert_eq!(
            triggers,
            rows(&store, "MATCH (a:rule)-[:writes]->()-[:reads]->(b:rule) RETURN DISTINCT a.id AS a, b.id AS b"),
            "{name}"
        );

        let of = |kind: &str| -> BTreeSet<Vec<String>> {
            report
                .findings
                .iter()
                .filter(|f| f.kind == kind)
                .flat_map(|f| f.elements.iter())
                .filter(|id| graph.nodes.iter().any(|n| &n.id == *id))
                .map(|id| vec![id.clone()])
                .collect()
        };
        let unchecked = rows(&store, "MATCH (a:field) WHERE EXISTS { (a)<-[:writes]-() } AND NOT EXISTS { (a)-[:reads]->() } RETURN a.id AS attribute");
        assert_eq!(of("unchecked"), unchecked, "{name}");
        unchecked_seen += unchecked.len();

        let cycle = rows(
            &store,
            "MATCH (r:rule)-[:writes|reads*2..20]->(r) RETURN DISTINCT r.id AS rule",
        );
        assert_eq!(of("cycle"), cycle, "{name}");
        cycles_seen += cycle.len();

        // Several writers (the query of the viewer's README): a parallel edge does not make a second writer.
        let several = rows(&store, "MATCH (a:field)<-[:writes]-(r:rule) WITH a, count(DISTINCT r) AS n WHERE n > 1 RETURN a.id AS attribute");
        // Conflicts: every reported pair writes one attribute twice over; a pair without condition data is always reported.
        let writers = rows(&store, "MATCH (x:rule)-[:writes]->(a)<-[:writes]-(y:rule) WHERE x.id < y.id RETURN DISTINCT a.id AS a, x.id AS x, y.id AS y");
        let reported: BTreeSet<Vec<String>> = report
            .findings
            .iter()
            .flat_map(|f| {
                f.pairs
                    .iter()
                    .map(|p| vec![f.elements[0].clone(), p[0].clone(), p[1].clone()])
            })
            .collect();
        assert!(reported.is_subset(&writers), "{name}");
        let written_twice: BTreeSet<Vec<String>> =
            writers.iter().map(|w| vec![w[0].clone()]).collect();
        assert_eq!(several, written_twice, "{name}");
        let conditioned = |rule: &str| {
            graph.edges.iter().any(|e| {
                e.target.as_deref() == Some(rule) && (e.kind == "flow" || e.kind == "negated")
            })
        };
        for w in &writers {
            if !conditioned(&w[1]) || !conditioned(&w[2]) {
                assert!(reported.contains(w), "{name}: {w:?}");
            }
        }
        pairs_seen += reported.len();
    }
    assert!(pairs_seen > 50 && cycles_seen > 50 && unchecked_seen > 10);
}

#[test]
fn a_conflict_column_has_the_shape_the_viewers_table_reads() {
    let case = &fixture("hand.json")[3];
    let table = answer(case);
    assert_eq!(
        table["columns"][3],
        json!({"id": "K4", "causes": {"C1": true, "C2": true}, "effects": {"E": "both"},
               "path": ["C1", "C2", "E", "e0", "e1"]})
    );
}
