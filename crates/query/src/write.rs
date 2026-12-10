//! Provisional (ADR 0039, step 1 built): Cypher writes as a description of a change, never as a mutation of the store.
//!
//! A write query is lowered into a [`WritePlan`]: a read plan (the `MATCH ... WHERE` part, run by the ordinary executor,
//! which hands over the values every write needs as columns of its rows) and the write steps, in the order written.
//! [`build_change`] runs the read plan over the store as it is (all reads see the state before the query: its own writes are
//! not visible to it; the one exception is the match of a `MERGE`, which also sees the change built so far, see `Builder`), then turns the rows into a [`Change`] in a fixed order: rows in the order the read plan produced them,
//! steps in the order written. The store stays read-only; the host applies the change through its own path (`change` of the
//! runtime: patch plus payload, validation, revision, change log). Atomic per query: the first violation is an error and
//! no change is returned.
//!
//! Ids of created elements: the `id` property of the pattern when it has one (a string), else
//! `"{prefix}-n{k}"` / `"{prefix}-e{k}"` with `k` counting the created nodes (edges) of the query from 0, in row and step
//! order. The caller chooses `prefix` (the recommendation is `w{source revision}`), so a replay at the same revision with the
//! same query and parameters gives the same ids and nothing is ever random.

use crate::exec::{equals, execute_counted, Limits, CANCELLED, STOP_EVERY};
use crate::plan::Plan;
use crate::plan::{Column, Expr, Op};
use crate::store::{Direction, GraphStore};
use crate::value::{EdgeId, NodeId, Value};
use crate::QueryError;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

/// Where a step finds a node or edge: a column of the read plan's rows, or an element the query itself creates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// The column (index into `WritePlan::read.columns`) holds a node or an edge.
    Column(usize),
    /// The element bound by the n-th `CreateNode`, `MergeNode` or `MergeEdge` step of the plan (per row: see `build_change`).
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
    /// `SET target.key = expr` in an `ON CREATE` / `ON MATCH` action whose value reads properties of the merged element
    /// (`ON MATCH SET n.hits = n.hits + 1`). `expr` is evaluated when the step runs, over the change as it stands: the
    /// parameter `\u{1}m{i}` of `expr` is the value of the merged element's property `reads[i]` at that point (earlier `SET`s
    /// of the statement included), the parameter `\u{1}c{c}` is column `c` of the row. `merged` is the slot
    /// (`Target::Created(merged)`) of the merged element, independent of `target`, which may be any other bound element
    /// (`MATCH (o) MERGE (n {..}) ON MATCH SET o.copy = n.owner`). With several matches the `SET` runs once per match, in id
    /// order, so the last match's value stays on the same target.
    SetComputed {
        target: Target,
        merged: usize,
        key: String,
        expr: Expr,
        reads: Vec<String>,
        columns: Vec<usize>,
    },
    /// `DELETE target` / `DETACH DELETE target`.
    Delete { target: usize, detach: bool },
    /// `MERGE (n:Label {key: value})` (ADR 0021 addendum, section 6): binds the nodes whose kind is the label and whose
    /// properties equal the given ones (as the change so far leaves them), or creates one when none does. The slot it takes
    /// among the bound elements (`Target::Created(k)`) is the next one, as for `CreateNode`. `on_create` and `on_match` are
    /// `SetProperty` steps on that slot. The steps after a `MERGE` run once per node it binds.
    MergeNode {
        label: Option<String>,
        props: Vec<(String, usize)>,
        on_create: Vec<WriteStep>,
        on_match: Vec<WriteStep>,
    },
    /// `MERGE (a)-[:TYPE {props}]->(b)` with both ends bound: binds the relationships of that type and properties from `from` to
    /// `to` (either way when `directed` is false), or creates one from `from` to `to`. Takes a slot like `MergeNode`.
    MergeEdge {
        from: Target,
        to: Target,
        kind: String,
        directed: bool,
        props: Vec<(String, usize)>,
        on_create: Vec<WriteStep>,
        on_match: Vec<WriteStep>,
    },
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

/// What a step bound to a slot of the row: a node or a relationship, with the store's own handle when it is one the store has
/// (a node or relationship a `MERGE` matched), `None` for an element this change creates.
#[derive(Clone, Debug)]
enum Bound {
    Node(String, Option<NodeId>),
    Edge(String, Option<EdgeId>),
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
    let (rows, read_steps) = execute_counted(&plan.read, store, params, limits, false);
    let rows = rows?.0.rows;
    let mut b = Builder {
        store,
        limits,
        params,
        steps: Cell::new(read_steps),
        id_prefix,
        change: Change::default(),
        deleted_nodes: BTreeSet::new(),
        deleted_edges: BTreeSet::new(),
        detached: BTreeSet::new(),
        created_nodes: BTreeSet::new(),
        created_edges: BTreeSet::new(),
        next_node: 0,
        next_edge: 0,
        pending: BTreeMap::new(),
        touched: BTreeSet::new(),
        node_at: BTreeMap::new(),
        edge_at: BTreeMap::new(),
        edges_between: BTreeMap::new(),
    };
    for row in &rows {
        if let Some(stop) = limits.stop {
            if stop() {
                return Err(QueryError::limit(CANCELLED));
            }
        }
        if b.change.nodes.len() + b.change.edges.len() + b.change.sets.len() > max_writes {
            return Err(QueryError::limit(format!(
                "the query describes more than {max_writes} writes (maxWrites)"
            )));
        }
        b.exec(&plan.steps, row, &mut Vec::new())?;
    }
    let Builder {
        mut change,
        deleted_nodes,
        deleted_edges,
        detached,
        ..
    } = b;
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

/// The state of one `build_change`: the change so far and what `MERGE` needs to see of it. The store itself is never written.
///
/// This is the overlay of ADR 0021's addendum (section 6), scoped to what `MERGE` reads: a node or relationship is looked at
/// through [`Builder::node_value`] and [`Builder::edge_value`], which answer from the assignments of this change first, then from
/// the element this change created, then from the store. `MERGE` finds its matches in the store's candidates plus the nodes and
/// relationships created so far, so a later row sees what an earlier row made (`UNWIND [1, 1] AS i MERGE (:K {id: 'x'})` makes
/// one node). No `RETURN` or other read goes through it: those stay refused.
struct Builder<'a> {
    store: &'a dyn GraphStore,
    /// The work budget of the whole query: the read plan's steps and every candidate a `MERGE` examines count against
    /// `limits.max_steps`, and `limits.stop` is asked every `STOP_EVERY` steps.
    limits: Limits,
    params: &'a BTreeMap<String, Value>,
    steps: Cell<u64>,
    id_prefix: &'a str,
    change: Change,
    deleted_nodes: BTreeSet<String>,
    deleted_edges: BTreeSet<String>,
    detached: BTreeSet<String>,
    // Nodes and relationships are separate namespaces: a node and a relationship may share an id.
    created_nodes: BTreeSet<String>,
    created_edges: BTreeSet<String>,
    next_node: u64,
    next_edge: u64,
    /// The value an element has after the last `SET` of this change on a key (null: removed).
    pending: BTreeMap<(Element, String, String), Value>,
    /// Nodes of the store a `SET` of this change touched: `MERGE` looks at them even where a seek of the store would not.
    touched: BTreeSet<NodeId>,
    /// Created nodes by id (index into `change.nodes`), created relationships by id, and by their ends (source, target).
    node_at: BTreeMap<String, usize>,
    edge_at: BTreeMap<String, usize>,
    edges_between: BTreeMap<(String, String), Vec<usize>>,
}

impl Builder<'_> {
    /// Charges `n` examined candidates of a `MERGE` match against the query's work budget (the read plan's counter continues).
    fn tick(&self, n: usize) -> Result<(), QueryError> {
        let before = self.steps.get();
        let steps = before.saturating_add(n as u64);
        self.steps.set(steps);
        if let Some(stop) = self.limits.stop {
            if before / STOP_EVERY != steps / STOP_EVERY && stop() {
                return Err(QueryError::limit(CANCELLED));
            }
        }
        if steps > self.limits.max_steps {
            return Err(QueryError::limit(format!(
                "stopped after {steps} steps (the work budget is {})",
                self.limits.max_steps
            )));
        }
        Ok(())
    }

    /// Runs `steps` for one row. A `MERGE` that binds several elements runs the steps after it once per element.
    fn exec(
        &mut self,
        steps: &[WriteStep],
        row: &[Value],
        made: &mut Vec<Bound>,
    ) -> Result<(), QueryError> {
        let props_of = |cols: &[(String, usize)]| -> Vec<(String, Value)> {
            cols.iter()
                .map(|(k, c)| (k.clone(), row[*c].clone()))
                .collect()
        };
        for (at, step) in steps.iter().enumerate() {
            match step {
                WriteStep::CreateNode { label, props } => {
                    let id = self.create_node(label, props_of(props))?;
                    made.push(Bound::Node(id, None));
                }
                WriteStep::CreateEdge {
                    from,
                    to,
                    kind,
                    props,
                } => {
                    let source = self.end(from, row, made)?.0;
                    let target = self.end(to, row, made)?.0;
                    self.create_edge(source, target, kind, props_of(props))?;
                }
                WriteStep::MergeNode {
                    label,
                    props,
                    on_create,
                    on_match,
                } => {
                    // No check against `deleted_nodes` / `deleted_edges`: `lower.rs` refuses a MERGE together with a DELETE.
                    let props = props_of(props);
                    for (key, value) in &props {
                        mergeable(key, value)?;
                    }
                    split_keys(props.clone(), true)?; // the keys and types a node can have, as CREATE checks them
                    let found = self.node_matches(label.as_deref(), &props)?;
                    if found.is_empty() {
                        let id = self.create_node(label, props)?;
                        made.push(Bound::Node(id, None));
                        self.exec(on_create, row, made)?;
                        self.exec(&steps[at + 1..], row, made)?;
                        made.pop();
                    } else {
                        for (id, node) in found {
                            made.push(Bound::Node(id, node));
                            self.exec(on_match, row, made)?;
                            self.exec(&steps[at + 1..], row, made)?;
                            made.pop();
                        }
                    }
                    return Ok(());
                }
                WriteStep::MergeEdge {
                    from,
                    to,
                    kind,
                    directed,
                    props,
                    on_create,
                    on_match,
                } => {
                    // No check against `deleted_nodes` / `deleted_edges`: `lower.rs` refuses a MERGE together with a DELETE.
                    let props = props_of(props);
                    for (key, value) in &props {
                        mergeable(key, value)?;
                    }
                    split_keys(props.clone(), false)?;
                    let (source, source_node) = self.end(from, row, made)?;
                    let (target, target_node) = self.end(to, row, made)?;
                    let found = self.edge_matches(
                        (&source, source_node),
                        (&target, target_node),
                        *directed,
                        kind,
                        &props,
                    )?;
                    if found.is_empty() {
                        // An undirected pattern creates the relationship in the direction written: from the left node to the right.
                        let id = self.create_edge(source, target, kind, props)?;
                        made.push(Bound::Edge(id, None));
                        self.exec(on_create, row, made)?;
                        self.exec(&steps[at + 1..], row, made)?;
                        made.pop();
                    } else {
                        for (id, edge) in found {
                            made.push(Bound::Edge(id, edge));
                            self.exec(on_match, row, made)?;
                            self.exec(&steps[at + 1..], row, made)?;
                            made.pop();
                        }
                    }
                    return Ok(());
                }
                WriteStep::SetProperty { target, key, value } => {
                    self.set_property(target, key, row[*value].clone(), row, made)?;
                }
                WriteStep::SetComputed {
                    target,
                    merged,
                    key,
                    expr,
                    reads,
                    columns,
                } => {
                    let value = self.computed(*merged, expr, reads, columns, row, made)?;
                    self.set_property(target, key, value, row, made)?;
                }
                WriteStep::Delete { target, detach } => match &row[*target] {
                    Value::Node(n) => {
                        let id = node_id(self.store, *n)?;
                        if *detach {
                            self.detached.insert(id.clone());
                        }
                        self.deleted_nodes.insert(id);
                    }
                    Value::Edge(e) => {
                        self.deleted_edges.insert(edge_id(self.store, *e)?);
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
        Ok(())
    }

    /// One `SET target.key = value` (also an `ON CREATE`/`ON MATCH` action).
    fn set_property(
        &mut self,
        target: &Target,
        key: &String,
        value: Value,
        row: &[Value],
        made: &[Bound],
    ) -> Result<(), QueryError> {
        let (element, id, known) = match target {
            Target::Column(c) => match &row[*c] {
                Value::Node(n) => (Element::Node, node_id(self.store, *n)?, Some(n.0)),
                Value::Edge(e) => (Element::Edge, edge_id(self.store, *e)?, Some(e.0)),
                Value::Null => return Ok(()), // SET on a null (an unmatched OPTIONAL MATCH) does nothing
                other => {
                    return Err(QueryError::runtime(format!(
                        "SET needs a node or a relationship, not a {}",
                        other.kind()
                    )))
                }
            },
            Target::Created(k) => match made.get(*k) {
                Some(Bound::Node(id, n)) => (Element::Node, id.clone(), n.map(|n| n.0)),
                Some(Bound::Edge(id, e)) => (Element::Edge, id.clone(), e.map(|e| e.0)),
                None => {
                    return Err(QueryError::runtime(
                        "a created node is used before its CREATE",
                    ))
                }
            },
        };
        if key == "id" {
            return Err(QueryError::unsupported(
                "SET n.id: an id names the element and never changes (delete and create instead)",
            ));
        }
        // Whether the element has a value for the key before this step (the store's, or what an earlier step of
        // this change left).
        let held = !match element {
            Element::Node => self.node_value(&id, known.map(NodeId), key),
            Element::Edge => self.edge_value(&id, known.map(EdgeId), key),
        }
        .is_null();
        self.pending
            .insert((element, id.clone(), key.clone()), value.clone());
        if let (Element::Node, Some(n)) = (element, known) {
            self.touched.insert(NodeId(n));
        }
        // As in Neo4j: removing a key the element does not have (`REMOVE n.k`, `SET n.k = null`) counts nothing and
        // changes nothing; every other assignment counts, also one that leaves the value as it was.
        if value.is_null() && !held {
            return Ok(());
        }
        self.change.counters.properties_set += 1;
        self.change.sets.push(PropertySet {
            element,
            id,
            key: key.clone(),
            value,
        });
        Ok(())
    }

    /// The value of the expression of a `SetComputed`: the merged element's properties as the change so far leaves them.
    fn computed(
        &self,
        merged: usize,
        expr: &Expr,
        reads: &[String],
        columns: &[usize],
        row: &[Value],
        made: &[Bound],
    ) -> Result<Value, QueryError> {
        let bound = made.get(merged);
        let mut params = self.params.clone();
        for (i, key) in reads.iter().enumerate() {
            let value = match bound {
                Some(Bound::Node(id, n)) => self.node_value(id, *n, key),
                Some(Bound::Edge(id, e)) => self.edge_value(id, *e, key),
                None => Value::Null,
            };
            params.insert(format!("\u{1}m{i}"), value);
        }
        for c in columns {
            params.insert(format!("\u{1}c{c}"), row[*c].clone());
        }
        self.tick(1)?;
        let plan = Plan {
            slots: 1,
            ops: vec![Op::Project {
                items: vec![(expr.clone(), 0)],
                distinct: false,
            }],
            columns: vec![Column {
                name: "v".to_string(),
                slot: 0,
            }],
        };
        // The inner run gets what is left of the shared budget and its steps are charged to the shared counter.
        let left = Limits {
            max_steps: self
                .limits
                .max_steps
                .saturating_sub(self.steps.get())
                .max(1),
            ..self.limits
        };
        let (done, spent) = execute_counted(&plan, self.store, &params, left, false);
        self.tick(spent as usize)?;
        let rows = done?.0.rows;
        Ok(rows
            .into_iter()
            .next()
            .and_then(|r| r.into_iter().next())
            .unwrap_or(Value::Null))
    }

    /// The node a relationship step's end names: its id, and the store's handle when the store has it.
    fn end(
        &self,
        t: &Target,
        row: &[Value],
        made: &[Bound],
    ) -> Result<(String, Option<NodeId>), QueryError> {
        match t {
            Target::Created(k) => match made.get(*k) {
                Some(Bound::Node(id, n)) => Ok((id.clone(), *n)),
                Some(Bound::Edge(..)) => Err(QueryError::runtime(
                    "a relationship end must be a node, not a relationship",
                )),
                None => Err(QueryError::runtime(
                    "a created node is used before its CREATE",
                )),
            },
            Target::Column(c) => match &row[*c] {
                Value::Node(n) => Ok((node_id(self.store, *n)?, Some(*n))),
                Value::Null => Err(QueryError::runtime("a relationship at a node that is null")),
                other => Err(QueryError::runtime(format!(
                    "a relationship end must be a node, not a {}",
                    other.kind()
                ))),
            },
        }
    }

    fn create_node(
        &mut self,
        label: &Option<String>,
        props: Vec<(String, Value)>,
    ) -> Result<String, QueryError> {
        // As in Neo4j every property the pattern gives counts (a null stores nothing and does not), the built-in keys among them.
        let given = props.iter().filter(|(_, v)| !v.is_null()).count() as u64;
        let (id, text, parent, _, rest) = split_keys(props, true)?;
        let id = id.unwrap_or_else(|| {
            self.next_node += 1;
            format!("{}-n{}", self.id_prefix, self.next_node - 1)
        });
        if !self.created_nodes.insert(id.clone()) {
            return Err(QueryError::runtime(format!(
                "CREATE of the node id {id} would create it more than once (an explicit id is created once per row, and once per CREATE in the query)"
            )));
        }
        if exists_node(self.store, &id) {
            return Err(QueryError::runtime(format!(
                "CREATE of a node whose id exists already: {id} (a MERGE whose only key is the id finds it)"
            )));
        }
        self.change.counters.nodes_created += 1;
        self.change.counters.properties_set += given;
        self.node_at.insert(id.clone(), self.change.nodes.len());
        self.change.nodes.push(NewNode {
            id: id.clone(),
            kind: label.clone().unwrap_or_else(|| "node".to_string()),
            label: text,
            parent_id: parent,
            props: rest,
        });
        Ok(id)
    }

    fn create_edge(
        &mut self,
        source: String,
        target: String,
        kind: &str,
        props: Vec<(String, Value)>,
    ) -> Result<String, QueryError> {
        let given = props.iter().filter(|(_, v)| !v.is_null()).count() as u64;
        let (id, _, _, weight, rest) = split_keys(props, false)?;
        let id = id.unwrap_or_else(|| {
            self.next_edge += 1;
            format!("{}-e{}", self.id_prefix, self.next_edge - 1)
        });
        if !self.created_edges.insert(id.clone()) {
            return Err(QueryError::runtime(format!(
                "CREATE of the relationship id {id} would create it more than once (an explicit id is created once per row, and once per CREATE in the query)"
            )));
        }
        self.change.counters.relationships_created += 1;
        self.change.counters.properties_set += given;
        let at = self.change.edges.len();
        self.edge_at.insert(id.clone(), at);
        self.edges_between
            .entry((source.clone(), target.clone()))
            .or_default()
            .push(at);
        self.change.edges.push(NewEdge {
            id: id.clone(),
            kind: kind.to_string(),
            source,
            target,
            weight,
            props: rest,
        });
        Ok(id)
    }

    /// A property of a node as this change leaves it: the last `SET` of the change, else what the change created, else the store's.
    /// `known` is the store's handle of the node when the caller has it.
    fn node_value(&self, id: &str, known: Option<NodeId>, key: &str) -> Value {
        if let Some(v) = self
            .pending
            .get(&(Element::Node, id.to_string(), key.to_string()))
        {
            return v.clone();
        }
        if let Some(&at) = self.node_at.get(id) {
            let n = &self.change.nodes[at];
            return match key {
                "id" => Value::String(n.id.clone()),
                "kind" => Value::String(n.kind.clone()),
                "label" => Value::String(n.label.clone().unwrap_or_else(|| n.id.clone())),
                "parentId" => n.parent_id.clone().map_or(Value::Null, Value::String),
                _ => n.props.get(key).cloned().unwrap_or(Value::Null),
            };
        }
        known.map_or(Value::Null, |n| self.store.node_property(n, key))
    }

    fn edge_value(&self, id: &str, known: Option<EdgeId>, key: &str) -> Value {
        if let Some(v) = self
            .pending
            .get(&(Element::Edge, id.to_string(), key.to_string()))
        {
            return v.clone();
        }
        if let Some(&at) = self.edge_at.get(id) {
            let e = &self.change.edges[at];
            return match key {
                "id" => Value::String(e.id.clone()),
                "kind" => Value::String(e.kind.clone()),
                "weight" => e.weight.map_or(Value::Null, |w| Value::Int(i64::from(w))),
                _ => e.props.get(key).cloned().unwrap_or(Value::Null),
            };
        }
        known.map_or(Value::Null, |e| self.store.edge_property(e, key))
    }

    /// The nodes `MERGE (n:label {props})` matches: the nodes of the store and the ones this change created whose kind is the
    /// label and whose properties equal the given ones (as this change leaves them), by id. The store is asked with its seeks
    /// (`id`, then the label, then a property of a type the seek takes exactly), and falls back to a scan only for a store
    /// without them.
    fn node_matches(
        &self,
        label: Option<&str>,
        props: &[(String, Value)],
    ) -> Result<Vec<(String, Option<NodeId>)>, QueryError> {
        let store = self.store;
        let by_id = props.iter().find_map(|(k, v)| match (k.as_str(), v) {
            ("id", Value::String(s)) => Some(s.as_str()),
            _ => None,
        });
        let mut candidates: Option<Vec<NodeId>> = by_id.and_then(|id| store.nodes_by_id(id));
        if candidates.is_none() && by_id.is_none() {
            candidates = label.and_then(|l| store.nodes_labelled(l));
        }
        if candidates.is_none() && by_id.is_none() {
            candidates = props.iter().find_map(|(k, v)| {
                let exact = matches!(v, Value::String(_) | Value::Bool(_));
                let own = matches!(k.as_str(), "id" | "kind" | "label" | "parentId" | "weight");
                if exact && !own {
                    store.nodes_with_property(k, v).map(|s| s.nodes)
                } else {
                    None
                }
            });
        }
        let mut candidates: BTreeSet<NodeId> = match candidates {
            Some(list) => list.into_iter().collect(),
            None => (0..store.node_count() as u32).map(NodeId).collect(),
        };
        if by_id.is_none() {
            // A seek of the store does not know the assignments of this change; an id never changes, so by id it needs no help.
            candidates.extend(self.touched.iter().copied());
        }
        let wanted = |id: &str, node: Option<NodeId>| {
            label.is_none_or(|l| self.node_value(id, node, "kind") == Value::String(l.to_string()))
                && props
                    .iter()
                    .all(|(k, v)| equals(&self.node_value(id, node, k), v) == Some(true))
        };
        let mut found: Vec<(String, Option<NodeId>)> = Vec::new();
        for n in candidates {
            self.tick(1)?;
            if let Value::String(id) = store.node_property(n, "id") {
                if wanted(&id, Some(n)) {
                    found.push((id, Some(n)));
                }
            }
        }
        match by_id {
            Some(id) => {
                if self.node_at.contains_key(id) && wanted(id, None) {
                    found.push((id.to_string(), None));
                }
            }
            None => {
                for n in &self.change.nodes {
                    self.tick(1)?;
                    if wanted(&n.id, None) {
                        found.push((n.id.clone(), None));
                    }
                }
            }
        }
        found.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(found)
    }

    /// The relationships `MERGE (a)-[:kind {props}]->(b)` matches: those from `a` to `b` (either way when not `directed`, each
    /// once) of that type whose properties equal the given ones, in id order. A scan of the adjacency of `a`, and of the
    /// relationships this change created between the two.
    fn edge_matches(
        &self,
        a: (&str, Option<NodeId>),
        b: (&str, Option<NodeId>),
        directed: bool,
        kind: &str,
        props: &[(String, Value)],
    ) -> Result<Vec<(String, Option<EdgeId>)>, QueryError> {
        let store = self.store;
        let wanted = |id: &str, edge: Option<EdgeId>| {
            self.edge_value(id, edge, "kind") == Value::String(kind.to_string())
                && props
                    .iter()
                    .all(|(k, v)| equals(&self.edge_value(id, edge, k), v) == Some(true))
        };
        let mut found: Vec<(String, Option<EdgeId>)> = Vec::new();
        if let (Some(from), Some(to)) = (a.1, b.1) {
            let direction = if directed {
                Direction::Out
            } else {
                Direction::Both
            };
            for e in store.edges_of(from, direction) {
                self.tick(1)?;
                if e.other != to {
                    continue;
                }
                let id = edge_id(store, e.edge)?;
                if wanted(&id, Some(e.edge)) {
                    found.push((id, Some(e.edge)));
                }
            }
        }
        let mut ends = vec![(a.0.to_string(), b.0.to_string())];
        if !directed && a.0 != b.0 {
            ends.push((b.0.to_string(), a.0.to_string()));
        }
        for end in ends {
            for &at in self.edges_between.get(&end).into_iter().flatten() {
                self.tick(1)?;
                let id = &self.change.edges[at].id;
                if wanted(id, None) {
                    found.push((id.clone(), None));
                }
            }
        }
        found.sort_by(|x, y| x.0.cmp(&y.0));
        Ok(found)
    }
}

/// What a `MERGE` may match on: a value (not null, as in Cypher, which refuses to merge on a null property; not an element).
fn mergeable(key: &str, value: &Value) -> Result<(), QueryError> {
    match value {
        Value::Null => Err(QueryError::runtime(format!(
            "MERGE cannot match on a null property value (`{key}`)"
        ))),
        Value::Node(_) | Value::Edge(_) | Value::Path(_) => Err(QueryError::runtime(format!(
            "MERGE cannot match on `{key}`: a {} is not a property value",
            value.kind()
        ))),
        _ => Ok(()),
    }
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
