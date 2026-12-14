//! The plan as text (provisional, #411): which operators a query runs and which way each step takes, without running it.
//!
//! [`explain`] walks a [`Plan`] and prints one line per operator, indented by nesting (`OPTIONAL MATCH`, `UNION` branches,
//! `EXISTS`). It states the choice the executor makes at the operators that have a fast path and, where the fast path is not
//! taken, the reason:
//!
//! - a node scan: `id seek`, `property-index seek`, `range seek`, `STARTS WITH seek`, `label index scan` or `full scan`
//!   (probed on the store with the constants of the query, so it says what this store does);
//! - `ORDER BY … LIMIT`: `ordered index page` (from the store's order of one key), `top-k heap`, or the plain sort;
//! - `count(*)` and `count` by label: `label counts`;
//! - a variable-length step: `breadth-first reach (visited set)` or `path walk (edge-unique DFS)` with the reason, from the same
//!   decision the executor takes (`reach_decision`, `exists_decision`).
//!
//! What depends on the data at run time (a top-k heap is used only when more rows than `skip + limit` arrive; an ordered page
//! only when it is a cut of the rows) is written as a condition. The text depends on the plan, the constants and what the store
//! can seek, never on the machine: it is the same natively and in WASM. Variables are slots (`s0`, `s1`, …).

use crate::exec::{
    edge_reach_decision, edge_reach_shape, exists_decision, exists_multi_decision,
    first_path_decision, id_conjunct, later_filter, reach_decision, reach_decision_with,
};
use crate::plan::{AggFunc, BinOp, CmpOp, Exists, Expand, Expr, Function, Op, Plan, Slot, SortKey};
use crate::store::{Direction, GraphStore, PropertyRange, SeekProbe};
use crate::value::Value;
use std::collections::BTreeMap;
use std::fmt::Write;

/// The plan as text; see the module. `params` are the values of the `$name` parameters (a seek is probed with them).
pub fn explain(plan: &Plan, store: &dyn GraphStore, params: &BTreeMap<String, Value>) -> String {
    let mut out = String::new();
    let cx = Cx { store, params };
    let columns: Vec<String> = plan
        .columns
        .iter()
        .map(|c| format!("{} = s{}", c.name, c.slot))
        .collect();
    let _ = writeln!(out, "Plan ({})", columns.join(", "));
    cx.ops(plan, 1, &mut out, Mode::Rows);
    out
}

/// The way the executor runs a list of operations, which decides which fast paths it may take there.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// The main pipeline and every `UNION` branch (`rows_from`): seeks, the ordered page, label counts, breadth-first steps.
    Rows,
    /// Inside `OPTIONAL MATCH` (`apply_op` without `reach`): the seek of the pattern's own properties and the label index, no
    /// filter seek, never breadth first.
    Optional,
    /// Inside `OPTIONAL MATCH` whose pattern is one variable-length step with its filters (#411): as `Optional`, but the step
    /// is decided with the operations after the `OPTIONAL MATCH` (the plan given holds them behind its own).
    OptionalReach,
    /// Inside `EXISTS` (`exists_from`): a full scan, breadth first only by `exists_decision`.
    Exists,
}

struct Cx<'a> {
    store: &'a dyn GraphStore,
    params: &'a BTreeMap<String, Value>,
}

fn pad(depth: usize) -> String {
    "  ".repeat(depth)
}

impl Cx<'_> {
    fn ops(&self, plan: &Plan, depth: usize, out: &mut String, mode: Mode) {
        self.ops_upto(plan, plan.ops.len(), depth, out, mode);
    }

    /// [`Cx::ops`] for the first `upto` operations of `plan` (the ones after them only inform the decisions).
    fn ops_upto(&self, plan: &Plan, upto: usize, depth: usize, out: &mut String, mode: Mode) {
        let mut i = 0;
        while i < upto {
            let ind = pad(depth);
            if mode == Mode::Rows && i == 0 {
                if let Some((used, text)) = self.ordered(plan) {
                    let _ = writeln!(out, "{ind}OrderedIndexPage {text}");
                    i += used;
                    continue;
                }
                if crate::exec::edge_count_shape(plan) {
                    let _ = writeln!(
                        out,
                        "{ind}EdgeCount -> the store's number of edges, no scan of nodes or edges (charges the read)"
                    );
                    i += 3;
                    continue;
                }
                if let Some(text) = self.counts(plan) {
                    let _ = writeln!(out, "{ind}LabelCounts {text}");
                    i += 2;
                    continue;
                }
            }
            match &plan.ops[i] {
                Op::ScanNodes { slot, label, props } => {
                    let filter = match plan.ops.get(i + 1) {
                        Some(Op::Filter(e)) => Some(e),
                        _ => later_filter(&plan.ops[i + 1..]),
                    };
                    let how = match mode {
                        Mode::Rows if self.edge_seek_form(plan, i).is_some() => {
                            self.edge_seek_form(plan, i).unwrap_or_default()
                        }
                        Mode::Rows => self.scan_form(*slot, label, props, filter),
                        // `apply_op` scans with no `WHERE` fused in.
                        Mode::Optional | Mode::OptionalReach => {
                            self.scan_form(*slot, label, props, None)
                        }
                        Mode::Exists => "full scan (no seek inside EXISTS)".to_string(),
                    };
                    let _ = writeln!(
                        out,
                        "{ind}ScanNodes s{slot}{} -> {how}",
                        node_pattern(label, props)
                    );
                }
                Op::CheckNode { slot, label, props } => {
                    let _ = writeln!(out, "{ind}CheckNode s{slot}{}", node_pattern(label, props));
                }
                Op::Expand(x) => {
                    let _ = writeln!(out, "{ind}Expand {}", self.expand(plan, i, x, mode));
                }
                Op::Shortest(sh) => {
                    let x = &sh.expand;
                    let arrow = match x.direction {
                        Direction::Out => "->",
                        Direction::In => "<-",
                        Direction::Both => "-",
                    };
                    let types = if x.types.is_empty() {
                        String::new()
                    } else {
                        format!(":{}", x.types.join("|"))
                    };
                    let props = if x.props.is_empty() {
                        String::new()
                    } else {
                        format!(" {}", prop_map(&x.props))
                    };
                    let (min, max) = x.hops.unwrap_or((1, None));
                    let range = match max {
                        Some(m) => format!("*{min}..{m}"),
                        None => format!("*{min}.."),
                    };
                    let (name, how) = if sh.all {
                        (
                            "AllShortestPaths",
                            "all paths of the minimal length, each once",
                        )
                    } else {
                        ("ShortestPath", "one path of the minimal length")
                    };
                    let stops = if x.to_bound {
                        "from both ends, the smaller frontier first, stops where they meet; rows that share an end read one search"
                    } else {
                        "one search from the start over everything it reaches, a free end node"
                    };
                    let _ = writeln!(
                        out,
                        "{ind}{name} (s{}){arrow}[s{}{types}{props}{range}]{arrow}(s{}{}) -> shortest path (breadth-first, parents; {stops}; {how})",
                        x.from,
                        x.rel,
                        x.to,
                        if x.to_bound {
                            String::new()
                        } else {
                            node_pattern(&x.to_label, &x.to_props)
                        }
                    );
                    if let Some(f) = &sh.filter {
                        let accept = match (f.accept.len(), sh.all) {
                            (0, _) => String::new(),
                            (n, false) => format!(
                                "; {n} more over the whole path: the first of the shortest paths that passes is kept"
                            ),
                            (n, true) => format!("; {n} more over the whole path: filtered after the search"),
                        };
                        let _ = writeln!(
                            out,
                            "{ind}  path predicates used by the search: {} per edge, {} per node{accept}",
                            f.edges.len(),
                            f.nodes.len()
                        );
                    }
                }
                Op::Optional(inner) => {
                    let _ = writeln!(out, "{ind}Optional");
                    match crate::exec::optional_reach_plan(plan, i, inner) {
                        Some((sub, _)) => {
                            self.ops_upto(&sub, inner.len(), depth + 1, out, Mode::OptionalReach)
                        }
                        None => {
                            let sub = Plan {
                                slots: plan.slots,
                                ops: inner.clone(),
                                columns: Vec::new(),
                            };
                            self.ops(&sub, depth + 1, out, Mode::Optional);
                        }
                    }
                }
                Op::Filter(e) => {
                    let _ = writeln!(out, "{ind}Filter {}", expr(e));
                    self.exists_in(e, depth + 1, out);
                }
                Op::Unwind { expr: e, slot } => {
                    let fused = mode == Mode::Rows && fused_into_step(plan, i);
                    let note = if fused {
                        " (fused into the step above)"
                    } else {
                        ""
                    };
                    let _ = writeln!(out, "{ind}Unwind {} AS s{slot}{note}", expr(e));
                }
                Op::Project { items, distinct } => {
                    let list: Vec<String> = items
                        .iter()
                        .map(|(e, s)| format!("{} AS s{s}", expr(e)))
                        .collect();
                    let note = if mode == Mode::Rows && fused_into_step(plan, i) {
                        " (fused into the step above: the path is not built)"
                    } else {
                        ""
                    };
                    let _ = writeln!(
                        out,
                        "{ind}Project{} [{}]{note}",
                        if *distinct { " DISTINCT" } else { "" },
                        list.join(", ")
                    );
                    for (e, _) in items {
                        self.exists_in(e, depth + 1, out);
                    }
                }
                Op::Aggregate { keys, aggregates } => {
                    let k: Vec<String> = keys
                        .iter()
                        .map(|(e, s)| format!("{} AS s{s}", expr(e)))
                        .collect();
                    let a: Vec<String> = aggregates
                        .iter()
                        .map(|a| {
                            format!(
                                "{}({}{}) AS s{}",
                                agg(a.func),
                                if a.distinct { "DISTINCT " } else { "" },
                                a.arg.as_ref().map_or("*".to_string(), expr),
                                a.slot
                            )
                        })
                        .collect();
                    let _ = writeln!(
                        out,
                        "{ind}Aggregate keys [{}] aggregates [{}]",
                        k.join(", "),
                        a.join(", ")
                    );
                }
                Op::Distinct(slots) => {
                    let _ = writeln!(out, "{ind}Distinct {}", slot_list(slots));
                }
                Op::Sort(keys) => {
                    let (skip, limit) = match (plan.ops.get(i + 1), plan.ops.get(i + 2)) {
                        (Some(Op::Skip(s)), Some(Op::Limit(l))) => (Some(s), Some(l)),
                        (Some(Op::Limit(l)), _) => (None, Some(l)),
                        _ => (None, None),
                    };
                    match limit {
                        Some(l) => {
                            let skip_text =
                                skip.map_or(String::new(), |s| format!("SKIP {} ", expr(s)));
                            let _ = writeln!(
                                out,
                                "{ind}Sort {} -> top-k heap ({skip_text}LIMIT {}) when more rows than skip + limit arrive, else full stable sort",
                                sort_keys(keys),
                                expr(l)
                            );
                            i += if skip.is_some() { 3 } else { 2 };
                            continue;
                        }
                        None => {
                            let _ =
                                writeln!(out, "{ind}Sort {} -> full stable sort", sort_keys(keys));
                        }
                    }
                }
                Op::Skip(e) => {
                    let _ = writeln!(out, "{ind}Skip {}", expr(e));
                }
                Op::Limit(e) => {
                    let early = mode == Mode::Rows
                        && crate::exec::first_k_range(plan)
                            .is_some_and(|(_, l)| std::ptr::eq(l, e));
                    let _ = writeln!(
                        out,
                        "{ind}Limit {}{}",
                        expr(e),
                        if early {
                            " -> first-k: the operations before it stop once skip + limit rows exist (a prefix of the full run, same order; not with overBudget)"
                        } else {
                            ""
                        }
                    );
                }
                Op::Union { branches, distinct } => {
                    let _ = writeln!(out, "{ind}Union{}", if *distinct { "" } else { " ALL" });
                    for (b, branch) in branches.iter().enumerate() {
                        let _ = writeln!(out, "{ind}  Branch {}", b + 1);
                        self.ops(branch, depth + 2, out, Mode::Rows);
                    }
                }
            }
            i += 1;
        }
    }

    /// The `EXISTS` sub-plans inside an expression, printed under their operator.
    fn exists_in(&self, e: &Expr, depth: usize, out: &mut String) {
        if let Expr::Exists(x) = e {
            let Exists { plan, imports } = &**x;
            let imp: Vec<String> = imports.iter().map(|(a, b)| format!("s{a}->s{b}")).collect();
            let _ = writeln!(
                out,
                "{}Exists (stops at the first row; imports {})",
                pad(depth),
                imp.join(", ")
            );
            if exists_multi_decision(x).is_ok() {
                let _ = writeln!(
                    out,
                    "{}multi-source: once the searches of the start nodes have cost more than one search from the targets (the store's nodes and edges), one reverse search from all targets answers every start node that is not a target itself",
                    pad(depth + 1)
                );
            }
            self.ops(plan, depth + 1, out, Mode::Exists);
            return;
        }
        e.for_each_child(&mut |c| self.exists_in(c, depth, out));
    }

    fn expand(&self, plan: &Plan, i: usize, x: &Expand, mode: Mode) -> String {
        let arrow = match x.direction {
            Direction::Out => "->",
            Direction::In => "<-",
            Direction::Both => "-",
        };
        let types = if x.types.is_empty() {
            String::new()
        } else {
            format!(":{}", x.types.join("|"))
        };
        let props = if x.props.is_empty() {
            String::new()
        } else {
            format!(" {}", prop_map(&x.props))
        };
        let end = if x.to_bound {
            format!("s{} (bound)", x.to)
        } else {
            format!("s{}{}", x.to, node_pattern(&x.to_label, &x.to_props))
        };
        let dir = match x.direction {
            Direction::Out => "out",
            Direction::In => "in",
            Direction::Both => "both",
        };
        let head = format!(
            "(s{}){arrow}[s{}{types}{props}]{arrow}({end}) {dir}",
            x.from, x.rel
        );
        let Some((min, max)) = x.hops else {
            return format!("{head} -> one hop (adjacency)");
        };
        let range = match max {
            Some(m) => format!("*{min}..{m}"),
            None => format!("*{min}.."),
        };
        if mode == Mode::Rows && edge_reach_decision(plan, i, true).is_ok() {
            let by_values = edge_reach_decision(plan, i, false).is_err();
            return format!(
                "{head} {range} -> breadth-first reach of the edges (visited set; one row per edge seen within the depth, nearest first; the UNWIND below is fused into this step){}",
                if by_values {
                    "; values of the edge: the query runs again on the path walk if two equal values of different kinds (1 and 1.0) meet in a group"
                } else {
                    ""
                }
            );
        }
        let decision = match mode {
            Mode::Rows => reach_decision(plan, i),
            Mode::Exists => exists_decision(plan, i),
            // `OPTIONAL MATCH` runs its steps through `apply_op` with `reach` false: always the walk.
            Mode::OptionalReach => reach_decision(plan, i),
            Mode::Optional => Err(
                "inside OPTIONAL MATCH a step is breadth first only when the pattern is that one step and its WHERE",
            ),
        };
        let how = match decision {
            Ok(()) => {
                let rows = matches!(mode, Mode::Rows | Mode::OptionalReach);
                let by_values = rows && reach_decision_with(plan, i, false).is_err();
                let tail = if rows {
                    "breadth-first reach (visited set; one row per end node, nearest first)"
                } else {
                    "breadth-first reach (visited set; the last step stops at its first end node)"
                };
                let mut how = tail.to_string();
                if by_values {
                    how.push_str("; values of the end node: the query runs again on the path walk if two equal values of different kinds (1 and 1.0) meet in a group");
                }
                how
            }
            Err(why) => {
                let one = |e: &Expr| matches!(self.constant(e), Some(Value::Int(1)));
                if mode == Mode::Rows && first_path_decision(plan, i, &one).is_ok() {
                    "first path of a LIMIT 1 (breadth-first search, stops at the first end node that fits; the path is one of the fewest edges, as shortestPath gives, not the walk's first)".to_string()
                } else {
                    format!(
                        "path walk (edge-unique DFS): {why}; one path between two nodes is shortestPath((a)-[*..n]-(b)), the edges of a reach set UNWIND r AS e"
                    )
                }
            }
        };
        let cap = if max.is_none() && decision.is_err() {
            "; unbounded `*` stops at the hop limit"
        } else {
            ""
        };
        format!("{head} {range} -> {how}{cap}")
    }

    fn constant(&self, e: &Expr) -> Option<Value> {
        match e {
            Expr::Literal(v) => Some(v.clone()),
            Expr::Param(name) => self.params.get(name).cloned(),
            Expr::List(items) => items
                .iter()
                .map(|i| self.constant(i))
                .collect::<Option<Vec<_>>>()
                .map(Value::List),
            _ => None,
        }
    }

    fn scan_form(
        &self,
        slot: Slot,
        label: &Option<String>,
        props: &[(String, Expr)],
        filter: Option<&Expr>,
    ) -> String {
        if let Some((key, e)) = props.first() {
            if key == "id" {
                if let Some(Value::String(id)) = self.constant(e) {
                    if self.store.can_seek(SeekProbe::Id(&id)) {
                        return "id seek".into();
                    }
                }
            } else if let Some(v) = self.constant(e) {
                let plain = !matches!(
                    v,
                    Value::List(_)
                        | Value::Null
                        | Value::Map(_)
                        | Value::Node(_)
                        | Value::Edge(_)
                        | Value::Path(_)
                );
                if plain && self.store.can_seek(SeekProbe::Property(key, &v)) {
                    return format!("property-index seek ({key} =)");
                }
            }
        } else if let Some(filter) = filter {
            if let Some((e, in_list)) = id_conjunct(filter, slot) {
                if in_list {
                    if let Some(Value::List(items)) = self.constant(e) {
                        let all = items.iter().all(|v| match v {
                            Value::String(id) => self.store.can_seek(SeekProbe::Id(id)),
                            _ => false,
                        });
                        if all {
                            return "id seek (IN list)".into();
                        }
                    }
                } else if let Some(Value::String(id)) = self.constant(e) {
                    if self.store.can_seek(SeekProbe::Id(&id)) {
                        return "id seek (from WHERE)".into();
                    }
                }
            }
            if let Some(how) = self.filter_seek(filter, slot, false) {
                // A seek named by a condition that is not the whole `WHERE` holds only when every node has a value of the key.
                let whole = !matches!(filter, Expr::Binary(BinOp::And, _, _));
                return if whole || how.starts_with("id seek") {
                    how
                } else {
                    format!("{how}; only if every node has a value of the key, else a scan")
                };
            }
        }
        if let Some(l) = label {
            if self.store.can_seek(SeekProbe::Label(l)) {
                return format!("label index scan ({l})");
            }
        }
        let why = if props.is_empty() && filter.is_none() {
            "no anchor"
        } else {
            "no seek applies (non-constant, no index in this store, or not the leftmost condition)"
        };
        format!("full scan ({why})")
    }

    /// How a pattern that starts from nodes nobody anchors starts from the edges instead (provisional, #539), when the store
    /// seeks the relationship's key (see `crate::exec::edge_seek_shape`). Said for a plain run: a `LIMIT` without `ORDER BY`
    /// or `overBudget: "answer"` scans.
    fn edge_seek_form(&self, plan: &Plan, i: usize) -> Option<String> {
        let shape = crate::exec::edge_seek_shape(plan, i)?;
        let x = shape.expand;
        let mut how = None;
        if let Some((key, e)) = shape.equal {
            if let Some(v) = self.constant(e) {
                let plain = !matches!(
                    v,
                    Value::List(_)
                        | Value::Null
                        | Value::Map(_)
                        | Value::Node(_)
                        | Value::Edge(_)
                        | Value::Path(_)
                );
                if plain && self.store.can_seek(SeekProbe::EdgeProperty(key, &v)) {
                    how = Some(format!("property-index seek ({key} =)"));
                }
            }
        }
        if how.is_none() {
            if let Some(filter) = shape.filter {
                if let Some(found) = self.filter_seek(filter, x.rel, true) {
                    let whole = !matches!(filter, Expr::Binary(BinOp::And, _, _));
                    how = Some(if whole {
                        found
                    } else {
                        format!("{found}; only if every edge has a value of the key, else a scan")
                    });
                }
            }
        }
        how.map(|how| {
            format!(
                "edge seek on s{}: {how}; the expansion starts from the ends of the edges found, in the scan's order",
                x.rel
            )
        })
    }

    /// The seek a `WHERE` whose leftmost condition compares a property of the scanned node with a constant gives.
    fn filter_seek(&self, filter: &Expr, slot: Slot, edges: bool) -> Option<String> {
        fn property_probe<'a>(edges: bool, key: &'a str, value: &'a Value) -> SeekProbe<'a> {
            if edges {
                SeekProbe::EdgeProperty(key, value)
            } else {
                SeekProbe::Property(key, value)
            }
        }
        fn range_probe<'a>(edges: bool, key: &'a str, range: &'a PropertyRange) -> SeekProbe<'a> {
            if edges {
                SeekProbe::EdgeRange(key, range)
            } else {
                SeekProbe::Range(key, range)
            }
        }
        fn leftmost(f: &Expr) -> &Expr {
            match f {
                Expr::Binary(BinOp::And, left, _) => leftmost(left),
                other => other,
            }
        }
        let on_slot = |e: &Expr| matches!(e, Expr::Property(b, _) if **b == Expr::Slot(slot));
        let key_of = |e: &Expr| match e {
            Expr::Property(_, k) => k.clone(),
            _ => String::new(),
        };
        match leftmost(filter) {
            Expr::Compare(a, links) => {
                let [(op, b)] = links.as_slice() else {
                    return None;
                };
                let (property, constant, flipped) = if on_slot(a) {
                    (&**a, b, false)
                } else if on_slot(b) {
                    (b, &**a, true)
                } else {
                    return None;
                };
                let key = key_of(property);
                let value = self.constant(constant)?;
                if *op == CmpOp::Eq {
                    let plain = !matches!(
                        value,
                        Value::List(_)
                            | Value::Null
                            | Value::Map(_)
                            | Value::Node(_)
                            | Value::Edge(_)
                    );
                    return (plain && self.store.can_seek(property_probe(edges, &key, &value)))
                        .then(|| format!("property-index seek ({key} =, from WHERE)"));
                }
                if !matches!(
                    value,
                    Value::Int(_) | Value::Float(_) | Value::String(_) | Value::Bool(_)
                ) {
                    return None;
                }
                let op = match (op, flipped) {
                    (CmpOp::Ne, _) => return None,
                    (op, false) => *op,
                    (CmpOp::Lt, true) => CmpOp::Gt,
                    (CmpOp::Gt, true) => CmpOp::Lt,
                    (CmpOp::Le, true) => CmpOp::Ge,
                    (CmpOp::Ge, true) => CmpOp::Le,
                    (op, true) => *op,
                };
                let (range, sign) = match op {
                    CmpOp::Lt => (PropertyRange::Lt(value), "<"),
                    CmpOp::Le => (PropertyRange::Le(value), "<="),
                    CmpOp::Gt => (PropertyRange::Gt(value), ">"),
                    _ => (PropertyRange::Ge(value), ">="),
                };
                self.store
                    .can_seek(range_probe(edges, &key, &range))
                    .then(|| format!("range seek ({key} {sign}, from WHERE)"))
            }
            Expr::Binary(BinOp::StartsWith, property, prefix) if on_slot(property) => {
                let Value::String(p) = self.constant(prefix)? else {
                    return None;
                };
                let key = key_of(property);
                let range = PropertyRange::StartsWith(p);
                self.store
                    .can_seek(range_probe(edges, &key, &range))
                    .then(|| format!("STARTS WITH seek ({key}, from WHERE)"))
            }
            Expr::In(property, list) if on_slot(property) => {
                let key = key_of(property);
                let Value::List(items) = self.constant(list)? else {
                    return None;
                };
                let all = items.iter().all(|v| {
                    !matches!(v, Value::List(_) | Value::Null | Value::Map(_))
                        && self.store.can_seek(property_probe(edges, &key, v))
                });
                all.then(|| format!("property-index seek ({key} IN, from WHERE)"))
            }
            _ => None,
        }
    }

    /// `MATCH (n[:L]) [WHERE n.k IS NOT NULL] RETURN … ORDER BY n.k [DESC] [SKIP s] LIMIT k` read from the store's order.
    fn ordered(&self, plan: &Plan) -> Option<(usize, String)> {
        let ops = &plan.ops;
        let Some(Op::ScanNodes { slot, props, .. }) = ops.first() else {
            return None;
        };
        if !props.is_empty() {
            return None;
        }
        let prop = |e: &Expr| -> Option<String> {
            match e {
                Expr::Property(b, k) if **b == Expr::Slot(*slot) => Some(k.clone()),
                _ => None,
            }
        };
        let mut at = 1;
        let mut present: Option<String> = None;
        if let Some(Op::Filter(Expr::IsNull(inner, true))) = ops.get(at) {
            present = Some(prop(inner)?);
            at += 1;
        }
        let mut project: Option<&Vec<(Expr, Slot)>> = None;
        if let Some(Op::Project {
            items,
            distinct: false,
        }) = ops.get(at)
        {
            for (e, _) in items {
                let clean = match e {
                    Expr::Slot(s) => s == slot,
                    e => prop(e).is_some_and(|k| self.store.property_reads_cleanly(&k)),
                };
                if !clean {
                    return None;
                }
            }
            project = Some(items);
            at += 1;
        }
        let Some(Op::Sort(keys)) = ops.get(at) else {
            return None;
        };
        let [sort] = keys.as_slice() else {
            return None;
        };
        let key = match &sort.expr {
            Expr::Slot(p) => prop(&project?.iter().find(|(_, s)| s == p)?.0)?,
            e => prop(e)?,
        };
        if present.as_ref().is_some_and(|k| *k != key) {
            return None;
        }
        at += 1;
        let count = |e: &Expr| match self.constant(e) {
            Some(Value::Int(n)) if n >= 0 => Some(n as usize),
            _ => None,
        };
        let (skip, limit) = match (ops.get(at), ops.get(at + 1)) {
            (Some(Op::Skip(s)), Some(Op::Limit(l))) => (Some(s), l),
            (Some(Op::Limit(l)), _) => (None, l),
            _ => return None,
        };
        let skipped = match skip {
            Some(s) => count(s)?,
            None => 0,
        };
        let take = count(limit)?;
        let used = at + if skip.is_some() { 2 } else { 1 };
        if !self.store.can_seek(SeekProbe::Order(&key)) {
            return None;
        }
        Some((
            used,
            format!(
                "({key}{}, skip {skipped}, limit {take}) -> page read from the store's order, no scan of all rows (when skip + limit is below the rows; charges the lookup, the entries it passes and the page)",
                if sort.descending { " DESC" } else { "" }
            ),
        ))
    }

    /// `MATCH (n) RETURN labels(n) | n.kind, count(*)` and `MATCH (n:L) RETURN count(*)` from the store's label counts.
    fn counts(&self, plan: &Plan) -> Option<String> {
        let (Some(Op::ScanNodes { slot, label, props }), Some(Op::Aggregate { keys, aggregates })) =
            (plan.ops.first(), plan.ops.get(1))
        else {
            return None;
        };
        if !props.is_empty() {
            return None;
        }
        let counts_only = aggregates.iter().all(|a| {
            a.func == AggFunc::Count
                && !a.distinct
                && match &a.arg {
                    None => true,
                    Some(Expr::Slot(s)) => s == slot,
                    _ => false,
                }
        });
        let by_label = match keys.as_slice() {
            [] => false,
            [(Expr::Property(b, k), _)]
                if label.is_none() && k == "kind" && **b == Expr::Slot(*slot) =>
            {
                true
            }
            [(Expr::Call(Function::Labels, args), _)]
                if label.is_none() && args.as_slice() == [Expr::Slot(*slot)] =>
            {
                true
            }
            _ => return None,
        };
        if !counts_only {
            return None;
        }
        if !self.store.can_seek(SeekProbe::LabelCounts) {
            return None;
        }
        Some(format!(
            "({}) -> counts read from the store's label index, no node scan (charges the lookup and the counts it reads)",
            if by_label { "by label" } else { "total" }
        ))
    }
}

fn node_pattern(label: &Option<String>, props: &[(String, Expr)]) -> String {
    let mut s = String::new();
    if let Some(l) = label {
        let _ = write!(s, ":{l}");
    }
    if !props.is_empty() {
        let _ = write!(s, " {}", prop_map(props));
    }
    s
}

fn prop_map(props: &[(String, Expr)]) -> String {
    let list: Vec<String> = props
        .iter()
        .map(|(k, v)| format!("{k}: {}", expr(v)))
        .collect();
    format!("{{{}}}", list.join(", "))
}

fn slot_list(slots: &[Slot]) -> String {
    let list: Vec<String> = slots.iter().map(|s| format!("s{s}")).collect();
    format!("[{}]", list.join(", "))
}

fn sort_keys(keys: &[SortKey]) -> String {
    let list: Vec<String> = keys
        .iter()
        .map(|k| {
            format!(
                "{}{}",
                expr(&k.expr),
                if k.descending { " DESC" } else { "" }
            )
        })
        .collect();
    format!("[{}]", list.join(", "))
}

fn agg(f: AggFunc) -> &'static str {
    match f {
        AggFunc::Count => "count",
        AggFunc::Sum => "sum",
        AggFunc::Min => "min",
        AggFunc::Max => "max",
        AggFunc::Avg => "avg",
        AggFunc::Collect => "collect",
    }
}

fn literal(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => format!("{f:?}"),
        Value::String(s) => format!("{s:?}"),
        Value::List(items) => {
            let list: Vec<String> = items.iter().map(literal).collect();
            format!("[{}]", list.join(", "))
        }
        Value::Map(_) => "{…}".into(),
        Value::Node(n) => format!("node#{}", n.0),
        Value::Edge(e) => format!("edge#{}", e.0),
        Value::Path(_) => "path".into(),
    }
}

fn cmp(op: CmpOp) -> &'static str {
    match op {
        CmpOp::Eq => "=",
        CmpOp::Ne => "<>",
        CmpOp::Lt => "<",
        CmpOp::Gt => ">",
        CmpOp::Le => "<=",
        CmpOp::Ge => ">=",
    }
}

fn bin(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Mod => "%",
        BinOp::And => "AND",
        BinOp::Or => "OR",
        BinOp::Xor => "XOR",
        BinOp::StartsWith => "STARTS WITH",
        BinOp::EndsWith => "ENDS WITH",
        BinOp::Contains => "CONTAINS",
    }
}

/// An expression, compact and deterministic; the forms that matter for a plan, `…` for the rest.
fn expr(e: &Expr) -> String {
    match e {
        Expr::Literal(v) => literal(v),
        Expr::Param(n) => format!("${n}"),
        Expr::Slot(s) => format!("s{s}"),
        Expr::Property(b, k) => format!("{}.{k}", expr(b)),
        Expr::List(items) => {
            let list: Vec<String> = items.iter().map(expr).collect();
            format!("[{}]", list.join(", "))
        }
        Expr::Not(x) => format!("NOT {}", expr(x)),
        Expr::Neg(x) => format!("-{}", expr(x)),
        Expr::Binary(op, a, b) => format!("({} {} {})", expr(a), bin(*op), expr(b)),
        Expr::Compare(a, chain) => {
            let mut s = format!("({}", expr(a));
            for (op, b) in chain {
                let _ = write!(s, " {} {}", cmp(*op), expr(b));
            }
            s.push(')');
            s
        }
        Expr::IsNull(x, negated) => {
            format!("{} IS {}NULL", expr(x), if *negated { "NOT " } else { "" })
        }
        Expr::In(a, b) => format!("({} IN {})", expr(a), expr(b)),
        Expr::HasLabel(x, l) => format!("{}:{l}", expr(x)),
        Expr::Call(f, args) => {
            let list: Vec<String> = args.iter().map(expr).collect();
            format!("{}({})", f.name(), list.join(", "))
        }
        Expr::Exists(_) => "EXISTS{…}".into(),
        _ => "…".into(),
    }
}

/// Whether `plan.ops[i]` is a projection of a path or an `UNWIND` that the breadth-first reach of the edges takes into the
/// variable-length step before it (#404, #313).
fn fused_into_step(plan: &Plan, i: usize) -> bool {
    (1..=4).any(|back| {
        i >= back
            && matches!(plan.ops[i - back], Op::Expand(_))
            && edge_reach_shape(plan, i - back).is_some_and(|(at, _)| at >= i)
            && edge_reach_decision(plan, i - back, true).is_ok()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::Column;

    struct Empty;
    impl GraphStore for Empty {
        fn node_count(&self) -> usize {
            0
        }
        fn node_label(&self, _: crate::value::NodeId) -> std::borrow::Cow<'_, str> {
            std::borrow::Cow::from("")
        }
        fn node_property(&self, _: crate::value::NodeId, _: &str) -> Value {
            Value::Null
        }
        fn edge_count(&self) -> usize {
            0
        }
        fn edge_type(&self, _: crate::value::EdgeId) -> std::borrow::Cow<'_, str> {
            std::borrow::Cow::from("")
        }
        fn edge_property(&self, _: crate::value::EdgeId, _: &str) -> Value {
            Value::Null
        }
        fn edges_of(&self, _: crate::value::NodeId, _: Direction) -> Vec<crate::store::EdgeRef> {
            Vec::new()
        }
    }

    #[test]
    fn a_bound_list_of_edges_keeps_the_walk_and_says_so() {
        let step = |rel_bound| Expand {
            from: 0,
            rel: 1,
            to: 2,
            direction: Direction::Out,
            types: Vec::new(),
            props: Vec::new(),
            to_bound: false,
            rel_bound,
            to_label: None,
            to_props: Vec::new(),
            distinct_from: Vec::new(),
            hops: Some((1, Some(3))),
        };
        let plan = |rel_bound| Plan {
            slots: 3,
            ops: vec![Op::Expand(step(rel_bound))],
            columns: vec![Column {
                name: "b".into(),
                slot: 2,
            }],
        };
        let text = explain(&plan(true), &Empty, &BTreeMap::new());
        assert!(
            text.contains("path walk (edge-unique DFS): the list of edges is bound already"),
            "{text}"
        );
        // The same step unbound has no DISTINCT after it: every path is returned.
        let text = explain(&plan(false), &Empty, &BTreeMap::new());
        assert!(text.contains("every path is returned"), "{text}");
    }
}
