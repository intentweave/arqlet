//! The lowering of a walk to a `reach` step plan (provisional, ADR 0052): the part of a lowered plan a store that can walk may run.
//!
//! A plan is *lifted* when it is exactly: a scan of one node by its id (a literal or a string parameter, no label, no other property),
//! one variable-length expansion from it (`-[:T1|T2*1..n]->` or `<-[...]-`, a minimum of 1, no property on the edges or on the far
//! end, an optional label on the far end), and then only operations that read the far end and what they computed: the far end is used
//! as a set. Its multiplicity (one row per path) must not show, so a `DISTINCT` projection, a `DISTINCT` operation or an aggregation
//! of `count(DISTINCT ...)` has to come before anything that counts rows (`SKIP`, `LIMIT`, an aggregate that is not a distinct count).
//! Everything else is not lifted, and an unliftable query is not an error: the engine demands blocks for it as before.
//!
//! The meaning of the plan is a plain walk (ADR 0052 section 1): the nodes reached by at least one hop within `hops`, each once at its
//! least level. For `out` and `in` a walk and a Cypher path (no edge twice) reach the same set of nodes, so the rows of the lifted
//! query equal those of the full graph. The pure functions here know no store and no runtime.

use arqlet_query::plan::{AggFunc, Aggregate, Expand, Expr, Op, Plan};
use arqlet_query::{Direction, Value};
use std::collections::{BTreeMap, BTreeSet};

/// The most hops a `reach` plan has (ADR 0044 and 0052).
pub const MAX_HOPS: u32 = 64;

/// The walk of a lifted plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reach {
    /// The id the walk starts from (the frontier, at level 0).
    pub from: String,
    pub direction: Direction,
    /// The edge types to follow; `None`: every type.
    pub types: Option<Vec<String>>,
    pub hops: u32,
    /// Report only nodes of this kind (the label of the far end); the walk still passes through the others.
    pub end_kind: Option<String>,
}

/// A lifted plan: the walk, and what is needed to run the rest of the plan on the nodes the walk reached.
#[derive(Clone, Debug)]
pub struct Lift {
    pub reach: Reach,
    plan: Plan,
    /// The slot of the far end.
    end: usize,
}

impl Reach {
    /// The text the plan hash is taken of: fixed order, no whitespace, independent of any serializer.
    pub fn canonical(&self) -> String {
        let direction = match self.direction {
            Direction::Out => "out",
            Direction::In => "in",
            Direction::Both => "both",
        };
        // Every string is written as its length in bytes, a colon and its bytes, so no escaping is needed and the text does not depend on
        // the Debug format of Rust: `reach|<from>|<direction>|<hops>|<types>|<end kind>`, a list as `[` items `]`, an absent one as `-`.
        let text = |t: &str| format!("{}:{t}", t.len());
        let list = |l: &Option<Vec<String>>| match l {
            None => "-".to_string(),
            Some(items) => format!("[{}]", items.iter().map(|i| text(i)).collect::<String>()),
        };
        format!(
            "reach|{}|{direction}|{}|{}|{}",
            text(&self.from),
            self.hops,
            list(&self.types),
            self.end_kind.as_deref().map_or("-".to_string(), text)
        )
    }
}

/// Lifts `plan` (see the module), with `params` for the id and `max_hops` the limit of an unbounded `*`; `None` when it is not liftable.
pub fn lift(plan: &Plan, params: &BTreeMap<String, Value>, max_hops: u32) -> Option<Lift> {
    let [Op::ScanNodes {
        slot: start,
        label: None,
        props,
    }, Op::Expand(x), rest @ ..] = plan.ops.as_slice()
    else {
        return None;
    };
    let [(key, id)] = props.as_slice() else {
        return None;
    };
    if key != "id" {
        return None;
    }
    let from = match id {
        Expr::Literal(Value::String(s)) => s.clone(),
        Expr::Param(name) => match params.get(name) {
            Some(Value::String(s)) => s.clone(),
            _ => return None,
        },
        _ => return None,
    };
    let Expand {
        from: expand_from,
        rel: _,
        to,
        direction,
        types,
        props: edge_props,
        to_bound: false,
        rel_bound: false,
        to_label,
        to_props,
        distinct_from,
        hops: Some((1, Some(max))),
    } = x
    else {
        return None;
    };
    if expand_from != start
        || !matches!(direction, Direction::Out | Direction::In)
        || !edge_props.is_empty()
        || !to_props.is_empty()
        || !distinct_from.is_empty()
    {
        return None;
    }
    // An unbounded `*`, or a bound above the executor's `maxHops`, is not lifted: the executor stops at its own limit (cap or error) and
    // the store would not.
    let hops = *max;
    if hops > max_hops || !(1..=MAX_HOPS).contains(&hops) {
        return None;
    }
    // What the rest of the plan may read: the far end, and the slots its operations write.
    let mut readable: BTreeSet<usize> = BTreeSet::from([*to]);
    let mut deduped = false;
    // The slots that hold the far end or its id (one node, one value), and whether the order of the rows is total: only then do
    // `SKIP` and `LIMIT` pick the same rows from the store's set as from the walk.
    let mut unique: BTreeSet<usize> = BTreeSet::new();
    let is_end = |e: &Expr, unique: &BTreeSet<usize>| match e {
        Expr::Slot(s) => s == to || unique.contains(s),
        Expr::Property(b, k) => k == "id" && matches!(**b, Expr::Slot(s) if s == *to),
        _ => false,
    };
    let mut total = false;
    for op in rest {
        match op {
            Op::Filter(e) => {
                if !reads_only(e, &readable) {
                    return None;
                }
            }
            Op::Project { items, distinct } => {
                if !items.iter().all(|(e, _)| reads_only(e, &readable)) {
                    return None;
                }
                readable.extend(items.iter().map(|(_, s)| *s));
                for (e, s) in items {
                    if is_end(e, &unique) {
                        unique.insert(*s);
                    }
                }
                deduped |= *distinct;
            }
            Op::Distinct(slots) => {
                if !slots.iter().all(|s| readable.contains(s)) {
                    return None;
                }
                deduped = true;
            }
            Op::Aggregate { keys, aggregates } => {
                if !keys.iter().all(|(e, _)| reads_only(e, &readable))
                    || !aggregates.iter().all(|a| distinct_count(a, &readable))
                {
                    return None;
                }
                readable.extend(keys.iter().map(|(_, s)| *s));
                readable.extend(aggregates.iter().map(|a| a.slot));
                deduped = true;
                // Without keys: one row.
                total = keys.is_empty();
            }
            // Row order and counts: only on rows that no longer show the paths.
            Op::Sort(keys) if deduped => {
                if !keys.iter().all(|k| reads_only(&k.expr, &readable)) {
                    return None;
                }
                total = keys.iter().any(|k| is_end(&k.expr, &unique));
            }
            Op::Skip(e) | Op::Limit(e) if deduped && total => {
                if !reads_only(e, &BTreeSet::new()) {
                    return None;
                }
            }
            _ => return None,
        }
    }
    Some(Lift {
        reach: Reach {
            from,
            direction: *direction,
            types: (!types.is_empty()).then(|| types.clone()),
            hops,
            end_kind: to_label.clone(),
        },
        plan: plan.clone(),
        end: *to,
    })
}

/// `count(DISTINCT x)`: its value does not depend on how many paths reach a node.
fn distinct_count(a: &Aggregate, readable: &BTreeSet<usize>) -> bool {
    a.func == AggFunc::Count
        && a.distinct
        && a.arg.as_ref().is_some_and(|e| reads_only(e, readable))
}

/// Whether `e` reads no slot but those of `slots` (and holds no sub-plan, whose imports are not followed).
fn reads_only(e: &Expr, slots: &BTreeSet<usize>) -> bool {
    match e {
        Expr::Slot(s) => slots.contains(s),
        Expr::Exists(_) | Expr::Comprehension { .. } => false,
        _ => {
            let mut ok = true;
            e.for_each_child(&mut |c| ok &= reads_only(c, slots));
            ok
        }
    }
}

impl Lift {
    /// The plan that runs on the nodes the walk reached: the scan and the expansion are replaced by `UNWIND` of their ids and a scan of
    /// each by id (with the far end's label); the rest of the plan is unchanged. The ids are the rows of the store, each once.
    pub fn rewrite(&self, ids: &[String]) -> Plan {
        let end_label = match &self.plan.ops[1] {
            Op::Expand(x) => x.to_label.clone(),
            _ => None,
        };
        let list = self.plan.slots;
        let mut ops = vec![
            Op::Unwind {
                expr: Expr::Literal(Value::List(
                    ids.iter().map(|i| Value::String(i.clone())).collect(),
                )),
                slot: list,
            },
            Op::ScanNodes {
                slot: self.end,
                label: end_label,
                props: vec![("id".into(), Expr::Slot(list))],
            },
        ];
        ops.extend(self.plan.ops[2..].iter().cloned());
        Plan {
            slots: self.plan.slots + 1,
            ops,
            columns: self.plan.columns.clone(),
        }
    }
}
