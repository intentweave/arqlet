//! Place measured labels in free scene space. Never silently overlap a node or route.
use super::*;
use arqlet_model::StableSort;
fn overlaps(a: &Rect, b: &Rect) -> bool {
    a.x < b.x + b.width + 4.
        && b.x < a.x + a.width + 4.
        && a.y < b.y + b.height + 4.
        && b.y < a.y + a.height + 4.
}
/// The edge–node conflicts of the drawn routes, as (edge, node) in route order: a route that runs through a node other than
/// its own ends. The port and track searches use this test, which judges a triangle or polygon by its box (what they were
/// tuned with: a stricter test changes their choices); the diagnostics use `route_outline_conflicts`. It does not place labels.
pub(super) fn route_node_conflicts(snapshot: &Snapshot) -> Vec<(String, String)> {
    route_conflicts_by(snapshot, false)
}

/// The same edge–node conflicts, with a triangle or polygon judged by its outline (#1161): a route that ends on the corner of a
/// diamond or touches its box beside the outline is no route through it. The scene's diagnostics report this list.
pub(super) fn route_outline_conflicts(snapshot: &Snapshot) -> Vec<(String, String)> {
    route_conflicts_by(snapshot, true)
}

fn xy(route: &Route) -> Vec<(f64, f64)> {
    route.points.iter().map(|p| (p.x, p.y)).collect()
}

fn route_conflicts_by(snapshot: &Snapshot, corners: bool) -> Vec<(String, String)> {
    let graph = &snapshot.graph;
    let rects = absolute_all(graph, &snapshot.boxes);
    let shapes: BTreeMap<&str, arqlet_model::NodeShape> = graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.shape))
        .collect();
    // The same outline test as the router: a circle is hit by its disc only.
    let unit: BTreeMap<&str, Vec<(f64, f64)>> = graph
        .nodes
        .iter()
        .filter(|_| corners)
        .filter_map(|n| Some((n.id.as_str(), n.unit_outline()?)))
        .collect();
    let outlines: Vec<(&String, arqlet_model::outline::Outline)> = rects
        .iter()
        .map(|(id, rect)| {
            let shape = shapes.get(id.as_str()).copied().unwrap_or_default();
            let outline = match unit.get(id.as_str()) {
                Some(c) => arqlet_model::outline::Outline::of_corners(shape, Some(c), rect),
                None => arqlet_model::outline::Outline::of(shape, rect),
            };
            (id, outline)
        })
        .collect();
    // The first edge of every id, as a search of the edges finds it.
    let mut edges: BTreeMap<&str, &Edge> = BTreeMap::new();
    for e in &graph.edges {
        edges.entry(e.id.as_str()).or_insert(e);
    }
    let exclusions = arqlet_routing::Exclusions::new(graph);
    let drawn: Vec<&Route> = snapshot
        .routes
        .iter()
        .filter(|r| r.bundle_of.is_none())
        .collect();
    let prepared = arqlet_routing::PreparedRoutes::new(&drawn);
    let grid = OutlineGrid::new(&outlines);
    let names = arqlet_model::NameLayout::of(&snapshot.options);
    let true_boxes: BTreeMap<&str, Rect> = rects
        .iter()
        .filter_map(|(id, r)| Some((id.as_str(), names.as_ref()?.frame(id, r)?.node)))
        .collect();
    let mut found = Vec::new();
    let mut near = Vec::new();
    for (i, route) in drawn.iter().enumerate() {
        if let Some(edge) = edges.get(route.id.as_str()) {
            // Only the outlines that a segment's box reaches can be hit; they are tested in the order of `outlines`.
            let excluded = exclusions.excluder(edge);
            let all = grid.near(&route.points, &mut near);
            let mut test = |at: usize| {
                let (id, outline) = &outlines[at];
                let own = *id == &edge.source || edge.target.as_ref() == Some(*id);
                // Provisional (#1138): a route starts on the box of its own node, which lies inside the footprint when the node
                // has a name outside it: it is tested against the box.
                let hit = match true_boxes.get(id.as_str()).filter(|_| own) {
                    Some(node) => arqlet_routing::hits(route, node),
                    None => {
                        prepared.hits_outline(i, outline)
                            || (corners && outline.polyline_runs_inside(&xy(route)))
                    }
                };
                if hit && (!excluded(id) || own) {
                    found.push((route.id.clone(), (*id).clone()));
                }
            };
            if all {
                (0..outlines.len()).for_each(&mut test);
            } else {
                near.iter().copied().for_each(&mut test);
            }
        }
    }
    found
}

/// A uniform grid over the boxes of outlines: which outlines a route's segments can reach. Every outline whose box touches the
/// box of a segment is found, so testing the found outlines in index order gives the same hits as testing all of them.
struct OutlineGrid {
    cells: BTreeMap<(i64, i64), Vec<usize>>,
    /// Outlines spanning too many cells for the grid: always candidates.
    large: Vec<usize>,
}

impl OutlineGrid {
    const SIZE: f64 = 256.;
    const MAX_CELLS: i64 = 1024;

    fn range(lo: f64, hi: f64) -> Option<(i64, i64)> {
        let (a, b) = ((lo / Self::SIZE).floor(), (hi / Self::SIZE).floor());
        (a.is_finite() && b.is_finite() && a.abs() < 1e12 && b.abs() < 1e12)
            .then_some((a as i64, b as i64))
    }

    fn new(outlines: &[(&String, arqlet_model::outline::Outline)]) -> Self {
        let mut grid = OutlineGrid {
            cells: BTreeMap::new(),
            large: Vec::new(),
        };
        for (at, (_, outline)) in outlines.iter().enumerate() {
            let b = outline.bounds();
            let (Some(xs), Some(ys)) = (
                Self::range(b.x, b.x + b.width),
                Self::range(b.y, b.y + b.height),
            ) else {
                grid.large.push(at);
                continue;
            };
            if (xs.1 - xs.0 + 1).saturating_mul(ys.1 - ys.0 + 1) > Self::MAX_CELLS {
                grid.large.push(at);
                continue;
            }
            for cx in xs.0..=xs.1 {
                for cy in ys.0..=ys.1 {
                    grid.cells.entry((cx, cy)).or_default().push(at);
                }
            }
        }
        grid
    }

    /// Fills `out` with the indices (ascending, once each) of the outlines that may be hit by `points`. Returns true when the
    /// route cannot be bounded (then every outline is a candidate).
    fn near(&self, points: &[Point], out: &mut Vec<usize>) -> bool {
        out.clear();
        out.extend(self.large.iter().copied());
        for w in points.windows(2) {
            // `f64::min` and `max` skip a NaN, so a segment with a NaN end would be bounded by its other end: not bounded.
            if !(w[0].x.is_finite()
                && w[0].y.is_finite()
                && w[1].x.is_finite()
                && w[1].y.is_finite())
            {
                return true;
            }
            let (Some(xs), Some(ys)) = (
                Self::range(w[0].x.min(w[1].x), w[0].x.max(w[1].x)),
                Self::range(w[0].y.min(w[1].y), w[0].y.max(w[1].y)),
            ) else {
                return true;
            };
            if (xs.1 - xs.0 + 1).saturating_mul(ys.1 - ys.0 + 1) > Self::MAX_CELLS {
                return true;
            }
            for cx in xs.0..=xs.1 {
                for cy in ys.0..=ys.1 {
                    if let Some(list) = self.cells.get(&(cx, cy)) {
                        out.extend(list.iter().copied());
                    }
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        false
    }
}

/// Provisional (#1138): the boxes of `snapshot` with the footprint of every node that has a name outside its box replaced by the
/// box (relative to the parent, as `boxes` are): where the ports of such a node lie.
fn port_boxes(snapshot: &Snapshot) -> std::borrow::Cow<'_, BTreeMap<String, Rect>> {
    let Some(names) = arqlet_model::NameLayout::of(&snapshot.options) else {
        return std::borrow::Cow::Borrowed(&snapshot.boxes);
    };
    let mut boxes = snapshot.boxes.clone();
    for (id, rect) in boxes.iter_mut() {
        if let Some(frame) = names.frame(id, rect) {
            *rect = frame.node;
        }
    }
    std::borrow::Cow::Owned(boxes)
}

/// Provisional (#772): the unbound declared ports of `snapshot.resolved_ports` are renewed: dropped, and made again when
/// `appearance.declaredPorts` is on. They take no room in a layout (`port_demand_of` skips them).
pub(super) fn sync_declared_ports(snapshot: &mut Snapshot) {
    snapshot.resolved_ports.retain(|p| !p.endpoint.is_empty());
    if snapshot.options.appearance.declared_ports {
        // Provisional (#1138): a port lies on the box inside the footprint of a node with an outside name.
        let boxes = port_boxes(snapshot);
        let unbound = ports::unbound_declared(
            &snapshot.graph,
            &boxes,
            &snapshot.options.rows_in_use(),
            &snapshot.resolved_ports,
        );
        snapshot.resolved_ports.extend(unbound);
    }
}

/// Provisional (#772): `snapshot` after a change of `appearance.declaredPorts` alone (no relayout): the unbound ports follow the
/// option, and the labels are placed again when port labels are asked for, so that they find (or lose) their ports.
pub(super) fn refresh_declared_ports(snapshot: &mut Snapshot) {
    if snapshot.options.port_labels.is_empty() {
        sync_declared_ports(snapshot);
    } else {
        labels::decorate(snapshot);
    }
}

/// The labels and route diagnostics of a drawing; the time is the `finishing` phase (#880).
pub(super) fn decorate(snapshot: &mut Snapshot) {
    let started = super::stage_timer_start();
    decorate_untimed(snapshot);
    super::count_finishing(started);
}

fn decorate_untimed(snapshot: &mut Snapshot) {
    snapshot.labels.clear();
    // What `apply_straight_edges` found about the drawn segments stays: it is not derived here.
    let straight_findings: Vec<String> = if snapshot.straight_edges.is_empty() {
        Vec::new()
    } else {
        snapshot
            .routing_issues
            .iter()
            .filter(|issue| issue.starts_with(crate::styles::STRAIGHT_ISSUE))
            .cloned()
            .collect()
    };
    snapshot.routing_issues = crate::pin_diagnostics(&snapshot.graph, &snapshot.options);
    snapshot.routing_issues.extend(straight_findings);
    snapshot
        .routing_issues
        .extend(crate::styles::capability_diagnostics(snapshot));
    snapshot.route_conflicts.clear();
    // Provisional (#772, `appearance.declaredPorts`): the declared ports no edge is bound to join the resolved ports (marked by
    // an empty `endpoint`), before port labels look for their port. A drawing made earlier has its own list renewed.
    sync_declared_ports(snapshot);
    let graph = &snapshot.graph;
    let rects = absolute_all(graph, &snapshot.boxes);
    let containers: BTreeSet<_> = graph
        .nodes
        .iter()
        .filter_map(|n| n.parent_id.as_ref())
        .collect();
    // Circles are checked by their disc, the other nodes by their rectangle (containers with their header height).
    let shapes: BTreeMap<&str, arqlet_model::NodeShape> = graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.shape))
        .collect();
    let mut discs: Vec<arqlet_model::outline::Outline> = Vec::new();
    let mut occupied: Vec<Rect> = Vec::new();
    for (id, r) in &rects {
        if shapes.get(id.as_str()) == Some(&arqlet_model::NodeShape::Circle) {
            discs.push(arqlet_model::outline::Outline::of(
                arqlet_model::NodeShape::Circle,
                r,
            ));
            continue;
        }
        let mut r = r.clone();
        if containers.contains(id) {
            r.height = 36.;
        }
        occupied.push(r);
    }
    // The conflicts that drive the repairs (`route_conflicts`) keep the box test of triangles and polygons; the routing issues
    // name only those the outline confirms (#1161).
    let cf = route_node_conflicts(snapshot);
    let by_outline: BTreeSet<(String, String)> = if snapshot
        .graph
        .nodes
        .iter()
        .any(|n| n.unit_outline().is_some())
    {
        route_outline_conflicts(snapshot).into_iter().collect()
    } else {
        cf.iter().cloned().collect()
    };
    for (edge_id, node_id) in cf {
        if by_outline.contains(&(edge_id.clone(), node_id.clone())) {
            snapshot
                .routing_issues
                .push(format!("Edge {edge_id} passes through node {node_id}"));
        }
        snapshot
            .route_conflicts
            .push(RouteConflict { edge_id, node_id });
    }
    // Provisional (#772): the text blocks of nodes lie inside their boxes (which grew for them: `place`), under the title. A
    // container, a circle or a box that is too small for its block (a layout that did not size it) gets none, and the issue says so.
    for (id, text) in &snapshot.options.node_text {
        let Some(r) = rects.get(id) else {
            continue;
        };
        let pad = arqlet_model::NODE_TEXT_PAD;
        let top = arqlet_model::node_text_top(snapshot.options.rows_in_use().get(id));
        if containers.contains(id)
            || shapes.get(id.as_str()) == Some(&arqlet_model::NodeShape::Circle)
        {
            snapshot.routing_issues.push(format!(
                "The text of node {id} is not placed: only a leaf (a collapsed container is one) that is not a circle holds a text block"
            ));
        } else if r.width < text.width + 2. * pad || r.height < top + text.height + pad {
            snapshot.routing_issues.push(format!(
                "The text of node {id} does not fit its box ({} x {}); this layout did not size the box for it",
                r.width, r.height
            ));
        } else {
            snapshot.labels.push(PlacedLabel {
                id: id.clone(),
                kind: "node".into(),
                text: text.text.clone(),
                bounds: Rect {
                    x: r.x + pad,
                    y: r.y + top,
                    width: text.width,
                    height: text.height,
                },
                anchor: None,
                edges: Vec::new(),
            });
        }
    }
    // Provisional (#1138): the names outside boxes lie in their footprints, next to the boxes. A route through one is reported
    // like a route through a node.
    if let Some(names) = arqlet_model::NameLayout::of(&snapshot.options) {
        let mut found = Vec::new();
        for (id, footprint) in &rects {
            let Some(frame) = names.frame(id, footprint) else {
                continue;
            };
            let Some(spec) = snapshot.options.node_names.get(id) else {
                continue;
            };
            for route in snapshot.routes.iter().filter(|r| r.bundle_of.is_none()) {
                if arqlet_routing::hits(route, &frame.label) {
                    found.push((route.id.clone(), id.clone()));
                }
            }
            snapshot.labels.push(PlacedLabel {
                id: id.clone(),
                kind: "name".into(),
                text: spec.text.clone(),
                bounds: frame.label,
                anchor: None,
                edges: Vec::new(),
            });
        }
        for (edge_id, node_id) in found {
            snapshot.routing_issues.push(format!(
                "Edge {edge_id} passes through the name of node {node_id}"
            ));
            snapshot
                .route_conflicts
                .push(RouteConflict { edge_id, node_id });
        }
    }
    let routes: Vec<_> = snapshot
        .routes
        .iter()
        .filter(|r| r.bundle_of.is_none())
        .collect();
    let mut jobs = Vec::new();
    // Provisional (#714): the count labels of aggregated routes; such a route's own label (by its id) is replaced by it.
    let aggregate = snapshot.aggregate_labels();
    let count_size = snapshot
        .options
        .edge_labels
        .get(arqlet_model::AGGREGATE_LABEL_KEY);
    // Provisional (#1040): a bundle has the label of its leader only; the other members are left out here.
    let bundles = snapshot.label_bundles();
    let followers: BTreeSet<&str> = bundles
        .iter()
        .flat_map(|(leader, members)| members.iter().filter(move |m| *m != leader))
        .map(String::as_str)
        .collect();
    let labelled = snapshot
        .options
        .edge_labels
        .iter()
        .filter(|(id, _)| !followers.contains(id.as_str()));
    let counted = snapshot.routes.iter().filter_map(|r| {
        (aggregate.contains_key(&r.id) && !snapshot.options.edge_labels.contains_key(&r.id))
            .then(|| (&r.id, count_size.expect("the key is present")))
    });
    for (id, label) in labelled.chain(counted) {
        if id == arqlet_model::AGGREGATE_LABEL_KEY {
            continue;
        }
        // Every labelled member retains its own text even when sharing a route.
        if let Some(route) = snapshot.routes.iter().find(|r| &r.id == id) {
            let (label, kind) = match (aggregate.get(id), count_size) {
                (Some(text), Some(size)) => (
                    LabelSpec {
                        text: text.clone(),
                        ..size.clone()
                    },
                    "aggregate",
                ),
                _ => (label.clone(), "edge"),
            };
            let mut candidates = Vec::new();
            // The closest free place to the edge comes first: a label sits next to its own edge, not near another one.
            // Positions along each segment are tried at the same distance before the next distance. A count label tries the
            // longest segments first.
            let mut segments: Vec<&[Point]> = route.points.windows(2).collect();
            if kind == "aggregate" {
                let length = |s: &&[Point]| (s[0].x - s[1].x).abs() + (s[0].y - s[1].y).abs();
                segments.stable_sort_by(|a, b| length(b).total_cmp(&length(a)));
            }
            for gap in [8., 24., 48., 72., 96.] {
                for w in segments.iter() {
                    for fraction in [0.5, 0.25, 0.75, 0.1, 0.9, 0.4, 0.6] {
                        let x = w[0].x + (w[1].x - w[0].x) * fraction;
                        let y = w[0].y + (w[1].y - w[0].y) * fraction;
                        if (w[0].y - w[1].y).abs() < 1e-6 {
                            candidates.extend([
                                (x - label.width / 2., y - gap - label.height),
                                (x - label.width / 2., y + gap),
                            ]);
                        } else {
                            candidates.extend([
                                (x - gap - label.width, y - label.height / 2.),
                                (x + gap, y - label.height / 2.),
                            ]);
                        }
                    }
                }
            }
            jobs.push((id.clone(), kind, label, candidates));
        }
    }
    // A bus's label (`Bus::label`, its size under `edge_labels["bus:<id>"]`): next to the longest stretches of its members'
    // routes first, which is its trunk, at the same places an edge label tries.
    for bus in &snapshot.graph.buses {
        let (Some(text), Some(size)) = (
            bus.label.as_ref(),
            snapshot.options.edge_labels.get(&format!("bus:{}", bus.id)),
        ) else {
            continue;
        };
        let mut segments: Vec<(&Point, &Point)> = snapshot
            .routes
            .iter()
            .filter(|r| bus.edges.contains(&r.id) && r.bundle_of.is_none())
            .flat_map(|r| r.points.windows(2).map(|w| (&w[0], &w[1])))
            .collect();
        let length = |s: &(&Point, &Point)| (s.0.x - s.1.x).abs() + (s.0.y - s.1.y).abs();
        segments.stable_sort_by(|a, b| length(b).total_cmp(&length(a)));
        let mut candidates = Vec::new();
        for gap in [8., 24., 48.] {
            for (a, b) in &segments {
                for fraction in [0.5, 0.25, 0.75, 0.1, 0.9] {
                    let x = a.x + (b.x - a.x) * fraction;
                    let y = a.y + (b.y - a.y) * fraction;
                    if (a.y - b.y).abs() < 1e-6 {
                        candidates.extend([
                            (x - size.width / 2., y - gap - size.height),
                            (x - size.width / 2., y + gap),
                        ]);
                    } else {
                        candidates.extend([
                            (x - gap - size.width, y - size.height / 2.),
                            (x + gap, y - size.height / 2.),
                        ]);
                    }
                }
            }
        }
        let mut label = size.clone();
        label.text = text.clone();
        jobs.push((bus.id.clone(), "bus", label, candidates));
    }
    for (id, label) in &snapshot.options.port_labels {
        if let Some(port) = snapshot.resolved_ports.iter().find(|p| &p.id == id) {
            let mut candidates = Vec::new();
            let p = &port.position;
            for gap in [8., 24., 48.] {
                for tangent in [8., 24., 48., 96.] {
                    match port.side {
                        PortSide::Left => candidates.extend([
                            (p.x - gap - label.width, p.y + tangent),
                            (p.x - gap - label.width, p.y - tangent - label.height),
                        ]),
                        PortSide::Right => candidates.extend([
                            (p.x + gap, p.y + tangent),
                            (p.x + gap, p.y - tangent - label.height),
                        ]),
                        PortSide::Top => candidates.extend([
                            (p.x + tangent, p.y - gap - label.height),
                            (p.x - tangent - label.width, p.y - gap - label.height),
                        ]),
                        PortSide::Bottom => candidates.extend([
                            (p.x + tangent, p.y + gap),
                            (p.x - tangent - label.width, p.y + gap),
                        ]),
                    }
                }
            }
            jobs.push((id.clone(), "port", label.clone(), candidates));
        }
    }
    // Provisional (#1151): the labels at the ends of an edge. Each lies beside its end of the route, along the first (or last)
    // segment and to one of its sides, nearest places first: first along the segment, then farther from the line. The sides are
    // tried in turn (the left of the route's direction first). A label that finds no place is reported, not drawn over anything.
    for (edge_id, ends) in &snapshot.options.edge_end_labels {
        let Some(route) = routes.iter().find(|r| &r.id == edge_id) else {
            continue;
        };
        for (suffix, spec, at_start) in [
            ("source", ends.source.as_ref(), true),
            ("target", ends.target.as_ref(), false),
        ] {
            let Some(spec) = spec else {
                continue;
            };
            if let Some(candidates) = end_candidates(&route.points, spec, at_start) {
                jobs.push((
                    format!("{edge_id}#{suffix}"),
                    "end",
                    spec.clone(),
                    candidates,
                ));
            }
        }
    }
    for (id, kind, label, mut candidates) in jobs {
        // Where the user put the label comes first; the automatic places follow if it no longer fits.
        let wanted = snapshot
            .options
            .label_positions
            .get(&id)
            .map(|p| (p.x, p.y));
        if let Some(at) = wanted {
            candidates.insert(0, at);
        }
        let found = candidates
            .into_iter()
            .map(|(x, y)| Rect {
                x,
                y,
                width: label.width,
                height: label.height,
            })
            .find(|r| {
                !occupied.iter().any(|o| overlaps(r, o))
                    && !discs.iter().any(|d| {
                        arqlet_model::outline::within(
                            &arqlet_model::outline::Outline::Rect(r.clone()),
                            d,
                            4.,
                        )
                    })
                    && !routes.iter().any(|route| arqlet_routing::hits(route, r))
            });
        if let Some(bounds) = found {
            if wanted
                .is_some_and(|(x, y)| (bounds.x - x).abs() > 1e-6 || (bounds.y - y).abs() > 1e-6)
            {
                snapshot.routing_issues.push(format!(
                    "The {kind} label {id} does not fit where it was put; it is placed again"
                ));
            }
            occupied.push(bounds.clone());
            // Provisional (#772): the point of the label's own route nearest to the middle of the label.
            let anchor = (label.anchor && (kind == "edge" || kind == "aggregate"))
                .then(|| snapshot.routes.iter().find(|r| r.id == id))
                .flatten()
                .and_then(|route| {
                    nearest_on_route(
                        &route.points,
                        bounds.x + bounds.width / 2.,
                        bounds.y + bounds.height / 2.,
                    )
                });
            let edges = bundles.get(&id).cloned().unwrap_or_default();
            snapshot.labels.push(PlacedLabel {
                id,
                kind: kind.into(),
                text: label.text,
                bounds,
                anchor,
                edges,
            });
        } else {
            snapshot
                .routing_issues
                .push(format!("No free space for the {kind} label {id}"));
        }
    }
}

/// Provisional (#1151): the top-left corners where a label of `spec`'s size may lie at the first (`at_start`) or last point of a
/// route, nearest first. The label's centre lies `along` from the end in the direction of the route's end segment (pointing into the
/// route) and `across` from the line to one side; both include the half extent of the box along that axis, so that the box keeps
/// `gap` from the line and `along` from the end whatever the segment's direction. `None` for a route with fewer than two distinct points.
fn end_candidates(points: &[Point], spec: &LabelSpec, at_start: bool) -> Option<Vec<(f64, f64)>> {
    let (end, next) = if at_start {
        let end = points.first()?;
        (end, points.iter().find(|p| p.x != end.x || p.y != end.y)?)
    } else {
        let end = points.last()?;
        (
            end,
            points.iter().rev().find(|p| p.x != end.x || p.y != end.y)?,
        )
    };
    let (dx, dy) = (next.x - end.x, next.y - end.y);
    let length = (dx * dx + dy * dy).sqrt();
    let (ux, uy) = (dx / length, dy / length);
    // The unit normal, to the left of the direction into the route.
    let (nx, ny) = (-uy, ux);
    let (w, h) = (spec.width / 2., spec.height / 2.);
    let reach_along = ux.abs() * w + uy.abs() * h;
    let reach_across = nx.abs() * w + ny.abs() * h;
    // Offsets along the segment (negative: back beside the node) and across the line, nearest first; ties keep the order of listing.
    let mut offsets: Vec<(f64, f64)> = Vec::new();
    for along in [-28., -14., 0., 6., 14., 28., 42., 56., 70., 90.] {
        for gap in [3., 8., 16., 32., 48.] {
            offsets.push((along, gap));
        }
    }
    // `sqrt` is exact on every platform (no `hypot`, see the portable math).
    let reach = |o: &(f64, f64)| (o.0 * o.0 + o.1 * o.1).sqrt();
    offsets.stable_sort_by(|a, b| reach(a).total_cmp(&reach(b)));
    let mut out = Vec::new();
    for (along, gap) in offsets {
        for side in [1., -1.] {
            let a = reach_along + along;
            let c = side * (reach_across + gap);
            out.push((end.x + ux * a + nx * c - w, end.y + uy * a + ny * c - h));
        }
    }
    Some(out)
}

/// The point of the polyline nearest to (`x`, `y`): the first of equal distances wins, so the result does not depend on
/// anything but the points. `None` for a route without points.
fn nearest_on_route(points: &[Point], x: f64, y: f64) -> Option<Point> {
    let mut best: Option<(f64, Point)> = None;
    let mut consider = |p: Point| {
        let d = (p.x - x) * (p.x - x) + (p.y - y) * (p.y - y);
        if d.is_finite() && best.as_ref().is_none_or(|(b, _)| d < *b) {
            best = Some((d, p));
        }
    };
    if let [only] = points {
        consider(only.clone());
    }
    for w in points.windows(2) {
        let (dx, dy) = (w[1].x - w[0].x, w[1].y - w[0].y);
        let len2 = dx * dx + dy * dy;
        let t = if len2 > 0. {
            (((x - w[0].x) * dx + (y - w[0].y) * dy) / len2).clamp(0., 1.)
        } else {
            0.
        };
        consider(Point {
            x: w[0].x + t * dx,
            y: w[0].y + t * dy,
        });
    }
    best.map(|(_, p)| p)
}

/// Property `node_grid_finds_every_hit_outline` (#385): for generated outlines (rectangles, squares, circles; empty, with
/// `-0.0`, one of 1e12 and one very tall) and generated routes (orthogonal or diagonal, with `-0.0`, zero-length segments,
/// NaN, infinities and huge coordinates), the outlines the grid offers for a route, tested in index order, are the hits
/// of testing all of them: every outline the route hits is among them, once, in ascending order.
#[cfg(test)]
mod properties {
    use super::*;
    use arqlet_testkit::{check, geometry, Config};

    /// Counterexample of the property below (shrunk from case 1847 of the fixed seeds): a route with a NaN end of a segment was
    /// bounded by the segment's other end, and the grid did not offer an outline that the full test reports as hit.
    #[test]
    fn a_nan_segment_offers_every_outline() {
        let id = "n".to_string();
        let rect = Rect {
            x: 300.,
            y: 0.,
            width: 0.,
            height: 100.,
        };
        let outlines = vec![(
            &id,
            arqlet_model::outline::Outline::of(arqlet_model::NodeShape::Rect, &rect),
        )];
        let grid = OutlineGrid::new(&outlines);
        let route = Route::new(
            "r",
            [(300., 300.), (f64::NAN, 300.), (0., 0.)]
                .iter()
                .map(|&(x, y)| Point { x, y })
                .collect(),
        );
        let mut near = Vec::new();
        assert!(
            grid.near(&route.points, &mut near),
            "unbounded: all outlines"
        );
    }

    #[test]
    fn node_grid_finds_every_hit_outline() {
        check(
            "node_grid_finds_every_hit_outline",
            Config::cases(2000),
            |src| {
                let awkward = src.chance(1, 2);
                let ids: Vec<String> = (0..src.index(25)).map(|i| format!("n{i}")).collect();
                let step = *src.pick(&[10.0, 100.0, 300.0]);
                let outlines: Vec<(&String, arqlet_model::outline::Outline)> = ids
                    .iter()
                    .map(|id| {
                        let (x, y, width, height) = geometry::rect(src, step, 12, awkward);
                        let shape = *src.pick(&[
                            arqlet_model::NodeShape::Rect,
                            arqlet_model::NodeShape::Square,
                            arqlet_model::NodeShape::Circle,
                        ]);
                        let rect = Rect {
                            x,
                            y,
                            width,
                            height,
                        };
                        (id, arqlet_model::outline::Outline::of(shape, &rect))
                    })
                    .collect();
                let grid = OutlineGrid::new(&outlines);
                let orthogonal = src.chance(1, 2);
                let mut near = Vec::new();
                for r in 0..1 + src.index(6) {
                    let pts = geometry::route(src, orthogonal, awkward, false, step, 12, 7);
                    let route = Route::new(
                        format!("r{r}"),
                        pts.iter().map(|&(x, y)| Point { x, y }).collect(),
                    );
                    let prepared = arqlet_routing::PreparedRoutes::new(&[&route]);
                    let everything = grid.near(&route.points, &mut near);
                    if !everything && near.windows(2).any(|w| w[0] >= w[1]) {
                        return Err(format!("candidates not ascending and unique: {near:?}"));
                    }
                    for (at, (_, outline)) in outlines.iter().enumerate() {
                        if prepared.hits_outline(0, outline) && !everything && !near.contains(&at) {
                            return Err(format!(
                                "outline {at} {outline:?} is hit by {pts:?} but the grid does not offer it ({near:?})"
                            ));
                        }
                    }
                }
                Ok(())
            },
        );
    }
}
