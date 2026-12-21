//! Provisional shadow routing over rank/element/port order, never over coordinates.
//! Estimates are not clearance proofs and must not reject layout candidates.
use crate::layered_plan::{self, LayeredPlans};
use arqlet_model::Graph;
use arqlet_model::StableSort;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

pub(crate) type RankIndex<'a> = BTreeMap<&'a str, BTreeMap<&'a str, usize>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unsupported {
    Unresolved,
    SelfLoop,
    ExplicitPort,
    MissingArea,
    ContainerEndpoint,
    MixedFlow,
    MissingBorder,
    MissingChain,
    InvalidRanks,
}

/// One logical edge, with sections in construction order. `reversed` never reverses its logical identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EdgePlan {
    pub edge: String,
    pub source: String,
    pub target: Option<String>,
    pub reversed: bool,
    pub sections: Vec<Section>,
    /// Connections across region boundaries; coordinates must later realize these explicitly.
    pub boundaries: Vec<Boundary>,
    pub unsupported: Option<Unsupported>,
    /// A leg of an edge that crosses the border of an area of another axis (ADR 0017); `edge` is then the leg's own id.
    pub leg: Option<Leg>,
}

/// Which leg of which edge an `EdgePlan` is, and where it begins and ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Leg {
    pub edge: String,
    pub index: usize,
    pub count: usize,
    pub start: LegEnd,
    pub end: LegEnd,
}

/// The id of a leg's `EdgePlan`; it is never the id of a graph edge.
pub fn leg_id(edge: &str, index: usize) -> String {
    format!("{edge}\u{1}leg{index}")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Boundary {
    pub after_section: usize,
    pub container: String,
    pub border: String,
    pub entering: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub area: String,
    pub channel: usize,
    pub from: String,
    pub to: String,
}

/// An ordinal lane, not pixels. Slots of parallel edges remain distinct.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Lane {
    pub element: usize,
    pub port: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Assignment {
    pub edge: String,
    pub from: Lane,
    pub to: Lane,
    pub slot: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Channel {
    pub area: String,
    pub rank: usize,
    pub assignments: Vec<Assignment>,
    /// Ordering preferences to avoid a departing segment meeting another arriving segment.
    /// Shared, not copied: a channel is cached and handed out again (`planning`), and on a wide channel this list grows
    /// with the square of its assignments; nothing changes it after the channel is built.
    pub dependencies: std::sync::Arc<Vec<(u32, u32)>>,
    /// Preferences broken by deterministic cycle removal, not proven infeasibility.
    pub broken_dependencies: std::sync::Arc<Vec<(u32, u32)>>,
    pub order: Vec<usize>,
    /// Conservative abstract interval slots, not a physical width or a lower bound.
    pub tracks: usize,
    pub crossings: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub edges: usize,
    pub planned_edges: usize,
    pub unsupported_edges: usize,
    pub sections: usize,
    pub channels: usize,
    pub tracks: usize,
    pub max_tracks: usize,
    pub crossings: usize,
    pub dependencies: usize,
    pub broken_dependencies: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub summary: Summary,
    pub edges: Vec<EdgePlan>,
    pub channels: Vec<Channel>,
    /// Intentionally false: ordinal intervals do not establish geometry/clearance feasibility.
    pub safe_to_prune: bool,
    /// Provisional (`LayoutOptions::shared_tracks`): the group of every edge whose bends in a channel share a track with
    /// the others of its group (edge id to group key); set by the realization's session. Empty: none share.
    pub shared: std::collections::BTreeMap<String, String>,
}

fn chain(
    plans: &LayeredPlans,
    ranks: &RankIndex<'_>,
    area: &str,
    from: &str,
    to: &str,
) -> Result<Vec<Section>, Unsupported> {
    let plan = plans.get(area).ok_or(Unsupported::MissingArea)?;
    let dummies = plan
        .chains
        .get(&(from.into(), to.into()))
        .ok_or(Unsupported::MissingChain)?;
    let ranks = ranks.get(area).ok_or(Unsupported::MissingArea)?;
    let elements: Vec<&str> = std::iter::once(from)
        .chain(dummies.iter().map(String::as_str))
        .chain(std::iter::once(to))
        .collect();
    elements
        .windows(2)
        .map(|w| {
            let a = *ranks.get(w[0]).ok_or(Unsupported::InvalidRanks)?;
            let b = *ranks.get(w[1]).ok_or(Unsupported::InvalidRanks)?;
            if a.checked_add(1) != Some(b) {
                return Err(Unsupported::InvalidRanks);
            }
            Ok(Section {
                area: area.into(),
                channel: a,
                from: w[0].into(),
                to: w[1].into(),
            })
        })
        .collect()
}

/// The sections of an edge in one frame: `edge_legs` when the edge has one leg, `MixedFlow` otherwise (the constructor of the
/// other pipelines builds an edge in one frame).
pub(crate) fn edge_sections(
    plans: &LayeredPlans,
    parents: &BTreeMap<&str, &str>,
    ranks: &RankIndex<'_>,
    edge: &arqlet_model::Edge,
    ends: (&str, &str, &str),
) -> Result<(bool, Vec<Section>), Unsupported> {
    let (reversed, mut legs) = edge_legs(plans, parents, ranks, edge, ends)?;
    if legs.len() != 1 {
        return Err(Unsupported::MixedFlow);
    }
    Ok((reversed, legs.remove(0).sections))
}

/// Where a leg of an edge begins or ends (ADR 0017): at the edge's end, or at the border port of a child area whose flow runs
/// across its parent's, which the side node `side` of the child `area` stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LegEnd {
    End,
    Port { area: String, side: String },
}

/// One leg of an edge: sections in one area frame, in construction order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LegSections {
    pub sections: Vec<Section>,
    pub start: LegEnd,
    pub end: LegEnd,
}

/// The legs of an edge, in construction order (ADR 0017). The edge goes up from its first end to the area that holds both ends
/// and down to its last end, through the border nodes of containers of the same axis. At a container whose flow runs across
/// its parent's the leg ends at the container's side node and the next one begins at the container in its parent (going up),
/// or ends at the container and begins at its side node (going down). Every leg keeps one frame.
pub(crate) fn edge_legs(
    plans: &LayeredPlans,
    parents: &BTreeMap<&str, &str>,
    ranks: &RankIndex<'_>,
    edge: &arqlet_model::Edge,
    ends: (&str, &str, &str),
) -> Result<(bool, Vec<LegSections>), Unsupported> {
    let target = edge.target.as_deref().ok_or(Unsupported::Unresolved)?;
    if !parents.contains_key(edge.source.as_str()) || !parents.contains_key(target) {
        return Err(Unsupported::Unresolved);
    }
    if edge.source == target {
        return Err(Unsupported::SelfLoop);
    }
    let (area, source, destination) = ends;
    if source == destination {
        return Err(Unsupported::ContainerEndpoint);
    }
    let outer = &plans[area];
    let reversed = outer
        .reversed_links
        .contains(&(source.to_string(), destination.to_string()));
    let (first, last, from, to) = if reversed {
        (target, edge.source.as_str(), destination, source)
    } else {
        (edge.source.as_str(), target, source, destination)
    };
    let frame = |area: &str| -> Result<(bool, bool), Unsupported> {
        let plan = plans.get(area).ok_or(Unsupported::MissingArea)?;
        Ok((plan.vertical, plan.reversed))
    };
    let mut legs = Vec::new();
    let mut leg = LegSections {
        sections: Vec::new(),
        start: LegEnd::End,
        end: LegEnd::End,
    };
    // The frame of the current leg: that of the first area it has a section in.
    let mut leg_frame: Option<(bool, bool)> = None;
    let extend = |leg: &mut LegSections,
                  leg_frame: &mut Option<(bool, bool)>,
                  area: &str,
                  sections: Vec<Section>|
     -> Result<(), Unsupported> {
        if *leg_frame.get_or_insert(frame(area)?) != frame(area)? {
            return Err(Unsupported::MixedFlow);
        }
        leg.sections.extend(sections);
        Ok(())
    };
    let mut current = first;
    while current != from {
        let inside = *parents.get(current).ok_or(Unsupported::MissingArea)?;
        let plan = plans.get(inside).ok_or(Unsupported::MissingArea)?;
        if let Some(side) = plan.sides.get(&edge.id) {
            // A side node beside its leaf (ADR 0017, amendment A): the inner leg has no sections, it is one straight
            // segment from the leaf's port to the side port.
            if !layered_plan::lateral(plan, side, current) {
                extend(
                    &mut leg,
                    &mut leg_frame,
                    inside,
                    chain(plans, ranks, inside, current, side)?,
                )?;
            }
            leg.end = LegEnd::Port {
                area: inside.into(),
                side: side.clone(),
            };
            let port = leg.end.clone();
            legs.push(std::mem::replace(
                &mut leg,
                LegSections {
                    sections: Vec::new(),
                    start: port,
                    end: LegEnd::End,
                },
            ));
            leg_frame = None;
        } else {
            let border = plan
                .borders
                .get(&edge.id)
                .ok_or(Unsupported::MissingBorder)?;
            extend(
                &mut leg,
                &mut leg_frame,
                inside,
                chain(plans, ranks, inside, current, border)?,
            )?;
        }
        current = inside;
    }
    extend(
        &mut leg,
        &mut leg_frame,
        area,
        chain(plans, ranks, area, from, to)?,
    )?;
    let mut path = Vec::new();
    let mut current = last;
    while current != to {
        let up = *parents.get(current).ok_or(Unsupported::MissingArea)?;
        if up == "<root>" {
            return Err(Unsupported::MissingArea);
        }
        path.push((up, current));
        current = up;
    }
    for (container, child) in path.into_iter().rev() {
        let plan = plans.get(container).ok_or(Unsupported::MissingArea)?;
        if let Some(side) = plan.sides.get(&edge.id) {
            let port = LegEnd::Port {
                area: container.into(),
                side: side.clone(),
            };
            leg.end = port.clone();
            legs.push(std::mem::replace(
                &mut leg,
                LegSections {
                    sections: Vec::new(),
                    start: port,
                    end: LegEnd::End,
                },
            ));
            leg_frame = None;
            if !layered_plan::lateral(plan, side, child) {
                extend(
                    &mut leg,
                    &mut leg_frame,
                    container,
                    chain(plans, ranks, container, side, child)?,
                )?;
            }
        } else {
            let border = plan
                .borders
                .get(&edge.id)
                .ok_or(Unsupported::MissingBorder)?;
            extend(
                &mut leg,
                &mut leg_frame,
                container,
                chain(plans, ranks, container, border, child)?,
            )?;
        }
    }
    legs.push(leg);
    Ok((reversed, legs))
}

/// The crossings of container borders between consecutive sections of one leg.
fn boundaries_of(sections: &[Section]) -> Vec<Boundary> {
    sections
        .windows(2)
        .enumerate()
        .filter_map(|(i, s)| {
            if s[0].area == s[1].area {
                None
            } else if s[0].to == s[1].area {
                Some(Boundary {
                    after_section: i,
                    container: s[1].area.clone(),
                    border: s[1].from.clone(),
                    entering: true,
                })
            } else {
                Some(Boundary {
                    after_section: i,
                    container: s[0].area.clone(),
                    border: s[0].to.clone(),
                    entering: false,
                })
            }
        })
        .collect()
}

/// The slots of a channel's assignments taken in `order`: each the lowest above every earlier one whose lane range (closed)
/// overlaps its own, as a scan over the earlier ones finds it, by a range query over the lanes.
pub(crate) fn slots_in_order(assignments: &mut [Assignment], order: &[usize]) -> usize {
    let range = |a: &Assignment| {
        if a.from < a.to {
            (a.from.clone(), a.to.clone())
        } else {
            (a.to.clone(), a.from.clone())
        }
    };
    let mut lanes: Vec<Lane> = assignments
        .iter()
        .flat_map(|a| {
            let (l, h) = range(a);
            [l, h]
        })
        .collect();
    lanes.stable_sort();
    lanes.dedup();
    let at = |l: &Lane| lanes.partition_point(|x| x < l);
    // One piece per lane: closed ranges overlap exactly when they share a lane of the set.
    let mut tree = crate::range_tree::RangeTree::new(lanes.len(), 0usize, usize::max);
    let mut tracks = 0;
    for &i in order {
        let (lo, hi) = range(&assignments[i]);
        let (a, b) = (at(&lo), at(&hi) + 1);
        let slot = tree.extreme(a, b);
        assignments[i].slot = slot;
        tracks = tracks.max(slot + 1);
        tree.raise(a, b, slot + 1);
    }
    tracks
}

/// The most entries the candidate lists of the sweep may hold.
const MAX_LISTED: u64 = 16 << 20;

/// Channels with fewer assignments than this take the pair loop (the candidate lists cost more than they save).
const SWEEP_FROM: usize = 64;

/// The dependencies between the assignments of a channel (`ends`: `from`, `to` and the closed range of each, as lane ranks),
/// in the order of the pair loop (by lower index, then higher), and the number of crossing pairs. A pair depends one way
/// when one of the four points (`from` and `to` of either) lies strictly inside the range of the other; only such pairs are
/// looked at (from the points sorted by lane), and the crossings are counted by sorting, so a channel costs about its
/// candidate pairs rather than the square of its assignments. A channel whose candidates would be as many as the pairs takes
/// the pair loop itself.
fn pair_dependencies(ends: &[[u32; 4]]) -> (Vec<(u32, u32)>, usize) {
    if ends.len() < SWEEP_FROM {
        return pair_dependencies_all(ends);
    }
    pair_dependencies_sweep(ends).unwrap_or_else(|| pair_dependencies_all(ends))
}

/// The cost of ordering `a` before `b` and `b` before `a`, and so the direction of the dependency between them.
fn dependency(i: usize, j: usize, a: &[u32; 4], b: &[u32; 4]) -> Option<(u32, u32)> {
    let &[fa, ta, loa, hia] = a;
    let &[fb, tb, lob, hib] = b;
    // cost(a, b) = between(a.to, b's range) + between(b.from, a's range), and cost(b, a) likewise.
    let ab = usize::from(lob < ta && ta < hib) + usize::from(loa < fb && fb < hia);
    let ba = usize::from(loa < tb && tb < hia) + usize::from(lob < fa && fa < hib);
    // As `u32`: half the room of a pair of `usize`, and a channel's assignments are far fewer than 2^32.
    match ab.cmp(&ba) {
        std::cmp::Ordering::Less => Some((i as u32, j as u32)),
        std::cmp::Ordering::Greater => Some((j as u32, i as u32)),
        std::cmp::Ordering::Equal => None,
    }
}

/// The pair loop: every pair, quadratic in the assignments.
fn pair_dependencies_all(ends: &[[u32; 4]]) -> (Vec<(u32, u32)>, usize) {
    let mut dependencies = Vec::new();
    let mut crossings = 0;
    for (i, a) in ends.iter().enumerate() {
        for (j, b) in ends.iter().enumerate().skip(i + 1) {
            crossings += usize::from(a[0].cmp(&b[0]) != a[1].cmp(&b[1]));
            dependencies.extend(dependency(i, j, a, b));
        }
    }
    (dependencies, crossings)
}

/// The sweep over the points sorted by lane; `None` when the candidates are not far fewer than the pairs.
fn pair_dependencies_sweep(ends: &[[u32; 4]]) -> Option<(Vec<(u32, u32)>, usize)> {
    let n = ends.len();
    // The points (lane, owner) in order; the points strictly inside the range of `i` are one slice of them.
    let mut points: Vec<(u32, u32)> = ends
        .iter()
        .enumerate()
        .flat_map(|(i, e)| [(e[0], i as u32), (e[1], i as u32)])
        .collect();
    points.sort_unstable();
    let inside: Vec<(usize, usize)> = ends
        .iter()
        .map(|e| {
            let start = points.partition_point(|p| p.0 <= e[2]);
            let end = points.partition_point(|p| p.0 < e[3]).max(start);
            (start, end)
        })
        .collect();
    // In `u64` (a 32-bit `usize` in WASM overflows at some 46,000 assignments).
    let listed: u64 = inside.iter().map(|&(a, b)| (b - a) as u64).sum();
    let pairs_in_all = (n as u64) * (n as u64).saturating_sub(1) / 2;
    // Each candidate pair is listed up to four times and sorted; the pair loop evaluates every pair once. The lists are
    // also bounded in size (64 MiB of `u32`).
    if listed > pairs_in_all / 2 || listed > MAX_LISTED {
        return None;
    }
    // By owner `x`, the assignments whose range holds a point of `x` (`holders`, compressed), in one array.
    let mut holders_at = vec![0usize; n + 1];
    for (y, &(a, b)) in inside.iter().enumerate() {
        for &(_, x) in &points[a..b] {
            if x as usize != y {
                holders_at[x as usize + 1] += 1;
            }
        }
    }
    for i in 0..n {
        holders_at[i + 1] += holders_at[i];
    }
    let mut holders = vec![0u32; holders_at[n]];
    let mut fill = holders_at.clone();
    for (y, &(a, b)) in inside.iter().enumerate() {
        for &(_, x) in &points[a..b] {
            if x as usize != y {
                holders[fill[x as usize]] = y as u32;
                fill[x as usize] += 1;
            }
        }
    }
    let mut dependencies = Vec::new();
    let mut candidates: Vec<u32> = Vec::new();
    for (i, a) in ends.iter().enumerate() {
        candidates.clear();
        let (start, end) = inside[i];
        candidates.extend(points[start..end].iter().map(|p| p.1));
        candidates.extend_from_slice(&holders[holders_at[i]..holders_at[i + 1]]);
        candidates.retain(|&j| j as usize > i);
        candidates.sort_unstable();
        candidates.dedup();
        for &j in &candidates {
            dependencies.extend(dependency(i, j as usize, a, &ends[j as usize]));
        }
    }
    // The crossing pairs: all pairs but those whose `from`s and `to`s compare alike, that is the ones that are strictly
    // ordered alike (counted over the sorted `from`s with a tree over the `to`s) and the ones equal in both.
    let mut by_from: Vec<usize> = (0..n).collect();
    by_from.stable_sort_by_key(|&i| ends[i][0]);
    let top = ends
        .iter()
        .map(|e| e[1])
        .max()
        .map_or(0, |m| m as usize + 1);
    let mut tree = vec![0usize; top + 1];
    let (mut alike, mut at) = (0u64, 0);
    while at < n {
        let mut to = at;
        while to < n && ends[by_from[to]][0] == ends[by_from[at]][0] {
            to += 1;
        }
        for &i in &by_from[at..to] {
            // The earlier `from`s with a smaller `to`.
            let mut k = ends[i][1] as usize;
            while k > 0 {
                alike += tree[k] as u64;
                k -= k & k.wrapping_neg();
            }
        }
        for &i in &by_from[at..to] {
            let mut k = ends[i][1] as usize + 1;
            while k < tree.len() {
                tree[k] += 1;
                k += k & k.wrapping_neg();
            }
        }
        at = to;
    }
    let mut pairs: Vec<(u32, u32)> = ends.iter().map(|e| (e[0], e[1])).collect();
    pairs.sort_unstable();
    let mut at = 0;
    while at < n {
        let mut to = at;
        while to < n && pairs[to] == pairs[at] {
            to += 1;
        }
        alike += ((to - at) as u64) * ((to - at) as u64 - 1) / 2;
        at = to;
    }
    Some((dependencies, (pairs_in_all - alike) as usize))
}

pub(super) fn channel(area: String, rank: usize, mut assignments: Vec<Assignment>) -> Channel {
    assignments.stable_sort_by(|a, b| a.edge.cmp(&b.edge));
    let n = assignments.len();
    // The lanes of the assignments as ranks among the channel's own lanes (the same order), so that the pair loop below,
    // quadratic in the channel's assignments, compares integers: `from`, `to` and the closed range `(lo, hi)` of each.
    let mut lanes: Vec<&Lane> = assignments.iter().flat_map(|a| [&a.from, &a.to]).collect();
    lanes.sort_unstable();
    lanes.dedup();
    let lane_rank = |l: &Lane| lanes.binary_search(&l).expect("a lane of the channel") as u32;
    let ends: Vec<[u32; 4]> = assignments
        .iter()
        .map(|a| {
            let (f, t) = (lane_rank(&a.from), lane_rank(&a.to));
            [f, t, f.min(t), f.max(t)]
        })
        .collect();
    drop(lanes);
    let (dependencies, crossings) = pair_dependencies(&ends);
    // The dependency graph in two compressed lists: `incoming` of each node (in the order of `dependencies`), `outgoing`
    // likewise, as offsets into one array each.
    let mut incoming_at = vec![0usize; n + 1];
    let mut outgoing_at = vec![0usize; n + 1];
    for &(a, b) in &dependencies {
        outgoing_at[a as usize + 1] += 1;
        incoming_at[b as usize + 1] += 1;
    }
    for i in 0..n {
        outgoing_at[i + 1] += outgoing_at[i];
        incoming_at[i + 1] += incoming_at[i];
    }
    let mut incoming = vec![0u32; dependencies.len()];
    let mut outgoing = vec![0u32; dependencies.len()];
    {
        let (mut ni, mut no) = (incoming_at.clone(), outgoing_at.clone());
        for &(a, b) in &dependencies {
            incoming[ni[b as usize]] = a;
            ni[b as usize] += 1;
            outgoing[no[a as usize]] = b;
            no[a as usize] += 1;
        }
    }
    let mut indegree: Vec<usize> = (0..n)
        .map(|i| incoming_at[i + 1] - incoming_at[i])
        .collect();
    // `remaining` as flags plus the lowest index not yet taken; `ready` the nodes without incoming dependencies, lowest first.
    let mut remaining = vec![true; n];
    let mut lowest = 0;
    let mut ready: std::collections::BinaryHeap<std::cmp::Reverse<u32>> = (0..n as u32)
        .filter(|&i| indegree[i as usize] == 0)
        .map(std::cmp::Reverse)
        .collect();
    let mut order = Vec::with_capacity(n);
    let mut broken = Vec::new();
    for _ in 0..n {
        let next = if let Some(std::cmp::Reverse(next)) = ready.pop() {
            next as usize
        } else {
            while !remaining[lowest] {
                lowest += 1;
            }
            let next = lowest;
            broken.extend(
                incoming[incoming_at[next]..incoming_at[next + 1]]
                    .iter()
                    .filter(|&&a| remaining[a as usize])
                    .map(|&a| (a, next as u32)),
            );
            next
        };
        remaining[next] = false;
        for &to in &outgoing[outgoing_at[next]..outgoing_at[next + 1]] {
            let to = to as usize;
            if remaining[to] {
                indegree[to] -= 1;
                if indegree[to] == 0 {
                    ready.push(std::cmp::Reverse(to as u32));
                }
            }
        }
        order.push(next);
    }
    let tracks = slots_in_order(&mut assignments, &order);
    Channel {
        area,
        rank,
        assignments,
        // Moved into the shared list, not copied (an `Arc<[_]>` from a `Vec` copies it, two lists alive for a moment).
        dependencies: std::sync::Arc::new(dependencies),
        broken_dependencies: std::sync::Arc::new(broken),
        order,
        tracks,
        crossings,
    }
}

/// Build a deterministic shadow plan from validated graph structure and ordered ranks.
/// Does not read boxes, dummy rectangles, port/lane offsets, host APIs or routing results.
/// Every logical edge is either planned completely or has an explicit unsupported reason.
pub fn build(graph: &Graph, plans: &LayeredPlans) -> Result<Plan, String> {
    build_with(graph, plans, false, channel)
}

/// `explicit_ports`: edges with an explicit port are planned like any other (single pass); the realization delegates the ones
/// whose port does not lie on the side its flow leaves or enters by (`Delegation::PortSide`). Otherwise they are declared
/// unsupported here.
pub(super) fn build_with(
    graph: &Graph,
    plans: &LayeredPlans,
    explicit_ports: bool,
    mut schedule: impl FnMut(String, usize, Vec<Assignment>) -> Channel,
) -> Result<Plan, String> {
    crate::validate(graph)?;
    for (area, plan) in plans {
        let mut elements = BTreeSet::new();
        for id in plan.ranks.iter().flatten() {
            if !elements.insert(id) {
                return Err(format!(
                    "Abstract routing: duplicate element {id} in area {area}"
                ));
            }
        }
    }
    let parents: BTreeMap<&str, &str> = graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref().unwrap_or("<root>")))
        .collect();
    let explicit: BTreeSet<&str> = graph
        .edge_ports
        .iter()
        .filter(|p| p.source_port.is_some() || p.target_port.is_some())
        .map(|p| p.edge_id.as_str())
        .collect();
    let ranks: RankIndex<'_> = plans
        .iter()
        .map(|(area, plan)| {
            (
                area.as_str(),
                plan.ranks
                    .iter()
                    .enumerate()
                    .flat_map(|(r, ids)| ids.iter().map(move |id| (id.as_str(), r)))
                    .collect(),
            )
        })
        .collect();
    let members = layered_plan::PlanMembers::new(plans);
    let mut edges = Vec::new();
    for edge in &graph.edges {
        let outcome = if !explicit_ports && explicit.contains(edge.id.as_str()) {
            Err(Unsupported::ExplicitPort)
        } else {
            match edge.target.as_deref() {
                None => Err(Unsupported::Unresolved),
                Some(target) if target == edge.source => Err(Unsupported::SelfLoop),
                Some(target) if !parents.contains_key(target) => Err(Unsupported::Unresolved),
                Some(target) => {
                    layered_plan::plan_ends(plans, &members, &parents, &edge.source, target)
                        .ok_or(Unsupported::MissingArea)
                        .and_then(|(area, source, destination)| {
                            edge_legs(
                                plans,
                                &parents,
                                &ranks,
                                edge,
                                (&area, &source, &destination),
                            )
                        })
                }
            }
        };
        let (reversed, mut legs, unsupported) = match outcome {
            Ok((reversed, legs)) => (reversed, legs, None),
            Err(reason) => (false, Vec::new(), Some(reason)),
        };
        // An edge across the border of an area of another axis is planned as its legs, each like an edge of its own.
        if legs.len() > 1 {
            let count = legs.len();
            for (index, leg) in legs.into_iter().enumerate() {
                edges.push(EdgePlan {
                    edge: leg_id(&edge.id, index),
                    source: edge.source.clone(),
                    target: edge.target.clone(),
                    reversed,
                    boundaries: boundaries_of(&leg.sections),
                    sections: leg.sections,
                    unsupported: None,
                    leg: Some(Leg {
                        edge: edge.id.clone(),
                        index,
                        count,
                        start: leg.start,
                        end: leg.end,
                    }),
                });
            }
            continue;
        }
        let sections = legs.pop().map(|leg| leg.sections).unwrap_or_default();
        let boundaries = boundaries_of(&sections);
        edges.push(EdgePlan {
            edge: edge.id.clone(),
            source: edge.source.clone(),
            target: edge.target.clone(),
            reversed,
            sections,
            boundaries,
            unsupported,
            leg: None,
        });
    }
    edges.stable_sort_by(|a, b| a.edge.cmp(&b.edge));
    // Order incident edges by the neighbour's element order, then by logical edge ID.
    let positions: HashMap<(&str, &str), usize> = plans
        .iter()
        .flat_map(|(area, plan)| {
            plan.ranks.iter().flat_map(move |rank| {
                rank.iter()
                    .enumerate()
                    .map(move |(position, id)| ((area.as_str(), id.as_str()), position))
            })
        })
        .collect();
    // Each group gets its slots independently, so the order of the groups does not matter.
    // Where a leg meets a container at a border port (ADR 0017): the port's place along the container's side, its side node's
    // rank and then its depth among the side nodes of that rank (`prepare_leg` staggers the first deepest). The slots of a
    // container follow these places, so the ordinal order is the drawn order of the ports.
    let port_place = |end: &LegEnd| -> (usize, usize) {
        let LegEnd::Port { area, side } = end else {
            return (0, 0);
        };
        let Some(plan) = plans.get(area) else {
            return (0, 0);
        };
        let kind = if side.starts_with(crate::SIDE_OUT_PREFIX) {
            crate::SIDE_OUT_PREFIX
        } else {
            crate::SIDE_IN_PREFIX
        };
        plan.ranks
            .iter()
            .enumerate()
            .find_map(|(r, rank)| {
                let block: Vec<&String> = rank.iter().filter(|id| id.starts_with(kind)).collect();
                let k = block.iter().position(|id| *id == side)?;
                Some((r, block.len() - 1 - k))
            })
            .unwrap_or((0, 0))
    };
    let mut ports: HashMap<(&str, &str, bool), Vec<(usize, (usize, usize), &str)>> = HashMap::new();
    for edge in &edges {
        let last = edge.sections.len().saturating_sub(1);
        for (i, s) in edge.sections.iter().enumerate() {
            let at = |end: Option<&LegEnd>| end.map_or((0, 0), &port_place);
            let start = edge.leg.as_ref().filter(|_| i == 0).map(|l| &l.start);
            let end = edge.leg.as_ref().filter(|_| i == last).map(|l| &l.end);
            ports.entry((&s.area, &s.from, true)).or_default().push((
                positions[&(s.area.as_str(), s.to.as_str())],
                at(start),
                &edge.edge,
            ));
            ports.entry((&s.area, &s.to, false)).or_default().push((
                positions[&(s.area.as_str(), s.from.as_str())],
                at(end),
                &edge.edge,
            ));
        }
    }
    let mut slots = HashMap::new();
    let real_nodes: HashSet<&str> = graph.nodes.iter().map(|n| n.id.as_str()).collect();
    for ((area, element, outgoing), mut edges) in ports {
        if real_nodes.contains(element) {
            edges.stable_sort();
        } else {
            // A long-edge dummy keeps the same parallel-edge order on both sides.
            edges.stable_sort_by_key(|(_, _, edge)| *edge);
        }
        edges.dedup();
        for (slot, (_, _, edge)) in edges.into_iter().enumerate() {
            slots.insert((area, element, outgoing, edge), slot);
        }
    }
    let mut channels: BTreeMap<(&str, usize), Vec<Assignment>> = BTreeMap::new();
    for edge in &edges {
        for s in &edge.sections {
            let lane = |element: &str, outgoing: bool| Lane {
                element: positions[&(s.area.as_str(), element)],
                port: slots[&(s.area.as_str(), element, outgoing, edge.edge.as_str())],
            };
            channels
                .entry((s.area.as_str(), s.channel))
                .or_default()
                .push(Assignment {
                    edge: edge.edge.clone(),
                    from: lane(&s.from, true),
                    to: lane(&s.to, false),
                    slot: 0,
                });
        }
    }
    let channels: Vec<_> = channels
        .into_iter()
        .map(|((area, rank), a)| schedule(area.to_string(), rank, a))
        .collect();
    let summary = Summary {
        edges: edges.len(),
        planned_edges: edges.iter().filter(|e| e.unsupported.is_none()).count(),
        unsupported_edges: edges.iter().filter(|e| e.unsupported.is_some()).count(),
        sections: edges.iter().map(|e| e.sections.len()).sum(),
        channels: channels.len(),
        tracks: channels.iter().map(|c| c.tracks).sum(),
        max_tracks: channels.iter().map(|c| c.tracks).max().unwrap_or(0),
        crossings: channels.iter().map(|c| c.crossings).sum(),
        dependencies: channels.iter().map(|c| c.dependencies.len()).sum(),
        broken_dependencies: channels.iter().map(|c| c.broken_dependencies.len()).sum(),
    };
    Ok(Plan {
        edges,
        channels,
        summary,
        safe_to_prune: false,
        shared: std::collections::BTreeMap::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layered_plan::AreaPlan;
    use serde_json::json;

    /// The pair loop and the order of `channel` as they were before the lanes were compared as ranks (lane by lane, with
    /// ordered sets): the reference of the equivalence test below.
    fn channel_reference(area: String, rank: usize, mut assignments: Vec<Assignment>) -> Channel {
        fn between(value: &Lane, a: &Lane, b: &Lane) -> bool {
            let (lo, hi) = if a < b { (a, b) } else { (b, a) };
            lo < value && value < hi
        }
        assignments.stable_sort_by(|a, b| a.edge.cmp(&b.edge));
        let mut dependencies = Vec::new();
        let mut crossings = 0;
        for (i, a) in assignments.iter().enumerate() {
            for (j, b) in assignments.iter().enumerate().skip(i + 1) {
                crossings += usize::from(a.from.cmp(&b.from) != a.to.cmp(&b.to));
                let cost = |a: &Assignment, b: &Assignment| {
                    usize::from(between(&a.to, &b.from, &b.to))
                        + usize::from(between(&b.from, &a.from, &a.to))
                };
                match cost(a, b).cmp(&cost(b, a)) {
                    std::cmp::Ordering::Less => dependencies.push((i as u32, j as u32)),
                    std::cmp::Ordering::Greater => dependencies.push((j as u32, i as u32)),
                    std::cmp::Ordering::Equal => {}
                }
            }
        }
        let mut incoming = vec![Vec::new(); assignments.len()];
        let mut outgoing = vec![Vec::new(); assignments.len()];
        for &(a, b) in &dependencies {
            incoming[b as usize].push(a as usize);
            outgoing[a as usize].push(b as usize);
        }
        let mut indegree: Vec<_> = incoming.iter().map(Vec::len).collect();
        let mut remaining: BTreeSet<usize> = (0..assignments.len()).collect();
        let mut ready: BTreeSet<usize> = remaining
            .iter()
            .copied()
            .filter(|&i| indegree[i] == 0)
            .collect();
        let mut order = Vec::new();
        let mut broken = Vec::new();
        while !remaining.is_empty() {
            let next = if let Some(next) = ready.pop_first() {
                next
            } else {
                let next = *remaining.first().expect("nonempty channel");
                broken.extend(
                    incoming[next]
                        .iter()
                        .filter(|a| remaining.contains(a))
                        .map(|&a| (a as u32, next as u32)),
                );
                next
            };
            remaining.remove(&next);
            for &to in &outgoing[next] {
                if remaining.contains(&to) {
                    indegree[to] -= 1;
                    if indegree[to] == 0 {
                        ready.insert(to);
                    }
                }
            }
            order.push(next);
        }
        let tracks = slots_in_order(&mut assignments, &order);
        Channel {
            area,
            rank,
            assignments,
            dependencies: std::sync::Arc::new(dependencies),
            broken_dependencies: std::sync::Arc::new(broken),
            order,
            tracks,
            crossings,
        }
    }

    #[test]
    fn the_channel_of_ranked_lanes_equals_the_lane_by_lane_reference() {
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = move |bound: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % bound
        };
        // Few lanes against many assignments: ties of lanes, equal ranges and cyclic dependencies all occur.
        for round in 0..300 {
            let lanes = 2 + next(9);
            let count = next(40) as usize;
            let lane = |v: u64| Lane {
                element: (v / 3) as usize,
                port: (v % 3) as usize,
            };
            let assignments: Vec<Assignment> = (0..count)
                .map(|k| Assignment {
                    edge: format!("e{}", (k * 7 + round) % 97),
                    from: lane(next(lanes)),
                    to: lane(next(lanes)),
                    slot: 0,
                })
                .collect();
            assert_eq!(
                channel("a".into(), 1, assignments.clone()),
                channel_reference("a".into(), 1, assignments),
                "round {round}"
            );
        }
    }

    fn graph(mut nodes: serde_json::Value, mut edges: serde_json::Value) -> Graph {
        for node in nodes.as_array_mut().unwrap() {
            node["kind"] = json!("node");
            node["label"] = node["id"].clone();
        }
        for edge in edges.as_array_mut().unwrap() {
            edge["kind"] = json!("edge");
        }
        serde_json::from_value(json!({
            "defaultDirection": "lr", "containerDirections": {},
            "defaultStrategy": "none", "containerStrategies": {},
            "nodes": nodes, "edges": edges,
        }))
        .unwrap()
    }

    fn area(ranks: &[&[&str]], links: &[(&str, &str, &[&str])]) -> AreaPlan {
        AreaPlan {
            ranks: ranks
                .iter()
                .map(|rank| rank.iter().map(|s| s.to_string()).collect())
                .collect(),
            chains: links
                .iter()
                .map(|(a, b, d)| {
                    (
                        (a.to_string(), b.to_string()),
                        d.iter().map(|s| s.to_string()).collect(),
                    )
                })
                .collect(),
            ..AreaPlan::default()
        }
    }

    fn parallel() -> (Graph, LayeredPlans) {
        let graph = graph(
            json!([{"id":"a"},{"id":"b"}]),
            json!([
                {"id":"p","source":"a","target":"b"},
                {"id":"q","source":"a","target":"b"},
                {"id":"r","source":"b","target":"a"},
                {"id":"loop","source":"a","target":"a"},
                {"id":"unresolved","source":"a","target":null}
            ]),
        );
        let mut root = area(&[&["a"], &["d"], &["b"]], &[("a", "b", &["d"])]);
        root.reversed_links.insert(("b".into(), "a".into()));
        (graph, BTreeMap::from([("<root>".into(), root)]))
    }

    #[test]
    fn keeps_parallel_ids_logical_cycles_and_explicit_unsupported_edges() {
        let (graph, plans) = parallel();
        let plan = build(&graph, &plans).unwrap();
        assert_eq!(plan.summary.edges, 5);
        assert_eq!(plan.summary.planned_edges, 3);
        assert_eq!(plan.summary.unsupported_edges, 2);
        assert_eq!(plan.summary.sections, 6);
        assert!(!plan.safe_to_prune);
        let reverse = plan.edges.iter().find(|e| e.edge == "r").unwrap();
        assert_eq!(
            (&reverse.source, reverse.target.as_deref()),
            (&"b".to_string(), Some("a"))
        );
        assert!(reverse.reversed);
        assert_eq!(reverse.sections[0].from, "a");
        assert_eq!(
            plan.edges
                .iter()
                .find(|e| e.edge == "loop")
                .unwrap()
                .unsupported,
            Some(Unsupported::SelfLoop)
        );
        assert_eq!(
            plan.edges
                .iter()
                .find(|e| e.edge == "unresolved")
                .unwrap()
                .unsupported,
            Some(Unsupported::Unresolved)
        );
        for channel in &plan.channels {
            assert_eq!(channel.assignments.len(), 3);
            assert_eq!(
                channel
                    .assignments
                    .iter()
                    .map(|a| a.from.port)
                    .collect::<BTreeSet<_>>()
                    .len(),
                3
            );
        }
        for edge in ["p", "q", "r"] {
            let a = plan.channels[0]
                .assignments
                .iter()
                .find(|a| a.edge == edge)
                .unwrap();
            let b = plan.channels[1]
                .assignments
                .iter()
                .find(|a| a.edge == edge)
                .unwrap();
            assert_eq!(a.to, b.from, "dummy must preserve parallel lane order");
        }
        let mut permuted = graph.clone();
        permuted.edges.reverse();
        assert_eq!(plan, build(&permuted, &plans).unwrap());
    }

    fn nested() -> (Graph, LayeredPlans) {
        let graph = graph(
            json!([
                {"id":"c"},{"id":"a","parentId":"c"},
                {"id":"d"},{"id":"b","parentId":"d"}
            ]),
            json!([{"id":"e","source":"a","target":"b"}]),
        );
        let root = area(&[&["c"], &["d"]], &[("c", "d", &[])]);
        let mut c = area(&[&["a"], &["exit"]], &[("a", "exit", &[])]);
        c.borders.insert("e".into(), "exit".into());
        let mut d = area(&[&["enter"], &["b"]], &[("enter", "b", &[])]);
        d.borders.insert("e".into(), "enter".into());
        (
            graph,
            BTreeMap::from([("<root>".into(), root), ("c".into(), c), ("d".into(), d)]),
        )
    }

    #[test]
    fn plans_nested_borders_without_geometry_and_reports_mixed_axes() {
        let (graph, mut plans) = nested();
        let plan = build(&graph, &plans).unwrap();
        assert_eq!(plan.summary.planned_edges, 1);
        assert_eq!(
            plan.edges[0]
                .sections
                .iter()
                .map(|s| s.area.as_str())
                .collect::<Vec<_>>(),
            vec!["c", "<root>", "d"]
        );
        assert_eq!(
            plan.edges[0].boundaries,
            vec![
                Boundary {
                    after_section: 0,
                    container: "c".into(),
                    border: "exit".into(),
                    entering: false
                },
                Boundary {
                    after_section: 1,
                    container: "d".into(),
                    border: "enter".into(),
                    entering: true
                },
            ]
        );
        for p in plans.values_mut() {
            p.dummies.insert(
                "unused".into(),
                arqlet_model::Rect {
                    x: f64::NAN,
                    y: -10000.,
                    width: 90000.,
                    height: 0.,
                },
            );
            p.port_offsets.insert(("e".into(), true), f64::INFINITY);
            p.lane_offsets.insert(("unused".into(), "e".into()), -0.);
            p.fixed = true;
        }
        assert_eq!(plan, build(&graph, &plans).unwrap());
        for p in plans.values_mut() {
            p.reversed = true;
        }
        assert_eq!(
            plan,
            build(&graph, &plans).unwrap(),
            "mirroring does not change ordinal topology"
        );
        plans.get_mut("d").unwrap().vertical = true;
        let mixed = build(&graph, &plans).unwrap();
        assert_eq!(mixed.edges[0].unsupported, Some(Unsupported::MixedFlow));
        assert!(
            mixed.edges[0].sections.is_empty(),
            "never publish a partial edge"
        );
        assert!(mixed.channels.is_empty());
    }

    #[test]
    fn missing_borders_chains_and_bad_ranks_are_explicit() {
        let (graph, mut plans) = nested();
        plans.get_mut("d").unwrap().borders.clear();
        assert_eq!(
            build(&graph, &plans).unwrap().edges[0].unsupported,
            Some(Unsupported::MissingBorder)
        );
        let (graph, mut plans) = parallel();
        plans.get_mut("<root>").unwrap().chains.clear();
        let plan = build(&graph, &plans).unwrap();
        assert_eq!(plan.summary.planned_edges, 0);
        assert_eq!(
            plan.edges
                .iter()
                .find(|e| e.edge == "p")
                .unwrap()
                .unsupported,
            Some(Unsupported::MissingChain)
        );
        let (graph, mut plans) = parallel();
        plans.get_mut("<root>").unwrap().ranks.swap(0, 1);
        assert_eq!(
            build(&graph, &plans)
                .unwrap()
                .edges
                .iter()
                .find(|e| e.edge == "p")
                .unwrap()
                .unsupported,
            Some(Unsupported::InvalidRanks)
        );
        plans
            .get_mut("<root>")
            .unwrap()
            .ranks
            .push(vec!["a".into()]);
        assert!(build(&graph, &plans)
            .unwrap_err()
            .contains("duplicate element"));
    }

    #[test]
    fn flattened_members_do_not_need_nonexistent_inner_plans() {
        let (graph, _) = nested();
        let plans =
            BTreeMap::from([("<root>".into(), area(&[&["a"], &["b"]], &[("a", "b", &[])]))]);
        let plan = build(&graph, &plans).unwrap();
        assert_eq!(plan.summary.planned_edges, 1);
        assert_eq!(plan.edges[0].sections.len(), 1);
        assert!(plan.edges[0].boundaries.is_empty());
    }

    #[test]
    fn nested_cycle_reversal_and_multiple_boundary_levels_keep_the_edge() {
        let (mut graph, mut plans) = nested();
        graph.nodes.push(arqlet_model::Node {
            apex: Default::default(),
            points: None,
            id: "inner".into(),
            kind: "container".into(),
            label: "inner".into(),
            parent_id: Some("c".into()),
            shape: Default::default(),
        });
        graph
            .nodes
            .iter_mut()
            .find(|n| n.id == "a")
            .unwrap()
            .parent_id = Some("inner".into());
        let mut inner = area(&[&["a"], &["innerExit"]], &[("a", "innerExit", &[])]);
        inner.borders.insert("e".into(), "innerExit".into());
        plans.insert("inner".into(), inner);
        let c = plans.get_mut("c").unwrap();
        c.ranks[0] = vec!["inner".into()];
        c.chains = BTreeMap::from([(("inner".into(), "exit".into()), Vec::new())]);
        let forward = build(&graph, &plans).unwrap();
        assert_eq!(forward.summary.planned_edges, 1);
        assert_eq!(forward.edges[0].boundaries.len(), 3);
        graph.edges[0].source = "b".into();
        graph.edges[0].target = Some("a".into());
        plans
            .get_mut("<root>")
            .unwrap()
            .reversed_links
            .insert(("d".into(), "c".into()));
        for vertical in [true, false] {
            for reversed in [true, false] {
                for p in plans.values_mut() {
                    p.vertical = vertical;
                    p.reversed = reversed;
                }
                let plan = build(&graph, &plans).unwrap();
                assert!(plan.edges[0].reversed);
                assert_eq!(plan.edges[0].source, "b");
                assert_eq!(plan.edges[0].target.as_deref(), Some("a"));
                assert_eq!(plan.edges[0].sections, forward.edges[0].sections);
                assert_eq!(plan.edges[0].boundaries, forward.edges[0].boundaries);
            }
        }
    }

    #[test]
    fn honors_explicit_ports_by_declaring_them_unsupported_not_overriding_them() {
        let (mut graph, plans) = parallel();
        graph.ports = serde_json::from_value(json!([{
            "id": "out", "nodeId": "a", "side": "right", "offset": 0.5
        }]))
        .unwrap();
        graph.edge_ports = serde_json::from_value(json!([{
            "edgeId": "p", "sourcePort": "out"
        }]))
        .unwrap();
        let plan = build(&graph, &plans).unwrap();
        assert_eq!(
            plan.edges
                .iter()
                .find(|e| e.edge == "p")
                .unwrap()
                .unsupported,
            Some(Unsupported::ExplicitPort)
        );
        assert_eq!(
            plan.summary.edges,
            plan.summary.planned_edges + plan.summary.unsupported_edges
        );
    }

    #[test]
    fn interval_slots_are_disjoint_and_all_unbroken_preferences_hold() {
        for count in 0..30 {
            let assignments = (0..count)
                .map(|i| Assignment {
                    edge: format!("e{i:02}"),
                    from: Lane {
                        element: (i * 13 + 3) % 17,
                        port: i,
                    },
                    to: Lane {
                        element: (i * 7 + 1) % 19,
                        port: i,
                    },
                    slot: 0,
                })
                .collect();
            let plan = channel("<root>".into(), 0, assignments);
            assert_eq!(
                plan.order.iter().copied().collect::<BTreeSet<_>>().len(),
                count
            );
            let positions: BTreeMap<_, _> = plan
                .order
                .iter()
                .enumerate()
                .map(|(i, &v)| (v, i))
                .collect();
            for &(a, b) in plan.dependencies.iter() {
                assert!(
                    positions[&(a as usize)] < positions[&(b as usize)]
                        || plan.broken_dependencies.contains(&(a, b))
                );
            }
            for (i, a) in plan.assignments.iter().enumerate() {
                for b in &plan.assignments[i + 1..] {
                    if a.slot == b.slot {
                        assert!(
                            a.from.clone().max(a.to.clone()) < b.from.clone().min(b.to.clone())
                                || b.from.clone().max(b.to.clone())
                                    < a.from.clone().min(a.to.clone())
                        );
                    }
                }
            }
        }
    }

    /// The candidate sweep of `pair_dependencies` against the pair loop, on random lane ranks with many ties (equal ends,
    /// ranges of one lane, parallel assignments), small and large channels, and with the sweep forced where it declines.
    #[test]
    fn the_candidate_sweep_equals_the_pair_loop() {
        let mut seed = 99u64;
        let mut next = move |bound: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % bound.max(1)
        };
        let (mut swept, mut declined) = (0, 0);
        for round in 0..400 {
            let n = [0, 1, 2, 3, 20, 64, 70, 150, 300][round % 9] + next(3) as usize;
            let lanes = [2, 5, 12, 40, 400][next(5) as usize];
            let ends: Vec<[u32; 4]> = (0..n)
                .map(|_| {
                    let (f, t) = (next(lanes) as u32, next(lanes) as u32);
                    [f, t, f.min(t), f.max(t)]
                })
                .collect();
            let all = pair_dependencies_all(&ends);
            assert_eq!(pair_dependencies(&ends), all, "round {round}");
            if n > 0 {
                match pair_dependencies_sweep(&ends) {
                    Some(result) => {
                        swept += 1;
                        assert_eq!(result, all, "round {round}");
                    }
                    None => declined += 1,
                }
            }
        }
        assert!(
            swept > 50 && declined > 50,
            "{swept} swept, {declined} declined"
        );
    }
}
