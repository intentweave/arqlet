//! Provisional (#447, ADR 0043 step 3): the open ends of a session over a scope of a larger graph, as scene items.
//!
//! An edge across the cut of the scope has one end among the members and one the session does not hold (a stub node outside the
//! scope, an id the store does not have, or no target at all). It is not an edge of the session and has no route. It is drawn as a
//! short segment at the member's border, one per member, direction and kind of end, with a count: outgoing ends leave on the side the
//! flow runs to, incoming ends arrive on the side it comes from, and the segment's points run in the edge's logical direction.
//!
//! The ends are placed **after** the layout, on the finished scene, and never move a box or a route: where the room next to a
//! member is taken, the segment takes another side, a free slot or a shorter length, and only when nothing is free does it stay
//! as short as possible and report a conflict (`open-end-through-node`). So the members of a scope drawing are exactly where the
//! layout of the same members alone puts them. Everything is deterministic: the order of the input does not matter and no host
//! math is used.
use crate::geom;
use crate::{Scene, SceneConflict, SceneNode};
use arqlet_model::*;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

/// How the far end of a boundary edge is known (`openScope`'s `end`).
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum OpenEndKind {
    /// The other end exists and lies outside the scope (a stub node).
    Stub,
    /// The edge names an id the store does not have.
    Unresolved,
    /// The edge has no target.
    NoTarget,
}

/// The side of the member the edge is on: its logical direction.
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum OpenEndDirection {
    /// The member is the edge's source.
    Out,
    /// The member is the edge's target.
    In,
}

/// One edge across the cut, as the scene needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoundaryEnd {
    pub edge: String,
    pub kind: String,
    pub member: String,
    pub direction: OpenEndDirection,
    pub end: OpenEndKind,
    /// The id at the other end (a stub's id, or the id the store does not have); `None` for no target.
    pub other: Option<String>,
}

/// Provisional: the open ends of one node in one direction and one kind of end, as one segment with a count (`Scene::open_ends`).
/// `points` run in the edge's logical direction: from the node's border to the free end for `out`, from the free end to the border
/// for `in`; the free end is where a renderer puts a thick end point. `label` is where the count is written.
#[derive(Clone, Debug, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct SceneOpenEnd {
    pub id: String,
    /// The node the segment is drawn at: the member, or the collapsed container that stands for it.
    pub node: String,
    pub direction: OpenEndDirection,
    pub end: OpenEndKind,
    /// Edges across the cut this segment stands for.
    pub count: usize,
    /// Their kinds, sorted.
    pub kinds: Vec<String>,
    /// The ids at the far end (sorted, at most `FAR_ENDS_LISTED`), and how many different ones there are.
    pub far_ends: Vec<String>,
    pub far_end_count: usize,
    /// The member ids this segment stands for when it is drawn at a collapsed container; absent when it is the member itself.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<String>>"))]
    pub members: Vec<String>,
    pub points: Vec<Point>,
    pub label: Rect,
}

/// How many far-end ids a segment lists (the count says how many there are).
pub const FAR_ENDS_LISTED: usize = 16;
/// Lengths a segment is tried at, longest first, and the length it keeps when nothing is free.
const LENGTHS: [f64; 3] = [24., 16., 10.];
const LAST_RESORT: f64 = 6.;
/// Clearance kept from a box, and between two segments.
const CLEARANCE: f64 = 2.;
const SEPARATION: f64 = 6.;
/// Slots along a side, as fractions of its length, in the order they are tried.
const SLOTS: [f64; 7] = [0.5, 0.25, 0.75, 0.125, 0.375, 0.625, 0.875];
const CELL: f64 = 64.;
/// A box or a route segment that spans more cells than this is kept in a list that every query checks.
const MAX_CELLS: i64 = 256;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Right,
    Left,
    Top,
    Bottom,
}

fn forward(o: Orientation) -> Side {
    match o {
        Orientation::Lr => Side::Right,
        Orientation::Rl => Side::Left,
        Orientation::Tb => Side::Bottom,
        Orientation::Bt => Side::Top,
    }
}
fn opposite(s: Side) -> Side {
    match s {
        Side::Right => Side::Left,
        Side::Left => Side::Right,
        Side::Top => Side::Bottom,
        Side::Bottom => Side::Top,
    }
}
/// The sides in the order they are tried: the side of the flow (for `out`: where it runs to; for `in`: where it comes from), the
/// two across it, the other one.
fn sides(o: Orientation, direction: OpenEndDirection) -> [Side; 4] {
    let flow = forward(o);
    let first = match direction {
        OpenEndDirection::Out => flow,
        OpenEndDirection::In => opposite(flow),
    };
    let across = if o.vertical() {
        [Side::Right, Side::Left]
    } else {
        [Side::Bottom, Side::Top]
    };
    [first, across[0], across[1], opposite(first)]
}

fn rect_of(b: &Rect) -> geom::Rect {
    geom::Rect {
        x0: b.x,
        y0: b.y,
        x1: b.x + b.width,
        y1: b.y + b.height,
    }
}

type Cells = BTreeMap<(i64, i64), Vec<usize>>;

/// The boxes and route segments of the drawing in a grid of cells, so that a candidate asks only its neighbourhood.
struct Index {
    boxes: Vec<(String, geom::Rect)>,
    big_boxes: Vec<usize>,
    segments: Vec<(Point, Point)>,
    big_segments: Vec<usize>,
    box_cells: Cells,
    segment_cells: Cells,
}

fn span(r: &geom::Rect) -> (i64, i64, i64, i64) {
    let f = |v: f64| (v / CELL).floor() as i64;
    (f(r.x0), f(r.y0), f(r.x1), f(r.y1))
}

fn put(cells: &mut Cells, big: &mut Vec<usize>, r: &geom::Rect, i: usize) {
    let (x0, y0, x1, y1) = span(r);
    if (x1 - x0 + 1).saturating_mul(y1 - y0 + 1) > MAX_CELLS {
        big.push(i);
        return;
    }
    for cx in x0..=x1 {
        for cy in y0..=y1 {
            cells.entry((cx, cy)).or_default().push(i);
        }
    }
}

fn near(cells: &Cells, big: &[usize], r: &geom::Rect) -> BTreeSet<usize> {
    let (x0, y0, x1, y1) = span(r);
    let mut found: BTreeSet<usize> = big.iter().copied().collect();
    for cx in x0..=x1 {
        for cy in y0..=y1 {
            if let Some(list) = cells.get(&(cx, cy)) {
                found.extend(list.iter().copied());
            }
        }
    }
    found
}

impl Index {
    fn new(nodes: &[SceneNode], routes: &[&Vec<Point>]) -> Self {
        let mut index = Index {
            boxes: Vec::new(),
            big_boxes: Vec::new(),
            segments: Vec::new(),
            big_segments: Vec::new(),
            box_cells: BTreeMap::new(),
            segment_cells: BTreeMap::new(),
        };
        for n in nodes {
            let r = rect_of(&n.bounds);
            let i = index.boxes.len();
            index.boxes.push((n.node.id.clone(), r));
            put(&mut index.box_cells, &mut index.big_boxes, &r, i);
        }
        for points in routes {
            for w in points.windows(2) {
                let r = geom::Rect {
                    x0: w[0].x.min(w[1].x),
                    y0: w[0].y.min(w[1].y),
                    x1: w[0].x.max(w[1].x),
                    y1: w[0].y.max(w[1].y),
                };
                let i = index.segments.len();
                index.segments.push((w[0].clone(), w[1].clone()));
                put(&mut index.segment_cells, &mut index.big_segments, &r, i);
            }
        }
        index
    }
}

fn overlaps(a: &geom::Rect, b: &geom::Rect) -> bool {
    a.x0 < b.x1 && a.x1 > b.x0 && a.y0 < b.y1 && a.y1 > b.y0
}

struct Candidate {
    points: Vec<Point>,
    tip: Point,
    border: Point,
    side: Side,
}

/// Where the count is written: beyond the free end of the segment, on the side it points to.
fn label_box(c: &Candidate, count: usize) -> Rect {
    let width = count.to_string().chars().count() as f64 * 6.5 + 8.;
    let t = &c.tip;
    let (x, y) = match c.side {
        Side::Right => (t.x + 3., t.y - 7.),
        Side::Left => (t.x - 3. - width, t.y - 7.),
        Side::Top => (t.x - width / 2., t.y - 17.),
        Side::Bottom => (t.x - width / 2., t.y + 3.),
    };
    Rect {
        x,
        y,
        width,
        height: 14.,
    }
}

/// Places the open ends of `ends` on `scene` and widens its bounds to hold them. An end of a member the scene does not draw is
/// drawn at the collapsed container that stands for it, and left out when there is none (hidden). Call it once per scene.
pub fn attach(scene: &mut Scene, snapshot: &Snapshot, ends: &[BoundaryEnd]) {
    if ends.is_empty() {
        return;
    }
    let graph = &snapshot.graph;
    let source = snapshot.source_graph.as_deref().unwrap_or(graph);
    let drawn: BTreeMap<&str, usize> = scene
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.node.id.as_str(), i))
        .collect();
    let hidden_kinds: BTreeSet<&str> = snapshot
        .options
        .hidden
        .edge_kinds
        .iter()
        .map(String::as_str)
        .collect();
    // Where each end is drawn: the member, else the collapsed container above it in the source.
    let parent: BTreeMap<&str, &str> =
        if ends.iter().any(|e| !drawn.contains_key(e.member.as_str())) {
            source
                .nodes
                .iter()
                .filter_map(|n| Some((n.id.as_str(), n.parent_id.as_deref()?)))
                .collect()
        } else {
            BTreeMap::new()
        };
    struct Group {
        count: usize,
        kinds: BTreeSet<String>,
        far: BTreeSet<String>,
        members: BTreeSet<String>,
    }
    let mut groups: BTreeMap<(String, OpenEndDirection, OpenEndKind), Group> = BTreeMap::new();
    for e in ends {
        if hidden_kinds.contains(e.kind.as_str()) {
            continue;
        }
        let mut at = e.member.as_str();
        let mut hops = 0usize;
        let node = loop {
            if let Some(&i) = drawn.get(at) {
                if at == e.member || scene.nodes[i].collapsed {
                    break Some(at);
                }
            }
            hops += 1;
            match parent.get(at) {
                Some(p) if hops <= parent.len() => at = p,
                _ => break None,
            }
        };
        let Some(node) = node else { continue };
        let g = groups
            .entry((node.to_string(), e.direction, e.end))
            .or_insert_with(|| Group {
                count: 0,
                kinds: BTreeSet::new(),
                far: BTreeSet::new(),
                members: BTreeSet::new(),
            });
        g.count += 1;
        g.kinds.insert(e.kind.clone());
        if let Some(o) = &e.other {
            g.far.insert(o.clone());
        }
        if node != e.member {
            g.members.insert(e.member.clone());
        }
    }
    if groups.is_empty() {
        return;
    }
    let routes: Vec<&Vec<Point>> = scene.routes.iter().map(|r| &r.points).collect();
    let index = Index::new(&scene.nodes, &routes);
    let mut placed: Vec<(Point, Point)> = scene
        .hub_refs
        .iter()
        .filter(|r| r.points.len() == 2)
        .map(|r| (r.points[0].clone(), r.points[1].clone()))
        .collect();
    let mut out: Vec<SceneOpenEnd> = Vec::new();
    let mut conflicts: Vec<SceneConflict> = Vec::new();
    for ((node_id, direction, end), g) in &groups {
        let node = &scene.nodes[drawn[node_id.as_str()]];
        let b = &node.bounds;
        let area = node.node.parent_id.as_deref();
        let orientation = direction_for(graph, area)
            .orientation()
            .unwrap_or(Orientation::Lr);
        // The boxes above the node are not obstacles; the segment stays in the content area of its parent.
        let mut ancestors: BTreeSet<&str> = BTreeSet::new();
        let mut at = area;
        while let Some(p) = at {
            if !ancestors.insert(p) {
                break;
            }
            at = drawn
                .get(p)
                .and_then(|&k| scene.nodes[k].node.parent_id.as_deref());
        }
        let content = area.and_then(|p| drawn.get(p)).map(|&k| {
            let r = &scene.nodes[k].bounds;
            let rules = crate::GeometryRules::default();
            geom::Rect {
                x0: r.x + rules.padding,
                y0: r.y + rules.header,
                x1: r.x + r.width - rules.padding,
                y1: r.y + r.height - rules.padding,
            }
        });
        // A box that is not a rectangle has no border at the other slots: its middle only.
        let slots: &[f64] = if node.node.shape == NodeShape::Rect {
            &SLOTS
        } else {
            &SLOTS[..1]
        };
        let candidate = |side: Side, slot: f64, len: f64| -> Candidate {
            let (border, tip) = match side {
                Side::Right | Side::Left => {
                    let y = b.y + b.height * slot;
                    let (x, dx) = if side == Side::Right {
                        (b.x + b.width, len)
                    } else {
                        (b.x, -len)
                    };
                    (Point { x, y }, Point { x: x + dx, y })
                }
                Side::Top | Side::Bottom => {
                    let x = b.x + b.width * slot;
                    let (y, dy) = if side == Side::Bottom {
                        (b.y + b.height, len)
                    } else {
                        (b.y, -len)
                    };
                    (Point { x, y }, Point { x, y: y + dy })
                }
            };
            let points = match direction {
                OpenEndDirection::Out => vec![border.clone(), tip.clone()],
                OpenEndDirection::In => vec![tip.clone(), border.clone()],
            };
            Candidate {
                points,
                tip,
                border,
                side,
            }
        };
        // (cannot be placed, lines it meets): the first is a hard rule, the second is compared before the order of sides.
        let assess = |c: &Candidate| -> (bool, usize) {
            let t = geom::Rect {
                x0: c.border.x.min(c.tip.x) - 1.,
                y0: c.border.y.min(c.tip.y) - 1.,
                x1: c.border.x.max(c.tip.x) + 1.,
                y1: c.border.y.max(c.tip.y) + 1.,
            };
            let around = t.inflate(CLEARANCE + 1.);
            let mut bad = near(&index.box_cells, &index.big_boxes, &around)
                .into_iter()
                .any(|k| {
                    let (id, r) = &index.boxes[k];
                    id != node_id
                        && !ancestors.contains(id.as_str())
                        && overlaps(&t, &r.inflate(CLEARANCE))
                });
            // The count's box is held to the same rules: no box hit, inside the content area.
            let l = rect_of(&label_box(c, g.count));
            let around_label = l.inflate(CLEARANCE + 1.);
            bad |= near(&index.box_cells, &index.big_boxes, &around_label)
                .into_iter()
                .any(|k| {
                    let (id, r) = &index.boxes[k];
                    id != node_id
                        && !ancestors.contains(id.as_str())
                        && overlaps(&l, &r.inflate(CLEARANCE))
                });
            if let Some(content) = &content {
                bad |= l.x0 < content.x0
                    || l.x1 > content.x1
                    || l.y0 < content.y0
                    || l.y1 > content.y1;
                bad |= c.tip.x < content.x0 + 1.
                    || c.tip.x > content.x1 - 1.
                    || c.tip.y < content.y0 + 1.
                    || c.tip.y > content.y1 - 1.;
            }
            bad |= placed.iter().any(|(p, q)| {
                let other = geom::Rect {
                    x0: p.x.min(q.x),
                    y0: p.y.min(q.y),
                    x1: p.x.max(q.x),
                    y1: p.y.max(q.y),
                };
                overlaps(&t, &other.inflate(SEPARATION))
            });
            let crossings = near(&index.segment_cells, &index.big_segments, &around)
                .into_iter()
                .filter(|&k| {
                    let (p, q) = &index.segments[k];
                    geom::clip(p, q, &t.inflate(1.)).is_some()
                })
                .count();
            (bad, crossings)
        };
        let mut best: Option<((bool, usize, usize, usize, usize), Candidate)> = None;
        for (si, side) in sides(orientation, *direction).into_iter().enumerate() {
            for (li, len) in LENGTHS.into_iter().enumerate() {
                for (ki, slot) in slots.iter().enumerate() {
                    let c = candidate(side, *slot, len);
                    let (bad, crossings) = assess(&c);
                    let key = (bad, crossings, si, li, ki);
                    if best.as_ref().is_none_or(|(k, _)| key < *k) {
                        best = Some((key, c));
                    }
                }
            }
        }
        let (key, mut chosen) = best.expect("there is always a candidate");
        if key.0 {
            // Nothing is free: the shortest segment in the middle of the first side, and the drawing says so.
            chosen = candidate(sides(orientation, *direction)[0], SLOTS[0], LAST_RESORT);
            conflicts.push(SceneConflict {
                kind: "open-end-through-node".into(),
                nodes: vec![node_id.clone()],
                routes: vec![],
                reason: format!(
                    "No free room next to {node_id} for the open end ({} edges across the scope's cut)",
                    g.count
                ),
            });
        }
        placed.push((chosen.border.clone(), chosen.tip.clone()));
        let label = label_box(&chosen, g.count);
        let (way, how) = (
            match direction {
                OpenEndDirection::Out => "out",
                OpenEndDirection::In => "in",
            },
            match end {
                OpenEndKind::Stub => "stub",
                OpenEndKind::Unresolved => "unresolved",
                OpenEndKind::NoTarget => "noTarget",
            },
        );
        out.push(SceneOpenEnd {
            id: format!("open:{node_id}:{way}:{how}"),
            node: node_id.clone(),
            direction: *direction,
            end: *end,
            count: g.count,
            kinds: g.kinds.iter().cloned().collect(),
            far_ends: g.far.iter().take(FAR_ENDS_LISTED).cloned().collect(),
            far_end_count: g.far.len(),
            members: g.members.iter().cloned().collect(),
            points: chosen.points,
            label,
        });
    }
    // The bounds hold what is drawn, with the margin they had.
    let (mut left, mut top) = (scene.bounds.x + 30., scene.bounds.y + 30.);
    let (mut right, mut bottom) = (
        scene.bounds.x + scene.bounds.width - 30.,
        scene.bounds.y + scene.bounds.height - 30.,
    );
    for o in &out {
        for p in &o.points {
            left = left.min(p.x);
            top = top.min(p.y);
            right = right.max(p.x);
            bottom = bottom.max(p.y);
        }
        left = left.min(o.label.x);
        top = top.min(o.label.y);
        right = right.max(o.label.x + o.label.width);
        bottom = bottom.max(o.label.y + o.label.height);
    }
    scene.bounds = Rect {
        x: left - 30.,
        y: top - 30.,
        width: right - left + 60.,
        height: bottom - top + 60.,
    };
    scene.conflicts.extend(conflicts);
    scene.open_ends = out;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build_scene;
    use serde_json::json;

    /// A member boxed in on all four sides by its neighbours (4 apart) inside a tight parent: no side has room for a segment.
    fn boxed_in() -> Snapshot {
        let node = |id: &str, parent: Option<&str>| json!({"id": id, "kind": "symbol", "label": id, "parentId": parent});
        let b = |x: f64, y: f64, w: f64, h: f64| json!({"x": x, "y": y, "width": w, "height": h});
        serde_json::from_value(json!({
            "schemaVersion": 1,
            "engineVersion": arqlet_model::ENGINE_VERSION,
            "revision": 1,
            "layoutVersion": 1,
            "graph": {"nodes": [
                {"id": "p", "kind": "container", "label": "p", "parentId": null},
                node("m", Some("p")), node("l", Some("p")), node("r", Some("p")),
                node("t", Some("p")), node("b", Some("p")),
            ], "edges": []},
            "boxes": {
                "p": b(0., 0., 200., 200.),
                "m": b(80., 90., 40., 30.),
                "l": b(12., 36., 64., 152.),
                "r": b(124., 36., 64., 152.),
                "t": b(76., 36., 48., 50.),
                "b": b(76., 124., 48., 64.),
            },
            "routes": [],
            "recomputedContainers": [],
            "omittedUnresolvedEdges": 0
        }))
        .unwrap()
    }

    fn ends() -> Vec<BoundaryEnd> {
        let end = |direction| BoundaryEnd {
            edge: format!("e-{direction:?}"),
            kind: "calls".into(),
            member: "m".into(),
            direction,
            end: OpenEndKind::Unresolved,
            other: Some("ghost".into()),
        };
        vec![end(OpenEndDirection::In), end(OpenEndDirection::Out)]
    }

    fn placed(ends: &[BoundaryEnd]) -> Scene {
        let snapshot = boxed_in();
        let mut scene = build_scene(&snapshot).unwrap();
        attach(&mut scene, &snapshot, ends);
        scene
    }

    #[test]
    fn a_member_boxed_in_keeps_a_short_stub_in_logical_direction_and_reports_the_conflict() {
        let scene = placed(&ends());
        let found: Vec<&SceneConflict> = scene
            .conflicts
            .iter()
            .filter(|c| c.kind == "open-end-through-node")
            .collect();
        assert_eq!(
            found.len(),
            2,
            "one conflict per segment: {:?}",
            scene.conflicts
        );
        assert!(found.iter().all(|c| c.nodes == vec!["m".to_string()]));
        assert_eq!(scene.open_ends.len(), 2);
        let m = &scene
            .nodes
            .iter()
            .find(|n| n.node.id == "m")
            .unwrap()
            .bounds;
        for o in &scene.open_ends {
            assert_eq!(o.points.len(), 2);
            let (border, tip) = match o.direction {
                // Logical direction: out runs from the border to the free end, in from the free end to the border.
                OpenEndDirection::Out => (&o.points[0], &o.points[1]),
                OpenEndDirection::In => (&o.points[1], &o.points[0]),
            };
            let length = ((tip.x - border.x).powi(2) + (tip.y - border.y).powi(2)).sqrt();
            assert_eq!(length, LAST_RESORT, "{}", o.id);
            // The border point is on the member; left to right, out leaves on the right and in arrives from the left.
            assert_eq!(border.y, m.y + m.height / 2.);
            match o.direction {
                OpenEndDirection::Out => {
                    assert_eq!(border.x, m.x + m.width);
                    assert_eq!(tip.x, border.x + LAST_RESORT);
                }
                OpenEndDirection::In => {
                    assert_eq!(border.x, m.x);
                    assert_eq!(tip.x, border.x - LAST_RESORT);
                }
            }
        }
    }

    #[test]
    fn the_fallback_is_deterministic_and_independent_of_the_input_order() {
        let mut reversed = ends();
        reversed.reverse();
        let a = placed(&ends());
        let b = placed(&ends());
        let c = placed(&reversed);
        let show =
            |s: &Scene| serde_json::to_string(&(&s.open_ends, &s.conflicts, &s.bounds)).unwrap();
        assert_eq!(show(&a), show(&b));
        assert_eq!(show(&a), show(&c));
    }
}
