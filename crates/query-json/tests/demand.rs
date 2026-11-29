//! #278: the demand protocol over the fixtures of `examples/cypher/`. Every supported case runs on a payload source that
//! starts with nothing loaded and loads, round by round, exactly what the answers demand; the final answer must be the one
//! the same query gives with every property loaded up front. Cases that read no property demand nothing.
use arqlet_model::Graph;
use arqlet_query::Value;
use arqlet_query_json::run;
use arqlet_query_model::{Payload, PayloadSource};
use serde_json::json;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

fn fixture(path: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/cypher")
        .join(path);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
}

/// The payload as a host that loads on demand holds it: the values are there (the test's stand-in for the database), what is
/// *known* is only what was loaded.
struct Stepped {
    all: Payload,
    nodes: RefCell<BTreeSet<(String, String)>>,
    edges: RefCell<BTreeSet<(String, String)>>,
    rows: RefCell<BTreeSet<String>>,
}

impl PayloadSource for Stepped {
    fn on_demand(&self) -> bool {
        true
    }
    fn node_known(&self, id: &str, _: &str, key: &str) -> bool {
        self.rows.borrow().contains(id) || self.nodes.borrow().contains(&(id.into(), key.into()))
    }
    fn edge_known(&self, id: &str, _: &str, key: &str) -> bool {
        self.rows.borrow().contains(id) || self.edges.borrow().contains(&(id.into(), key.into()))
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

impl Stepped {
    fn serve(&self, g: &Graph, demand: &serde_json::Value) {
        for c in demand["columns"].as_array().unwrap() {
            let key = c["key"].as_str().unwrap().to_string();
            let nodes = c["on"] == "nodes";
            let wanted = |id: &str, kind: &str| {
                if let Some(ids) = c.get("ids") {
                    ids.as_array().unwrap().iter().any(|i| i == id)
                } else if let Some(kinds) = c.get("kinds") {
                    kinds.as_array().unwrap().iter().any(|k| k == kind)
                } else {
                    true
                }
            };
            if nodes {
                for n in &g.nodes {
                    if wanted(&n.id, &n.kind) {
                        self.nodes.borrow_mut().insert((n.id.clone(), key.clone()));
                    }
                }
            } else {
                for e in &g.edges {
                    if wanted(&e.id, &e.kind) {
                        self.edges.borrow_mut().insert((e.id.clone(), key.clone()));
                    }
                }
            }
        }
        for part in ["nodes", "edges"] {
            for id in demand["rows"][part].as_array().unwrap() {
                self.rows.borrow_mut().insert(id.as_str().unwrap().into());
            }
        }
    }
}

fn run_stepped(g: &Graph, all: &Payload, request: serde_json::Value) -> (serde_json::Value, usize) {
    let source = Stepped {
        all: all.clone(),
        nodes: Default::default(),
        edges: Default::default(),
        rows: Default::default(),
    };
    let mut request = request;
    for round in 0..6 {
        let answer = run(g, &source, &request).unwrap().answer;
        match answer.get("demand") {
            Some(demand) => {
                assert_eq!(demand["round"], round + 1, "{answer}");
                source.serve(g, demand);
                request["round"] = demand["round"].clone();
            }
            None => return (answer, round as usize),
        }
    }
    panic!("no answer after 6 rounds: {request}");
}

#[test]
fn every_supported_case_gives_the_same_answer_when_its_properties_arrive_in_steps() {
    let (mut compared, mut demanded) = (0, 0);
    for line in fixture("cases.jsonl").lines() {
        let case: serde_json::Value = serde_json::from_str(line).unwrap();
        if case["status"] != "supported" {
            continue;
        }
        let (id, query) = (
            case["id"].as_str().unwrap(),
            case["query"].as_str().unwrap(),
        );
        let g: Graph = serde_json::from_str(&fixture(&format!(
            "graphs/{}.json",
            case["graph"].as_str().unwrap()
        )))
        .unwrap();
        let all = case["payload"]
            .as_str()
            .map(|name| {
                let json: serde_json::Value =
                    serde_json::from_str(&fixture(&format!("payloads/{name}.json"))).unwrap();
                Payload::from_json(&json).unwrap()
            })
            .unwrap_or_default();
        let request = json!({"query": query});
        let Ok(want) = run(&g, &all, &request) else {
            continue; // an error of the query itself (a limit, a type): not what is compared here
        };
        let (got, rounds) = run_stepped(&g, &all, request);
        assert_eq!(got, want.answer, "{id}: {query}");
        compared += 1;
        if rounds > 0 {
            demanded += 1;
        }
    }
    assert!(compared >= 90, "only {compared} cases compared");
    assert!(demanded >= 20, "only {demanded} cases demanded something");
}

#[test]
fn a_source_that_does_not_load_on_demand_is_never_asked() {
    let g: Graph = serde_json::from_str(&fixture("graphs/small.json")).unwrap();
    let answer = run(
        &g,
        &Payload::default(),
        &json!({"query": "MATCH (n) RETURN n.nothing"}),
    )
    .unwrap()
    .answer;
    assert_eq!(answer["ok"], true);
}
