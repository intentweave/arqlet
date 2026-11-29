//! #278: what the demand protocol costs on generated graphs (not a test; run in release, see
//! `benchmarks/results/demand-protocol-*.md`): `cargo run --release -p arqlet-query-json --example demand_bench -- 100000`.
//! For each query: the demand size and rounds with nothing loaded, and the time of the run on a source that loads on demand
//! with everything known (the check when nothing is missing) against the same query on a plain payload.
use arqlet_model::Graph;
use arqlet_query::Value;
use arqlet_query_json::run;
use arqlet_query_model::{Payload, PayloadSource};
use serde_json::json;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::time::Instant;

/// Everything known (`all`), or only what was loaded.
struct Source {
    all: bool,
    nodes: RefCell<BTreeSet<(String, String)>>,
    kinds: RefCell<BTreeSet<(String, String)>>,
}

impl PayloadSource for Source {
    fn on_demand(&self) -> bool {
        true
    }
    fn node_known(&self, id: &str, kind: &str, key: &str) -> bool {
        self.all
            || self.nodes.borrow().contains(&(id.into(), key.into()))
            || self.kinds.borrow().contains(&(kind.into(), key.into()))
    }
    fn edge_known(&self, _: &str, _: &str, _: &str) -> bool {
        self.all
    }
    fn node_property(&self, _: &str, _: &str) -> Value {
        Value::Null
    }
    fn edge_property(&self, _: &str, _: &str) -> Value {
        Value::Null
    }
    fn unknown(&self, _: &dyn Fn(&str) -> bool, _: &dyn Fn(&str) -> bool) -> usize {
        0
    }
}

fn main() {
    let n: usize = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(100_000);
    let nodes: Vec<_> = (0..n)
        .map(|i| json!({"id": format!("n{i}"), "kind": if i % 10 == 0 { "db" } else { "svc" }, "label": format!("s{i}")}))
        .collect();
    let edges: Vec<_> = (1..n)
        .map(|i| json!({"id": format!("e{i}"), "kind": "calls", "source": format!("n{}", i - 1), "target": format!("n{i}")}))
        .collect();
    let g: Graph = serde_json::from_value(json!({"nodes": nodes, "edges": edges})).unwrap();
    println!(
        "graph: {n} nodes, {} edges (generated, deterministic)",
        n - 1
    );
    let queries = [
        ("selective, by id", "MATCH (n {id: 'n5'}) RETURN n.x"),
        (
            "neighbourhood",
            "MATCH (n {id: 'n5'})-[:calls]->(m) RETURN m.x",
        ),
        (
            "kind-wide (10 % of nodes)",
            "MATCH (n:db) WHERE n.x > 1 RETURN count(*)",
        ),
        ("whole graph", "MATCH (n) RETURN count(n.x)"),
    ];
    for (name, query) in queries {
        let source = Source {
            all: false,
            nodes: Default::default(),
            kinds: Default::default(),
        };
        let started = Instant::now();
        let mut rounds = 0;
        let mut size = json!(null);
        let mut shape = String::new();
        let mut first = None;
        let answer = loop {
            let answer = run(&g, &source, &json!({"query": query, "round": rounds}))
                .unwrap()
                .answer;
            first.get_or_insert(started.elapsed());
            let Some(demand) = answer.get("demand") else {
                if rounds == 0 {
                    size = answer["demandSize"].clone();
                    shape = if answer["ok"] == true {
                        "nothing to load"
                    } else {
                        "refused"
                    }
                    .into();
                }
                break answer;
            };
            if rounds == 0 {
                size = answer["demandSize"].clone();
                shape = demand["columns"].to_string().chars().take(70).collect();
            }
            rounds += 1;
            for c in demand["columns"].as_array().unwrap() {
                let key = c["key"].as_str().unwrap().to_string();
                for id in c
                    .get("ids")
                    .and_then(|i| i.as_array())
                    .into_iter()
                    .flatten()
                {
                    source
                        .nodes
                        .borrow_mut()
                        .insert((id.as_str().unwrap().into(), key.clone()));
                }
                for kind in c
                    .get("kinds")
                    .and_then(|i| i.as_array())
                    .into_iter()
                    .flatten()
                {
                    source
                        .kinds
                        .borrow_mut()
                        .insert((kind.as_str().unwrap().into(), key.clone()));
                }
            }
        };
        let first = first.unwrap();
        let _ = answer;
        let demanded = shape;
        // The same, loaded: what the check costs when nothing is missing.
        let known = Source {
            all: true,
            nodes: Default::default(),
            kinds: Default::default(),
        };
        let (mut watched, mut plain) = (f64::MAX, f64::MAX);
        for _ in 0..5 {
            let t = Instant::now();
            run(&g, &known, &json!({"query": query})).unwrap();
            watched = watched.min(t.elapsed().as_secs_f64() * 1e3);
            let t = Instant::now();
            run(&g, &Payload::default(), &json!({"query": query})).unwrap();
            plain = plain.min(t.elapsed().as_secs_f64() * 1e3);
        }
        println!(
            "{name}: demand size {size}, rounds {rounds}, first answer {:.1} ms, {demanded}; nothing missing: watched {watched:.1} ms, plain {plain:.1} ms",
            first.as_secs_f64() * 1e3
        );
    }
}
