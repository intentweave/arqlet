//! Provisional (#1218, ADR 0055 L5): `lens` with `retain: true` on a scope session keeps the loaded blocks in the scope.
//!
//! What the request's blocks resolve becomes members, certified and merged as an `expandScope` of those ids (`expand`, `at` with no
//! hops). Nothing is evicted to make room: over the budget is a refusal. The expansion's record says under `lens` what a later lens
//! must know and the members alone do not say:
//! - `children`: the containment children a block certified for an id (only a subtree scope certifies them itself);
//! - `groups`: the ids made resident as the group ends of a relation grouping, with its steps. The lens without `retain` reads the
//!   groups of the members it had, not the groups of its groups; so does a later run of the same grouping.
//!
//! This module is pure; the session merges the result (`engine_session::lens_retain`).
use super::expand::{Expanded, Outcome};
use super::lens_demand::relation_steps;
use super::*;

/// What a retained lens adds to a scope session.
pub(crate) enum Plan {
    /// Every id the blocks resolve is held, and the record says what they certify.
    Nothing,
    /// Only the record changes.
    Record(Box<PartialScope>),
    /// New members, to merge through the patch path.
    Members(Box<Expanded>),
}

fn lens_records(p: &PartialScope) -> impl Iterator<Item = &Value> {
    p.expansions.iter().filter_map(|e| e.get("lens"))
}

/// The ids whose certified children are all known here (`held`), of the members `member`.
pub(super) fn kept_children<'a>(
    p: &'a PartialScope,
    member: &BTreeSet<&str>,
    held: &BTreeSet<&str>,
) -> Vec<&'a str> {
    lens_records(p)
        .filter_map(|l| l["children"].as_object())
        .flatten()
        .filter(|(id, kids)| {
            member.contains(id.as_str())
                && kids.as_array().is_some_and(|k| {
                    k.iter()
                        .all(|c| c.as_str().is_some_and(|c| held.contains(c)))
                })
        })
        .map(|(id, _)| id.as_str())
        .collect()
}

fn steps_of(relations: &[(&str, bool)]) -> Value {
    json!(relations)
}

/// The ids an earlier retained run of the grouping `relations` made resident as group ends.
pub(super) fn kept_group_ends<'a>(
    p: &'a PartialScope,
    relations: &[(&str, bool)],
) -> BTreeSet<&'a str> {
    let steps = steps_of(relations);
    lens_records(p)
        .filter(|l| l["groups"]["steps"] == steps)
        .filter_map(|l| l["groups"]["ids"].as_array())
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

/// The evicted ids leave the group records (an id that comes back another way is a member like any other).
pub(super) fn forget_evicted(p: &mut PartialScope, evicted: &BTreeSet<String>) {
    for record in &mut p.expansions {
        if let Some(ids) = record["lens"]["groups"]["ids"].as_array() {
            let left: Vec<Value> = ids
                .iter()
                .filter(|i| !i.as_str().is_some_and(|i| evicted.contains(i)))
                .cloned()
                .collect();
            record["lens"]["groups"]["ids"] = json!(left);
        }
    }
}

/// What the lens `def` of the request `v`, drawn from the blocks, adds to the session `p` with the members `graph`. The `Err` is
/// the answer of a demand or a refusal.
pub(crate) fn plan<G: arqlet_model::GraphRead>(
    p: &PartialScope,
    graph: &G,
    v: &Value,
    def: &Value,
) -> Result<Plan, Value> {
    let blocks = parse_blocks(v)?;
    let loaded = load_blocks(&blocks, &mut Some(p.store_revision.clone()))?;
    let members: Vec<String> = graph.node_iter().map(|n| n.id.clone()).collect();
    let member: BTreeSet<&str> = members.iter().map(String::as_str).collect();
    let at: BTreeSet<&String> = loaded
        .adjacency
        .keys()
        .filter(|id| !member.contains(id.as_str()) && loaded.nodes.contains_key(*id))
        .collect();

    let recorded: BTreeSet<&str> = lens_records(p)
        .filter_map(|l| l["children"].as_object())
        .flat_map(|m| m.keys().map(String::as_str))
        .collect();
    let children: serde_json::Map<String, Value> = loaded
        .children
        .iter()
        .filter(|(id, _)| {
            !recorded.contains(id.as_str()) && (member.contains(id.as_str()) || at.contains(id))
        })
        .map(|(id, kids)| (id.clone(), json!(kids)))
        .collect();
    let mut lens = serde_json::Map::new();
    if !children.is_empty() {
        lens.insert("children".into(), Value::Object(children));
    }
    let relations = relation_steps(def);
    if !relations.is_empty() && def["subgraph"].is_null() && !at.is_empty() {
        lens.insert(
            "groups".into(),
            json!({"steps": steps_of(&relations), "ids": at}),
        );
    }
    let record_only = |lens: serde_json::Map<String, Value>| {
        if lens.is_empty() {
            return Plan::Nothing;
        }
        let mut next = p.clone();
        let ids: Vec<&String> = lens["children"]
            .as_object()
            .into_iter()
            .flat_map(|m| m.keys())
            .collect();
        next.expansions
            .push(json!({"at": ids, "hops": 0, "lens": lens}));
        Plan::Record(Box::new(next))
    };
    if at.is_empty() {
        return Ok(record_only(lens));
    }
    let request = json!({"at": at, "blocks": v["blocks"], "storeRevision": p.store_revision});
    let expanded = match super::expand::expand(p, graph, &request)? {
        Outcome::Expanded(e) => *e,
        Outcome::Nothing => return Ok(record_only(lens)),
    };
    // A budgeted session refuses over its budget: with every member kept there is nothing a lens could evict.
    let mut expanded = super::evict::make_room(p, graph, expanded, &members)?;
    let after = members.len() + expanded.nodes.len();
    if let Err(mut refused) = (Cap {
        view: Some(crate::MAX_VIEW_LIMIT),
        ..Default::default()
    })
    .check(after)
    {
        refused["atLeast"] = json!(false);
        return Err(refused);
    }
    if let (false, Some(record)) = (lens.is_empty(), expanded.partial.expansions.last_mut()) {
        record["lens"] = Value::Object(lens);
    }
    Ok(Plan::Members(Box::new(expanded)))
}
