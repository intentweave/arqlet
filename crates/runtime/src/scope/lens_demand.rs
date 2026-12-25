//! Provisional (ADR 0055 L5, #1028): the operation `lens` on a scope session.
//!
//! A lens that reads beyond what the session holds demands it, with the blocks and rounds of ADR 0043: the adjacency of the
//! group nodes of a relation grouping, or the levels of its `subgraph`. As for a query (`super::overlay`, ADR 0044 section 3) the
//! host sends all blocks again each round and they make a graph for this request only; the session and its scope do not change
//! (unless the request says `retain: true`, `super::lens_retain`, #1218, and then only once the lens is drawn).
//! Each demand names only ids that neither the session nor a block holds completely, so no block is asked for twice.
//!
//! - With `subgraph` the lens's members are those of the full graph, and so is its drawing.
//! - Without it the members are the session's members (ADR 0050 section 4) and the group nodes of the relation steps, with the
//!   edges among them: the answer says that it covers the scope only.
//! - A lens that reads nothing beyond the members is drawn as before.
//!
//! Refused by name, because the answer would not be that of the full graph: a query seed or a grouping by query on an incomplete
//! scope (a query reads properties and edges the session does not hold), and a relation grouping or a `subgraph` on a scope that
//! follows some edge kinds only (#716).
use super::*;
use crate::subgraph::Stop;

/// What a lens request on a scope session comes to.
pub(crate) enum Lensed {
    /// A demand or a refusal: the answer of the request. Nothing is drawn or changed.
    Stopped(Value),
    /// The lens can be drawn: on `graph` (the session's own when `None`), covering what `coverage` says.
    Ready {
        graph: Option<Graph>,
        coverage: Value,
    },
}

/// The nodes of a relation step's group end: `(edge kind, whether the group is the target)`.
pub(super) fn relation_steps(def: &Value) -> Vec<(&str, bool)> {
    def["grouping"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| {
            let by = &s["by"];
            Some((by["relation"].as_str()?, by["container"] == "target"))
        })
        .collect()
}

/// The demand of `ids` (by whether their containment children are needed), as a lens answer.
fn demand(
    p: &PartialScope,
    v: &Value,
    ids: BTreeSet<String>,
    children: BTreeSet<String>,
) -> Result<Value, String> {
    let (_, _, round) = crate::demand::limits(v)?;
    // #1218: what a subtree scope takes as members comes with its containment children.
    let (mut ids, mut children) = (ids, children);
    if v["retain"] == true && p.scope["kind"] == "subtree" {
        children.append(&mut ids);
    }
    let max = match v.get("maxDemand").filter(|m| !m.is_null()) {
        Some(m) => usize::try_from(m.as_u64().unwrap_or(0)).unwrap_or(usize::MAX),
        None => DEFAULT_MAX_DEMAND,
    };
    let size = ids.len() + children.len();
    if size > max {
        return Ok(json!({"ok": false, "error": "demandTooLarge",
            "message": "the demand of the lens is over the limit; nothing is loaded",
            "demandSize": size, "maxDemand": max}));
    }
    let mut blocks = Vec::new();
    if !ids.is_empty() {
        blocks.push(json!({"on": "adjacency", "ids": ids, "direction": "both"}));
    }
    if !children.is_empty() {
        blocks.push(
            json!({"on": "adjacency", "ids": children, "direction": "both", "children": true}),
        );
    }
    Ok(json!({"ok": false, "error": "demand",
        "demand": {"blocks": blocks, "round": round.saturating_add(1)},
        "demandSize": size,
        "completeness": {"complete": false, "reason": "demand", "storeRevision": p.store_revision}}))
}

/// Whether the lens `def` reads beyond the members of the scope `p` (its blocks are read only then).
pub(crate) fn reads_blocks(p: &PartialScope, def: &Value) -> bool {
    def.get("subgraph").is_some_and(|s| !s.is_null())
        || (!relation_steps(def).is_empty()
            && (!is_complete(p) || followed_kinds(&p.scope).is_some()))
}

/// What the lens `def` needs of the store, beyond the session `p` with the members `members` and the blocks of the request `v`.
pub(crate) fn prepare(
    p: &PartialScope,
    members: &Graph,
    v: &Value,
    def: &Value,
) -> Result<Lensed, String> {
    let subgraph = def.get("subgraph").filter(|s| !s.is_null());
    let relations = relation_steps(def);
    let queries = def["grouping"]
        .as_array()
        .is_some_and(|g| g.iter().any(|s| s["by"] == "query"));
    if let Some(subgraph) = subgraph {
        if crate::subgraph::has_query_seed(subgraph)? {
            return Err("A lens on a scope session takes no query seed yet (the query would read only what the session holds): give ids or a subtree".into());
        }
    }
    // A scope that follows some edge kinds only can look complete and still lack the edges of the others (#716).
    let some_kinds = followed_kinds(&p.scope).is_some();
    if queries && (subgraph.is_some() || some_kinds || !is_complete(p)) {
        return Err("A lens on a scope session takes no grouping by query yet (the query would read only what the session holds): group by kind or by relation".into());
    }
    // What the lens covers when it reads the session's members alone (the cut edges of the members, as `find` says).
    let scope_coverage = |held: &BTreeSet<&str>| {
        let open: Vec<&str> = p
            .boundary
            .iter()
            .filter(|b| {
                b["end"] == "stub" && !b["other"].as_str().is_some_and(|o| held.contains(o))
            })
            .filter_map(|b| b["member"].as_str())
            .collect();
        let mut c = json!({"complete": is_complete(p), "storeRevision": p.store_revision});
        if !is_complete(p) {
            c["reason"] = json!("scope");
        }
        if !open.is_empty() {
            c["openEnds"] = json!(open.len());
            c["boundaryNodes"] = json!(open.into_iter().collect::<BTreeSet<_>>());
        }
        c
    };
    if !reads_blocks(p, def) {
        return Ok(Lensed::Ready {
            graph: None,
            coverage: scope_coverage(&BTreeSet::new()),
        });
    }
    if some_kinds {
        return Err("A lens on a scope session that follows some edge kinds only takes no subgraph and no grouping by relation (the edges of the other kinds are not held): open the scope without edgeTypes".into());
    }
    let mut request = json!({});
    for key in ["blocks", "storeRevision"] {
        if let Some(value) = v.get(key) {
            request[key] = value.clone();
        }
    }
    let overlay = match super::overlay::build(p, members, || members.shell(), &request) {
        Ok(o) => o,
        Err(refused) => return Ok(Lensed::Stopped(refused)),
    };
    let held: BTreeSet<&str> = overlay.graph.nodes.iter().map(|n| n.id.as_str()).collect();
    // Whether the adjacency of `id` is complete here: a member, a block's id, or certified absent.
    let complete =
        |id: &str| overlay.absent.contains(id) || (held.contains(id) && !overlay.open.contains(id));

    if let Some(subgraph) = subgraph {
        // The ids whose containment children a block certifies, and those the session kept of a retained lens (#1218).
        let mut certified: BTreeSet<&str> = v["blocks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|b| b["childCounts"].as_object())
            .flat_map(|m| m.keys().map(String::as_str))
            .collect();
        let member: BTreeSet<&str> = members.nodes.iter().map(|n| n.id.as_str()).collect();
        certified.extend(super::lens_retain::kept_children(p, &member, &held));
        let evaluated = crate::subgraph::restrict_with(&overlay.graph, subgraph, &mut |demands| {
            let (mut ids, mut children) = (BTreeSet::new(), BTreeSet::new());
            for d in demands {
                let with_children = d["children"] == true;
                for id in d["ids"].as_array().into_iter().flatten() {
                    let Some(id) = id.as_str() else { continue };
                    if with_children {
                        if !certified.contains(id) && !overlay.absent.contains(id) {
                            children.insert(id.to_string());
                        }
                    } else if !complete(id) {
                        ids.insert(id.to_string());
                    }
                }
            }
            if !ids.is_empty() || !children.is_empty() {
                ids.retain(|id| !children.contains(id));
                let asked = demand(p, v, ids, children)?;
                return Err(Stop::Demand(asked));
            }
            // Revision 0: the one `restrict_with` reads the expression at.
            let served = reference_blocks(&overlay.graph, &json!(0), demands);
            served["blocks"].as_array().cloned().ok_or_else(|| {
                Stop::Refused("subgraph: the loaded blocks do not make a graph".into())
            })
        });
        return match evaluated {
            // The graph of the members: `resolve_with` restricts it again, to the same.
            Ok(_) => Ok(Lensed::Ready {
                coverage: json!({"complete": true, "storeRevision": p.store_revision}),
                graph: Some(overlay.graph),
            }),
            Err(Stop::Demand(answer)) => Ok(Lensed::Stopped(answer)),
            Err(Stop::Refused(message)) => Err(message),
        };
    }

    // The group nodes: the far ends of the relation edges of the members the lens's filter keeps.
    let listed = |key: &str| -> BTreeSet<&str> {
        def["filter"][key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect()
    };
    let (kinds, dropped) = (listed("nodeKinds"), listed("nodes"));
    // #1218: what an earlier retained run of this grouping made resident as group ends is not read for its own groups.
    let ends = super::lens_retain::kept_group_ends(p, &relations);
    let kept: BTreeSet<&str> = members
        .nodes
        .iter()
        .filter(|n| !kinds.contains(n.kind.as_str()) && !dropped.contains(n.id.as_str()))
        .filter(|n| !ends.contains(n.id.as_str()))
        .map(|n| n.id.as_str())
        .collect();
    let mut lens: BTreeSet<&str> = members.nodes.iter().map(|n| n.id.as_str()).collect();
    let mut missing = BTreeSet::new();
    for e in overlay.graph.edges.iter() {
        let Some(target) = e.target.as_deref() else {
            continue;
        };
        for (kind, to_target) in &relations {
            let (near, far) = if *to_target {
                (e.source.as_str(), target)
            } else {
                (target, e.source.as_str())
            };
            if e.kind == *kind && near != far && kept.contains(near) && held.contains(far) {
                lens.insert(far);
                if !complete(far) {
                    missing.insert(far.to_string());
                }
            }
        }
    }
    if !missing.is_empty() {
        return Ok(Lensed::Stopped(demand(p, v, missing, BTreeSet::new())?));
    }
    let coverage = scope_coverage(&lens);
    if lens.len() == members.nodes.len() {
        return Ok(Lensed::Ready {
            graph: None,
            coverage,
        });
    }
    let mut graph = overlay.graph.shell();
    graph.nodes = overlay
        .graph
        .nodes
        .iter()
        .filter(|n| lens.contains(n.id.as_str()))
        .map(|n| Node {
            parent_id: n.parent_id.clone().filter(|p| lens.contains(p.as_str())),
            ..n.clone()
        })
        .collect();
    graph.edges = overlay
        .graph
        .edges
        .iter()
        .filter(|e| {
            lens.contains(e.source.as_str())
                && e.target.as_deref().is_some_and(|t| lens.contains(t))
        })
        .cloned()
        .collect::<Vec<_>>()
        .into();
    Ok(Lensed::Ready {
        graph: Some(graph),
        coverage,
    })
}
