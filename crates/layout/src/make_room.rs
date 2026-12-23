//! Provisional (#828): a toggle that makes room. When collapsed containers open, the drawing before is kept and only what is in the
//! way moves; no lifted edges are needed, and a view of any size is carried (the local toggle of ADR 0037 is for large views).
//!
//! The rule, in the frames of the boxes (a box is placed in its parent's frame, so a box that moves takes its content along):
//!
//! 1. Each opened container (a leaf before) is laid out as an area of its own (`compute` on its subtree, the container as root).
//!    It keeps its top-left corner and takes the size of that layout; its children are those of the area.
//! 2. In the frame of its parent the opened container is the grown box. A sibling whose area overlaps it moves right or down,
//!    whichever clears it with the smaller shift, until it is `gap` (`nodeSpacing`, 24) from it. A box that a moved box now
//!    comes within `CLEAR` of, and that lies on the far side of it, moves the same way (a ripple along the one direction).
//!    A box that does not overlap the grown area and is not reached by a ripple keeps its place exactly.
//! 3. The parent grows to the right and down to keep the margins it had around its children (it never shrinks), and is the
//!    grown box in its own parent's frame: the same rule, up to the top.
//! 4. Routes: a route whose ends moved together inside one moved body is shifted with it; a route none of whose ends moved and
//!    that no moved or grown box lies on stays as it was; every other route (new edges, ends that moved apart, ports that
//!    shifted, a box now on the way) is routed again around the kept ones by the channel router's local transaction.
//!
//! The two directions of a ripple (right and down) can meet at the corner of the grown box; the push does not look for that and
//! the gates below catch it (the view is then laid out whole). A smarter push is not built.
//!
//! Where the rule does not hold (the result has a node hit, an overlap, a missing route or a geometry issue that the drawing
//! before did not have), the function declines and the caller lays the view out whole.
use crate::{absolute_all, ports};
use arqlet_model::StableSort;
use arqlet_model::{Graph, LayoutOptions, Point, Rect, Route, Snapshot};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// The clearance within which a box that is reached by a moved one moves on (the hug margin of the router).
const CLEAR: f64 = 12.;

/// The drawing before (`prev`) continued on the view `graph`, in which the containers `opened` (leaves in `prev`) are open.
/// `Err` is the reason it was declined.
///
/// Provisional (#916): bus lines (`Bus::taps`) are made room around as nodes: both views are turned into the graph the layout
/// sees (the bar of a bus line a node of shape `busLine` with its taps as edges, `bus_line::expand`), the rule below runs on
/// them, and the bars and taps are drawn again from the places of the result (`bus_line::collapse_snapshot`). A box of the
/// drawing before keeps its place by id exactly as without buses; only the bars and the taps follow it.
pub fn make_room(
    graph: &Graph,
    prev: &Snapshot,
    opened: &[String],
    options: &LayoutOptions,
) -> Result<Snapshot, String> {
    if !crate::bus_line::has_tap_buses(prev) && !graph.buses.iter().any(|b| !b.taps.is_empty()) {
        return make_room_on(graph, prev, opened, options);
    }
    let mut before = prev.clone();
    crate::bus_line::expand_snapshot(&mut before);
    let expanded = crate::bus_line::expand(graph)
        .ok_or("Local toggle declined: make room: the bus lines of the new view could not be turned into nodes")?;
    let mut laid = make_room_on(&expanded, &before, opened, options)?;
    crate::bus_line::collapse_snapshot(&mut laid);
    Ok(laid)
}

/// What stops the drawing before from being continued, by name: the pinned nodes, the buses of shared routes with the nodes at the
/// ends of their edges, the edges drawn straight, the nodes of the hubs. Empty when nothing does.
fn blockers(graph: &Graph, prev: &Snapshot, options: &LayoutOptions) -> Vec<String> {
    let mut why: Vec<String> = Vec::new();
    if !options.pins.is_empty() {
        let ids: Vec<&str> = options.pins.keys().map(String::as_str).collect();
        why.push(format!("pinned: {}", ids.join(", ")));
    }
    let mut buses: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for g in [&prev.graph, graph] {
        for bus in g.buses.iter() {
            let ends = buses.entry(bus.id.as_str()).or_default();
            for e in g.edges.iter().filter(|e| bus.edges.contains(&e.id)) {
                ends.insert(e.source.as_str());
                ends.extend(e.target.as_deref());
            }
            ends.extend(bus.taps.iter().map(|t| t.node.as_str()));
        }
    }
    for (bus, ends) in &buses {
        let ends: Vec<&str> = ends.iter().copied().collect();
        why.push(format!("bus {bus} of shared routes: {}", ends.join(", ")));
    }
    if options.bundling != arqlet_model::Bundling::None {
        why.push("bundled edges (options.bundling)".into());
    }
    if !graph.memberships.is_empty() {
        why.push("memberships".into());
    }
    let mut hubs: BTreeSet<&str> = prev.hub_refs.iter().map(|h| h.node.as_str()).collect();
    if options.hub_refs.is_some() {
        hubs.insert("(options.hubRefs)");
    }
    if !hubs.is_empty() {
        why.push(format!(
            "hub edges at: {}",
            hubs.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    if !prev.straight_edges.is_empty() {
        why.push(format!(
            "straight edges: {}",
            prev.straight_edges.join(", ")
        ));
    }
    if options.fixed_blocks {
        why.push("fixed blocks (options.fixedBlocks)".into());
    }
    if options.separate_containers {
        why.push("separate containers (options.separateContainers)".into());
    }
    why
}

fn make_room_on(
    graph: &Graph,
    prev: &Snapshot,
    opened: &[String],
    options: &LayoutOptions,
) -> Result<Snapshot, String> {
    let decline = |why: &str| Err(format!("Local toggle declined: make room: {why}"));
    let why = blockers(graph, prev, options);
    if !why.is_empty() {
        return decline(&format!(
            "the drawing cannot be continued around {}",
            why.join("; ")
        ));
    }
    let parent_of = |g: &Graph| -> BTreeMap<String, Option<String>> {
        g.nodes
            .iter()
            .map(|n| (n.id.clone(), n.parent_id.clone()))
            .collect()
    };
    let (old_parent, parent) = (parent_of(&prev.graph), parent_of(graph));
    // A rest (`+N more`) goes when its last child is shown; every other box of the drawing before stays.
    let rest_gone = |id: &String| id.starts_with(crate::communities::REST_PREFIX);
    if old_parent
        .keys()
        .any(|id| !parent.contains_key(id) && !rest_gone(id))
    {
        return decline("a box of the drawing before is gone");
    }
    // The opened containers: leaves before, containers now. Every other new box lies under one of them.
    let mut roots: Vec<String> = Vec::new();
    for id in opened {
        let was_leaf = old_parent.contains_key(id)
            && !old_parent
                .values()
                .any(|p| p.as_deref() == Some(id.as_str()));
        let is_container = parent.values().any(|p| p.as_deref() == Some(id.as_str()));
        if was_leaf && is_container && !roots.contains(id) {
            roots.push(id.clone());
        }
    }
    roots.stable_sort();
    // Provisional (#918): the containers that were open and gain children (`reveal` of a node in a container shown in part, the
    // next page): their old children keep their places, the new ones are placed below them, the container grows.
    let kids_of = |m: &BTreeMap<String, Option<String>>, id: &String| -> BTreeSet<String> {
        m.iter()
            .filter(|(_, p)| p.as_ref() == Some(id))
            .map(|(k, _)| k.clone())
            .collect()
    };
    let mut grows: Vec<String> = Vec::new();
    for id in old_parent.keys().filter(|id| parent.contains_key(*id)) {
        if roots.contains(id) {
            continue;
        }
        let (was, now) = (kids_of(&old_parent, id), kids_of(&parent, id));
        if was == now {
            continue;
        }
        let only_rest_gone = was.difference(&now).all(rest_gone);
        // A container that showed nothing but its rest has no old child to place the new ones beside.
        let keeps_a_child = was.intersection(&now).next().is_some();
        if keeps_a_child && only_rest_gone && now.difference(&was).next().is_some() {
            grows.push(id.clone());
        } else {
            return decline("a container that was open changed its children");
        }
    }
    // Inner containers first: a container's pass must not place again what an inner container's pass placed.
    let depth = |id: &String| {
        let mut n = 0;
        let mut at = parent.get(id).and_then(|p| p.as_ref());
        while let Some(a) = at {
            n += 1;
            at = parent.get(a).and_then(|p| p.as_ref());
        }
        n
    };
    grows.stable_sort_by(|a, b| depth(b).cmp(&depth(a)).then(a.cmp(b)));
    if roots.is_empty() && grows.is_empty() {
        return decline("nothing opened");
    }
    let in_root = |id: &String| -> Option<&String> {
        roots
            .iter()
            .chain(grows.iter())
            .find(|r| climbs(&parent, id, r))
    };
    for id in parent.keys() {
        if !old_parent.contains_key(id) && in_root(id).is_none() {
            return decline("a new box outside the opened containers");
        }
    }

    // 1. The opened containers as areas of their own.
    let mut boxes: BTreeMap<String, Rect> = prev.boxes.clone();
    let mut sub_options = options.clone();
    sub_options.local_toggle = false;
    sub_options.local_toggle_auto = false;
    sub_options.local_toggle_widen = false;
    sub_options.continue_toggle = false;
    let mut area_orientations = prev.area_orientations.clone();
    let mut area_strategies = prev.area_strategies.clone();
    // Provisional (#917): the routes of each area layout, by edge, with the root's top-left corner in that layout. An edge inside
    // an opened container is drawn there already; it is taken over (4.) where its ends are still on the ports the view gives them,
    // instead of being routed again around everything.
    let mut area_routes: BTreeMap<String, (String, Point, Route)> = BTreeMap::new();
    // The areas whose layout draws other than orthogonal routes (a strategy that places by forces or by compass).
    let mut free_form: BTreeSet<String> = BTreeSet::new();
    let area_graph = |root: &String, members: &BTreeSet<&str>| -> Graph {
        let mut sub = graph.shell();
        sub.nodes = graph
            .nodes
            .iter()
            .filter(|n| members.contains(n.id.as_str()))
            .cloned()
            .map(|mut n| {
                if n.id == *root {
                    n.parent_id = None;
                }
                n
            })
            .collect::<Vec<_>>()
            .into();
        sub.edges = graph
            .edges
            .iter()
            .filter(|e| {
                e.source != *root
                    && e.target.as_deref() != Some(root.as_str())
                    && members.contains(e.source.as_str())
                    && e.target.as_deref().is_some_and(|t| members.contains(t))
            })
            .cloned()
            .collect::<Vec<_>>()
            .into();
        sub.ports = graph
            .ports
            .iter()
            .filter(|p| members.contains(p.node_id.as_str()))
            .cloned()
            .collect();
        sub.edge_ports = graph
            .edge_ports
            .iter()
            .filter(|p| sub.edges.iter().any(|e| e.id == p.edge_id))
            .cloned()
            .collect();
        sub
    };
    for root in &roots {
        let members: BTreeSet<&str> = graph
            .nodes
            .iter()
            .filter(|n| in_root(&n.id) == Some(root))
            .map(|n| n.id.as_str())
            .collect();
        let sub = area_graph(root, &members);
        let laid = crate::compute(&sub, None, &BTreeSet::new(), &sub_options)
            .map_err(|e| format!("Local toggle declined: make room: area of {root}: {e}"))?;
        let at = boxes[root].clone();
        let size = laid
            .boxes
            .get(root)
            .ok_or("Local toggle declined: make room: area without its container")?;
        for id in &members {
            if *id != root.as_str() {
                if let Some(b) = laid.boxes.get(*id).or_else(|| laid.bus_boxes.get(*id)) {
                    boxes.insert((*id).to_string(), b.clone());
                }
            }
        }
        boxes.insert(
            root.clone(),
            Rect {
                x: at.x,
                y: at.y,
                width: size.width,
                height: size.height,
            },
        );
        if laid.area_strategies.get(root).is_some_and(|s| {
            matches!(
                s,
                arqlet_model::LayoutStrategy::Radial
                    | arqlet_model::LayoutStrategy::Organic
                    | arqlet_model::LayoutStrategy::Octilinear
            )
        }) {
            free_form.insert(root.clone());
        }
        area_orientations.extend(laid.area_orientations.clone());
        area_strategies.extend(laid.area_strategies.clone());
        let origin = Point {
            x: size.x,
            y: size.y,
        };
        // A bus line's taps are the routes of the layout that sees it as a node (`make_room` runs on that graph).
        let mut drawn = laid.clone();
        if crate::bus_line::has_tap_buses(&drawn) {
            crate::bus_line::expand_snapshot(&mut drawn);
        }
        for r in &drawn.routes {
            area_routes.insert(r.id.clone(), (root.clone(), origin.clone(), r.clone()));
        }
    }
    // The containers that gain children: the new boxes take their sizes (and the frames of their own content) from an area
    // of the container laid out as a whole; the new children of the container itself are placed in rows below the old
    // children, which keep their places.
    let mut placed: BTreeSet<String> = BTreeSet::new();
    for c in &grows {
        let members: BTreeSet<&str> = graph
            .nodes
            .iter()
            .filter(|n| climbs(&parent, &n.id, c))
            .map(|n| n.id.as_str())
            .collect();
        let sub = area_graph(c, &members);
        let laid = crate::compute(&sub, None, &BTreeSet::new(), &sub_options)
            .map_err(|e| format!("Local toggle declined: make room: area of {c}: {e}"))?;
        let mut fresh: Vec<&String> = Vec::new();
        for id in &members {
            if old_parent.contains_key(*id)
                || placed.contains(*id)
                || *id == c.as_str()
                || roots.iter().any(|r| climbs(&parent, id, r))
            {
                continue;
            }
            if let Some(b) = laid.boxes.get(*id).or_else(|| laid.bus_boxes.get(*id)) {
                boxes.insert((*id).to_string(), b.clone());
            }
            placed.insert((*id).to_string());
            if parent[*id].as_ref() == Some(c) {
                fresh.push(&parent.get_key_value(*id).expect("a member").0);
            }
        }
        let gap = options.node_spacing.unwrap_or(24.);
        let old_kids: Vec<&Rect> = old_parent
            .iter()
            .filter(|(id, q)| q.as_ref() == Some(c) && parent.contains_key(*id))
            .map(|(id, _)| &prev.boxes[id])
            .collect();
        let left = old_kids.iter().map(|r| r.x).fold(f64::MAX, f64::min);
        let right = old_kids.iter().map(|r| r.x + r.width).fold(0., f64::max);
        let bottom = old_kids.iter().map(|r| r.y + r.height).fold(0., f64::max);
        let (mut x, mut y, mut row_h) = (left, bottom + gap, 0f64);
        let wrap = right.max(left + 480.);
        for id in fresh {
            let b = boxes.get_mut(id).expect("a placed box");
            if x > left && x + b.width > wrap {
                x = left;
                y += row_h + gap;
                row_h = 0.;
            }
            b.x = x;
            b.y = y;
            x += b.width + gap;
            row_h = row_h.max(b.height);
        }
        area_orientations.extend(laid.area_orientations.clone());
        area_strategies.extend(laid.area_strategies.clone());
    }
    if parent.keys().any(|id| !boxes.contains_key(id)) {
        let lost: Vec<&str> = parent
            .keys()
            .filter(|id| !boxes.contains_key(*id))
            .map(String::as_str)
            .collect();
        return decline(&format!("no place for {}", lost.join(", ")));
    }

    // 2. and 3. Make room, level by level up to the top.
    let gap = options.node_spacing.unwrap_or(24.);
    let children_of = |p: Option<&String>| -> Vec<String> {
        parent
            .iter()
            .filter(|(_, q)| q.as_ref() == p)
            .map(|(id, _)| id.clone())
            .collect()
    };
    let mut grown: BTreeSet<String> = roots.iter().cloned().collect();
    // The parent keeps the margins it had at the right and below its children (it never shrinks); true where it grew.
    let fit = |p: &String, boxes: &mut BTreeMap<String, Rect>| -> bool {
        let before = &prev.boxes[p];
        let old_kids: Vec<&Rect> = old_parent
            .iter()
            .filter(|(_, q)| q.as_deref() == Some(p.as_str()))
            .map(|(id, _)| &prev.boxes[id])
            .collect();
        let pad_r = before.width - old_kids.iter().map(|r| r.x + r.width).fold(0., f64::max);
        let pad_b = before.height - old_kids.iter().map(|r| r.y + r.height).fold(0., f64::max);
        let kids = children_of(Some(p));
        let need_w = kids
            .iter()
            .map(|k| boxes[k].x + boxes[k].width)
            .fold(0., f64::max)
            + pad_r;
        let need_h = kids
            .iter()
            .map(|k| boxes[k].y + boxes[k].height)
            .fold(0., f64::max)
            + pad_b;
        let rect = boxes.get_mut(p).expect("a box of the parent");
        let (w, h) = (rect.width.max(need_w), rect.height.max(need_h));
        let grew = w > rect.width || h > rect.height;
        rect.width = w;
        rect.height = h;
        grew
    };
    for c in &grows {
        if fit(c, &mut boxes) {
            grown.insert(c.clone());
        }
    }
    for root in roots.iter().chain(grows.iter()) {
        let mut at = root.clone();
        loop {
            let up = parent[&at].clone();
            let siblings = children_of(up.as_ref());
            push_level(&siblings, &mut boxes, &at, gap)?;
            let Some(p) = up else {
                break;
            };
            if fit(&p, &mut boxes) {
                grown.insert(p.clone());
            }
            if !grown.contains(&p) {
                break;
            }
            at = p;
        }
    }
    for id in old_parent.keys().filter(|id| !parent.contains_key(*id)) {
        boxes.remove(id);
    }

    // 4. The drawing: the boxes, the routes that stay, the routes that are made again.
    let mut base = prev.clone();
    base.graph = graph.clone();
    base.options = options.clone();
    base.placement_boxes.clear();
    base.placement_plans.clear();
    base.layered_plans.clear();
    base.held_groups.clear();
    base.holding = None;
    base.gesture = None;
    base.partial = None;
    base.structure = None;
    base.separate_cache = None;
    base.compact_whole = None;
    base.compact_delta = None;
    base.source_digest = None;
    base.area_orientations = area_orientations;
    base.area_strategies = area_strategies;
    let old_abs = absolute_all(&prev.graph, &prev.boxes);
    let new_abs = absolute_all(graph, &boxes);
    // The displacement of every box that was there, and the top of each body that moved or grew.
    let shift = |id: &str| -> Option<(f64, f64)> {
        let (o, n) = (old_abs.get(id)?, &new_abs[id]);
        Some((n.x - o.x, n.y - o.y))
    };
    let moved = |id: &str| shift(id).is_some_and(|d| d.0.abs() > 1e-9 || d.1.abs() > 1e-9);
    let body = |id: &str| -> Option<String> {
        // The highest ancestor (or the box) that moved: the body the box moves with.
        let mut top = None;
        let mut at = Some(id.to_string());
        while let Some(a) = at {
            if moved(&a) {
                top = Some(a.clone());
            }
            at = parent[&a].clone();
        }
        top
    };
    let inside = |id: &str, top: &str| -> bool {
        let mut at = Some(id.to_string());
        while let Some(a) = at {
            if a == top {
                return true;
            }
            at = parent[&a].clone();
        }
        false
    };
    let resized: BTreeSet<&String> = grown.iter().collect();
    // The boxes a route may not run over unless an end is inside them: the tops of the moved bodies, the grown boxes.
    let tops: BTreeSet<String> = parent
        .keys()
        .filter(|id| old_parent.contains_key(*id))
        .filter(|id| moved(id) && parent[*id].as_ref().is_none_or(|p| body(p).is_none()))
        .cloned()
        .chain(grown.iter().cloned())
        .collect();
    let mut kept_routes: BTreeMap<String, Route> = BTreeMap::new();
    let mut changed: BTreeSet<String> = BTreeSet::new();
    // The routes taken over from an area layout.
    let mut taken: BTreeSet<String> = BTreeSet::new();
    let before_ports = {
        let mut b = base.boxes.clone();
        for id in parent.keys() {
            b.entry(id.clone()).or_insert_with(|| boxes[id].clone());
        }
        b
    };
    let port_context = ports::PortContext::new(graph)
        .with_flow_sides(options.layered_construction)
        .with_names(options)
        .with_loop_space(options.loop_space)
        .with_grid_cells(&base.organic_grids);
    let resolve = |b: &BTreeMap<String, Rect>| -> BTreeMap<(String, String), Point> {
        port_context
            .resolve_with(
                b,
                options.port_placement,
                options.min_port_spacing,
                &options.rows_in_use(),
                options.row_port_order,
            )
            .into_iter()
            .map(|p| ((p.edge_id, p.endpoint), p.position))
            .collect()
    };
    let (ports_before, ports_after) = (resolve(&before_ports), resolve(&boxes));
    let old_routes: BTreeMap<&str, &Route> =
        prev.routes.iter().map(|r| (r.id.as_str(), r)).collect();
    let old_edges: BTreeMap<&str, (&str, Option<&str>)> = prev
        .graph
        .edges
        .iter()
        .map(|e| (e.id.as_str(), (e.source.as_str(), e.target.as_deref())))
        .collect();
    let bars: BTreeSet<&str> = graph
        .nodes
        .iter()
        .filter(|n| n.shape == arqlet_model::NodeShape::BusLine)
        .map(|n| n.id.as_str())
        .collect();
    for e in graph.edges.iter().filter(|e| e.target.is_some()) {
        let target = e.target.as_deref().unwrap_or_default();
        let same = old_edges.get(e.id.as_str()) == Some(&(e.source.as_str(), Some(target)));
        let old = old_routes.get(e.id.as_str()).filter(|_| same);
        let fresh = old_abs.contains_key(&e.source) && old_abs.contains_key(target);
        let target_id = target.to_string();
        let route = (|| {
            let route = (*old?).clone();
            if !crate::is_orthogonal(&route) {
                return None;
            }
            if !fresh || resized.contains(&e.source) || resized.contains(&target_id) {
                return None;
            }
            // The ports of the two ends are where the move puts them.
            for (endpoint, node) in [("source", &e.source), ("target", &target_id)] {
                let key = (e.id.clone(), endpoint.to_string());
                let (a, b) = (ports_before.get(&key)?, ports_after.get(&key)?);
                let d = shift(node)?;
                if (b.x - a.x - d.0).abs() > 1e-6 || (b.y - a.y - d.1).abs() > 1e-6 {
                    return None;
                }
            }
            let (ds, dt) = (shift(&e.source)?, shift(target)?);
            let mut route = route;
            if ds.0.abs() > 1e-9 || ds.1.abs() > 1e-9 || dt.0.abs() > 1e-9 || dt.1.abs() > 1e-9 {
                // Moved: with one body only, and then the route goes with it.
                let top = body(&e.source)?;
                if body(target).as_deref() != Some(top.as_str()) {
                    return None;
                }
                for p in route.points.iter_mut() {
                    p.x += ds.0;
                    p.y += ds.1;
                }
            }
            for top in &tops {
                let rect = &new_abs[top];
                if arqlet_routing::hits(&route, rect)
                    && !inside(&e.source, top)
                    && !inside(target, top)
                {
                    return None;
                }
            }
            Some(route)
        })();
        // An edge inside an opened container: its route of the area layout, moved with the area, when it ends on the ports the
        // view gives its nodes and no moved or grown box lies on it (the same gates as for a route of the drawing before).
        let area = if route.is_some() {
            None
        } else {
            (|| {
                let (root, origin, area) = area_routes.get(&e.id)?;
                let (at, from) = (new_abs.get(root)?, origin);
                let (dx, dy) = (at.x - from.x, at.y - from.y);
                let mut route = area.clone();
                // The old path took over only orthogonal routes: so does this one, unless the area's layout is not drawn so.
                if !free_form.contains(root) && !crate::is_orthogonal(&route) {
                    return None;
                }
                for p in route.points.iter_mut() {
                    p.x += dx;
                    p.y += dy;
                }
                let (first, last) = (route.points.first()?, route.points.last()?);
                for (end, endpoint) in [(first, "source"), (last, "target")] {
                    // The end at a bus bar is drawn again from the bar (`collapse_snapshot`), whatever port the box gives it.
                    let node = if endpoint == "source" {
                        &e.source
                    } else {
                        &target_id
                    };
                    if bars.contains(node.as_str()) {
                        continue;
                    }
                    let port = ports_after.get(&(e.id.clone(), endpoint.to_string()))?;
                    if (end.x - port.x).abs() > 1e-6 || (end.y - port.y).abs() > 1e-6 {
                        return None;
                    }
                }
                for top in &tops {
                    if arqlet_routing::hits(&route, &new_abs[top])
                        && !inside(&e.source, top)
                        && !inside(target, top)
                    {
                        return None;
                    }
                }
                Some(route)
            })()
        };
        if area.is_some() {
            taken.insert(e.id.clone());
        }
        match route.or(area) {
            Some(r) => {
                kept_routes.insert(e.id.clone(), r);
            }
            None => {
                changed.insert(e.id.clone());
            }
        }
    }
    // Every drawn edge has a route to start from; those to be made again start from a stroke between the centres.
    let centre = |id: &str| {
        let r = &new_abs[id];
        Point {
            x: r.x + r.width / 2.,
            y: r.y + r.height / 2.,
        }
    };
    base.boxes = boxes.clone();
    let mut search = arqlet_routing::channel::SearchCounters::default();
    let candidate = loop {
        base.routes = graph
            .edges
            .iter()
            .filter(|e| e.target.is_some())
            .map(|e| {
                kept_routes.get(&e.id).cloned().unwrap_or_else(|| Route {
                    id: e.id.clone(),
                    points: vec![
                        centre(&e.source),
                        centre(e.target.as_deref().unwrap_or_default()),
                    ],
                    weight: 1,
                    bundle_of: None,
                })
            })
            .collect();
        let candidate = if options.routing_engine == arqlet_model::RoutingEngine::Channel {
            room_routes(
                &base,
                &boxes,
                &mut changed,
                &issue_keys(&prev.geometry_issues),
                &mut search,
                &port_context,
            )
        } else {
            legacy_routes(&base, &boxes, &mut changed, &mut search, &port_context)
        }
        .ok_or("Local toggle declined: make room: the routes could not be placed")?;
        taken.retain(|id| !changed.contains(id));
        if taken.is_empty() {
            break candidate;
        }
        // A route made again may run on a line a taken-over route is on: that one is made again too (none of the gates below
        // measures a shared line).
        let drawing = crate::published_drawing(&candidate);
        let clash: Vec<String> = changed
            .iter()
            .filter_map(|id| arqlet_scene::metrics::route_conflicts(&drawing, id).ok())
            .flat_map(|c| c.shared_lines)
            .filter(|id| taken.contains(id))
            .collect();
        if clash.is_empty() {
            break candidate;
        }
        for id in clash {
            taken.remove(&id);
            kept_routes.remove(&id);
            changed.insert(id);
        }
    };
    // The routes made again are given their tracks one by one, around the others: where two share a line, a made-again route
    // moves an inner segment aside (by whole tracks). A pair that cannot be separated stays (as before).
    let mut candidate = candidate;
    nudge_shared(&mut candidate, &changed);
    // The gates, item by item (not by count: a new hit can hide behind a vanished one): nothing the drawing before did not
    // have, by route, by pair of boxes and by geometry issue.
    let new_hits = introduced(&hit_routes(prev), &hit_routes(&candidate));
    if !new_hits.is_empty() {
        return decline(&format!("a route runs over a box ({new_hits:?})"));
    }
    let new_overlaps = introduced(
        &overlap_pairs(&prev.graph, &prev.boxes),
        &overlap_pairs(graph, &candidate.boxes),
    );
    if !new_overlaps.is_empty() {
        return decline(&format!("boxes overlap ({new_overlaps:?})"));
    }
    let new_issues = introduced(
        &issue_keys(&prev.geometry_issues),
        &issue_keys(&candidate.geometry_issues),
    );
    if !new_issues.is_empty() {
        return decline(&format!("geometry issues ({new_issues:?})"));
    }
    if candidate.routes.len() != graph.edges.iter().filter(|e| e.target.is_some()).count() {
        return decline("a route is missing");
    }
    let mut candidate = candidate;
    let n_moved = parent
        .keys()
        .filter(|id| old_parent.contains_key(*id) && moved(id))
        .count();
    candidate.layout_diagnostics.push(format!(
        "Local toggle: made room, {n_moved} of {} boxes moved, {} routes made again",
        old_parent.len(),
        changed.len()
    ));
    Ok(candidate)
}

/// Provisional (#918): the made-again routes of `candidate` that run on one line with another route move an inner segment aside,
/// by whole tracks, nearest first. The ends stay at their ports; a move is taken when the route keeps its directions, runs over no
/// box and shares a line with fewer routes than before and with none it did not share one with.
fn nudge_shared(candidate: &mut Snapshot, changed: &BTreeSet<String>) {
    const EPS: f64 = 1e-6;
    let params = crate::routing_params(&candidate.options);
    let rects = absolute_all(&candidate.graph, &candidate.boxes);
    let counter = arqlet_routing::NodeHitCounter::new(&candidate.graph, &rects, params);
    let track = candidate.options.track_spacing.max(1.);
    let span = |a0: f64, a1: f64, b0: f64, b1: f64| {
        a0.max(a1).min(b0.max(b1)) - a0.min(a1).max(b0.min(b1)) > EPS
    };
    let overlap = |a: &[Point], b: &[Point]| -> bool {
        a.windows(2).any(|w| {
            b.windows(2).any(|v| {
                let horizontal = (w[0].y - w[1].y).abs() <= EPS
                    && (v[0].y - v[1].y).abs() <= EPS
                    && (w[0].y - v[0].y).abs() <= EPS
                    && span(w[0].x, w[1].x, v[0].x, v[1].x);
                let vertical = (w[0].x - w[1].x).abs() <= EPS
                    && (v[0].x - v[1].x).abs() <= EPS
                    && (w[0].x - v[0].x).abs() <= EPS
                    && span(w[0].y, w[1].y, v[0].y, v[1].y);
                horizontal || vertical
            })
        })
    };
    // The bounds of each route: only routes whose bounds meet are compared (a made-again route is one of thousands in a big view).
    let bounds_of = |r: &Route| -> [f64; 4] {
        r.points.iter().fold(
            [
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ],
            |b, p| [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)],
        )
    };
    let mut bounds: Vec<[f64; 4]> = candidate.routes.iter().map(bounds_of).collect();
    // A grid over the bounds of the routes: a route is compared only with the routes in the cells its bounds cover (a route that
    // covers many cells is always compared). A route that moved is entered again; the old entries are harmless (bounds are checked).
    const CELL: f64 = 512.;
    const MANY: i64 = 64;
    let cells = |b: &[f64; 4]| -> Option<Vec<(i64, i64)>> {
        let (x0, x1) = ((b[0] / CELL).floor() as i64, (b[2] / CELL).floor() as i64);
        let (y0, y1) = ((b[1] / CELL).floor() as i64, (b[3] / CELL).floor() as i64);
        if (x1 - x0 + 1) * (y1 - y0 + 1) > MANY {
            return None;
        }
        Some(
            (x0..=x1)
                .flat_map(|x| (y0..=y1).map(move |y| (x, y)))
                .collect(),
        )
    };
    let mut grid: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
    let mut wide: Vec<usize> = Vec::new();
    for (i, b) in bounds.iter().enumerate() {
        match cells(b) {
            Some(cs) => cs
                .into_iter()
                .for_each(|c| grid.entry(c).or_default().push(i)),
            None => wide.push(i),
        }
    }
    let near = |grid: &BTreeMap<(i64, i64), Vec<usize>>,
                wide: &[usize],
                bounds: &[[f64; 4]],
                i: usize,
                b: &[f64; 4]|
     -> BTreeSet<usize> {
        let mut found: BTreeSet<usize> = wide.iter().copied().collect();
        match cells(b) {
            Some(cs) => {
                for c in cs {
                    found.extend(grid.get(&c).into_iter().flatten().copied());
                }
            }
            None => found.extend(0..bounds.len()),
        }
        found
            .into_iter()
            .filter(|&j| {
                j != i
                    && bounds[j][0] <= b[2] + EPS
                    && b[0] <= bounds[j][2] + EPS
                    && bounds[j][1] <= b[3] + EPS
                    && b[1] <= bounds[j][3] + EPS
            })
            .collect()
    };
    // The routes `i` shares a line with, and the number of crossings with the routes near it.
    let shares = |routes: &[Route],
                  grid: &BTreeMap<(i64, i64), Vec<usize>>,
                  wide: &[usize],
                  bounds: &[[f64; 4]],
                  i: usize|
     -> BTreeSet<usize> {
        let b = bounds_of(&routes[i]);
        near(grid, wide, bounds, i, &b)
            .into_iter()
            .filter(|&j| overlap(&routes[i].points, &routes[j].points))
            .collect()
    };
    let crossings = |routes: &[Route],
                     grid: &BTreeMap<(i64, i64), Vec<usize>>,
                     wide: &[usize],
                     bounds: &[[f64; 4]],
                     i: usize,
                     mine: &Route|
     -> usize {
        let b = bounds_of(mine);
        near(grid, wide, bounds, i, &b)
            .into_iter()
            .map(|j| {
                let mut n = 0;
                for w in mine.points.windows(2) {
                    for v in routes[j].points.windows(2) {
                        let (wh, vh) = (
                            (w[0].y - w[1].y).abs() <= EPS,
                            (v[0].y - v[1].y).abs() <= EPS,
                        );
                        let (wv, vv) = (
                            (w[0].x - w[1].x).abs() <= EPS,
                            (v[0].x - v[1].x).abs() <= EPS,
                        );
                        let (h, u) = if wh && vv {
                            (w, v)
                        } else if wv && vh {
                            (v, w)
                        } else {
                            continue;
                        };
                        // `h` horizontal, `u` vertical: they cross where the vertical's x lies inside the horizontal and the
                        // horizontal's y inside the vertical.
                        let inside =
                            |a: f64, b: f64, x: f64| x > a.min(b) + EPS && x < a.max(b) - EPS;
                        if inside(h[0].x, h[1].x, u[0].x) && inside(u[0].y, u[1].y, h[0].y) {
                            n += 1;
                        }
                    }
                }
                n
            })
            .sum()
    };
    // The direction of a leg, per axis: -1, 0 or 1.
    let sign = |a: &Point, b: &Point| {
        let s = |d: f64| {
            if d.abs() <= EPS {
                0
            } else if d > 0. {
                1
            } else {
                -1
            }
        };
        (s(b.x - a.x), s(b.y - a.y))
    };
    for i in 0..candidate.routes.len() {
        if !changed.contains(&candidate.routes[i].id) || candidate.routes[i].bundle_of.is_some() {
            continue;
        }
        for _ in 0..8 {
            let was = shares(&candidate.routes, &grid, &wide, &bounds, i);
            if was.is_empty() {
                break;
            }
            let original = candidate.routes[i].clone();
            let n = original.points.len();
            let mut done = false;
            // Inner segments only (both ends are bends): the stubs at the ports stay.
            // A move that adds no crossing is tried first; then one that does, since a shared line ranks before a crossing in the
            // objectives (`sharedRoutePairs` before `routedCrossings`).
            'segments: for (strict, k) in [true, false]
                .into_iter()
                .flat_map(|strict| (1..n.saturating_sub(2)).map(move |k| (strict, k)))
            {
                let (a, b) = (&original.points[k], &original.points[k + 1]);
                let vertical = (a.x - b.x).abs() <= EPS && (a.y - b.y).abs() > EPS;
                let horizontal = (a.y - b.y).abs() <= EPS && (a.x - b.x).abs() > EPS;
                if !(vertical || horizontal) {
                    continue;
                }
                let segment = [a.clone(), b.clone()];
                if !was
                    .iter()
                    .any(|&j| overlap(&segment, &candidate.routes[j].points))
                {
                    continue;
                }
                for m in 1..=8 {
                    for direction in [1., -1.] {
                        let by = direction * m as f64 * track;
                        let mut moved = original.clone();
                        for q in [k, k + 1] {
                            if vertical {
                                moved.points[q].x += by;
                            } else {
                                moved.points[q].y += by;
                            }
                        }
                        let keeps = |p: usize, q: usize| {
                            sign(&original.points[p], &original.points[q])
                                == sign(&moved.points[p], &moved.points[q])
                        };
                        if !keeps(k - 1, k) || !keeps(k + 1, k + 2) || counter.hits(&moved) {
                            continue;
                        }
                        // No crossing with a route near it that the route did not have (the first pass).
                        if strict
                            && crossings(&candidate.routes, &grid, &wide, &bounds, i, &moved)
                                > crossings(&candidate.routes, &grid, &wide, &bounds, i, &original)
                        {
                            continue;
                        }
                        let backup = std::mem::replace(&mut candidate.routes[i], moved);
                        let now = shares(&candidate.routes, &grid, &wide, &bounds, i);
                        if now.is_subset(&was) && now.len() < was.len() {
                            bounds[i] = bounds_of(&candidate.routes[i]);
                            match cells(&bounds[i]) {
                                Some(cs) => cs
                                    .into_iter()
                                    .for_each(|c| grid.entry(c).or_default().push(i)),
                                None => wide.push(i),
                            }
                            done = true;
                            break 'segments;
                        }
                        candidate.routes[i] = backup;
                    }
                }
            }
            if !done {
                break;
            }
        }
    }
    crate::labels::decorate(candidate);
}

/// The boxes of the frame `siblings` that `grown` (already at its new size) is in the way of, and the ones those are in the way
/// of, move right or down (a box within `CLEAR` of the grown one is in the way). `Err` where the ripple does not end.
fn push_level(
    siblings: &[String],
    boxes: &mut BTreeMap<String, Rect>,
    grown: &str,
    gap: f64,
) -> Result<(), String> {
    let overlaps = |a: &Rect, b: &Rect, clear: f64| {
        a.x < b.x + b.width + clear
            && b.x < a.x + a.width + clear
            && a.y < b.y + b.height + clear
            && b.y < a.y + a.height + clear
    };
    let g = boxes[grown].clone();
    // 0: right, 1: down
    // The centre of each moved box before its move: what lies beyond it is decided there, where it did not overlap them.
    let mut queue: VecDeque<(String, u8, (f64, f64))> = VecDeque::new();
    for s in siblings.iter().filter(|s| *s != grown) {
        let r = boxes[s].clone();
        // In the way: within the clearance of the grown box (the gap the geometry rules ask for), on its right or below it.
        if overlaps(&g, &r, CLEAR) {
            let right = (r.x >= g.x - 1e-9).then(|| g.x + g.width + gap - r.x);
            let down = (r.y >= g.y - 1e-9).then(|| g.y + g.height + gap - r.y);
            let (dir, by) = match (right, down) {
                (Some(px), Some(py)) if py < px => (1, py),
                (Some(px), _) => (0, px),
                (None, Some(py)) => (1, py),
                (None, None) => continue,
            };
            let at = boxes.get_mut(s).expect("a sibling");
            let centre = (at.x + at.width / 2., at.y + at.height / 2.);
            if dir == 0 {
                at.x += by;
            } else {
                at.y += by;
            }
            queue.push_back((s.clone(), dir, centre));
        }
    }
    // In u64: `usize` is 32-bit in WASM.
    let n = siblings.len().max(1) as u64;
    let mut budget: u64 = 16 * n * n + 64;
    while let Some((p, dir, from)) = queue.pop_front() {
        let pr = boxes[&p].clone();
        for s in siblings.iter().filter(|s| **s != p && *s != grown) {
            let r = boxes[s].clone();
            let beyond = if dir == 0 {
                r.x + r.width / 2. >= from.0
            } else {
                r.y + r.height / 2. >= from.1
            };
            if beyond && overlaps(&pr, &r, CLEAR) {
                let shift = if dir == 0 {
                    pr.x + pr.width + gap - r.x
                } else {
                    pr.y + pr.height + gap - r.y
                };
                if shift > 0. {
                    budget = budget.checked_sub(1).ok_or(
                        "Local toggle declined: make room: the push does not end".to_string(),
                    )?;
                    let at = boxes.get_mut(s).expect("a sibling");
                    let centre = (at.x + at.width / 2., at.y + at.height / 2.);
                    if dir == 0 {
                        at.x += shift;
                    } else {
                        at.y += shift;
                    }
                    queue.push_back((s.clone(), dir, centre));
                }
            }
        }
    }
    Ok(())
}

/// The routes of `changed` made again around the others (the channel router's local transaction); where the result has a hard
/// geometry problem, the routes that run through the boxes of a made-again route are released too, twice at most.
fn room_routes(
    base: &Snapshot,
    boxes: &BTreeMap<String, Rect>,
    changed: &mut BTreeSet<String>,
    allowed_issues: &BTreeSet<String>,
    search: &mut arqlet_routing::channel::SearchCounters,
    port_context: &ports::PortContext<'_>,
) -> Option<Snapshot> {
    let graph = &base.graph;
    for round in 0..=2 {
        let fixed: Vec<Route> = base
            .routes
            .iter()
            .filter(|r| !changed.contains(&r.id))
            .cloned()
            .collect();
        let mut fresh: BTreeMap<String, Route> = crate::channel_subset_routes(
            graph,
            boxes,
            &base.options,
            changed,
            &fixed,
            search,
            &|| false,
            port_context,
        )
        .ok()??
        .into_iter()
        .map(|r| (r.id.clone(), r))
        .collect();
        let mut routes = Vec::with_capacity(base.routes.len());
        for r in &base.routes {
            if changed.contains(&r.id) {
                routes.push(fresh.remove(&r.id)?);
            } else {
                routes.push(r.clone());
            }
        }
        let mut candidate = base.clone();
        candidate.boxes = boxes.clone();
        candidate.routes = routes;
        crate::finish_routes(&mut candidate, true);
        candidate.geometry_issues =
            arqlet_scene::validate_geometry(graph, boxes, arqlet_scene::GeometryRules::default());
        if introduced(allowed_issues, &issue_keys(&candidate.geometry_issues)).is_empty() {
            candidate.layout_version = base.layout_version + 1;
            crate::labels::decorate(&mut candidate);
            return Some(candidate);
        }
        if round == 2 {
            break;
        }
        let regions: Vec<Rect> = candidate
            .routes
            .iter()
            .filter(|r| changed.contains(&r.id))
            .filter_map(|r| crate::bounding_box(&r.points))
            .collect();
        let released: Vec<String> = candidate
            .routes
            .iter()
            .filter(|r| !changed.contains(&r.id))
            .filter(|r| regions.iter().any(|g| arqlet_routing::hits(r, g)))
            .map(|r| r.id.clone())
            .collect();
        if released.is_empty() {
            break;
        }
        changed.extend(released);
    }
    None
}

/// Whether `id` is `root` or lies under it.
fn climbs(parent: &BTreeMap<String, Option<String>>, id: &str, root: &str) -> bool {
    let mut at = Some(id);
    while let Some(a) = at {
        if a == root {
            return true;
        }
        at = parent.get(a).and_then(|p| p.as_deref());
    }
    false
}

/// `room_routes` for the legacy router: the routes of `changed` are built again from the first construction and improved
/// around the others (the way a moved node's routes are, `local_candidate`).
fn legacy_routes(
    base: &Snapshot,
    boxes: &BTreeMap<String, Rect>,
    changed: &mut BTreeSet<String>,
    search: &mut arqlet_routing::channel::SearchCounters,
    port_context: &ports::PortContext<'_>,
) -> Option<Snapshot> {
    let graph = &base.graph;
    let rects = absolute_all(graph, boxes);
    let fresh: BTreeMap<String, Route> =
        crate::route(graph, boxes, &base.options, search, port_context)
            .into_iter()
            .map(|r| (r.id.clone(), r))
            .collect();
    let params = crate::routing_params(&base.options);
    // A route that still runs over a box (also one that stayed) is made again, twice at most. The routes made again are
    // improved around the others, which stay as they are (`reroute` of a view with hierarchical ordering).
    for round in 0..3 {
        let (moving, fixed): (Vec<Route>, Vec<Route>) = base
            .routes
            .iter()
            .map(
                |r| match fresh.get(&r.id).filter(|_| changed.contains(&r.id)) {
                    Some(initial) => initial.clone(),
                    None => r.clone(),
                },
            )
            .partition(|r| changed.contains(&r.id));
        let by_id: BTreeMap<String, Route> = arqlet_routing::improve_until_counted_with_fixed(
            graph,
            &rects,
            &moving,
            &fixed,
            params,
            &|| false,
            search,
        )
        .ok()?
        .into_iter()
        .chain(fixed)
        .map(|r| (r.id.clone(), r))
        .collect();
        let routes: Vec<Route> = base
            .routes
            .iter()
            .filter_map(|r| by_id.get(&r.id).cloned())
            .collect();
        let mut candidate = base.clone();
        candidate.boxes = boxes.clone();
        candidate.routes = routes;
        let counter = arqlet_routing::NodeHitCounter::new(graph, &rects, params);
        let offenders: Vec<String> = candidate
            .routes
            .iter()
            .filter(|r| counter.hits(r))
            .map(|r| r.id.clone())
            .collect();
        if offenders.is_empty() || round == 2 {
            crate::finish_routes(&mut candidate, true);
            candidate.geometry_issues = arqlet_scene::validate_geometry(
                graph,
                boxes,
                arqlet_scene::GeometryRules::default(),
            );
            candidate.layout_version = base.layout_version + 1;
            crate::labels::decorate(&mut candidate);
            return Some(candidate);
        }
        if round == 0 {
            changed.extend(offenders);
        } else {
            // Still over a box: every route is made again, as a layout of the view does.
            changed.extend(base.routes.iter().map(|r| r.id.clone()));
        }
    }
    None
}

/// What `after` has that `before` did not: the items themselves, not their number.
fn introduced<T: Ord + Clone>(before: &BTreeSet<T>, after: &BTreeSet<T>) -> Vec<T> {
    after.difference(before).cloned().collect()
}

/// Provisional (#749): the items that make a drawing worse, by identity: `hit|route|box` for a route over a box, `overlap|a|b` for two
/// boxes that overlap and do not nest, `issue|kind|ids` for a geometry issue. What a continued drawing has that the earlier one or a
/// fresh layout of the same view did not have is new, whatever the counts say.
pub fn quality_items(snapshot: &Snapshot) -> BTreeSet<String> {
    let hits = hit_routes(snapshot).into_iter().map(|r| format!("hit|{r}"));
    let overlaps = overlap_pairs(&snapshot.graph, &snapshot.boxes)
        .into_iter()
        .map(|(a, b)| format!("overlap|{a}|{b}"));
    let issues = issue_keys(&snapshot.geometry_issues)
        .into_iter()
        .map(|i| format!("issue|{i}"));
    hits.chain(overlaps).chain(issues).collect()
}

/// The (route, box) pairs where a route runs over a box it may not (by the rule of the repair), as `route|box`: a route that hit
/// box A before and hits box B now is a new item.
fn hit_routes(snapshot: &Snapshot) -> BTreeSet<String> {
    let rects = absolute_all(&snapshot.graph, &snapshot.boxes);
    hit_pairs(
        &snapshot.graph,
        &rects,
        &snapshot.routes,
        crate::routing_params(&snapshot.options),
    )
}

fn hit_pairs(
    graph: &Graph,
    rects: &BTreeMap<String, Rect>,
    routes: &[Route],
    params: arqlet_routing::Params,
) -> BTreeSet<String> {
    let counter = arqlet_routing::NodeHitCounter::new(graph, rects, params);
    routes
        .iter()
        .flat_map(|r| {
            counter
                .hit_nodes(r)
                .into_iter()
                .map(|n| format!("{}|{n}", r.id))
        })
        .collect()
}

fn issue_keys(issues: &[arqlet_model::GeometryIssue]) -> BTreeSet<String> {
    issues
        .iter()
        .map(|i| {
            let mut ids = i.node_ids.clone();
            ids.stable_sort();
            format!("{}|{}", i.kind, ids.join(","))
        })
        .collect()
}

/// The pairs of boxes that overlap in area and do not nest (siblings and boxes of different branches), by a sweep over x.
fn overlap_pairs(graph: &Graph, boxes: &BTreeMap<String, Rect>) -> BTreeSet<(String, String)> {
    let parent: BTreeMap<&str, Option<&str>> = graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    fn up<'a>(parent: &BTreeMap<&'a str, Option<&'a str>>, mut at: &'a str, top: &str) -> bool {
        loop {
            if at == top {
                return true;
            }
            match parent.get(at) {
                Some(Some(p)) => at = p,
                _ => return false,
            }
        }
    }
    let nested = |a: &str, b: &str| {
        let (a, b) = (parent.get_key_value(a), parent.get_key_value(b));
        match (a, b) {
            (Some((a, _)), Some((b, _))) => up(&parent, a, b) || up(&parent, b, a),
            _ => false,
        }
    };
    let abs = absolute_all(graph, boxes);
    let mut order: Vec<(&String, &Rect)> = abs.iter().collect();
    order.stable_sort_by(|a, b| a.1.x.total_cmp(&b.1.x));
    let mut pairs = BTreeSet::new();
    for (i, (ia, a)) in order.iter().enumerate() {
        for (ib, b) in &order[i + 1..] {
            if b.x >= a.x + a.width - 1e-6 {
                break;
            }
            if b.y < a.y + a.height - 1e-6 && a.y < b.y + b.height - 1e-6 && !nested(ia, ib) {
                let (x, y) = if ia < ib { (ia, ib) } else { (ib, ia) };
                pairs.insert(((*x).clone(), (*y).clone()));
            }
        }
    }
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A count would pass `{a}` against `{b}` (one before, one after); the item check does not.
    #[test]
    fn a_new_item_is_not_hidden_behind_a_vanished_one() {
        let before: BTreeSet<String> = ["hit a".to_string()].into();
        let after: BTreeSet<String> = ["hit b".to_string()].into();
        assert_eq!(before.len(), after.len());
        assert_eq!(introduced(&before, &after), ["hit b".to_string()]);
        assert!(introduced(&before, &before).is_empty());
    }

    /// A route that ran over box A and now runs over box B is a new hit, though the route is the same one.
    #[test]
    fn a_route_that_hits_another_box_now_is_a_new_hit() {
        let g: Graph = serde_json::from_value(serde_json::json!({
            "nodes": [
                {"id": "s", "kind": "k", "label": "s"},
                {"id": "t", "kind": "k", "label": "t"},
                {"id": "a", "kind": "k", "label": "a"},
                {"id": "b", "kind": "k", "label": "b"}
            ],
            "edges": [{"id": "e", "kind": "k", "source": "s", "target": "t"}]
        }))
        .unwrap();
        let rect = |x, y| Rect {
            x,
            y,
            width: 20.,
            height: 20.,
        };
        let boxes: BTreeMap<String, Rect> = [
            ("s".to_string(), rect(0., 0.)),
            ("t".to_string(), rect(300., 0.)),
            ("a".to_string(), rect(100., 0.)),
            ("b".to_string(), rect(100., 100.)),
        ]
        .into();
        let route = |points: serde_json::Value| -> Route {
            serde_json::from_value(serde_json::json!({"id": "e", "points": points})).unwrap()
        };
        let straight = route(serde_json::json!([{"x": 20., "y": 10.}, {"x": 300., "y": 10.}]));
        let below = route(serde_json::json!([
            {"x": 10., "y": 20.}, {"x": 10., "y": 110.}, {"x": 310., "y": 110.}, {"x": 310., "y": 20.}
        ]));
        let params = crate::routing_params(&LayoutOptions::default());
        let over_a = hit_pairs(&g, &boxes, &[straight], params);
        let over_b = hit_pairs(&g, &boxes, &[below], params);
        assert_eq!(over_a, BTreeSet::from(["e|a".to_string()]));
        assert_eq!(over_b, BTreeSet::from(["e|b".to_string()]));
        assert_eq!(introduced(&over_a, &over_b), ["e|b".to_string()]);
    }

    #[test]
    fn overlap_pairs_name_the_boxes_and_skip_nested_ones() {
        let g: Graph = serde_json::from_value(serde_json::json!({
            "nodes": [
                {"id": "a", "kind": "k", "label": "a"},
                {"id": "b", "kind": "k", "label": "b"},
                {"id": "c", "kind": "k", "label": "c", "parentId": "a"}
            ],
            "edges": []
        }))
        .unwrap();
        let rect = |x, w| Rect {
            x,
            y: 0.,
            width: w,
            height: 10.,
        };
        let boxes: BTreeMap<String, Rect> = [
            ("a".to_string(), rect(0., 50.)),
            ("b".to_string(), rect(40., 50.)),
            ("c".to_string(), rect(5., 10.)),
        ]
        .into();
        assert_eq!(
            overlap_pairs(&g, &boxes),
            BTreeSet::from([("a".to_string(), "b".to_string())])
        );
    }
}
