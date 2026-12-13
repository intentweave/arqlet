//! #539: a pattern of one relationship that starts from nodes nobody anchors starts from the edges that an index on the
//! relationship's property names. Every query runs over seeded random graphs (parallel edges, self-loops, unresolved edges,
//! missing and mixed-type values) twice, over the `ModelStore` with an indexed payload (the seek may be taken) and over a
//! wrapper that hides every seek (the scan), and the rows, their order and the error class must be the same.
use arqlet_model::Graph;
use arqlet_query::{
    execute_counted, explain, Direction, EdgeId, EdgeRef, GraphStore, Limits, NodeId,
    PropertyRange, Value,
};
use arqlet_query_cypher::{lower, run};
use arqlet_query_model::{ModelStore, Payload, PayloadSource};
use std::collections::BTreeMap;

/// A store that knows nothing of the seam: the scan.
struct Plain<'a>(&'a dyn GraphStore);

impl GraphStore for Plain<'_> {
    fn node_count(&self) -> usize {
        self.0.node_count()
    }
    fn node_label(&self, node: NodeId) -> std::borrow::Cow<'_, str> {
        self.0.node_label(node)
    }
    fn node_property(&self, node: NodeId, key: &str) -> Value {
        self.0.node_property(node, key)
    }
    fn edge_count(&self) -> usize {
        self.0.edge_count()
    }
    fn edge_type(&self, edge: EdgeId) -> std::borrow::Cow<'_, str> {
        self.0.edge_type(edge)
    }
    fn edge_property(&self, edge: EdgeId, key: &str) -> Value {
        self.0.edge_property(edge, key)
    }
    fn edges_of(&self, node: NodeId, direction: Direction) -> Vec<EdgeRef> {
        self.0.edges_of(node, direction)
    }
}

/// A payload that answers the edge seeks by reading its own table: a key whose values are of one kind only.
struct Indexed {
    payload: Payload,
    ids: Vec<String>,
    on_demand: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Int,
    Str,
}

impl Indexed {
    fn values(&self, key: &str) -> Option<(Vec<Option<Value>>, Kind)> {
        let column: Vec<Option<Value>> = self
            .ids
            .iter()
            .map(|id| self.payload.edges.get(id).and_then(|m| m.get(key)).cloned())
            .collect();
        let mut kind = None;
        for v in column.iter().flatten() {
            let k = match v {
                Value::Int(_) => Kind::Int,
                Value::String(_) => Kind::Str,
                _ => return None,
            };
            if kind.is_some_and(|have| have != k) {
                return None;
            }
            kind = Some(k);
        }
        Some((column, kind?))
    }
}

impl PayloadSource for Indexed {
    fn node_property(&self, id: &str, key: &str) -> Value {
        self.payload.node_property(id, key)
    }
    fn edge_property(&self, id: &str, key: &str) -> Value {
        self.payload.edge_property(id, key)
    }
    fn on_demand(&self) -> bool {
        self.on_demand
    }
    fn edge_equal(&self, key: &str, value: &Value, edges: usize) -> Option<(Vec<u32>, bool)> {
        let (column, kind) = self.values(key)?;
        if column.len() != edges
            || !matches!(
                (kind, value),
                (Kind::Int, Value::Int(_)) | (Kind::Str, Value::String(_))
            )
        {
            return None;
        }
        let found = (0..edges as u32)
            .filter(|&p| column[p as usize].as_ref() == Some(value))
            .collect();
        Some((found, column.iter().all(Option::is_some)))
    }
    fn edge_range(
        &self,
        key: &str,
        range: &PropertyRange,
        edges: usize,
    ) -> Option<(Vec<u32>, bool)> {
        let (column, kind) = self.values(key)?;
        if column.len() != edges {
            return None;
        }
        let keep = |v: &Value| -> Option<bool> {
            Some(match (range, v, kind) {
                (PropertyRange::Lt(Value::Int(w)), Value::Int(x), Kind::Int) => x < w,
                (PropertyRange::Le(Value::Int(w)), Value::Int(x), Kind::Int) => x <= w,
                (PropertyRange::Gt(Value::Int(w)), Value::Int(x), Kind::Int) => x > w,
                (PropertyRange::Ge(Value::Int(w)), Value::Int(x), Kind::Int) => x >= w,
                (PropertyRange::StartsWith(p), Value::String(s), Kind::Str) => s.starts_with(p),
                (PropertyRange::Lt(Value::String(w)), Value::String(x), Kind::Str) => x < w,
                (PropertyRange::Ge(Value::String(w)), Value::String(x), Kind::Str) => x >= w,
                _ => return None,
            })
        };
        // Refuse a range of another type than the column, as the session's index does.
        let probe = column.iter().flatten().next();
        if let Some(v) = probe {
            keep(v)?;
        }
        let found = (0..edges as u32)
            .filter(|&p| column[p as usize].as_ref().and_then(&keep).unwrap_or(false))
            .collect();
        Some((found, column.iter().all(Option::is_some)))
    }
    fn unknown(&self, _: &dyn Fn(&str) -> bool, _: &dyn Fn(&str) -> bool) -> usize {
        0
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn world(seed: u64, n: usize, edge_count: usize) -> (Graph, Indexed) {
    let mut rng = Rng(seed);
    let nodes: Vec<_> = (0..n)
        .map(|i| {
            let kind = ["a", "b"][rng.below(2)];
            serde_json::json!({"id": format!("n{i}"), "kind": kind, "label": format!("l{i}")})
        })
        .collect();
    let mut edges = Vec::new();
    for e in 0..edge_count {
        let a = rng.below(n.max(1));
        let b = if e % 7 == 0 { a } else { rng.below(n.max(1)) };
        let target = if e % 13 == 0 {
            serde_json::json!("missing")
        } else {
            nodes[b]["id"].clone()
        };
        let kind = ["r", "s"][rng.below(2)];
        edges.push(serde_json::json!({"id": format!("e{e}"), "kind": kind,
            "source": nodes[a]["id"], "target": target}));
    }
    let graph: Graph =
        serde_json::from_value(serde_json::json!({"nodes": nodes, "edges": edges})).unwrap();
    let mut payload = Payload::default();
    for e in &graph.edges {
        let mut props = BTreeMap::new();
        if rng.below(5) != 0 {
            props.insert("since".to_string(), Value::Int(rng.below(6) as i64));
        }
        if rng.below(3) == 0 {
            props.insert(
                "tag".to_string(),
                Value::String(format!("t{}", rng.below(3))),
            );
        }
        // `mixed` has two kinds: no index for it.
        props.insert(
            "mixed".to_string(),
            if rng.below(2) == 0 {
                Value::Int(1)
            } else {
                Value::String("1".into())
            },
        );
        payload.edges.insert(e.id.clone(), props);
    }
    let ids = graph.edges.iter().map(|e| e.id.clone()).collect();
    (
        graph,
        Indexed {
            payload,
            ids,
            on_demand: false,
        },
    )
}

fn queries() -> Vec<&'static str> {
    vec![
        "MATCH ()-[r {since: 2}]->() RETURN r.id",
        "MATCH (a)-[r:r {since: 2}]->(b) RETURN a.id, r.id, b.id",
        "MATCH (a)<-[r {since: 1}]-(b) RETURN a.id, r.id, b.id",
        "MATCH (a)-[r {since: 1}]-(b) RETURN a.id, r.id, b.id",
        "MATCH (a)-[r:s {tag: 't1'}]-(b) RETURN a.id, r.id, b.id",
        "MATCH (a)-[r {since: $v}]->(b) RETURN a.id, r.id, b.id",
        "MATCH (a)-[r {since: 1, tag: 't1'}]->(b) RETURN a.id, r.id, b.id",
        "MATCH (a)-[r {tag: 't1', since: 1}]->(b) RETURN a.id, r.id, b.id",
        "MATCH (a)-[r]->(b) WHERE r.since > 3 RETURN a.id, r.id, b.id",
        "MATCH (a)-[r]->(b) WHERE r.since >= 3 RETURN a.id, r.id, b.id",
        "MATCH (a)-[r]->(b) WHERE r.since < 2 RETURN a.id, r.id, b.id",
        "MATCH (a)-[r]-(b) WHERE r.since <= 1 RETURN a.id, r.id, b.id",
        "MATCH (a)<-[r]-(b) WHERE 3 < r.since RETURN a.id, r.id, b.id",
        "MATCH (a)-[r:r]->(b) WHERE r.tag STARTS WITH 't' RETURN a.id, r.id, b.id",
        "MATCH (a)-[r]->(b) WHERE r.since IN [0, 2, 9] RETURN a.id, r.id, b.id",
        "MATCH (a)-[r]->(b) WHERE r.tag = 't1' AND r.since > 0 RETURN a.id, r.id, b.id",
        "MATCH (a)-[r]->(b) WHERE r.since > 0 AND r.tag = 't1' RETURN a.id, r.id, b.id",
        "MATCH (a)-[r]->(b) WHERE r.since = 1 OR r.since = 2 RETURN a.id, r.id, b.id",
        "MATCH (a)-[r]->(b) WHERE r.since > 1.5 RETURN a.id, r.id, b.id",
        "MATCH (a)-[r]->(b) WHERE r.since = 1.0 RETURN a.id, r.id, b.id",
        "MATCH (a)-[r]->(b) WHERE r.tag = 5 RETURN a.id, r.id, b.id",
        "MATCH (a)-[r]->(b) WHERE r.since = null RETURN a.id, r.id, b.id",
        "MATCH (a)-[r]->(b) WHERE r.since <> 1 RETURN a.id, r.id, b.id",
        "MATCH (a)-[r {mixed: 1}]->(b) RETURN a.id, r.id, b.id",
        "MATCH (a)-[r]->(b) WHERE r.id = 'e3' RETURN a.id, r.id, b.id",
        "MATCH (a)-[r {weight: 1}]->(b) RETURN a.id, r.id, b.id",
        "MATCH (a)-[r {nope: 1}]->(b) RETURN a.id, r.id, b.id",
        "MATCH (a)-[r {since: 1}]->(b)-[s]->(c) RETURN a.id, r.id, b.id, s.id, c.id",
        "MATCH (z:a) MATCH (a)-[r {since: 1}]->(b) RETURN z.id, a.id, r.id, b.id",
        "MATCH (a:a)-[r {since: 1}]->(b) RETURN a.id, r.id, b.id",
        "MATCH (a)-[r {since: 1}]->(b:b) RETURN a.id, r.id, b.id",
        "MATCH (a)-[r {since: 1}]->(a) RETURN a.id, r.id",
        "MATCH (a)-[r {since: 1}]->(b) RETURN count(r) AS c",
        "MATCH (a)-[r {since: 1}]->(b) RETURN r.kind AS k, count(*) AS c ORDER BY k",
        "MATCH (a)-[r {since: 1}]->(b) RETURN r.id ORDER BY r.id DESC LIMIT 2",
        "MATCH (a)-[r {since: 1}]->(b) RETURN r.id LIMIT 2",
        "MATCH (a)-[r]->(b) WHERE r.since > 2 RETURN r.id LIMIT 3",
        "OPTIONAL MATCH (a)-[r {since: 1}]->(b) RETURN a.id, r.id",
        "MATCH (a)-[r {since: 1}]->(b) WHERE b.id <> 'n1' RETURN a.id, r.id, b.id",
        "MATCH (a)-[r*1..2 {since: 1}]->(b) RETURN a.id, b.id",
        "MATCH p = (a)-[r {since: 1}]->(b) RETURN length(p) AS l, a.id",
        "MATCH (a) WHERE EXISTS { MATCH (a)-[r {since: 1}]->() } RETURN a.id",
    ]
}

fn params(v: i64) -> BTreeMap<String, Value> {
    BTreeMap::from([("v".to_string(), Value::Int(v))])
}

fn shape(r: &Result<arqlet_query::ResultSet, arqlet_query::QueryError>) -> String {
    match r {
        Ok(set) => format!("{:?}", set.rows),
        // A row-limit error says after how many steps, which differs: the class only.
        Err(e) => format!("{:?}", e.class),
    }
}

#[test]
fn the_edge_seek_gives_the_answers_of_the_scan() {
    let mut seeked = 0;
    for (seed, n, edges) in [(1, 0, 0), (2, 1, 3), (3, 6, 20), (4, 12, 60), (5, 25, 200)] {
        let (graph, payload) = world(seed, n, edges);
        let store = ModelStore::new(&graph, &payload);
        let plain = Plain(&store);
        for q in queries() {
            for v in [0, 1, 3] {
                for rows in [4usize, 2_000_000] {
                    let limits = Limits {
                        max_rows: rows,
                        ..Limits::default()
                    };
                    let fast = run(q, &store, &params(v), limits);
                    let slow = run(q, &plain, &params(v), limits);
                    assert_eq!(
                        shape(&fast),
                        shape(&slow),
                        "seed {seed} n {n}: {q} with v={v}, max_rows {rows}"
                    );
                    let again = run(q, &store, &params(v), limits);
                    assert_eq!(shape(&fast), shape(&again), "not repeatable: {q}");
                }
            }
            if let Ok(plan) = lower(q) {
                if explain(&plan, &store, &params(1)).contains("edge seek") {
                    seeked += 1;
                }
            }
        }
    }
    assert!(seeked > 60, "only {seeked} plans take the edge seek");
}

#[test]
fn the_seek_reads_the_candidates_and_not_every_node() {
    let (graph, payload) = world(9, 300, 1200);
    let store = ModelStore::new(&graph, &payload);
    let plain = Plain(&store);
    let plan = lower("MATCH (a)-[r {since: 5}]->(b) RETURN r.id").unwrap();
    let text = explain(&plan, &store, &BTreeMap::new());
    assert!(text.contains("edge seek on"), "{text}");
    assert!(
        !explain(&plan, &plain, &BTreeMap::new()).contains("edge seek"),
        "a store without the seek must scan"
    );
    let limits = Limits::default();
    let (fast, fast_steps) = execute_counted(&plan, &store, &BTreeMap::new(), limits, false);
    let (slow, slow_steps) = execute_counted(&plan, &plain, &BTreeMap::new(), limits, false);
    assert_eq!(fast.unwrap().0.rows, slow.unwrap().0.rows);
    assert!(
        fast_steps * 2 < slow_steps,
        "{fast_steps} steps against {slow_steps}"
    );
}

#[test]
fn a_source_that_loads_on_demand_never_seeks_edges() {
    let (graph, mut payload) = world(7, 40, 150);
    payload.on_demand = true;
    let store = ModelStore::new(&graph, &payload);
    let plan = lower("MATCH (a)-[r {since: 5}]->(b) RETURN r.id").unwrap();
    assert!(!explain(&plan, &store, &BTreeMap::new()).contains("edge seek"));
    assert!(store.edges_with_property("since", &Value::Int(5)).is_none());
}

/// #546: `edges_of` lists the edges of a node in ascending edge-id order, each once, in every direction (the edge seek's row
/// order depends on it, see `GraphStore::edges_of`).
#[test]
fn edges_of_lists_the_edges_in_ascending_id_order() {
    for (seed, n, edges) in [(3, 6, 20), (4, 12, 60), (5, 25, 200)] {
        let (graph, payload) = world(seed, n, edges);
        let store = ModelStore::new(&graph, &payload);
        for node in 0..store.node_count() as u32 {
            for direction in [Direction::Out, Direction::In, Direction::Both] {
                let ids: Vec<u32> = store
                    .edges_of(NodeId(node), direction)
                    .iter()
                    .map(|e| e.edge.0)
                    .collect();
                assert!(
                    ids.windows(2).all(|w| w[0] < w[1]),
                    "seed {seed}: node {node}: {ids:?}"
                );
            }
        }
    }
}

/// #546: with many input rows (a second `MATCH` in front of the pattern) the seek's rows come in the scan's order: for each
/// input row, by the node the expansion starts at, then by edge. An `OPTIONAL MATCH` runs its pattern as plain operations,
/// row by row, so it never takes the seek (the candidates are not named and sorted per row); its rows are the scan's too.
/// The test pins the row order and which plans seek. That the candidates are sorted once per call and not per input row is by
/// construction (the pairs are built before the loop over the rows in `edge_seek_start`); no test counts the sorts.
#[test]
fn the_seek_keeps_the_scans_row_order_for_many_input_rows() {
    let (graph, payload) = world(9, 300, 1200);
    let store = ModelStore::new(&graph, &payload);
    let plain = Plain(&store);
    let limits = Limits::default();
    let none = BTreeMap::new();
    for (q, seeks) in [
        (
            "MATCH (z:a) MATCH (a)-[r {since: 5}]->(b) RETURN z.id, a.id, r.id, b.id",
            true,
        ),
        (
            "MATCH (z:a) MATCH (a)<-[r {since: 5}]-(b) RETURN z.id, a.id, r.id, b.id",
            true,
        ),
        (
            "MATCH (z:a) MATCH (a)-[r]-(b) WHERE r.since > 1 RETURN z.id, a.id, r.id, b.id",
            true,
        ),
        (
            "MATCH (z:a) OPTIONAL MATCH (a)-[r {since: 5}]->(b) RETURN z.id, a.id, r.id, b.id",
            false,
        ),
    ] {
        let plan = lower(q).unwrap();
        assert_eq!(
            explain(&plan, &store, &none).contains("edge seek on"),
            seeks,
            "{q}"
        );
        let (fast, fast_steps) = execute_counted(&plan, &store, &none, limits, false);
        let (slow, slow_steps) = execute_counted(&plan, &plain, &none, limits, false);
        let (fast, slow) = (fast.unwrap().0, slow.unwrap().0);
        assert!(!fast.rows.is_empty(), "{q}");
        assert_eq!(fast.rows, slow.rows, "row order: {q}");
        if seeks {
            assert!(fast_steps < slow_steps, "{q}: {fast_steps} / {slow_steps}");
        } else {
            assert!(
                fast_steps * 100 > slow_steps * 99,
                "{q}: {fast_steps} / {slow_steps}"
            );
        }
    }
}
