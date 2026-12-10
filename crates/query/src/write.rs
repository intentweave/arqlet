//! Provisional (ADR 0039, step 1 built): Cypher writes as a description of a change, never as a mutation of the store.
//!
//! A write query is lowered into a [`WritePlan`]: a read plan (the `MATCH ... WHERE` part, run by the ordinary executor,
//! which hands over the values every write needs as columns of its rows) and the write steps, in the order written.
//! [`build_change`] runs the read plan over the store as it is (all reads see the state before the query: its own writes are
//! not visible to it), then turns the rows into a [`Change`] in a fixed order: rows in the order the read plan produced them,
//! steps in the order written. The store stays read-only; the host applies the change through its own path (`change` of the
//! runtime: patch plus payload, validation, revision, change log). Atomic per query: the first violation is an error and
//! no change is returned.
//!
//! Ids of created elements: the `id` property of the pattern when it has one (a string), else
//! `"{prefix}-n{k}"` / `"{prefix}-e{k}"` with `k` counting the created nodes (edges) of the query from 0, in row and step
//! order. The caller chooses `prefix` (the recommendation is `w{source revision}`), so a replay at the same revision with the
//! same query and parameters gives the same ids and nothing is ever random.

use crate::exec::{execute, Limits};
use crate::plan::Plan;
use crate::store::{Direction, GraphStore};
use crate::value::{EdgeId, NodeId, Value};
use crate::QueryError;
use std::collections::{BTreeMap, BTreeSet};

/// Where a step finds a node or edge: a column of the read plan's rows, or an element the query itself creates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// The column (index into `WritePlan::read.columns`) holds a node or an edge.
    Column(usize),
    /// The node created by the n-th `CreateNode` step of the plan (the same one on every row, per row: see `build_change`).
    Created(usize),
}

/// One write of a query.
#[derive(Clone, Debug, PartialEq)]
pub enum WriteStep {
    /// `CREATE (:Label {id: .., key: ..})`. Each value is a column of the read plan's rows.
    CreateNode {
        label: Option<String>,
        props: Vec<(String, usize)>,
    },
    /// `CREATE (a)-[:TYPE {..}]->(b)`.
    CreateEdge {
        from: Target,
        to: Target,
        kind: String,
        props: Vec<(String, usize)>,
    },
    /// `SET target.key = value`.
    SetProperty {
        target: Target,
        key: String,
        value: usize,
    },
    /// `DELETE target` / `DETACH DELETE target`.
    Delete { target: usize, detach: bool },
}

/// A lowered write query.
#[derive(Clone, Debug, PartialEq)]
pub struct WritePlan {
    /// Runs as an ordinary query; its columns are what the steps read.
    pub read: Plan,
    pub steps: Vec<WriteStep>,
}

/// A node the query creates. `props` do not hold the model's own keys (`id`, `label`, `parentId`), which are fields.
#[derive(Clone, Debug, PartialEq)]
pub struct NewNode {
    pub id: String,
    pub kind: String,
    pub label: Option<String>,
    pub parent_id: Option<String>,
    pub props: BTreeMap<String, Value>,
}

/// An edge the query creates.
#[derive(Clone, Debug, PartialEq)]
pub struct NewEdge {
    pub id: String,
    pub kind: String,
    pub source: String,
    pub target: String,
    /// The edge's `weight` field (how many edges it stands for), when the pattern gives one.
    pub weight: Option<u32>,
    pub props: BTreeMap<String, Value>,
}

/// Which kind of element a property belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Element {
    Node,
    Edge,
}

/// A property set on an element that exists already (`Value::Null` removes the key, as `SET n.k = null` does).
#[derive(Clone, Debug, PartialEq)]
pub struct PropertySet {
    pub element: Element,
    pub id: String,
    pub key: String,
    pub value: Value,
}

/// What Cypher reports after a write.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    pub nodes_created: u64,
    pub relationships_created: u64,
    pub properties_set: u64,
    pub nodes_deleted: u64,
    pub relationships_deleted: u64,
}

/// The change a write query describes, in the order it was made. Applying it is the host's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Change {
    pub nodes: Vec<NewNode>,
    pub edges: Vec<NewEdge>,
    pub sets: Vec<PropertySet>,
    /// Ids of the nodes named by `DELETE`, sorted, each once. The subtree of a container goes with it (as `patch` removes).
    pub delete_nodes: Vec<String>,
    /// Ids of the edges named by `DELETE` that no deleted node takes with it, sorted, each once.
    pub delete_edges: Vec<String>,
    /// Every node the change removes, the subtrees of `delete_nodes` included, sorted. The engine drops the content of these.
    pub removed_nodes: Vec<String>,
    /// Every edge the change removes (`delete_edges` and the edges of the removed nodes), sorted.
    pub removed_edges: Vec<String>,
    pub counters: Counters,
}

/// Provisional (ADR 0039, step 1): the default of the most elements (created, set and removed) one write query may describe. Not
/// measured: a conservative choice, raised per request (`maxWrites`).
pub const DEFAULT_MAX_WRITES: usize = 10_000;

/// The id of a node or edge for the change: a string `id` of the store.
fn node_id(store: &dyn GraphStore, node: NodeId) -> Result<String, QueryError> {
    match store.node_property(node, "id") {
        Value::String(s) => Ok(s),
        _ => Err(QueryError::runtime("a node of this store has no string id")),
    }
}

fn edge_id(store: &dyn GraphStore, edge: EdgeId) -> Result<String, QueryError> {
    match store.edge_property(edge, "id") {
        Value::String(s) => Ok(s),
        _ => Err(QueryError::runtime(
            "a relationship of this store has no string id",
        )),
    }
}

/// Splits the model's own keys off the properties of a created node: `(id, label, parentId, rest)`.
type Split = (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<u32>,
    BTreeMap<String, Value>,
);

fn split_keys(props: Vec<(String, Value)>, with_parent: bool) -> Result<Split, QueryError> {
    let (mut id, mut label, mut parent, mut weight, mut rest) =
        (None, None, None, None, BTreeMap::new());
    for (key, value) in props {
        let text = |what: &str, v: Value| match v {
            Value::String(s) => Ok(s),
            other => Err(QueryError::runtime(format!(
                "`{what}` must be a string, not a {}",
                other.kind()
            ))),
        };
        match key.as_str() {
            // A null names nothing, as in Cypher (`CREATE ({k: null})` stores nothing).
            "id" | "label" | "parentId" if value.is_null() => {}
            "id" => id = Some(text("id", value)?),
            "label" => label = Some(text("label", value)?),
            "parentId" if with_parent => parent = Some(text("parentId", value)?),
            "parentId" => {
                return Err(QueryError::unsupported(
                    "`parentId` is a field of nodes (containment), not of relationships",
                ))
            }
            "weight" if !with_parent => {
                weight = match value {
                    Value::Int(w) if (1..=i64::from(u32::MAX)).contains(&w) => Some(w as u32),
                    Value::Null => None,
                    _ => {
                        return Err(QueryError::runtime(
                            "`weight` must be a whole number from 1 to 4294967295",
                        ))
                    }
                }
            }
            "weight" => {
                return Err(QueryError::unsupported(
                    "`weight` is a field of relationships, not of nodes",
                ))
            }
            "kind" => {
                return Err(QueryError::unsupported(
                    "`kind` is the label of the node: write it as the label, `(:Kind {..})`, not as a property",
                ))
            }
            _ => {
                if value.is_null() {
                    continue; // CREATE ({k: null}) stores nothing, as in Cypher
                }
                rest.insert(key, value);
            }
        }
    }
    Ok((id, label, parent, weight, rest))
}

/// Runs the read plan of `plan` over `store` and builds the change (see the module). `id_prefix` names the created
/// elements without an `id` of their own.
pub fn build_change(
    plan: &WritePlan,
    store: &dyn GraphStore,
    params: &BTreeMap<String, Value>,
    limits: Limits,
    id_prefix: &str,
    max_writes: usize,
) -> Result<Change, QueryError> {
    let rows = execute(&plan.read, store, params, limits)?.rows;
    let mut change = Change::default();
    let mut deleted_nodes: BTreeSet<String> = BTreeSet::new();
    let mut deleted_edges: BTreeSet<String> = BTreeSet::new();
    let mut detached: BTreeSet<String> = BTreeSet::new();
    // Nodes and relationships are separate namespaces: a node and a relationship may share an id.
    let mut created_nodes: BTreeSet<String> = BTreeSet::new();
    let mut created_edges: BTreeSet<String> = BTreeSet::new();
    let (mut next_node, mut next_edge) = (0usize, 0usize);
    // Whether a key has a value after the last `SET` of this change on it (a `SET` follows the ones before it).
    let mut last_set: BTreeMap<(Element, String, String), bool> = BTreeMap::new();
    // Per row: the id of each node the row's CREATE steps made (indexed by the n-th CreateNode step).
    for row in &rows {
        if change.nodes.len() + change.edges.len() + change.sets.len() > max_writes {
            return Err(QueryError::limit(format!(
                "the query describes more than {max_writes} writes (maxWrites)"
            )));
        }
        let mut made: Vec<String> = Vec::new();
        let props_of = |cols: &[(String, usize)]| -> Vec<(String, Value)> {
            cols.iter()
                .map(|(k, c)| (k.clone(), row[*c].clone()))
                .collect()
        };
        for step in &plan.steps {
            match step {
                WriteStep::CreateNode { label, props } => {
                    let (id, text, parent, _, rest) = split_keys(props_of(props), true)?;
                    let id = id.unwrap_or_else(|| {
                        next_node += 1;
                        format!("{id_prefix}-n{}", next_node - 1)
                    });
                    if !created_nodes.insert(id.clone()) {
                        return Err(QueryError::runtime(format!(
                            "CREATE of the node id {id} would create it more than once (an explicit id is created once per row, and once per CREATE in the query)"
                        )));
                    }
                    if exists_node(store, &id) {
                        return Err(QueryError::runtime(format!(
                            "CREATE of a node whose id exists already: {id} (use MERGE once it is supported)"
                        )));
                    }
                    change.counters.nodes_created += 1;
                    change.nodes.push(NewNode {
                        id: id.clone(),
                        kind: label.clone().unwrap_or_else(|| "node".to_string()),
                        label: text,
                        parent_id: parent,
                        props: rest,
                    });
                    made.push(id);
                }
                WriteStep::CreateEdge {
                    from,
                    to,
                    kind,
                    props,
                } => {
                    let end = |t: &Target| -> Result<String, QueryError> {
                        match t {
                            Target::Created(k) => made_by_step(&made, *k),
                            Target::Column(c) => match &row[*c] {
                                Value::Node(n) => node_id(store, *n),
                                Value::Null => Err(QueryError::runtime(
                                    "CREATE of a relationship at a node that is null",
                                )),
                                other => Err(QueryError::runtime(format!(
                                    "a relationship end must be a node, not a {}",
                                    other.kind()
                                ))),
                            },
                        }
                    };
                    let (id, _, _, weight, rest) = split_keys(props_of(props), false)?;
                    let id = id.unwrap_or_else(|| {
                        next_edge += 1;
                        format!("{id_prefix}-e{}", next_edge - 1)
                    });
                    if !created_edges.insert(id.clone()) {
                        return Err(QueryError::runtime(format!(
                            "CREATE of the relationship id {id} would create it more than once (an explicit id is created once per row, and once per CREATE in the query)"
                        )));
                    }
                    change.counters.relationships_created += 1;
                    change.edges.push(NewEdge {
                        id,
                        kind: kind.clone(),
                        source: end(from)?,
                        target: end(to)?,
                        weight,
                        props: rest,
                    });
                }
                WriteStep::SetProperty { target, key, value } => {
                    // `held`: whether the element has a value for the key before this step (the store's, or what an earlier
                    // step of this change left).
                    let (element, id, held) =
                        match target {
                            Target::Column(c) => match &row[*c] {
                                Value::Node(n) => (
                                    Element::Node,
                                    node_id(store, *n)?,
                                    !store.node_property(*n, key).is_null(),
                                ),
                                Value::Edge(e) => (
                                    Element::Edge,
                                    edge_id(store, *e)?,
                                    !store.edge_property(*e, key).is_null(),
                                ),
                                Value::Null => continue, // SET on a null (an unmatched OPTIONAL MATCH) does nothing
                                other => {
                                    return Err(QueryError::runtime(format!(
                                        "SET needs a node or a relationship, not a {}",
                                        other.kind()
                                    )))
                                }
                            },
                            Target::Created(k) => {
                                let id = made_by_step(&made, *k)?;
                                let held =
                                    change.nodes.iter().rev().find(|n| n.id == id).is_some_and(
                                        |n| {
                                            n.props.contains_key(key)
                                                || key == "label"
                                                || (key == "parentId" && n.parent_id.is_some())
                                        },
                                    );
                                (Element::Node, id, held)
                            }
                        };
                    if key == "id" {
                        return Err(QueryError::unsupported(
                            "SET n.id: an id names the element and never changes (delete and create instead)",
                        ));
                    }
                    let held = match last_set.get(&(element, id.clone(), key.clone())) {
                        Some(&known) => known,
                        None => held,
                    };
                    let value = row[*value].clone();
                    last_set.insert((element, id.clone(), key.clone()), !value.is_null());
                    // As in Neo4j: removing a key the element does not have (`REMOVE n.k`, `SET n.k = null`) counts nothing and
                    // changes nothing; every other assignment counts, also one that leaves the value as it was.
                    if value.is_null() && !held {
                        continue;
                    }
                    change.counters.properties_set += 1;
                    change.sets.push(PropertySet {
                        element,
                        id,
                        key: key.clone(),
                        value,
                    });
                }
                WriteStep::Delete { target, detach } => match &row[*target] {
                    Value::Node(n) => {
                        let id = node_id(store, *n)?;
                        if *detach {
                            detached.insert(id.clone());
                        }
                        deleted_nodes.insert(id);
                    }
                    Value::Edge(e) => {
                        deleted_edges.insert(edge_id(store, *e)?);
                    }
                    Value::Null => {}
                    other => {
                        return Err(QueryError::runtime(format!(
                            "DELETE needs a node or a relationship, not a {}",
                            other.kind()
                        )))
                    }
                },
            }
        }
    }
    resolve_deletes(store, &mut change, deleted_nodes, deleted_edges, &detached)?;
    // A property set on an element the same query removes leaves nothing behind (Cypher counted it; the engine must not keep
    // a content row for an id that is gone).
    if !change.removed_nodes.is_empty() || !change.removed_edges.is_empty() {
        let (nodes, edges): (BTreeSet<&String>, BTreeSet<&String>) = (
            change.removed_nodes.iter().collect(),
            change.removed_edges.iter().collect(),
        );
        change.sets.retain(|s| match s.element {
            Element::Node => !nodes.contains(&s.id),
            Element::Edge => !edges.contains(&s.id),
        });
    }
    let writes = change.nodes.len()
        + change.edges.len()
        + change.sets.len()
        + change.removed_nodes.len()
        + change.removed_edges.len();
    if writes > max_writes {
        return Err(QueryError::limit(format!(
            "the query describes {writes} writes; the limit is {max_writes} (maxWrites)"
        )));
    }
    Ok(change)
}

fn made_by_step(made: &[String], k: usize) -> Result<String, QueryError> {
    // `Target::Created(k)` is the k-th CreateNode step; `made` holds the ones this row made so far, in step order.
    made.get(k)
        .cloned()
        .ok_or_else(|| QueryError::runtime("a created node is used before its CREATE"))
}

fn exists_node(store: &dyn GraphStore, id: &str) -> bool {
    match store.nodes_by_id(id) {
        Some(found) => !found.is_empty(),
        None => (0..store.node_count() as u32)
            .any(|n| matches!(store.node_property(NodeId(n), "id"), Value::String(s) if s == id)),
    }
}

/// Fixes what `DELETE` means against the model: a node with relationships needs `DETACH` (as in Cypher), the subtree of a
/// deleted node goes with it (as `patch` removes), and the edges of a deleted node are not listed twice.
fn resolve_deletes(
    store: &dyn GraphStore,
    change: &mut Change,
    nodes: BTreeSet<String>,
    edges: BTreeSet<String>,
    detached: &BTreeSet<String>,
) -> Result<(), QueryError> {
    if nodes.is_empty() && edges.is_empty() {
        return Ok(());
    }
    // One pass over the nodes: the ids, the parents, and from them the subtree below every deleted node.
    let count = store.node_count() as u32;
    let mut position: BTreeMap<String, u32> = BTreeMap::new();
    let mut parent: Vec<Option<String>> = Vec::with_capacity(count as usize);
    for n in 0..count {
        if let Value::String(id) = store.node_property(NodeId(n), "id") {
            position.insert(id, n);
        }
        parent.push(match store.node_property(NodeId(n), "parentId") {
            Value::String(p) => Some(p),
            _ => None,
        });
    }
    let mut gone: BTreeSet<u32> = BTreeSet::new();
    let mut has_children = BTreeSet::new();
    for n in 0..count {
        let mut at = Some(n);
        let mut first = true;
        while let Some(x) = at {
            let id = match store.node_property(NodeId(x), "id") {
                Value::String(s) => s,
                _ => break,
            };
            if nodes.contains(&id) {
                gone.insert(n);
                if !first {
                    has_children.insert(id);
                }
                break;
            }
            first = false;
            at = parent[x as usize]
                .as_ref()
                .and_then(|p| position.get(p).copied());
        }
    }
    let mut removed_edges: BTreeSet<EdgeId> = BTreeSet::new();
    for &n in &gone {
        for e in store.edges_of(NodeId(n), Direction::Both) {
            removed_edges.insert(e.edge);
        }
    }
    for id in &nodes {
        let n = *position
            .get(id)
            .ok_or_else(|| QueryError::runtime(format!("DELETE of an unknown node: {id}")))?;
        let own_edges = store.edges_of(NodeId(n), Direction::Both).len();
        if !detached.contains(id) && (own_edges > 0 || has_children.contains(id)) {
            return Err(QueryError::runtime(format!(
                "cannot DELETE the node {id}: it still has {} (use DETACH DELETE)",
                if own_edges > 0 {
                    "relationships"
                } else {
                    "nodes below it"
                }
            )));
        }
    }
    let mut explicit: BTreeSet<String> = BTreeSet::new();
    let known_edges: BTreeSet<String> = if edges.is_empty() {
        BTreeSet::new()
    } else {
        (0..store.edge_count() as u32)
            .filter_map(|e| match store.edge_property(EdgeId(e), "id") {
                Value::String(s) => Some(s),
                _ => None,
            })
            .collect()
    };
    for id in edges {
        if !known_edges.contains(&id) {
            return Err(QueryError::runtime(format!(
                "DELETE of an unknown relationship: {id}"
            )));
        }
        explicit.insert(id);
    }
    // The edges of deleted nodes are removed by the node; only the others are named.
    let taken: BTreeSet<String> = removed_edges
        .iter()
        .map(|e| edge_id(store, *e))
        .collect::<Result<_, _>>()?;
    change.counters.nodes_deleted = gone.len() as u64;
    change.counters.relationships_deleted =
        (taken.len() + explicit.iter().filter(|e| !taken.contains(*e)).count()) as u64;
    change.removed_nodes = gone
        .iter()
        .map(|n| node_id(store, NodeId(*n)))
        .collect::<Result<BTreeSet<_>, _>>()?
        .into_iter()
        .collect();
    change.removed_edges = taken
        .iter()
        .chain(explicit.iter())
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    change.delete_edges = explicit
        .into_iter()
        .filter(|e| !taken.contains(e))
        .collect();
    change.delete_nodes = nodes.into_iter().collect();
    Ok(())
}
