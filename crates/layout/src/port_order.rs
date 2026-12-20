//! Provisional (#1021, `portPlacement: peers`): the order of the automatic ports on a node side, read from the routes.
//!
//! The layered plan orders the ports of a side by the places of the elements the edges go to next. The routes then run to
//! those places through channels whose tracks are chosen later, and two routes that leave one side can cross although
//! swapping their ports would not: an edge that runs sideways on a track near the node must leave by the port nearer the
//! way it goes than an edge whose run is farther out, or its upright segment crosses the nearer run. This reads that order
//! from the routes and hands out the places of the side's ports again in it.

use arqlet_model::{Point, PortSide, ResolvedPort, Route};
use std::collections::{BTreeMap, BTreeSet};

/// The length of a stub (`ports::outward`): a route that stays within it of its port's place goes straight.
const STUB: f64 = 20.;

/// The place of a port along its side, and its distance from the side, in the frame of the routes.
fn along(side: PortSide, p: &Point) -> f64 {
    match side {
        PortSide::Left | PortSide::Right => p.y,
        PortSide::Top | PortSide::Bottom => p.x,
    }
}

fn normal(side: PortSide, p: &Point) -> f64 {
    match side {
        PortSide::Left | PortSide::Right => p.x,
        PortSide::Top | PortSide::Bottom => p.y,
    }
}

/// Where a route goes from its port: `0` sideways to smaller places along the side, `1` straight, `2` to larger ones, and
/// the distance from the side of the run that goes sideways (for a straight route: the place of its other end).
fn heading(side: PortSide, route: &[Point], at_source: bool) -> (u8, f64) {
    let points: Vec<&Point> = if at_source {
        route.iter().collect()
    } else {
        route.iter().rev().collect()
    };
    let (a0, n0) = (along(side, points[0]), normal(side, points[0]));
    for k in 1..points.len() {
        let delta = along(side, points[k]) - a0;
        if delta.abs() > STUB {
            let level = (normal(side, points[k - 1]) - n0).abs();
            return (if delta < 0. { 0 } else { 2 }, level);
        }
    }
    (1, along(side, points[points.len() - 1]))
}

/// Whether the polylines cross properly (a shared end point or a touch does not count).
fn cross(a: &[Point], b: &[Point]) -> bool {
    let side =
        |p: &Point, q: &Point, r: &Point| (q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x);
    a.windows(2).any(|s| {
        b.windows(2).any(|t| {
            let (d1, d2) = (side(&s[0], &s[1], &t[0]), side(&s[0], &s[1], &t[1]));
            let (d3, d4) = (side(&t[0], &t[1], &s[0]), side(&t[0], &t[1], &s[1]));
            d1 * d2 < -1e-9 && d3 * d4 < -1e-9
        })
    })
}

/// The sides whose ports are in another order than their routes call for, and cross at the node: for each, the new place
/// along the side of every one of its ports (by the index of the port). Order along the side: the ports whose routes go to
/// smaller places first, the nearer their run to the node the earlier; then the straight ones by where they end; then the
/// ones that go to larger places, the farther their run from the node the earlier. Explicit ports, the ports of self-loops
/// and the ports of a side whose ports do not lie on one line (a circle) are left out. The sides come in the order of their
/// node and side.
pub(crate) fn by_routes(ports: &[ResolvedPort], routes: &[Route]) -> Vec<Vec<(usize, f64)>> {
    let routes: BTreeMap<&str, &[Point]> = routes
        .iter()
        .filter(|r| r.bundle_of.is_none() && r.points.len() >= 2)
        .map(|r| (r.id.as_str(), r.points.as_slice()))
        .collect();
    let mut first_node: BTreeMap<&str, &str> = BTreeMap::new();
    let mut loops: BTreeSet<&str> = BTreeSet::new();
    for p in ports {
        match first_node.get(p.edge_id.as_str()) {
            None => {
                first_node.insert(p.edge_id.as_str(), p.node_id.as_str());
            }
            Some(node) if *node == p.node_id => {
                loops.insert(p.edge_id.as_str());
            }
            Some(_) => {}
        }
    }
    let mut groups: BTreeMap<(&str, u8), Vec<usize>> = BTreeMap::new();
    for (i, p) in ports.iter().enumerate() {
        if p.explicit
            || !routes.contains_key(p.edge_id.as_str())
            || loops.contains(p.edge_id.as_str())
            || !matches!(p.endpoint.as_str(), "source" | "target")
        {
            continue;
        }
        groups
            .entry((p.node_id.as_str(), p.side as u8))
            .or_default()
            .push(i);
    }
    let mut changes = Vec::new();
    for indices in groups.values().filter(|g| g.len() > 1) {
        let side = ports[indices[0]].side;
        let line = normal(side, &ports[indices[0]].position);
        if indices
            .iter()
            .any(|&i| (normal(side, &ports[i].position) - line).abs() > 1e-6)
        {
            continue;
        }
        // Only a side where two of the routes cross is worth a new drawing.
        let crossing = indices.iter().enumerate().any(|(n, &i)| {
            indices[n + 1..].iter().any(|&j| {
                ports[i].edge_id != ports[j].edge_id
                    && cross(
                        routes[ports[i].edge_id.as_str()],
                        routes[ports[j].edge_id.as_str()],
                    )
            })
        });
        if !crossing {
            continue;
        }
        let mut places: Vec<f64> = indices
            .iter()
            .map(|&i| along(side, &ports[i].position))
            .collect();
        places.sort_by(f64::total_cmp);
        let mut order: Vec<(u8, f64, usize)> = indices
            .iter()
            .map(|&i| {
                let p = &ports[i];
                let (class, value) =
                    heading(side, routes[p.edge_id.as_str()], p.endpoint == "source");
                (class, if class == 2 { -value } else { value }, i)
            })
            .collect();
        order.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.total_cmp(&b.1))
                .then_with(|| ports[a.2].edge_id.cmp(&ports[b.2].edge_id))
                .then_with(|| ports[a.2].endpoint.cmp(&ports[b.2].endpoint))
        });
        let moved: Vec<(usize, f64)> = order
            .iter()
            .enumerate()
            .filter(|(rank, (_, _, i))| {
                (along(side, &ports[*i].position) - places[*rank]).abs() > 1e-9
            })
            .map(|(rank, (_, _, i))| (*i, places[rank]))
            .collect();
        if !moved.is_empty() {
            changes.push(moved);
        }
    }
    changes
}
