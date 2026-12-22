//! Provisional (#1072, `LayoutOptions::align_ports`): removes the jogs in front of ports. A route whose last segment steps
//! a few units sideways between the stub of its port and its track (stub, short step, track: two bends) gets its port moved to
//! the track, so the route runs straight into the port. The port stays on its side and in its place in the order of the
//! ports of that side, keeps a gap to its neighbours of at least the smaller of its old gap and `PORT_GAP`, and stays clear of
//! the corners; the moved segment must stay clear of every other route and of every other leaf node. Ports named by the graph
//! (explicit), of containers and of shapes other than a rectangle stay where they are.
use arqlet_model::{Point, PortSide, ResolvedPort, Snapshot};
use arqlet_scene::geom::{clip_length, dedupe, enters, Rect, EPS};
use arqlet_scene::metrics::{JOG_LENGTH, PORT_GAP};
use std::collections::{BTreeMap, BTreeSet};

/// How far from a corner of its node a port stays.
const CORNER: f64 = 8.;
/// How close to the moved segment another route may run.
const CLEAR: f64 = 1.;
/// Rounds over all routes: moving a port can make room for another.
const ROUNDS: usize = 2;

pub(crate) fn axis(side: PortSide) -> (f64, f64) {
    match side {
        PortSide::Left => (-1., 0.),
        PortSide::Right => (1., 0.),
        PortSide::Top => (0., -1.),
        PortSide::Bottom => (0., 1.),
    }
}

/// The position of a port along its side.
pub(crate) fn along(side: PortSide, p: &Point) -> f64 {
    match side {
        PortSide::Left | PortSide::Right => p.y,
        PortSide::Top | PortSide::Bottom => p.x,
    }
}

pub(crate) fn at(side: PortSide, base: &Point, c: f64) -> Point {
    match side {
        PortSide::Left | PortSide::Right => Point { x: base.x, y: c },
        PortSide::Top | PortSide::Bottom => Point { x: c, y: base.y },
    }
}

/// Moves the ports of jogs to their tracks. Returns the number of ports moved.
pub(crate) fn align_ports(snapshot: &mut Snapshot) -> usize {
    // A drawing the scene pulls taut (a routing style) is not the routes as built.
    if snapshot.graph.default_routing.is_some() || !snapshot.graph.container_routing.is_empty() {
        return 0;
    }
    let drawing = crate::published_drawing(snapshot);
    // Leaf nodes a moved segment must not enter, and the nodes whose ports may move (plain rectangles, no containers).
    let leaves: Vec<(&str, Rect)> = drawing
        .nodes
        .iter()
        .filter(|n| !n.container)
        .map(|n| {
            (
                n.id.as_str(),
                Rect {
                    x0: n.x,
                    y0: n.y,
                    x1: n.x + n.width,
                    y1: n.y + n.height,
                },
            )
        })
        .collect();
    let plain: BTreeMap<&str, Rect> = drawing
        .nodes
        .iter()
        .filter(|n| !n.container && n.shape == arqlet_model::NodeShape::Rect && n.corners.is_none())
        .map(|n| {
            (
                n.id.as_str(),
                Rect {
                    x0: n.x,
                    y0: n.y,
                    x1: n.x + n.width,
                    y1: n.y + n.height,
                },
            )
        })
        .collect();
    let drawn: Vec<usize> = (0..snapshot.routes.len())
        .filter(|&i| snapshot.routes[i].bundle_of.is_none())
        .collect();
    let edges: BTreeMap<&str, (&str, &str)> = snapshot
        .graph
        .edges
        .iter()
        .filter_map(|e| Some((e.id.as_str(), (e.source.as_str(), e.target.as_deref()?))))
        .collect();
    let mut points: Vec<Vec<Point>> = snapshot.routes.iter().map(|r| r.points.clone()).collect();
    let mut ports = std::mem::take(&mut snapshot.resolved_ports);
    let port_of: BTreeMap<(String, String), usize> = ports
        .iter()
        .enumerate()
        .map(|(i, p)| ((p.edge_id.clone(), p.endpoint.clone()), i))
        .collect();
    let mut sides: BTreeMap<(String, u8), Vec<usize>> = BTreeMap::new();
    for (i, p) in ports.iter().enumerate() {
        sides
            .entry((p.node_id.clone(), p.side as u8))
            .or_default()
            .push(i);
    }
    let mut changed = BTreeSet::new();
    let mut moved = 0;
    for _ in 0..ROUNDS {
        let mut progress = false;
        for &r in &drawn {
            let id = snapshot.routes[r].id.as_str();
            let Some(&(source, target)) = edges.get(id) else {
                continue;
            };
            if source == target {
                continue;
            }
            for (endpoint, last) in [("source", false), ("target", true)] {
                let Some(&pi) = port_of.get(&(id.to_string(), endpoint.to_string())) else {
                    continue;
                };
                let port = &ports[pi];
                let Some(node) = plain.get(port.node_id.as_str()) else {
                    continue;
                };
                if port.explicit || !port.stands_for.is_empty() {
                    continue;
                }
                let Some(found) = jog(&points[r], last, port) else {
                    continue;
                };
                let neighbours: Vec<f64> = sides[&(port.node_id.clone(), port.side as u8)]
                    .iter()
                    .filter(|&&q| q != pi)
                    .map(|&q| along(port.side, &ports[q].position))
                    .collect();
                if !fits(port, node, found.to, &neighbours)
                    || !clear(&found, port, r, &points, &leaves)
                {
                    continue;
                }
                let new_port = at(port.side, &port.position, found.to);
                points[r] = found.points;
                ports[pi].position = new_port;
                changed.insert(r);
                moved += 1;
                progress = true;
            }
        }
        if !progress {
            break;
        }
    }
    snapshot.resolved_ports = ports;
    for r in changed {
        snapshot.routes[r].points = points[r].clone();
    }
    moved
}

/// A jog at one end of a route: the route without it, and where its port goes along the side.
struct Jog {
    points: Vec<Point>,
    /// The new position of the port along its side.
    to: f64,
    /// The segment that is new: from the new port position to the old end of the stub.
    segment: (Point, Point),
}

/// The jog at the port end of a route (its first points, or its last when `last`): the stub leaves the port, a step shorter
/// than `JOG_LENGTH` runs along the side, and the track continues in the direction of the stub.
fn jog(points: &[Point], last: bool, port: &ResolvedPort) -> Option<Jog> {
    let mut route = dedupe(points);
    if last {
        route.reverse();
    }
    if route.len() < 4
        || (route[0].x - port.position.x).abs() > EPS
        || (route[0].y - port.position.y).abs() > EPS
    {
        return None;
    }
    let (p0, p1, p2, p3) = (&route[0], &route[1], &route[2], &route[3]);
    let (nx, ny) = axis(port.side);
    let (s0, s1, s2) = (
        (p1.x - p0.x, p1.y - p0.y),
        (p2.x - p1.x, p2.y - p1.y),
        (p3.x - p2.x, p3.y - p2.y),
    );
    // The stub leaves the port outwards, the step runs along the side, the track goes on outwards.
    let outward = |s: (f64, f64)| s.0 * nx + s.1 * ny > EPS && (s.0 * ny - s.1 * nx).abs() < EPS;
    let step = s1.0 * ny - s1.1 * nx;
    if !outward(s0) || !outward(s2) || (s1.0 * nx + s1.1 * ny).abs() > EPS {
        return None;
    }
    if step.abs() < EPS || step.abs() >= JOG_LENGTH {
        return None;
    }
    let to = along(port.side, p2);
    let moved = at(port.side, p0, to);
    let mut out = vec![moved.clone()];
    out.extend(route[3..].iter().cloned());
    if last {
        out.reverse();
    }
    Some(Jog {
        points: out,
        to,
        segment: (
            moved,
            Point {
                x: if nx == 0. { to } else { p1.x },
                y: if ny == 0. { to } else { p1.y },
            },
        ),
    })
}

/// Whether the port may take the place `to` along its side: away from the corners, in its place in the order and not closer
/// to a neighbour than before or `PORT_GAP`.
pub(crate) fn fits(port: &ResolvedPort, node: &Rect, to: f64, neighbours: &[f64]) -> bool {
    let from = along(port.side, &port.position);
    let (lo, hi) = match port.side {
        PortSide::Left | PortSide::Right => (node.y0, node.y1),
        PortSide::Top | PortSide::Bottom => (node.x0, node.x1),
    };
    if to < lo + CORNER || to > hi - CORNER {
        return false;
    }
    neighbours.iter().all(|&q| {
        let (before, after) = (q - from, q - to);
        before.abs() > EPS && before * after > 0. && after.abs() >= before.abs().min(PORT_GAP)
    })
}

/// Whether the new segment stays out of every other leaf node and clear of every other route.
fn clear(
    jog: &Jog,
    port: &ResolvedPort,
    route: usize,
    points: &[Vec<Point>],
    leaves: &[(&str, Rect)],
) -> bool {
    let (a, b) = &jog.segment;
    let band = Rect {
        x0: a.x.min(b.x) - CLEAR,
        y0: a.y.min(b.y) - CLEAR,
        x1: a.x.max(b.x) + CLEAR,
        y1: a.y.max(b.y) + CLEAR,
    };
    leaves
        .iter()
        .filter(|(id, _)| *id != port.node_id)
        .all(|(_, r)| !enters(a, b, r))
        && points.iter().enumerate().all(|(i, other)| {
            i == route
                || other
                    .windows(2)
                    .all(|s| clip_length(&s[0], &s[1], &band) <= EPS)
        })
}
