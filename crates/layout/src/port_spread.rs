//! Provisional (#1072, `LayoutOptions::spread_ports`): ports of one side of a node that are closer than `PORT_GAP` are moved
//! apart, each with the first segment of its route (the line from the port to the first bend moves along the side; the rest of
//! the route stays). The later port of a close pair moves on to `PORT_GAP` from its neighbour, or the earlier one back when
//! the side ends there. A move is kept when the port stays away from the corners and in its place in the order, no neighbour
//! comes closer than before or `PORT_GAP`, the second segment of the route keeps its direction and at least `STUB` or its old
//! length, and the route has no more crossing points, line-node hits, shared lines, near-node segments, near-parallel runs
//! (measured with a track distance of `RUN_GAP`) or bends. Ports named by the graph (explicit), of containers and of shapes
//! other than a rectangle stay where they are.
use crate::port_align::{along, at, fits};
use crate::port_order::{from_port, moved};
use crate::track_uncross::{with_points, Measure};
use arqlet_model::{NodeShape, ResolvedPort, Snapshot};
use arqlet_scene::geom::{dist, Rect, EPS};
use arqlet_scene::metrics::{Drawing, PORT_GAP, RUN_GAP};
use std::collections::{BTreeMap, BTreeSet};

/// The segment after the moved one keeps at least this length, or its old length when it was shorter.
const STUB: f64 = 12.;
/// Rounds over all sides: a move can make room for another.
const ROUNDS: usize = 2;

/// The drawing, the ports and the sides the port passes work on (#1072, #1094).
pub(crate) struct Sides {
    pub(crate) drawing: Drawing,
    /// The leaf nodes that are plain rectangles: the only ones whose ports may move.
    pub(crate) plain: BTreeMap<String, Rect>,
    pub(crate) edge_index: BTreeMap<String, usize>,
    pub(crate) ports: Vec<ResolvedPort>,
    /// Every port of a side counts as a neighbour; the ones that may move are those of plain nodes and automatic ports.
    pub(crate) groups: BTreeMap<(String, u8), Vec<usize>>,
}

impl Sides {
    /// `None` for a drawing the scene pulls taut (a routing style): that is not the routes as built.
    pub(crate) fn new(snapshot: &Snapshot) -> Option<Sides> {
        if snapshot.graph.default_routing.is_some() || !snapshot.graph.container_routing.is_empty()
        {
            return None;
        }
        let mut drawing = crate::published_drawing(snapshot);
        // The quality gate counts the members of a bus like any other routes: so does this pass.
        drawing.buses.clear();
        drawing.track_spacing = RUN_GAP;
        let plain: BTreeMap<String, Rect> = drawing
            .nodes
            .iter()
            .filter(|n| !n.container && n.shape == NodeShape::Rect && n.corners.is_none())
            .map(|n| {
                (
                    n.id.clone(),
                    Rect {
                        x0: n.x,
                        y0: n.y,
                        x1: n.x + n.width,
                        y1: n.y + n.height,
                    },
                )
            })
            .collect();
        let edge_index: BTreeMap<String, usize> = drawing
            .edges
            .iter()
            .enumerate()
            .map(|(i, e)| (e.id.clone(), i))
            .collect();
        let ports = snapshot.resolved_ports.clone();
        let mut groups: BTreeMap<(String, u8), Vec<usize>> = BTreeMap::new();
        for (i, p) in ports.iter().enumerate() {
            groups
                .entry((p.node_id.clone(), p.side as u8))
                .or_default()
                .push(i);
        }
        Some(Sides {
            drawing,
            plain,
            edge_index,
            ports,
            groups,
        })
    }

    /// Keeps the moves when the shared metric does not see everything the engine reports (a route through the header of a
    /// container): with a new conflict of that kind nothing is changed.
    pub(crate) fn commit(self, snapshot: &mut Snapshot) -> bool {
        let known: BTreeSet<(String, String)> = crate::labels::route_node_conflicts(snapshot)
            .into_iter()
            .collect();
        let mut trial = with_points(snapshot, &self.drawing);
        trial.resolved_ports = self.ports;
        if crate::labels::route_node_conflicts(&trial)
            .into_iter()
            .any(|c| !known.contains(&c))
        {
            return false;
        }
        *snapshot = trial;
        true
    }
}

/// Spreads ports as the module comment says. Returns the number of ports moved.
pub(crate) fn spread_ports(snapshot: &mut Snapshot) -> usize {
    let Some(mut sides) = Sides::new(snapshot) else {
        return 0;
    };
    let Sides {
        drawing,
        plain,
        edge_index,
        ports,
        groups,
    } = &mut sides;
    let base = drawing.clone();
    let mut measure = Measure::new(&base);
    let mut moved_ports = 0;
    for _ in 0..ROUNDS {
        let mut progress = false;
        for group in groups.values() {
            let mut order = group.clone();
            order.sort_by(|&a, &b| {
                let side = ports[a].side;
                along(side, &ports[a].position).total_cmp(&along(side, &ports[b].position))
            });
            for k in 1..order.len() {
                let (prev, cur) = (order[k - 1], order[k]);
                let side = ports[cur].side;
                let (pa, pb) = (
                    along(side, &ports[prev].position),
                    along(side, &ports[cur].position),
                );
                if pb - pa < EPS || pb - pa >= PORT_GAP {
                    continue;
                }
                // The later port moves on, else the earlier one moves back.
                for (port, to) in [(cur, pa + PORT_GAP), (prev, pb - PORT_GAP)] {
                    if try_move(
                        drawing,
                        &mut measure,
                        ports,
                        plain,
                        edge_index,
                        &order,
                        port,
                        to,
                    ) {
                        moved_ports += 1;
                        progress = true;
                        break;
                    }
                }
            }
        }
        if !progress {
            break;
        }
    }
    if moved_ports == 0 {
        return 0;
    }
    if sides.commit(snapshot) {
        moved_ports
    } else {
        0
    }
}

/// Moves `port` to `to` along its side with the first segment of its route, when that is allowed (module comment).
pub(crate) fn try_move(
    drawing: &mut Drawing,
    measure: &mut Measure,
    ports: &mut [ResolvedPort],
    plain: &BTreeMap<String, Rect>,
    edge_index: &BTreeMap<String, usize>,
    group: &[usize],
    port: usize,
    to: f64,
) -> bool {
    let p = &ports[port];
    let (Some(node), Some(&route)) = (plain.get(&p.node_id), edge_index.get(&p.edge_id)) else {
        return false;
    };
    if p.explicit || !p.stands_for.is_empty() {
        return false;
    }
    let last = p.endpoint == "target";
    let neighbours: Vec<f64> = group
        .iter()
        .filter(|&&q| q != port)
        .map(|&q| along(p.side, &ports[q].position))
        .collect();
    if !fits(p, node, to, &neighbours) {
        return false;
    }
    let Some(from) = from_port(&drawing.edges[route].points, last, p) else {
        return false;
    };
    let new = moved(from.clone(), last, p.side, to);
    // The second segment of the route (the one that runs along the side) keeps its direction and its length.
    let old_second = (&from[1], &from[2]);
    let mut new_from = new.clone();
    if last {
        new_from.reverse();
    }
    let new_second = (&new_from[1], &new_from[2]);
    let dot = (old_second.1.x - old_second.0.x) * (new_second.1.x - new_second.0.x)
        + (old_second.1.y - old_second.0.y) * (new_second.1.y - new_second.0.y);
    if dot <= 0. || dist(new_second.0, new_second.1) < dist(old_second.0, old_second.1).min(STUB) {
        return false;
    }
    let id = drawing.edges[route].id.clone();
    let Some(before) = measure.conflicts(&id) else {
        return false;
    };
    let points_before = measure.crossing_points(&drawing.edges, route);
    measure.set(route, &new);
    let old = std::mem::replace(&mut drawing.edges[route].points, new);
    let better = measure.crossing_points(&drawing.edges, route) <= points_before
        && measure.conflicts(&id).is_some_and(|after| {
            after[..4].iter().zip(&before[..4]).all(|(x, y)| x <= y)
                && after[4] <= before[4]
                && after[5] <= before[5]
        });
    if !better {
        measure.set(route, &old);
        drawing.edges[route].points = old;
        return false;
    }
    ports[port].position = at(ports[port].side, &ports[port].position, to);
    true
}
