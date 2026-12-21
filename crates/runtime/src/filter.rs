//! Hiding by kind or by node (provisional, Request 2 of an external evaluation): the `filter` operation sets what a view
//! hides (`LayoutOptions::hidden`), and the scene leaves it out. The layout keeps the room of what is hidden, so what
//! stays keeps its place: no new import, no lost mental map. An edge that stands for collapsed content counts only the
//! edges still shown, and goes when none is left.
use arqlet_model::StableSort;
use arqlet_model::{Hidden, OpenEnds, PartialScope, Snapshot};
use arqlet_scene::open_ends::{BoundaryEnd, OpenEndDirection, OpenEndKind};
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
    // (#708) The same hide after `closeGaps` is no change: the closed gaps stay closed (a different hide lays the view out again).
    if !snapshot.options.hidden.closed.is_empty() {
        let mut open = snapshot.options.hidden.clone();
        open.closed.clear();
        if open.same_as(&hidden) {
            return Ok(snapshot.clone());
        }
    }
    // (#708) Hiding again what an overlay add showed gives the drawing before the add back.
    if let Some(back) = crate::overlay_view::restored(snapshot, &hidden) {
        return Ok(back);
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

/// The scene of a snapshot, with the open ends the appearance asks for (`openEnds`, #447): `unresolved` draws the edges to an id the
/// graph lacks and the edges without a target (in a scope session: its boundary entries of those kinds), `all` also draws the
/// stubs of the scope the snapshot was read from (`partial`: a session's own, or the snapshot's when it carries one) as nodes.
/// Without the option the scene is the one of any snapshot.
pub fn scene_with(snapshot: &Snapshot, partial: Option<&PartialScope>) -> Result<Scene, String> {
    let mut scene = scene_without_previews(snapshot, partial)?;
    crate::peek::add_previews(snapshot, &mut scene)?;
    Ok(scene)
}

/// The scene as `scene_with` builds it, without the previews of `appearance.containerPreview` (#968): for the columnar form, which
/// does not carry them, so that they are not built for nothing.
pub fn scene_without_previews_with(
    snapshot: &Snapshot,
    partial: Option<&PartialScope>,
) -> Result<Scene, String> {
    scene_without_previews(snapshot, partial)
}

fn scene_without_previews(
    snapshot: &Snapshot,
    partial: Option<&PartialScope>,
) -> Result<Scene, String> {
    let level = snapshot.options.appearance.open_ends;
    if level == OpenEnds::Hidden {
        return base_scene(snapshot);
    }
    let ends = match partial {
        // The stubs are nodes at `all` and not drawn at `unresolved`; their edges are not open-end segments either way.
        Some(p) => crate::scope::boundary_ends(p)
            .into_iter()
            .filter(|e| e.end != OpenEndKind::Stub)
            .collect(),
        None => unresolved_ends(snapshot),
    };
    match partial {
        Some(p) if level == OpenEnds::All && !p.stubs.is_empty() => {
            let with_stubs = with_stubs(snapshot, p)?;
            let mut scene = base_scene(&with_stubs)?;
            let drawn: BTreeSet<&str> = scene.nodes.iter().map(|n| n.node.id.as_str()).collect();
            let mut stubs: Vec<String> = p
                .stubs
                .iter()
                .filter_map(|s| s["id"].as_str())
                .filter(|id| drawn.contains(id))
                .map(str::to_string)
                .collect();
            stubs.stable_sort();
            stubs.dedup();
            scene.stubs = stubs;
            arqlet_scene::open_ends::attach(&mut scene, &with_stubs, &ends);
            Ok(scene)
        }
        _ => {
            let mut scene = base_scene(snapshot)?;
            arqlet_scene::open_ends::attach(&mut scene, snapshot, &ends);
            Ok(scene)
        }
    }
}

fn base_scene(snapshot: &Snapshot) -> Result<Scene, String> {
    let mut scene = arqlet_scene::build_scene(snapshot)?;
    count_children(snapshot, &mut scene)?;
    if !snapshot.options.hidden.is_empty() {
        hide(snapshot, &mut scene)?;
    }
    Ok(scene)
}

/// The edges the import kept for the scene (`Snapshot::open_edges`: no target, or a target the graph lacks) as open ends of
/// their source (`openEnds` of a session that is not on a scope).
fn unresolved_ends(snapshot: &Snapshot) -> Vec<BoundaryEnd> {
    snapshot
        .open_edges
        .iter()
        .map(|e| BoundaryEnd {
            edge: e.id.clone(),
            kind: e.kind.clone(),
            member: e.source.clone(),
            direction: OpenEndDirection::Out,
            end: if e.target.is_some() {
                OpenEndKind::Unresolved
            } else {
                OpenEndKind::NoTarget
            },
            other: e.target.clone(),
        })
        .collect()
}

/// The snapshot of the members of a scope together with its stubs (`openEnds: "all"`): the members in their place in the
/// store's hierarchy (their reparenting undone), the stubs with their ancestors, and the edges of the cut to a stub, laid out
/// again with the session's options and its collapsed containers. A drawing only: the session's graph is not changed.
fn with_stubs(snapshot: &Snapshot, p: &PartialScope) -> Result<Snapshot, String> {
    let mut graph = snapshot
        .source_graph
        .as_deref()
        .unwrap_or(&snapshot.graph)
        .clone();
    let parents: BTreeMap<&str, &str> = p
        .reparented
        .iter()
        .filter_map(|r| Some((r["id"].as_str()?, r["parentId"].as_str()?)))
        .collect();
    for n in graph.nodes.iter_mut() {
        if let Some(parent) = parents.get(n.id.as_str()) {
            n.parent_id = Some(parent.to_string());
        }
    }
    let known: BTreeSet<String> = graph.nodes.iter().map(|n| n.id.clone()).collect();
    for s in &p.stubs {
        let text = |k: &str| s[k].as_str().map(str::to_string);
        let Some(id) = text("id").filter(|id| !known.contains(id)) else {
            continue;
        };
        graph.nodes.push(arqlet_model::Node {
            apex: Default::default(),
            points: None,
            id,
            kind: text("kind").unwrap_or_default(),
            label: text("label").unwrap_or_default(),
            parent_id: text("parentId"),
            shape: Default::default(),
        });
    }
    for b in &p.boundary {
        if b["end"] != "stub" {
            continue;
        }
        let text = |k: &str| b[k].as_str().map(str::to_string);
        let (Some(id), Some(source), Some(target)) = (text("edge"), text("source"), text("target"))
        else {
            continue;
        };
        graph.edges.push(arqlet_model::Edge {
            id,
            kind: text("kind").unwrap_or_default(),
            source,
            target: Some(target),
            weight: b["weight"].as_u64().map(|w| w as u32),
        });
    }
    let limit = graph.nodes.len().max(1);
    let mut options = snapshot.options.clone();
    options.appearance.open_ends = OpenEnds::Hidden;
    let mut drawn = crate::import_graph_with(graph, limit, &options)?;
    for id in &snapshot.collapsed_ids {
        drawn = crate::toggle_container(&drawn, drawn.revision, drawn.layout_version, id)?;
    }
    Ok(drawn)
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
    let mut named: BTreeSet<&str> = hidden.nodes.iter().map(String::as_str).collect();
    let kinds: BTreeSet<&str> = hidden.node_kinds.iter().map(String::as_str).collect();
    let edge_kinds: BTreeSet<&str> = hidden.edge_kinds.iter().map(String::as_str).collect();
    if hidden.drop_orphans {
        // (#709) The nodes that lost their last visible edge are named like the hidden ones (a node is no edge kind).
        let named_now = &named;
        let gone = |id: &str| {
            let mut at = Some(id);
            while let Some(x) = at {
                if named_now.contains(x) || kind.get(x).is_some_and(|k| kinds.contains(k)) {
                    return true;
                }
                at = parent.get(x).copied().flatten();
            }
            false
        };
        let orphans = orphans(&canonical.edges, &edge_kinds, gone);
        named.extend(orphans);
    }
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
    // Provisional (#882): the same by edge kind, for the routes that stand for collapsed content.
    let mut kind_count: BTreeMap<(String, String), BTreeMap<String, usize>> = BTreeMap::new();
    let mut edges_between: BTreeMap<(String, String), usize> = BTreeMap::new();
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
            let k = kind_count
                .entry((a.clone(), b.clone()))
                .or_default()
                .entry(edge.kind.clone())
                .or_insert(0);
            *k = k.saturating_add(edge.count());
            *edges_between.entry((a.clone(), b.clone())).or_insert(0) += 1;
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
        line.taps.retain_mut(|t| {
            if is_hidden(&t.node) {
                return false;
            }
            // A tap that carries several edges (#883) goes when all of them are hidden; otherwise it keeps the visible
            // ones, and is the first visible edge's (its points run the other way when that edge's direction differs).
            if t.edges.is_empty() {
                return !tap_kinds
                    .get(t.edge.as_str())
                    .is_some_and(|k| edge_kinds.contains(k));
            }
            let first_to_bus = t.edges[0].to_bus;
            t.edges.retain(|e| !edge_kinds.contains(e.kind.as_str()));
            let Some(first) = t.edges.first() else {
                return false;
            };
            if first.id != t.edge {
                t.edge = first.id.clone();
                if first.to_bus != first_to_bus {
                    t.points.reverse();
                }
            }
            if t.edges.len() < 2 {
                t.edges.clear();
            }
            true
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
                // The kinds of the edges still shown in the route's direction; a route left with one edge has none.
                let pair = (route.source.clone(), route.target.clone());
                let back = (pair.1.clone(), pair.0.clone());
                let edges = [&pair, &back]
                    .iter()
                    .map(|p| edges_between.get(*p).copied().unwrap_or(0))
                    .sum::<usize>();
                (route.kinds, route.back_kinds) = if edges > 1 {
                    (
                        kind_count.get(&pair).cloned().unwrap_or_default(),
                        kind_count.get(&back).cloned().unwrap_or_default(),
                    )
                } else {
                    Default::default()
                };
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
    // Provisional (#714): the omitted labels are narrowed to what is drawn (an edge, a bus or a port that is not hidden).
    let hidden_ports: BTreeSet<&str> = scene
        .ports
        .iter()
        .filter(|p| is_hidden(&p.node_id) || dropped.contains(&p.edge_id))
        .map(|p| p.id.as_str())
        .collect();
    scene.labels_omitted.retain(|id| {
        !is_hidden(id) && !dropped.contains(id) && !hidden_ports.contains(id.as_str())
    });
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
    let orphans = if hidden.drop_orphans {
        let edge_kinds: BTreeSet<&str> = hidden.edge_kinds.iter().map(String::as_str).collect();
        orphans(&view.edges, &edge_kinds, gone)
    } else {
        BTreeSet::new()
    };
    let mut out = view.clone();
    out.nodes
        .retain(|n| !gone(&n.id) && !orphans.contains(n.id.as_str()));
    let kept: BTreeSet<String> = out.nodes.iter().map(|n| n.id.clone()).collect();
    out.edges.retain(|e| {
        !hidden.edge_kinds.contains(&e.kind)
            && kept.contains(&e.source)
            && e.target.as_ref().is_none_or(|t| kept.contains(t))
    });
    let edges: BTreeSet<String> = out.edges.iter().map(|e| e.id.clone()).collect();
    out.ports.retain(|p| kept.contains(&p.node_id));
    out.ports.iter_mut().for_each(|p| p.forwards.clear());
    out.edge_ports.retain(|b| edges.contains(&b.edge_id));
    for bus in &mut out.buses {
        bus.edges.retain(|e| edges.contains(e));
    }
    out.buses.retain(|b| !b.edges.is_empty());
    out
}

/// (#709) The nodes that had an edge and have no visible one left: every edge to a node for which `gone` holds or of a hidden
/// kind counts as hidden. A node that never had an edge is not among them; a self-loop of a visible kind keeps its node.
fn orphans<'a>(
    edges: &'a [arqlet_model::Edge],
    hidden_kinds: &BTreeSet<&str>,
    gone: impl Fn(&str) -> bool,
) -> BTreeSet<&'a str> {
    let mut had: BTreeSet<&str> = BTreeSet::new();
    let mut has: BTreeSet<&str> = BTreeSet::new();
    for edge in edges {
        let Some(target) = edge.target.as_deref() else {
            continue;
        };
        had.insert(edge.source.as_str());
        had.insert(target);
        if !hidden_kinds.contains(edge.kind.as_str()) && !gone(&edge.source) && !gone(target) {
            has.insert(edge.source.as_str());
            has.insert(target);
        }
    }
    had.difference(&has)
        .copied()
        .filter(|id| !gone(id))
        .collect()
}
