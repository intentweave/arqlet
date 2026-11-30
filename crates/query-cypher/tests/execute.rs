//! The executable cases of `examples/cypher/` against the engine (ADR 0021, stages M2 to M4).
//!
//! Every case with status `supported` is lowered and run over a store built from the same graph and payload files the
//! Python oracle read, and its rows are compared with the oracle's. A case the engine says it has not built yet is
//! *pending*; a case that gets a wrong answer, or any other error, is a failure. `MIN_PASSING` is a ratchet: it goes up
//! with each stage and never down, so that a regression in a case that used to pass is seen.
use arqlet_query::{Direction, EdgeId, EdgeRef, ErrorClass, GraphStore, Limits, NodeId, Value};
use arqlet_query_cypher::run;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

/// How many of the supported cases pass today. Raised by every stage that makes more of them pass.
const MIN_PASSING: usize = 92;

fn fixture(path: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/cypher")
        .join(path);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
}

fn json_value(v: &serde_json::Value) -> Value {
    match v {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(b) => Value::Bool(*b),
        serde_json::Value::Number(n) => n
            .as_i64()
            .map_or_else(|| Value::Float(n.as_f64().unwrap_or(f64::NAN)), Value::Int),
        serde_json::Value::String(s) => Value::String(s.clone()),
        serde_json::Value::Array(items) => Value::List(items.iter().map(json_value).collect()),
        serde_json::Value::Object(entries) => Value::Map(
            entries
                .iter()
                .map(|(k, v)| (k.clone(), json_value(v)))
                .collect(),
        ),
    }
}

/// A store over the fixture files: the virtual properties of the model plus the payload table (ADR 0021, M0).
struct JsonStore {
    labels: Vec<String>,
    props: Vec<BTreeMap<String, Value>>,
    /// Resolved edges only: source, target, type, properties. An edge whose end is not a node is left out.
    edges: Vec<(u32, u32, String, BTreeMap<String, Value>)>,
}

impl JsonStore {
    fn load(graph: &str, payload: Option<&str>) -> JsonStore {
        let g: serde_json::Value =
            serde_json::from_str(&fixture(&format!("graphs/{graph}.json"))).unwrap();
        let extra: serde_json::Value = match payload {
            Some(p) => serde_json::from_str(&fixture(&format!("payloads/{p}.json"))).unwrap(),
            None => serde_json::json!({"nodes": {}, "edges": {}}),
        };
        let mut store = JsonStore {
            labels: vec![],
            props: vec![],
            edges: vec![],
        };
        let mut index: BTreeMap<String, u32> = BTreeMap::new();
        for n in g["nodes"].as_array().unwrap() {
            let id = n["id"].as_str().unwrap();
            let mut props = BTreeMap::new();
            props.insert("id".to_string(), Value::String(id.to_string()));
            props.insert("kind".to_string(), json_value(&n["kind"]));
            props.insert("label".to_string(), json_value(&n["label"]));
            if let Some(parent) = n["parentId"].as_str() {
                props.insert("parentId".to_string(), Value::String(parent.to_string()));
            }
            if let Some(map) = extra["nodes"].get(id).and_then(|m| m.as_object()) {
                for (k, v) in map {
                    props.insert(k.clone(), json_value(v));
                }
            }
            index.insert(id.to_string(), store.labels.len() as u32);
            store.labels.push(n["kind"].as_str().unwrap().to_string());
            store.props.push(props);
        }
        for e in g["edges"].as_array().into_iter().flatten() {
            let end = |k: &str| e[k].as_str().and_then(|id| index.get(id)).copied();
            let (Some(source), Some(target)) = (end("source"), end("target")) else {
                continue; // unresolved: not in the store
            };
            let id = e["id"].as_str().unwrap();
            let mut props = BTreeMap::new();
            props.insert("id".to_string(), Value::String(id.to_string()));
            props.insert("kind".to_string(), json_value(&e["kind"]));
            if let Some(w) = e.get("weight") {
                props.insert("weight".to_string(), json_value(w));
            }
            if let Some(map) = extra["edges"].get(id).and_then(|m| m.as_object()) {
                for (k, v) in map {
                    props.insert(k.clone(), json_value(v));
                }
            }
            let kind = e["kind"].as_str().unwrap().to_string();
            store.edges.push((source, target, kind, props));
        }
        store
    }
}

impl GraphStore for JsonStore {
    fn node_count(&self) -> usize {
        self.labels.len()
    }
    fn node_label(&self, node: NodeId) -> &str {
        &self.labels[node.0 as usize]
    }
    fn node_property(&self, node: NodeId, key: &str) -> Value {
        self.props[node.0 as usize]
            .get(key)
            .cloned()
            .unwrap_or(Value::Null)
    }
    fn edge_count(&self) -> usize {
        self.edges.len()
    }
    fn edge_type(&self, edge: EdgeId) -> &str {
        &self.edges[edge.0 as usize].2
    }
    fn edge_property(&self, edge: EdgeId, key: &str) -> Value {
        self.edges[edge.0 as usize]
            .3
            .get(key)
            .cloned()
            .unwrap_or(Value::Null)
    }
    fn edges_of(&self, node: NodeId, direction: Direction) -> Vec<EdgeRef> {
        let mut out = Vec::new();
        for (i, (source, target, _, _)) in self.edges.iter().enumerate() {
            let (outgoing, incoming) = (*source == node.0, *target == node.0);
            let wanted = match direction {
                Direction::Out => outgoing,
                Direction::In => incoming,
                Direction::Both => outgoing || incoming,
            };
            if wanted {
                // A self-loop is listed once; its other end is the node itself.
                let other = if outgoing && direction != Direction::In {
                    *target
                } else {
                    *source
                };
                out.push(EdgeRef {
                    edge: EdgeId(i as u32),
                    other: NodeId(other),
                });
            }
        }
        out
    }
}

fn to_json(v: &Value) -> serde_json::Value {
    match v {
        Value::Null => serde_json::Value::Null,
        Value::Bool(b) => serde_json::json!(b),
        Value::Int(i) => serde_json::json!(i),
        Value::Float(f) => serde_json::json!(f),
        Value::String(s) => serde_json::json!(s),
        Value::List(items) => serde_json::Value::Array(items.iter().map(to_json).collect()),
        Value::Map(entries) => serde_json::json!({ "map": entries
            .iter()
            .map(|(k, v)| (k.clone(), to_json(v)))
            .collect::<serde_json::Map<_, _>>() }),
        Value::Node(n) => serde_json::json!(format!("node {}", n.0)),
        Value::Edge(e) => serde_json::json!(format!("edge {}", e.0)),
    }
}

fn canonical(rows: &[serde_json::Value], ordered: bool) -> Vec<String> {
    let mut v: Vec<String> = rows.iter().map(|r| r.to_string()).collect();
    if !ordered {
        v.sort();
    }
    v
}

#[test]
fn the_supported_cases_get_the_oracles_rows() {
    let mut stores: BTreeMap<(String, String), JsonStore> = BTreeMap::new();
    let (mut passing, mut pending, mut failures) = (Vec::new(), Vec::new(), Vec::new());
    for line in fixture("cases.jsonl").lines() {
        let case: serde_json::Value = serde_json::from_str(line).unwrap();
        if case["status"] != "supported" {
            continue;
        }
        let (id, query) = (
            case["id"].as_str().unwrap().to_string(),
            case["query"].as_str().unwrap(),
        );
        let graph = case["graph"].as_str().unwrap().to_string();
        let payload = case["payload"].as_str().map(str::to_string);
        let store = stores
            .entry((graph.clone(), payload.clone().unwrap_or_default()))
            .or_insert_with(|| JsonStore::load(&graph, payload.as_deref()));
        let ordered = case["ordered"].as_bool().unwrap_or(false);
        let expected = case["rows"].as_array().unwrap();
        match run(query, store, &BTreeMap::new(), Limits::default()) {
            Ok(result) => {
                let got: Vec<serde_json::Value> = result
                    .rows
                    .iter()
                    .map(|r| serde_json::Value::Array(r.iter().map(to_json).collect()))
                    .collect();
                if canonical(&got, ordered) == canonical(expected, ordered) {
                    passing.push(id);
                } else {
                    failures.push(format!(
                        "{id}: {query}\n    expected {}\n    got      {}",
                        serde_json::Value::Array(expected.clone()),
                        serde_json::Value::Array(got)
                    ));
                }
            }
            Err(e) if e.class == ErrorClass::Unsupported && e.message.contains("not built yet") => {
                pending.push(id)
            }
            Err(e) => failures.push(format!("{id}: {query}\n    error: {e}")),
        }
    }
    println!("passing {}: {}", passing.len(), passing.join(" "));
    println!("pending {}: {}", pending.len(), pending.join(" "));
    assert!(
        failures.is_empty(),
        "{} wrong answers:\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert!(
        passing.len() >= MIN_PASSING,
        "only {} cases pass, the ratchet is {MIN_PASSING}; pending: {}",
        passing.len(),
        pending.join(" ")
    );
}

/// Rows of a query over the spike graph, as JSON, or the error's class and message.
fn spike(query: &str) -> Result<serde_json::Value, (ErrorClass, String)> {
    let store = JsonStore::load("spike", Some("spike"));
    run(query, &store, &BTreeMap::new(), Limits::default())
        .map(|r| {
            serde_json::Value::Array(
                r.rows
                    .iter()
                    .map(|row| serde_json::Value::Array(row.iter().map(to_json).collect()))
                    .collect(),
            )
        })
        .map_err(|e| (e.class, e.message))
}

fn refused(query: &str) -> ErrorClass {
    match spike(query) {
        Ok(rows) => panic!("{query} was answered: {rows}"),
        Err((class, _)) => class,
    }
}

#[test]
fn functions_and_union_refuse_what_they_must() {
    for query in [
        "RETURN size() AS x",
        "RETURN size(1, 2) AS x",
        "RETURN size(DISTINCT [1]) AS x",
        "MATCH (n) WHERE count(n) > 1 RETURN n",
        "MATCH (n) RETURN type(n) AS x",
        "RETURN 1 AS x UNION RETURN 2 AS y",
        "RETURN 1 AS x UNION RETURN 2 AS x UNION ALL RETURN 3 AS x",
    ] {
        assert_eq!(refused(query), ErrorClass::Syntax, "{query}");
    }
    for query in [
        "MATCH (n) RETURN length(n.name) AS x",
        "RETURN apoc.text.join([1]) AS x",
        // The same names in another order: rows are matched by position, so this is refused, not misaligned.
        "RETURN 1 AS x, 2 AS y UNION RETURN 2 AS y, 3 AS x",
        "RETURN 1 AS x UNION CREATE (n) RETURN n AS x",
    ] {
        assert_eq!(refused(query), ErrorClass::Unsupported, "{query}");
    }
    // Wrong values that only the execution sees.
    for query in [
        "MATCH (n) RETURN toUpper(n.age) AS x",
        "MATCH (n) RETURN substring(n.name, -1) AS x",
        "RETURN toString(10000000.0) AS x",
    ] {
        assert_eq!(refused(query), ErrorClass::Runtime, "{query}");
    }
}

#[test]
fn function_names_ignore_case_and_coalesce_stops_at_the_first_value() {
    assert_eq!(
        spike("MATCH (n {name: 'Ann'}) RETURN TOUPPER(n.name), Size(n.name), ElementID(n)"),
        Ok(serde_json::json!([["ANN", 3, "ann"]]))
    );
    // The second argument would be an error (a number has no upper case); it is not evaluated.
    assert_eq!(
        spike("MATCH (n {name: 'Ann'}) RETURN coalesce(n.name, toUpper(n.age)) AS x"),
        Ok(serde_json::json!([["Ann"]]))
    );
}

#[test]
fn trim_from_removes_whitespace_or_the_given_character() {
    assert_eq!(
        spike(
            "RETURN trim(LEADING 'x' FROM 'xxaxx'), trim(TRAILING 'x' FROM 'xxaxx'), \
             trim(BOTH 'x' FROM 'xxaxx'), trim('x' FROM 'xax'), \
             trim(LEADING FROM '  a  '), trim(TRAILING FROM '  a  '), trim(BOTH FROM '  a  '), \
             btrim('xax', 'x'), ltrim('xxa', 'x'), rtrim('axx', 'x'), trim('xax', 'x')"
        ),
        Ok(serde_json::json!([[
            "axx", "xxa", "a", "a", "a  ", "  a", "a", "a", "a", "a", "a"
        ]]))
    );
    // A null source or character gives null, as for the other string functions.
    assert_eq!(
        spike("RETURN trim(LEADING null FROM 'xa'), trim('x' FROM null), trim(BOTH null FROM 'a')"),
        Ok(serde_json::json!([[null, null, null]]))
    );
    // The character must be exactly one character (Neo4j and GQL refuse the others too).
    for query in [
        "RETURN trim('xy' FROM 'xya') AS x",
        "RETURN trim(LEADING '' FROM 'a') AS x",
    ] {
        assert_eq!(refused(query), ErrorClass::Runtime, "{query}");
    }
    // A character known not to be a string is decypher's type error.
    assert_eq!(
        refused("RETURN trim(TRAILING 1 FROM 'a') AS x"),
        ErrorClass::Syntax
    );
}

#[test]
fn order_by_after_an_aggregation_may_name_a_grouping_expression() {
    assert_eq!(
        spike("MATCH (a)-[:KNOWS]->(b) RETURN a.name AS n, count(*) AS c ORDER BY a.name DESC"),
        Ok(serde_json::json!([["Cid", 2], ["Bob", 1], ["Ann", 3]]))
    );
}

#[test]
fn a_value_that_doubles_stops_at_the_value_limit() {
    let text = format!(
        "WITH 'aaaaaaaaaaaaaaaa' AS a{} RETURN size(a) AS s",
        " WITH a + a AS a".repeat(40)
    );
    let list = format!(
        "WITH [1] AS a{} RETURN size(a) AS s",
        " WITH [a, a] AS a".repeat(60)
    );
    let replaced = format!(
        "RETURN {}'a'{} AS s",
        "replace(".repeat(60),
        ", 'a', 'aaaaaaaaaa')".repeat(60)
    );
    let collected = format!(
        "WITH 'aaaaaaaaaaaaaaaa' AS a{} RETURN size(a) AS s",
        " UNWIND [1, 2] AS i WITH collect(a) AS a".repeat(22)
    );
    for query in [text, list, replaced, collected] {
        let (class, message) = spike(&query).unwrap_err();
        assert_eq!(class, ErrorClass::Limit, "{message}");
        assert!(message.contains("value limit"), "{message}");
    }
}

/// A grouping expression may be used beside an aggregate, wherever it stands: the HIR rewrites it in some places only,
/// and elsewhere it read a variable that the aggregation had emptied.
#[test]
fn a_grouping_expression_keeps_its_value_beside_an_aggregate() {
    for (query, rows) in [
        (
            "MATCH (a)-[:KNOWS]->(b) RETURN a.name AS n, [a.name, count(*)] AS l ORDER BY n",
            serde_json::json!([["Ann", ["Ann", 3]], ["Bob", ["Bob", 1]], ["Cid", ["Cid", 2]]]),
        ),
        (
            "MATCH (a)-[:KNOWS]->(b) RETURN a.name AS n, a.name + '!' + toString(count(*)) AS s ORDER BY n",
            serde_json::json!([["Ann", "Ann!3"], ["Bob", "Bob!1"], ["Cid", "Cid!2"]]),
        ),
        (
            "MATCH (a)-[:KNOWS]->(b) WITH a AS who, [a.name, count(*)] AS l RETURN l ORDER BY who.name",
            serde_json::json!([[["Ann", 3]], [["Bob", 1]], [["Cid", 2]]]),
        ),
    ] {
        assert_eq!(spike(query), Ok(rows), "{query}");
    }
}

#[test]
fn a_variable_without_a_value_is_refused_not_read_as_null() {
    // A property read inside the pattern that binds the variable.
    for query in [
        "MATCH (n {name: n.name}) RETURN n",
        "MATCH (a)-[r:KNOWS {since: b.age}]->(b) RETURN b",
    ] {
        assert_eq!(refused(query), ErrorClass::Unsupported, "{query}");
    }
}

/// After a projection the parser replaces text that reads like a projected item, also inside a comprehension that means
/// its own variable by it: such a name is refused instead of answered from the column.
#[test]
fn a_comprehension_variable_may_not_be_named_like_a_variable_outside() {
    for query in [
        "UNWIND [1, 2] AS x WITH x, count(*) AS c WHERE [x IN [7] | x][0] = 7 RETURN x, c",
        "UNWIND [1, 2] AS x RETURN DISTINCT x ORDER BY [x IN [0] | x][0], x DESC",
        "MATCH (a:Person) RETURN a.name AS n, count(*) AS c ORDER BY [a IN [{name: 'z'}] | a.name], n DESC",
        "WITH 7 AS x RETURN [x IN [1, 2] | x] AS l, x",
    ] {
        assert_eq!(refused(query), ErrorClass::Unsupported, "{query}");
    }
    // Comprehensions may share a name among themselves, nested or side by side.
    assert_eq!(
        spike("RETURN [x IN [1] | x] + [x IN [2] | [x IN [x] | x * 10]] AS l"),
        Ok(serde_json::json!([[[1, [20]]]]))
    );
}

#[test]
fn a_bound_relationship_variable_holds_a_later_match_to_its_edge() {
    for (query, count) in [
        // Six KNOWS edges, and each `r` can match only itself.
        ("MATCH (a)-[r:KNOWS]->(b) WITH r, a MATCH (a)-[r]->(c) RETURN count(*)", 6),
        ("MATCH ()-[r:FOLLOWS]->() MATCH (x)-[r]-(y) RETURN count(*)", 2),
        // The end that does not fit the bound edge gives nothing.
        ("MATCH (a)-[r:FOLLOWS]->(b) MATCH (b)-[r]->(c) RETURN count(*)", 0),
        // The list of a variable-length path binds the same way.
        (
            "MATCH (a {name: 'Dee'})-[p:FOLLOWS|KNOWS*2]->(b) WITH a, p MATCH (a)-[p*2]->(c) RETURN count(*)",
            3,
        ),
    ] {
        assert_eq!(spike(query), Ok(serde_json::json!([[count]])), "{query}");
    }
}

/// Further forms of #184 beside the oracle's cases: a filter that reads a variable the projection left out, two `WITH`s
/// in a row, and a `WHERE` with nothing to come after.
#[test]
fn the_where_of_a_with_filters_what_its_order_and_limit_leave() {
    for (query, rows) in [
        (
            "MATCH (a:Person) WITH a.name AS l ORDER BY l LIMIT 2 WHERE a.age < 28 RETURN l",
            serde_json::json!([["Bob"]]),
        ),
        (
            "MATCH (a:Person) WITH a ORDER BY a.age DESC LIMIT 2 WHERE a.name <> 'Ann' \
             WITH a.name AS n ORDER BY n LIMIT 1 RETURN n",
            serde_json::json!([["Cid"]]),
        ),
        (
            "MATCH (a:Person) WITH a.name AS l WHERE l <> 'Ann' RETURN l ORDER BY l LIMIT 1",
            serde_json::json!([["Bob"]]),
        ),
    ] {
        assert_eq!(spike(query), Ok(rows), "{query}");
    }
}

#[test]
fn a_node_written_before_a_relationship_can_be_read_by_its_properties() {
    for (query, count) in [
        (
            "MATCH (a:Person), (b:Person {name: a.name}) RETURN count(*)",
            4,
        ),
        (
            "MATCH (a:Person), (b:Person {name: a.name})-[:KNOWS]->(c) RETURN count(*)",
            6,
        ),
    ] {
        assert_eq!(spike(query), Ok(serde_json::json!([[count]])), "{query}");
    }
}
