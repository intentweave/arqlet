//! Provisional (`localPatch`, ADR 0040 step 2, #431): the touched-area analysis of a patch in a view that lifts its edges, and the
//! local layout that builds on it.
//!
//! The analysis compares the view the earlier drawing shows with the view the patch leaves (both are lists of nodes and edges
//! in which every edge joins two siblings) and names the *touched areas*: the containers whose children or whose edges between
//! children changed, and, for a box whose size changed, its container. Everything above a touched area is pushed by what it
//! grows or shrinks by; everything else is a block that keeps its inner drawing. The set is the `dirty` set of the layout
//! (`arqlet_layout::compute`), the same input a `toggle` gives it for the container it opens.
//!
//! What the change set holds (for the next step of #431, the local layout of a patch that adds nodes inside a bounded area): the
//! containers touched (`Touched::Areas`, each with the containers above it), found from the view the staged source projects, so
//! it needs neither the source nor its structure: a write below a collapsed container that changes none of the view's nodes,
//! edges or sizes is `Touched::Unchanged` and costs nothing but the comparison.
use arqlet_model::{Graph, LayoutOptions, Node, Snapshot};
use std::collections::{BTreeMap, BTreeSet};

/// The diagnostic prefix of a local patch that was not taken.
pub const LOCAL_PATCH_DECLINED: &str = "Local patch declined: ";

/// What a patch touches in the view.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Touched {
    /// Neither nodes, edges nor sizes of the view changed (a write below a collapsed container that the view only counts).
    Unchanged,
    /// The containers laid out again or pushed: the ones whose content changed and those above them (the root is always
    /// laid out and is not named). Empty when only the root's content changed.
    Areas(BTreeSet<String>),
}

pub(crate) fn size_source<'a>(
    o: &'a LayoutOptions,
    id: &str,
) -> (
    Option<&'a arqlet_model::NodeSize>,
    Option<&'a arqlet_model::NodeSize>,
) {
    (o.collapsed_sizes.get(id), o.node_sizes.get(id))
}

/// The touched areas of the view `new` (laid out with `options`) against the drawing `before` holds, or why the patch is no
/// local one.
pub(crate) fn touched_areas(
    before: &Snapshot,
    new: &Graph,
    options: &LayoutOptions,
) -> Result<Touched, String> {
    let old = &before.graph;
    if old.nodes.is_empty() {
        return Err("the earlier drawing is empty".into());
    }
    let old_nodes: BTreeMap<&str, &Node> = old.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let new_nodes: BTreeMap<&str, &Node> = new.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let mut dirty: BTreeSet<String> = BTreeSet::new();
    let mut touched = false;
    // The container `at` and the containers above it (those the new view has).
    let mut touch = |at: Option<&str>, dirty: &mut BTreeSet<String>| {
        touched = true;
        let mut at = at;
        while let Some(p) = at {
            let Some(n) = new_nodes.get(p) else { break };
            if !dirty.insert(p.to_string()) {
                break;
            }
            at = n.parent_id.as_deref();
        }
    };
    let mut had_children: BTreeSet<&str> = BTreeSet::new();
    for n in old.nodes.iter() {
        if let Some(p) = n.parent_id.as_deref() {
            had_children.insert(p);
        }
    }
    // Containers the view derives (communities, groups, rests) are not the source's: a node's *source* container is the first
    // ancestor that is none of them. A node that changes only its derived container (it moved between communities) is a change
    // of the partition; one that changes its source container is a reparent (ADR 0040, step 3).
    let derived = |kind: &str| {
        kind == arqlet_layout::communities::COMMUNITY_KIND
            || kind == arqlet_layout::communities::GROUP_KIND
            || kind == arqlet_layout::communities::REST_KIND
    };
    let source_parent = |nodes: &BTreeMap<&str, &Node>, id: &str| -> Option<String> {
        let mut at = nodes.get(id).and_then(|n| n.parent_id.as_deref());
        while let Some(p) = at {
            match nodes.get(p) {
                Some(n) if derived(&n.kind) => at = n.parent_id.as_deref(),
                _ => return Some(p.to_string()),
            }
        }
        None
    };
    for n in new.nodes.iter() {
        match old_nodes.get(n.id.as_str()) {
            None => {
                if derived(&n.kind) {
                    return Err("the partition changed: a community or group appeared".into());
                }
                if let Some(p) = n.parent_id.as_deref() {
                    if !had_children.contains(p) && old_nodes.contains_key(p) {
                        return Err("a container that was closed in the drawing got content".into());
                    }
                }
                touch(n.parent_id.as_deref(), &mut dirty);
            }
            Some(o) => {
                if o.parent_id != n.parent_id {
                    if source_parent(&old_nodes, &n.id) == source_parent(&new_nodes, &n.id) {
                        return Err(
                            "the partition changed: a node moved between communities".into()
                        );
                    }
                    // A reparent: the area it left and the area it joined are both laid out again (the joined one rebuilds
                    // its boxes and routes, the one left is a removal).
                    if let Some(p) = n.parent_id.as_deref() {
                        if !had_children.contains(p) && old_nodes.contains_key(p) {
                            return Err(
                                "a container that was closed in the drawing got content".into()
                            );
                        }
                    }
                    touch(o.parent_id.as_deref(), &mut dirty);
                    touch(n.parent_id.as_deref(), &mut dirty);
                    continue;
                }
                let label_sized =
                    n.shape != arqlet_model::NodeShape::default() && o.label != n.label;
                if o.shape != n.shape
                    || label_sized
                    || size_source(&before.options, &n.id) != size_source(options, &n.id)
                {
                    dirty.insert(n.id.clone());
                    touch(n.parent_id.as_deref(), &mut dirty);
                }
            }
        }
    }
    for o in old.nodes.iter() {
        if !new_nodes.contains_key(o.id.as_str()) {
            if derived(&o.kind) {
                return Err("the partition changed: a community or group went".into());
            }
            touch(o.parent_id.as_deref(), &mut dirty);
        }
    }
    // Edges: an edge that is new, gone or re-ended touches the area of its ends (they are siblings in a lifted view; one that
    // is not is declined by the layout). A change of weight or kind moves nothing.
    let old_edges: BTreeMap<&str, (&str, Option<&str>)> = old
        .edges
        .iter()
        .map(|e| (e.id.as_str(), (e.source.as_str(), e.target.as_deref())))
        .collect();
    let area_in = |g: &BTreeMap<&str, &Node>, source: &str| -> Option<Option<String>> {
        g.get(source).map(|n| n.parent_id.clone())
    };
    let mut new_ids: BTreeSet<&str> = BTreeSet::new();
    for e in new.edges.iter() {
        new_ids.insert(e.id.as_str());
        let same = old_edges
            .get(e.id.as_str())
            .is_some_and(|(s, t)| *s == e.source && *t == e.target.as_deref());
        if same {
            continue;
        }
        if let Some(area) = area_in(&new_nodes, &e.source) {
            touch(area.as_deref(), &mut dirty);
        }
        if let Some((s, _)) = old_edges.get(e.id.as_str()) {
            if let Some(area) = area_in(&old_nodes, s) {
                touch(area.as_deref(), &mut dirty);
            }
        }
    }
    for (id, (s, _)) in &old_edges {
        if !new_ids.contains(id) {
            if let Some(area) = area_in(&old_nodes, s) {
                touch(area.as_deref(), &mut dirty);
            }
        }
    }
    Ok(if touched {
        Touched::Areas(dirty)
    } else {
        Touched::Unchanged
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph(v: serde_json::Value) -> Graph {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn names_the_areas_and_the_containers_above() {
        let old = graph(serde_json::json!({"nodes": [
            {"id": "a", "kind": "k", "label": "a"},
            {"id": "b", "kind": "k", "label": "b", "parentId": "a"},
            {"id": "c", "kind": "k", "label": "c", "parentId": "b"},
            {"id": "d", "kind": "k", "label": "d", "parentId": "b"},
            {"id": "e", "kind": "k", "label": "e"}],
            "edges": [{"id": "x", "kind": "k", "source": "c", "target": "d"}]}));
        let snapshot = arqlet_runtime_snapshot(&old);
        let same = touched_areas(&snapshot, &old, &snapshot.options).unwrap();
        assert_eq!(same, Touched::Unchanged);
        // A node added in b touches b and a (the root is not named).
        let mut new = old.clone();
        new.nodes.push(Node {
            apex: Default::default(),
            points: None,
            id: "f".into(),
            kind: "k".into(),
            label: "f".into(),
            parent_id: Some("b".into()),
            shape: Default::default(),
        });
        let t = touched_areas(&snapshot, &new, &snapshot.options).unwrap();
        assert_eq!(
            t,
            Touched::Areas(["a", "b"].iter().map(|s| s.to_string()).collect())
        );
        // A node added at the root touches no container.
        let mut top = old.clone();
        top.nodes.push(Node {
            apex: Default::default(),
            points: None,
            id: "g".into(),
            kind: "k".into(),
            label: "g".into(),
            parent_id: None,
            shape: Default::default(),
        });
        assert_eq!(
            touched_areas(&snapshot, &top, &snapshot.options).unwrap(),
            Touched::Areas(BTreeSet::new())
        );
        // A removed edge touches the area of its ends.
        let mut cut = old.clone();
        cut.edges = Vec::new().into();
        assert_eq!(
            touched_areas(&snapshot, &cut, &snapshot.options).unwrap(),
            Touched::Areas(["a", "b"].iter().map(|s| s.to_string()).collect())
        );
        // A node that moved touches the area it left and the area it joined.
        let mut moved = old.clone();
        moved.nodes[3].parent_id = Some("a".into());
        assert_eq!(
            touched_areas(&snapshot, &moved, &snapshot.options).unwrap(),
            Touched::Areas(["a", "b"].iter().map(|s| s.to_string()).collect())
        );
        // One that moved into a container the drawing shows closed is not local.
        let mut closed = old.clone();
        closed.nodes[3].parent_id = Some("e".into());
        assert!(touched_areas(&snapshot, &closed, &snapshot.options).is_err());
        // One that moved between communities (the same source container) is a change of the partition.
        let mut community = old.clone();
        for (id, kind, parent) in [
            ("k1", "community", "a"),
            ("k2", "community", "a"),
            ("x", "k", "k1"),
            ("y", "k", "k2"),
        ] {
            community.nodes.push(Node {
                apex: Default::default(),
                points: None,
                id: id.into(),
                kind: kind.into(),
                label: id.into(),
                parent_id: Some(parent.into()),
                shape: Default::default(),
            });
        }
        let snapshot_c = arqlet_runtime_snapshot(&community);
        let mut shifted = community.clone();
        shifted.nodes.last_mut().unwrap().parent_id = Some("k1".into());
        let reason = touched_areas(&snapshot_c, &shifted, &snapshot_c.options).unwrap_err();
        assert!(reason.contains("partition"), "{reason}");
    }

    fn arqlet_runtime_snapshot(g: &Graph) -> Snapshot {
        crate::import_graph_with(g.clone(), 100, &LayoutOptions::default()).unwrap()
    }
}
