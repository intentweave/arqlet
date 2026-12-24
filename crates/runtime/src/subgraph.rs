//! Provisional (ADR 0050, step 1, #657): the key `subgraph` of a lens, `{seeds, expand?}`, evaluated over the graph an overview
//! lays out. The members are those of the scope kind `expression` (`scope.rs`, one resolver for the three scope kinds and the
//! expression): this module runs that resolver in rounds, answering each demand for blocks from the graph itself (the reference
//! adapter, `scope::reference_blocks`), and keeps the members and the edges among them. Abstraction and rendering then see an
//! ordinary graph (ADR 0050 section 4).
//!
//! What it does not do yet: `community` and `search` seeds and the set operations (refused, naming the step), a query seed over
//! properties (the overview holds none: a query reads the kind, the label, the id and the parent), a graph with buses or
//! memberships (refused: they are not carried through a selection), and the evaluation on a partial graph with a token that names
//! the expression (an overview of a scope session restricts the members it holds; its open ends stay the scope's).
use arqlet_model::{Graph, Node, Snapshot};
use serde_json::{json, Value};

/// Rounds of demands a lens evaluation may take: a level of the expansion is one round, a level is at most `MAX_HOPS` (16), and
/// a subtree seed or a first adjacency adds a few.
const MAX_ROUNDS: u64 = 64;

/// The scope (`{kind: "expression", seeds, expand?}`) that a lens's `subgraph` is. The keys are a closed list; what a later step of
/// the ADR adds is refused and says so.
fn scope_of(subgraph: &Value) -> Result<Value, String> {
    let map = subgraph
        .as_object()
        .ok_or("a lens's subgraph must be an object {seeds, expand?}")?;
    if let Some(k) = map
        .keys()
        .find(|k| ["union", "intersect", "minus", "within"].contains(&k.as_str()))
    {
        return Err(format!(
            "subgraph: {k} is a set operation, a later step of ADR 0050 (step 1 takes {{seeds, expand?}})"
        ));
    }
    if let Some(k) = map
        .keys()
        .find(|k| !["seeds", "expand"].contains(&k.as_str()))
    {
        return Err(format!("subgraph has no key {k:?} (seeds, expand)"));
    }
    let mut scope =
        json!({"kind": "expression", "seeds": map.get("seeds").cloned().unwrap_or(Value::Null)});
    if let Some(e) = map.get("expand") {
        scope["expand"] = e.clone();
    }
    crate::scope::check_scope(&scope)
        .map_err(|e| format!("subgraph: {}", e["message"].as_str().unwrap_or("not valid")))?;
    Ok(scope)
}

/// Whether `subgraph` is one this step reads (its keys, seeds and expansion); nothing is evaluated.
pub(crate) fn check(subgraph: &Value) -> Result<(), String> {
    scope_of(subgraph).map(|_| ())
}

/// The hash of the expression in its canonical form (the `q` of the report), which a hierarchy built on the members is keyed by.
pub(crate) fn hash(subgraph: &Value) -> Result<String, String> {
    let scope = scope_of(subgraph)?;
    crate::scope::scope_hash(&scope).map_err(|e| e.to_string())
}

/// The graph of the members of `subgraph` over `graph`, and the report of the evaluation: `OverviewSubgraph`. `q` is the
/// hash of the expression (the token of a paged evaluation names it, ADR 0050 section 5); `bound` is the rule's `limit`, apart from
/// anything incomplete (the graph here is resident, so nothing is unloaded). A node whose parent is not a member becomes a root.
pub(crate) fn restrict(
    graph: &Graph,
    subgraph: &Value,
) -> Result<(Graph, arqlet_model::OverviewSubgraph), String> {
    restrict_with(graph, subgraph, &mut |demands| {
        let served = crate::scope::reference_blocks(graph, &json!(0), demands);
        match served["blocks"].as_array() {
            Some(blocks) => Ok(blocks.clone()),
            None => Err(Stop::from(format!(
                "subgraph: {}",
                served["message"]
                    .as_str()
                    .unwrap_or("the blocks were refused")
            ))),
        }
    })
    .map_err(|stop| match stop {
        Stop::Refused(message) => message,
        Stop::Demand(_) => "subgraph: the graph does not serve its own demand".into(),
    })
}

/// Why an evaluation did not finish: a refusal, or demands only a store can answer (a partial graph, `scope::lens_demand`).
pub(crate) enum Stop {
    Refused(String),
    Demand(Vec<Value>),
}

impl From<String> for Stop {
    fn from(message: String) -> Self {
        Self::Refused(message)
    }
}

/// Whether the seeds of `subgraph` are a query, which reads the whole graph.
pub(crate) fn has_query_seed(subgraph: &Value) -> Result<bool, String> {
    Ok(crate::scope::query_seed(&scope_of(subgraph)?).is_some())
}

/// `restrict` whose demands `serve` answers with blocks, or stops.
pub(crate) fn restrict_with(
    graph: &Graph,
    subgraph: &Value,
    serve: &mut dyn FnMut(&[Value]) -> Result<Vec<Value>, Stop>,
) -> Result<(Graph, arqlet_model::OverviewSubgraph), Stop> {
    let scope = scope_of(subgraph)?;
    if !graph.buses.is_empty() || !graph.memberships.is_empty() {
        return Err(Stop::from("subgraph: a graph with buses or memberships is not supported yet (they are not carried through a selection)".to_string()));
    }
    let seed_ids = match crate::scope::query_seed(&scope) {
        Some((query, params, column)) => Some(seed_ids(graph, &query, &params, column.as_deref())?),
        None => None,
    };
    let mut blocks: Vec<Value> = Vec::new();
    let mut answer = Value::Null;
    for round in 0..MAX_ROUNDS {
        let request = json!({"scope": scope, "blocks": blocks, "round": round, "revision": 0});
        answer = crate::scope::open_scope_capped(
            &request,
            &crate::scope::Cap::default(),
            seed_ids.as_deref(),
        );
        if answer["ok"].as_bool() == Some(true) {
            break;
        }
        if answer["error"].as_str() != Some("demand") {
            return Err(Stop::from(format!(
                "subgraph: {}",
                answer["message"]
                    .as_str()
                    .unwrap_or("the expression was refused")
            )));
        }
        let demands = answer["demand"]["blocks"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        blocks.extend(serve(&demands)?);
    }
    if answer["ok"].as_bool() != Some(true) {
        return Err(Stop::from(format!(
            "subgraph: not resolved in {MAX_ROUNDS} rounds"
        )));
    }
    let nodes: Vec<Node> = serde_json::from_value(answer["graph"]["nodes"].clone())
        .map_err(|e| Stop::from(e.to_string()))?;
    let edges: Vec<arqlet_model::Edge> = serde_json::from_value(answer["graph"]["edges"].clone())
        .map_err(|e| Stop::from(e.to_string()))?;
    let count = |n: u64| u32::try_from(n).unwrap_or(u32::MAX);
    let bound = answer
        .get("bound")
        .map(|b| arqlet_model::OverviewSubgraphBound {
            limit: count(b["limit"].as_u64().unwrap_or(0)),
            reached: b["reached"].as_bool().unwrap_or(false),
            left: count(b["left"].as_u64().unwrap_or(0)),
        });
    let report = arqlet_model::OverviewSubgraph {
        q: hash(subgraph)?,
        members: count(nodes.len() as u64),
        edges: count(edges.len() as u64),
        bound,
    };
    let kept: std::collections::BTreeSet<&str> = nodes.iter().map(|n| n.id.as_str()).collect();
    let kept_edges: std::collections::BTreeSet<&str> =
        edges.iter().map(|e| e.id.as_str()).collect();
    let mut restricted = graph.shell();
    restricted.ports = graph
        .ports
        .iter()
        .filter(|p| kept.contains(p.node_id.as_str()))
        .map(arqlet_model::Port::without_forwards)
        .collect();
    restricted.edge_ports = graph
        .edge_ports
        .iter()
        .filter(|p| kept_edges.contains(p.edge_id.as_str()))
        .cloned()
        .collect();
    restricted.nodes = nodes.into();
    restricted.edges = edges.into();
    Ok((restricted, report))
}

/// The ids of the nodes a query seed returns over `graph`: the kind, label, id and parent of its nodes (an overview holds no
/// properties). Needs the cargo feature `query`.
fn seed_ids(
    graph: &Graph,
    query: &str,
    params: &Value,
    column: Option<&str>,
) -> Result<Vec<String>, String> {
    let snapshot: Snapshot = serde_json::from_value(json!({
        "schemaVersion": 1, "engineVersion": "", "revision": 0,
        "graph": serde_json::to_value(graph).map_err(|e| e.to_string())?,
        "boxes": {}, "routes": [], "recomputedContainers": [], "omittedUnresolvedEdges": 0,
        "labels": [], "routingIssues": [],
    }))
    .map_err(|e| format!("subgraph: {e}"))?;
    let request = json!({"op": "query", "query": query, "params": params});
    let answer = crate::query::query_on(&snapshot, None, &request)
        .map_err(|e| format!("subgraph: the query of the seeds failed: {e}"))?;
    if answer["ok"].as_bool() != Some(true) {
        return Err(format!(
            "subgraph: the query of the seeds failed: {}",
            answer["error"]
        ));
    }
    crate::scope::seed_ids_of_answer(&answer, column).map_err(|e| {
        format!(
            "subgraph: {}",
            e["message"].as_str().unwrap_or("not a seed set")
        )
    })
}
