//! Golden answers of the `neighbourhood` and `subtree` scopes (provisional): every round of the demand protocol and the final answer
//! of a set of scopes, recorded on `origin/main` before the scopes went through the resolver of ADR 0050, and compared byte for byte
//! (as JSON values) with what the engine answers now. Record again with `ARQLET_RECORD_GOLDEN=1` (only to follow a change that is
//! meant to alter these answers).
use serde_json::{json, Value};

const GOLDEN: &str = "tests/scope_golden.json";

fn call(request: Value) -> Value {
    serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap()
}

fn node(id: &str, kind: &str, parent: Option<&str>) -> Value {
    let mut n = json!({"id": id, "kind": kind, "label": id});
    if let Some(p) = parent {
        n["parentId"] = json!(p);
    }
    n
}

fn edge(id: &str, kind: &str, s: &str, t: Option<&str>) -> Value {
    let mut e = json!({"id": id, "kind": kind, "source": s});
    if let Some(t) = t {
        e["target"] = json!(t);
    }
    e
}

/// A hub with neighbours, a parallel edge, a self-loop, cycles, a container with children, an edge to an id the store lacks and an
/// edge without a target.
fn graph() -> Value {
    json!({
        "nodes": [
            node("m", "mod", None), node("a", "fn", Some("m")), node("b", "fn", Some("m")), node("c", "fn", Some("m")),
            node("hub", "svc", None), node("n1", "svc", None), node("n2", "svc", None), node("n3", "fn", None),
            node("n4", "fn", None), node("n5", "fn", None), node("n6", "fn", None),
            node("z1", "fn", None), node("z2", "fn", None), node("z3", "fn", None), node("far", "fn", None),
        ],
        "edges": [
            edge("h1", "calls", "hub", Some("n1")), edge("h2", "calls", "hub", Some("n2")),
            edge("h3", "calls", "hub", Some("n3")), edge("h4", "uses", "hub", Some("n4")),
            edge("h5", "calls", "hub", Some("n5")), edge("h6", "calls", "hub", Some("n6")),
            edge("p1", "calls", "n1", Some("hub")), edge("p2", "calls", "n1", Some("hub")),
            edge("n3z1", "calls", "n3", Some("z1")), edge("n3z2", "calls", "n3", Some("z2")),
            edge("n3z3", "calls", "n3", Some("z3")), edge("z1n3", "calls", "z1", Some("n3")),
            edge("n5z1", "calls", "n5", Some("z1")), edge("n2z2", "calls", "n2", Some("z2")),
            edge("n6n6", "calls", "n6", Some("n6")), edge("z3far", "calls", "z3", Some("far")),
            edge("ab", "calls", "a", Some("b")), edge("bc", "calls", "b", Some("c")),
            edge("ca", "calls", "c", Some("a")), edge("ahub", "owns", "a", Some("hub")),
            edge("bghost", "calls", "b", Some("nowhere")), edge("copen", "calls", "c", None),
        ]
    })
}

/// Every answer of the rounds of one scope (the demands, then the final answer or the refusal).
fn rounds(scope: &Value, max_demand: Option<u64>) -> Vec<Value> {
    let g = graph();
    let mut answers = Vec::new();
    let mut blocks: Vec<Value> = Vec::new();
    for round in 0..30 {
        let mut request = json!({"op": "openScope", "scope": scope, "revision": 7, "blocks": blocks, "round": round});
        if let Some(m) = max_demand {
            request["maxDemand"] = json!(m);
        }
        let answer = call(request);
        let demand = answer["error"] == "demand";
        answers.push(answer.clone());
        if !demand {
            return answers;
        }
        let loaded = call(
            json!({"op": "referenceBlocks", "graph": g, "revision": 7, "demands": answer["demand"]["blocks"]}),
        );
        answers.push(loaded.clone());
        blocks.extend(loaded["blocks"].as_array().unwrap().clone());
    }
    panic!("the demand never ended");
}

fn scenarios() -> Vec<(&'static str, Value, Option<u64>)> {
    let nb = |anchors: Value, hops: u64, extra: Value| {
        let mut s = json!({"kind": "neighbourhood", "anchors": anchors, "hops": hops});
        for (k, v) in extra.as_object().unwrap() {
            s[k] = v.clone();
        }
        s
    };
    vec![
        ("hub both 2", nb(json!(["hub"]), 2, json!({})), None),
        (
            "hub edge types",
            nb(json!(["hub"]), 2, json!({"edgeTypes": ["calls"]})),
            None,
        ),
        (
            "hub in",
            nb(json!(["hub"]), 2, json!({"direction": "in"})),
            None,
        ),
        (
            "n3 out",
            nb(json!(["n3"]), 3, json!({"direction": "out"})),
            None,
        ),
        ("cycle and unresolved", nb(json!(["a"]), 2, json!({})), None),
        (
            "self-loop, parallel, two anchors",
            nb(json!(["n6", "n1"]), 1, json!({})),
            None,
        ),
        (
            "hub cut by maxDemand",
            nb(json!(["hub"]), 2, json!({})),
            Some(3),
        ),
        ("subtree", json!({"kind": "subtree", "root": "m"}), None),
        (
            "subtree depth 1",
            json!({"kind": "subtree", "root": "m", "depth": 1}),
            None,
        ),
        (
            "subtree depth 0",
            json!({"kind": "subtree", "root": "m", "depth": 0}),
            None,
        ),
        (
            "subtree cut by maxDemand",
            json!({"kind": "subtree", "root": "m"}),
            Some(1),
        ),
        ("unknown anchor", nb(json!(["nobody"]), 1, json!({})), None),
    ]
}

#[test]
fn the_neighbourhood_and_subtree_scopes_answer_as_recorded() {
    let now: Vec<Value> = scenarios()
        .into_iter()
        .map(|(name, scope, max)| json!({"name": name, "answers": rounds(&scope, max)}))
        .collect();
    let path = format!("{}/{GOLDEN}", env!("CARGO_MANIFEST_DIR"));
    if std::env::var_os("ARQLET_RECORD_GOLDEN").is_some() {
        std::fs::write(&path, serde_json::to_string_pretty(&now).unwrap() + "\n").unwrap();
        return;
    }
    let recorded: Vec<Value> =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(recorded.len(), now.len());
    for (r, n) in recorded.iter().zip(&now) {
        assert_eq!(r["name"], n["name"]);
        assert_eq!(r, n, "scope {}", r["name"]);
    }
}
