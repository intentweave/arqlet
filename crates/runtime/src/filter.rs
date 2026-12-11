//! Hiding by kind or by node (provisional, Request 2 of an external evaluation): the `filter` operation sets what a view
//! hides (`LayoutOptions::hidden`), and the scene leaves it out. The layout keeps the room of what is hidden, so what
//! stays keeps its place: no new import, no lost mental map. An edge that stands for collapsed content counts only the
//! edges still shown, and goes when none is left.
use arqlet_model::{Hidden, PartialScope, Snapshot};
use arqlet_scene::Scene;
use std::collections::{BTreeMap, BTreeSet};

/// Sets what the view hides; `hidden` replaces what was hidden before (empty: show everything). The geometry stays as it
/// is; the layout version counts the change, so that a scene of the old view is recognised as stale. A view request:
/// stale revisions are refused, and an unknown node is refused.
pub fn filter_view(
    snapshot: &Snapshot,
    expected: u64,
    layout: u64,
    hidden: Hidden,
) -> Result<Snapshot, String> {
    if snapshot.schema_version != 1 || snapshot.engine_version != arqlet_model::ENGINE_VERSION {
        return Err("Incompatible snapshot".into());
    }
    if snapshot.revision != expected || snapshot.layout_version != layout {
        return Err("Stale view request".into());
    }
    let canonical = snapshot.source_graph.as_deref().unwrap_or(&snapshot.graph);
    // Known nodes: those of the view with nothing hidden (a compacting filter leaves the hidden out of the view).
    let mut shown_all = snapshot.options.clone();
    shown_all.hidden = Hidden::default();
    let view = crate::structured(canonical, &shown_all)?;
    // A bus given as data (`Bus::taps`) can be hidden by its id too.
    let known: BTreeSet<&str> = view
        .nodes
        .iter()
        .map(|n| n.id.as_str())
        .chain(
            canonical
                .buses
                .iter()
                .filter(|b| !b.taps.is_empty())
                .map(|b| b.id.as_str()),
        )
        .collect();
    if let Some(id) = hidden.nodes.iter().find(|id| !known.contains(id.as_str())) {
        return Err(format!("Unknown node: {id}"));
    }
    if snapshot.options.hidden == hidden {
        return Ok(snapshot.clone());
    }
    // Compacting (now or before): the view is laid out again without what is hidden; the rest closes up.
    if hidden.compacts() || snapshot.options.hidden.compacts() {
        let mut options = snapshot.options.clone();
        options.hidden = hidden;
        return crate::recompute_layout(snapshot, &options, None);
    }
    let mut next = snapshot.clone();
    next.options.hidden = hidden;
    next.layout_version += 1;
    Ok(next)
}

/// The scene of a snapshot, without what its view hides.
pub fn scene_of(snapshot: &Snapshot) -> Result<Scene, String> {
    scene_with(snapshot, snapshot.partial.as_deref())
}

/// The scene of a snapshot, with the open ends of the scope it was read from (`partial`: a session's own, or the snapshot's
/// when it carries one), when the appearance asks for them (`openEnds`, #447). Without a scope or without the option the scene is
/// the one of any snapshot.
pub fn scene_with(snapshot: &Snapshot, partial: Option<&PartialScope>) -> Result<Scene, String> {
    let mut scene = arqlet_scene::build_scene(snapshot)?;
    count_children(snapshot, &mut scene)?;
    if !snapshot.options.hidden.is_empty() {
        hide(snapshot, &mut scene)?;
    }
    if let (Some(partial), true) = (partial, snapshot.options.appearance.open_ends) {
        arqlet_scene::open_ends::attach(
            &mut scene,
            snapshot,
            &crate::scope::boundary_ends(partial),
        );
    }
    Ok(scene)
}

/// Sets every container's `child_count` and `hidden_count` from the view (`structured`, as the snapshot keeps it).
fn count_children(snapshot: &Snapshot, scene: &mut Scene) -> Result<(), String> {
    let canonical = snapshot.source_graph.as_deref().unwrap_or(&snapshot.graph);
    let kept = snapshot.structure.as_ref().map(|s| s.view.clone());
    let built;
    let view: &arqlet_model::Graph = match kept.as_deref() {
        Some(v) => v,
        None => {
            built = crate::structured(canonical, &snapshot.options)?;
            &built
        }
    };
    // Nodes of one parent usually follow each other (a 1M-node view is the source graph): count each run
    // and insert it once, so the ordered map is touched per run, not per node. The counts are the same.
    let mut children: BTreeMap<&str, usize> = BTreeMap::new();
    let mut run: Option<(&str, usize)> = None;
    for n in &view.nodes {
        let Some(p) = n.parent_id.as_deref() else {
            continue;
        };
        match &mut run {
            Some((q, count)) if *q == p => *count += 1,
            _ => {
                if let Some((q, count)) = run.replace((p, 1)) {
                    *children.entry(q).or_default() += count;
                }
            }
        }
    }
    if let Some((q, count)) = run {
        *children.entry(q).or_default() += count;
    }
    let rest_of = |id: &str| format!("{}{id}", arqlet_layout::communities::REST_PREFIX);
    // The rests, each inside the container it belongs to.
    let rests: std::collections::BTreeSet<&str> = view
        .nodes
        .iter()
        .filter(|n| {
            n.id.strip_prefix(arqlet_layout::communities::REST_PREFIX)
                .is_some_and(|c| n.parent_id.as_deref() == Some(c))
        })
        .map(|n| n.id.as_str())
        .collect();
    for node in scene.nodes.iter_mut() {
        let id = node.node.id.as_str();
        let Some(&direct) = children.get(id) else {
            continue;
        };
        // A partly shown container: its rest stands for the children not shown.
        let rest = rest_of(id);
        let in_rest = if rests.contains(rest.as_str()) {
            children.get(rest.as_str()).copied().unwrap_or(0)
        } else {
            0
        };
        let count = if in_rest > 0 {
            direct - 1 + in_rest
        } else {
            direct
        };
        node.child_count = Some(count);
        node.hidden_count = if node.collapsed {
            Some(count)
        } else if in_rest > 0 {
            Some(in_rest)
        } else {
            None
        };
    }
    Ok(())
}

/// Leaves out of `scene` what the snapshot's view hides. The bounds stay, so that the drawing does not jump.
fn hide(snapshot: &Snapshot, scene: &mut Scene) -> Result<(), String> {
    let hidden = &snapshot.options.hidden;
    let canonical = snapshot.source_graph.as_deref().unwrap_or(&snapshot.graph);
    // The whole view (with the containers it adds), and the nodes it shows now.
    let view = crate::structured(canonical, &snapshot.options)?;
    let parent: BTreeMap<&str, Option<&str>> = view
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let kind: BTreeMap<&str, &str> = view
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.kind.as_str()))
        .collect();
    let named: BTreeSet<&str> = hidden.nodes.iter().map(String::as_str).collect();
    let kinds: BTreeSet<&str> = hidden.node_kinds.iter().map(String::as_str).collect();
    let edge_kinds: BTreeSet<&str> = hidden.edge_kinds.iter().map(String::as_str).collect();
    // A node is hidden when it or a container above it is named or of a hidden kind.
    let is_hidden = |id: &str| {
        let mut at = Some(id);
        while let Some(x) = at {
            if named.contains(x) || kind.get(x).is_some_and(|k| kinds.contains(k)) {
                return true;
            }
            at = parent.get(x).copied().flatten();
        }
        false
    };
    let shown: BTreeSet<&str> = snapshot.graph.nodes.iter().map(|n| n.id.as_str()).collect();
    // The node that stands for `id` in the view now: itself, or the collapsed container that holds it.
    let shown_as = |id: &str| -> Option<String> {
        let mut at = Some(id);
        while let Some(x) = at {
            if shown.contains(x) {
                return Some(x.to_string());
            }
            at = parent.get(x).copied().flatten();
        }
        None
    };
    // The edges still shown, counted between the nodes that stand for their ends.
    let mut count: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut edge_kind: BTreeMap<&str, &str> = BTreeMap::new();
    let mut edge_count: BTreeMap<&str, usize> = BTreeMap::new();
    // (#387) The first edge still shown between the nodes that stand for its ends, and the edges still shown at all: a route
    // lifted onto collapsed containers is named after one of them, never after a hidden edge.
    let mut first_shown: BTreeMap<(String, String), (&str, &str)> = BTreeMap::new();
    let mut shown_edges: BTreeSet<&str> = BTreeSet::new();
    for edge in &canonical.edges {
        edge_kind.insert(edge.id.as_str(), edge.kind.as_str());
        edge_count.insert(edge.id.as_str(), edge.count());
        let Some(target) = edge.target.as_deref() else {
            continue;
        };
        if edge_kinds.contains(edge.kind.as_str()) || is_hidden(&edge.source) || is_hidden(target) {
            continue;
        }
        if let (Some(a), Some(b)) = (shown_as(&edge.source), shown_as(target)) {
            // By weight (`Edge::weight`); saturating, as `usize` is 32-bit in WASM.
            shown_edges.insert(edge.id.as_str());
            first_shown
                .entry((a.clone(), b.clone()))
                .or_insert((edge.id.as_str(), edge.kind.as_str()));
            let n = count.entry((a, b)).or_default();
            *n = n.saturating_add(edge.count());
        }
    }
    // Bus lines: a hidden bus goes with its taps; a tap goes with a hidden member or a hidden edge kind.
    let bus_kinds: BTreeMap<&str, (&str, BTreeMap<&str, &str>)> = snapshot
        .graph
        .buses
        .iter()
        .map(|b| {
            (
                b.id.as_str(),
                (
                    b.kind.as_deref().unwrap_or("bus"),
                    b.taps
                        .iter()
                        .map(|t| (t.edge.as_str(), t.kind.as_str()))
                        .collect(),
                ),
            )
        })
        .collect();
    scene.bus_lines.retain_mut(|line| {
        let (kind, tap_kinds) = bus_kinds
            .get(line.id.as_str())
            .cloned()
            .unwrap_or(("bus", BTreeMap::new()));
        if named.contains(line.id.as_str()) || kinds.contains(kind) {
            return false;
        }
        line.taps.retain(|t| {
            !is_hidden(&t.node)
                && !tap_kinds
                    .get(t.edge.as_str())
                    .is_some_and(|k| edge_kinds.contains(k))
        });
        true
    });
    let collapsed: BTreeSet<&str> = snapshot.collapsed_ids.iter().map(String::as_str).collect();
    let mut dropped: BTreeSet<String> = BTreeSet::new();
    scene.routes.retain_mut(|route| {
        let keep = if is_hidden(&route.source) || is_hidden(&route.target) {
            false
        } else if collapsed.contains(route.source.as_str())
            || collapsed.contains(route.target.as_str())
        {
            // It stands for collapsed content: the edges still shown between its ends, in both directions.
            let forward = count
                .get(&(route.source.clone(), route.target.clone()))
                .copied()
                .unwrap_or(0);
            let backward = count
                .get(&(route.target.clone(), route.source.clone()))
                .copied()
                .unwrap_or(0);
            if forward + backward == 0 {
                false
            } else {
                route.weight = forward.max(1);
                if route.back_weight.is_some() {
                    route.back_weight = Some(backward);
                }
                // (#387) The route is named after an edge that is hidden: it stands for the edges still shown, so it takes the
                // identity of the first of them, running the way that edge runs.
                if edge_kind.contains_key(route.id.as_str())
                    && !shown_edges.contains(route.id.as_str())
                {
                    let (from, to) = if forward > 0 {
                        (route.source.clone(), route.target.clone())
                    } else {
                        (route.target.clone(), route.source.clone())
                    };
                    if let Some(&(id, kind)) = first_shown.get(&(from, to)) {
                        dropped.insert(route.id.clone());
                        if forward == 0 {
                            std::mem::swap(&mut route.source, &mut route.target);
                            route.points.reverse();
                            route.weight = backward;
                            if route.back_weight.is_some() {
                                route.back_weight = Some(0);
                            }
                        }
                        route.id = id.to_string();
                        route.kind = kind.to_string();
                    }
                }
                true
            }
        } else {
            !edge_kinds.contains(route.kind.as_str())
        };
        if keep && !route.members.is_empty() {
            let before = route.members.len();
            route.members.retain(|m| {
                !edge_kind
                    .get(m.as_str())
                    .is_some_and(|k| edge_kinds.contains(k))
            });
            // A bundle that lost members weighs what it still carries.
            if route.members.len() < before {
                let of = |id: &str| edge_count.get(id).copied().unwrap_or(1);
                route.weight = route
                    .members
                    .iter()
                    .fold(of(&route.id), |w, m| w.saturating_add(of(m)));
            }
        } else if !keep {
            dropped.insert(route.id.clone());
        }
        keep
    });
    scene.nodes.retain(|n| !is_hidden(&n.node.id));
    scene
        .labels
        .retain(|l| !is_hidden(&l.id) && !dropped.contains(&l.id));
    scene
        .ports
        .retain(|p| !is_hidden(&p.node_id) && !dropped.contains(&p.edge_id));
    scene
        .crossings
        .retain(|c| !is_hidden(&c.container_id) && !dropped.contains(&c.edge_id));
    Ok(())
}

/// The view without what `hidden` hides (a compacting filter): the nodes named or of a hidden kind with everything below
/// them, the edges of a hidden kind or with an end left out, and the ports, edge ports and bus members that refer to them.
pub(crate) fn without_hidden(view: &arqlet_model::Graph, hidden: &Hidden) -> arqlet_model::Graph {
    let parent: BTreeMap<&str, Option<&str>> = view
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let kind: BTreeMap<&str, &str> = view
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.kind.as_str()))
        .collect();
    let gone = |id: &str| {
        let mut at = Some(id);
        while let Some(x) = at {
            if hidden.nodes.iter().any(|n| n == x)
                || kind
                    .get(x)
                    .is_some_and(|k| hidden.node_kinds.iter().any(|h| h == k))
            {
                return true;
            }
            at = parent.get(x).copied().flatten();
        }
        false
    };
    let mut out = view.clone();
    out.nodes.retain(|n| !gone(&n.id));
    let kept: BTreeSet<String> = out.nodes.iter().map(|n| n.id.clone()).collect();
    out.edges.retain(|e| {
        !hidden.edge_kinds.contains(&e.kind)
            && kept.contains(&e.source)
            && e.target.as_ref().is_none_or(|t| kept.contains(t))
    });
    let edges: BTreeSet<String> = out.edges.iter().map(|e| e.id.clone()).collect();
    out.ports.retain(|p| kept.contains(&p.node_id));
    out.edge_ports.retain(|b| edges.contains(&b.edge_id));
    for bus in &mut out.buses {
        bus.edges.retain(|e| edges.contains(e));
    }
    out.buses.retain(|b| !b.edges.is_empty());
    out
}
