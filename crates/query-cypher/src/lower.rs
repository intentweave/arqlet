//! Lowering: from decypher's HIR into the plan IR of `arqlet-query` (provisional, ADR 0021 item 2).
//!
//! The executor never sees decypher. This module reads the HIR, which already resolves variables and scopes, and writes
//! the plan. Whatever it cannot lower it refuses with a message that names it; it never guesses.
//!
//! The columns of the answer come from the HIR too: the `RETURN` names its columns in output order.

use arqlet_query::plan::{
    AggFunc, Aggregate, BinOp, CmpOp, Column, Exists, Expand, Expr, Function, Op, Plan, Shortest,
    ShortestWhere, SortKey,
};
use arqlet_query::write::{Target, WritePlan, WriteStep};
use arqlet_query::Direction;
use arqlet_query::{QueryError, Value};
use decypher::hir::arena::{BindingId, ExprId, HirArenas};
use decypher::hir::expr::{
    BinaryOp, CollectionQuantifier, ComparisonOperator, ExistsSubquery, ExprKind, Literal, UnaryOp,
};
use decypher::hir::ops::{
    AggregateItem, MergeOp, Operation, RemoveItem, SetItem, SortDirection, UnionOp,
};
use decypher::hir::pattern::{
    GraphPattern, LabelExpr, NodePattern, PathSelector, RelationshipDirection, RelationshipLength,
};
use decypher::hir::HirQuery;
use std::collections::{BTreeMap, BTreeSet};

/// Checks a query (the parser and the guard), then lowers it into a plan.
pub fn lower(query: &str) -> Result<Plan, QueryError> {
    let hir = crate::checked(query)?;
    if let [part] = hir.parts.as_slice() {
        if let [Operation::Union(u)] = part.operations.as_slice() {
            return union(u);
        }
    }
    single(&hir)
}

/// `UNION [ALL]`: every branch is a query of its own, with its own variables.
fn union(u: &UnionOp) -> Result<Plan, QueryError> {
    let branches = u
        .branches
        .iter()
        .map(single)
        .collect::<Result<Vec<Plan>, _>>()?;
    let names = |p: &Plan| p.columns.iter().map(|c| c.name.clone()).collect::<Vec<_>>();
    let Some(first) = branches.first().map(names) else {
        return Err(QueryError::unsupported("a UNION without parts"));
    };
    // decypher refuses different names; the same names in another order it accepts, and rows are matched by position.
    if branches.iter().any(|b| names(b) != first) {
        return Err(QueryError::unsupported(
            "the parts of a UNION must return the same columns in the same order",
        ));
    }
    let columns: Vec<Column> = first
        .into_iter()
        .enumerate()
        .map(|(slot, name)| Column { name, slot })
        .collect();
    Ok(Plan {
        slots: columns.len(),
        ops: vec![Op::Union {
            branches,
            distinct: u.distinct,
        }],
        columns,
    })
}

/// A query without `UNION`; its `RETURN` names its columns.
fn single(hir: &HirQuery) -> Result<Plan, QueryError> {
    let slots = hir.arenas.bindings.iter().count();
    let mut lowering = Lowering {
        arenas: &hir.arenas,
        next_slot: slots,
        bound: BTreeSet::new(),
        sure: BTreeSet::new(),
        in_optional: false,
        ops: Vec::new(),
        aliases: BTreeMap::new(),
        grouped: Vec::new(),
        distinct_return: false,
        return_columns: None,
        pins: Vec::new(),
    };
    for part in &hir.parts {
        lowering.aliases.clear();
        for op in &part.operations {
            lowering.op(op)?;
        }
    }
    let columns = lowering.columns()?;
    if lowering.distinct_return {
        let slots = columns.iter().map(|c| c.slot).collect();
        lowering.ops.push(Op::Distinct(slots));
    }
    let mut plan = Plan {
        slots: lowering.next_slot,
        ops: lowering.ops,
        columns,
    };
    available(&plan, &hir.arenas)?;
    fuse_last_hop(&mut plan.ops);
    Ok(plan)
}

/// `MATCH (a)-[*0..m]-(b)-[r]-(c) RETURN DISTINCT id(r)` (#768): the edges that leave a node within `m` hops of `a` are the
/// edges of the paths of `1..m+1` edges, so the pattern is spelled as `MATCH (a)-[l*1..m+1]-(c) UNWIND l AS r`, and the
/// plan is that of the edges of a reach set (#404). Exact where the step and the hop are alike (same direction and types, no
/// properties), neither `b` nor `c` is constrained or read, and nothing but `id(r)` is projected: a shortest path to the
/// near end of an edge does not use the edge, or `r` is the same edge seen from the node before it, so relationship
/// uniqueness does not change the set (checked against the oracle, `edges-14` to `edges-18`).
fn fuse_last_hop(ops: &mut Vec<Op>) {
    // Only the set of ids is the same, not the number of rows: the projected ids must be made distinct right after.
    let Some(i) = (0..ops.len().saturating_sub(2)).find(|&i| {
        let (Op::Expand(x), Op::Expand(y), Op::Project { items, distinct }) =
            (&ops[i], &ops[i + 1], &ops[i + 2])
        else {
            return false;
        };
        let made_distinct = *distinct
            || matches!(ops.get(i + 3), Some(Op::Distinct(kept))
                if kept.len() == items.len() && items.iter().all(|(_, slot)| kept.contains(slot)));
        if !made_distinct {
            return false;
        }
        matches!(x.hops, Some((0, _)))
            && y.hops.is_none()
            && !x.rel_bound
            && !y.rel_bound
            && !x.to_bound
            && !y.to_bound
            && x.to_label.is_none()
            && y.to_label.is_none()
            && x.to_props.is_empty()
            && y.to_props.is_empty()
            && x.props.is_empty()
            && y.props.is_empty()
            && x.distinct_from.is_empty()
            && y.distinct_from == [x.rel]
            && y.from == x.to
            && y.direction == x.direction
            && y.types == x.types
            && !items.is_empty()
            && items.iter().all(|(e, _)| {
                matches!(e, Expr::Call(Function::Id, a) if matches!(a.as_slice(), [Expr::Slot(s)] if *s == y.rel))
            })
    }) else {
        return;
    };
    let (Op::Expand(x), Op::Expand(y)) = (ops[i].clone(), ops[i + 1].clone()) else {
        return;
    };
    let hops = x.hops.map(|(_, max)| (1, max.map(|m| m.saturating_add(1))));
    ops[i] = Op::Expand(Expand {
        to: y.to,
        hops,
        ..x.clone()
    });
    ops[i + 1] = Op::Unwind {
        expr: Expr::Slot(x.rel),
        slot: y.rel,
    };
}

/// Refuses a plan in which an expression reads a variable that holds nothing at that point: it would read null and answer
/// something the query does not say. After an aggregation only the grouping keys and the aggregates are there.
fn available(plan: &Plan, arenas: &HirArenas) -> Result<(), QueryError> {
    let mut there = BTreeSet::new();
    check_ops(&plan.ops, &mut there, arenas)?;
    for column in &plan.columns {
        read(column.slot, &there, arenas)?;
    }
    Ok(())
}

fn read(slot: usize, there: &BTreeSet<usize>, arenas: &HirArenas) -> Result<(), QueryError> {
    if there.contains(&slot) {
        return Ok(());
    }
    let name = arenas
        .bindings
        .iter()
        .find(|(id, _)| id.0 == slot)
        .map_or("?", |(_, b)| b.name.as_str());
    Err(QueryError::unsupported(format!(
        "the variable `{name}` has no value here: a pattern cannot read a variable it binds itself, and after an \
         aggregation only the grouping keys and the aggregates are there (name what is needed in a WITH first)"
    )))
}

/// Whether `e` reads no variable but those in `own` (and the variables of comprehensions inside it) and holds no existence
/// test: a predicate the search can apply to one element.
fn reads_only(e: &Expr, own: &mut Vec<usize>) -> bool {
    match e {
        Expr::Slot(s) => own.contains(s),
        Expr::Exists(_) => false,
        Expr::Comprehension {
            slot,
            list,
            filter,
            map,
        } => {
            own.push(*slot);
            [Some(list), filter.as_ref(), map.as_ref()]
                .into_iter()
                .flatten()
                .all(|c| reads_only(c, own))
        }
        _ => {
            let mut ok = true;
            e.for_each_child(&mut |c| ok = ok && reads_only(c, own));
            ok
        }
    }
}

/// Whether a conjunct can be true for one of the shortest paths between two nodes and not for another: it reads the path
/// (`p`) or the list of edges (`rel`) in some way other than its length, which is the same for all of them (`length(p)`,
/// `size(relationships(p))`, `size(rel)`).
fn differs_among_ties(e: &Expr, path: Option<usize>, rel: usize) -> bool {
    let is_path = |x: &Expr| matches!(x, Expr::Slot(s) if Some(*s) == path);
    match e {
        Expr::Call(Function::Length, a) if matches!(a.as_slice(), [x] if is_path(x)) => false,
        Expr::Call(Function::Size, a)
            if matches!(a.as_slice(), [Expr::Slot(s)] if *s == rel)
                || matches!(a.as_slice(), [Expr::Call(Function::Relationships, b)] if matches!(b.as_slice(), [x] if is_path(x))) =>
        {
            false
        }
        Expr::Slot(s) => *s == rel || Some(*s) == path,
        Expr::Exists(x) => x
            .imports
            .iter()
            .any(|(from, _)| *from == rel || Some(*from) == path),
        _ => {
            let mut found = false;
            e.for_each_child(&mut |c| found = found || differs_among_ties(c, path, rel));
            found
        }
    }
}

fn check_expr(expr: &Expr, there: &BTreeSet<usize>, arenas: &HirArenas) -> Result<(), QueryError> {
    if let Expr::Slot(slot) = expr {
        return read(*slot, there, arenas);
    }
    // The sub-plan of an existence test was checked when it was lowered, with its imports there; the imports are read
    // from this row.
    if let Expr::Exists(x) = expr {
        return x
            .imports
            .iter()
            .try_for_each(|(from, _)| read(*from, there, arenas));
    }
    // The variable of a comprehension is there inside its filter and its map, not in its list.
    if let Expr::Comprehension {
        slot,
        list,
        filter,
        map,
    } = expr
    {
        check_expr(list, there, arenas)?;
        let mut inside = there.clone();
        inside.insert(*slot);
        for e in [filter, map].into_iter().flatten() {
            check_expr(e, &inside, arenas)?;
        }
        return Ok(());
    }
    let mut result = Ok(());
    expr.clone().for_each_child_mut(&mut |child| {
        if result.is_ok() {
            result = check_expr(child, there, arenas);
        }
    });
    result
}

fn check_ops(
    ops: &[Op],
    there: &mut BTreeSet<usize>,
    arenas: &HirArenas,
) -> Result<(), QueryError> {
    for op in ops {
        match op {
            Op::ScanNodes { slot, props, .. } => {
                for (_, e) in props {
                    check_expr(e, there, arenas)?;
                }
                there.insert(*slot);
            }
            Op::CheckNode { slot, props, .. } => {
                read(*slot, there, arenas)?;
                for (_, e) in props {
                    check_expr(e, there, arenas)?;
                }
            }
            Op::Shortest(s) => {
                let x = &s.expand;
                read(x.from, there, arenas)?;
                if x.to_bound {
                    read(x.to, there, arenas)?;
                }
                for (_, e) in x.props.iter().chain(&x.to_props) {
                    check_expr(e, there, arenas)?;
                }
                there.insert(x.rel);
                there.insert(x.to);
            }
            Op::Expand(x) => {
                read(x.from, there, arenas)?;
                if x.to_bound {
                    read(x.to, there, arenas)?;
                }
                if x.rel_bound {
                    read(x.rel, there, arenas)?;
                }
                for (_, e) in x.props.iter().chain(&x.to_props) {
                    check_expr(e, there, arenas)?;
                }
                there.insert(x.rel);
                there.insert(x.to);
            }
            Op::Optional(inner) => check_ops(inner, there, arenas)?,
            Op::Filter(e) => check_expr(e, there, arenas)?,
            Op::Unwind { expr, slot } => {
                check_expr(expr, there, arenas)?;
                there.insert(*slot);
            }
            Op::Project { items, .. } => {
                for (e, _) in items {
                    check_expr(e, there, arenas)?;
                }
                there.extend(items.iter().map(|(_, slot)| *slot));
            }
            Op::Aggregate { keys, aggregates } => {
                for (e, _) in keys {
                    check_expr(e, there, arenas)?;
                }
                for e in aggregates.iter().filter_map(|a| a.arg.as_ref()) {
                    check_expr(e, there, arenas)?;
                }
                *there = keys
                    .iter()
                    .map(|(_, slot)| *slot)
                    .chain(aggregates.iter().map(|a| a.slot))
                    .collect();
            }
            Op::Distinct(slots) => {
                for slot in slots {
                    read(*slot, there, arenas)?;
                }
            }
            Op::Sort(keys) => {
                for key in keys {
                    check_expr(&key.expr, there, arenas)?;
                }
            }
            Op::Skip(e) | Op::Limit(e) => check_expr(e, &BTreeSet::new(), arenas)?,
            // Each branch is a plan of its own, checked when it was lowered.
            Op::Union { .. } => {}
        }
    }
    Ok(())
}

/// Replaces every part of `expr` that is a grouping expression by the slot that holds its value after the aggregation.
/// The HIR does this in some places only (not inside a list or a function call).
fn regroup(mut expr: Expr, grouped: &[(Expr, usize)]) -> Expr {
    if let Some((_, slot)) = grouped.iter().find(|(key, _)| *key == expr) {
        return Expr::Slot(*slot);
    }
    expr.for_each_child_mut(&mut |child| {
        let taken = std::mem::replace(child, Expr::Literal(Value::Null));
        *child = regroup(taken, grouped);
    });
    expr
}

/// Every slot an operation names: a variable it reads or binds, or an expression reads.
fn mentioned(ops: &[Op], out: &mut BTreeSet<usize>) {
    fn expr(e: &Expr, out: &mut BTreeSet<usize>) {
        if let Expr::Slot(s) = e {
            out.insert(*s);
        }
        if let Expr::Exists(x) = e {
            out.extend(x.imports.iter().map(|(from, _)| *from));
        }
        e.for_each_child(&mut |c| expr(c, out));
    }
    for op in ops {
        match op {
            Op::ScanNodes { slot, props, .. } | Op::CheckNode { slot, props, .. } => {
                out.insert(*slot);
                props.iter().for_each(|(_, e)| expr(e, out));
            }
            Op::Shortest(s) => {
                let x = &s.expand;
                out.extend([x.from, x.rel, x.to]);
                x.props
                    .iter()
                    .chain(&x.to_props)
                    .for_each(|(_, e)| expr(e, out));
                if let Some(f) = &s.filter {
                    f.accept.iter().for_each(|e| expr(e, out));
                    f.path.iter().for_each(|(slot, e)| {
                        out.insert(*slot);
                        expr(e, out);
                    });
                }
            }
            Op::Expand(x) => {
                out.extend([x.from, x.rel, x.to]);
                out.extend(&x.distinct_from);
                x.props
                    .iter()
                    .chain(&x.to_props)
                    .for_each(|(_, e)| expr(e, out));
            }
            Op::Optional(inner) => mentioned(inner, out),
            Op::Filter(e) | Op::Skip(e) | Op::Limit(e) => expr(e, out),
            Op::Unwind { expr: e, slot } => {
                out.insert(*slot);
                expr(e, out);
            }
            Op::Project { items, .. } => items.iter().for_each(|(e, slot)| {
                out.insert(*slot);
                expr(e, out);
            }),
            Op::Aggregate { keys, aggregates } => {
                keys.iter().for_each(|(e, _)| expr(e, out));
                aggregates
                    .iter()
                    .filter_map(|a| a.arg.as_ref())
                    .for_each(|e| expr(e, out));
            }
            Op::Distinct(slots) => out.extend(slots),
            Op::Sort(keys) => keys.iter().for_each(|k| expr(&k.expr, out)),
            Op::Union { .. } => {}
        }
    }
}

struct Lowering<'a> {
    arenas: &'a HirArenas,
    /// The next slot for something the HIR gives no binding (an anonymous node).
    next_slot: usize,
    /// The slots bound so far: a node pattern for a bound slot checks, one for a fresh slot scans.
    bound: BTreeSet<usize>,
    /// The bound slots that hold a node or edge for certain: bound by a scan or an expansion outside an `OPTIONAL MATCH`.
    /// Any other bound variable may be null, and a node pattern on it must drop the row then.
    sure: BTreeSet<usize>,
    in_optional: bool,
    ops: Vec<Op>,
    /// The aliases of the current part's projections: name to slot, for the columns.
    aliases: BTreeMap<String, usize>,
    /// The grouping expressions of the last aggregation, as they read before it, with the slot of each.
    grouped: Vec<(Expr, usize)>,
    /// `RETURN DISTINCT`: the HIR keeps the flag on the Return operation, not on the projection.
    distinct_return: bool,
    /// The columns of the last `RETURN`, in output order.
    return_columns: Option<Vec<BindingId>>,
    /// While a `MATCH` with `shortestPath` or `allShortestPaths` is lowered: the equalities of its `WHERE` between a property
    /// of a node variable and a literal or a parameter, `b.id = $y` (#429). They pin the end node like `{id: $y}` does, so
    /// that the search is point to point; the `WHERE` stays as it was.
    pins: Vec<(usize, String, Expr)>,
}

/// The label and the `{key: value}` constraints of a node pattern.
type Constraints = (Option<String>, Vec<(String, Expr)>);

impl Lowering<'_> {
    fn op(&mut self, op: &Operation) -> Result<(), QueryError> {
        match op {
            Operation::Match(m) => {
                self.pin(&m.pattern, &m.predicates)?;
                let start = self.ops.len();
                let result = self.pattern(&m.pattern);
                self.pins.clear();
                result?;
                let mut conjuncts = Vec::new();
                for predicate in &m.predicates {
                    let e = self.expr(*predicate)?;
                    conjuncts.push(e.clone());
                    self.filter(e);
                }
                self.shortest_where(start, &conjuncts);
                Ok(())
            }
            Operation::OptionalMatch(m) => {
                // Its operations run as a sub-plan per row; its WHERE belongs to it, not to the rows around it.
                let outer = std::mem::take(&mut self.ops);
                let was = std::mem::replace(&mut self.in_optional, true);
                let result = self.pin(&m.pattern, &m.predicates);
                let result = result.and_then(|()| self.pattern(&m.pattern));
                self.pins.clear();
                let result = result.and_then(|()| {
                    let mut conjuncts = Vec::new();
                    for predicate in &m.predicates {
                        let e = self.expr(*predicate)?;
                        conjuncts.push(e.clone());
                        self.filter(e);
                    }
                    self.shortest_where(0, &conjuncts);
                    Ok(())
                });
                self.in_optional = was;
                let inner = std::mem::replace(&mut self.ops, outer);
                result?;
                self.ops.push(Op::Optional(inner));
                Ok(())
            }
            Operation::Filter(f) => {
                let e = self.after(f.predicate)?;
                self.filter(e);
                Ok(())
            }
            Operation::Unwind(u) => {
                let expr = self.expr(u.expression)?;
                let slot = u.variable.0;
                self.bound.insert(slot);
                // `UNWIND [x IN list | id(x)] AS i` (#768): the ids of the items one row each, the same rows as `UNWIND list AS x`
                // and a projection of `id(x)`; so spelled, the edges of a path go the way of the edges of a reach set.
                if let Expr::Comprehension {
                    slot: item,
                    list,
                    filter: None,
                    map: Some(map),
                } = &expr
                {
                    if matches!(map.as_ref(), Expr::Call(Function::Id, a) if matches!(a.as_slice(), [Expr::Slot(s)] if s == item))
                        && matches!(
                            list.as_ref(),
                            Expr::Slot(_) | Expr::Call(Function::Relationships, _)
                        )
                    {
                        let (item, list, map) = (*item, (**list).clone(), (**map).clone());
                        self.ops.push(Op::Unwind {
                            expr: list,
                            slot: item,
                        });
                        self.ops.push(Op::Project {
                            items: vec![(map, slot)],
                            distinct: false,
                        });
                        return Ok(());
                    }
                }
                // `OPTIONAL MATCH` whose list of edges is unwound at once (#411): a start that reaches nothing gets null for the
                // list, and `UNWIND null` gives no row, so the rows are those of the plain `MATCH`; the pattern is spelled as
                // that one, and the plan is the plan of the plain match.
                if matches!(self.ops.last(), Some(Op::Optional(inner)) if unwinds_what_it_binds(inner, &expr))
                {
                    if let Some(Op::Optional(inner)) = self.ops.pop() {
                        self.ops.extend(inner);
                    }
                }
                self.ops.push(Op::Unwind { expr, slot });
                Ok(())
            }
            Operation::Project(p) => {
                let mut items = Vec::new();
                // After a projection only its columns are in scope (an `EXISTS` or a pattern predicate in the `WHERE` that
                // follows may not name what it left out), and a column that copies a variable that is certain stays so.
                let (mut visible, mut certain) = (BTreeSet::new(), BTreeSet::new());
                for item in &p.items {
                    let slot = item.alias.0;
                    let expr = self.after(item.expression)?;
                    if matches!(&expr, Expr::Slot(s) if self.sure.contains(s)) {
                        certain.insert(slot);
                    }
                    items.push((expr, slot));
                    visible.insert(slot);
                    self.aliases
                        .insert(self.arenas.bindings.get(item.alias).name.clone(), slot);
                }
                self.bound = visible;
                self.sure = certain;
                self.ops.push(Op::Project {
                    items,
                    distinct: p.distinct,
                });
                Ok(())
            }
            Operation::Aggregate(a) => {
                let mut keys = Vec::new();
                for key in &a.grouping_keys {
                    let slot = key.alias.0;
                    keys.push((self.expr(key.expression)?, slot));
                }
                let mut aggregates = Vec::new();
                for item in &a.aggregates {
                    aggregates.push(self.aggregate(item)?);
                }
                // After an aggregation a row holds only the keys and the aggregates.
                self.bound.clear();
                self.sure.clear();
                for (_, slot) in &keys {
                    self.bound.insert(*slot);
                }
                for aggregate in &aggregates {
                    self.bound.insert(aggregate.slot);
                }
                for key in &a.grouping_keys {
                    self.aliases.insert(
                        self.arenas.bindings.get(key.alias).name.clone(),
                        key.alias.0,
                    );
                }
                for item in &a.aggregates {
                    self.aliases.insert(
                        self.arenas.bindings.get(item.alias).name.clone(),
                        item.alias.0,
                    );
                }
                self.grouped = keys.clone();
                self.ops.push(Op::Aggregate { keys, aggregates });
                Ok(())
            }
            Operation::Sort(s) => {
                let mut keys = Vec::new();
                for item in &s.items {
                    keys.push(SortKey {
                        expr: self.after(item.expression)?,
                        descending: matches!(item.direction, SortDirection::Descending),
                    });
                }
                self.ops.push(Op::Sort(keys));
                Ok(())
            }
            Operation::Skip(s) => {
                let e = self.expr(s.count)?;
                self.ops.push(Op::Skip(e));
                Ok(())
            }
            Operation::Limit(l) => {
                let e = self.expr(l.count)?;
                self.ops.push(Op::Limit(e));
                Ok(())
            }
            Operation::Return(r) => {
                self.distinct_return = r.distinct;
                self.return_columns = Some(r.columns.clone());
                Ok(())
            }
            // The end of an `EXISTS { MATCH … }` body (a query without RETURN); at the top level the missing RETURN is
            // refused when the columns are read.
            Operation::Finish => Ok(()),
            Operation::Union(_) => Err(QueryError::unsupported(
                "a UNION inside a query is not supported",
            )),
            other => Err(QueryError::unsupported(format!(
                "the operation {} is not supported",
                format!("{other:?}")
                    .split(['(', ' ', '{'])
                    .next()
                    .unwrap_or("?")
            ))),
        }
    }

    /// The path predicates of the `WHERE` of a `MATCH` whose pattern is a `shortestPath` or `allShortestPaths` (the operation
    /// is in `self.ops[start..]`), for the search to use (#518). The `WHERE` stays as a filter after the search, so a mistake
    /// here can lose rows but never add one.
    ///
    /// Of each top-level conjunct (split at `AND`):
    /// - `all(x IN relationships(p) WHERE pred)` and `none(...)`, over `nodes(p)` too (or over the relationship variable
    ///   itself), where `pred` reads only `x`: the search applies it per edge (node), so it finds the shortest path among
    ///   the paths that pass (Neo4j's reading), and not the shortest of all, which the filter would then drop.
    /// - any other conjunct that reads the path or the relationship variable (`length(p) > 2`, `any(...)`, `single(...)`,
    ///   an index into `nodes(p)`): it cannot be applied per element. For `shortestPath` the search keeps the first of the
    ///   shortest paths it accepts; for `allShortestPaths` the filter is exactly right already.
    ///
    /// `any` and `single` over the elements, and every predicate that reads anything but its own variable, are of the second
    /// kind.
    fn shortest_where(&mut self, start: usize, conjuncts: &[Expr]) {
        let Some(at) = self.ops[start..]
            .iter()
            .position(|op| matches!(op, Op::Shortest(_)))
            .map(|i| i + start)
        else {
            return;
        };
        let Op::Shortest(shortest) = &self.ops[at] else {
            return;
        };
        let (rel, from, all) = (shortest.expand.rel, shortest.expand.from, shortest.all);
        // The path variable, if the pattern names one: the projection that follows the search.
        let path = match self.ops.get(at + 1) {
            Some(Op::Project { items, .. }) => match items.as_slice() {
                [(build @ Expr::Call(Function::PathOf, args), slot)] if matches!(args.as_slice(), [Expr::Slot(f), Expr::Slot(r), _] if *f == from && *r == rel) => {
                    Some((*slot, build.clone()))
                }
                _ => None,
            },
            _ => None,
        };
        let mut flat = Vec::new();
        let mut stack: Vec<&Expr> = conjuncts.iter().rev().collect();
        while let Some(e) = stack.pop() {
            match e {
                Expr::Binary(BinOp::And, a, b) => {
                    stack.push(b);
                    stack.push(a);
                }
                other => flat.push(other),
            }
        }
        let mut filter = ShortestWhere {
            edges: Vec::new(),
            nodes: Vec::new(),
            accept: Vec::new(),
            path: None,
        };
        let path_slot = path.as_ref().map(|(s, _)| *s);
        for e in flat {
            let per_element = match e {
                Expr::Call(f @ (Function::AllOf | Function::NoneOf), args) => match args.as_slice()
                {
                    [Expr::Comprehension {
                        slot,
                        list,
                        filter: None,
                        map: Some(pred),
                    }] if reads_only(pred, &mut vec![*slot]) => {
                        let wanted = *f == Function::AllOf;
                        match &**list {
                            Expr::Call(Function::Relationships, a) if matches!(a.as_slice(), [Expr::Slot(p)] if Some(*p) == path_slot) => {
                                Some((true, (*slot, (**pred).clone(), wanted)))
                            }
                            Expr::Slot(r) if *r == rel => {
                                Some((true, (*slot, (**pred).clone(), wanted)))
                            }
                            Expr::Call(Function::Nodes, a) if matches!(a.as_slice(), [Expr::Slot(p)] if Some(*p) == path_slot) => {
                                Some((false, (*slot, (**pred).clone(), wanted)))
                            }
                            _ => None,
                        }
                    }
                    _ => None,
                },
                _ => None,
            };
            match per_element {
                Some((true, item)) => filter.edges.push(item),
                Some((false, item)) => filter.nodes.push(item),
                None if !all && differs_among_ties(e, path_slot, rel) => {
                    filter.accept.push(e.clone());
                }
                None => {}
            }
        }
        if filter.edges.is_empty() && filter.nodes.is_empty() && filter.accept.is_empty() {
            return;
        }
        if !filter.accept.is_empty() {
            filter.path = path;
        }
        if let Op::Shortest(shortest) = &mut self.ops[at] {
            shortest.filter = Some(filter);
        }
    }

    /// A `WHERE`: kept as a filter unless it is always true (#411). A condition that holds for every row (a constant such as
    /// `1 = 1`, `x IS NOT NULL` of a variable the pattern binds to a node or relationship, or such a term of an `AND`) is
    /// left out, so that it does not stand between the step and the projection that a fast plan needs to see.
    fn filter(&mut self, e: Expr) {
        let e = self.simplify(e);
        if !matches!(e, Expr::Literal(Value::Bool(true))) {
            self.ops.push(Op::Filter(e));
        }
    }

    fn simplify(&self, e: Expr) -> Expr {
        let truth = Expr::Literal(Value::Bool(true));
        match e {
            Expr::Binary(BinOp::And, a, b) => {
                let (a, b) = (self.simplify(*a), self.simplify(*b));
                match (a == truth, b == truth) {
                    (true, _) => b,
                    (_, true) => a,
                    _ => Expr::Binary(BinOp::And, Box::new(a), Box::new(b)),
                }
            }
            Expr::Compare(left, chain) => match (&*left, chain.as_slice()) {
                (Expr::Literal(x), [(op, Expr::Literal(y))]) => match constant_cmp(*op, x, y) {
                    Some(b) => Expr::Literal(Value::Bool(b)),
                    None => Expr::Compare(left, chain),
                },
                _ => Expr::Compare(left, chain),
            },
            // `NOT`, `OR` and `XOR` of conditions that are constants (#411): only when every operand is a boolean literal
            // after folding, so a term that could be null or raise an error is never dropped.
            Expr::Not(inner) => match self.simplify(*inner) {
                Expr::Literal(Value::Bool(b)) => Expr::Literal(Value::Bool(!b)),
                other => Expr::Not(Box::new(other)),
            },
            Expr::Binary(op @ (BinOp::Or | BinOp::Xor), a, b) => {
                match (self.simplify(*a), self.simplify(*b)) {
                    (Expr::Literal(Value::Bool(x)), Expr::Literal(Value::Bool(y))) => {
                        Expr::Literal(Value::Bool(if op == BinOp::Or { x || y } else { x ^ y }))
                    }
                    (a, b) => Expr::Binary(op, Box::new(a), Box::new(b)),
                }
            }
            Expr::IsNull(inner, true) => match &*inner {
                Expr::Slot(slot) if self.sure.contains(slot) => truth,
                _ => Expr::IsNull(inner, true),
            },
            other => other,
        }
    }

    /// An expression of a clause that may follow an aggregation.
    fn after(&self, id: ExprId) -> Result<Expr, QueryError> {
        Ok(regroup(self.expr(id)?, &self.grouped))
    }

    fn optional(&self, id: Option<ExprId>) -> Result<Option<Box<Expr>>, QueryError> {
        id.map(|id| self.expr(id).map(Box::new)).transpose()
    }

    fn fresh(&mut self) -> usize {
        self.next_slot += 1;
        self.next_slot - 1
    }

    /// The label (the kind) and the property constraints of a node pattern.
    fn node_constraints(&self, node: &NodePattern) -> Result<Constraints, QueryError> {
        if node.label_expression.is_some() {
            return Err(QueryError::unsupported(
                "a label expression in a pattern is undecided (ADR 0021, open)",
            ));
        }
        let label = match node.labels.as_slice() {
            [] => None,
            [one] => Some(self.arenas.labels.name_of(*one).unwrap_or("").to_string()),
            _ => {
                return Err(QueryError::unsupported(
                    "a node has one label, its kind; a pattern with several labels is undecided (ADR 0021, open)",
                ))
            }
        };
        let mut props = self.props(node.properties)?;
        if let Some(binding) = node.binding {
            for (slot, key, value) in &self.pins {
                if *slot == binding.0 && !props.iter().any(|(k, _)| k == key) {
                    props.push((key.clone(), value.clone()));
                }
            }
        }
        Ok((label, props))
    }

    /// For a pattern with a path selector: the conjunctive equalities of its `WHERE` that read a property of a node of the
    /// pattern against a literal or a parameter (#429), left in `self.pins`. Only the terms of an `AND` chain count, never
    /// one under `OR`, `NOT` or `XOR`, and the filter itself is kept, so the rows are the ones the filter keeps either way.
    fn pin(&mut self, pattern: &GraphPattern, predicates: &[ExprId]) -> Result<(), QueryError> {
        self.pins.clear();
        if pattern
            .paths
            .iter()
            .all(|p| p.selector == PathSelector::All)
        {
            return Ok(());
        }
        let nodes: BTreeSet<usize> = pattern
            .nodes
            .iter()
            .filter_map(|n| n.binding.map(|b| b.0))
            .collect();
        let mut stack: Vec<Expr> = Vec::new();
        for predicate in predicates {
            stack.push(self.expr(*predicate)?);
        }
        while let Some(e) = stack.pop() {
            match e {
                Expr::Binary(BinOp::And, a, b) => {
                    stack.push(*b);
                    stack.push(*a);
                }
                Expr::Compare(left, chain) if chain.len() == 1 && chain[0].0 == CmpOp::Eq => {
                    let right = chain.into_iter().next().expect("one link").1;
                    for (property, value) in [(&*left, &right), (&right, &*left)] {
                        if let (Expr::Property(base, key), Expr::Literal(_) | Expr::Param(_)) =
                            (property, value)
                        {
                            if let Expr::Slot(slot) = **base {
                                if nodes.contains(&slot) {
                                    self.pins.push((slot, key.clone(), value.clone()));
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// The `{key: value}` constraints of a node or relationship pattern.
    fn props(&self, map: Option<ExprId>) -> Result<Vec<(String, Expr)>, QueryError> {
        let mut props = Vec::new();
        if let Some(map) = map {
            match &self.arenas.expressions.get(map).kind {
                ExprKind::Map(entries) => {
                    for (key, value) in entries {
                        let name = self
                            .arenas
                            .property_keys
                            .name_of(*key)
                            .unwrap_or("")
                            .to_string();
                        props.push((name, self.expr(*value)?));
                    }
                }
                _ => {
                    return Err(QueryError::unsupported(
                        "a pattern's properties must be a literal map",
                    ))
                }
            }
        }
        Ok(props)
    }

    /// One graph pattern (all the comma-separated parts of one `MATCH`): a scan or a check for a node that no
    /// relationship reaches, and for every relationship an expansion from an end that is bound, in the order written. A
    /// relationship is used once within the pattern, so each expansion names the relationships before it.
    fn pattern(&mut self, pattern: &GraphPattern) -> Result<(), QueryError> {
        let node_slots: Vec<usize> = pattern
            .nodes
            .iter()
            .map(|n| match n.binding {
                Some(b) => b.0,
                None => self.fresh(),
            })
            .collect();
        if let Some(path) = pattern
            .paths
            .iter()
            .find(|p| p.selector != PathSelector::All)
        {
            return self.shortest(pattern, path, &node_slots);
        }
        let mut touched = vec![false; pattern.nodes.len()];
        let mut rel_slots: Vec<usize> = Vec::new();
        // A node no relationship reaches is taken where it is written, before the relationships written after it, so
        // that their properties can read it.
        let mut alone = vec![true; pattern.nodes.len()];
        for rel in &pattern.relationships {
            alone[rel.left] = false;
            alone[rel.right] = false;
        }

        for (rel_index, rel) in pattern.relationships.iter().enumerate() {
            for i in 0..rel.left.min(rel.right) {
                if alone[i] && !touched[i] {
                    self.node(&pattern.nodes[i], node_slots[i])?;
                    touched[i] = true;
                }
            }
            if rel.type_expression.is_some() {
                return Err(QueryError::unsupported(
                    "a relationship type expression is undecided (ADR 0021, open)",
                ));
            }
            let hops = match rel.length {
                RelationshipLength::Single => None,
                // decypher gives `None` for a bound that was not written: `*` and `*..3` start at 1 (checked).
                RelationshipLength::Variable { min, max } => Some((min.unwrap_or(1), max)),
            };
            let (l, r) = (rel.left, rel.right);
            // Expand from the end that is bound; if neither is, scan the left one first.
            let from_left = if self.bound.contains(&node_slots[l]) {
                true
            } else if self.bound.contains(&node_slots[r]) {
                false
            } else if self.seeked(&pattern.nodes[r])? > self.seeked(&pattern.nodes[l])? {
                // Neither end is bound: start from the end that a property seek (an id, a parameter) pins down, as the
                // mirrored spelling does. The rows are the same; only the order in which the search finds them may change
                // (#411, finding 1).
                self.start(&pattern.nodes[r], node_slots[r])?;
                touched[r] = true;
                false
            } else {
                self.start(&pattern.nodes[l], node_slots[l])?;
                touched[l] = true;
                true
            };
            let (from, to) = if from_left { (l, r) } else { (r, l) };
            // A start that was bound already, by an earlier clause or by an earlier part of this pattern, keeps the
            // label and the properties written here.
            if !touched[from] {
                self.check(&pattern.nodes[from], node_slots[from])?;
                touched[from] = true;
            }
            let direction = match (rel.direction, from_left) {
                (RelationshipDirection::LeftToRight, true)
                | (RelationshipDirection::RightToLeft, false) => Direction::Out,
                (RelationshipDirection::RightToLeft, true)
                | (RelationshipDirection::LeftToRight, false) => Direction::In,
                _ => Direction::Both,
            };
            let types = rel
                .types
                .iter()
                .map(|t| {
                    self.arenas
                        .relationship_types
                        .name_of(*t)
                        .unwrap_or("")
                        .to_string()
                })
                .collect();
            let (to_label, to_props) = self.node_constraints(&pattern.nodes[to])?;
            let rel_slot = match rel.binding {
                Some(b) => b.0,
                None => self.fresh(),
            };
            let to_bound = self.bound.contains(&node_slots[to]);
            let rel_bound = self.bound.contains(&rel_slot);
            // A named variable-length relationship searched from the right end finds its edges from the right: the list the
            // query sees is the pattern's, from the left node, so it is the reverse of the walk's (#411 review).
            let turn_list = !from_left && hops.is_some() && rel.binding.is_some() && !rel_bound;
            let walk_slot = if turn_list { self.fresh() } else { rel_slot };
            self.ops.push(Op::Expand(Expand {
                from: node_slots[from],
                rel: walk_slot,
                to: node_slots[to],
                direction,
                types,
                props: self.props(rel.properties)?,
                to_bound,
                rel_bound,
                to_label,
                to_props,
                distinct_from: rel_slots.clone(),
                hops,
            }));
            touched[to] = true;
            self.bound.insert(node_slots[to]);
            self.bound.insert(walk_slot);
            if !self.in_optional {
                self.sure.insert(node_slots[to]);
                self.sure.insert(walk_slot);
            }
            if turn_list {
                self.ops.push(Op::Project {
                    items: vec![(
                        Expr::Call(Function::Reverse, vec![Expr::Slot(walk_slot)]),
                        rel_slot,
                    )],
                    distinct: false,
                });
                self.bound.insert(rel_slot);
                if !self.in_optional {
                    self.sure.insert(rel_slot);
                }
            }
            rel_slots.push(walk_slot);
            self.path_variable(pattern, rel_index, node_slots[from], walk_slot, !from_left);
        }

        for (i, node) in pattern.nodes.iter().enumerate() {
            if !touched[i] {
                self.node(node, node_slots[i])?;
            }
        }
        Ok(())
    }

    /// How well a node pattern pins its node down for a scan to start there: 3 for an `id` that is a literal or a parameter,
    /// 2 for another key with such a value, 1 for a label alone, 0 for nothing.
    fn seeked(&self, node: &NodePattern) -> Result<u8, QueryError> {
        let (label, props) = self.node_constraints(node)?;
        Ok(props
            .iter()
            .filter(|(_, e)| matches!(e, Expr::Literal(_) | Expr::Param(_)))
            .map(|(k, _)| if k == "id" { 3 } else { 2 })
            .max()
            .unwrap_or(u8::from(label.is_some())))
    }

    /// The path variable of the path that holds the relationship `rel_index`, if it has one: a projection of the path from
    /// the node the step started at (`reversed`: the step went from the right end, so the path is turned to read left to
    /// right) and the relationship (an edge, or the list of edges of a variable-length one). The guard allows a path
    /// variable only on a path of one relationship.
    fn path_variable(
        &mut self,
        pattern: &GraphPattern,
        rel_index: usize,
        start: usize,
        rel_slot: usize,
        reversed: bool,
    ) {
        let Some(binding) = pattern
            .paths
            .iter()
            .find(|p| p.relationships.contains(&rel_index))
            .and_then(|p| p.binding)
        else {
            return;
        };
        let expr = Expr::Call(
            Function::PathOf,
            vec![
                Expr::Slot(start),
                Expr::Slot(rel_slot),
                Expr::Literal(Value::Bool(reversed)),
            ],
        );
        self.ops.push(Op::Project {
            items: vec![(expr, binding.0)],
            distinct: false,
        });
        self.bound.insert(binding.0);
        if !self.in_optional {
            self.sure.insert(binding.0);
        }
    }

    /// `shortestPath((a)-[:T*..n]->(b))` and `allShortestPaths(...)` (#427): both end nodes are bound first (scanned with
    /// their label and properties when they are not bound yet, checked when they are), then one `Shortest` searches from
    /// the left one to the right one. The guard checked the shape (`crate::shortest_shape`).
    fn shortest(
        &mut self,
        pattern: &GraphPattern,
        path: &decypher::hir::pattern::PathPattern,
        node_slots: &[usize],
    ) -> Result<(), QueryError> {
        let rel = &pattern.relationships[0];
        let (l, r) = (rel.left, rel.right);
        // The search starts at an end that is bound already, or else at the one that a seek pins down (the left one when
        // neither does); the other end is free and is reached by the one search (#411). Two bound ends, an end pinned by a seek, one variable on
        // both ends, or a start on the right of a relationship variable the query names (its list would read the other
        // way round) keep the search per pair of nodes.
        let (l_bound, r_bound) = (
            self.bound.contains(&node_slots[l]),
            self.bound.contains(&node_slots[r]),
        );
        let from_left = if l_bound {
            true
        } else if r_bound {
            false
        } else {
            self.seeked(&pattern.nodes[r])? <= self.seeked(&pattern.nodes[l])?
        };
        // An end that a seek pins down is a target: the search to it stops at its level, where a search for every end node
        // would go on over everything the start reaches (point to point, `(a {id: $x})-[*]->(b {id: $y})`).
        let other = if from_left { r } else { l };
        let free_end = !(l_bound && r_bound)
            && node_slots[l] != node_slots[r]
            && (from_left || rel.binding.is_none())
            && self.seeked(&pattern.nodes[other])? < 2;
        let from_left = from_left || !free_end;
        let (from, to) = if from_left { (l, r) } else { (r, l) };
        if free_end {
            self.node(&pattern.nodes[from], node_slots[from])?;
        } else {
            for i in [l, r] {
                self.node(&pattern.nodes[i], node_slots[i])?;
            }
        }
        let RelationshipLength::Variable { min, max } = rel.length else {
            return Err(QueryError::unsupported(
                "shortestPath needs a variable-length relationship",
            ));
        };
        let types = rel
            .types
            .iter()
            .map(|t| {
                self.arenas
                    .relationship_types
                    .name_of(*t)
                    .unwrap_or("")
                    .to_string()
            })
            .collect();
        let rel_slot = match rel.binding {
            Some(b) => b.0,
            None => self.fresh(),
        };
        if self.bound.contains(&rel_slot) {
            return Err(QueryError::unsupported(
                "shortestPath cannot name a relationship variable that is bound already",
            ));
        }
        let direction = match (rel.direction, from_left) {
            (RelationshipDirection::LeftToRight, true)
            | (RelationshipDirection::RightToLeft, false) => Direction::Out,
            (RelationshipDirection::RightToLeft, true)
            | (RelationshipDirection::LeftToRight, false) => Direction::In,
            _ => Direction::Both,
        };
        let (to_label, to_props) = if free_end {
            self.node_constraints(&pattern.nodes[to])?
        } else {
            (None, Vec::new())
        };
        self.ops.push(Op::Shortest(Shortest {
            expand: Expand {
                from: node_slots[from],
                rel: rel_slot,
                to: node_slots[to],
                direction,
                types,
                props: self.props(rel.properties)?,
                to_bound: !free_end,
                rel_bound: false,
                to_label,
                to_props,
                distinct_from: Vec::new(),
                hops: Some((min.unwrap_or(1), max)),
            },
            all: matches!(path.selector, PathSelector::ShortestGroups(_)),
            filter: None,
        }));
        self.bound.insert(rel_slot);
        self.bound.insert(node_slots[to]);
        if !self.in_optional {
            self.sure.insert(rel_slot);
            self.sure.insert(node_slots[to]);
        }
        self.path_variable(pattern, 0, node_slots[from], rel_slot, !from_left);
        Ok(())
    }

    /// A node of a pattern on its own: checked when its variable is bound, else scanned.
    fn node(&mut self, node: &NodePattern, slot: usize) -> Result<(), QueryError> {
        if self.bound.contains(&slot) {
            let before = self.ops.len();
            self.check(node, slot)?;
            // A bare `(b)` on a variable that may be null (bound by an `OPTIONAL MATCH`, a projection, `UNWIND`) still
            // matches nothing when it is: a pattern needs a node.
            if self.ops.len() == before && !self.sure.contains(&slot) {
                self.ops.push(Op::CheckNode {
                    slot,
                    label: None,
                    props: Vec::new(),
                });
            }
            Ok(())
        } else {
            self.start(node, slot)
        }
    }

    fn start(&mut self, node: &NodePattern, slot: usize) -> Result<(), QueryError> {
        let (label, props) = self.node_constraints(node)?;
        self.bound.insert(slot);
        if !self.in_optional {
            self.sure.insert(slot);
        }
        self.ops.push(Op::ScanNodes { slot, label, props });
        Ok(())
    }

    fn check(&mut self, node: &NodePattern, slot: usize) -> Result<(), QueryError> {
        let (label, props) = self.node_constraints(node)?;
        if label.is_some() || !props.is_empty() {
            self.ops.push(Op::CheckNode { slot, label, props });
        }
        Ok(())
    }

    fn aggregate(&mut self, item: &AggregateItem) -> Result<Aggregate, QueryError> {
        let name = self
            .arenas
            .functions
            .name_of(item.function)
            .unwrap_or("")
            .to_ascii_lowercase();
        let func = match name.as_str() {
            "count" => AggFunc::Count,
            "sum" => AggFunc::Sum,
            "min" => AggFunc::Min,
            "max" => AggFunc::Max,
            "avg" => AggFunc::Avg,
            "collect" => AggFunc::Collect,
            other => {
                return Err(QueryError::unsupported(format!(
                    "the aggregate `{other}` is not supported"
                )))
            }
        };
        let arg = match item.args.as_slice() {
            [] if func == AggFunc::Count => None,
            [one] => Some(self.expr(*one)?),
            _ => {
                return Err(QueryError::unsupported(format!(
                    "`{name}` takes one argument (or `*` for count)"
                )))
            }
        };
        Ok(Aggregate {
            func,
            arg,
            distinct: item.distinct,
            slot: item.alias.0,
        })
    }

    fn expr(&self, id: ExprId) -> Result<Expr, QueryError> {
        let kind = &self.arenas.expressions.get(id).kind;
        Ok(match kind {
            ExprKind::Literal(l) => Expr::Literal(match l {
                Literal::Null => Value::Null,
                Literal::Boolean(b) => Value::Bool(*b),
                Literal::Integer(i) => Value::Int(*i),
                Literal::Float(f) => Value::Float(*f),
                Literal::String(s) => Value::String(s.clone()),
            }),
            ExprKind::Binding(b) => Expr::Slot(b.0),
            ExprKind::Property { base, key } => Expr::Property(
                Box::new(self.expr(*base)?),
                self.arenas
                    .property_keys
                    .name_of(*key)
                    .unwrap_or("")
                    .to_string(),
            ),
            ExprKind::Parameter(p) => {
                Expr::Param(self.arenas.parameters.name_of(*p).unwrap_or("").to_string())
            }
            ExprKind::List(items) => Expr::List(
                items
                    .iter()
                    .map(|i| self.expr(*i))
                    .collect::<Result<_, _>>()?,
            ),
            ExprKind::Unary { op, expr } => match op {
                UnaryOp::Negate => Expr::Neg(Box::new(self.expr(*expr)?)),
                UnaryOp::Plus => self.expr(*expr)?,
                UnaryOp::Not => Expr::Not(Box::new(self.expr(*expr)?)),
            },
            ExprKind::Binary { op, left, right } => self.binary(*op, *left, *right)?,
            ExprKind::Comparison { left, operators } => {
                if let [(
                    op @ (ComparisonOperator::StartsWith
                    | ComparisonOperator::EndsWith
                    | ComparisonOperator::Contains),
                    right,
                )] = operators.as_slice()
                {
                    let bin = match op {
                        ComparisonOperator::StartsWith => BinOp::StartsWith,
                        ComparisonOperator::EndsWith => BinOp::EndsWith,
                        _ => BinOp::Contains,
                    };
                    return Ok(Expr::Binary(
                        bin,
                        Box::new(self.expr(*left)?),
                        Box::new(self.expr(*right)?),
                    ));
                }
                let mut chain = Vec::new();
                for (op, right) in operators {
                    chain.push((cmp(*op)?, self.expr(*right)?));
                }
                Expr::Compare(Box::new(self.expr(*left)?), chain)
            }
            ExprKind::FunctionCall {
                function,
                args,
                distinct,
            } => self.call(
                self.arenas.functions.name_of(*function).unwrap_or(""),
                args,
                *distinct,
            )?,
            ExprKind::Map(entries) => {
                let mut out: Vec<(String, Expr)> = Vec::new();
                for (key, value) in entries {
                    let key = self.arenas.property_keys.name_of(*key).unwrap_or("");
                    if out.iter().any(|(k, _)| k == key) {
                        return Err(QueryError::unsupported(format!(
                            "a map with the key `{key}` twice is not decided (ADR 0021)"
                        )));
                    }
                    out.push((key.to_string(), self.expr(*value)?));
                }
                Expr::Map(out)
            }
            ExprKind::ListIndex { list, index } => {
                Expr::Index(Box::new(self.expr(*list)?), Box::new(self.expr(*index)?))
            }
            ExprKind::ListSlice { list, start, end } => Expr::Slice(
                Box::new(self.expr(*list)?),
                self.optional(*start)?,
                self.optional(*end)?,
            ),
            ExprKind::ListComprehension(c) => Expr::Comprehension {
                slot: c.variable.0,
                list: Box::new(self.expr(c.collection)?),
                filter: self.optional(c.filter)?,
                map: self.optional(c.map)?,
            },
            // `all`, `any`, `none` and `single` (#518): the predicate is evaluated for every item of the list as the map of a
            // comprehension, and the function reads the list of its values (a boolean or null each).
            ExprKind::CollectionFilter {
                quantifier,
                variable,
                collection,
                predicate,
            } => {
                let Some(predicate) = predicate else {
                    return Err(QueryError::unsupported(
                        "a list predicate without WHERE is not supported",
                    ));
                };
                let function = match quantifier {
                    CollectionQuantifier::All => Function::AllOf,
                    CollectionQuantifier::Any => Function::AnyOf,
                    CollectionQuantifier::None => Function::NoneOf,
                    CollectionQuantifier::Single => Function::SingleOf,
                };
                Expr::Call(
                    function,
                    vec![Expr::Comprehension {
                        slot: variable.0,
                        list: Box::new(self.expr(*collection)?),
                        filter: None,
                        map: Some(Box::new(self.expr(*predicate)?)),
                    }],
                )
            }
            ExprKind::IsNull { operand, negated } => {
                Expr::IsNull(Box::new(self.expr(*operand)?), *negated)
            }
            ExprKind::In { lhs, rhs } => {
                Expr::In(Box::new(self.expr(*lhs)?), Box::new(self.expr(*rhs)?))
            }
            ExprKind::Case(c) => Expr::Case {
                scrutinee: match c.scrutinee {
                    Some(s) => Some(Box::new(self.expr(s)?)),
                    None => None,
                },
                alternatives: c
                    .alternatives
                    .iter()
                    .map(|a| Ok((self.expr(a.when)?, self.expr(a.then)?)))
                    .collect::<Result<_, QueryError>>()?,
                default: match c.default {
                    Some(d) => Some(Box::new(self.expr(d)?)),
                    None => None,
                },
            },
            ExprKind::LabelCheck { base, expression } => match expression {
                LabelExpr::Name(l) => Expr::HasLabel(
                    Box::new(self.expr(*base)?),
                    self.arenas.labels.name_of(*l).unwrap_or("").to_string(),
                ),
                _ => {
                    return Err(QueryError::unsupported(
                        "a label expression is undecided (ADR 0021, open)",
                    ))
                }
            },
            ExprKind::NodeLabels { base, labels } => {
                let mut all: Option<Expr> = None;
                for l in labels {
                    let has = Expr::HasLabel(
                        Box::new(self.expr(*base)?),
                        self.arenas.labels.name_of(*l).unwrap_or("").to_string(),
                    );
                    all = Some(match all {
                        None => has,
                        Some(prev) => Expr::Binary(BinOp::And, Box::new(prev), Box::new(has)),
                    });
                }
                all.unwrap_or(Expr::Literal(Value::Bool(true)))
            }
            ExprKind::PatternExpr(pattern) => self.pattern_predicate(pattern)?,
            ExprKind::ExistsSubquery(sub) => self.exists_subquery(sub)?,
            other => {
                return Err(QueryError::unsupported(format!(
                    "the expression {} is not built yet",
                    format!("{other:?}")
                        .split(['(', ' ', '{'])
                        .next()
                        .unwrap_or("?")
                )))
            }
        })
    }

    /// A lowering of its own over the same variables, for the sub-plan of an existence test: its anonymous nodes take the
    /// slots after the variables of the query, and `bound` are the variables it reads from the row under test.
    fn inner<'b>(&self, arenas: &'b HirArenas, bound: BTreeSet<usize>) -> Lowering<'b> {
        Lowering {
            arenas,
            next_slot: arenas.bindings.iter().count(),
            bound,
            sure: BTreeSet::new(),
            in_optional: false,
            ops: Vec::new(),
            aliases: BTreeMap::new(),
            grouped: Vec::new(),
            distinct_return: false,
            return_columns: None,
            pins: Vec::new(),
        }
    }

    /// A pattern predicate, `(a)-[:K]->()`: an existence test of the pattern, every variable of which is one of the
    /// query (decypher refuses a pattern predicate that introduces a variable).
    fn pattern_predicate(&self, pattern: &GraphPattern) -> Result<Expr, QueryError> {
        crate::pattern_support(pattern, true)?;
        let slots: BTreeSet<usize> = pattern
            .nodes
            .iter()
            .filter_map(|n| n.binding)
            .chain(pattern.relationships.iter().filter_map(|r| r.binding))
            .map(|b| b.0)
            .collect();
        if let Some(gone) = slots.iter().find(|s| !self.bound.contains(s)) {
            let name = self
                .arenas
                .bindings
                .iter()
                .find(|(id, _)| id.0 == *gone)
                .map_or("?", |(_, b)| b.name.as_str());
            return Err(QueryError::syntax(format!(
                "variable `{name}` is not defined here: a pattern predicate names only variables in scope (after a WITH or an aggregation, only what it projects)"
            )));
        }
        let mut inner = self.inner(self.arenas, slots.clone());
        inner.pattern(pattern)?;
        let plan = Plan {
            slots: inner.next_slot,
            ops: inner.ops,
            columns: Vec::new(),
        };
        check_ops(&plan.ops, &mut slots.clone(), self.arenas)?;
        Ok(Expr::Exists(Box::new(Exists {
            plan,
            imports: slots.into_iter().map(|s| (s, s)).collect(),
        })))
    }

    /// `EXISTS { … }`: the subquery has arenas of its own; the variables of the outer query that it reads are copied in.
    fn exists_subquery(&self, sub: &ExistsSubquery) -> Result<Expr, QueryError> {
        crate::guard_patterns(&sub.query, true)?;
        let arenas = &sub.query.arenas;
        // The outer variables are the first bindings of the subquery, in the order of `imported_bindings`; matched by name.
        let outer: BTreeMap<&str, usize> = sub
            .imported_bindings
            .iter()
            .map(|id| (self.arenas.bindings.get(*id).name.as_str(), id.0))
            .collect();
        let imported: Vec<(usize, usize)> = arenas
            .bindings
            .iter()
            .filter(|(id, _)| id.0 < sub.imported_bindings.len())
            .filter_map(|(id, b)| outer.get(b.name.as_str()).map(|from| (*from, id.0)))
            // decypher imports every variable it has seen; only those in scope here are the subquery's (the others are
            // new variables inside it, or undefined)
            .filter(|(from, _)| self.bound.contains(from))
            .collect();
        let mut inner = self.inner(arenas, imported.iter().map(|(_, to)| *to).collect());
        for part in &sub.query.parts {
            inner.aliases.clear();
            for op in &part.operations {
                inner.op(op)?;
            }
        }
        if let Some(op) = inner.ops.iter().find(|op| {
            !matches!(
                op,
                Op::ScanNodes { .. }
                    | Op::CheckNode { .. }
                    | Op::Expand(_)
                    | Op::Optional(_)
                    | Op::Filter(_)
                    | Op::Unwind { .. }
                    | Op::Project {
                        distinct: false,
                        ..
                    }
            )
        }) {
            let what = match op {
                Op::Aggregate { .. } => "an aggregation",
                Op::Sort(_) => "ORDER BY",
                Op::Skip(_) => "SKIP",
                Op::Limit(_) => "LIMIT",
                Op::Union { .. } => "UNION",
                _ => "DISTINCT",
            };
            return Err(QueryError::unsupported(format!(
                "{what} inside EXISTS is not supported yet (only MATCH, OPTIONAL MATCH, WHERE, UNWIND and WITH or \
                 RETURN of plain expressions run inside EXISTS)"
            )));
        }
        let plan = Plan {
            slots: inner.next_slot,
            ops: inner.ops,
            columns: Vec::new(),
        };
        let mut there: BTreeSet<usize> = imported.iter().map(|(_, to)| *to).collect();
        check_ops(&plan.ops, &mut there, arenas)?;
        // Only the outer variables the subquery names are copied.
        let mut named = BTreeSet::new();
        mentioned(&plan.ops, &mut named);
        let imports = imported
            .into_iter()
            .filter(|(_, to)| named.contains(to))
            .collect();
        Ok(Expr::Exists(Box::new(Exists { plan, imports })))
    }

    fn binary(&self, op: BinaryOp, left: ExprId, right: ExprId) -> Result<Expr, QueryError> {
        let (l, r) = (Box::new(self.expr(left)?), Box::new(self.expr(right)?));
        let compare = |op| Expr::Compare(l.clone(), vec![(op, *r.clone())]);
        Ok(match op {
            BinaryOp::Add => Expr::Binary(BinOp::Add, l, r),
            BinaryOp::Subtract => Expr::Binary(BinOp::Sub, l, r),
            BinaryOp::Multiply => Expr::Binary(BinOp::Mul, l, r),
            BinaryOp::Divide => Expr::Binary(BinOp::Div, l, r),
            BinaryOp::Modulo => Expr::Binary(BinOp::Mod, l, r),
            BinaryOp::And => Expr::Binary(BinOp::And, l, r),
            BinaryOp::Or => Expr::Binary(BinOp::Or, l, r),
            BinaryOp::Xor => Expr::Binary(BinOp::Xor, l, r),
            BinaryOp::StartsWith => Expr::Binary(BinOp::StartsWith, l, r),
            BinaryOp::EndsWith => Expr::Binary(BinOp::EndsWith, l, r),
            BinaryOp::Contains => Expr::Binary(BinOp::Contains, l, r),
            BinaryOp::In => Expr::In(l, r),
            BinaryOp::Eq => compare(CmpOp::Eq),
            BinaryOp::Ne => compare(CmpOp::Ne),
            BinaryOp::Lt => compare(CmpOp::Lt),
            BinaryOp::Gt => compare(CmpOp::Gt),
            BinaryOp::Le => compare(CmpOp::Le),
            BinaryOp::Ge => compare(CmpOp::Ge),
            BinaryOp::Power => return Err(QueryError::unsupported(
                "the power operator ^ needs PortableMath and is not built yet (ADR 0021 item 6)",
            )),
            other => {
                return Err(QueryError::unsupported(format!(
                    "the operator {other:?} is not supported"
                )))
            }
        })
    }

    /// A scalar function call. Aggregates are not expressions here: the HIR takes them out of a projection, so one that
    /// is left stands where none may stand.
    fn call(&self, name: &str, args: &[ExprId], distinct: bool) -> Result<Expr, QueryError> {
        let lower = name.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "avg" | "collect" | "count" | "max" | "min" | "sum"
        ) {
            return Err(QueryError::syntax(format!(
                "the aggregate `{name}` is only allowed in RETURN and WITH"
            )));
        }
        let function = scalar(&lower).ok_or_else(|| {
            QueryError::unsupported(format!(
                "the function `{name}` is not in the function table"
            ))
        })?;
        if distinct {
            return Err(QueryError::syntax(format!(
                "DISTINCT is for aggregates, not for `{name}`"
            )));
        }
        let (fewest, most) = function.arity();
        if args.len() < fewest || args.len() > most {
            return Err(QueryError::syntax(format!(
                "`{}` does not take {} arguments",
                function.name(),
                args.len()
            )));
        }
        Ok(Expr::Call(
            function,
            args.iter()
                .map(|a| self.expr(*a))
                .collect::<Result<_, _>>()?,
        ))
    }

    /// The columns of the answer, in the order of the last `RETURN`, each an alias of the last part. The guard rejects
    /// `RETURN *`, the only way to a column that is not one, so reaching that means the HIR and the guard disagree.
    fn columns(&self) -> Result<Vec<Column>, QueryError> {
        let ids = self
            .return_columns
            .as_ref()
            .ok_or_else(|| QueryError::unsupported("a query without RETURN has no columns"))?;
        ids.iter()
            .map(|id| {
                let name = self.arenas.bindings.get(*id).name.clone();
                match self.aliases.get(&name) {
                    Some(&slot) if slot == id.0 => Ok(Column { name, slot }),
                    _ => Err(QueryError::unsupported(format!(
                        "cannot place the column `{name}`: the HIR names no alias of the RETURN for it"
                    ))),
                }
            })
            .collect()
    }
}

/// Whether `expr`, the expression of an `UNWIND` right after an `OPTIONAL MATCH` with the operations `inner`, reads a list
/// that the pattern itself binds (the edges of a variable-length step, that list turned round, or the relationships of the
/// path variable): for a start with no match the list is null and the `UNWIND` gives no row.
fn unwinds_what_it_binds(inner: &[Op], expr: &Expr) -> bool {
    // (the slot read, whether it is a path read through `relationships`)
    let (slot, of_path) = match expr {
        Expr::Slot(s) => (*s, false),
        Expr::Call(Function::Relationships, args) => match args.as_slice() {
            [Expr::Slot(p)] => (*p, true),
            _ => return false,
        },
        _ => return false,
    };
    inner.iter().any(|op| match op {
        Op::Expand(x) => !of_path && x.hops.is_some() && !x.rel_bound && x.rel == slot,
        Op::Project {
            items,
            distinct: false,
        } => items.iter().any(|(e, s)| {
            *s == slot
                && matches!(
                    (e, of_path),
                    (Expr::Call(Function::Reverse, _), false)
                        | (Expr::Call(Function::PathOf, _), true)
                )
        }),
        _ => false,
    })
}

/// The result of comparing two literals of the same kind (integers, strings, booleans); `None` for anything else, which is left
/// to the executor (floats, mixed kinds, null).
fn constant_cmp(op: CmpOp, a: &Value, b: &Value) -> Option<bool> {
    let ord = match (a, b) {
        (Value::Int(x), Value::Int(y)) => x.cmp(y),
        (Value::String(x), Value::String(y)) => x.cmp(y),
        (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
        _ => return None,
    };
    use std::cmp::Ordering::{Equal, Greater, Less};
    Some(match op {
        CmpOp::Eq => ord == Equal,
        CmpOp::Ne => ord != Equal,
        CmpOp::Lt => ord == Less,
        CmpOp::Gt => ord == Greater,
        CmpOp::Le => ord != Greater,
        CmpOp::Ge => ord != Less,
    })
}

fn cmp(op: ComparisonOperator) -> Result<CmpOp, QueryError> {
    Ok(match op {
        ComparisonOperator::Eq => CmpOp::Eq,
        ComparisonOperator::Ne => CmpOp::Ne,
        ComparisonOperator::Lt => CmpOp::Lt,
        ComparisonOperator::Gt => CmpOp::Gt,
        ComparisonOperator::Le => CmpOp::Le,
        ComparisonOperator::Ge => CmpOp::Ge,
        other => {
            return Err(QueryError::unsupported(format!(
                "the operator {other:?} cannot be chained"
            )))
        }
    })
}

/// The scalar function of a name in lower case.
fn scalar(name: &str) -> Option<Function> {
    Some(match name {
        "id" | "elementid" => Function::Id,
        "type" => Function::Type,
        "labels" => Function::Labels,
        "startnode" => Function::StartNode,
        "endnode" => Function::EndNode,
        "size" => Function::Size,
        "coalesce" => Function::Coalesce,
        "tostring" => Function::ToString,
        "toupper" => Function::ToUpper,
        "tolower" => Function::ToLower,
        // `trim(… FROM …)` lowers to `btrim`, `ltrim` or `rtrim` with the source and, if written, the character.
        "trim" | "btrim" => Function::Trim,
        "ltrim" => Function::LTrim,
        "rtrim" => Function::RTrim,
        "replace" => Function::Replace,
        "substring" => Function::Substring,
        "left" => Function::Left,
        "right" => Function::Right,
        "split" => Function::Split,
        "reverse" => Function::Reverse,
        "nodes" => Function::Nodes,
        "relationships" | "rels" => Function::Relationships,
        "length" => Function::Length,
        _ => return None,
    })
}

/// Provisional (ADR 0039, step 1): lowers a write query into a [`WritePlan`]. Step 1: the clauses before the first write
/// are the read part (any read the executor runs); after it only `CREATE`, `SET n.k = v`, `REMOVE n.k` and `DELETE`/`DETACH DELETE`
/// follow, no `WITH` or `RETURN` after a write, one query part. Everything else is refused by name.
pub fn lower_write(query: &str) -> Result<WritePlan, QueryError> {
    let hir = crate::checked_with(query, true)?;
    let [part] = hir.parts.as_slice() else {
        return Err(QueryError::unsupported(
            "a write query with WITH or several parts is not supported in step 1 of the writes",
        ));
    };
    let ops = &part.operations;
    if ops.iter().any(|o| matches!(o, Operation::Union(_))) {
        return Err(QueryError::unsupported(
            "UNION is not supported in a write query (a branch of a UNION cannot write)",
        ));
    }
    let is_write = |o: &Operation| {
        matches!(
            o,
            Operation::Create(_)
                | Operation::Merge(_)
                | Operation::Set(_)
                | Operation::Remove(_)
                | Operation::Delete(_)
        )
    };
    let first = ops.iter().position(is_write).ok_or_else(|| {
        QueryError::unsupported("a write query has no CREATE, MERGE, SET, REMOVE or DELETE")
    })?;
    // A query that ends in a write has a final `Finish` in the HIR (no RETURN).
    let writes = &ops[first..];
    let writes = match writes.split_last() {
        Some((Operation::Finish, rest)) => rest,
        _ => writes,
    };
    if let Some(bad) = writes.iter().find(|o| !is_write(o)) {
        return Err(QueryError::unsupported(format!(
            "{} after a write is not supported in step 1 (reads come first; RETURN after writes is a later step)",
            format!("{bad:?}").split(['(', ' ', '{']).next().unwrap_or("?")
        )));
    }
    // `MERGE` finds its matches in what the statement has changed so far; a `DELETE` is resolved only at its end, so the two
    // would not see each other. Refused by name rather than answered differently.
    if writes.iter().any(|o| matches!(o, Operation::Merge(_)))
        && writes.iter().any(|o| matches!(o, Operation::Delete(_)))
    {
        return Err(QueryError::unsupported(
            "MERGE and DELETE in one statement are not supported (the deletes are resolved at the end of the statement, MERGE matches as it goes)",
        ));
    }
    let slots = hir.arenas.bindings.iter().count();
    let mut lowering = Lowering {
        arenas: &hir.arenas,
        next_slot: slots,
        bound: BTreeSet::new(),
        sure: BTreeSet::new(),
        in_optional: false,
        ops: Vec::new(),
        aliases: BTreeMap::new(),
        grouped: Vec::new(),
        distinct_return: false,
        return_columns: None,
        pins: Vec::new(),
    };
    for op in &ops[..first] {
        lowering.op(op)?;
    }
    let mut w = WriteLowering::default();
    for op in writes {
        match op {
            Operation::Create(c) => w.create(&mut lowering, &c.pattern)?,
            Operation::Merge(m) => w.merge(&mut lowering, m)?,
            Operation::Set(set) => w.set(&mut lowering, &set.items, None)?,
            Operation::Remove(r) => w.remove(&mut lowering, &r.items)?,
            Operation::Delete(d) => w.delete(&mut lowering, d.detach, &d.targets)?,
            _ => unreachable!("checked above"),
        }
    }
    let columns = w
        .items
        .iter()
        .enumerate()
        .map(|(i, (_, slot))| Column {
            name: format!("c{i}"),
            slot: *slot,
        })
        .collect();
    let mut read_ops = lowering.ops;
    read_ops.push(Op::Project {
        items: w.items,
        distinct: false,
    });
    let read = Plan {
        slots: lowering.next_slot,
        ops: read_ops,
        columns,
    };
    available(&read, &hir.arenas)?;
    Ok(WritePlan {
        read,
        steps: w.steps,
    })
}

/// Lowers and builds the change of a write query over a store (`id_prefix`: see `arqlet_query::write`).
pub fn run_write(
    query: &str,
    store: &dyn arqlet_query::GraphStore,
    params: &BTreeMap<String, Value>,
    limits: arqlet_query::Limits,
    id_prefix: &str,
    max_writes: usize,
) -> Result<arqlet_query::write::Change, QueryError> {
    arqlet_query::write::build_change(
        &lower_write(query)?,
        store,
        params,
        limits,
        id_prefix,
        max_writes,
    )
}

/// Whether `e` reads the variable `slot` (also inside a comprehension or an existence test).
fn mentions(e: &Expr, slot: usize) -> bool {
    let any = |xs: &[Expr]| xs.iter().any(|x| mentions(x, slot));
    match e {
        Expr::Slot(s) => *s == slot,
        Expr::Literal(_) | Expr::Param(_) => false,
        Expr::Property(x, _)
        | Expr::Not(x)
        | Expr::Neg(x)
        | Expr::IsNull(x, _)
        | Expr::HasLabel(x, _) => mentions(x, slot),
        Expr::List(xs) | Expr::Call(_, xs) => any(xs),
        Expr::Binary(_, x, y) | Expr::In(x, y) | Expr::Index(x, y) => {
            mentions(x, slot) || mentions(y, slot)
        }
        Expr::Compare(x, links) => {
            mentions(x, slot) || links.iter().any(|(_, y)| mentions(y, slot))
        }
        Expr::Case {
            scrutinee,
            alternatives,
            default,
        } => {
            scrutinee.as_ref().is_some_and(|x| mentions(x, slot))
                || alternatives
                    .iter()
                    .any(|(w, t)| mentions(w, slot) || mentions(t, slot))
                || default.as_ref().is_some_and(|x| mentions(x, slot))
        }
        Expr::Map(items) => items.iter().any(|(_, x)| mentions(x, slot)),
        Expr::Slice(x, f, t) => {
            mentions(x, slot)
                || f.as_ref().is_some_and(|f| mentions(f, slot))
                || t.as_ref().is_some_and(|t| mentions(t, slot))
        }
        Expr::Comprehension {
            list, filter, map, ..
        } => {
            mentions(list, slot)
                || filter.as_ref().is_some_and(|f| mentions(f, slot))
                || map.as_ref().is_some_and(|m| mentions(m, slot))
        }
        Expr::Exists(x) => x.imports.iter().any(|(outer, _)| *outer == slot),
    }
}

/// What a `MERGE` pattern lowers to, before its `ON CREATE` and `ON MATCH` steps are known.
enum MergeKind {
    Node {
        label: Option<String>,
        props: Vec<(String, usize)>,
    },
    Edge {
        from: Target,
        to: Target,
        kind: String,
        directed: bool,
        props: Vec<(String, usize)>,
    },
}

#[derive(Default)]
struct WriteLowering {
    steps: Vec<WriteStep>,
    /// The values the steps read: an expression per column of the read plan, with its slot.
    items: Vec<(Expr, usize)>,
    /// Binding slot of an element the query creates or merges, to its slot among the bound elements of a row (`CreateNode`, `MergeNode`, `MergeEdge` take one each).
    created: BTreeMap<usize, usize>,
    created_nodes: usize,
}

/// The name of a property key of a write clause; a key the arena does not know is refused, never read as `""`.
fn property_key(
    l: &Lowering,
    key: decypher::hir::arena::PropertyKeyId,
    clause: &str,
) -> Result<String, QueryError> {
    match l.arenas.property_keys.name_of(key) {
        Some(name) if !name.is_empty() => Ok(name.to_string()),
        _ => Err(QueryError::unsupported(format!(
            "{clause} names a property key that is empty or unresolved"
        ))),
    }
}

impl WriteLowering {
    fn column(&mut self, l: &mut Lowering, expr: Expr) -> usize {
        if let Some(i) = self.items.iter().position(|(e, _)| *e == expr) {
            return i;
        }
        let slot = l.fresh();
        self.items.push((expr, slot));
        self.items.len() - 1
    }

    fn props(
        &mut self,
        l: &mut Lowering,
        map: Option<ExprId>,
    ) -> Result<Vec<(String, usize)>, QueryError> {
        l.props(map)?
            .into_iter()
            .map(|(k, e)| Ok((k, self.column(l, e))))
            .collect()
    }

    /// The variable an expression names, as a target: a node the query created, or a column holding a node or relationship.
    fn variable(&mut self, l: &mut Lowering, id: ExprId) -> Result<Target, QueryError> {
        match &l.arenas.expressions.get(id).kind {
            ExprKind::Binding(b) => self.binding(l, b.0),
            _ => Err(QueryError::unsupported(
                "a write names a variable (`n`, not an expression)",
            )),
        }
    }

    fn binding(&mut self, l: &mut Lowering, slot: usize) -> Result<Target, QueryError> {
        if let Some(k) = self.created.get(&slot) {
            return Ok(Target::Created(*k));
        }
        if !l.bound.contains(&slot) {
            return Err(QueryError::unsupported(
                "a write names a variable that no MATCH or CREATE before it binds",
            ));
        }
        Ok(Target::Column(self.column(l, Expr::Slot(slot))))
    }

    fn create(&mut self, l: &mut Lowering, pattern: &GraphPattern) -> Result<(), QueryError> {
        if !pattern.quantified.is_empty() || pattern.paths.iter().any(|p| p.binding.is_some()) {
            return Err(QueryError::unsupported(
                "CREATE of a path variable or a quantified pattern is not supported",
            ));
        }
        let mut targets: Vec<Target> = Vec::new();
        for node in &pattern.nodes {
            let slot = node.binding.map(|b| b.0);
            let known = slot.filter(|s| self.created.contains_key(s) || l.bound.contains(s));
            if let Some(s) = known {
                if !node.labels.is_empty() || node.properties.is_some() {
                    return Err(QueryError::unsupported(
                        "CREATE cannot give labels or properties to a variable that is bound already",
                    ));
                }
                targets.push(self.binding(l, s)?);
                continue;
            }
            let (label, _) = l.node_constraints(&NodePattern {
                properties: None,
                ..node.clone()
            })?;
            let props = self.props(l, node.properties)?;
            let k = self.created_nodes;
            self.created_nodes += 1;
            self.steps.push(WriteStep::CreateNode { label, props });
            if let Some(s) = slot {
                self.created.insert(s, k);
            }
            targets.push(Target::Created(k));
        }
        for rel in &pattern.relationships {
            if rel.type_expression.is_some()
                || rel.types.len() != 1
                || !matches!(rel.length, RelationshipLength::Single)
            {
                return Err(QueryError::unsupported(
                    "CREATE of a relationship needs exactly one type and a single hop",
                ));
            }
            let kind = l
                .arenas
                .relationship_types
                .name_of(rel.types[0])
                .unwrap_or("")
                .to_string();
            let (from, to) = match rel.direction {
                RelationshipDirection::LeftToRight => (targets[rel.left], targets[rel.right]),
                RelationshipDirection::RightToLeft => (targets[rel.right], targets[rel.left]),
                _ => {
                    return Err(QueryError::syntax(
                        "CREATE of a relationship needs a direction (`->` or `<-`)",
                    ))
                }
            };
            let props = self.props(l, rel.properties)?;
            self.steps.push(WriteStep::CreateEdge {
                from,
                to,
                kind,
                props,
            });
        }
        Ok(())
    }

    /// `MERGE` of one node, or of one relationship between two nodes that are bound already (ADR 0021 addendum, section 6).
    /// `ON CREATE SET` and `ON MATCH SET` lower to `SetProperty` steps on the merged element's slot.
    fn merge(&mut self, l: &mut Lowering, merge: &MergeOp) -> Result<(), QueryError> {
        let pattern = &merge.pattern;
        if !pattern.quantified.is_empty()
            || pattern.paths.len() != 1
            || pattern.paths.iter().any(|p| p.binding.is_some())
        {
            return Err(QueryError::unsupported(
                "MERGE of a path variable or a quantified pattern is not supported",
            ));
        }
        let (slot, kind) = match (pattern.nodes.as_slice(), pattern.relationships.as_slice()) {
            ([node], []) => {
                if node.predicate.is_some() {
                    return Err(QueryError::unsupported(
                        "MERGE does not take a WHERE inside the node pattern",
                    ));
                }
                let slot = node.binding.map(|b| b.0);
                if slot.is_some_and(|s| self.created.contains_key(&s) || l.bound.contains(&s)) {
                    return Err(QueryError::unsupported(
                        "MERGE of a variable that is bound already (it would match nothing new); MERGE a node by a pattern, or a relationship between two bound variables",
                    ));
                }
                let (label, _) = l.node_constraints(&NodePattern {
                    properties: None,
                    ..node.clone()
                })?;
                let props = self.props(l, node.properties)?;
                (slot, MergeKind::Node { label, props })
            }
            ([_, _], [rel]) => {
                if rel.type_expression.is_some()
                    || rel.types.len() != 1
                    || !matches!(rel.length, RelationshipLength::Single)
                {
                    return Err(QueryError::unsupported(
                        "MERGE of a relationship needs exactly one type and a single hop",
                    ));
                }
                if rel.predicate.is_some() {
                    return Err(QueryError::unsupported(
                        "MERGE does not take a WHERE inside the relationship pattern",
                    ));
                }
                let mut end = |at: usize| -> Result<Target, QueryError> {
                    let node = &pattern.nodes[at];
                    let known = node
                        .binding
                        .map(|b| b.0)
                        .filter(|s| self.created.contains_key(s) || l.bound.contains(s));
                    match known {
                        Some(s)
                            if node.labels.is_empty()
                                && node.label_expression.is_none()
                                && node.properties.is_none()
                                && node.predicate.is_none() =>
                        {
                            self.binding(l, s)
                        }
                        _ => Err(QueryError::unsupported(
                            "MERGE of a relationship needs both ends bound by an earlier MATCH or MERGE and written as plain variables (`MERGE (a)-[:T]->(b)`); a MERGE with unbound ends or labels and properties on them is not supported",
                        )),
                    }
                };
                let (left, right) = (end(rel.left)?, end(rel.right)?);
                let (from, to, directed) = match rel.direction {
                    RelationshipDirection::LeftToRight => (left, right, true),
                    RelationshipDirection::RightToLeft => (right, left, true),
                    RelationshipDirection::Undirected => (left, right, false),
                    RelationshipDirection::Both => {
                        return Err(QueryError::unsupported(
                            "MERGE of a relationship with both directions (`<-[]->`) is not supported",
                        ))
                    }
                };
                let kind = l
                    .arenas
                    .relationship_types
                    .name_of(rel.types[0])
                    .unwrap_or("")
                    .to_string();
                let props = self.props(l, rel.properties)?;
                (
                    rel.binding.map(|b| b.0),
                    MergeKind::Edge {
                        from,
                        to,
                        kind,
                        directed,
                        props,
                    },
                )
            }
            _ => {
                return Err(QueryError::unsupported(
                    "MERGE of a pattern longer than one hop (or of several nodes) is not supported: MERGE one node, or one relationship between two bound nodes",
                ))
            }
        };
        // The element takes the next slot of the row's bound elements, whether it has a variable or not.
        let k = self.created_nodes;
        self.created_nodes += 1;
        if let Some(s) = slot {
            self.created.insert(s, k);
        }
        let mut actions = |items: &[SetItem]| -> Result<Vec<WriteStep>, QueryError> {
            let outer = std::mem::take(&mut self.steps);
            let done = self.set(l, items, slot.map(|s| (s, k)));
            let inner = std::mem::replace(&mut self.steps, outer);
            done.map(|()| inner)
        };
        let on_create = actions(&merge.on_create)?;
        let on_match = actions(&merge.on_match)?;
        self.steps.push(match kind {
            MergeKind::Node { label, props } => WriteStep::MergeNode {
                label,
                props,
                on_create,
                on_match,
            },
            MergeKind::Edge {
                from,
                to,
                kind,
                directed,
                props,
            } => WriteStep::MergeEdge {
                from,
                to,
                kind,
                directed,
                props,
                on_create,
                on_match,
            },
        });
        Ok(())
    }

    /// `merged`: the variable of the `MERGE` the items are the actions of, and the slot of its element among the bound ones;
    /// its properties may be read in the values.
    fn set(
        &mut self,
        l: &mut Lowering,
        items: &[SetItem],
        merged: Option<(usize, usize)>,
    ) -> Result<(), QueryError> {
        for item in items {
            let SetItem::SetProperty { target, value } = item else {
                return Err(QueryError::unsupported(
                    "only `SET n.key = value` is supported in step 1 (not `SET n = {..}`, `SET n += {..}` or `SET n:Label`)",
                ));
            };
            let ExprKind::Property { base, key } = &l.arenas.expressions.get(*target).kind else {
                return Err(QueryError::unsupported(
                    "SET names a property of a variable (`n.key`)",
                ));
            };
            let key = property_key(l, *key, "SET")?;
            let target = self.variable(l, *base)?;
            let value = l.expr(*value)?;
            if let Some((ms, at)) = merged.filter(|(ms, _)| mentions(&value, *ms)) {
                let (mut reads, mut columns) = (Vec::new(), Vec::new());
                let expr = self.hole(l, &value, ms, &mut Vec::new(), &mut reads, &mut columns)?;
                self.steps.push(WriteStep::SetComputed {
                    target,
                    merged: at,
                    key,
                    expr,
                    reads,
                    columns,
                });
                continue;
            }
            let value = self.column(l, value);
            self.steps
                .push(WriteStep::SetProperty { target, key, value });
        }
        Ok(())
    }

    /// Rewrites the value of an `ON CREATE` / `ON MATCH` action that reads the merged variable `ms`: each `ms.key` becomes
    /// the parameter `\u{1}m{i}` (the build fills it with the element's value at that point of the statement), each other
    /// variable the parameter `\u{1}c{c}` of the read plan's column `c`. `local` holds the variables of the comprehensions
    /// the walk is inside of, which stay as they are. The merged variable itself (not a property of it) is refused.
    fn hole(
        &mut self,
        l: &mut Lowering,
        e: &Expr,
        ms: usize,
        local: &mut Vec<usize>,
        reads: &mut Vec<String>,
        columns: &mut Vec<usize>,
    ) -> Result<Expr, QueryError> {
        let mut go = |this: &mut Self, e: &Expr, local: &mut Vec<usize>| {
            this.hole(l, e, ms, local, reads, columns)
        };
        let b = |x: Result<Expr, QueryError>| x.map(Box::new);
        Ok(match e {
            Expr::Property(base, key) if matches!(**base, Expr::Slot(s) if s == ms) => {
                let i = reads.iter().position(|k| k == key).unwrap_or_else(|| {
                    reads.push(key.clone());
                    reads.len() - 1
                });
                Expr::Param(format!("\u{1}m{i}"))
            }
            Expr::Slot(s) if *s == ms => {
                return Err(QueryError::unsupported(
                    "ON CREATE SET and ON MATCH SET may read the merged element's properties (`n.key`), not the element itself",
                ))
            }
            Expr::Slot(s) if local.contains(s) => e.clone(),
            Expr::Slot(s) => {
                // Not inside a read plan's scope: the row before the MERGE, as a column.
                let c = self.column(l, Expr::Slot(*s));
                if !columns.contains(&c) {
                    columns.push(c);
                }
                Expr::Param(format!("\u{1}c{c}"))
            }
            Expr::Literal(_) | Expr::Param(_) => e.clone(),
            Expr::Property(x, k) => Expr::Property(b(go(self, x, local))?, k.clone()),
            Expr::List(xs) => Expr::List(
                xs.iter()
                    .map(|x| go(self, x, local))
                    .collect::<Result<_, _>>()?,
            ),
            Expr::Not(x) => Expr::Not(b(go(self, x, local))?),
            Expr::Neg(x) => Expr::Neg(b(go(self, x, local))?),
            Expr::Binary(op, x, y) => Expr::Binary(*op, b(go(self, x, local))?, b(go(self, y, local))?),
            Expr::Compare(x, links) => Expr::Compare(
                b(go(self, x, local))?,
                links
                    .iter()
                    .map(|(op, y)| Ok((*op, go(self, y, local)?)))
                    .collect::<Result<_, QueryError>>()?,
            ),
            Expr::IsNull(x, n) => Expr::IsNull(b(go(self, x, local))?, *n),
            Expr::In(x, y) => Expr::In(b(go(self, x, local))?, b(go(self, y, local))?),
            Expr::HasLabel(..) => {
                return Err(QueryError::unsupported(
                    "a label test on the merged variable is not supported in ON CREATE SET and ON MATCH SET",
                ))
            }
            Expr::Case {
                scrutinee,
                alternatives,
                default,
            } => Expr::Case {
                scrutinee: scrutinee
                    .as_ref()
                    .map(|x| b(go(self, x, local)))
                    .transpose()?,
                alternatives: alternatives
                    .iter()
                    .map(|(w, t)| Ok((go(self, w, local)?, go(self, t, local)?)))
                    .collect::<Result<_, QueryError>>()?,
                default: default.as_ref().map(|x| b(go(self, x, local))).transpose()?,
            },
            Expr::Call(f, xs) => Expr::Call(
                *f,
                xs.iter()
                    .map(|x| go(self, x, local))
                    .collect::<Result<_, _>>()?,
            ),
            Expr::Map(items) => Expr::Map(
                items
                    .iter()
                    .map(|(k, x)| Ok((k.clone(), go(self, x, local)?)))
                    .collect::<Result<_, QueryError>>()?,
            ),
            Expr::Index(x, y) => Expr::Index(b(go(self, x, local))?, b(go(self, y, local))?),
            Expr::Slice(x, from, to) => Expr::Slice(
                b(go(self, x, local))?,
                from.as_ref().map(|f| b(go(self, f, local))).transpose()?,
                to.as_ref().map(|t| b(go(self, t, local))).transpose()?,
            ),
            Expr::Comprehension {
                slot,
                list,
                filter,
                map,
            } => {
                let list = b(go(self, list, local))?;
                local.push(*slot);
                let filter = filter.as_ref().map(|f| b(go(self, f, local))).transpose();
                let map = map.as_ref().map(|m| b(go(self, m, local))).transpose();
                local.pop();
                Expr::Comprehension {
                    slot: *slot,
                    list,
                    filter: filter?,
                    map: map?,
                }
            }
            Expr::Exists(_) => {
                return Err(QueryError::unsupported(
                    "an existence test in ON CREATE SET and ON MATCH SET that reads the merged variable is not supported",
                ))
            }
        })
    }

    /// `REMOVE n.key` is `SET n.key = null` (a payload `unset`; the counters count it as an assignment, as `SET` does).
    fn remove(&mut self, l: &mut Lowering, items: &[RemoveItem]) -> Result<(), QueryError> {
        for item in items {
            let RemoveItem::Property { target } = item else {
                return Err(QueryError::unsupported(
                    "REMOVE of labels (`REMOVE n:Label`) is not supported (label sets are #303); only `REMOVE n.key`",
                ));
            };
            let ExprKind::Property { base, key } = &l.arenas.expressions.get(*target).kind else {
                return Err(QueryError::unsupported(
                    "REMOVE names a property of a variable (`n.key`)",
                ));
            };
            let key = property_key(l, *key, "REMOVE")?;
            if matches!(key.as_str(), "id" | "label" | "kind") {
                return Err(QueryError::unsupported(format!(
                    "REMOVE n.{key}: `{key}` is a field of the element and cannot be removed (an id names the element; label and kind are strings); only content keys and parentId can be removed"
                )));
            }
            let target = self.variable(l, *base)?;
            let value = self.column(l, Expr::Literal(Value::Null));
            self.steps
                .push(WriteStep::SetProperty { target, key, value });
        }
        Ok(())
    }

    fn delete(
        &mut self,
        l: &mut Lowering,
        detach: bool,
        targets: &[ExprId],
    ) -> Result<(), QueryError> {
        for t in targets {
            match self.variable(l, *t)? {
                Target::Column(target) => self.steps.push(WriteStep::Delete { target, detach }),
                Target::Created(_) => {
                    return Err(QueryError::unsupported(
                        "DELETE of an element the same query creates is not supported",
                    ))
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_function_of_the_table_is_an_aggregate_or_has_a_lowering() {
        for name in crate::FUNCTIONS {
            let aggregate = matches!(*name, "avg" | "collect" | "count" | "max" | "min" | "sum");
            assert_ne!(aggregate, scalar(name).is_some(), "{name}");
        }
        for name in [
            "id",
            "elementid",
            "type",
            "labels",
            "size",
            "coalesce",
            "startnode",
            "endnode",
        ] {
            assert!(crate::FUNCTIONS.contains(&name), "{name}");
        }
    }

    #[test]
    fn remove_of_a_property_lowers_to_a_set_of_null_and_the_fields_are_refused_by_name() {
        let plan = lower_write("MATCH (n) REMOVE n.owner, n.parentId").unwrap();
        assert_eq!(plan.steps.len(), 2);
        for (step, want) in plan.steps.iter().zip(["owner", "parentId"]) {
            match step {
                WriteStep::SetProperty { key, .. } => assert_eq!(key, want),
                other => panic!("{other:?}"),
            }
        }
        for key in ["id", "label", "kind"] {
            let e = lower_write(&format!("MATCH (n) REMOVE n.{key}")).unwrap_err();
            assert_eq!(e.class, arqlet_query::ErrorClass::Unsupported, "{key}");
            assert!(e.message.contains(&format!("REMOVE n.{key}")), "{e}");
        }
        let e = lower_write("MATCH (n) REMOVE n:Label").unwrap_err();
        assert_eq!(e.class, arqlet_query::ErrorClass::Unsupported);
        assert!(e.message.contains("REMOVE of labels"), "{e}");
        // SET keeps its own message for the id.
        assert!(lower_write("MATCH (n) SET n.owner = null").is_ok());
    }

    #[test]
    fn merge_lowers_to_one_step_with_its_actions_and_the_refusals_are_named() {
        let plan = lower_write(
            "MATCH (a {id: 'x'}) MERGE (n:K {id: 'n'}) ON CREATE SET n.c = 1 ON MATCH SET n.m = 2 MERGE (a)-[r:T]-(n) ON CREATE SET r.c = 1",
        )
        .unwrap();
        let [WriteStep::MergeNode {
            on_create,
            on_match,
            ..
        }, WriteStep::MergeEdge {
            directed,
            on_create: edge_create,
            ..
        }] = plan.steps.as_slice()
        else {
            panic!("{:?}", plan.steps)
        };
        assert_eq!(
            (on_create.len(), on_match.len(), edge_create.len()),
            (1, 1, 1)
        );
        assert!(!directed);
        for (query, word) in [
            (
                "MERGE (a:K {id: 'a'})-[:T]->(b:K {id: 'b'})",
                "both ends bound",
            ),
            (
                "MATCH (a) MERGE (a)-[:T]->(b)-[:T]->(c)",
                "longer than one hop",
            ),
            ("MATCH (a) MERGE p = (a)-[:T]->(a)", "path variable"),
            (
                "MATCH (a) MERGE (n:K {id: 'n'}) DELETE a",
                "MERGE and DELETE",
            ),
            ("MERGE (n:K {id: 'n'}) ON CREATE SET n:Other", "SET n:Label"),
            ("MERGE (n:A:B {id: 'n'})", "label"),
        ] {
            let e = lower_write(query).unwrap_err();
            assert_eq!(
                e.class,
                arqlet_query::ErrorClass::Unsupported,
                "{query}: {e}"
            );
            assert!(e.message.contains(word), "{query}: {e}");
        }
        // The merged variable's properties are readable in its own actions, the element itself is not.
        let plan = lower_write("MERGE (n:K {id: 'n'}) ON MATCH SET n.v = n.v + 1").unwrap();
        assert!(matches!(
            &plan.steps[0],
            WriteStep::MergeNode { on_match, .. } if matches!(on_match[0], WriteStep::SetComputed { .. })
        ));
        let e = lower_write("MERGE (n:K {id: 'n'}) ON CREATE SET n.v = n").unwrap_err();
        assert!(e.message.contains("not the element itself"), "{e}");
    }
}
