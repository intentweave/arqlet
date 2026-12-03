//! #411: the plan as text. Every fast path of the executor and every reason a variable-length step stays on the path walk
//! appears at least once in the text of `arqlet_query::explain` over a `ModelStore`, and the text does not change the answer
//! (it is only read). The graph is small and fixed, so the text is the same on every platform.
use arqlet_model::Graph;
use arqlet_query::{explain, Value};
use arqlet_query_cypher::lower;
use arqlet_query_model::{ModelStore, Payload};
use std::collections::BTreeMap;

fn world() -> (Graph, Payload) {
    let mut nodes = Vec::new();
    for i in 0..30 {
        let kind = if i % 3 == 0 { "a" } else { "b" };
        nodes.push(
            serde_json::json!({"id": format!("n{i}"), "kind": kind, "label": format!("l{i}")}),
        );
    }
    let mut edges = Vec::new();
    for i in 0..30 {
        edges.push(serde_json::json!({"id": format!("e{i}"), "kind": "r",
            "source": format!("n{i}"), "target": format!("n{}", (i + 1) % 30)}));
        edges.push(serde_json::json!({"id": format!("f{i}"), "kind": "s",
            "source": format!("n{i}"), "target": format!("n{}", (i * 7 + 3) % 30)}));
    }
    let graph: Graph =
        serde_json::from_value(serde_json::json!({"nodes": nodes, "edges": edges})).unwrap();
    let mut payload = Payload::default();
    for (i, node) in graph.nodes.iter().enumerate() {
        let mut props = BTreeMap::new();
        props.insert("score".to_string(), Value::Int((i % 5) as i64));
        props.insert("tag".to_string(), Value::String(format!("t{}", i % 4)));
        payload.nodes.insert(node.id.clone(), props);
    }
    (graph, payload)
}

fn plan(query: &str) -> String {
    let (graph, payload) = world();
    let store = ModelStore::new(&graph, &payload);
    let mut params = BTreeMap::new();
    params.insert("x".to_string(), Value::String("n5".into()));
    params.insert("p".to_string(), Value::String("t".into()));
    explain(&lower(query).unwrap(), &store, &params)
}

/// The text has all of `parts`, each in a line of its own text (the query is named in the failure).
fn has(query: &str, parts: &[&str]) {
    let text = plan(query);
    for part in parts {
        assert!(
            text.contains(part),
            "{query}\nexpected `{part}` in:\n{text}"
        );
    }
}

#[test]
fn scans_name_their_seek() {
    has("MATCH (n {id: $x}) RETURN n.id", &["id seek"]);
    has(
        "MATCH (n:a) WHERE n.id = $x RETURN n.id",
        &["id seek (from WHERE)"],
    );
    has(
        "MATCH (n) WHERE id(n) IN ['n1', 'n2'] RETURN n.id",
        &["id seek (IN list)"],
    );
    // The property, range and order seeks need an indexed payload (the runtime's content): `crates/runtime/tests/query.rs`.
    has(
        "MATCH (n {score: 2}) RETURN n.id",
        &["full scan (no seek applies"],
    );
    has("MATCH (n:a) RETURN n.id", &["label index scan (a)"]);
    has("MATCH (n) RETURN n.id", &["full scan (no anchor)"]);
    has(
        "MATCH (n) WHERE n.score + 1 = 3 RETURN n.id",
        &["full scan (no seek applies"],
    );
}

#[test]
fn order_and_count_shapes_name_the_index_or_the_heap() {
    // Without an index on the key the sort is the top-k heap (the page from the store's order is in the runtime's tests).
    has(
        "MATCH (n) RETURN n.id, n.score ORDER BY n.score DESC LIMIT 3",
        &["top-k heap (LIMIT 3)"],
    );
    // A sort the index cannot serve (two keys) is the top-k heap, and without a limit the plain sort.
    has(
        "MATCH (n) RETURN n.id ORDER BY n.score, n.tag LIMIT 3",
        &["top-k heap (LIMIT 3)"],
    );
    has(
        "MATCH (n) RETURN n.id ORDER BY n.tag",
        &["full stable sort"],
    );
    has("MATCH (n) RETURN count(*)", &["LabelCounts (total)"]);
    has(
        "MATCH (n) RETURN n.kind AS k, count(*) AS c",
        &["LabelCounts (by label)"],
    );
}

#[test]
fn a_variable_length_step_that_nobody_observes_goes_breadth_first() {
    let bfs = "breadth-first reach";
    has(
        "MATCH (a {id: $x})-[*1..4]->(b) RETURN count(DISTINCT b)",
        &[bfs],
    );
    has(
        "MATCH (a {id: $x})-[*]->(b) RETURN DISTINCT id(b) AS i ORDER BY i",
        &[bfs],
    );
    has(
        "MATCH (a {id: $x})-[*0..3]-(b) RETURN DISTINCT id(b) AS i",
        &[bfs],
    );
    has(
        "MATCH (a {id: $x})<-[*1..3]-(b) RETURN DISTINCT b.id LIMIT 5",
        &[bfs],
    );
    has(
        "MATCH (a {id: $x})-[:r*1..3]->(b) WHERE b.score > 1 RETURN count(DISTINCT b)",
        &[bfs],
    );
}

#[test]
fn a_step_on_the_path_walk_says_why() {
    let walk = "path walk (edge-unique DFS): ";
    has(
        "MATCH (a {id: $x})-[*2..4]->(b) RETURN count(DISTINCT b)",
        &["breadth-first reach", "min >= 2: per start node"],
    );
    has(
        "MATCH (a {id: $x})-[r*2..4]->(b) RETURN r",
        &[walk, "a projection reads the list of edges"],
    );
    has(
        "MATCH (a {id: $x})-[r*1..3]->(b) RETURN r",
        &[walk, "a projection reads the list of edges"],
    );
    has(
        "MATCH (a {id: $x})-[r*1..3]->(b) WHERE size(r) > 1 RETURN count(DISTINCT b)",
        &[walk, "a filter reads the list of edges"],
    );
    has(
        "MATCH (a {id: $x})-[*1..3]->(b) RETURN DISTINCT b.score",
        &["breadth-first reach", "values of the end node"],
    );
    has(
        "MATCH (a {id: $x})-[*1..3]->(b) RETURN DISTINCT id(b) AS i, b.score AS s ORDER BY i",
        &[walk, "ORDER BY does not cover every projected column"],
    );
    has(
        "MATCH (a {id: $x})-[r*1..3]->(b) RETURN DISTINCT b.score, size(r)",
        &[walk, "non-id projection"],
    );
    has(
        "MATCH (a {id: $x})-[*1..3]->(b) RETURN b.id",
        &[walk, "every path is returned"],
    );
    has(
        "MATCH (a {id: $x})-[*1..3]->(b) RETURN count(b)",
        &[walk, "not count(DISTINCT x)"],
    );
}

#[test]
fn the_other_reasons_for_the_walk_are_named() {
    let walk = "path walk (edge-unique DFS): ";
    has(
        "MATCH (a {id: $x})-[*1..3]->(b) RETURN DISTINCT id(b) AS i, id(a) AS j ORDER BY i",
        &[walk, "ORDER BY does not cover every projected column"],
    );
    has(
        "MATCH (a {id: $x})-[*1..3]->(b) WITH DISTINCT b ORDER BY b, b.score RETURN id(b) AS i",
        &[
            walk,
            "an operation after the projection is not SKIP, LIMIT, DISTINCT",
        ],
    );
    has(
        "MATCH (a {id: $x})-[*1..3]->(b) UNWIND [1, 2] AS u RETURN count(DISTINCT b)",
        &[
            walk,
            "an operation after the step is not a filter, projection or aggregation",
        ],
    );
    has(
        "MATCH (a {id: $x})-[*1..3]->(b) WITH id(b) AS i ORDER BY i RETURN count(i)",
        &[
            walk,
            "the aggregate after ORDER BY is not count/collect(DISTINCT",
        ],
    );
    has(
        "MATCH (a {id: $x})-[*1..3]->(b) WITH id(b) AS i ORDER BY i RETURN i",
        &[walk, "ORDER BY without a DISTINCT aggregate"],
    );
    has(
        "MATCH (a {id: $x})-[*1..3]->(b) WITH id(b) AS i, b.score AS s ORDER BY s RETURN count(DISTINCT i)",
        &[walk, "the primary ORDER BY key is not the id of the end node"],
    );
}

#[test]
fn a_bounded_walk_and_the_hop_limit_are_named() {
    has(
        "MATCH (a {id: $x})-[r*2..]->(b) RETURN count(b)",
        &["unbounded `*` stops at the hop limit"],
    );
    has(
        "MATCH (a {id: $x})-[:r]->(b) RETURN b.id",
        &["one hop (adjacency)"],
    );
}

#[test]
fn the_edges_of_a_reach_set_go_breadth_first_and_say_so() {
    has(
        "MATCH (a {id: $x})-[r*1..3]->(b) UNWIND r AS e RETURN DISTINCT id(e) AS i",
        &[
            "breadth-first reach of the edges",
            "fused into the step above",
        ],
    );
    let walk = "path walk (edge-unique DFS): ";
    has(
        "MATCH (a {id: $x})-[r*2..3]->(b) UNWIND r AS e RETURN DISTINCT id(e) AS i",
        &[walk],
    );
    has(
        "MATCH (a {id: $x})-[r*1..3]->(b:t) UNWIND r AS e RETURN DISTINCT id(e) AS i",
        &[walk],
    );
}

#[test]
fn an_exists_with_a_variable_length_step_names_the_multi_source_search() {
    has(
        "MATCH (a:a) WHERE EXISTS { (a)-[*1..3]->(:b {score: 1}) } RETURN a.id",
        &["multi-source: once the searches of the start nodes"],
    );
    let text = plan("MATCH (a:a) WHERE EXISTS { (a)-[*2..3]->(:b {score: 1}) } RETURN a.id");
    assert!(!text.contains("multi-source"), "{text}");
}

#[test]
fn exists_and_union_and_optional_are_nested() {
    has(
        "MATCH (a:a) WHERE EXISTS { (a)-[*1..3]->(:b {score: 1}) } RETURN a.id",
        &["Exists (stops at the first row", "breadth-first reach"],
    );
    has(
        "MATCH (a:a) WHERE EXISTS { (a)-[r*2..3]->(b) } RETURN a.id",
        &["Exists", "breadth-first reach", "min >= 2: per start node"],
    );
    has(
        "MATCH (a {id: $x}) OPTIONAL MATCH (a)-[:r]->(b) RETURN a.id, b.id",
        &["Optional", "one hop"],
    );
    has(
        "MATCH (a:a) RETURN a.id AS i UNION MATCH (b:b) RETURN b.id AS i",
        &["Union", "Branch 1", "Branch 2"],
    );
}

#[test]
fn the_text_is_the_same_every_time_and_a_store_without_seeks_scans() {
    let q = "MATCH (a {id: $x})-[*1..4]->(b) RETURN DISTINCT id(b) AS i ORDER BY i";
    assert_eq!(plan(q), plan(q));
    // A store that knows nothing of the seam (the executor's defaults): no seek, no index.
    struct Plain<'a>(&'a dyn arqlet_query::GraphStore);
    impl arqlet_query::GraphStore for Plain<'_> {
        fn node_count(&self) -> usize {
            self.0.node_count()
        }
        fn node_label(&self, n: arqlet_query::NodeId) -> &str {
            self.0.node_label(n)
        }
        fn node_property(&self, n: arqlet_query::NodeId, k: &str) -> Value {
            self.0.node_property(n, k)
        }
        fn edge_count(&self) -> usize {
            self.0.edge_count()
        }
        fn edge_type(&self, e: arqlet_query::EdgeId) -> &str {
            self.0.edge_type(e)
        }
        fn edge_property(&self, e: arqlet_query::EdgeId, k: &str) -> Value {
            self.0.edge_property(e, k)
        }
        fn edges_of(
            &self,
            n: arqlet_query::NodeId,
            d: arqlet_query::Direction,
        ) -> Vec<arqlet_query::EdgeRef> {
            self.0.edges_of(n, d)
        }
    }
    let (graph, payload) = world();
    let inner = ModelStore::new(&graph, &payload);
    let text = explain(
        &lower("MATCH (n:a {id: 'n3'}) RETURN n.id").unwrap(),
        &Plain(&inner),
        &BTreeMap::new(),
    );
    assert!(text.contains("full scan"), "{text}");
}
