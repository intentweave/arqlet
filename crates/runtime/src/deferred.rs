//! Provisional (#294, ADR 0029 addendum): deferred layout. A session that is asked to defer (`"layout": "defer"` on `patch`,
//! `change` and `diff`, or the session mode `layoutMode: "onDemand"`) validates a patch and applies it to the source graph, the
//! structure, the revision and the change log at once, and leaves the layout for later. The snapshot then holds the new source
//! graph beside the drawing of an earlier one (its view graph, boxes and routes), and this record says so: which revision the
//! drawing belongs to, and what changed since it. The next request that needs the drawing, or an explicit `layout`, lays it out
//! once for all the patches that came in between, as one patch from the earlier drawing (`crate::patch::lay_out`, with its share
//! limits: above them the view is laid out from scratch).
use crate::patch::EdgeDelta;
use crate::PreparedImport;
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// Provisional (#350): an import that left its first layout for later: the prepared import (without the graph it lays out,
/// which the session's placeholder snapshot holds). A patch that arrives before the layout is recorded as any deferred patch;
/// the first layout is made as the import's, and the patches are laid out from it as one patch.
#[derive(Clone)]
pub(crate) struct Initial {
    pub prepared: PreparedImport,
    /// The view limit of the import (a snapshot exported with the layout pending carries it, #827).
    pub limit: usize,
}

impl std::fmt::Debug for Initial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Initial")
    }
}

/// What changed since the drawing the session's snapshot holds. The ids only: the patches themselves are in the change log
/// (when it keeps them) and the graph they made is the snapshot's source graph.
#[derive(Clone, Debug)]
pub(crate) struct Pending {
    /// The revision of the drawing (the snapshot's `revision` is the source graph's).
    pub layout_revision: u64,
    /// How many patches came in since.
    pub patches: usize,
    /// The nodes removed (the view state that names them is forgotten when the layout is made) and the nodes added.
    pub removed: BTreeSet<String>,
    pub added: BTreeSet<String>,
    /// Nodes `changeNodes` named since the drawing, and the ones it moved to another parent (a removed node drops out of both).
    pub changed: BTreeSet<String>,
    pub moved: BTreeSet<String>,
    /// The net change of the edge set, and the number of edges the source graph had at the drawing.
    pub edges: EdgeDelta,
    pub edges_before: usize,
    /// Edges `changeEdges` named since the drawing (a removed one drops out; #477).
    pub edges_changed: BTreeSet<String>,
    /// Provisional (#350): set while the first layout of an import is pending; the other fields are then empty.
    pub initial: Option<Box<Initial>>,
    /// Provisional (#349): of a bounded view, the nodes the view has after the patches recorded so far (`next_selection`),
    /// set at the first patch from the drawing's selection.
    pub selection: Option<BTreeSet<String>>,
    /// ADR 0041 step e: a patch since the drawing was staged the whole-graph way, not read by `patch::bounded::plan` (changed ends
    /// or attributes of edges, memberships, anything else the net change above does not say). The view of the drawing is then not
    /// brought up to date from the writes (`bounded::refresh_view` declines); the whole graph is restricted again.
    pub unread: bool,
    /// ADR 0041 (#553): set only on the stand-in a published revision holds for its readers (`EngineSession::read_revision`): the
    /// first layout was pending when it was published (`initial` itself is not copied), so that the reads of the placeholder can be
    /// answered shared.
    pub placeholder: bool,
}

impl Pending {
    /// The first layout of an import is pending.
    pub fn first(initial: Initial) -> Self {
        Pending {
            initial: Some(Box::new(initial)),
            ..Pending::new(0, 0)
        }
    }

    pub fn new(layout_revision: u64, edges_before: usize) -> Self {
        Pending {
            layout_revision,
            patches: 0,
            removed: BTreeSet::new(),
            added: BTreeSet::new(),
            changed: BTreeSet::new(),
            moved: BTreeSet::new(),
            edges: EdgeDelta::default(),
            edges_before,
            edges_changed: BTreeSet::new(),
            initial: None,
            selection: None,
            unread: false,
            placeholder: false,
        }
    }

    /// Whether the first layout of an import is pending (the snapshot is a placeholder without geometry).
    pub fn is_placeholder(&self) -> bool {
        self.initial.is_some() || self.placeholder
    }

    /// Takes in one more patch. A node removed after it was added leaves no trace in the net change; the removed set keeps
    /// every id removed, as step by step each removal forgets what names it.
    pub fn record(&mut self, staged: &crate::patch::Staged) {
        self.patches += 1;
        for id in &staged.removed {
            self.added.remove(id);
            self.changed.remove(id);
            self.moved.remove(id);
            self.removed.insert(id.clone());
        }
        self.added.extend(staged.nodes_added.iter().cloned());
        self.changed.extend(staged.nodes_changed.iter().cloned());
        self.moved.extend(staged.nodes_moved.iter().cloned());
        for id in &staged.edges_dropped {
            self.edges_changed.remove(id);
        }
        self.edges_changed
            .extend(staged.edges_changed.iter().cloned());
        self.edges.record(
            &staged.edges_dropped,
            &staged.edges_added,
            &staged.edges_re_ended,
        );
    }

    pub fn heap_estimate(&self) -> usize {
        let ids = |set: &BTreeSet<String>| {
            set.iter()
                .map(|id| id.len() + 2 * std::mem::size_of::<String>() + 16)
                .sum::<usize>()
        };
        ids(&self.removed)
            + ids(&self.added)
            + ids(&self.changed)
            + ids(&self.moved)
            + self.edges.heap_estimate()
    }

    /// The fields an answer carries while the layout is pending.
    pub fn describe(&self) -> Value {
        // The first layout of an import is pending: there is no drawing, so no revision it belongs to.
        if self.is_placeholder() {
            return json!({"layoutPending": true, "layoutRevision": null, "pendingPatches": self.patches});
        }
        json!({"layoutPending": true, "layoutRevision": self.layout_revision, "pendingPatches": self.patches})
    }
}

/// Whether a request of the session needs the drawing of the current graph (and so makes a pending layout). The structure
/// of the source graph and the content do not: `import` and `load` replace everything, `patch`, `change` and `diff` take
/// their own way, `payload`, `changesSince`, `content`, `memory`, `estimate`, `release`, `recall`, `index`, `layout` and `layoutMode`
/// answer from what the session holds, a `query` reads the source graph unless it asks for the boxes (`view: true`), and the
/// overview works on a graph of its own. Everything else reads or changes the view.
pub(crate) fn needs_layout(v: &Value) -> bool {
    // Provisional (#827): an export that leaves the layout pending (it makes it itself where it cannot).
    if v["op"].as_str() == Some("export") && v["layout"].as_str() == Some("pending") {
        return false;
    }
    match v["op"].as_str() {
        Some(
            "scene" | "sceneDifference" | "columns" | "export" | "keep" | "trace" | "neighbourhood"
            | "details" | "find" | "peek" | "digest" | "compactBookmark" | "readBookmark"
            | "intent" | "direction" | "strategy" | "routing" | "move" | "add" | "toggle"
            | "reveal" | "filter" | "overlayAdd" | "closeGaps" | "configure" | "port" | "settle"
            | "pin" | "restore" | "shape" | "measure" | "refine" | "refineProgressive" | "simulate"
            | "liftRow" | "dropRow",
        ) => true,
        Some("query") => v.get("view").and_then(Value::as_bool) == Some(true),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::patch::Staged;
    use std::sync::Arc;

    fn staged(changed: &[&str], removed: &[&str]) -> Staged {
        Staged {
            source: Arc::new(serde_json::from_value(json!({"nodes": [], "edges": []})).unwrap()),
            whole: None,
            delta: None,
            omitted: 0,
            removed: removed.iter().map(|s| s.to_string()).collect(),
            structure: None,
            edges_dropped: vec![],
            edges_added: vec![],
            nodes_added: vec![],
            nodes_changed: changed.iter().map(|s| s.to_string()).collect(),
            nodes_moved: vec![],
            edges_re_ended: vec![],
            edges_changed: vec![],
            edges_before: 0,
        }
    }

    /// The hook for in-place changes (#292): kept across patches, and a node that is removed afterwards drops out.
    #[test]
    fn changed_nodes_are_kept_until_they_are_removed() {
        let mut pending = Pending::new(0, 0);
        pending.record(&staged(&["a", "b"], &[]));
        pending.record(&staged(&["c"], &["a"]));
        assert_eq!(pending.patches, 2);
        assert_eq!(
            pending
                .changed
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["b", "c"]
        );
        assert!(pending.heap_estimate() > 0);
    }
}
