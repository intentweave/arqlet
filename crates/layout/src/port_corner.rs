//! Provisional (#1094, `LayoutOptions::keep_ports_off_corners`): ports closer than `CORNER_MARGIN` to a corner of their node
//! side move away from it, on a side that has room for all its ports away from the corners (the metric `cornerPorts` counts
//! what is left). Runs last of the port and track passes, so that a port moved to its track (`alignPorts`) is not moved back.
//!
//! The ports of a side that stand within the margin of one corner move to the margin, each a gap (`PORT_GAP`) from the one
//! before it (a gap of at least the distance of near-parallel tracks), and the ports behind them move on only as far as that
//! needs. A port moves with the first segment of its route
//! (`port_spread::try_move`: the second segment keeps its direction and, at least, `STUB` or its old length). A route that is
//! one straight line between two ports of the same place on opposite sides moves with both ports, so it stays straight.
//! Nothing is kept that adds a crossing point, a line-node hit, a shared line, a near-node segment, a near-parallel run or a
//! bend. Ports named by the graph (explicit), of containers and of shapes other than a rectangle stay where they are.
use crate::port_align::{along, at, fits};
use crate::port_spread::{try_move, Sides};
use crate::track_uncross::Measure;
use arqlet_model::Snapshot;
use arqlet_scene::geom::{dedupe, EPS};
use arqlet_scene::metrics::{CORNER_MARGIN, PORT_GAP};
use std::collections::BTreeMap;

/// Moves the ports away from the corners as the module comment says. Returns the number of ports moved.
pub(crate) fn off_corners(snapshot: &mut Snapshot) -> usize {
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
    let by_end: BTreeMap<(String, String), usize> = ports
        .iter()
        .enumerate()
        .map(|(i, p)| ((p.edge_id.clone(), p.endpoint.clone()), i))
        .collect();
    let base = drawing.clone();
    let mut measure = Measure::new(&base);
    let mut moved = 0;
    for group in groups.clone().values() {
        let Some(node) = plain.get(&ports[group[0]].node_id) else {
            continue;
        };
        let side = ports[group[0]].side;
        let (lo, hi) = match side {
            arqlet_model::PortSide::Left | arqlet_model::PortSide::Right => (node.y0, node.y1),
            _ => (node.x0, node.x1),
        };
        let mut order = group.clone();
        order.sort_by(|&a, &b| {
            along(side, &ports[a].position).total_cmp(&along(side, &ports[b].position))
        });
        // The side has room when its distinct places fit away from both corners, a gap apart.
        let mut places: Vec<f64> = Vec::new();
        for &i in &order {
            let a = along(side, &ports[i].position);
            if places.last().is_none_or(|&q| (a - q).abs() > EPS) {
                places.push(a);
            }
        }
        if places.is_empty() || (places.len() - 1) as f64 * PORT_GAP > hi - lo - 2. * CORNER_MARGIN
        {
            continue;
        }
        // Both corners: from the low end, then from the high end (positions measured from the corner).
        for far in [false, true] {
            let from_corner = |a: f64| if far { hi - a } else { a - lo };
            let to_place = |t: f64| if far { hi - t } else { lo + t };
            let mut ranked = order.clone();
            if far {
                ranked.reverse();
            }
            let mut wanted: Vec<(usize, f64)> = Vec::new();
            let mut before: Option<f64> = None;
            for &i in &ranked {
                let a = from_corner(along(side, &ports[i].position));
                let t = match before {
                    None => a.max(CORNER_MARGIN),
                    Some(pt) => a.max(pt + PORT_GAP),
                };
                if t > a + EPS {
                    wanted.push((i, t));
                } else {
                    break;
                }
                before = Some(t);
            }
            // The one nearest the interior first: no port passes another.
            for &(i, t) in wanted.iter().rev() {
                let to = to_place(t);
                if try_move(
                    drawing,
                    &mut measure,
                    ports,
                    plain,
                    edge_index,
                    &order,
                    i,
                    to,
                ) || straight(
                    &mut Ctx {
                        drawing,
                        measure: &mut measure,
                        ports,
                        plain,
                        edge_index,
                        groups,
                        by_end: &by_end,
                    },
                    i,
                    to,
                ) {
                    moved += 1;
                }
            }
        }
    }
    if moved > 0 && sides.commit(snapshot) {
        moved
    } else {
        0
    }
}

struct Ctx<'a, 'b> {
    drawing: &'a mut arqlet_scene::metrics::Drawing,
    measure: &'a mut Measure<'b>,
    ports: &'a mut [arqlet_model::ResolvedPort],
    plain: &'a BTreeMap<String, arqlet_scene::geom::Rect>,
    edge_index: &'a BTreeMap<String, usize>,
    groups: &'a BTreeMap<(String, u8), Vec<usize>>,
    by_end: &'a BTreeMap<(String, String), usize>,
}

/// Moves `port` and the port at the other end of its route to the place `to` of their sides, when the route is one straight
/// line between the two (same place along their opposite sides) and stays one.
fn straight(c: &mut Ctx<'_, '_>, port: usize, to: f64) -> bool {
    let p = &c.ports[port];
    let other = match (
        c.by_end.get(&(p.edge_id.clone(), "source".to_string())),
        c.by_end.get(&(p.edge_id.clone(), "target".to_string())),
    ) {
        (Some(&s), Some(&t)) => {
            if port == s {
                t
            } else {
                s
            }
        }
        _ => return false,
    };
    let q = &c.ports[other];
    let Some(&route) = c.edge_index.get(&p.edge_id) else {
        return false;
    };
    if other == port
        || p.node_id == q.node_id
        || p.explicit
        || q.explicit
        || !p.stands_for.is_empty()
        || !q.stands_for.is_empty()
        || p.side as u8 == q.side as u8
        || (along(p.side, &p.position) - along(q.side, &q.position)).abs() > EPS
        || dedupe(&c.drawing.edges[route].points).len() != 2
    {
        return false;
    }
    let (Some(np), Some(nq)) = (c.plain.get(&p.node_id), c.plain.get(&q.node_id)) else {
        return false;
    };
    let neighbours = |x: &arqlet_model::ResolvedPort, i: usize| -> Vec<f64> {
        c.groups[&(x.node_id.clone(), x.side as u8)]
            .iter()
            .filter(|&&k| k != i)
            .map(|&k| along(x.side, &c.ports[k].position))
            .collect()
    };
    if !fits(p, np, to, &neighbours(p, port)) || !fits(q, nq, to, &neighbours(q, other)) {
        return false;
    }
    let id = c.drawing.edges[route].id.clone();
    let Some(before) = c.measure.conflicts(&id) else {
        return false;
    };
    let points = vec![at(p.side, &p.position, to), at(q.side, &q.position, to)];
    let (first, last) = if p.endpoint == "source" {
        (points[0].clone(), points[1].clone())
    } else {
        (points[1].clone(), points[0].clone())
    };
    let new = vec![first, last];
    c.measure.set(route, &new);
    let old = std::mem::replace(&mut c.drawing.edges[route].points, new);
    let kept = c
        .measure
        .conflicts(&id)
        .is_some_and(|after| after.iter().zip(&before).all(|(x, y)| x <= y));
    if !kept {
        c.measure.set(route, &old);
        c.drawing.edges[route].points = old;
        return false;
    }
    for i in [port, other] {
        c.ports[i].position = at(c.ports[i].side, &c.ports[i].position, to);
    }
    true
}
