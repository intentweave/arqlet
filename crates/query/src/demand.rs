//! Demand (provisional, #278): which properties a plan reads, known from the plan before it runs.
//!
//! A host that loads properties on demand needs to know what a query touches. [`analyze`] reads it from the lowered
//! plan, not from a schema: every property key written in the query (`n.status`, `{owner: 'x'}`, `n['status']`, a
//! parameter used as a key) together with the label or the types the pattern restricts the variable to, and whether the
//! query indexes an element by a key it computes (`n[x]`), which no analysis can name up front.
//!
//! The analysis is a lower bound plus a hint, never a promise: a property read through an expression it cannot type (an
//! item of a list, a comprehension variable) is not listed here. [`crate::exec`] runs on a store that reports what was
//! read and not known (see [`Watching`]), and that closes the gap.

use crate::plan::{Expand, Expr, Op, Plan, Shortest};
use crate::store::{Direction, EdgeRef, GraphStore};
use crate::value::{EdgeId, NodeId, Value};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

/// Which kind of element a key is read from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Target {
    Nodes,
    Edges,
}

/// A key the plan reads, from the elements of `kinds` (labels for nodes, types for edges); `None` is any element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaticKey {
    pub target: Target,
    pub key: String,
    pub kinds: Option<BTreeSet<String>>,
}

/// What a plan reads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Analysis {
    /// Every (target, key) once, in order, with the union of the kinds it is read from.
    pub keys: Vec<StaticKey>,
    /// The plan indexes a node or an edge by a key that is computed per row (`n[x]`): the keys are not known up front.
    pub dynamic: bool,
}

/// How a slot is bound, as far as the analysis needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Slot {
    Node(Option<String>),
    Edge(BTreeSet<String>),
    /// Bound by something else, or more than once: nothing is known of what it holds.
    Other,
}

/// Reads the plan (and, for a `UNION`, every branch). `params` resolve a parameter used as a key.
pub fn analyze(plan: &Plan, params: &BTreeMap<String, Value>) -> Analysis {
    let mut found: BTreeMap<(Target, String), Option<BTreeSet<String>>> = BTreeMap::new();
    let mut dynamic = false;
    visit(plan, params, &mut found, &mut dynamic);
    Analysis {
        keys: found
            .into_iter()
            .map(|((target, key), kinds)| StaticKey { target, key, kinds })
            .collect(),
        dynamic,
    }
}

fn visit(
    plan: &Plan,
    params: &BTreeMap<String, Value>,
    found: &mut BTreeMap<(Target, String), Option<BTreeSet<String>>>,
    dynamic: &mut bool,
) {
    let mut slots: Vec<Option<Slot>> = vec![None; plan.slots];
    let mut bind = |slot: usize, how: Slot| {
        if let Some(cell) = slots.get_mut(slot) {
            *cell = Some(match cell.take() {
                None => how,
                Some(_) => Slot::Other,
            });
        }
    };
    bindings(&plan.ops, &mut bind);
    let mut walker = Walker {
        slots: &slots,
        params,
        found,
        dynamic,
    };
    walker.ops(&plan.ops);
    for op in &plan.ops {
        if let Op::Union { branches, .. } = op {
            for branch in branches {
                visit(branch, params, walker.found, walker.dynamic);
            }
        }
    }
}

/// Records how every operation binds its slots.
fn bindings(ops: &[Op], bind: &mut dyn FnMut(usize, Slot)) {
    for op in ops {
        match op {
            Op::ScanNodes { slot, label, .. } => bind(*slot, Slot::Node(label.clone())),
            // A check narrows a slot bound elsewhere; it binds nothing.
            Op::CheckNode { .. } => {}
            Op::Expand(Expand {
                rel,
                to,
                to_bound,
                to_label,
                types,
                hops,
                rel_bound,
                ..
            }) => {
                if !*rel_bound {
                    bind(
                        *rel,
                        if hops.is_none() {
                            Slot::Edge(types.iter().cloned().collect())
                        } else {
                            Slot::Other
                        },
                    );
                }
                if !*to_bound {
                    bind(*to, Slot::Node(to_label.clone()));
                }
            }
            Op::Shortest(s) => {
                bind(s.expand.rel, Slot::Other);
                if !s.expand.to_bound {
                    bind(s.expand.to, Slot::Node(s.expand.to_label.clone()));
                }
            }
            Op::Optional(inner) => bindings(inner, bind),
            Op::Unwind { slot, .. } => bind(*slot, Slot::Other),
            Op::Project { items, .. } => items.iter().for_each(|(_, s)| bind(*s, Slot::Other)),
            Op::Aggregate { keys, aggregates } => {
                keys.iter().for_each(|(_, s)| bind(*s, Slot::Other));
                aggregates.iter().for_each(|a| bind(a.slot, Slot::Other));
            }
            Op::Filter(_)
            | Op::Distinct(_)
            | Op::Sort(_)
            | Op::Skip(_)
            | Op::Limit(_)
            | Op::Union { .. } => {}
        }
    }
}

struct Walker<'a> {
    slots: &'a [Option<Slot>],
    params: &'a BTreeMap<String, Value>,
    found: &'a mut BTreeMap<(Target, String), Option<BTreeSet<String>>>,
    dynamic: &'a mut bool,
}

impl Walker<'_> {
    fn ops(&mut self, ops: &[Op]) {
        for op in ops {
            match op {
                Op::ScanNodes { slot, props, .. } | Op::CheckNode { slot, props, .. } => {
                    for (key, expr) in props {
                        self.slot_key(*slot, key);
                        self.expr(expr);
                    }
                }
                Op::Expand(e) | Op::Shortest(Shortest { expand: e, .. }) => {
                    if let Op::Shortest(Shortest {
                        filter: Some(f), ..
                    }) = op
                    {
                        f.accept.iter().for_each(|e| self.expr(e));
                    }
                    for (key, expr) in &e.props {
                        self.slot_key(e.rel, key);
                        self.expr(expr);
                    }
                    for (key, expr) in &e.to_props {
                        self.slot_key(e.to, key);
                        self.expr(expr);
                    }
                }
                Op::Optional(inner) => self.ops(inner),
                Op::Filter(e) | Op::Skip(e) | Op::Limit(e) => self.expr(e),
                Op::Unwind { expr, .. } => self.expr(expr),
                Op::Project { items, .. } => items.iter().for_each(|(e, _)| self.expr(e)),
                Op::Aggregate { keys, aggregates } => {
                    keys.iter().for_each(|(e, _)| self.expr(e));
                    aggregates
                        .iter()
                        .filter_map(|a| a.arg.as_ref())
                        .for_each(|e| self.expr(e));
                }
                Op::Sort(keys) => keys.iter().for_each(|k| self.expr(&k.expr)),
                Op::Distinct(_) | Op::Union { .. } => {}
            }
        }
    }

    /// A key read from the element in `slot`, when the slot is known to hold a node or an edge.
    fn slot_key(&mut self, slot: usize, key: &str) {
        let (target, kinds) = match self.slots.get(slot) {
            Some(Some(Slot::Node(label))) => (Target::Nodes, label.iter().cloned().collect()),
            Some(Some(Slot::Edge(types))) => (Target::Edges, types.clone()),
            _ => return,
        };
        let kinds = if kinds.is_empty() { None } else { Some(kinds) };
        self.found
            .entry((target, key.to_string()))
            .and_modify(|have| {
                *have = match (have.take(), &kinds) {
                    (Some(mut a), Some(b)) => {
                        a.extend(b.iter().cloned());
                        Some(a)
                    }
                    _ => None,
                }
            })
            .or_insert(kinds);
    }

    /// The text a key expression stands for when it does not depend on the row.
    fn constant_key(&self, e: &Expr) -> Option<String> {
        match e {
            Expr::Literal(Value::String(s)) => Some(s.clone()),
            Expr::Param(name) => match self.params.get(name) {
                Some(Value::String(s)) => Some(s.clone()),
                _ => None,
            },
            _ => None,
        }
    }

    fn expr(&mut self, e: &Expr) {
        match e {
            Expr::Property(base, key) => {
                if let Expr::Slot(slot) = &**base {
                    self.slot_key(*slot, key);
                }
            }
            Expr::Index(base, index) => {
                if let Expr::Slot(slot) = &**base {
                    if matches!(
                        self.slots.get(*slot),
                        Some(Some(Slot::Node(_) | Slot::Edge(_)))
                    ) {
                        match self.constant_key(index) {
                            Some(key) => self.slot_key(*slot, &key),
                            None => *self.dynamic = true,
                        }
                    }
                } else if self.constant_key(index).is_none() {
                    // An element reached some other way and indexed by a computed key.
                    *self.dynamic = true;
                }
            }
            // The sub-plan of an existence test reads like an `OPTIONAL MATCH` with the same pattern: its own slots are
            // typed by how it binds them, and an imported one keeps what the outer plan knows of it.
            Expr::Exists(x) => {
                let mut slots: Vec<Option<Slot>> = vec![None; x.plan.slots];
                for (from, to) in &x.imports {
                    slots[*to] = self.slots.get(*from).cloned().flatten();
                }
                let mut bind = |slot: usize, how: Slot| {
                    if let Some(cell) = slots.get_mut(slot) {
                        *cell = Some(match cell.take() {
                            None => how,
                            Some(_) => Slot::Other,
                        });
                    }
                };
                bindings(&x.plan.ops, &mut bind);
                let mut inner = Walker {
                    slots: &slots,
                    params: self.params,
                    found: &mut *self.found,
                    dynamic: &mut *self.dynamic,
                };
                inner.ops(&x.plan.ops);
            }
            _ => {}
        }
        e.for_each_child(&mut |child| self.expr(child));
    }
}

/// Provisional (ADR 0044, stage 8a): what a run read through an open end of the store ([`GraphStore::open_end`]): the nodes
/// whose edges it read although the store knows they are incomplete. Kept as a sorted set only (never a hash order), so
/// that the demand a host gets is the same on every platform and for any order the blocks arrived in.
///
/// Unlike [`Missed`] this is not recorded at the store seam (which sees only the first read of a node and direction) but in
/// the executor's adjacency, which every expansion, variable-length walk, `shortestPath` and `EXISTS` reads through.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frontier {
    pub nodes: BTreeSet<NodeId>,
}

impl Frontier {
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
}

/// The nodes a plan starts from by a constant id, and whether it also starts from a scan that no id anchors.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Anchors {
    /// The ids written as `{id: 'x'}` or `{id: $x}` (a literal or a string parameter) on a node the plan scans.
    pub ids: BTreeSet<String>,
    /// Some scan has no such id (a label scan, a scan of every node, an id computed per row, a scan inside an `EXISTS`): on a
    /// partial graph it ranges over the nodes the store holds, which is a subset of the graph's.
    pub unanchored: bool,
    /// The plan has an aggregation, an `OPTIONAL MATCH`, a `LIMIT`, a `SKIP`, a `shortestPath` or an existence test (`EXISTS`,
    /// `NOT EXISTS`): fewer nodes can then change or remove rows instead of only removing them, so the rows of a scan over part
    /// of the graph are not even a subset of the full graph's.
    pub non_monotone: bool,
}

/// Reads the scans of a plan (provisional, ADR 0044 8a): a query that starts from nodes named by id is answered in full once
/// those nodes and what the run reads from them are loaded; a query that starts from a scan is answered for the nodes the
/// store holds, and the answer says so.
pub fn scan_anchors(plan: &Plan, params: &BTreeMap<String, Value>) -> Anchors {
    let mut out = Anchors::default();
    scans_of(plan, params, &mut out);
    out
}

fn scans_of(plan: &Plan, params: &BTreeMap<String, Value>, out: &mut Anchors) {
    ops_scans(&plan.ops, params, out);
}

fn ops_scans(ops: &[Op], params: &BTreeMap<String, Value>, out: &mut Anchors) {
    for op in ops {
        match op {
            Op::ScanNodes { props, .. } => {
                let id = props
                    .iter()
                    .find(|(k, _)| k == "id")
                    .and_then(|(_, e)| match e {
                        Expr::Literal(Value::String(s)) => Some(s.clone()),
                        Expr::Param(name) => match params.get(name) {
                            Some(Value::String(s)) => Some(s.clone()),
                            _ => None,
                        },
                        _ => None,
                    });
                match id {
                    Some(id) => {
                        out.ids.insert(id);
                    }
                    None => out.unanchored = true,
                }
            }
            Op::Optional(inner) => {
                out.non_monotone = true;
                ops_scans(inner, params, out)
            }
            Op::Union { branches, .. } => branches.iter().for_each(|b| scans_of(b, params, out)),
            Op::Skip(e) | Op::Limit(e) => {
                out.non_monotone = true;
                expr_scans(e, params, out)
            }
            Op::Filter(e) | Op::Unwind { expr: e, .. } => expr_scans(e, params, out),
            Op::Project { items, .. } => items.iter().for_each(|(e, _)| expr_scans(e, params, out)),
            Op::Aggregate { keys, aggregates } => {
                out.non_monotone = true;
                keys.iter().for_each(|(e, _)| expr_scans(e, params, out));
                aggregates
                    .iter()
                    .filter_map(|a| a.arg.as_ref())
                    .for_each(|e| expr_scans(e, params, out));
            }
            Op::Sort(keys) => keys.iter().for_each(|k| expr_scans(&k.expr, params, out)),
            Op::Expand(x) => expand_scans(x, params, out),
            Op::CheckNode { props, .. } => {
                props.iter().for_each(|(_, e)| expr_scans(e, params, out))
            }
            Op::Shortest(s) => {
                out.non_monotone = true;
                expand_scans(&s.expand, params, out)
            }
            Op::Distinct(_) => {}
        }
    }
}

fn expand_scans(x: &crate::plan::Expand, params: &BTreeMap<String, Value>, out: &mut Anchors) {
    for (_, e) in x.props.iter().chain(x.to_props.iter()) {
        expr_scans(e, params, out);
    }
}

fn expr_scans(e: &Expr, params: &BTreeMap<String, Value>, out: &mut Anchors) {
    if let Expr::Exists(x) = e {
        out.non_monotone = true;
        let mut inner = Anchors::default();
        scans_of(&x.plan, params, &mut inner);
        // A scan inside an existence test is a pattern part that no import binds: not anchored.
        if !inner.ids.is_empty() || inner.unanchored {
            out.unanchored = true;
        }
    }
    e.for_each_child(&mut |child| expr_scans(child, params, out));
}

/// What a run read of properties that are not known (not loaded), by element.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Missed {
    /// Nodes: key to the ids (once each, ordered).
    pub nodes: BTreeMap<String, BTreeSet<NodeId>>,
    /// Edges: key to the ids.
    pub edges: BTreeMap<String, BTreeSet<EdgeId>>,
}

impl Missed {
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.edges.is_empty()
    }
}

/// A store that asks `known` before it reads a property and, when it is not known, reads null and remembers the element
/// and the key: an unloaded property is never read as a value. The virtual properties of the store (`id`, `kind`, …) are
/// the caller's to declare known. Everything else is the inner store's.
pub struct Watching<'a> {
    inner: &'a dyn GraphStore,
    known_node: &'a dyn Fn(NodeId, &str) -> bool,
    known_edge: &'a dyn Fn(EdgeId, &str) -> bool,
    missed: RefCell<Missed>,
    /// Keys the host declares known for every node (see [`Watching::declare_known`]).
    known_everywhere: &'a [&'a str],
}

impl<'a> Watching<'a> {
    pub fn new(
        inner: &'a dyn GraphStore,
        known_node: &'a dyn Fn(NodeId, &str) -> bool,
        known_edge: &'a dyn Fn(EdgeId, &str) -> bool,
    ) -> Self {
        Watching {
            inner,
            known_node,
            known_edge,
            missed: RefCell::new(Missed::default()),
            known_everywhere: &[],
        }
    }

    /// Declares that these keys (the model's own, such as `id` and `kind`) are known for every node. Only then does the
    /// store offer the id seek (`id`) and the label counts (`kind`): a scan would ask `known_node` for each node it reads,
    /// so without the declaration the executor scans and the demand is the scan's.
    pub fn declare_known(mut self, keys: &'a [&'a str]) -> Self {
        self.known_everywhere = keys;
        self
    }

    /// What was read and not known so far.
    pub fn missed(&self) -> Missed {
        self.missed.borrow().clone()
    }
}

impl GraphStore for Watching<'_> {
    fn node_count(&self) -> usize {
        self.inner.node_count()
    }
    fn node_label(&self, node: NodeId) -> std::borrow::Cow<'_, str> {
        self.inner.node_label(node)
    }
    fn node_property(&self, node: NodeId, key: &str) -> Value {
        if (self.known_node)(node, key) {
            return self.inner.node_property(node, key);
        }
        self.missed
            .borrow_mut()
            .nodes
            .entry(key.to_string())
            .or_default()
            .insert(node);
        Value::Null
    }
    fn edge_count(&self) -> usize {
        self.inner.edge_count()
    }
    fn edge_type(&self, edge: EdgeId) -> std::borrow::Cow<'_, str> {
        self.inner.edge_type(edge)
    }
    fn edge_property(&self, edge: EdgeId, key: &str) -> Value {
        if (self.known_edge)(edge, key) {
            return self.inner.edge_property(edge, key);
        }
        self.missed
            .borrow_mut()
            .edges
            .entry(key.to_string())
            .or_default()
            .insert(edge);
        Value::Null
    }
    fn edges_of(&self, node: NodeId, direction: Direction) -> Vec<EdgeRef> {
        self.inner.edges_of(node, direction)
    }

    fn edges_into(&self, node: NodeId, direction: Direction, out: &mut Vec<EdgeRef>) {
        self.inner.edges_into(node, direction, out);
    }

    // The prebuilt rows are the inner store's (#314): structure, no payload is read.
    fn edge_row_len(&self, node: NodeId, direction: Direction) -> Option<usize> {
        self.inner.edge_row_len(node, direction)
    }

    fn edge_at(&self, node: NodeId, direction: Direction, position: usize) -> Option<EdgeRef> {
        self.inner.edge_at(node, direction, position)
    }

    // The open end of a partial graph is the inner store's (ADR 0044, 8a).
    fn open_end(&self, node: NodeId, direction: Direction) -> bool {
        self.inner.open_end(node, direction)
    }

    // The ends of an edge are structure, not payload: `startNode` and `endNode` read no property.
    fn edge_ends(&self, edge: EdgeId) -> Option<(NodeId, NodeId)> {
        self.inner.edge_ends(edge)
    }

    // A seek or a count that reads the model's own keys skips the scan's `known_node` asks, so it is offered only when the
    // host declared the key known for every node. The label list reads no property (a scan checks `node_label`).
    fn nodes_by_id(&self, id: &str) -> Option<Vec<NodeId>> {
        if !self.known_everywhere.contains(&"id") {
            return None;
        }
        self.inner.nodes_by_id(id)
    }

    fn nodes_labelled(&self, label: &str) -> Option<Vec<NodeId>> {
        self.inner.nodes_labelled(label)
    }

    fn label_counts(&self) -> Option<Vec<(String, usize)>> {
        if !self.known_everywhere.contains(&"kind") {
            return None;
        }
        self.inner.label_counts()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{CmpOp, Column};

    fn scan(slot: usize, label: Option<&str>) -> Op {
        Op::ScanNodes {
            slot,
            label: label.map(String::from),
            props: vec![],
        }
    }

    fn plan(ops: Vec<Op>) -> Plan {
        Plan {
            slots: 4,
            ops,
            columns: vec![Column {
                name: "x".into(),
                slot: 1,
            }],
        }
    }

    fn prop(slot: usize, key: &str) -> Expr {
        Expr::Property(Box::new(Expr::Slot(slot)), key.into())
    }

    #[test]
    fn a_key_read_from_a_labelled_variable_carries_its_kind() {
        let p = plan(vec![
            scan(0, Some("Service")),
            Op::Filter(Expr::Compare(
                Box::new(prop(0, "status")),
                vec![(CmpOp::Eq, Expr::Literal(Value::String("up".into())))],
            )),
            Op::Project {
                items: vec![(prop(0, "owner"), 1)],
                distinct: false,
            },
        ]);
        let a = analyze(&p, &BTreeMap::new());
        assert!(!a.dynamic);
        assert_eq!(a.keys.len(), 2);
        assert_eq!(a.keys[0].key, "owner");
        assert_eq!(
            a.keys[1].kinds,
            Some(["Service".to_string()].into_iter().collect())
        );
    }

    #[test]
    fn a_variable_without_a_label_reads_from_any_kind_and_kinds_union() {
        let p = plan(vec![
            scan(0, None),
            scan(2, Some("A")),
            scan(3, Some("B")),
            Op::Project {
                items: vec![(prop(0, "k"), 1)],
                distinct: false,
            },
            Op::Filter(Expr::IsNull(Box::new(prop(2, "x")), false)),
            Op::Filter(Expr::IsNull(Box::new(prop(3, "x")), false)),
        ]);
        let a = analyze(&p, &BTreeMap::new());
        let k = a.keys.iter().find(|k| k.key == "k").unwrap();
        assert_eq!(k.kinds, None);
        let x = a.keys.iter().find(|k| k.key == "x").unwrap();
        assert_eq!(
            x.kinds,
            Some(["A".to_string(), "B".to_string()].into_iter().collect())
        );
    }

    #[test]
    fn an_index_by_a_parameter_is_a_static_key_and_by_a_row_value_is_dynamic() {
        let by = |index: Expr| {
            plan(vec![
                scan(0, Some("A")),
                Op::Project {
                    items: vec![(Expr::Index(Box::new(Expr::Slot(0)), Box::new(index)), 1)],
                    distinct: false,
                },
            ])
        };
        let params: BTreeMap<_, _> = [("k".to_string(), Value::String("status".into()))].into();
        let a = analyze(&by(Expr::Param("k".into())), &params);
        assert!(!a.dynamic);
        assert_eq!(a.keys[0].key, "status");
        let a = analyze(&by(Expr::Slot(2)), &params);
        assert!(a.dynamic);
        assert!(a.keys.is_empty());
    }
}
