//! #411 (review): the plan text says what the executor does, and says it without reading candidates.
//!
//! A spy store wraps a `ModelStore` over an indexed payload and logs every seek method with whether it answered. For each query
//! `explain` must call nothing but the cheap `can_seek` (no candidate list is read or copied), and the form it names must be the
//! seek the executor then takes: a seek form means that method answered `Some` during the run, `full scan` means none did. The
//! same is checked inside `UNION` branches and `OPTIONAL MATCH`, and the path choice (breadth first or walk) of those contexts
//! by the steps of the run.
use arqlet_model::Graph;
use arqlet_query::{
    execute_counted, explain, Direction, EdgeId, EdgeRef, GraphStore, Limits, NodeId, OrderedPage,
    PropertyRange, PropertySeek, SeekProbe, Value,
};
use arqlet_query_cypher::lower;
use arqlet_query_model::{ModelStore, NodeOrder, Payload, PayloadSource};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;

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

/// A payload with indexes for `score` (integers) and `tag` (strings), made by scanning (a test's stand-in for the session's).
struct Indexed<'a> {
    payload: &'a Payload,
    graph: &'a Graph,
}

impl Indexed<'_> {
    fn values(&self, key: &str) -> Vec<Value> {
        self.graph
            .nodes
            .iter()
            .map(|n| self.payload.node_property(&n.id, key))
            .collect()
    }
}

fn kind_fits(key: &str, v: &Value) -> bool {
    matches!(
        (key, v),
        ("score", Value::Int(_)) | ("tag", Value::String(_))
    )
}

impl PayloadSource for Indexed<'_> {
    fn node_property(&self, id: &str, key: &str) -> Value {
        self.payload.node_property(id, key)
    }
    fn edge_property(&self, id: &str, key: &str) -> Value {
        self.payload.edge_property(id, key)
    }
    fn unknown(&self, a: &dyn Fn(&str) -> bool, b: &dyn Fn(&str) -> bool) -> usize {
        self.payload.unknown(a, b)
    }
    fn key_reads_cleanly(&self, key: &str) -> bool {
        matches!(key, "score" | "tag")
    }
    fn node_equal(&self, key: &str, value: &Value, nodes: usize) -> Option<(Vec<u32>, bool)> {
        if !kind_fits(key, value) {
            return None;
        }
        let all = self.values(key);
        let hits = (0..nodes as u32)
            .filter(|&p| all[p as usize] == *value)
            .collect();
        Some((hits, true))
    }
    fn node_range(
        &self,
        key: &str,
        range: &PropertyRange,
        nodes: usize,
    ) -> Option<(Vec<u32>, bool)> {
        let all = self.values(key);
        let hit = |v: &Value| -> Option<bool> {
            Some(match (range, v) {
                (PropertyRange::Lt(Value::Int(w)), Value::Int(i)) => i < w,
                (PropertyRange::Le(Value::Int(w)), Value::Int(i)) => i <= w,
                (PropertyRange::Gt(Value::Int(w)), Value::Int(i)) => i > w,
                (PropertyRange::Ge(Value::Int(w)), Value::Int(i)) => i >= w,
                (PropertyRange::StartsWith(p), Value::String(s)) => s.starts_with(p.as_str()),
                _ => return None,
            })
        };
        if !matches!(
            (key, range),
            (
                "score",
                PropertyRange::Lt(_)
                    | PropertyRange::Le(_)
                    | PropertyRange::Gt(_)
                    | PropertyRange::Ge(_)
            ) | ("tag", PropertyRange::StartsWith(_))
        ) {
            return None;
        }
        let mut out = Vec::new();
        for p in 0..nodes as u32 {
            if hit(&all[p as usize])? {
                out.push(p);
            }
        }
        Some((out, true))
    }
    fn node_order(&self, key: &str, nodes: usize) -> Option<Arc<NodeOrder>> {
        if key != "score" {
            return None;
        }
        let all = self.values(key);
        let mut keyed: Vec<(i64, u32)> = (0..nodes as u32)
            .filter_map(|p| match all[p as usize] {
                Value::Int(i) => Some((i, p)),
                _ => None,
            })
            .collect();
        keyed.sort();
        let words = nodes.div_ceil(64);
        let (mut run_start, mut present) = (vec![0u64; words.max(1)], vec![0u64; words.max(1)]);
        for (i, (v, p)) in keyed.iter().enumerate() {
            if i == 0 || keyed[i - 1].0 != *v {
                run_start[i / 64] |= 1 << (i % 64);
            }
            present[*p as usize / 64] |= 1 << (p % 64);
        }
        Some(Arc::new(NodeOrder {
            order: keyed.iter().map(|(_, p)| *p).collect(),
            run_start,
            present,
        }))
    }
    fn node_seek_possible(&self, key: &str, probe: SeekProbe<'_>, nodes: usize) -> bool {
        match probe {
            SeekProbe::Property(_, v) => kind_fits(key, v),
            SeekProbe::Range(_, r) => self.node_range(key, r, nodes.min(0)).is_some(),
            SeekProbe::Order(_) => key == "score",
            _ => false,
        }
    }
}

/// Logs the seek methods the executor (or `explain`) calls, and whether each answered.
struct Spy<'a> {
    inner: ModelStore<'a>,
    log: RefCell<Vec<(&'static str, bool)>>,
}

impl Spy<'_> {
    fn note<T>(&self, name: &'static str, v: Option<T>) -> Option<T> {
        self.log.borrow_mut().push((name, v.is_some()));
        v
    }
    fn take(&self) -> Vec<(&'static str, bool)> {
        std::mem::take(&mut *self.log.borrow_mut())
    }
}

impl GraphStore for Spy<'_> {
    fn node_count(&self) -> usize {
        self.inner.node_count()
    }
    fn node_label(&self, n: NodeId) -> std::borrow::Cow<'_, str> {
        self.inner.node_label(n)
    }
    fn node_property(&self, n: NodeId, k: &str) -> Value {
        self.inner.node_property(n, k)
    }
    fn edge_count(&self) -> usize {
        self.inner.edge_count()
    }
    fn edge_type(&self, e: EdgeId) -> std::borrow::Cow<'_, str> {
        self.inner.edge_type(e)
    }
    fn edge_property(&self, e: EdgeId, k: &str) -> Value {
        self.inner.edge_property(e, k)
    }
    fn edges_of(&self, n: NodeId, d: Direction) -> Vec<EdgeRef> {
        self.inner.edges_of(n, d)
    }
    fn nodes_by_id(&self, id: &str) -> Option<Vec<NodeId>> {
        self.note("nodes_by_id", self.inner.nodes_by_id(id))
    }
    fn nodes_labelled(&self, l: &str) -> Option<Vec<NodeId>> {
        self.note("nodes_labelled", self.inner.nodes_labelled(l))
    }
    fn label_counts(&self) -> Option<Vec<(String, usize)>> {
        self.note("label_counts", self.inner.label_counts())
    }
    fn nodes_with_property(&self, k: &str, v: &Value) -> Option<PropertySeek> {
        self.note("nodes_with_property", self.inner.nodes_with_property(k, v))
    }
    fn nodes_in_range(&self, k: &str, r: &PropertyRange) -> Option<PropertySeek> {
        self.note("nodes_in_range", self.inner.nodes_in_range(k, r))
    }
    fn nodes_ordered_by(
        &self,
        k: &str,
        l: Option<&str>,
        d: bool,
        p: bool,
        s: usize,
        t: usize,
    ) -> Option<OrderedPage> {
        self.note(
            "nodes_ordered_by",
            self.inner.nodes_ordered_by(k, l, d, p, s, t),
        )
    }
    fn property_reads_cleanly(&self, k: &str) -> bool {
        self.inner.property_reads_cleanly(k)
    }
    fn can_seek(&self, probe: SeekProbe<'_>) -> bool {
        self.log.borrow_mut().push(("can_seek", true));
        self.inner.can_seek(probe)
    }
}

fn params() -> BTreeMap<String, Value> {
    let mut p = BTreeMap::new();
    p.insert("x".to_string(), Value::String("n5".into()));
    p.insert("p".to_string(), Value::String("t".into()));
    p
}

/// The methods that read candidates (everything the spy logs except the cheap probes).
const READS: [&str; 6] = [
    "nodes_by_id",
    "nodes_labelled",
    "label_counts",
    "nodes_with_property",
    "nodes_in_range",
    "nodes_ordered_by",
];

/// `explain` of `query`, checked to read nothing, and the executor's answers to the seek methods during the run.
fn both(query: &str) -> (String, Vec<&'static str>) {
    let (graph, payload) = world();
    let indexed = Indexed {
        payload: &payload,
        graph: &graph,
    };
    let spy = Spy {
        inner: ModelStore::new(&graph, &indexed),
        log: RefCell::new(Vec::new()),
    };
    let plan = lower(query).unwrap();
    let text = explain(&plan, &spy, &params());
    let during = spy.take();
    assert!(
        during
            .iter()
            .all(|(name, _)| *name == "can_seek" || *name == "property_reads_cleanly"),
        "{query}: explain read candidates: {during:?}"
    );
    let (result, _) = execute_counted(&plan, &spy, &params(), Limits::default(), false);
    result.unwrap_or_else(|e| panic!("{query}: {e}"));
    let answered: Vec<&'static str> = spy
        .take()
        .into_iter()
        .filter(|(name, some)| *some && READS.contains(name))
        .map(|(name, _)| name)
        .collect();
    (text, answered)
}

#[test]
fn explain_reads_no_candidates_and_names_the_seek_the_executor_takes() {
    let cases: [(&str, &str, &str); 14] = [
        ("MATCH (n {id: $x}) RETURN n.id", "id seek", "nodes_by_id"),
        ("MATCH (n:a) WHERE n.id = $x RETURN n.id", "id seek (from WHERE)", "nodes_by_id"),
        ("MATCH (n) WHERE id(n) IN ['n1', 'n2'] RETURN n.id", "id seek (IN list)", "nodes_by_id"),
        ("MATCH (n {score: 2}) RETURN n.id", "property-index seek (score =)", "nodes_with_property"),
        (
            "MATCH (n) WHERE n.score = 2 RETURN n.id",
            "property-index seek (score =, from WHERE)",
            "nodes_with_property",
        ),
        ("MATCH (n) WHERE n.score >= 3 RETURN n.id", "range seek (score >=", "nodes_in_range"),
        ("MATCH (n) WHERE n.tag STARTS WITH $p RETURN n.id", "STARTS WITH seek (tag", "nodes_in_range"),
        (
            "MATCH (n) WHERE n.score IN [1, 2] RETURN n.id",
            "property-index seek (score IN",
            "nodes_with_property",
        ),
        ("MATCH (n:a) RETURN n.id", "label index scan (a)", "nodes_labelled"),
        (
            "MATCH (n) RETURN n.id ORDER BY n.score DESC LIMIT 3",
            "OrderedIndexPage (score DESC",
            "nodes_ordered_by",
        ),
        ("MATCH (n) RETURN n.kind AS k, count(*) AS c", "LabelCounts (by label)", "label_counts"),
        (
            "MATCH (a) WHERE a.id = 'n1' RETURN a.id AS i UNION MATCH (b {score: 2}) RETURN b.id AS i",
            "id seek (from WHERE)",
            "nodes_by_id",
        ),
        (
            "MATCH (a {id: $x}) OPTIONAL MATCH (m {id: 'n1'}) RETURN a.id, m.id",
            "id seek",
            "nodes_by_id",
        ),
        (
            "MATCH (a {id: $x}) OPTIONAL MATCH (m {score: 2}) RETURN a.id, m.id",
            "property-index seek (score =)",
            "nodes_with_property",
        ),
    ];
    for (query, form, method) in cases {
        let (text, answered) = both(query);
        assert!(
            text.contains(form),
            "{query}\nexpected `{form}` in:\n{text}"
        );
        assert!(
            answered.contains(&method),
            "{query}: the plan says `{form}` but the executor's answers were {answered:?}"
        );
    }
}

#[test]
fn a_full_scan_in_the_plan_is_a_scan_in_the_executor() {
    for query in [
        "MATCH (n) RETURN n.id",
        "MATCH (n) WHERE n.score + 1 = 3 RETURN n.id",
        "MATCH (n {score: $x}) RETURN n.id",
        "MATCH (n) WHERE n.score >= 3 AND n.id = $x RETURN n.id",
        "MATCH (a {id: $x}) OPTIONAL MATCH (m) WHERE m.score = 2 RETURN a.id, m.id",
    ] {
        let (text, answered) = both(query);
        // The seek of the query, if the text names one for a scan, is one the executor took; a scan names none.
        let scans: Vec<&str> = text.lines().filter(|l| l.contains("ScanNodes")).collect();
        for line in &scans {
            if line.contains("full scan") {
                continue;
            }
            assert!(
                !answered.is_empty(),
                "{query}: `{line}` but nothing answered"
            );
        }
        if scans.iter().all(|l| l.contains("full scan")) {
            assert!(
                answered.iter().all(|m| *m == "nodes_by_id"),
                "{query}: the text says full scan but the executor used {answered:?}\n{text}"
            );
        }
    }
}

/// The steps of a query over the plain store (no indexes), and the plan text.
fn steps_and_text(query: &str) -> (u64, String) {
    let (graph, payload) = world();
    let store = ModelStore::new(&graph, &payload);
    let plan = lower(query).unwrap();
    let text = explain(&plan, &store, &params());
    let (result, steps) = execute_counted(&plan, &store, &params(), Limits::default(), false);
    result.unwrap();
    (steps, text)
}

#[test]
fn union_branches_take_the_fast_paths_and_optional_goes_breadth_first_for_one_step() {
    let reach = "MATCH (a {id: 'n0'})-[*1..9]->(b) RETURN count(DISTINCT b) AS c";
    let (main_steps, main_text) = steps_and_text(reach);
    assert!(main_text.contains("breadth-first reach"), "{main_text}");

    // A `UNION` branch runs as the main pipeline: seek and breadth first, in the text and in the steps.
    let union =
        format!("{reach} UNION MATCH (a {{id: 'n0'}})-[*1..9]->(b) RETURN count(DISTINCT b) AS c");
    let (union_steps, union_text) = steps_and_text(&union);
    assert_eq!(
        union_text.matches("breadth-first reach").count(),
        2,
        "{union_text}"
    );
    assert_eq!(union_text.matches("id seek").count(), 2, "{union_text}");
    assert!(!union_text.contains("path walk"), "{union_text}");
    assert!(
        union_steps < 2 * main_steps + 10,
        "{union_steps} against {main_steps}"
    );

    // `OPTIONAL MATCH` whose pattern is that one step goes breadth first (#411): the same step costs what it does outside.
    let optional =
        "MATCH (a {id: 'n0'}) OPTIONAL MATCH (a)-[*1..9]->(b) RETURN count(DISTINCT b) AS c";
    let (optional_steps, optional_text) = steps_and_text(optional);
    assert!(
        optional_text.contains("breadth-first reach"),
        "{optional_text}"
    );
    assert!(
        optional_steps < 3 * main_steps,
        "{optional_steps} against {main_steps}"
    );
    // A step that something after it observes (here the number of paths) walks, and says so.
    let walking = "MATCH (a {id: 'n0'}) OPTIONAL MATCH (a)-[*1..9]->(b) RETURN count(b) AS c";
    let (walking_steps, walking_text) = steps_and_text(walking);
    assert!(
        walking_text.contains("path walk (edge-unique DFS)"),
        "{walking_text}"
    );
    assert!(
        walking_steps > 3 * main_steps,
        "{walking_steps} against {main_steps}"
    );

    // `EXISTS` is its own mode: breadth first by its own decision.
    let exists = "MATCH (a {id: 'n0'}) WHERE EXISTS { (a)-[*1..9]->(:b) } RETURN a.id";
    let (_, exists_text) = steps_and_text(exists);
    assert!(exists_text.contains("Exists"), "{exists_text}");
    assert!(exists_text.contains("breadth-first reach"), "{exists_text}");
}

#[test]
fn a_shortest_path_between_two_seeked_ends_stops_at_its_target() {
    // Point to point: the search stops at the level of the end node (#411); it does not run over everything the start reaches.
    let point = "MATCH p = shortestPath((a {id: 'n0'})-[*]->(b {id: 'n3'})) RETURN length(p) AS l";
    let (point_steps, point_text) = steps_and_text(point);
    assert!(point_text.contains("stops where they meet"), "{point_text}");
    let all = "MATCH p = shortestPath((a {id: 'n0'})-[*]->(b)) RETURN length(p) AS l";
    let (all_steps, all_text) = steps_and_text(all);
    assert!(
        all_text.contains("one search from the start over everything it reaches"),
        "{all_text}"
    );
    assert!(point_steps < all_steps, "{point_steps} against {all_steps}");
    // The mirrored spelling costs the same.
    let (mirror_steps, _) = steps_and_text(
        "MATCH p = shortestPath((b {id: 'n3'})<-[*]-(a {id: 'n0'})) RETURN length(p) AS l",
    );
    assert!(
        mirror_steps <= 2 * point_steps + 10,
        "{mirror_steps} against {point_steps}"
    );
}
