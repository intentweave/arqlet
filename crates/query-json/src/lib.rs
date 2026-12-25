//! Provisional (ADR 0021): the JSON request and answer of the operation `query`, without the layout engine.
//!
//! [`run`] takes a graph, a payload source and a request and gives the answer as JSON plus the ids it names. The engine
//! (`arqlet-runtime`) adds what only it knows (the content's revision, the mapping onto the view); the query-only WASM
//! module (`arqlet-query-wasm`) answers with it as it is.
//!
//! Request: `query` (text), optional `params` (object of `$name` values), optional `maxSteps`, `maxRows`, `maxHops`
//! (the execution limits of ADR 0021 item 11), optional `overBudget` (`"error"`, the default, or `"answer"`, provisional,
//! #351: when the work budget `maxSteps` (or `maxRows`) runs out in an expansion of the main pipeline, answer with the rows found so far instead of
//! the error, see [`arqlet_query::execute_partial`]; the answer then has `truncated`, `true` or `false`, and only then; `exceededBudget: true` is added when the answer is complete
//! but the operations after the expansion needed more than the budget, #406).
//!
//! Plans (provisional, #411): the request may start the query with `EXPLAIN` or say `explain: true`: the answer is then
//! `{ok: true, explain: true, plan, columns, rowCount: 0, rows: [], nodes: [], edges: [], graph}` and nothing runs. With
//! `plan: true` the query runs and the answer carries `plan` as well and `steps`, the steps of work the run counted (deterministic; left out for a source that loads on demand). `plan` is the text of [`arqlet_query::explain`]: the
//! operators, the way each variable-length step and each seek goes, and why a fast path was not taken. Without these fields
//! the answer is as before.
//! Answer: `columns`, `rowCount`, `rows` (nodes as `{"node": id}`, edges as
//! `{"edge": id}`, maps as `{"map": {key: value}}`, paths (#427) as `{"path": {"nodes": [{"node": id}, …], "relationships": [{"edge": id}, …]}}`; every object in a row is one of the four), `nodes` and `edges` (the ids once each, in the order they first appear) and `graph` (the size of what
//! the query could see). Errors read `query <class>: message`.
//!
//! Demand (provisional, #278): with a payload source that loads on demand ([`PayloadSource::on_demand`]) a property that is
//! not known is never read as null. The answer is then `{ok: false, demand: {columns: [{on, key, kinds | ids}], rows:
//! {nodes, edges}, round}, error}` when something the query reads is missing, or `{ok: false, error, demandSize, maxDemand}`
//! when what it would load exceeds the limit (`maxDemand` cells, default [`DEFAULT_MAX_DEMAND`]). A `columns` entry asks
//! for one key of the elements of `kinds` (labels for `on: "nodes"`, types for `on: "edges"`), or of the listed `ids` when
//! few are missing (`maxDemandIds`, default [`DEFAULT_MAX_DEMAND_IDS`]), or of every element when it has neither; `rows`
//! asks for every property of the listed elements. The request's `round` (0 for the first) is returned incremented.
//!
//! Text (provisional, #1185): with `format: "mermaid"` (and optional `maxNodes`, `maxChars`) the answer also carries
//! `mermaid: {text, nodes, edges, shown, total, cut?}`, a bounded flowchart of the graph part of the rows; see [`mermaid`].
//! Without `format` the answer is as before.
#![forbid(unsafe_code)]

pub mod mermaid;

use arqlet_model::read::GraphRead;
use arqlet_query::demand::{self, Anchors, Frontier, Target, Watching};
use arqlet_query::{
    execute_counted, execute_frontier, EdgeId, GraphStore, Limits, NodeId, Value as Cell,
};
use arqlet_query_model::{value_of, ModelIndex, ModelStore, PayloadSource, VIRTUAL_KEYS};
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

/// Provisional (#988): the request `{text, containment?}` of the operation `cypherGraph`: Cypher `CREATE` patterns read as a
/// graph literal (`arqlet_query_cypher::graph_literal`; nothing runs). The answer is `{ok: true, graph: {nodes, edges},
/// edgeLabels?, content?}`, the parts of an `import` (and of the try-it page's JSON), or `{ok: false, error, line, column,
/// offset}` with the place in the text of what is refused (1-based line and column in characters, `offset` in bytes).
pub fn cypher_graph(request: &Value) -> Value {
    let Some(text) = request.get("text").and_then(Value::as_str) else {
        return json!({"ok": false, "error": "cypherGraph needs `text`, the Cypher CREATE patterns"});
    };
    let containment = match request.get("containment") {
        None | Some(Value::Null) => "CONTAINS",
        Some(Value::String(s)) => s,
        Some(_) => {
            return json!({"ok": false, "error": "`containment` is the relationship type that means contains (a string)"})
        }
    };
    let graph = match arqlet_query_cypher::graph_literal(text, containment) {
        Ok(graph) => graph,
        Err(e) => {
            let before = &text[..e.offset.min(text.len())];
            let line = before.matches('\n').count() + 1;
            let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
            return json!({"ok": false, "error": format!("cypherGraph: {}", e.message), "line": line, "column": column, "offset": e.offset});
        }
    };
    let nodes: Vec<Value> = graph
        .nodes
        .iter()
        .map(|n| {
            let mut o = json!({"id": n.id, "kind": n.kind, "label": n.label});
            if let Some(p) = &n.parent {
                o["parentId"] = json!(p);
            }
            o
        })
        .collect();
    let edges: Vec<Value> = graph
        .edges
        .iter()
        .map(|e| json!({"id": e.id, "kind": e.kind, "source": e.source, "target": e.target}))
        .collect();
    let mut answer = json!({"ok": true, "graph": {"nodes": nodes, "edges": edges}});
    let labels: serde_json::Map<String, Value> = graph
        .edges
        .iter()
        .filter_map(|e| e.label.as_ref().map(|l| (e.id.clone(), json!(l))))
        .collect();
    if !labels.is_empty() {
        answer["edgeLabels"] = Value::Object(labels);
    }
    let table = |items: Vec<(&String, &BTreeMap<String, Cell>)>| -> serde_json::Map<String, Value> {
        items
            .into_iter()
            .filter(|(_, p)| !p.is_empty())
            .map(|(id, p)| {
                (
                    id.clone(),
                    Value::Object(p.iter().map(|(k, v)| (k.clone(), cell_json(v))).collect()),
                )
            })
            .collect()
    };
    let (n, e) = (
        table(graph.nodes.iter().map(|n| (&n.id, &n.props)).collect()),
        table(graph.edges.iter().map(|e| (&e.id, &e.props)).collect()),
    );
    if !n.is_empty() || !e.is_empty() {
        let mut content = serde_json::Map::new();
        for (k, t) in [("nodes", n), ("edges", e)] {
            if !t.is_empty() {
                content.insert(k.into(), Value::Object(t));
            }
        }
        answer["content"] = Value::Object(content);
    }
    answer
}

/// A literal value as JSON.
fn cell_json(v: &Cell) -> Value {
    match v {
        Cell::Null => Value::Null,
        Cell::Bool(b) => json!(b),
        Cell::Int(i) => json!(i),
        Cell::Float(f) => json!(f),
        Cell::String(s) => json!(s),
        Cell::List(l) => Value::Array(l.iter().map(cell_json).collect()),
        Cell::Map(m) => Value::Object(m.iter().map(|(k, v)| (k.clone(), cell_json(v))).collect()),
        // The reader makes no element or path.
        Cell::Node(_) | Cell::Edge(_) | Cell::Path(_) => Value::Null,
    }
}

/// Runs the request `v` over `graph` with the properties of `payload`.
pub fn run(
    graph: &impl GraphRead,
    payload: &dyn PayloadSource,
    v: &Value,
) -> Result<Outcome, String> {
    run_stoppable(graph, payload, v, None)
}

/// Provisional (ADR 0044, stage 8a): the nodes of a partial graph (a scope session's overlay) whose adjacency the graph holds only
/// in part, and the ids the store certified absent. See [`run_partial`].
#[derive(Clone, Debug, Default)]
pub struct PartialEnds {
    /// The ids of the nodes that are open ends: stubs whose adjacency no block has resolved.
    pub open: BTreeSet<String>,
    /// The ids a block declared the store does not have (certified absence): a query that names one of them by id needs no more.
    pub absent: BTreeSet<String>,
}

/// Provisional (ADR 0044, stage 8a): `run` over the graph of a partial session (members, stubs and the nodes of the blocks the host
/// loaded), with the open ends `ends` names. Request: as `run`, with `demand: {structure: true, maxDemand?}` and `round`.
///
/// A run that reads the edges of an open end (an expansion, a variable-length walk, `shortestPath`, `EXISTS`) is not an answer: its
/// answer is `{ok: false, error: "demand", demand: {blocks: [{on: "adjacency", ids, direction: "both"}], round}, demandSize,
/// steps}` with the ids of those nodes, once each, sorted, and the ids a plan names (`{id: 'x'}`) that the graph neither has nor
/// certified absent. More than `demand.maxDemand` ids (default 10 000) load nothing: `{ok: false, error: "demandTooLarge", ...}`.
/// The host loads the blocks and repeats the request with all of them and the demand's `round`. A run that reads no open end gives
/// the answer of `run`, with `completeness: {complete, rows?, reason?}`: `complete` is false (`rows: "subset"`, `reason: "scan"`)
/// when the plan scans nodes that no id names, because a scan ranges over the nodes the graph holds; `rows` is then `"subset"` for
/// a monotone plan and `"unknown"` for one with an aggregation, `OPTIONAL MATCH`, `LIMIT`, `SKIP`, `shortestPath` or `EXISTS`.
/// With `complete: true` the rows are those of the full graph up to row order and tie-breaks (the overlay orders by id, the full
/// graph by store order): a total `ORDER BY` gives the identical sequence. Only the first of the reasons (`scan`, `properties`)
/// is named.
///
/// Provisional (ADR 0044, addendum "the first page"): with `demand.onTooLarge: "page"` a demand over `maxDemand` is not refused:
/// the first `maxDemand` ids in id order are demanded, the others are left out of the page and carried in the demand answer as
/// `demand.leftOut = {n, ids}` (the host sends it back as `demand.leftOut`); their open ends are read and not demanded. The page
/// ends when nothing else is demanded, and its answer has `completeness: {complete: false, reason: "demandSize", rows: "subset" |
/// "unknown", page: {n, limit, left, leftIds, next: {n}}}`; `demand.after: next` asks for the next page. Without the key the
/// refusal is unchanged.
pub fn run_partial(
    graph: &impl GraphRead,
    payload: &dyn PayloadSource,
    ends: &PartialEnds,
    v: &Value,
    stop: Option<Stop>,
) -> Result<Outcome, String> {
    run_with(
        ModelStore::new(graph, payload).with_open_ends(&ends.open),
        graph,
        payload,
        v,
        stop,
        Some(ends),
    )
}

/// `run` that asks `stop` (provisional, #353).
pub fn run_stoppable(
    graph: &impl GraphRead,
    payload: &dyn PayloadSource,
    v: &Value,
    stop: Option<Stop>,
) -> Result<Outcome, String> {
    run_with(
        ModelStore::new(graph, payload),
        graph,
        payload,
        v,
        stop,
        None,
    )
}

/// Provisional (ADR 0039, step 1): a write query answered as a change, never applied: `{ok: true, applied: false,
/// change: {patch?, payload?}, counters: {...}, removed: {nodes, edges}}`. Request: `query`, optional `params`, `maxSteps`,
/// `maxRows`, `maxWrites` (default [`arqlet_query::write::DEFAULT_MAX_WRITES`]) and `idPrefix` (default `w`: the host passes
/// one that is a function of the revision it read, so that created ids are a function of revision, query and parameters).
/// `removed` lists every node and edge the change takes away (the subtrees and edges of deleted nodes included), so that a host
/// that holds content can drop it in the same change. The store is only read; the host commits the change to its database, then
/// applies it with `change` and the token it read at. A payload that loads on demand is refused: a write needs complete content.
pub fn write(
    graph: &impl GraphRead,
    payload: &dyn PayloadSource,
    v: &Value,
) -> Result<Value, String> {
    write_stoppable(graph, payload, v, None)
}

/// [`write`] that asks `stop` (see [`run_stoppable`]).
pub fn write_stoppable(
    graph: &impl GraphRead,
    payload: &dyn PayloadSource,
    v: &Value,
    stop: Option<Stop>,
) -> Result<Value, String> {
    write_with(&ModelStore::new(graph, payload), payload, v, stop)
}

/// [`write`] over an index the host kept for the graph (see [`run_indexed`]): no index is built for the call.
pub fn write_indexed(
    graph: &impl GraphRead,
    index: &ModelIndex,
    ignored: usize,
    payload: &dyn PayloadSource,
    v: &Value,
) -> Result<Value, String> {
    write_indexed_stoppable(graph, index, ignored, payload, v, None)
}

/// [`write_indexed`] that asks `stop`.
pub fn write_indexed_stoppable(
    graph: &impl GraphRead,
    index: &ModelIndex,
    ignored: usize,
    payload: &dyn PayloadSource,
    v: &Value,
    stop: Option<Stop>,
) -> Result<Value, String> {
    write_with(
        &ModelStore::with_index(graph, index, payload, ignored),
        payload,
        v,
        stop,
    )
}

fn write_with(
    store: &ModelStore<'_, impl GraphRead>,
    payload: &dyn PayloadSource,
    v: &Value,
    stop: Option<Stop>,
) -> Result<Value, String> {
    if payload.on_demand() {
        return Err(
            "query unsupported: a write needs the content complete, and this one loads on demand"
                .into(),
        );
    }
    let text = v["query"]
        .as_str()
        .ok_or("A write request needs the query text in `query`")?;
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
    let mut limits = Limits {
        stop,
        ..Limits::default()
    };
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
    let max_writes = limit("maxWrites")?.map_or(arqlet_query::write::DEFAULT_MAX_WRITES, |n| {
        n.min(usize::MAX as u64) as usize
    });
    let prefix = match v.get("idPrefix") {
        None | Some(Value::Null) => "w",
        Some(Value::String(s)) => s.as_str(),
        Some(_) => return Err("query idPrefix must be a string".into()),
    };
    let change = arqlet_query_cypher::run_write(text, store, &params, limits, prefix, max_writes)
        .map_err(|e| format!("query {}: {}", e.class.as_str(), e.message))?;
    let c = change.counters;
    Ok(json!({
        "ok": true,
        "applied": false,
        "change": arqlet_query_model::change_to_json(&change)?,
        "counters": {"nodesCreated": c.nodes_created, "relationshipsCreated": c.relationships_created,
            "propertiesSet": c.properties_set, "nodesDeleted": c.nodes_deleted,
            "relationshipsDeleted": c.relationships_deleted},
        "removed": {"nodes": change.removed_nodes, "edges": change.removed_edges},
    }))
}

/// Provisional (#353): the function a host gives to be asked every [`arqlet_query::STOP_EVERY`] steps of the executor whether the
/// call was cancelled; a query it stops fails with the error `query limit: cancelled`.
pub type Stop = fn() -> bool;

/// `run` over an index the host kept for `graph` (see [`ModelIndex`]) and the count of payload entries that name ids the graph
/// does not have ([`ModelIndex::ignored_payload`]): nothing in it grows with the graph. The same answer as `run`.
pub fn run_indexed(
    graph: &impl GraphRead,
    index: &ModelIndex,
    ignored: usize,
    payload: &dyn PayloadSource,
    v: &Value,
) -> Result<Outcome, String> {
    run_indexed_stoppable(graph, index, ignored, payload, v, None)
}

/// `run_indexed` that asks `stop` (provisional, #353).
pub fn run_indexed_stoppable(
    graph: &impl GraphRead,
    index: &ModelIndex,
    ignored: usize,
    payload: &dyn PayloadSource,
    v: &Value,
    stop: Option<Stop>,
) -> Result<Outcome, String> {
    run_with(
        ModelStore::with_index(graph, index, payload, ignored),
        graph,
        payload,
        v,
        stop,
        None,
    )
}

fn run_with(
    store: ModelStore<'_, impl GraphRead>,
    graph: &impl GraphRead,
    payload: &dyn PayloadSource,
    v: &Value,
    stop: Option<Stop>,
    ends: Option<&PartialEnds>,
) -> Result<Outcome, String> {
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
    let mut limits = Limits {
        stop,
        ..Limits::default()
    };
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

    let partial = match v.get("overBudget") {
        None | Some(Value::Null) => false,
        Some(Value::String(s)) if s == "error" => false,
        Some(Value::String(s)) if s == "answer" => true,
        Some(_) => return Err("query overBudget must be \"error\" or \"answer\"".into()),
    };
    let flag = |key: &str| -> Result<bool, String> {
        match v.get(key) {
            None | Some(Value::Null) => Ok(false),
            Some(Value::Bool(b)) => Ok(*b),
            Some(_) => Err(format!("query {key} must be true or false")),
        }
    };
    let mermaid = mermaid::options(v)?;
    let (prefixed, text) = arqlet_query_cypher::split_explain(text);
    let explain_only = prefixed || flag("explain")?;
    if explain_only && mermaid.is_some() {
        return Err("query format \"mermaid\" draws rows, and EXPLAIN has none".into());
    }
    let want_plan = explain_only || flag("plan")?;
    let plan = arqlet_query_cypher::lower(&text)
        .map_err(|e| format!("query {}: {}", e.class.as_str(), e.message))?;
    let plan_text = want_plan.then(|| arqlet_query::explain(&plan, &store, &params));
    if explain_only {
        // `EXPLAIN` (or `explain: true`): the plan, no rows, nothing run (provisional, #411).
        return Ok(Outcome {
            answer: json!({
                "ok": true,
                "explain": true,
                "plan": plan_text,
                "columns": plan.columns.iter().map(|c| c.name.clone()).collect::<Vec<_>>(),
                "rowCount": 0,
                "rows": [],
                "nodes": [],
                "edges": [],
                "graph": {"nodes": graph.node_count(), "edges": store.edge_count()},
            }),
            nodes: Vec::new(),
            edges: Vec::new(),
        });
    }
    let failed = |e: arqlet_query::QueryError| format!("query {}: {}", e.class.as_str(), e.message);
    let mut steps: Option<u64> = None;
    // Stage 8a: on a partial graph the plan's scans say what the answer is about, and the run says which open ends it read.
    let structure = match ends {
        Some(ends) => Some((
            structure_request(v)?,
            demand::scan_anchors(&plan, &params),
            ends,
        )),
        None => None,
    };
    if structure.is_none()
        && (v.get("continued").is_some_and(|c| !c.is_null())
            || v["demand"]["continuation"].as_bool() == Some(true))
    {
        return Err(
            "query demand.continuation and `continued` need a scope session with demand.structure"
                .into(),
        );
    }
    // Provisional (ADR 0052): a walk the store can run, when the request opts in. A payload that loads on demand has none.
    let lifted = match &structure {
        Some((request, _, _)) if request.continuation && !payload.on_demand() => {
            arqlet_query_cypher::reach::lift(&plan, &params, limits.max_hops)
        }
        _ => None,
    };
    let (result, truncated, exceeded) = if payload.on_demand() {
        match run_on_demand(
            &plan,
            &store,
            payload,
            &params,
            limits,
            partial,
            v,
            structure.as_ref(),
        )? {
            Ok(result) => result,
            Err(demanded) => {
                return Ok(Outcome {
                    answer: demanded,
                    nodes: Vec::new(),
                    edges: Vec::new(),
                })
            }
        }
    } else if let Some((request, anchors, ends)) = &structure {
        let answered = |answer: Value| {
            Ok(Outcome {
                answer,
                nodes: Vec::new(),
                edges: Vec::new(),
            })
        };
        // Provisional (ADR 0052): the rows the host's store gave for the walk replace it. They are checked against the plan first
        // (a claim of the store, like a block: certified for consistency, not for truth); then blocks are demanded for the row ids
        // only, and the rest of the plan runs on the rows as on a set of nodes.
        let mut rewritten: Option<arqlet_query::Plan> = None;
        if let Some(c) = &request.continued {
            let Some(lift) = &lifted else {
                return answered(continuation_mismatch(
                    "this query has no continuation (it is not a walk the store can run)",
                ));
            };
            let ids = match check_continued(c, &lift.reach) {
                Ok(ids) => ids,
                Err(message) => return answered(continuation_mismatch(&message)),
            };
            if let Some(more) = &c.more {
                return answered(next_page(request, lift, more));
            }
            // The rows the graph does not hold with their adjacency: a stub (an open end), or a node of no block yet.
            let need: BTreeSet<String> = ids
                .iter()
                .filter(|id| {
                    !ends.absent.contains(*id) && (!store.has_node(id) || ends.open.contains(*id))
                })
                .cloned()
                .collect();
            if let Some(demanded) = demand_for(&store, need.clone(), need, ends, request, 0) {
                return answered(demanded);
            }
            rewritten = Some(lift.rewrite(&ids));
        }
        let run_plan = rewritten.as_ref().unwrap_or(&plan);
        let (result, counted, frontier) =
            execute_frontier(run_plan, &store, &params, limits, partial);
        // A run the host cancelled answers the cancel, not a demand the host no longer wants.
        if !stopped(&result) && rewritten.is_none() {
            if let Some(mut demanded) =
                structure_demand(&store, &frontier, anchors, ends, request, counted)
            {
                // The first round of a liftable walk offers the store's way beside the blocks.
                if let (Some(lift), 0, true) =
                    (&lifted, request.round, demanded["error"] == "demand")
                {
                    demanded["demand"]["continue"] = continue_step(request, &lift.reach, 1, None);
                }
                return answered(demanded);
            }
        }
        steps = Some(counted);
        result.map_err(failed)?
    } else {
        let (result, counted) = if partial {
            execute_counted(&plan, &store, &params, limits, true)
        } else {
            execute_counted(&plan, &store, &params, limits, false)
        };
        steps = Some(counted);
        result.map_err(failed)?
    };

    /// The ids an answer names, each once, in the order they first appear.
    #[derive(Default)]
    struct Seen {
        node_set: BTreeSet<String>,
        nodes: Vec<String>,
        edge_set: BTreeSet<String>,
        edges: Vec<String>,
    }
    fn show(store: &ModelStore<'_, impl GraphRead>, v: &Cell, seen: &mut Seen) -> Value {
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
            // A path names its nodes and its edges in order, each as a node and an edge are shown, under the key `path`.
            Cell::Path(p) => {
                let nodes = p
                    .nodes
                    .iter()
                    .map(|n| show(store, &Cell::Node(*n), seen))
                    .collect::<Vec<_>>();
                let edges = p
                    .edges
                    .iter()
                    .map(|e| show(store, &Cell::Edge(*e), seen))
                    .collect::<Vec<_>>();
                json!({ "path": { "nodes": nodes, "relationships": edges } })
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
        "graph": {"nodes": graph.node_count(), "edges": store.edge_count()},
    });
    if partial {
        answer["truncated"] = json!(truncated);
        if exceeded {
            answer["exceededBudget"] = json!(true);
        }
    }
    if let Some(text) = plan_text {
        answer["plan"] = json!(text);
        // With the plan, the steps the run counted (the deterministic measure of its work); not for a source that loads on demand.
        if let Some(steps) = steps {
            answer["steps"] = json!(steps);
        }
    }
    if store.ignored_payload() > 0 {
        answer["ignoredContent"] = json!(store.ignored_payload());
    }
    if let Some((request, anchors, _)) = &structure {
        // No open end was read: the rows are what the graph the run saw holds. They are the full graph's unless a scan ranged over
        // the nodes of a part (the runtime adds the revision, the rounds and what it loaded). Over a scan the rows are a subset of
        // the full graph's only for a monotone plan; with an aggregation, `OPTIONAL MATCH`, `LIMIT`, `SKIP`, `shortestPath` or an
        // existence test, a missing node can change a row or add one, so nothing is claimed ("unknown", a known 8a gap: stage 8c
        // refuses or demands it). The same holds for the ids a page left out (`onTooLarge: "page"`): the run read their open ends.
        let class = if anchors.non_monotone {
            "unknown"
        } else {
            "subset"
        };
        let left = request.left_read.borrow();
        let mut record = if !left.is_empty() {
            json!({"complete": false, "rows": class, "reason": "demandSize"})
        } else if anchors.unanchored {
            json!({"complete": false, "rows": class, "reason": "scan"})
        } else {
            json!({"complete": true})
        };
        if request.paging && (!left.is_empty() || request.page > 1) {
            record["page"] = if left.is_empty() {
                json!({"n": request.page, "left": 0})
            } else {
                json!({"n": request.page, "limit": request.max_ids, "left": left.len(),
                       "leftIds": left.iter().take(32).collect::<Vec<_>>(),
                       "next": {"n": request.page, "q": request.query_hash}})
            };
        }
        answer["completeness"] = record;
        if request.continuation {
            // Which path ran (ADR 0052): a measurement cannot mistake the store's walk for the blocks'.
            answer["continuation"] = if request.continued.is_some() {
                json!({"used": true})
            } else if lifted.is_none() {
                json!({"used": false, "reason": "notLifted"})
            } else if request.round == 0 {
                json!({"used": false, "reason": "noWalk"})
            } else {
                json!({"used": false, "reason": "blocks"})
            };
        }
    }
    if let Some(options) = mermaid {
        let incomplete = truncated || answer["completeness"]["complete"] == false;
        answer["mermaid"] = mermaid::render(&store, &result.rows, options, incomplete)?;
    }
    Ok(Outcome {
        answer,
        nodes: seen.nodes,
        edges: seen.edges,
    })
}

/// Whether the run ended because the host's `stop` said so.
fn stopped<T>(result: &Result<T, arqlet_query::QueryError>) -> bool {
    matches!(result, Err(e) if e.message == arqlet_query::CANCELLED)
}

/// What a request for the structure demand of a partial graph asks (stage 8a).
struct StructureRequest {
    /// The most ids one demand may name.
    max_ids: usize,
    round: u64,
    /// `onTooLarge: "page"` (ADR 0044, addendum "the first page"): a demand over `max_ids` is cut to its first `max_ids` ids instead
    /// of refused.
    paging: bool,
    /// The page the request is for (1 for the first), from `leftOut.n` or `after.n + 1`.
    page: u64,
    /// The ids earlier rounds of the page left out (`leftOut.ids`): their open ends are read and not demanded.
    left_out: BTreeSet<String>,
    /// Set by `structure_demand` when the run reads no more to demand: the left-out ids it still read as open ends, or that
    /// the graph neither has nor certified absent (a plan that names them, or a forged set).
    left_read: std::cell::RefCell<Vec<String>>,
    /// The most ids (and bytes of ids) a left-out set may hold; over it the page answers `leftOutTooLarge`.
    max_left: usize,
    /// A hash of the query text, carried in the page's tokens so that a token of another query is refused.
    query_hash: String,
    /// `demand.continuation: true` (ADR 0052, provisional): offer the walk of a liftable query to the store and report `progress`.
    continuation: bool,
    /// The most rows one `continue` call returns (`demand.maxDemand`, default [`DEFAULT_PAGE_DEMAND`]).
    continue_limit: usize,
    /// The rows the host's store gave for the walk (`continued`), as the host sent them; checked against the plan before they are used.
    continued: Option<Continued>,
}

/// `continued: {token, rows, more?, ran}` of a request (ADR 0052, provisional).
struct Continued {
    /// The plan hash `p` of the token.
    plan_hash: Option<String>,
    rows: Vec<Value>,
    more: Option<Value>,
}

/// The most ids of a left-out set unless the request says `demand.maxLeftOut` (provisional).
pub const DEFAULT_MAX_LEFT_OUT: usize = 10_000;
/// The most bytes of ids in a left-out set (provisional).
pub const MAX_LEFT_OUT_BYTES: usize = 1 << 20;
/// The default `maxDemand` of a page when the request names none (provisional; a sweep on an idle machine is open).
pub const DEFAULT_PAGE_DEMAND: usize = 1_000;
/// The largest page number a token may carry.
const MAX_PAGE_NUMBER: u64 = 1_000_000;

/// FNV-1a over the query text, in `u64` (identical on every platform), as 16 hex digits.
fn query_hash(v: &Value) -> String {
    fnv(v["query"].as_str().unwrap_or_default())
}

/// FNV-1a over the bytes of `text`, in `u64`, as 16 hex digits.
fn fnv(text: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// The `progress` record of an answer to a request with `demand.continuation: true` on a scope session (ADR 0052 section 6,
/// provisional): where the query stands, in one place with a fixed meaning. It adds no fact the answer lacks: `phase` says what the host
/// does next (`blocks`: load `demand.blocks`; `store`: run `demand.continue`, or load the blocks; `resume`: `page.next` continues the
/// answer; `done`), `reason` why, `round` the round the answer is of, `pending.blocks` the ids of the demand, and `store` is what the
/// store reported (`continued.ran`), passed through. An `estimate` is a lower bound (`atLeast`, never exact) from the ids a page left
/// out. It holds no time, and it is a function of the request and the answer: no clock, thread count or platform call.
pub fn progress(request: &Value, answer: &Value) -> Value {
    let mut record = serde_json::Map::new();
    let page_left =
        |n: usize| json!({"kind": "blocks", "value": n, "bound": "atLeast", "exact": false});
    if answer["error"] == "demand" {
        let demand = &answer["demand"];
        let (phase, reason) = if demand["continue"].is_object() {
            ("store", "continuation")
        } else if demand["leftOut"].is_object() {
            ("blocks", "page")
        } else {
            ("blocks", "frontier")
        };
        record.insert("phase".into(), json!(phase));
        record.insert("reason".into(), json!(reason));
        record.insert("round".into(), demand["round"].clone());
        record.insert("pending".into(), json!({"blocks": answer["demandSize"]}));
        if reason == "page" {
            let left = demand["leftOut"]["ids"].as_array().map_or(0, Vec::len);
            record.insert("estimate".into(), page_left(left));
        }
    } else {
        let round = request["round"].as_u64().unwrap_or(0);
        record.insert("round".into(), json!(round));
        record.insert("pending".into(), json!({}));
        let page = &answer["completeness"]["page"];
        if page["next"].is_object() {
            record.insert("phase".into(), json!("resume"));
            record.insert("reason".into(), json!("page"));
            let left = page["left"].as_u64().unwrap_or(0) as usize;
            record.insert("estimate".into(), page_left(left));
        } else {
            record.insert("phase".into(), json!("done"));
        }
    }
    let ran = &request["continued"]["ran"];
    if let (Some(statements), Some(levels)) = (ran["statements"].as_u64(), ran["levels"].as_u64()) {
        record.insert(
            "store".into(),
            json!({"statements": statements, "levels": levels}),
        );
    }
    Value::Object(record)
}

/// `demand.continue` (ADR 0052, provisional): the plan the store may run and the token that binds it to this query, this plan and (set
/// by the runtime) the session's store revision; `n` is the round of the demand it is part of. `after` is the cursor of the next page.
fn continue_step(
    request: &StructureRequest,
    reach: &arqlet_query_cypher::reach::Reach,
    n: u64,
    after: Option<&Value>,
) -> Value {
    let mut plan = json!({
        "op": "reach",
        "from": [{"id": reach.from, "level": 0}],
        "direction": match reach.direction {
            arqlet_query::Direction::In => "in",
            _ => "out",
        },
        "types": reach.types,
        "hops": reach.hops,
    });
    if let Some(kind) = &reach.end_kind {
        plan["endKinds"] = json!([kind]);
    }
    let mut step = json!({
        "token": {"q": request.query_hash, "p": fnv(&reach.canonical()), "n": n},
        "plan": plan,
        "limit": request.continue_limit,
    });
    if let Some(after) = after {
        step["after"] = after.clone();
    }
    step
}

fn continuation_mismatch(message: &str) -> Value {
    json!({
        "ok": false,
        "error": "continuationMismatch",
        "message": format!("the rows of demand.continue do not fit the plan: {message}"),
    })
}

/// The rows of `continued` against the plan the engine lowers at this state (ADR 0052): the plan hash of the token, every row an id at a
/// level above the frontier's and within the bound, of the asked kind, in (level, id by bytes) order, no id twice, and a cursor that
/// names the last row. The ids, in order; the reason in the `Err`.
fn check_continued(
    c: &Continued,
    reach: &arqlet_query_cypher::reach::Reach,
) -> Result<Vec<String>, String> {
    if c.plan_hash.as_deref() != Some(fnv(&reach.canonical()).as_str()) {
        return Err("the token is of another plan".into());
    }
    let mut ids: Vec<String> = Vec::with_capacity(c.rows.len());
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut last: Option<(u64, &str)> = None;
    for row in &c.rows {
        let id = row
            .get("id")
            .and_then(Value::as_str)
            .ok_or("a row has no id")?;
        let level = row
            .get("level")
            .and_then(Value::as_u64)
            .ok_or("a row has no level")?;
        if level == 0 || level > u64::from(reach.hops) {
            return Err(format!(
                "the level {level} of {id:?} is not within 1 to {}",
                reach.hops
            ));
        }
        if let Some(kind) = &reach.end_kind {
            if row.get("kind").and_then(Value::as_str) != Some(kind.as_str()) {
                return Err(format!("{id:?} is not of the kind {kind:?}"));
            }
        }
        if last.is_some_and(|(l, i)| (level, id.as_bytes()) <= (l, i.as_bytes())) {
            return Err(format!(
                "{id:?} is out of (level, id) order, or the row is twice"
            ));
        }
        if !seen.insert(id) {
            return Err(format!("{id:?} is in the rows twice"));
        }
        last = Some((level, id));
        ids.push(id.to_string());
    }
    if let Some(more) = &c.more {
        let after = &more["after"];
        let at_end = last.is_some_and(|(l, i)| {
            after.get("level").and_then(Value::as_u64) == Some(l)
                && after.get("id").and_then(Value::as_str) == Some(i)
        });
        if !at_end {
            return Err("`more.after` is not the last row".into());
        }
    }
    Ok(ids)
}

/// The next page of the walk: the rows so far were accepted and the store has more (`more`): ask for them with the cursor (ADR 0052).
fn next_page(
    request: &StructureRequest,
    lift: &arqlet_query_cypher::reach::Lift,
    more: &Value,
) -> Value {
    let round = request.round.saturating_add(1);
    json!({
        "ok": false,
        "error": "demand",
        "demand": {
            "blocks": [],
            "round": round,
            "continue": continue_step(request, &lift.reach, round, more.get("after")),
        },
        "demandSize": 0,
        "steps": 0,
    })
}

/// `demand: {structure: true, maxDemand?, onTooLarge?, leftOut?, after?}` and `round`. The other keys of the ADR's request
/// (`maxRounds`, `maxOverlay`) are stage 8b: a request that names them is refused, not ignored. `leftOut` and `after` (the first
/// page's state and cursor, see [`run_partial`]) are only good with `onTooLarge: "page"`.
fn structure_request(v: &Value) -> Result<StructureRequest, String> {
    let demand = v
        .get("demand")
        .filter(|d| !d.is_null())
        .and_then(Value::as_object)
        .ok_or("query `demand` must be an object ({structure: true, maxDemand?})")?;
    if let Some(key) = demand.keys().find(|k| {
        !matches!(
            k.as_str(),
            "structure"
                | "maxDemand"
                | "onTooLarge"
                | "leftOut"
                | "after"
                | "maxLeftOut"
                | "continuation"
        )
    }) {
        // The text of 8a, unchanged: a request without the page keys is refused with the same bytes as before.
        return Err(format!(
            "query demand.{key} is not supported yet (stage 8a takes `structure` and `maxDemand`)"
        ));
    }
    let paging = match demand.get("onTooLarge") {
        None | Some(Value::Null) => false,
        Some(Value::String(s)) if s == "refuse" => false,
        Some(Value::String(s)) if s == "page" => true,
        Some(_) => return Err("query demand.onTooLarge must be \"refuse\" or \"page\"".into()),
    };
    let max_ids = match demand.get("maxDemand") {
        None | Some(Value::Null) if paging => DEFAULT_PAGE_DEMAND,
        None | Some(Value::Null) => 10_000,
        Some(n) => n
            .as_u64()
            .ok_or("query demand.maxDemand must be a whole number")?
            .min(usize::MAX as u64) as usize,
    };
    let present = |key: &str| demand.get(key).filter(|d| !d.is_null());
    if !paging
        && (present("leftOut").is_some()
            || present("after").is_some()
            || present("maxLeftOut").is_some())
    {
        return Err(
            "query demand.leftOut, demand.after and demand.maxLeftOut need demand.onTooLarge: \"page\""
                .into(),
        );
    }
    let max_left = match present("maxLeftOut") {
        None => DEFAULT_MAX_LEFT_OUT,
        Some(n) => n
            .as_u64()
            .ok_or("query demand.maxLeftOut must be a whole number")?
            .min(usize::MAX as u64) as usize,
    };
    let query_hash = query_hash(v);
    // A token (`leftOut`, `after`) names the store revision it was made at (compared by the runtime), the query it was made for,
    // and its page number (bounded: a client's number is not trusted).
    let token = |token: &Value, what: &str| -> Result<u64, String> {
        if token.get("storeRevision").is_none_or(Value::is_null) {
            return Err(format!("query demand.{what}.storeRevision is required"));
        }
        if token.get("q").and_then(Value::as_str) != Some(query_hash.as_str()) {
            return Err(format!(
                "query demand.{what} is of another query (its `q` is not this query's)"
            ));
        }
        let n = token
            .get("n")
            .and_then(Value::as_u64)
            .filter(|n| (1..=MAX_PAGE_NUMBER).contains(n))
            .ok_or_else(|| {
                format!("query demand.{what}.n must be a whole number from 1 to {MAX_PAGE_NUMBER}")
            })?;
        Ok(n)
    };
    if paging && max_ids == 0 {
        return Err(
            "query demand.onTooLarge: \"page\" needs demand.maxDemand of at least 1".into(),
        );
    }
    let mut page = 1;
    let mut left_out = BTreeSet::new();
    if let Some(after) = present("after") {
        page = token(after, "after")? + 1;
    }
    // With both, the left-out set wins: it is the state of the page being built, the cursor only starts it.
    if let Some(left) = present("leftOut") {
        page = token(left, "leftOut")?;
        let ids = left
            .get("ids")
            .and_then(Value::as_array)
            .ok_or("query demand.leftOut.ids must be a list of ids")?;
        if ids.len() > max_left {
            return Err(format!(
                "query demand.leftOut holds {} ids, over the limit of {max_left} (maxLeftOut)",
                ids.len()
            ));
        }
        for id in ids {
            left_out.insert(
                id.as_str()
                    .ok_or("query demand.leftOut.ids must be a list of ids")?
                    .to_string(),
            );
        }
    }
    let continuation = match present("continuation") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err("query demand.continuation must be true or false".into()),
    };
    let continue_limit = match demand.get("maxDemand") {
        None | Some(Value::Null) => DEFAULT_PAGE_DEMAND,
        Some(_) => max_ids.max(1),
    };
    let continued = match v.get("continued").filter(|c| !c.is_null()) {
        None => None,
        Some(_) if !continuation => {
            return Err("query `continued` needs demand.continuation: true".into())
        }
        Some(c) => {
            let t = c
                .get("token")
                .filter(|t| t.is_object())
                .ok_or("query continued.token must be the token of demand.continue")?;
            token(t, "continued")?;
            let rows = c
                .get("rows")
                .and_then(Value::as_array)
                .ok_or("query continued.rows must be a list of rows")?
                .clone();
            Some(Continued {
                plan_hash: t.get("p").and_then(Value::as_str).map(str::to_string),
                rows,
                more: c.get("more").filter(|m| !m.is_null()).cloned(),
            })
        }
    };
    let round = match v.get("round") {
        None | Some(Value::Null) => 0,
        Some(n) => n.as_u64().ok_or("query round must be a whole number")?,
    };
    Ok(StructureRequest {
        max_ids,
        round,
        paging,
        page,
        left_out,
        left_read: Default::default(),
        max_left,
        query_hash,
        continuation,
        continue_limit,
        continued,
    })
}

/// The demand of a run on a partial graph (stage 8a), or `None` when it read no open end and every id the plan names is known: the
/// adjacency of the nodes it read through an open end, and the ids it names that the graph neither has nor certified absent, once
/// each, sorted. The run's rows or error are not an answer when this is `Some`.
fn structure_demand(
    store: &ModelStore<'_, impl GraphRead>,
    frontier: &Frontier,
    anchors: &Anchors,
    ends: &PartialEnds,
    request: &StructureRequest,
    steps: u64,
) -> Option<Value> {
    let mut ids: BTreeSet<String> = frontier
        .nodes
        .iter()
        .map(|n| store.node_id(*n).to_string())
        .collect();
    ids.extend(
        anchors
            .ids
            .iter()
            .filter(|id| !store.has_node(id) && !ends.absent.contains(*id))
            .cloned(),
    );
    let read: BTreeSet<String> = frontier
        .nodes
        .iter()
        .map(|n| store.node_id(*n).to_string())
        .collect();
    demand_for(store, ids, read, ends, request, steps)
}

/// The demand for `ids` (the blocks to load), where `read` are the open ends the run read (all of them, also the ones a page left
/// out). Shared by the demand of a run and the demand for the rows of a continued walk (ADR 0052).
fn demand_for(
    store: &ModelStore<'_, impl GraphRead>,
    mut ids: BTreeSet<String>,
    read: BTreeSet<String>,
    ends: &PartialEnds,
    request: &StructureRequest,
    steps: u64,
) -> Option<Value> {
    // The first page: ids an earlier round of the page left out are read and not demanded; what is still open of them is told.
    let mut left_out = request.left_out.clone();
    if request.paging {
        ids.retain(|id| !left_out.contains(id));
    }
    if ids.is_empty() {
        // What a left-out id still stands for: an open end the run read, or an id the graph neither has nor certified absent (a plan
        // that names it, or an id nobody can vouch for: the answer must not be complete then).
        let mut read = read
            .into_iter()
            .filter(|id| left_out.contains(id))
            .collect::<BTreeSet<_>>();
        read.extend(
            left_out
                .iter()
                .filter(|id| !store.has_node(id) && !ends.absent.contains(*id))
                .cloned(),
        );
        *request.left_read.borrow_mut() = read.into_iter().collect();
        return None;
    }
    let mut size = ids.len();
    if size > request.max_ids {
        if !request.paging {
            return Some(json!({
                "ok": false,
                "error": "demandTooLarge",
                "message": "the demand is over the limit; nothing is loaded",
                "demandSize": size,
                "maxDemand": request.max_ids,
                "steps": steps,
            }));
        }
        // The first `max_ids` ids in id order are demanded, the rest are left out of this page.
        let cut = ids
            .iter()
            .nth(request.max_ids)
            .cloned()
            .expect("more than max_ids ids");
        let rest = ids.split_off(&cut);
        left_out.extend(rest);
        size = ids.len();
    }
    let mut answer = json!({
        "ok": false,
        "error": "demand",
        "demand": {
            "blocks": [{"on": "adjacency", "ids": ids, "direction": "both"}],
            "round": request.round.saturating_add(1),
        },
        "demandSize": size,
        "steps": steps,
    });
    if !left_out.is_empty() {
        let bytes: usize = left_out.iter().map(String::len).sum();
        if left_out.len() > request.max_left || bytes > MAX_LEFT_OUT_BYTES {
            return Some(json!({
                "ok": false,
                "error": "leftOutTooLarge",
                "message": "the ids this page leaves out are over the limit; ask with a smaller query or a larger maxLeftOut",
                "leftOut": left_out.len(),
                "maxLeftOut": request.max_left,
                "leftOutBytes": bytes,
                "maxLeftOutBytes": MAX_LEFT_OUT_BYTES,
                "demandSize": size,
                "steps": steps,
            }));
        }
        answer["demand"]["leftOut"] =
            json!({"n": request.page, "ids": left_out, "q": request.query_hash});
    }
    Some(answer)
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

/// How one key is asked for.
enum Ask {
    /// The listed elements.
    Ids(BTreeSet<String>),
    /// Every element of the kinds (`None`: of any kind); `scope` is how many that is.
    Kinds(Option<Vec<String>>, u64),
}

/// What a query needs loaded before it can answer: columns by (target, key), and every property of some elements.
#[derive(Default)]
struct Needs {
    columns: BTreeMap<(Target, String), Ask>,
    rows_nodes: Vec<String>,
    rows_edges: Vec<String>,
}

impl Needs {
    /// The cells it asks for: the elements listed, the elements of the kinds, the rows.
    fn cells(&self) -> u64 {
        self.columns
            .values()
            .map(|a| match a {
                Ask::Ids(ids) => ids.len() as u64,
                Ask::Kinds(_, scope) => *scope,
            })
            .sum::<u64>()
            + (self.rows_nodes.len() + self.rows_edges.len()) as u64
    }

    /// The answer: the demand, or the refusal when it is larger than the limit.
    fn answer(mut self, request: &DemandRequest) -> Value {
        let cells = self.cells();
        if cells > request.max_cells {
            return json!({
                "ok": false,
                "error": format!(
                    "query demand refused: the properties it needs are {cells} cells (elements times keys), the limit is {} (maxDemand)",
                    request.max_cells
                ),
                "demandSize": cells,
                "maxDemand": request.max_cells,
            });
        }
        let columns: Vec<Value> = self
            .columns
            .iter()
            .map(|((target, key), ask)| {
                let mut c = json!({"on": match target {Target::Nodes => "nodes", Target::Edges => "edges"}, "key": key});
                match ask {
                    Ask::Ids(ids) => c["ids"] = json!(ids),
                    Ask::Kinds(Some(kinds), _) => c["kinds"] = json!(kinds),
                    Ask::Kinds(None, _) => {}
                }
                c
            })
            .collect();
        self.rows_nodes.sort();
        self.rows_edges.sort();
        let what: Vec<&str> = self
            .columns
            .keys()
            .map(|(_, k)| k.as_str())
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
            "demandSize": cells,
        })
    }
}

/// The query on a source that loads on demand: `Ok(Ok(result))` when everything it reads is known, `Ok(Err(answer))` with the
/// demand (or its refusal) when not, `Err` for a request that cannot be read or a query that fails with nothing missing.
///
/// The plan runs first on a store that never reads an unknown property as a value but remembers it, so a demand is for what
/// the query actually reads: a selective query asks for the few elements it reaches, not for a whole kind. What was read and
/// not known is demanded as the properties of those elements when the plan indexes by a computed key (the keys are not
/// known: every property of the elements), else as (key, ids); when more than `maxDemandIds` elements miss a key the demand
/// names the kinds of those elements instead, if that fits `maxDemand` (the host loads one column), else the ids if those
/// fit. To spare a round, the keys the plan names (`demand::analyze`) are added by id for the elements they are read from,
/// where that is no more than `maxDemandIds` per key. The host loads and repeats; each round is a fresh, deterministic run.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn run_on_demand(
    plan: &arqlet_query::Plan,
    store: &ModelStore<'_, impl GraphRead>,
    payload: &dyn PayloadSource,
    params: &BTreeMap<String, Cell>,
    limits: Limits,
    partial: bool,
    v: &Value,
    structure: Option<&(StructureRequest, Anchors, &PartialEnds)>,
) -> Result<Result<(arqlet_query::ResultSet, bool, bool), Value>, String> {
    let request = demand_request(v)?;
    let node_known = |n: NodeId, key: &str| {
        VIRTUAL_KEYS.contains(&key)
            || payload.node_known(&store.node_id(n), &store.node_label(n), key)
    };
    let edge_known = |e: EdgeId, key: &str| {
        VIRTUAL_KEYS.contains(&key)
            || payload.edge_known(&store.edge_id(e), &store.edge_type(e), key)
    };
    let watching = Watching::new(store, &node_known, &edge_known).declare_known(&VIRTUAL_KEYS);
    let (result, counted, frontier) = execute_frontier(plan, &watching, params, limits, partial);
    // Structure first (stage 8a): what is not loaded of the graph is asked for before the properties of what is not resident yet.
    if let Some((request, anchors, ends)) = structure {
        if !stopped(&result) {
            if let Some(demanded) =
                structure_demand(store, &frontier, anchors, ends, request, counted)
            {
                return Ok(Err(demanded));
            }
        }
    }
    let missed = watching.missed();
    if missed.is_empty() {
        return result
            .map(Ok)
            .map_err(|e| format!("query {}: {}", e.class.as_str(), e.message));
    }
    // A run that read an unknown property read null for it, and may have stopped or branched on that: its result or its
    // error is not an answer. Only the demand is.
    let analysis = demand::analyze(plan, params);
    let mut needs = Needs::default();
    if analysis.dynamic {
        needs.rows_nodes = missed
            .nodes
            .values()
            .flatten()
            .map(|n| store.node_id(*n).to_string())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        needs.rows_edges = missed
            .edges
            .values()
            .flatten()
            .map(|e| store.edge_id(*e).to_string())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
    }
    for (key, nodes) in missed.nodes.iter().filter(|_| !analysis.dynamic) {
        let kinds: BTreeSet<std::borrow::Cow<'_, str>> =
            nodes.iter().map(|n| store.node_label(*n)).collect();
        let scope = || {
            (0..store.node_count())
                .filter(|i| kinds.contains(&*store.node_label(NodeId(*i as u32))))
                .count() as u64
        };
        let ids = nodes.iter().map(|n| store.node_id(*n).to_string());
        let ask = ask_for(nodes.len(), ids, &kinds, scope, &request);
        needs.columns.insert((Target::Nodes, key.clone()), ask);
    }
    for (key, edges) in missed.edges.iter().filter(|_| !analysis.dynamic) {
        let kinds: BTreeSet<std::borrow::Cow<'_, str>> =
            edges.iter().map(|e| store.edge_type(*e)).collect();
        let scope = || {
            (0..store.edge_count())
                .filter(|i| kinds.contains(&*store.edge_type(EdgeId(*i as u32))))
                .count() as u64
        };
        let ids = edges.iter().map(|e| store.edge_id(*e).to_string());
        let ask = ask_for(edges.len(), ids, &kinds, scope, &request);
        needs.columns.insert((Target::Edges, key.clone()), ask);
    }

    // The keys the plan names, to spare a round: by id, where few elements miss them.
    for k in &analysis.keys {
        if VIRTUAL_KEYS.contains(&k.key.as_str()) {
            continue;
        }
        let nodes = k.target == Target::Nodes;
        // A key the run read and missed is demanded exactly above; an extra is for a key it did not reach.
        if needs.columns.contains_key(&(k.target, k.key.clone()))
            || needs.cells() > request.max_cells
        {
            continue;
        }
        if payload.column_loaded(nodes, &k.key, k.kinds.as_ref()) {
            continue;
        }
        let in_scope = |kind: &str| k.kinds.as_ref().is_none_or(|kinds| kinds.contains(kind));
        let mut missing = BTreeSet::new();
        let count = if nodes {
            store.node_count()
        } else {
            store.edge_count()
        };
        for i in 0..count {
            let (id, kind, known) = if nodes {
                let n = NodeId(i as u32);
                (
                    store.node_id(n),
                    store.node_label(n),
                    payload.node_known(&store.node_id(n), &store.node_label(n), &k.key),
                )
            } else {
                let e = EdgeId(i as u32);
                (
                    store.edge_id(e),
                    store.edge_type(e),
                    payload.edge_known(&store.edge_id(e), &store.edge_type(e), &k.key),
                )
            };
            if known || !in_scope(&kind) {
                continue;
            }
            missing.insert(id.to_string());
            if missing.len() > request.max_ids {
                break;
            }
        }
        // An extra never pushes a demand over the limit.
        if missing.is_empty()
            || missing.len() > request.max_ids
            || needs.cells() + missing.len() as u64 > request.max_cells
        {
            continue;
        }
        match needs.columns.entry((k.target, k.key.clone())) {
            std::collections::btree_map::Entry::Occupied(mut o) => {
                if let Ask::Ids(have) = o.get_mut() {
                    have.extend(missing);
                }
            }
            std::collections::btree_map::Entry::Vacant(vacant) => {
                vacant.insert(Ask::Ids(missing));
            }
        }
    }
    Ok(Err(needs.answer(&request)))
}

/// How to ask for one key that `count` elements (`ids`, of `kinds`) miss: by id when few, else by kinds when that fits the
/// limit, else by id.
fn ask_for(
    count: usize,
    ids: impl Iterator<Item = String>,
    kinds: &BTreeSet<std::borrow::Cow<'_, str>>,
    scope: impl Fn() -> u64,
    request: &DemandRequest,
) -> Ask {
    if count <= request.max_ids {
        return Ask::Ids(ids.collect());
    }
    let scope = scope();
    if scope <= request.max_cells {
        return Ask::Kinds(Some(kinds.iter().map(|k| k.to_string()).collect()), scope);
    }
    Ask::Ids(ids.collect())
}
