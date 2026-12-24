//! Placement's coordinate-free ordering phase. Reuse is local to one layout pass.
use crate::id::Id;
use crate::layered_plan::{self, AreaPlan};
use arqlet_model::OrderHint;
use arqlet_model::StableSort;
use std::collections::{BTreeMap, BTreeSet};

type Levels = BTreeMap<usize, Vec<Id>>;
type Links = BTreeSet<(Id, Id)>;

#[derive(Clone, PartialEq, Eq)]
struct Input {
    levels: Levels,
    links: Links,
    components: BTreeMap<String, usize>,
    optimize: usize,
    layered: bool,
    earlier: Option<(Vec<Vec<String>>, bool, bool)>,
    hints: BTreeMap<String, OrderHint>,
}

#[derive(Default)]
pub(crate) struct Memo {
    areas: BTreeMap<String, (Input, Levels)>,
    /// The links the cycle break reverses in every area, when they are known before the first placement (single pass):
    /// a crossing edge then takes the border sides of its final placement from the start.
    pub reversals: std::rc::Rc<BTreeMap<String, BTreeSet<(String, String)>>>,
    /// `pinsInSinglePass`: what the pins ask of their areas' ranks and places across the flow.
    pub pins: std::rc::Rc<crate::pinned::Places>,
    /// A pass that only orders (single pass): every area records its plan from the structure and the order, without
    /// coordinates, for the hierarchical ordering that the one placement with coordinates follows.
    pub order_only: bool,
    pub coordinates: std::cell::RefCell<crate::placement_geometry::Memo>,
    pub structure: crate::placement_structure::Memo,
    pub regions: crate::placement_region::Memo,
    #[cfg(test)]
    pub disabled: bool,
}

impl Memo {
    /// Forgets everything the placement keeps for reuse (the orders, the cross plans, the structures, the regions), keeping
    /// the state that is not a cache (`reversals`, `order_only`). Every memo is a pure cache, so a later placement computes
    /// the same again and the output does not change; called before the completion, where a large view peaks, so that
    /// the copies these memos keep of their inputs and results are not alive then.
    pub fn release_caches(&mut self) {
        self.areas = BTreeMap::new();
        self.coordinates.get_mut().clear();
        self.structure.clear();
        self.regions.clear();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn order(
        &mut self,
        area: &str,
        levels: &mut Levels,
        links: &Links,
        components: &BTreeMap<String, usize>,
        optimize: usize,
        layered: bool,
        earlier: Option<&AreaPlan>,
        hints: &BTreeMap<String, OrderHint>,
    ) -> bool {
        #[cfg(test)]
        if self.disabled {
            compute(levels, links, components, optimize, layered, earlier, hints);
            return false;
        }
        // Only the hints of this area's elements are part of its input.
        let hints: BTreeMap<String, OrderHint> = hints
            .iter()
            .filter(|(id, _)| levels.values().any(|ids| ids.iter().any(|x| x == *id)))
            .map(|(id, hint)| (id.clone(), hint.clone()))
            .collect();
        if let Some((previous, ordered)) = self.areas.get(area) {
            let earlier = earlier
                .filter(|_| layered)
                .map(|p| (&p.ranks, p.fixed, p.fixed_borders));
            if previous.levels == *levels
                && previous.links == *links
                && previous.components == *components
                && previous.optimize == optimize
                && previous.layered == layered
                && previous
                    .earlier
                    .as_ref()
                    .map(|(ranks, fixed, borders)| (ranks, *fixed, *borders))
                    == earlier
                && previous.hints == hints
            {
                levels.clone_from(ordered);
                return true;
            }
        }
        let input = Input {
            levels: levels.clone(),
            links: links.clone(),
            components: components.clone(),
            optimize,
            layered,
            earlier: earlier
                .filter(|_| layered)
                .map(|p| (p.ranks.clone(), p.fixed, p.fixed_borders)),
            hints: hints.clone(),
        };
        compute(
            levels, links, components, optimize, layered, earlier, &hints,
        );
        self.areas.insert(area.to_string(), (input, levels.clone()));
        false
    }
}

pub(crate) fn compute(
    levels: &mut Levels,
    links: &Links,
    components: &BTreeMap<String, usize>,
    optimize: usize,
    layered: bool,
    earlier: Option<&AreaPlan>,
    hints: &BTreeMap<String, OrderHint>,
) {
    if optimize > 0 {
        let mut before: BTreeMap<&Id, Vec<&Id>> = BTreeMap::new();
        let mut after: BTreeMap<&Id, Vec<&Id>> = BTreeMap::new();
        let ranks: BTreeMap<&Id, usize> = levels
            .iter()
            .flat_map(|(&rank, ids)| ids.iter().map(move |id| (id, rank)))
            .collect();
        for (a, b) in links {
            if ranks[a] < ranks[b] {
                before.entry(b).or_default().push(a);
                after.entry(a).or_default().push(b);
            }
        }
        for sweep in 0..4 {
            let mut positions: BTreeMap<Id, f64> = levels
                .values()
                .flat_map(|ids| ids.iter().enumerate().map(|(i, id)| (id.clone(), i as f64)))
                .collect();
            let backward = matches!(optimize, 2 | 4) && sweep % 2 == 0;
            let mut order: Vec<_> = levels.keys().copied().collect();
            if backward {
                order.reverse();
            }
            for rank in order {
                let ids = levels.get_mut(&rank).unwrap();
                let neighbours = if backward { &after } else { &before };
                let score = |id: &Id| {
                    let mut ns: Vec<f64> = neighbours
                        .get(id)
                        .into_iter()
                        .flatten()
                        .filter_map(|n| positions.get(n.as_str()).copied())
                        .collect();
                    if ns.is_empty() {
                        positions[id]
                    } else if optimize >= 3 {
                        ns.stable_sort_by(f64::total_cmp);
                        (ns[(ns.len() - 1) / 2] + ns[ns.len() / 2]) / 2.
                    } else {
                        ns.iter().sum::<f64>() / ns.len() as f64
                    }
                };
                let keys: Vec<(usize, f64, f64)> = ids
                    .iter()
                    .map(|id| {
                        (
                            components.get(id.as_str()).copied().unwrap_or(0),
                            score(id),
                            positions[id],
                        )
                    })
                    .collect();
                let mut sorted: Vec<usize> = (0..ids.len()).collect();
                sorted.stable_sort_by(|&a, &b| {
                    keys[a]
                        .0
                        .cmp(&keys[b].0)
                        .then_with(|| keys[a].1.total_cmp(&keys[b].1))
                        .then_with(|| keys[a].2.total_cmp(&keys[b].2))
                        .then_with(|| ids[a].cmp(&ids[b]))
                });
                *ids = sorted.iter().map(|&i| ids[i].clone()).collect();
                for (i, id) in ids.iter().enumerate() {
                    positions.insert(id.clone(), i as f64);
                }
            }
        }
    }
    if layered {
        let mut ordered: Vec<Vec<Id>> = levels.values().cloned().collect();
        let sections: Vec<(Id, Id)> = links.iter().cloned().collect();
        let group = |id: &str| components.get(id).copied().unwrap_or(0);
        let given = earlier
            .filter(|p| p.fixed)
            .map(|p| layered_plan::follow_order(&ordered, &p.ranks, &|_| 0));
        let is_given = given.is_some();
        let mut frozen = Vec::new();
        if let Some(given) = given {
            ordered = given;
        } else if let Some(earlier) = earlier.filter(|p| p.fixed_borders) {
            // Start from the given order and keep the ranks of border nodes, which agree with the plans outside.
            ordered = layered_plan::follow_order(&ordered, &earlier.ranks, &|_| 0);
            let borders: BTreeSet<&str> = earlier.borders.values().map(String::as_str).collect();
            frozen = ordered
                .iter()
                .map(|ids| !ids.is_empty() && ids.iter().all(|id| borders.contains(id.as_str())))
                .collect();
        } else if let Some(earlier) = earlier {
            let kept = layered_plan::follow_order(&ordered, &earlier.ranks, &group);
            if layered_plan::order_crossings(&kept, &sections)
                <= layered_plan::order_crossings(&ordered, &sections)
            {
                ordered = kept;
            }
        }
        if !is_given {
            layered_plan::improve_order_around(&mut ordered, &sections, &group, &frozen);
        }
        for (ids, better) in levels.values_mut().zip(ordered) {
            *ids = better;
        }
        follow_hints(levels, hints);
    }
}

/// Provisional (#1136, `orderByFixedPorts`): the declared offsets of the ports at the ends of a link, `(upper end, lower end)`,
/// for the links whose edges are bound to a port that is fixed (a side and an offset) on the side the link leaves or enters by.
pub(crate) type FixedEnds = BTreeMap<(Id, Id), (Option<f64>, Option<f64>)>;

/// The fixed ends of the links of an area (`order_links`, upper before lower) whose flow is `flow`: the ports of the graph
/// that sit on the trailing side of the upper node or the leading side of the lower one, at an offset (not on a row, not on a
/// node that is turned). Only forward flows (left to right, top to bottom) are read; the others give none.
pub(crate) fn fixed_ends(
    graph: &arqlet_model::Graph,
    options: &arqlet_model::LayoutOptions,
    flow: arqlet_model::Orientation,
    links: &Links,
    link_edges: &BTreeMap<(Id, Id), Vec<Id>>,
) -> FixedEnds {
    use arqlet_model::{Orientation, PortSide};
    let (leading, trailing) = match flow {
        Orientation::Lr => (PortSide::Left, PortSide::Right),
        Orientation::Tb => (PortSide::Top, PortSide::Bottom),
        _ => return FixedEnds::new(),
    };
    let ports: BTreeMap<&str, &arqlet_model::Port> =
        graph.ports.iter().map(|p| (p.id.as_str(), p)).collect();
    let bound: BTreeMap<&str, &arqlet_model::EdgePorts> = graph
        .edge_ports
        .iter()
        .map(|p| (p.edge_id.as_str(), p))
        .collect();
    let rows = options.rows_in_use();
    let mut out = FixedEnds::new();
    for ((a, b), edges) in link_edges {
        // The upper end first: a link the cycle break reversed is stored the other way round.
        let (upper, lower) = if links.contains(&(a.clone(), b.clone())) {
            (a, b)
        } else if links.contains(&(b.clone(), a.clone())) {
            (b, a)
        } else {
            continue;
        };
        let (mut up, mut low) = (Vec::new(), Vec::new());
        for e in edges {
            let Some(ep) = bound.get(e.as_str()) else {
                continue;
            };
            for port in [&ep.source_port, &ep.target_port].into_iter().flatten() {
                let Some(p) = ports.get(port.as_str()) else {
                    continue;
                };
                if options.node_orientation.contains_key(&p.node_id) {
                    continue;
                }
                let on_upper = p.node_id == upper.as_str() && p.side == trailing;
                let on_lower = p.node_id == lower.as_str() && p.side == leading;
                if !on_upper && !on_lower {
                    continue;
                }
                let Some(offset) = (match &p.row {
                    None => Some(p.offset),
                    Some(row) => row_offset(&rows, &p.node_id, row),
                }) else {
                    continue;
                };
                if on_upper {
                    up.push(offset);
                } else {
                    low.push(offset);
                }
            }
        }
        let mean = |v: &[f64]| (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64);
        if !up.is_empty() || !low.is_empty() {
            out.insert((upper.clone(), lower.clone()), (mean(&up), mean(&low)));
        }
    }
    out
}

/// Provisional (#1192): with `orderByFixedPorts`, the declared offset (or the middle of the row) of the port each edge end is
/// bound to, by (edge, source end), for the ports that are not on a turned node. Empty without the option.
pub(crate) fn declared_offsets(
    graph: &arqlet_model::Graph,
    options: &arqlet_model::LayoutOptions,
) -> BTreeMap<(String, bool), f64> {
    let mut out = BTreeMap::new();
    if !options.order_by_fixed_ports {
        return out;
    }
    let rows = options.rows_in_use();
    let by_id: BTreeMap<&str, &arqlet_model::Port> =
        graph.ports.iter().map(|p| (p.id.as_str(), p)).collect();
    for bound in &graph.edge_ports {
        for (port, is_source) in [(&bound.source_port, true), (&bound.target_port, false)] {
            let Some(p) = port.as_deref().and_then(|id| by_id.get(id)) else {
                continue;
            };
            if options.node_orientation.contains_key(&p.node_id) {
                continue;
            }
            let offset = match &p.row {
                None => Some(p.offset),
                Some(row) => row_offset(&rows, &p.node_id, row),
            };
            if let Some(o) = offset {
                out.insert((bound.edge_id.clone(), is_source), o);
            }
        }
    }
    out
}

/// Provisional (#1192): within each rank, the nodes that have a declared offset take, among the places they occupy, the order of
/// their offsets.
pub(crate) fn order_borders_by_offset(levels: &mut Levels, offset_of: &BTreeMap<Id, f64>) {
    if offset_of.len() < 2 {
        return;
    }
    for ids in levels.values_mut() {
        let slots: Vec<usize> = (0..ids.len())
            .filter(|&i| offset_of.contains_key(&ids[i]))
            .collect();
        let mut chosen: Vec<Id> = slots.iter().map(|&i| ids[i].clone()).collect();
        chosen.stable_sort_by(|a, b| offset_of[a].total_cmp(&offset_of[b]));
        for (&slot, id) in slots.iter().zip(chosen) {
            ids[slot] = id;
        }
    }
}

/// Provisional (#1192): the offset of a row port, as the middle of its row within the stacked rows with their padding (the
/// node's height is not known yet, and only the order of the offsets counts).
fn row_offset(
    rows: &BTreeMap<String, Vec<arqlet_model::Row>>,
    node: &str,
    row: &str,
) -> Option<f64> {
    let rows = rows.get(node)?;
    let id = arqlet_model::row_id_in(rows, row);
    let height = 2. * arqlet_model::ROW_PADDING + arqlet_model::container_rows_height(rows);
    let bounds = arqlet_model::row_bounds(
        &arqlet_model::Rect {
            x: 0.,
            y: 0.,
            width: 100.,
            height,
        },
        rows,
    );
    let (_, r) = bounds.iter().find(|(i, _)| i == id)?;
    Some(((r.y + r.height / 2.) / height).clamp(0., 1.))
}

/// Provisional (#1136): the nodes of a rank that are linked to a fixed port of a neighbouring rank take, among the places
/// they occupy (within their group), the order of the positions of those ports, so the column follows the ports and the lines
/// run straight. A change is kept only when the crossings of the two rank pairs it touches, counted at the ports' places
/// (not at the nodes'), are fewer. Ranks are visited in order, a few rounds; deterministic.
pub(crate) fn order_by_fixed_ports(
    levels: &mut Levels,
    links: &Links,
    components: &BTreeMap<String, usize>,
    fixed: &FixedEnds,
) {
    if fixed.is_empty() {
        return;
    }
    const SCALE: u64 = 4096;
    type Section = (Id, Id, Option<f64>, Option<f64>);
    let rank_of: BTreeMap<Id, usize> = levels
        .iter()
        .flat_map(|(&r, ids)| ids.iter().map(move |id| (id.clone(), r)))
        .collect();
    // The sections by upper rank, with the offsets of their ends where fixed.
    let mut sections: BTreeMap<usize, Vec<Section>> = BTreeMap::new();
    for (a, b) in links {
        let (Some(&ra), Some(&rb)) = (rank_of.get(a), rank_of.get(b)) else {
            continue;
        };
        if rb == ra + 1 {
            let (oa, ob) = fixed
                .get(&(a.clone(), b.clone()))
                .copied()
                .unwrap_or_default();
            sections
                .entry(ra)
                .or_default()
                .push((a.clone(), b.clone(), oa, ob));
        }
    }
    let crossings = |levels: &Levels, upper: usize| -> usize {
        let Some(list) = sections.get(&upper) else {
            return 0;
        };
        let at = |r: usize| -> BTreeMap<&Id, usize> {
            levels
                .get(&r)
                .map(|ids| ids.iter().enumerate().map(|(i, id)| (id, i)).collect())
                .unwrap_or_default()
        };
        let (above, below) = (at(upper), at(upper + 1));
        let scaled = |pos: usize, offset: Option<f64>| -> u64 {
            pos as u64 * SCALE
                + offset.map_or(SCALE / 2, |o| {
                    (o.clamp(0., 1.) * (SCALE - 1) as f64).round() as u64
                })
        };
        let mut pairs: Vec<(u64, u64)> = list
            .iter()
            .filter_map(|(a, b, oa, ob)| {
                Some((scaled(*above.get(a)?, *oa), scaled(*below.get(b)?, *ob)))
            })
            .collect();
        // The lower values by their rank among the distinct ones, for the counting tree.
        let mut distinct: Vec<u64> = pairs.iter().map(|p| p.1).collect();
        distinct.sort_unstable();
        distinct.dedup();
        let mut small: Vec<(usize, usize)> = pairs
            .drain(..)
            .map(|(x, y)| (x as usize, distinct.binary_search(&y).unwrap_or(0)))
            .collect();
        layered_plan::inversions(&mut small)
    };
    let keys: Vec<usize> = levels.keys().copied().collect();
    for _ in 0..4 {
        let mut changed = false;
        for &r in &keys {
            for from_above in [true, false] {
                let Some(upper) = (if from_above {
                    r.checked_sub(1)
                } else {
                    Some(r)
                }) else {
                    continue;
                };
                let Some(list) = sections.get(&upper) else {
                    continue;
                };
                let Some(neighbours) = levels.get(&if from_above { upper } else { upper + 1 })
                else {
                    continue;
                };
                let near: BTreeMap<&Id, usize> = neighbours
                    .iter()
                    .enumerate()
                    .map(|(i, id)| (id, i))
                    .collect();
                // The places this rank's nodes want: the mean of their neighbours' ports (a port at its offset within the
                // neighbour's cell; a link without a fixed end at the neighbour's centre).
                let mut wanted: BTreeMap<&Id, (f64, usize, bool)> = BTreeMap::new();
                for (a, b, oa, ob) in list {
                    let (x, y, offset) = if from_above { (b, a, oa) } else { (a, b, ob) };
                    let Some(&place) = near.get(y) else {
                        continue;
                    };
                    let entry = wanted.entry(x).or_insert((0., 0, false));
                    entry.0 += place as f64 + offset.map_or(0., |o| (o - 0.5) * 0.9);
                    entry.1 += 1;
                    entry.2 |= offset.is_some();
                }
                wanted.retain(|_, w| w.2);
                if wanted.len() < 2 {
                    continue;
                }
                let current = levels[&r].clone();
                let group = |id: &Id| components.get(id.as_str()).copied().unwrap_or(0);
                let mut by_group: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
                for (i, id) in current.iter().enumerate() {
                    if wanted.contains_key(id) {
                        by_group.entry(group(id)).or_default().push(i);
                    }
                }
                let mut next = current.clone();
                for slots in by_group.values() {
                    let mut ids: Vec<&Id> = slots.iter().map(|&i| &current[i]).collect();
                    ids.stable_sort_by(|a, b| {
                        let (ka, kb) = (
                            wanted[*a].0 / wanted[*a].1 as f64,
                            wanted[*b].0 / wanted[*b].1 as f64,
                        );
                        ka.total_cmp(&kb)
                    });
                    for (&slot, id) in slots.iter().zip(ids) {
                        next[slot] = id.clone();
                    }
                }
                if next == current {
                    continue;
                }
                let touched =
                    |levels: &Levels| crossings(levels, r.wrapping_sub(1)) + crossings(levels, r);
                let before = touched(levels);
                levels.insert(r, next);
                if touched(levels) < before {
                    changed = true;
                } else {
                    levels.insert(r, current);
                }
            }
        }
        if !changed {
            break;
        }
    }
}

/// Provisional (#1099, `orderFramePorts`): the children of one rank of a container across its parent's flow that have an edge
/// across the frame (`wants`: per child, for each such edge whether it leaves, and the place of its far end outside, in
/// `0..1`) are exchanged in their places when that lowers the crossings of the links of the two rank pairs they touch plus the
/// crossings of their legs in front of the frame: two edges of the same side (entering or leaving) whose children stand in the
/// same order as their far ends (the first child of a rank takes the port farthest along the frame). Adjacent children, a few rounds, strict gain, in the order of the ranks: deterministic.
pub(crate) fn order_children_by_ends(
    levels: &mut Levels,
    links: &Links,
    wants: &BTreeMap<Id, Vec<(bool, f64)>>,
) {
    // A cap on the work of one rank (every try counts the links of the neighbouring ranks again).
    const MOST_CHILDREN: usize = 64;
    if wants.is_empty() {
        return;
    }
    let is_side =
        |id: &Id| id.starts_with(crate::SIDE_IN_PREFIX) || id.starts_with(crate::SIDE_OUT_PREFIX);
    let rank_of: BTreeMap<Id, usize> = levels
        .iter()
        .flat_map(|(&r, ids)| ids.iter().map(move |id| (id.clone(), r)))
        .collect();
    // The links between neighbouring ranks that do not end at a side node, by upper rank.
    let mut sections: BTreeMap<usize, Vec<(&Id, &Id)>> = BTreeMap::new();
    for (a, b) in links {
        if is_side(a) || is_side(b) {
            continue;
        }
        if let (Some(&ra), Some(&rb)) = (rank_of.get(a), rank_of.get(b)) {
            if rb == ra + 1 {
                sections.entry(ra).or_default().push((a, b));
            }
        }
    }
    // The far ends by their rank among the distinct places (the counting tree wants small numbers).
    let mut distinct: Vec<u64> = wants
        .values()
        .flatten()
        .map(|&(_, far)| (far * 1e9) as u64)
        .collect();
    distinct.sort_unstable();
    distinct.dedup();
    let far_rank: BTreeMap<u64, usize> =
        distinct.iter().enumerate().map(|(i, &f)| (f, i)).collect();
    let last = distinct.len();
    let cost = |levels: &Levels, r: usize| -> usize {
        let at = |rank: usize| -> BTreeMap<&Id, usize> {
            levels
                .get(&rank)
                .map(|ids| ids.iter().enumerate().map(|(i, id)| (id, i)).collect())
                .unwrap_or_default()
        };
        let mut total = 0;
        for upper in [r.wrapping_sub(1), r] {
            let Some(list) = sections.get(&upper) else {
                continue;
            };
            let (above, below) = (at(upper), at(upper + 1));
            let mut pairs: Vec<(usize, usize)> = list
                .iter()
                .filter_map(|(a, b)| Some((*above.get(a)?, *below.get(b)?)))
                .collect();
            total += layered_plan::inversions(&mut pairs);
        }
        // The legs in front of the frame: edges of one side whose children are in the order of their far ends (see `last` below).
        let here = at(r);
        for leaving in [false, true] {
            let mut ends: Vec<(usize, usize)> = Vec::new();
            for (child, list) in wants {
                if let Some(&place) = here.get(child) {
                    for &(l, far) in list {
                        if l == leaving {
                            // The first child of a rank takes the deepest port, the one farthest from the rank's start
                            // along the frame: the ports run against the children (`prepare_leg`).
                            ends.push((place, last - far_rank[&((far * 1e9) as u64)]));
                        }
                    }
                }
            }
            // Pairs of different children (the same place) in opposite orders.
            total += layered_plan::inversions(&mut ends);
        }
        total
    };
    let keys: Vec<usize> = levels.keys().copied().collect();
    for _ in 0..3 {
        let mut changed = false;
        for &r in &keys {
            let ids = levels[&r].clone();
            let slots: Vec<usize> = ids
                .iter()
                .enumerate()
                .filter(|(_, id)| wants.contains_key(*id))
                .map(|(i, _)| i)
                .collect();
            if slots.len() < 2 || slots.len() > MOST_CHILDREN {
                continue;
            }
            for w in slots.windows(2) {
                let (i, j) = (w[0], w[1]);
                let before = cost(levels, r);
                levels.get_mut(&r).map(|ids| ids.swap(i, j));
                if cost(levels, r) < before {
                    changed = true;
                } else {
                    levels.get_mut(&r).map(|ids| ids.swap(i, j));
                }
            }
        }
        if !changed {
            break;
        }
    }
}

/// Puts the nodes of every group in the order of the group, in the places of the rank they already occupy: the other nodes of
/// the rank (dummies of long edges) stay where they are. A group's node that is in another rank than the group's first
/// present one is left alone.
pub(crate) fn follow_given(levels: &mut Levels, given: &[Vec<String>]) {
    for group in given {
        for ids in levels.values_mut() {
            follow_group(ids, group);
        }
    }
}

/// The nodes of `group` that are in `ids` take the places they occupy among themselves in the order of the group.
pub(crate) fn follow_group<S: AsRef<str> + Clone>(ids: &mut [S], group: &[String]) {
    let at: BTreeMap<&str, usize> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_ref(), i))
        .collect();
    let present: Vec<usize> = group
        .iter()
        .filter_map(|g| at.get(g.as_str()).copied())
        .collect();
    if present.len() < 2 {
        return;
    }
    let mut slots = present.clone();
    slots.sort_unstable();
    let order: Vec<S> = present.iter().map(|&i| ids[i].clone()).collect();
    for (slot, id) in slots.into_iter().zip(order) {
        ids[slot] = id;
    }
}

/// `follow_group` for every group in turn.
pub(crate) fn follow_groups<S: AsRef<str> + Clone>(ids: &mut [S], groups: &[Vec<String>]) {
    for group in groups {
        follow_group(ids, group);
    }
}

/// Puts every hinted node right after its sibling, or first, in its rank: the order a user chose wins over the one the
/// ordering found, after all of the ordering. A hint whose sibling is in another rank, or not in this area, has no effect.
fn follow_hints(levels: &mut Levels, hints: &BTreeMap<String, OrderHint>) {
    // A hint that names a hinted sibling is applied after that one's, so that a chain (b after a, c after b) holds whatever
    // the ids sort like; the others keep the order of their ids.
    let mut applied: Vec<(&String, &OrderHint)> = Vec::with_capacity(hints.len());
    {
        let mut rest: Vec<(&String, &OrderHint)> = hints.iter().collect();
        while !rest.is_empty() {
            let waiting: BTreeSet<&str> = rest.iter().map(|(n, _)| n.as_str()).collect();
            let (ready, later): (Vec<_>, Vec<_>) = rest.into_iter().partition(|(node, hint)| {
                hint.after
                    .as_deref()
                    .is_none_or(|a| a == node.as_str() || !waiting.contains(a))
            });
            if ready.is_empty() {
                // A cycle of hints: the ids' order.
                applied.extend(later);
                break;
            }
            applied.extend(ready);
            rest = later;
        }
    }
    for ids in levels.values_mut() {
        for &(node, hint) in &applied {
            let Some(from) = ids.iter().position(|id| id == node) else {
                continue;
            };
            let after = match &hint.after {
                None => None,
                Some(sibling) => match ids.iter().position(|id| id == sibling) {
                    Some(at) => Some(at),
                    None => continue,
                },
            };
            let id = ids.remove(from);
            let at = match after {
                None => 0,
                Some(at) if at > from => at,
                Some(at) => at + 1,
            };
            ids.insert(at, id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reuse_requires_all_ordering_inputs_but_not_coordinates() {
        let levels: Levels = [
            (0, vec!["a".into(), "b".into()]),
            (1, vec!["c".into(), "d".into()]),
        ]
        .into_iter()
        .collect();
        let links = BTreeSet::from([("a".into(), "d".into()), ("b".into(), "c".into())]);
        let components = BTreeMap::new();
        let mut memo = Memo::default();
        let none = BTreeMap::new();
        for mode in 0..=4 {
            let mut first = levels.clone();
            assert!(!memo.order(
                "area",
                &mut first,
                &links,
                &components,
                mode,
                true,
                None,
                &none
            ));
            let mut second = levels.clone();
            assert!(memo.order(
                "area",
                &mut second,
                &links,
                &components,
                mode,
                true,
                None,
                &none
            ));
            assert_eq!(first, second);
        }
        let mut previous = AreaPlan::default();
        previous.ranks = vec![vec!["b".into(), "a".into()], vec!["d".into(), "c".into()]];
        for fixed in [false, true] {
            previous.fixed = fixed;
            let mut first = levels.clone();
            assert!(!memo.order(
                "area",
                &mut first,
                &links,
                &components,
                4,
                true,
                Some(&previous),
                &none
            ));
            previous.dummies.insert(
                "dummy".into(),
                arqlet_model::Rect {
                    x: 42.,
                    y: 1.,
                    width: 10.,
                    height: 20.,
                },
            );
            let mut second = levels.clone();
            assert!(memo.order(
                "area",
                &mut second,
                &links,
                &components,
                4,
                true,
                Some(&previous),
                &none
            ));
            assert_eq!(first, second);
        }
        for changed in 0..5 {
            let mut l = levels.clone();
            let mut e = links.clone();
            let mut c = components.clone();
            let mut p = previous.clone();
            match changed {
                0 => l.get_mut(&0).unwrap().reverse(),
                1 => {
                    e.remove(&("a".into(), "d".into()));
                }
                2 => {
                    c.insert("a".into(), 1);
                }
                3 => p.ranks[0].reverse(),
                _ => {}
            }
            assert!(!memo.order("area", &mut l, &e, &c, 4, changed != 4, Some(&p), &none));
        }
    }

    #[test]
    fn a_hint_puts_its_node_after_its_sibling_and_is_part_of_the_reused_input() {
        let levels: Levels = [(0, vec!["a".into(), "b".into(), "c".into(), "d".into()])]
            .into_iter()
            .collect();
        let hint = |after: Option<&str>| OrderHint {
            after: after.map(str::to_string),
        };
        for (node, after, expected) in [
            ("d", Some("a"), ["a", "d", "b", "c"]),
            ("a", Some("c"), ["b", "c", "a", "d"]),
            ("c", None, ["c", "a", "b", "d"]),
            ("b", Some("missing"), ["a", "b", "c", "d"]),
        ] {
            let mut ordered = levels.clone();
            follow_hints(
                &mut ordered,
                &BTreeMap::from([(node.to_string(), hint(after))]),
            );
            assert_eq!(ordered[&0], expected, "{node} after {after:?}");
        }
        // Through the ordering: the hint holds whatever the ordering chose, and a changed hint is not served from memory.
        let links = BTreeSet::new();
        let mut memo = Memo::default();
        for (after, first) in [(Some("a"), "a"), (None, "d")] {
            let mut ordered = levels.clone();
            let hints = BTreeMap::from([("d".to_string(), hint(after))]);
            memo.order(
                "area",
                &mut ordered,
                &links,
                &BTreeMap::new(),
                4,
                true,
                None,
                &hints,
            );
            assert_eq!(ordered[&0][0], first);
            assert!(ordered[&0].iter().any(|x| x == "d"));
        }
    }

    #[test]
    fn full_drawings_match_uncached_ordering_with_feedback() {
        use crate::{compute_mode, Run};
        use arqlet_model::{Graph, LayoutOptions};
        let mut reuses = 0;
        for text in [
            include_str!("../../../examples/fixtures/small.json"),
            include_str!("../../../benchmarks/datasets/deployment-cluster.json"),
            include_str!("../../../benchmarks/datasets/org-chart.json"),
            include_str!("../../../benchmarks/datasets/petri-net.json"),
        ] {
            let graph: Graph = serde_json::from_str(text).unwrap();
            for mode in 0..=4 {
                for global in [false, true] {
                    let options = LayoutOptions {
                        global_layering: global,
                        single_pass_auto: false,
                        single_pass: false,
                        abstract_routing: false,
                        ..LayoutOptions::default()
                    };
                    let mut cached = Run::new(&|| false);
                    let mut uncached = Run::new(&|| false);
                    uncached.disable_phase_reuse = true;
                    let a =
                        compute_mode(&graph, None, &BTreeSet::new(), mode, &options, &mut cached)
                            .unwrap();
                    let b = compute_mode(
                        &graph,
                        None,
                        &BTreeSet::new(),
                        mode,
                        &options,
                        &mut uncached,
                    )
                    .unwrap();
                    assert_eq!(
                        serde_json::to_vec(&a).unwrap(),
                        serde_json::to_vec(&b).unwrap(),
                        "mode={mode}, global={global}"
                    );
                    assert_eq!(
                        cached.search.placement_passes,
                        uncached.search.placement_passes
                    );
                    cached.search.construction.preparation_nanos = 0;
                    cached.search.construction.search_nanos = 0;
                    uncached.search.construction.preparation_nanos = 0;
                    uncached.search.construction.search_nanos = 0;
                    assert!(
                        cached.search.construction.searches
                            <= uncached.search.construction.searches
                    );
                    assert_eq!(
                        cached.search.ordering_passes + cached.search.reused_orderings,
                        uncached.search.ordering_passes
                    );
                    reuses += cached.search.reused_orderings;
                }
            }
        }
        assert!(
            reuses > 0,
            "fixtures must exercise exact reuse across coordinate passes"
        );
    }

    #[test]
    fn a_chain_of_hints_holds_whatever_the_ids_sort_like() {
        // b first, a after b, c after a: applied in the ids' order (a, b, c) this would end with a before b.
        let mut levels: Levels = [(0, vec!["a".into(), "b".into(), "c".into()])]
            .into_iter()
            .collect();
        let hints = BTreeMap::from([
            ("b".to_string(), OrderHint { after: None }),
            (
                "a".to_string(),
                OrderHint {
                    after: Some("b".into()),
                },
            ),
            (
                "c".to_string(),
                OrderHint {
                    after: Some("a".into()),
                },
            ),
        ]);
        follow_hints(&mut levels, &hints);
        let order: Vec<&str> = levels[&0].iter().map(|i| i.as_str()).collect();
        assert_eq!(order, ["b", "a", "c"]);
    }

    #[test]
    fn a_given_group_keeps_the_places_of_the_others() {
        // The group (d, b) swaps b and d; the dummy x between them stays where it is.
        let mut levels: Levels = [(0, vec!["b".into(), "x".into(), "d".into(), "y".into()])]
            .into_iter()
            .collect();
        follow_given(
            &mut levels,
            &[vec!["d".into(), "b".into(), "absent".into()]],
        );
        let order: Vec<&str> = levels[&0].iter().map(|i| i.as_str()).collect();
        assert_eq!(order, ["d", "x", "b", "y"]);
    }
}
