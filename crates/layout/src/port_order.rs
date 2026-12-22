//! Provisional (#1072, `LayoutOptions::order_ports_by_approach`): two ports on one side of a node whose routes cross each
//! other exchange their places along the side, each with the first segment of its route (the line from the port to the first
//! bend moves to the other port's place; the rest of the route stays). That is the order of the ports by the direction their
//! routes arrive from: a route that turns left takes the port left of the one that turns right. An exchange is kept when the
//! two routes have fewer crossings and no more line-node hits, shared lines, near-node segments, near-parallel runs or bends,
//! each measured with the shared metric against every other route. Ports named by the graph (explicit), of containers and
//! of shapes other than a rectangle stay where they are.
use crate::port_align::{along, at, axis};
use crate::track_uncross::{conflicts, crossings, with_points};
use arqlet_model::{NodeShape, Point, PortSide, ResolvedPort, Snapshot};
use arqlet_scene::geom::{dedupe, EPS};
use arqlet_scene::metrics::Drawing;
use std::collections::{BTreeMap, BTreeSet};

/// Rounds over all pairs: an exchange can make another possible.
const ROUNDS: usize = 2;

/// The route with its port first (reversed for a target), when the first segment leaves the port outwards and the second
/// runs along the side: the shape whose first line can move along the side.
pub(crate) fn from_port(points: &[Point], last: bool, port: &ResolvedPort) -> Option<Vec<Point>> {
    let mut route = dedupe(points);
    if last {
        route.reverse();
    }
    if route.len() < 3 {
        return None;
    }
    let (nx, ny) = axis(port.side);
    let (s0, s1) = (
        (route[1].x - route[0].x, route[1].y - route[0].y),
        (route[2].x - route[1].x, route[2].y - route[1].y),
    );
    let outward = s0.0 * nx + s0.1 * ny > EPS && (s0.0 * ny - s0.1 * nx).abs() < EPS;
    let along_side = (s1.0 * nx + s1.1 * ny).abs() < EPS && (s1.0 * ny - s1.1 * nx).abs() > EPS;
    (outward && along_side).then_some(route)
}

/// The route (port first) with its first segment on the place `to` along the side, in the order it came in.
pub(crate) fn moved(mut route: Vec<Point>, last: bool, side: PortSide, to: f64) -> Vec<Point> {
    for i in 0..2 {
        route[i] = at(side, &route[i], to);
    }
    if last {
        route.reverse();
    }
    route
}

/// Exchanges ports as the module comment says. Returns the number of exchanges.
pub(crate) fn order_ports(snapshot: &mut Snapshot) -> usize {
    // A drawing the scene pulls taut (a routing style) is not the routes as built.
    if snapshot.graph.default_routing.is_some() || !snapshot.graph.container_routing.is_empty() {
        return 0;
    }
    let mut drawing = crate::published_drawing(snapshot);
    // The quality gate counts the members of a bus like any other routes: so does this pass.
    drawing.buses.clear();
    let plain: BTreeSet<&str> = drawing
        .nodes
        .iter()
        .filter(|n| !n.container && n.shape == NodeShape::Rect && n.corners.is_none())
        .map(|n| n.id.as_str())
        .collect();
    let edge_index: BTreeMap<String, usize> = drawing
        .edges
        .iter()
        .enumerate()
        .map(|(i, e)| (e.id.clone(), i))
        .collect();
    let mut ports = snapshot.resolved_ports.clone();
    // The ports of one side of one node that may move.
    let mut groups: BTreeMap<(String, u8), Vec<usize>> = BTreeMap::new();
    for (i, p) in ports.iter().enumerate() {
        if !p.explicit
            && p.stands_for.is_empty()
            && plain.contains(p.node_id.as_str())
            && edge_index.contains_key(&p.edge_id)
        {
            groups
                .entry((p.node_id.clone(), p.side as u8))
                .or_default()
                .push(i);
        }
    }
    let mut done = 0;
    for _ in 0..ROUNDS {
        let mut progress = false;
        for group in groups.values() {
            for (k, &i) in group.iter().enumerate() {
                for &j in &group[k + 1..] {
                    if try_exchange(&mut drawing, &mut ports, &edge_index, i, j) {
                        done += 1;
                        progress = true;
                    }
                }
            }
        }
        if !progress {
            break;
        }
    }
    if done == 0 {
        return 0;
    }
    // The shared metric does not see everything the engine reports (a route through the header of a container): with a new
    // conflict of that kind nothing is changed.
    let known: BTreeSet<(String, String)> = crate::labels::route_node_conflicts(snapshot)
        .into_iter()
        .collect();
    let mut trial = with_points(snapshot, &drawing);
    trial.resolved_ports = ports;
    if crate::labels::route_node_conflicts(&trial)
        .into_iter()
        .any(|c| !known.contains(&c))
    {
        return 0;
    }
    *snapshot = trial;
    done
}

/// Exchanges the places of the ports `i` and `j` (same node, same side) when their routes cross and the exchange is better.
fn try_exchange(
    drawing: &mut Drawing,
    ports: &mut [ResolvedPort],
    edge_index: &BTreeMap<String, usize>,
    i: usize,
    j: usize,
) -> bool {
    let (pi, pj) = (&ports[i], &ports[j]);
    let (ea, eb) = (edge_index[&pi.edge_id], edge_index[&pj.edge_id]);
    if ea == eb || crossings(&drawing.edges[ea].points, &drawing.edges[eb].points) == 0 {
        return false;
    }
    let (la, lb) = (pi.endpoint == "target", pj.endpoint == "target");
    let (Some(ra), Some(rb)) = (
        from_port(&drawing.edges[ea].points, la, pi),
        from_port(&drawing.edges[eb].points, lb, pj),
    ) else {
        return false;
    };
    let side = pi.side;
    let (ca, cb) = (along(side, &pi.position), along(side, &pj.position));
    if (ca - cb).abs() < EPS {
        return false;
    }
    let (na, nb) = (moved(ra, la, side, cb), moved(rb, lb, side, ca));
    let (ia, ib) = (drawing.edges[ea].id.clone(), drawing.edges[eb].id.clone());
    let measure = |d: &Drawing| -> Option<[usize; 6]> {
        let (x, y) = (conflicts(d, &ia)?, conflicts(d, &ib)?);
        let mut s = [0; 6];
        for k in 0..6 {
            s[k] = x[k] + y[k];
        }
        Some(s)
    };
    let Some(before) = measure(drawing) else {
        return false;
    };
    let old = (
        std::mem::replace(&mut drawing.edges[ea].points, na),
        std::mem::replace(&mut drawing.edges[eb].points, nb),
    );
    let better = measure(drawing).is_some_and(|after| {
        after[3] < before[3]
            && after[..3].iter().zip(&before[..3]).all(|(a, b)| a <= b)
            && after[4] <= before[4]
            && after[5] <= before[5]
    });
    if !better {
        drawing.edges[ea].points = old.0;
        drawing.edges[eb].points = old.1;
        return false;
    }
    ports[i].position = at(side, &ports[i].position, cb);
    ports[j].position = at(side, &ports[j].position, ca);
    true
}
