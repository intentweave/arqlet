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

/// The answer after loading what the demands name, with the rounds it took; or the error the query ends with.
fn run_stepped(
    g: &Graph,
    all: &Payload,
    request: serde_json::Value,
) -> (Result<serde_json::Value, String>, usize) {
    let source = Stepped {
        all: all.clone(),
        nodes: Default::default(),
        edges: Default::default(),
        rows: Default::default(),
    };
    let mut request = request;
    for round in 0..6 {
        let answer = match run(g, &source, &request) {
            Ok(outcome) => outcome.answer,
            Err(error) => return (Err(error), round as usize),
        };
        match answer.get("demand") {
            Some(demand) => {
                assert_eq!(demand["round"], round + 1, "{answer}");
                source.serve(g, demand);
                request["round"] = demand["round"].clone();
            }
            None => return (Ok(answer), round as usize),
        }
    }
    panic!("no answer after 6 rounds: {request}");
}

#[test]
fn every_supported_case_gives_the_same_answer_when_its_properties_arrive_in_steps() {
    let (mut compared, mut demanded, mut errors) = (0, 0, 0);
    // The supported cases, and for every graph with a payload one more query that ends in an error only once the value is
    // loaded (`K / 0` on the nodes that have the key `K`): the stepped run must end in the same error.
    let mut cases: Vec<serde_json::Value> = Vec::new();
    let mut made = BTreeSet::new();
    for line in fixture("cases.jsonl").lines() {
        let case: serde_json::Value = serde_json::from_str(line).unwrap();
        if case["status"] != "supported" {
            continue;
        }
        if let Some(name) = case["payload"].as_str() {
            if made.insert((case["graph"].to_string(), name.to_string())) {
                let json: serde_json::Value =
                    serde_json::from_str(&fixture(&format!("payloads/{name}.json"))).unwrap();
                let key = json["nodes"].as_object().and_then(|n| {
                    n.values()
                        .find_map(|p| p.as_object()?.keys().next().cloned())
                });
                if let Some(key) = key {
                    let mut error = case.clone();
                    error["id"] = json!(format!("{}-error", case["id"].as_str().unwrap()));
                    error["query"] = json!(format!(
                        "MATCH (n) WHERE n.`{key}` IS NOT NULL RETURN n.`{key}` / 0"
                    ));
                    cases.push(error);
                }
            }
        }
        cases.push(case);
    }
    for case in cases {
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
        let want = run(&g, &all, &request).map(|o| o.answer);
        let (got, rounds) = run_stepped(&g, &all, request);
        // The same answer, or the same error after loading (a query that fails on the values it reads fails the same way).
        assert_eq!(got, want, "{id}: {query}");
        if want.is_err() {
            errors += 1;
        }
        compared += 1;
        if rounds > 0 {
            demanded += 1;
        }
    }
    assert!(compared >= 143, "only {compared} cases compared");
    assert!(demanded >= 20, "only {demanded} cases demanded something");
    assert!(errors >= 1, "no case ends in an error");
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

/// A generated graph of `n` nodes of kind `svc` (and one `other`), as the model reads it.
fn big(n: usize) -> Graph {
    let nodes: Vec<serde_json::Value> = (0..n)
        .map(|i| json!({"id": format!("n{i}"), "kind": "svc", "label": format!("s{i}")}))
        .chain([json!({"id": "o", "kind": "other", "label": "o"})])
        .collect();
    let edges: Vec<serde_json::Value> = (1..n)
        .map(|i| json!({"id": format!("e{i}"), "kind": "calls", "source": format!("n{}", i - 1), "target": format!("n{i}")}))
        .collect();
    serde_json::from_value(json!({"nodes": nodes, "edges": edges})).unwrap()
}

#[test]
fn a_selective_query_on_a_large_graph_demands_only_what_it_reaches() {
    let g = big(150_000);
    let source = Stepped {
        all: Payload::default(),
        nodes: Default::default(),
        edges: Default::default(),
        rows: Default::default(),
    };
    // One node by id: one cell, however large the graph (and under the default limit).
    let a = run(
        &g,
        &source,
        &json!({"query": "MATCH (n {id: 'n5'}) RETURN n.x"}),
    )
    .unwrap()
    .answer;
    assert_eq!(
        a["demand"]["columns"],
        json!([{"on": "nodes", "key": "x", "ids": ["n5"]}])
    );
    assert_eq!(a["demandSize"], 1);
    // A neighbourhood: the few nodes it reaches.
    let a = run(
        &g,
        &source,
        &json!({"query": "MATCH (n {id: 'n5'})-[:calls]->(m) RETURN m.x, m.y"}),
    )
    .unwrap()
    .answer;
    assert_eq!(a["demandSize"], 2);
    // A whole kind that is larger than the default limit: refused with its size, never pulled by accident.
    let a = run(&g, &source, &json!({"query": "MATCH (n:svc) RETURN n.x"}))
        .unwrap()
        .answer;
    assert_eq!(a["demandSize"], 150_000);
    assert!(a.get("demand").is_none(), "{a}");
    // Raised per request: one column, named by its kind.
    let a = run(
        &g,
        &source,
        &json!({"query": "MATCH (n:svc) RETURN n.x", "maxDemand": 200_000}),
    )
    .unwrap()
    .answer;
    assert_eq!(
        a["demand"]["columns"],
        json!([{"on": "nodes", "key": "x", "kinds": ["svc"]}])
    );
    // Under the limit a kind-wide query is one column too, not 100k ids.
    let g = big(50_000);
    let a = run(&g, &source, &json!({"query": "MATCH (n:svc) RETURN n.x"}))
        .unwrap()
        .answer;
    assert_eq!(
        a["demand"]["columns"],
        json!([{"on": "nodes", "key": "x", "kinds": ["svc"]}])
    );
    assert_eq!(a["demandSize"], 50_000);
}

#[test]
fn extras_never_push_a_small_demand_over_the_limit() {
    let g = big(100);
    let source = Stepped {
        all: Payload::default(),
        nodes: Default::default(),
        edges: Default::default(),
        rows: Default::default(),
    };
    // One node by id on a graph of 101 nodes: its one cell, though `x` is missing everywhere, and a limit of 1 is enough.
    let a = run(
        &g,
        &source,
        &json!({"query": "MATCH (n {id: 'n5'}) RETURN n.x", "maxDemand": 1}),
    )
    .unwrap()
    .answer;
    assert_eq!(
        a["demand"]["columns"],
        json!([{"on": "nodes", "key": "x", "ids": ["n5"]}]),
        "{a}"
    );
    // The run reads `a` of the 100 `svc` nodes; `b` is named but not reached: asked for only where it fits.
    let q = json!({"query": "MATCH (n:svc) WHERE n.a = 1 RETURN n.b", "maxDemand": 100});
    let a = run(&g, &source, &q).unwrap().answer;
    assert_eq!(a["demandSize"], 100, "{a}");
    assert_eq!(a["demand"]["columns"].as_array().unwrap().len(), 1);
    let a = run(
        &g,
        &source,
        &json!({"query": "MATCH (n:svc) WHERE n.a = 1 RETURN n.b", "maxDemand": 200}),
    )
    .unwrap()
    .answer;
    assert_eq!(a["demand"]["columns"].as_array().unwrap().len(), 2, "{a}");
}

/// #313: a property read inside `EXISTS` or a pattern predicate raises the same demand as the same read in an equivalent
/// `OPTIONAL MATCH`, and the stepped run ends in the answer the all-loaded run gives.
#[test]
fn a_property_read_inside_exists_demands_what_an_optional_match_would() {
    let g: Graph = serde_json::from_str(&fixture("graphs/spike.json")).unwrap();
    let all: Payload =
        Payload::from_json(&serde_json::from_str(&fixture("payloads/spike.json")).unwrap())
            .unwrap();
    let pairs = [
        (
            "MATCH (n:Person) WHERE EXISTS { MATCH (n)-[:KNOWS]->(m) WHERE m.age > 35 } RETURN n.id AS i",
            "MATCH (n:Person) OPTIONAL MATCH (n)-[:KNOWS]->(m) WHERE m.age > 35 WITH n, count(m) AS k WHERE k > 0 RETURN n.id AS i",
        ),
        (
            "MATCH (n:Person) WHERE NOT (n)-[:KNOWS {since: 2020}]->(:Person {name: 'Bob'}) RETURN n.id AS i",
            "MATCH (n:Person) OPTIONAL MATCH (n)-[:KNOWS {since: 2020}]->(m:Person {name: 'Bob'}) WITH n, count(m) AS k WHERE k = 0 RETURN n.id AS i",
        ),
        (
            "MATCH (n:Person) WHERE EXISTS { MATCH (n)-[:KNOWS]->(m) WHERE EXISTS { (m)-[:KNOWS]->(k) WHERE k.age > 35 } } RETURN n.id AS i",
            "MATCH (n:Person) OPTIONAL MATCH (n)-[:KNOWS]->(m) OPTIONAL MATCH (m)-[:KNOWS]->(k) WHERE k.age > 35 WITH n, count(k) AS c WHERE c > 0 RETURN n.id AS i",
        ),
    ];
    let source = || Stepped {
        all: all.clone(),
        nodes: Default::default(),
        edges: Default::default(),
        rows: Default::default(),
    };
    for (exists, optional) in pairs {
        let first = |q: &str| {
            let a = run(&g, &source(), &json!({"query": q})).unwrap().answer;
            assert_eq!(a["ok"], json!(false), "{q}: {a}");
            a["demand"]["columns"].clone()
        };
        let (mut e, mut o) = (first(exists), first(optional));
        let sorted = |v: &mut serde_json::Value| {
            let mut items = v.as_array().unwrap().clone();
            items.sort_by_key(|c| c.to_string());
            *v = json!(items);
        };
        sorted(&mut e);
        sorted(&mut o);
        assert_eq!(e, o, "{exists}");
        assert!(!e.as_array().unwrap().is_empty(), "{exists}");
        let done = |q: &str| run_stepped(&g, &all, json!({"query": q})).0.unwrap();
        let (a, b) = (done(exists), done(optional));
        assert_eq!(a["rows"], b["rows"], "{exists}");
        let direct = run(&g, &all, &json!({"query": exists})).unwrap().answer;
        assert_eq!(direct["rows"], a["rows"], "{exists}");
    }
}
