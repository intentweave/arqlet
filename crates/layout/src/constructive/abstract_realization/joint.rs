//! One selected disjunctive order: separate longitudinal lanes, or order their bends.
//! This is bounded compaction of an existing drawing, not path or offset search.
use super::*;
use arqlet_model::StableSort;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub longitudinal_pairs: usize,
    pub temporal_constraints: usize,
    /// First longitudinal interval must end before the second starts.
    pub temporal_orders: Vec<(String, usize, String, usize)>,
    pub unseparable_pairs: usize,
    pub cross_flow_constraints: usize,
    /// Edges whose orders closed a cycle. A first selection that closes one is repeated with a cycle check
    /// (`reserve_once`), which keeps the cycle to the one edge whose order it cannot place.
    pub blocked_edges: usize,
    pub capacity_edges: usize,
    pub shifted: usize,
    pub bends: Vec<BendReservation>,
    /// Absolute flow-coordinate difference constraints, including zero-distance ordering.
    pub precedences: Vec<(usize, usize, f64)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BendReservation {
    pub edge: String,
    pub section: usize,
    pub area: String,
    pub rank: usize,
    pub bounds: (f64, f64),
    pub preferred: f64,
    pub coordinate: Option<f64>,
}

struct Bend {
    reservation: BendReservation,
    /// The rank of `reservation.edge` among the plan's edge names (sorted): the name as a dense number (`Dead`).
    erank: u32,
    origin: f64,
    cross: (f64, f64),
    /// Room the channel needs beyond the bend's upper bound for a port lead there (`lead_segments`): the demand adds it.
    high_reserve: f64,
    /// Provisional (`LayoutOptions::shared_tracks`): the other edges whose bend in this channel is this one (edge and
    /// section): the edges of one group share one bend per channel, so they come out on one track.
    members: Vec<(String, usize)>,
}

/// The segments across the flow of the port leads (option `portSides`, `Prepared::lead`), by edge: (edge, vertical flow,
/// place along the flow, range across it). A lead around its node stands in the channel beside it; the bends there keep a
/// track from it.
fn lead_segments(trials: &BTreeMap<String, Trial>) -> Vec<(&str, bool, f64, (f64, f64))> {
    let mut out = Vec::new();
    for (edge, trial) in trials {
        let p = &trial.prepared;
        if p.lead.0.is_empty() && p.lead.1.is_empty() {
            continue;
        }
        let first: Vec<&Point> = p.lead.0.iter().chain(std::iter::once(&p.start)).collect();
        let last: Vec<&Point> = std::iter::once(&p.end).chain(p.lead.1.iter()).collect();
        for part in [first, last] {
            for w in part.windows(2) {
                let (a, b) = (frame(p.vertical, w[0]), frame(p.vertical, w[1]));
                if (a.0 - b.0).abs() < EPS && (a.1 - b.1).abs() > EPS {
                    out.push((edge.as_str(), p.vertical, a.0, (a.1.min(b.1), a.1.max(b.1))));
                }
            }
        }
    }
    out
}

/// The index of the longitudinal sweep: the active set by direction of flow, in the order of the body (preferred lane,
/// then edge), over the lane domains. Values are finite: a real `-inf` would equal the empty slot, and a `NaN` would
/// never expire (`total_cmp`); the sweep's intervals and domains come from checked geometry.
struct LaneSweep {
    by_lane: [Vec<usize>; 2],
    slot: Vec<usize>,
    lower_index: [active::MaxTree; 2],
    upper_index: [active::MaxTree; 2],
    expiry: active::Expiry,
}

impl LaneSweep {
    fn new(longitudinal: &[Longitudinal]) -> Self {
        let mut by_lane: [Vec<usize>; 2] = [Vec::new(), Vec::new()];
        for (i, l) in longitudinal.iter().enumerate() {
            by_lane[usize::from(l.vertical)].push(i);
        }
        let mut slot = vec![0usize; longitudinal.len()];
        for list in &mut by_lane {
            list.stable_sort_by(|&x, &y| {
                let (a, b) = (&longitudinal[x], &longitudinal[y]);
                a.preferred
                    .partial_cmp(&b.preferred)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.erank.cmp(&b.erank))
                    .then(x.cmp(&y))
            });
            for (at, &i) in list.iter().enumerate() {
                slot[i] = at;
            }
        }
        let tree = |d: usize| active::MaxTree::new(by_lane[d].len());
        Self {
            lower_index: [tree(0), tree(1)],
            upper_index: [tree(0), tree(1)],
            by_lane,
            slot,
            expiry: active::Expiry::default(),
        }
    }

    /// Takes out the members whose flow interval ends at or before `limit`.
    fn expire(&mut self, longitudinal: &[Longitudinal], limit: f64) {
        while let Some(j) = self.expiry.pop_through(limit) {
            let direction = usize::from(longitudinal[j].vertical);
            self.lower_index[direction].set(self.slot[j], f64::NEG_INFINITY);
            self.upper_index[direction].set(self.slot[j], f64::NEG_INFINITY);
        }
    }

    /// The active members that may pair with `a` (at position `i`), in the order of the scan; the body's first test
    /// then decides exactly. A partner below `a` is a slot before it, one above a slot after it.
    fn candidates(&self, i: usize, a: &Longitudinal, track: f64, found: &mut Vec<usize>) {
        let direction = usize::from(a.vertical);
        let at = self.slot[i];
        found.clear();
        // A partner `b` below `a`: `a.cross.1 - b.cross.0 < track - EPS`, monotone in `b.cross.0`.
        self.lower_index[direction].collect(0, at + 1, &|v| a.cross.1 - v < track - EPS, found);
        // A partner `b` above `a`: `b.cross.1 - a.cross.0 < track - EPS`, monotone in `-b.cross.1`.
        self.upper_index[direction].collect(
            at,
            self.by_lane[direction].len(),
            &|negated| -negated - a.cross.0 < track - EPS,
            found,
        );
        for slot in found.iter_mut() {
            *slot = self.by_lane[direction][*slot];
        }
        found.sort_unstable();
        found.dedup();
    }

    fn insert(&mut self, i: usize, a: &Longitudinal) {
        debug_assert!(
            [a.cross.0, a.cross.1, a.main.1]
                .iter()
                .all(|v| v.is_finite()),
            "indexed lane domains and interval ends are finite"
        );
        let direction = usize::from(a.vertical);
        self.lower_index[direction].set(self.slot[i], a.cross.0);
        self.upper_index[direction].set(self.slot[i], -a.cross.1);
        self.expiry.insert(a.main.1, i);
    }
}

#[derive(Clone, Copy)]
enum End {
    Fixed(f64),
    Bend(usize),
}

struct Longitudinal {
    edge: String,
    /// The rank of `edge` among the plan's edge names (sorted): the order and the equality of the names, as a number.
    erank: u32,
    junction: usize,
    vertical: bool,
    cross: (f64, f64),
    preferred: f64,
    main: (f64, f64),
    start: End,
    end: End,
}

fn end_bound(end: End, bends: &[Bend], upper: bool) -> f64 {
    match end {
        End::Fixed(at) => at,
        End::Bend(i) => {
            if upper {
                bends[i].reservation.bounds.1
            } else {
                bends[i].reservation.bounds.0
            }
        }
    }
}

fn precedence(
    from: End,
    to: End,
    bends: &mut [Bend],
    constraints: &mut BTreeMap<(usize, usize), f64>,
) {
    match (from, to) {
        (End::Bend(a), End::Bend(b)) => {
            constraints.entry((a, b)).or_insert(0.);
        }
        (End::Bend(a), End::Fixed(at)) => {
            bends[a].reservation.bounds.1 = bends[a].reservation.bounds.1.min(at);
        }
        (End::Fixed(at), End::Bend(b)) => {
            bends[b].reservation.bounds.0 = bends[b].reservation.bounds.0.max(at);
        }
        (End::Fixed(_), End::Fixed(_)) => {}
    }
}

fn topological(bends: &[Bend], constraints: &BTreeMap<(usize, usize), f64>) -> Vec<usize> {
    let mut incoming = vec![0; bends.len()];
    let mut outgoing = vec![Vec::new(); bends.len()];
    for &(a, b) in constraints.keys() {
        incoming[b] += 1;
        outgoing[a].push(b);
    }
    let mut preference: Vec<_> = (0..bends.len()).collect();
    preference.stable_sort_by(|&a, &b| {
        bends[a]
            .reservation
            .preferred
            .total_cmp(&bends[b].reservation.preferred)
            .then(a.cmp(&b))
    });
    let mut priority = vec![0; bends.len()];
    for (i, &v) in preference.iter().enumerate() {
        priority[v] = i;
    }
    let mut ready: BTreeSet<_> = (0..bends.len())
        .filter(|&i| incoming[i] == 0)
        .map(|i| (priority[i], i))
        .collect();
    let mut order = Vec::new();
    while let Some((_, i)) = ready.pop_first() {
        order.push(i);
        for &j in &outgoing[i] {
            incoming[j] -= 1;
            if incoming[j] == 0 {
                ready.insert((priority[j], j));
            }
        }
    }
    order
}

fn snap(value: f64, origin: f64, track: f64, up: bool) -> f64 {
    let units = (value - origin) / track;
    origin
        + if up {
            (units - EPS / track).ceil()
        } else {
            (units + EPS / track).floor()
        } * track
}

/// The channel rule of `reserve_once` without its pairs: two bends of one channel whose cross ranges come within a track
/// (`a.cross.0 < b.cross.1 + track - EPS` and the reverse, i.e. the half-open ranges `[cross.0, cross.1 + track - EPS)`
/// overlap) keep a track apart, the earlier in `order` first. Holds the bends given so far with a value, per channel, and
/// answers the greatest (`max`) or least value among those whose range overlaps a bend's. A channel with an empty range
/// (which the half-open test would not decide as the pair test does) is answered by testing every pair.
struct Overlaps<'a> {
    bends: &'a [Bend],
    track: f64,
    max: bool,
    channel_of: Vec<usize>,
    coords: Vec<Vec<f64>>,
    trees: Vec<Option<crate::range_tree::RangeTree<f64>>>,
    given: Vec<Vec<(usize, f64)>>,
}

/// A tree of the greatest (`max`) or least values over `pieces`.
fn new_tree(pieces: usize, max: bool) -> crate::range_tree::RangeTree<f64> {
    if max {
        crate::range_tree::RangeTree::new(pieces, f64::NEG_INFINITY, f64::max)
    } else {
        crate::range_tree::RangeTree::new(pieces, f64::INFINITY, f64::min)
    }
}

impl<'a> Overlaps<'a> {
    fn new(bends: &'a [Bend], channels: &[Vec<usize>], track: f64, max: bool) -> Self {
        let mut channel_of = vec![usize::MAX; bends.len()];
        let mut coords = Vec::with_capacity(channels.len());
        let mut trees = Vec::with_capacity(channels.len());
        for (c, members) in channels.iter().enumerate() {
            let mut points = Vec::with_capacity(2 * members.len());
            let mut empty = false;
            for &i in members {
                channel_of[i] = c;
                let (lo, hi) = (bends[i].cross.0, bends[i].cross.1 + track - EPS);
                empty |= !(lo < hi);
                points.push(lo);
                points.push(hi);
            }
            points.stable_sort_by(f64::total_cmp);
            points.dedup();
            let pieces = points.len().saturating_sub(1);
            trees.push((!empty && pieces > 0).then(|| new_tree(pieces, max)));
            coords.push(points);
        }
        Overlaps {
            bends,
            track,
            max,
            channel_of,
            given: vec![Vec::new(); channels.len()],
            coords,
            trees,
        }
    }

    fn span(&self, c: usize, i: usize) -> (usize, usize) {
        let at = |v: f64| self.coords[c].partition_point(|&x| x < v);
        let b = &self.bends[i];
        (at(b.cross.0), at(b.cross.1 + self.track - EPS))
    }

    fn overlap(&self, a: usize, b: usize) -> bool {
        let (x, y) = (&self.bends[a], &self.bends[b]);
        x.cross.0 < y.cross.1 + self.track - EPS && y.cross.0 < x.cross.1 + self.track - EPS
    }

    /// Gives bend `i` the value `v`.
    fn give(&mut self, i: usize, v: f64) {
        let c = self.channel_of[i];
        if c == usize::MAX {
            return;
        }
        self.given[c].push((i, v));
        let (a, b) = self.span(c, i);
        if let Some(tree) = self.trees[c].as_mut() {
            tree.raise(a, b, v);
        }
    }

    /// The greatest (or least) value given to a bend whose range overlaps bend `i`'s, if any.
    fn extreme(&self, i: usize) -> Option<f64> {
        let c = self.channel_of[i];
        if c == usize::MAX {
            return None;
        }
        let v = match &self.trees[c] {
            Some(tree) => {
                let (a, b) = self.span(c, i);
                tree.extreme(a, b)
            }
            None => self.given[c]
                .iter()
                .filter(|&&(j, _)| j != i && self.overlap(i, j))
                .map(|&(_, v)| v)
                .fold(
                    if self.max {
                        f64::NEG_INFINITY
                    } else {
                        f64::INFINITY
                    },
                    |x, y| {
                        if self.max {
                            x.max(y)
                        } else {
                            x.min(y)
                        }
                    },
                ),
        };
        v.is_finite().then_some(v)
    }

    /// Takes back every value given to a bend of `edge` (its edge failed).
    fn forget(&mut self, edge: u32) {
        for c in 0..self.given.len() {
            if !self.given[c]
                .iter()
                .any(|&(j, _)| self.bends[j].erank == edge)
            {
                continue;
            }
            let kept: Vec<(usize, f64)> = self.given[c]
                .iter()
                .copied()
                .filter(|&(j, _)| self.bends[j].erank != edge)
                .collect();
            self.given[c].clear();
            if let Some(tree) = self.trees[c].as_mut() {
                *tree = new_tree(tree.pieces(), self.max);
            }
            for (j, v) in kept {
                self.give(j, v);
            }
        }
    }
}

/// The coordinate of every bend that was placed, by edge: (area, rank, coordinate) in the order the bends were placed. A
/// later one of the same area and rank stands for the earlier (`bend_at`).
pub(super) type Bends = BTreeMap<String, Vec<(String, usize, f64)>>;

/// The coordinate of `edge`'s bend in the channel `rank` of `area`, if one was placed (the last, if several were).
pub(super) fn bend_at(bends: &Bends, edge: &str, area: &str, rank: usize) -> Option<f64> {
    bends
        .get(edge)?
        .iter()
        .rev()
        .find(|b| b.1 == rank && b.0 == area)
        .map(|b| b.2)
}

fn place_bend(bends: &mut Bends, edge: &str, area: &str, rank: usize, at: f64) {
    let list = match bends.get_mut(edge) {
        Some(list) => list,
        None => bends.entry(edge.to_string()).or_default(),
    };
    list.push((area.to_string(), rank, at));
}

/// A channel's assignments by edge, built once per channel when first asked (a channel of a dense graph holds thousands,
/// and every section of every edge asks): the first assignment of an edge, as a scan finds it. The channel is told by its
/// address: a caller passes one `Channel` per (area, rank), so the address stands for the pair, and a lookup compares
/// numbers. The maps are only looked into, never walked, so their order does not matter.
pub(super) type Assigned<'c> = BTreeMap<usize, HashMap<&'c str, f64>>;

/// The coordinate of `edge`'s first assignment in channel `c`, from `assigned` (filled on first use).
pub(super) fn assigned_in<'c>(
    assigned: &mut Assigned<'c>,
    c: &'c Channel,
    edge: &str,
) -> Option<f64> {
    assigned
        .entry(c as *const Channel as usize)
        .or_insert_with(|| {
            let mut by_edge = HashMap::with_capacity(c.assignments.len());
            for a in &c.assignments {
                by_edge.entry(a.0.as_str()).or_insert(a.2);
            }
            by_edge
        })
        .get(edge)
        .copied()
}

/// Whether each edge of `bends` has failed, by the rank of its name (`Bend::erank`): the checks of the compaction ask once per
/// bend and per constraint, and a number is read where a name was looked up in `failed`.
fn dead_edges(bends: &[Bend], failed: &BTreeMap<String, Failure>) -> Vec<bool> {
    let mut dead = vec![
        false;
        bends
            .iter()
            .map(|b| b.erank as usize + 1)
            .max()
            .unwrap_or(0)
    ];
    if !failed.is_empty() {
        for b in bends {
            if failed.contains_key(&b.reservation.edge) {
                dead[b.erank as usize] = true;
            }
        }
    }
    dead
}

fn compact(
    bends: &[Bend],
    constraints: &BTreeMap<(usize, usize), f64>,
    channel_members: &[Vec<usize>],
    order: &[usize],
    failed: &mut BTreeMap<String, Failure>,
    track: f64,
) -> Result<Vec<f64>, String> {
    let mut dead = dead_edges(bends, failed);
    let mut previous = vec![Vec::new(); bends.len()];
    for (&(a, b), &distance) in constraints {
        if !dead[bends[a].erank as usize] && !dead[bends[b].erank as usize] {
            previous[b].push((a, distance));
        }
    }
    let mut values = vec![0.; bends.len()];
    // The channel rule (`Overlaps`): the earlier bends of the channel, a track before.
    let mut below = Overlaps::new(bends, channel_members, track, true);
    for &i in order {
        let b = &bends[i];
        if dead[b.erank as usize] {
            continue;
        }
        let need = previous[i]
            .iter()
            .filter(|&&(j, _)| !dead[bends[j].erank as usize])
            .fold(b.reservation.bounds.0, |v, &(j, distance)| {
                v.max(values[j] + distance)
            });
        let need = below.extreme(i).map_or(need, |v| need.max(v + track));
        let at = snap(need, b.origin, track, true);
        if !at.is_finite() {
            return Err("Nonfinite joint bend compaction".into());
        }
        if at > b.reservation.bounds.1 + EPS {
            dead[b.erank as usize] = true;
            failed.insert(
                b.reservation.edge.clone(),
                Failure::JointCapacity {
                    section: b.reservation.section,
                    required: at - b.reservation.bounds.0,
                    available: b.reservation.bounds.1 - b.reservation.bounds.0,
                },
            );
            // The edge's earlier bends no longer bind the others.
            below.forget(b.erank);
        } else {
            values[i] = at;
            below.give(i, at);
        }
    }
    if failed.values().any(|f| {
        matches!(f, Failure::JointCapacity { required, available, .. }
        if !required.is_finite() || !available.is_finite())
    }) {
        return Err("Nonfinite joint capacity requirement".into());
    }
    let mut upper: Vec<_> = bends
        .iter()
        .map(|b| snap(b.reservation.bounds.1, b.origin, track, false))
        .collect();
    // The channel rule backwards: the later bends of the channel, a track after.
    let mut after = Overlaps::new(bends, channel_members, track, false);
    for &i in order.iter().rev() {
        if dead[bends[i].erank as usize] {
            continue;
        }
        if let Some(u) = after.extreme(i) {
            upper[i] = upper[i].min(snap(u - track, bends[i].origin, track, false));
        }
        after.give(i, upper[i]);
        for &(j, distance) in &previous[i] {
            if !dead[bends[j].erank as usize] {
                upper[j] = upper[j].min(snap(upper[i] - distance, bends[j].origin, track, false));
            }
        }
    }
    let mut below = Overlaps::new(bends, channel_members, track, true);
    for &i in order {
        let b = &bends[i];
        if dead[b.erank as usize] {
            continue;
        }
        let lower = previous[i]
            .iter()
            .filter(|&&(j, _)| !dead[bends[j].erank as usize])
            .fold(b.reservation.bounds.0, |v, &(j, distance)| {
                v.max(values[j] + distance)
            });
        let lower = below.extreme(i).map_or(lower, |v| lower.max(v + track));
        let lower = snap(lower, b.origin, track, true);
        values[i] = snap(b.reservation.preferred, b.origin, track, true)
            .min(upper[i])
            .max(lower);
        if !values[i].is_finite()
            || values[i] < b.reservation.bounds.0 - EPS
            || values[i] > b.reservation.bounds.1 + EPS
        {
            return Err("Invalid joint bend compaction bounds".into());
        }
        below.give(i, values[i]);
    }
    Ok(values)
}

struct Reserved {
    bends: Vec<Bend>,
    constraints: BTreeMap<(usize, usize), f64>,
    /// The bends of each channel in `order`: every two of one channel whose cross ranges come within a track keep a track
    /// apart along the flow, the earlier first. Kept as lists, not as pairs (a channel of a dense graph has millions of
    /// pairs): `compact` and `demand` find the binding one by a range query (`Overlaps`).
    channel_members: Vec<Vec<usize>>,
    /// Benchmark builds only: those pairs, for the diagnostics (`Summary::precedences`).
    #[cfg(feature = "benchmark-timings")]
    channel_pairs: Vec<((usize, usize), f64)>,
    order: Vec<usize>,
    failed: BTreeMap<String, Failure>,
    summary: Summary,
}

/// The bends of every unfailed edge with their precedences, in one topological order. When the selected orders close a
/// cycle (which would block every edge on it and downstream of it), the orders are selected again with a cycle check
/// (`reserve_once` with `careful`).
fn reserve(
    plan: &Plan,
    geometry: &coordination::Context<'_, '_>,
    trials: &BTreeMap<String, Trial>,
    spacing: Spacing,
    channels: &[Channel],
    additional_orders: &[(String, usize, String, usize)],
    narrow: bool,
) -> Result<Reserved, String> {
    let first = reserve_once(
        plan,
        geometry,
        trials,
        spacing,
        channels,
        additional_orders,
        narrow,
        false,
    )?;
    if first.summary.blocked_edges == 0 {
        return Ok(first);
    }
    reserve_once(
        plan,
        geometry,
        trials,
        spacing,
        channels,
        additional_orders,
        narrow,
        true,
    )
}

fn outgoing_of(n: usize, constraints: &BTreeMap<(usize, usize), f64>) -> Vec<Vec<usize>> {
    let mut outgoing = vec![Vec::new(); n];
    for &(a, b) in constraints.keys() {
        outgoing[a].push(b);
    }
    outgoing
}

/// Whether `to` reaches `from` along the constraints: an order `from` before `to` would close a cycle.
fn closes_cycle(from: End, to: End, outgoing: &[Vec<usize>]) -> bool {
    let (End::Bend(from), End::Bend(to)) = (from, to) else {
        return false;
    };
    let mut seen = vec![false; outgoing.len()];
    let mut stack = vec![to];
    while let Some(i) = stack.pop() {
        if i == from {
            return true;
        }
        if std::mem::replace(&mut seen[i], true) {
            continue;
        }
        stack.extend(outgoing[i].iter().copied());
    }
    false
}

/// The given orders (chain cuts) as precedences. With `careful`, an order that would close a cycle is left out and the edge
/// of its second interval fails with `JointOrder`.
fn given_orders(
    additional_orders: &[(String, usize, String, usize)],
    longitudinal: &[Longitudinal],
    bends: &mut [Bend],
    constraints: &mut BTreeMap<(usize, usize), f64>,
    cut: &mut BTreeMap<String, Failure>,
    summary: &mut Summary,
    careful: bool,
) -> Result<(), String> {
    for (first_edge, first_junction, second_edge, second_junction) in additional_orders {
        let first = longitudinal
            .iter()
            .find(|r| r.edge == *first_edge && r.junction == *first_junction)
            .ok_or_else(|| format!("Missing chain-cut interval {first_edge}:{first_junction}"))?;
        let second = longitudinal
            .iter()
            .find(|r| r.edge == *second_edge && r.junction == *second_junction)
            .ok_or_else(|| format!("Missing chain-cut interval {second_edge}:{second_junction}"))?;
        if first.edge == second.edge || first.vertical != second.vertical {
            return Err("Invalid chain-cut interval pair".into());
        }
        if careful
            && closes_cycle(
                first.end,
                second.start,
                &outgoing_of(bends.len(), constraints),
            )
        {
            if let End::Bend(i) = second.start {
                cut.entry(bends[i].reservation.edge.clone())
                    .or_insert(Failure::JointOrder {
                        section: bends[i].reservation.section,
                    });
            }
            continue;
        }
        precedence(first.end, second.start, bends, constraints);
        summary.temporal_constraints += 1;
        summary.temporal_orders.push((
            first.edge.clone(),
            first.junction,
            second.edge.clone(),
            second.junction,
        ));
    }
    Ok(())
}

/// One selection of the orders. With `careful`, an order that would close a cycle is replaced by the opposite order when
/// the bounds allow both, and otherwise left out; the edge of its second interval then fails with `JointOrder`, alone,
/// instead of every edge on the cycle and downstream of it.
#[allow(clippy::too_many_arguments)]
fn reserve_once(
    plan: &Plan,
    geometry: &coordination::Context<'_, '_>,
    trials: &BTreeMap<String, Trial>,
    spacing: Spacing,
    channels: &[Channel],
    additional_orders: &[(String, usize, String, usize)],
    narrow: bool,
    careful: bool,
) -> Result<Reserved, String> {
    let mut cut: BTreeMap<String, Failure> = BTreeMap::new();
    let mut bends = Vec::new();
    let mut longitudinal = Vec::new();
    let mut constraints = BTreeMap::<(usize, usize), f64>::new();
    let mut summary = Summary::default();
    // A channel per (area, rank) instead of a scan of all channels per section; the first of a pair wins, as in a scan.
    let mut channel_of = HashMap::<(&str, usize), &Channel>::new();
    for c in channels {
        channel_of.entry((c.area.as_str(), c.rank)).or_insert(c);
    }
    let mut assigned = Assigned::new();
    let mut group_bends: BTreeMap<(String, usize, String), usize> = BTreeMap::new();
    // The edges' names in order: an edge's rank in them stands for the name in the comparisons of the sweep.
    let mut names: Vec<&str> = plan.edges.iter().map(|e| e.edge.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    // The leads' owners by the rank of their name; an owner that is no edge of the plan (none is) matches no edge.
    let leads: Vec<(u32, bool, f64, (f64, f64))> = lead_segments(trials)
        .into_iter()
        .map(|(owner, vertical, at, range)| {
            let erank = names.binary_search(&owner).map_or(u32::MAX, |r| r as u32);
            (erank, vertical, at, range)
        })
        .collect();
    for edge in &plan.edges {
        // Growth demand (`narrow`) includes the edges whose channel is too narrow before it grows.
        let Some(trial) = trials.get(&edge.edge).filter(|t| match &t.failure {
            None => true,
            Some(Failure::NarrowChannel { .. }) => narrow,
            Some(_) => false,
        }) else {
            continue;
        };
        // The bend of each section: the edge's own, or the one its group has in that channel (`Plan::shared`).
        let erank = names
            .binary_search(&edge.edge.as_str())
            .expect("the edge is one of the plan's") as u32;
        let mut index: Vec<usize> = Vec::with_capacity(edge.sections.len());
        let group = plan.shared.get(&edge.edge);
        for (i, s) in edge.sections.iter().enumerate() {
            let (far, near) = geometry
                .main_span(&s.area, s.channel)
                .map_err(|f| format!("Joint channel geometry: {f:?}"))?;
            let origin = far + spacing.margin;
            let mut bounds = (
                origin.max(trial.prepared.from.0),
                (near - spacing.margin).min(trial.prepared.to.0),
            );
            // A port lead of another edge across this bend's range in the channel: the bend keeps a track from it, on the
            // channel's inner side (the lead stands a margin from the node it belongs to).
            let cross = (
                trial.lanes[i].min(trial.lanes[i + 1]),
                trial.lanes[i].max(trial.lanes[i + 1]),
            );
            let mut high_reserve: f64 = 0.;
            for &(owner, vertical, at, range) in &leads {
                if owner == erank
                    || vertical != trial.prepared.vertical
                    || at < far - EPS
                    || at > near + EPS
                    || range.0 >= cross.1 + spacing.track - EPS
                    || cross.0 >= range.1 + spacing.track - EPS
                {
                    continue;
                }
                if at - far <= near - at {
                    bounds.0 = bounds.0.max(at + spacing.track);
                } else {
                    bounds.1 = bounds.1.min(at - spacing.track);
                    high_reserve = spacing.track;
                }
            }
            let preferred = channel_of
                .get(&(s.area.as_str(), s.channel))
                .and_then(|c| assigned_in(&mut assigned, c, &edge.edge))
                .unwrap_or(far / 2. + near / 2.);
            if ![origin, bounds.0, bounds.1, preferred]
                .iter()
                .all(|v| v.is_finite())
            {
                return Err(format!("Nonfinite joint bend for {}", edge.edge));
            }
            // Only the last channel before the target is shared: after it each edge enters its node, so no lane of the
            // group runs on where another edge could be ordered between them.
            // Only the last channel before the target is shared: after it each edge enters its node, so no lane of the
            // group runs on where another edge could be ordered between them.
            let last = i + 1 == edge.sections.len();
            let key = group
                .filter(|_| last)
                .map(|g| (s.area.clone(), s.channel, g.clone()));
            if let Some(&shared) = key.as_ref().and_then(|k| group_bends.get(k)) {
                // A later member of the group: the group's bend takes in its bounds, cross range and reserve.
                let b: &mut Bend = &mut bends[shared];
                b.reservation.bounds = (
                    b.reservation.bounds.0.max(bounds.0),
                    b.reservation.bounds.1.min(bounds.1),
                );
                b.cross = (b.cross.0.min(cross.0), b.cross.1.max(cross.1));
                b.high_reserve = b.high_reserve.max(high_reserve);
                b.members.push((edge.edge.clone(), i));
                index.push(shared);
            } else {
                if let Some(k) = key {
                    group_bends.insert(k, bends.len());
                }
                index.push(bends.len());
                bends.push(Bend {
                    erank,
                    reservation: BendReservation {
                        edge: edge.edge.clone(),
                        section: i,
                        area: s.area.clone(),
                        rank: s.channel,
                        bounds,
                        preferred,
                        coordinate: None,
                    },
                    origin,
                    cross,
                    high_reserve,
                    members: Vec::new(),
                });
            }
            if i > 0 && index[i - 1] != index[i] {
                constraints.insert((index[i - 1], index[i]), 0.);
            }
        }
        for i in 0..trial.lanes.len() {
            let (_, cross) = geometry
                .domain(edge, trial, i)
                .map_err(|f| format!("Joint lane domain: {f:?}"))?;
            longitudinal.push(Longitudinal {
                edge: edge.edge.clone(),
                erank,
                junction: i,
                vertical: trial.prepared.vertical,
                cross,
                preferred: trial.lanes[i],
                main: (
                    if i == 0 {
                        trial.prepared.from.0
                    } else {
                        bends[index[i - 1]].reservation.preferred
                    },
                    if i == edge.sections.len() {
                        trial.prepared.to.0
                    } else {
                        bends[index[i]].reservation.preferred
                    },
                ),
                start: if i == 0 {
                    End::Fixed(trial.prepared.from.0)
                } else {
                    End::Bend(index[i - 1])
                },
                end: if i == edge.sections.len() {
                    End::Fixed(trial.prepared.to.0)
                } else {
                    End::Bend(index[i])
                },
            });
        }
    }
    longitudinal.stable_sort_by(|a, b| a.main.0.total_cmp(&b.main.0).then(a.erank.cmp(&b.erank)));
    // With `careful`, the given orders (chain cuts) come first, so that a selected order gives way to them, not the reverse.
    if careful {
        given_orders(
            additional_orders,
            &longitudinal,
            &mut bends,
            &mut constraints,
            &mut cut,
            &mut summary,
            careful,
        )?;
    }
    // The pairs of the active set that pass the first test of the body come from two indexes over the lane domains
    // (per direction of flow), not from a scan of the whole set: most pairs overlap in the flow and have room for both
    // lanes. The test is one-sided, by which of the pair is the lower in the order of the body (preferred lane, then
    // edge): the slots are in that order, so a partner below `a` is a slot before it, one above a slot after it. The
    // pairs come in the order of the scan (position in `longitudinal`), and the body decides exactly as before.
    let mut lanes = LaneSweep::new(&longitudinal);
    let mut found = Vec::new();
    for (i, a) in longitudinal.iter().enumerate() {
        lanes.expire(&longitudinal, a.main.0 + EPS);
        if a.main.1 - a.main.0 <= EPS {
            continue;
        }
        lanes.candidates(i, a, spacing.track, &mut found);
        for &j in &found {
            let b = &longitudinal[j];
            let (lower, upper) =
                if a.preferred < b.preferred || (a.preferred == b.preferred && a.erank < b.erank) {
                    (a, b)
                } else {
                    (b, a)
                };
            // The string comparison comes last: most pairs of this scan end at the numbers. Edges of one shared group
            // (`Plan::shared`) may run on one lane, as an edge with itself.
            if upper.cross.1 - lower.cross.0 >= spacing.track - EPS
                || a.erank == b.erank
                || plan
                    .shared
                    .get(&a.edge)
                    .is_some_and(|g| plan.shared.get(&b.edge) == Some(g))
            {
                continue;
            }
            summary.longitudinal_pairs += 1;
            // If lane domains cannot realize the preferred separation, select
            // non-overlap along flow instead. Prefer the earlier nominal interval.
            let ab = end_bound(a.end, &bends, false) <= end_bound(b.start, &bends, true) + EPS;
            let ba = end_bound(b.end, &bends, false) <= end_bound(a.start, &bends, true) + EPS;
            let mut selected = match (ab, ba) {
                (true, false) => Some((a, b)),
                (false, true) => Some((b, a)),
                (true, true) => {
                    if a.main.0 / 2. + a.main.1 / 2. < b.main.0 / 2. + b.main.1 / 2. {
                        Some((a, b))
                    } else {
                        Some((b, a))
                    }
                }
                (false, false) => None,
            };
            if careful {
                if let Some((first, second)) = selected {
                    let outgoing = outgoing_of(bends.len(), &constraints);
                    if closes_cycle(first.end, second.start, &outgoing) {
                        selected = if ab && ba && !closes_cycle(second.end, first.start, &outgoing)
                        {
                            Some((second, first))
                        } else {
                            if let End::Bend(i) = second.start {
                                cut.entry(bends[i].reservation.edge.clone()).or_insert(
                                    Failure::JointOrder {
                                        section: bends[i].reservation.section,
                                    },
                                );
                            } else if let End::Bend(i) = first.end {
                                cut.entry(bends[i].reservation.edge.clone()).or_insert(
                                    Failure::JointOrder {
                                        section: bends[i].reservation.section,
                                    },
                                );
                            }
                            None
                        };
                    }
                }
            }
            if let Some((first, second)) = selected {
                precedence(first.end, second.start, &mut bends, &mut constraints);
                summary.temporal_constraints += 1;
                summary.temporal_orders.push((
                    first.edge.clone(),
                    first.junction,
                    second.edge.clone(),
                    second.junction,
                ));
            } else {
                summary.unseparable_pairs += 1;
            }
        }
        lanes.insert(i, a);
    }
    if !careful {
        given_orders(
            additional_orders,
            &longitudinal,
            &mut bends,
            &mut constraints,
            &mut cut,
            &mut summary,
            careful,
        )?;
    }
    let order = topological(&bends, &constraints);
    let mut failed = cut;
    let mut visited = vec![false; bends.len()];
    for &i in &order {
        visited[i] = true;
    }
    for (i, b) in bends.iter().enumerate() {
        if !visited[i] {
            failed
                .entry(b.reservation.edge.clone())
                .or_insert(Failure::JointOrder {
                    section: b.reservation.section,
                });
        }
    }
    summary.blocked_edges = failed.len();
    let mut by_channel: BTreeMap<(&str, usize), Vec<usize>> = BTreeMap::new();
    let dead = dead_edges(&bends, &failed);
    for &i in &order {
        let b = &bends[i];
        if !dead[b.erank as usize] {
            by_channel
                .entry((&b.reservation.area, b.reservation.rank))
                .or_default()
                .push(i);
        }
    }
    let channel_members: Vec<Vec<usize>> = by_channel.into_values().collect();
    // Benchmark builds report the pairs (their count and, merged, the precedences); the layout does not need them.
    #[cfg(feature = "benchmark-timings")]
    let channel_pairs = {
        let mut pairs = Vec::new();
        for members in &channel_members {
            for (k, &a) in members.iter().enumerate() {
                for &b in &members[k + 1..] {
                    if bends[a].cross.0 < bends[b].cross.1 + spacing.track - EPS
                        && bends[b].cross.0 < bends[a].cross.1 + spacing.track - EPS
                    {
                        pairs.push(((a, b), spacing.track));
                        summary.cross_flow_constraints += 1;
                    }
                }
            }
        }
        pairs
    };
    Ok(Reserved {
        bends,
        constraints,
        channel_members,
        #[cfg(feature = "benchmark-timings")]
        channel_pairs,
        order,
        failed,
        summary,
    })
}

/// The channel widths the joint order needs: its compaction from the lower bounds, without the channel ends
/// as upper bounds. Channel growth reserves them, so the realization does not fail on capacity.
pub(super) fn demand(
    plan: &Plan,
    geometry: &coordination::Context<'_, '_>,
    trials: &BTreeMap<String, Trial>,
    spacing: Spacing,
    channels: &[Channel],
) -> Result<BTreeMap<(String, usize), f64>, String> {
    let Reserved {
        bends,
        constraints,
        channel_members,
        order,
        failed,
        ..
    } = reserve(plan, geometry, trials, spacing, channels, &[], true)?;
    let mut below = Overlaps::new(&bends, &channel_members, spacing.track, true);
    let mut previous = vec![Vec::new(); bends.len()];
    for (&(a, b), &distance) in &constraints {
        previous[b].push((a, distance));
    }
    let dead = dead_edges(&bends, &failed);
    let mut values = vec![0.; bends.len()];
    let mut required = BTreeMap::new();
    for &i in &order {
        let b = &bends[i];
        if dead[b.erank as usize] {
            continue;
        }
        let need = previous[i]
            .iter()
            .filter(|&&(j, _)| !dead[bends[j].erank as usize])
            .fold(b.reservation.bounds.0, |v, &(j, distance)| {
                v.max(values[j] + distance)
            });
        let need = below
            .extreme(i)
            .map_or(need, |v| need.max(v + spacing.track));
        values[i] = snap(need, b.origin, spacing.track, true);
        if !values[i].is_finite() {
            return Err("Nonfinite joint demand".into());
        }
        below.give(i, values[i]);
        let width = values[i] - b.origin + 2. * spacing.margin + b.high_reserve;
        let entry = required
            .entry((b.reservation.area.clone(), b.reservation.rank))
            .or_insert(0f64);
        *entry = entry.max(width);
    }
    Ok(required)
}

pub(super) fn assign(
    plan: &Plan,
    geometry: &coordination::Context<'_, '_>,
    trials: &mut BTreeMap<String, Trial>,
    spacing: Spacing,
    channels: &mut Vec<Channel>,
    additional_orders: &[(String, usize, String, usize)],
) -> Result<(Summary, Bends), String> {
    let Reserved {
        mut bends,
        constraints,
        channel_members,
        #[cfg(feature = "benchmark-timings")]
        channel_pairs,
        order,
        mut failed,
        mut summary,
    } = reserve(
        plan,
        geometry,
        trials,
        spacing,
        channels,
        additional_orders,
        false,
    )?;
    let values = compact(
        &bends,
        &constraints,
        &channel_members,
        &order,
        &mut failed,
        spacing.track,
    )?;
    // An edge that shares a bend with a failed edge has no bend there: it fails with it (and so on, through the groups it
    // shares bends with in other channels).
    loop {
        let mut more = Vec::new();
        for b in &bends {
            if b.members.is_empty() {
                continue;
            }
            let edges = std::iter::once(&b.reservation.edge).chain(b.members.iter().map(|m| &m.0));
            if let Some(failure) = edges.clone().find_map(|e| failed.get(e)) {
                for e in edges {
                    if !failed.contains_key(e) {
                        more.push((e.clone(), failure.clone()));
                    }
                }
            }
        }
        if more.is_empty() {
            break;
        }
        for (e, failure) in more {
            failed.entry(e).or_insert(failure);
        }
    }
    summary.capacity_edges = failed.len() - summary.blocked_edges;
    let mut result = Bends::new();
    channels.clear();
    let mut channel_of = BTreeMap::<String, BTreeMap<usize, usize>>::new();
    // A bend per group and one per member: the room for all of them at once instead of growing by doubling.
    summary
        .bends
        .reserve_exact(bends.iter().map(|b| 1 + b.members.len()).sum());
    for (i, b) in bends.iter_mut().enumerate() {
        if !failed.contains_key(&b.reservation.edge) {
            let at = values[i];
            b.reservation.coordinate = Some(at);
            summary.shifted += usize::from((at - b.reservation.preferred).abs() > EPS);
            place_bend(
                &mut result,
                &b.reservation.edge,
                &b.reservation.area,
                b.reservation.rank,
                at,
            );
            for (member, _) in &b.members {
                place_bend(
                    &mut result,
                    member,
                    &b.reservation.area,
                    b.reservation.rank,
                    at,
                );
            }
            let index = channel_of
                .get(&b.reservation.area)
                .and_then(|ranks| ranks.get(&b.reservation.rank))
                .copied();
            let index = match index {
                Some(i) => i,
                None => {
                    let (far, near) = geometry
                        .main_span(&b.reservation.area, b.reservation.rank)
                        .map_err(|f| format!("Joint channel report: {f:?}"))?;
                    channels.push(Channel {
                        area: b.reservation.area.clone(),
                        rank: b.reservation.rank,
                        available: near - far,
                        required: 2. * spacing.margin,
                        missing: 0.,
                        tracks: 1,
                        assignments: Vec::new(),
                    });
                    channel_of
                        .entry(b.reservation.area.clone())
                        .or_default()
                        .insert(b.reservation.rank, channels.len() - 1);
                    channels.len() - 1
                }
            };
            let slot = ((at - b.origin) / spacing.track).round();
            if !slot.is_finite() || slot < 0. || slot >= usize::MAX as f64 {
                return Err("Invalid joint bend slot".into());
            }
            let c = &mut channels[index];
            c.tracks = c.tracks.max(slot as usize + 1);
            c.required = 2. * spacing.margin + c.tracks.saturating_sub(1) as f64 * spacing.track;
            c.missing = (c.required - c.available).max(0.);
            if ![c.required, c.available, c.missing]
                .iter()
                .all(|v| v.is_finite())
            {
                return Err("Nonfinite joint channel demand".into());
            }
            c.assignments
                .push((b.reservation.edge.clone(), slot as usize, at));
            for (member, _) in &b.members {
                c.assignments.push((member.clone(), slot as usize, at));
            }
        }
        summary.bends.push(b.reservation.clone());
        // The members' bends are the group's, under their own edge and section.
        for (member, section) in &b.members {
            summary.bends.push(BendReservation {
                edge: member.clone(),
                section: *section,
                ..b.reservation.clone()
            });
        }
    }
    // The precedences as the diagnostics list them: the constraints and, in benchmark builds, the channel pairs.
    #[cfg(feature = "benchmark-timings")]
    let constraints = {
        let mut all = constraints;
        for (key, gap) in channel_pairs {
            all.entry(key)
                .and_modify(|v| *v = v.max(gap))
                .or_insert(gap);
        }
        all
    };
    summary.precedences = constraints
        .into_iter()
        .map(|((a, b), d)| (a, b, d))
        .collect();
    for (edge, failure) in failed {
        trials.get_mut(&edge).unwrap().failure = Some(failure);
    }
    Ok((summary, result))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bend(edge: &str, preferred: f64) -> Bend {
        Bend {
            // Small and distinct for the names of the tests (`compact` indexes by it).
            erank: edge.bytes().fold(0, |h, b| (h * 31 + u32::from(b)) % 4096),
            reservation: BendReservation {
                edge: edge.into(),
                section: 0,
                area: "<root>".into(),
                rank: 0,
                bounds: (12., 78.),
                preferred,
                coordinate: None,
            },
            origin: 12.,
            cross: (0., 40.),
            high_reserve: 0.,
            members: Vec::new(),
        }
    }

    #[test]
    fn endpoint_precedence_overrides_preferences_and_reports_cycle_blockage() {
        let mut bends = [
            bend("a", 60.),
            bend("b", 30.),
            bend("downstream", 50.),
            bend("independent", 40.),
        ];
        let mut constraints = BTreeMap::new();
        precedence(End::Bend(0), End::Bend(1), &mut bends, &mut constraints);
        assert_eq!(topological(&bends, &constraints), [3, 2, 0, 1]);
        precedence(End::Bend(1), End::Bend(0), &mut bends, &mut constraints);
        precedence(End::Bend(1), End::Bend(2), &mut bends, &mut constraints);
        assert_eq!(topological(&bends, &constraints), [3]);
        precedence(End::Fixed(24.), End::Bend(3), &mut bends, &mut constraints);
        precedence(End::Bend(3), End::Fixed(66.), &mut bends, &mut constraints);
        assert_eq!(bends[3].reservation.bounds, (24., 66.));
    }

    #[test]
    fn an_order_that_closes_a_cycle_is_recognized_before_it_is_added() {
        let mut bends = [bend("a", 10.), bend("b", 20.), bend("c", 30.)];
        let mut constraints = BTreeMap::new();
        precedence(End::Bend(0), End::Bend(1), &mut bends, &mut constraints);
        precedence(End::Bend(1), End::Bend(2), &mut bends, &mut constraints);
        let outgoing = outgoing_of(bends.len(), &constraints);
        // c before a would close a -> b -> c -> a; a before c follows the path.
        assert!(closes_cycle(End::Bend(2), End::Bend(0), &outgoing));
        assert!(!closes_cycle(End::Bend(0), End::Bend(2), &outgoing));
        // A fixed end adds no constraint between bends, so it never closes one.
        assert!(!closes_cycle(End::Fixed(0.), End::Bend(0), &outgoing));
        assert_eq!(topological(&bends, &constraints).len(), 3);
    }

    #[test]
    fn channel_grid_keeps_exact_bounds_and_nonintegral_origins() {
        for origin in [0., 0.25, -31.5, 12000.25] {
            assert!((snap(origin + 12., origin, 6., true) - origin - 12.).abs() < EPS);
            assert!((snap(origin + 12., origin, 6., false) - origin - 12.).abs() < EPS);
            assert!((snap(origin + 12.1, origin, 6., true) - origin - 18.).abs() < EPS);
            assert!((snap(origin + 11.9, origin, 6., false) - origin - 6.).abs() < EPS);
        }
    }

    #[test]
    fn compaction_propagates_upper_bounds_and_reports_exact_grid_capacity() {
        let mut bends = [bend("a", 60.), bend("b", 30.)];
        bends[1].reservation.bounds.1 = 30.;
        let constraints = BTreeMap::from([((0, 1), 6.)]);
        let mut failed = BTreeMap::new();
        let values = compact(&bends, &constraints, &[], &[0, 1], &mut failed, 6.).unwrap();
        assert!(failed.is_empty());
        assert_eq!(values, [24., 30.]);
        bends[1].reservation.bounds.1 = 17.;
        compact(&bends, &constraints, &[], &[0, 1], &mut failed, 6.).unwrap();
        assert_eq!(
            failed["b"],
            Failure::JointCapacity {
                section: 0,
                required: 6.,
                available: 5.
            }
        );
        bends[0].reservation.bounds = (f64::MAX, f64::MAX);
        assert!(compact(
            &bends,
            &constraints,
            &[],
            &[0, 1],
            &mut BTreeMap::new(),
            f64::MIN_POSITIVE
        )
        .is_err());
    }

    #[test]
    fn generated_grid_dags_preserve_every_retained_difference_constraint() {
        let mut state = 23_u64;
        let mut next = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            (state >> 32) as usize
        };
        for repeated_edges in [false, true] {
            for _ in 0..256 {
                let mut bends = Vec::new();
                let mut constraints = BTreeMap::new();
                let mut minimum = Vec::<f64>::new();
                let mut feasible = true;
                for i in 0..12 {
                    let mut b = bend(&format!("e{}", if repeated_edges { i % 4 } else { i }), 40.);
                    b.origin = (next() % 3) as f64 / 4.;
                    b.reservation.bounds = (
                        b.origin + (next() % 8) as f64 * 2.,
                        b.origin + 24. + (next() % 8) as f64 * 2.,
                    );
                    let mut need = b.reservation.bounds.0;
                    for j in 0..i {
                        if next() % 4 == 0 {
                            let distance = (next() % 2) as f64 * 2.;
                            constraints.insert((j, i), distance);
                            need = need.max(minimum[j] + distance);
                        }
                    }
                    let at = snap(need, b.origin, 2., true);
                    feasible &= at <= b.reservation.bounds.1;
                    minimum.push(at);
                    bends.push(b);
                }
                let order = topological(&bends, &constraints);
                assert_eq!(order.len(), bends.len());
                let mut failed = BTreeMap::new();
                let values = compact(&bends, &constraints, &[], &order, &mut failed, 2.).unwrap();
                if feasible {
                    assert!(failed.is_empty());
                }
                for (i, b) in bends.iter().enumerate() {
                    if failed.contains_key(&b.reservation.edge) {
                        continue;
                    }
                    assert!(
                        values[i] >= b.reservation.bounds.0 - EPS
                            && values[i] <= b.reservation.bounds.1 + EPS
                    );
                    assert!(
                        (((values[i] - b.origin) / 2.).round() - (values[i] - b.origin) / 2.).abs()
                            < EPS
                    );
                }
                for (&(a, b), &distance) in &constraints {
                    if !failed.contains_key(&bends[a].reservation.edge)
                        && !failed.contains_key(&bends[b].reservation.edge)
                    {
                        assert!(values[b] - values[a] >= distance - EPS);
                    }
                }
            }
        }
    }

    #[test]
    fn the_channel_rule_by_range_query_equals_the_listed_pairs() {
        // Bends in two channels with random cross ranges (some touching within a track), bounds tight enough that some
        // edges fail on capacity, and a few given constraints: `compact` with the channel lists gives the values and
        // failures it gives with every pair of the rule listed as a constraint.
        let mut state = 41_u64;
        let mut next = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            (state >> 33) as usize
        };
        let track = 2.;
        for case in 0..400 {
            let mut bends = Vec::new();
            let mut constraints = BTreeMap::new();
            let n = 4 + next() % 28;
            for i in 0..n {
                let mut b = bend(&format!("e{}", i % (2 + next() % 6)), (next() % 40) as f64);
                b.origin = 0.;
                let lo = (next() % 30) as f64 + if next() % 3 == 0 { 0.5 } else { 0. };
                b.cross = (lo, lo + (next() % 10) as f64);
                b.reservation.bounds = (0., 8. + (next() % 30) as f64);
                b.reservation.rank = next() % 2;
                if i > 0 && next() % 5 == 0 {
                    constraints.insert((next() % i, i), (next() % 3) as f64);
                }
                bends.push(b);
            }
            let order = topological(&bends, &constraints);
            // The channels in `order`, as `reserve_once` lists them.
            let mut lists: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
            for &i in &order {
                lists.entry(bends[i].reservation.rank).or_default().push(i);
            }
            let lists: Vec<Vec<usize>> = lists.into_values().collect();
            let mut pairs = constraints.clone();
            for members in &lists {
                for (k, &a) in members.iter().enumerate() {
                    for &b in &members[k + 1..] {
                        if bends[a].cross.0 < bends[b].cross.1 + track - EPS
                            && bends[b].cross.0 < bends[a].cross.1 + track - EPS
                        {
                            pairs
                                .entry((a, b))
                                .and_modify(|v: &mut f64| *v = v.max(track))
                                .or_insert(track);
                        }
                    }
                }
            }
            let (mut f1, mut f2) = (BTreeMap::new(), BTreeMap::new());
            let listed = compact(&bends, &pairs, &[], &order, &mut f1, track);
            let queried = compact(&bends, &constraints, &lists, &order, &mut f2, track);
            assert_eq!(listed.is_ok(), queried.is_ok(), "case {case}");
            if let (Ok(a), Ok(b)) = (listed, queried) {
                let keys = |f: &BTreeMap<String, Failure>| f.keys().cloned().collect::<Vec<_>>();
                assert_eq!(keys(&f1), keys(&f2), "case {case}: failed edges");
                for (i, bend) in bends.iter().enumerate() {
                    if !f1.contains_key(&bend.reservation.edge) {
                        assert_eq!(a[i].to_bits(), b[i].to_bits(), "case {case}: bend {i}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_first_assignment_by_channel_address_equals_the_scan() {
        let mut state = 17u64;
        let mut next = move |n: u64| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 33) % n
        };
        for _ in 0..200 {
            // Channels with repeated edges (the first assignment of an edge wins) and the same (area, rank) twice.
            let channels: Vec<Channel> = (0..1 + next(5))
                .map(|k| Channel {
                    area: ["<root>", "a"][next(2) as usize].to_string(),
                    rank: k as usize % 2,
                    available: 0.,
                    required: 0.,
                    missing: 0.,
                    tracks: 1,
                    assignments: (0..next(30))
                        .map(|_| (format!("e{}", next(12)), 0, next(40) as f64 / 4.))
                        .collect(),
                })
                .collect();
            let mut assigned = Assigned::new();
            for _ in 0..80 {
                let c = &channels[next(channels.len() as u64) as usize];
                let edge = format!("e{}", next(14));
                let scan = c.assignments.iter().find(|a| a.0 == edge).map(|a| a.2);
                assert_eq!(
                    assigned_in(&mut assigned, c, &edge).map(f64::to_bits),
                    scan.map(f64::to_bits)
                );
            }
        }
    }

    #[test]
    fn the_bends_by_edge_equal_the_map_by_edge_area_and_rank() {
        // The map the bends were kept in before: a later bend of the same key replaces the earlier one.
        let mut state = 5u64;
        let mut next = move |n: u64| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 33) % n
        };
        for _ in 0..300 {
            let mut bends = Bends::new();
            let mut map = BTreeMap::<(String, String, usize), f64>::new();
            for _ in 0..next(60) {
                let edge = format!("e{}", next(6));
                let area = ["<root>", "a", "ab", "b"][next(4) as usize];
                let rank = next(3) as usize;
                let at = next(100) as f64 / 4.;
                place_bend(&mut bends, &edge, area, rank, at);
                map.insert((edge, area.to_string(), rank), at);
            }
            for edge in 0..8 {
                for area in ["<root>", "a", "ab", "b", "c"] {
                    for rank in 0..4 {
                        let edge = format!("e{edge}");
                        assert_eq!(
                            bend_at(&bends, &edge, area, rank).map(f64::to_bits),
                            map.get(&(edge.clone(), area.to_string(), rank))
                                .copied()
                                .map(f64::to_bits)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_lane_sweep_finds_the_pairs_that_pass_the_numeric_test_of_the_scan() {
        let mut state = 99u64;
        let mut next = move |n: u64| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 33) % n
        };
        let track = 1.;
        for round in 0..300 {
            let count = [0usize, 1, 2, 5, 30, 80][round % 6];
            let longitudinal: Vec<Longitudinal> = (0..count)
                .map(|_| {
                    let start = next(10) as f64 * 0.5 * if next(9) == 0 { -0.0 } else { 1. };
                    let low = next(8) as f64 * 0.5;
                    let number = next(10);
                    Longitudinal {
                        edge: format!("e{number}"),
                        erank: number as u32,
                        junction: 0,
                        vertical: next(3) == 0,
                        cross: (low, low + [0., 0.5, 1., 2.][next(4) as usize]),
                        preferred: if next(5) == 0 { -0.0 } else { next(5) as f64 },
                        main: (start, start + [0., 0.25, 1., 3., 6.][next(5) as usize]),
                        start: End::Fixed(0.),
                        end: End::Fixed(0.),
                    }
                })
                .collect();
            // The scan's order: by the start in the flow (the sort is stable).
            let mut longitudinal = longitudinal;
            longitudinal.stable_sort_by(|a, b| a.main.0.total_cmp(&b.main.0));
            let mut lanes = LaneSweep::new(&longitudinal);
            let mut active: Vec<usize> = Vec::new();
            let mut found = Vec::new();
            for (i, a) in longitudinal.iter().enumerate() {
                active.retain(|&j| longitudinal[j].main.1 > a.main.0 + EPS);
                lanes.expire(&longitudinal, a.main.0 + EPS);
                if a.main.1 - a.main.0 <= EPS {
                    continue;
                }
                let expected: Vec<usize> = active
                    .iter()
                    .copied()
                    .filter(|&j| {
                        let b = &longitudinal[j];
                        if a.vertical != b.vertical {
                            return false;
                        }
                        let (lower, upper) = if a.preferred < b.preferred
                            || (a.preferred == b.preferred && a.erank < b.erank)
                        {
                            (a, b)
                        } else {
                            (b, a)
                        };
                        upper.cross.1 - lower.cross.0 < track - EPS
                    })
                    .collect();
                lanes.candidates(i, a, track, &mut found);
                assert_eq!(found, expected, "round {round} at {i}");
                active.push(i);
                lanes.insert(i, a);
            }
        }
    }
}
