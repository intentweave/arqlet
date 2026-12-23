//! The real outline of a node, for collision and clearance. A rectangle is its box; a circle is the disc inscribed in its
//! (square) box. Pure geometry: no renderer, no I/O.

use crate::math::PortableMath;
use crate::StableSort;
use crate::{NodeShape, Rect};

/// Where a point lies against an outline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Position {
    Inside,
    Boundary,
    Outside,
}

/// The outline a node occupies in the drawing.
#[derive(Clone, Debug)]
pub enum Outline {
    Rect(Rect),
    Disc {
        x: f64,
        y: f64,
        radius: f64,
    },
    /// Provisional (#771): a simple polygon (a triangle, or any polygon of a node), its corners in order, absolute.
    Poly(Vec<(f64, f64)>),
}

impl Outline {
    /// The outline of a node of `shape` in the box `rect`. A circle is the disc inscribed in the box.
    pub fn of(shape: NodeShape, rect: &Rect) -> Outline {
        match shape {
            // A triangle or polygon is its box here (conservative: for a node that is no end of the route in question). The
            // outline of the shape itself is `of_corners`.
            NodeShape::Rect
            | NodeShape::Square
            | NodeShape::BusLine
            | NodeShape::Triangle
            | NodeShape::Polygon => Outline::Rect(rect.clone()),
            NodeShape::Circle => Outline::Disc {
                x: rect.x + rect.width / 2.,
                y: rect.y + rect.height / 2.,
                radius: rect.width.min(rect.height) / 2.,
            },
        }
    }
}

impl Outline {
    /// Provisional (#771): the outline of a node with `corners` in unit space (`Node::unit_outline`) in the box `rect`: the
    /// polygon itself; any other node as `of`.
    pub fn of_corners(shape: NodeShape, corners: Option<&[(f64, f64)]>, rect: &Rect) -> Outline {
        match corners {
            Some(c) if c.len() >= 3 => Outline::Poly(
                c.iter()
                    .map(|(u, v)| (rect.x + u * rect.width, rect.y + v * rect.height))
                    .collect(),
            ),
            _ => Outline::of(shape, rect),
        }
    }

    /// The box around the outline: the rectangle itself, or the square around a disc.
    pub fn bounds(&self) -> Rect {
        match self {
            Outline::Rect(r) => r.clone(),
            Outline::Disc { x, y, radius } => Rect {
                x: x - radius,
                y: y - radius,
                width: 2. * radius,
                height: 2. * radius,
            },
            Outline::Poly(p) => {
                let (mut x0, mut y0, mut x1, mut y1) =
                    (f64::INFINITY, f64::INFINITY, -f64::INFINITY, -f64::INFINITY);
                for (x, y) in p {
                    x0 = x0.min(*x);
                    y0 = y0.min(*y);
                    x1 = x1.max(*x);
                    y1 = y1.max(*y);
                }
                Rect {
                    x: x0,
                    y: y0,
                    width: x1 - x0,
                    height: y1 - y0,
                }
            }
        }
    }

    /// Classifies a point against the outline: inside, on the boundary (within `tolerance`), or outside.
    pub fn classify(&self, x: f64, y: f64, tolerance: f64) -> Position {
        let signed = match self {
            Outline::Poly(p) => {
                let d = poly_distance(p, x, y);
                if poly_contains(p, x, y) {
                    -d
                } else {
                    d
                }
            }
            Outline::Disc {
                x: cx,
                y: cy,
                radius,
            } => (x - cx).p_hypot(y - cy) - radius,
            Outline::Rect(r) => {
                // Signed distance to the box: negative inside, the larger of the two per-axis overhangs.
                let dx = (r.x - x).max(x - (r.x + r.width));
                let dy = (r.y - y).max(y - (r.y + r.height));
                if dx <= 0. && dy <= 0. {
                    dx.max(dy)
                } else {
                    dx.max(0.).p_hypot(dy.max(0.))
                }
            }
        };
        if signed.abs() <= tolerance {
            Position::Boundary
        } else if signed < 0. {
            Position::Inside
        } else {
            Position::Outside
        }
    }

    /// Provisional (#1161): whether a polyline runs inside a polygon outline, judged on points along its segments (deeper than
    /// 1e-3). A route that leaves its own triangle from a point of the outline into the interior is no grazing end, though
    /// `segment_enters` does not count it. False for other outlines.
    pub fn polyline_runs_inside(&self, points: &[(f64, f64)]) -> bool {
        matches!(self, Outline::Poly(_))
            && points.windows(2).any(|w| {
                (0..=40).any(|k| {
                    let t = f64::from(k) / 40.;
                    let (x, y) = (
                        w[0].0 + t * (w[1].0 - w[0].0),
                        w[0].1 + t * (w[1].1 - w[0].1),
                    );
                    self.classify(x, y, 1e-3) == Position::Inside
                })
            })
    }

    /// How far the outline reaches beyond the disc with centre `(cx, cy)` and `radius`; zero when it lies inside. The farthest
    /// corner of a rectangle, or the far side of a disc, decides.
    pub fn overshoot_beyond_disc(&self, cx: f64, cy: f64, radius: f64) -> f64 {
        let reach = match self {
            Outline::Poly(p) => p
                .iter()
                .map(|(x, y)| (x - cx).p_hypot(y - cy))
                .fold(0., f64::max),
            Outline::Disc { x, y, radius: r } => (x - cx).p_hypot(y - cy) + r,
            Outline::Rect(r) => [
                (r.x, r.y),
                (r.x + r.width, r.y),
                (r.x, r.y + r.height),
                (r.x + r.width, r.y + r.height),
            ]
            .iter()
            .map(|(x, y)| (x - cx).p_hypot(y - cy))
            .fold(0., f64::max),
        };
        (reach - radius).max(0.)
    }

    /// The box grown by `margin` on every side: a conservative bound for broad-phase tests with a clearance.
    pub fn bounds_with_margin(&self, margin: f64) -> Rect {
        let b = self.bounds();
        Rect {
            x: b.x - margin,
            y: b.y - margin,
            width: b.width + 2. * margin,
            height: b.height + 2. * margin,
        }
    }

    /// The point of the outline's boundary that a connection toward `(x, y)` leaves from: a disc's boundary on the ray from
    /// its centre; a rectangle's boundary where the ray from its centre leaves it. `None` when the target is the centre.
    pub fn attachment_toward(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        match self {
            Outline::Poly(_) => {
                // The farthest crossing of the ray from the box's centre toward the target with the polygon's edges.
                let b = self.bounds();
                let (cx, cy) = (b.x + b.width / 2., b.y + b.height / 2.);
                let (dx, dy) = (x - cx, y - cy);
                if dx == 0. && dy == 0. {
                    return None;
                }
                let t = self
                    .crossings(cx, cy, cx + dx, cy + dy)
                    .into_iter()
                    .filter(|t| *t >= 0.)
                    .fold(None, |m: Option<f64>, t| Some(m.map_or(t, |m| m.max(t))))?;
                Some((cx + t * dx, cy + t * dy))
            }
            Outline::Disc {
                x: cx,
                y: cy,
                radius,
            } => {
                let (dx, dy) = (x - cx, y - cy);
                let length = dx.p_hypot(dy);
                (length > 0.).then(|| (cx + radius * dx / length, cy + radius * dy / length))
            }
            Outline::Rect(r) => {
                let (cx, cy) = (r.x + r.width / 2., r.y + r.height / 2.);
                let (dx, dy) = (x - cx, y - cy);
                if dx == 0. && dy == 0. {
                    return None;
                }
                // The scale at which the ray leaves the box on its nearer axis.
                let tx = if dx == 0. {
                    f64::INFINITY
                } else {
                    (r.width / 2.) / dx.abs()
                };
                let ty = if dy == 0. {
                    f64::INFINITY
                } else {
                    (r.height / 2.) / dy.abs()
                };
                let t = tx.min(ty);
                Some((cx + t * dx, cy + t * dy))
            }
        }
    }

    /// Whether a segment from `(ax, ay)` to `(bx, by)` enters the outline grown by `margin` (the interior, for margin 0). A
    /// segment that only touches the boundary does not enter it. This is the test a route uses against a node.
    pub fn segment_enters(&self, ax: f64, ay: f64, bx: f64, by: f64, margin: f64) -> bool {
        match self {
            Outline::Poly(p) => {
                // The same tiny inset as the other outlines: a segment that only touches the boundary does not enter.
                let reach = margin - 1e-9;
                let inside = |t: f64| {
                    let (x, y) = (ax + t * (bx - ax), ay + t * (by - ay));
                    let d = poly_distance(p, x, y);
                    if poly_contains(p, x, y) {
                        -d < reach
                    } else {
                        margin > 0. && d < reach
                    }
                };
                // Between two crossings with the boundary the segment is wholly inside or outside: test each piece's middle.
                let mut ts = self.crossings(ax, ay, bx, by);
                ts.retain(|t| (0. ..=1.).contains(t));
                ts.push(0.);
                ts.push(1.);
                ts.stable_sort_by(f64::total_cmp);
                if margin > 0. {
                    // A grown outline also reaches around the corners: sample each piece near its ends too.
                    return ts.windows(2).any(|w| {
                        [0.25, 0.5, 0.75]
                            .iter()
                            .any(|k| inside(w[0] + k * (w[1] - w[0])))
                    });
                }
                ts.windows(2).any(|w| inside((w[0] + w[1]) / 2.))
            }
            Outline::Disc { x, y, radius } => {
                let (dx, dy) = (bx - ax, by - ay);
                let len2 = dx * dx + dy * dy;
                let t = if len2 <= 0. {
                    0.
                } else {
                    (((x - ax) * dx + (y - ay) * dy) / len2).clamp(0., 1.)
                };
                // The same tiny inset as the rectangle: a port that lies on the outline up to rounding does not enter it.
                (ax + t * dx - x).p_hypot(ay + t * dy - y) < radius + margin - 1e-9
            }
            Outline::Rect(r) => {
                // Liang–Barsky clipping against the rectangle grown by the margin, shrunk by a tiny inset so that a
                // segment along its boundary does not count as entering.
                let inset = 1e-9;
                let (left, right) = (r.x - margin + inset, r.x + r.width + margin - inset);
                let (top, bottom) = (r.y - margin + inset, r.y + r.height + margin - inset);
                let (mut t0, mut t1) = (0f64, 1f64);
                for (p, q) in [
                    (-(bx - ax), ax - left),
                    (bx - ax, right - ax),
                    (-(by - ay), ay - top),
                    (by - ay, bottom - ay),
                ] {
                    if p == 0. {
                        if q < 0. {
                            return false;
                        }
                    } else {
                        let t = q / p;
                        if p < 0. {
                            t0 = t0.max(t);
                        } else {
                            t1 = t1.min(t);
                        }
                    }
                }
                t0 < t1
            }
        }
    }
}

impl Outline {
    /// Provisional (#771): where a port at `along` on a side of the box lies on a polygon outline: the outermost crossing of
    /// the outline with the line through `along` across the box (`horizontal`: the line y = `along`, for a left or right
    /// side; otherwise x = `along`), on the near edge side of the box (`far`: right or bottom). A route that leaves the port
    /// straight outward along that line never meets the polygon again. Where the line misses the polygon (a gap in its
    /// outline), the nearest point of the outline to the box's side. `None` for an outline that is no polygon.
    pub fn side_anchor(&self, horizontal: bool, far: bool, along: f64) -> Option<(f64, f64)> {
        let Outline::Poly(p) = self else {
            return None;
        };
        let mut best: Option<f64> = None;
        for i in 0..p.len() {
            let ((x0, y0), (x1, y1)) = (p[i], p[(i + 1) % p.len()]);
            // The edge's coordinates along and across the ray (half-open on `along`, so a corner counts once).
            let (a0, a1, c0, c1) = if horizontal {
                (y0, y1, x0, x1)
            } else {
                (x0, x1, y0, y1)
            };
            if (a0 > along) != (a1 > along) {
                let c = c0 + (along - a0) / (a1 - a0) * (c1 - c0);
                best = Some(match best {
                    Some(b) if far => b.max(c),
                    Some(b) => b.min(c),
                    None => c,
                });
            }
        }
        let b = self.bounds();
        match best {
            Some(c) if horizontal => Some((c, along)),
            Some(c) => Some((along, c)),
            None => {
                let (x, y) = match (horizontal, far) {
                    (true, false) => (b.x, along),
                    (true, true) => (b.x + b.width, along),
                    (false, false) => (along, b.y),
                    (false, true) => (along, b.y + b.height),
                };
                Some(self.nearest_boundary(x, y))
            }
        }
    }

    /// The point of a polygon outline closest to `(x, y)`; the point itself for any other outline.
    fn nearest_boundary(&self, x: f64, y: f64) -> (f64, f64) {
        let Outline::Poly(p) = self else {
            return (x, y);
        };
        let mut best = (f64::INFINITY, (x, y));
        for i in 0..p.len() {
            let ((x0, y0), (x1, y1)) = (p[i], p[(i + 1) % p.len()]);
            let (ex, ey) = (x1 - x0, y1 - y0);
            let len2 = ex * ex + ey * ey;
            let t = if len2 <= 0. {
                0.
            } else {
                (((x - x0) * ex + (y - y0) * ey) / len2).clamp(0., 1.)
            };
            let q = (x0 + t * ex, y0 + t * ey);
            let d = (x - q.0).p_hypot(y - q.1);
            if d < best.0 {
                best = (d, q);
            }
        }
        best.1
    }

    /// Provisional (#771): a polygon outline grown by `margin` on every side: each edge moves out by `margin` and corners are
    /// mitred (the clearance of ADR 0005 from a slanted side is `margin` too). Any other outline is returned as it is.
    pub fn grown(&self, margin: f64) -> Outline {
        let Outline::Poly(p) = self else {
            return self.clone();
        };
        let n = p.len();
        let area: f64 = (0..n)
            .map(|i| p[i].0 * p[(i + 1) % n].1 - p[(i + 1) % n].0 * p[i].1)
            .sum();
        // The outward normal of an edge: to the right of its direction for a counter-clockwise polygon (y down flips it).
        let normal = |a: (f64, f64), b: (f64, f64)| {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len = dx.p_hypot(dy);
            let s = if area > 0. { 1. } else { -1. };
            (s * dy / len, -s * dx / len)
        };
        Outline::Poly(
            (0..n)
                .map(|i| {
                    let (a, b, c) = (p[(i + n - 1) % n], p[i], p[(i + 1) % n]);
                    let (n1, n2) = (normal(a, b), normal(b, c));
                    let k = 1. + n1.0 * n2.0 + n1.1 * n2.1;
                    // A corner turned back on itself has no mitre: keep the plain offset of the incoming edge.
                    if k < 1e-9 {
                        (b.0 + n1.0 * margin, b.1 + n1.1 * margin)
                    } else {
                        (
                            b.0 + (n1.0 + n2.0) / k * margin,
                            b.1 + (n1.1 + n2.1) / k * margin,
                        )
                    }
                })
                .collect(),
        )
    }

    /// The parameters `t` of the segment `a` + `t` (`b` - `a`) at which it crosses an edge of a polygon outline.
    fn crossings(&self, ax: f64, ay: f64, bx: f64, by: f64) -> Vec<f64> {
        let Outline::Poly(p) = self else {
            return Vec::new();
        };
        let (dx, dy) = (bx - ax, by - ay);
        let mut out = Vec::new();
        for i in 0..p.len() {
            let ((x0, y0), (x1, y1)) = (p[i], p[(i + 1) % p.len()]);
            let (ex, ey) = (x1 - x0, y1 - y0);
            let denom = dx * ey - dy * ex;
            if denom.abs() < 1e-12 {
                continue;
            }
            let t = ((x0 - ax) * ey - (y0 - ay) * ex) / denom;
            let u = ((x0 - ax) * dy - (y0 - ay) * dx) / denom;
            if (0. ..=1.).contains(&u) {
                out.push(t);
            }
        }
        out
    }
}

/// Whether a point lies inside a polygon (even-odd rule).
fn poly_contains(p: &[(f64, f64)], x: f64, y: f64) -> bool {
    let mut inside = false;
    for i in 0..p.len() {
        let ((x0, y0), (x1, y1)) = (p[i], p[(i + 1) % p.len()]);
        if (y0 > y) != (y1 > y) && x < x0 + (y - y0) / (y1 - y0) * (x1 - x0) {
            inside = !inside;
        }
    }
    inside
}

/// The distance from a point to a polygon's boundary.
fn poly_distance(p: &[(f64, f64)], x: f64, y: f64) -> f64 {
    let mut best = f64::INFINITY;
    for i in 0..p.len() {
        let ((x0, y0), (x1, y1)) = (p[i], p[(i + 1) % p.len()]);
        let (ex, ey) = (x1 - x0, y1 - y0);
        let len2 = ex * ex + ey * ey;
        let t = if len2 <= 0. {
            0.
        } else {
            (((x - x0) * ex + (y - y0) * ey) / len2).clamp(0., 1.)
        };
        best = best.min((x - (x0 + t * ex)).p_hypot(y - (y0 + t * ey)));
    }
    best
}

/// Whether two rectangles overlap in their interiors.
fn rects_collide(a: &Rect, b: &Rect) -> bool {
    a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
}

/// The closest point of a rectangle to a point.
fn closest_on_rect(rect: &Rect, x: f64, y: f64) -> (f64, f64) {
    (
        x.clamp(rect.x, rect.x + rect.width),
        y.clamp(rect.y, rect.y + rect.height),
    )
}

/// Whether two outlines overlap in their interiors.
pub fn collides(a: &Outline, b: &Outline) -> bool {
    match (a, b) {
        // A polygon is compared by its box: conservative, never a miss.
        (Outline::Poly(_), _) | (_, Outline::Poly(_)) => {
            collides(&Outline::Rect(a.bounds()), &Outline::Rect(b.bounds()))
        }
        (Outline::Rect(p), Outline::Rect(q)) => rects_collide(p, q),
        (
            Outline::Disc { x, y, radius },
            Outline::Disc {
                x: u,
                y: v,
                radius: s,
            },
        ) => (x - u).p_hypot(y - v) < radius + s,
        (Outline::Disc { x, y, radius }, Outline::Rect(r))
        | (Outline::Rect(r), Outline::Disc { x, y, radius }) => {
            let (qx, qy) = closest_on_rect(r, *x, *y);
            (x - qx).p_hypot(y - qy) < *radius
        }
    }
}

/// Whether two outlines come closer than `gap` (their clearance band overlaps). Two rectangles are closer when both their
/// axis gaps are below `gap`; discs and rectangles use the true distance between the outlines.
pub fn within(a: &Outline, b: &Outline, gap: f64) -> bool {
    match (a, b) {
        (Outline::Poly(_), _) | (_, Outline::Poly(_)) => {
            within(&Outline::Rect(a.bounds()), &Outline::Rect(b.bounds()), gap)
        }
        // Axis overlaps: negative values are separations. Two rectangles are within the gap when both axes are within it.
        (Outline::Rect(p), Outline::Rect(q)) => {
            let overlap_x = (p.x + p.width).min(q.x + q.width) - p.x.max(q.x);
            let overlap_y = (p.y + p.height).min(q.y + q.height) - p.y.max(q.y);
            overlap_x > -gap && overlap_y > -gap
        }
        (
            Outline::Disc { x, y, radius },
            Outline::Disc {
                x: u,
                y: v,
                radius: s,
            },
        ) => (x - u).p_hypot(y - v) < radius + s + gap,
        (Outline::Disc { x, y, radius }, Outline::Rect(r))
        | (Outline::Rect(r), Outline::Disc { x, y, radius }) => {
            let (qx, qy) = closest_on_rect(r, *x, *y);
            (x - qx).p_hypot(y - qy) < radius + gap
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect {
            x,
            y,
            width: w,
            height: h,
        }
    }

    /// A circle is the disc inscribed in its box: a box corner is outside the circle, so two circles in neighbouring corners
    /// do not collide where their boxes would.
    #[test]
    fn a_circle_is_its_inscribed_disc_not_its_box() {
        let a = Outline::of(NodeShape::Circle, &rect(0., 0., 100., 100.));
        let b = Outline::of(NodeShape::Circle, &rect(90., 90., 100., 100.));
        assert!(!collides(&a, &b), "the boxes overlap, the discs do not");
        let box_a = Outline::Rect(rect(0., 0., 100., 100.));
        let box_b = Outline::Rect(rect(90., 90., 100., 100.));
        assert!(collides(&box_a, &box_b));
    }

    /// A disc and a rectangle collide by their true distance; a label in the corner of the box is clear of the disc.
    #[test]
    fn a_label_in_the_box_corner_is_clear_of_the_disc() {
        let disc = Outline::of(NodeShape::Circle, &rect(0., 0., 100., 100.));
        let corner = Outline::Rect(rect(92., 92., 60., 20.));
        assert!(!collides(&disc, &corner));
        assert!(!within(&disc, &corner, 4.));
        let inside = Outline::Rect(rect(40., 40., 20., 20.));
        assert!(collides(&disc, &inside));
    }

    /// A route through the empty corner of a circle's box does not enter the disc; a route through its centre does.
    #[test]
    fn a_segment_enters_a_disc_only_through_the_disc() {
        let disc = Outline::of(NodeShape::Circle, &rect(0., 0., 100., 100.));
        assert!(disc.segment_enters(0., 50., 100., 50., 0.));
        assert!(!disc.segment_enters(80., 100., 100., 80., 0.));
        assert!(disc.segment_enters(80., 100., 100., 80., 30.));
    }

    /// A rectangle is entered by a segment across it, not by one along its edge.
    #[test]
    fn a_segment_enters_a_rectangle_across_its_interior_only() {
        let r = Outline::Rect(rect(0., 0., 100., 100.));
        assert!(r.segment_enters(-10., 50., 110., 50., 0.));
        assert!(!r.segment_enters(-10., 0., 110., 0., 0.));
        assert!(!r.segment_enters(120., 50., 130., 50., 0.));
        assert!(r.segment_enters(120., 50., 130., 50., 30.));
    }

    /// Clearance: a rectangle just beyond the disc is within a larger gap but not a smaller one.
    #[test]
    fn clearance_compares_the_true_distance() {
        let disc = Outline::of(NodeShape::Circle, &rect(0., 0., 100., 100.));
        let near = Outline::Rect(rect(105., 40., 20., 20.));
        assert!(within(&disc, &near, 10.));
        assert!(!within(&disc, &near, 4.));
    }

    /// Classification: inside, on the boundary within the tolerance, and outside, for a disc and a box.
    #[test]
    fn a_point_is_classified_against_the_outline() {
        let disc = Outline::of(NodeShape::Circle, &rect(0., 0., 100., 100.));
        assert_eq!(disc.classify(50., 50., 1e-6), Position::Inside);
        assert_eq!(disc.classify(100., 50., 1e-6), Position::Boundary);
        assert_eq!(
            disc.classify(95., 95., 1e-6),
            Position::Outside,
            "a box corner is outside the disc"
        );
        let box_ = Outline::Rect(rect(0., 0., 100., 100.));
        assert_eq!(box_.classify(95., 95., 1e-6), Position::Inside);
        assert_eq!(box_.classify(0., 50., 1e-6), Position::Boundary);
        assert_eq!(box_.classify(120., 50., 1e-6), Position::Outside);
    }

    /// The attachment toward a target lies on the outline, on the ray from the centre; a disc and a box both.
    #[test]
    fn an_attachment_lies_on_the_outline_toward_the_target() {
        let disc = Outline::of(NodeShape::Circle, &rect(0., 0., 100., 100.));
        let (x, y) = disc.attachment_toward(300., 50.).unwrap();
        assert!((x - 100.).abs() < 1e-9 && (y - 50.).abs() < 1e-9);
        let box_ = Outline::Rect(rect(0., 0., 100., 50.));
        // Centre (50, 25); the ray to (300, 75) leaves the box through its right side at (100, 35).
        let (x, y) = box_.attachment_toward(300., 75.).unwrap();
        assert!(
            (x - 100.).abs() < 1e-9 && (y - 35.).abs() < 1e-9,
            "{x}, {y}"
        );
        assert!(
            (x - 100.).abs() < 1e-9 || (y - 50.).abs() < 1e-9,
            "on the boundary: {x}, {y}"
        );
        assert!(box_.attachment_toward(50., 25.).is_none());
    }

    /// A rectangle reaches beyond a disc at its farthest corner, a disc at its far side; inside is zero.
    #[test]
    fn the_overshoot_beyond_a_disc_is_the_reach_of_the_farthest_corner() {
        let box_ = Outline::Rect(rect(40., 40., 20., 20.));
        assert_eq!(box_.overshoot_beyond_disc(50., 50., 50.), 0.);
        // The corner (100, 100) of this box is 50 * sqrt(2) from the centre of a disc of radius 50.
        let corner = Outline::Rect(rect(80., 80., 20., 20.));
        let expected = 50. * 2f64.sqrt() - 50.;
        assert!((corner.overshoot_beyond_disc(50., 50., 50.) - expected).abs() < 1e-9);
        let disc = Outline::Disc {
            x: 80.,
            y: 50.,
            radius: 30.,
        };
        assert!((disc.overshoot_beyond_disc(50., 50., 50.) - 10.).abs() < 1e-9);
    }
}
