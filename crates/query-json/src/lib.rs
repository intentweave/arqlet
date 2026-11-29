//! Provisional (ADR 0021): the JSON request and answer of the operation `query`, without the layout engine.
//!
//! [`run`] takes a graph, a payload source and a request and gives the answer as JSON plus the ids it names. The engine
//! (`arqlet-runtime`) adds what only it knows (the content's revision, the mapping onto the view); the query-only WASM
//! module (`arqlet-query-wasm`) answers with it as it is.
//!
//! Request: `query` (text), optional `params` (object of `$name` values), optional `maxSteps`, `maxRows`, `maxHops`
//! (the execution limits of ADR 0021 item 11). Answer: `columns`, `rowCount`, `rows` (nodes as `{"node": id}`, edges as
//! `{"edge": id}`, maps as `{"map": {key: value}}`; every object in a row is one of the three), `nodes` and `edges` (the ids once each, in the order they first appear) and `graph` (the size of what
//! the query could see). Errors read `query <class>: message`.
//!
//! Demand (provisional, #278): with a payload source that loads on demand ([`PayloadSource::on_demand`]) a property that is
//! not known is never read as null. The answer is then `{ok: false, demand: {columns: [{on, key, kinds | ids}], rows:
//! {nodes, edges}, round}, error}` when something the query reads is missing, or `{ok: false, error, demandSize, maxDemand}`
//! when what it would load exceeds the limit (`maxDemand` cells, default [`DEFAULT_MAX_DEMAND`]). A `columns` entry asks
//! for one key of the elements of `kinds` (labels for `on: "nodes"`, types for `on: "edges"`), or of the listed `ids` when
//! few are missing (`maxDemandIds`, default [`DEFAULT_MAX_DEMAND_IDS`]), or of every element when it has neither; `rows`
//! asks for every property of the listed elements. The request's `round` (0 for the first) is returned incremented.
#![forbid(unsafe_code)]

use arqlet_model::Graph;
use arqlet_query::demand::{self, Target, Watching};
use arqlet_query::{execute, EdgeId, GraphStore, Limits, NodeId, Value as Cell};
use arqlet_query_model::{value_of, ModelStore, PayloadSource, VIRTUAL_KEYS};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// The answer and the ids it names.
pub struct Outcome {
    /// `{ok: true, columns, rowCount, rows, nodes, edges, graph}`, and `ignoredContent` when the payload named ids the
    /// graph does not have.
    pub answer: Value,
    /// The node ids in the rows, once each, in the order they first appear.
    pub nodes: Vec<String>,
    /// The edge ids in the rows, once each, in the order they first appear.
    pub edges: Vec<String>,
}

/// The most cells (elements times keys; for a row demand, elements) one demand may ask for unless the request says
/// `maxDemand` (provisional).
pub const DEFAULT_MAX_DEMAND: u64 = 100_000;

/// The most elements a column demand lists by id before it asks for the whole kind instead (`maxDemandIds`; provisional).
pub const DEFAULT_MAX_DEMAND_IDS: u64 = 256;

/// Runs the request `v` over `graph` with the properties of `payload`.
pub fn run(graph: &Graph, payload: &dyn PayloadSource, v: &Value) -> Result<Outcome, String> {
    let text = v["query"]
        .as_str()
        .ok_or("A query request needs the query text in `query`")?;
    let mut params = BTreeMap::new();
    match v.get("params") {
        None | Some(Value::Null) => {}
        Some(Value::Object(map)) => {
            for (name, value) in map {
                params.insert(
                    name.clone(),
                    value_of(value).map_err(|e| format!("query parameter ${name}: {e}"))?,
                );
            }
        }
        Some(_) => return Err("query `params` must be an object of values".into()),
    }
    let mut limits = Limits::default();
    let limit = |key: &str| -> Result<Option<u64>, String> {
        match v.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(n) => n
                .as_u64()
                .map(Some)
                .ok_or_else(|| format!("query {key} must be a whole number")),
        }
    };
    if let Some(n) = limit("maxSteps")? {
        limits.max_steps = n;
    }
    if let Some(n) = limit("maxRows")? {
        limits.max_rows = n.min(usize::MAX as u64) as usize;
    }
    if let Some(n) = limit("maxHops")? {
        limits.max_hops = n.min(u32::MAX as u64) as u32;
    }

    let store = ModelStore::new(graph, payload);
    let plan = arqlet_query_cypher::lower(text)
        .map_err(|e| format!("query {}: {}", e.class.as_str(), e.message))?;
    let failed = |e: arqlet_query::QueryError| format!("query {}: {}", e.class.as_str(), e.message);
    let result = if payload.on_demand() {
        match run_on_demand(&plan, &store, payload, &params, limits, v)? {
            Ok(result) => result,
            Err(demanded) => {
                return Ok(Outcome {
                    answer: demanded,
                    nodes: Vec::new(),
                    edges: Vec::new(),
                })
            }
        }
    } else {
        execute(&plan, &store, &params, limits).map_err(failed)?
    };

    /// The ids an answer names, each once, in the order they first appear.
    #[derive(Default)]
    struct Seen {
        node_set: BTreeSet<String>,
        nodes: Vec<String>,
        edge_set: BTreeSet<String>,
        edges: Vec<String>,
    }
    fn show(store: &ModelStore, v: &Cell, seen: &mut Seen) -> Value {
        match v {
            Cell::Null => Value::Null,
            Cell::Bool(b) => json!(b),
            Cell::Int(i) => json!(i),
            Cell::Float(f) => json!(f),
            Cell::String(s) => json!(s),
            Cell::List(items) => Value::Array(items.iter().map(|i| show(store, i, seen)).collect()),
            // Tagged like a node and an edge: a map with the key `node` is not mistaken for one.
            Cell::Map(entries) => json!({ "map": entries
                .iter()
                .map(|(k, v)| (k.clone(), show(store, v, seen)))
                .collect::<serde_json::Map<_, _>>() }),
            Cell::Node(n) => {
                let id = store.node_id(*n);
                if seen.node_set.insert(id.to_string()) {
                    seen.nodes.push(id.to_string());
                }
                json!({ "node": id })
            }
            Cell::Edge(e) => {
                let id = store.edge_id(*e);
                if seen.edge_set.insert(id.to_string()) {
                    seen.edges.push(id.to_string());
                }
                json!({ "edge": id })
            }
        }
    }
    let mut seen = Seen::default();
    let rows: Vec<Value> = result
        .rows
        .iter()
        .map(|row| Value::Array(row.iter().map(|c| show(&store, c, &mut seen)).collect()))
        .collect();

    let mut answer = json!({
        "ok": true,
        "columns": result.columns,
        "rowCount": rows.len(),
        "rows": rows,
        "nodes": seen.nodes,
        "edges": seen.edges,
        // What the query could see: the graph it was given (resolved edges only).
        "graph": {"nodes": graph.nodes.len(), "edges": store.edge_count()},
    });
    if store.ignored_payload() > 0 {
        answer["ignoredContent"] = json!(store.ignored_payload());
    }
    Ok(Outcome {
        answer,
        nodes: seen.nodes,
        edges: seen.edges,
    })
}

/// What the request asks of a demand: the limits and the round.
struct DemandRequest {
    max_cells: u64,
    max_ids: usize,
    round: u64,
}

fn demand_request(v: &Value) -> Result<DemandRequest, String> {
    let number = |key: &str, default: u64| -> Result<u64, String> {
        match v.get(key) {
            None | Some(Value::Null) => Ok(default),
            Some(n) => n
                .as_u64()
                .ok_or_else(|| format!("query {key} must be a whole number")),
        }
    };
    Ok(DemandRequest {
        max_cells: number("maxDemand", DEFAULT_MAX_DEMAND)?,
        max_ids: number("maxDemandIds", DEFAULT_MAX_DEMAND_IDS)?.min(usize::MAX as u64) as usize,
        round: number("round", 0)?,
    })
}

/// What a query needs loaded before it can answer: whole columns (`ids` empty and `kinds` as written), listed ones, and
/// every property of some elements.
#[derive(Default)]
struct Needs {
    /// (on, key) with the kinds asked (`None`: every element) or the ids missing.
    columns: Vec<(Target, String, Option<Vec<String>>, Option<Vec<String>>)>,
    rows_nodes: Vec<String>,
    rows_edges: Vec<String>,
    cells: u64,
}

impl Needs {
    fn is_empty(&self) -> bool {
        self.columns.is_empty() && self.rows_nodes.is_empty() && self.rows_edges.is_empty()
    }

    /// The answer: the demand, or the refusal when it is larger than the limit.
    fn answer(mut self, request: &DemandRequest) -> Value {
        if self.cells > request.max_cells {
            return json!({
                "ok": false,
                "error": format!(
                    "query demand refused: the properties it needs are {} cells (elements times keys), the limit is {} (maxDemand)",
                    self.cells, request.max_cells
                ),
                "demandSize": self.cells,
                "maxDemand": request.max_cells,
            });
        }
        self.columns.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
        let columns: Vec<Value> = self
            .columns
            .iter()
            .map(|(target, key, kinds, ids)| {
                let mut c = json!({"on": match target {Target::Nodes => "nodes", Target::Edges => "edges"}, "key": key});
                if let Some(kinds) = kinds {
                    c["kinds"] = json!(kinds);
                }
                if let Some(ids) = ids {
                    c["ids"] = json!(ids);
                }
                c
            })
            .collect();
        self.rows_nodes.sort();
        self.rows_edges.sort();
        let what: Vec<String> = self
            .columns
            .iter()
            .map(|c| c.1.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        json!({
            "ok": false,
            "error": format!(
                "query demand: properties not loaded yet (keys: {}; every property of {} nodes and {} edges)",
                what.join(", "), self.rows_nodes.len(), self.rows_edges.len()
            ),
            "demand": {
                "columns": columns,
                "rows": {"nodes": self.rows_nodes, "edges": self.rows_edges},
                "round": request.round + 1,
            },
            "demandSize": self.cells,
        })
    }
}

/// The query on a source that loads on demand: `Ok(Ok(result))` when everything it reads is known, `Ok(Err(answer))` with the
/// demand (or its refusal) when not, `Err` for a request that cannot be read or a query that fails with nothing missing.
///
/// First the keys the plan names (`demand::analyze`) are checked against what is known, and all of them are demanded at
/// once, with their kinds, before anything runs. Then the plan runs on a store that never reads an unknown property as a
/// value but remembers it. What it read and did not know is demanded as the properties of those elements when the plan
/// indexes by a computed key (the keys are not known: every property of the elements), else as the (key, ids) pairs. The
/// host loads and repeats; each round is a fresh, deterministic run.
fn run_on_demand(
    plan: &arqlet_query::Plan,
    store: &ModelStore,
    payload: &dyn PayloadSource,
    params: &BTreeMap<String, Cell>,
    limits: Limits,
    v: &Value,
) -> Result<Result<arqlet_query::ResultSet, Value>, String> {
    let request = demand_request(v)?;
    let analysis = demand::analyze(plan, params);

    let node_known = |n: NodeId, key: &str| {
        VIRTUAL_KEYS.contains(&key)
            || payload.node_known(store.node_id(n), store.node_label(n), key)
    };
    let edge_known = |e: EdgeId, key: &str| {
        VIRTUAL_KEYS.contains(&key) || payload.edge_known(store.edge_id(e), store.edge_type(e), key)
    };

    // The keys named in the query, before it runs.
    let mut needs = Needs::default();
    for k in &analysis.keys {
        if VIRTUAL_KEYS.contains(&k.key.as_str()) {
            continue;
        }
        let in_scope = |kind: &str| k.kinds.as_ref().is_none_or(|kinds| kinds.contains(kind));
        let (mut scope, mut missing) = (0u64, Vec::new());
        match k.target {
            Target::Nodes => {
                for i in 0..store.node_count() {
                    let n = NodeId(i as u32);
                    if in_scope(store.node_label(n)) {
                        scope += 1;
                        if !node_known(n, &k.key) {
                            missing.push(store.node_id(n).to_string());
                        }
                    }
                }
            }
            Target::Edges => {
                for i in 0..store.edge_count() {
                    let e = EdgeId(i as u32);
                    if in_scope(store.edge_type(e)) {
                        scope += 1;
                        if !edge_known(e, &k.key) {
                            missing.push(store.edge_id(e).to_string());
                        }
                    }
                }
            }
        }
        if missing.is_empty() {
            continue;
        }
        if missing.len() <= request.max_ids {
            needs.cells += missing.len() as u64;
            needs
                .columns
                .push((k.target, k.key.clone(), None, Some(missing)));
        } else {
            needs.cells += scope;
            let kinds = k
                .kinds
                .as_ref()
                .map(|kinds| kinds.iter().cloned().collect());
            needs.columns.push((k.target, k.key.clone(), kinds, None));
        }
    }
    if !needs.is_empty() {
        return Ok(Err(needs.answer(&request)));
    }

    // Then the run itself: what it reads and does not know.
    let watching = Watching::new(store, &node_known, &edge_known);
    let result = execute(plan, &watching, params, limits);
    let missed = watching.missed();
    if missed.is_empty() {
        return result
            .map(Ok)
            .map_err(|e| format!("query {}: {}", e.class.as_str(), e.message));
    }
    // A run that read an unknown property read null for it, and may have stopped or branched on that: its result or its
    // error is not an answer. Only the demand is.
    if analysis.dynamic {
        let mut rows_nodes = BTreeSet::new();
        let mut rows_edges = BTreeSet::new();
        for ids in missed.nodes.values() {
            rows_nodes.extend(ids.iter().map(|n| store.node_id(*n).to_string()));
        }
        for ids in missed.edges.values() {
            rows_edges.extend(ids.iter().map(|e| store.edge_id(*e).to_string()));
        }
        needs.cells = (rows_nodes.len() + rows_edges.len()) as u64;
        needs.rows_nodes = rows_nodes.into_iter().collect();
        needs.rows_edges = rows_edges.into_iter().collect();
    } else {
        for (key, ids) in &missed.nodes {
            needs.cells += ids.len() as u64;
            let ids = ids.iter().map(|n| store.node_id(*n).to_string()).collect();
            needs
                .columns
                .push((Target::Nodes, key.clone(), None, Some(ids)));
        }
        for (key, ids) in &missed.edges {
            needs.cells += ids.len() as u64;
            let ids = ids.iter().map(|e| store.edge_id(*e).to_string()).collect();
            needs
                .columns
                .push((Target::Edges, key.clone(), None, Some(ids)));
        }
    }
    Ok(Err(needs.answer(&request)))
}
