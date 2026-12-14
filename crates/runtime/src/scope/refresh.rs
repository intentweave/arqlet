//! Provisional (#585, ADR 0043 addendum "refreshScope as built"): the refresh of a scope session to a newer store revision.
//!
//! The session holds the declared scope at one store revision. When the store moved, the host sends `refreshScope` with the new
//! `storeRevision` and the blocks read at it. The engine demands the blocks of the declared scope again (the demand and resume
//! protocol of `openScope`: the first round names the anchors, the next rounds the members the new revision reaches), so the
//! scope it resolves is exactly the scope a fresh `openScope` at the new revision resolves. The session compares that scope with
//! what it holds and applies the difference (see `EngineSession::refresh_scope`).
//!
//! This module is pure: it resolves the declared scope and answers the new scope record and the members it has at the new
//! revision, or the demand or the refusal (an answer of `ok: false`). The session is not touched either way.
use super::*;

/// What a resolved refresh gives the session to apply.
pub(crate) struct Refreshed {
    /// The new scope record: the declared scope and the budget and `autoPage` of the session, the stubs, boundary and `reparented` at the new
    /// revision. The expansions and the evictions are not carried: the refreshed session is the declared scope.
    pub partial: PartialScope,
    /// The members and the edges among them at the new revision, as `openScope` answers them (`{nodes, edges}`, sorted by id).
    pub graph: Value,
    /// The sizes of the new scope, when the session has a budget.
    pub size: Option<super::evict::Sizes>,
    /// The rounds the host took.
    pub rounds: u64,
}

/// Resolves the declared scope of `old` from the blocks of `v` at `v.storeRevision`. A request that needs blocks is answered with
/// the demand, a request the blocks or the limits refuse with the refusal of `openScope` (`stale`, `blockMismatch`,
/// `unknownAnchor`, `demandTooLarge`) or `budget`.
pub(crate) fn refresh(old: &PartialScope, v: &Value) -> Result<Refreshed, Value> {
    let Some(revision) = v.get("storeRevision").filter(|r| !r.is_null()) else {
        return Err(refusal(
            "storeRevision",
            "refreshScope needs the store revision the blocks were read at (storeRevision)".into(),
        ));
    };
    let mut request = json!({"scope": old.scope, "revision": revision});
    for key in ["blocks", "round", "maxDemand", "subtreeBlocks"] {
        if let Some(value) = v.get(key) {
            request[key] = value.clone();
        }
    }
    // The bounds of `openScope` (#598): the view limit and the `nodes` of the budget, checked as the members become known.
    let budget = super::evict::budget_of(old);
    let cap = Cap {
        view: Some(crate::MAX_VIEW_LIMIT),
        budget_nodes: budget
            .as_ref()
            .and_then(|b| b.nodes)
            .and_then(|n| usize::try_from(n).ok()),
        budget_bytes: budget.as_ref().and_then(|b| b.bytes),
    };
    let scoped = open_scope_capped(&request, &cap, None);
    if scoped["ok"].as_bool() != Some(true) {
        let mut refused = scoped;
        if refused["error"] == "stale" {
            // As `expandScope`: the answer names the revision the session still reads.
            refused["storeRevision"] = old.store_revision.clone();
        }
        return Err(refused);
    }
    let mut partial =
        partial_of(&scoped).ok_or_else(|| refusal("scope", "the scope did not resolve".into()))?;
    // ADR 0043 step 6d: the session keeps its `autoPage` (the default, an opt-out or its own values), as it keeps its budget.
    partial.auto_page = old.auto_page.clone();
    let mut size = None;
    if let Some(budget) = budget {
        let nodes: Vec<Node> = serde_json::from_value(scoped["graph"]["nodes"].clone())
            .map_err(|e| refusal("scope", e.to_string()))?;
        let edges: Vec<Edge> = serde_json::from_value(scoped["graph"]["edges"].clone())
            .map_err(|e| refusal("scope", e.to_string()))?;
        size = Some(super::evict::check_open(&budget, &nodes, &edges, &partial)?);
        partial.budget = old.budget.clone();
    }
    Ok(Refreshed {
        partial,
        graph: scoped["graph"].clone(),
        size,
        rounds: scoped["rounds"].as_u64().unwrap_or(0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record() -> PartialScope {
        PartialScope {
            scope: json!({"kind": "neighbourhood", "anchors": ["a"], "hops": 1}),
            scope_key: String::new(),
            store_revision: json!(1),
            ..PartialScope::default()
        }
    }

    #[test]
    fn a_request_needs_the_store_revision() {
        for request in [json!({}), json!({"storeRevision": null})] {
            let refused = refresh(&record(), &request).err().unwrap();
            assert_eq!(refused["error"], "storeRevision");
        }
    }

    #[test]
    fn without_blocks_the_declared_scope_is_demanded_at_the_new_revision() {
        let demand = refresh(&record(), &json!({"storeRevision": 2}))
            .err()
            .unwrap();
        assert_eq!(demand["error"], "demand");
        assert_eq!(demand["demand"]["blocks"][0]["ids"], json!(["a"]));
    }

    #[test]
    fn a_block_of_the_old_revision_is_stale_and_names_the_session_revision() {
        let block = json!({"on": "adjacency", "ids": ["a"], "revision": 1, "complete": true,
            "nodes": [], "edges": [], "counts": {}, "missing": ["a"]});
        let refused = refresh(
            &record(),
            &json!({"storeRevision": 2, "blocks": [block], "round": 1}),
        )
        .err()
        .unwrap();
        assert_eq!(refused["error"], "stale");
        assert_eq!(refused["storeRevision"], 1);
    }
}
