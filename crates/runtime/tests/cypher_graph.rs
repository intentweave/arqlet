//! #988 (provisional): the operation `cypherGraph`, Cypher `CREATE` patterns as a graph literal. A translator, not a write:
//! it reads text and answers the import graph (`graph`, `edgeLabels`, `content`); nothing runs against a session. Written
//! before the code: requests and expected answers through `dispatch`, each construct and each refusal with its position.
#![cfg(feature = "query")]
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn translate(text: &str) -> Value {
    call(json!({"op": "cypherGraph", "text": text}))
}

/// The refusal: its message names `what`, and it points at `at` (the 1-based line and column).
fn refused(text: &str, what: &str, at: (u64, u64)) {
    let a = translate(text);
    assert_eq!(a["ok"], false, "{text}: {a}");
    let error = a["error"].as_str().unwrap();
    assert!(error.contains(what), "{text}: {error} should name {what}");
    assert_eq!(
        (a["line"].as_u64(), a["column"].as_u64()),
        (Some(at.0), Some(at.1)),
        "{text}: {a}"
    );
}

const ISSUE: &str = r#"CREATE (a:Service {id: "a", name: "Orders"})-[:CALLS {label: "sync"}]->(b:Service {id: "b"}),
       (g:Group {id: "g", name: "Backend"})-[:CONTAINS]->(a)"#;

#[test]
fn the_example_of_the_issue() {
    let a = translate(ISSUE);
    assert_eq!(a["ok"], true, "{a}");
    assert_eq!(
        a["graph"],
        json!({"nodes": [
            {"id": "a", "kind": "Service", "label": "Orders", "parentId": "g"},
            {"id": "b", "kind": "Service", "label": "b"},
            {"id": "g", "kind": "Group", "label": "Backend"}],
        "edges": [{"id": "a>b", "kind": "CALLS", "source": "a", "target": "b"}]})
    );
    assert_eq!(a["edgeLabels"], json!({"a>b": "sync"}));
    assert!(a.get("content").is_none(), "{a}");
}

#[test]
fn ids_variables_and_generated_ids() {
    // id property, else the variable, else n1, n2, ... in the order of the text; no label means kind "node"
    let a = translate(r#"CREATE (x {id: "one"}), (y), (), ({name: "Anon"}), (:T)"#);
    let ids: Vec<&str> = a["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["one", "y", "n1", "n2", "n3"]);
    assert_eq!(a["graph"]["nodes"][0]["kind"], "node");
    assert_eq!(a["graph"]["nodes"][3]["label"], "Anon");
    assert_eq!(a["graph"]["nodes"][4]["kind"], "T");
    // stable over the text
    assert_eq!(
        a,
        translate(r#"CREATE (x {id: "one"}), (y), (), ({name: "Anon"}), (:T)"#)
    );
    // an integer id is its text
    assert_eq!(
        translate("CREATE ({id: 7})")["graph"]["nodes"][0]["id"],
        "7"
    );
}

#[test]
fn labels_and_payload() {
    let a = translate(
        r#"CREATE (a:Svc:Extra {id: "a", name: "N", label: "L", n: 3, f: 1.5, ok: true, z: null, tags: ["x", 2], m: {k: -1}})"#,
    );
    assert_eq!(a["ok"], true, "{a}");
    let node = &a["graph"]["nodes"][0];
    assert_eq!(
        (node["kind"].as_str(), node["label"].as_str()),
        (Some("Svc"), Some("L"))
    );
    // `label` wins over `name`; the unused one and every other property are payload, and so are further labels
    assert_eq!(
        a["content"]["nodes"]["a"],
        json!({"name": "N", "n": 3, "f": 1.5, "ok": true, "z": null, "tags": ["x", 2], "m": {"k": -1}, "labels": ["Svc", "Extra"]})
    );
}

#[test]
fn relationships_directions_parallel_edges_and_self_loops() {
    let a = translate(
        r#"CREATE (a)-[:T {since: 1}]->(b), (b)<-[:U]-(a), (a)-[:T]->(b), (c)-[:LOOP {id: "me", label: "again"}]->(c)"#,
    );
    assert_eq!(a["ok"], true, "{a}");
    assert_eq!(
        a["graph"]["edges"],
        json!([
            {"id": "a>b", "kind": "T", "source": "a", "target": "b"},
            {"id": "a>b#2", "kind": "U", "source": "a", "target": "b"},
            {"id": "a>b#3", "kind": "T", "source": "a", "target": "b"},
            {"id": "me", "kind": "LOOP", "source": "c", "target": "c"}])
    );
    assert_eq!(a["edgeLabels"], json!({"me": "again"}));
    assert_eq!(a["content"]["edges"], json!({"a>b": {"since": 1}}));
    // a chain of one pattern, a variable bound once and used again
    let chain = translate("CREATE (a)-[:T]->(b)-[:T]->(c), (c)-[:T]->(a)");
    assert_eq!(chain["graph"]["nodes"].as_array().unwrap().len(), 3);
    assert_eq!(chain["graph"]["edges"].as_array().unwrap().len(), 3);
}

#[test]
fn containment_and_its_configurable_type() {
    let a = translate("CREATE (g)-[:CONTAINS]->(a), (g)-[:CONTAINS]->(b), (h)-[:CONTAINS]->(g)");
    assert_eq!(a["graph"]["edges"], json!([]));
    let by_id = |n: &str| {
        a["graph"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == n)
            .unwrap()
            .clone()
    };
    assert_eq!(
        (
            by_id("a")["parentId"].clone(),
            by_id("g")["parentId"].clone()
        ),
        (json!("g"), json!("h"))
    );
    assert!(by_id("h").get("parentId").is_none());
    // another type name: CONTAINS then is an ordinary edge
    let b = call(
        json!({"op": "cypherGraph", "text": "CREATE (g)-[:HAS]->(a), (g)-[:CONTAINS]->(a)", "containment": "HAS"}),
    );
    assert_eq!(
        b["graph"]["edges"],
        json!([{"id": "g>a", "kind": "CONTAINS", "source": "g", "target": "a"}])
    );
    assert_eq!(b["graph"]["nodes"][1]["parentId"], "g");
}

#[test]
fn the_same_graph_as_text_and_as_json_gives_the_same_import_answer() {
    let from_text = translate(ISSUE);
    let as_json = json!({"nodes": [
        {"id": "a", "kind": "Service", "label": "Orders", "parentId": "g"},
        {"id": "b", "kind": "Service", "label": "b"},
        {"id": "g", "kind": "Group", "label": "Backend"}],
        "edges": [{"id": "a>b", "kind": "CALLS", "source": "a", "target": "b"}]});
    let import = |graph: Value| {
        let mut a = call(json!({"op": "import", "graph": graph, "limit": 1000, "scene": true}));
        assert_eq!(a["ok"], true, "{a}");
        a.as_object_mut().unwrap().remove("timings");
        a
    };
    assert_eq!(import(from_text["graph"].clone()), import(as_json));
}

#[test]
fn refusals_name_the_construct_and_its_position() {
    refused("MATCH (a) CREATE (b)", "MATCH", (1, 1));
    refused("CREATE (a)\nMERGE (b)", "MERGE", (2, 1));
    refused("CREATE (a) SET a.x = 1", "SET", (1, 12));
    refused("CREATE (a) DELETE a", "DELETE", (1, 12));
    refused("CREATE (a) REMOVE a.x", "REMOVE", (1, 12));
    refused("CREATE (a) RETURN a", "RETURN", (1, 12));
    refused("CREATE (a {x: $p})", "literal", (1, 15));
    refused("CREATE (a {x: 1 + 2})", "literal", (1, 15));
    refused("CREATE (a {x: f(1)})", "literal", (1, 15));
    refused("CREATE (a {x: b.y})", "literal", (1, 15));
    refused("CREATE (a)-[:T*2]->(b)", "variable-length", (1, 11));
    refused("CREATE (a)-[:T]-(b)", "direction", (1, 11));
    refused("CREATE (a)-[]->(b)", "type", (1, 11));
    refused("CREATE (a)-[:T|U]->(b)", "type", (1, 11));
    refused("CREATE (a {id: [1]})", "id", (1, 16));
    refused(
        "CREATE (a {id: 'x'}), (b {id: 'x', name: 'other'})",
        "x",
        (1, 23),
    );
    refused("CREATE (a:T {id: 'x'}), (:U {id: 'x'})", "x", (1, 25));
    refused("CREATE (a:T), (a:U)", "a", (1, 15));
    refused(
        "CREATE (g)-[:CONTAINS]->(a), (h)-[:CONTAINS]->(a)",
        "a",
        (1, 33),
    );
    refused(
        "CREATE (a)-[:CONTAINS]->(b), (b)-[:CONTAINS]->(a)",
        "a",
        (1, 33),
    );
    refused("CREATE (a)-[:CONTAINS]->(a)", "a", (1, 11));
    refused("CREATE (a)-[:CONTAINS {x: 1}]->(b)", "properties", (1, 11));
    refused("CREATE (a", "syntax", (1, 10));
    refused("", "CREATE", (1, 1));
}

#[test]
fn the_cycle_names_its_nodes_and_the_second_container_names_both() {
    let a = translate("CREATE (a)-[:CONTAINS]->(b), (b)-[:CONTAINS]->(c), (c)-[:CONTAINS]->(a)");
    let e = a["error"].as_str().unwrap();
    assert!(
        e.contains("cycle")
            && ["a", "b", "c"]
                .iter()
                .all(|n| e.contains(&format!("`{n}`"))),
        "{e}"
    );
    let a = translate("CREATE (g)-[:CONTAINS]->(a), (h)-[:CONTAINS]->(a)");
    let e = a["error"].as_str().unwrap();
    assert!(
        e.contains("`a`") && e.contains("`g`") && e.contains("`h`"),
        "{e}"
    );
}
