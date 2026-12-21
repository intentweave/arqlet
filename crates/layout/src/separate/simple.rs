//! Provisional (ADR 0038, round 2): one container laid out without the layout pipeline, from the global order.
//!
//! The ranks and the order of the children are those of the container's plan after the hierarchical sweep (`Plan::columns`).
//! The children stand in columns (the ranks), top to bottom in the order of the plan, centred on the tallest column. The ports
//! sit directly on the children: a block has the ports its own result gives, a leaf gets one slot per edge on its in side (low
//! along the flow) or its out side, ordered by the place of the far end. The border ports of the container are two more
//! columns (entry and exit), ordered by the plan and placed at the height of the child they lead to.
//!
//! Routing is by channels: the space between two columns is a channel, and above and below the content run two corridors. An
//! edge between neighbouring columns takes a vertical track in the channel between them (at most two bends). Any other edge
//! (further, the same column, against the flow after the cycle break) leaves by the channel after its source, runs in a corridor
//! and comes down in the channel before its target (at most four bends); it never meets a node. Tracks are assigned by left-edge
//! interval colouring, per channel and per corridor, in the order of the intervals (deterministic). A leaf's self-loop is a
//! small bracket above it.
//!
//! Coordinates are virtual: `f` along the flow, `c` across it; left to right is `(x, y) = (f, c)`, top to bottom `(c, f)`.
use super::{ContainerResult, Plan, Prepared};
use arqlet_model::StableSort;
use arqlet_model::{Graph, LayoutOptions, Node, Point, PortSide, Rect};
use std::collections::BTreeMap;

const TRACK: f64 = 10.;
const CELL_GAP: f64 = 24.;
const MIN_CHANNEL: f64 = 48.;
const PORT_SPACING: f64 = 10.;
const PAD: f64 = 12.;
const HEADER: f64 = 36.;
const LOOP: f64 = 6.;
const TOP: f64 = -1e12;
const BOTTOM: f64 = 1e12;

/// One end of a piece of a route: the column (-1 the entry of the container, `columns` its exit), the offset from the start of
/// the column along the flow and the place across the flow (before the offset of the content).
#[derive(Clone, Copy, Debug)]
struct End {
    column: i64,
    along: f64,
    across: f64,
}

#[derive(Clone, Copy, Debug)]
enum Kind {
    /// Neighbouring columns: one vertical track in the channel between them.
    Adjacent,
    /// Through a corridor (`true`: the one above the content).
    Long(bool),
}

struct Piece {
    edge: usize,
    from: End,
    to: End,
    kind: Kind,
}

/// Left-edge colouring of closed intervals (touching ones conflict): the track of every interval, and the number of tracks.
fn colour(intervals: &[(f64, f64, usize)]) -> (Vec<usize>, usize) {
    let mut order: Vec<usize> = (0..intervals.len()).collect();
    order.stable_sort_by(|&a, &b| {
        let (x, y) = (&intervals[a], &intervals[b]);
        x.0.total_cmp(&y.0)
            .then(x.1.total_cmp(&y.1))
            .then(x.2.cmp(&y.2))
            .then(a.cmp(&b))
    });
    let mut ends: Vec<f64> = Vec::new();
    let mut track = vec![0usize; intervals.len()];
    for i in order {
        let (lo, hi, _) = intervals[i];
        match ends.iter().position(|&end| end < lo - 1e-9) {
            Some(t) => {
                ends[t] = hi;
                track[i] = t;
            }
            None => {
                ends.push(hi);
                track[i] = ends.len() - 1;
            }
        }
    }
    (track, ends.len())
}

/// A vertical segment in a channel: its interval across the flow, the place where a stub comes in from the left (the source
/// side) and where one leaves to the right (the target side), if any, and its key.
#[derive(Clone, Copy, Debug)]
struct Segment {
    lo: f64,
    hi: f64,
    left: Option<f64>,
    right: Option<f64>,
    key: usize,
}

/// Tracks of the segments of one channel by constrained left-edge colouring. A segment whose stub lies inside the interval of
/// another must not be crossed by it: a stub from the left puts its segment left of that one, a stub to the right puts it right
/// of it. The constraints are met in a topological order (a cycle is broken at the segment with the smallest interval, which
/// may then be crossed); every segment takes the lowest track right of those it must follow where no interval conflicts.
fn constrained(segments: &[Segment]) -> (Vec<usize>, usize) {
    let n = segments.len();
    let mut preds: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut succs: Vec<Vec<usize>> = vec![Vec::new(); n];
    // `before[i]`: the segments that must lie left of `i`.
    for b in 0..n {
        for a in 0..n {
            if a == b {
                continue;
            }
            let (sa, sb) = (&segments[a], &segments[b]);
            if let Some(l) = sb.left {
                if sa.lo + 1e-9 < l && l < sa.hi - 1e-9 {
                    // b is left of a.
                    preds[a].push(b);
                    succs[b].push(a);
                }
            }
            if let Some(r) = sb.right {
                if sa.lo + 1e-9 < r && r < sa.hi - 1e-9 {
                    // b is right of a.
                    preds[b].push(a);
                    succs[a].push(b);
                }
            }
        }
    }
    let rank = |i: usize| (segments[i].lo, segments[i].hi, segments[i].key, i);
    let mut order: Vec<usize> = Vec::with_capacity(n);
    let mut remaining: Vec<usize> = preds.iter().map(Vec::len).collect();
    let mut placed = vec![false; n];
    let mut ready: std::collections::BTreeSet<(u64, u64, usize, usize)> = Default::default();
    // Keys that sort like the intervals: total order bits of the floats.
    let bits = |x: f64| {
        let b = x.to_bits();
        if b >> 63 == 1 {
            !b
        } else {
            b | (1 << 63)
        }
    };
    let key = |i: usize| {
        let r = rank(i);
        (bits(r.0), bits(r.1), r.2, r.3)
    };
    for i in 0..n {
        if remaining[i] == 0 {
            ready.insert(key(i));
        }
    }
    let mut waiting: std::collections::BTreeSet<(u64, u64, usize, usize)> =
        (0..n).filter(|&i| remaining[i] != 0).map(key).collect();
    while order.len() < n {
        let next = match ready.iter().next().copied() {
            Some(k) => {
                ready.remove(&k);
                k.3
            }
            None => {
                // A cycle: the segment with the smallest interval goes first, its constraints dropped.
                let k = *waiting.iter().next().expect("segments are left");
                k.3
            }
        };
        if placed[next] {
            continue;
        }
        placed[next] = true;
        waiting.remove(&key(next));
        order.push(next);
        for &s in &succs[next] {
            if placed[s] {
                continue;
            }
            remaining[s] = remaining[s].saturating_sub(1);
            if remaining[s] == 0 && waiting.remove(&key(s)) {
                ready.insert(key(s));
            }
        }
    }
    let mut track = vec![0usize; n];
    let mut on_track: Vec<Vec<(f64, f64)>> = Vec::new();
    let mut done_before = vec![false; n];
    for i in order {
        let mut t = preds[i]
            .iter()
            .filter(|&&p| done_before[p])
            .map(|&p| track[p] + 1)
            .max()
            .unwrap_or(0);
        loop {
            if t == on_track.len() {
                on_track.push(Vec::new());
            }
            let (lo, hi) = (segments[i].lo, segments[i].hi);
            if on_track[t]
                .iter()
                .all(|&(l, h)| h < lo - 1e-9 || l > hi + 1e-9)
            {
                on_track[t].push((lo, hi));
                track[i] = t;
                break;
            }
            t += 1;
        }
        done_before[i] = true;
    }
    (track, on_track.len())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn layout(
    _graph: &Graph,
    prep: &Prepared,
    plan: &Plan,
    node_index: &BTreeMap<&str, &Node>,
    container: &str,
    done: &BTreeMap<String, ContainerResult>,
    options: &LayoutOptions,
    at_level: &[usize],
    entering: &[usize],
    leaving: &[usize],
) -> Result<ContainerResult, String> {
    if prep.reversed {
        return Err("a reversed axis".into());
    }
    let vertical = prep.vertical;
    let columns = plan
        .columns
        .get(container)
        .ok_or_else(|| format!("container {container}: no ranks in the global order"))?;
    let ncols = columns.len() as i64;
    let kids = &prep.children[container];
    let mut column_of: BTreeMap<&str, usize> = BTreeMap::new();
    for (j, column) in columns.iter().enumerate() {
        for k in column {
            column_of.insert(k.as_str(), j);
        }
    }
    if column_of.len() != kids.len() {
        return Err(format!(
            "container {container}: the global order misses children"
        ));
    }
    // Sizes along (f) and across (c) the flow.
    let mut size: BTreeMap<&str, (f64, f64)> = BTreeMap::new();
    for k in kids {
        let node = node_index[k.as_str()];
        let (w, h) = if let Some(r) = done.get(k) {
            r.size
        } else if node.shape != arqlet_model::NodeShape::Rect {
            return Err(format!("{k} is not a rectangle"));
        } else if let Some(s) = options.node_sizes.get(k) {
            (s.width, s.height)
        } else {
            (180., 54.)
        };
        size.insert(k.as_str(), if vertical { (h, w) } else { (w, h) });
    }
    // Cells: across position of every child in its column (centred on the tallest column).
    let extent: Vec<f64> = columns
        .iter()
        .map(|c| {
            c.iter().map(|k| size[k.as_str()].1).sum::<f64>()
                + CELL_GAP * c.len().saturating_sub(1) as f64
        })
        .collect();
    let tallest = extent.iter().copied().fold(0., f64::max);
    let mut cell_c: BTreeMap<&str, f64> = BTreeMap::new();
    for (j, column) in columns.iter().enumerate() {
        let mut at = (tallest - extent[j]) / 2.;
        for k in column {
            cell_c.insert(k.as_str(), at);
            at += size[k.as_str()].1 + CELL_GAP;
        }
    }
    let inner = |e: usize| -> &str {
        let info = &prep.edges[e];
        let node = if prep.leaving.get(container).is_some_and(|l| l.contains(&e)) {
            &info.source
        } else {
            &info.target
        };
        let kid = super::lift(prep, container, node);
        kids.iter()
            .find(|k| **k == kid)
            .map(String::as_str)
            .expect("a child of the container")
    };
    // The border ports: at the height of the child they lead to, at least `PORT_SPACING` apart, in the order of the plan.
    let spread = |list: &[usize]| -> Vec<f64> {
        let mut at: Vec<f64> = Vec::with_capacity(list.len());
        for &e in list {
            let k = inner(e);
            let ideal = cell_c[k] + size[k].1 / 2.;
            at.push(match at.last() {
                Some(last) => ideal.max(last + PORT_SPACING),
                None => ideal,
            });
        }
        at
    };
    let entry_c = spread(entering);
    let exit_c = spread(leaving);
    let tallest = tallest
        .max(entry_c.last().map_or(0., |c| c + PORT_SPACING))
        .max(exit_c.last().map_or(0., |c| c + PORT_SPACING));
    // The sub-edges in the direction of the layout: (edge, from, to), with a border as `None`.
    enum Side<'a> {
        Kid(&'a str),
        Entry(usize),
        Exit(usize),
    }
    let mut edges: Vec<(usize, Side, Side)> = Vec::new();
    for &e in at_level {
        let info = &prep.edges[e];
        let (mut a, mut b) = (
            super::lift(prep, container, &info.source),
            super::lift(prep, container, &info.target),
        );
        if plan.back[e] {
            std::mem::swap(&mut a, &mut b);
        }
        let find = |id: &str| {
            kids.iter()
                .find(|k| k.as_str() == id)
                .map(String::as_str)
                .expect("a child")
        };
        edges.push((e, Side::Kid(find(&a)), Side::Kid(find(&b))));
    }
    for (i, &e) in entering.iter().enumerate() {
        edges.push((e, Side::Entry(i), Side::Kid(inner(e))));
    }
    for (i, &e) in leaving.iter().enumerate() {
        edges.push((e, Side::Kid(inner(e)), Side::Exit(i)));
    }
    // Slots of the leaves: the out side and the in side, ordered by the place of the far end.
    let far_c = |side: &Side| -> f64 {
        match side {
            Side::Kid(k) => cell_c[k] + size[k].1 / 2.,
            Side::Entry(i) => entry_c[*i],
            Side::Exit(i) => exit_c[*i],
        }
    };
    let mut out_slots: BTreeMap<&str, Vec<(f64, usize)>> = BTreeMap::new();
    let mut in_slots: BTreeMap<&str, Vec<(f64, usize)>> = BTreeMap::new();
    for (e, from, to) in &edges {
        if let (Side::Kid(a), Side::Kid(b)) = (from, to) {
            if a == b {
                continue;
            }
        }
        if let Side::Kid(a) = from {
            if !done.contains_key(*a) {
                out_slots.entry(a).or_default().push((far_c(to), *e));
            }
        }
        if let Side::Kid(b) = to {
            if !done.contains_key(*b) {
                in_slots.entry(b).or_default().push((far_c(from), *e));
            }
        }
    }
    let slot = |slots: &BTreeMap<&str, Vec<(f64, usize)>>, k: &str, e: usize| -> f64 {
        let list = &slots[k];
        let mut order: Vec<(f64, usize)> = list.clone();
        order.stable_sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let i = order.iter().position(|x| x.1 == e).expect("a slot");
        cell_c[k] + size[k].1 * (i + 1) as f64 / (order.len() + 1) as f64
    };
    // A block's port on the side the layout leaves (or enters) by.
    let block_end = |k: &str, e: usize, out: bool| -> Result<End, String> {
        let r = &done[k];
        let (side, frac) = r
            .ports
            .get(&e)
            .ok_or_else(|| format!("{k} has no port for edge {e}"))?;
        let low = matches!(side, PortSide::Left | PortSide::Top);
        if low == out {
            return Err(format!("{k}: the port of edge {e} is on the wrong side"));
        }
        Ok(End {
            column: column_of[k] as i64,
            along: if low { 0. } else { size[k].0 },
            across: cell_c[k] + frac * size[k].1,
        })
    };
    let leaf_end = |slots: &BTreeMap<&str, Vec<(f64, usize)>>, k: &str, e: usize, out: bool| End {
        column: column_of[k] as i64,
        along: if out { size[k].0 } else { 0. },
        across: slot(slots, k, e),
    };
    let mut pieces: Vec<Piece> = Vec::new();
    let mut loops: Vec<(usize, &str)> = Vec::new();
    for (e, from, to) in &edges {
        let start = match from {
            Side::Kid(a) if done.contains_key(*a) => block_end(a, *e, true)?,
            Side::Kid(a) => {
                if let Side::Kid(b) = to {
                    if a == b {
                        loops.push((*e, a));
                        continue;
                    }
                }
                leaf_end(&out_slots, a, *e, true)
            }
            Side::Entry(i) => End {
                column: -1,
                along: 0.,
                across: entry_c[*i],
            },
            Side::Exit(_) => unreachable!("an exit is never a source"),
        };
        let end = match to {
            Side::Kid(b) if done.contains_key(*b) => block_end(b, *e, false)?,
            Side::Kid(b) => leaf_end(&in_slots, b, *e, false),
            Side::Exit(i) => End {
                column: ncols,
                along: 0.,
                across: exit_c[*i],
            },
            Side::Entry(_) => unreachable!("an entry is never a target"),
        };
        let kind = if end.column == start.column + 1 {
            Kind::Adjacent
        } else {
            Kind::Long((start.across + end.across) / 2. < tallest / 2.)
        };
        pieces.push(Piece {
            edge: *e,
            from: start,
            to: end,
            kind,
        });
    }
    // Vertical tracks per channel: channel `j` lies before column `j` (the last after the last column).
    let channels = (ncols + 1) as usize;
    let mut segments: Vec<Vec<Segment>> = vec![Vec::new(); channels];
    // Key of a segment: piece index * 2 + (0 the source side, 1 the target side).
    for (i, p) in pieces.iter().enumerate() {
        let (cs, ct) = (p.from.across, p.to.across);
        match p.kind {
            Kind::Adjacent => {
                if (cs - ct).abs() > 1e-9 {
                    segments[p.to.column as usize].push(Segment {
                        lo: cs.min(ct),
                        hi: cs.max(ct),
                        left: Some(cs),
                        right: Some(ct),
                        key: i * 2,
                    });
                }
            }
            Kind::Long(top) => {
                let reach = |c: f64| if top { (TOP, c) } else { (c, BOTTOM) };
                let (lo, hi) = reach(cs);
                segments[(p.from.column + 1) as usize].push(Segment {
                    lo,
                    hi,
                    left: Some(cs),
                    right: None,
                    key: i * 2,
                });
                let (lo, hi) = reach(ct);
                segments[p.to.column as usize].push(Segment {
                    lo,
                    hi,
                    left: None,
                    right: Some(ct),
                    key: i * 2 + 1,
                });
            }
        }
    }
    let mut track_of: BTreeMap<usize, usize> = BTreeMap::new();
    let mut tracks: Vec<usize> = Vec::with_capacity(channels);
    for channel in &segments {
        let (assigned, count) = constrained(channel);
        for (seg, t) in channel.iter().zip(assigned) {
            track_of.insert(seg.key, t);
        }
        tracks.push(count);
    }
    // Positions along the flow.
    let low_room = if vertical { HEADER } else { 0. };
    let mut channel_start = vec![0.; channels];
    let mut column_start = vec![0.; ncols as usize];
    let mut at = 0.;
    for j in 0..channels {
        channel_start[j] = at;
        let minimum = if j == 0 {
            MIN_CHANNEL + low_room
        } else {
            MIN_CHANNEL
        };
        at += minimum.max((tracks[j] + 1) as f64 * TRACK);
        if (j as i64) < ncols {
            column_start[j] = at;
            at += columns[j]
                .iter()
                .map(|k| size[k.as_str()].0)
                .fold(0., f64::max);
        }
    }
    let total_f = at;
    let track_f =
        |channel: usize, track: usize| channel_start[channel] + (track + 1) as f64 * TRACK;
    let f_of = |end: &End| -> f64 {
        if end.column < 0 {
            0.
        } else if end.column >= ncols {
            total_f
        } else {
            column_start[end.column as usize] + end.along
        }
    };
    // Corridors: the horizontal runs of the long pieces.
    let mut top_runs: Vec<(f64, f64, usize)> = Vec::new();
    let mut bottom_runs: Vec<(f64, f64, usize)> = Vec::new();
    let mut run_f: BTreeMap<usize, (f64, f64)> = BTreeMap::new();
    for (i, p) in pieces.iter().enumerate() {
        if let Kind::Long(top) = p.kind {
            let x1 = track_f((p.from.column + 1) as usize, track_of[&(i * 2)]);
            let x2 = track_f(p.to.column as usize, track_of[&(i * 2 + 1)]);
            let run = (x1.min(x2), x1.max(x2), i);
            if top {
                top_runs.push(run);
            } else {
                bottom_runs.push(run);
            }
            run_f.insert(i, (x1, x2));
        }
    }
    let (top_track, top_count) = colour(&top_runs);
    let (bottom_track, bottom_count) = colour(&bottom_runs);
    let low_across = if vertical { PAD } else { HEADER };
    let content = low_across + (top_count + 1) as f64 * TRACK + TRACK;
    let content_end = content + tallest;
    let total_c = content_end + (bottom_count + 1) as f64 * TRACK + PAD;
    let top_y = |t: usize| low_across + (t + 1) as f64 * TRACK;
    let bottom_y = |t: usize| content_end + (t + 1) as f64 * TRACK;
    let mut top_of: BTreeMap<usize, usize> = BTreeMap::new();
    for (run, t) in top_runs.iter().zip(top_track) {
        top_of.insert(run.2, t);
    }
    let mut bottom_of: BTreeMap<usize, usize> = BTreeMap::new();
    for (run, t) in bottom_runs.iter().zip(bottom_track) {
        bottom_of.insert(run.2, t);
    }
    let phys = |f: f64, c: f64| {
        if vertical {
            Point { x: c, y: f }
        } else {
            Point { x: f, y: c }
        }
    };
    let mut result = ContainerResult {
        size: if vertical {
            (total_c, total_f)
        } else {
            (total_f, total_c)
        },
        ..Default::default()
    };
    for k in kids {
        let (f, c) = (
            column_start[column_of[k.as_str()]],
            content + cell_c[k.as_str()],
        );
        let (sf, sc) = size[k.as_str()];
        result.boxes.insert(
            k.clone(),
            if vertical {
                Rect {
                    x: c,
                    y: f,
                    width: sc,
                    height: sf,
                }
            } else {
                Rect {
                    x: f,
                    y: c,
                    width: sf,
                    height: sc,
                }
            },
        );
    }
    // The routes.
    let clean = |points: Vec<Point>| -> Vec<Point> {
        let mut out: Vec<Point> = Vec::with_capacity(points.len());
        for p in points {
            if out
                .last()
                .is_some_and(|l| (l.x - p.x).abs() < 1e-9 && (l.y - p.y).abs() < 1e-9)
            {
                continue;
            }
            while out.len() >= 2 {
                let (a, b) = (&out[out.len() - 2], &out[out.len() - 1]);
                let same_x = (a.x - b.x).abs() < 1e-9 && (b.x - p.x).abs() < 1e-9;
                let same_y = (a.y - b.y).abs() < 1e-9 && (b.y - p.y).abs() < 1e-9;
                if same_x || same_y {
                    out.pop();
                } else {
                    break;
                }
            }
            out.push(p);
        }
        out
    };
    for (i, p) in pieces.iter().enumerate() {
        let (fs, cs) = (f_of(&p.from), content + p.from.across);
        let (ft, ct) = (f_of(&p.to), content + p.to.across);
        let mut points = vec![phys(fs, cs)];
        match p.kind {
            Kind::Adjacent => {
                if (cs - ct).abs() > 1e-9 {
                    let x = track_f(p.to.column as usize, track_of[&(i * 2)]);
                    points.push(phys(x, cs));
                    points.push(phys(x, ct));
                }
            }
            Kind::Long(top) => {
                let (x1, x2) = run_f[&i];
                let corridor = if top {
                    top_y(top_of[&i])
                } else {
                    bottom_y(bottom_of[&i])
                };
                points.push(phys(x1, cs));
                points.push(phys(x1, corridor));
                points.push(phys(x2, corridor));
                points.push(phys(x2, ct));
            }
        }
        points.push(phys(ft, ct));
        result.routes.insert(p.edge, clean(points));
        let low_side = if vertical {
            PortSide::Top
        } else {
            PortSide::Left
        };
        let high_side = if vertical {
            PortSide::Bottom
        } else {
            PortSide::Right
        };
        if p.from.column < 0 {
            result
                .ports
                .insert(p.edge, (low_side, (cs / total_c).clamp(0., 1.)));
        }
        if p.to.column >= ncols {
            result
                .ports
                .insert(p.edge, (high_side, (ct / total_c).clamp(0., 1.)));
        }
    }
    for (e, k) in loops {
        let f0 = column_start[column_of[k]] + size[k].0 / 2.;
        let c0 = content + cell_c[k];
        let points = vec![
            phys(f0 - LOOP, c0),
            phys(f0 - LOOP, c0 - LOOP),
            phys(f0 + LOOP, c0 - LOOP),
            phys(f0 + LOOP, c0),
        ];
        result.routes.insert(e, points);
    }
    Ok(result)
}
