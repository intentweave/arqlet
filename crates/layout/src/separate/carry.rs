//! Provisional (ADR 0038, round 4, `LayoutOptions::carry_toggle`): a container whose edges and ports are those of the earlier
//! layout, and in which only a child changed its size (or its ports), is carried instead of laid out again.
//!
//! The same push as the lifted view's (`localToggle`, ADR 0037): the boxes right of and below the changed child move on by its
//! growth (a child that got smaller lets them close up, when that overlaps nothing), and the routes follow by the same map of
//! the plane (every x and every y moved on by the shift of the nearest edge at or before it: it keeps orthogonal routes
//! orthogonal). The ends of the routes at the changed child are moved to its new ports (`attach`). Nothing is ordered or routed
//! again, so the drawing is not the one a layout of the new view draws; it is the earlier drawing of the container with
//! room made for the child. Declines (`None`, the container is laid out) when a route would run through a box, an end does not
//! meet its port, a box would overlap another, or more than one child changed its size.
use super::{Built, CachedContainer};
use crate::local_toggle::{attach, attach_end, near};
use arqlet_model::{Point, PortSide, Rect};
use std::collections::BTreeMap;

const EPS: f64 = 1e-6;
/// A touch of a box's border does not count as a route through it.
const INSIDE: f64 = 1e-3;

fn overlap(a: &Rect, b: &Rect) -> bool {
    a.x + a.width > b.x + INSIDE
        && b.x + b.width > a.x + INSIDE
        && a.y + a.height > b.y + INSIDE
        && b.y + b.height > a.y + INSIDE
}

/// The point of a port on the box of its node.
fn port_point(r: &Rect, side: PortSide, offset: f64) -> Point {
    match side {
        PortSide::Left => Point {
            x: r.x,
            y: r.y + offset * r.height,
        },
        PortSide::Right => Point {
            x: r.x + r.width,
            y: r.y + offset * r.height,
        },
        PortSide::Top => Point {
            x: r.x + offset * r.width,
            y: r.y,
        },
        PortSide::Bottom => Point {
            x: r.x + offset * r.width,
            y: r.y + r.height,
        },
    }
}

fn on_border(r: &Rect, p: &Point) -> bool {
    const SLACK: f64 = 1e-3;
    let in_x = p.x >= r.x - SLACK && p.x <= r.x + r.width + SLACK;
    let in_y = p.y >= r.y - SLACK && p.y <= r.y + r.height + SLACK;
    ((p.x - r.x).abs() < SLACK || (p.x - r.x - r.width).abs() < SLACK) && in_y
        || ((p.y - r.y).abs() < SLACK || (p.y - r.y - r.height).abs() < SLACK) && in_x
}

fn runs_through(points: &[Point], boxes: &BTreeMap<String, Rect>) -> bool {
    for w in points.windows(2) {
        let (x0, x1) = (w[0].x.min(w[1].x), w[0].x.max(w[1].x));
        let (y0, y1) = (w[0].y.min(w[1].y), w[0].y.max(w[1].y));
        for r in boxes.values() {
            if x1 > r.x + INSIDE
                && x0 < r.x + r.width - INSIDE
                && y1 > r.y + INSIDE
                && y0 < r.y + r.height - INSIDE
            {
                return true;
            }
        }
    }
    false
}

/// The carried container, or `None` when it has to be laid out.
pub(super) fn push(
    old: &CachedContainer,
    built: &Built,
    kids: &[String],
) -> Option<CachedContainer> {
    let r = push_why(old, built, kids);
    if std::env::var("SEPARATE_CARRY_DEBUG").is_ok() {
        if let Err(why) = &r {
            eprintln!("CARRY declined: {why}");
        }
    }
    r.ok()
}

fn push_why(
    old: &CachedContainer,
    built: &Built,
    kids: &[String],
) -> Result<CachedContainer, &'static str> {
    let sizes = &built.sub_options.node_sizes;
    // The child that changed its size (at most one: the containers above a toggled one have one such child each).
    let mut resized: Vec<(&String, &Rect, (f64, f64))> = Vec::new();
    for k in kids {
        let b = old.boxes.get(k).ok_or("no box")?;
        // A leaf with no size of its own keeps the one it had.
        if let Some(s) = sizes.get(k) {
            if (s.width - b.width).abs() > EPS || (s.height - b.height).abs() > EPS {
                resized.push((k, b, (s.width, s.height)));
            }
        }
    }
    if resized.len() > 1 {
        return Err("more than one child resized");
    }
    let (mut dw, mut dh, anchor) = match resized.first() {
        Some((_, b, (w, h))) => (
            w - b.width,
            h - b.height,
            Some((b.x + b.width, b.y + b.height)),
        ),
        None => (0., 0., None),
    };
    // A child that grew in one direction and shrank in the other pushes by its growth and leaves the room it freed.
    let growing = dw > EPS || dh > EPS;
    if growing {
        dw = dw.max(0.);
        dh = dh.max(0.);
    }
    let first = with_shift(old, built, kids, &resized, anchor, dw, dh);
    // A child that got smaller lets the others close up, the inverse of the push, when that overlaps nothing and folds no
    // route; else it leaves its room and they stay.
    match first {
        Err(_) if !growing && (dw < -EPS || dh < -EPS) => {
            with_shift(old, built, kids, &resized, anchor, 0., 0.)
        }
        other => other,
    }
}

/// The container with the boxes after `anchor` (the changed child's right and bottom edge) moved on by `(dw, dh)`.
fn with_shift(
    old: &CachedContainer,
    built: &Built,
    kids: &[String],
    resized: &[(&String, &Rect, (f64, f64))],
    anchor: Option<(f64, f64)>,
    dw: f64,
    dh: f64,
) -> Result<CachedContainer, &'static str> {
    let map_x = |x: f64| match anchor {
        Some((ax, _)) if x >= ax - EPS => x + dw,
        _ => x,
    };
    let map_y = |y: f64| match anchor {
        Some((_, ay)) if y >= ay - EPS => y + dh,
        _ => y,
    };
    let mut boxes: BTreeMap<String, Rect> = BTreeMap::new();
    for k in kids {
        let b = &old.boxes[k];
        let (width, height) = match resized.first() {
            Some((id, _, size)) if *id == k => *size,
            _ => (b.width, b.height),
        };
        boxes.insert(
            k.clone(),
            Rect {
                x: map_x(b.x),
                y: map_y(b.y),
                width,
                height,
            },
        );
    }
    // Nothing overlaps (a push does not make boxes overlap; the close-up of a shrunk child may).
    let list: Vec<(&String, &Rect)> = boxes.iter().collect();
    for (i, (_, a)) in list.iter().enumerate() {
        for (_, b) in &list[i + 1..] {
            if overlap(a, b) {
                return Err("boxes overlap");
            }
        }
    }
    let (ow, oh) = old.size;
    let extent = |rects: &BTreeMap<String, Rect>| {
        rects.values().fold((0f64, 0f64), |(w, h), r| {
            (w.max(r.x + r.width), h.max(r.y + r.height))
        })
    };
    let (old_right, old_bottom) = extent(&old.boxes);
    let (new_right, new_bottom) = extent(&boxes);
    let (nw, nh) = (
        new_right + (ow - old_right).max(0.),
        new_bottom + (oh - old_bottom).max(0.),
    );
    let map_point = |p: &Point| Point {
        x: if (p.x - ow).abs() < EPS {
            nw
        } else {
            map_x(p.x)
        },
        y: if (p.y - oh).abs() < EPS {
            nh
        } else {
            map_y(p.y)
        },
    };
    let ends: BTreeMap<&str, (Option<&str>, Option<&str>, &str, &str)> = {
        let ports: BTreeMap<&str, &str> = built
            .sub
            .edge_ports
            .iter()
            .filter_map(|e| e.source_port.as_deref().map(|p| (e.edge_id.as_str(), p)))
            .collect();
        let targets: BTreeMap<&str, &str> = built
            .sub
            .edge_ports
            .iter()
            .filter_map(|e| e.target_port.as_deref().map(|p| (e.edge_id.as_str(), p)))
            .collect();
        built
            .sub
            .edges
            .iter()
            .map(|e| {
                (
                    e.id.as_str(),
                    (
                        ports.get(e.id.as_str()).copied(),
                        targets.get(e.id.as_str()).copied(),
                        e.source.as_str(),
                        e.target.as_deref().unwrap_or(""),
                    ),
                )
            })
            .collect()
    };
    let port_by_id: BTreeMap<&str, &arqlet_model::Port> =
        built.sub.ports.iter().map(|p| (p.id.as_str(), p)).collect();
    let mut routes: BTreeMap<String, Vec<Point>> = BTreeMap::new();
    for (id, points) in &old.routes {
        let mapped: Vec<Point> = points.iter().map(&map_point).collect();
        // The map keeps the direction of every segment (a fold, where a closed child's room is taken back, would turn one).
        for (before, after) in points.windows(2).zip(mapped.windows(2)) {
            let dx = (before[1].x - before[0].x) * (after[1].x - after[0].x);
            let dy = (before[1].y - before[0].y) * (after[1].y - after[0].y);
            if dx < -EPS || dy < -EPS {
                return Err("a segment folds");
            }
        }
        let mut pts: Vec<Point> = Vec::with_capacity(mapped.len());
        for p in mapped {
            if pts.last().is_none_or(|l| !near(l, &p)) {
                pts.push(p);
            }
        }
        if pts.len() < 2 {
            return Err("a route collapses");
        }
        // The ends at a child: at its port, which moved with the child (or, with no port, on its box).
        if let Some(&(sp, tp, source, target)) = ends.get(id.as_str()) {
            for (port, node, first) in [(sp, source, true), (tp, target, false)] {
                let Some(b) = boxes.get(node) else {
                    continue;
                };
                let end = if first {
                    pts[0].clone()
                } else {
                    pts[pts.len() - 1].clone()
                };
                match port.and_then(|p| port_by_id.get(p)) {
                    Some(p) => {
                        let q = port_point(b, p.side, p.offset);
                        if !near(&end, &q) {
                            let ok = if first {
                                attach(&mut pts, &q)
                            } else {
                                attach_end(&mut pts, &q)
                            };
                            if !ok {
                                return Err("an end does not meet its port");
                            }
                        }
                    }
                    None => {
                        if !on_border(b, &end) {
                            return Err("an end is off its box");
                        }
                    }
                }
            }
        }
        if runs_through(&pts, &boxes) {
            return Err("a route runs through a box");
        }
        routes.insert(id.clone(), pts);
    }
    // The container's own ports follow the map along their side.
    let mut ports: BTreeMap<String, (PortSide, f64)> = BTreeMap::new();
    for (name, (side, offset)) in &old.ports {
        let along = match side {
            PortSide::Left | PortSide::Right => map_y(offset * oh) / nh.max(EPS),
            PortSide::Top | PortSide::Bottom => map_x(offset * ow) / nw.max(EPS),
        };
        ports.insert(name.clone(), (*side, along.clamp(0., 1.)));
    }
    Ok(CachedContainer {
        signature: built.signature,
        size: (nw, nh),
        boxes,
        routes,
        ports,
        notes: old.notes.clone(),
        structure: built.structure,
        geometry: Vec::new(),
        child_ports: built
            .sub
            .ports
            .iter()
            .map(|p| (p.id.clone(), p.node_id.clone(), p.side, p.offset))
            .collect(),
    })
}
