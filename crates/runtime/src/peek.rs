//! Provisional (peek): the `peek` operation. A look into a collapsed container without opening it: its contents laid out
//! on their own as a small scene (the containers inside it collapsed, at most `limit` direct children in the source
//! order), and for every child shown how many edges cross the container's border from its subtree, so that a host can
//! draw the look as a popover, a magnifier or a panel. Read only: the snapshot and the view are not changed, and the look
//! is not a step for `back`.
use arqlet_model::StableSort;
use arqlet_model::{Graph, LayoutOptions, LevelOfDetail, Rect, Snapshot};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// How many direct children a look shows unless the request says otherwise (`limit`), and at most.
const DEFAULT_LIMIT: usize = 50;
const MAX_LIMIT: usize = 500;

pub fn peek_response(v: &Value) -> Value {
    let result = serde_json::from_value::<Snapshot>(v["snapshot"].clone())
        .map_err(|e| e.to_string())
        .and_then(|snapshot| peek_on(&snapshot, v));
    match result {
        Ok(answer) => answer,
        Err(error) => json!({"ok": false, "error": error}),
    }
}

/// The look of the request `v` (`nodeId`, optional `limit`) on a snapshot the caller holds (a session's).
pub fn peek_on(snapshot: &Snapshot, v: &Value) -> Result<Value, String> {
    let id = v["nodeId"].as_str().ok_or("Missing nodeId")?;
    let limit = match v.get("limit") {
        None | Some(Value::Null) => DEFAULT_LIMIT,
        Some(l) => l
            .as_u64()
            .ok_or("Peek limit must be a whole number")?
            .clamp(1, MAX_LIMIT as u64) as usize,
    };
    let source = snapshot.source_graph.as_deref().unwrap_or(&snapshot.graph);
    let look = look_at(snapshot, &Index::new(source), id, limit, None)?;
    let external: BTreeMap<&str, Value> = look
        .external
        .into_iter()
        .map(|(child, (incoming, outgoing))| {
            (child, json!({"incoming": incoming, "outgoing": outgoing}))
        })
        .collect();
    Ok(json!({
        "ok": true,
        "nodeId": id,
        "children": look.children,
        "shown": look.shown,
        "omitted": look.children - look.shown,
        "external": external,
        "scene": look.scene,
    }))
}

struct Look<'a> {
    children: usize,
    shown: usize,
    external: BTreeMap<&'a str, (usize, usize)>,
    scene: arqlet_scene::Scene,
}

/// The source graph's tree and edges, indexed once (per `peek`, or per scene for its previews), so that a look reads only
/// the nodes and edges it takes and not the whole graph.
struct Index<'a> {
    source: &'a Graph,
    at: BTreeMap<&'a str, usize>,
    children: BTreeMap<&'a str, Vec<usize>>,
    /// By node id, the edges (indices) it is the source or the target of.
    edges: BTreeMap<&'a str, Vec<usize>>,
}

impl<'a> Index<'a> {
    fn new(source: &'a Graph) -> Self {
        let mut at = BTreeMap::new();
        let mut children: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (i, n) in source.nodes.iter().enumerate() {
            at.insert(n.id.as_str(), i);
            if let Some(p) = n.parent_id.as_deref() {
                children.entry(p).or_default().push(i);
            }
        }
        let mut edges: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (i, e) in source.edges.iter().enumerate() {
            edges.entry(e.source.as_str()).or_default().push(i);
            if let Some(t) = e.target.as_deref().filter(|t| *t != e.source) {
                edges.entry(t).or_default().push(i);
            }
        }
        Index {
            source,
            at,
            children,
            edges,
        }
    }

    fn children_of(&self, id: &str) -> &[usize] {
        self.children.get(id).map(Vec::as_slice).unwrap_or(&[])
    }
}

/// The look into container `id` showing at most `limit` direct children. With a `budget` (the previews of a scene) the look takes
/// at most that many nodes, the children shown first and then what is inside them breadth first, and counts no edges across
/// the border (`external` is empty); without one (`peek`) it takes every node inside the children shown.
fn look_at<'a>(
    snapshot: &'a Snapshot,
    index: &Index<'a>,
    id: &str,
    limit: usize,
    budget: Option<usize>,
) -> Result<Look<'a>, String> {
    let source = index.source;
    if !index.at.contains_key(id) {
        return Err(format!("Unknown node: {id}"));
    }
    let direct = index.children_of(id);
    if direct.is_empty() {
        return Err(format!("Not a container: {id}"));
    }
    let cap = budget.unwrap_or(usize::MAX);
    // The children shown (the first `limit` in the source order) and everything inside them, each with the child it is in.
    let shown: Vec<usize> = direct.iter().copied().take(limit.min(cap)).collect();
    let name = |i: usize| source.nodes[i].id.as_str();
    let mut top: BTreeMap<&str, &str> = BTreeMap::new();
    let mut taken: Vec<usize> = Vec::new();
    let mut queue = std::collections::VecDeque::new();
    for &c in &shown {
        top.insert(name(c), name(c));
        taken.push(c);
        queue.push_back((c, c));
    }
    'inside: while let Some((n, child)) = queue.pop_front() {
        for &k in index.children_of(name(n)) {
            if top.len() >= cap {
                break 'inside;
            }
            if top.insert(name(k), name(child)).is_none() {
                taken.push(k);
                queue.push_back((k, child));
            }
        }
    }
    taken.sort_unstable();
    // Everything inside the container (also below the children left out), to tell border edges from inner ones. Not needed
    // when the border edges are not counted.
    let mut inside: BTreeSet<&str> = BTreeSet::new();
    if budget.is_none() {
        let mut stack: Vec<usize> = direct.to_vec();
        while let Some(n) = stack.pop() {
            if inside.insert(name(n)) {
                stack.extend_from_slice(index.children_of(name(n)));
            }
        }
    }
    let nodes = taken
        .iter()
        .map(|&i| {
            let mut n = source.nodes[i].clone();
            if n.parent_id.as_deref() == Some(id) {
                n.parent_id = None;
            }
            n
        })
        .collect();
    let mut external: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    let mut edges = Vec::new();
    let touching: BTreeSet<usize> = taken
        .iter()
        .flat_map(|&i| index.edges.get(name(i)).into_iter().flatten().copied())
        .collect();
    for i in touching {
        let e = &source.edges[i];
        let Some(t) = e.target.as_deref() else {
            continue;
        };
        let (s_top, t_top) = (top.get(e.source.as_str()), top.get(t));
        match (s_top, t_top) {
            (Some(_), Some(_)) => edges.push(e.clone()),
            // An edge across the border: from outside the container (or from the container itself) to a child shown, or
            // the other way.
            (Some(&child), None) if !inside.contains(t) && budget.is_none() => {
                external.entry(child).or_default().1 += 1
            }
            (None, Some(&child)) if !inside.contains(e.source.as_str()) && budget.is_none() => {
                external.entry(child).or_default().0 += 1
            }
            _ => {}
        }
    }
    let kept: BTreeSet<&str> = top.keys().copied().collect();
    let edge_ids: BTreeSet<&str> = edges
        .iter()
        .map(|e: &arqlet_model::Edge| e.id.as_str())
        .collect();
    let within = |key: &String| kept.contains(key.as_str());
    // The container's own constraints are those of the look's root.
    let graph = Graph {
        default_direction: source
            .container_directions
            .get(id)
            .cloned()
            .unwrap_or_else(|| source.default_direction.clone()),
        container_directions: source
            .container_directions
            .iter()
            .filter(|(k, _)| within(k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        default_strategy: source
            .container_strategies
            .get(id)
            .cloned()
            .unwrap_or_else(|| source.default_strategy.clone()),
        container_strategies: source
            .container_strategies
            .iter()
            .filter(|(k, _)| within(k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        default_routing: source
            .container_routing
            .get(id)
            .cloned()
            .or_else(|| source.default_routing.clone()),
        container_routing: source
            .container_routing
            .iter()
            .filter(|(k, _)| within(k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        ports: source
            .ports
            .iter()
            .filter(|p| kept.contains(p.node_id.as_str()))
            .map(arqlet_model::Port::without_forwards)
            .collect(),
        edge_ports: source
            .edge_ports
            .iter()
            .filter(|p| edge_ids.contains(p.edge_id.as_str()))
            .cloned()
            .collect(),
        nodes,
        edges: edges.into(),
        buses: Vec::new(),
        // The memberships as declared: members outside the look are ignored and counted, as anywhere else.
        memberships: source.memberships.clone(),
    };
    // The view's options, with the containers inside collapsed and without what belongs to the view's own geometry.
    let mut options: LayoutOptions = snapshot.options.clone();
    options.level_of_detail = Some(LevelOfDetail {
        depth: Some(0),
        ..LevelOfDetail::default()
    });
    options.pins = Default::default();
    // The look's scene has no previews of its own (a collapsed container inside it stays a box).
    options.appearance.container_preview = None;
    options
        .container_sizing
        .retain(|k, _| kept.contains(k.as_str()));
    let count = kept.len();
    let look = crate::import_graph_with(graph, count, &options)?;
    let scene = crate::filter::scene_of(&look)?;
    Ok(Look {
        children: direct.len(),
        shown: shown.len(),
        external,
        scene,
    })
}

/// How many previews one scene gets at most (each is a layout of its own); the rest are counted in `Scene::previews_omitted`.
const MAX_PREVIEWS: usize = 64;
/// How many nodes one preview takes at most, the direct children shown included (`look_at`'s budget): a preview is a look
/// at the container's first children and a little of what is inside them, not at a subtree of any size.
const PREVIEW_NODES: usize = 128;
/// The margin inside a collapsed box, and the strip at its top that its label takes.
const MARGIN: f64 = 4.0;
const HEADER: f64 = 24.0;

/// The part of a collapsed box a preview takes (inside the margin, below the label strip), or none when it is under 8 in either
/// direction. `!(x >= 8.)` also refuses a NaN.
fn preview_area(b: &Rect) -> Option<Rect> {
    let area = Rect {
        x: b.x + MARGIN,
        y: b.y + HEADER,
        width: b.width - 2. * MARGIN,
        height: b.height - HEADER - MARGIN,
    };
    (area.width >= 8. && area.height >= 8.).then_some(area)
}

/// Provisional (#968): adds to `scene` the preview of each collapsed container that the view has children for, as `peek` lays
/// its contents out, scaled (never above 1) and centred into the container's box inside the margin and below the label. The
/// containers and their children are those of the source graph without what the view hides (`hidden`), the same snapshot as
/// the scene, so the preview is of the scene's revision. Every collapsed box without a preview is counted in `previews_omitted`:
/// one beyond `MAX_PREVIEWS`, one too small, one that is not a container of the source graph (a lens container, a derived
/// group) and one whose look failed. The cost of a scene is bounded by `MAX_PREVIEWS` looks of at most `PREVIEW_NODES` nodes
/// each, besides one pass over the graph for the index (and the filter, when something is hidden).
pub fn add_previews(snapshot: &Snapshot, scene: &mut arqlet_scene::Scene) -> Result<(), String> {
    let Some(limit) = snapshot.options.appearance.container_preview else {
        return Ok(());
    };
    let limit = limit.clamp(1, MAX_LIMIT);
    let source = snapshot.source_graph.as_deref().unwrap_or(&snapshot.graph);
    let hidden = &snapshot.options.hidden;
    let filtered;
    let source = if hidden.is_empty() {
        source
    } else {
        filtered = crate::filter::without_hidden(source, hidden);
        &filtered
    };
    let mut ids: Vec<(String, Rect)> = scene
        .nodes
        .iter()
        .filter(|n| n.collapsed)
        .map(|n| (n.node.id.clone(), n.bounds.clone()))
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    ids.stable_sort_by(|a, b| a.0.cmp(&b.0));
    let index = Index::new(source);
    let mut previews = Vec::new();
    let mut omitted = 0;
    for (id, b) in ids {
        let area = preview_area(&b);
        if previews.len() >= MAX_PREVIEWS || area.is_none() || index.children_of(&id).is_empty() {
            omitted += 1;
            continue;
        }
        let area = area.unwrap();
        let Ok(look) = look_at(snapshot, &index, &id, limit, Some(PREVIEW_NODES)) else {
            omitted += 1;
            continue;
        };
        // The extent of what is drawn (not the scene's bounds, which include the origin and a margin).
        let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        let mut grow = |x: f64, y: f64| {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        };
        for n in &look.scene.nodes {
            grow(n.bounds.x, n.bounds.y);
            grow(n.bounds.x + n.bounds.width, n.bounds.y + n.bounds.height);
        }
        for p in look.scene.routes.iter().flat_map(|r| &r.points) {
            grow(p.x, p.y);
        }
        let (w, h) = (x1 - x0, y1 - y0);
        if !(w >= 0. && h >= 0.) {
            omitted += 1;
            continue;
        }
        let scale = (area.width / w).min(area.height / h).min(1.);
        let ox = area.x + (area.width - w * scale) / 2.;
        let oy = area.y + (area.height - h * scale) / 2.;
        let at = |x: f64, y: f64| (ox + (x - x0) * scale, oy + (y - y0) * scale);
        let nodes = look
            .scene
            .nodes
            .iter()
            .map(|n| {
                let (x, y) = at(n.bounds.x, n.bounds.y);
                arqlet_scene::ScenePreviewNode {
                    id: n.node.id.clone(),
                    label: n.node.label.clone(),
                    bounds: Rect {
                        x,
                        y,
                        width: n.bounds.width * scale,
                        height: n.bounds.height * scale,
                    },
                    container: n.container,
                    collapsed: n.collapsed,
                }
            })
            .collect();
        let routes = look
            .scene
            .routes
            .iter()
            .map(|r| arqlet_scene::ScenePreviewRoute {
                id: r.id.clone(),
                source: r.source.clone(),
                target: r.target.clone(),
                points: r
                    .points
                    .iter()
                    .map(|p| {
                        let (x, y) = at(p.x, p.y);
                        arqlet_model::Point { x, y }
                    })
                    .collect(),
            })
            .collect();
        previews.push(arqlet_scene::ScenePreview {
            node_id: id,
            revision: scene.revision,
            bounds: area,
            scale,
            children: look.children,
            shown: look.shown,
            omitted: look.children - look.shown,
            nodes,
            routes,
        });
    }
    scene.previews = previews;
    scene.previews_omitted = omitted;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(width: f64, height: f64) -> Rect {
        Rect {
            x: 10.,
            y: 20.,
            width,
            height,
        }
    }

    #[test]
    fn a_box_too_small_or_not_a_number_has_no_area() {
        // 180 by 54 is the layout's smallest collapsed box: 172 by 26 inside the margin and the label strip.
        let a = preview_area(&rect(180., 54.)).unwrap();
        assert_eq!((a.x, a.y, a.width, a.height), (14., 44., 172., 26.));
        assert!(preview_area(&rect(15., 54.)).is_none());
        assert!(preview_area(&rect(180., 35.)).is_none());
        assert!(preview_area(&rect(f64::NAN, 54.)).is_none());
        assert!(preview_area(&rect(180., f64::NAN)).is_none());
    }
}
