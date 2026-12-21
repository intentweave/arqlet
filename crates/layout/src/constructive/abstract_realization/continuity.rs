//! Global longitudinal reservations with bounded lanes and a fixed, deterministic order.
//! No offsets are probed and no path is searched. Capacity failures are order-specific.
use super::*;
use arqlet_model::StableSort;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub reservations: usize,
    pub overlapping_pairs: usize,
    pub constraints: usize,
    pub cross_area_constraints: usize,
    pub shifted: usize,
    pub rejected_edges: usize,
    pub lanes: Vec<LaneReservation>,
    pub separation_constraints: Vec<(usize, usize)>,
    pub capacity_witnesses: Vec<CapacityWitness>,
}

/// Propagated longest path when an edge exceeds its selected-order domain.
/// Edge removals may already have relaxed part of this historical path;
/// it certifies the traced bounds, not graph infeasibility or an active minimum.
#[derive(Clone, Debug, PartialEq)]
pub struct CapacityWitness {
    pub edge: String,
    pub junction: usize,
    pub chain: Vec<usize>,
    pub lower: f64,
    pub upper: f64,
    pub required: f64,
    pub deficit: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LaneReservation {
    pub edge: String,
    pub junction: usize,
    pub area: String,
    pub main: (f64, f64),
    pub bounds: (f64, f64),
    pub preferred: f64,
    /// None means this entire edge was rejected by the selected lane order.
    pub coordinate: Option<f64>,
}

struct Reservation {
    edge: String,
    /// The rank of `edge` among the plan's edge names (sorted): equal for equal names, ordered as the names.
    erank: u32,
    junction: usize,
    area: String,
    main: (f64, f64),
    bounds: (f64, f64),
    preferred: f64,
    vertical: bool,
}

/// Minimal feasible values for the selected order. A failed edge is explicitly
/// removed, including its earlier reservations; there is no retry/reordering.
fn solve(
    reservations: &[Reservation],
    predecessors: &[Vec<usize>],
    track: f64,
) -> (Vec<f64>, BTreeMap<String, Failure>, Vec<CapacityWitness>) {
    let mut values = vec![0.; reservations.len()];
    let mut failed = BTreeMap::new();
    let mut witnesses = Vec::new();
    let mut cause = vec![None; reservations.len()];
    // Whether an edge has failed, by the rank of its name (`erank`): the checks below ask once per predecessor.
    let mut dead = vec![
        false;
        reservations
            .iter()
            .map(|r| r.erank as usize + 1)
            .max()
            .unwrap_or(0)
    ];
    for (i, r) in reservations.iter().enumerate() {
        if dead[r.erank as usize] {
            continue;
        }
        let mut value = r.bounds.0;
        for &j in &predecessors[i] {
            if !dead[reservations[j].erank as usize] && values[j] + track > value {
                value = values[j] + track;
                cause[i] = Some(j);
            }
        }
        if !value.is_finite() || value > r.bounds.1 + EPS {
            let mut chain = vec![i];
            let mut at = i;
            while let Some(previous) = cause[at] {
                chain.push(previous);
                at = previous;
            }
            chain.reverse();
            let lower = reservations[at].bounds.0;
            let required = chain.len().saturating_sub(1) as f64 * track;
            witnesses.push(CapacityWitness {
                edge: r.edge.clone(),
                junction: r.junction,
                chain,
                lower,
                upper: r.bounds.1,
                required,
                deficit: value - r.bounds.1,
            });
            dead[r.erank as usize] = true;
            failed.insert(
                r.edge.clone(),
                Failure::LongitudinalCapacity {
                    junction: r.junction,
                    required: value - r.bounds.0,
                    available: r.bounds.1 - r.bounds.0,
                },
            );
        } else {
            values[i] = value.min(r.bounds.1);
        }
    }
    // Removing a failed edge can only relax these constraints. Propagate upper
    // bounds backwards, then choose the nearest preferred value in fixed order.
    let mut upper: Vec<_> = reservations.iter().map(|r| r.bounds.1).collect();
    for i in (0..reservations.len()).rev() {
        if dead[reservations[i].erank as usize] {
            continue;
        }
        for &j in &predecessors[i] {
            if !dead[reservations[j].erank as usize] {
                upper[j] = upper[j].min(upper[i] - track);
            }
        }
    }
    for (i, r) in reservations.iter().enumerate() {
        if dead[r.erank as usize] {
            continue;
        }
        let lower = predecessors[i]
            .iter()
            .filter(|&&j| !dead[reservations[j].erank as usize])
            .fold(r.bounds.0, |v, &j| v.max(values[j] + track));
        values[i] = r.preferred.min(upper[i]).max(lower).min(r.bounds.1);
    }
    (values, failed, witnesses)
}

/// The predecessors of each reservation: the pairs of the sweep (reservations ordered by the start of their interval
/// in the flow) that overlap in the flow, run in one direction, are of different edges and are not separated in their
/// lane bounds by a track. Counts the pairs, the constraints and those across areas in `summary`.
fn constraints(
    reservations: &[Reservation],
    sweep: &[usize],
    track: f64,
    summary: &mut Summary,
) -> Vec<Vec<usize>> {
    debug_assert!(
        reservations
            .iter()
            .all(|r| [r.main.0, r.main.1, r.bounds.0, r.bounds.1]
                .iter()
                .all(|v| v.is_finite())),
        "indexed intervals and bounds are finite"
    );
    let mut predecessors = vec![Vec::new(); reservations.len()];
    // The pairs of the active set that keep a constraint come from an index over the lane bounds of the reservations
    // (one per direction of flow), not from a scan of the whole set: most pairs overlap in the flow and are separated
    // in their bounds. The pairs are counted without a visit, and a pair's order is that of the scan (sweep position).
    let edge_of: Vec<usize> = reservations.iter().map(|r| r.erank as usize).collect();
    let edge_count = edge_of.iter().max().map_or(0, |m| m + 1);
    let mut position = vec![0usize; reservations.len()];
    for (at, &i) in sweep.iter().enumerate() {
        position[i] = at;
    }
    // By direction: the reservations ordered by their lower bound, their slot in that order and an index of the upper
    // bounds of those in the active set.
    let mut ordered: [Vec<usize>; 2] = [Vec::new(), Vec::new()];
    for i in 0..reservations.len() {
        ordered[usize::from(reservations[i].vertical)].push(i);
    }
    let mut slot = vec![0usize; reservations.len()];
    for list in &mut ordered {
        list.stable_sort_by(|&a, &b| {
            reservations[a]
                .bounds
                .0
                .total_cmp(&reservations[b].bounds.0)
                .then(a.cmp(&b))
        });
        for (at, &i) in list.iter().enumerate() {
            slot[i] = at;
        }
    }
    let mut upper_index = [
        active::MaxTree::new(ordered[0].len()),
        active::MaxTree::new(ordered[1].len()),
    ];
    let mut in_direction = [0usize; 2];
    let mut per_edge = vec![[0usize; 2]; edge_count];
    let mut expiry = active::Expiry::default();
    let mut found = Vec::new();
    for &i in sweep {
        let a = &reservations[i];
        while let Some(j) = expiry.pop_through(a.main.0 + EPS) {
            let direction = usize::from(reservations[j].vertical);
            upper_index[direction].set(slot[j], f64::NEG_INFINITY);
            in_direction[direction] -= 1;
            per_edge[edge_of[j]][direction] -= 1;
        }
        if a.main.1 - a.main.0 <= EPS {
            continue;
        }
        let direction = usize::from(a.vertical);
        summary.overlapping_pairs += in_direction[direction] - per_edge[edge_of[i]][direction];
        // The pair keeps a constraint unless one lane domain lies a track beyond the other.
        let reach = a.bounds.1 + track - EPS;
        let end = ordered[direction].partition_point(|&j| reservations[j].bounds.0 < reach);
        found.clear();
        upper_index[direction].collect(
            0,
            end,
            &|upper| a.bounds.0 < upper + track - EPS,
            &mut found,
        );
        let mut matches: Vec<usize> = found.iter().map(|&s| ordered[direction][s]).collect();
        matches.stable_sort_by_key(|&j| position[j]);
        for j in matches {
            let b = &reservations[j];
            if edge_of[i] == edge_of[j] {
                continue;
            }
            let (from, to) = if i < j { (i, j) } else { (j, i) };
            predecessors[to].push(from);
            summary.constraints += 1;
            summary.cross_area_constraints += usize::from(a.area != b.area);
        }
        upper_index[direction].set(slot[i], a.bounds.1);
        in_direction[direction] += 1;
        per_edge[edge_of[i]][direction] += 1;
        expiry.insert(a.main.1, i);
    }
    predecessors
}

pub(super) fn assign(
    plan: &Plan,
    geometry: &coordination::Context<'_, '_>,
    trials: &mut BTreeMap<String, Trial>,
    spacing: Spacing,
    channels: &mut Vec<Channel>,
    supplied_bends: Option<&super::joint::Bends>,
) -> Result<Summary, String> {
    // A channel per area and rank instead of a scan of all channels per section; the first of a pair wins, as in a scan.
    let mut channel_of = BTreeMap::<String, BTreeMap<usize, usize>>::new();
    for (i, c) in channels.iter().enumerate() {
        channel_of
            .entry(c.area.clone())
            .or_default()
            .entry(c.rank)
            .or_insert(i);
    }
    // The coordinate of every section's bend, by edge (as `plan.edges` has it) and section. Sections of one edge that share
    // an area and a channel get one value, as the value depends on the edge, the area and the channel only.
    let mut bends: Vec<Vec<f64>> = vec![Vec::new(); plan.edges.len()];
    let mut assigned = super::joint::Assigned::new();
    for (e, edge) in plan.edges.iter().enumerate() {
        if !trials.get(&edge.edge).is_some_and(|t| t.failure.is_none()) {
            continue;
        }
        bends[e].reserve_exact(edge.sections.len());
        for s in &edge.sections {
            if let Some(supplied) = supplied_bends {
                let at = super::joint::bend_at(supplied, &edge.edge, &s.area, s.channel)
                    .ok_or_else(|| {
                        format!(
                            "Missing joint bend for {:?}",
                            (edge.edge.clone(), s.area.clone(), s.channel)
                        )
                    })?;
                bends[e].push(at);
                continue;
            }
            let existing = channel_of
                .get(&s.area)
                .and_then(|ranks| ranks.get(&s.channel))
                .map(|&i| &channels[i]);
            let coordinate = existing.and_then(|c| {
                super::joint::assigned_in(&mut assigned, c, &edge.edge)
                    .or_else(|| c.assignments.first().map(|a| a.2))
            });
            let at = match coordinate {
                Some(at) => at,
                None => {
                    let (far, near) = geometry
                        .main_span(&s.area, s.channel)
                        .map_err(|f| format!("Longitudinal bend geometry: {f:?}"))?;
                    far / 2. + near / 2.
                }
            };
            bends[e].push(at);
        }
    }
    let mut reservations = Vec::new();
    // The edges' names in order: an edge's rank in them stands for the name in the comparisons below.
    let mut names: Vec<&str> = plan.edges.iter().map(|e| e.edge.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    for (e, edge) in plan.edges.iter().enumerate() {
        let Some(trial) = trials.get_mut(&edge.edge) else {
            continue;
        };
        if trial.failure.is_some() {
            continue;
        }
        let erank = names
            .binary_search(&edge.edge.as_str())
            .expect("the edge is one of the plan's") as u32;
        let tracks = &bends[e];
        debug_assert_eq!(tracks.len(), edge.sections.len());
        let start = reservations.len();
        for i in 0..trial.lanes.len() {
            let main = (
                if i == 0 {
                    trial.prepared.from.0
                } else {
                    tracks[i - 1]
                },
                if i == tracks.len() {
                    trial.prepared.to.0
                } else {
                    tracks[i]
                },
            );
            let (area, bounds) = geometry
                .domain(edge, trial, i)
                .map_err(|f| format!("Longitudinal reservations: {f:?}"))?;
            if ![main.0, main.1, bounds.0, bounds.1]
                .iter()
                .all(|v| v.is_finite())
            {
                return Err(format!(
                    "Nonfinite longitudinal reservation for {}",
                    edge.edge
                ));
            }
            if main.0 > main.1 + EPS {
                trial.failure = Some(Failure::NonMonotone);
                break;
            }
            reservations.push(Reservation {
                edge: edge.edge.clone(),
                erank,
                junction: i,
                area,
                main,
                bounds,
                preferred: trial.lanes[i],
                vertical: trial.prepared.vertical,
            });
        }
        if trial.failure.is_some() {
            reservations.truncate(start);
        }
    }
    // This total order makes the difference-constraint graph acyclic. Equal
    // nominal lanes use logical edge identity, never scheduling or map insertion.
    reservations.stable_sort_by(|a, b| {
        a.preferred
            .total_cmp(&b.preferred)
            .then(a.erank.cmp(&b.erank))
            .then(a.junction.cmp(&b.junction))
    });
    let mut summary = Summary {
        reservations: reservations.len(),
        ..Summary::default()
    };
    let mut sweep: Vec<_> = (0..reservations.len()).collect();
    sweep.stable_sort_by(|&a, &b| {
        reservations[a]
            .main
            .0
            .total_cmp(&reservations[b].main.0)
            .then(a.cmp(&b))
    });
    let predecessors = constraints(&reservations, &sweep, spacing.track, &mut summary);
    let (values, failed, witnesses) = solve(&reservations, &predecessors, spacing.track);
    if failed.values().any(
        |f| matches!(f, Failure::LongitudinalCapacity { required, .. } if !required.is_finite()),
    ) {
        return Err("Nonfinite longitudinal capacity requirement".into());
    }
    summary.rejected_edges = failed.len();
    if witnesses.iter().any(|w| {
        ![w.lower, w.upper, w.required, w.deficit]
            .iter()
            .all(|v| v.is_finite())
    }) {
        return Err("Nonfinite longitudinal capacity witness".into());
    }
    summary.capacity_witnesses = witnesses;
    // One lane per reservation: the room for all of them at once instead of growing by doubling (a large view holds
    // several of these summaries at a time).
    summary.lanes.reserve_exact(reservations.len());
    for (i, r) in reservations.iter().enumerate() {
        summary.lanes.push(LaneReservation {
            edge: r.edge.clone(),
            junction: r.junction,
            area: r.area.clone(),
            main: r.main,
            bounds: r.bounds,
            preferred: r.preferred,
            coordinate: (!failed.contains_key(&r.edge)).then_some(values[i]),
        });
        summary
            .separation_constraints
            .extend(predecessors[i].iter().map(|&j| (j, i)));
        if !failed.contains_key(&r.edge) {
            summary.shifted += usize::from((values[i] - r.preferred).abs() > EPS);
            trials.get_mut(&r.edge).unwrap().lanes[r.junction] = values[i];
        }
    }
    for (edge, failure) in failed {
        trials.get_mut(&edge).unwrap().failure = Some(failure);
    }
    let mut present = HashMap::<usize, std::collections::HashSet<u32>>::new();
    // Keep every existing bend coordinate fixed. Newly non-straight sections use
    // a reserved channel track, or its centre if that channel was entirely straight.
    for (e, edge) in plan.edges.iter().enumerate() {
        let Some(trial) = trials.get_mut(&edge.edge) else {
            continue;
        };
        if trial.failure.is_some() {
            continue;
        }
        let erank = names
            .binary_search(&edge.edge.as_str())
            .expect("the edge is one of the plan's") as u32;
        for (i, s) in edge.sections.iter().enumerate() {
            if (trial.lanes[i] - trial.lanes[i + 1]).abs() <= EPS {
                continue;
            }
            let at = bends[e][i];
            let index = if let Some(&index) = channel_of
                .get(&s.area)
                .and_then(|ranks| ranks.get(&s.channel))
            {
                index
            } else {
                let (far, near) = geometry
                    .main_span(&s.area, s.channel)
                    .map_err(|f| format!("Longitudinal channel geometry: {f:?}"))?;
                let required = 2. * spacing.margin;
                let available = near - far;
                let missing = (required - available).max(0.);
                if ![required, available, missing].iter().all(|v| v.is_finite()) {
                    return Err(format!(
                        "Nonfinite longitudinal channel space in {}:{}",
                        s.area, s.channel
                    ));
                }
                channels.push(Channel {
                    area: s.area.clone(),
                    rank: s.channel,
                    available,
                    required,
                    missing,
                    tracks: 1,
                    assignments: Vec::new(),
                });
                channel_of
                    .entry(s.area.clone())
                    .or_default()
                    .insert(s.channel, channels.len() - 1);
                channels.len() - 1
            };
            // The edges with an assignment in the channel, by the rank of their name (read from the channel when first asked).
            let known = present.entry(index).or_insert_with(|| {
                channels[index]
                    .assignments
                    .iter()
                    .filter_map(|a| names.binary_search(&a.0.as_str()).ok().map(|r| r as u32))
                    .collect()
            });
            let new = known.insert(erank);
            let c = &mut channels[index];
            if c.missing > EPS {
                trial.failure = Some(Failure::NarrowChannel {
                    area: s.area.clone(),
                    rank: s.channel,
                });
            }
            if new {
                let slot = c.assignments.first().map_or(0, |a| a.1);
                c.assignments.push((edge.edge.clone(), slot, at));
            }
        }
    }
    channels.stable_sort_by(|a, b| a.area.cmp(&b.area).then(a.rank.cmp(&b.rank)));
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reservation(edge: &str, preferred: f64, bounds: (f64, f64)) -> Reservation {
        Reservation {
            edge: edge.into(),
            // Small and distinct for the names of the tests (`solve` indexes by it).
            erank: edge.bytes().fold(0, |h, b| h * 37 + u32::from(b) % 37),
            junction: 1,
            area: "<root>".into(),
            main: (0., 100.),
            bounds,
            preferred,
            vertical: false,
        }
    }

    #[test]
    fn propagates_fixed_port_bounds_backwards_without_search_or_compression() {
        let reservations = [
            reservation("a", 9., (0., 10.)),
            reservation("b", 10., (10., 10.)),
        ];
        let (values, failures, witnesses) = solve(&reservations, &[vec![], vec![0]], 6.);
        assert!(failures.is_empty());
        assert!(witnesses.is_empty());
        assert_eq!(values, [4., 10.]);
        let impossible = [
            reservation("a", 5., (5., 5.)),
            reservation("b", 10., (10., 10.)),
        ];
        let (_, failures, witnesses) = solve(&impossible, &[vec![], vec![0]], 6.);
        assert_eq!(witnesses[0].chain, [0, 1]);
        assert_eq!(witnesses[0].deficit, 1.);
        assert!(matches!(
            failures["b"],
            Failure::LongitudinalCapacity { .. }
        ));
    }

    #[test]
    fn traces_a_transitive_deficit_even_when_every_adjacent_pair_fits() {
        let reservations = [
            reservation("a", 0., (0., 0.)),
            reservation("b", 3., (0., 6.)),
            reservation("c", 6., (6., 6.)),
        ];
        let (_, failed, witnesses) = solve(&reservations, &[vec![], vec![0], vec![1]], 6.);
        assert_eq!(failed.len(), 1);
        assert_eq!(
            witnesses,
            [CapacityWitness {
                edge: "c".into(),
                junction: 1,
                chain: vec![0, 1, 2],
                lower: 0.,
                upper: 6.,
                required: 12.,
                deficit: 6.,
            }]
        );
        for pair in reservations.windows(2) {
            assert!(pair[1].bounds.1 - pair[0].bounds.0 >= 6.);
        }
    }

    #[test]
    fn generated_ordered_systems_keep_all_feasible_edges_and_every_retained_constraint() {
        let mut state = 17_u64;
        let mut next = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            (state >> 32) as usize
        };
        for repeated_edges in [false, true] {
            for _ in 0..256 {
                let mut reservations = Vec::new();
                let mut predecessors = Vec::new();
                let mut minimal = Vec::<f64>::new();
                let mut feasible = true;
                for i in 0..12 {
                    let lo = (next() % 30) as f64;
                    let hi = lo + (next() % 20) as f64;
                    let previous: Vec<_> = (0..i).filter(|_| next() % 4 == 0).collect();
                    let need = previous.iter().fold(lo, |v, &j| v.max(minimal[j] + 2.));
                    feasible &= need <= hi;
                    minimal.push(need);
                    reservations.push(reservation(
                        &format!("e{}", if repeated_edges { i % 4 } else { i }),
                        lo + (hi - lo) / 2.,
                        (lo, hi),
                    ));
                    predecessors.push(previous);
                }
                let (values, failed, witnesses) = solve(&reservations, &predecessors, 2.);
                assert_eq!(witnesses.len(), failed.len());
                for w in witnesses {
                    assert!(w.deficit > EPS);
                    assert!((w.lower + w.required - w.upper - w.deficit).abs() < EPS);
                    for pair in w.chain.windows(2) {
                        assert!(predecessors[pair[1]].contains(&pair[0]));
                    }
                }
                if feasible {
                    assert!(failed.is_empty());
                } else if !repeated_edges {
                    assert!(!failed.is_empty());
                }
                for (i, r) in reservations.iter().enumerate() {
                    if failed.contains_key(&r.edge) {
                        continue;
                    }
                    assert!(values[i] >= r.bounds.0 - EPS && values[i] <= r.bounds.1 + EPS);
                    for &j in &predecessors[i] {
                        if !failed.contains_key(&reservations[j].edge) {
                            assert!(values[i] - values[j] >= 2. - EPS);
                        }
                    }
                }
            }
        }
    }

    /// The scan of every pair of the active set that the indexed sweep replaces.
    fn scanned(
        reservations: &[Reservation],
        sweep: &[usize],
        track: f64,
    ) -> (Vec<Vec<usize>>, Summary) {
        let mut summary = Summary::default();
        let mut predecessors = vec![Vec::new(); reservations.len()];
        let mut active: Vec<usize> = Vec::new();
        for &i in sweep {
            let a = &reservations[i];
            active.retain(|&j| reservations[j].main.1 > a.main.0 + EPS);
            if a.main.1 - a.main.0 <= EPS {
                continue;
            }
            for &j in &active {
                let b = &reservations[j];
                if a.edge == b.edge || a.vertical != b.vertical {
                    continue;
                }
                summary.overlapping_pairs += 1;
                if a.bounds.0 >= b.bounds.1 + track - EPS || b.bounds.0 >= a.bounds.1 + track - EPS
                {
                    continue;
                }
                let (from, to) = if i < j { (i, j) } else { (j, i) };
                predecessors[to].push(from);
                summary.constraints += 1;
                summary.cross_area_constraints += usize::from(a.area != b.area);
            }
            active.push(i);
        }
        (predecessors, summary)
    }

    #[test]
    fn the_indexed_sweep_gives_the_pairs_of_the_scan() {
        let mut state = 12345u64;
        let mut next = move |n: u64| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 33) % n
        };
        for round in 0..300 {
            let count = [0usize, 1, 2, 5, 30, 80][round % 6];
            let mut reservations = Vec::new();
            for _ in 0..count {
                // Coarse values: ties, zero-length and -0.0 intervals are common.
                let start = (next(10) as f64 - 2.) * 0.5 * if next(9) == 0 { -0.0 } else { 1. };
                let len = [0., 0., 0.25, 1., 3., 6.][next(6) as usize];
                let low = next(8) as f64 * 0.5;
                let high = low + [0., 0.5, 1., 2.][next(4) as usize];
                let mut r = reservation(&format!("e{}", next(12)), next(6) as f64, (low, high));
                r.junction = next(3) as usize;
                r.area = format!("a{}", next(3));
                r.main = (start, start + len);
                r.vertical = next(3) == 0;
                reservations.push(r);
            }
            let mut sweep: Vec<_> = (0..reservations.len()).collect();
            sweep.stable_sort_by(|&a, &b| {
                reservations[a]
                    .main
                    .0
                    .total_cmp(&reservations[b].main.0)
                    .then(a.cmp(&b))
            });
            for track in [0.5, 1.] {
                let (expected, scan) = scanned(&reservations, &sweep, track);
                let mut summary = Summary::default();
                let predecessors = constraints(&reservations, &sweep, track, &mut summary);
                assert_eq!(predecessors, expected, "round {round}");
                assert_eq!(summary.overlapping_pairs, scan.overlapping_pairs);
                assert_eq!(summary.constraints, scan.constraints);
                assert_eq!(summary.cross_area_constraints, scan.cross_area_constraints);
                // The values, failures and witnesses follow from the predecessors.
                assert_eq!(
                    format!("{:?}", solve(&reservations, &predecessors, track)),
                    format!("{:?}", solve(&reservations, &expected, track))
                );
            }
        }
    }
}
