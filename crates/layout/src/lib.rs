//! Deterministic prototype: nested layered placement and simple orthogonal routes.
//! Bounded ordering and routing heuristics with configurable endpoint ports.
use arqlet_model::math::PortableMath;
use arqlet_model::StableSort;
pub mod abstract_routing;
mod block_placement;
mod border_alignment;
pub mod border_contract;
mod box_grid;
mod bus;
mod bus_layout;
mod bus_line;
pub mod constructive;
mod engine_choice;
mod forces;
mod global;
pub mod hierarchy_order;
pub mod holding;
mod id;
mod labels;
mod lanes;
pub mod layered_plan;
mod local_toggle;
mod make_room;
pub use local_toggle::{
    append_in_place, append_work_check, in_place_options_apply, patch_in_place,
};
pub use make_room::{make_room, quality_items};

/// Test hook (hidden, provisional): fixes the total of the `localToggle` work budget for the completions on the calling
/// thread (`None` restores the formula). Not part of the API.
#[doc(hidden)]
pub fn set_local_toggle_budget_total(total: Option<u64>) {
    local_toggle::set_total_override(total);
}
mod ports;
mod range_tree;
pub mod ranking;
pub mod separate;
pub mod simulation;
pub mod structure;
mod styles;
use arqlet_model::*;
pub mod communities;
mod directed;
mod mirror;
mod organic;
pub mod overview;
mod pinned;
mod placement_geometry;
mod placement_order;
mod placement_region;
mod placement_structure;
mod port_align;
mod port_corner;
mod port_order;
mod port_spread;
mod region_ports;
mod repair;
mod spatial;
mod track_separate;
mod track_uncross;
mod tree;
mod vpsc;
use arqlet_routing::channel::Selection;
/// The channel router's search work, as reported by the layout functions that route.
pub use arqlet_routing::channel::{AbstractCompletionTimes, ConstructionCounters, SearchCounters};
use std::collections::{BTreeMap, BTreeSet};

// Wall-clock reads are available only in the native benchmark build; the default core and WASM builds stay clock-free.
#[cfg(all(feature = "benchmark-timings", not(target_arch = "wasm32")))]
pub(crate) fn stage_timer_start() -> std::time::Instant {
    std::time::Instant::now()
}

// Otherwise the clock a host installed (`arqlet_model::clock`), if any; the times are only reported.
#[cfg(not(all(feature = "benchmark-timings", not(target_arch = "wasm32"))))]
pub(crate) fn stage_timer_start() -> Option<f64> {
    arqlet_model::clock::now()
}

#[cfg(all(feature = "benchmark-timings", not(target_arch = "wasm32")))]
pub(crate) fn elapsed_nanos(start: std::time::Instant) -> u64 {
    u64::try_from(start.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

#[cfg(not(all(feature = "benchmark-timings", not(target_arch = "wasm32"))))]
pub(crate) fn elapsed_nanos(start: Option<f64>) -> u64 {
    match (start, arqlet_model::clock::now()) {
        (Some(start), Some(now)) if now > start => ((now - start) * 1e6) as u64,
        _ => 0,
    }
}

/// Provisional (phase timings, #880): runs `f` and adds its time to the `buses` phase. For the steps that turn bus lines into
/// nodes and back, find their roots and draw them, which run around the layout's own stage timers. Only reported.
fn count_buses<T>(f: impl FnOnce() -> T) -> T {
    let started = stage_timer_start();
    let result = f();
    arqlet_model::clock::add(arqlet_model::clock::Phases {
        buses: elapsed_nanos(started) as f64 / 1e6,
        ..Default::default()
    });
    result
}

/// Provisional (phase timings, #880): adds the time since `started` to the `finishing` phase (the labels and diagnostics, the
/// bundles, ports and boundary crossings of the finished routes). Only reported.
pub(crate) fn count_finishing(started: StageTimer) {
    arqlet_model::clock::add(arqlet_model::clock::Phases {
        finishing: elapsed_nanos(started) as f64 / 1e6,
        ..Default::default()
    });
}

#[cfg(all(feature = "benchmark-timings", not(target_arch = "wasm32")))]
pub(crate) type StageTimer = std::time::Instant;
#[cfg(not(all(feature = "benchmark-timings", not(target_arch = "wasm32"))))]
pub(crate) type StageTimer = Option<f64>;

/// Provisional (phase timings, #880): a layout that was made and not kept (the other candidate, the first of two attempts):
/// its time, in the `abandoned` phase, since its stage times are not kept with it.
fn count_abandoned(nanos: u64) {
    arqlet_model::clock::add(arqlet_model::clock::Phases {
        abandoned: nanos as f64 / 1e6,
        ..Default::default()
    });
}

/// Provisional (phase timings, #880): adds the time since `started` to the `edgeStyles` phase.
fn count_edge_styles(started: StageTimer) {
    arqlet_model::clock::add(arqlet_model::clock::Phases {
        edge_styles: elapsed_nanos(started) as f64 / 1e6,
        ..Default::default()
    });
}

/// Why a candidate construction ended without a snapshot: the stop signal fired, or the construction failed.
#[derive(Debug)]
enum Abort {
    Stopped,
    Failed(String),
    /// Provisional (`sharedTracks`, #152): shared tracks made the lane orders cyclic for many edges. The layout is computed
    /// again without them in `compute_counted`; nothing on the way catches this, so nothing is completed twice.
    SharedTracksCyclic,
}

/// The start of the error a `localToggle` layout declines with (ADR 0037); the runtime lays the view out as before.
pub const LOCAL_TOGGLE_DECLINED: &str = "Local toggle declined: ";

/// Provisional (#481): the start of the error a layout stops with at the second detail gate (`levelOfDetail.detailSecondGate:
/// simplify`), before the plan and the channel growth: `"detail second gate: X crossings, B boxes"`. The runtime prepares the view
/// again with a tighter target; `parse_second_gate_over` reads the counts back.
pub const SECOND_GATE_OVER: &str = "detail second gate: ";

/// Provisional (#481): the crossings and boxes of a `SECOND_GATE_OVER` error.
pub fn parse_second_gate_over(error: &str) -> Option<(u64, u64)> {
    let rest = error.strip_prefix(SECOND_GATE_OVER)?;
    let (crossings, rest) = rest.split_once(" crossings, ")?;
    let boxes = rest.strip_suffix(" boxes")?;
    Some((crossings.parse().ok()?, boxes.parse().ok()?))
}

/// Provisional (#481): what the second gate asks of a layout: the action, the tier and the target in microseconds, for a fresh
/// layout (no earlier drawing) of options that name the gate and a tier.
fn second_gate_request(
    options: &LayoutOptions,
) -> Option<(
    arqlet_model::detail::SecondGate,
    arqlet_model::detail::DetailTier,
    u64,
)> {
    let level = options.level_of_detail.as_ref()?;
    let gate = level.detail_second_gate?;
    let tier = level.detail?;
    let target_ms = level
        .detail_target_ms
        .unwrap_or(arqlet_model::detail::DEFAULT_TARGET_MS)
        .max(1);
    Some((gate, tier, target_ms.saturating_mul(1000)))
}

/// The boxes of a view: its leaves and collapsed containers (a node nothing is inside).
fn view_boxes(graph: &Graph) -> u64 {
    let parents: BTreeSet<&str> = graph
        .nodes
        .iter()
        .filter_map(|n| n.parent_id.as_deref())
        .collect();
    graph
        .nodes
        .iter()
        .filter(|n| !parents.contains(n.id.as_str()))
        .count() as u64
}

/// The error text `SharedTracksCyclic` travels as where errors are strings, recognised by `compute_counted`.
const SHARED_TRACKS_CYCLIC: &str = "internal: shared tracks made lane orders cyclic";

impl From<String> for Abort {
    fn from(message: String) -> Self {
        Abort::Failed(message)
    }
}

impl From<&str> for Abort {
    fn from(message: &str) -> Self {
        Abort::Failed(message.into())
    }
}

impl From<arqlet_routing::channel::Stopped> for Abort {
    fn from(_: arqlet_routing::channel::Stopped) -> Self {
        Abort::Stopped
    }
}

/// One candidate construction: the stop signal it checks and the channel-router work it accumulates.
struct Run<'a> {
    stop: &'a dyn Fn() -> bool,
    search: arqlet_routing::channel::SearchCounters,
    /// Experimental (`layeredConstruction`): the derived layout graphs of the layered areas the placement arranged.
    plans: layered_plan::LayeredPlans,
    /// Experimental: the stored plans of the drawing a pass without an earlier snapshot refines (see `candidate_from`).
    earlier: BTreeMap<String, arqlet_model::StoredAreaPlan>,
    /// Experimental (consistent layered pipeline): the channels the last construction found too narrow for their tracks
    /// (`constructive::Construction::narrow_channels`).
    narrow: Vec<(String, usize, f64)>,
    capacity_seeds: Vec<CapacitySeed>,
    /// `pinsInSinglePass`: what the pins of the view being computed ask of their areas (`pinned`).
    pins: std::rc::Rc<pinned::Places>,
    /// Provisional (consistent layered pipeline): the preparation of the last track count, which found no channel too
    /// narrow, so that the routing of the same drawing starts from it. The next `route_all` takes it, whichever engine it
    /// uses; the construction checks that boxes and ports are those it was computed on.
    prepared: Option<constructive::Preparation>,
    /// Provisional (`separateContainers`): stop after the hierarchical sweep with the plans of that order (`ordered_plans`).
    plans_only: bool,
    #[cfg(test)]
    disable_phase_reuse: bool,
    #[cfg(test)]
    disable_coordinate_reuse: bool,
    #[cfg(test)]
    disable_structure_reuse: bool,
    #[cfg(test)]
    disable_region_reuse: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct CapacitySeed {
    pub(crate) area: String,
    pub(crate) rank: usize,
    pub(crate) physical_tracks: usize,
    pub(crate) seeded_width: f64,
    pub(crate) initial_available: f64,
}

/// Pass-local graph lookups in stable ID order. The canonical graph retains its input order.
struct GraphIndex<'a> {
    nodes: Vec<&'a Node>,
    by_id: BTreeMap<&'a str, usize>,
    parents: Vec<Option<usize>>,
    roots: Vec<usize>,
    children: Vec<Vec<usize>>,
    adjacency: Vec<Vec<usize>>,
    edge_by_id: BTreeMap<&'a str, usize>,
    excluded: Vec<Vec<usize>>,
    /// The indices of every edge's source and target, in the graph's edge order (`None` for an unknown or missing end).
    edge_ends: Vec<(Option<usize>, Option<usize>)>,
    /// The number of self-loops (edges from a node to itself) by node id; ids without one are absent.
    self_loops: BTreeMap<&'a str, usize>,
    /// The nodes in depth-first order (children in index order): the subtree of a node is the range `order_pos[n]..order_end[n]`.
    order: Vec<usize>,
    order_pos: Vec<usize>,
    order_end: Vec<usize>,
    /// The indices of the edges that have the node as an end, ascending (a self-loop once).
    incident: Vec<Vec<usize>>,
}

impl<'a> GraphIndex<'a> {
    fn new(graph: &'a Graph) -> Self {
        let mut nodes: Vec<_> = graph.nodes.iter().collect();
        nodes.stable_sort_by(|a, b| a.id.cmp(&b.id));
        let by_id: BTreeMap<&str, usize> = nodes
            .iter()
            .enumerate()
            .map(|(i, node)| (node.id.as_str(), i))
            .collect();
        let parents: Vec<Option<usize>> = nodes
            .iter()
            .map(|node| {
                node.parent_id
                    .as_deref()
                    .and_then(|parent| by_id.get(parent).copied())
            })
            .collect();
        let mut roots = Vec::new();
        let mut children = vec![Vec::new(); nodes.len()];
        for (child, parent) in parents.iter().enumerate() {
            if let Some(parent) = parent {
                children[*parent].push(child);
            } else {
                roots.push(child);
            }
        }
        let mut adjacency = vec![Vec::new(); nodes.len()];
        let mut edge_by_id = BTreeMap::new();
        let mut self_loops: BTreeMap<&str, usize> = BTreeMap::new();
        let mut excluded = Vec::with_capacity(graph.edges.len());
        let edge_ends: Vec<(Option<usize>, Option<usize>)> = graph
            .edges
            .iter()
            .map(|edge| {
                (
                    by_id.get(edge.source.as_str()).copied(),
                    edge.target.as_deref().and_then(|t| by_id.get(t).copied()),
                )
            })
            .collect();
        for (edge_index, edge) in graph.edges.iter().enumerate() {
            edge_by_id.insert(edge.id.as_str(), edge_index);
            if edge.target.as_deref() == Some(edge.source.as_str()) {
                *self_loops.entry(edge.source.as_str()).or_default() += 1;
            }
            if let Some(target) = edge.target.as_deref() {
                adjacency[by_id[edge.source.as_str()]].push(by_id[target]);
            }
            let mut ids = BTreeSet::new();
            for endpoint in [Some(edge.source.as_str()), edge.target.as_deref()] {
                let mut current = endpoint.and_then(|id| by_id.get(id).copied());
                while let Some(node) = current {
                    ids.insert(node);
                    current = parents[node];
                }
            }
            excluded.push(ids.into_iter().collect());
        }
        for targets in &mut adjacency {
            targets.sort_unstable();
            targets.dedup();
        }
        let mut incident: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
        for (edge_index, (a, b)) in edge_ends.iter().enumerate() {
            if let Some(a) = a {
                incident[*a].push(edge_index);
            }
            if let Some(b) = b {
                if *a != Some(*b) {
                    incident[*b].push(edge_index);
                }
            }
        }
        // Depth-first order over the parent forest; the end of a node's range is set when its last descendant is left.
        let mut order = Vec::with_capacity(nodes.len());
        let mut order_pos = vec![0usize; nodes.len()];
        let mut order_end = vec![0usize; nodes.len()];
        let mut stack: Vec<(usize, usize)> = Vec::new();
        for &root in &roots {
            stack.push((root, 0));
            order_pos[root] = order.len();
            order.push(root);
            while let Some((node, next)) = stack.pop() {
                if let Some(&child) = children[node].get(next) {
                    stack.push((node, next + 1));
                    order_pos[child] = order.len();
                    order.push(child);
                    stack.push((child, 0));
                } else {
                    order_end[node] = order.len();
                }
            }
        }
        Self {
            nodes,
            by_id,
            parents,
            roots,
            children,
            adjacency,
            edge_by_id,
            excluded,
            edge_ends,
            self_loops,
            order,
            order_pos,
            order_end,
            incident,
        }
    }

    /// The indices of the edges with an end in the subtree of `area` (the area itself included), ascending; every edge for
    /// the root. Any edge left out has no end inside the area, so its ends have no owner among the area's children.
    fn edges_touching(&self, area: Option<&str>) -> Vec<usize> {
        let node = area.and_then(|id| self.index_of(id));
        let Some(node) = node else {
            return (0..self.edge_ends.len()).collect();
        };
        let mut edges: Vec<usize> = self.order[self.order_pos[node]..self.order_end[node]]
            .iter()
            .flat_map(|&n| self.incident[n].iter().copied())
            .collect();
        edges.sort_unstable();
        edges.dedup();
        edges
    }

    fn index_of(&self, id: &str) -> Option<usize> {
        self.by_id.get(id).copied()
    }

    fn node(&self, id: &str) -> Option<&'a Node> {
        self.index_of(id).map(|i| self.nodes[i])
    }

    fn children_of(&self, parent: Option<&str>) -> &[usize] {
        match parent {
            Some(id) => self
                .index_of(id)
                .map_or(&[], |index| self.children[index].as_slice()),
            None => &self.roots,
        }
    }

    fn excluded_for_edge(&self, edge_id: &str) -> Option<&[usize]> {
        self.edge_by_id
            .get(edge_id)
            .and_then(|index| self.excluded.get(*index))
            .map(Vec::as_slice)
    }
}

impl<'a> Run<'a> {
    fn new(stop: &'a dyn Fn() -> bool) -> Self {
        Run {
            stop,
            search: Default::default(),
            plans: Default::default(),
            earlier: Default::default(),
            narrow: Vec::new(),
            capacity_seeds: Vec::new(),
            pins: Default::default(),
            prepared: None,
            plans_only: false,
            #[cfg(test)]
            disable_phase_reuse: false,
            #[cfg(test)]
            disable_coordinate_reuse: false,
            #[cfg(test)]
            disable_structure_reuse: false,
            #[cfg(test)]
            disable_region_reuse: false,
        }
    }
}

/// The result of a construction started without a stop signal, which therefore cannot report `Stopped`.
fn uninterrupted<T>(result: Result<T, Abort>) -> Result<T, String> {
    match result {
        Ok(snapshot) => Ok(snapshot),
        Err(Abort::Failed(message)) => Err(message),
        Err(Abort::Stopped) => Err(UNINTERRUPTED.into()),
        Err(Abort::SharedTracksCyclic) => Err(SHARED_TRACKS_CYCLIC.into()),
    }
}

/// Rows belong to leaf nodes of the graph; their IDs are unique within a node, and their sizes are finite and positive
/// (ADR 0011). Anything else is refused by name. Rows of a node the graph handed to the layout lacks are left alone.
fn check_rows(graph: &Graph, options: &LayoutOptions) -> Result<(), String> {
    for (node, rows) in &options.node_rows {
        if !graph.nodes.iter().any(|n| &n.id == node) {
            // A node the view does not show (collapsed, cut, filtered) keeps its rows for when it is shown (#926, #904); the
            // runtime refuses ids that the graph does not have (`hidden_rows`).
            continue;
        }
        // Provisional (#1161): a container's rows are drawn under its title, and its children start below them.
        let mut seen = BTreeSet::new();
        for row in rows {
            if row.id.is_empty() || !seen.insert(row.id.as_str()) {
                return Err(format!(
                    "Row IDs of {node} must be non-empty and unique: {}",
                    row.id
                ));
            }
            if ![row.width, row.height]
                .iter()
                .all(|v| v.is_finite() && *v > 0.)
            {
                return Err(format!(
                    "Row {} of {node} needs a finite positive width and height",
                    row.id
                ));
            }
        }
    }
    check_folded_compartments(options)?;
    // A row port names a row its node has, and sits on the left or right side (ADR 0011).
    for port in &graph.ports {
        let Some(row) = &port.row else {
            continue;
        };
        let rows = options
            .node_rows
            .get(&port.node_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        if !rows.iter().any(|r| &r.id == row) {
            return Err(format!(
                "Port {} binds to row {row}, which {} does not have",
                port.id, port.node_id
            ));
        }
        if !matches!(port.side, PortSide::Left | PortSide::Right) {
            return Err(format!(
                "Port {} binds to row {row}: a row port sits on the left or right side",
                port.id
            ));
        }
    }
    Ok(())
}

/// Provisional (#1150): a folded compartment is one that its node's rows have.
pub fn check_folded_compartments(options: &LayoutOptions) -> Result<(), String> {
    for (node, folded) in &options.folded_compartments {
        for name in folded {
            let known = options.node_rows.get(node).is_some_and(|rows| {
                rows.iter()
                    .any(|r| r.compartment.as_deref() == Some(name.as_str()))
            });
            if !known {
                return Err(format!("Unknown compartment {name} of node {node}"));
            }
        }
    }
    Ok(())
}

pub fn compute(
    graph: &Graph,
    previous: Option<&Snapshot>,
    dirty: &BTreeSet<String>,
    options: &LayoutOptions,
) -> Result<Snapshot, String> {
    compute_counted(graph, previous, dirty, options).map(|(snapshot, _)| snapshot)
}

/// Provisional (#150): `compute` for a drawing that is compared with another one, as a candidate of a refinement or a
/// composition is. Such a layout leaves out none of its steps: the routes that `compute` may leave unrouted a second time,
/// because nothing draws or reads them, are routed like all others, so the comparison sees complete layouts.
pub fn compute_compared(
    graph: &Graph,
    previous: Option<&Snapshot>,
    dirty: &BTreeSet<String>,
    options: &LayoutOptions,
) -> Result<Snapshot, String> {
    compute_counted_for(graph, previous, dirty, options, true).map(|(snapshot, _)| snapshot)
}

/// `compute` that also returns the stage work of the first layout (placement, routing, and so on), so that a caller can
/// report where the time of an import goes. The snapshot is the same as `compute` returns.
/// Provisional (`LayoutOptions::shared_tracks`): the diagnostic of a layout computed without shared tracks because they
/// made the lane orders cyclic for many edges.
pub const SHARED_TRACKS_FALLBACK: &str =
    "sharedTracks: shared tracks made the lane orders of many edges cyclic; laid out without them";

pub fn compute_counted(
    graph: &Graph,
    previous: Option<&Snapshot>,
    dirty: &BTreeSet<String>,
    options: &LayoutOptions,
) -> Result<(Snapshot, SearchCounters), String> {
    compute_counted_for(graph, previous, dirty, options, false)
}

/// `compute_counted`; `compared` says that the drawing is compared with another one (`compute_compared`).
fn compute_counted_for(
    graph: &Graph,
    previous: Option<&Snapshot>,
    dirty: &BTreeSet<String>,
    options: &LayoutOptions,
    compared: bool,
) -> Result<(Snapshot, SearchCounters), String> {
    compute_finished(options, |options| {
        compute_counted_unclocked(graph, previous, dirty, options, compared)
    })
}

/// One layout of a graph that is already the one the layout sees, as `region_ports` composes it from two: without the
/// steps that turn a view into that graph (held groups, hub references, bus lines). Those ran once on the way in, and
/// the caller gives their results back. Run again, they took the bus nodes out of the graph a second time (#204), and
/// took the edges of a region's box for those of a hub. The two drawings are compared, so no step is left out.
fn compute_counted_composed(
    graph: &Graph,
    previous: Option<&Snapshot>,
    dirty: &BTreeSet<String>,
    options: &LayoutOptions,
) -> Result<(Snapshot, SearchCounters), String> {
    compute_finished(options, |options| {
        compute_counted_forced(graph, previous, dirty, options, false)
    })
}

/// A layout by `lay` with what every complete layout adds: the second run without shared tracks, and the timings.
fn compute_finished(
    options: &LayoutOptions,
    lay: impl Fn(&LayoutOptions) -> Result<(Snapshot, SearchCounters), String>,
) -> Result<(Snapshot, SearchCounters), String> {
    let started = stage_timer_start();
    // Provisional (#843): the places of a focus set are pins for this layout only; the snapshot keeps the host's `pins`.
    if !options.focus_places.is_empty() {
        let mut pinned = options.clone();
        for (id, at) in &options.focus_places {
            pinned.pins.entry(id.clone()).or_insert_with(|| at.clone());
        }
        pinned.focus_places.clear();
        pinned.pins_in_single_pass |= options.focus_block;
        return compute_finished(&pinned, lay).map(|(mut s, stages)| {
            s.options.pins = options.pins.clone();
            s.options.pins_in_single_pass = options.pins_in_single_pass;
            s.options.focus_places = options.focus_places.clone();
            (s, stages)
        });
    }
    let mut result = lay(options);
    // The completion found the lane orders cyclic and stopped at once (#152): the same as the fallback below.
    let cyclic = matches!(&result, Err(message) if message == SHARED_TRACKS_CYCLIC);
    // Provisional (`sharedTracks`): shared tracks made the lane orders cyclic for many edges; the placement had already made
    // room for them, so the whole layout is computed again without them (the options keep the request, the diagnostic says
    // what happened).
    if options.shared_tracks.is_some()
        && (cyclic
            || result.as_ref().is_ok_and(|(s, _)| {
                s.layout_diagnostics
                    .iter()
                    .any(|d| d == SHARED_TRACKS_FALLBACK)
            }))
    {
        let plain = LayoutOptions {
            shared_tracks: None,
            ..options.clone()
        };
        result = lay(&plain).map(|(mut s, stages)| {
            s.options.shared_tracks = options.shared_tracks;
            s.layout_diagnostics.push(SHARED_TRACKS_FALLBACK.into());
            (s, stages)
        });
    }
    // Provisional (#1072): the port and track passes work on the drawing that was chosen, after every candidate.
    if let Ok((snapshot, _)) = &mut result {
        if options.order_ports_by_approach {
            port_order::order_ports(snapshot);
        }
        if options.spread_ports {
            port_spread::spread_ports(snapshot);
        }
        if options.align_ports {
            port_align::align_ports(snapshot);
        }
        // Provisional (#1099): the same for a step at a container's frame, of any length.
        if options.align_frame_ports {
            port_align::align_frame_ports(snapshot);
        }
        if options.separate_tracks {
            track_separate::separate_tracks(snapshot);
        }
        // Provisional (#1094): last, so that a port moved to its track is not moved back.
        if options.keep_ports_off_corners {
            port_corner::off_corners(snapshot);
        }
    }
    // Provisional (phase timings): the time of this layout and its phases, for a host that installed a clock.
    if let Ok((_, stages)) = &result {
        let ms = |nanos: u64| nanos as f64 / 1e6;
        arqlet_model::clock::add(arqlet_model::clock::Phases {
            layout: ms(elapsed_nanos(started)),
            placement: ms(stages.placement_nanos),
            organic_stress: ms(stages.organic_stress_nanos),
            separation: ms(stages.separation_nanos),
            repair: ms(stages.repair_nanos),
            port_resolution: ms(stages.port_resolution_nanos),
            routing: ms(stages.routing_nanos),
            corridor_gaps: ms(stages.corridor_gap_nanos),
            plan: ms(stages.abstract_completion.abstract_plan_nanos),
            channel_growth: ms(stages.abstract_completion.growth_nanos),
            construction: ms(stages.abstract_completion.construction_nanos),
            fallback_routing: ms(stages.abstract_completion.fallback_nanos),
            finalization: ms(stages.abstract_completion.finalization_nanos),
            ..Default::default()
        });
    } else {
        // A layout that failed (a caller may lay out again another way): its time, whose stage times are not kept.
        arqlet_model::clock::add(arqlet_model::clock::Phases {
            abandoned: elapsed_nanos(started) as f64 / 1e6,
            ..Default::default()
        });
    }
    result
}

fn compute_counted_unclocked(
    graph: &Graph,
    previous: Option<&Snapshot>,
    dirty: &BTreeSet<String>,
    options: &LayoutOptions,
    compared: bool,
) -> Result<(Snapshot, SearchCounters), String> {
    // Provisional (ADR 0038, `separateContainers`): an import lays out every container on its own (here one after the other;
    // the runtime runs the containers of a level concurrently). What it does not support is laid out as a whole.
    if options.separate_containers {
        let reason = if previous.is_some() {
            Err("continues an earlier drawing".to_string())
        } else {
            separate::compute_serial(graph, options).map(|(snapshot, _)| snapshot)
        };
        match reason {
            Ok(snapshot) => return Ok((snapshot, SearchCounters::default())),
            Err(reason) => {
                let plain = LayoutOptions {
                    separate_containers: false,
                    ..options.clone()
                };
                let (mut snapshot, stages) =
                    compute_counted_unclocked(graph, previous, dirty, &plain, compared)?;
                snapshot.options.separate_containers = true;
                snapshot
                    .layout_diagnostics
                    .push(separate::fallback_message(&reason));
                return Ok((snapshot, stages));
            }
        }
    }
    // Provisional (ADR 0022 M3b, `holdMemberships`): a complete layout tries to hold the soft groups; one that continues
    // an earlier drawing starts from the held places.
    if holding::applies(graph, options) {
        if previous.is_none() || graph.nodes.iter().all(|n| dirty.contains(&n.id)) {
            return holding::hold(graph, options);
        }
        let plain = LayoutOptions {
            hold_memberships: false,
            ..options.clone()
        };
        if let Some(previous) = previous {
            return holding::resume(graph, previous, dirty, options, &plain);
        }
    }
    // Provisional (`hubRefs`): the edges of hubs are taken out of the layout and kept as references to draw as stubs.
    if let Some((view, refs)) = hub_refs(graph, options.hub_refs) {
        // Room between the ranks for the stubs and their names: out of a node on its right, into one on its left (as the
        // scene draws them: an 18-unit stub, the name at about 6.5 units a character, at most 32, and margins).
        let labels: BTreeMap<&str, &str> = view
            .nodes
            .iter()
            .map(|n| (n.id.as_str(), n.label.as_str()))
            .collect();
        let room = |outgoing: bool| {
            refs.iter()
                .filter(|r| r.outgoing == outgoing)
                .map(|r| {
                    let name = labels
                        .get(r.hub.as_str())
                        .copied()
                        .unwrap_or(r.hub.as_str());
                    18. + 3. + name.chars().count().min(32) as f64 * 6.5 + 8. + 6.
                })
                .fold(0., f64::max)
        };
        let mut spaced = options.clone();
        spaced.hub_ref_room = room(true) + room(false);
        let (mut snapshot, stages) =
            compute_counted_buses(&view, previous, dirty, &spaced, compared)?;
        snapshot.hub_refs = refs;
        return Ok((snapshot, stages));
    }
    // Without references no room for them, also when an earlier layout with the option left some in the options.
    if options.hub_ref_room != 0. {
        let mut plain = options.clone();
        plain.hub_ref_room = 0.;
        return compute_counted_buses(graph, previous, dirty, &plain, compared);
    }
    compute_counted_buses(graph, previous, dirty, options, compared)
}

/// Provisional (`hubRefs`, #431): the ids of the hubs `hub_refs` would take out of `graph` with the threshold `min` (the same
/// rule: nodes with at least `min` edges between two distinct visible nodes). Empty without the option.
pub fn hub_ids(graph: &Graph, min: Option<usize>) -> BTreeSet<String> {
    let Some(min) = min.filter(|&m| m >= 1) else {
        return BTreeSet::new();
    };
    let present: BTreeSet<&str> = graph.nodes.iter().map(|n| n.id.as_str()).collect();
    let mut degree: BTreeMap<&str, usize> = BTreeMap::new();
    for e in &graph.edges {
        let Some(t) = e.target.as_deref() else {
            continue;
        };
        if e.source == t || !present.contains(e.source.as_str()) || !present.contains(t) {
            continue;
        }
        *degree.entry(e.source.as_str()).or_default() += 1;
        *degree.entry(t).or_default() += 1;
    }
    degree
        .into_iter()
        .filter(|&(_, d)| d >= min)
        .map(|(id, _)| id.to_string())
        .collect()
}

/// Provisional (`hubRefs`): the view without the edges of its hubs (nodes with at least `min` edges between two distinct
/// visible nodes), and those edges as references, each at its end that is not a hub (the source when both are). `None`
/// without the option or without a hub.
fn hub_refs(graph: &Graph, min: Option<usize>) -> Option<(Graph, Vec<arqlet_model::HubRef>)> {
    let min = min.filter(|&m| m >= 1)?;
    let present: BTreeSet<&str> = graph.nodes.iter().map(|n| n.id.as_str()).collect();
    let mut degree: BTreeMap<&str, usize> = BTreeMap::new();
    for e in &graph.edges {
        let Some(t) = e.target.as_deref() else {
            continue;
        };
        if e.source == t || !present.contains(e.source.as_str()) || !present.contains(t) {
            continue;
        }
        *degree.entry(e.source.as_str()).or_default() += 1;
        *degree.entry(t).or_default() += 1;
    }
    let hub = |id: &str| degree.get(id).is_some_and(|&d| d >= min);
    let mut refs = Vec::new();
    let mut taken: BTreeSet<String> = BTreeSet::new();
    for e in &graph.edges {
        let Some(t) = e.target.as_deref() else {
            continue;
        };
        if e.source == t || !present.contains(e.source.as_str()) || !present.contains(t) {
            continue;
        }
        let (node, hub_id, outgoing) = if hub(t) {
            (e.source.clone(), t.to_string(), true)
        } else if hub(&e.source) {
            (t.to_string(), e.source.clone(), false)
        } else {
            continue;
        };
        refs.push(arqlet_model::HubRef {
            edge: e.id.clone(),
            kind: e.kind.clone(),
            node,
            hub: hub_id,
            outgoing,
        });
        taken.insert(e.id.clone());
    }
    if refs.is_empty() {
        return None;
    }
    let mut view = graph.clone();
    view.edges.retain(|e| !taken.contains(&e.id));
    view.edge_ports.retain(|b| !taken.contains(&b.edge_id));
    for bus in &mut view.buses {
        bus.edges.retain(|e| !taken.contains(e));
    }
    Some((view, refs))
}

fn compute_counted_buses(
    graph: &Graph,
    previous: Option<&Snapshot>,
    dirty: &BTreeSet<String>,
    options: &LayoutOptions,
    compared: bool,
) -> Result<(Snapshot, SearchCounters), String> {
    // Provisional (ADR 0019 view model): a node of shape `busLine` is a bus line in the view (`Bus::taps`), without its node
    // and edges; the layout sees it as a node again, and its bar and taps come back in `Snapshot::bus_lines`.
    // A view drawn with trunks is a view with bars again; the trunks are drawn anew below when the options ask for them.
    let projected = count_buses(|| bus_line::project(graph).or_else(|| bus_line::untrunk(graph)));
    let mut view = projected.as_ref().unwrap_or(graph);
    // With `busStyle: trunk` a bus with a head is a shared line from it (`bus_line::trunks`); a bus at the root of its
    // tree keeps its bar.
    let mut trunked = None;
    let joined;
    let mut trunk_roots = None;
    let mut joining = BTreeSet::new();
    let mut organic_heads = BTreeMap::new();
    let mut organic_roots = None;
    // Bus lines given as `busLine` nodes or as data (`Bus::taps`), drawn as lines with `trunk` or `lines`.
    let has_bus_lines = view
        .buses
        .iter()
        .any(|b| !b.taps.is_empty() && b.edges.is_empty());
    if options.bus_style != arqlet_model::BusStyle::Bar && has_bus_lines {
        let kept = if options.bus_roots.is_empty() {
            previous.map_or(&[][..], |p| p.bus_taps.roots.as_slice())
        } else {
            options.bus_roots.as_slice()
        };
        let (roots, levels) = count_buses(|| {
            let with_nodes = bus_line::expand(view);
            bus_line::orient(with_nodes.as_ref().unwrap_or(graph), kept)
                .map(|(_, _, roots, levels)| (roots, levels))
                .unwrap_or_default()
        });
        // A bus in an area that is not layered is laid out as a bar and turned into lines afterwards
        // (`bus_line::bars_to_lines`): the bar keeps clear of the boxes, and the lines follow it orthogonally.
        let layered = |b: &arqlet_model::Bus| {
            matches!(
                view.area_mode(b.parent_id.as_deref()),
                Ok(arqlet_model::Mode::Orientation(_))
            )
        };
        let always = options.bus_style == arqlet_model::BusStyle::Lines;
        organic_heads = count_buses(|| bus_line::heads(view, &levels, always, &|b| !layered(b)));
        if !organic_heads.is_empty() {
            organic_roots = Some(roots.clone());
        }
        if let Some(t) = count_buses(|| bus_line::trunks(view, &levels, always, &|b| !layered(b))) {
            let (oriented, flipped) = count_buses(|| bus_line::orient_joining(&t, &levels));
            trunked = Some(t);
            joined = oriented;
            joining = flipped;
            view = &joined;
            trunk_roots = Some(roots);
        }
    }
    // The earlier layout as the layout left it, with the bus nodes and its trunks in the layout's direction.
    // A drawing without a bus given as taps is read as it is (the expansion would change nothing, and copy all of it).
    let expanded_earlier = previous.filter(|p| bus_line::has_tap_buses(p)).map(|p| {
        count_buses(|| {
            let mut p = p.clone();
            bus_line::expand_snapshot(&mut p);
            p
        })
    });
    let earlier: Option<&Snapshot> = match &expanded_earlier {
        Some(p) => Some(p),
        None => previous,
    };
    // Provisional (#150): where every bus of this view becomes lines of its own (`bars_to_lines`, below), no later
    // operation reads the routes the layout keeps for the taps: `bus_line::expand_snapshot` restores those of bars. Then
    // the layout need not route them a second time (`undrawn_routes`), unless its drawing is compared with another.
    let lines_only = !compared
        && view
            .buses
            .iter()
            .filter(|b| !b.taps.is_empty() && b.edges.is_empty())
            .all(|b| organic_heads.contains_key(&b.id));
    let (mut snapshot, stages) = match count_buses(|| bus_line::expand(view)) {
        Some(expanded) => {
            let (mut snapshot, stages) =
                compute_counted_forced(&expanded, earlier, dirty, options, lines_only)?;
            count_buses(|| bus_line::collapse(&mut snapshot, view));
            (snapshot, stages)
        }
        None if trunk_roots.is_some() => {
            compute_counted_forced(view, earlier, dirty, options, false)?
        }
        None => return compute_counted_forced(graph, previous, dirty, options, false),
    };
    if let Some(roots) = trunk_roots {
        if let Some(view) = trunked.as_ref().filter(|_| !joining.is_empty()) {
            count_buses(|| bus_line::restore(&mut snapshot, view, &joining));
        }
        snapshot.bus_taps.roots = roots;
        count_buses(|| bus_line::turn_trunks(&mut snapshot, true));
    }
    if !organic_heads.is_empty() {
        count_buses(|| bus_line::bars_to_lines(&mut snapshot, &organic_heads));
        if let Some(roots) = organic_roots {
            snapshot.bus_taps.roots = roots;
        }
    }
    // A bar that stayed after all would hand its tap routes to a later operation: laid out again with nothing left out.
    if lines_only && count_buses(|| bus_line::expand(&snapshot.graph).is_some()) {
        return compute_counted_buses(graph, previous, dirty, options, true);
    }
    Ok((snapshot, stages))
}

/// Provisional: the view of a finished snapshot with bus lines (`Bus::taps`): a graph with nodes of shape `busLine` (as an
/// operation on `expand_bus_lines`'s snapshot leaves it) becomes the view, and the bars and taps are drawn anew from the
/// boxes (`Snapshot::bus_lines`); applying it again changes nothing. Nothing changes without a bus.
pub fn apply_bus_lines(snapshot: &mut Snapshot) {
    count_buses(|| bus_line::collapse_snapshot(snapshot));
}

/// Provisional (buses as data): whether `with_bus_nodes` would make nodes of these buses (some bus is given as members only). A
/// read of a graph that has none can read it in place, the chunks of a bounded session included.
pub fn has_bus_nodes(buses: &[arqlet_model::Bus]) -> bool {
    buses
        .iter()
        .any(|b| !b.taps.is_empty() && b.edges.is_empty())
}

/// Provisional (buses as data): a graph whose buses are given as members (`Bus::taps`, no node of their own) with every
/// such bus as a node of shape `busLine` and one edge per tap, as the layout sees it, so that queries on the graph
/// (`trace`, `neighbourhood`) cross a bus as a shared medium. `None` without such a bus.
pub fn with_bus_nodes(graph: &Graph) -> Option<Graph> {
    count_buses(|| bus_line::expand(graph))
}

/// Provisional: the root of every bus network of a graph with nodes of shape `busLine` (a gateway, else the network's
/// middle), for `LayoutOptions::bus_roots`. Empty without such a node.
pub fn bus_roots(graph: &Graph) -> Vec<String> {
    count_buses(|| {
        bus_line::orient(graph, &[])
            .map(|(_, _, roots, _)| roots)
            .unwrap_or_default()
    })
}

/// Provisional: the snapshot of a view with bus lines turned back into the one of the graph the layout sees, with the bus
/// nodes, their edges, boxes and routes, for an operation that continues a layout; `apply_bus_lines` gives the view back.
/// `false`, and nothing changes, without a bus line.
pub fn expand_bus_lines(snapshot: &mut Snapshot) -> bool {
    count_buses(|| bus_line::expand_snapshot(snapshot))
}

/// Whether this drawing is one with backbone buses placed by the layout that single pass did not take and that asks for it
/// again at its next layout (`fell_back`). The runtime and the layout treat such a view as one single pass is asked for,
/// as they did while its options still said so (#205).
pub fn retries_single_pass(snapshot: &Snapshot) -> bool {
    fell_back(&snapshot.options)
        && snapshot
            .bus_boxes
            .keys()
            .any(|id| id.starts_with(bus_layout::BUS_NODE_PREFIX))
}

/// The options a single pass that fell back leaves: `singlePassAuto` on, `singlePass` and `abstractRouting` off.
fn fell_back(options: &LayoutOptions) -> bool {
    options.single_pass_auto && !options.single_pass && !options.abstract_routing
}

/// A view's snapshot as the layout saw it: every bus line (`Bus::taps`) as a node with its taps again, and every backbone
/// bus as its node, with the boxes and the node sizes they had.
pub(crate) fn seen_by_layout(snapshot: &Snapshot) -> Snapshot {
    let mut seen = snapshot.clone();
    bus_line::expand_snapshot(&mut seen);
    if let Some((graph, options, _)) = bus_layout::expand(&seen.graph, &seen.options) {
        seen = bus_layout::expand_previous(&seen, &graph);
        seen.options = options;
    }
    seen
}

/// Provisional (`organicFallback`): why a view cannot fall back to the scalable stress, when it cannot. The scalable stress
/// changes more than the placement of an organic area (`scalable_stress` also stops the whole-drawing re-routing that
/// layered areas have), so only a view whose areas are all organic may take it.
fn fallback_refusal(graph: &Graph) -> Option<String> {
    if let Err(e) = organic::check_organic_areas(graph, false, true) {
        return Some(e);
    }
    let parents: BTreeSet<&str> = graph
        .nodes
        .iter()
        .filter_map(|n| n.parent_id.as_deref())
        .collect();
    let areas = std::iter::once(None).chain(parents.into_iter().map(Some));
    for area in areas {
        match graph.area_mode(area) {
            Ok(Mode::Organic) => {}
            Ok(_) => {
                return Some(format!(
                    "{} is not organic, and the scalable stress also changes how the other areas are routed",
                    area.unwrap_or("the root")
                ))
            }
            Err(e) => return Some(e),
        }
    }
    None
}

fn compute_counted_forced(
    graph: &Graph,
    previous: Option<&Snapshot>,
    dirty: &BTreeSet<String>,
    options: &LayoutOptions,
    lines_only: bool,
) -> Result<(Snapshot, SearchCounters), String> {
    let (mut snapshot, counters) =
        compute_counted_forced_fallback(graph, previous, dirty, options, lines_only)?;
    // Provisional (`organicMethod: auto`, ADR 0056): the answer says which method ran, per fresh organic area.
    let (dense, sparse) = (
        counters.organic_auto_constructive,
        counters.organic_auto_stress,
    );
    if options.organic_method == OrganicMethod::Auto && dense + sparse > 0 {
        snapshot.layout_diagnostics.push(format!(
            "organicMethod auto (final attempt): {dense} organic areas placed constructively, {sparse} with the stress"
        ));
    }
    Ok((snapshot, counters))
}

/// Provisional (`sideNodesByPeers`, #1099): the layout with the side nodes in the first and last rank of their container is
/// made next to the layout without, and the one with the better published key is kept (crossings before bends, as for every
/// choice between drawings), the plain one on a tie or when the first rank has more crossings (shared-endpoint ones included)
/// than the plain layout. A view where the first rank costs crossings keeps its drawing; where it
/// saves crossings it can cost bends (every inner leg beyond the first rank is a long edge). The option stays in the
/// snapshot, so a later layout goes on as configured. Twice the cost of one layout, only with the option.
fn compute_counted_forced_fallback(
    graph: &Graph,
    previous: Option<&Snapshot>,
    dirty: &BTreeSet<String>,
    options: &LayoutOptions,
    lines_only: bool,
) -> Result<(Snapshot, SearchCounters), String> {
    if !options.order_frame_ports {
        return compute_counted_forced_side_nodes(graph, previous, dirty, options, lines_only);
    }
    // Provisional (`orderFramePorts`, #1099): the layout with the exchanged children is kept only when its published key is
    // better and it has no more crossings (shared-endpoint ones included) and no more bends than the layout without; else the
    // plain one. The second layout is the cost of the option.
    let started = stage_timer_start();
    let (mut with, with_stages) =
        compute_counted_forced_side_nodes(graph, previous, dirty, options, lines_only)?;
    let with_nanos = elapsed_nanos(started);
    let plain_options = LayoutOptions {
        order_frame_ports: false,
        ..options.clone()
    };
    let plain_started = stage_timer_start();
    let (mut plain, plain_stages) =
        compute_counted_forced_side_nodes(graph, previous, dirty, &plain_options, lines_only)?;
    let plain_nanos = elapsed_nanos(plain_started);
    let ((with_key, with_metrics), (plain_key, plain_metrics)) =
        (published_evaluation(&with)?, published_evaluation(&plain)?);
    let crossings = |m: &arqlet_scene::metrics::Metrics| m.crossings + m.shared_endpoint_crossings;
    if with_key < plain_key
        && crossings(&with_metrics) <= crossings(&plain_metrics)
        && with_metrics.crossings <= plain_metrics.crossings
        && with_metrics.bends <= plain_metrics.bends
    {
        count_abandoned(plain_nanos);
        with.options.order_frame_ports = true;
        return Ok((with, with_stages));
    }
    count_abandoned(with_nanos);
    plain.options.order_frame_ports = true;
    Ok((plain, plain_stages))
}

fn compute_counted_forced_side_nodes(
    graph: &Graph,
    previous: Option<&Snapshot>,
    dirty: &BTreeSet<String>,
    options: &LayoutOptions,
    lines_only: bool,
) -> Result<(Snapshot, SearchCounters), String> {
    if !options.side_nodes_by_peers {
        return compute_counted_fallback_one(graph, previous, dirty, options, lines_only);
    }
    let started = stage_timer_start();
    let (mut with, with_stages) =
        compute_counted_fallback_one(graph, previous, dirty, options, lines_only)?;
    let with_nanos = elapsed_nanos(started);
    let plain_options = LayoutOptions {
        side_nodes_by_peers: false,
        ..options.clone()
    };
    let plain_started = stage_timer_start();
    let (mut plain, plain_stages) =
        compute_counted_fallback_one(graph, previous, dirty, &plain_options, lines_only)?;
    let plain_nanos = elapsed_nanos(plain_started);
    let ((with_key, with_metrics), (plain_key, plain_metrics)) =
        (published_evaluation(&with)?, published_evaluation(&plain)?);
    let crossings = |m: &arqlet_scene::metrics::Metrics| m.crossings + m.shared_endpoint_crossings;
    if with_key < plain_key && crossings(&with_metrics) <= crossings(&plain_metrics) {
        count_abandoned(plain_nanos);
        with.options.side_nodes_by_peers = true;
        return Ok((with, with_stages));
    }
    count_abandoned(with_nanos);
    plain.options.side_nodes_by_peers = true;
    Ok((plain, plain_stages))
}

fn compute_counted_fallback_one(
    graph: &Graph,
    previous: Option<&Snapshot>,
    dirty: &BTreeSet<String>,
    options: &LayoutOptions,
    lines_only: bool,
) -> Result<(Snapshot, SearchCounters), String> {
    let wants = options.organic_fallback == OrganicFallback::ScalableStress
        && !options.scalable_stress
        && previous.is_none();
    let Some(why) = wants.then(|| fallback_refusal(graph)).flatten() else {
        return compute_counted_forced_inner(graph, previous, dirty, options, lines_only);
    };
    // The view cannot fall back: the first attempt is the layout without the option (budget included), and the answer says
    // why nothing else happened when its repair used the whole budget.
    let plain = LayoutOptions {
        organic_fallback: OrganicFallback::None,
        ..options.clone()
    };
    let (mut snapshot, stages) =
        compute_counted_forced_inner(graph, previous, dirty, &plain, lines_only)?;
    if stages.repair_exhausted {
        snapshot.layout_diagnostics.push(format!(
            "organicFallback: the repair used its whole budget; no fallback: {why}"
        ));
    }
    snapshot.options.organic_fallback = options.organic_fallback;
    Ok((snapshot, stages))
}

fn compute_counted_forced_inner(
    graph: &Graph,
    previous: Option<&Snapshot>,
    dirty: &BTreeSet<String>,
    options: &LayoutOptions,
    lines_only: bool,
) -> Result<(Snapshot, SearchCounters), String> {
    let forced_started = stage_timer_start();
    let forced = compute_counted_body(graph, previous, dirty, options, lines_only)?;
    let forced_nanos = elapsed_nanos(forced_started);
    // Provisional (`organicFallback`): the repair of a fresh layout used its whole budget with the stress it was given, so the
    // layout is made again with the scalable stress, which leaves little to repair (the drawing of the first attempt keeps
    // its conflicts). The answer says so, and keeps the option, so that its continuations place alike.
    if options.organic_fallback == OrganicFallback::ScalableStress
        && !options.scalable_stress
        && previous.is_none()
        && forced.1.repair_exhausted
    {
        let scaled = LayoutOptions {
            scalable_stress: true,
            ..options.clone()
        };
        count_abandoned(forced_nanos);
        let (mut snapshot, stages) =
            compute_counted_body(graph, previous, dirty, &scaled, lines_only)?;
        snapshot.layout_diagnostics.push(
            "organicFallback: the repair used its whole budget; the layout was made again with scalableStress".into(),
        );
        return Ok((snapshot, stages));
    }
    // Experimental (`organicForces`): the forces are chosen per area before the repair, which cannot be foreseen there. A
    // drawing that keeps a geometry issue is laid out again without them, and the one with fewer issues is kept (mixed-large:
    // one straight edge through a node in a deeply nested container). Only then does the layout run twice.
    // Only a fresh layout: the forces act on fresh placements only, and a continuation (a drag step reports its conflicts
    // on purpose) gains nothing from a second layout.
    if !options.organic_forces || previous.is_some() || forced.0.geometry_issues.is_empty() {
        return Ok(forced);
    }
    // No force continuation changed an arrangement and no other path reads the option on a fresh layout: the layout
    // without the forces would be the same computation, so it is not run again (the answer is byte-identical).
    if forced.1.organic_forces_taken == 0 {
        return Ok(forced);
    }
    let without = LayoutOptions {
        organic_forces: false,
        ..options.clone()
    };
    let plain_started = stage_timer_start();
    let (mut plain, stages) = compute_counted_body(graph, previous, dirty, &without, lines_only)?;
    let plain_nanos = elapsed_nanos(plain_started);
    if plain.geometry_issues.len() < forced.0.geometry_issues.len() {
        // The option stays in the snapshot: a later layout of it goes on as configured.
        plain.options.organic_forces = true;
        count_abandoned(forced_nanos);
        return Ok((plain, stages));
    }
    count_abandoned(plain_nanos);
    Ok(forced)
}

fn compute_counted_body(
    graph: &Graph,
    previous: Option<&Snapshot>,
    dirty: &BTreeSet<String>,
    options: &LayoutOptions,
    lines_only: bool,
) -> Result<(Snapshot, SearchCounters), String> {
    // Experimental (`directionsFirst`): the free directions are chosen by a first layout, and the drawing is laid out
    // again with those orientations fixed (single pass builds edges between fixed axes; it delegates them under a free
    // direction, which decides its orientation only after its children are placed).
    // The candidates are every free area left to right, and every free area top to bottom; each is laid out with its
    // orientations fixed under single pass, and the drawing with the best published key wins (overlaps, lines through
    // nodes, shared lines, crossings, …, bends before length), left to right on a tie. The compact choice per area (the
    // plain free layout) was a third candidate: it never won on the layered examples and cost as much as the old free
    // layout (benchmarks/results/free-directions-20261113.md), so it is not tried.
    if options.directions_first && has_free_direction(graph) {
        let free = free_areas(graph);
        let mut candidates: Vec<BTreeMap<String, Orientation>> = Vec::new();
        for orientation in [Orientation::Lr, Orientation::Tb] {
            let all: BTreeMap<String, Orientation> = free
                .iter()
                .map(|area| (area.clone(), orientation))
                .collect();
            if !candidates.contains(&all) {
                candidates.push(all);
            }
        }
        let mut best: Option<(
            Vec<i64>,
            Snapshot,
            SearchCounters,
            BTreeMap<String, Orientation>,
        )> = None;
        let mut best_nanos = 0;
        for chosen in candidates {
            let fixed = with_chosen_directions(graph, &chosen);
            // The whole pipeline for each candidate, with every other option (region ports, reversed flows, …): before,
            // the first matching branch of this function ran alone, so `directionsFirst` did not combine with them.
            let inner = LayoutOptions {
                directions_first: false,
                ..options.clone()
            };
            let candidate_started = stage_timer_start();
            let (mut snapshot, stages) =
                compute_counted_body(&fixed, previous, dirty, &inner, false)?;
            snapshot.options.directions_first = true;
            let key = published_key(&snapshot)?;
            let nanos = elapsed_nanos(candidate_started);
            if best.as_ref().is_none_or(|(b, ..)| key < *b) {
                count_abandoned(best_nanos);
                best_nanos = nanos;
                best = Some((key, snapshot, stages, chosen));
            } else {
                count_abandoned(nanos);
            }
        }
        let (_, mut snapshot, stages, chosen) = best.expect("one candidate at least");
        snapshot.graph = graph.clone();
        snapshot.area_orientations = chosen;
        return Ok((snapshot, stages));
    }
    // Experimental (`regionPorts`, ADR 0020 S1-2): edges that leave a region of another strategy in a layered parent end at
    // the region's box for the layout; their inner legs are joined afterwards.
    if options.region_ports {
        if let Some((split, moved)) = region_ports::split(graph) {
            let earlier = previous.map(|p| {
                let mut back = p.clone();
                if let Some((g, _)) = region_ports::split(&p.graph) {
                    back.graph = g;
                }
                back
            });
            // The option stays on inside: the split graph has no edge that leaves a region (no recursion), and the order
            // reads the regions' explicit ports of the second layout as their sub-places.
            let inner = options.clone();
            // A first layout gives the nodes inside the regions their places and the ports the order of the routes outside;
            // the second puts each port at its node, in the order of the nodes. The better of the two by the published key
            // is kept: ports in the order of the nodes keep the inner legs straight and apart, ports in the order outside
            // cross less there.
            let first_started = stage_timer_start();
            let (mut first, first_stages) =
                compute_counted_composed(&split, earlier.as_ref(), dirty, &inner)?;
            let first_nanos = elapsed_nanos(first_started);
            let second_started = stage_timer_start();
            let placed = region_ports::with_ports(&split, &moved, &first);
            let (mut second, stages) =
                compute_counted_composed(&placed, earlier.as_ref(), dirty, &inner)?;
            // Each keeps the options its layout wrote (a layout that fell back to the other pipeline says so), so a later
            // edit or refinement goes on with the pipeline that drew it.
            for snapshot in [&mut first, &mut second] {
                region_ports::join(snapshot, graph, &moved);
            }
            let second_nanos = elapsed_nanos(second_started);
            return Ok(if published_key(&first)? < published_key(&second)? {
                count_abandoned(second_nanos);
                (first, first_stages)
            } else {
                count_abandoned(first_nanos);
                (second, stages)
            });
        }
    }
    // Experimental (`singlePassReversed`, ADR 0020 S1-0): a drawing that flows against its axis everywhere is laid out
    // with the positive flow, where single pass runs, and mirrored; an earlier drawing is mirrored back to start from.
    if options.single_pass_reversed {
        if let Some(reversed) = mirror::uniform_reversal(graph, options) {
            let vertical = reversed.vertical();
            let positive = mirror::positive_graph(graph, reversed);
            let earlier = previous.map(|p| {
                let mut back = p.clone();
                mirror::mirror(&mut back, vertical);
                back.graph = mirror::positive_graph(&back.graph, reversed);
                back
            });
            let (mut snapshot, stages) =
                compute_counted_inner(&positive, earlier.as_ref(), dirty, options, lines_only)?;
            mirror::mirror(&mut snapshot, vertical);
            snapshot.graph = graph.clone();
            for o in snapshot.area_orientations.values_mut() {
                if *o == mirror::positive(reversed) {
                    *o = reversed;
                }
            }
            apply_aggregate_weights(&mut snapshot);
            return Ok((snapshot, stages));
        }
    }
    if options.region_child_ports && options.region_child_sides.is_empty() {
        let sides = region_ports::child_sides(graph);
        if !sides.is_empty() {
            let with_sides = LayoutOptions {
                region_child_sides: sides,
                ..options.clone()
            };
            let (mut snapshot, stages) =
                compute_counted_inner(graph, previous, dirty, &with_sides, lines_only)?;
            // The options the layout wrote, without the sides it was given (internal, derived for each layout).
            snapshot.options.region_child_sides.clear();
            region_ports::child_legs(&mut snapshot);
            apply_aggregate_weights(&mut snapshot);
            return Ok((snapshot, stages));
        }
    }
    let (mut snapshot, stages) =
        compute_counted_inner(graph, previous, dirty, options, lines_only)?;
    if options.region_child_ports {
        region_ports::child_legs(&mut snapshot);
    }
    apply_aggregate_weights(&mut snapshot);
    Ok((snapshot, stages))
}

/// Whether an area of the graph has a free direction (`auto`, or a choice of several).
fn has_free_direction(graph: &Graph) -> bool {
    let free = |d: &arqlet_model::DirectionConstraint| {
        matches!(d, arqlet_model::DirectionConstraint::Free)
            || matches!(d, arqlet_model::DirectionConstraint::Allowed(list) if list.len() > 1)
    };
    free(&graph.default_direction) || graph.container_directions.values().any(free)
}

/// The areas whose direction is free (`auto`): `<root>` and the containers whose mode is a choice.
fn free_areas(graph: &Graph) -> Vec<String> {
    let mut out = Vec::new();
    if matches!(graph.area_mode(None), Ok(Mode::Chooser(_))) {
        out.push("<root>".to_string());
    }
    let containers: BTreeSet<&str> = graph
        .nodes
        .iter()
        .filter_map(|n| n.parent_id.as_deref())
        .collect();
    for id in containers {
        if matches!(graph.area_mode(Some(id)), Ok(Mode::Chooser(_))) {
            out.push(id.to_string());
        }
    }
    out
}

/// The graph with the orientation each free area chose fixed (the root's as the default direction, the others per
/// container).
fn with_chosen_directions(graph: &Graph, chosen: &BTreeMap<String, Orientation>) -> Graph {
    let mut fixed = graph.clone();
    for (area, orientation) in chosen {
        let constraint = arqlet_model::DirectionConstraint::Fixed(*orientation);
        if area == "<root>" {
            fixed.default_direction = constraint;
        } else {
            fixed.container_directions.insert(area.clone(), constraint);
        }
    }
    fixed
}

/// Provisional (communities): a route that stands for collapsed content is as heavy as the edges it stands for in its own
/// direction (`LayoutOptions::aggregate_weights`; the other direction reaches the scene as `backWeight`). With input
/// weights (`Edge::weight`), every route weighs its edges (`Snapshot::weighted_routes`).
pub fn apply_aggregate_weights(snapshot: &mut Snapshot) {
    if let Some(weights) = snapshot.weighted_routes() {
        for route in &mut snapshot.routes {
            if let Some(&w) = weights.get(&route.id) {
                route.weight = w;
            }
        }
        return;
    }
    if snapshot.options.aggregate_weights.is_empty() {
        return;
    }
    for route in &mut snapshot.routes {
        if let Some(weight) = snapshot.options.aggregate_weights.get(&route.id) {
            route.weight = weight.forward.max(1);
        }
    }
}

fn compute_counted_inner(
    graph: &Graph,
    previous: Option<&Snapshot>,
    dirty: &BTreeSet<String>,
    options: &LayoutOptions,
    lines_only: bool,
) -> Result<(Snapshot, SearchCounters), String> {
    check_rows(graph, options)?;
    tree::check_tree_areas(graph)?;
    // Provisional: an organic area above the dense bound (`organic::MAX_NODES`) is placed by the scalable stress when no
    // stress was chosen, instead of being refused (above the scalable bound it is refused with that bound); the snapshot
    // records the option, so its continuations place alike.
    // Graphs within the bound are unchanged.
    let scaled;
    let options = if !options.sparse_stress
        && !options.scalable_stress
        && organic::check_organic_areas(graph, false, false).is_err()
    {
        scaled = LayoutOptions {
            scalable_stress: true,
            ..options.clone()
        };
        &scaled
    } else {
        options
    };
    organic::check_organic_areas(graph, options.sparse_stress, options.scalable_stress)?;
    let mut run = Run::new(&|| false);
    // Provisional (#884): the router stops by itself once the `layoutWorkBudget` is passed; the check below refuses the layout.
    run.search.step_limit = options.layout_work_budget;
    run.search.construction.step_limit = options.layout_work_budget;
    let snapshot = uninterrupted(compute_mode(graph, previous, dirty, 0, options, &mut run))?;
    if let Some(budget) = options.layout_work_budget {
        if let Some(refusal) = WorkSpent::of(&run.search).refusal(budget) {
            return Err(refusal);
        }
    }
    let stages = run.search.clone();
    // An edit that laid out and routed only part of the drawing must not leave it worse than it was. Routes that run into a node
    // are counted before and after. If the local result has more, the complete layout decides and is kept when it has fewer; a
    // step of a drag only reports it (a preview), because the step that ends the gesture decides.
    let tail_started = stage_timer_start();
    let tail_before = arqlet_model::clock::spent_accounted();
    let tailed = compute_tail(graph, previous, options, lines_only, &run, snapshot, stages);
    // Provisional (phase timings, #880): what follows the layout proper (the check against the earlier drawing, the routes
    // routed again, the choice of the engine) is `reroute`, without what its own phases name.
    arqlet_model::clock::add(arqlet_model::clock::Phases {
        reroute: (elapsed_nanos(tail_started) as f64 / 1e6
            - (arqlet_model::clock::spent_accounted() - tail_before))
            .max(0.),
        ..Default::default()
    });
    tailed
}

/// The part of `compute_counted_inner` after the layout proper.
fn compute_tail(
    graph: &Graph,
    previous: Option<&Snapshot>,
    options: &LayoutOptions,
    lines_only: bool,
    run: &Run,
    mut snapshot: Snapshot,
    stages: SearchCounters,
) -> Result<(Snapshot, SearchCounters), String> {
    let used_local = run.search.routes_kept + run.search.routes_rerouted > 0;
    if let Some(earlier) = previous.filter(|_| used_local) {
        // Only edges the earlier drawing had are compared: the route of a new edge may be unresolved without the edit being worse.
        let had: BTreeSet<&str> = earlier.graph.edges.iter().map(|e| e.id.as_str()).collect();
        let hitting = |s: &Snapshot| {
            let routes: Vec<Route> = s
                .routes
                .iter()
                .filter(|r| had.contains(r.id.as_str()))
                .cloned()
                .collect();
            arqlet_routing::routes_hitting_nodes(
                &s.graph,
                &absolute_all(&s.graph, &s.boxes),
                &routes,
                routing_params(options),
            )
        };
        let (now, then) = (hitting(&snapshot), hitting(earlier));
        let mut report = arqlet_model::EditReport {
            routes_kept: run.search.routes_kept,
            routes_rerouted: run.search.routes_rerouted,
            routes_through_nodes: now,
            routes_through_nodes_before: then,
            ..Default::default()
        };
        let dragging = earlier
            .gesture
            .as_ref()
            .is_some_and(|g| g.active && !g.ending);
        if now > then && dragging {
            report.preview = true;
            snapshot.routing_issues.push(format!(
                "Preview: {now} routes run through nodes (before the move: {then}); the placement is completed when the move ends"
            ));
        } else if now > then {
            let everything: BTreeSet<String> = graph.nodes.iter().map(|n| n.id.clone()).collect();
            // The complete layout is complete: an incremental patch (`continue_patch`) does not continue the earlier
            // drawing there.
            let plain;
            let complete_options = if options.continue_patch {
                plain = LayoutOptions {
                    continue_patch: false,
                    ..options.clone()
                };
                &plain
            } else {
                options
            };
            let mut complete = uninterrupted(compute_mode(
                graph,
                previous,
                &everything,
                0,
                complete_options,
                &mut Run::new(&|| false),
            ))?;
            let fewer = hitting(&complete);
            if fewer < now {
                if options.continue_patch {
                    complete.options.continue_patch = true;
                    complete.layout_diagnostics.push(format!(
                        "Local result ran {now} routes through nodes (before: {then}); the complete layout ({fewer}) was taken"
                    ));
                }
                snapshot = complete;
                if options.continue_toggle {
                    // A local toggle that ran more routes through nodes than the drawing before: the complete layout was taken.
                    snapshot.layout_diagnostics.push(format!(
                        "{LOCAL_TOGGLE_DECLINED}the local result ran {now} routes through nodes (before: {then}); the complete layout ({fewer}) was taken"
                    ));
                }
                report.complete_fallback = true;
                report.routes_through_nodes = fewer;
            }
        }
        snapshot.edit_report = Some(report);
    }
    // A drawing that still runs routes through nodes may be routed by the other engine (P3, er-diagram).
    let dragging = previous
        .and_then(|p| p.gesture.as_ref())
        .is_some_and(|g| g.active && !g.ending);
    // Experimental (consistent layered pipeline): with hierarchical ordering the routes come from the plans; a conflict that
    // remains is reported, not answered by routing the whole drawing again with both engines.
    // Experimental (scalable organic placement): its areas are large, and routing the conflicting routes again (every route
    // of a dense drawing) or the whole drawing with both engines is not bounded by their size (2000 children did not finish
    // in 30 minutes); the conflicts that remain are reported.
    let whole_reroute = !snapshot.options.scalable_stress;
    // The engine choice routes the whole drawing again with both engines: not above `MAX_REROUTED_ROUTES` routes, nor above
    // `MAX_REROUTE_WORK` estimated work (#149: a bus view of 189 routes took 20 s in the channel router).
    let engine_choice_fits = engine_choice::fits(&snapshot);
    let too_much_work = snapshot.routes.len() <= engine_choice::MAX_REROUTED_ROUTES
        && !engine_choice_fits
        && whole_reroute
        && !dragging
        && !snapshot.route_conflicts.is_empty();
    if whole_reroute
        && engine_choice_fits
        && !dragging
        && !snapshot.route_conflicts.is_empty()
        && !snapshot.options.hierarchical_ordering
    {
        if let Some(better) = engine_choice::improve(graph, previous, &snapshot, &finish)? {
            return Ok((better, stages));
        }
    }
    // With hierarchical ordering, only the routes in conflict are routed again (around all others, `reroute_with`); the
    // result is kept when it has fewer conflicts. A conflict that remains (an edge between areas of different flow axes,
    // which has no sections yet, searched into a node) goes to the choice of the routing engine as without the pipeline:
    // a route through a node is a hard violation.
    // Not for more conflicts than `MAX_REROUTED_ROUTES`: in a dense view nearly every route is in conflict, and routing them
    // again around all others did not end (a view of 349 nodes and 8778 edges); they are reported.
    // Provisional (#150): not where the routes are the taps of buses that become lines, which nothing draws or reads
    // (`undrawn_routes`): a bus view with few routes through boxes spent most of its time here.
    if whole_reroute
        && !(lines_only && undrawn_routes(&snapshot, engine_choice_fits))
        && !dragging
        && !snapshot.route_conflicts.is_empty()
        && snapshot.route_conflicts.len() <= engine_choice::MAX_REROUTED_ROUTES
        && snapshot.options.hierarchical_ordering
    {
        // Not after the complete layout took the place of the local result: that drawing is routed as a whole.
        let kept_local = !snapshot
            .edit_report
            .as_ref()
            .is_some_and(|r| r.complete_fallback);
        let mut routed =
            match previous.filter(|_| options.continue_patch && used_local && kept_local) {
                Some(earlier) => reroute_touching(&snapshot, &touched_routes(&snapshot, earlier)),
                None => reroute(&snapshot),
            };
        // `reroute_with` decorated its result already (the decoration only depends on the snapshot, so a second one gives the
        // same labels and conflicts); it does not when every edge is straight.
        if all_edges_straight(
            &snapshot,
            &snapshot.straight_edges.iter().cloned().collect(),
        ) {
            labels::decorate(&mut routed);
        }
        let mut repaired = finish(routed)?;
        // `finish` changes nothing that the decoration reads when every edge is orthogonal and none is straight: no straight
        // segment is applied, no orthogonal route improved, and it only adds capability diagnostics that the decoration
        // listed already.
        if !(repaired.straight_edges.is_empty()
            && styles::only_orthogonal(&repaired.graph, &repaired.options))
        {
            labels::decorate(&mut repaired);
        }
        if repaired.route_conflicts.len() < snapshot.route_conflicts.len() {
            snapshot = repaired;
        }
        // Not under single pass (constructed once, without later correction, ADR 0016): routing the whole drawing again
        // with both engines found nothing better on the measured views (their output is the same without it) and took
        // 42 s on a toggle with 481 routes that crossed container borders, for the same 6 conflicts
        // (benchmarks/results/single-pass-without-engine-choice-20261112.md); the conflicts are reported.
        if whole_reroute
            && engine_choice_fits
            && !snapshot.route_conflicts.is_empty()
            && !keeps_routes(&snapshot)
        {
            if let Some(better) = engine_choice::improve(graph, previous, &snapshot, &finish)? {
                return Ok((better, stages));
            }
        }
    }
    finish(snapshot).map(|mut snapshot| {
        if too_much_work && !snapshot.route_conflicts.is_empty() {
            // The count of conflicts is left out: in a view with bus lines they belong to a drawing the bus lines replace (#156).
            snapshot.layout_diagnostics.push(format!(
                "Engine choice not tried: routing the drawing again with both engines would take too long (estimated work {} above {}); the remaining conflicts are reported in the routing issues",
                engine_choice::work(&snapshot),
                engine_choice::MAX_REROUTE_WORK
            ));
        }
        (snapshot, stages)
    })
}

/// Provisional (`incrementalPatch`): the routes of `snapshot` the second pass may route again, by edge id: those the earlier
/// drawing did not have. A route the edit only carried along or repaired keeps what the local routing gave it.
fn touched_routes(snapshot: &Snapshot, earlier: &Snapshot) -> BTreeSet<String> {
    let before: BTreeSet<&str> = earlier.routes.iter().map(|r| r.id.as_str()).collect();
    snapshot
        .routes
        .iter()
        .filter(|r| !before.contains(r.id.as_str()))
        .map(|r| r.id.clone())
        .collect()
}

/// Whether the routes in conflict are reported rather than answered by routing the whole drawing again with both engines:
/// under single pass, and on a view with backbone buses that fell back from it. Such a view never had that second choice
/// (its options kept `singlePass` through a fallback, #205).
fn keeps_routes(snapshot: &Snapshot) -> bool {
    snapshot.options.single_pass || retries_single_pass(snapshot)
}

/// Provisional (#150): whether routing the conflicting routes of `snapshot` again could change nothing but those routes,
/// in a view whose buses all become lines (`compute_counted_buses`). Every condition names a way the routes would reach the
/// result.
fn undrawn_routes(snapshot: &Snapshot, engine_choice_fits: bool) -> bool {
    let options = &snapshot.options;
    // Every route is the tap of a bus node: the lines are drawn from the boxes (`bus_line::bars_to_lines`), not from it.
    bus_line::only_taps(&snapshot.graph)
        // The engine choice behind the second routing judges the drawings with these routes and may replace the drawing.
        && (keeps_routes(snapshot) || !engine_choice_fits)
        // Edge and port labels are placed beside the routes, clear of all of them.
        && options.port_labels.is_empty()
        && options.edge_end_labels.is_empty()
        && !options
            .edge_labels
            .contains_key(arqlet_model::AGGREGATE_LABEL_KEY)
        && !snapshot
            .graph
            .edges
            .iter()
            .any(|e| options.edge_labels.contains_key(&e.id))
        // A port spacing that cannot be reached is reported with the routes' issues, which routing again derives anew.
        && options.min_port_spacing <= 0.
        // Another routing style changes how the routes are finished (straight segments, fans drawn as buses).
        && snapshot.straight_edges.is_empty()
        && styles::only_orthogonal(&snapshot.graph, options)
        // Shared tracks may end in a fallback that lays the view out again.
        && options.shared_tracks.is_none()
}

/// The steps that give a complete layout its drawn routes, labels and diagnostics. The port search uses the same steps for
/// every candidate, so a candidate is judged on what would be drawn.
fn finish(mut snapshot: Snapshot) -> Result<Snapshot, String> {
    // Provisional (phase timings, #880): the styled edges' steps are the `edgeStyles` phase; the buses drawn again below
    // are counted by `buses`, so the two do not overlap.
    let mut styled = 0;
    let started = stage_timer_start();
    let straight = styles::plan_straight_edges(&snapshot)?;
    styles::apply_straight_edges(&mut snapshot, &straight)?;
    // The legacy improvement would replace the channel router's routes; the channel engine keeps its own.
    if snapshot.options.routing_engine != RoutingEngine::Channel {
        styles::route_orthogonal_around(
            &mut snapshot,
            &straight,
            &|| false,
            &mut arqlet_routing::channel::SearchCounters::default(),
        )
        .map_err(|_| "uninterrupted search was interrupted".to_string())?;
    }
    styled += elapsed_nanos(started);
    // The labels and the route diagnostics were derived from the routes before the straight segments replaced them. With
    // straight edges they are derived again from the drawn routes, and the buses are drawn again on the orthogonal routes that
    // were routed anew. Without, nothing changes.
    if !straight.is_empty() {
        labels::decorate(&mut snapshot);
        apply_buses(&mut snapshot);
    }
    let started = stage_timer_start();
    for diagnostic in styles::capability_diagnostics(&snapshot) {
        if !snapshot.routing_issues.contains(&diagnostic) {
            snapshot.routing_issues.push(diagnostic);
        }
    }
    styled += elapsed_nanos(started);
    arqlet_model::clock::add(arqlet_model::clock::Phases {
        edge_styles: styled as f64 / 1e6,
        ..Default::default()
    });
    Ok(snapshot)
}

/// The Optimize-time crossing step (P3): routes that cross each other are separated by the side search. Returns the better
/// drawing, or `None` when nothing is better. Not part of the layout; refinement calls it on its final drawing.
pub fn relieve_crossings(snapshot: &Snapshot) -> Result<Option<Snapshot>, String> {
    engine_choice::relieve(snapshot, &finish)
}

pub fn refine(graph: &Graph) -> Result<Snapshot, String> {
    uninterrupted(compute_mode(
        graph,
        None,
        &BTreeSet::new(),
        1,
        &LayoutOptions::default(),
        &mut Run::new(&|| false),
    ))
}
/// Upper bound of port-sizing rounds. Each round only grows leaves, so the loop is finite.
const PORT_SIZING_ROUNDS: usize = 4;

/// Computes a view. With `single_pass_auto`, a single pass that fails is computed again with the other pipeline from a fresh
/// start, so that this drawing is the one it would be without the option, and the reason is reported. Any failure counts, not
/// only the known unsupported cases: a failure of the other pipeline is then the error the caller sees.
fn compute_mode(
    graph: &Graph,
    previous: Option<&Snapshot>,
    dirty: &BTreeSet<String>,
    optimize: usize,
    options: &LayoutOptions,
    run: &mut Run,
) -> Result<Snapshot, Abort> {
    // Provisional (`isolatedGridFrom`): the areas whose unlinked children reach the threshold get the grid.
    let gridded;
    let options = match options.isolated_grid_threshold() {
        Some(from) if options.isolated_grid_areas.is_empty() => {
            gridded = LayoutOptions {
                isolated_grid_areas: isolated_grid_areas(graph, from),
                ..options.clone()
            };
            &gridded
        }
        _ => options,
    };
    // Provisional: the edges of bus lines turned for the layering, so the bus network reads as a tree (`bus_line::orient`).
    // The roots found on the source graph (`LayoutOptions::bus_roots`), else those of the earlier layout.
    let kept_roots = if options.bus_roots.is_empty() {
        previous.map_or(&[][..], |p| p.bus_taps.roots.as_slice())
    } else {
        options.bus_roots.as_slice()
    };
    if let Some((oriented, flipped, roots, _)) = count_buses(|| bus_line::orient(graph, kept_roots))
    {
        let mut snapshot = compute_mode_buses(&oriented, previous, dirty, optimize, options, run)?;
        count_buses(|| bus_line::restore(&mut snapshot, graph, &flipped));
        snapshot.bus_taps.roots = roots;
        return Ok(snapshot);
    }
    compute_mode_buses(graph, previous, dirty, optimize, options, run)
}

fn compute_mode_buses(
    graph: &Graph,
    previous: Option<&Snapshot>,
    dirty: &BTreeSet<String>,
    optimize: usize,
    options: &LayoutOptions,
    run: &mut Run,
) -> Result<Snapshot, Abort> {
    // Backbone buses take part in the layout as virtual nodes (`bus_layout`); the result is given back in the canonical graph.
    if let Some((expanded, mut expanded_options, expansion)) =
        count_buses(|| bus_layout::expand(graph, options))
    {
        // Such a view asks for single pass at every layout while `singlePassAuto` is on, also where the drawing it continues
        // fell back, whose options say so: an edit that removes the reason gets single pass again. Other views stay on the
        // pipeline that drew them until the next import or `configure`; these never did (#205).
        if fell_back(options) {
            expanded_options.abstract_routing = true;
            expanded_options.single_pass = true;
        }
        let earlier = previous.map(|p| count_buses(|| bus_layout::expand_previous(p, &expanded)));
        let snapshot = compute_mode_plain(
            &expanded,
            earlier.as_ref(),
            dirty,
            optimize,
            &expanded_options,
            run,
        )?;
        let mut snapshot =
            count_buses(|| bus_layout::collapse(snapshot, graph, options, &expansion));
        apply_buses(&mut snapshot);
        return Ok(snapshot);
    }
    compute_mode_plain(graph, previous, dirty, optimize, options, run)
}

/// The areas (`ISOLATED_GRID_ROOT` for the top level) with at least `from` children that no edge joins to another child of
/// the area: an edge joins the two children of its ends' lowest common container (none when one end holds the other).
fn isolated_grid_areas(graph: &Graph, from: usize) -> BTreeSet<String> {
    let parent: BTreeMap<&str, Option<&str>> = graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    fn path<'a>(parent: &BTreeMap<&'a str, Option<&'a str>>, id: &'a str) -> Vec<&'a str> {
        let mut out = vec![id];
        let mut at = parent.get(id).copied().flatten();
        while let Some(p) = at {
            out.push(p);
            at = parent.get(p).copied().flatten();
        }
        out.reverse();
        out
    }
    let mut linked: BTreeSet<&str> = BTreeSet::new();
    for edge in &graph.edges {
        let Some(target) = edge.target.as_deref() else {
            continue;
        };
        if edge.source == target
            || !parent.contains_key(edge.source.as_str())
            || !parent.contains_key(target)
        {
            continue;
        }
        let (a, b) = (path(&parent, &edge.source), path(&parent, target));
        let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
        if common < a.len() && common < b.len() {
            linked.insert(a[common]);
            linked.insert(b[common]);
        }
    }
    let mut unlinked: BTreeMap<&str, usize> = BTreeMap::new();
    for node in &graph.nodes {
        if !linked.contains(node.id.as_str()) {
            *unlinked
                .entry(
                    node.parent_id
                        .as_deref()
                        .unwrap_or(arqlet_model::ISOLATED_GRID_ROOT),
                )
                .or_default() += 1;
        }
    }
    unlinked
        .into_iter()
        .filter(|(_, n)| *n >= from)
        .map(|(area, _)| area.to_string())
        .collect()
}

/// Provisional (#884): the work of a layout (or of a part of it) that the `layoutWorkBudget` counts: repair scans, router
/// steps and octilinear refinement units, each against the same number. Added in a fixed order, so that a layout whose parts
/// ran on any number of threads is refused alike.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorkSpent {
    pub repair: u64,
    pub repair_capped: bool,
    pub routing: u64,
    pub routing_capped: bool,
    pub refine: u64,
    pub refine_capped: bool,
}

impl WorkSpent {
    pub fn of(search: &SearchCounters) -> Self {
        WorkSpent {
            repair: search.repair_scans,
            repair_capped: search.repair_capped,
            // The channel router's steps and the constructor's cells and transitions (the work of the layered pipeline).
            routing: search
                .router_steps()
                .saturating_add(search.construction.steps()),
            routing_capped: search.construction.exhausted,
            refine: search.refine_units,
            refine_capped: search.refine_capped,
        }
    }

    pub fn add(&mut self, other: &WorkSpent) {
        self.repair = self.repair.saturating_add(other.repair);
        self.repair_capped |= other.repair_capped;
        self.routing = self.routing.saturating_add(other.routing);
        self.routing_capped |= other.routing_capped;
        self.refine = self.refine.saturating_add(other.refine);
        self.refine_capped |= other.refine_capped;
    }

    /// The refusal text when this work reached `budget` in a phase (the first of repair, placement, routing that did).
    pub fn refusal(&self, budget: u64) -> Option<String> {
        if self.repair_capped || self.repair > budget {
            Some(format!(
                "layoutWorkBudget: reached in repair: {} scans of {budget}",
                self.repair
            ))
        } else if self.refine_capped || self.refine > budget {
            Some(format!(
                "layoutWorkBudget: reached in placement: {} refinement units of {budget}",
                self.refine
            ))
        } else if self.routing_capped || self.routing > budget {
            Some(format!(
                "layoutWorkBudget: reached in routing: {} steps of {budget}",
                self.routing
            ))
        } else {
            None
        }
    }
}

/// Provisional (#884): the phase, the work and the budget of a refusal text of `WorkSpent::refusal` (it may follow a prefix
/// such as `container x: `), so that a host can tell a refusal for the budget from any other error.
pub fn work_budget_refusal(message: &str) -> Option<(String, u64, u64)> {
    let rest = &message
        [message.find("layoutWorkBudget: reached in ")? + "layoutWorkBudget: reached in ".len()..];
    let (phase, rest) = rest.split_once(": ")?;
    let (work, rest) = rest.split_once(' ')?;
    let budget = rest.rsplit_once(" of ")?.1.trim();
    Some((phase.to_string(), work.parse().ok()?, budget.parse().ok()?))
}

fn compute_mode_plain(
    graph: &Graph,
    previous: Option<&Snapshot>,
    dirty: &BTreeSet<String>,
    optimize: usize,
    options: &LayoutOptions,
    run: &mut Run,
) -> Result<Snapshot, Abort> {
    if !(options.single_pass_auto && options.single_pass) {
        return compute_requested(graph, previous, dirty, optimize, options, run);
    }
    // An empty graph has no plan for single pass to construct, and nothing to report: it is laid out by the other
    // pipeline (an empty drawing) and keeps the requested options, so that the next edit tries single pass again.
    if graph.nodes.is_empty() {
        let other = LayoutOptions {
            abstract_routing: false,
            single_pass: false,
            ..options.clone()
        };
        let mut snapshot = compute_requested(graph, previous, dirty, optimize, &other, run)?;
        snapshot.options = options.clone();
        return Ok(snapshot);
    }
    let reason = if let Some(reason) = single_pass_cannot_run(graph, options) {
        reason
    } else {
        let earlier = run.earlier.clone();
        let attempt_started = stage_timer_start();
        match compute_requested(graph, previous, dirty, optimize, options, run) {
            // A declined local toggle is the runtime's to answer (it lays the view out as before), not a reason to leave
            // single pass.
            Err(Abort::Failed(reason))
                if reason.starts_with(LOCAL_TOGGLE_DECLINED)
                    || reason.starts_with(SECOND_GATE_OVER)
                    || reason == PLANS_ONLY =>
            {
                return Err(Abort::Failed(reason))
            }
            Err(Abort::Failed(reason)) => {
                // Provisional (phase timings, #880): the attempt's stage times go with its counters; its time is `abandoned`.
                arqlet_model::clock::add(arqlet_model::clock::Phases {
                    abandoned: elapsed_nanos(attempt_started) as f64 / 1e6,
                    ..Default::default()
                });
                // Provisional (#884): the work spent and the limit of the failed attempt stay, so that the fallback is
                // refused when the two together use the `layoutWorkBudget`.
                let spent = options
                    .layout_work_budget
                    .map(|_| std::mem::take(&mut run.search));
                *run = Run {
                    earlier,
                    ..Run::new(run.stop)
                };
                if let Some(spent) = spent {
                    run.search = spent;
                }
                reason
            }
            outcome => return outcome,
        }
    };
    let other = LayoutOptions {
        abstract_routing: false,
        single_pass: false,
        ..options.clone()
    };
    let mut snapshot = compute_requested(graph, previous, dirty, optimize, &other, run)?;
    snapshot
        .layout_diagnostics
        .push(format!("Single pass was not used: {reason}"));
    Ok(snapshot)
}

/// Experimental (`regionPorts`): the areas that hold an element with fixed sub-places (a region's explicit border ports) take
/// the hierarchical order as it is: the placement's own ordering sees every element at its middle and would undo the order
/// the sub-places gave. Nothing changes without such elements.
fn fix_areas_with_ports(
    plans: &mut layered_plan::LayeredPlans,
    fixed: &BTreeMap<String, BTreeMap<String, f64>>,
    parent_of: &BTreeMap<String, String>,
) {
    for element in fixed.keys() {
        if let Some(plan) = parent_of.get(element).and_then(|area| plans.get_mut(area)) {
            plan.fixed = true;
        }
    }
}

/// Why single pass cannot run on this graph, where the graph already says so. Without this check the attempt fails only after
/// its placement, which on a view with organic areas costs as much as the layout that follows
/// (benchmarks/results/single-pass-auto-20261107.md). An area that chooses its direction is left to the attempt: its sense and
/// axis are known only after its placement.
fn single_pass_cannot_run(graph: &Graph, options: &LayoutOptions) -> Option<String> {
    if !graph.routing_laid_out_orthogonally(options.single_pass_polyline)
        && !options.single_pass_mixed
    {
        return Some("Routing completion requires the legacy router and unbundled default orthogonal routing".into());
    }
    let containers: BTreeSet<&str> = graph
        .nodes
        .iter()
        .filter_map(|node| node.parent_id.as_deref())
        .collect();
    // Mixed axes are taken (ADR 0017 with amendment A): over five seeds every one of the 11 mixed datasets is better than the
    // refined default (benchmarks/results/single-pass-idle-20261108.md).
    for area in std::iter::once(None).chain(containers.into_iter().map(Some)) {
        match graph.area_mode(area) {
            Ok(Mode::Orientation(orientation)) => {
                if orientation.reversed() {
                    return Some(
                        "Fixed-order channel growth requires positive flow directions".into(),
                    );
                }
            }
            Ok(Mode::Chooser(_)) | Err(_) => {}
            // With `singlePassMixed`, areas without a fixed flow keep their own placement (organic, tree, radial).
            Ok(_) if options.single_pass_mixed => {}
            Ok(_) => {
                return Some("Abstract routing requires unflattened hierarchical placement and default orthogonal routing without a view budget".into());
            }
        }
    }
    None
}

/// Computes a view with the given options. With a minimum port spacing, leaves grow until each side has room for its ports.
fn compute_requested(
    graph: &Graph,
    previous: Option<&Snapshot>,
    dirty: &BTreeSet<String>,
    optimize: usize,
    options: &LayoutOptions,
    run: &mut Run,
) -> Result<Snapshot, Abort> {
    let requested_options = options;
    // `pinsInSinglePass`: the layout runs without the pins, which become places the arrangement holds (`pinned`). Their
    // bands are those of the drawing it continues, or of a layout without them.
    let unpinned;
    let mut places = pinned::Places::new();
    let options = if pinned::applies(graph, options) {
        unpinned = LayoutOptions {
            pins: Default::default(),
            ..options.clone()
        };
        let computed;
        let reference = match previous.filter(|p| pinned::covers(p, graph, &requested_options.pins))
        {
            Some(drawing) => drawing,
            None => {
                let mut reference_run = Run {
                    earlier: run.earlier.clone(),
                    ..Run::new(run.stop)
                };
                reference_run.search.step_limit = requested_options.layout_work_budget;
                computed = compute_requested(
                    graph,
                    None,
                    &BTreeSet::new(),
                    optimize,
                    &unpinned,
                    &mut reference_run,
                )?;
                // Provisional (#884): the reference drawing's work counts against the budget of the layout.
                if requested_options.layout_work_budget.is_some() {
                    run.search.absorb_budget_work(&reference_run.search);
                }
                &computed
            }
        };
        places = pinned::places(graph, reference, &requested_options.pins);
        &unpinned
    } else {
        options
    };
    let pinned_nodes = !places.is_empty();
    run.pins = std::rc::Rc::new(places);
    let (selected_options, layout_diagnostics) =
        select_pipeline(graph, options).map_err(Abort::from)?;
    if options.single_pass && !options.abstract_routing {
        return Err(Abort::Failed("singlePass requires abstractRouting".into()));
    }
    if options.abstract_routing
        && (!selected_options.layered_construction
            || !selected_options.hierarchical_ordering
            || options.global_layering
            || options.visible_node_budget != 0
            || options.edge_routing.is_some())
    {
        return Err(Abort::Failed(
            "Abstract routing requires unflattened hierarchical placement and default orthogonal routing without a view budget"
                .into(),
        ));
    }
    let mut snapshot =
        compute_mode_selected(graph, previous, dirty, optimize, &selected_options, run)?;
    snapshot.options = requested_options.clone();
    snapshot.layout_diagnostics.extend(layout_diagnostics);
    // Provisional (#773): a layer hint in an area that is not laid out in layers has no effect, and the answer says so.
    for id in requested_options.layer_hints.keys() {
        let Some(node) = graph.nodes.iter().find(|n| &n.id == id) else {
            continue;
        };
        if !matches!(
            direction_for(graph, node.parent_id.as_deref()),
            Mode::Orientation(_) | Mode::Chooser(_)
        ) {
            snapshot.layout_diagnostics.push(format!(
                "Layer hint of {id} ignored: its container is not laid out in layers"
            ));
        }
    }
    if pinned_nodes {
        snapshot
            .layout_diagnostics
            .extend(pinned::diagnostics(&snapshot, &requested_options.pins));
    }
    Ok(snapshot)
}

fn compute_mode_selected(
    graph: &Graph,
    previous: Option<&Snapshot>,
    dirty: &BTreeSet<String>,
    optimize: usize,
    options: &LayoutOptions,
    run: &mut Run,
) -> Result<Snapshot, Abort> {
    // Experimental (plan section 4a, port slots): the ports of a node side keep at least a track apart, so that the routes
    // from the sections do not start or end closer than the track spacing; the leaves grow to the ports they have.
    let spacing = if options.layered_construction {
        options.min_port_spacing.max(options.track_spacing)
    } else {
        options.min_port_spacing
    };
    if spacing <= 0. {
        return compute_once(
            graph,
            previous,
            dirty,
            optimize,
            options,
            &BTreeMap::new(),
            run,
        );
    }
    // An edit with the layered construction keeps the port slots of the drawing it continues (sized from its ports), so it
    // stays a local edit.
    if let Some(p) = previous.filter(|_| options.layered_construction) {
        let containers: BTreeSet<&str> = graph
            .nodes
            .iter()
            .filter_map(|n| n.parent_id.as_deref())
            .collect();
        // Only nodes of this graph are read from it (`minimum.get(parent)` of a node's own box): the ports of nodes the graph
        // no longer has are left out, which a drawing that lost most of its nodes would else read in full.
        let present: BTreeSet<&str> = graph.nodes.iter().map(|n| n.id.as_str()).collect();
        let minimum: BTreeMap<String, (f64, f64)> =
            port_demand_of(p, spacing, |id| present.contains(id))
                .into_iter()
                .filter(|(id, _)| !containers.contains(id.as_str()))
                .collect();
        return compute_once(graph, previous, dirty, optimize, options, &minimum, run);
    }
    // Sizing needs complete placement: a cached box from before a minimum would hide a violation.
    let containers: BTreeSet<&str> = graph
        .nodes
        .iter()
        .filter_map(|n| n.parent_id.as_deref())
        .collect();
    let empty = BTreeSet::new();
    let mut minimum: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    let mut snapshot = compute_once(graph, None, &empty, optimize, options, &minimum, run)?;
    for _ in 0..PORT_SIZING_ROUNDS {
        let mut grew = false;
        for (id, (width, height)) in port_demand(&snapshot, spacing) {
            if containers.contains(id.as_str()) {
                continue;
            }
            let Some(current) = snapshot.boxes.get(&id) else {
                continue;
            };
            if current.width + 1e-9 < width || current.height + 1e-9 < height {
                let entry = minimum.entry(id).or_insert((0., 0.));
                entry.0 = entry.0.max(width);
                entry.1 = entry.1.max(height);
                grew = true;
            }
        }
        if !grew {
            break;
        }
        snapshot = compute_once(graph, None, &empty, optimize, options, &minimum, run)?;
    }
    // Anything still below its demand is reported, not hidden (the spacing the layered construction adds is not reported).
    if options.min_port_spacing <= 0. {
        return Ok(snapshot);
    }
    let unmet: Vec<String> = port_demand(&snapshot, spacing)
        .into_iter()
        .filter(|(id, (width, height))| {
            !containers.contains(id.as_str())
                && snapshot
                    .boxes
                    .get(id)
                    .is_some_and(|b| b.width + 1e-9 < *width || b.height + 1e-9 < *height)
        })
        .map(|(id, _)| id)
        .collect();
    for id in unmet {
        snapshot
            .routing_issues
            .push(format!("Port spacing at node {id} cannot be reached"));
    }
    Ok(snapshot)
}

/// Minimum leaf size that gives each side room for its ports: (slots + 1) × spacing along that side,
/// which is exactly the spacing that port placement produces.
/// The pinned children of an area, as the centres they take in the area's frame (a pin is the top-left corner).
/// The children a force-directed drag may move: the changed children and their graph neighbours within `DRAG_HOPS` hops.
const DRAG_HOPS: usize = 2;

fn drag_region(
    ids: &[String],
    links: &BTreeSet<(String, String)>,
    dirty: &BTreeSet<String>,
) -> BTreeSet<String> {
    let mut region: BTreeSet<String> = ids
        .iter()
        .filter(|id| dirty.contains(*id))
        .cloned()
        .collect();
    for _ in 0..DRAG_HOPS {
        let reached: Vec<String> = links
            .iter()
            .flat_map(|(a, b)| {
                let mut pairs = Vec::new();
                if region.contains(a) {
                    pairs.push(b.clone());
                }
                if region.contains(b) {
                    pairs.push(a.clone());
                }
                pairs
            })
            .collect();
        region.extend(reached);
    }
    region
}

fn organic_fixed(
    options: &LayoutOptions,
    children: &[&Node],
    sizes: &BTreeMap<String, (f64, f64)>,
) -> BTreeMap<String, (f64, f64)> {
    children
        .iter()
        .filter_map(|n| {
            let p = options.pins.get(&n.id)?;
            let (w, h) = sizes[&n.id];
            Some((n.id.clone(), (p.x + w / 2., p.y + h / 2.)))
        })
        .collect()
}

/// Provisional (#1040): places the labels the options ask for (`edgeLabels`, `bundleLabels`, `portLabels`, `nodeText`) in the free
/// space of the drawing `snapshot` holds, as it is: no box, port or route moves. A label that finds no place is reported in
/// the routing issues (and by the scene's `labelsOmitted`).
pub fn place_labels_in_place(snapshot: &mut Snapshot) {
    labels::decorate(snapshot);
}

/// Provisional (#772): renews the declared ports without an edge after a change of `appearance.declaredPorts` (no relayout).
pub fn refresh_declared_ports(snapshot: &mut Snapshot) {
    labels::refresh_declared_ports(snapshot);
}

fn port_demand(snapshot: &Snapshot, spacing: f64) -> BTreeMap<String, (f64, f64)> {
    port_demand_of(snapshot, spacing, |_| true)
}

/// `port_demand` of the nodes `wanted` names only (the ports of the others are not read).
fn port_demand_of(
    snapshot: &Snapshot,
    spacing: f64,
    wanted: impl Fn(&str) -> bool,
) -> BTreeMap<String, (f64, f64)> {
    // Distinct positions per side: bundle members share their leader's port and need no extra room.
    let mut slots: BTreeMap<(&str, u8), BTreeSet<u64>> = BTreeMap::new();
    for port in snapshot
        .resolved_ports
        .iter()
        // A declared port no edge uses (#772) takes no room.
        .filter(|p| !p.endpoint.is_empty() && wanted(p.node_id.as_str()))
    {
        let along = match port.side {
            PortSide::Left | PortSide::Right => port.position.y,
            PortSide::Top | PortSide::Bottom => port.position.x,
        };
        slots
            .entry((port.node_id.as_str(), port.side as u8))
            .or_default()
            .insert(along.to_bits());
    }
    let nodes: BTreeSet<&str> = snapshot
        .resolved_ports
        .iter()
        .filter(|p| !p.endpoint.is_empty() && wanted(p.node_id.as_str()))
        .map(|p| p.node_id.as_str())
        .collect();
    let count = |node: &str, side: PortSide| {
        slots
            .get(&(node, side as u8))
            .map_or(0, |positions| positions.len())
    };
    nodes
        .into_iter()
        .map(|node| {
            // Left and right ports run along the height; top and bottom ports along the width.
            let along_height = count(node, PortSide::Left).max(count(node, PortSide::Right));
            let along_width = count(node, PortSide::Top).max(count(node, PortSide::Bottom));
            (
                node.to_string(),
                (
                    (along_width + 1) as f64 * spacing,
                    (along_height + 1) as f64 * spacing,
                ),
            )
        })
        .collect()
}

/// Free positioning inside the raster: within each layer, a node slides across the layer towards the
/// median centre of its linked nodes. Neighbours keep their order and a gap, so nothing overlaps, and
/// the arrangement's extent is kept. Three sweeps; the default keeps the packed positions.
/// A continued area within a node budget: the children keep their earlier places; each child whose size changed moves the
/// other children whose boxes lie wholly right of its earlier box on by its change in width, and those wholly below it by
/// its change in height (the dummies of the area's plan likewise), so that nothing that did not overlap overlaps. The area
/// grows by what its content grew beyond its earlier extent. Returns the area's size.
fn push_grown(
    parent: Option<&str>,
    children: &[&Node],
    sizes: &BTreeMap<String, (f64, f64)>,
    boxes: &mut BTreeMap<String, Rect>,
    plans: &mut layered_plan::LayeredPlans,
    fresh: &NewChildren,
) -> (f64, f64) {
    // Provisional (`incrementalPatch`): children without an earlier box are new; they are placed after the others have
    // been pushed, next to the children they link to.
    let (old, new): (Vec<&Node>, Vec<&Node>) = children
        .iter()
        .copied()
        .partition(|c| boxes.contains_key(&c.id));
    let children = &old[..];
    let mut rects: BTreeMap<String, Rect> = children
        .iter()
        .map(|c| (c.id.clone(), boxes[&c.id].clone()))
        .collect();
    let extent = |rects: &BTreeMap<String, Rect>| {
        rects.values().fold((0f64, 0f64), |(w, h), r| {
            (w.max(r.x + r.width), h.max(r.y + r.height))
        })
    };
    let before = extent(&rects);
    let area = parent.unwrap_or("<root>").to_string();
    for child in children {
        let r = rects[&child.id].clone();
        let (width, height) = sizes[&child.id];
        let (mut dw, mut dh) = (width - r.width, height - r.height);
        if dw.abs() < 1e-9 && dh.abs() < 1e-9 {
            continue;
        }
        // `localToggle`: only a child that got no larger lets the others close up. One that grew in one direction and
        // shrank in the other (a wide container opened over a small box) pushes by its growth and leaves the room it freed.
        if fresh.close_up && (dw > 1e-9 || dh > 1e-9) {
            dw = dw.max(0.);
            dh = dh.max(0.);
        }
        let push = |other: &mut Rect| {
            if other.x >= r.x + r.width - 1e-9 {
                other.x += dw;
            }
            if other.y >= r.y + r.height - 1e-9 {
                other.y += dh;
            }
        };
        // `localToggle`: a child that got smaller (a container closed) lets the others close up, the inverse of the push, when
        // that overlaps nothing; else it leaves its room and the others stay.
        if fresh.close_up && (dw < -1e-9 || dh < -1e-9) {
            let mut closed = rects.clone();
            for (id, other) in closed.iter_mut() {
                if id != &child.id {
                    push(other);
                }
            }
            let own = closed.get_mut(&child.id).expect("a child of the area");
            own.width = width;
            own.height = height;
            if !any_overlap(&closed) {
                rects = closed;
                if let Some(plan) = plans.get_mut(&area) {
                    for d in plan.dummies.values_mut() {
                        push(d);
                    }
                }
            } else {
                let own = rects.get_mut(&child.id).expect("a child of the area");
                own.width = width;
                own.height = height;
            }
            continue;
        }
        for (id, other) in rects.iter_mut() {
            if id != &child.id {
                push(other);
            }
        }
        if let Some(plan) = plans.get_mut(&area) {
            for d in plan.dummies.values_mut() {
                push(d);
            }
        }
        let own = rects.get_mut(&child.id).expect("a child of the area");
        own.width = width;
        own.height = height;
    }
    for child in &new {
        let (width, height) = sizes[&child.id];
        let at = free_place(
            &rects,
            (width, height),
            fresh.anchors.get(&child.id),
            fresh.gap,
        );
        rects.insert(
            child.id.clone(),
            Rect {
                x: at.0,
                y: at.1,
                width,
                height,
            },
        );
    }
    let after = extent(&rects);
    let earlier = parent
        .and_then(|p| boxes.get(p))
        .map(|b| (b.width, b.height))
        .unwrap_or(before);
    boxes.extend(rects);
    if fresh.close_up {
        // The area follows its content in both directions.
        return (
            (earlier.0 + (after.0 - before.0)).max(0.),
            (earlier.1 + (after.1 - before.1)).max(0.),
        );
    }
    (
        earlier.0 + (after.0 - before.0).max(0.),
        earlier.1 + (after.1 - before.1).max(0.),
    )
}

/// Whether two of the boxes overlap (a shared edge does not count). Sorted along x; deterministic.
fn any_overlap(rects: &BTreeMap<String, Rect>) -> bool {
    let mut by_x: Vec<&Rect> = rects.values().collect();
    by_x.stable_sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    for (i, a) in by_x.iter().enumerate() {
        for b in &by_x[i + 1..] {
            if b.x >= a.x + a.width - 1e-9 {
                break;
            }
            if b.y < a.y + a.height - 1e-9 && a.y < b.y + b.height - 1e-9 {
                return true;
            }
        }
    }
    false
}

/// Provisional (`incrementalPatch`): what `push_grown` needs to place children that have no earlier box: for each, the
/// siblings it links to (ids of children of the same area), and the clear gap to leave around a box.
#[derive(Default)]
struct NewChildren {
    anchors: BTreeMap<String, Vec<String>>,
    gap: f64,
    /// `localToggle`: a child that got smaller (a container closed) lets the others close up (and the area shrink) when that
    /// overlaps nothing.
    close_up: bool,
}

/// Provisional (`incrementalPatch`): the place of a new child of size `size` among the boxes `rects` of its area: the free
/// slot next to a box it links to that lies closest to the middle of those boxes (a gap clear on every side, along each
/// side of each linked box and shifted along it by whole box sizes), else below the area's content. Deterministic: the
/// candidates come in a fixed order and the first of the smallest distance wins. Never overlaps a box of `rects`.
fn free_place(
    rects: &BTreeMap<String, Rect>,
    size: (f64, f64),
    anchors: Option<&Vec<String>>,
    gap: f64,
) -> (f64, f64) {
    let (w, h) = size;
    let origin = rects
        .values()
        .fold((f64::MAX, f64::MAX), |(x, y), r| (x.min(r.x), y.min(r.y)));
    let origin = if rects.is_empty() { (0., 0.) } else { origin };
    let free = |x: f64, y: f64| {
        x >= origin.0 - 1e-9
            && y >= origin.1 - 1e-9
            && rects.values().all(|r| {
                x + w + gap <= r.x + 1e-9
                    || r.x + r.width + gap <= x + 1e-9
                    || y + h + gap <= r.y + 1e-9
                    || r.y + r.height + gap <= y + 1e-9
            })
    };
    let linked: Vec<&Rect> = anchors
        .map(|a| a.iter().filter_map(|id| rects.get(id)).collect())
        .unwrap_or_default();
    if !linked.is_empty() {
        let n = linked.len() as f64;
        let mid = (
            linked.iter().map(|r| r.x + r.width / 2.).sum::<f64>() / n,
            linked.iter().map(|r| r.y + r.height / 2.).sum::<f64>() / n,
        );
        let mut best: Option<(f64, (f64, f64))> = None;
        for a in &linked {
            for k in [0i32, 1, -1, 2, -2, 3, -3] {
                let along_x = a.x + k as f64 * (w + gap);
                let along_y = a.y + k as f64 * (h + gap);
                let slots = [
                    (a.x + a.width + gap, along_y),
                    (a.x - w - gap, along_y),
                    (along_x, a.y + a.height + gap),
                    (along_x, a.y - h - gap),
                ];
                for (x, y) in slots {
                    if !free(x, y) {
                        continue;
                    }
                    let d = (x + w / 2. - mid.0).p_hypot(y + h / 2. - mid.1);
                    if best.as_ref().is_none_or(|(b, _)| d < *b - 1e-9) {
                        best = Some((d, (x, y)));
                    }
                }
            }
        }
        if let Some((_, at)) = best {
            return at;
        }
    }
    // No linked sibling (its links leave the area, or it has none): the free slot inside the content's extent that lies
    // nearest to the content's middle, scanned on a grid of 12 units; a slot there keeps the area as it is.
    if linked.is_empty() && !rects.is_empty() {
        let (right, bottom) = rects.values().fold((origin.0, origin.1), |(x, y), r| {
            (x.max(r.x + r.width), y.max(r.y + r.height))
        });
        let mid = ((origin.0 + right) / 2., (origin.1 + bottom) / 2.);
        let mut best: Option<(f64, (f64, f64))> = None;
        let mut y = origin.1;
        while y + h <= bottom + 1e-9 {
            let mut x = origin.0;
            while x + w <= right + 1e-9 {
                if free(x, y) {
                    let d = (x + w / 2. - mid.0).p_hypot(y + h / 2. - mid.1);
                    if best.as_ref().is_none_or(|(b, _)| d < *b - 1e-9) {
                        best = Some((d, (x, y)));
                    }
                }
                x += 12.;
            }
            y += 12.;
        }
        if let Some((_, at)) = best {
            return at;
        }
    }
    // Below the content, at the middle of what it links to when that is known.
    let bottom = rects
        .values()
        .map(|r| r.y + r.height)
        .fold(origin.1, f64::max);
    let x = if linked.is_empty() {
        origin.0
    } else {
        let mid = linked.iter().map(|r| r.x + r.width / 2.).sum::<f64>() / linked.len() as f64;
        (mid - w / 2.).max(origin.0)
    };
    let mut at = (x, bottom + if rects.is_empty() { 0. } else { gap });
    // Right of anything the slot meets (a wide box below the content cannot be met: nothing lies below `bottom`).
    if !free(at.0, at.1) {
        at = (origin.0, bottom + gap);
    }
    at
}

/// Experimental (plan section 4a, step 4): widens every channel between neighbouring ranks to the tracks of its lane
/// changes and the margin from both ranks, moving the later ranks along the flow. Returns the total shift.
fn widen_channels(
    placed: &mut BTreeMap<String, Rect>,
    level_list: &[&Vec<id::Id>],
    links: &BTreeSet<(String, String)>,
    vertical: bool,
    options: &LayoutOptions,
    grid: f64,
) -> f64 {
    let margin = routing_params(options).clearance;
    let track = options.track_spacing;
    let main = |r: &Rect| {
        if vertical {
            (r.y, r.height)
        } else {
            (r.x, r.width)
        }
    };
    let centre = |r: &Rect| {
        if vertical {
            r.x + r.width / 2.
        } else {
            r.y + r.height / 2.
        }
    };
    let mut shift = 0.;
    let mut shifts = vec![0.; level_list.len()];
    for k in 0..level_list.len().saturating_sub(1) {
        let (this, next) = (level_list[k], level_list[k + 1]);
        let far = this
            .iter()
            .filter_map(|id| placed.get(id.as_str()))
            .map(|r| main(r).0 + main(r).1)
            .fold(f64::MIN, f64::max);
        let near = next
            .iter()
            .filter_map(|id| placed.get(id.as_str()))
            .map(|r| main(r).0)
            .fold(f64::MAX, f64::min);
        let spans: Vec<(f64, f64)> = links
            .iter()
            .filter(|(a, b)| this.iter().any(|x| x == a) && next.iter().any(|x| x == b))
            .filter_map(|(a, b)| Some((centre(placed.get(a)?), centre(placed.get(b)?))))
            .filter(|(a, b)| (a - b).abs() > 0.5)
            .collect();
        let mut order: Vec<usize> = (0..spans.len()).collect();
        order.stable_sort_by(|&i, &j| {
            (spans[i].0 + spans[i].1)
                .total_cmp(&(spans[j].0 + spans[j].1))
                .then(i.cmp(&j))
        });
        let (_, tracks) = constructive::track_slots(&spans, &order, track);
        let need = tracks as f64 * track + 2. * margin;
        shift += snap((need - (near - far)).max(0.), grid);
        shifts[k + 1] = shift;
    }
    for (k, ids) in level_list.iter().enumerate() {
        for id in ids.iter() {
            if let Some(r) = placed.get_mut(id.as_str()) {
                if vertical {
                    r.y += shifts[k];
                } else {
                    r.x += shifts[k];
                }
            }
        }
    }
    shift
}

/// Experimental (consistent layered pipeline): the places of the ports of the leaf children of `area` along their node sides
/// (from the side's start), by (edge, source end). A port lies on the side its chain leaves by (the chain begins at the leaf)
/// or enters by (it ends there); an edge without a chain in the area takes the flow side of its end. The ports of a side
/// follow the order of the next element on their chains (a container there at the place of the edge's border node in it),
/// then the edge id, and lie a track apart, centred on the side.
#[allow(clippy::too_many_arguments)]
/// `through_edges_once` without the edges the parent itself takes across its own parent (alternating axes over three levels):
/// the outer area goes first, since its decision does not depend on this one.
fn through_edges(
    graph: &Graph,
    index: &GraphIndex<'_>,
    plans: &layered_plan::LayeredPlans,
    area: &str,
    lists: (&[(String, Option<String>)], &[(String, Option<String>)]),
) -> BTreeSet<String> {
    let mut out = through_edges_once(graph, index, plans, area, lists);
    let middle = index
        .index_of(area)
        .and_then(|i| index.parents[i])
        .map(|i| index.nodes[i].id.as_str());
    if let (Some(middle), false) = (middle, out.is_empty()) {
        // The middle area's own edges across its parent, as it would find them (every edge counts as leaving and entering).
        let all: Vec<(String, Option<String>)> = out
            .iter()
            .map(|e| (e.clone(), Some(String::new())))
            .collect();
        let theirs = through_edges_once(graph, index, plans, middle, (&all, &all));
        out.retain(|e| !theirs.contains(e));
    }
    out
}

/// ADR 0017, amendment A3: the edges of `area` (a container whose flow runs across its parent's) that leave or enter the parent
/// too, into an area of `area`'s axis, on a side of the parent where `area` stands outermost in its rank (in the parent's plan
/// of the earlier pass, side nodes not counted). Empty without that plan.
fn through_edges_once(
    graph: &Graph,
    index: &GraphIndex<'_>,
    plans: &layered_plan::LayeredPlans,
    area: &str,
    (entering, leaving): (&[(String, Option<String>)], &[(String, Option<String>)]),
) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let parent_of = |id: &str| -> Option<&str> {
        index
            .index_of(id)
            .and_then(|i| index.parents[i])
            .map(|i| index.nodes[i].id.as_str())
    };
    let Some(middle) = parent_of(area) else {
        return out;
    };
    let above = parent_of(middle);
    let axis = |id: Option<&str>| match direction_for(graph, id) {
        Mode::Orientation(o) if !o.reversed() => Some(o.vertical()),
        _ => None,
    };
    if axis(Some(area)).is_none() || axis(Some(area)) != axis(above) {
        return out;
    }
    let Some(plan) = plans.get(middle) else {
        return out;
    };
    let is_side = |id: &str| id.starts_with(SIDE_IN_PREFIX) || id.starts_with(SIDE_OUT_PREFIX);
    let Some(rank) = plan.ranks.iter().find(|r| r.iter().any(|x| x == area)) else {
        return out;
    };
    let inner: Vec<&String> = rank.iter().filter(|x| !is_side(x)).collect();
    let first = inner.first().is_some_and(|x| x.as_str() == area);
    let last = inner.last().is_some_and(|x| x.as_str() == area);
    let inside = |node: &str, of: &str| {
        let mut at = Some(node);
        while let Some(x) = at {
            if x == of {
                return true;
            }
            at = parent_of(x);
        }
        false
    };
    for (list, outermost) in [(entering, first), (leaving, last)] {
        if !outermost {
            continue;
        }
        for (edge, child) in list {
            if child.is_none() {
                continue;
            }
            let Some(&e) = index.edge_by_id.get(edge.as_str()) else {
                continue;
            };
            let ends = [
                Some(graph.edges[e].source.as_str()),
                graph.edges[e].target.as_deref(),
            ];
            // The other end lies outside the middle area, and the middle area has a side node for the edge (it crosses
            // into its parent across the flow).
            let leaves = ends.into_iter().flatten().any(|n| !inside(n, middle));
            if leaves && plan.sides.contains_key(edge) {
                out.insert(edge.clone());
            }
        }
    }
    out
}

/// ADR 0017, amendment A: moves a side node into its leaf's rank (or beside a child area that leaves by a border node of its
/// own, amendment A3) where the leaf stands last (leaving) or first (entering)
/// among the rank's elements other than side nodes, and drops its link; the side nodes of each rank then get their lengths
/// along the flow again (a track per side node of a kind, as at their creation). A rank left empty is removed.
fn lateral_sides(
    levels: &mut BTreeMap<usize, Vec<id::Id>>,
    (order_links, chains, link_edges): (
        &mut BTreeSet<(id::Id, id::Id)>,
        &mut BTreeMap<(id::Id, id::Id), Vec<id::Id>>,
        &mut BTreeMap<(id::Id, id::Id), Vec<id::Id>>,
    ),
    sizes: &mut BTreeMap<String, (f64, f64)>,
    sides: &BTreeMap<String, String>,
    is_leaf: impl Fn(&str, &str) -> bool,
    (side, along_y): (f64, bool),
    keep_order: bool,
) {
    let is_side = |id: &str| id.starts_with(SIDE_IN_PREFIX) || id.starts_with(SIDE_OUT_PREFIX);
    let rank_of: BTreeMap<id::Id, usize> = levels
        .iter()
        .flat_map(|(r, ids)| ids.iter().map(move |id| (id.clone(), *r)))
        .collect();
    let mut moves: Vec<(id::Id, id::Id, bool)> = Vec::new();
    for (edge, node) in sides {
        let node = &id::Id::from(node);
        let leaving = node.starts_with(SIDE_OUT_PREFIX);
        let link = order_links
            .iter()
            .find(|(a, b)| if leaving { b == node } else { a == node })
            .cloned();
        let Some((a, b)) = link else { continue };
        let child = if leaving { a } else { b };
        if !is_leaf(&child, edge)
            || chains
                .get(&if leaving {
                    (child.clone(), node.clone())
                } else {
                    (node.clone(), child.clone())
                })
                .is_some_and(|d| !d.is_empty())
        {
            continue;
        }
        let Some(&r) = rank_of.get(&child) else {
            continue;
        };
        let inner: Vec<&id::Id> = levels[&r].iter().filter(|id| !is_side(id)).collect();
        let outermost = if leaving { inner.last() } else { inner.first() };
        if outermost.map(|id| id.as_str()) == Some(child.as_str()) {
            moves.push((node.clone(), child, leaving));
        }
    }
    if moves.is_empty() {
        return;
    }
    // Provisional (`borderOrderByPeers`, #1021): the moved side nodes keep the order they had in their rank, which the plan
    // gave them by their peers outside. Each entering node is put in front and each leaving one behind, so the entering ones
    // are moved last first. Without it they follow the edge ids, which turned the order of the peers outside around.
    if keep_order {
        let at = |node: &id::Id| {
            levels
                .get(&rank_of[node])
                .and_then(|ids| ids.iter().position(|id| id == node))
        };
        moves.stable_sort_by_key(|(node, _, leaving)| (*leaving, rank_of[node], at(node)));
        let first_entering = moves.iter().position(|m| m.2).unwrap_or(moves.len());
        moves[..first_entering].reverse();
    }
    for (node, child, leaving) in &moves {
        for ids in levels.values_mut() {
            ids.retain(|id| id != node);
        }
        let r = rank_of[child];
        let ids = levels.get_mut(&r).expect("rank of the leaf");
        if *leaving {
            ids.push(node.clone());
        } else {
            ids.insert(0, node.clone());
        }
        let key = if *leaving {
            (child.clone(), node.clone())
        } else {
            (node.clone(), child.clone())
        };
        order_links.remove(&key);
        chains.remove(&key);
        link_edges.remove(&key);
    }
    levels.retain(|_, ids| !ids.is_empty());
    for ids in levels.values() {
        for kind in [SIDE_IN_PREFIX, SIDE_OUT_PREFIX] {
            let group: Vec<&id::Id> = ids.iter().filter(|id| id.starts_with(kind)).collect();
            let length = side * group.len() as f64;
            for id in group {
                sizes.insert(
                    id.to_string(),
                    if along_y {
                        (side, length)
                    } else {
                        (length, side)
                    },
                );
            }
        }
    }
}

fn plan_port_offsets(
    graph: &Graph,
    index: &GraphIndex<'_>,
    area: Option<&str>,
    chains: &BTreeMap<(id::Id, id::Id), Vec<id::Id>>,
    (borders, side_nodes): (&BTreeMap<String, String>, &BTreeMap<String, String>),
    level_list: &[&Vec<id::Id>],
    placed: &BTreeMap<String, Rect>,
    vertical: bool,
    plans: &layered_plan::LayeredPlans,
    track: f64,
    chain_ends: bool,
    // Provisional (#1192): the declared offsets of the ports by (edge, source end), where `orderByFixedPorts` reads them.
    declared: &BTreeMap<(String, bool), f64>,
) -> BTreeMap<(String, bool), f64> {
    let area_index = area.and_then(|a| index.index_of(a));
    // The child of the area that holds the node at `at` (the node itself when it is one).
    let element_at = |mut at: usize| -> Option<usize> {
        loop {
            let up = index.parents[at];
            if up == area_index {
                return Some(at);
            }
            at = up?;
        }
    };
    let place_of: BTreeMap<&str, f64> = level_list
        .iter()
        .flat_map(|ids| {
            ids.iter()
                .enumerate()
                .map(|(i, id)| (id.as_str(), i as f64))
        })
        .collect();
    // The place of an edge's border node in a container (0..1 within its rank).
    let border_place = |container: &str, edge: &str| -> Option<f64> {
        let plan = plans.get(container)?;
        if let Some(b) = plan.borders.get(edge) {
            return plan.ranks.iter().find_map(|rank| {
                rank.iter()
                    .position(|x| x == b)
                    .map(|j| (j as f64 + 0.5) / rank.len() as f64)
            });
        }
        // Single pass (ADR 0017): the port of a side node lies on the side node's own lane, the first side node of its
        // rank farthest along the flow (`prepare_leg`), so its place along the side runs against the rank's order.
        // Along the side the ports follow their side nodes' ranks first (`hierarchy_order` counts them the same way).
        let side = plan.sides.get(edge)?;
        let kind = if side.starts_with(SIDE_OUT_PREFIX) {
            SIDE_OUT_PREFIX
        } else {
            SIDE_IN_PREFIX
        };
        let r = plan.ranks.iter().position(|rank| rank.contains(side))?;
        let peers: Vec<&String> = plan.ranks[r]
            .iter()
            .filter(|id| id.starts_with(kind))
            .collect();
        let k = peers.iter().position(|id| *id == side)?;
        let n = peers.len() as f64;
        Some((r as f64 + ((n - 1. - k as f64) + 0.5) / n) / plan.ranks.len() as f64)
    };
    let mut sides: BTreeMap<(String, bool), Vec<(f64, String, bool)>> = BTreeMap::new();
    // Only an edge with an end among the area's children counts; the others have none inside the area.
    for e in index.edges_touching(area) {
        let edge = &graph.edges[e];
        let Some(target) = edge.target.as_deref() else {
            continue;
        };
        if edge.source == target {
            continue;
        }
        let (source_at, target_at) = index.edge_ends[e];
        for (end, end_at, other_at, is_source) in [
            (edge.source.as_str(), source_at, target_at, true),
            (target, target_at, source_at, false),
        ] {
            let Some(end_at) = end_at else { continue };
            if element_at(end_at) != Some(end_at) || !index.children[end_at].is_empty() {
                continue;
            }
            let other_el = other_at
                .and_then(element_at)
                .map(|at| index.nodes[at].id.clone())
                .or_else(|| borders.get(&edge.id).cloned())
                // An edge to the outside of an area of another axis runs through its side node (ADR 0017).
                .or_else(|| side_nodes.get(&edge.id).cloned());
            if other_el.as_deref() == Some(end) {
                continue;
            }
            let (out, next) = match other_el.as_ref().and_then(|o| {
                chains
                    .get(&(id::Id::from(end), id::Id::from(o)))
                    .map(|d| (true, d.first().map_or_else(|| o.clone(), |x| x.to_string())))
                    .or_else(|| {
                        chains
                            .get(&(id::Id::from(o), id::Id::from(end)))
                            .map(|d| (false, d.last().map_or_else(|| o.clone(), |x| x.to_string())))
                    })
            }) {
                Some(found) => found,
                None => (is_source, String::new()),
            };
            // The edge's place at the container it runs to: with `chain_ends` (single pass) also when a chain of dummies
            // lies between, so that the edges of one chain leave the node in the order they reach the container's border
            // nodes. Without it every edge of such a chain took the same place, and the ports fell into the order of the
            // edge ids, crossing each other on the chain (measured on cloud-architecture,
            // `benchmarks/results/single-pass-gate-mixed-20261107.md`).
            let at_end = if chain_ends {
                other_el.as_deref().unwrap_or(next.as_str())
            } else {
                next.as_str()
            };
            let key = place_of
                .get(next.as_str())
                .copied()
                .unwrap_or(f64::MAX / 2.)
                + border_place(at_end, &edge.id).unwrap_or(0.5);
            sides.entry((end.to_string(), out)).or_default().push((
                key,
                edge.id.clone(),
                is_source,
            ));
        }
    }
    let mut out = BTreeMap::new();
    for ((node, _), mut list) in sides {
        let Some(r) = placed.get(&node) else { continue };
        let length = if vertical { r.width } else { r.height };
        // Edges that reach the same element leave in the order of the declared ports at the other end.
        let peer =
            |e: &(f64, String, bool)| declared.get(&(e.1.clone(), !e.2)).copied().unwrap_or(0.5);
        list.stable_sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then_with(|| peer(a).total_cmp(&peer(b)))
                .then(a.1.cmp(&b.1))
        });
        // The ports of a side lie a track apart, centred on the side, so that the edges of one chain enter its dummies
        // (whose lanes are a track apart) on the lanes they leave by.
        let n = list.len() as f64;
        let first = length / 2. - (n - 1.) * track / 2.;
        for (k, (_, edge, is_source)) in list.into_iter().enumerate() {
            out.insert((edge, is_source), first + k as f64 * track);
        }
    }
    out
}

/// Experimental (consistent layered pipeline): the channels too narrow for the tracks of the routes from the sections, by
/// a construction that only counts (`constructive::Spacing::probe`), with the ports the routing will use. The preparation
/// is returned whole (`narrow_channels`), so that a routing of the same drawing can start from it.
fn count_narrow_channels(
    graph: &Graph,
    boxes: &BTreeMap<String, Rect>,
    options: &LayoutOptions,
    port_context: &ports::PortContext<'_>,
    plans: &layered_plan::LayeredPlans,
    counters: &mut SearchCounters,
) -> constructive::Preparation {
    let rects = absolute_all(graph, boxes);
    let resolved = port_context
        .clone()
        .with_order_keys(layered_plan::port_keys(plans, graph))
        .with_end_sides(layered_plan::end_sides(plans, graph, options.single_pass))
        .with_lanes(layered_plan::port_lanes(plans, graph, &rects))
        .resolve_with(
            boxes,
            options.port_placement,
            options.min_port_spacing,
            &options.rows_in_use(),
            options.row_port_order,
        );
    let spacing = constructive::Spacing {
        probe: true,
        ..constructive_spacing(options)
    };
    let prepared =
        constructive::prepare_planned(graph, &rects, &resolved, spacing, &BTreeMap::new(), plans);
    counters.construction.add(&prepared.work);
    prepared
}

/// The key in the corridor gaps under which the channel after rank `rank` of `area` keeps the width the construction found
/// missing there (`constructive::Construction::narrow_channels`); no node id starts with the marker.
fn channel_key(area: &str, rank: usize) -> (String, String) {
    (area.to_string(), format!("\u{1}channel:{rank}"))
}

fn record_capacity_seeds(
    area: &str,
    levels: &[&Vec<id::Id>],
    placed: &BTreeMap<String, Rect>,
    vertical: bool,
    track_counts: &[usize],
    track: f64,
    margin: f64,
    output: &mut Vec<CapacitySeed>,
) {
    let main = |rect: &Rect| {
        if vertical {
            (rect.y, rect.height)
        } else {
            (rect.x, rect.width)
        }
    };
    for rank in 0..levels.len().saturating_sub(1) {
        let far = levels[rank]
            .iter()
            .filter_map(|id| placed.get(id.as_str()))
            .map(|rect| {
                let (start, size) = main(rect);
                start + size
            })
            .fold(f64::NEG_INFINITY, f64::max);
        let near = levels[rank + 1]
            .iter()
            .filter_map(|id| placed.get(id.as_str()))
            .map(|rect| main(rect).0)
            .fold(f64::INFINITY, f64::min);
        if far.is_finite() && near.is_finite() {
            let tracks = track_counts.get(rank).copied().unwrap_or(0);
            output.push(CapacitySeed {
                area: area.into(),
                rank,
                physical_tracks: tracks,
                seeded_width: if tracks == 0 {
                    0.
                } else {
                    tracks as f64 * track + 2. * margin
                },
                initial_available: near - far,
            });
        }
    }
}

/// Experimental (consistent layered pipeline, step 2): `widen_channels` with the lane changes counted edge by edge, as the
/// routes from the sections make them. Along each chain the edges keep one order, that of their lanes where the chain
/// begins; an edge takes the lane of its border node at a container (`border_lanes`: offset across inside the container, by
/// container and edge), and its place among the chain's edges, spread evenly over the element, at a dummy or a leaf. The
/// changes of a channel take their tracks in `constructive::dependent_order`.
#[allow(clippy::too_many_arguments)]
fn channel_tracks_by_edges(
    placed: &BTreeMap<String, Rect>,
    level_list: &[&Vec<id::Id>],
    chains: &BTreeMap<(id::Id, id::Id), Vec<id::Id>>,
    link_edges: &BTreeMap<(id::Id, id::Id), Vec<id::Id>>,
    border_lanes: &BTreeMap<(id::Id, id::Id), f64>,
    vertical: bool,
    track: f64,
    shared: bool,
) -> Vec<usize> {
    // This demand uses the cross-axis lane domains only. Main-axis coordinates
    // are still provisional when placement calls it; moving ranks afterwards
    // therefore realizes these channel lower bounds without redoing placement.
    let across = |r: &Rect| {
        if vertical {
            (r.x, r.width)
        } else {
            (r.y, r.height)
        }
    };
    let rank_of: id::FastMap<&str, usize> = level_list
        .iter()
        .enumerate()
        .flat_map(|(k, ids)| ids.iter().map(move |id| (id.as_str(), k)))
        .collect();
    // The lanes by borrowed key, so that a lookup allocates nothing.
    let border_lanes: id::FastMap<(&str, &str), f64> = border_lanes
        .iter()
        .map(|((element, edge), &offset)| ((element.as_str(), edge.as_str()), offset))
        .collect();
    let lane = |element: &str, edge: &str, place: usize, count: usize| -> Option<f64> {
        let r = placed.get(element)?;
        let (lo, size) = across(r);
        Some(match border_lanes.get(&(element, edge)) {
            Some(offset) => lo + offset,
            None => lo + size * (place as f64 + 0.5) / count as f64,
        })
    };
    let mut spans: Vec<Vec<(f64, f64)>> = vec![Vec::new(); level_list.len()];
    // Provisional (`sharedTracks: target`): the group of each span, the element the link ends at, for the spans of the
    // last channel before it (as the realization shares them); `None` elsewhere or without the option.
    let mut groups: Vec<Vec<Option<&str>>> = vec![Vec::new(); level_list.len()];
    for ((a, b), dummies) in chains {
        let Some(edges) = link_edges.get(&(a.clone(), b.clone())) else {
            continue;
        };
        let mut edges: Vec<&id::Id> = edges.iter().collect();
        edges.stable_sort_by(|x, y| {
            let key = |e: &str| border_lanes.get(&(a.as_str(), e)).copied();
            key(x)
                .partial_cmp(&key(y))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(x.cmp(y))
        });
        let elements: Vec<&id::Id> = std::iter::once(a)
            .chain(dummies.iter())
            .chain(std::iter::once(b))
            .collect();
        for w in elements.windows(2) {
            let Some(&k) = rank_of.get(w[0].as_str()) else {
                continue;
            };
            if rank_of.get(w[1].as_str()) != Some(&(k + 1)) {
                continue;
            }
            for (i, e) in edges.iter().enumerate() {
                let (Some(x), Some(y)) =
                    (lane(w[0], e, i, edges.len()), lane(w[1], e, i, edges.len()))
                else {
                    continue;
                };
                if (x - y).abs() > 0.5 {
                    spans[k].push((x, y));
                    groups[k].push((shared && w[1] == b).then_some(b.as_str()));
                }
            }
        }
    }
    spans
        .iter()
        .take(level_list.len().saturating_sub(1))
        .zip(&groups)
        .map(|(spans, groups)| {
            let order = constructive::dependent_order(spans, track);
            if groups.iter().any(Option::is_some) {
                constructive::shared_track_slots(spans, &order, track, |k| groups[k]).1
            } else {
                constructive::track_slots(spans, &order, track).1
            }
        })
        .collect()
}

/// Provisional (#1161, `labelRoom`): per channel, the extent along the flow of the widest label among the edges that run from the
/// rank before it to the rank after it, with the clearance on both sides.
fn channel_label_room(
    level_list: &[&Vec<id::Id>],
    link_edges: &BTreeMap<(id::Id, id::Id), Vec<id::Id>>,
    options: &LayoutOptions,
    vertical: bool,
    margin: f64,
) -> Vec<f64> {
    let rank_of: id::FastMap<&str, usize> = level_list
        .iter()
        .enumerate()
        .flat_map(|(k, ids)| ids.iter().map(move |id| (id.as_str(), k)))
        .collect();
    let mut room = vec![0.; level_list.len().saturating_sub(1)];
    for ((a, b), edges) in link_edges {
        let (Some(&from), Some(&to)) = (rank_of.get(a.as_str()), rank_of.get(b.as_str())) else {
            continue;
        };
        if to != from + 1 {
            continue;
        }
        for edge in edges {
            if let Some(label) = options.edge_labels.get(edge.as_str()) {
                let along = if vertical { label.height } else { label.width };
                room[from] = f64::max(room[from], along + 2. * margin);
            }
        }
    }
    room
}

fn realize_channel_widths(
    placed: &mut BTreeMap<String, Rect>,
    level_list: &[&Vec<id::Id>],
    tracks: &[usize],
    vertical: bool,
    options: &LayoutOptions,
    (area, gaps): (&str, &BTreeMap<(String, String), f64>),
    // Provisional (#1161, `labelRoom`): the width a channel needs for the labels of its edges, per channel; empty without the option.
    label_room: &[f64],
) -> f64 {
    let margin = routing_params(options).clearance;
    let track = options.track_spacing;
    let grid = options.placement_grid;
    let main = |r: &Rect| {
        if vertical {
            (r.y, r.height)
        } else {
            (r.x, r.width)
        }
    };
    let mut shift = 0.;
    let mut shifts = vec![0.; level_list.len()];
    for k in 0..level_list.len().saturating_sub(1) {
        let (this, next) = (level_list[k], level_list[k + 1]);
        let far = this
            .iter()
            .filter_map(|id| placed.get(id.as_str()))
            .map(|r| main(r).0 + main(r).1)
            .fold(f64::MIN, f64::max);
        let near = next
            .iter()
            .filter_map(|id| placed.get(id.as_str()))
            .map(|r| main(r).0)
            .fold(f64::MAX, f64::min);
        // What the construction found missing in this channel (`channel_key`), on top of the tracks counted here.
        let reported = gaps.get(&channel_key(area, k)).copied().unwrap_or(0.);
        // With `hubRefs` a channel also holds the references' stubs and names (`hub_ref_room`).
        let need = (tracks[k] as f64 * track + 2. * margin + reported)
            .max(options.hub_ref_room)
            .max(label_room.get(k).copied().unwrap_or(0.));
        // Experimental (`channelsByDemand`): a channel also narrows to what its tracks need, at least the margin on both
        // sides and a track (as a border rank keeps), instead of keeping the layer gap. The order and the places across the
        // flow were chosen before, on the layer gap, so the lanes stay as planned.
        // A narrowed channel with tracks keeps one track in reserve: the construction may need a lane more than the
        // planning counted where several edges change lanes towards one node (layerweave-code: a route then doubled back).
        // It never grows wider than without the option.
        let widened = (need - (near - far)).max(0.);
        let change = if options.channels_by_demand {
            let reserve = if tracks[k] > 0 { track } else { 0. };
            ((need + reserve).max(2. * margin + track) - (near - far)).min(widened)
        } else {
            widened
        };
        shift += snap(change, grid);
        shifts[k + 1] = shift;
    }
    for (k, ids) in level_list.iter().enumerate() {
        for id in ids.iter() {
            if let Some(r) = placed.get_mut(id.as_str()) {
                if vertical {
                    r.y += shifts[k];
                } else {
                    r.x += shifts[k];
                }
            }
        }
    }
    shift
}

#[cfg(test)]
mod physical_channel_capacity_tests {
    use super::*;

    #[test]
    fn cross_axis_port_domains_determine_rank_capacity_independent_of_primary_positions() {
        let levels = vec![vec!["a".into(), "c".into()], vec!["b".into(), "d".into()]];
        let level_list: Vec<_> = levels.iter().collect();
        let chains = BTreeMap::from([
            (("a".into(), "d".into()), Vec::new()),
            (("c".into(), "b".into()), Vec::new()),
        ]);
        let link_edges = BTreeMap::from([
            (("a".into(), "d".into()), vec!["ad".into()]),
            (("c".into(), "b".into()), vec!["cb".into()]),
        ]);
        let placed = BTreeMap::from([
            (
                "a".into(),
                Rect {
                    x: 0.,
                    y: 0.,
                    width: 20.,
                    height: 20.,
                },
            ),
            (
                "c".into(),
                Rect {
                    x: 0.,
                    y: 80.,
                    width: 20.,
                    height: 20.,
                },
            ),
            (
                "b".into(),
                Rect {
                    x: 40.,
                    y: 40.,
                    width: 20.,
                    height: 20.,
                },
            ),
            (
                "d".into(),
                Rect {
                    x: 40.,
                    y: 120.,
                    width: 20.,
                    height: 20.,
                },
            ),
        ]);
        let tracks = channel_tracks_by_edges(
            &placed,
            &level_list,
            &chains,
            &link_edges,
            &BTreeMap::new(),
            false,
            6.,
            false,
        );
        assert_eq!(tracks, vec![2]);

        let shifted: BTreeMap<_, _> = placed
            .iter()
            .map(|(id, rect)| {
                let mut shifted = rect.clone();
                shifted.x += 1_000.;
                (id.clone(), shifted)
            })
            .collect();
        assert_eq!(
            channel_tracks_by_edges(
                &shifted,
                &level_list,
                &chains,
                &link_edges,
                &BTreeMap::new(),
                false,
                6.,
                false,
            ),
            tracks
        );

        let mut realized = placed;
        realize_channel_widths(
            &mut realized,
            &level_list,
            &tracks,
            false,
            &LayoutOptions::default(),
            ("<root>", &BTreeMap::new()),
            &[],
        );
        let far = ["a", "c"]
            .iter()
            .map(|id| realized[*id].x + realized[*id].width)
            .fold(f64::NEG_INFINITY, f64::max);
        let near = ["b", "d"]
            .iter()
            .map(|id| realized[*id].x)
            .fold(f64::INFINITY, f64::min);
        let required = 2. * routing_params(&LayoutOptions::default()).clearance + 2. * 6.;
        assert!(near - far >= required);
    }
}

/// Experimental (consistent layered pipeline): the slots of every chain's edges in its dummies, by (dummy, edge), from the
/// dummy's start across the flow. The edges keep the pattern of their lanes where the chain begins (at a leaf's ports a
/// track apart, at a container's border nodes as far apart as those): a dummy is as wide as that pattern and a track, so
/// that the chain runs straight from its start. (Dummies a track apart instead, when the pattern spreads far, were measured
/// on nine views: more crossings, 2165 against 1849, for few fewer bends.) The dummies are resized, and every rank is pushed apart where a dummy
/// grew (`gap` beside a node, one `track` between two dummies).
fn chain_slots(
    placed: &mut BTreeMap<String, Rect>,
    levels: &BTreeMap<usize, Vec<id::Id>>,
    (chains, link_edges, lanes): (
        &BTreeMap<(id::Id, id::Id), Vec<id::Id>>,
        &BTreeMap<(id::Id, id::Id), Vec<id::Id>>,
        &BTreeMap<(id::Id, id::Id), f64>,
    ),
    vertical: bool,
    (gap, track): (f64, f64),
) -> BTreeMap<(id::Id, id::Id), f64> {
    let mut out = BTreeMap::new();
    for ((a, b), dummies) in chains {
        if dummies.is_empty() {
            continue;
        }
        let Some(edges) = link_edges.get(&(a.clone(), b.clone())) else {
            continue;
        };
        let at_start: Vec<Option<f64>> = edges
            .iter()
            .map(|e| lanes.get(&(a.clone(), e.clone())).copied())
            .collect();
        let mut order: Vec<(f64, &id::Id)> = if at_start.iter().all(Option::is_some) {
            edges
                .iter()
                .zip(&at_start)
                .map(|(e, l)| (l.expect("all lanes"), e))
                .collect()
        } else {
            edges
                .iter()
                .enumerate()
                .map(|(k, e)| (k as f64 * track, e))
                .collect()
        };
        order.stable_sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(y.1)));
        let first = order.first().map_or(0., |o| o.0);
        let width = order.last().map_or(0., |o| o.0) - first + track;
        for d in dummies {
            if let Some(r) = placed.get_mut(d.as_str()) {
                if vertical {
                    r.width = width;
                } else {
                    r.height = width;
                }
            }
            for (lane, e) in &order {
                out.insert((d.clone(), (*e).clone()), lane - first + track / 2.);
            }
        }
    }
    // Every rank keeps its order and gaps after the resizing.
    let space = |a: &str, b: &str| {
        if a.starts_with(DUMMY_PREFIX) && b.starts_with(DUMMY_PREFIX) {
            track
        } else {
            gap
        }
    };
    for ids in levels.values() {
        for i in 1..ids.len() {
            let (Some(prev), Some(cur)) =
                (placed.get(ids[i - 1].as_str()), placed.get(ids[i].as_str()))
            else {
                continue;
            };
            let end = if vertical {
                prev.x + prev.width
            } else {
                prev.y + prev.height
            } + space(&ids[i - 1], &ids[i]);
            let start = if vertical { cur.x } else { cur.y };
            if start < end {
                let rect = placed.get_mut(ids[i].as_str()).expect("placed element");
                if vertical {
                    rect.x = end;
                } else {
                    rect.y = end;
                }
            }
        }
    }
    out
}

/// Experimental (consistent layered pipeline): aligns the lanes of the edges across the flow. Every element of a chain
/// (a leaf, a container, a dummy, a border node) is crossed by the chain's edges at their lanes (`lanes`: by element and
/// edge, from the element's start; at a dummy, the edge's slot among the chain's edges in the order of their lanes where the
/// chain begins). In sweeps along the flow and against it, every element moves to the median of the places at which its
/// edges' lanes meet the lanes of its neighbours on the chains, keeping its rank's order and the gaps: `gap` beside a node,
/// one `track` between two dummies. Returns the far end across the flow of everything placed, and the ranks of border nodes
/// whose order changed.
/// Provisional (option `portSides`): for the explicit ports of the leaves of an area, the lanes by (element, edge), from the
/// leaf's start across the flow, and by leaf the number of leads on its low and high side. A port on its flow side lies at its
/// configured place; any other is met at its lead's lane (`constructive::plan_leads`, the plan the construction draws), so
/// the placement aligns the other end with that lane and keeps the lanes beside the side free.
#[allow(clippy::type_complexity)]
fn explicit_lanes(
    graph: &Graph,
    index: &GraphIndex<'_>,
    area: Option<&str>,
    levels: &BTreeMap<usize, Vec<String>>,
    placed: &BTreeMap<String, Rect>,
    vertical: bool,
    (margin, track): (f64, f64),
) -> (
    BTreeMap<(String, String), f64>,
    BTreeMap<String, (f64, f64)>,
) {
    let rank: BTreeMap<&str, usize> = levels
        .iter()
        .flat_map(|(r, ids)| ids.iter().map(move |id| (id.as_str(), *r)))
        .collect();
    let area_index = area.and_then(|a| index.index_of(a));
    // The element of the area that holds a node.
    let element = |id: &str| -> Option<&str> {
        let mut at = index.index_of(id)?;
        loop {
            let up = index.parents[at];
            if up == area_index {
                return Some(index.nodes[at].id.as_str());
            }
            at = up?;
        }
    };
    let ports: BTreeMap<&str, &arqlet_model::Port> =
        graph.ports.iter().map(|p| (p.id.as_str(), p)).collect();
    let edges: BTreeMap<&str, &Edge> = graph.edges.iter().map(|e| (e.id.as_str(), e)).collect();
    let mut lanes = BTreeMap::new();
    let mut ends = Vec::new();
    for ports_of_edge in &graph.edge_ports {
        let Some(edge) = edges.get(ports_of_edge.edge_id.as_str()) else {
            continue;
        };
        let Some(target) = edge.target.as_deref() else {
            continue;
        };
        if edge.source == target {
            continue;
        }
        for (port, is_source) in [
            (&ports_of_edge.source_port, true),
            (&ports_of_edge.target_port, false),
        ] {
            let Some(port) = port.as_deref().and_then(|p| ports.get(p)) else {
                continue;
            };
            if !placed.contains_key(&port.node_id)
                || !rank.contains_key(port.node_id.as_str())
                || !index.children_of(Some(port.node_id.as_str())).is_empty()
            {
                continue;
            }
            let length =
                placed
                    .get(&port.node_id)
                    .map_or(0., |r| if vertical { r.width } else { r.height });
            if matches!(
                (port.side, vertical),
                (PortSide::Left | PortSide::Right, false)
                    | (PortSide::Top | PortSide::Bottom, true)
            ) {
                lanes.insert(
                    (port.node_id.clone(), edge.id.clone()),
                    port.offset * length,
                );
            }
            let (s, t) = (element(&edge.source), element(target));
            let reversed = matches!((s.and_then(|s| rank.get(s)), t.and_then(|t| rank.get(t))), (Some(a), Some(b)) if b < a);
            ends.push(constructive::LeadEnd {
                node: port.node_id.clone(),
                edge: edge.id.clone(),
                endpoint: if is_source { "source" } else { "target" }.into(),
                side: port.side,
                // Along the flow within the node: the offset of a port on a side across the flow; a port on a side along
                // it lies at the near (0) or far (1) end.
                along: match (port.side, vertical) {
                    (PortSide::Top | PortSide::Bottom, false)
                    | (PortSide::Left | PortSide::Right, true) => port.offset,
                    (PortSide::Left, false) | (PortSide::Top, true) => 0.,
                    _ => 1.,
                },
                // Across the flow within the node: the offset of a port on a side along the flow; one across it lies at the
                // low (0) or high (1) side.
                across: match (port.side, vertical) {
                    (PortSide::Left | PortSide::Right, false)
                    | (PortSide::Top | PortSide::Bottom, true) => port.offset,
                    (PortSide::Top, false) | (PortSide::Left, true) => 0.,
                    _ => 1.,
                },
                leaving: is_source != reversed,
                vertical,
            });
        }
    }
    let mut room: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    for (edge, endpoint, high, i, _) in constructive::plan_leads(&ends) {
        let e = ends
            .iter()
            .find(|e| e.edge == edge && e.endpoint == endpoint)
            .expect("planned end");
        let length = placed
            .get(&e.node)
            .map_or(0., |r| if vertical { r.width } else { r.height });
        let away = margin + i as f64 * track;
        lanes.insert(
            (e.node.clone(), edge),
            if high { length + away } else { -away },
        );
        let r = room.entry(e.node.clone()).or_default();
        if high {
            r.1 += 1.;
        } else {
            r.0 += 1.;
        }
    }
    (lanes, room)
}

fn align_lanes(
    placed: &mut BTreeMap<String, Rect>,
    levels: &BTreeMap<usize, Vec<id::Id>>,
    (chains, link_edges, lanes): (
        &BTreeMap<(id::Id, id::Id), Vec<id::Id>>,
        &BTreeMap<(id::Id, id::Id), Vec<id::Id>>,
        &BTreeMap<(id::Id, id::Id), f64>,
    ),
    vertical: bool,
    (gap, track): (f64, f64),
    blocks: bool,
    room: &BTreeMap<id::Id, (f64, f64)>,
    shared: bool,
    stacked: &BTreeMap<(id::Id, id::Id), f64>,
    // `pinsInSinglePass`: the places across the flow that pinned elements hold.
    held: &BTreeMap<id::Id, f64>,
    header: f64,
) -> (f64, BTreeMap<usize, Vec<id::Id>>) {
    let across = |r: &Rect| {
        if vertical {
            (r.x, r.width)
        } else {
            (r.y, r.height)
        }
    };
    // The lanes by borrowed key, so that a lookup allocates nothing.
    let lanes: id::FastMap<(&str, &str), f64> = lanes
        .iter()
        .map(|((element, edge), &offset)| ((element.as_str(), edge.as_str()), offset))
        .collect();
    // By element: (neighbour on a chain, own lane offset, neighbour's lane offset) for every edge of the chain.
    let mut meets: BTreeMap<&str, Vec<(&str, f64, f64)>> = BTreeMap::new();
    // Every segment of every chain's edges, for block placement.
    let mut segments: Vec<(&str, f64, &str, f64, bool)> = Vec::new();
    for ((a, b), dummies) in chains {
        let Some(edges) = link_edges.get(&(a.clone(), b.clone())) else {
            continue;
        };
        let mut edges: Vec<&id::Id> = edges.iter().collect();
        edges.stable_sort_by(|x, y| {
            let key = |e: &str| lanes.get(&(a.as_str(), e)).copied();
            key(x)
                .partial_cmp(&key(y))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(x.cmp(y))
        });
        let m = edges.len();
        let offset = |x: &str, k: usize, e: &str| -> Option<f64> {
            lanes.get(&(x, e)).copied().or_else(|| {
                let (_, size) = across(placed.get(x)?);
                Some(size * (k as f64 + 0.5) / m as f64)
            })
        };
        let elements: Vec<&id::Id> = std::iter::once(a)
            .chain(dummies.iter())
            .chain(std::iter::once(b))
            .collect();
        // The dummies of a chain follow one end, so that the chain changes lane at most once: its start, or its end when
        // the start is a border node (which follows itself). The ends look at their neighbours on the chain.
        let upstream = !(a.starts_with(BORDER_PREFIX) && !b.starts_with(BORDER_PREFIX));
        let last = elements.len() - 1;
        for (i, w) in elements.windows(2).enumerate() {
            let (x_end, y_end) = (i == 0, i + 1 == last);
            for (k, e) in edges.iter().enumerate() {
                let (Some(p), Some(q)) = (offset(w[0], k, e), offset(w[1], k, e)) else {
                    continue;
                };
                if blocks {
                    // Experimental (`alignStacked`): a stack edge between two containers at its exact ports, with priority.
                    let exact = (dummies.is_empty())
                        .then(|| {
                            Some((
                                *stacked.get(&(w[0].clone(), (*e).clone()))?,
                                *stacked.get(&(w[1].clone(), (*e).clone()))?,
                            ))
                        })
                        .flatten();
                    match exact {
                        Some((p, q)) => segments.push((w[0], p, w[1], q, true)),
                        None => segments.push((w[0], p, w[1], q, false)),
                    }
                }
                if x_end || !upstream {
                    meets.entry(w[0]).or_default().push((w[1], p, q));
                }
                if y_end || upstream {
                    meets.entry(w[1]).or_default().push((w[0], q, p));
                }
            }
        }
    }
    let low = if vertical { 24. } else { header };
    // The sweeps work on indices: every element of the ranks and the chains, with its place across the flow (when it is
    // placed) and its size; the places go back to `placed` after the sweeps.
    let mut slot: id::FastMap<&str, usize> = Default::default();
    for id in levels.values().flatten().map(id::Id::as_str).chain(
        meets
            .iter()
            .flat_map(|(id, list)| std::iter::once(*id).chain(list.iter().map(|(n, _, _)| *n))),
    ) {
        let next = slot.len();
        slot.entry(id).or_insert(next);
    }
    let mut names: Vec<&str> = vec![""; slot.len()];
    for (id, &i) in &slot {
        names[i] = id;
    }
    let border: Vec<bool> = names
        .iter()
        .map(|id| id.starts_with(BORDER_PREFIX))
        .collect();
    let dummy: Vec<bool> = names
        .iter()
        .map(|id| id.starts_with(DUMMY_PREFIX))
        .collect();
    let mut start: Vec<Option<f64>> = names
        .iter()
        .map(|id| placed.get(*id).map(|r| across(r).0))
        .collect();
    let size: Vec<f64> = names
        .iter()
        .map(|id| placed.get(*id).map_or(0., |r| across(r).1))
        .collect();
    let mut near: Vec<Vec<(usize, f64, f64)>> = vec![Vec::new(); names.len()];
    for (id, list) in &meets {
        near[slot[id]] = list
            .iter()
            .map(|(n, own, theirs)| (slot[n], *own, *theirs))
            .collect();
    }
    // Port leads (option `portSides`): the leads into the gap between two neighbours each need a lane of their own; the
    // gap holds one, every further one widens it by a track.
    let leads = |id: usize, high: bool| {
        room.get(names[id])
            .map_or(0., |&(low, hi)| if high { hi } else { low })
    };
    let space = |a: usize, b: usize| {
        if dummy[a] && dummy[b] {
            track
        } else {
            gap + (leads(a, true) + leads(b, false) - 1.).max(0.) * track
        }
    };
    let mut ranks: Vec<Vec<usize>> = levels
        .values()
        .map(|ids| ids.iter().map(|id| slot[id.as_str()]).collect())
        .collect();
    // A rank of border nodes takes the order of the lanes its edges arrive on, so that every border node can lie on its
    // edge's lane (each has one neighbour inside the container).
    // Experimental (`sharedBorderRanks`): a rank of border nodes and side nodes only counts as a border rank too; its side
    // nodes keep their places and only its border nodes take the order of their lanes.
    let side: Vec<bool> = names
        .iter()
        .map(|id| id.starts_with(SIDE_IN_PREFIX) || id.starts_with(SIDE_OUT_PREFIX))
        .collect();
    let border_rank = |ids: &Vec<usize>| {
        !ids.is_empty()
            && (ids.iter().all(|&id| border[id])
                || shared
                    && ids.iter().any(|&id| border[id])
                    && ids.iter().all(|&id| border[id] || side[id]))
    };
    // Border nodes follow: an element other than a border node looks at its other neighbours, when it has any.
    let target_of = |start: &[Option<f64>], id: usize| -> Option<f64> {
        let list = &near[id];
        if list.is_empty() {
            return None;
        }
        let follower = |n: usize| border[n] && !border[id];
        let lead = list.iter().any(|&(n, _, _)| !follower(n));
        let mut targets: Vec<f64> = list
            .iter()
            .filter(|&&(n, _, _)| !lead || !follower(n))
            .filter_map(|&(n, own, theirs)| Some(start[n]? + theirs - own))
            .collect();
        if targets.is_empty() {
            return None;
        }
        targets.stable_sort_by(f64::total_cmp);
        Some(targets[targets.len() / 2])
    };
    // Eight sweeps along the flow and against it, then one that places only the ranks of border nodes on the lanes their
    // neighbours have reached.
    for sweep in 0..9 {
        let order: Vec<usize> = if sweep % 2 == 0 {
            (0..ranks.len()).collect()
        } else {
            (0..ranks.len()).rev().collect()
        };
        for r in order {
            if sweep == 8 && !border_rank(&ranks[r]) {
                continue;
            }
            if border_rank(&ranks[r]) {
                // The border nodes are ordered on the places border nodes hold (all of a pure border rank).
                let places: Vec<usize> = (0..ranks[r].len())
                    .filter(|&i| border[ranks[r][i]])
                    .collect();
                let mut keyed: Vec<(f64, usize, usize)> = places
                    .iter()
                    .map(|&i| {
                        let id = ranks[r][i];
                        (target_of(&start, id).unwrap_or(f64::MAX), i, id)
                    })
                    .collect();
                keyed.stable_sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
                for (&place, (_, _, id)) in places.iter().zip(keyed) {
                    ranks[r][place] = id;
                }
            }
            // The rank at once: the places nearest to the targets (least squares, weighted by the edges) that keep the
            // rank's order and gaps, by pooling neighbours that would overlap (isotonic regression).
            let ids = ranks[r].clone();
            // Each element's distance from the rank's start when everything before it is packed.
            let mut offsets = vec![0.; ids.len()];
            for i in 1..ids.len() {
                offsets[i] = offsets[i - 1] + size[ids[i - 1]] + space(ids[i - 1], ids[i]);
            }
            let wanted: Vec<(f64, f64)> = ids
                .iter()
                .enumerate()
                .map(|(i, &id)| {
                    let current = start[id].unwrap_or(low);
                    match target_of(&start, id) {
                        Some(t) => (t - offsets[i], near[id].len() as f64),
                        // Without edges an element keeps its place, lightly.
                        None => (current - offsets[i], 0.01),
                    }
                })
                .collect();
            // Pool adjacent violators: blocks of (weighted mean, weight, count), non-decreasing.
            let mut blocks: Vec<(f64, f64, usize)> = Vec::new();
            for &(v, w) in &wanted {
                blocks.push((v, w, 1));
                while blocks.len() > 1 {
                    let n = blocks.len();
                    if blocks[n - 2].0 <= blocks[n - 1].0 {
                        break;
                    }
                    let (b, a) = (blocks.pop().expect("block"), blocks.pop().expect("block"));
                    let weight = a.1 + b.1;
                    blocks.push(((a.0 * a.1 + b.0 * b.1) / weight, weight, a.2 + b.2));
                }
            }
            let mut i = 0;
            for (value, _, count) in blocks {
                for _ in 0..count {
                    if let Some(place) = start[ids[i]].as_mut() {
                        *place = value.max(low) + offsets[i];
                    }
                    i += 1;
                }
            }
        }
    }
    if blocks {
        // Provisional (single pass): straight blocks on the ranks the sweeps ordered (border ranks follow their lanes).
        let segments: Vec<block_placement::Segment> = segments
            .iter()
            .map(|(a, p, b, q, priority)| block_placement::Segment {
                upper: slot[a],
                upper_offset: *p,
                lower: slot[b],
                lower_offset: *q,
                priority: *priority,
            })
            .collect();
        let mut starts = block_placement::place(&block_placement::Input {
            ranks: &ranks,
            size: &size,
            dummy: &dummy,
            segments: &segments,
            space: &space,
        });
        for place in starts.iter_mut().flatten() {
            *place += low;
        }
        if !held.is_empty() {
            let fixed: Vec<Option<f64>> = names.iter().map(|id| held.get(*id).copied()).collect();
            pinned::hold(&mut ranks, &mut starts, &size, &space, &fixed, low);
            // The held elements left their blocks: what can be straightened around them is.
            let mut x: Vec<f64> = starts.iter().map(|s| s.unwrap_or(low)).collect();
            block_placement::straighten_around(
                &block_placement::Input {
                    ranks: &ranks,
                    size: &size,
                    dummy: &dummy,
                    segments: &segments,
                    space: &space,
                },
                &mut x,
                &fixed.iter().map(Option::is_some).collect::<Vec<_>>(),
                low,
            );
            for ids in &ranks {
                for &i in ids {
                    starts[i] = Some(x[i]);
                }
            }
        }
        let mut reach: f64 = 0.;
        for (id, place) in names.iter().zip(&starts) {
            if let (Some(place), Some(rect)) = (place, placed.get_mut(*id)) {
                if vertical {
                    rect.x = *place;
                } else {
                    rect.y = *place;
                }
            }
        }
        for r in placed.values() {
            let (start, size) = across(r);
            reach = reach.max(start + size);
        }
        let ranks: Vec<Vec<id::Id>> = ranks
            .iter()
            .map(|ids| ids.iter().map(|&i| id::Id::from(names[i])).collect())
            .collect();
        let reordered = levels
            .keys()
            .zip(ranks)
            .filter(|(k, ids)| levels[*k] != *ids)
            .map(|(k, ids)| (*k, ids))
            .collect();
        return (reach, reordered);
    }
    if !held.is_empty() {
        let fixed: Vec<Option<f64>> = names.iter().map(|id| held.get(*id).copied()).collect();
        pinned::hold(&mut ranks, &mut start, &size, &space, &fixed, low);
    }
    for (id, place) in names.iter().zip(&start) {
        if let (Some(place), Some(rect)) = (place, placed.get_mut(*id)) {
            if vertical {
                rect.x = *place;
            } else {
                rect.y = *place;
            }
        }
    }
    let ranks: Vec<Vec<id::Id>> = ranks
        .iter()
        .map(|ids| ids.iter().map(|&i| id::Id::from(names[i])).collect())
        .collect();
    let reach = placed
        .values()
        .map(|r| {
            let (start, size) = across(r);
            start + size
        })
        .fold(0., f64::max);
    let reordered = levels
        .keys()
        .zip(ranks)
        .filter(|(k, ids)| levels[*k] != *ids)
        .map(|(k, ids)| (*k, ids))
        .collect();
    (reach, reordered)
}

/// Experimental (plan section 4a, step 4): puts the dummies of every chain on one line across the flow, the line of its
/// dummy farthest along the cross axis; the elements after a moved dummy in its rank move on as far as needed to keep the
/// distances they had. Repeated until nothing moves (at most four rounds; a later chain may push an earlier one off its
/// line). Returns the far end across the flow of everything placed in the ranks.
fn straighten_chains(
    placed: &mut BTreeMap<String, Rect>,
    levels: &BTreeMap<usize, Vec<String>>,
    chains: &BTreeMap<(String, String), Vec<String>>,
    vertical: bool,
) -> f64 {
    let start = |r: &Rect| if vertical { r.x } else { r.y };
    let end = |r: &Rect| {
        if vertical {
            r.x + r.width
        } else {
            r.y + r.height
        }
    };
    // The distance between neighbours in each rank, kept when one of them moves.
    let mut rank_of: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    let mut spacing: BTreeMap<(usize, usize), f64> = BTreeMap::new();
    for (&level, ids) in levels {
        for (i, id) in ids.iter().enumerate() {
            rank_of.insert(id.as_str(), (level, i));
            if i > 0 {
                if let (Some(a), Some(b)) = (placed.get(&ids[i - 1]), placed.get(id)) {
                    spacing.insert((level, i), (start(b) - end(a)).max(0.));
                }
            }
        }
    }
    for _ in 0..4 {
        let mut moved = false;
        for dummies in chains.values().filter(|d| d.len() > 1) {
            let Some(line) = dummies
                .iter()
                .filter_map(|d| placed.get(d).map(&start))
                .reduce(f64::max)
            else {
                continue;
            };
            for d in dummies {
                let (Some(&(level, index)), Some(r)) = (rank_of.get(d.as_str()), placed.get(d))
                else {
                    continue;
                };
                let delta = line - start(r);
                if delta <= 1e-6 {
                    continue;
                }
                moved = true;
                let ids = &levels[&level];
                let mut previous_end = f64::NEG_INFINITY;
                for (i, id) in ids.iter().enumerate().skip(index) {
                    let Some(r) = placed.get_mut(id) else {
                        continue;
                    };
                    let wanted = if i == index {
                        start(r) + delta
                    } else {
                        start(r).max(previous_end + spacing.get(&(level, i)).copied().unwrap_or(0.))
                    };
                    if vertical {
                        r.x = wanted;
                    } else {
                        r.y = wanted;
                    }
                    previous_end = end(r);
                }
            }
        }
        if !moved {
            break;
        }
    }
    levels
        .values()
        .flatten()
        .filter_map(|id| placed.get(id).map(&end))
        .fold(0., f64::max)
}

/// `align_lanes`, or with bands (ADR 0022 M4a) each band aligned on its own and stacked behind the one before: an alignment
/// across bands would pull a band's ranks apart along its edges into the others, and the separation would add that up.
#[allow(clippy::too_many_arguments)]
fn align_banded(
    placed: &mut BTreeMap<String, Rect>,
    levels: &BTreeMap<usize, Vec<id::Id>>,
    (chains, link_edges, lanes): (
        &BTreeMap<(id::Id, id::Id), Vec<id::Id>>,
        &BTreeMap<(id::Id, id::Id), Vec<id::Id>>,
        &BTreeMap<(id::Id, id::Id), f64>,
    ),
    vertical: bool,
    spacing: (f64, f64),
    blocks: bool,
    room: &BTreeMap<id::Id, (f64, f64)>,
    shared: bool,
    stacked: &BTreeMap<(id::Id, id::Id), f64>,
    held: &BTreeMap<id::Id, f64>,
    header: f64,
    bands: Option<&BTreeMap<String, usize>>,
) -> (f64, BTreeMap<usize, Vec<id::Id>>) {
    let Some(bands) = bands else {
        return align_lanes(
            placed,
            levels,
            (chains, link_edges, lanes),
            vertical,
            spacing,
            blocks,
            room,
            shared,
            stacked,
            held,
            header,
        );
    };
    let order: BTreeSet<usize> = bands.values().copied().collect();
    for band in order {
        let inside = |id: &id::Id| bands.get(id.as_str()) == Some(&band);
        let part: BTreeMap<usize, Vec<id::Id>> = levels
            .iter()
            .map(|(r, ids)| (*r, ids.iter().filter(|id| inside(id)).cloned().collect()))
            .collect();
        let own: BTreeMap<(id::Id, id::Id), Vec<id::Id>> = chains
            .iter()
            .filter(|((a, b), dummies)| inside(a) && inside(b) && dummies.iter().all(inside))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        // The band starts where a rank starts, not where the bands before it would push it.
        let first = part
            .values()
            .flatten()
            .filter_map(|id| placed.get(id.as_str()))
            .map(|r| if vertical { r.x } else { r.y })
            .fold(f64::MAX, f64::min);
        for ids in part.values() {
            let start = ids.first().and_then(|id| placed.get(id.as_str())).map(|r| {
                if vertical {
                    r.x
                } else {
                    r.y
                }
            });
            let Some(by) = start.map(|s| s - first) else {
                continue;
            };
            for id in ids {
                if let Some(r) = placed.get_mut(id.as_str()) {
                    if vertical {
                        r.x -= by;
                    } else {
                        r.y -= by;
                    }
                }
            }
        }
        align_lanes(
            placed,
            &part,
            (&own, link_edges, lanes),
            vertical,
            spacing,
            blocks,
            room,
            shared,
            stacked,
            held,
            header,
        );
    }
    (
        crate::lanes::separate(placed, bands, vertical),
        BTreeMap::new(),
    )
}

/// Where the children of an area start below its upper border: below the title row, which a container that only holds a
/// membership group during the layout does not have (ADR 0022 M3b).
///
/// Provisional (#1161): a container that has `nodeRows` shows them under its title (`arqlet_model::container_rows_height`), so its
/// children start below them.
fn header_of(area: Option<&str>, rows: &BTreeMap<String, Vec<arqlet_model::Row>>) -> f64 {
    if area.is_some_and(holding::is_holding) {
        24.
    } else {
        48. + area
            .and_then(|a| rows.get(a))
            .map_or(0., |r| arqlet_model::container_rows_height(r))
    }
}

fn slide_free(
    placed: &mut BTreeMap<String, Rect>,
    levels: &BTreeMap<usize, Vec<String>>,
    links: &BTreeSet<(String, String)>,
    vertical: bool,
    gap: f64,
    extent: f64,
    header: f64,
) {
    let cross = |r: &Rect| {
        if vertical {
            (r.x, r.width)
        } else {
            (r.y, r.height)
        }
    };
    let low = if vertical { 24. } else { header };
    for _ in 0..3 {
        for ids in levels.values() {
            for (index, id) in ids.iter().enumerate() {
                let Some(current) = placed.get(id).cloned() else {
                    continue;
                };
                let centres: Vec<f64> = links
                    .iter()
                    .filter_map(|(a, b)| {
                        let other = if a == id {
                            b
                        } else if b == id {
                            a
                        } else {
                            return None;
                        };
                        placed.get(other).map(|r| {
                            let (start, size) = cross(r);
                            start + size / 2.
                        })
                    })
                    .collect();
                if centres.is_empty() {
                    continue;
                }
                let target = centres.iter().sum::<f64>() / centres.len() as f64;
                let (_, size) = cross(&current);
                let left = if index > 0 {
                    let (start, width) = cross(&placed[&ids[index - 1]]);
                    start + width + gap
                } else {
                    low
                };
                let right = if index + 1 < ids.len() {
                    cross(&placed[&ids[index + 1]]).0 - gap - size
                } else {
                    extent - gap - size
                };
                if left > right {
                    continue;
                }
                let start = (target - size / 2.).clamp(left, right);
                let rect = placed.get_mut(id).expect("placed node");
                if vertical {
                    rect.x = start;
                } else {
                    rect.y = start;
                }
            }
        }
    }
}

/// The candidate-track router, as in the prototype: initial routes, then improvement or repair.
fn legacy_routes(
    graph: &Graph,
    boxes: &BTreeMap<String, Rect>,
    optimize: usize,
    options: &LayoutOptions,
    port_context: &ports::PortContext<'_>,
    stop: &dyn Fn() -> bool,
    search: &mut arqlet_routing::channel::SearchCounters,
    plans: &layered_plan::LayeredPlans,
    narrow: &mut Vec<(String, usize, f64)>,
    prepared: Option<constructive::Preparation>,
) -> Result<Vec<Route>, Abort> {
    let initial_routes = route(graph, boxes, options, search, port_context);
    // Experimental (scalable organic placement): when every edge can only be drawn straight, the orthogonal routes would be
    // replaced by the straight edges anyway; the routes from port to port stand in for them, and the edges a straight line
    // cannot take are routed around the nodes afterwards (`styles::route_orthogonal_around`).
    if options.scalable_stress && styles::only_straight(graph, options) {
        return Ok(initial_routes);
    }
    if options.layered_construction {
        return Ok(layered_construction_routes(
            graph,
            boxes,
            optimize,
            options,
            port_context,
            initial_routes,
            stop,
            search,
            plans,
            narrow,
            prepared,
        )?);
    }
    if optimize > 0 {
        let rects = absolute_all(graph, boxes);
        Ok(arqlet_routing::improve_until_counted(
            graph,
            &rects,
            &initial_routes,
            routing_params(options),
            stop,
            search,
        )?)
    } else {
        Ok(arqlet_routing::repair_with_counted(
            graph,
            &absolute_all(graph, boxes),
            &initial_routes,
            routing_params(options),
            search,
        ))
    }
}

/// The id prefix of a long-edge dummy (experimental layered construction). A control character, so no node id can start
/// with it by accident.
const DUMMY_PREFIX: &str = "\u{1}dummy:";
/// The prefix of a border node (plan section 4a, step 6): a dummy where an edge crosses its container's border.
const BORDER_PREFIX: &str = "\u{1}dummy:border:";
/// Side nodes (ADR 0017): where an edge enters or leaves an area on a side of its parent's flow.
pub(crate) const SIDE_IN_PREFIX: &str = "\u{1}dummy:side-in:";
pub(crate) const SIDE_OUT_PREFIX: &str = "\u{1}dummy:side-out:";

/// The spacing of the constructed layered routes: the same obstacle margin and track spacing the general router uses.
pub fn constructive_spacing(options: &LayoutOptions) -> constructive::Spacing {
    constructive::Spacing {
        margin: routing_params(options).clearance,
        track: options.track_spacing,
        through_borders: options.hierarchical_ordering,
        probe: false,
        port_sides: options.port_sides && options.single_pass,
        search_window: options.route_search_window,
    }
}

/// Moves the first (`at_start`) or last point of an orthogonal route to `to`, a port slot on the same side of the node: the
/// end segment keeps its direction, and a jog at its far end joins the old course.
///
/// With `slide` (experimental, consistent layered pipeline), the end segment moves to the new slot as far as its first corner
/// instead, so that the route does not join its old course on the slot another edge now takes; a route without a corner
/// gets the jog.
fn reattach(points: &mut Vec<Point>, at_start: bool, to: Point, slide: bool) {
    if points.len() < 2 {
        return;
    }
    if !at_start {
        points.reverse();
    }
    let (end, next) = (points[0].clone(), points[1].clone());
    let horizontal = (end.y - next.y).abs() < 1e-9;
    if slide {
        let on_line = |p: &Point| {
            if horizontal {
                (p.y - end.y).abs() < 1e-9
            } else {
                (p.x - end.x).abs() < 1e-9
            }
        };
        let corner = (1..points.len())
            .take_while(|&i| on_line(&points[i]))
            .last();
        if let Some(k) = corner.filter(|&k| k + 1 < points.len()) {
            for p in points[1..=k].iter_mut() {
                if horizontal {
                    p.y = to.y;
                } else {
                    p.x = to.x;
                }
            }
            points[0] = to;
            if !at_start {
                points.reverse();
            }
            return;
        }
    }
    let jog = if horizontal {
        Point { x: next.x, y: to.y }
    } else {
        Point { x: to.x, y: next.y }
    };
    points[0] = to;
    points.insert(1, jog);
    if !at_start {
        points.reverse();
    }
}

/// Provisional (experimental layered construction, plan section 4a): the derived layout graphs of the layered areas, as the
/// complete first layout of `graph` with `options` leaves them (the layout of an import, without refinement). For tests and
/// measurements; the layout passes keep their own plans.
pub fn layered_plans(graph: &Graph, options: &LayoutOptions) -> layered_plan::LayeredPlans {
    let mut run = Run::new(&|| false);
    let all: BTreeSet<String> = graph.nodes.iter().map(|n| n.id.clone()).collect();
    match compute_mode(graph, None, &all, 0, options, &mut run) {
        Ok(_) => run.plans,
        Err(_) => layered_plan::LayeredPlans::new(),
    }
}

const PLANS_ONLY: &str = "internal: plans only";

/// Provisional (`separateContainers`, ADR 0038): the plans of all layered areas after the order-only placement and the
/// hierarchical sweep (ranks, chains, border and side nodes, order; no coordinates), without the placement, the growth and the
/// routing that follow. `None` when the layout does not reach the sweep (the views the option does not apply to).
pub fn ordered_plans(graph: &Graph, options: &LayoutOptions) -> Option<layered_plan::LayeredPlans> {
    let mut run = Run::new(&|| false);
    run.plans_only = true;
    let all: BTreeSet<String> = graph.nodes.iter().map(|n| n.id.clone()).collect();
    let _ = compute_mode(graph, None, &all, 0, options, &mut run);
    (!run.plans.is_empty()).then_some(run.plans)
}

/// Provisional (experimental layered construction): the routes the construction builds for a drawing, from the ports the
/// layout resolves for it (not from the published ports, which take the ends of the finished routes).
pub fn layered_constructed_routes(
    graph: &Graph,
    boxes: &BTreeMap<String, Rect>,
    options: &LayoutOptions,
) -> Vec<Route> {
    layered_construction(graph, boxes, options).routes
}

/// Diagnostic (plan section 4a): the whole construction of `layered_constructed_routes`, with the delegated edges and how
/// many edges were built from the plans' sections.
pub fn layered_construction(
    graph: &Graph,
    boxes: &BTreeMap<String, Rect>,
    options: &LayoutOptions,
) -> constructive::Construction {
    // The ports and sections follow the plans, as in the layout pass; the plans of a first placement are those of an import.
    let plans = layered_plans(graph, options);
    let resolved = ports::PortContext::new(graph)
        .with_flow_sides(options.layered_construction)
        .with_names(options)
        .with_loop_space(options.loop_space)
        .with_order_keys(layered_plan::port_keys(&plans, graph))
        .with_end_sides(layered_plan::end_sides(&plans, graph, options.single_pass))
        .resolve_with(
            boxes,
            options.port_placement,
            options.min_port_spacing,
            &options.rows_in_use(),
            options.row_port_order,
        );
    let rects = absolute_all(graph, boxes);
    constructive::construct_planned(
        graph,
        &rects,
        &resolved,
        constructive_spacing(options),
        &BTreeMap::new(),
        &plans,
    )
}

/// The routes of a layered area's constructed edges are kept as constructed; the other edges are routed (or repaired)
/// around them, as fixed occupancy. The result lists the routes in the order of the graph's edges.
#[allow(clippy::too_many_arguments)]
fn layered_construction_routes(
    graph: &Graph,
    boxes: &BTreeMap<String, Rect>,
    optimize: usize,
    options: &LayoutOptions,
    port_context: &ports::PortContext<'_>,
    initial_routes: Vec<Route>,
    stop: &dyn Fn() -> bool,
    search: &mut arqlet_routing::channel::SearchCounters,
    plans: &layered_plan::LayeredPlans,
    narrow: &mut Vec<(String, usize, f64)>,
    prepared: Option<constructive::Preparation>,
) -> Result<Vec<Route>, Abort> {
    let rects = absolute_all(graph, boxes);
    let resolved = port_context.resolve_with(
        boxes,
        options.port_placement,
        options.min_port_spacing,
        &options.rows_in_use(),
        options.row_port_order,
    );
    let params = routing_params(options);
    let spacing = constructive_spacing(options);
    let built = constructive::construct_planned_from(
        graph,
        &rects,
        &resolved,
        spacing,
        &BTreeMap::new(),
        plans,
        prepared,
    );
    search.reused_preparations += usize::from(built.reused_preparation);
    search.construction.add(&built.work);
    *narrow = built.narrow_channels.clone();
    let constructed: BTreeMap<&str, &Route> =
        built.routes.iter().map(|r| (r.id.as_str(), r)).collect();
    // A delegated edge whose port slot the construction moved starts from the new slot; the router keeps a route's ends.
    let moved: BTreeMap<&str, (&Option<Point>, &Option<Point>)> = built
        .moved_ends
        .iter()
        .map(|(id, source, target)| (id.as_str(), (source, target)))
        .collect();
    let rest: Vec<Route> = initial_routes
        .into_iter()
        .filter(|r| !constructed.contains_key(r.id.as_str()))
        .map(|mut r| {
            if let Some((source, target)) = moved.get(r.id.as_str()) {
                if let Some(p) = source {
                    reattach(
                        &mut r.points,
                        true,
                        p.clone(),
                        options.hierarchical_ordering,
                    );
                }
                if let Some(p) = target {
                    reattach(
                        &mut r.points,
                        false,
                        p.clone(),
                        options.hierarchical_ordering,
                    );
                }
            }
            r
        })
        .collect();
    search.constructed_routes += built.routes.len();
    search.delegated_routes += rest.len();
    #[cfg(feature = "benchmark-timings")]
    search.delegation_reasons.extend(
        built
            .delegated
            .iter()
            .map(|(id, reason)| (id.clone(), format!("{reason:?}"))),
    );
    let delegated_started = stage_timer_start();
    let routed = if optimize > 0 {
        arqlet_routing::improve_until_counted_with_fixed(
            graph,
            &rects,
            &rest,
            &built.routes,
            params,
            stop,
            search,
        )?
    } else {
        arqlet_routing::repair_with_counted(graph, &rects, &rest, params, search)
    };
    search.delegated_nanos = search
        .delegated_nanos
        .saturating_add(elapsed_nanos(delegated_started));
    let mut by_id: BTreeMap<String, Route> =
        routed.into_iter().map(|r| (r.id.clone(), r)).collect();
    for route in &built.routes {
        by_id.insert(route.id.clone(), route.clone());
    }
    Ok(graph
        .edges
        .iter()
        .filter_map(|e| by_id.remove(e.id.as_str()))
        .collect())
}

/// Stub length outside each port, as in the prototype's routes.
const STUB: f64 = 20.;

/// Provisional (#771): the absolute boxes of the triangle and polygon nodes of a graph (empty for a graph without them).
fn outlined_rects(graph: &Graph, boxes: &BTreeMap<String, Rect>) -> BTreeMap<String, Rect> {
    let outlined = |n: &Node| {
        matches!(
            n.shape,
            arqlet_model::NodeShape::Triangle | arqlet_model::NodeShape::Polygon
        )
    };
    if !graph.nodes.iter().any(outlined) {
        return BTreeMap::new();
    }
    let all = absolute_all(graph, boxes);
    graph
        .nodes
        .iter()
        .filter(|n| outlined(n))
        .filter_map(|n| all.get(&n.id).map(|r| (n.id.clone(), r.clone())))
        .collect()
}

/// Provisional (#1138): the absolute footprints of the nodes that have a name outside their box (empty without `nodeNames`).
fn footprint_rects(
    graph: &Graph,
    boxes: &BTreeMap<String, Rect>,
    options: &LayoutOptions,
) -> BTreeMap<String, Rect> {
    if options.node_names.is_empty() {
        return BTreeMap::new();
    }
    let all = absolute_all(graph, boxes);
    options
        .node_names
        .keys()
        .filter_map(|id| all.get(id).map(|r| (id.clone(), r.clone())))
        .collect()
}

/// Provisional (#771): the room between a port on an outline and the side of its node's box it faces: what a stub adds to
/// start outside the box. Zero for a port of any other node.
fn outline_room(outlined: &BTreeMap<String, Rect>, port: &ResolvedPort) -> f64 {
    let Some(r) = outlined.get(port.node_id.as_str()) else {
        return 0.;
    };
    match port.side {
        PortSide::Left => port.position.x - r.x,
        PortSide::Right => r.x + r.width - port.position.x,
        PortSide::Top => port.position.y - r.y,
        PortSide::Bottom => r.y + r.height - port.position.y,
    }
    .max(0.)
}

/// #1062: the two stubs of one edge when its ports face each other (opposite sides, the target ahead of the source along the
/// source's outward axis) and the stubs together are longer than the gap between the ports: the departure point would lie
/// beyond the arrival point and the route would run back. Both are then shortened to half the gap, so they meet halfway: a
/// straight route when the ports are aligned, a simple Z otherwise. `None` when the stubs fit (or the ports do not face).
fn facing_stubs(
    source: &ResolvedPort,
    target: &ResolvedPort,
    depart: &Point,
    arrive: &Point,
) -> Option<(Point, Point)> {
    let axis = |p: &ResolvedPort| match p.side {
        PortSide::Left => (-1., 0.),
        PortSide::Right => (1., 0.),
        PortSide::Top => (0., -1.),
        PortSide::Bottom => (0., 1.),
    };
    let (d, e) = (axis(source), axis(target));
    if d.0 + e.0 != 0. || d.1 + e.1 != 0. {
        return None;
    }
    let along = |from: &Point, to: &Point| (to.x - from.x) * d.0 + (to.y - from.y) * d.1;
    let gap = along(&source.position, &target.position);
    let out = along(&source.position, depart);
    let back = along(arrive, &target.position);
    if gap <= 0. || out + back <= gap {
        return None;
    }
    let half = gap / 2.;
    Some((
        Point {
            x: source.position.x + d.0 * half,
            y: source.position.y + d.1 * half,
        },
        Point {
            x: target.position.x + e.0 * half,
            y: target.position.y + e.1 * half,
        },
    ))
}

/// Message for uninterruptible call sites: a search with a stop callback that never fires cannot return `Stopped`.
const UNINTERRUPTED: &str = "a search without a stop signal cannot be interrupted";

/// Channel routing for every edge: ports, stubs and node margins come from the layout.
/// Every congestion round of the channel router for this view, each as a complete route set.
/// The channel ends of a view (ports and stubs) and the absolute rectangles they are routed in.
fn channel_ends(
    graph: &Graph,
    boxes: &BTreeMap<String, Rect>,
    options: &LayoutOptions,
    counters: &mut SearchCounters,
    port_context: &ports::PortContext<'_>,
) -> (
    BTreeMap<String, Rect>,
    Vec<arqlet_routing::channel::ChannelEnd>,
) {
    let port_started = stage_timer_start();
    let resolved = port_context.resolve_with(
        boxes,
        options.port_placement,
        options.min_port_spacing,
        &options.rows_in_use(),
        options.row_port_order,
    );
    counters.port_resolution_nanos = counters
        .port_resolution_nanos
        .saturating_add(elapsed_nanos(port_started));
    let by_end: BTreeMap<(&str, &str), &ResolvedPort> = resolved
        .iter()
        .map(|p| ((p.edge_id.as_str(), p.endpoint.as_str()), p))
        .collect();
    let rects = absolute_all(graph, boxes);
    let margin = routing_margin(options);
    // Stubs start 20 units outside a port, but a stub inside another node's margin cannot be routed
    // from. Such stubs are shortened, in steps, until they lie outside every margin.
    let margins: Vec<Rect> = rects
        .values()
        .map(|r| Rect {
            x: r.x - margin,
            y: r.y - margin,
            width: r.width + 2. * margin,
            height: r.height + 2. * margin,
        })
        .collect();
    // With a required clearance the stub starts outside the clearance of its own node too: the search starts there, so the
    // route leaves the port and then keeps the clearance (ADR 0005). The stub is the attachment exception for its own node.
    let required = options.required_clearance.unwrap_or(0.);
    // Provisional (#771): the port of a triangle or polygon lies on its outline, inside its box. The stub then starts outside
    // the box (the room between the port and the box's side is added), so that the route does not run back through the node.
    let outlined = outlined_rects(graph, boxes);
    // Provisional (#1138): a port of a node with a name outside its box lies on the box inside its footprint.
    let footprints = footprint_rects(graph, boxes, options);
    let stub = |port: &ResolvedPort| -> Point {
        let first = if required > 0. {
            margin.max(STUB)
        } else {
            STUB
        };
        let room = outline_room(&outlined, port).max(outline_room(&footprints, port));
        for distance in [first, STUB, 12., 8., 6.] {
            let point = ports::outward(port, distance + room);
            let inside = margins.iter().zip(rects.keys()).any(|(m, id)| {
                (required <= 0. || id != &port.node_id)
                    && point.x > m.x + 1e-6
                    && point.x < m.x + m.width - 1e-6
                    && point.y > m.y + 1e-6
                    && point.y < m.y + m.height - 1e-6
            });
            if !inside {
                return point;
            }
        }
        ports::outward(port, STUB + room)
    };
    let ends: Vec<arqlet_routing::channel::ChannelEnd> = graph
        .edges
        .iter()
        .filter_map(|edge| {
            let target = edge.target.as_deref()?;
            let source_port = by_end.get(&(edge.id.as_str(), "source"))?;
            let target_port = by_end.get(&(edge.id.as_str(), "target"))?;
            let (depart, arrive) = (stub(source_port), stub(target_port));
            let (depart, arrive) = facing_stubs(source_port, target_port, &depart, &arrive)
                .unwrap_or((depart, arrive));
            Some(arqlet_routing::channel::ChannelEnd {
                edge_id: edge.id.clone(),
                source: edge.source.clone(),
                target: target.to_string(),
                start: source_port.position.clone(),
                depart,
                arrive,
                end: target_port.position.clone(),
            })
        })
        .collect();
    (rects, ends)
}

fn channel_rounds(
    graph: &Graph,
    boxes: &BTreeMap<String, Rect>,
    options: &LayoutOptions,
    crossing: f64,
    selection: arqlet_routing::channel::Selection,
    counters: &mut arqlet_routing::channel::SearchCounters,
    stop: &dyn Fn() -> bool,
    port_context: &ports::PortContext<'_>,
) -> Result<Vec<Vec<Route>>, arqlet_routing::channel::Stopped> {
    let (rects, ends) = channel_ends(graph, boxes, options, counters, port_context);
    let margin = routing_margin(options);
    arqlet_routing::channel::route_channel_rounds(
        graph,
        &rects,
        &ends,
        margin,
        options.track_spacing,
        crossing,
        options.strict_clearance,
        selection,
        counters,
        stop,
    )
}

/// Routes only the `changed` edges of a channel view, around the unchanged `fixed` routes (see `route_active`).
fn channel_subset_routes(
    graph: &Graph,
    boxes: &BTreeMap<String, Rect>,
    options: &LayoutOptions,
    changed: &BTreeSet<String>,
    fixed: &[Route],
    counters: &mut arqlet_routing::channel::SearchCounters,
    stop: &dyn Fn() -> bool,
    port_context: &ports::PortContext<'_>,
) -> Result<Option<Vec<Route>>, arqlet_routing::channel::Stopped> {
    let (rects, ends) = channel_ends(graph, boxes, options, counters, port_context);
    let margin = routing_margin(options);
    arqlet_routing::channel::route_active(
        graph,
        &rects,
        &ends,
        margin,
        options.track_spacing,
        fixed,
        changed,
        options.strict_clearance,
        counters,
        stop,
    )
}

/// Channel routes for a view. `select = false` gives the last congestion round (the initial layout, and the
/// baseline every candidate is compared with). `select = true` lets an earlier round replace it when its shared key
/// is strictly smaller; a round whose measurement fails is excluded, never scored. Selection is used only as an
/// extra refinement candidate (see `reroute`), so the baseline stays in the candidate set.
fn best_channel_routes(
    graph: &Graph,
    boxes: &BTreeMap<String, Rect>,
    options: &LayoutOptions,
    select: bool,
    crossing: f64,
    selection: arqlet_routing::channel::Selection,
    counters: &mut arqlet_routing::channel::SearchCounters,
    stop: &dyn Fn() -> bool,
    port_context: &ports::PortContext<'_>,
) -> Result<Vec<Route>, arqlet_routing::channel::Stopped> {
    let mut rounds = channel_rounds(
        graph,
        boxes,
        options,
        crossing,
        selection,
        counters,
        stop,
        port_context,
    )?;
    let Some(last) = rounds.pop() else {
        return Ok(Vec::new());
    };
    if !select {
        return Ok(last);
    }
    let port_started = stage_timer_start();
    let ports: BTreeMap<(String, String), String> = port_context
        .resolve_with(
            boxes,
            options.port_placement,
            options.min_port_spacing,
            &options.rows_in_use(),
            options.row_port_order,
        )
        .into_iter()
        .map(|p| ((p.edge_id, p.endpoint), p.id))
        .collect();
    counters.port_resolution_nanos = counters
        .port_resolution_nanos
        .saturating_add(elapsed_nanos(port_started));
    let projected = if needs_projected(&options.objectives) {
        projected_of(
            graph,
            boxes,
            options.objectives.contains(&Objective::EndToEnd),
        )
    } else {
        (0, 0.)
    };
    let key = |routes: &[Route]| {
        let drawn = match options.bundling {
            Bundling::None => routes.to_vec(),
            Bundling::Complete => bundle_complete(graph, routes.to_vec()),
        };
        conflict_key(
            &drawing_of(graph, boxes, &drawn, &ports, options.track_spacing),
            &options.objectives,
            projected,
            clearance(options),
        )
    };
    let mut best = last;
    let mut best_key = key(&best).ok();
    for round in rounds.into_iter().rev() {
        if let Ok(candidate) = key(&round) {
            if best_key
                .as_ref()
                .is_none_or(|known| improves(&candidate, known))
            {
                best = round;
                best_key = Some(candidate);
            }
        }
    }
    Ok(best)
}

/// The shared conflict key of a published snapshot, in the configured objective order. Lower is better; keys compare
/// lexicographically. The same function scores channel rounds and gates the refinement result.
/// Re-applies the straight edges of a snapshot to its routes (see `styles::apply_straight_edges`).
pub use styles::apply_straight_edges;

pub fn published_key(snapshot: &Snapshot) -> Result<Vec<i64>, String> {
    Ok(published_evaluation(snapshot)?.0)
}

/// The published conflict key and the shared metric of a snapshot (`published_key`, `published_metrics`) from one
/// measurement of its drawing: the two differ only in the clearance the routes keep from nodes, and the rest is measured
/// once (`arqlet_scene::metrics::measure_variants`). The same values as the two on their own.
pub fn published_evaluation(
    snapshot: &Snapshot,
) -> Result<(Vec<i64>, arqlet_scene::metrics::Metrics), String> {
    let drawing = published_drawing(snapshot);
    let key_clearance = clearance(&snapshot.options);
    let mut variants = vec![(key_clearance, false)];
    if let Some(required) = snapshot.options.required_clearance {
        variants.push((required, true));
    }
    let mut measured = arqlet_scene::metrics::measure_variants(&drawing, &variants)?;
    let published = if measured.len() == 2 {
        measured.pop().expect("the published variant")
    } else {
        measured[0].clone()
    };
    let key_metrics = measured.remove(0);
    let projected = if needs_projected(&snapshot.options.objectives) {
        projected_of(
            &snapshot.graph,
            &snapshot.boxes,
            snapshot.options.objectives.contains(&Objective::EndToEnd),
        )
    } else {
        (0, 0.)
    };
    let key = key_of(&key_metrics, &snapshot.options.objectives, projected);
    Ok((key, published))
}

/// The single acceptance rule for published conflict keys: a candidate improves an incumbent when its key is
/// smaller. Every acceptance site calls this, so a change of rule (docs/adr/0002-quality-model.md) is one edit.
pub fn improves(candidate: &[i64], incumbent: &[i64]) -> bool {
    candidate < incumbent
}

/// The distance routes keep from node borders. A required clearance is strictly inside this distance: routes lie a track
/// spacing outside it, so none is counted as within the clearance.
fn routing_margin(options: &LayoutOptions) -> f64 {
    let base = options.routing_clearance.max(NODE_MARGIN);
    options
        .required_clearance
        .map_or(base, |c| base.max(c + options.track_spacing))
}

/// The shadow M0 evaluation of a published snapshot under the default quality model. It is reported only and never
/// used for acceptance; see docs/adr/0002-quality-model.md. Measured on the same drawing as `published_key`.
pub fn shadow_evaluation(snapshot: &Snapshot) -> Result<arqlet_scene::quality::Evaluation, String> {
    let metrics = published_metrics(snapshot)?;
    arqlet_scene::quality::evaluate_with(
        &metrics,
        &arqlet_scene::quality::QualityModel::shadow_default(),
        snapshot.options.required_clearance.is_some(),
    )
}

/// The shared metric of a snapshot, measured on the drawing the published key uses.
pub fn published_metrics(snapshot: &Snapshot) -> Result<arqlet_scene::metrics::Metrics, String> {
    let drawing = published_drawing(snapshot);
    // A required clearance is a requirement for the routes' own nodes too (ADR 0011); the preferred margin is a weight.
    let mut metrics = match snapshot.options.required_clearance {
        Some(required) => arqlet_scene::metrics::measure_with_requirement(&drawing, required),
        None => {
            arqlet_scene::metrics::measure_with_clearance(&drawing, clearance(&snapshot.options))
        }
    }?;
    // Provisional (#1088): the segments off the 45 degree grid count only where an area is meant to be octilinear.
    if has_octilinear_area(&snapshot.graph) {
        metrics.slanted_segments = arqlet_scene::metrics::slanted_segments(&drawing);
    }
    Ok(metrics)
}

/// Whether the root or a container is laid out with the `octilinear` strategy.
fn has_octilinear_area(graph: &Graph) -> bool {
    let octilinear = |parent: Option<&str>| {
        matches!(graph.area_mode(parent), Ok(arqlet_model::Mode::Octilinear))
    };
    octilinear(None)
        || graph.nodes.iter().any(|n| {
            graph
                .nodes
                .iter()
                .any(|c| c.parent_id.as_deref() == Some(&n.id))
                && octilinear(Some(&n.id))
        })
}

/// The hard violations of a measured drawing (ADR 0002, ADR 0005): node overlaps, edge-node hits and container
/// traversals, unintended shared edge segments and, when a clearance is required, near-node pairs. A published result
/// without any is valid. The sum orders two invalid results: fewer is a repair, whatever the kind.
pub fn hard_violations(
    metrics: &arqlet_scene::metrics::Metrics,
    clearance_required: bool,
) -> usize {
    metrics.sibling_overlaps
        + metrics.cross_branch_overlaps
        + metrics.line_node_hits
        + metrics.container_traversals
        + metrics.shared_line_pairs
        + if clearance_required {
            metrics.hug_pairs
        } else {
            0
        }
}

/// The node clearance route proximity is measured with: the required one when set, otherwise the preferred margin.
/// Rounds in which an area that holds a grown container arranges again.
const REPLACE_ROUNDS: usize = 2;

/// Repairs the organic areas. A container grows for its children after the repair; when the area that holds it is not organic
/// (layered, tree or radial), that area made no room for the growth, so it arranges again from the repaired boxes: the
/// children of every area keep their repaired positions as the warm start, and the area that holds the grown container places
/// it with its new size. A bounded number of rounds; what remains is reported by the repair and the validator.
fn repair_and_replace(
    graph: &Graph,
    index: &GraphIndex<'_>,
    port_context: &ports::PortContext<'_>,
    options: &LayoutOptions,
    boxes: &mut BTreeMap<String, Rect>,
    memo: &mut repair::Memo,
    (optimize, minimum, gaps, orientations): (
        usize,
        &BTreeMap<String, (f64, f64)>,
        &BTreeMap<(String, String), f64>,
        &mut BTreeMap<String, Orientation>,
    ),
    search: &mut SearchCounters,
    plans: &mut layered_plan::LayeredPlans,
    ordering: &mut placement_order::Memo,
    capacity_seeds: &mut Vec<CapacitySeed>,
) -> Vec<arqlet_model::GeometryIssue> {
    let repair_started = stage_timer_start();
    let port_resolution_nanos = std::cell::Cell::new(0);
    // The placements the repair makes again are counted as `placement`, not twice (#880).
    let mut replaced_nanos = 0u64;
    // The containers whose parent area is not organic: only they need the parent to make room.
    let held: Vec<&str> = graph
        .nodes
        .iter()
        .filter(|n| {
            let node = index.index_of(&n.id).expect("validated graph node");
            !index.children[node].is_empty()
                && graph
                    .area_mode(index.parents[node].map(|parent| index.nodes[parent].id.as_str()))
                    != Ok(Mode::Organic)
        })
        .map(|n| n.id.as_str())
        .collect();
    let all: BTreeSet<String> = graph.nodes.iter().map(|n| n.id.clone()).collect();
    let mut issues;
    let mut round = 0;
    loop {
        let before: Vec<(f64, f64)> = held
            .iter()
            .map(|id| (boxes[*id].width, boxes[*id].height))
            .collect();
        // After the last re-arranging a repair may not grow a container: nothing would make room for it afterwards.
        issues = memo.run(
            graph,
            options,
            boxes,
            round < REPLACE_ROUNDS,
            &port_resolution_nanos,
            port_context,
        );
        let grew = held
            .iter()
            .zip(&before)
            .any(|(id, b)| boxes[*id].width > b.0 + 1e-9 || boxes[*id].height > b.1 + 1e-9);
        if !grew || round >= REPLACE_ROUNDS {
            search.repair_exhausted |= memo.exhausted(options);
            search.repair_scans = search.repair_scans.saturating_add(memo.scans());
            search.repair_capped |= memo.capped(options);
            search.port_resolution_nanos = search
                .port_resolution_nanos
                .saturating_add(port_resolution_nanos.get());
            search.repair_nanos = search
                .repair_nanos
                .saturating_add(elapsed_nanos(repair_started).saturating_sub(replaced_nanos));
            return issues;
        }
        round += 1;
        let placement_started = stage_timer_start();
        search.next_placement_pass_reason = Some("repair_replacement".into());
        place(
            None,
            graph,
            index,
            boxes,
            false,
            &all,
            &mut Vec::new(),
            orientations,
            optimize,
            options,
            minimum,
            gaps,
            search,
            plans,
            ordering,
            capacity_seeds,
        );
        let placed = elapsed_nanos(placement_started);
        replaced_nanos = replaced_nanos.saturating_add(placed);
        search.placement_nanos = search.placement_nanos.saturating_add(placed);
    }
}

/// Whether the root and every container with children are arranged organically.
fn all_areas_organic(graph: &Graph) -> bool {
    let areas: BTreeSet<Option<&str>> = std::iter::once(None)
        .chain(
            graph
                .nodes
                .iter()
                .filter_map(|n| n.parent_id.as_deref())
                .map(Some),
        )
        .collect();
    areas
        .into_iter()
        .all(|area| graph.area_mode(area) == Ok(Mode::Organic))
}

fn clearance(options: &LayoutOptions) -> f64 {
    options
        .required_clearance
        .unwrap_or(arqlet_scene::metrics::HUG_MARGIN)
}

/// The drawing the published key is measured on: the drawn routes of a snapshot with their ports.
pub fn published_drawing(snapshot: &Snapshot) -> arqlet_scene::metrics::Drawing {
    let mut drawn: Vec<Route> = snapshot
        .routes
        .iter()
        .filter(|r| r.bundle_of.is_none())
        .cloned()
        .collect();
    // With a routing style set, the drawing is what the scene draws (a polyline is pulled taut), not the orthogonal route
    // the router produced. The default has no style and measures the routes as they are.
    if snapshot.graph.default_routing.is_some() || !snapshot.graph.container_routing.is_empty() {
        if let Ok(scene) = arqlet_scene::build_corner_scene(snapshot) {
            let corners: BTreeMap<&str, &Vec<Point>> = scene
                .routes
                .iter()
                .map(|r| (r.id.as_str(), &r.points))
                .collect();
            for route in &mut drawn {
                if let Some(points) = corners.get(route.id.as_str()) {
                    route.points = (*points).clone();
                }
            }
        }
    }
    let ports: BTreeMap<(String, String), String> = snapshot
        .resolved_ports
        .iter()
        .map(|p| ((p.edge_id.clone(), p.endpoint.clone()), p.id.clone()))
        .collect();
    let mut drawing = drawing_of(
        &snapshot.graph,
        &snapshot.boxes,
        &drawn,
        &ports,
        snapshot.options.track_spacing,
    );
    drawing.buses = snapshot
        .graph
        .effective_buses_with(snapshot.options.trunks)
        .iter()
        .map(|b| b.edges.clone())
        .collect();
    drawing
}

/// Shared conflict values in the configured objective order. Each objective maps to its shared-metric counterpart:
/// units follow the metric (pairs, points, hundredths). `ProjectedCrossings` and `EndToEnd` come from `projected`,
/// the same values the quality comparison uses, so the key and the comparison cannot disagree. A failed
/// measurement is an error; no candidate is scored as if it were empty.
fn conflict_key(
    drawing: &arqlet_scene::metrics::Drawing,
    objectives: &[Objective],
    projected: (usize, f64),
    clearance: f64,
) -> Result<Vec<i64>, String> {
    let m = arqlet_scene::metrics::measure_with_clearance(drawing, clearance)?;
    Ok(key_of(&m, objectives, projected))
}

/// The conflict key of measured metrics (`conflict_key`).
fn key_of(
    m: &arqlet_scene::metrics::Metrics,
    objectives: &[Objective],
    projected: (usize, f64),
) -> Vec<i64> {
    objectives
        .iter()
        .map(|objective| match objective {
            Objective::SiblingOverlaps => (m.sibling_overlaps + m.cross_branch_overlaps) as i64,
            Objective::EdgeNodeHits => (m.line_node_hits + m.container_traversals) as i64,
            Objective::SharedRoutePairs => m.shared_line_pairs as i64,
            Objective::NearNodeSegments => m.hug_pairs as i64,
            Objective::RoutedCrossings => (m.crossings + m.shared_endpoint_crossings) as i64,
            Objective::Bends => m.bends as i64,
            Objective::Cost => (m.length * 100.).round() as i64,
            Objective::ProjectedCrossings => projected.0 as i64,
            Objective::EndToEnd => end_to_end_units(projected.1),
        })
        .collect()
}

/// Absolute geometry of drawn routes for the shared metric. Port identities come from the resolved ports.
fn drawing_of(
    graph: &Graph,
    boxes: &BTreeMap<String, Rect>,
    routes: &[Route],
    ports: &BTreeMap<(String, String), String>,
    track_spacing: f64,
) -> arqlet_scene::metrics::Drawing {
    use arqlet_scene::metrics::{DrawEdge, DrawNode, Drawing};
    let parents: BTreeMap<&str, Option<&str>> = graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let containers: BTreeSet<&str> = parents.values().flatten().copied().collect();
    let absolute = absolute_all(graph, boxes);
    let nodes = graph
        .nodes
        .iter()
        .map(|n| {
            let rect = &absolute[&n.id];
            DrawNode {
                id: n.id.clone(),
                parent_id: n.parent_id.clone(),
                container: containers.contains(n.id.as_str()),
                x: rect.x,
                y: rect.y,
                width: rect.width,
                height: rect.height,
                shape: n.shape,
                corners: n.unit_outline(),
            }
        })
        .collect();
    let by_id: BTreeMap<&str, &Route> = routes.iter().map(|r| (r.id.as_str(), r)).collect();
    let edges = graph
        .edges
        .iter()
        .filter_map(|e| {
            let target = e.target.clone()?;
            let route = by_id.get(e.id.as_str())?;
            Some(DrawEdge {
                id: e.id.clone(),
                source: e.source.clone(),
                target,
                points: route.points.clone(),
                source_port: ports.get(&(e.id.clone(), "source".into())).cloned(),
                target_port: ports.get(&(e.id.clone(), "target".into())).cloned(),
                bundle_id: None,
            })
        })
        .collect();
    Drawing {
        nodes,
        edges,
        track_spacing,
        buses: Vec::new(),
    }
}

/// Routing parameters from the view options; the defaults reproduce the prototype.
fn routing_params(options: &LayoutOptions) -> arqlet_routing::Params {
    arqlet_routing::Params {
        // A required clearance inflates the obstacles by a track more than itself, as `routing_margin` does.
        clearance: options
            .required_clearance
            .map_or(options.routing_clearance, |c| {
                options.routing_clearance.max(c + options.track_spacing)
            }),
        track: options.track_spacing,
        corridors: options.routing_corridors,
        // Shared edge segments are hard once a clearance is required (ADR 0005), so the tracks are separated then too.
        spread: options.routing_track_separation || options.required_clearance.is_some(),
        rail_offset: if options.required_clearance.is_some() {
            options.track_spacing
        } else {
            12.
        },
        own_clearance: options
            .required_clearance
            .map_or(0., |c| c + options.track_spacing),
        sparse_grid: options.sparse_repair_grid,
        // Set by the repair from the graph (#1146).
        sparse_last: false,
    }
}

/// Rounds up to the placement grid; a zero grid leaves the value unchanged.
/// The steps of stress relaxation a force-directed continuation takes from the positions it starts with. Few, so that a
/// drag moves the neighbours a little at a time and each step stays quick.
const FORCE_STEPS: usize = 8;

/// The least diameter of a circle node that has no measured size (an engineering default, not a measurement): it grows with
/// the label.
const DEFAULT_CIRCLE_DIAMETER: f64 = 72.;

fn snap(value: f64, grid: f64) -> f64 {
    if grid > 0. {
        (value / grid).ceil() * grid
    } else {
        value
    }
}

/// Clearance kept between a pinned leaf and the siblings around it.
const PIN_CLEARANCE: f64 = 12.;

/// Whether two sibling rectangles are closer than the pin clearance.
fn crowded(a: &Rect, b: &Rect) -> bool {
    a.x < b.x + b.width + PIN_CLEARANCE
        && b.x < a.x + a.width + PIN_CLEARANCE
        && a.y < b.y + b.height + PIN_CLEARANCE
        && b.y < a.y + a.height + PIN_CLEARANCE
}

/// A pin on a node that is not in the visible view has no effect; say so rather than drop it silently.
pub(crate) fn pin_diagnostics(graph: &Graph, options: &LayoutOptions) -> Vec<String> {
    options
        .pins
        .keys()
        .filter(|id| !graph.nodes.iter().any(|node| node.id == **id))
        .map(|id| format!("Pin on {id} has no effect: the node is not in the visible view"))
        .collect()
}

/// Extra gap for each pair of consecutive sibling leaves whose corridor is too narrow for the routes that run through
/// it. A corridor with `k` routes needs `2 × margin + (k − 1) × track`: a clearance band on each side and one track per
/// extra route. Keys are ordered both ways, so placement finds the pair in either order. Pairs that already have room
/// get no entry, so a layout with no narrow corridor is unchanged.
fn corridor_gaps(
    graph: &Graph,
    boxes: &BTreeMap<String, Rect>,
    routes: &[Route],
    options: &LayoutOptions,
) -> BTreeMap<(String, String), f64> {
    let margin = routing_margin(options);
    let track = options.track_spacing;
    let parent_of: BTreeMap<&str, Option<&str>> = graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    // Routes that overlap another route: a corridor that holds one needs a spare track, so the next routing has room to
    // move it apart.
    // The pairs come from the sorted segments of `PreparedRoutes` (the same pairs as testing every pair; #885).
    let single: Vec<&Route> = routes.iter().filter(|r| r.bundle_of.is_none()).collect();
    let overlapped: BTreeSet<&str> = arqlet_routing::PreparedRoutes::new(&single)
        .sharing_pairs()
        .into_iter()
        .flat_map(|(i, j)| [single[i].id.as_str(), single[j].id.as_str()])
        .collect();
    let absolute = absolute_all(graph, boxes);
    // Siblings that are containers have corridors too (a container beside a leaf, or two containers). Only siblings are
    // paired below, so no descendant of a container lies in the corridor between it and its sibling.
    // The nodes of one parent, in id order: only they are paired, so the pairs of all nodes are never looked at.
    let mut siblings: BTreeMap<Option<&str>, Vec<(&String, &Rect)>> = BTreeMap::new();
    for (id, rect) in &absolute {
        let parent = parent_of.get(id.as_str()).copied().flatten();
        siblings.entry(parent).or_default().push((id, rect));
    }
    // Experimental (plan section 4a): the tracks the constructed routes will need, reserved before they are routed. Every edge
    // is lifted to the smallest container holding both ends; there it runs from the child that holds its source (A) to the child
    // that holds its target (B). A corridor along the flow before B, or after A, needs a track for each such edge.
    let (planned_in, planned_out) = if options.layered_construction {
        planned_tracks(graph, &parent_of, &absolute)
    } else {
        (BTreeMap::new(), BTreeMap::new())
    };
    // The axis-parallel segments of the routes by their coordinate across (`y` of a horizontal one, `x` of a vertical one),
    // so the routes through a corridor are found by a range search, not by a scan of every route (#885).
    let (horizontal_segments, vertical_segments) = axis_segments(routes);
    let mut gaps = BTreeMap::new();
    for (parent, leaves) in &siblings {
        let flow_axis = if options.layered_construction {
            fixed_flow_axis(graph, *parent)
        } else {
            None
        };
        for (i, (a_id, a)) in leaves.iter().enumerate() {
            // The leaf that blocked the last pair of `a`: the next pairs of `a` mostly meet the same one first.
            let mut last_blocker = i;
            for (b_id, b) in leaves.iter().skip(i + 1) {
                // The corridor lies between the two boxes along one axis, over their overlap on the other.
                let overlap = |lo1: f64, hi1: f64, lo2: f64, hi2: f64| (lo1.max(lo2), hi1.min(hi2));
                let (over_lo, over_hi, gap_lo, gap_hi, horizontal_run) = {
                    let (ox0, ox1) = overlap(a.x, a.x + a.width, b.x, b.x + b.width);
                    let (oy0, oy1) = overlap(a.y, a.y + a.height, b.y, b.y + b.height);
                    if ox1 - ox0 > EPS && a.y + a.height <= b.y {
                        (ox0, ox1, a.y + a.height, b.y, true)
                    } else if ox1 - ox0 > EPS && b.y + b.height <= a.y {
                        (ox0, ox1, b.y + b.height, a.y, true)
                    } else if oy1 - oy0 > EPS && a.x + a.width <= b.x {
                        (oy0, oy1, a.x + a.width, b.x, false)
                    } else if oy1 - oy0 > EPS && b.x + b.width <= a.x {
                        (oy0, oy1, b.x + b.width, a.x, false)
                    } else {
                        continue;
                    }
                };
                if gap_hi - gap_lo <= EPS {
                    continue;
                }
                // Only consecutive siblings: a third leaf inside the corridor makes the pair non-adjacent.
                let blocks = |c: &Rect| {
                    // Only siblings can lie between two siblings (this group holds nothing else); an enclosing container is not a
                    // third node.
                    // The leaf's extent along the gap axis must reach into the corridor, its extent across must reach the overlap.
                    let (along0, along1, across0, across1) = if horizontal_run {
                        (c.y, c.y + c.height, c.x, c.x + c.width)
                    } else {
                        (c.x, c.x + c.width, c.y, c.y + c.height)
                    };
                    along0 < gap_hi - EPS
                        && along1 > gap_lo + EPS
                        && across0 < over_hi - EPS
                        && across1 > over_lo + EPS
                };
                if blocks(leaves[last_blocker].1) {
                    continue;
                }
                if let Some(at) = leaves.iter().position(|(_, c)| blocks(c)) {
                    last_blocker = at;
                    continue;
                }
                // Routes that run along the corridor: a segment across it, inside the overlap.
                let segments = if horizontal_run {
                    &horizontal_segments
                } else {
                    &vertical_segments
                };
                let from = segments.partition_point(|s| s.across <= gap_lo + EPS);
                let users: BTreeSet<&str> = segments[from..]
                    .iter()
                    .take_while(|s| s.across < gap_hi - EPS)
                    .filter(|s| s.lo < over_hi && s.hi > over_lo)
                    .map(|s| routes[s.route].id.as_str())
                    .collect();
                let spare = if users.iter().any(|id| overlapped.contains(id)) {
                    track
                } else {
                    0.
                };
                // A corridor along the area's flow holds the planned tracks of the edges that enter the later box or leave the
                // earlier one (experimental, see `planned_tracks`).
                let planned = match flow_axis {
                    Some(vertical) if vertical == horizontal_run => {
                        let a_first = if horizontal_run {
                            a.y + a.height <= b.y
                        } else {
                            a.x + a.width <= b.x
                        };
                        let (earlier, later) = if a_first {
                            (a_id.as_str(), b_id.as_str())
                        } else {
                            (b_id.as_str(), a_id.as_str())
                        };
                        planned_in
                            .get(later)
                            .copied()
                            .unwrap_or(0)
                            .max(planned_out.get(earlier).copied().unwrap_or(0))
                    }
                    _ => 0,
                };
                let count = users.len().max(planned);
                let needed = 2. * margin + count.saturating_sub(1) as f64 * track + spare;
                let gap = gap_hi - gap_lo;
                if needed > gap + EPS {
                    let extra = needed - gap;
                    gaps.insert(((*a_id).clone(), (*b_id).clone()), extra);
                    gaps.insert(((*b_id).clone(), (*a_id).clone()), extra);
                }
            }
        }
    }
    gaps
}

/// A segment of a route that runs along an axis: its coordinate across, its extent along, the route's index.
struct AxisSegment {
    across: f64,
    lo: f64,
    hi: f64,
    route: usize,
}

/// The horizontal and the vertical segments of the routes (a segment whose ends differ by less than `EPS` across), each
/// sorted by the coordinate across (the first point's, as `corridor_gaps` compares it).
fn axis_segments(routes: &[Route]) -> (Vec<AxisSegment>, Vec<AxisSegment>) {
    let (mut horizontal, mut vertical) = (Vec::new(), Vec::new());
    for (route, r) in routes.iter().enumerate() {
        for w in r.points.windows(2) {
            if (w[0].y - w[1].y).abs() < EPS {
                horizontal.push(AxisSegment {
                    across: w[0].y,
                    lo: w[0].x.min(w[1].x),
                    hi: w[0].x.max(w[1].x),
                    route,
                });
            }
            if (w[0].x - w[1].x).abs() < EPS {
                vertical.push(AxisSegment {
                    across: w[0].x,
                    lo: w[0].y.min(w[1].y),
                    hi: w[0].y.max(w[1].y),
                    route,
                });
            }
        }
    }
    horizontal.stable_sort_by(|a, b| a.across.total_cmp(&b.across));
    vertical.stable_sort_by(|a, b| a.across.total_cmp(&b.across));
    (horizontal, vertical)
}

/// The axis of an area's fixed flow: `Some(true)` for top-to-bottom, `Some(false)` for left-to-right, `None` otherwise.
fn fixed_flow_axis(graph: &Graph, area: Option<&str>) -> Option<bool> {
    let direction = area
        .and_then(|id| graph.container_directions.get(id))
        .unwrap_or(&graph.default_direction);
    match direction {
        DirectionConstraint::Fixed(Orientation::Lr)
        | DirectionConstraint::Fixed(Orientation::Rl) => Some(false),
        DirectionConstraint::Fixed(Orientation::Tb)
        | DirectionConstraint::Fixed(Orientation::Bt) => Some(true),
        _ => None,
    }
}

/// The planned tracks of the edges, lifted to their common container: for each child of a container, the number of edges that
/// enter it from an earlier sibling and that leave it for a later sibling, along the container's fixed flow. Edges whose ends lie
/// one inside the other, or whose common container has no fixed flow, are not counted.
fn planned_tracks(
    graph: &Graph,
    parent_of: &BTreeMap<&str, Option<&str>>,
    absolute: &BTreeMap<String, Rect>,
) -> (BTreeMap<String, usize>, BTreeMap<String, usize>) {
    let chain = |id: &str| -> Vec<Option<&str>> {
        let mut out = Vec::new();
        let mut at = parent_of.get(id).copied().flatten();
        loop {
            out.push(at);
            match at {
                Some(a) => at = parent_of.get(a).copied().flatten(),
                None => break,
            }
        }
        out
    };
    // The child of `common` that holds `id` (or `id` itself when it is a child of `common`).
    let below = |id: &str, common: Option<&str>| -> Option<String> {
        let mut at = id;
        loop {
            let parent = parent_of.get(at).copied().flatten();
            if parent == common {
                return Some(at.to_string());
            }
            at = parent?;
        }
    };
    let (mut entering, mut leaving) = (BTreeMap::new(), BTreeMap::new());
    for edge in &graph.edges {
        let Some(target) = edge.target.as_deref() else {
            continue;
        };
        if edge.source == target {
            continue;
        }
        let (s_chain, t_chain) = (chain(&edge.source), chain(target));
        if s_chain.contains(&Some(target)) || t_chain.contains(&Some(edge.source.as_str())) {
            continue;
        }
        let Some(common) = s_chain.iter().find(|a| t_chain.contains(a)).copied() else {
            continue;
        };
        let Some(vertical) = fixed_flow_axis(graph, common) else {
            continue;
        };
        let (Some(a), Some(b)) = (below(&edge.source, common), below(target, common)) else {
            continue;
        };
        if a == b {
            continue;
        }
        let (Some(ra), Some(rb)) = (absolute.get(&a), absolute.get(&b)) else {
            continue;
        };
        let forward = if vertical {
            ra.y + ra.height <= rb.y
        } else {
            ra.x + ra.width <= rb.x
        };
        if !forward {
            continue;
        }
        *leaving.entry(a).or_insert(0) += 1;
        *entering.entry(b).or_insert(0) += 1;
    }
    (entering, leaving)
}

fn corridor_gaps_counted(
    graph: &Graph,
    boxes: &BTreeMap<String, Rect>,
    routes: &[Route],
    options: &LayoutOptions,
    counters: &mut SearchCounters,
) -> BTreeMap<(String, String), f64> {
    let started = stage_timer_start();
    let gaps = corridor_gaps(graph, boxes, routes, options);
    counters.corridor_gap_calculations += 1;
    counters.corridor_gap_nanos = counters
        .corridor_gap_nanos
        .saturating_add(elapsed_nanos(started));
    gaps
}

/// Rounds of corridor widening and re-routing for a required clearance.
const WIDENING_ROUNDS: usize = 3;

/// The routes of the current placement with the configured engine.
pub(crate) fn route_all(
    graph: &Graph,
    boxes: &BTreeMap<String, Rect>,
    optimize: usize,
    options: &LayoutOptions,
    channel: bool,
    run: &mut Run,
    port_context: &ports::PortContext<'_>,
) -> Result<Vec<Route>, Abort> {
    let prepared = run.prepared.take();
    if channel {
        best_channel_routes(
            graph,
            boxes,
            options,
            false,
            0.,
            Selection::Shared,
            &mut run.search,
            run.stop,
            port_context,
        )
        .map_err(Abort::from)
    } else if options.layered_construction && !run.plans.is_empty() {
        // Experimental (plan section 4a, step 3): the ports of a node side in a layered area follow the order of the plan.
        let mut keyed = port_context
            .clone()
            .with_order_keys(layered_plan::port_keys(&run.plans, graph))
            .with_end_sides(layered_plan::end_sides(
                &run.plans,
                graph,
                options.single_pass,
            ));
        if options.hierarchical_ordering {
            keyed = keyed.with_lanes(layered_plan::port_lanes(
                &run.plans,
                graph,
                &absolute_all(graph, boxes),
            ));
        }
        legacy_routes(
            graph,
            boxes,
            optimize,
            options,
            &keyed,
            run.stop,
            &mut run.search,
            &run.plans,
            &mut run.narrow,
            prepared,
        )
    } else {
        legacy_routes(
            graph,
            boxes,
            optimize,
            options,
            port_context,
            run.stop,
            &mut run.search,
            &run.plans,
            &mut run.narrow,
            prepared,
        )
    }
}

/// The drawing an edit continues: its view, boxes and routes.
struct Before<'a> {
    graph: &'a Graph,
    boxes: &'a BTreeMap<String, Rect>,
    routes: &'a [Route],
}

/// Routes of a placement that continues `before`, when only part of the drawing changed: the routes of edges that the change
/// does not touch stay as they were, the others are routed again, and a kept route that now runs into a node is repaired too.
/// Deterministic for the same earlier drawing and the same change, and not equal to a complete routing: the unaffected part
/// stays stable. `None` when the drawing cannot be continued this way (another graph, bundles, straight edges, another
/// router, or more than half of the nodes moved); the caller routes everything.
fn local_routes(
    graph: &Graph,
    index: &GraphIndex<'_>,
    port_context: &ports::PortContext<'_>,
    boxes: &BTreeMap<String, Rect>,
    before: &Before,
    options: &LayoutOptions,
    search: &mut arqlet_routing::channel::SearchCounters,
    plans: &layered_plan::LayeredPlans,
) -> Option<Vec<Route>> {
    if options.routing_engine != RoutingEngine::Legacy || options.bundling != Bundling::None {
        return None;
    }
    if !styles::straight_candidates(graph, options).is_empty() {
        return None;
    }
    // Everything the earlier drawing had is still there, unchanged; an edit may have added nodes and edges, which have no
    // earlier route and no earlier box.
    let now_nodes: BTreeMap<&str, &Node> = graph.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let now_edges: BTreeMap<&str, &Edge> = graph.edges.iter().map(|e| (e.id.as_str(), e)).collect();
    let same_nodes = before.graph.nodes.iter().all(|a| {
        now_nodes
            .get(a.id.as_str())
            .is_some_and(|b| a.shape == b.shape && a.parent_id == b.parent_id)
    });
    // The earlier edges that this drawing no longer has as they were (in a view within a node budget, expanding a container
    // moves the ends of the edges it aggregated to its children): they are routed again as new edges.
    let changed: BTreeSet<&str> = before
        .graph
        .edges
        .iter()
        .filter(|a| {
            !now_edges
                .get(a.id.as_str())
                .is_some_and(|b| a.source == b.source && a.target == b.target)
        })
        .map(|a| a.id.as_str())
        .collect();
    // Provisional (`incrementalPatch`): likewise in a view with bus lines, where the layout draws a bus bar as lines and the
    // earlier drawing names another end for the bus edges.
    let same_edges = changed.is_empty()
        || options.visible_node_budget > 0
        || options.continue_toggle
        || options.continue_patch;
    if !same_nodes || !same_edges {
        return None;
    }
    let old = absolute_all(before.graph, before.boxes);
    let new = absolute_all(graph, boxes);
    // How each node moved: by a distance with its size kept (a block that moves as a whole, such as the content of a container
    // that a growing sibling pushed aside), or otherwise (resized, new).
    let shift: BTreeMap<&str, Option<(f64, f64)>> = graph
        .nodes
        .iter()
        .map(|n| {
            let by = match (old.get(&n.id), new.get(&n.id)) {
                (Some(a), Some(b))
                    if (a.width - b.width).abs() < 1e-9 && (a.height - b.height).abs() < 1e-9 =>
                {
                    Some((b.x - a.x, b.y - a.y))
                }
                _ => None,
            };
            (n.id.as_str(), by)
        })
        .collect();
    let same_shift = |a: Option<(f64, f64)>, b: Option<(f64, f64)>| match (a, b) {
        (Some(a), Some(b)) => (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6,
        _ => false,
    };
    let mut seeds = route(graph, boxes, options, search, port_context);
    let kept_old: BTreeMap<&str, &Route> = before
        .routes
        .iter()
        .filter(|r| r.bundle_of.is_none() && !changed.contains(r.id.as_str()))
        .map(|r| (r.id.as_str(), r))
        .collect();
    let edges: BTreeMap<&str, &Edge> = graph.edges.iter().map(|e| (e.id.as_str(), e)).collect();
    let moved = |a: &Point, b: &Point| (a.x - b.x).abs() > 1e-6 || (a.y - b.y).abs() > 1e-6;
    // The earlier route of an edge whose two ends moved by the same distance, carried along; an edge whose ends moved
    // differently, or whose end does not meet its port any more, is routed again.
    let mut kept: Vec<Route> = Vec::new();
    let mut affected: BTreeSet<String> = BTreeSet::new();
    let margin = NODE_MARGIN;
    for seed in &seeds {
        let carried = edges.get(seed.id.as_str()).and_then(|edge| {
            let target = edge.target.as_deref()?;
            let by = shift.get(edge.source.as_str()).copied().flatten()?;
            same_shift(Some(by), shift.get(target).copied().flatten()).then_some(())?;
            let route = kept_old.get(seed.id.as_str())?;
            let points: Vec<Point> = route
                .points
                .iter()
                .map(|p| Point {
                    x: p.x + by.0,
                    y: p.y + by.1,
                })
                .collect();
            let ends_meet = match (
                seed.points.first(),
                points.first(),
                seed.points.last(),
                points.last(),
            ) {
                (Some(a), Some(b), Some(c), Some(d)) => !moved(a, b) && !moved(c, d),
                _ => false,
            };
            ends_meet.then(|| {
                (
                    Route {
                        points,
                        ..(*route).clone()
                    },
                    by,
                    *edge,
                )
            })
        });
        let Some((route, by, edge)) = carried else {
            affected.insert(seed.id.clone());
            continue;
        };
        // The carried route must keep clear of every node that did not move with it. The nodes it belongs to (the ends and
        // their containers) are not obstacles for it.
        let own = index.excluded_for_edge(&edge.id)?;
        let blocked = graph.nodes.iter().any(|n| {
            let node_index = index.index_of(&n.id).expect("indexed graph node");
            if own.binary_search(&node_index).is_ok()
                || same_shift(Some(by), shift.get(n.id.as_str()).copied().flatten())
            {
                return false;
            }
            new.get(&n.id).is_some_and(|r| {
                arqlet_routing::hits(
                    &route,
                    &Rect {
                        x: r.x - margin,
                        y: r.y - margin,
                        width: r.width + 2. * margin,
                        height: r.height + 2. * margin,
                    },
                )
            })
        });
        if blocked {
            affected.insert(seed.id.clone());
        }
        kept.push(route);
    }
    // Experimental (plan section 4a, reuse in edits): the edges the edit affects are built from the sections of the plans,
    // around the routes it carries along; only those the construction cannot build go to the repair.
    if options.layered_construction && !plans.is_empty() && !affected.is_empty() {
        let resolved = port_context.resolve_with(
            boxes,
            options.port_placement,
            options.min_port_spacing,
            &options.rows_in_use(),
            options.row_port_order,
        );
        let fixed: Vec<Route> = kept
            .iter()
            .filter(|r| !affected.contains(&r.id))
            .cloned()
            .collect();
        let built = constructive::construct_planned_subset(
            graph,
            &new,
            &resolved,
            constructive_spacing(options),
            &BTreeMap::new(),
            plans,
            &affected,
            &fixed,
            None,
        );
        search.construction.add(&built.work);
        // A delegated edge whose port slot the construction moved starts from the new slot.
        for (id, source, target) in &built.moved_ends {
            if let Some(seed) = seeds.iter_mut().find(|r| &r.id == id) {
                if let Some(p) = source {
                    reattach(
                        &mut seed.points,
                        true,
                        p.clone(),
                        options.hierarchical_ordering,
                    );
                }
                if let Some(p) = target {
                    reattach(
                        &mut seed.points,
                        false,
                        p.clone(),
                        options.hierarchical_ordering,
                    );
                }
            }
        }
        for route in built.routes {
            affected.remove(&route.id);
            kept.retain(|r| r.id != route.id);
            kept.push(route);
        }
    }
    Some(arqlet_routing::repair_subset_counted(
        graph,
        &new,
        &seeds,
        &kept,
        &affected,
        routing_params(options),
        search,
    ))
}

fn compute_once(
    graph: &Graph,
    previous: Option<&Snapshot>,
    dirty: &BTreeSet<String>,
    optimize: usize,
    options: &LayoutOptions,
    minimum: &BTreeMap<String, (f64, f64)>,
    run: &mut Run,
) -> Result<Snapshot, Abort> {
    run.search.layout_passes += 1;
    // Provisional (phase timings, #880): the setup of the pass up to its placement is part of the `assembly` phase.
    let setup_started = stage_timer_start();
    let mut ordering = placement_order::Memo::default();
    ordering.pins = run.pins.clone();
    #[cfg(test)]
    {
        ordering.disabled = run.disable_phase_reuse;
        ordering.coordinates.get_mut().disabled =
            run.disable_coordinate_reuse || run.disable_phase_reuse;
        ordering.structure.disabled = run.disable_structure_reuse || run.disable_phase_reuse;
        ordering.regions.disabled = run.disable_region_reuse || run.disable_phase_reuse;
    }
    validate(graph)?;
    let index = GraphIndex::new(graph);
    let mut port_context = ports::PortContext::new(graph)
        .with_flow_sides(options.layered_construction)
        .with_names(options)
        .with_loop_space(options.loop_space);
    // Provisional (#398): the cells of the children that an earlier layout placed on a grid; this pass adds and removes some.
    run.search.organic_grids = match previous.filter(|p| !p.organic_grids.is_empty()) {
        Some(p) => {
            // A node that is still there under the same parent keeps its cell until its area is arranged again.
            let now: BTreeMap<&str, Option<&str>> = graph
                .nodes
                .iter()
                .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
                .collect();
            let was: BTreeMap<&str, Option<&str>> = p
                .graph
                .nodes
                .iter()
                .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
                .collect();
            p.organic_grids
                .iter()
                .filter(|(id, _)| {
                    now.get(id.as_str())
                        .is_some_and(|at| was.get(id.as_str()) == Some(at))
                })
                .map(|(id, c)| (id.clone(), *c))
                .collect()
        }
        None => BTreeMap::new(),
    };
    for label in options
        .edge_labels
        .values()
        .chain(options.port_labels.values())
        .chain(options.node_text.values())
        .chain(
            options
                .edge_end_labels
                .values()
                .flat_map(|e| e.source.iter().chain(e.target.iter())),
        )
    {
        if ![label.width, label.height]
            .iter()
            .all(|v| v.is_finite() && *v > 0. && *v <= 10000.)
        {
            return Err(Abort::Failed("Invalid label dimensions".into()));
        }
    }
    if options.node_names.values().any(|name| {
        ![name.width, name.height]
            .iter()
            .all(|v| v.is_finite() && *v > 0. && *v <= 10000.)
    }) {
        return Err(Abort::Failed("Invalid label dimensions".into()));
    }
    // Boxes of nodes that the graph no longer has are dropped; the rest seed the layout as its warm start.
    let known: BTreeSet<&str> = graph.nodes.iter().map(|n| n.id.as_str()).collect();
    let mut boxes: BTreeMap<String, Rect> = previous
        .map(|s| {
            s.boxes
                .iter()
                .filter(|(id, _)| known.contains(id.as_str()))
                .map(|(id, r)| (id.clone(), r.clone()))
                .collect()
        })
        .unwrap_or_default();
    let mut changed = Vec::new();
    // The orientations free directions chose: those of the areas an edit does not place again are those of the earlier drawing.
    let mut orientations: BTreeMap<String, Orientation> = BTreeMap::new();
    if let Some(p) = previous {
        for (area, orientation) in &p.area_orientations {
            if area == "<root>" || known.contains(area.as_str()) {
                orientations.insert(area.clone(), *orientation);
            }
        }
    }
    // An edit that lays out only part of the drawing starts from the corridor widths of the drawing it continues: an area that
    // is placed again is as wide as it was, and only what the change makes too narrow is widened further.
    let mut gaps: BTreeMap<(String, String), f64> = BTreeMap::new();
    if let Some(p) = previous.filter(|_| dirty.len() < graph.nodes.len()) {
        for gap in &p.corridor_gaps {
            if known.contains(gap.before.as_str()) && known.contains(gap.after.as_str()) {
                gaps.insert((gap.before.clone(), gap.after.clone()), gap.extra);
                gaps.insert((gap.after.clone(), gap.before.clone()), gap.extra);
            }
        }
    }
    // Experimental (plan section 4a, reuse): an area the edit does not place again keeps the plan of the drawing it continues,
    // so that the steps after the placement see the plans of all layered areas, not only of those placed again. The plans of
    // the other areas only give the order their placement starts from, and are dropped after it.
    let mut reused = BTreeSet::new();
    // `stableOrder` (ADR 0035): a layout that continues an earlier drawing with every node placed again (a patch) orders from
    // the earlier orders. Only where all areas of that drawing flow along one axis: with mixed axes (legs, side nodes) the
    // earlier orders did not carry over in the measurement (benchmarks/results/stable-order-20261203.md).
    let warm_order = options.stable_order
        && previous.is_some_and(|p| {
            p.layered_plans
                .values()
                .map(|plan| plan.vertical)
                .collect::<BTreeSet<_>>()
                .len()
                <= 1
        })
        && graph.nodes.iter().all(|n| dirty.contains(&n.id));
    // `fixedBlocks` (ADR 0035 step 3): the containers a patch does not touch keep their boxes as blocks; only the touched ones
    // (and the root) are placed again. The dirty set is the touched set from here on.
    let mut fixed_note: Option<String> = None;
    // Whether every node is placed in this layout (an import, or a patch that places all): only then the placement state
    // for the next patch is written.
    let all_placed = previous.is_none() || graph.nodes.iter().all(|n| dirty.contains(&n.id));
    if previous.is_some() && options.fixed_blocks && !warm_order {
        fixed_note = Some(format!(
            "Fixed blocks: off ({})",
            if !options.stable_order {
                "stableOrder is off"
            } else if !all_placed {
                "the layout places only part of the drawing"
            } else {
                "the earlier drawing flows along more than one axis"
            }
        ));
    }
    let fixed_dirty = match previous.filter(|_| warm_order && options.fixed_blocks) {
        Some(p) => match fixed_block_dirty(graph, p, options, &index, &ordering.pins) {
            Ok(set) => Some(set),
            Err(reason) => {
                fixed_note = Some(format!("Fixed blocks: off ({reason})"));
                None
            }
        },
        None => None,
    };
    let mut dirty = fixed_dirty.as_ref().unwrap_or(dirty);
    let extended: BTreeSet<String>;
    // The blocks keep the boxes of the placement before the growth (`Snapshot::placement_boxes`), not the grown ones.
    if let (Some(_), Some(p)) = (&fixed_dirty, previous) {
        boxes = p
            .placement_boxes
            .iter()
            .filter(|(id, _)| known.contains(id.as_str()))
            .map(|(id, r)| (id.clone(), r.clone()))
            .collect();
    }
    if options.layered_construction {
        // With fixed blocks, the plans of the placement before the growth (the grown ones hold other places of the dummies).
        let earlier = previous.map_or(&run.earlier, |p| {
            if fixed_dirty.is_some() {
                &p.placement_plans
            } else {
                &p.layered_plans
            }
        });
        let (kept, mut starts) = reused_plans(earlier, previous.is_some(), &index, dirty);
        // `stableOrder` (ADR 0035): the earlier orders are the start of the placement as they are, new elements inserted after
        // their predecessors, not improved area by area first; the hierarchical sweep below runs from them.
        // Only where the sweep runs (one axis, hierarchical ordering on): frozen orders without it would leave new elements at
        // their predecessor's place with no crossing reduction at all.
        if warm_order && options.hierarchical_ordering {
            for plan in starts.values_mut() {
                plan.fixed = true;
            }
        }
        reused = kept.keys().cloned().collect();
        run.plans = starts;
        run.plans.extend(kept);
    }
    // Single pass, the phases of an import and what is known about their cost (numbers and method:
    // benchmarks/results/single-pass-levers-20261106.md):
    // 1. Placement that only orders, then the hierarchical sweep (`hierarchy_order`). The runs end at their first sweep
    //    without improvement; this changes the output, and lowers the cost on the small views only.
    // 2. Placement with geometry, the largest part after the completion. Its cost is spread over many functions; not
    //    optimized yet.
    // 3. Completion (`abstract_realization::completion`), the largest part: the plan, then a realization that only measures
    //    channel demand (`growth::widen_planned`), then the realization on the grown geometry.
    //    - Both realizations run `joint::reserve`, which reads the flow coordinates the growth changes, so the demand
    //      realization is not reused. What it could share is a few percent.
    //    - Searches removed, each output-identical: track lines for the occupancy check (`construction::Occupancy`),
    //      `ports::PortEnds`, channels by area and rank, the children walk of the growth, the reach filter of
    //      `ports::boundaries`. They help on large views far more than on the code view.
    //    - `Session::plan` has no search left to remove; `Geometry::rect` is a small share.
    // String-keyed maps and allocation remain the largest cost across all phases, and would need a change of data structures.
    //
    // The links the cycle break reverses depend only on each area's own children, so they are known before any area is
    // placed, and the first placement already gives a backward edge between containers its final border sides.
    let reversals_known = options.single_pass
        && options.abstract_routing
        && options.layered_construction
        && options.hierarchical_ordering
        && previous.is_none();
    if let Some(reversals) = reversals_known
        .then(|| known_reversals(graph, &index, options, &ordering.pins))
        .flatten()
    {
        ordering.reversals = std::rc::Rc::new(reversals);
        // The first pass only orders when every layered area has its orientation: its plans start the hierarchical
        // ordering, and the placement after it is the only one with coordinates.
        ordering.order_only = std::iter::once(None)
            .chain(index.nodes.iter().map(|n| Some(n.id.as_str())))
            .all(|area| {
                !matches!(direction_for(graph, area), Mode::Chooser(_))
                    || index.children_of(area).is_empty()
            });
    }
    let order_only = ordering.order_only;
    arqlet_model::clock::add(arqlet_model::clock::Phases {
        assembly: elapsed_nanos(setup_started) as f64 / 1e6,
        ..Default::default()
    });
    let placement_started = stage_timer_start();
    run.search.next_placement_pass_reason = Some(
        if order_only {
            "initial_order"
        } else {
            "initial"
        }
        .into(),
    );
    place(
        None,
        graph,
        &index,
        &mut boxes,
        previous.is_none(),
        dirty,
        &mut changed,
        &mut orientations,
        optimize,
        options,
        minimum,
        &gaps,
        &mut run.search,
        &mut run.plans,
        &mut ordering,
        &mut run.capacity_seeds,
    );
    run.plans
        .retain(|area, _| reused.contains(area) || changed.iter().any(|c| c == area));
    // `fixedBlocks`: an edge the cycle break now reverses (or no longer reverses) between two containers changes the side of
    // the border nodes of the containers at its ends, whatever the patch touched: those containers are no blocks. They are
    // placed again with the areas above them.
    if let (Some(p), true) = (&fixed_dirty, previous.is_some()) {
        let earlier: layered_plan::LayeredPlans = previous
            .map(|p| &p.placement_plans)
            .into_iter()
            .flatten()
            .filter_map(|(a, plan)| Some((a.clone(), layered_plan::AreaPlan::from_stored(plan)?)))
            .collect();
        let mut more: BTreeSet<String> = BTreeSet::new();
        for edge in &graph.edges {
            let Some(target) = edge.target.as_deref() else {
                continue;
            };
            let now = reversed_above(
                &index,
                &run.plans,
                &ordering.reversals,
                &edge.source,
                target,
            );
            let was = reversed_above(&index, &earlier, &ordering.reversals, &edge.source, target);
            if now == was {
                continue;
            }
            for end in [edge.source.as_str(), target] {
                let mut at = Some(end);
                while let Some(id) = at {
                    if !p.contains(id) {
                        more.insert(id.to_string());
                    }
                    at = index
                        .node(id)
                        .and_then(|n| n.parent_id.as_deref())
                        .filter(|q| index.node(q).is_some());
                }
            }
        }
        if !more.is_empty() {
            extended = dirty.iter().cloned().chain(more).collect();
            dirty = &extended;
            changed.clear();
            run.search.next_placement_pass_reason = Some("fixed_blocks_reversal".into());
            place(
                None,
                graph,
                &index,
                &mut boxes,
                false,
                dirty,
                &mut changed,
                &mut orientations,
                optimize,
                options,
                minimum,
                &gaps,
                &mut run.search,
                &mut run.plans,
                &mut ordering,
                &mut run.capacity_seeds,
            );
            fixed_note = Some(format!(
                "Fixed blocks: {} elements placed again, {} of them for a reversed edge",
                dirty.len(),
                dirty.len() - p.len()
            ));
        }
    }
    ordering.order_only = false;
    // Experimental (consistent layered pipeline, step 1): the plans of all areas are ordered together, a container's border
    // order agreeing with the order outside in every sweep; when that lowers the crossings of all plans, the drawing is
    // placed again with these orders (the ranks, dummies and border nodes are the same).
    // `stableOrder`: the sweep runs too, from the order the earlier plans gave; every run, the first (the sweep from that order)
    // included, must win against the earlier order by a margin: without it on the first run, a sweep winning a few crossings
    // moved half of the areas (stable-order-20261203.md).
    let warm_sweep = warm_order;
    if options.layered_construction
        && options.hierarchical_ordering
        && (previous.is_none() || warm_sweep)
    {
        let parent_of: BTreeMap<String, String> = graph
            .nodes
            .iter()
            .map(|n| {
                (
                    n.id.clone(),
                    n.parent_id.clone().unwrap_or_else(|| "<root>".into()),
                )
            })
            .collect();
        let edges: BTreeMap<String, (String, String)> = graph
            .edges
            .iter()
            .filter_map(|e| Some((e.id.clone(), (e.source.clone(), e.target.clone()?))))
            .collect();
        // Experimental (`regionPorts`): the explicit ports of a node, by edge, as its fixed sub-places in the order (their
        // offsets across the flow); without the option every element is seen at its middle, as before.
        let fixed_places: BTreeMap<String, BTreeMap<String, f64>> = if options.region_ports {
            let by_id: BTreeMap<&str, &arqlet_model::Port> =
                graph.ports.iter().map(|p| (p.id.as_str(), p)).collect();
            let mut out: BTreeMap<String, BTreeMap<String, f64>> = BTreeMap::new();
            for ep in &graph.edge_ports {
                for port in [&ep.source_port, &ep.target_port].into_iter().flatten() {
                    if let Some(p) = by_id.get(port.as_str()) {
                        out.entry(p.node_id.clone())
                            .or_default()
                            .insert(ep.edge_id.clone(), p.offset);
                    }
                }
            }
            out
        } else {
            BTreeMap::new()
        };
        // A backward edge between containers takes its border nodes on the other sides (`reversed_above`), which the
        // first placement could not know: its areas above were not placed yet. When there is such an edge, the drawing is
        // placed again with the plans of the first placement at hand (the ranks of every area are the same).
        let backward_between = graph.edges.iter().any(|e| {
            e.target.as_deref().is_some_and(|t| {
                parent_of.get(&e.source) != parent_of.get(t)
                    && reversed_above(&index, &run.plans, &ordering.reversals, &e.source, t)
            })
        });
        if options.abstract_routing {
            // Both corrections depend on the first plans, not on the intermediate geometry: choose their final order
            // before rebuilding so the backward-border correction and hierarchical ordering share one placement.
            // Single pass: the backward-border correction changes the border ranks, so it comes first and the
            // hierarchical order is chosen on the ranks the final placement keeps.
            let mut backward_between = backward_between && ordering.reversals.is_empty();
            if options.single_pass && backward_between {
                // `fixedBlocks`: the blocks keep their boxes (their plans already hold the border ranks of the backward
                // edges); only the areas placed again are placed once more.
                if fixed_dirty.is_none() {
                    boxes = BTreeMap::new();
                }
                changed.clear();
                run.search.next_placement_pass_reason = Some("backward_edge_rebuild".into());
                place(
                    None,
                    graph,
                    &index,
                    &mut boxes,
                    fixed_dirty.is_none(),
                    dirty,
                    &mut changed,
                    &mut orientations,
                    optimize,
                    options,
                    minimum,
                    &gaps,
                    &mut run.search,
                    &mut run.plans,
                    &mut ordering,
                    &mut run.capacity_seeds,
                );
                backward_between = false;
            }
            // The sweep reorders the plans in place, from a copy of the orders only (a copy of the plans, with their boxes
            // and maps, cost 120 ms at 2772 nodes, more than the sweep); the orders go back when it gains nothing.
            let earlier_ranks: BTreeMap<String, Vec<Vec<String>>> = run
                .plans
                .iter()
                .map(|(area, plan)| (area.clone(), plan.ranks.clone()))
                .collect();
            let mut moved_blocks: Vec<String> = Vec::new();
            let runs = if options.single_pass {
                hierarchy_order::RUNS_SINGLE_PASS
            } else {
                hierarchy_order::RUNS
            };
            let idle_limit = if options.single_pass {
                hierarchy_order::IDLE_SWEEPS_SINGLE_PASS
            } else {
                hierarchy_order::IDLE_SWEEPS
            };
            let (before, after) = hierarchy_order::hierarchical_sweep_margin(
                &mut run.plans,
                &parent_of,
                &edges,
                runs,
                idle_limit,
                options.order_seed,
                &fixed_places,
                if warm_sweep {
                    hierarchy_order::STABLE_MARGIN_PERCENT
                } else {
                    0
                },
            );
            if run.plans_only {
                return Err(Abort::Failed(PLANS_ONLY.into()));
            }
            let hierarchy_improved = after < before;
            if hierarchy_improved {
                // Single pass keeps the border ranks the sweep agreed across container borders; the placement improves only
                // the inner ranks around them (measured: fewer crossings than re-ordering every rank, fewer bends than
                // freezing every rank).
                if options.single_pass {
                    for plan in run.plans.values_mut() {
                        plan.fixed_borders = true;
                    }
                }
                fix_areas_with_ports(&mut run.plans, &fixed_places, &parent_of);
                // `fixedBlocks`: a block whose order the sweep changed is no block: it and the containers above it are placed
                // again, the others keep their boxes.
                if fixed_dirty.is_some() {
                    for (area, plan) in &run.plans {
                        if earlier_ranks
                            .get(area)
                            .is_some_and(|old| *old != plan.ranks)
                            && reused.contains(area)
                        {
                            moved_blocks.push(area.clone());
                        }
                    }
                }
            } else {
                for (area, ranks) in earlier_ranks {
                    if let Some(plan) = run.plans.get_mut(&area) {
                        plan.ranks = ranks;
                    }
                }
            }
            // `separateContainers`: the order of the global plan (children, dummies and border nodes of the area's ranks).
            if !options.given_order.is_empty() {
                for plan in run.plans.values_mut() {
                    for ids in plan.ranks.iter_mut() {
                        placement_order::follow_groups(ids, &options.given_order);
                    }
                }
            }
            if fixed_dirty.is_some() && !backward_between && !order_only && hierarchy_improved {
                let mut again = dirty.clone();
                for area in &moved_blocks {
                    let mut at = Some(area.as_str());
                    while let Some(id) = at {
                        if area.as_str() != "<root>" && !again.insert(id.to_string()) {
                            break;
                        }
                        at = parent_of
                            .get(id)
                            .map(String::as_str)
                            .filter(|p| *p != "<root>");
                    }
                }
                fixed_note = Some(format!(
                    "Fixed blocks: {} of {} nodes touched or moved, placed again; {} blocks moved by the order",
                    again.len(),
                    parent_of.len(),
                    moved_blocks.len()
                ));
                changed.clear();
                run.search.next_placement_pass_reason =
                    Some("fixed_blocks_hierarchical_ordering".into());
                place(
                    None,
                    graph,
                    &index,
                    &mut boxes,
                    false,
                    &again,
                    &mut changed,
                    &mut orientations,
                    optimize,
                    options,
                    minimum,
                    &gaps,
                    &mut run.search,
                    &mut run.plans,
                    &mut ordering,
                    &mut run.capacity_seeds,
                );
            } else if backward_between || hierarchy_improved || order_only {
                if fixed_dirty.is_some() {
                    fixed_note = Some("Fixed blocks: off (the whole view is placed again)".into());
                }
                boxes = BTreeMap::new();
                changed.clear();
                run.search.next_placement_pass_reason = Some(
                    match (backward_between, hierarchy_improved) {
                        (true, true) => "backward_edge_hierarchical_ordering_rebuild",
                        (true, false) => "backward_edge_rebuild",
                        (false, true) => "hierarchical_ordering_rebuild",
                        (false, false) => "order_only_placement",
                    }
                    .into(),
                );
                place(
                    None,
                    graph,
                    &index,
                    &mut boxes,
                    true,
                    dirty,
                    &mut changed,
                    &mut orientations,
                    optimize,
                    options,
                    minimum,
                    &gaps,
                    &mut run.search,
                    &mut run.plans,
                    &mut ordering,
                    &mut run.capacity_seeds,
                );
            }
        } else {
            if backward_between {
                boxes = BTreeMap::new();
                changed.clear();
                run.search.next_placement_pass_reason = Some("backward_edge_rebuild".into());
                place(
                    None,
                    graph,
                    &index,
                    &mut boxes,
                    true,
                    dirty,
                    &mut changed,
                    &mut orientations,
                    optimize,
                    options,
                    minimum,
                    &gaps,
                    &mut run.search,
                    &mut run.plans,
                    &mut ordering,
                    &mut run.capacity_seeds,
                );
            }
            let mut ordered = run.plans.clone();
            let (before, after) = hierarchy_order::hierarchical_sweep_margin(
                &mut ordered,
                &parent_of,
                &edges,
                hierarchy_order::RUNS,
                hierarchy_order::IDLE_SWEEPS,
                options.order_seed,
                &fixed_places,
                if warm_sweep {
                    hierarchy_order::STABLE_MARGIN_PERCENT
                } else {
                    0
                },
            );
            if after < before {
                // The orders start the placement, which still improves each area's order from there (measured: following
                // them as they are drew more crossings).
                fix_areas_with_ports(&mut ordered, &fixed_places, &parent_of);
                run.plans = ordered;
                boxes = BTreeMap::new();
                changed.clear();
                run.search.next_placement_pass_reason =
                    Some("hierarchical_ordering_rebuild".into());
                place(
                    None,
                    graph,
                    &index,
                    &mut boxes,
                    true,
                    dirty,
                    &mut changed,
                    &mut orientations,
                    optimize,
                    options,
                    minimum,
                    &gaps,
                    &mut run.search,
                    &mut run.plans,
                    &mut ordering,
                    &mut run.capacity_seeds,
                );
            }
        }
    }
    // Provisional (`borderOrderByPeers`, #1022): the side nodes of an area follow the order of the peers outside in the plan of
    // the area above, which the placement above reorders (the dummies of long edges) after the side nodes were fixed. One more
    // placement, from the final plans, orders them by the final order outside.
    if options.border_order_by_peers
        && options.layered_construction
        && options.hierarchical_ordering
        && run.plans.values().any(|p| !p.sides.is_empty())
    {
        boxes = BTreeMap::new();
        changed.clear();
        run.search.next_placement_pass_reason = Some("border_order_by_peers".into());
        place(
            None,
            graph,
            &index,
            &mut boxes,
            true,
            dirty,
            &mut changed,
            &mut orientations,
            optimize,
            options,
            minimum,
            &gaps,
            &mut run.search,
            &mut run.plans,
            &mut ordering,
            &mut run.capacity_seeds,
        );
    }
    if options.single_pass && options.abstract_routing {
        // Each area was placed on its own; a border node now takes the lane of its edge outside or inside, where the edge
        // changed lane on both sides of the border (`border_alignment`).
        // One pass: repeating it until nothing moves saved 102 more bends on the uniform views but drew 97 more crossings and
        // delegated 4 more edges (`benchmarks/results/single-pass-bends-20261107.md`).
        border_alignment::align_borders(
            graph,
            &boxes,
            &mut run.plans,
            options.track_spacing,
            options.inside_borders,
            &options.node_rows,
        );
    }
    run.search.placement_nanos = run
        .search
        .placement_nanos
        .saturating_add(elapsed_nanos(placement_started));
    port_context.set_grid_cells(&run.search.organic_grids);
    let channel = options.routing_engine == RoutingEngine::Channel;
    if options.strict_clearance && channel {
        // Strict clearance needs room. The demand for each corridor comes from unconstrained routes: under strict
        // clearance the routes themselves fall back, so they would show no demand. Then place again.
        let unconstrained = LayoutOptions {
            strict_clearance: false,
            ..options.clone()
        };
        let routing_started = stage_timer_start();
        let first_result = best_channel_routes(
            graph,
            &boxes,
            &unconstrained,
            false,
            0.,
            Selection::Shared,
            &mut run.search,
            run.stop,
            &port_context,
        );
        run.search.routing_nanos = run
            .search
            .routing_nanos
            .saturating_add(elapsed_nanos(routing_started));
        let first = first_result?;
        gaps = corridor_gaps_counted(graph, &boxes, &first, options, &mut run.search);
        if !gaps.is_empty() {
            run.search.clearance_widening_rounds += 1;
            boxes = BTreeMap::new();
            changed.clear();
            let placement_started = stage_timer_start();
            run.search.next_placement_pass_reason = Some("strict_clearance_widening".into());
            place(
                None,
                graph,
                &index,
                &mut boxes,
                true,
                dirty,
                &mut changed,
                &mut orientations,
                optimize,
                options,
                minimum,
                &gaps,
                &mut run.search,
                &mut run.plans,
                &mut ordering,
                &mut run.capacity_seeds,
            );
            run.search.placement_nanos = run
                .search
                .placement_nanos
                .saturating_add(elapsed_nanos(placement_started));
        }
    }
    // An organic root is repaired on its drawn geometry before the routes are made: the routes follow the repaired boxes.
    // A step of a drag (the earlier snapshot has an active gesture) repairs locally; the step that ends the gesture does not.
    let effort = match previous
        .and_then(|p| p.gesture.as_ref())
        .filter(|g| g.active)
    {
        Some(g) if g.ending => repair::Effort::Moderate,
        Some(_) => repair::Effort::Local,
        None => repair::Effort::Full,
    };
    let mut repair_memo = repair::Memo::new(effort);
    // Provisional (#398): a repair that moves a box takes the cell of that box away.
    let before_repair = (!run.search.organic_grids.is_empty()).then(|| boxes.clone());
    let mut repair_issues = repair_and_replace(
        graph,
        &index,
        &port_context,
        options,
        &mut boxes,
        &mut repair_memo,
        (optimize, minimum, &gaps, &mut orientations),
        &mut run.search,
        &mut run.plans,
        &mut ordering,
        &mut run.capacity_seeds,
    );
    // With `organicForces` the drawings are denser, and the moderate repair at the end of a drag can be left with a node
    // that has no room within two spacings. The end of the gesture then repairs fully, as a fresh layout does; the steps of
    // the drag stay local.
    // Only for a conflict the detours do not draw around: a straight edge through a node is drawn around it by
    // `straightDetours` (and the lines into containers stay to them by design), an overlap or a node outside its area is not.
    let undrawable = repair_issues
        .iter()
        .any(|i| i.kind != "straight-through-node" || !options.straight_detours);
    if options.organic_forces && effort == repair::Effort::Moderate && undrawable {
        let mut full = repair::Memo::new(repair::Effort::Full);
        repair_issues = repair_and_replace(
            graph,
            &index,
            &port_context,
            options,
            &mut boxes,
            &mut full,
            (optimize, minimum, &gaps, &mut orientations),
            &mut run.search,
            &mut run.plans,
            &mut ordering,
            &mut run.capacity_seeds,
        );
    }
    if let Some(before) = before_repair {
        run.search
            .organic_grids
            .retain(|id, _| before.get(id) == boxes.get(id));
        port_context.set_grid_cells(&run.search.organic_grids);
    }
    if options.abstract_routing {
        if (run.stop)() {
            return Err(Abort::Stopped);
        }
        let widening = options.local_toggle_widen
            && options.continue_toggle
            && !all_placed
            && previous.is_some();
        let mut widen_attempt = 0usize;
        let mut widened: Vec<String> = Vec::new();
        let input = loop {
            let started = stage_timer_start();
            // `localToggle`: only the nodes whose ports changed are resolved (the rest keep their earlier ports).
            let toggled = previous
                .filter(|_| options.continue_toggle && !all_placed)
                .map(|p| {
                    let changed = local_toggle::changed_nodes(graph, p, &boxes);
                    let sub = local_toggle::reduced_graph(graph, &changed);
                    (changed, sub)
                });
            let resolving = toggled.as_ref().map_or(graph, |(_, sub)| sub);
            let resolving_context = toggled.as_ref().map(|(_, sub)| {
                ports::PortContext::new(sub)
                    .with_flow_sides(options.layered_construction)
                    .with_names(options)
                    .with_loop_space(options.loop_space)
                    .with_grid_cells(&run.search.organic_grids)
            });
            // The lanes of a container's border nodes are plan geometry (the border node's place in the container's frame). A push
            // moves the plan's dummies with the boxes but not with the container's own size, so such a lane can lie beyond the
            // container's side: a toggle takes the order of the plan's keys and spreads the ports of a container along its side
            // (the edges at a container's border are lifted ones, which do not continue inside).
            let mut lanes =
                layered_plan::port_lanes(&run.plans, resolving, &absolute_all(resolving, &boxes));
            if toggled.is_some() {
                let containers: BTreeSet<&str> = resolving
                    .nodes
                    .iter()
                    .filter_map(|n| n.parent_id.as_deref())
                    .collect();
                let ends: BTreeMap<&str, (&str, Option<&str>)> = resolving
                    .edges
                    .iter()
                    .map(|e| (e.id.as_str(), (e.source.as_str(), e.target.as_deref())))
                    .collect();
                lanes.retain(|(edge, source), _| {
                    ends.get(edge.as_str()).is_none_or(|(s, t)| {
                        let end = if *source { Some(*s) } else { *t };
                        !end.is_some_and(|n| containers.contains(n))
                    })
                });
            }
            let resolved = resolving_context
                .as_ref()
                .unwrap_or(&port_context)
                .clone()
                .with_order_keys(layered_plan::port_keys(&run.plans, resolving))
                .with_end_sides(layered_plan::end_sides(
                    &run.plans,
                    resolving,
                    options.single_pass,
                ))
                .with_lanes(lanes)
                .resolve_with(
                    &boxes,
                    options.port_placement,
                    options.min_port_spacing,
                    &options.rows_in_use(),
                    options.row_port_order,
                );
            run.search.port_resolution_nanos = run
                .search
                .port_resolution_nanos
                .saturating_add(elapsed_nanos(started));
            // Provisional (#880): the ports resolved before the completion are routing time as well (`portResolution` is part
            // of `routing`), which the completion's own timer does not reach.
            run.search.routing_nanos = run
                .search
                .routing_nanos
                .saturating_add(elapsed_nanos(started));
            let input_started = stage_timer_start();
            let mut input = placed_snapshot(
                graph,
                previous,
                options,
                if widening {
                    boxes.clone()
                } else {
                    std::mem::take(&mut boxes)
                },
                Vec::new(),
                if widening {
                    orientations.clone()
                } else {
                    std::mem::take(&mut orientations)
                },
                &gaps,
                if widening {
                    repair_issues.clone()
                } else {
                    std::mem::take(&mut repair_issues)
                },
                {
                    let mut c = if widening {
                        changed.clone()
                    } else {
                        std::mem::take(&mut changed)
                    };
                    c.extend(widened.iter().cloned());
                    c
                },
                &run.plans,
            );
            input.resolved_ports = resolved;
            arqlet_model::clock::add(arqlet_model::clock::Phases {
                assembly: elapsed_nanos(input_started) as f64 / 1e6,
                ..Default::default()
            });
            // Provisional (`localToggle`, ADR 0037): a toggle continues the drawing; only the routes at the container and those
            // the push cut are built, the others are carried along. A drawing that cannot be continued this way is declined and
            // the runtime lays the view out as before.
            if options.continue_toggle && !all_placed {
                if let Some(p) = previous {
                    let started = stage_timer_start();
                    let mut hint: Vec<String> = Vec::new();
                    let local = local_toggle::complete(
                        graph,
                        p,
                        &input,
                        toggled.as_ref().map_or(&BTreeSet::new(), |(c, _)| c),
                        &run.plans,
                        options,
                        &mut run.search,
                        &mut hint,
                        false,
                    );
                    run.search.routing_nanos = run
                        .search
                        .routing_nanos
                        .saturating_add(elapsed_nanos(started));
                    match local {
                        Ok((mut snapshot, counts)) => {
                            // A patch (`localPatch`) is judged against the routes of the areas it touched, a toggle against the view.
                            let scale = if options.continue_local_patch {
                                counts.area_routes
                            } else {
                                counts.routes
                            };
                            if counts.repaired * 4 > scale.max(8) {
                                return Err(Abort::Failed(format!(
                                    "{LOCAL_TOGGLE_DECLINED}{} of {} routes had to be repaired",
                                    counts.repaired, counts.routes
                                )));
                            }
                            snapshot.layout_diagnostics.push(format!(
                            "Local toggle: {} of {} routes carried along, {} constructed, {} repaired, {} of {} steps",
                            counts.carried, counts.routes, counts.constructed, counts.repaired, counts.steps, counts.budget
                        ));
                            if widen_attempt > 0 {
                                snapshot
                                    .layout_diagnostics
                                    .push(format!("Local toggle widened {widen_attempt} time(s)"));
                            }
                            // Provisional (#398): the areas are as they were; the cells stay with the boxes that keep them.
                            snapshot.organic_grids = run.search.organic_grids.clone();
                            return Ok(snapshot);
                        }
                        Err(reason) => {
                            // `localToggleWiden`: the channels the failing routes need are widened inside their areas (the
                            // boxes beyond a cut move on, the areas above grow), then the toggle is tried again.
                            if widening
                                && widen_attempt < local_toggle::WIDEN_ATTEMPTS
                                && !hint.is_empty()
                            {
                                let track = constructive_spacing(options).track;
                                let widening_done = local_toggle::widen(
                                    graph,
                                    &mut boxes,
                                    &mut run.plans,
                                    &hint,
                                    widen_attempt,
                                    track,
                                );
                                if let Some(areas) = widening_done {
                                    widened.extend(areas);
                                    widen_attempt += 1;
                                    continue;
                                }
                            }
                            return Err(Abort::Failed(format!("{LOCAL_TOGGLE_DECLINED}{reason}")));
                        }
                    }
                }
            }
            break input;
        };
        // Provisional (#481, `levelOfDetail.detailSecondGate`): the second detail gate. The order is final here; the plan and the
        // channel growth, about half the time of a dense view, are still to come. The estimate depends on the counts alone.
        if previous.is_none() && !run.plans.is_empty() {
            if let Some((gate, tier, target_us)) = second_gate_request(options) {
                let crossings = run.plans.values().fold(0u64, |sum, plan| {
                    sum.saturating_add(plan.crossings() as u64)
                });
                let boxes = view_boxes(graph);
                run.search.second_gate = Some((crossings, boxes));
                if gate == arqlet_model::detail::SecondGate::Simplify
                    && options
                        .level_of_detail
                        .as_ref()
                        .is_some_and(|l| l.second_gate_stop)
                    && tier == arqlet_model::detail::DetailTier::Auto
                    && arqlet_model::detail::second_estimate_us(crossings, boxes) > target_us
                {
                    return Err(Abort::Failed(format!(
                        "{SECOND_GATE_OVER}{crossings} crossings, {boxes} boxes"
                    )));
                }
            }
        }
        let capacity_seeds = run.capacity_seeds.clone();
        // The completion is where a large view peaks: the placement's memos (pure caches) are not needed during it and
        // would only keep their copies alive; a placement after it computes what it needs again.
        ordering.release_caches();
        let started = stage_timer_start();
        use constructive::abstract_realization::{completion, planning};
        let completed = completion::run_until(
            &input,
            &mut planning::Session::with_coordination_reuse(),
            run.stop,
        )?;
        run.search.abstract_routing_passes += 1;
        run.search.abstract_completion.abstract_plan_nanos = run
            .search
            .abstract_completion
            .abstract_plan_nanos
            .saturating_add(completed.times.abstract_plan);
        run.search.abstract_completion.growth_nanos = run
            .search
            .abstract_completion
            .growth_nanos
            .saturating_add(completed.times.growth);
        run.search.abstract_completion.construction_nanos = run
            .search
            .abstract_completion
            .construction_nanos
            .saturating_add(completed.times.construction);
        run.search.abstract_completion.seed_preparation_nanos = run
            .search
            .abstract_completion
            .seed_preparation_nanos
            .saturating_add(completed.times.seeds);
        run.search.abstract_completion.fallback_nanos = run
            .search
            .abstract_completion
            .fallback_nanos
            .saturating_add(completed.times.fallback);
        run.search.abstract_completion.track_repair_nanos = run
            .search
            .abstract_completion
            .track_repair_nanos
            .saturating_add(completed.times.track_repair);
        run.search.abstract_completion.finalization_nanos = run
            .search
            .abstract_completion
            .finalization_nanos
            .saturating_add(completed.times.finalization);
        run.search.abstract_completion.track_conflict_check_nanos = run
            .search
            .abstract_completion
            .track_conflict_check_nanos
            .saturating_add(completed.times.evaluation);
        run.search.construction.add(&completed.search.construction);
        run.search.constructed_routes += completed.search.constructed_routes;
        run.search.delegated_routes += completed.search.delegated_routes;
        if let Some(work) = &completed.track_repair {
            run.search.fixed_track_segment_projections_computed +=
                work.segment_projections_computed;
            run.search.fixed_track_projection_pair_checks += work.projection_pair_checks;
        }
        run.search.legacy_candidates += completed.search.legacy_candidates;
        run.search.legacy_grid_pops += completed.search.legacy_grid_pops;
        for (id, pops) in &completed.search.legacy_grid_pops_by_route {
            *run.search
                .legacy_grid_pops_by_route
                .entry(id.clone())
                .or_default() += pops;
        }
        run.search.windowed_grids += completed.search.windowed_grids;
        run.search.sparse_grids += completed.search.sparse_grids;
        run.search.delegated_nanos = run
            .search
            .delegated_nanos
            .saturating_add(completed.times.fallback);
        #[cfg(feature = "benchmark-timings")]
        run.search.delegation_reasons.extend(completed.delegated);
        run.search.routing_nanos = run
            .search
            .routing_nanos
            .saturating_add(elapsed_nanos(started));
        if (run.stop)() {
            return Err(Abort::Stopped);
        }
        let mut snapshot = completed.snapshot;
        if options.uncross_tracks {
            track_uncross::uncross_tracks(&mut snapshot);
        }
        if options.fixed_blocks && options.stable_order && (all_placed || fixed_dirty.is_some()) {
            snapshot.placement_boxes = input.boxes.clone();
            snapshot.placement_plans = run
                .plans
                .iter()
                .map(|(area, plan)| (area.clone(), plan.to_stored_full()))
                .collect();
        }
        apply_buses(&mut snapshot);
        snapshot.geometry_issues.extend(input.geometry_issues);
        if let Some(note) = fixed_note.take() {
            snapshot.layout_diagnostics.push(note);
        } else if fixed_dirty.is_some() {
            snapshot.layout_diagnostics.push(format!(
                "Fixed blocks: {} of {} nodes touched, placed again",
                dirty.len(),
                graph.nodes.len()
            ));
        }
        snapshot.layout_diagnostics.push(if options.single_pass {
            format!(
                "Single pass: {} constructed, {} delegated drawn as seed routes, {} unresolved strict track pairs",
                completed.fixed.len(),
                completed.search.delegated_routes,
                completed.track_conflicts.len()
            )
        } else {
            format!(
                "Abstract routing: {} constructed, {} delegated, {} unresolved strict track pairs",
                completed.fixed.len(),
                completed.search.delegated_routes,
                completed.track_conflicts.len()
            )
        });
        let seeds: BTreeMap<_, _> = capacity_seeds
            .into_iter()
            .map(|seed| ((seed.area.clone(), seed.rank), seed))
            .collect();
        for channel in completed.channels {
            let Some(seed) = seeds.get(&(channel.area.clone(), channel.rank)) else {
                snapshot.layout_diagnostics.push(format!(
                    "Abstract capacity channel: area={} rank={} seed=unavailable physical_required={:.3} final_available={:.3} physical_missing={:.3}",
                    channel.area, channel.rank, channel.required, channel.available, channel.missing
                ));
                continue;
            };
            let (physical_tracks, seeded_width, initial_available) = (
                seed.physical_tracks,
                seed.seeded_width,
                seed.initial_available,
            );
            let late_shortfall = (channel.required - initial_available).max(0.);
            let late_shift = channel.available - initial_available;
            let final_surplus = (channel.available - channel.required).max(0.);
            snapshot.layout_diagnostics.push(format!(
                "Abstract capacity channel: area={} rank={} physical_tracks={} seeded_width={:.3} initial_available={:.3} physical_required={:.3} final_available={:.3} late_shift={:.3} late_shortfall={:.3} final_surplus={:.3} physical_missing={:.3}",
                channel.area,
                channel.rank,
                physical_tracks,
                seeded_width,
                initial_available,
                channel.required,
                channel.available,
                late_shift,
                late_shortfall,
                final_surplus,
                channel.missing
            ));
        }
        return Ok(snapshot);
    }
    // An edit that lays out only part of the drawing routes only the part it touched.
    let local = previous.filter(|_| dirty.len() < graph.nodes.len());
    let routing_started = stage_timer_start();
    // With the plans, the ports of the local routing follow their order as in the full routing (`route_all`).
    let local_ports = if options.layered_construction && !run.plans.is_empty() {
        port_context
            .clone()
            .with_order_keys(layered_plan::port_keys(&run.plans, graph))
            .with_end_sides(layered_plan::end_sides(
                &run.plans,
                graph,
                options.single_pass,
            ))
    } else {
        port_context.clone()
    };
    // Experimental (consistent layered pipeline): before the routes are built, their tracks are counted, and the channels
    // too narrow for them are widened (the drawing is placed again; at most three rounds, since the lanes an edge keeps
    // depend on the room the ranks leave), so that the construction builds once and searches no route that only failed for
    // want of room.
    if options.layered_construction
        && options.hierarchical_ordering
        && local.is_none()
        && !run.plans.is_empty()
    {
        for _ in 0..3 {
            let mut probe = count_narrow_channels(
                graph,
                &boxes,
                options,
                &port_context,
                &run.plans,
                &mut run.search,
            );
            if probe.narrow_channels.is_empty() {
                // The drawing is final: the routing below starts from this preparation.
                run.prepared = Some(probe);
                break;
            }
            for (area, rank, missing) in std::mem::take(&mut probe.narrow_channels) {
                *gaps.entry(channel_key(&area, rank)).or_insert(0.) += missing;
            }
            boxes = BTreeMap::new();
            changed.clear();
            let placement_started = stage_timer_start();
            run.search.next_placement_pass_reason = Some("legacy_channel_capacity_retry".into());
            place(
                None,
                graph,
                &index,
                &mut boxes,
                true,
                dirty,
                &mut changed,
                &mut orientations,
                optimize,
                options,
                minimum,
                &gaps,
                &mut run.search,
                &mut run.plans,
                &mut ordering,
                &mut run.capacity_seeds,
            );
            run.search.placement_nanos = run
                .search
                .placement_nanos
                .saturating_add(elapsed_nanos(placement_started));
            repair_issues = repair_and_replace(
                graph,
                &index,
                &port_context,
                options,
                &mut boxes,
                &mut repair_memo,
                (optimize, minimum, &gaps, &mut orientations),
                &mut run.search,
                &mut run.plans,
                &mut ordering,
                &mut run.capacity_seeds,
            );
        }
    }
    // The last bounded probe may have widened the drawing without probing its new coordinates. For the planned
    // constructor, its next preparation already determines late widening; no route on that drawing would survive it.
    let defer_routing = !channel
        && options.layered_construction
        && options.hierarchical_ordering
        && local.is_none()
        && !run.plans.is_empty()
        && run.prepared.is_none();
    #[cfg(test)]
    let defer_routing = defer_routing && !run.disable_phase_reuse;
    let deferred = if defer_routing {
        let probe = count_narrow_channels(
            graph,
            &boxes,
            options,
            &port_context,
            &run.plans,
            &mut run.search,
        );
        if probe.narrow_channels.is_empty() {
            run.prepared = Some(probe);
            false
        } else {
            run.narrow = probe.narrow_channels;
            run.search.deferred_routing_passes += 1;
            true
        }
    } else {
        false
    };
    let route_result = if deferred {
        None
    } else {
        Some(
            match local.and_then(|p| {
                local_routes(
                    graph,
                    &index,
                    &local_ports,
                    &boxes,
                    &Before {
                        graph: &p.graph,
                        boxes: &p.boxes,
                        routes: &p.routes,
                    },
                    options,
                    &mut run.search,
                    &run.plans,
                )
            }) {
                Some(routes) => Ok(routes),
                None => route_all(
                    graph,
                    &boxes,
                    optimize,
                    options,
                    channel,
                    run,
                    &port_context,
                ),
            },
        )
    };
    run.search.routing_nanos = run
        .search
        .routing_nanos
        .saturating_add(elapsed_nanos(routing_started));
    let mut routes = route_result.transpose()?;
    // Experimental (consistent layered pipeline): the channels the construction still found too narrow for their tracks
    // (after the count before the routing) are widened by what they miss, once: the ranks after them move along the flow and
    // the lanes across it stay.
    if options.layered_construction
        && options.hierarchical_ordering
        && local.is_none()
        && !run.narrow.is_empty()
    {
        for (area, rank, missing) in std::mem::take(&mut run.narrow) {
            *gaps.entry(channel_key(&area, rank)).or_insert(0.) += missing;
        }
        boxes = BTreeMap::new();
        changed.clear();
        let placement_started = stage_timer_start();
        run.search.next_placement_pass_reason = Some("constructor_capacity_retry".into());
        place(
            None,
            graph,
            &index,
            &mut boxes,
            true,
            dirty,
            &mut changed,
            &mut orientations,
            optimize,
            options,
            minimum,
            &gaps,
            &mut run.search,
            &mut run.plans,
            &mut ordering,
            &mut run.capacity_seeds,
        );
        run.search.placement_nanos = run
            .search
            .placement_nanos
            .saturating_add(elapsed_nanos(placement_started));
        repair_issues = repair_and_replace(
            graph,
            &index,
            &port_context,
            options,
            &mut boxes,
            &mut repair_memo,
            (optimize, minimum, &gaps, &mut orientations),
            &mut run.search,
            &mut run.plans,
            &mut ordering,
            &mut run.capacity_seeds,
        );
        let routing_started = stage_timer_start();
        routes = Some(route_all(
            graph,
            &boxes,
            optimize,
            options,
            channel,
            run,
            &port_context,
        )?);
        run.search.routing_nanos = run
            .search
            .routing_nanos
            .saturating_add(elapsed_nanos(routing_started));
    }
    let mut routes = routes.expect("deferred routing is completed after channel widening");
    // Corridor widening re-places the drawing from scratch and only layered areas read the gaps, for the routes that run in
    // corridors. With hierarchical ordering the channels are already as wide as their tracks (counted before the routing),
    // and the rounds are skipped: they only answered searched routes, and cost a placement and a routing each. When every area is organic, or every edge is drawn straight, the rounds change nothing but would drop the
    // warm start and repeat the stress and the repair, so they are skipped.
    if options.required_clearance.is_some()
        && !all_areas_organic(graph)
        && !styles::all_edges_straight(graph, options)
        && !options.hierarchical_ordering
    {
        // Space request (algorithm plan A2, A4a): the routes that are drawn show how many of them share a corridor. A
        // corridor that is too narrow for them, with a clearance on each side and a track for each extra route, is
        // widened in the placement, and the edges are routed again. A bounded number of rounds; what remains is
        // reported by the clearance and overlap checks, not hidden.
        for _ in 0..WIDENING_ROUNDS {
            let mut residual =
                corridor_gaps_counted(graph, &boxes, &routes, options, &mut run.search);
            // An edit that lays out only part of the drawing widens only what it touched: a corridor that was too narrow
            // before and lies in an area the edit did not place again stays as the earlier drawing left it.
            if local.is_some() {
                residual.retain(|(a, b), _| {
                    let parent = index.node(a).and_then(|n| n.parent_id.as_deref());
                    dirty.contains(a)
                        || dirty.contains(b)
                        || parent.is_some_and(|p| dirty.contains(p))
                });
            }
            if residual.is_empty() {
                break;
            }
            run.search.clearance_widening_rounds += 1;
            let mut widened = BTreeSet::new();
            for (pair, extra) in residual {
                if let Some(area) = index.node(&pair.0).and_then(|n| n.parent_id.clone()) {
                    widened.insert(area);
                }
                *gaps.entry(pair).or_insert(0.) += extra;
            }
            if local.is_some() {
                // Only the areas whose corridors are widened, and the containers above them, are placed again: the rest of
                // the drawing keeps its boxes, and only the routes the change touches are made again.
                let (earlier_boxes, earlier_routes) = (boxes.clone(), routes.clone());
                let mut again = dirty.clone();
                for area in widened {
                    let mut at = Some(area);
                    while let Some(id) = at {
                        at = index.node(&id).and_then(|n| n.parent_id.clone());
                        again.insert(id);
                    }
                }
                let placement_started = stage_timer_start();
                run.search.next_placement_pass_reason = Some("local_clearance_widening".into());
                place(
                    None,
                    graph,
                    &index,
                    &mut boxes,
                    false,
                    &again,
                    &mut changed,
                    &mut orientations,
                    optimize,
                    options,
                    minimum,
                    &gaps,
                    &mut run.search,
                    &mut run.plans,
                    &mut ordering,
                    &mut run.capacity_seeds,
                );
                run.search.placement_nanos = run
                    .search
                    .placement_nanos
                    .saturating_add(elapsed_nanos(placement_started));
                if same_box_geometries(&boxes, &earlier_boxes) {
                    run.search.clearance_widening_noop_rounds += 1;
                    routes = earlier_routes;
                    continue;
                }
                repair_issues = repair_and_replace(
                    graph,
                    &index,
                    &port_context,
                    options,
                    &mut boxes,
                    &mut repair_memo,
                    (optimize, minimum, &gaps, &mut orientations),
                    &mut run.search,
                    &mut run.plans,
                    &mut ordering,
                    &mut run.capacity_seeds,
                );
                let routing_started = stage_timer_start();
                let route_result = match local_routes(
                    graph,
                    &index,
                    &port_context,
                    &boxes,
                    &Before {
                        graph,
                        boxes: &earlier_boxes,
                        routes: &earlier_routes,
                    },
                    options,
                    &mut run.search,
                    &run.plans,
                ) {
                    Some(routes) => Ok(routes),
                    None => route_all(
                        graph,
                        &boxes,
                        optimize,
                        options,
                        channel,
                        run,
                        &port_context,
                    ),
                };
                run.search.routing_nanos = run
                    .search
                    .routing_nanos
                    .saturating_add(elapsed_nanos(routing_started));
                routes = route_result?;
                continue;
            }
            let (earlier_boxes, earlier_routes) = (boxes.clone(), routes.clone());
            let mut again = BTreeSet::new();
            for area in widened {
                let mut at = Some(area);
                while let Some(id) = at {
                    at = index.node(&id).and_then(|n| n.parent_id.clone());
                    again.insert(id);
                }
            }
            if !options.incremental_clearance_widening {
                boxes = BTreeMap::new();
                changed.clear();
            }
            let (full, dirty_areas) = if options.incremental_clearance_widening {
                (false, &again)
            } else {
                (true, dirty)
            };
            let placement_started = stage_timer_start();
            run.search.next_placement_pass_reason = Some("clearance_widening".into());
            place(
                None,
                graph,
                &index,
                &mut boxes,
                full,
                dirty_areas,
                &mut changed,
                &mut orientations,
                optimize,
                options,
                minimum,
                &gaps,
                &mut run.search,
                &mut run.plans,
                &mut ordering,
                &mut run.capacity_seeds,
            );
            run.search.placement_nanos = run
                .search
                .placement_nanos
                .saturating_add(elapsed_nanos(placement_started));
            if same_box_geometries(&boxes, &earlier_boxes) {
                run.search.clearance_widening_noop_rounds += 1;
                routes = earlier_routes;
                continue;
            }
            // The placement was rebuilt, so the root is repaired again before its routes are made.
            repair_issues = repair_and_replace(
                graph,
                &index,
                &port_context,
                options,
                &mut boxes,
                &mut repair_memo,
                (optimize, minimum, &gaps, &mut orientations),
                &mut run.search,
                &mut run.plans,
                &mut ordering,
                &mut run.capacity_seeds,
            );
            let routing_started = stage_timer_start();
            let route_result = if options.incremental_clearance_widening {
                match local_routes(
                    graph,
                    &index,
                    &port_context,
                    &boxes,
                    &Before {
                        graph,
                        boxes: &earlier_boxes,
                        routes: &earlier_routes,
                    },
                    options,
                    &mut run.search,
                    &run.plans,
                ) {
                    Some(routes) => Ok(routes),
                    None => route_all(
                        graph,
                        &boxes,
                        optimize,
                        options,
                        channel,
                        run,
                        &port_context,
                    ),
                }
            } else {
                route_all(
                    graph,
                    &boxes,
                    optimize,
                    options,
                    channel,
                    run,
                    &port_context,
                )
            };
            run.search.routing_nanos = run
                .search
                .routing_nanos
                .saturating_add(elapsed_nanos(routing_started));
            routes = route_result?;
        }
    }
    // Provisional (phase timings, #880): the geometry check and the snapshot made of the placement are the `assembly` phase.
    let assembly_started = stage_timer_start();
    let mut geometry_issues =
        arqlet_scene::validate_geometry(graph, &boxes, arqlet_scene::GeometryRules::default());
    geometry_issues.extend(repair_issues);
    let mut snapshot = placed_snapshot(
        graph,
        previous,
        options,
        boxes,
        routes,
        orientations,
        &gaps,
        geometry_issues,
        changed,
        &run.plans,
    );
    arqlet_model::clock::add(arqlet_model::clock::Phases {
        assembly: elapsed_nanos(assembly_started) as f64 / 1e6,
        ..Default::default()
    });
    snapshot.organic_grids = run.search.organic_grids.clone();
    finish_routes(&mut snapshot, true);
    labels::decorate(&mut snapshot);
    Ok(snapshot)
}

#[allow(clippy::too_many_arguments)]
fn placed_snapshot(
    graph: &Graph,
    previous: Option<&Snapshot>,
    options: &LayoutOptions,
    boxes: BTreeMap<String, Rect>,
    routes: Vec<Route>,
    orientations: BTreeMap<String, Orientation>,
    gaps: &BTreeMap<(String, String), f64>,
    geometry_issues: Vec<arqlet_model::GeometryIssue>,
    mut changed: Vec<String>,
    plans: &layered_plan::LayeredPlans,
) -> Snapshot {
    Snapshot {
        labels: vec![],
        layout_diagnostics: Vec::new(),
        organic_grids: BTreeMap::new(),
        // Each corridor that strict clearance had to widen is reported, so the bottleneck is visible.
        edit_report: None,
        area_orientations: orientations,
        area_strategies: Default::default(),
        placement_boxes: BTreeMap::new(),
        placement_plans: BTreeMap::new(),
        corridor_gaps: gaps
            .iter()
            .filter(|((a, b), _)| a < b)
            .map(|((a, b), extra)| arqlet_model::CorridorGap {
                before: a.clone(),
                after: b.clone(),
                extra: *extra,
            })
            .collect(),
        routing_issues: pin_diagnostics(graph, options)
            .into_iter()
            .chain(
                gaps.iter()
                    .filter(|((a, b), _)| a < b)
                    .map(|((a, b), extra)| {
                        format!(
                            "Corridor between {a} and {b} widened by {extra:.0} for the routes through it"
                        )
                    }),
            )
            .collect(),
        route_conflicts: vec![],
        resolved_ports: vec![],
        boundary_crossings: vec![],
        straight_edges: vec![],
        bus_boxes: BTreeMap::new(),
        bus_lines: BTreeMap::new(),
        bus_taps: Default::default(),
        hub_refs: Vec::new(),
        detail: previous.and_then(|s| s.detail.clone()),
        gesture: None,
        layered_plans: plans
            .iter()
            .map(|(area, plan)| (area.clone(), plan.to_stored()))
            .collect(),
        held_groups: Vec::new(),
        holding: None,
        overlay: None,
        options: options.clone(),
        source_graph: None,
        collapsed_ids: vec![],
        schema_version: 1,
        geometry_issues,
        optimization: None,
        layout_version: previous.map_or(0, |s| s.layout_version + 1),
        engine_version: arqlet_model::ENGINE_VERSION.into(),
        revision: previous.map_or(0, |s| s.revision + 1),
        base_revision: previous.map(|s| s.revision),
        graph: graph.clone(),
        boxes,
        routes,
        recomputed_containers: {
            let mut seen = BTreeSet::new();
            changed.retain(|c| seen.insert(c.clone()));
            changed
        },
        omitted_unresolved_edges: previous.map_or(0, |s| s.omitted_unresolved_edges),
        open_edges: previous.map_or_else(Vec::new, |s| s.open_edges.clone()),
        source_bounded: previous.and_then(|s| s.source_bounded),
        full_graph: previous.and_then(|s| s.full_graph.clone()),
        view_limit: previous.and_then(|s| s.view_limit),
        pending_limit: None,
        partial: None,
        structure: None,
        separate_cache: None,
        compact_whole: None,
        compact_delta: None,
        source_digest: None,
    }
}

/// Selects the layered pipeline only when the view has at least one direction-based area. Other area modes keep their
/// strategy-specific placement; a view containing only those modes uses the previous pipeline and records why.
fn select_pipeline(
    graph: &Graph,
    options: &LayoutOptions,
) -> Result<(LayoutOptions, Vec<String>), String> {
    if !options.layered_construction {
        return Ok((options.clone(), Vec::new()));
    }
    let mut fallback_reasons = Vec::new();
    if options.placement_grid > 0. {
        fallback_reasons.push(
            "The hierarchical pipeline does not yet support placementGrid; the previous layout pipeline was used"
                .to_string(),
        );
    }
    if options.placement_search > 0 {
        fallback_reasons.push(
            "The hierarchical pipeline does not yet support placementSearch; the previous layout pipeline was used"
                .to_string(),
        );
    }
    let containers: BTreeSet<&str> = graph
        .nodes
        .iter()
        .filter_map(|node| node.parent_id.as_deref())
        .collect();
    if options
        .pins
        .keys()
        .any(|id| !containers.contains(id.as_str()))
    {
        fallback_reasons.push(
            "The hierarchical pipeline does not yet support pinned leaf placement; the previous layout pipeline was used"
                .to_string(),
        );
    }
    if !fallback_reasons.is_empty() {
        let mut selected = options.clone();
        selected.layered_construction = false;
        selected.hierarchical_ordering = false;
        return Ok((selected, fallback_reasons));
    }

    let areas: BTreeSet<Option<&str>> = std::iter::once(None)
        .chain(containers.into_iter().map(Some))
        .collect();
    let mut ranked_area = false;
    for area in areas {
        match graph.area_mode(area) {
            Ok(Mode::Orientation(_) | Mode::Chooser(_)) => ranked_area = true,
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    if ranked_area {
        return Ok((options.clone(), Vec::new()));
    }

    let mut selected = options.clone();
    selected.layered_construction = false;
    selected.hierarchical_ordering = false;
    Ok((
        selected,
        vec![
            "No direction-based hierarchical areas are available; the previous layout pipeline was used"
                .into(),
        ],
    ))
}
/// Experimental (consistent layered pipeline): whether the edge from `source` to `target` runs against the flow where its
/// ends meet: the plan of the smallest area that holds both reversed the link between the children that hold them (the
/// layered method's cycle break). Read from the plans at hand, which during a placement are those of the pass before for
/// the areas above the one being placed; `false` while that area has no plan yet.
fn reversed_above(
    index: &GraphIndex<'_>,
    plans: &layered_plan::LayeredPlans,
    reversals: &BTreeMap<String, BTreeSet<(String, String)>>,
    source: &str,
    target: &str,
) -> bool {
    // The nodes from each end up to the top, by index (the root area after the last).
    let path = |id: &str| -> Option<Vec<usize>> {
        let mut out = vec![index.index_of(id)?];
        while let Some(p) = index.parents[*out.last().expect("a node")] {
            out.push(p);
        }
        Some(out)
    };
    let (Some(s), Some(t)) = (path(source), path(target)) else {
        return false;
    };
    // The smallest common area (a node, or the root after both paths), and the elements below it on either side.
    let (k, j, area) = match s.iter().position(|a| t.contains(a)) {
        Some(k) => (
            k,
            t.iter().position(|a| *a == s[k]).expect("common"),
            index.nodes[s[k]].id.as_str(),
        ),
        None => (s.len(), t.len(), "<root>"),
    };
    if k == 0 || j == 0 {
        return false;
    }
    layered_plan::reversed_links(plans, reversals, area).is_some_and(|reversed_links| {
        reversed_links.contains(&(
            index.nodes[s[k - 1]].id.clone(),
            index.nodes[t[j - 1]].id.clone(),
        ))
    })
}

/// Provisional (`fixedBlocks`, ADR 0035 step 3): the elements a patch touches, as the set the placement lays out again.
/// A node is touched when it is new, changed or removed (its former parent then), or an end of a new, changed or removed
/// edge; so is every container above a touched node. A container that is not touched has the same content and the same
/// edges at its border as in the drawing before, so its inside is a fixed block: its boxes stay, and the placement takes
/// its size as it was. `Err(reason)` when the layout cannot continue that drawing this way (it is then laid out as without
/// the option).
fn fixed_block_dirty(
    graph: &Graph,
    previous: &Snapshot,
    options: &LayoutOptions,
    index: &GraphIndex<'_>,
    pins: &pinned::Places,
) -> Result<BTreeSet<String>, String> {
    if !(options.single_pass
        && options.abstract_routing
        && options.layered_construction
        && options.hierarchical_ordering)
    {
        return Err("needs single pass with abstract routing and the hierarchical order".into());
    }
    if previous.placement_boxes.is_empty() || previous.placement_plans.is_empty() {
        return Err(
            "the earlier drawing has no placement boxes (it was laid out without the option)"
                .into(),
        );
    }
    if !pins.is_empty()
        || !graph.buses.is_empty()
        || !previous.graph.buses.is_empty()
        || options.trunks != Trunks::Off
    {
        return Err("pins or buses".into());
    }
    let mut earlier_options = previous.options.clone();
    earlier_options.continue_patch = options.continue_patch;
    earlier_options.stable_order = options.stable_order;
    earlier_options.fixed_blocks = options.fixed_blocks;
    // The runtime turns it off for the layout of a patch and writes it back into the snapshot.
    earlier_options.incremental_patch = options.incremental_patch;
    if earlier_options != *options {
        return Err("the options differ from those of the earlier drawing".into());
    }
    // Everything besides the nodes and edges must be the same: directions, strategies, ports.
    let rest = |g: &Graph| {
        format!(
            "{:?}",
            Graph {
                nodes: Vec::new().into(),
                edges: Vec::new().into(),
                ..g.clone()
            }
        )
    };
    if rest(graph) != rest(&previous.graph) {
        return Err("the graph differs beyond its nodes and edges".into());
    }
    let old_nodes: BTreeMap<&str, &Node> = previous
        .graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n))
        .collect();
    let new_nodes: BTreeMap<&str, &Node> = graph.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let old_edges: BTreeMap<&str, &Edge> = previous
        .graph
        .edges
        .iter()
        .map(|e| (e.id.as_str(), e))
        .collect();
    let new_edges: BTreeMap<&str, &Edge> = graph.edges.iter().map(|e| (e.id.as_str(), e)).collect();
    let mut touched: BTreeSet<String> = BTreeSet::new();
    let mut seeds: Vec<&str> = Vec::new();
    for (id, n) in &new_nodes {
        match old_nodes.get(id) {
            Some(o) if o == n => {}
            Some(o) => {
                seeds.push(id);
                seeds.extend(o.parent_id.as_deref());
            }
            None => seeds.push(id),
        }
    }
    for (id, o) in &old_nodes {
        if !new_nodes.contains_key(id) {
            seeds.extend(o.parent_id.as_deref());
        }
    }
    for (id, e) in &new_edges {
        if old_edges.get(id) != Some(e) {
            seeds.push(&e.source);
            seeds.extend(e.target.as_deref());
            if let Some(o) = old_edges.get(id) {
                seeds.push(&o.source);
                seeds.extend(o.target.as_deref());
            }
        }
    }
    for (id, o) in &old_edges {
        if !new_edges.contains_key(id) {
            seeds.push(&o.source);
            seeds.extend(o.target.as_deref());
        }
    }
    // A layered area without a stored plan that holds exactly its children cannot be kept as a block.
    for n in &graph.nodes {
        let children = index.children_of(Some(&n.id));
        if children.is_empty()
            || !matches!(
                direction_for(graph, Some(&n.id)),
                Mode::Orientation(_) | Mode::Chooser(_)
            )
        {
            continue;
        }
        let members: BTreeSet<&str> = children
            .iter()
            .map(|&i| index.nodes[i].id.as_str())
            .collect();
        let kept = previous
            .layered_plans
            .get(&n.id)
            .and_then(layered_plan::AreaPlan::from_stored)
            .is_some_and(|plan| {
                plan.ranks
                    .iter()
                    .flatten()
                    .map(String::as_str)
                    .filter(|id| !id.starts_with(DUMMY_PREFIX))
                    .collect::<BTreeSet<_>>()
                    == members
            });
        if !kept {
            seeds.push(&n.id);
        }
    }
    for seed in seeds {
        let mut at = new_nodes.get(seed).map(|_| seed);
        while let Some(id) = at {
            if !touched.insert(id.to_string()) {
                break;
            }
            at = new_nodes
                .get(id)
                .and_then(|n| n.parent_id.as_deref())
                .filter(|p| new_nodes.contains_key(p));
        }
    }
    let containers = graph
        .nodes
        .iter()
        .filter(|n| !index.children_of(Some(&n.id)).is_empty())
        .count();
    let touched_containers = graph
        .nodes
        .iter()
        .filter(|n| touched.contains(&n.id) && !index.children_of(Some(&n.id)).is_empty())
        .count();
    if touched_containers * 2 > containers {
        return Err(format!(
            "the patch touches {touched_containers} of {containers} containers"
        ));
    }
    Ok(touched)
}

/// Experimental: the stored plans `earlier` of the drawing a pass continues (`partial`: an edit that places only the dirty
/// areas) or refines, split into the plans the pass keeps and those that only give the order a placement starts from. A
/// partial pass keeps the plan of an area that still exists, is not dirty and whose plan holds exactly the area's children
/// (besides dummies and border nodes); the root is always placed again. Plans of another format are dropped.
fn reused_plans(
    earlier: &BTreeMap<String, arqlet_model::StoredAreaPlan>,
    partial: bool,
    index: &GraphIndex<'_>,
    dirty: &BTreeSet<String>,
) -> (layered_plan::LayeredPlans, layered_plan::LayeredPlans) {
    let (mut kept, mut starts) = (
        layered_plan::LayeredPlans::new(),
        layered_plan::LayeredPlans::new(),
    );
    for (area, stored) in earlier {
        if area != "<root>" && index.node(area).is_none() {
            continue;
        }
        let Some(plan) = layered_plan::AreaPlan::from_stored(stored) else {
            continue;
        };
        if !partial || area == "<root>" || dirty.contains(area) {
            starts.insert(area.clone(), plan);
            continue;
        }
        let children: BTreeSet<&str> = index
            .children_of(Some(area))
            .iter()
            .map(|&i| index.nodes[i].id.as_str())
            .collect();
        let members: BTreeSet<&str> = plan
            .ranks
            .iter()
            .flatten()
            .map(String::as_str)
            .filter(|id| !id.starts_with(DUMMY_PREFIX))
            .collect();
        if members == children {
            kept.insert(area.clone(), plan);
        } else {
            starts.insert(area.clone(), plan);
        }
    }
    (kept, starts)
}

// Eight arguments: the recursive placement context. Splitting it would obscure the recursion.
/// The links the cycle break reverses in every layered area, from the ranks alone; `None` when an area is flattened (global
/// layering), whose ranks follow from its containers' plans.
fn known_reversals(
    graph: &Graph,
    index: &GraphIndex<'_>,
    options: &LayoutOptions,
    pins: &pinned::Places,
) -> Option<BTreeMap<String, BTreeSet<(String, String)>>> {
    let mut out = BTreeMap::new();
    for parent in std::iter::once(None).chain(index.nodes.iter().map(|n| Some(n.id.as_str()))) {
        let children: Vec<&Node> = index
            .children_of(parent)
            .iter()
            .map(|&i| index.nodes[i])
            .collect();
        if children.is_empty()
            || !matches!(
                direction_for(graph, parent),
                Mode::Orientation(_) | Mode::Chooser(_)
            )
        {
            continue;
        }
        if !global::Flattening::of(parent, graph, index, options, &children).is_empty() {
            return None;
        }
        let phase = if parent.is_none() {
            crate::lanes::phases(graph, options)
        } else {
            BTreeMap::new()
        };
        let (_, links, ranks) = area_ranks(
            graph, &children, index, options, false, 1., false, pins, &phase,
        );
        out.insert(
            parent.unwrap_or("<root>").to_string(),
            links
                .into_iter()
                .filter(|(a, b)| ranks[b] < ranks[a])
                .collect(),
        );
    }
    Some(out)
}

/// The subtrees of an area's children as ranges of the depth-first order (sorted), with the child's position among the children.
/// Sized by the area, not by the graph (a vector over every node of the view, once per area, was 600 MB of churn on a large import).
struct ChildOwners(Vec<(usize, usize, usize)>);

impl ChildOwners {
    fn new(children: &[&Node], index: &GraphIndex<'_>) -> Self {
        let mut ranges: Vec<(usize, usize, usize)> = children
            .iter()
            .enumerate()
            .map(|(position, child)| {
                let node = index.index_of(&child.id).expect("indexed graph child");
                (index.order_pos[node], index.order_end[node], position)
            })
            .collect();
        ranges.sort_unstable();
        Self(ranges)
    }
}

/// The child of an area that holds a node (the node itself or an ancestor), by position among the area's children.
fn owner_among(owners: &ChildOwners, index: &GraphIndex<'_>, id: usize) -> Option<usize> {
    let at = index.order_pos[id];
    let after = owners.0.partition_point(|&(start, _, _)| start <= at);
    let &(_, end, position) = owners.0.get(after.checked_sub(1)?)?;
    (at < end).then_some(position)
}

/// The links between an area's children and their ranks (the cycle break, and network simplex when chosen). The ranks depend
/// only on the area's own children, so the links a cycle break reverses are known before any area is placed.
#[allow(clippy::type_complexity)]
/// Experimental (`organicForces`): for every link between two of `ids` (siblings), the mean offset of its edges' ends from
/// each sibling's centre. An end that is the sibling itself lies at its centre; one inside it at the descendant's centre,
/// from the boxes of the descendants (relative to their parents, laid out before the siblings are arranged) and the
/// siblings' sizes.
fn organic_anchors<'g>(
    graph: &'g Graph,
    ids: &'g [String],
    sizes: &BTreeMap<String, (f64, f64)>,
    boxes: &BTreeMap<String, Rect>,
) -> organic::Anchors {
    let parent: BTreeMap<&str, Option<&str>> = graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let siblings: BTreeSet<&str> = ids.iter().map(String::as_str).collect();
    // The sibling that holds `id` and the offset of `id`'s centre from that sibling's centre.
    let end = |id: &'g str| -> Option<(&'g str, (f64, f64))> {
        if siblings.contains(id) {
            return Some((id, (0., 0.)));
        }
        let own = boxes.get(id)?;
        let (mut x, mut y) = (own.width / 2., own.height / 2.);
        let mut at = id;
        while !siblings.contains(at) {
            let r = boxes.get(at)?;
            x += r.x;
            y += r.y;
            at = (*parent.get(at)?)?;
        }
        // The siblings themselves are not placed yet: their sizes are known.
        let (w, h) = sizes.get(at)?;
        Some((at, (x - w / 2., y - h / 2.)))
    };
    let mut sums: BTreeMap<(String, String), ((f64, f64), (f64, f64), f64)> = BTreeMap::new();
    for edge in &graph.edges {
        let Some(target) = edge.target.as_deref() else {
            continue;
        };
        let (Some((a, oa)), Some((b, ob))) = (end(&edge.source), end(target)) else {
            continue;
        };
        if a == b {
            continue;
        }
        let entry = sums
            .entry((a.to_string(), b.to_string()))
            .or_insert(((0., 0.), (0., 0.), 0.));
        entry.0 = (entry.0 .0 + oa.0, entry.0 .1 + oa.1);
        entry.1 = (entry.1 .0 + ob.0, entry.1 .1 + ob.1);
        entry.2 += 1.;
    }
    let ends = sums
        .into_iter()
        .map(|(link, (sa, sb, n))| (link, ((sa.0 / n, sa.1 / n), (sb.0 / n, sb.1 / n))))
        .collect();
    // Every descendant's box, by the sibling that holds it, as an offset of its centre and its half extent.
    let mut inside: BTreeMap<String, Vec<((f64, f64), (f64, f64))>> = BTreeMap::new();
    for node in &graph.nodes {
        if siblings.contains(node.id.as_str()) {
            continue;
        }
        if let Some((sibling, offset)) = end(&node.id) {
            if let Some(r) = boxes.get(&node.id) {
                inside
                    .entry(sibling.to_string())
                    .or_default()
                    .push((offset, (r.width / 2., r.height / 2.)));
            }
        }
    }
    organic::Anchors {
        ends,
        inside,
        cooling: 1.,
        tie_by_area: false,
    }
}

/// Provisional (#967): with `nodeOrientation`, the links the ranking takes. An edge into a declared port on the trailing side
/// of the flow (or out of one on the leading side) is a back edge: its link is turned for the ranking (the area's links stay
/// as they are, so the cycle break and the routes see a backward edge with its ports on the reversed sides). `None` without
/// the option, or when no edge is turned.
fn oriented_rank_links(
    graph: &Graph,
    children: &[&Node],
    index: &GraphIndex<'_>,
    options: &LayoutOptions,
    links: &BTreeSet<(String, String)>,
) -> Option<BTreeSet<(String, String)>> {
    if options.node_orientation.is_empty()
        || !options.orientation_back_edges
        || graph.edge_ports.is_empty()
    {
        return None;
    }
    // The sides the flow of this area enters and leaves by: from its actual orientation (a free direction was chosen before
    // the ranking and counts as left to right here).
    let parent = children.first()?.parent_id.as_deref();
    let flow = match direction_for(graph, parent) {
        Mode::Orientation(o) => o,
        _ => Orientation::Lr,
    };
    let (leading, trailing) = match flow {
        Orientation::Lr => (PortSide::Left, PortSide::Right),
        Orientation::Rl => (PortSide::Right, PortSide::Left),
        Orientation::Tb => (PortSide::Top, PortSide::Bottom),
        Orientation::Bt => (PortSide::Bottom, PortSide::Top),
    };
    let ports: BTreeMap<&str, &arqlet_model::Port> =
        graph.ports.iter().map(|p| (p.id.as_str(), p)).collect();
    let bound: BTreeMap<&str, &arqlet_model::EdgePorts> = graph
        .edge_ports
        .iter()
        .map(|p| (p.edge_id.as_str(), p))
        .collect();
    let child_position = ChildOwners::new(children, index);
    let owner = |id: usize| owner_among(&child_position, index, id);
    let mut turned: BTreeSet<(String, String)> = BTreeSet::new();
    let mut straight: BTreeSet<(String, String)> = BTreeSet::new();
    for (i, edge) in graph.edges.iter().enumerate() {
        let (Some(s), Some(t)) = index.edge_ends[i] else {
            continue;
        };
        let (Some(a), Some(b)) = (owner(s), owner(t)) else {
            continue;
        };
        if a == b {
            continue;
        }
        let side_of =
            |port: &Option<String>| port.as_deref().and_then(|id| ports.get(id)).map(|p| p.side);
        let back = bound.get(edge.id.as_str()).is_some_and(|e| {
            side_of(&e.target_port) == Some(trailing) || side_of(&e.source_port) == Some(leading)
        });
        let pair = (children[a].id.clone(), children[b].id.clone());
        if back {
            turned.insert(pair);
        } else {
            straight.insert(pair);
        }
    }
    if turned.is_empty() {
        return None;
    }
    let mut out: BTreeSet<(String, String)> = links
        .iter()
        .filter(|l| !turned.contains(*l) || straight.contains(*l))
        .cloned()
        .collect();
    out.extend(turned.into_iter().map(|(a, b)| (b, a)));
    Some(out)
}

fn area_ranks(
    graph: &Graph,
    children: &[&Node],
    index: &GraphIndex<'_>,
    options: &LayoutOptions,
    flattened: bool,
    isolated_pitch: f64,
    vertical: bool,
    pins: &pinned::Places,
    phase: &BTreeMap<String, usize>,
) -> (
    ChildOwners,
    BTreeSet<(String, String)>,
    BTreeMap<String, usize>,
) {
    let child_ids: BTreeSet<_> = children.iter().map(|n| n.id.clone()).collect();
    let child_position = ChildOwners::new(children, index);
    let owner = |id: usize| owner_among(&child_position, index, id);
    let mut links = BTreeSet::new();
    // Only a node inside a child has an owner, so the walk covers the children's subtrees (the links form a set).
    let sources = children.iter().flat_map(|child| {
        let node = index.index_of(&child.id).expect("indexed graph child");
        index.order[index.order_pos[node]..index.order_end[node]]
            .iter()
            .copied()
    });
    for source in sources {
        let targets = &index.adjacency[source];
        let Some(a) = owner(source) else {
            continue;
        };
        for &target in targets {
            if let Some(b) = owner(target) {
                if a != b {
                    links.insert((children[a].id.clone(), children[b].id.clone()));
                }
            }
        }
    }
    // Kahn ordering with a deterministic cycle break. Logical edge directions stay intact. Each step takes the first child in
    // id order with no link from a child still remaining, or the first remaining child when every one has such a link (a
    // cycle). Kept with in-degrees and per-child link lists in id order, so a step does not scan every link.
    let ids: Vec<&String> = child_ids.iter().collect();
    let slot: BTreeMap<&String, usize> = ids.iter().enumerate().map(|(i, id)| (*id, i)).collect();
    let mut outgoing: Vec<Vec<usize>> = vec![Vec::new(); ids.len()];
    let mut incoming: Vec<Vec<usize>> = vec![Vec::new(); ids.len()];
    let ranked = oriented_rank_links(graph, children, index, options, &links);
    for (a, b) in ranked.as_ref().unwrap_or(&links) {
        let (i, j) = (slot[a], slot[b]);
        outgoing[i].push(j);
        incoming[j].push(i);
    }
    let mut indegree: Vec<usize> = incoming.iter().map(Vec::len).collect();
    let mut remaining: BTreeSet<usize> = (0..ids.len()).collect();
    let mut free: BTreeSet<usize> = (0..ids.len()).filter(|&i| indegree[i] == 0).collect();
    let mut rank_of = vec![0usize; ids.len()];
    let mut kahn_slots: Vec<usize> = Vec::with_capacity(ids.len());
    // Provisional (ADR 0022 M4b): with phases, the phases are taken one after the other. Within the earliest phase that has
    // nodes left, a node is free when no node of that phase still links to it: a link from a later phase is turned.
    let phase_of: Vec<usize> = ids
        .iter()
        .map(|id| phase.get(id.as_str()).copied().unwrap_or(0))
        .collect();
    let phased = !phase.is_empty();
    // Provisional (#773, `layerHints`): a node hinted `first` is taken before every other, one hinted `last` after every other,
    // so that a link against that order is turned and every other link is oriented along it. Not with phases, in a flattened
    // area, or when no child of the area has a hint (then nothing here runs and the ranks are those of before).
    let tier_of: Vec<usize> = ids
        .iter()
        .map(|id| match options.layer_hints.get(id.as_str()) {
            Some(arqlet_model::LayerHint::First) => 0,
            Some(arqlet_model::LayerHint::Last) => 2,
            None => 1,
        })
        .collect();
    let hinted = !phased && !flattened && tier_of.iter().any(|&t| t != 1);
    let mut floor = vec![0usize; ids.len()];
    while let Some(&first) = remaining.first() {
        let next = if hinted {
            let current = remaining.iter().map(|&i| tier_of[i]).min().unwrap_or(0);
            let open = |i: usize| {
                incoming[i]
                    .iter()
                    .all(|&j| !remaining.contains(&j) || tier_of[j] != current)
            };
            remaining
                .iter()
                .copied()
                .filter(|&i| tier_of[i] == current)
                .find(|&i| open(i))
                // A cycle: first a node that a node already taken links to (the cycle is broken where it was entered, as a
                // state machine's is, from its initial node), else the first in id order.
                .or_else(|| {
                    let entered = |i: usize| incoming[i].iter().any(|&j| !remaining.contains(&j));
                    let tier = || remaining.iter().copied().filter(|&i| tier_of[i] == current);
                    tier().find(|&i| entered(i)).or_else(|| tier().next())
                })
                .unwrap_or(first)
        } else if phased {
            let current = remaining.iter().map(|&i| phase_of[i]).min().unwrap_or(0);
            let open = |i: usize| {
                incoming[i]
                    .iter()
                    .all(|&j| !remaining.contains(&j) || phase_of[j] != current)
            };
            remaining
                .iter()
                .copied()
                .filter(|&i| phase_of[i] == current)
                .find(|&i| open(i))
                .or_else(|| remaining.iter().copied().find(|&i| phase_of[i] == current))
                .unwrap_or(first)
        } else {
            free.first().copied().unwrap_or(first)
        };
        if phased {
            // A phase starts in the rank after the last of every earlier phase.
            let start = kahn_slots
                .iter()
                .filter(|&&i| phase_of[i] < phase_of[next])
                .map(|&i| rank_of[i] + 1)
                .max()
                .unwrap_or(0);
            floor[next] = start;
            rank_of[next] = rank_of[next].max(start);
        }
        remaining.remove(&next);
        free.remove(&next);
        kahn_slots.push(next);
        let rank = rank_of[next];
        for &b in &outgoing[next] {
            if remaining.contains(&b) {
                rank_of[b] = rank_of[b].max(rank + 1);
                indegree[b] -= 1;
                if indegree[b] == 0 {
                    free.insert(b);
                }
            }
        }
    }
    // Global layering: the cycles of the flattened containers run across levels, and a link whose target the cycle break
    // took first would stay inside one rank. The order the nodes were taken in is a topological order once every link
    // against it is reversed; the ranks are the longest paths along it, so that no link lies inside a rank. The single pass
    // needs the same: a link inside a rank has no chain, so its edge could not be constructed.
    if flattened || options.single_pass || hinted {
        let mut position = vec![0usize; ids.len()];
        for (p, &i) in kahn_slots.iter().enumerate() {
            position[i] = p;
        }
        // Every link oriented along the order, listed at its later end.
        let mut before: Vec<Vec<usize>> = vec![Vec::new(); ids.len()];
        for (i, targets) in outgoing.iter().enumerate() {
            for &j in targets {
                let (from, to) = if position[i] < position[j] {
                    (i, j)
                } else {
                    (j, i)
                };
                before[to].push(from);
            }
        }
        // The deepest rank of the nodes not hinted `last`: a node hinted `last` stands in it or after it.
        let mut deepest = 0;
        for &id in &kahn_slots {
            rank_of[id] = before[id]
                .iter()
                .map(|&from| rank_of[from] + 1)
                .max()
                .unwrap_or(0);
            if hinted {
                if tier_of[id] == 2 {
                    rank_of[id] = rank_of[id].max(deepest);
                } else {
                    deepest = deepest.max(rank_of[id]);
                }
            }
            if phased {
                let start = kahn_slots
                    .iter()
                    .take_while(|&&i| i != id)
                    .filter(|&&i| phase_of[i] < phase_of[id])
                    .map(|&i| rank_of[i] + 1)
                    .max()
                    .unwrap_or(0);
                rank_of[id] = rank_of[id].max(start).max(floor[id].min(start));
            }
        }
    }
    // The nodes hinted `last` that no other such node follows all stand in the deepest rank.
    if hinted {
        let deepest = rank_of.iter().copied().max().unwrap_or(0);
        let mut followed = vec![false; ids.len()];
        for i in 0..ids.len() {
            followed[i] = tier_of[i] == 2
                && outgoing[i]
                    .iter()
                    .chain(&incoming[i])
                    .any(|&j| tier_of[j] == 2 && rank_of[j] > rank_of[i]);
        }
        for i in 0..ids.len() {
            if tier_of[i] == 2 && !followed[i] {
                rank_of[i] = deepest;
            }
        }
    }
    let mut ranks: BTreeMap<String, usize> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| ((*id).clone(), rank_of[i]))
        .collect();
    let kahn_order: Vec<String> = kahn_slots.iter().map(|&i| ids[i].clone()).collect();
    // Experimental (consistent layered pipeline, option `simplexRanks`): the ranks minimise the summed spans of the links,
    // weighted by their edges (network simplex), for the links oriented as the cycle break took the nodes.
    if options.hierarchical_ordering
        && options.simplex_ranks
        && !flattened
        && !hinted
        && !links.is_empty()
    {
        let position: BTreeMap<&String, usize> = kahn_order
            .iter()
            .enumerate()
            .map(|(i, id)| (id, i))
            .collect();
        let mut weight: BTreeMap<(usize, usize), f64> = BTreeMap::new();
        for &ends in &index.edge_ends {
            let (Some(s), Some(t)) = ends else {
                continue;
            };
            if let (Some(a), Some(b)) = (owner(s), owner(t)) {
                if a == b {
                    continue;
                }
                let (pa, pb) = (position[&children[a].id], position[&children[b].id]);
                let key = if pa < pb { (pa, pb) } else { (pb, pa) };
                *weight.entry(key).or_insert(0.) += 1.;
            }
        }
        let oriented: Vec<(usize, usize, f64)> =
            weight.into_iter().map(|((a, b), w)| (a, b, w)).collect();
        let solved = ranking::network_simplex(kahn_order.len(), &oriented);
        for (i, id) in kahn_order.iter().enumerate() {
            ranks.insert(id.clone(), solved[i]);
        }
    }
    if hinted {
        // The hints decide the ranks: no packing, no grid of isolated children, no pins.
    } else if let Some(pack) = options.pack_components.as_ref().filter(|_| !flattened) {
        pack_ranks(
            &ids,
            &outgoing,
            &incoming,
            isolated_pitch,
            pack.aspect.unwrap_or(1.),
            vertical,
            &mut ranks,
        );
    } else if options.isolated_grid_in(children.first().and_then(|c| c.parent_id.as_deref()))
        && !flattened
    {
        spread_isolated(&ids, &outgoing, &incoming, isolated_pitch, &mut ranks);
    }
    if !flattened && !hinted {
        pinned::rank(&mut ranks, &links, pins);
    }
    (child_position, links, ranks)
}

/// Experimental (`packComponents`): the weakly connected components of the children (a lone child is one) are packed in
/// rank space, so that the layered arrangement stays one: each keeps its own ranks shifted to an offset, components stand
/// across the flow in columns of rank ranges, and the next column begins after the deepest component of the one before,
/// one rank apart. The column height is chosen so that the whole comes out about `aspect` (width over height on the
/// drawing; `vertical` flows turn it), with `pitch` the distance of two neighbours in a rank over that of two ranks.
/// Deeper components come first (then wider, then by their first child). Fewer than two components change nothing.
#[allow(clippy::too_many_arguments)]
fn pack_ranks(
    ids: &[&String],
    outgoing: &[Vec<usize>],
    incoming: &[Vec<usize>],
    pitch: f64,
    aspect: f64,
    vertical: bool,
    ranks: &mut BTreeMap<String, usize>,
) {
    let n = ids.len();
    // Components by union-find over the links.
    let mut root: Vec<usize> = (0..n).collect();
    fn find(root: &mut [usize], mut i: usize) -> usize {
        while root[i] != i {
            root[i] = root[root[i]];
            i = root[i];
        }
        i
    }
    for (a, targets) in outgoing.iter().enumerate() {
        for &b in targets.iter().chain(&incoming[a]) {
            let (ra, rb) = (find(&mut root, a), find(&mut root, b));
            if ra != rb {
                root[ra.max(rb)] = ra.min(rb);
            }
        }
    }
    let mut members: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..n {
        let r = find(&mut root, i);
        members.entry(r).or_default().push(i);
    }
    if members.len() < 2 {
        return;
    }
    // Each component: its first rank, its depth (ranks) and its breadth (most members in one rank).
    let mut parts: Vec<(usize, usize, usize, Vec<usize>)> = members
        .into_values()
        .map(|m| {
            let first = m.iter().map(|&i| ranks[ids[i]]).min().unwrap_or(0);
            let last = m.iter().map(|&i| ranks[ids[i]]).max().unwrap_or(0);
            let mut per_rank: BTreeMap<usize, usize> = BTreeMap::new();
            for &i in &m {
                *per_rank.entry(ranks[ids[i]]).or_default() += 1;
            }
            let breadth = per_rank.values().copied().max().unwrap_or(1);
            (first, last - first + 1, breadth, m)
        })
        .collect();
    parts.stable_sort_by(|a, b| b.1.cmp(&a.1).then(b.2.cmp(&a.2)).then(a.3[0].cmp(&b.3[0])));
    // In units of one neighbour across the flow: a rank is 1 / pitch long; one free unit and one free rank between parts.
    let pitch = if pitch.is_finite() && pitch > 0. {
        pitch
    } else {
        1.
    };
    let aspect = if aspect.is_finite() && aspect > 0. {
        aspect
    } else {
        1.
    };
    let along_over_across = if vertical { 1. / aspect } else { aspect };
    let area: f64 = parts
        .iter()
        .map(|p| ((p.1 + 1) as f64 / pitch) * (p.2 + 1) as f64)
        .sum();
    let broadest = parts.iter().map(|p| p.2).max().unwrap_or(1);
    let column = (area / along_over_across)
        .sqrt()
        .ceil()
        .max(broadest as f64) as usize;
    let (mut offset, mut depth, mut used) = (0usize, 0usize, 0usize);
    for (first, d, breadth, m) in &parts {
        if used > 0 && used + breadth > column {
            offset += depth + 1;
            depth = 0;
            used = 0;
        }
        for &i in m {
            let r = ranks[ids[i]];
            ranks.insert(ids[i].clone(), offset + r - first);
        }
        used += breadth + 1;
        depth = depth.max(*d);
    }
}

/// Experimental (`isolatedGrid`): the children without a link to another child, which all take rank 0, are spread over
/// ranks after those of the connected children, as a grid, in id order and rank by rank (in a left-to-right flow: column
/// by column, each read from the top). Own ranks keep the connected part exactly as it would be alone. For k of them the
/// grid takes about √(k·pitch) ranks, where `pitch` is the distance of two neighbours in a rank over that of two ranks, so
/// that it comes out square, or fewer when the connected part's widest rank leaves room for more rows. Fewer than three
/// stay where they are.
fn spread_isolated(
    ids: &[&String],
    outgoing: &[Vec<usize>],
    incoming: &[Vec<usize>],
    pitch: f64,
    ranks: &mut BTreeMap<String, usize>,
) {
    let isolated: Vec<usize> = (0..ids.len())
        .filter(|&i| outgoing[i].is_empty() && incoming[i].is_empty())
        .collect();
    if isolated.len() < 3 {
        return;
    }
    let used = (0..ids.len())
        .filter(|i| !isolated.contains(i))
        .map(|i| ranks[ids[i]] + 1)
        .max()
        .unwrap_or(0);
    // As many rows as the widest rank of the connected children holds, when that is more than a square needs: the grid
    // then fills the height the connected part takes anyway.
    let mut widest: BTreeMap<usize, usize> = BTreeMap::new();
    for i in (0..ids.len()).filter(|i| !isolated.contains(i)) {
        *widest.entry(ranks[ids[i]]).or_default() += 1;
    }
    let widest = widest.values().copied().max().unwrap_or(0);
    let square = (isolated.len() as f64 * pitch).sqrt().round().max(1.) as usize;
    let rows = isolated
        .len()
        .div_ceil(square.min(isolated.len()))
        .max(widest)
        .min(isolated.len());
    for (k, &i) in isolated.iter().enumerate() {
        ranks.insert(ids[i].clone(), used + k / rows);
    }
}

/// What `place_enter` found: the size of an area that needs no children placed, or the children to place first.
enum PlaceStep<'a> {
    Done((f64, f64)),
    Descend(Vec<&'a Node>, global::Flattening),
}

/// An area whose children are being placed: `place` keeps these on a stack of its own.
struct PlaceFrame<'a> {
    parent: Option<&'a str>,
    children: Vec<&'a Node>,
    flattening: global::Flattening,
    next: usize,
    sizes: BTreeMap<String, (f64, f64)>,
}

/// Places the area of `parent` and, first, every container below it; the sizes of the children are placed in order, each
/// complete before the next, as the recursion did. The recursion is an explicit stack, so a chain of nested containers of any
/// depth does not overflow the thread's stack (#806).
#[allow(clippy::too_many_arguments)]
fn place<'a>(
    parent: Option<&'a str>,
    graph: &Graph,
    index: &GraphIndex<'a>,
    boxes: &mut BTreeMap<String, Rect>,
    full: bool,
    dirty: &BTreeSet<String>,
    changed: &mut Vec<String>,
    orientations: &mut BTreeMap<String, Orientation>,
    optimize: usize,
    options: &LayoutOptions,
    minimum: &BTreeMap<String, (f64, f64)>,
    gaps: &BTreeMap<(String, String), f64>,
    counters: &mut SearchCounters,
    plans: &mut layered_plan::LayeredPlans,
    ordering: &mut placement_order::Memo,
    capacity_seeds: &mut Vec<CapacitySeed>,
) -> (f64, f64) {
    let mut stack: Vec<PlaceFrame<'a>> = Vec::new();
    let mut enter = Some(parent);
    let mut returned: Option<(f64, f64)> = None;
    loop {
        if let Some(area) = enter.take() {
            match place_enter(
                area,
                graph,
                index,
                boxes,
                full,
                dirty,
                changed,
                options,
                minimum,
                counters,
                capacity_seeds,
            ) {
                PlaceStep::Done(size) => returned = Some(size),
                PlaceStep::Descend(children, flattening) => stack.push(PlaceFrame {
                    parent: area,
                    children,
                    flattening,
                    next: 0,
                    sizes: BTreeMap::new(),
                }),
            }
        }
        if let Some(size) = returned.take() {
            let Some(top) = stack.last_mut() else {
                return size;
            };
            let child: &'a Node = top.children[top.next];
            top.sizes.insert(child.id.clone(), size);
            top.next += 1;
        }
        let Some(top) = stack.last() else {
            unreachable!("a frame is on the stack until the root area is placed");
        };
        if let Some(&child) = top.children.get(top.next) {
            enter = Some(Some(child.id.as_str()));
        } else {
            let frame = stack.pop().expect("a frame is on the stack");
            returned = Some(place_after(
                frame.parent,
                graph,
                index,
                boxes,
                full,
                dirty,
                changed,
                orientations,
                optimize,
                options,
                minimum,
                gaps,
                counters,
                plans,
                ordering,
                capacity_seeds,
                frame.children,
                frame.flattening,
                frame.sizes,
            ));
        }
    }
}

/// The first half of `place` for one area (`parent`): the early answers (a leaf's size, an area that keeps its boxes), or the
/// children to place first (`Descend`, with the flattening that chose its units). `place` drives it with its own stack, so the
/// depth of the containment does not use the thread's stack (#806).
#[allow(clippy::too_many_arguments)]
fn place_enter<'a>(
    parent: Option<&str>,
    graph: &Graph,
    index: &GraphIndex<'a>,
    boxes: &BTreeMap<String, Rect>,
    full: bool,
    dirty: &BTreeSet<String>,
    changed: &mut Vec<String>,
    options: &LayoutOptions,
    minimum: &BTreeMap<String, (f64, f64)>,
    counters: &mut SearchCounters,
    capacity_seeds: &mut Vec<CapacitySeed>,
) -> PlaceStep<'a> {
    if parent.is_none() {
        counters.placement_passes += 1;
        let reason = counters
            .next_placement_pass_reason
            .take()
            .unwrap_or_else(|| "unclassified".into());
        *counters.placement_pass_reasons.entry(reason).or_default() += 1;
        capacity_seeds.clear();
    }
    if let Some(p) = parent {
        if !full && !dirty.contains(p) {
            if let Some(r) = boxes.get(p) {
                return PlaceStep::Done((r.width, r.height));
            }
        }
    }
    let children: Vec<&Node> = index
        .children_of(parent)
        .iter()
        .map(|&i| index.nodes[i])
        .collect();
    // Experimental (global layering, iteration 3): the containers of the same flow axis inside this area, down to the leaves,
    // take part with their children in this area's ranks, each as one contiguous block; the leaves (and the containers of
    // another axis or rule) are the units of the arrangement instead of the children.
    let flattening = global::Flattening::of(parent, graph, index, options, &children);
    let children: Vec<&Node> = if flattening.is_empty() {
        children
    } else {
        flattening.units(index, children)
    };
    if children.is_empty() {
        let rows_in_use = options.rows_in_use();
        let rows = parent
            .and_then(|p| rows_in_use.get(p))
            .filter(|r| !r.is_empty());
        // The outline of the node decides the box it occupies: a square or a circle is as large on both axes.
        let shape = parent
            .and_then(|p| index.node(p))
            .map(|n| n.shape)
            .unwrap_or_default();
        let (mut width, mut height) =
            match (rows, parent, options.node_sizes.get(parent.unwrap_or(""))) {
                (Some(rows), _, _) => {
                    let width = rows.iter().map(|r| r.width).fold(0., f64::max)
                        + 2. * arqlet_model::ROW_PADDING;
                    let height = rows.iter().map(|r| r.height).sum::<f64>()
                        + arqlet_model::ROW_GAP * (rows.len() - 1) as f64
                        + 2. * arqlet_model::ROW_PADDING;
                    (width, height)
                }
                (None, Some(_), Some(size)) => (size.width, size.height),
                // Without a measured size a circle takes a modest diameter: fitting the rectangle default (180 x 54) to a
                // circle would make it 180 wide. The consumer's measurement replaces it with the size of the drawn label.
                _ if shape == arqlet_model::NodeShape::Circle => {
                    // The label is drawn at 13 px, about 7.5 units a character (the viewer shows 23 at most): the diameter
                    // is the diagonal of the label's box, so the text lies in the disc.
                    let letters = parent
                        .and_then(|p| index.node(p))
                        .map_or(0, |n| n.label.chars().count().min(23))
                        as f64;
                    let diameter =
                        DEFAULT_CIRCLE_DIAMETER.max((7.5 * letters + 16.).p_hypot(22.).ceil());
                    (diameter, diameter)
                }
                _ => (180., 54.),
            };
        if let Some((min_width, min_height)) = parent.and_then(|p| minimum.get(p)) {
            width = width.max(*min_width);
            height = height.max(*min_height);
        }
        // Provisional (#772): the box holds the host's text block under the title.
        if let Some(text) = parent.and_then(|p| options.node_text.get(p)) {
            width = width.max(text.width + 2. * arqlet_model::NODE_TEXT_PAD);
            height = height.max(
                arqlet_model::node_text_top(parent.and_then(|p| rows_in_use.get(p)))
                    + text.height
                    + arqlet_model::NODE_TEXT_PAD,
            );
        }
        // Provisional (#967): a block turned by 90 or 270 is as wide as it is tall otherwise; a size the host measured
        // (`nodeSizes`) is the scene's and stays.
        if let Some(p) = parent {
            if options.node_orientation.get(p).is_some_and(|o| o.swaps())
                && !options.node_sizes.contains_key(p)
            {
                std::mem::swap(&mut width, &mut height);
            }
        }
        // Provisional (#1138): a node with a name outside its box is placed with its footprint, the box and the name, so that
        // the ranks and the neighbours leave the name free like the box. The ports and the scene take the box back out of it.
        if let Some(p) = parent.filter(|p| options.node_names.contains_key(*p)) {
            if let Some(grown) = arqlet_model::NameLayout::of(options)
                .and_then(|names| names.grow(p, (width, height)))
            {
                (width, height) = grown;
            }
        }
        // A collapsed container takes the size estimated from its content (global layering, iteration 1).
        if let Some(size) = parent.and_then(|p| options.collapsed_sizes.get(p)) {
            width = width.max(size.width);
            height = height.max(size.height);
        }
        (width, height) = shape.fit(width, height);
        let grid = options.placement_grid;
        return PlaceStep::Done((snap(width, grid), snap(height, grid)));
    }
    changed.push(parent.unwrap_or("<root>").into());
    PlaceStep::Descend(children, flattening)
}

/// The second half of `place` for one area: the arrangement of its children, whose sizes (`sizes`) are placed.
#[allow(clippy::too_many_arguments)]
fn place_after(
    parent: Option<&str>,
    graph: &Graph,
    index: &GraphIndex<'_>,
    boxes: &mut BTreeMap<String, Rect>,
    full: bool,
    dirty: &BTreeSet<String>,
    changed: &mut Vec<String>,
    orientations: &mut BTreeMap<String, Orientation>,
    optimize: usize,
    options: &LayoutOptions,
    minimum: &BTreeMap<String, (f64, f64)>,
    gaps: &BTreeMap<(String, String), f64>,
    counters: &mut SearchCounters,
    plans: &mut layered_plan::LayeredPlans,
    ordering: &mut placement_order::Memo,
    capacity_seeds: &mut Vec<CapacitySeed>,
    children: Vec<&Node>,
    flattening: global::Flattening,
    mut sizes: BTreeMap<String, (f64, f64)>,
) -> (f64, f64) {
    // A view within a node budget continues its earlier drawing (an expanded container, global layering plan step 2): an
    // area whose children all have their earlier boxes keeps their places, and a child that grew pushes the children right
    // of it and below it on by its growth, instead of arranging the area again.
    if (options.visible_node_budget > 0 || options.continue_toggle)
        && !full
        && flattening.is_empty()
        && children.iter().all(|c| boxes.contains_key(&c.id))
    {
        return push_grown(
            parent,
            &children,
            &sizes,
            boxes,
            plans,
            &NewChildren {
                close_up: options.continue_toggle,
                ..NewChildren::default()
            },
        );
    }
    // Provisional (`incrementalPatch`, #257): an area that keeps some children (and may get new ones) keeps the places of the
    // old, lets the grown ones push their neighbours, and puts the new next to the siblings they link to. A new container
    // (a new child with children of its own) and an area of constraints that fix the places (pins, rows, a flattened
    // area) are laid out as at an import.
    if options.continue_patch
        && !full
        && flattening.is_empty()
        && !children.is_empty()
        && children.iter().any(|c| boxes.contains_key(&c.id))
        && children
            .iter()
            .all(|c| boxes.contains_key(&c.id) || index.children_of(Some(&c.id)).is_empty())
        && children.iter().all(|c| !options.pins.contains_key(&c.id))
        && options.order_hints.is_empty()
        && options.layer_hints.is_empty()
    {
        let area = parent.and_then(|p| index.index_of(p));
        let new: BTreeSet<&str> = children
            .iter()
            .filter(|c| !boxes.contains_key(&c.id))
            .map(|c| c.id.as_str())
            .collect();
        let lift = |mut at: usize| -> Option<&str> {
            while index.parents[at] != area {
                at = index.parents[at]?;
            }
            Some(index.nodes[at].id.as_str())
        };
        let mut anchors: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (a, b) in index
            .edge_ends
            .iter()
            .filter_map(|(a, b)| Some(((*a)?, (*b)?)))
        {
            if let (Some(x), Some(y)) = (lift(a), lift(b)) {
                if x == y {
                    continue;
                }
                for (n, other) in [(x, y), (y, x)] {
                    if new.contains(n) && !new.contains(other) {
                        let list = anchors.entry(n.to_string()).or_default();
                        if !list.iter().any(|o| o == other) {
                            list.push(other.to_string());
                        }
                    }
                }
            }
        }
        let fresh = NewChildren {
            anchors,
            gap: options
                .organic_gap
                .unwrap_or(24.)
                .max(routing_margin(options)),
            close_up: false,
        };
        return push_grown(parent, &children, &sizes, boxes, plans, &fresh);
    }
    let layered = matches!(
        direction_for(graph, parent),
        Mode::Orientation(_) | Mode::Chooser(_)
    );
    let reversals = ordering.reversals.clone();
    let pins = ordering.pins.clone();
    let mut structural_input = placement_structure::Input::shared(
        parent,
        &children,
        graph,
        index,
        options,
        plans,
        &reversals,
        &mut ordering.structure.sets,
    );
    // Experimental (`isolatedGrid`): how far apart two ranks stand against two neighbours in a rank, from the children's
    // mean size and the spacings, so that the grid of unconnected children comes out about square.
    let isolated_pitch = if (options.isolated_grid_in(parent) || options.pack_components.is_some())
        && layered
        && !children.is_empty()
    {
        let vertical = matches!(direction_for(graph, parent), Mode::Orientation(o) if o.vertical());
        let (w, h) = children
            .iter()
            .filter_map(|n| sizes.get(&n.id))
            .fold((0., 0.), |(w, h), s: &(f64, f64)| (w + s.0, h + s.1));
        let (w, h) = (w / children.len() as f64, h / children.len() as f64);
        let (along, across) = if vertical { (h, w) } else { (w, h) };
        let along = along + options.layer_spacing.unwrap_or(64.) + options.hub_ref_room;
        let across = across + options.node_spacing.unwrap_or(24.);
        if along > 0. && across > 0. {
            across / along
        } else {
            1.
        }
    } else {
        1.
    };
    structural_input.isolated_pitch = isolated_pitch.to_bits();
    let build_structure = || {
        let mut virtual_sizes = BTreeMap::new();
        let (child_position, links, mut ranks) = area_ranks(
            graph,
            &children,
            index,
            options,
            !flattening.is_empty(),
            isolated_pitch,
            matches!(direction_for(graph, parent), Mode::Orientation(o) if o.vertical()),
            &pins,
            &if parent.is_none() && flattening.is_empty() {
                crate::lanes::phases(graph, options)
            } else {
                BTreeMap::new()
            },
        );
        let owner = |id: usize| owner_among(&child_position, index, id);
        let mut levels: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        for n in &children {
            levels.entry(ranks[&n.id]).or_default().push(n.id.clone());
        }
        // Experimental (plan section 4a, `layeredConstruction`): long-edge dummies. A link that skips ranks gets a dummy in every
        // rank it passes, as wide as the tracks of its edges. The dummies take part in the order (the link is replaced by the
        // chain through them) and take a place in their rank, so the passage is reserved; they are removed from the result, and the
        // place they held stays free. Without the option the order uses the links as they are.
        let mut order_links = links.clone();
        // Experimental: the dummies of every link in flow direction, and the links the cycle break reversed (the area's plan).
        let mut chains: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
        let mut reversed_links: BTreeSet<(String, String)> = BTreeSet::new();
        let mut borders: BTreeMap<String, String> = BTreeMap::new();
        let mut sides: BTreeMap<String, String> = BTreeMap::new();
        // The edges of every link (as `multiplicity` counts them), for the tracks of the channels.
        let mut link_edges: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
        if options.layered_construction && layered {
            let mut multiplicity: BTreeMap<(String, String), usize> = BTreeMap::new();
            for edge_index in index.edges_touching(parent) {
                let edge = &graph.edges[edge_index];
                let (Some(s), Some(t)) = index.edge_ends[edge_index] else {
                    continue;
                };
                if let (Some(a), Some(b)) = (owner(s), owner(t)) {
                    if a != b {
                        *multiplicity
                            .entry((children[a].id.clone(), children[b].id.clone()))
                            .or_insert(0) += 1;
                        link_edges
                            .entry((children[a].id.clone(), children[b].id.clone()))
                            .or_default()
                            .push(edge.id.clone());
                    }
                }
            }
            // A backward link takes part reversed, as in the layered method's cycle break: its dummies and its place in the order
            // are those of the forward link from its target to its source.
            let backward: Vec<(String, String)> = links
                .iter()
                .filter(|(a, b)| ranks[b] < ranks[a])
                .cloned()
                .collect();
            for (a, b) in &backward {
                reversed_links.insert((a.clone(), b.clone()));
                order_links.remove(&(a.clone(), b.clone()));
                order_links.insert((b.clone(), a.clone()));
                let m = multiplicity.remove(&(a.clone(), b.clone())).unwrap_or(0);
                *multiplicity.entry((b.clone(), a.clone())).or_insert(0) += m;
                let moved = link_edges
                    .remove(&(a.clone(), b.clone()))
                    .unwrap_or_default();
                link_edges
                    .entry((b.clone(), a.clone()))
                    .or_default()
                    .extend(moved);
            }
            // Border nodes (step 6): in a container whose flow runs along the same axis as its parent's, an edge between a child
            // and the outside gets a virtual node in an extra rank at the border it leaves (after the last rank) or enters (before
            // the first). Its link to the child takes part in the order and the placement like any other, so the container's
            // border order follows its inside.
            let same_axis_container = parent.is_some_and(|p| {
                let outer = index.node(p).and_then(|n| n.parent_id.as_deref());
                match (direction_for(graph, parent), direction_for(graph, outer)) {
                    (Mode::Orientation(inner), Mode::Orientation(outer)) => {
                        inner.vertical() == outer.vertical()
                            && !inner.reversed()
                            && !outer.reversed()
                    }
                    _ => false,
                }
            });
            // Side nodes (single pass, ADR 0017): in a container whose flow runs across its parent's, an edge between a child
            // and the outside leaves or enters on a side the parent's flow uses, through a virtual node in the rank after or
            // before its child, last or first across the flow. Only under single pass, so the other pipelines are unchanged.
            let cross_axis_container = options.single_pass
                && parent.is_some_and(|p| {
                    let outer = index.node(p).and_then(|n| n.parent_id.as_deref());
                    match (direction_for(graph, parent), direction_for(graph, outer)) {
                        (Mode::Orientation(inner), Mode::Orientation(outer)) => {
                            inner.vertical() != outer.vertical()
                                && !inner.reversed()
                                && !outer.reversed()
                        }
                        _ => false,
                    }
                });
            // Experimental (`regionChildPorts`, ADR 0020 S1-3): a container with a fixed flow inside an organic or radial area
            // gets border nodes as in a parent of the same axis, so that its edges to the outside leave it in its own flow;
            // the area draws them straight from there (`region_ports::child_legs`).
            let region_child_container = options.region_child_ports && parent.is_some_and(|p| {
                let outer = index.node(p).and_then(|n| n.parent_id.as_deref());
                matches!(
                    (direction_for(graph, parent), direction_for(graph, outer)),
                    (Mode::Orientation(inner), Mode::Organic | Mode::Radial) if !inner.reversed()
                )
            });
            if same_axis_container || cross_axis_container || region_child_container {
                let mut leaving: Vec<(String, Option<String>)> = Vec::new();
                let mut entering: Vec<(String, Option<String>)> = Vec::new();
                for edge_index in index.edges_touching(parent) {
                    let edge = &graph.edges[edge_index];
                    let ends = index.edge_ends[edge_index];
                    let (Some(target), (Some(s), Some(t))) = (edge.target.as_deref(), ends) else {
                        continue;
                    };
                    // Experimental (consistent layered pipeline): an edge that runs against the flow where its ends meet is drawn
                    // as a forward edge from its target to its source, so it enters a container that holds its source and leaves
                    // one that holds its target.
                    // Only an edge that crosses the area's border needs it (the lookup walks the areas above).
                    let (from, to) = (owner(s), owner(t));
                    let crosses = match (from, to) {
                        (Some(_), None) | (None, Some(_)) => true,
                        (None, None) => {
                            options.hierarchical_ordering
                                && edge.source != target
                                && (parent == Some(edge.source.as_str()) || parent == Some(target))
                        }
                        _ => false,
                    };
                    if !crosses {
                        continue;
                    }
                    let backward = options.hierarchical_ordering
                        && reversed_above(index, plans, &reversals, &edge.source, target);
                    // A container in an organic or radial area: the border node stands on the side of the flow that faces
                    // the edge's other end in the area's abstract placement (`region_child_sides`).
                    if region_child_container {
                        let key = format!("{}\u{1}{}", parent.unwrap_or_default(), edge.id);
                        let child = match (from, to) {
                            (Some(a), None) => Some(a),
                            (None, Some(b)) => Some(b),
                            _ => None,
                        };
                        if let (Some(c), Some(&at_end)) =
                            (child, options.region_child_sides.get(&key))
                        {
                            let entry = (edge.id.clone(), Some(children[c].id.clone()));
                            if at_end {
                                leaving.push(entry);
                            } else {
                                entering.push(entry);
                            }
                            continue;
                        }
                    }
                    match (from, to) {
                        (Some(a), None) if backward => {
                            entering.push((edge.id.clone(), Some(children[a].id.clone())))
                        }
                        (None, Some(b)) if backward => {
                            leaving.push((edge.id.clone(), Some(children[b].id.clone())))
                        }
                        (Some(a), None) => {
                            leaving.push((edge.id.clone(), Some(children[a].id.clone())))
                        }
                        (None, Some(b)) => {
                            entering.push((edge.id.clone(), Some(children[b].id.clone())))
                        }
                        // Experimental (consistent layered pipeline): an edge of the container itself to the outside has a
                        // border node too, without a link inside; its port takes the node's lane, among the others.
                        (None, None) if options.hierarchical_ordering && edge.source != target => {
                            let (out, into) = if backward {
                                (&mut entering, &mut leaving)
                            } else {
                                (&mut leaving, &mut entering)
                            };
                            if parent == Some(edge.source.as_str()) {
                                out.push((edge.id.clone(), None));
                            } else if parent == Some(target) {
                                into.push((edge.id.clone(), None));
                            }
                        }
                        _ => {}
                    }
                }
                let side = snap(options.track_spacing, options.placement_grid);
                // ADR 0017, amendment A3: an edge that leaves this area of the other axis than its parent, and its parent too,
                // into an area of this area's axis crosses the parent beside this area when this area stands outermost on that
                // side of its rank there (in the parent's plan of the earlier pass). It then leaves this area by a border node
                // in its own flow, as across a border of the same axis, and the parent's side node stands beside this area.
                let through: BTreeSet<String> = if cross_axis_container {
                    through_edges(
                        graph,
                        index,
                        plans,
                        parent.expect("a container"),
                        (&entering, &leaving),
                    )
                } else {
                    BTreeSet::new()
                };
                let (border_entering, entering): (Vec<_>, Vec<_>) = entering
                    .into_iter()
                    .partition(|(e, _)| !cross_axis_container || through.contains(e));
                let (border_leaving, leaving): (Vec<_>, Vec<_>) = leaving
                    .into_iter()
                    .partition(|(e, _)| !cross_axis_container || through.contains(e));
                if cross_axis_container {
                    // A side node per edge with a child inside; an edge of the container itself stays without one.
                    let entering: Vec<(&String, &String)> = entering
                        .iter()
                        .filter_map(|(e, c)| Some((e, c.as_ref()?)))
                        .collect();
                    let leaving: Vec<(&String, &String)> = leaving
                        .iter()
                        .filter_map(|(e, c)| Some((e, c.as_ref()?)))
                        .collect();
                    // Provisional (`sideNodesByPeers`, #1099): the side nodes stand in the first rank of the area (the last one
                    // for leaving edges), not in the rank of their leaf; the inner leg becomes a long edge.
                    let by_peers = options.side_nodes_by_peers;
                    let first_rank = |ranks: &BTreeMap<_, usize>| ranks.values().any(|r| *r == 0);
                    if entering.iter().any(|(_, child)| ranks[*child] == 0)
                        || (by_peers && !entering.is_empty() && first_rank(&ranks))
                    {
                        for r in ranks.values_mut() {
                            *r += 1;
                        }
                        levels = levels.into_iter().map(|(r, ids)| (r + 1, ids)).collect();
                    }
                    let last_rank = ranks.values().copied().max().unwrap_or(0);
                    for (edge, child) in entering {
                        let node = format!("{SIDE_IN_PREFIX}{edge}");
                        let rank = if by_peers { 0 } else { ranks[child] - 1 };
                        levels.entry(rank).or_default().insert(0, node.clone());
                        ranks.insert(node.clone(), rank);
                        virtual_sizes.insert(node.clone(), (side, side));
                        order_links.insert((node.clone(), child.clone()));
                        multiplicity.insert((node.clone(), child.clone()), 1);
                        link_edges.insert((node.clone(), child.clone()), vec![edge.clone()]);
                        sides.insert(edge.clone(), node);
                    }
                    for (edge, child) in leaving {
                        let node = format!("{SIDE_OUT_PREFIX}{edge}");
                        let rank = if by_peers {
                            last_rank + 1
                        } else {
                            ranks[child] + 1
                        };
                        levels.entry(rank).or_default().push(node.clone());
                        ranks.insert(node.clone(), rank);
                        virtual_sizes.insert(node.clone(), (side, side));
                        order_links.insert((child.clone(), node.clone()));
                        multiplicity.insert((child.clone(), node.clone()), 1);
                        link_edges.insert((child.clone(), node.clone()), vec![edge.clone()]);
                        sides.insert(edge.clone(), node);
                    }
                    // The side nodes of one rank share their place along the flow; each is as long along it as their ports
                    // need (`prepare_leg` staggers them a track apart), so the ports stay within the rank.
                    let along_y = matches!(direction_for(graph, parent), Mode::Orientation(o) if o.vertical());
                    for ids in levels.values() {
                        for kind in [SIDE_IN_PREFIX, SIDE_OUT_PREFIX] {
                            let group: Vec<&String> =
                                ids.iter().filter(|id| id.starts_with(kind)).collect();
                            let length = side * group.len() as f64;
                            for id in group {
                                virtual_sizes.insert(
                                    id.clone(),
                                    if along_y {
                                        (side, length)
                                    } else {
                                        (length, side)
                                    },
                                );
                            }
                        }
                    }
                }
                if !border_entering.is_empty() || !border_leaving.is_empty() {
                    let (entering, leaving) = (border_entering, border_leaving);
                    // Experimental (`sharedBorderRanks`): a first or last rank of side nodes only takes the border nodes too.
                    let only = |rank: Option<&Vec<String>>, prefix: &str| {
                        options.shared_border_ranks
                            && rank.is_some_and(|ids| {
                                !ids.is_empty() && ids.iter().all(|id| id.starts_with(prefix))
                            })
                    };
                    let share_first = only(levels.get(&0), SIDE_IN_PREFIX);
                    let top = levels.keys().copied().max().unwrap_or(0);
                    let share_last = only(levels.get(&top), SIDE_OUT_PREFIX);
                    if !entering.is_empty() && !share_first {
                        // The entering border takes rank 0; every other rank moves one on.
                        for r in ranks.values_mut() {
                            *r += 1;
                        }
                        levels = levels.into_iter().map(|(r, ids)| (r + 1, ids)).collect();
                    }
                    let last = if share_last {
                        levels.keys().copied().max().unwrap_or(0)
                    } else {
                        levels.keys().copied().max().unwrap_or(0) + 1
                    };
                    for (edge, child) in &entering {
                        let node = format!("{BORDER_PREFIX}{edge}");
                        levels.entry(0).or_default().push(node.clone());
                        ranks.insert(node.clone(), 0);
                        virtual_sizes.insert(node.clone(), (side, side));
                        if let Some(child) = child {
                            order_links.insert((node.clone(), child.clone()));
                            multiplicity.insert((node.clone(), child.clone()), 1);
                            link_edges.insert((node.clone(), child.clone()), vec![edge.clone()]);
                        }
                        borders.insert(edge.clone(), node);
                    }
                    for (edge, child) in &leaving {
                        let node = format!("{BORDER_PREFIX}{edge}");
                        levels.entry(last).or_default().push(node.clone());
                        ranks.insert(node.clone(), last);
                        virtual_sizes.insert(node.clone(), (side, side));
                        if let Some(child) = child {
                            order_links.insert((child.clone(), node.clone()));
                            multiplicity.insert((child.clone(), node.clone()), 1);
                            link_edges.insert((child.clone(), node.clone()), vec![edge.clone()]);
                        }
                        borders.insert(edge.clone(), node);
                    }
                }
            }
            let normalized: BTreeSet<(String, String)> = order_links.clone();
            for (a, b) in &normalized {
                let (ra, rb) = (ranks[a], ranks[b]);
                if rb == ra + 1 {
                    chains.insert((a.clone(), b.clone()), Vec::new());
                }
                if rb <= ra + 1 {
                    continue;
                }
                let tracks = multiplicity
                    .get(&(a.clone(), b.clone()))
                    .copied()
                    .unwrap_or(1)
                    .max(1);
                let side = snap(
                    tracks as f64 * options.track_spacing,
                    options.placement_grid,
                );
                order_links.remove(&(a.clone(), b.clone()));
                let mut previous = a.clone();
                let mut chain = Vec::new();
                for rank in ra + 1..rb {
                    let dummy = format!("{DUMMY_PREFIX}{a}->{b}@{rank}");
                    levels.entry(rank).or_default().push(dummy.clone());
                    ranks.insert(dummy.clone(), rank);
                    virtual_sizes.insert(dummy.clone(), (side, side));
                    order_links.insert((previous, dummy.clone()));
                    chain.push(dummy.clone());
                    previous = dummy;
                }
                order_links.insert((previous, b.clone()));
                chains.insert((a.clone(), b.clone()), chain);
            }
        }
        // Component packing (opt-in): each weakly connected component of the children is ordered on its own, and the
        // components occupy consecutive blocks of every level, so they do not interleave along the cross axis. With the
        // option off every component index is 0, and the orderings below are unchanged.
        let component_of: BTreeMap<String, usize> =
            if options.component_packing || (options.pack_components.is_some() && layered) {
                let index: BTreeMap<&str, usize> = children
                    .iter()
                    .enumerate()
                    .map(|(i, n)| (n.id.as_str(), i))
                    .collect();
                let pairs: Vec<(usize, usize)> = links
                    .iter()
                    .map(|(a, b)| (index[a.as_str()], index[b.as_str()]))
                    .collect();
                let mut map = BTreeMap::new();
                for (c, members) in structure::analyse(children.len(), &pairs)
                    .components
                    .iter()
                    .enumerate()
                {
                    for &i in members {
                        map.insert(children[i].id.clone(), c);
                    }
                }
                map
            } else {
                BTreeMap::new()
            };
        // Experimental (`isolatedGrid`): the unconnected children form one block after the connected ones in every level,
        // so the grid stands beside the connected part instead of among it, where it would push its edges into detours.
        let mut component_of = component_of;
        if options.isolated_grid_in(parent) && flattening.is_empty() {
            let linked: BTreeSet<&String> = links.iter().flat_map(|(a, b)| [a, b]).collect();
            for child in &children {
                if !linked.contains(&child.id) {
                    component_of.insert(child.id.clone(), usize::MAX);
                }
            }
        }
        // Provisional (ADR 0022 M4a): the lanes of the top level are blocks of every rank, dummies included.
        let area_lanes = (layered && flattening.is_empty())
            .then(|| crate::lanes::of_area(graph, options, parent))
            .flatten();
        let in_lanes = area_lanes.is_some();
        if let Some(lanes) = area_lanes {
            component_of = lanes;
            crate::lanes::extend(&mut component_of, &chains);
        }
        if options.component_packing
            || options.isolated_grid_in(parent)
            || (options.pack_components.is_some() && layered)
            || in_lanes
        {
            for ids in levels.values_mut() {
                ids.stable_sort_by_key(|id| component_of.get(id).copied().unwrap_or(0));
            }
        }
        // Shared ids from here on: the plan is kept by the memo and copied for every pass, and each node, dummy and link
        // end appears in several of its parts.
        let mut interner = id::Interner::default();
        placement_structure::Plan {
            links: interner.pairs(links),
            levels: interner.levels(levels),
            order_links: interner.pairs(order_links),
            chains: interner.chains(chains),
            reversed_links: interner.pairs(reversed_links),
            borders,
            sides,
            link_edges: interner.chains(link_edges),
            virtual_sizes,
            components: component_of,
        }
    };
    let (structure, structure_reused) = if flattening.is_empty() {
        ordering.structure.plan(
            parent.unwrap_or("<root>"),
            structural_input.clone(),
            build_structure,
        )
    } else {
        (build_structure(), false)
    };
    counters.structural_plans += usize::from(!structure_reused);
    counters.reused_structural_plans += usize::from(structure_reused);
    let placement_structure::Plan {
        links,
        mut levels,
        mut order_links,
        mut chains,
        reversed_links,
        borders,
        sides,
        mut link_edges,
        virtual_sizes,
        components: component_of,
    } = structure;
    sizes.extend(virtual_sizes);
    // Current leaf sizes, not structural-cache values, determine port capacity.
    if options.layered_construction && layered && options.hierarchical_ordering {
        if let Mode::Orientation(o) = direction_for(graph, parent) {
            let spacing = options.min_port_spacing.max(options.track_spacing);
            let mut ports: BTreeMap<(&str, bool), usize> = BTreeMap::new();
            for ((a, b), edges) in &link_edges {
                *ports.entry((a.as_str(), true)).or_default() += edges.len();
                *ports.entry((b.as_str(), false)).or_default() += edges.len();
            }
            for child in &children {
                if !index.children_of(Some(child.id.as_str())).is_empty() {
                    continue;
                }
                let n = ports
                    .get(&(child.id.as_str(), true))
                    .copied()
                    .unwrap_or(0)
                    .max(ports.get(&(child.id.as_str(), false)).copied().unwrap_or(0));
                let need = snap((n + 1) as f64 * spacing, options.placement_grid);
                if let Some(size) = sizes.get_mut(&child.id) {
                    let across = if o.vertical() {
                        &mut size.0
                    } else {
                        &mut size.1
                    };
                    if *across < need {
                        *across = need;
                    }
                }
            }
        }
    }
    let port_offsets: std::cell::RefCell<BTreeMap<(String, bool), f64>> = Default::default();
    let border_orders: std::cell::RefCell<BTreeMap<usize, Vec<id::Id>>> = Default::default();
    let lane_offsets: std::cell::RefCell<BTreeMap<(id::Id, id::Id), f64>> = Default::default();
    let region_capacity_seeds: std::cell::RefCell<Vec<_>> = Default::default();
    if flattening.is_empty() {
        let reused = ordering.order(
            parent.unwrap_or("<root>"),
            &mut levels,
            &order_links,
            &component_of,
            optimize,
            options.layered_construction && layered,
            plans.get(parent.unwrap_or("<root>")),
            &options.order_hints,
        );
        if options.order_by_fixed_ports && !graph.ports.is_empty() {
            if let Mode::Orientation(flow) = direction_for(graph, parent) {
                let fixed =
                    placement_order::fixed_ends(graph, options, flow, &order_links, &link_edges);
                placement_order::order_by_fixed_ports(
                    &mut levels,
                    &order_links,
                    &component_of,
                    &fixed,
                );
            }
        }
        if options.order_by_fixed_ports && !borders.is_empty() {
            // Provisional (#1192): the border nodes of the edges that end at this container itself link to nothing inside, so
            // their order is the ids'; they take the order of the container's declared ports instead.
            if let Some(own) = parent {
                let declared = placement_order::declared_offsets(graph, options);
                let offset_of: BTreeMap<id::Id, f64> = borders
                    .iter()
                    .filter_map(|(edge, border)| {
                        let e = graph.edges.iter().find(|e| &e.id == edge)?;
                        let at_source = e.source == own;
                        if !at_source && e.target.as_deref() != Some(own) {
                            return None;
                        }
                        let o = declared.get(&(edge.clone(), at_source))?;
                        Some((id::Id::from(border.as_str()), *o))
                    })
                    .collect();
                placement_order::order_borders_by_offset(&mut levels, &offset_of);
            }
        }
        if !options.given_order.is_empty() {
            placement_order::follow_given(&mut levels, &options.given_order);
        }
        counters.reused_orderings += usize::from(reused);
        counters.ordering_passes += usize::from(!reused);
        // Side nodes stand on their side of the area: the entering ones first across the flow, the leaving ones last. Within
        // each block they follow their own child's place in its rank, so that no two legs inside the area cross and the ports
        // keep the children's order along the border: `prepare_leg` staggers the first of a block deepest, and the leg of the
        // child first across the flow reaches the deepest port. A leaving leg then crosses another only where their children
        // and their far ends are in opposite orders, which no order of the ports avoids.
        if !sides.is_empty() {
            // The place across the parent's flow, in the parent's plan of the earlier pass, of the element an edge meets
            // outside this area: the next one on its chain there. Without that plan every edge has the same place.
            let area_name = parent.unwrap_or("<root>");
            let outer_area: &str = parent
                .and_then(|p| index.index_of(p))
                .and_then(|i| index.parents[i])
                .map_or("<root>", |i| index.nodes[i].id.as_str());
            let node_edge: BTreeMap<&str, &String> =
                sides.iter().map(|(e, n)| (n.as_str(), e)).collect();
            let outer_plan = (area_name != "<root>")
                .then(|| plans.get(outer_area))
                .flatten();
            let outside = |node: &id::Id| -> f64 {
                let (Some(plan), Some(edge)) = (outer_plan, node_edge.get(node.as_str())) else {
                    return 0.;
                };
                let Some(&e) = index.edge_by_id.get(edge.as_str()) else {
                    return 0.;
                };
                let ends = [
                    Some(graph.edges[e].source.as_str()),
                    graph.edges[e].target.as_deref(),
                ];
                // The end outside this area, as an element of the outer area (or the outer area's own node for the edge).
                let inside = |n: &str| {
                    let mut at = Some(n);
                    while let Some(x) = at {
                        if x == area_name {
                            return true;
                        }
                        at = index
                            .index_of(x)
                            .and_then(|i| index.parents[i])
                            .map(|i| index.nodes[i].id.as_str());
                    }
                    false
                };
                let Some(other) = ends.into_iter().flatten().find(|n| !inside(n)) else {
                    return 0.;
                };
                let mut element = other;
                loop {
                    let up = index
                        .index_of(element)
                        .and_then(|i| index.parents[i])
                        .map_or("<root>", |i| index.nodes[i].id.as_str());
                    if up == outer_area {
                        break;
                    }
                    if up == "<root>" {
                        element = "";
                        break;
                    }
                    element = up;
                }
                let element = if element.is_empty() {
                    match plan.borders.get(*edge).or_else(|| plan.sides.get(*edge)) {
                        Some(b) => b.as_str(),
                        None => return 0.,
                    }
                } else {
                    element
                };
                // The next element on the chain between this area and that element.
                let next = plan.chains.iter().find_map(|((a, b), dummies)| {
                    if a == area_name && b == element {
                        Some(dummies.first().map_or(b.as_str(), String::as_str))
                    } else if a == element && b == area_name {
                        Some(dummies.last().map_or(a.as_str(), String::as_str))
                    } else {
                        None
                    }
                });
                let Some(next) = next else { return 0. };
                plan.ranks
                    .iter()
                    .find_map(|rank| {
                        rank.iter()
                            .position(|x| x == next)
                            .map(|i| (i as f64 + 0.5) / rank.len() as f64)
                    })
                    .unwrap_or(0.)
            };
            // Provisional (`orderFramePorts`, #1099): the children of a rank that have an edge across the frame take the order of
            // the places of the ends outside, where that lowers the crossings of the area's links and of the legs in front of
            // the frame; the ports along the frame follow the children below.
            if options.order_frame_ports {
                let mut wants: BTreeMap<id::Id, Vec<(bool, f64)>> = BTreeMap::new();
                for node in levels.values().flatten() {
                    let leaving = node.starts_with(SIDE_OUT_PREFIX);
                    if !leaving && !node.starts_with(SIDE_IN_PREFIX) {
                        continue;
                    }
                    let Some((a, b)) = order_links.iter().find(|(a, b)| a == node || b == node)
                    else {
                        continue;
                    };
                    let child = if a == node { b } else { a };
                    // 0 is "unknown": no plan outside to follow.
                    let far = outside(node);
                    if far > 0. {
                        wants.entry(child.clone()).or_default().push((leaving, far));
                    }
                }
                placement_order::order_children_by_ends(&mut levels, &order_links, &wants);
            }
            let place: BTreeMap<&id::Id, usize> = levels
                .values()
                .flat_map(|ids| ids.iter().enumerate().map(|(i, id)| (id, i)))
                .collect();
            let child_place = |node: &id::Id| -> usize {
                order_links
                    .iter()
                    .find_map(|(a, b)| {
                        if a == node {
                            place.get(b).copied()
                        } else if b == node {
                            place.get(a).copied()
                        } else {
                            None
                        }
                    })
                    .unwrap_or(usize::MAX)
            };
            let mut ordered = levels.clone();
            for ids in ordered.values_mut() {
                let kind = |id: &id::Id| {
                    if id.starts_with(SIDE_IN_PREFIX) {
                        0
                    } else if id.starts_with(SIDE_OUT_PREFIX) {
                        2
                    } else {
                        1
                    }
                };
                let mut keyed: Vec<(usize, usize, f64, id::Id)> = ids
                    .drain(..)
                    .enumerate()
                    .map(|(i, id)| {
                        let k = kind(&id);
                        let far = if k == 1 { 0. } else { outside(&id) };
                        (k, if k == 1 { i } else { child_place(&id) }, far, id)
                    })
                    .collect();
                // Side nodes of one child: by their edges' places outside, the farthest across first, since the first of a
                // block takes the deepest port (`prepare_leg`); then the legs of one child do not cross outside.
                keyed.stable_sort_by(|a, b| {
                    a.0.cmp(&b.0)
                        .then(a.1.cmp(&b.1))
                        .then(b.2.total_cmp(&a.2))
                        .then(a.3.cmp(&b.3))
                });
                ids.extend(keyed.into_iter().map(|k| k.3));
            }
            levels = ordered;
            // ADR 0017, amendment A: a side node beside its leaf. When the leaf stands last across its rank (first, for an
            // entering edge), nothing lies between it and the side its parent's flow uses, so its side node moves into the
            // leaf's rank, after (before) it, without a link: the inner leg is one straight segment across the flow.
            // Only in the placement that makes the geometry: the hierarchical order is chosen on the side nodes after their
            // leaves, and keeps its places; moving them before it reordered the ranks against the drawing.
            let along_y =
                matches!(direction_for(graph, parent), Mode::Orientation(o) if o.vertical());
            if !ordering.order_only && !options.side_nodes_by_peers {
                lateral_sides(
                    &mut levels,
                    (&mut order_links, &mut chains, &mut link_edges),
                    &mut sizes,
                    &sides,
                    // A leaf, or a child area that leaves by a border node of its own for the edge (amendment A3).
                    |id, edge| {
                        index
                            .index_of(id)
                            .is_some_and(|i| index.children[i].is_empty())
                            || plans.get(id).is_some_and(|p| {
                                // Only a child of the other axis than this area (amendment A3); a child of this area's
                                // axis has border nodes as the ordinary case.
                                p.vertical != along_y && p.borders.contains_key(edge)
                            })
                    },
                    (snap(options.track_spacing, options.placement_grid), along_y),
                    options.border_order_by_peers,
                );
            }
        }
    } else {
        placement_order::compute(
            &mut levels,
            &order_links,
            &component_of,
            optimize,
            false,
            None,
            &BTreeMap::new(),
        );
        counters.ordering_passes += 1;
    }
    if ordering.order_only {
        if let (Mode::Orientation(o), true) = (
            direction_for(graph, parent),
            options.layered_construction && layered && flattening.is_empty(),
        ) {
            let area = parent.unwrap_or("<root>").to_string();
            let earlier = plans.get(&area);
            let (fixed, fixed_borders) =
                earlier.map_or((false, false), |p| (p.fixed, p.fixed_borders));
            plans.insert(
                area,
                layered_plan::AreaPlan {
                    vertical: o.vertical(),
                    reversed: o.reversed(),
                    ranks: id::rank_strings(levels.values()),
                    chains: id::chain_strings(&chains),
                    lanes: if crate::lanes::of_area(graph, options, parent).is_some() {
                        component_of.clone()
                    } else {
                        BTreeMap::new()
                    },
                    reversed_links: id::pair_strings(&reversed_links),
                    borders,
                    sides: sides.clone(),
                    fixed,
                    fixed_borders,
                    ..Default::default()
                },
            );
        }
        return (0., 0.);
    }
    let region_input = (full && options.layered_construction && layered && flattening.is_empty())
        .then(|| {
            placement_region::Input::new(
                parent.unwrap_or("<root>"),
                structural_input,
                &levels,
                &sizes,
                gaps,
                &children,
                plans,
                optimize,
            )
        });
    if let Some(input) = &region_input {
        if let Some(realized) = ordering.regions.get(parent.unwrap_or("<root>"), input) {
            counters.reused_region_realizations += 1;
            if options.abstract_routing {
                capacity_seeds.extend(realized.capacity_seeds.iter().cloned());
            }
            boxes.extend(realized.boxes);
            plans.insert(parent.unwrap_or("<root>").into(), realized.plan);
            if let Some(orientation) = realized.orientation {
                orientations.insert(parent.unwrap_or("<root>").into(), orientation);
            }
            return realized.size;
        }
    }
    counters.region_realizations += 1;
    // Experimental (plan section 4a, step 2): the order of the ranks, dummies included, improved by sweeps in both directions
    // with transpositions, counting the crossings and keeping the best order (`layered_plan::improve_order`).
    // Global layering (iteration 3): the blocks of every element of a rank, outermost first: the flattened containers around
    // a unit; for a dummy, those around both ends of its edge, and the edge's chain as a block of its own.
    let mut dummy_path: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if !flattening.is_empty() {
        for ((a, b), dummies) in &chains {
            let (pa, pb) = (flattening.path(a), flattening.path(b));
            let mut p: Vec<String> = pa
                .iter()
                .zip(&pb)
                .take_while(|(x, y)| x == y)
                .map(|(x, _)| x.clone())
                .collect();
            p.push(format!("{DUMMY_PREFIX}chain:{a}->{b}"));
            for d in dummies {
                dummy_path.insert(d.to_string(), p.clone());
            }
        }
    }
    let element_path = |id: &str| -> Vec<String> {
        dummy_path
            .get(id)
            .cloned()
            .unwrap_or_else(|| flattening.path(id))
    };
    let mut hierarchy_keys = layered_plan::HierarchyKeys::default();
    if options.layered_construction && layered && !flattening.is_empty() {
        let mut ordered: Vec<Vec<String>> = id::rank_strings(levels.values());
        let sections: Vec<(String, String)> = id::pair_strings(&order_links).into_iter().collect();
        // The start (global layering): the order of the per-area layout, placed on copies: a container's place in its
        // parent's plan is its block's key, a unit's place in its container's plan its own key, and a chain takes the
        // middle of its two ends. The sweeps keep only what improves on it.
        let area_id = parent.unwrap_or("<root>").to_string();
        let per_area = {
            let off = LayoutOptions {
                global_layering: false,
                ..options.clone()
            };
            let (mut scratch_boxes, mut scratch_changed) = (BTreeMap::new(), Vec::new());
            let mut scratch_orientations = orientations.clone();
            let mut scratch_plans = layered_plan::LayeredPlans::new();
            if parent.is_none() {
                counters.next_placement_pass_reason = Some("global_layering_trial".into());
            }
            place(
                parent,
                graph,
                index,
                &mut scratch_boxes,
                true,
                dirty,
                &mut scratch_changed,
                &mut scratch_orientations,
                optimize,
                &off,
                minimum,
                gaps,
                counters,
                &mut scratch_plans,
                &mut placement_order::Memo::default(),
                &mut Vec::new(),
            );
            scratch_plans
        };
        let relative = |area: &str, id: &str| -> Option<f64> {
            per_area.get(area)?.ranks.iter().find_map(|rank| {
                rank.iter()
                    .position(|x| x == id)
                    .map(|i| (i as f64 + 0.5) / rank.len() as f64)
            })
        };
        let mut start = layered_plan::HierarchyKeys::default();
        for (container, around) in &flattening.parent {
            let area = around.clone().unwrap_or_else(|| area_id.clone());
            if let Some(k) = relative(&area, container) {
                start.blocks.insert(container.clone(), k);
            }
        }
        for unit in &children {
            let area = flattening
                .container_of
                .get(&unit.id)
                .cloned()
                .unwrap_or_else(|| area_id.clone());
            if let Some(k) = relative(&area, &unit.id) {
                start.elements.insert(unit.id.clone(), k);
            }
        }
        for (a, b) in chains.keys() {
            let Some(chain_path) = chains[&(a.clone(), b.clone())]
                .first()
                .and_then(|d| dummy_path.get(d.as_str()))
            else {
                continue;
            };
            let level = chain_path.len() - 1;
            let key_of = |end: &id::Id| {
                let p = flattening.path(end);
                match p.get(level) {
                    Some(block) => start.blocks.get(block).copied(),
                    None => start.elements.get(end.as_str()).copied(),
                }
            };
            if let (Some(ka), Some(kb)) = (key_of(a), key_of(b)) {
                start
                    .blocks
                    .insert(chain_path[level].clone(), (ka + kb) / 2.);
            }
        }
        hierarchy_keys =
            layered_plan::hierarchical_order(&mut ordered, &sections, &element_path, Some(&start));
        for (ids, better) in levels.values_mut().zip(ordered) {
            *ids = better.into_iter().map(id::Id::from).collect();
        }
    }
    let label_width = options
        .edge_labels
        .values()
        .chain(options.port_labels.values())
        .map(|l| l.width + 12.)
        .fold(0., f64::max);
    let label_height = options
        .edge_labels
        .values()
        .chain(options.port_labels.values())
        .map(|l| l.height + 12.)
        .fold(0., f64::max);
    let grid = options.placement_grid;
    // A required clearance needs room for a route to pass between two nodes: the clearance on both sides plus a track.
    // Every gap between siblings and between levels is at least that wide, so the layout has space in general.
    let clearance_gap = options
        .required_clearance
        .map_or(0., |c| 2. * c + options.track_spacing);
    // The widened corridors by their ends as text, so that the shared ids of the levels look them up without a copy.
    let gap_between: BTreeMap<(&str, &str), f64> = gaps
        .iter()
        .map(|((a, b), g)| ((a.as_str(), b.as_str()), *g))
        .collect();
    let mut arrange = |vertical: bool| {
        // `nodeSpacing` and `layerSpacing` replace the base gaps when set (provisional; the ELK adapter maps ELK's spacings
        // to them); a negative or non-finite value counts as none.
        let base = |set: Option<f64>, default: f64| {
            set.filter(|v| v.is_finite() && *v >= 0.).unwrap_or(default)
        };
        let cross_gap = snap(
            (base(options.node_spacing, 24.) + if vertical { label_width } else { label_height })
                .max(clearance_gap),
            grid,
        );
        let primary_gap = snap(
            (base(options.layer_spacing, 64.)
                + options.hub_ref_room
                + 2. * if vertical { label_height } else { label_width })
            .max(clearance_gap),
            grid,
        );
        let cross_total = |ids: &Vec<id::Id>| {
            ids.iter()
                .map(|id| {
                    if vertical {
                        sizes[id.as_str()].0 + cross_gap
                    } else {
                        sizes[id.as_str()].1 + cross_gap
                    }
                })
                .sum::<f64>()
                // The widened corridors count: levels are centred on their real extent (see `corridor_gaps`).
                + ids
                    .windows(2)
                    .filter_map(|pair| gap_between.get(&(pair[0].as_str(), pair[1].as_str())))
                    .sum::<f64>()
        };
        let max_cross = levels.values().map(cross_total).fold(0., f64::max);
        let header = header_of(parent, &options.rows_in_use());
        let mut primary = snap(if vertical { header } else { 24. }, grid);
        let mut cross_extent: f64 = snap(if vertical { 48. } else { 90. }, grid);
        let mut placed = BTreeMap::new();
        let level_list: Vec<&Vec<id::Id>> = levels.values().collect();
        for (level, ids) in level_list.iter().enumerate() {
            let band = ids
                .iter()
                .map(|id| {
                    if vertical {
                        sizes[id.as_str()].1
                    } else {
                        sizes[id.as_str()].0
                    }
                })
                .fold(0., f64::max);
            let mut cross = snap(if vertical { 24. } else { header }, grid);
            if optimize >= 3 {
                cross = snap(cross + (max_cross - cross_total(ids)) / 2., grid);
            }
            for (i, id) in ids.iter().enumerate() {
                let (width, height) = sizes[id.as_str()];
                let (x, y) = if vertical {
                    (cross, primary)
                } else {
                    (primary, cross)
                };
                placed.insert(
                    id.to_string(),
                    Rect {
                        x,
                        y,
                        width,
                        height,
                    },
                );
                // The widening of a corridor to the next sibling (see `corridor_gaps`).
                let widened = snap(
                    ids.get(i + 1)
                        .and_then(|next| gap_between.get(&(id.as_str(), next.as_str())))
                        .copied()
                        .unwrap_or(0.),
                    grid,
                );
                cross += if vertical {
                    width + cross_gap
                } else {
                    height + cross_gap
                } + widened;
            }
            cross_extent = cross_extent.max(cross);
            // Experimental (plan section 4a): the corridor to the next level is widened like a corridor inside a level, by the
            // largest width `corridor_gaps` asks for between a node of this level and a node of the next. Without the option
            // the levels keep their fixed gap, so default output is unchanged.
            let between = if options.layered_construction {
                level_list
                    .get(level + 1)
                    .map(|next| {
                        let next: BTreeSet<&str> = next.iter().map(id::Id::as_str).collect();
                        ids.iter()
                            .flat_map(|a| {
                                gaps.range((a.to_string(), String::new())..)
                                    .take_while(move |((x, _), _)| x == a)
                                    .filter(|((_, b), _)| next.contains(b.as_str()))
                                    .map(|(_, extra)| *extra)
                            })
                            .fold(0., f64::max)
                    })
                    .unwrap_or(0.)
            } else {
                0.
            };
            // A border rank (step 6) needs only the margin and a track before or after it; the channel widening adds what its
            // lane changes need.
            // Experimental (`sharedBorderRanks`): a rank of border nodes and side nodes only counts as a border rank too.
            let border_level = |ids: &Vec<id::Id>| {
                ids.iter().all(|id| id.starts_with(BORDER_PREFIX))
                    || options.shared_border_ranks
                        && ids.iter().any(|id| id.starts_with(BORDER_PREFIX))
                        && ids.iter().all(|id| {
                            id.starts_with(BORDER_PREFIX)
                                || id.starts_with(SIDE_IN_PREFIX)
                                || id.starts_with(SIDE_OUT_PREFIX)
                        })
            };
            let gap = if options.layered_construction
                && (border_level(ids)
                    || level_list
                        .get(level + 1)
                        .is_some_and(|next| border_level(next)))
            {
                snap(
                    2. * routing_params(options).clearance + options.track_spacing,
                    grid,
                )
            } else {
                primary_gap
            };
            primary += band + snap(gap, grid) + snap(between, grid);
        }
        // Global layering (iteration 3): the blocks are packed across the flow, nested, each over the ranks it spans and a
        // flattened container with room for its header and padding, so that every container is one rectangle and the
        // dummies of a chain lie on one line; the ranks where containers begin or end move apart for their margins.
        let global = !flattening.is_empty();
        if global {
            let rules = arqlet_scene::GeometryRules::default();
            let containers: BTreeSet<String> = flattening.children.keys().cloned().collect();
            // Global layering only: its packing works on the ranks as text.
            let global_ranks = id::rank_strings(level_list.iter().copied());
            let global_list: Vec<&Vec<String>> = global_ranks.iter().collect();
            let reach = global::skyline(
                &global_list,
                &mut placed,
                &element_path,
                &hierarchy_keys,
                &containers,
                vertical,
                cross_gap,
                snap(if vertical { 24. } else { 48. }, grid),
                (rules.header, rules.padding),
            );
            cross_extent = cross_extent.max(reach + cross_gap);
            primary += global::main_margins(
                &global_list,
                &mut placed,
                &element_path,
                &containers,
                vertical,
                (rules.header, rules.padding),
            );
        }
        let reuse_cross = options.layered_construction && options.hierarchical_ordering && !global;
        if options.free_placement && grid <= 0. && !global && !reuse_cross {
            slide_free(
                &mut placed,
                &id::level_strings(&levels),
                &id::pair_strings(&links),
                vertical,
                cross_gap,
                cross_extent,
                header,
            );
        }
        let mut physical_track_counts = Vec::new();
        // Experimental (plan section 4a, step 4): the sections of the plan, dummies included, slide towards the median of
        // their neighbours, so that the dummies of a long edge come to lie on one line. (Widening every channel to its lane
        // changes was measured and removed: it cost 20 % of the width of layerweave-code and no crossings,
        // `benchmarks/results/layered-space-20261101.md`.)
        if options.layered_construction {
            // Experimental (consistent layered pipeline): with hierarchical ordering, where every edge crosses every element
            // of its chain (the place of a leaf's port, of a container's border node, of its slot in a dummy), from the
            // element's start across the flow; the placement aligns these lanes and counts the tracks from them.
            let (explicit, lead_room) = if options.port_sides && options.single_pass {
                let (explicit, room) = explicit_lanes(
                    graph,
                    index,
                    parent,
                    &id::level_strings(&levels),
                    &placed,
                    vertical,
                    (routing_params(options).clearance, options.track_spacing),
                );
                let room: BTreeMap<id::Id, (f64, f64)> = room
                    .into_iter()
                    .map(|(k, v)| (id::Id::from(k), v))
                    .collect();
                (explicit, room)
            } else {
                Default::default()
            };
            let mut lanes: Option<BTreeMap<(id::Id, id::Id), f64>> =
                options.hierarchical_ordering.then(|| {
                    *port_offsets.borrow_mut() = plan_port_offsets(
                        graph,
                        index,
                        parent,
                        &chains,
                        (&borders, &sides),
                        &level_list,
                        &placed,
                        vertical,
                        plans,
                        options.min_port_spacing.max(options.track_spacing),
                        options.single_pass,
                        &placement_order::declared_offsets(graph, options),
                    );
                    let mut lanes: BTreeMap<(id::Id, id::Id), f64> = children
                        .iter()
                        .filter_map(|c| Some((c.id.as_str(), plans.get(&c.id)?)))
                        .flat_map(|(c, plan)| {
                            plan.borders.iter().filter_map(move |(edge, b)| {
                                let d = plan.dummies.get(b)?;
                                let centre = if vertical {
                                    d.x + d.width / 2.
                                } else {
                                    d.y + d.height / 2.
                                };
                                Some(((id::Id::from(c), id::Id::from(edge)), centre))
                            })
                        })
                        .collect();
                    // Single pass (ADR 0017): an edge into a child of the other axis meets the child at a side node's port.
                    // Its exact place is left to the realization (taking it here aligned other lanes onto it, measured in
                    // `benchmarks/results/single-pass-bends-20261107.md`), but its order along the side is known: by the side
                    // node's rank, then the first of a rank farthest along (`prepare_leg`). The lanes spread the edges of each
                    // side over the child in that order, so that the chains start in the order their ports have.
                    if options.single_pass {
                        for child in &children {
                            let (Some(plan), Some(rect)) =
                                (plans.get(&child.id), placed.get(&child.id))
                            else {
                                continue;
                            };
                            let size = if vertical { rect.width } else { rect.height };
                            for kind in [SIDE_IN_PREFIX, SIDE_OUT_PREFIX] {
                                let mut keyed: Vec<(usize, usize, &String)> = Vec::new();
                                for (r, rank) in plan.ranks.iter().enumerate() {
                                    let peers: Vec<&String> =
                                        rank.iter().filter(|id| id.starts_with(kind)).collect();
                                    for (k, side) in peers.iter().enumerate() {
                                        if let Some((edge, _)) =
                                            plan.sides.iter().find(|(_, s)| s == side)
                                        {
                                            keyed.push((r, peers.len() - 1 - k, edge));
                                        }
                                    }
                                }
                                keyed.stable_sort();
                                let m = keyed.len() as f64;
                                for (i, (_, _, edge)) in keyed.into_iter().enumerate() {
                                    lanes.insert(
                                        (id::Id::from(&child.id), id::Id::from(edge)),
                                        size * (i as f64 + 0.5) / m,
                                    );
                                }
                            }
                        }
                    }
                    // A leaf's ports lie where the plan put them.
                    // Sources first, so a self-loop keeps the offset of its target end.
                    let offsets = port_offsets.borrow();
                    for want_source in [true, false] {
                        for ((id, is_source), &offset) in offsets.iter() {
                            if *is_source != want_source {
                                continue;
                            }
                            let Some(&e) = index.edge_by_id.get(id.as_str()) else {
                                continue;
                            };
                            let edge = &graph.edges[e];
                            let node = if want_source {
                                Some(edge.source.as_str())
                            } else {
                                edge.target.as_deref()
                            };
                            if let Some(node) = node {
                                lanes.insert((id::Id::from(node), id::Id::from(&edge.id)), offset);
                            }
                        }
                    }
                    // Port sides (option `portSides`): an explicit port lies where it is configured, and a port across the
                    // flow is met at its lead's lane, so the placement aligns the other end with that lane.
                    lanes.extend(
                        explicit
                            .iter()
                            .map(|((a, b), v)| ((id::Id::from(a), id::Id::from(b)), *v)),
                    );
                    lanes
                });
            // A side node beside a grandchild that leaves by a border node of its own (amendment A3) has its port on that border
            // node's lane (`layered_plan::lateral_child_lane`). The tracks of the channels are counted at that exact place; the
            // alignment keeps the side's order instead (aligning other lanes onto the exact places narrowed the channels on
            // synthetic-2k, `benchmarks/results/single-pass-lateral-20261108.md`).
            let mut exact_lanes: BTreeMap<(id::Id, id::Id), f64> = BTreeMap::new();
            if options.single_pass && lanes.is_some() {
                for child in &children {
                    let Some(plan) = plans.get(&child.id) else {
                        continue;
                    };
                    for (edge, side) in &plan.sides {
                        if plan.chains.keys().any(|(a, b)| a == side || b == side) {
                            continue;
                        }
                        let Some(rank) = plan.ranks.iter().find(|r| r.contains(side)) else {
                            continue;
                        };
                        let lane = rank.iter().find_map(|inner| {
                            let p = plans.get(inner)?;
                            let d = p.dummies.get(p.borders.get(edge)?)?;
                            let r = boxes.get(inner)?;
                            Some(if vertical {
                                r.x + d.x + d.width / 2.
                            } else {
                                r.y + d.y + d.height / 2.
                            })
                        });
                        if let Some(lane) = lane {
                            exact_lanes.insert((id::Id::from(&child.id), id::Id::from(edge)), lane);
                        }
                    }
                }
            }
            let counted = |lanes: &BTreeMap<(id::Id, id::Id), f64>| {
                let mut all = lanes.clone();
                all.extend(exact_lanes.iter().map(|(k, v)| (k.clone(), *v)));
                all
            };
            // Experimental (`alignStacked`): the stack edges, the only edge between two containers of adjacent ranks, at
            // their exact ports in the containers' own plans (a side node's port as drawn, a border node's lane).
            let stacked: BTreeMap<(id::Id, id::Id), f64> = if options.align_stacked
                && options.single_pass
            {
                let containers: BTreeSet<&str> = children
                    .iter()
                    .filter(|c| !index.children_of(Some(c.id.as_str())).is_empty())
                    .map(|c| c.id.as_str())
                    .collect();
                let port = |child: &str, edge: &str| -> Option<f64> {
                    let plan = plans.get(child)?;
                    if let Some(side) = plan.sides.get(edge) {
                        let p = layered_plan::side_port(
                            plan,
                            (0., 0.),
                            side,
                            Some(options.track_spacing),
                        )?;
                        return Some(if vertical { p.x } else { p.y });
                    }
                    let d = plan.dummies.get(plan.borders.get(edge)?)?;
                    Some(if vertical {
                        d.x + d.width / 2.
                    } else {
                        d.y + d.height / 2.
                    })
                };
                // The links of every element toward the next rank and from the previous one (the first hop of every chain).
                let mut down: BTreeMap<&str, usize> = BTreeMap::new();
                let mut up: BTreeMap<&str, usize> = BTreeMap::new();
                for (a, b) in chains.keys() {
                    *down.entry(a.as_str()).or_default() +=
                        link_edges.get(&(a.clone(), b.clone())).map_or(1, Vec::len);
                    *up.entry(b.as_str()).or_default() +=
                        link_edges.get(&(a.clone(), b.clone())).map_or(1, Vec::len);
                }
                let mut found = BTreeMap::new();
                for ((a, b), dummies) in &chains {
                    // A stack: the edge is the upper container's only one toward the next rank and the lower one's only one
                    // from the previous rank; otherwise its other edges would pay for it (uml-class, layerweave-code).
                    if down.get(a.as_str()) != Some(&1) || up.get(b.as_str()) != Some(&1) {
                        continue;
                    }
                    if !dummies.is_empty()
                        || !containers.contains(a.as_str())
                        || !containers.contains(b.as_str())
                    {
                        continue;
                    }
                    let Some([edge]) = link_edges.get(&(a.clone(), b.clone())).map(Vec::as_slice)
                    else {
                        continue;
                    };
                    if let (Some(p), Some(q)) = (port(a, edge), port(b, edge)) {
                        found.insert((a.clone(), edge.clone()), p);
                        found.insert((b.clone(), edge.clone()), q);
                    }
                }
                found
            } else {
                BTreeMap::new()
            };
            // `pinsInSinglePass`: the pinned children of this area at their places across the flow.
            let held: BTreeMap<id::Id, f64> = children
                .iter()
                .filter_map(|c| {
                    let at = &ordering.pins.get(&c.id)?.at;
                    Some((id::Id::from(&c.id), if vertical { at.x } else { at.y }))
                })
                .collect();
            let bands = (crate::lanes::of_area(graph, options, parent).is_some() && !global)
                .then(|| component_of.clone());
            let planned_tracks = if reuse_cross {
                let lanes = lanes.as_ref().expect("hierarchical lane planning");
                let input = placement_geometry::Input {
                    levels: &levels,
                    links: &links,
                    chains: &chains,
                    edges: &link_edges,
                    lanes,
                    across: placement_geometry::project(&placed, vertical),
                    extent: cross_extent,
                    gap: cross_gap,
                    track: options.track_spacing,
                    free: options.free_placement && grid <= 0.,
                    room: lead_room.clone(),
                };
                let (cross, reused) = ordering.coordinates.borrow_mut().plan(
                    parent.unwrap_or("<root>"),
                    vertical,
                    input,
                    || {
                        if options.free_placement && grid <= 0. {
                            slide_free(
                                &mut placed,
                                &id::level_strings(&levels),
                                &id::pair_strings(&links),
                                vertical,
                                cross_gap,
                                cross_extent,
                                header,
                            );
                        }
                        let slots = chain_slots(
                            &mut placed,
                            &levels,
                            (&chains, &link_edges, lanes),
                            vertical,
                            (cross_gap, options.track_spacing),
                        );
                        let mut lanes = lanes.clone();
                        lanes.extend(slots.clone());
                        let (reach, reordered) = align_banded(
                            &mut placed,
                            &levels,
                            (&chains, &link_edges, &lanes),
                            vertical,
                            (cross_gap, options.track_spacing),
                            options.single_pass,
                            &lead_room,
                            options.shared_border_ranks,
                            &stacked,
                            &held,
                            header,
                            bands.as_ref(),
                        );
                        placement_geometry::CrossPlan {
                            tracks: channel_tracks_by_edges(
                                &placed,
                                &level_list,
                                &chains,
                                &link_edges,
                                &counted(&lanes),
                                vertical,
                                options.track_spacing,
                                options.shared_tracks.is_some(),
                            ),
                            across: placement_geometry::project(&placed, vertical),
                            extent: cross_extent.max(reach + cross_gap),
                            border_orders: reordered,
                            slots,
                        }
                    },
                );
                counters.cross_plans += usize::from(!reused);
                counters.reused_cross_plans += usize::from(reused);
                cross.apply(&mut placed, vertical);
                cross_extent = cross.extent;
                *border_orders.borrow_mut() = cross.border_orders;
                *lane_offsets.borrow_mut() = cross.slots;
                Some(cross.tracks)
            } else {
                if let Some(lanes) = lanes.as_mut() {
                    let slots = chain_slots(
                        &mut placed,
                        &levels,
                        (&chains, &link_edges, lanes),
                        vertical,
                        (cross_gap, options.track_spacing),
                    );
                    lanes.extend(slots.clone());
                    *lane_offsets.borrow_mut() = slots;
                }
                None
            };
            if !global && !reuse_cross {
                match &lanes {
                    Some(lanes) => {
                        let (reach, reordered) = align_banded(
                            &mut placed,
                            &levels,
                            (&chains, &link_edges, lanes),
                            vertical,
                            (cross_gap, options.track_spacing),
                            options.single_pass,
                            &lead_room,
                            options.shared_border_ranks,
                            &stacked,
                            &held,
                            header,
                            bands.as_ref(),
                        );
                        *border_orders.borrow_mut() = reordered;
                        cross_extent = cross_extent.max(reach + cross_gap);
                    }
                    None => {
                        slide_free(
                            &mut placed,
                            &id::level_strings(&levels),
                            &id::pair_strings(&order_links),
                            vertical,
                            cross_gap,
                            cross_extent,
                            header,
                        );
                        // The dummies of every long edge on one line: a bend costs more than the room it saves (the
                        // objectives rank bends before length).
                        let reach = straighten_chains(
                            &mut placed,
                            &id::level_strings(&levels),
                            &id::chain_strings(&chains),
                            vertical,
                        );
                        cross_extent = cross_extent.max(reach + cross_gap);
                    }
                }
            }
            // Space for the tracks (plan section 4a, step 4): every channel between two ranks is as wide as its lane changes
            // need, a track each (changes whose spans do not overlap share one, `constructive::track_slots`) and the
            // margin from both ranks; the ranks after it move along the flow. Without it, the tracks of a crowded channel
            // come closer than the track spacing, and the routes from the sections give way to the search.
            primary += match &lanes {
                // Experimental (consistent layered pipeline, step 2): the tracks are counted edge by edge, at the lanes
                // the routes from the sections take (`widen_channels_by_edges`).
                Some(lanes) => {
                    let tracks = planned_tracks.unwrap_or_else(|| {
                        channel_tracks_by_edges(
                            &placed,
                            &level_list,
                            &chains,
                            &link_edges,
                            &counted(lanes),
                            vertical,
                            options.track_spacing,
                            options.shared_tracks.is_some(),
                        )
                    });
                    physical_track_counts.clone_from(&tracks);
                    // `channelsByDemand` narrows the channels only where every area above has a fixed flow too: inside an
                    // organic, tree or radial area a container that shrinks after that area's placement left overlaps
                    // (benchmarks/results/channels-by-demand-20261114.md, mixed-large).
                    let narrow = options.channels_by_demand && {
                        // The areas above this one, up to the root (`None`).
                        let mut above = parent
                            .and_then(|p| index.node(p))
                            .map(|n| n.parent_id.as_deref());
                        let mut layered = true;
                        while let Some(area) = above {
                            // A fixed flow above: an area that chooses its direction compares both by its children's
                            // extents, which narrower channels change (synthetic-2k: the choice turned).
                            if !matches!(direction_for(graph, area), Mode::Orientation(_)) {
                                layered = false;
                                break;
                            }
                            above = area
                                .and_then(|a| index.node(a))
                                .map(|n| n.parent_id.as_deref());
                        }
                        // And the parent's flow runs along the same axis (or this is the root): a container of the other
                        // axis that narrows changes its extent across its parent's flow, so the parent is placed anew
                        // around it (state-order: a crossing more).
                        let same_axis = match parent {
                            None => true,
                            Some(p) => {
                                let outer = index.node(p).and_then(|n| n.parent_id.as_deref());
                                let axis = |area: Option<&str>| match direction_for(graph, area) {
                                    Mode::Orientation(o) => Some(o.vertical()),
                                    _ => None,
                                };
                                // The parent's axis must be known: a parent that chooses its direction compares both by
                                // the extents of its children (synthetic-2k).
                                axis(outer).is_some() && axis(parent) == axis(outer)
                            }
                        };
                        // And this area's own flow is fixed: an area that chooses its direction compares both by their
                        // extent, and narrower channels could turn that choice (synthetic-2k).
                        let fixed = matches!(direction_for(graph, parent), Mode::Orientation(_));
                        layered && same_axis && fixed
                    };
                    let local = LayoutOptions {
                        channels_by_demand: narrow,
                        ..options.clone()
                    };
                    // A narrowed channel keeps a track for every self-loop of a node beside it: the loops are built
                    // after the tracks are counted and run around their node through the channels on both sides.
                    let tracks: Vec<usize> = if narrow {
                        let loops: Vec<usize> = level_list
                            .iter()
                            .map(|ids| {
                                ids.iter()
                                    .map(|id| {
                                        index.self_loops.get(id.as_str()).copied().unwrap_or(0)
                                    })
                                    .max()
                                    .unwrap_or(0)
                            })
                            .collect();
                        tracks
                            .iter()
                            .enumerate()
                            .map(|(k, &t)| t + loops[k].max(loops.get(k + 1).copied().unwrap_or(0)))
                            .collect()
                    } else {
                        tracks.clone()
                    };
                    realize_channel_widths(
                        &mut placed,
                        &level_list,
                        &tracks,
                        vertical,
                        &local,
                        (parent.unwrap_or("<root>"), gaps),
                        &if options.label_room {
                            channel_label_room(
                                &level_list,
                                &link_edges,
                                options,
                                vertical,
                                routing_params(options).clearance,
                            )
                        } else {
                            Vec::new()
                        },
                    )
                }
                None => widen_channels(
                    &mut placed,
                    &level_list,
                    &id::pair_strings(&order_links),
                    vertical,
                    options,
                    grid,
                ),
            };
        }
        let mut size = if vertical {
            (snap(cross_extent, grid), snap(primary - 40., grid))
        } else {
            (snap(primary - 40., grid), snap(cross_extent, grid))
        };
        // A pinned leaf keeps its position in this container's frame. A free sibling that comes too close to a pin moves
        // to the nearest clear spot beside it; when no spot is clear, the overlap stays and is reported as a geometry issue.
        for child in &children {
            if let Some(pin) = options.pins.get(&child.id) {
                let (width, height) = sizes[&child.id];
                placed.insert(
                    child.id.clone(),
                    Rect {
                        x: pin.x,
                        y: pin.y,
                        width,
                        height,
                    },
                );
            }
        }
        // A pinned child that reaches past the content extent enlarges the container, with the geometry padding, so
        // that it stays inside its border. Without pins the extent is unchanged.
        let padding = arqlet_scene::GeometryRules::default().padding;
        for child in &children {
            if let Some(pin) = options.pins.get(&child.id) {
                let rect = &placed[&child.id];
                size.0 = size.0.max(snap(pin.x + rect.width + padding, grid));
                size.1 = size.1.max(snap(pin.y + rect.height + padding, grid));
            }
        }
        if !options.pins.is_empty() {
            let pins: Vec<Rect> = children
                .iter()
                .filter(|child| options.pins.contains_key(&child.id))
                .map(|child| placed[&child.id].clone())
                .collect();
            for child in &children {
                if options.pins.contains_key(&child.id) {
                    continue;
                }
                let current = placed[&child.id].clone();
                if !pins.iter().any(|pin| crowded(&current, pin)) {
                    continue;
                }
                let nearest = pins
                    .iter()
                    .flat_map(|pin| {
                        [
                            (pin.x + pin.width + PIN_CLEARANCE, current.y),
                            (current.x, pin.y + pin.height + PIN_CLEARANCE),
                            (pin.x - current.width - PIN_CLEARANCE, current.y),
                            (current.x, pin.y - current.height - PIN_CLEARANCE),
                        ]
                    })
                    .filter(|(x, y)| *x >= 0. && *y >= 0.)
                    .map(|(x, y)| Rect {
                        x: snap(x, grid),
                        y: snap(y, grid),
                        width: current.width,
                        height: current.height,
                    })
                    .filter(|spot| {
                        placed
                            .iter()
                            .all(|(id, other)| *id == child.id || !crowded(spot, other))
                    })
                    .min_by(|a, b| {
                        let distance = |r: &Rect| (r.x - current.x).abs() + (r.y - current.y).abs();
                        distance(a).total_cmp(&distance(b))
                    });
                if let Some(spot) = nearest {
                    placed.insert(child.id.clone(), spot);
                }
            }
            let right = placed.values().map(|r| r.x + r.width).fold(0., f64::max);
            let bottom = placed.values().map(|r| r.y + r.height).fold(0., f64::max);
            size.0 = size.0.max(snap(right + 24., grid));
            size.1 = size.1.max(snap(bottom + 24., grid));
        }
        if options.abstract_routing {
            record_capacity_seeds(
                parent.unwrap_or("<root>"),
                &level_list,
                &placed,
                vertical,
                &physical_track_counts,
                options.track_spacing,
                routing_params(options).clearance,
                &mut region_capacity_seeds.borrow_mut(),
            );
        }
        (placed, size)
    };
    // Sum of center distances over the links between this area's children.
    let end_to_end = |placed: &BTreeMap<String, Rect>| -> f64 {
        links
            .iter()
            .filter_map(|(a, b)| Some((placed.get(a.as_str())?, placed.get(b.as_str())?)))
            .map(|(a, b)| {
                let dx = a.x + a.width / 2. - b.x - b.width / 2.;
                let dy = a.y + a.height / 2. - b.y - b.height / 2.;
                dx.p_hypot(dy)
            })
            .sum()
    };
    // A reversed orientation is the mirror image of the forward one on its rank axis, within the area's own extent.
    let mirrored = |(mut placed, size): (BTreeMap<String, Rect>, (f64, f64)),
                    orientation: Orientation| {
        if orientation.reversed() && !placed.is_empty() {
            let lo_x = placed.values().map(|r| r.x).fold(f64::INFINITY, f64::min);
            let hi_x = placed
                .values()
                .map(|r| r.x + r.width)
                .fold(f64::NEG_INFINITY, f64::max);
            let lo_y = placed.values().map(|r| r.y).fold(f64::INFINITY, f64::min);
            let hi_y = placed
                .values()
                .map(|r| r.y + r.height)
                .fold(f64::NEG_INFINITY, f64::max);
            for r in placed.values_mut() {
                if orientation.vertical() {
                    r.y = lo_y + hi_y - r.y - r.height;
                } else {
                    r.x = lo_x + hi_x - r.x - r.width;
                }
            }
        }
        (placed, size)
    };
    // Both orientations of a free area are arranged, and each leaves what the plan keeps (the port and lane offsets, the
    // border orders and the capacity seeds) in the variables of this function. Those of the first arrangement are set aside
    // and put back when it is the one chosen: the plan must describe the drawing that stays, not the one that was tried last.
    macro_rules! arrange_both {
        () => {{
            let lr = arrange(false);
            let kept = (
                port_offsets.take(),
                border_orders.take(),
                lane_offsets.take(),
                region_capacity_seeds.take(),
            );
            let tb = arrange(true);
            (lr, tb, kept)
        }};
    }
    macro_rules! restore_if_lr {
        ($prefer_tb:expr, $kept:expr) => {
            if !$prefer_tb {
                let kept = $kept;
                *port_offsets.borrow_mut() = kept.0;
                *border_orders.borrow_mut() = kept.1;
                *lane_offsets.borrow_mut() = kept.2;
                *region_capacity_seeds.borrow_mut() = kept.3;
            }
        };
    }
    // Provisional (#398): an area that is not placed organically has no grid: its children's cells (an earlier layout, another
    // strategy) go.
    if !matches!(direction_for(graph, parent), Mode::Organic) {
        for child in children.iter() {
            counters.organic_grids.remove(&child.id);
        }
    }
    let (placed, size) = match direction_for(graph, parent) {
        Mode::Orientation(orientation) => mirrored(arrange(orientation.vertical()), orientation),
        Mode::Chooser(Chooser::Compact) => {
            let (lr, tb, kept) = arrange_both!();
            let prefer_tb = match options.hybrid_by {
                // Local compactness objective: area plus a penalty for very long diagrams.
                HybridCriterion::Compact => {
                    let cost = |(w, h): (f64, f64)| w * h + 0.25 * w.max(h).powi(2);
                    cost(tb.1) < cost(lr.1)
                }
                HybridCriterion::EndToEnd => end_to_end(&tb.0) < end_to_end(&lr.0),
            };
            restore_if_lr!(prefer_tb, kept);
            // The orientation the free direction chose for this area is part of the result: the tree shows it.
            orientations.insert(
                parent.unwrap_or("<root>").into(),
                if prefer_tb {
                    Orientation::Tb
                } else {
                    Orientation::Lr
                },
            );
            if prefer_tb {
                tb
            } else {
                lr
            }
        }
        Mode::Chooser(Chooser::Shortest) => {
            let (lr, tb, kept) = arrange_both!();
            let prefer_tb = end_to_end(&tb.0) < end_to_end(&lr.0);
            restore_if_lr!(prefer_tb, kept);
            orientations.insert(
                parent.unwrap_or("<root>").into(),
                if prefer_tb {
                    Orientation::Tb
                } else {
                    Orientation::Lr
                },
            );
            if prefer_tb {
                tb
            } else {
                lr
            }
        }
        // The area was checked by `compute` to form a forest, so the placement can read it directly.
        Mode::Tree(orientation) => {
            let ids: Vec<String> = children.iter().map(|n| n.id.clone()).collect();
            let link_set: BTreeSet<(String, String)> = id::pair_strings(&links);
            tree::tree_arrange(orientation, &ids, &link_set, &sizes, 64., 24., grid)
        }
        Mode::Organic => {
            let ids: Vec<String> = children.iter().map(|n| n.id.clone()).collect();
            let link_set: BTreeSet<(String, String)> = id::pair_strings(&links);
            // A warm start: children that already have a box from an earlier layout begin where they are. The centre of
            // the earlier box is kept, so a child whose size changed stays centred where it was.
            let centre_of = |id: &String| {
                boxes
                    .get(id)
                    .map(|r| (r.x + r.width / 2., r.y + r.height / 2.))
            };
            let mut start: Option<BTreeMap<String, (f64, f64)>> = ids
                .iter()
                .map(|id| centre_of(id).map(|c| (id.clone(), c)))
                .collect();
            let mut fixed = organic_fixed(options, &children, &sizes);
            // Provisional (`organicWarmStart`, #723): an area that continues an earlier drawing and has children without a
            // box (new nodes), or all of them, is not seeded again from the pivots: the children that have a box keep it (they are held, as
            // pinned ones are), and each new child starts next to the earlier boxes of its neighbours, on a deterministic
            // direction by its index; the separation then moves only the new ones.
            if options.organic_warm_start && !full && !options.force_directed {
                let held: BTreeMap<String, (f64, f64)> = ids
                    .iter()
                    .filter_map(|id| centre_of(id).map(|c| (id.clone(), c)))
                    .collect();
                if !held.is_empty() {
                    let mean = |points: &[(f64, f64)]| {
                        let n = points.len() as f64;
                        let (x, y) = points.iter().fold((0., 0.), |(a, b), p| (a + p.0, b + p.1));
                        (x / n, y / n)
                    };
                    let all: Vec<(f64, f64)> = held.values().copied().collect();
                    let whole = mean(&all);
                    let mut seeded = held.clone();
                    for (k, id) in ids
                        .iter()
                        .enumerate()
                        .filter(|(_, id)| !held.contains_key(*id))
                    {
                        let near: Vec<(f64, f64)> = link_set
                            .iter()
                            .filter_map(|(a, b)| {
                                if a == id {
                                    held.get(b)
                                } else if b == id {
                                    held.get(a)
                                } else {
                                    None
                                }
                            })
                            .copied()
                            .collect();
                        let at = if near.is_empty() { whole } else { mean(&near) };
                        // The golden angle, in portable math, spreads the new children around the same neighbour.
                        let angle = (k as f64) * 2.399_963_229_728_653;
                        let (w, h) = sizes[id];
                        let reach = (w + h) / 2. + organic::GAP;
                        seeded.insert(
                            id.clone(),
                            (at.0 + reach * angle.p_cos(), at.1 + reach * angle.p_sin()),
                        );
                    }
                    for (id, c) in held {
                        fixed.entry(id).or_insert(c);
                    }
                    start = Some(seeded);
                }
            }
            // Force-directed: a continuation relaxes the stress from the positions for a few steps and holds only the pins.
            let relax = if options.force_directed {
                FORCE_STEPS
            } else {
                0
            };
            // Continuation holds the arrangement: when the layout goes on from an earlier one and only some children are
            // dirty, the others keep their centres through the stress and the separation, as pinned children do. Only
            // the geometric repair may still move them, and only to resolve a conflict.
            if let (false, false, Some(start)) = (full, options.force_directed, start.as_ref()) {
                let dirty_children = ids.iter().filter(|id| dirty.contains(*id)).count();
                if dirty_children > 0 && dirty_children < ids.len() {
                    for id in ids.iter().filter(|id| !dirty.contains(*id)) {
                        fixed.entry(id.clone()).or_insert(start[id]);
                    }
                }
            }
            // A force-directed drag relaxes only the region the change reaches (P2.7): the changed children and their graph
            // neighbours within `DRAG_HOPS`. The other children keep their centres, so the cost follows the region, not the area.
            if let (false, true, Some(start)) = (full, options.force_directed, start.as_ref()) {
                let region = drag_region(&ids, &link_set, &dirty);
                if region.len() < ids.len() {
                    for id in ids.iter().filter(|id| !region.contains(*id)) {
                        fixed.entry(id.clone()).or_insert(start[id]);
                    }
                }
            }
            // Experimental (`organicForces`): where the edges of each link end, relative to the children's centres. The
            // children are placed already, so the boxes of their descendants are known.
            // Not where a child container holds containers itself: the edges deep inside them are what the repair cannot
            // foresee, and a drawing that kept an issue was laid out a second time without the forces (mixed-large: the
            // import took 2.0 s instead of 1.1 s).
            let deep = children.iter().any(|c| {
                index
                    .children_of(Some(c.id.as_str()))
                    .iter()
                    .any(|&g| !index.children[g].is_empty())
            });
            let in_layered = parent.is_some_and(|p| {
                let outer = index.node(p).and_then(|n| n.parent_id.as_deref());
                matches!(
                    direction_for(graph, outer),
                    Mode::Orientation(_) | Mode::Chooser(_)
                )
            });
            let anchors = (options.organic_forces && !deep).then(|| organic::Anchors {
                cooling: options.settle_cooling.unwrap_or(1.),
                tie_by_area: in_layered,
                ..organic_anchors(graph, &ids, &sizes, boxes)
            });
            // Provisional (`organicGap`, #156): a wider gap than the arrangement's own, as half of the extra on every side of
            // each box during the arrangement; the boxes are shrunk back around their centres afterwards. Kept a multiple of
            // twice the grid, so the boxes stay on it.
            let extra = options
                .organic_gap
                .map_or(0., |gap| (gap - organic::GAP).max(0.));
            let extra = if grid > 0. && extra > 0. {
                (extra / (2. * grid)).ceil() * 2. * grid
            } else {
                extra
            };
            let grown;
            let sizes_for_arrangement = if extra > 0. {
                grown = sizes
                    .iter()
                    .map(|(id, (w, h))| (id.clone(), (w + extra, h + extra)))
                    .collect::<BTreeMap<_, _>>();
                &grown
            } else {
                &sizes
            };
            let (mut placed, extent) = organic::organic_arrange_counted(
                &ids,
                &link_set,
                sizes_for_arrangement,
                start.as_ref(),
                options
                    .organic_iterations
                    .unwrap_or(organic::DEFAULT_ITERATIONS),
                grid,
                &fixed,
                relax,
                options.vpsc_overlap_removal,
                options.node_edge_repulsion,
                options.sparse_stress,
                options.size_aware_stress,
                options.scalable_stress,
                anchors.as_ref(),
                options.organic_method,
                counters,
            );
            // Provisional (#398): the children of a fresh constructive arrangement are on a grid; every other arrangement of the
            // area (a fresh stress picture, a held, pinned, warm-started or partly dirty area) does not hold the cells exactly,
            // so the cells of its children go.
            for id in &ids {
                counters.organic_grids.remove(id);
            }
            if counters.organic_last == 1 {
                // A node with an orientation (#967) cannot lie in an organic area (the layout refuses it), so no cell is left out.
                counters.organic_grids.append(&mut counters.organic_cells);
            }
            if extra > 0. {
                for rect in placed.values_mut() {
                    rect.x += extra / 2.;
                    rect.y += extra / 2.;
                    rect.width -= extra;
                    rect.height -= extra;
                }
            }
            (placed, extent)
        }
        Mode::Radial => {
            let ids: Vec<String> = children.iter().map(|n| n.id.clone()).collect();
            let link_set: BTreeSet<(String, String)> = id::pair_strings(&links);
            tree::radial_arrange(&ids, &link_set, &sizes, grid)
        }
        Mode::Octilinear => {
            let ids: Vec<String> = children.iter().map(|n| n.id.clone()).collect();
            let link_set: BTreeSet<(String, String)> = id::pair_strings(&links);
            // The line of each link between two children: its explicit bus, else its edge kind; a line runs straight
            // through the nodes it passes.
            let child_ids: BTreeSet<&str> = ids.iter().map(String::as_str).collect();
            let bus_of: BTreeMap<&str, &str> = graph
                .buses
                .iter()
                .flat_map(|b| b.edges.iter().map(move |e| (e.as_str(), b.id.as_str())))
                .collect();
            let mut lines: BTreeMap<(String, String), String> = BTreeMap::new();
            for edge in &graph.edges {
                let Some(target) = edge.target.as_deref() else {
                    continue;
                };
                if child_ids.contains(edge.source.as_str())
                    && child_ids.contains(target)
                    && edge.source != target
                {
                    let key = if edge.source.as_str() < target {
                        (edge.source.clone(), target.to_string())
                    } else {
                        (target.to_string(), edge.source.clone())
                    };
                    let line = bus_of
                        .get(edge.id.as_str())
                        .map_or(edge.kind.clone(), |b| format!("bus:{b}"));
                    lines.entry(key).or_insert(line);
                }
            }
            // Provisional (phase timings, #880): not under a placement timer of the stages, so the `placement` phase is told here.
            let started = stage_timer_start();
            // The refinements of one layout share the budget: this area may use what the earlier ones left.
            let (rects, extent, work, capped) = tree::octilinear_arrange_capped(
                &ids,
                &link_set,
                &sizes,
                grid,
                &lines,
                options.octilinear_refine,
                options.octilinear_aspect,
                options
                    .layout_work_budget
                    .map(|b| b.saturating_sub(counters.refine_units)),
                options.octilinear_compact
                    && children
                        .iter()
                        .any(|c| !index.children_of(Some(&c.id)).is_empty()),
            );
            counters.refine_units = counters.refine_units.saturating_add(work);
            counters.refine_capped |= capped;
            let arranged = (rects, extent);
            arqlet_model::clock::add(arqlet_model::clock::Phases {
                placement: elapsed_nanos(started) as f64 / 1e6,
                ..Default::default()
            });
            arranged
        }
    };
    // A pinned child keeps its position in this container's frame whatever the arrangement (ADR 0009), and the container
    // grows to hold it with the geometry padding. The layered arrangement does the same itself; this covers the others.
    // Experimental: the area's plan, kept for the steps after the placement (`layered_plan::AreaPlan`).
    if options.layered_construction && layered {
        let area = parent.unwrap_or("<root>").to_string();
        let orientation = match direction_for(graph, parent) {
            Mode::Orientation(o) => Some(o),
            Mode::Chooser(_) => orientations.get(&area).copied(),
            _ => None,
        };
        for (rank, ids) in border_orders.take() {
            levels.insert(rank, ids);
        }
        if let Some(o) = orientation {
            // A plan whose order was given keeps that mark, so that every later placement of the same pass (the widening of
            // its channels) follows the same order.
            let fixed = plans.get(&area).is_some_and(|plan| plan.fixed);
            let fixed_borders = plans.get(&area).is_some_and(|plan| plan.fixed_borders);
            plans.insert(
                area,
                layered_plan::AreaPlan {
                    vertical: o.vertical(),
                    reversed: o.reversed(),
                    ranks: id::rank_strings(levels.values()),
                    chains: id::chain_strings(&chains),
                    lanes: if crate::lanes::of_area(graph, options, parent).is_some() {
                        component_of.clone()
                    } else {
                        BTreeMap::new()
                    },
                    reversed_links: id::pair_strings(&reversed_links),
                    borders,
                    sides: sides.clone(),
                    fixed,
                    fixed_borders,
                    port_offsets: port_offsets.take(),
                    lane_offsets: lane_offsets
                        .take()
                        .into_iter()
                        .map(|((a, b), v)| ((a.to_string(), b.to_string()), v))
                        .collect(),
                    dummies: placed
                        .iter()
                        .filter(|(id, _)| id.starts_with(DUMMY_PREFIX))
                        .map(|(id, r)| (id.clone(), r.clone()))
                        .collect(),
                },
            );
        }
    }
    let (mut placed, mut size) = (placed, size);
    // The long-edge dummies held their place in the arrangement; they are not nodes of the drawing.
    placed.retain(|id, _| !id.starts_with(DUMMY_PREFIX));
    let padding = arqlet_scene::GeometryRules::default().padding;
    for child in &children {
        if let Some(pin) = options.pins.get(&child.id) {
            let (width, height) = sizes[&child.id];
            placed.insert(
                child.id.clone(),
                Rect {
                    x: pin.x,
                    y: pin.y,
                    width,
                    height,
                },
            );
            size.0 = size.0.max(snap(pin.x + width + padding, grid));
            size.1 = size.1.max(snap(pin.y + height + padding, grid));
        }
    }
    // A circle container is a disc: its children lie inside the disc, below the header, so the box is a square around
    // them. Children are centred in the disc unless one of them is pinned (a pin is a position in this frame).
    let circle = parent
        .and_then(|p| index.node(p))
        .is_some_and(|n| n.shape == arqlet_model::NodeShape::Circle);
    let mut size = size;
    if circle {
        let shapes: BTreeMap<&str, arqlet_model::NodeShape> =
            children.iter().map(|n| (n.id.as_str(), n.shape)).collect();
        let pinned = children.iter().any(|c| options.pins.contains_key(&c.id));
        // An organic area that continues an earlier layout keeps its children where they are drawn: the disc scales about
        // its old centre. Otherwise (a first layout, an arrangement made again, a pinned child) the block of children is
        // centred in the disc, or stays in the frame when a child is pinned.
        let earlier = parent
            .filter(|_| {
                !full && !pinned && graph.area_mode(parent) == Ok(arqlet_model::Mode::Organic)
            })
            .and_then(|p| boxes.get(p))
            .map(|r| r.width.max(r.height))
            .filter(|_| children.iter().all(|c| boxes.contains_key(&c.id)));
        size = match earlier {
            Some(old) => fit_disc_about_centre(&mut placed, &boxes, &shapes, old, grid, size),
            None => fit_disc(&mut placed, &shapes, !pinned, grid, size),
        };
    }
    // An authored size (ADR 0010) sets the extent of a container: a minimum grows it, a fixed size keeps it. A fixed
    // axis below its content is left as set, and the geometry validator reports the children that do not fit. The
    // parent level reads this extent, so ancestors follow.
    let size = match parent {
        Some(p) => {
            // Provisional (#1161): a container is as wide as its rows need.
            let rows_width = options.rows_in_use().get(p).map_or(0., |rows| {
                rows.iter().map(|r| r.width).fold(0., f64::max) + 2. * arqlet_model::ROW_PADDING
            });
            let content = arqlet_model::NodeSize {
                width: size.0.max(rows_width),
                height: size.1,
            };
            let (sized, _) =
                arqlet_model::container_extent(options.container_sizing.get(p), content);
            if circle {
                // A circle takes the larger side on both axes.
                let side = sized.width.max(sized.height);
                (side, side)
            } else {
                (sized.width, sized.height)
            }
        }
        None => size,
    };
    // A circle container with a pinned child keeps the corner of its box where it was when it continues an earlier layout: a pin
    // is a position in the container's frame, and the area that holds the container would keep its centre when its diameter
    // changes, which moves the frame and every child with it.
    if !full && graph.area_mode(parent) == Ok(arqlet_model::Mode::Organic) {
        for child in children.iter().filter(|c| {
            c.shape == arqlet_model::NodeShape::Circle
                && !options.pins.contains_key(&c.id)
                && graph.nodes.iter().any(|n| {
                    n.parent_id.as_deref() == Some(&c.id) && options.pins.contains_key(&n.id)
                })
        }) {
            if let (Some(old), Some(r)) = (boxes.get(&child.id), placed.get_mut(&child.id)) {
                r.x = old.x;
                r.y = old.y;
            }
        }
    }
    // Global layering (iteration 3): every flattened container is the rectangle around its children, with its header above
    // and its padding around them (the arrangement left that room); everything inside is given in its container's frame.
    if !flattening.is_empty() {
        let rules = arqlet_scene::GeometryRules::default();
        global::frames(&flattening, &mut placed, (rules.header, rules.padding));
        changed.extend(flattening.children.keys().cloned());
    }
    if options.abstract_routing {
        capacity_seeds.extend(region_capacity_seeds.borrow().iter().cloned());
    }
    if let Some(input) = region_input {
        let area = parent.unwrap_or("<root>");
        ordering.regions.insert(
            area,
            input,
            placement_region::Realization {
                boxes: placed.clone(),
                size,
                plan: plans.get(area).expect("realized hierarchical area").clone(),
                capacity_seeds: region_capacity_seeds.take(),
                orientation: match direction_for(graph, parent) {
                    Mode::Chooser(_) => orientations.get(area).copied(),
                    _ => None,
                },
            },
        );
    }
    boxes.extend(placed);
    size
}

/// The disc of a circle container that scales about its old centre. The children keep the places they have in the old frame
/// (the arrangement may have moved them all by the same amount, which is taken out: the median shift of the children against
/// their earlier boxes), and the diameter is the smallest at which they lie in the disc around the old centre, below the
/// header. Growing or shrinking the box about its centre moves each child by half the change in the frame, so nothing moves
/// on the drawing. `old` is the diameter of the earlier box.
fn fit_disc_about_centre(
    placed: &mut BTreeMap<String, Rect>,
    earlier: &BTreeMap<String, Rect>,
    shapes: &BTreeMap<&str, arqlet_model::NodeShape>,
    old: f64,
    grid: f64,
    fallback: (f64, f64),
) -> (f64, f64) {
    use arqlet_model::outline::Outline;
    let rules = arqlet_scene::GeometryRules::default();
    let median = |mut v: Vec<f64>| {
        v.stable_sort_by(f64::total_cmp);
        v.get(v.len() / 2).copied().unwrap_or(0.)
    };
    let (dx, dy) = (
        median(
            placed
                .iter()
                .filter_map(|(id, r)| earlier.get(id).map(|e| r.x - e.x))
                .collect(),
        ),
        median(
            placed
                .iter()
                .filter_map(|(id, r)| earlier.get(id).map(|e| r.y - e.y))
                .collect(),
        ),
    );
    let in_old_frame: BTreeMap<String, Rect> = placed
        .iter()
        .map(|(id, r)| {
            (
                id.clone(),
                Rect {
                    x: r.x - dx,
                    y: r.y - dy,
                    width: r.width,
                    height: r.height,
                },
            )
        })
        .collect();
    let step = if grid > 0. { grid } else { 1. };
    let fits = |d: f64| {
        let grow = (d - old) / 2.;
        in_old_frame.iter().all(|(id, r)| {
            let shape = shapes.get(id.as_str()).copied().unwrap_or_default();
            r.y + grow >= rules.header - 1e-9
                && Outline::of(shape, r).overshoot_beyond_disc(
                    old / 2.,
                    old / 2.,
                    d / 2. - rules.padding,
                ) <= 1e-9
        })
    };
    let mut d = snap(2. * rules.padding, grid).max(step);
    let limit = old * 40.;
    while d <= limit {
        if fits(d) {
            let grow = (d - old) / 2.;
            for (id, r) in placed.iter_mut() {
                let base = &in_old_frame[id];
                r.x = base.x + grow;
                r.y = base.y + grow;
            }
            return (d, d);
        }
        d += step;
    }
    fallback
}

/// The square box of a circle container and the placement of its children in the disc. The disc is inscribed in the box;
/// its radius less the geometry padding bounds the children, and their tops lie below the header. With `centre` the block of
/// children is moved to the middle of the disc, as low as the header needs; without it (a child is pinned) the children stay
/// where they are and the diameter grows until they fit, or to the content `fallback` when none does. The diameter steps by
/// the placement grid (one unit without one).
fn fit_disc(
    placed: &mut BTreeMap<String, Rect>,
    shapes: &BTreeMap<&str, arqlet_model::NodeShape>,
    centre: bool,
    grid: f64,
    fallback: (f64, f64),
) -> (f64, f64) {
    use arqlet_model::outline::Outline;
    let rules = arqlet_scene::GeometryRules::default();
    let (x0, y0, x1, y1) = placed.values().fold(
        (f64::MAX, f64::MAX, f64::MIN, f64::MIN),
        |(a, b, c, d), r| {
            (
                a.min(r.x),
                b.min(r.y),
                c.max(r.x + r.width),
                d.max(r.y + r.height),
            )
        },
    );
    if placed.is_empty() {
        return fallback;
    }
    let (block_w, block_h) = (x1 - x0, y1 - y0);
    let step = if grid > 0. { grid } else { 1. };
    let shift_for = |d: f64| {
        if centre {
            (
                d / 2. - block_w / 2. - x0,
                rules.header.max(d / 2. - block_h / 2.) - y0,
            )
        } else {
            (0., 0.)
        }
    };
    let fits = |d: f64| {
        let (dx, dy) = shift_for(d);
        placed.iter().all(|(id, r)| {
            let moved = Rect {
                x: r.x + dx,
                y: r.y + dy,
                width: r.width,
                height: r.height,
            };
            let shape = shapes.get(id.as_str()).copied().unwrap_or_default();
            moved.y >= rules.header - 1e-9
                && Outline::of(shape, &moved).overshoot_beyond_disc(
                    d / 2.,
                    d / 2.,
                    d / 2. - rules.padding,
                ) <= 1e-9
        })
    };
    let mut d = snap(block_w.max(block_h).max(2. * rules.padding), grid).max(step);
    let limit = 40. * block_w.max(block_h).max(100.);
    while d <= limit {
        if fits(d) {
            let (dx, dy) = shift_for(d);
            for r in placed.values_mut() {
                r.x += dx;
                r.y += dy;
            }
            return (d, d);
        }
        d += step;
    }
    // No diameter holds the children where they are pinned: the box follows the content, and the validator reports them.
    let side = fallback.0.max(fallback.1);
    (side, side)
}

pub fn absolute(graph: &Graph, boxes: &BTreeMap<String, Rect>, id: &str) -> Rect {
    let parents: BTreeMap<&str, Option<&str>> = graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    absolute_with(&parents, boxes, id)
}

/// Absolute rectangles for all nodes in one pass. Accumulation order matches `absolute`,
/// so the values are bit-identical; hot loops should use this instead of calling `absolute`.
/// Provisional (`incrementalPatch`): how many of a snapshot's routes (those `only` accepts by edge id) run into a node they may not pass through, by the rules of
/// the repair (the check a local edit makes before it keeps its result). Cheaper than the published metric: no crossings.
pub fn routes_into_nodes(snapshot: &Snapshot, only: impl Fn(&str) -> bool) -> usize {
    let routes: Vec<Route> = snapshot
        .routes
        .iter()
        .filter(|r| only(&r.id))
        .cloned()
        .collect();
    arqlet_routing::routes_hitting_nodes(
        &snapshot.graph,
        &absolute_all(&snapshot.graph, &snapshot.boxes),
        &routes,
        routing_params(&snapshot.options),
    )
}

/// Provisional (`incrementalPatch`): the (route, leaf node) pairs where a segment passes through the node's box, the node a
/// route starts or ends at included: the published metric's `lineNodeHits`, without the other counts (a circle counts as its
/// box). A node the route's bounds do not meet is skipped, so the count costs little on a large view.
pub fn leaf_hits(snapshot: &Snapshot) -> usize {
    let graph = &snapshot.graph;
    let parents: BTreeSet<&str> = graph
        .nodes
        .iter()
        .filter_map(|n| n.parent_id.as_deref())
        .collect();
    let boxes = absolute_all(graph, &snapshot.boxes);
    let leaves: Vec<&Rect> = graph
        .nodes
        .iter()
        .filter(|n| !parents.contains(n.id.as_str()))
        .filter_map(|n| boxes.get(&n.id))
        .collect();
    let eps = 1e-9;
    let mut hits = 0;
    for route in snapshot.routes.iter().filter(|r| r.bundle_of.is_none()) {
        let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for p in &route.points {
            x0 = x0.min(p.x);
            y0 = y0.min(p.y);
            x1 = x1.max(p.x);
            y1 = y1.max(p.y);
        }
        for r in &leaves {
            if x1 <= r.x + eps
                || x0 >= r.x + r.width - eps
                || y1 <= r.y + eps
                || y0 >= r.y + r.height - eps
            {
                continue;
            }
            let enters = route.points.windows(2).any(|w| {
                w[0].x.max(w[1].x) > r.x + eps
                    && w[0].x.min(w[1].x) < r.x + r.width - eps
                    && w[0].y.max(w[1].y) > r.y + eps
                    && w[0].y.min(w[1].y) < r.y + r.height - eps
            });
            hits += usize::from(enters);
        }
    }
    hits
}

/// Provisional (`incrementalPatch`): the pairs of boxes under one parent that overlap by more than a rounding error.
pub fn sibling_overlaps(snapshot: &Snapshot) -> usize {
    let mut by_parent: BTreeMap<Option<&str>, Vec<&Rect>> = BTreeMap::new();
    for n in &snapshot.graph.nodes {
        if let Some(r) = snapshot.boxes.get(&n.id) {
            by_parent.entry(n.parent_id.as_deref()).or_default().push(r);
        }
    }
    let mut pairs = 0;
    for rects in by_parent.values_mut() {
        rects.stable_sort_by(|a, b| a.x.total_cmp(&b.x));
        for (i, a) in rects.iter().enumerate() {
            for b in &rects[i + 1..] {
                if b.x >= a.x + a.width - 1e-6 {
                    break;
                }
                if b.y < a.y + a.height - 1e-6 && a.y < b.y + b.height - 1e-6 {
                    pairs += 1;
                }
            }
        }
    }
    pairs
}

pub fn absolute_all(graph: &Graph, boxes: &BTreeMap<String, Rect>) -> BTreeMap<String, Rect> {
    // One slot per id (the last node of an id decides the parent, as the map of parents did), and the walks up the parents run
    // over slot numbers: no map lookup per step, and the same additions in the same order as `absolute_with` (#806).
    let mut slot_of: BTreeMap<&str, usize> = BTreeMap::new();
    let mut parent_of: Vec<Option<&str>> = Vec::new();
    let mut own: Vec<&Rect> = Vec::new();
    for n in &graph.nodes {
        let next = parent_of.len();
        let slot = *slot_of.entry(n.id.as_str()).or_insert(next);
        if slot == next {
            parent_of.push(None);
            own.push(&boxes[n.id.as_str()]);
        }
        parent_of[slot] = n.parent_id.as_deref();
    }
    let up: Vec<Option<usize>> = parent_of.iter().map(|p| p.map(|p| slot_of[p])).collect();
    graph
        .nodes
        .iter()
        .map(|n| {
            let slot = slot_of[n.id.as_str()];
            let mut r = own[slot].clone();
            let mut parent = up[slot];
            while let Some(p) = parent {
                r.x += own[p].x;
                r.y += own[p].y;
                parent = up[p];
            }
            (n.id.clone(), r)
        })
        .collect()
}

fn absolute_with(
    parents: &BTreeMap<&str, Option<&str>>,
    boxes: &BTreeMap<String, Rect>,
    id: &str,
) -> Rect {
    let mut r = boxes[id].clone();
    let mut parent = parents[id];
    while let Some(p) = parent {
        r.x += boxes[p].x;
        r.y += boxes[p].y;
        parent = parents[p];
    }
    r
}
fn route(
    graph: &Graph,
    boxes: &BTreeMap<String, Rect>,
    options: &LayoutOptions,
    counters: &mut SearchCounters,
    port_context: &ports::PortContext<'_>,
) -> Vec<Route> {
    let port_started = stage_timer_start();
    let ports = port_context.resolve_with(
        boxes,
        options.port_placement,
        options.min_port_spacing,
        &options.rows_in_use(),
        options.row_port_order,
    );
    counters.port_resolution_nanos = counters
        .port_resolution_nanos
        .saturating_add(elapsed_nanos(port_started));
    route_from_ports(graph, boxes, &ports, options)
}

/// The initial routes of a drawing and the ports they start from, for a composition whose boxes are fixed: the routes are
/// the regular seed the router improves, so every border crossing is an ordinary route with ports at both ends.
pub fn seed_drawing(
    graph: &Graph,
    boxes: &BTreeMap<String, Rect>,
    options: &LayoutOptions,
) -> (Vec<Route>, Vec<arqlet_model::ResolvedPort>) {
    let ports = ports::PortContext::new(graph)
        .with_flow_sides(options.layered_construction)
        .with_names(options)
        .with_loop_space(options.loop_space)
        .resolve_with(
            boxes,
            options.port_placement,
            options.min_port_spacing,
            &options.rows_in_use(),
            options.row_port_order,
        );
    let routes = route_from_ports(graph, boxes, &ports, options);
    (routes, ports)
}

fn route_from_ports(
    graph: &Graph,
    boxes: &BTreeMap<String, Rect>,
    ports: &[arqlet_model::ResolvedPort],
    options: &LayoutOptions,
) -> Vec<Route> {
    let self_loop_clearance = options.self_loop_clearance;
    let ends = ports::PortEnds::new(ports);
    // Provisional (#771): a port of a triangle or polygon lies on its outline, inside its box: the stub starts outside the box.
    let outlined = outlined_rects(graph, boxes);
    // Provisional (#1138): so does a port of a node with a name outside its box, inside its footprint.
    let footprints = footprint_rects(graph, boxes, options);
    let room = |port: &arqlet_model::ResolvedPort| {
        outline_room(&outlined, port).max(outline_room(&footprints, port))
    };
    graph
        .edges
        .iter()
        .filter_map(|e| {
            e.target.as_ref()?;
            let source = ends.get(&e.id, "source")?;
            let target = ends.get(&e.id, "target")?;
            let start = source.position.clone();
            let end = target.position.clone();
            // An edge that returns to its own node gets the loop clearance (zero keeps the standard loop).
            let loop_room = if source.node_id == target.node_id {
                self_loop_clearance
            } else {
                0.
            };
            let depart = ports::outward(source, 20. + loop_room + room(source));
            let arrive = ports::outward(target, 20. + loop_room + room(target));
            // Provisional (#771): an end on a triangle or polygon, on perpendicular sides, takes the route with one corner when
            // the corner lies ahead of both stubs. The route of the general case below would turn back toward the node.
            let vertical = |side: PortSide| matches!(side, PortSide::Top | PortSide::Bottom);
            let ahead = |from: &Point, to: &Point, side: PortSide| match side {
                PortSide::Left => to.x <= from.x,
                PortSide::Right => to.x >= from.x,
                PortSide::Top => to.y <= from.y,
                PortSide::Bottom => to.y >= from.y,
            };
            let corner = if vertical(source.side) {
                Point {
                    x: depart.x,
                    y: arrive.y,
                }
            } else {
                Point {
                    x: arrive.x,
                    y: depart.y,
                }
            };
            // #1062: ports that face each other closer than the stubs reach meet halfway: a straight route or a simple Z.
            let points =
                if let Some((depart, arrive)) = facing_stubs(source, target, &depart, &arrive) {
                    let mut points = vec![start, depart];
                    if points[1] != arrive {
                        points.push(arrive);
                    }
                    points.push(end);
                    points
                } else if (outlined.contains_key(&source.node_id)
                    || outlined.contains_key(&target.node_id))
                    && vertical(source.side) != vertical(target.side)
                    && ahead(&depart, &corner, source.side)
                    && ahead(&arrive, &corner, target.side)
                {
                    vec![start, depart.clone(), corner, arrive, end]
                } else if (source.side == PortSide::Right
                    && target.side == PortSide::Left
                    && arrive.x > depart.x)
                    || (source.side == PortSide::Left
                        && target.side == PortSide::Right
                        && arrive.x < depart.x)
                {
                    let x = (depart.x + arrive.x) / 2.;
                    vec![
                        start,
                        depart.clone(),
                        Point { x, y: depart.y },
                        Point { x, y: arrive.y },
                        arrive,
                        end,
                    ]
                } else if (source.side == PortSide::Bottom
                    && target.side == PortSide::Top
                    && arrive.y > depart.y)
                    || (source.side == PortSide::Top
                        && target.side == PortSide::Bottom
                        && arrive.y < depart.y)
                {
                    let y = (depart.y + arrive.y) / 2.;
                    vec![
                        start,
                        depart.clone(),
                        Point { x: depart.x, y },
                        Point { x: arrive.x, y },
                        arrive,
                        end,
                    ]
                } else {
                    let y = depart.y.min(arrive.y) - 24. - loop_room;
                    vec![
                        start,
                        depart.clone(),
                        Point { x: depart.x, y },
                        Point { x: arrive.x, y },
                        arrive,
                        end,
                    ]
                };
            Some(Route::new(e.id.clone(), points))
        })
        .collect()
}

/// Deterministic full-view ordering strategies; graph semantics and rank constraints remain unchanged.
/// Provisional: the strategy list will change with the ordering work.
pub const CANDIDATES: [(usize, &str); 4] = [
    (1, "forward-barycenter"),
    (2, "alternating-barycenter"),
    (3, "forward-median-centered"),
    (4, "alternating-median-centered"),
];

/// Computes one candidate. Each call is independent, so hosts may run them concurrently.
pub fn candidate(graph: &Graph, mode: usize, options: &LayoutOptions) -> Result<Snapshot, String> {
    uninterrupted(compute_mode(
        graph,
        None,
        &BTreeSet::new(),
        mode,
        options,
        &mut Run::new(&|| false),
    ))
}

/// `candidate` with checkpoints. `Ok((None, _))` when `stop` fires before the construction completes; no partial
/// snapshot is returned. The second value is the channel router's search work, interrupted or not.
pub fn candidate_until(
    graph: &Graph,
    mode: usize,
    options: &LayoutOptions,
    stop: &dyn Fn() -> bool,
) -> Result<(Option<Snapshot>, arqlet_routing::channel::SearchCounters), String> {
    candidate_from(graph, mode, options, stop, &BTreeMap::new())
}

/// As `candidate_until`, with the stored plans of the drawing the candidate refines (`Snapshot::layered_plans`): with the
/// experimental option `layeredConstruction`, each layered area starts its order from its earlier plan.
pub fn candidate_from(
    graph: &Graph,
    mode: usize,
    options: &LayoutOptions,
    stop: &dyn Fn() -> bool,
    earlier: &BTreeMap<String, arqlet_model::StoredAreaPlan>,
) -> Result<(Option<Snapshot>, arqlet_routing::channel::SearchCounters), String> {
    let mut run = Run::new(stop);
    run.earlier = earlier.clone();
    let outcome = compute_mode(graph, None, &BTreeSet::new(), mode, options, &mut run);
    let snapshot = match outcome {
        Ok(snapshot) => Some(snapshot),
        Err(Abort::Stopped) => None,
        Err(Abort::Failed(message)) => return Err(message),
        Err(Abort::SharedTracksCyclic) => return Err(SHARED_TRACKS_CYCLIC.into()),
    };
    Ok((snapshot, run.search))
}

/// Measure sibling overlaps, foreign-node hits, routed pairs and projected crossings.
pub fn quality(snapshot: &Snapshot, reference: &Snapshot) -> Quality {
    quality_with(snapshot, reference, &DEFAULT_OBJECTIVES)
}

/// As `quality`. The end-to-end sum is computed only when an objective needs it, so default
/// reports stay unchanged.
/// Quality of a snapshot against a reference: the thin form of `quality_of`.
pub fn quality_with(
    snapshot: &Snapshot,
    reference: &Snapshot,
    objectives: &[Objective],
) -> Quality {
    quality_of(
        &snapshot.graph,
        &snapshot.boxes,
        &snapshot.routes,
        (&reference.graph, &reference.boxes),
        objectives,
    )
}

/// Counts the proper crossings of the lines between node pairs. A sweep over boxes sorted by their left edge tests
/// only pairs whose boxes overlap. This is exact: a proper crossing needs overlapping boxes, and the boxes are padded
/// so that rounding in the orientation tests cannot drop a crossing. `count_all_pairs` is the reference.
fn projected_crossing_count<F: Fn(&str) -> (f64, f64)>(
    pairs: &[(String, String)],
    center: F,
) -> usize {
    const PAD: f64 = 1e-6;
    struct Line<'a> {
        a: &'a str,
        b: &'a str,
        p: (f64, f64),
        q: (f64, f64),
        min_x: f64,
        max_x: f64,
        min_y: f64,
        max_y: f64,
    }
    let mut lines: Vec<Line> = pairs
        .iter()
        .map(|(a, b)| {
            let (p, q) = (center(a), center(b));
            Line {
                a: a.as_str(),
                b: b.as_str(),
                p,
                q,
                min_x: p.0.min(q.0) - PAD,
                max_x: p.0.max(q.0) + PAD,
                min_y: p.1.min(q.1) - PAD,
                max_y: p.1.max(q.1) + PAD,
            }
        })
        .collect();
    lines.stable_sort_by(|x, y| x.min_x.total_cmp(&y.min_x));
    let mut count = 0;
    for (i, l) in lines.iter().enumerate() {
        for r in &lines[i + 1..] {
            if r.min_x > l.max_x {
                break;
            }
            if r.min_y > l.max_y || l.min_y > r.max_y {
                continue;
            }
            if l.a == r.a || l.a == r.b || l.b == r.a || l.b == r.b {
                continue;
            }
            if proper_crossing(l.p, l.q, r.p, r.q) {
                count += 1;
            }
        }
    }
    count
}

/// The reference for `projected_crossing_count`: every pair of lines, checked directly. Used by tests only.
#[cfg(test)]
fn count_all_pairs<F: Fn(&str) -> (f64, f64)>(pairs: &[(String, String)], center: F) -> usize {
    let mut count = 0;
    for (i, (a, b)) in pairs.iter().enumerate() {
        for (c, d) in &pairs[i + 1..] {
            if a == c || a == d || b == c || b == d {
                continue;
            }
            if proper_crossing(center(a), center(b), center(c), center(d)) {
                count += 1;
            }
        }
    }
    count
}

/// The shared quantization of the end-to-end length: hundredths. The published key and the quality comparison both
/// use it, so they decide ties the same way.
fn end_to_end_units(length: f64) -> i64 {
    (length * 100.).round() as i64
}

/// Projected relationships of a drawing: crossings of the straight lines between node centres, and the sum of
/// endpoint distances. Both use the same absolute rectangles as the routed measures, so the published key and the
/// quality comparison agree.
fn projected_measures(
    graph: &Graph,
    rects: &BTreeMap<&str, Rect>,
    with_end_to_end: bool,
) -> (usize, f64) {
    let center = |id: &str| {
        let r = &rects[id];
        (r.x + r.width / 2., r.y + r.height / 2.)
    };
    // Parallel edges count as one projected relationship; shared endpoints are not crossings.
    let pairs: BTreeSet<_> = graph
        .edges
        .iter()
        .filter_map(|e| {
            e.target.as_ref().map(|t| {
                if e.source < *t {
                    (e.source.clone(), t.clone())
                } else {
                    (t.clone(), e.source.clone())
                }
            })
        })
        .filter(|(a, b)| a != b)
        .collect();
    let pairs: Vec<_> = pairs.into_iter().collect();
    let crossings = projected_crossing_count(&pairs, center);
    // Only computed when requested: the value is reported in the metadata, and default metadata stays unchanged.
    let end_to_end: f64 = if with_end_to_end {
        graph
            .edges
            .iter()
            .filter(|e| e.target.is_some() && e.target.as_deref() != Some(e.source.as_str()))
            .filter_map(|e| {
                let a = rects.get(e.source.as_str())?;
                let b = rects.get(e.target.as_deref()?)?;
                let dx = a.x + a.width / 2. - b.x - b.width / 2.;
                let dy = a.y + a.height / 2. - b.y - b.height / 2.;
                Some(dx.p_hypot(dy))
            })
            .sum()
    } else {
        0.
    };
    (crossings, end_to_end)
}

/// Whether a key needs the projected measures at all.
fn needs_projected(objectives: &[Objective]) -> bool {
    objectives
        .iter()
        .any(|o| matches!(o, Objective::ProjectedCrossings | Objective::EndToEnd))
}

/// The projected measures of a graph and its boxes, for the published key.
fn projected_of(
    graph: &Graph,
    boxes: &BTreeMap<String, Rect>,
    with_end_to_end: bool,
) -> (usize, f64) {
    let owned = absolute_all(graph, boxes);
    let rects: BTreeMap<&str, Rect> = owned
        .iter()
        .map(|(id, r)| (id.as_str(), r.clone()))
        .collect();
    projected_measures(graph, &rects, with_end_to_end)
}

/// Quality from a graph, boxes and routes alone, so a candidate can be scored without a snapshot copy.
/// `reference` supplies the graph and boxes that movement is measured against.
pub fn quality_of(
    graph: &Graph,
    boxes: &BTreeMap<String, Rect>,
    routes: &[Route],
    reference: (&Graph, &BTreeMap<String, Rect>),
    objectives: &[Objective],
) -> Quality {
    let graph = &graph;
    // Bundled members are not drawn; only drawn routes count toward length, crossings and sharing.
    let drawn: Vec<&Route> = routes.iter().filter(|r| r.bundle_of.is_none()).collect();
    let owned = absolute_all(graph, boxes);
    let rects: BTreeMap<&str, Rect> = owned
        .iter()
        .map(|(id, r)| (id.as_str(), r.clone()))
        .collect();
    let mut overlaps = 0;
    for (i, a) in graph.nodes.iter().enumerate() {
        for b in &graph.nodes[i + 1..] {
            if a.parent_id != b.parent_id {
                continue;
            }
            let x = &rects[a.id.as_str()];
            let y = &rects[b.id.as_str()];
            if x.x < y.x + y.width
                && y.x < x.x + x.width
                && x.y < y.y + y.height
                && y.y < x.y + x.height
            {
                overlaps += 1;
            }
        }
    }
    let length = drawn
        .iter()
        .flat_map(|r| r.points.windows(2))
        .map(|w| (w[0].x - w[1].x).abs() + (w[0].y - w[1].y).abs())
        .sum();
    let mut movement = 0.;
    let reference_rects = absolute_all(reference.0, reference.1);
    for n in &graph.nodes {
        if reference.1.contains_key(&n.id) {
            let old = &reference_rects[&n.id];
            let now = &rects[n.id.as_str()];
            movement += (old.x - now.x).abs() + (old.y - now.y).abs();
        }
    }
    let width = rects.values().map(|r| r.x + r.width).fold(0., f64::max);
    let height = rects.values().map(|r| r.y + r.height).fold(0., f64::max);
    let edge_map: BTreeMap<_, _> = graph.edges.iter().map(|e| (e.id.as_str(), e)).collect();
    let exclusions = arqlet_routing::Exclusions::new(graph);
    let prepared = arqlet_routing::PreparedRoutes::new(&drawn);
    let mut edge_node_hits = 0;
    let mut routed_crossings = 0;
    let mut shared_route_pairs = 0;
    for (i, r) in drawn.iter().enumerate() {
        let Some(edge) = edge_map.get(r.id.as_str()) else {
            continue;
        };
        let excluded = exclusions.excluder(edge);
        edge_node_hits += rects
            .iter()
            .filter(|(id, rect)| {
                (!excluded(id) || **id == edge.source || edge.target.as_deref() == Some(**id))
                    && prepared.hits(i, rect)
            })
            .count();
        for j in i + 1..drawn.len() {
            if prepared.crosses(i, j) {
                routed_crossings += 1;
            }
            if prepared.shares_segment(i, j) {
                shared_route_pairs += 1;
            }
        }
    }
    // Segments within the node margin of a foreign leaf, without entering it: routes that hug borders.
    let near_node_segments = if objectives.contains(&Objective::NearNodeSegments) {
        let containers: BTreeSet<&str> = graph
            .nodes
            .iter()
            .filter_map(|n| n.parent_id.as_deref())
            .collect();
        let mut count = 0;
        for (i, route) in drawn.iter().enumerate() {
            let Some(edge) = edge_map.get(route.id.as_str()) else {
                continue;
            };
            let excluded = exclusions.excluder(edge);
            for (id, rect) in &rects {
                if containers.contains(id)
                    || excluded(id)
                    || *id == edge.source
                    || edge.target.as_deref() == Some(*id)
                {
                    continue;
                }
                if prepared.hits(i, rect) {
                    continue;
                }
                let near = route
                    .points
                    .windows(2)
                    .any(|w| segment_rect_distance(&w[0], &w[1], rect) < NODE_MARGIN);
                if near {
                    count += 1;
                }
            }
        }
        count
    } else {
        0
    };
    let (crossings, end_to_end) =
        projected_measures(graph, &rects, objectives.contains(&Objective::EndToEnd));
    // Route speed: each direction change slows the eye, so fewer bends rank above shorter lines.
    let bends = if objectives.contains(&Objective::Bends) {
        drawn.iter().map(|r| bend_count(&r.points)).sum()
    } else {
        0
    };
    Quality {
        bends,
        edge_node_hits,
        routed_crossings,
        shared_route_pairs,
        sibling_overlaps: overlaps,
        projected_crossings: crossings,
        route_length: length,
        area: width * height,
        movement,
        end_to_end,
        near_node_segments,
    }
}
/// Number of interior points where a route changes direction. Repeated points are ignored.
fn bend_count(points: &[Point]) -> usize {
    let mut distinct: Vec<&Point> = Vec::with_capacity(points.len());
    for p in points {
        if distinct
            .last()
            .is_none_or(|q| (q.x - p.x).abs() > 1e-6 || (q.y - p.y).abs() > 1e-6)
        {
            distinct.push(p);
        }
    }
    distinct
        .windows(3)
        .filter(|w| {
            let (ax, ay) = (w[1].x - w[0].x, w[1].y - w[0].y);
            let (bx, by) = (w[2].x - w[1].x, w[2].y - w[1].y);
            (ax * by - ay * bx).abs() > 1e-6
        })
        .count()
}

pub(crate) fn proper_crossing(a: (f64, f64), b: (f64, f64), c: (f64, f64), d: (f64, f64)) -> bool {
    let orient = |p: (f64, f64), q: (f64, f64), r: (f64, f64)| {
        (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0)
    };
    let opposite = |x: f64, y: f64| (x > 1e-6 && y < -1e-6) || (x < -1e-6 && y > 1e-6);
    opposite(orient(a, b, c), orient(a, b, d)) && opposite(orient(c, d, a), orient(c, d, b))
}
/// Overlaps and route conflicts take precedence; then balance length, movement and area.
pub fn better(a: &Quality, b: &Quality) -> bool {
    better_by(a, b, &DEFAULT_OBJECTIVES)
}

/// Lexicographic comparison in the configured objective order. Each discrete objective decides when
/// the values differ; `Cost` decides with a tolerance and ends the comparison.
pub fn better_by(a: &Quality, b: &Quality, objectives: &[Objective]) -> bool {
    for objective in objectives {
        let (x, y) = match objective {
            Objective::SiblingOverlaps => (a.sibling_overlaps as f64, b.sibling_overlaps as f64),
            Objective::EdgeNodeHits => (a.edge_node_hits as f64, b.edge_node_hits as f64),
            Objective::SharedRoutePairs => {
                (a.shared_route_pairs as f64, b.shared_route_pairs as f64)
            }
            Objective::RoutedCrossings => (a.routed_crossings as f64, b.routed_crossings as f64),
            Objective::ProjectedCrossings => {
                (a.projected_crossings as f64, b.projected_crossings as f64)
            }
            Objective::EndToEnd => (
                end_to_end_units(a.end_to_end) as f64,
                end_to_end_units(b.end_to_end) as f64,
            ),
            Objective::NearNodeSegments => {
                (a.near_node_segments as f64, b.near_node_segments as f64)
            }
            Objective::Bends => (a.bends as f64, b.bends as f64),
            Objective::Cost => {
                let cost = |q: &Quality| q.route_length + 0.15 * q.movement + 0.001 * q.area;
                return cost(a) < cost(b) - 0.001;
            }
        };
        if x != y {
            return x < y;
        }
    }
    false
}

/// Bundle members are drawn along their leader's route, so their endpoints must sit where the leader's
/// endpoints are. Otherwise each member shows a port dot that no drawn line reaches.
fn align_bundled_ports(ports: &mut [ResolvedPort], routes: &[Route]) {
    let leaders: BTreeMap<&str, &str> = routes
        .iter()
        .filter_map(|r| r.bundle_of.as_deref().map(|leader| (r.id.as_str(), leader)))
        .collect();
    let leader_positions: BTreeMap<(String, String), Point> = ports
        .iter()
        .filter(|p| !leaders.contains_key(p.edge_id.as_str()))
        .map(|p| ((p.edge_id.clone(), p.endpoint.clone()), p.position.clone()))
        .collect();
    for port in ports.iter_mut() {
        if let Some(leader) = leaders.get(port.edge_id.as_str()) {
            let key = (leader.to_string(), port.endpoint.clone());
            if let Some(position) = leader_positions.get(&key) {
                port.position = position.clone();
            }
        }
    }
}

/// Complete bundling: edges with the same source and the same target share one drawn route. The
/// leader is the lowest edge id; members keep their identity and point to the leader.
fn bundle_complete(graph: &Graph, mut routes: Vec<Route>) -> Vec<Route> {
    let endpoints: BTreeMap<&str, (&str, Option<&str>)> = graph
        .edges
        .iter()
        .map(|e| (e.id.as_str(), (e.source.as_str(), e.target.as_deref())))
        .collect();
    let mut groups: BTreeMap<(&str, Option<&str>), Vec<usize>> = BTreeMap::new();
    for (index, route) in routes.iter().enumerate() {
        // Explicit endpoint contracts cannot be replaced by a leader's ports.
        let bound = graph
            .edge_ports
            .iter()
            .any(|p| p.edge_id == route.id && (p.source_port.is_some() || p.target_port.is_some()));
        // Loops of one node stay separate routes: each is drawn on its own turn around the node and stays selectable.
        if !bound {
            if let Some(key) = endpoints
                .get(route.id.as_str())
                .filter(|(source, target)| Some(*source) != *target)
            {
                groups.entry(*key).or_default().push(index);
            }
        }
    }
    for indices in groups.values().filter(|indices| indices.len() > 1) {
        let mut ordered = indices.clone();
        ordered.stable_sort_by(|a, b| routes[*a].id.cmp(&routes[*b].id));
        let leader = ordered[0];
        let leader_id = routes[leader].id.clone();
        let points = routes[leader].points.clone();
        routes[leader].weight = ordered.len();
        for &member in &ordered[1..] {
            routes[member].points = points.clone();
            routes[member].bundle_of = Some(leader_id.clone());
        }
    }
    routes
}
#[cfg(test)]
mod quality_tests {
    use super::*;
    #[test]
    fn crossing_excludes_touches_and_collinear() {
        assert!(proper_crossing((0., 0.), (2., 2.), (0., 2.), (2., 0.)));
        assert!(!proper_crossing((0., 0.), (2., 2.), (2., 2.), (3., 0.)));
        assert!(!proper_crossing((0., 0.), (2., 0.), (1., 0.), (3., 0.)));
    }
    #[test]
    fn crossings_outrank_length_and_motion_breaks_ties() {
        let a = Quality {
            bends: 0,
            edge_node_hits: 0,
            routed_crossings: 0,
            shared_route_pairs: 0,
            sibling_overlaps: 0,
            projected_crossings: 0,
            near_node_segments: 0,
            route_length: 100.,
            area: 100.,
            movement: 0.,
            end_to_end: 0.,
        };
        let mut b = a.clone();
        b.projected_crossings = 1;
        b.route_length = 1.;
        assert!(better(&a, &b));
        b = a.clone();
        b.movement = 20.;
        assert!(!better(&b, &a));
        b.sibling_overlaps = 1;
        assert!(!better(&b, &a));
    }
}

/// Routing-only candidate preserves every node position. Bundle members follow their leader. Channel views use
/// the best congestion round; `reroute_last_round` is the same candidate with the last round, kept as a baseline.
pub fn reroute(snapshot: &Snapshot) -> Snapshot {
    let (result, _) = reroute_counted(snapshot, true, &|| false);
    result.expect("a search without a stop signal cannot be interrupted")
}

/// Provisional (`incrementalPatch`): `reroute` that routes again only the routes in `touched` that are in conflict, and those
/// that share a segment with one of them; every other route stays as it is.
fn reroute_touching(snapshot: &Snapshot, touched: &BTreeSet<String>) -> Snapshot {
    let mut counters = arqlet_routing::channel::SearchCounters::default();
    reroute_with(
        snapshot,
        true,
        Selection::Shared,
        &mut counters,
        &|| false,
        Some(touched),
    )
    .expect("a search without a stop signal cannot be interrupted")
}

/// The routing-only candidate with the last congestion round (channel views), the baseline for `reroute`.
pub fn reroute_last_round(snapshot: &Snapshot) -> Snapshot {
    let (result, _) = reroute_counted(snapshot, false, &|| false);
    result.expect("a search without a stop signal cannot be interrupted")
}

/// `reroute` (`select = true`) or `reroute_last_round` (`select = false`), with the channel router's search work.
/// `Err(Stopped)` when `stop` interrupts the search; the partial result is then discarded.
/// The counters are returned even when the search is interrupted: the work done before the stop is still reported.
pub fn reroute_counted(
    snapshot: &Snapshot,
    select: bool,
    stop: &dyn Fn() -> bool,
) -> (
    Result<Snapshot, arqlet_routing::channel::Stopped>,
    arqlet_routing::channel::SearchCounters,
) {
    let mut counters = arqlet_routing::channel::SearchCounters::default();
    let result = reroute_with(
        snapshot,
        select,
        Selection::Shared,
        &mut counters,
        stop,
        None,
    );
    (result, counters)
}

/// The routing-only candidate with the extended conflict selection (experimental, P1): the last-round and best-round
/// selection of `reroute_counted`, with later rounds that also re-route crossing routes and hugging routes.
pub fn reroute_extended_counted(
    snapshot: &Snapshot,
    stop: &dyn Fn() -> bool,
) -> (
    Result<Snapshot, arqlet_routing::channel::Stopped>,
    arqlet_routing::channel::SearchCounters,
) {
    let mut counters = arqlet_routing::channel::SearchCounters::default();
    let result = reroute_with(
        snapshot,
        true,
        Selection::Extended,
        &mut counters,
        stop,
        None,
    );
    (result, counters)
}

/// Every edge with a target is straight, so `reroute_with` has nothing for the orthogonal router to improve (and does not
/// decorate the result).
fn all_edges_straight(snapshot: &Snapshot, straight: &BTreeSet<String>) -> bool {
    !straight.is_empty()
        && snapshot
            .graph
            .edges
            .iter()
            .filter(|e| e.target.is_some())
            .all(|e| straight.contains(&e.id))
}

fn reroute_with(
    snapshot: &Snapshot,
    select: bool,
    selection: Selection,
    counters: &mut arqlet_routing::channel::SearchCounters,
    stop: &dyn Fn() -> bool,
    touched: Option<&BTreeSet<String>>,
) -> Result<Snapshot, arqlet_routing::channel::Stopped> {
    let mut result = snapshot.clone();
    let straight: BTreeSet<String> = snapshot.straight_edges.iter().cloned().collect();
    if all_edges_straight(snapshot, &straight) {
        // Every edge is straight: nothing for the orthogonal router to improve. The graph was validated by `compute`.
        let port_started = stage_timer_start();
        styles::apply_straight_edges(&mut result, &straight).ok();
        counters.port_resolution_nanos = counters
            .port_resolution_nanos
            .saturating_add(elapsed_nanos(port_started));
        count_edge_styles(port_started);
        return Ok(result);
    }
    if snapshot.options.routing_engine == RoutingEngine::Channel {
        let port_context = ports::PortContext::new(&snapshot.graph)
            .with_flow_sides(snapshot.options.layered_construction)
            .with_names(&snapshot.options)
            .with_grid_cells(&snapshot.organic_grids)
            .with_loop_space(snapshot.options.loop_space);
        let routing_started = stage_timer_start();
        let routes = best_channel_routes(
            &snapshot.graph,
            &snapshot.boxes,
            &snapshot.options,
            select,
            0.,
            selection,
            counters,
            stop,
            &port_context,
        );
        counters.routing_nanos = counters
            .routing_nanos
            .saturating_add(elapsed_nanos(routing_started));
        result.routes = routes?;
        let port_started = stage_timer_start();
        styles::apply_straight_edges(&mut result, &straight).ok();
        counters.port_resolution_nanos = counters
            .port_resolution_nanos
            .saturating_add(elapsed_nanos(port_started));
        count_edge_styles(port_started);
        finish_routes(&mut result, true);
        result.recomputed_containers.clear();
        labels::decorate(&mut result);
        return Ok(result);
    }
    if !straight.is_empty() {
        // The orthogonal edges are improved around the straight segments, which stay where the ports put them.
        let styled_from = stage_timer_start();
        styles::route_orthogonal_around(&mut result, &straight, stop, counters)?;
        count_edge_styles(styled_from);
        finish_routes(&mut result, false);
        result.recomputed_containers.clear();
        labels::decorate(&mut result);
        return Ok(result);
    }
    let rects = absolute_all(&snapshot.graph, &snapshot.boxes);
    let drawn: Vec<Route> = snapshot
        .routes
        .iter()
        .filter(|r| r.bundle_of.is_none())
        .cloned()
        .collect();
    let routing_started = stage_timer_start();
    // Experimental (consistent layered pipeline): with hierarchical ordering most routes come from the plans' sections, and
    // re-routing them all would give that up; only the routes that share a segment with another or run through a node are
    // routed again, around the others, which stay as they are.
    let improved = if snapshot.options.hierarchical_ordering {
        let conflicting = snapshot.route_conflicts.iter().map(|c| c.edge_id.as_str());
        let refs: Vec<&Route> = drawn.iter().collect();
        let prepared = arqlet_routing::PreparedRoutes::new(&refs);
        let prepared = &prepared;
        let drawn_ref = &drawn;
        // Provisional (`incrementalPatch`): only the new routes that share a segment with another or are in conflict are
        // routed again, around all others, which stay as they are.
        let shared: BTreeSet<&str> = match touched {
            None => prepared
                .sharing_pairs()
                .into_iter()
                .flat_map(|(i, j)| [drawn_ref[i].id.as_str(), drawn_ref[j].id.as_str()])
                .chain(conflicting)
                .collect(),
            Some(touched) => (0..drawn.len())
                .filter(|&i| touched.contains(drawn_ref[i].id.as_str()))
                .filter(|&i| {
                    (0..drawn.len()).any(|j| j != i && prepared.shares_segment(i.min(j), i.max(j)))
                })
                .map(|i| drawn_ref[i].id.as_str())
                .chain(conflicting.filter(|id| touched.contains(*id)))
                .collect(),
        };
        let (moving, fixed): (Vec<Route>, Vec<Route>) = drawn
            .iter()
            .cloned()
            .partition(|r| shared.contains(r.id.as_str()));
        arqlet_routing::improve_until_counted_with_fixed(
            &snapshot.graph,
            &rects,
            &moving,
            &fixed,
            routing_params(&snapshot.options),
            stop,
            counters,
        )
        .map(|routes| routes.into_iter().chain(fixed).collect::<Vec<_>>())
    } else {
        arqlet_routing::improve_until_counted(
            &snapshot.graph,
            &rects,
            &drawn,
            routing_params(&snapshot.options),
            stop,
            counters,
        )
    };
    counters.routing_nanos = counters
        .routing_nanos
        .saturating_add(elapsed_nanos(routing_started));
    let improved: BTreeMap<String, Vec<Point>> =
        improved?.into_iter().map(|r| (r.id, r.points)).collect();
    result.routes = snapshot
        .routes
        .iter()
        .map(|r| {
            let leader = r.bundle_of.as_deref().unwrap_or(&r.id);
            let mut route = r.clone();
            route.points = improved[leader].clone();
            route
        })
        .collect();
    // Straight edges keep their segments: the improvement above may have moved them, the orthogonal routes did not need them.
    let port_started = stage_timer_start();
    styles::apply_straight_edges(&mut result, &straight).ok();
    counters.port_resolution_nanos = counters
        .port_resolution_nanos
        .saturating_add(elapsed_nanos(port_started));
    count_edge_styles(port_started);
    // The legacy re-route maps bundle members onto their leaders itself, so no bundling step runs here.
    finish_routes(&mut result, false);
    result.recomputed_containers.clear();
    labels::decorate(&mut result);
    Ok(result)
}

/// Explicit buses (provisional, `bus::draw_buses`) on `routes`, with their diagnostics in the snapshot (replacing earlier
/// ones).
fn draw_buses_on(snapshot: &mut Snapshot, routes: &mut [Route]) {
    let started = stage_timer_start();
    draw_buses_timed(snapshot, routes);
    // Provisional (phase timings, #152): only reported.
    arqlet_model::clock::add(arqlet_model::clock::Phases {
        buses: elapsed_nanos(started) as f64 / 1e6,
        ..Default::default()
    });
}

fn draw_buses_timed(snapshot: &mut Snapshot, routes: &mut [Route]) {
    snapshot
        .layout_diagnostics
        .retain(|d| !d.starts_with("Bus "));
    // The explicit buses and the fans of areas routed `bus` (`Graph::effective_buses`).
    let buses = snapshot
        .graph
        .effective_buses_with(snapshot.options.trunks)
        .into_owned();
    if buses.is_empty() {
        return;
    }
    let rects = absolute_all(&snapshot.graph, &snapshot.boxes);
    let trunks = bus_layout::trunks(snapshot);
    let found = bus::draw_buses(
        &snapshot.graph,
        &rects,
        routes,
        &buses,
        routing_margin(&snapshot.options),
        &trunks,
        snapshot
            .options
            .trunks
            .merges()
            .then_some(snapshot.options.track_spacing),
    );
    // The fans of the `bus` style (the buses after the explicit ones) are asked for by area, not one by one: their
    // findings become one summary line. Ids may hold colons (node ids do), so findings are matched by the fans' ids.
    let fans: Vec<String> = buses[snapshot.graph.buses.len()..]
        .iter()
        .filter(|b| b.id.starts_with("fan:"))
        .map(|b| format!("Bus {}: ", b.id))
        .collect();
    // Per fan: its edges leave the node to different sides (nothing to share, as in a cycle), or it is drawn in part.
    let mut sides = BTreeSet::new();
    let mut partly = BTreeSet::new();
    let mut own = 0;
    for finding in found {
        match fans.iter().position(|head| finding.starts_with(head)) {
            Some(fan) if finding.contains("to the same side") => {
                sides.insert(fan);
            }
            Some(fan) => {
                partly.insert(fan);
                own += usize::from(finding.contains("keeps its own route"));
            }
            None => snapshot.layout_diagnostics.push(finding),
        }
    }
    if !sides.is_empty() || !partly.is_empty() {
        snapshot.layout_diagnostics.push(format!(
            "Bus style: of {} fans, {} leave their node to different sides (drawn apart), {} are drawn in part or apart; {own} edges keep their own routes (a shared way would enter a node or share a line with another edge)",
            fans.len(),
            sides.len(),
            partly.len()
        ));
    }
}

/// Explicit buses on a finished snapshot (the single-pass completion, which does not run `finish_routes`): the routes get
/// their trunks, the automatic ports move to the routes' new ends, and the boundary crossings and route diagnostics follow.
fn apply_buses(snapshot: &mut Snapshot) {
    if snapshot
        .graph
        .effective_buses_with(snapshot.options.trunks)
        .is_empty()
    {
        return;
    }
    let mut routes = std::mem::take(&mut snapshot.routes);
    draw_buses_on(snapshot, &mut routes);
    let by_id: BTreeMap<&str, &Route> = routes.iter().map(|r| (r.id.as_str(), r)).collect();
    for port in snapshot.resolved_ports.iter_mut().filter(|p| !p.explicit) {
        if let Some(route) = by_id.get(port.edge_id.as_str()) {
            let end = if port.endpoint == "source" {
                route.points.first()
            } else {
                route.points.last()
            };
            if let Some(end) = end {
                port.position = end.clone();
            }
        }
    }
    let drawn: Vec<Route> = routes
        .iter()
        .filter(|r| r.bundle_of.is_none())
        .cloned()
        .collect();
    snapshot.boundary_crossings =
        ports::boundaries(&snapshot.graph, &snapshot.boxes, &drawn, &BTreeSet::new());
    snapshot.routes = routes;
    labels::decorate(snapshot);
}

/// The post-routing tail shared by every candidate: bundling (when `bundle`), port resolution, port alignment
/// to bundle leaders, and boundary crossings. Routes, ports and crossings all come from the same final routes.
fn finish_routes(snapshot: &mut Snapshot, bundle: bool) {
    // Provisional (phase timings, #880): the steps around the buses' drawing are the `finishing` phase; the buses are `buses`.
    let started = stage_timer_start();
    let routes = std::mem::take(&mut snapshot.routes);
    let mut routes = match (bundle, snapshot.options.bundling) {
        (true, Bundling::Complete) => bundle_complete(&snapshot.graph, routes),
        _ => routes,
    };
    count_finishing(started);
    // Explicit buses (provisional): their edges share a trunk on the finished routes; the ports below follow the routes.
    draw_buses_on(snapshot, &mut routes);
    let started = stage_timer_start();
    // The same port rule as the routing: with the experimental layered construction, automatic ports of forward edges sit
    // on the flow sides, so the published ports are the ones the routes start and end at.
    let mut resolved = ports::PortContext::new(&snapshot.graph)
        .with_flow_sides(snapshot.options.layered_construction)
        .with_names(&snapshot.options)
        .with_grid_cells(&snapshot.organic_grids)
        .with_loop_space(snapshot.options.loop_space)
        .resolve_with(
            &snapshot.boxes,
            snapshot.options.port_placement,
            snapshot.options.min_port_spacing,
            &snapshot.options.rows_in_use(),
            snapshot.options.row_port_order,
        );
    align_bundled_ports(&mut resolved, &routes);
    // Experimental (layered construction): the construction may give a constructed edge another port slot on the same side,
    // so a port takes the end of its route when that end lies on the port's side of its node.
    if snapshot.options.layered_construction {
        let rects = absolute_all(&snapshot.graph, &snapshot.boxes);
        let by_id: BTreeMap<&str, &Route> = routes.iter().map(|r| (r.id.as_str(), r)).collect();
        for port in resolved.iter_mut().filter(|p| !p.explicit) {
            let (Some(route), Some(r)) =
                (by_id.get(port.edge_id.as_str()), rects.get(&port.node_id))
            else {
                continue;
            };
            let end = if port.endpoint == "source" {
                route.points.first()
            } else {
                route.points.last()
            };
            let Some(end) = end else {
                continue;
            };
            const EPS: f64 = 1e-6;
            let within_x = end.x >= r.x - EPS && end.x <= r.x + r.width + EPS;
            let within_y = end.y >= r.y - EPS && end.y <= r.y + r.height + EPS;
            let on_side = match port.side {
                PortSide::Left => (end.x - r.x).abs() < EPS && within_y,
                PortSide::Right => (end.x - r.x - r.width).abs() < EPS && within_y,
                PortSide::Top => (end.y - r.y).abs() < EPS && within_x,
                PortSide::Bottom => (end.y - r.y - r.height).abs() < EPS && within_x,
            };
            if on_side {
                port.position = end.clone();
            }
        }
    }
    // The routes as they are when none is a bundle's (the usual case): no copy of every route.
    let selected: Vec<Route>;
    let drawn: &[Route] = if routes.iter().all(|r| r.bundle_of.is_none()) {
        &routes
    } else {
        selected = routes
            .iter()
            .filter(|r| r.bundle_of.is_none())
            .cloned()
            .collect();
        &selected
    };
    snapshot.boundary_crossings =
        ports::boundaries(&snapshot.graph, &snapshot.boxes, drawn, &BTreeSet::new());
    snapshot.resolved_ports = resolved;
    snapshot.routes = routes;
    count_finishing(started);
}

const EPS: f64 = 1e-9;
/// Distance within which a segment counts as hugging a foreign node.
pub const NODE_MARGIN: f64 = 12.;

/// Distance between an axis-aligned segment and a rectangle; zero when they touch.
fn segment_rect_distance(a: &Point, b: &Point, r: &Rect) -> f64 {
    let (x0, x1) = (a.x.min(b.x), a.x.max(b.x));
    let (y0, y1) = (a.y.min(b.y), a.y.max(b.y));
    let dx = (r.x - x1).max(0.).max(x0 - (r.x + r.width));
    let dy = (r.y - y1).max(0.).max(y0 - (r.y + r.height));
    dx.p_hypot(dy)
}

/// A placement move: the nodes it moves, the first node's target, and the partner's target for swaps.
type SearchMove<'a> = (Vec<&'a str>, (f64, f64), Option<(f64, f64)>);

/// Routing-aware placement search. Starting from a view, leaves move to positions suggested by their
/// neighbours' centres, or swap positions with a nearby sibling. Each candidate is re-routed locally
/// (see `local_candidate`) and kept only if the configured objectives improve and the geometry stays
/// valid. Greedy first improvement; `budget` bounds the number of evaluations. A final full re-route
/// is kept only if it scores better. Returns the input when nothing improves.
pub fn search_placement(snapshot: &Snapshot, budget: usize) -> Result<Snapshot, String> {
    search_placement_until(snapshot, budget, &|| false)
}

/// Cooperative cancellation between complete candidates; returns the best completed geometry.
/// The host supplies the clock/cancellation policy, keeping this core portable to WASM.
pub fn search_placement_until(
    snapshot: &Snapshot,
    budget: usize,
    stop: &dyn Fn() -> bool,
) -> Result<Snapshot, String> {
    search_placement_counted(snapshot, budget, stop, &mut Default::default())
        .map(|(search, _)| search)
}

/// `search_placement_until` with the number of placement trials evaluated (rejected trials included) and the channel
/// router's work for every trial's re-route, accumulated in `search`.
pub fn search_placement_counted(
    snapshot: &Snapshot,
    budget: usize,
    stop: &dyn Fn() -> bool,
    search: &mut arqlet_routing::channel::SearchCounters,
) -> Result<(Snapshot, usize), String> {
    if stop() {
        return Ok((snapshot.clone(), 0));
    }

    let graph = &snapshot.graph;
    let port_context = ports::PortContext::new(graph)
        .with_flow_sides(snapshot.options.layered_construction)
        .with_names(&snapshot.options)
        .with_grid_cells(&snapshot.organic_grids)
        .with_loop_space(snapshot.options.loop_space);
    let parents: BTreeMap<&str, Option<&str>> = graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let containers: BTreeSet<&str> = graph
        .nodes
        .iter()
        .filter_map(|n| n.parent_id.as_deref())
        .collect();
    let leaves: Vec<&str> = graph
        .nodes
        .iter()
        .map(|n| n.id.as_str())
        .filter(|id| !containers.contains(id))
        .collect();
    let mut neighbours: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for edge in &graph.edges {
        if let Some(target) = edge.target.as_deref().filter(|t| *t != edge.source) {
            neighbours
                .entry(edge.source.as_str())
                .or_default()
                .insert(target);
            neighbours
                .entry(target)
                .or_default()
                .insert(edge.source.as_str());
        }
    }
    let grid = snapshot.options.placement_grid;
    let mut current = snapshot.clone();
    // Candidates are compared on the published key, the same values the metrics report, so the search cannot accept
    // a route set that the published result would score worse.
    let mut best_key = published_key(snapshot)?;
    let mut spent = 0;
    let mut improved = true;
    while improved && spent < budget && !stop() {
        improved = false;
        for leaf in &leaves {
            if spent >= budget || stop() {
                break;
            }
            if snapshot.options.pins.contains_key(*leaf) {
                continue;
            }
            let absolute = absolute_all(graph, &current.boxes);
            let own = absolute[*leaf].clone();
            let parent = parents[leaf].map(|p| (absolute[p].clone(), current.boxes[p].clone()));
            let mut moves: Vec<SearchMove> = Vec::new();
            let centres: Vec<(f64, f64)> = neighbours
                .get(leaf)
                .into_iter()
                .flatten()
                .filter_map(|other| absolute.get(*other))
                .map(|r| (r.x + r.width / 2., r.y + r.height / 2.))
                .collect();
            let mut targets: Vec<(f64, f64)> = centres
                .iter()
                .flat_map(|(cx, cy)| [(cx - own.width / 2., own.y), (own.x, cy - own.height / 2.)])
                .collect();
            targets.stable_sort_by(|a, b| {
                ((a.0 - own.x).abs() + (a.1 - own.y).abs())
                    .total_cmp(&((b.0 - own.x).abs() + (b.1 - own.y).abs()))
                    .then_with(|| a.0.total_cmp(&b.0))
                    .then_with(|| a.1.total_cmp(&b.1))
            });
            targets.dedup_by(|a, b| (a.0 - b.0).abs() < EPS && (a.1 - b.1).abs() < EPS);
            for target in targets.into_iter().take(6) {
                moves.push((vec![*leaf], target, None));
            }
            let mut siblings: Vec<&str> = leaves
                .iter()
                .copied()
                .filter(|other| {
                    other != leaf
                        && parents[other] == parents[leaf]
                        && !snapshot.options.pins.contains_key(*other)
                })
                .collect();
            siblings.stable_sort_by(|a, b| {
                let da = (absolute[*a].x - own.x).abs() + (absolute[*a].y - own.y).abs();
                let db = (absolute[*b].x - own.x).abs() + (absolute[*b].y - own.y).abs();
                da.total_cmp(&db).then_with(|| a.cmp(b))
            });
            for other in siblings.into_iter().take(3) {
                let target = (absolute[other].x, absolute[other].y);
                moves.push((vec![*leaf, other], target, Some((own.x, own.y))));
            }
            for (moved, target, partner_target) in moves {
                if spent >= budget || stop() {
                    break;
                }
                let mut boxes = current.boxes.clone();
                let mut placed = true;
                {
                    let mut place = |id: &str, x: f64, y: f64| {
                        let size = absolute[id].clone();
                        let (mut x, mut y) = (x, y);
                        let (ox, oy) = match &parent {
                            Some((origin, container)) => {
                                let (min_x, max_x) = (
                                    origin.x + 12.,
                                    origin.x + container.width - 12. - size.width,
                                );
                                let (min_y, max_y) = (
                                    origin.y + 36.,
                                    origin.y + container.height - 12. - size.height,
                                );
                                if max_x < min_x || max_y < min_y {
                                    placed = false;
                                    return;
                                }
                                x = x.clamp(min_x, max_x);
                                y = y.clamp(min_y, max_y);
                                // With a placement grid, moves land on grid lines or are rejected.
                                if grid > 0. {
                                    let (gx, gy) =
                                        ((x / grid).round() * grid, (y / grid).round() * grid);
                                    if gx < min_x || gx > max_x || gy < min_y || gy > max_y {
                                        placed = false;
                                        return;
                                    }
                                    x = gx;
                                    y = gy;
                                }
                                (origin.x, origin.y)
                            }
                            None => (0., 0.),
                        };
                        let rect = boxes.get_mut(id).expect("moved box");
                        rect.x = x - ox;
                        rect.y = y - oy;
                    };
                    place(moved[0], target.0, target.1);
                    if let (Some(partner), Some((px, py))) = (moved.get(1), partner_target) {
                        place(partner, px, py);
                    }
                }
                if !placed || same_boxes(&boxes, &current.boxes) {
                    continue;
                }
                spent += 1;
                let Some(candidate) =
                    local_candidate(&current, &boxes, &moved, stop, search, &port_context)
                else {
                    continue;
                };
                let Ok(key) = published_key(&candidate) else {
                    continue;
                };
                if !is_ineligible_geometry(
                    &candidate.geometry_issues,
                    &candidate.graph,
                    &candidate.options.container_sizing,
                ) && improves(&key, &best_key)
                {
                    best_key = key;
                    current = candidate;
                    improved = true;
                    break;
                }
            }
        }
    }
    // Local moves leave untouched routes as they were; one full re-route can still improve them.
    if let Some(full) = (!stop())
        .then(|| assemble_with(&current, &current.boxes, 0., stop, search, &port_context))
        .flatten()
    {
        if let Ok(key) = published_key(&full) {
            if !is_ineligible_geometry(
                &full.geometry_issues,
                &full.graph,
                &full.options.container_sizing,
            ) && improves(&key, &best_key)
            {
                current = full;
            }
        }
    }
    current.optimization = None;
    Ok((current, spent))
}

/// `assemble` with a crossing cost for the channel router (see `FLAT_CROSSING_COST`); zero is the normal search.
/// `None` when the boxes are unusable, or when `stop` fires during routing (no partial routes are returned).
fn assemble_with(
    base: &Snapshot,
    boxes: &BTreeMap<String, Rect>,
    crossing: f64,
    stop: &dyn Fn() -> bool,
    search: &mut arqlet_routing::channel::SearchCounters,
    port_context: &ports::PortContext<'_>,
) -> Option<Snapshot> {
    let graph = &base.graph;
    let rects = absolute_all(graph, boxes);
    let routing_started = stage_timer_start();
    let routed_result = if base.options.routing_engine == RoutingEngine::Channel {
        best_channel_routes(
            graph,
            boxes,
            &base.options,
            false,
            crossing,
            Selection::Shared,
            search,
            stop,
            port_context,
        )
    } else {
        let initial = route(graph, boxes, &base.options, search, port_context);
        arqlet_routing::improve_until_counted(
            graph,
            &rects,
            &initial,
            routing_params(&base.options),
            stop,
            search,
        )
    };
    search.routing_nanos = search
        .routing_nanos
        .saturating_add(elapsed_nanos(routing_started));
    let routed = routed_result.ok()?;
    let mut candidate = base.clone();
    candidate.boxes = boxes.clone();
    candidate.routes = routed;
    finish_routes(&mut candidate, true);
    candidate.geometry_issues =
        arqlet_scene::validate_geometry(graph, boxes, arqlet_scene::GeometryRules::default());
    candidate.layout_version = base.layout_version + 1;
    labels::decorate(&mut candidate);
    Some(candidate)
}

/// Candidate for one moved leaf. Only the leaf's edges and the routes that touch its old or new
/// position are re-searched; other routes stay fixed. Bundled views use the full re-route, because
/// members must follow their leaders.
/// The edges a change of the `moved` nodes can affect: every edge incident to a moved node, and every route that
/// touches a moved node's old or new box. A route that a node leaves or enters is therefore included. Absolute
/// rectangles (`old`, `new`) describe the placement before and after the change.
fn affected_edges(
    graph: &Graph,
    routes: &[Route],
    old: &BTreeMap<String, Rect>,
    new: &BTreeMap<String, Rect>,
    moved: &[&str],
) -> BTreeSet<String> {
    let mut affected: BTreeSet<String> = graph
        .edges
        .iter()
        .filter(|e| {
            e.target.is_some()
                && moved
                    .iter()
                    .any(|m| e.source == *m || e.target.as_deref() == Some(*m))
        })
        .map(|e| e.id.clone())
        .collect();
    for route in routes {
        if moved
            .iter()
            .any(|m| arqlet_routing::hits(route, &old[*m]) || arqlet_routing::hits(route, &new[*m]))
        {
            affected.insert(route.id.clone());
        }
    }
    affected
}

/// Edges whose port positions change when `boxes` replaces the snapshot's boxes. Port sides and orders depend on the
/// peers' positions, so a move can shift ports of edges that are not incident to the moved node.
fn port_changed_edges(
    base: &Snapshot,
    boxes: &BTreeMap<String, Rect>,
    port_context: &ports::PortContext<'_>,
) -> BTreeSet<String> {
    let options = &base.options;
    let positions = |resolved: Vec<ResolvedPort>| -> BTreeMap<(String, String), (f64, f64)> {
        resolved
            .into_iter()
            .map(|p| ((p.edge_id, p.endpoint), (p.position.x, p.position.y)))
            .collect()
    };
    let before = positions(port_context.resolve_with(
        &base.boxes,
        options.port_placement,
        options.min_port_spacing,
        &options.rows_in_use(),
        options.row_port_order,
    ));
    let after = positions(port_context.resolve_with(
        boxes,
        options.port_placement,
        options.min_port_spacing,
        &options.rows_in_use(),
        options.row_port_order,
    ));
    after
        .iter()
        .filter(|(key, pos)| {
            !before
                .get(*key)
                .is_some_and(|old| (old.0 - pos.0).abs() < EPS && (old.1 - pos.1).abs() < EPS)
        })
        .map(|(key, _)| key.0.clone())
        .collect()
}

/// The bounding box of a polyline, widened by one unit so that a straight run has an interior.
fn bounding_box(points: &[Point]) -> Option<Rect> {
    let first = points.first()?;
    let (mut min_x, mut max_x, mut min_y, mut max_y) = (first.x, first.x, first.y, first.y);
    for p in points {
        min_x = min_x.min(p.x);
        max_x = max_x.max(p.x);
        min_y = min_y.min(p.y);
        max_y = max_y.max(p.y);
    }
    Some(Rect {
        x: min_x - 1.,
        y: min_y - 1.,
        width: max_x - min_x + 2.,
        height: max_y - min_y + 2.,
    })
}

/// True when every segment of the route is horizontal or vertical.
fn is_orthogonal(route: &Route) -> bool {
    route
        .points
        .windows(2)
        .all(|w| (w[0].x - w[1].x).abs() < EPS || (w[0].y - w[1].y).abs() < EPS)
}

/// The channel router's local transaction: the affected edges, and the edges whose ports moved, are re-routed around
/// the unchanged routes, which keep their geometry. `None` when the router is stopped, a fixed route cannot be placed,
/// or the composed result is invalid; the caller then re-routes completely.
fn local_channel_candidate(
    base: &Snapshot,
    boxes: &BTreeMap<String, Rect>,
    moved: &[&str],
    stop: &dyn Fn() -> bool,
    search: &mut arqlet_routing::channel::SearchCounters,
    port_context: &ports::PortContext<'_>,
) -> Option<Snapshot> {
    let graph = &base.graph;
    let old = absolute_all(graph, &base.boxes);
    let new = absolute_all(graph, boxes);
    let mut changed = affected_edges(graph, &base.routes, &old, &new, moved);
    changed.extend(port_changed_edges(base, boxes, port_context));
    // A route that is not axis-aligned is the router's direct fallback for an edge it could not place (an explicit
    // conflict). It is re-routed with the others instead of being kept as fixed geometry.
    changed.extend(
        base.routes
            .iter()
            .filter(|route| !is_orthogonal(route))
            .map(|route| route.id.clone()),
    );
    // Escalation: when the composed result has a hard geometry problem, the fixed routes that run through the new
    // placement are released (they become changed) and the set is routed again. Bounded by ESCALATION_ROUNDS; after
    // that the caller falls back to a complete re-route.
    for round in 0..=ESCALATION_ROUNDS {
        let fixed: Vec<Route> = base
            .routes
            .iter()
            .filter(|route| !changed.contains(&route.id))
            .cloned()
            .collect();
        let mut fresh: BTreeMap<String, Route> = channel_subset_routes(
            graph,
            boxes,
            &base.options,
            &changed,
            &fixed,
            search,
            stop,
            port_context,
        )
        .ok()??
        .into_iter()
        .map(|route| (route.id.clone(), route))
        .collect();
        let mut routes = Vec::with_capacity(base.routes.len());
        for route in &base.routes {
            if changed.contains(&route.id) {
                routes.push(fresh.remove(&route.id)?);
            } else {
                routes.push(route.clone());
            }
        }
        let mut candidate = base.clone();
        candidate.boxes = boxes.clone();
        candidate.routes = routes;
        finish_routes(&mut candidate, true);
        candidate.geometry_issues =
            arqlet_scene::validate_geometry(graph, boxes, arqlet_scene::GeometryRules::default());
        if candidate.geometry_issues.is_empty() {
            candidate.layout_version = base.layout_version + 1;
            labels::decorate(&mut candidate);
            return Some(candidate);
        }
        if round == ESCALATION_ROUNDS {
            break;
        }
        // Region around the conflict: fixed routes that run through the bounding box of a re-routed edge. Those are
        // the routes whose corridors the re-routed edge competes for; releasing them lets the router move them too.
        let regions: Vec<Rect> = candidate
            .routes
            .iter()
            .filter(|route| changed.contains(&route.id))
            .filter_map(|route| bounding_box(&route.points))
            .collect();
        let released: Vec<String> = fixed
            .iter()
            .filter(|route| {
                regions
                    .iter()
                    .any(|region| arqlet_routing::hits(route, region))
            })
            .map(|route| route.id.clone())
            .collect();
        if released.is_empty() {
            break;
        }
        changed.extend(released);
    }
    None
}

/// How many times a local transaction releases conflicting fixed routes before it gives up (explicit fallback).
const ESCALATION_ROUNDS: usize = 2;

/// Provisional (drag preview): `base` with `node` at `at` (in its parent's frame), and the routes the move touches routed
/// again around the rest of the drawing, which stays as it was: the node's edges and every route that runs into its old or
/// new box (`local_candidate`). For the steps of a drag on a single-pass drawing, which only show where the node would go;
/// the drop lays the view out. The layout version is the next of `base`; nothing else of the snapshot changes.
pub fn preview_move(base: &Snapshot, node: &str, at: &Point) -> Snapshot {
    let mut boxes = base.boxes.clone();
    let Some(rect) = boxes.get_mut(node) else {
        return base.clone();
    };
    rect.x = at.x;
    rect.y = at.y;
    let port_context = ports::PortContext::new(&base.graph)
        .with_flow_sides(base.options.layered_construction)
        .with_names(&base.options)
        .with_grid_cells(&base.organic_grids)
        .with_loop_space(base.options.loop_space);
    let mut search = arqlet_routing::channel::SearchCounters::default();
    local_candidate(base, &boxes, &[node], &|| false, &mut search, &port_context).unwrap_or_else(
        || {
            let mut moved = base.clone();
            moved.boxes = boxes;
            moved.layout_version = base.layout_version + 1;
            moved
        },
    )
}

fn local_candidate(
    base: &Snapshot,
    boxes: &BTreeMap<String, Rect>,
    moved: &[&str],
    stop: &dyn Fn() -> bool,
    search: &mut arqlet_routing::channel::SearchCounters,
    port_context: &ports::PortContext<'_>,
) -> Option<Snapshot> {
    if base.options.routing_engine == RoutingEngine::Channel
        && base.options.bundling != Bundling::Complete
    {
        if let Some(candidate) =
            local_channel_candidate(base, boxes, moved, stop, search, port_context)
        {
            return Some(candidate);
        }
    }
    if base.options.bundling == Bundling::Complete
        || base.options.routing_engine == RoutingEngine::Channel
    {
        // The explicit fallback: a complete re-route, used only when the local transaction cannot place its routes.
        return assemble_with(base, boxes, 0., stop, search, port_context);
    }
    let graph = &base.graph;
    let old = absolute_all(graph, &base.boxes);
    let new = absolute_all(graph, boxes);
    let changed = affected_edges(graph, &base.routes, &old, &new, moved);
    let fresh: BTreeMap<String, Route> = route(graph, boxes, &base.options, search, port_context)
        .into_iter()
        .map(|r| (r.id.clone(), r))
        .collect();
    let mut routes = base.routes.clone();
    for route in routes.iter_mut() {
        if let Some(initial) = fresh.get(&route.id).filter(|_| changed.contains(&route.id)) {
            *route = initial.clone();
        }
    }
    let routes = arqlet_routing::improve_subset_counted(
        graph,
        &new,
        &routes,
        &changed,
        routing_params(&base.options),
        search,
    );
    let mut candidate = base.clone();
    candidate.boxes = boxes.clone();
    candidate.routes = routes;
    finish_routes(&mut candidate, true);
    candidate.geometry_issues =
        arqlet_scene::validate_geometry(graph, boxes, arqlet_scene::GeometryRules::default());
    candidate.layout_version = base.layout_version + 1;
    labels::decorate(&mut candidate);
    Some(candidate)
}

/// True when two box maps place every node at the same position.
fn same_boxes(a: &BTreeMap<String, Rect>, b: &BTreeMap<String, Rect>) -> bool {
    a.len() == b.len()
        && a.iter().all(|(id, r)| {
            b.get(id)
                .is_some_and(|o| (o.x - r.x).abs() < EPS && (o.y - r.y).abs() < EPS)
        })
}

fn same_box_geometries(a: &BTreeMap<String, Rect>, b: &BTreeMap<String, Rect>) -> bool {
    a.len() == b.len()
        && a.iter().all(|(id, r)| {
            b.get(id).is_some_and(|o| {
                r.x.to_bits() == o.x.to_bits()
                    && r.y.to_bits() == o.y.to_bits()
                    && r.width.to_bits() == o.width.to_bits()
                    && r.height.to_bits() == o.height.to_bits()
            })
        })
}

#[cfg(test)]
mod round_tests {
    use super::*;

    /// Every congestion round is a complete candidate: one route per drawn edge, in each round. While round
    /// selection is off, the published routes are the last round.
    #[test]
    fn channel_rounds_are_complete_candidates() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../packages/viewer/fixtures/state-tcp.snapshot.json");
        let snapshot: Snapshot =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let port_context = ports::PortContext::new(&snapshot.graph);
        let rounds = channel_rounds(
            &snapshot.graph,
            &snapshot.boxes,
            &snapshot.options,
            0.,
            arqlet_routing::channel::Selection::Shared,
            &mut Default::default(),
            &|| false,
            &port_context,
        )
        .expect(UNINTERRUPTED);
        let drawn: BTreeSet<&str> = snapshot
            .graph
            .edges
            .iter()
            .filter(|e| e.target.is_some())
            .map(|e| e.id.as_str())
            .collect();
        assert_eq!(rounds.len(), arqlet_routing::channel::ROUNDS);
        for round in &rounds {
            let ids: BTreeSet<&str> = round.iter().map(|r| r.id.as_str()).collect();
            assert_eq!(ids, drawn, "a round holds one route per drawn edge");
        }
        let published = best_channel_routes(
            &snapshot.graph,
            &snapshot.boxes,
            &snapshot.options,
            false,
            0.,
            Selection::Shared,
            &mut Default::default(),
            &|| false,
            &port_context,
        )
        .expect(UNINTERRUPTED);
        assert_eq!(
            serde_json::to_value(&published).unwrap(),
            serde_json::to_value(rounds.last().unwrap()).unwrap()
        );
    }

    /// A candidate that cannot be measured has no key: it is never scored as if it were empty.
    #[test]
    fn an_unmeasurable_candidate_has_no_key() {
        let drawing = arqlet_scene::metrics::Drawing {
            nodes: vec![arqlet_scene::metrics::DrawNode {
                corners: None,
                id: "a".into(),
                parent_id: Some("missing".into()),
                container: false,
                x: 0.,
                y: 0.,
                width: 20.,
                height: 20.,
                shape: Default::default(),
            }],
            edges: vec![],
            track_spacing: 6.,
            buses: Vec::new(),
        };
        assert!(conflict_key(
            &drawing,
            &DEFAULT_OBJECTIVES,
            (0, 0.),
            arqlet_scene::metrics::HUG_MARGIN
        )
        .is_err());
    }

    /// The key follows the configured objective order, so reordering the objectives reorders the key.
    #[test]
    fn the_key_follows_the_configured_objective_order() {
        let drawing = arqlet_scene::metrics::Drawing {
            nodes: vec![],
            edges: vec![],
            track_spacing: 6.,
            buses: Vec::new(),
        };
        let by_cost = conflict_key(
            &drawing,
            &[Objective::Cost, Objective::EdgeNodeHits],
            (0, 0.),
            arqlet_scene::metrics::HUG_MARGIN,
        )
        .unwrap();
        let by_hits = conflict_key(
            &drawing,
            &[Objective::EdgeNodeHits, Objective::Cost],
            (0, 0.),
            arqlet_scene::metrics::HUG_MARGIN,
        )
        .unwrap();
        assert_eq!(by_cost.len(), 2);
        assert_eq!(by_hits, vec![by_cost[1], by_cost[0]]);
    }
}

#[cfg(test)]
mod pin_tests {
    use super::*;

    fn node(id: &str, parent: Option<&str>) -> Node {
        Node {
            apex: Default::default(),
            points: None,
            id: id.into(),
            kind: "symbol".into(),
            label: id.into(),
            parent_id: parent.map(String::from),
            shape: Default::default(),
        }
    }

    #[test]
    fn a_corridor_with_two_routes_is_widened_by_one_track() {
        // Two stacked leaves inside `c`: the gap between them is 24 (2 x margin 12 exactly). Two routes run through
        // it, so the corridor needs 2 x 12 + 1 x 6 = 30, an extra 6. A corridor with one route keeps its gap.
        let graph = graph(vec![
            node("c", None),
            node("a", Some("c")),
            node("b", Some("c")),
        ]);
        let boxes = BTreeMap::from([
            (
                "c".to_string(),
                Rect {
                    x: 0.,
                    y: 0.,
                    width: 200.,
                    height: 200.,
                },
            ),
            (
                "a".to_string(),
                Rect {
                    x: 10.,
                    y: 10.,
                    width: 50.,
                    height: 30.,
                },
            ),
            (
                "b".to_string(),
                Rect {
                    x: 10.,
                    y: 64.,
                    width: 50.,
                    height: 30.,
                },
            ),
        ]);
        let through =
            |id: &str, y: f64| Route::new(id, vec![Point { x: 0., y }, Point { x: 80., y }]);
        let options = LayoutOptions::default();
        // Two routes on tracks of their own: the corridor needs one track more than it has.
        let two = corridor_gaps(
            &graph,
            &boxes,
            &[through("r1", 50.), through("r2", 56.)],
            &options,
        );
        assert_eq!(two.get(&("a".to_string(), "b".to_string())), Some(&6.));
        assert_eq!(two.get(&("b".to_string(), "a".to_string())), Some(&6.));
        let one = corridor_gaps(&graph, &boxes, &[through("r1", 54.)], &options);
        assert!(one.is_empty(), "one route fits the corridor as placed");
        // Two routes on one line overlap: the corridor also keeps a spare track so the next routing can move them apart.
        let overlapping = corridor_gaps(
            &graph,
            &boxes,
            &[through("r1", 54.), through("r2", 54.)],
            &options,
        );
        assert_eq!(
            overlapping.get(&("a".to_string(), "b".to_string())),
            Some(&12.)
        );
    }

    fn graph(nodes: Vec<Node>) -> Graph {
        Graph {
            default_direction: DirectionConstraint::Fixed(Orientation::Lr),
            container_directions: BTreeMap::new(),
            default_strategy: Default::default(),
            container_strategies: Default::default(),
            default_routing: Default::default(),
            container_routing: Default::default(),
            nodes: nodes.into(),
            edges: vec![].into(),
            ports: vec![],
            edge_ports: vec![],
            buses: Vec::new(),
            memberships: Default::default(),
        }
    }

    fn pinned(pins: &[(&str, f64, f64)]) -> LayoutOptions {
        let mut options = LayoutOptions::default();
        for (id, x, y) in pins {
            options.pins.insert((*id).into(), Point { x: *x, y: *y });
        }
        options
    }

    /// The shadow evaluation is reproducible and scores the maximum when nothing is drawn.
    #[test]
    fn shadow_evaluation_is_reproducible_and_maximal_without_edges() {
        let graph = graph(vec![node("a", None), node("b", None)]);
        let snapshot = compute(&graph, None, &BTreeSet::new(), &LayoutOptions::default()).unwrap();
        let first = shadow_evaluation(&snapshot).unwrap();
        assert_eq!(first, shadow_evaluation(&snapshot).unwrap());
        assert_eq!(first.total, 100_000_000);
    }

    /// A routed edge gives finite utilities in 0..=1 for every term.
    #[test]
    fn shadow_evaluation_of_a_routed_edge_is_finite() {
        let mut graph = graph(vec![node("a", None), node("b", None)]);
        graph.edges.push(Edge {
            id: "e".into(),
            kind: "flow".into(),
            source: "a".into(),
            target: Some("b".into()),
            weight: None,
        });
        let snapshot = compute(&graph, None, &BTreeSet::new(), &LayoutOptions::default()).unwrap();
        let eval = shadow_evaluation(&snapshot).unwrap();
        assert!(eval
            .terms
            .iter()
            .all(|t| t.utility.is_finite() && (0. ..=1.).contains(&t.utility)));
        assert!(eval.total > 0);
    }

    #[test]
    fn a_pinned_root_leaf_keeps_its_position() {
        let graph = graph(vec![node("a", None), node("b", None)]);
        let snapshot = compute(
            &graph,
            None,
            &BTreeSet::new(),
            &pinned(&[("a", 300., 100.)]),
        )
        .unwrap();
        let a = snapshot.boxes["a"].clone();
        assert_eq!((a.x, a.y), (300., 100.));
    }

    #[test]
    fn a_pinned_child_is_placed_in_its_container_frame() {
        let graph = graph(vec![
            node("p", None),
            node("x", Some("p")),
            node("y", Some("p")),
        ]);
        let options = pinned(&[("x", 20., 40.)]);
        let snapshot = compute(&graph, None, &BTreeSet::new(), &options).unwrap();
        let container = absolute(&snapshot.graph, &snapshot.boxes, "p");
        let child = absolute(&snapshot.graph, &snapshot.boxes, "x");
        assert_eq!((child.x - container.x, child.y - container.y), (20., 40.));
    }

    #[test]
    fn a_pinned_container_keeps_its_place_and_lays_out_its_children_inside() {
        let graph = graph(vec![
            node("p", None),
            node("q", Some("p")),
            node("x", Some("q")),
            node("y", Some("q")),
            node("z", Some("p")),
        ]);
        let options = pinned(&[("p", 400., 120.), ("q", 30., 200.)]);
        let snapshot = compute(&graph, None, &BTreeSet::new(), &options).unwrap();
        let p = snapshot.boxes["p"].clone();
        let q = snapshot.boxes["q"].clone();
        assert_eq!((p.x, p.y), (400., 120.));
        assert_eq!((q.x, q.y), (30., 200.), "the pin is in the parent's frame");
        let outer = absolute(&snapshot.graph, &snapshot.boxes, "q");
        for child in ["x", "y"] {
            let inner = absolute(&snapshot.graph, &snapshot.boxes, child);
            assert!(inner.x >= outer.x && inner.x + inner.width <= outer.x + outer.width);
            assert!(inner.y >= outer.y && inner.y + inner.height <= outer.y + outer.height);
        }
    }

    #[test]
    fn the_container_grows_to_contain_a_pinned_child() {
        let graph = graph(vec![node("p", None), node("x", Some("p"))]);
        let options = pinned(&[("x", 900., 700.)]);
        let snapshot = compute(&graph, None, &BTreeSet::new(), &options).unwrap();
        let container = absolute(&snapshot.graph, &snapshot.boxes, "p");
        let child = absolute(&snapshot.graph, &snapshot.boxes, "x");
        assert!(child.x + child.width <= container.x + container.width);
        assert!(child.y + child.height <= container.y + container.height);
    }

    #[test]
    fn a_free_sibling_moves_out_of_the_way_of_a_pin() {
        let graph = graph(vec![
            node("p", None),
            node("x", Some("p")),
            node("y", Some("p")),
        ]);
        let free = compute(&graph, None, &BTreeSet::new(), &LayoutOptions::default()).unwrap();
        let spot = free.boxes["y"].clone();
        let options = pinned(&[("x", spot.x, spot.y)]);
        let snapshot = compute(&graph, None, &BTreeSet::new(), &options).unwrap();
        let x = snapshot.boxes["x"].clone();
        let y = snapshot.boxes["y"].clone();
        assert_eq!((x.x, x.y), (spot.x, spot.y));
        let apart = x.x + x.width + PIN_CLEARANCE <= y.x
            || y.x + y.width + PIN_CLEARANCE <= x.x
            || x.y + x.height + PIN_CLEARANCE <= y.y
            || y.y + y.height + PIN_CLEARANCE <= x.y;
        assert!(apart, "the free sibling keeps the clearance from the pin");
    }

    #[test]
    fn the_placement_search_never_moves_a_pinned_leaf() {
        let graph = graph(vec![node("a", None), node("b", None), node("c", None)]);
        let options = pinned(&[("a", 300., 100.)]);
        let snapshot = compute(&graph, None, &BTreeSet::new(), &options).unwrap();
        let searched = search_placement(&snapshot, 200).unwrap();
        assert_eq!(searched.boxes["a"].x, 300.);
        assert_eq!(searched.boxes["a"].y, 100.);
    }
}

#[cfg(test)]
mod cross_check_tests {
    use super::*;

    /// The engine's quality values and the shared metric (version 3) must agree on the four conflict counts they both
    /// report. Where they differ, the placement search compares on the published key instead (see
    /// `search_placement_until`); a new difference fails here.
    #[test]
    fn engine_quality_agrees_with_the_shared_metric() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let graphs = [
            root.join("examples/fixtures/congestion-trap.json"),
            root.join("examples/fixtures/small.json"),
            root.join("benchmarks/inputs/state-tcp.json"),
            root.join("benchmarks/inputs/uml-class.json"),
        ];
        for path in graphs {
            let graph: Graph =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            let snapshot =
                compute(&graph, None, &BTreeSet::new(), &LayoutOptions::default()).unwrap();
            let engine = quality_with(&snapshot, &snapshot, &DEFAULT_OBJECTIVES);
            // The engine counts near-node pairs within the clearance of the options (the default requires one).
            let metric = arqlet_scene::metrics::measure_with_clearance(
                &published_drawing(&snapshot),
                clearance(&snapshot.options),
            )
            .unwrap();
            let name = path.display().to_string();
            assert_eq!(
                engine.edge_node_hits,
                metric.line_node_hits + metric.container_traversals,
                "node hits: {name}"
            );
            assert_eq!(
                engine.shared_route_pairs, metric.shared_line_pairs,
                "shared lines: {name}"
            );
            // The engine counts route pairs; the published key counts crossing points (see `conflict_key`).
            assert_eq!(
                engine.routed_crossings,
                metric.crossing_pairs + metric.shared_endpoint_crossing_pairs,
                "crossing pairs: {name}"
            );
            assert_eq!(
                engine.near_node_segments, metric.hug_pairs,
                "hugging: {name}"
            );
        }
    }
}

#[cfg(test)]
mod pin_diagnostic_tests {
    use super::*;

    #[test]
    fn a_pin_on_a_node_outside_the_view_is_reported_not_dropped() {
        let graph = Graph {
            default_direction: DirectionConstraint::Fixed(Orientation::Lr),
            container_directions: BTreeMap::new(),
            default_strategy: Default::default(),
            container_strategies: Default::default(),
            default_routing: Default::default(),
            container_routing: Default::default(),
            nodes: vec![Node {
                apex: Default::default(),
                points: None,
                id: "a".into(),
                kind: "symbol".into(),
                label: "a".into(),
                parent_id: None,
                shape: Default::default(),
            }]
            .into(),
            edges: vec![].into(),
            ports: vec![],
            edge_ports: vec![],
            buses: Vec::new(),
            memberships: Default::default(),
        };
        let mut options = LayoutOptions::default();
        options.pins.insert("gone".into(), Point { x: 1., y: 1. });
        let snapshot = compute(&graph, None, &BTreeSet::new(), &options).unwrap();
        assert_eq!(
            snapshot.routing_issues,
            vec!["Pin on gone has no effect: the node is not in the visible view".to_string()]
        );
    }
}

/// Experiment (A4b, flat region): node positions from the Chrobak–Payne grid of the skeleton, then constrained
/// compaction. Each corridor starts at its grid spacing and shrinks toward its demand minimum; a shrink is kept only
/// if the complete candidate (routes, ports, labels, validation) is geometrically valid, keeps every node's port order
/// equal to the drawn rotation, and has a strictly smaller published key. The key order decides; length comes last.
/// Only for flat, biconnected views; off by default (option `flatRegion`).
pub fn flat_candidate(base: &Snapshot) -> Result<Option<Snapshot>, String> {
    flat_candidate_until(base, &|| false, &mut Default::default())
}

/// `flat_candidate` with checkpoints: `Ok(None)` when `stop` fires; the compaction never returns a partial drawing.
/// The channel router's work for every trial is accumulated in `search`.
pub fn flat_candidate_until(
    base: &Snapshot,
    stop: &dyn Fn() -> bool,
    search: &mut arqlet_routing::channel::SearchCounters,
) -> Result<Option<Snapshot>, String> {
    let graph = &base.graph;
    let port_context = ports::PortContext::new(graph)
        .with_flow_sides(base.options.layered_construction)
        .with_names(&base.options)
        .with_grid_cells(&base.organic_grids);
    if graph.nodes.iter().any(|n| n.parent_id.is_some()) {
        return Ok(None);
    }
    let index: BTreeMap<&str, usize> = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();
    let mut edges = Vec::new();
    for edge in &graph.edges {
        if let Some(target) = edge.target.as_deref() {
            edges.push((index[edge.source.as_str()], index[target]));
        }
    }
    let (skeleton, _) = arqlet_topology::graph::Graph::from_edges(graph.nodes.len(), &edges)
        .map_err(|e| e.to_string())?;
    let drawing = match arqlet_topology::draw(&skeleton) {
        Ok(drawing) => drawing,
        Err(arqlet_topology::TopologyError::NotBiconnected)
        | Err(arqlet_topology::TopologyError::NonPlanar) => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let sizes: Vec<(f64, f64)> = graph
        .nodes
        .iter()
        .map(|n| (base.boxes[&n.id].width, base.boxes[&n.id].height))
        .collect();
    let ids: Vec<String> = graph.nodes.iter().map(|n| n.id.clone()).collect();
    let grid = CorridorGrid::new(&drawing.positions, &sizes, &ids);
    let mut angular = base.clone();
    angular.options.port_placement = PortPlacement::Angular;
    let mut cw = grid.start_cols.clone();
    let mut rh = grid.start_rows.clone();
    let check = |candidate: &Snapshot| -> Option<Vec<i64>> {
        if is_ineligible_geometry(
            &candidate.geometry_issues,
            &candidate.graph,
            &candidate.options.container_sizing,
        ) || !ports::overflowing_sides(
            &candidate.graph,
            &candidate.boxes,
            candidate.options.min_port_spacing,
            &candidate.options.rows_in_use(),
        )
        .is_empty()
            || port_rotation_ok(candidate, &drawing.positions, &skeleton, &ids).is_err()
        {
            return None;
        }
        published_key(candidate).ok()
    };
    if stop() {
        return Ok(None);
    }
    let start = assemble_with(
        &angular,
        &grid.boxes(&cw, &rh),
        FLAT_CROSSING_COST,
        stop,
        search,
        &port_context,
    )
    .ok_or("flat candidate: start is unusable")?;
    let mut best_key =
        check(&start).ok_or("flat candidate: start violates the rotation or geometry")?;
    let mut best = start;
    let mut improved = true;
    let mut passes = 0;
    while improved && passes < FLAT_PASSES {
        improved = false;
        passes += 1;
        for vertical in [false, true] {
            let count = if vertical { rh.len() } else { cw.len() };
            for k in 0..count {
                let floor = if vertical {
                    grid.row_min[k]
                } else {
                    grid.col_min[k]
                };
                let width = if vertical { rh[k] } else { cw[k] };
                let mut step = width - floor;
                while step > FLAT_STEP {
                    if stop() {
                        return Ok(None);
                    }
                    let trial = width - step;
                    if vertical {
                        rh[k] = trial;
                    } else {
                        cw[k] = trial;
                    }
                    let accepted = assemble_with(
                        &angular,
                        &grid.boxes(&cw, &rh),
                        FLAT_CROSSING_COST,
                        stop,
                        search,
                        &port_context,
                    )
                    .and_then(|candidate| check(&candidate).map(|key| (candidate, key)))
                    .filter(|(_, key)| improves(key, &best_key));
                    if let Some((candidate, key)) = accepted {
                        best = candidate;
                        best_key = key;
                        improved = true;
                        break;
                    }
                    if vertical {
                        rh[k] = width;
                    } else {
                        cw[k] = width;
                    }
                    step /= 2.;
                }
            }
        }
    }
    Ok(Some(best))
}

/// Cost of a route step onto a point that another route passes through, in the flat-region experiment.
const FLAT_CROSSING_COST: f64 = 200.0;

/// Smallest corridor width, in layout units. Zero: the compaction may close a corridor completely; every shrink is
/// still checked against the complete candidate (validity, rotation, key), so no crossing or hugging is added.
const FLAT_MARGIN: f64 = 0.;

/// Layout units per grid step before compaction; the corridors shrink from here.
const FLAT_UNIT: f64 = 240.;

/// Compaction passes over all corridors, and the smallest shrink tried (layout units).
const FLAT_PASSES: usize = 8;
const FLAT_STEP: f64 = 1.;

/// The corridor structure of a grid drawing: used columns and rows in order, the nodes of each, and the widths of
/// the corridors between them (their starting widths and minima).
struct CorridorGrid {
    col_of: Vec<usize>,
    row_of: Vec<usize>,
    col_width: Vec<f64>,
    row_height: Vec<f64>,
    col_min: Vec<f64>,
    row_min: Vec<f64>,
    start_cols: Vec<f64>,
    start_rows: Vec<f64>,
    sizes: Vec<(f64, f64)>,
    ids: Vec<String>,
}

impl CorridorGrid {
    fn new(positions: &[(i64, i64)], sizes: &[(f64, f64)], ids: &[String]) -> Self {
        let mut cols: Vec<i64> = positions.iter().map(|p| p.0).collect();
        cols.sort_unstable();
        cols.dedup();
        let mut rows: Vec<i64> = positions.iter().map(|p| p.1).collect();
        rows.sort_unstable();
        rows.dedup();
        let col_of: Vec<usize> = positions
            .iter()
            .map(|p| cols.binary_search(&p.0).unwrap_or(0))
            .collect();
        let row_of: Vec<usize> = positions
            .iter()
            .map(|p| rows.binary_search(&p.1).unwrap_or(0))
            .collect();
        let mut col_width = vec![0.0f64; cols.len()];
        let mut row_height = vec![0.0f64; rows.len()];
        for v in 0..positions.len() {
            col_width[col_of[v]] = col_width[col_of[v]].max(sizes[v].0);
            row_height[row_of[v]] = row_height[row_of[v]].max(sizes[v].1);
        }
        Self {
            col_of,
            row_of,
            col_width,
            row_height,
            col_min: vec![FLAT_MARGIN; cols.len().saturating_sub(1)],
            row_min: vec![FLAT_MARGIN; rows.len().saturating_sub(1)],
            start_cols: cols
                .windows(2)
                .map(|w| (w[1] - w[0]) as f64 * FLAT_UNIT)
                .collect(),
            start_rows: rows
                .windows(2)
                .map(|w| (w[1] - w[0]) as f64 * FLAT_UNIT)
                .collect(),
            sizes: sizes.to_vec(),
            ids: ids.to_vec(),
        }
    }

    /// Boxes for corridor widths `cw` (between used columns) and `rh` (between used rows). Each column (row) is as wide
    /// (tall) as its widest node; nodes are centred in their column and row.
    fn boxes(&self, cw: &[f64], rh: &[f64]) -> BTreeMap<String, Rect> {
        let place = |widths: &[f64], gaps: &[f64]| -> Vec<f64> {
            let mut out = Vec::with_capacity(widths.len());
            let mut x = 0.0;
            for (i, w) in widths.iter().enumerate() {
                out.push(x + w / 2.);
                x += w;
                if i < gaps.len() {
                    x += gaps[i];
                }
            }
            out
        };
        let x = place(&self.col_width, cw);
        let y = place(&self.row_height, rh);
        let mut boxes = BTreeMap::new();
        for (v, id) in self.ids.iter().enumerate() {
            let (w, h) = self.sizes[v];
            boxes.insert(
                id.clone(),
                Rect {
                    x: x[self.col_of[v]] - w / 2.,
                    y: y[self.row_of[v]] - h / 2.,
                    width: w,
                    height: h,
                },
            );
        }
        boxes
    }
}

/// Whether the automatic ports of every node with at least three neighbours follow the drawn rotation (`positions` and
/// the skeleton's neighbour order), read clockwise around the box. One global orientation is required; nodes with two
/// neighbours cannot show one.
fn port_rotation_ok(
    snapshot: &Snapshot,
    positions: &[(i64, i64)],
    skeleton: &arqlet_topology::graph::Graph,
    ids: &[String],
) -> Result<(), String> {
    let index: BTreeMap<&str, usize> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();
    let ends: BTreeMap<&str, (&str, &str)> = snapshot
        .graph
        .edges
        .iter()
        .filter_map(|e| {
            e.target
                .as_deref()
                .map(|t| (e.id.as_str(), (e.source.as_str(), t)))
        })
        .collect();
    let mut orientation: Option<bool> = None;
    for (v, id) in ids.iter().enumerate() {
        let drawn = arqlet_topology::rotation::angular_order(v, skeleton.adj(v), positions);
        if drawn.len() < 3 {
            continue;
        }
        let mut ports: Vec<(u8, f64, usize)> = snapshot
            .resolved_ports
            .iter()
            .filter(|p| &p.node_id == id)
            .map(|p| {
                let (source, target) = ends[p.edge_id.as_str()];
                let peer = index[if p.endpoint == "source" {
                    target
                } else {
                    source
                }];
                let (rank, along) = match p.side {
                    PortSide::Top => (0, p.position.x),
                    PortSide::Right => (1, p.position.y),
                    PortSide::Bottom => (2, -p.position.x),
                    PortSide::Left => (3, -p.position.y),
                };
                (rank, along, peer)
            })
            .collect();
        ports.stable_sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        // Parallel edges share a neighbour and sit next to each other; the skeleton keeps one of them.
        let mut seq: Vec<usize> = Vec::new();
        for peer in ports.iter().map(|p| p.2) {
            if seq.last() != Some(&peer) {
                seq.push(peer);
            }
        }
        let reversed: Vec<usize> = drawn.iter().rev().copied().collect();
        let this = if same_cycle(&seq, &drawn) {
            true
        } else if same_cycle(&seq, &reversed) {
            false
        } else {
            return Err(format!(
                "node {id}: port order {seq:?} differs from drawn rotation {drawn:?}"
            ));
        };
        match orientation {
            None => orientation = Some(this),
            Some(o) if o != this => return Err(format!("node {id} is mirrored")),
            Some(_) => {}
        }
    }
    Ok(())
}

/// Whether `a` and `b` are the same cyclic sequence (rotation allowed, reversal not).
fn same_cycle(a: &[usize], b: &[usize]) -> bool {
    a.len() == b.len()
        && (a.is_empty()
            || b.iter()
                .position(|&x| x == a[0])
                .is_some_and(|s| (0..a.len()).all(|i| a[i] == b[(s + i) % b.len()])))
}

#[cfg(test)]
mod flat_tests {
    use super::*;

    /// Lesbar on state-tcp: the published result is recorded in `benchmarks/results/profiles-20261021T151732Z.jsonl`
    /// (hits 0, shared 0, hugging 2, crossings 5, length 4428). The flat candidate is measured with the same metric.
    #[test]
    fn flat_candidate_on_state_tcp_against_the_lesbar_result() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let graph: Graph = serde_json::from_str(
            &std::fs::read_to_string(root.join("benchmarks/inputs/state-tcp.json")).unwrap(),
        )
        .unwrap();
        let preset: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(root.join("benchmarks/presets/lesbar.json")).unwrap(),
        )
        .unwrap();
        let config: ConfigSet = serde_json::from_value(preset["configSet"].clone()).unwrap();
        let mut options = LayoutOptions::default();
        config.apply(&mut options).unwrap();
        let base = compute(&graph, None, &BTreeSet::new(), &options).unwrap();
        let show = |label: &str, s: &Snapshot| {
            let m = arqlet_scene::metrics::measure(&published_drawing(s)).unwrap();
            eprintln!(
                "FLAT {label}: hits {} shared {} hug {} cross {} bends {} length {:.0} geometry_issues {}",
                m.line_node_hits + m.container_traversals,
                m.shared_line_pairs,
                m.hug_pairs,
                m.crossings + m.shared_endpoint_crossings,
                m.bends,
                m.length,
                s.geometry_issues.len()
            );
        };
        show("initial", &base);
        let candidate = flat_candidate(&base)
            .unwrap()
            .expect("state-tcp is a flat, biconnected graph");
        show("flat", &candidate);
        assert!(
            candidate.geometry_issues.is_empty(),
            "{:?}",
            candidate.geometry_issues
        );
    }

    /// The ports of every node, read clockwise around its box, follow the drawn rotation (one global orientation): the
    /// port order is the embedding's order, as the flat candidate intends. The check is the shared helper the
    /// compaction uses.
    #[test]
    fn angular_ports_follow_the_drawn_rotation() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let graph: Graph = serde_json::from_str(
            &std::fs::read_to_string(root.join("benchmarks/inputs/state-tcp.json")).unwrap(),
        )
        .unwrap();
        let preset: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(root.join("benchmarks/presets/lesbar.json")).unwrap(),
        )
        .unwrap();
        let config: ConfigSet = serde_json::from_value(preset["configSet"].clone()).unwrap();
        let mut options = LayoutOptions::default();
        config.apply(&mut options).unwrap();
        let base = compute(&graph, None, &BTreeSet::new(), &options).unwrap();
        let candidate = flat_candidate(&base).unwrap().expect("flat");
        let index: BTreeMap<&str, usize> = graph
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.id.as_str(), i))
            .collect();
        let edges: Vec<(usize, usize)> = graph
            .edges
            .iter()
            .filter_map(|e| {
                e.target
                    .as_deref()
                    .map(|t| (index[e.source.as_str()], index[t]))
            })
            .collect();
        let skeleton = arqlet_topology::graph::Graph::from_edges(graph.nodes.len(), &edges)
            .unwrap()
            .0;
        let drawing = arqlet_topology::draw(&skeleton).unwrap();
        let ids: Vec<String> = graph.nodes.iter().map(|n| n.id.clone()).collect();
        port_rotation_ok(&candidate, &drawing.positions, &skeleton, &ids)
            .unwrap_or_else(|e| panic!("{e}"));
    }

    /// A hub with twelve leaves on a 20-unit box: its side cannot hold the ports `pitch` apart, so the check reports it;
    /// a hub with two leaves on its normal box fits.
    #[test]
    fn overflowing_port_slots_are_reported() {
        let star = |leaves: usize| {
            let mut nodes = vec![
                serde_json::json!({"id": "hub", "kind": "k", "label": "hub", "parentId": null}),
            ];
            let mut edges = Vec::new();
            for i in 0..leaves {
                nodes.push(serde_json::json!({"id": format!("l{i}"), "kind": "k", "label": "l", "parentId": null}));
                edges.push(serde_json::json!({"id": format!("e{i}"), "kind": "k", "source": "hub", "target": format!("l{i}")}));
            }
            let value = serde_json::json!({"containerDirections": {}, "defaultDirection": "lr", "nodes": nodes, "edges": edges});
            let graph: Graph = serde_json::from_value(value).unwrap();
            let base = compute(&graph, None, &BTreeSet::new(), &LayoutOptions::default()).unwrap();
            (graph, base)
        };
        let (graph, base) = star(12);
        let small: BTreeMap<String, Rect> = base
            .boxes
            .iter()
            .map(|(id, r)| {
                (
                    id.clone(),
                    Rect {
                        x: r.x,
                        y: r.y,
                        width: 20.0,
                        height: 20.0,
                    },
                )
            })
            .collect();
        let overflow = ports::overflowing_sides(&graph, &small, 0., &BTreeMap::new());
        assert!(
            !overflow.is_empty(),
            "twelve ports on a 20-unit side must overflow"
        );
        let (graph, base) = star(2);
        let roomy = base.boxes.clone();
        assert!(ports::overflowing_sides(&graph, &roomy, 0., &BTreeMap::new()).is_empty());
    }
}

#[cfg(test)]
mod projected_tests {
    use super::*;

    /// Integer grids give many collinear, touching and shared-endpoint cases: the sweep must count them as the
    /// all-pairs reference does.
    #[test]
    fn the_sweep_counts_the_same_crossings_as_the_reference() {
        let mut seed: u64 = 7;
        let mut next = move || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((seed >> 33) % 12) as f64
        };
        let mut total = 0;
        for round in 0..300usize {
            let n = 4 + round % 9;
            let points: Vec<(f64, f64)> = (0..n).map(|_| (next(), next())).collect();
            let center = |id: &str| points[id[1..].parse::<usize>().unwrap()];
            let mut pairs = Vec::new();
            for a in 0..n {
                for b in a + 1..n {
                    if (a * 7 + b * 3 + round) % 3 != 0 {
                        pairs.push((format!("n{a}"), format!("n{b}")));
                    }
                }
            }
            let swept = projected_crossing_count(&pairs, center);
            assert_eq!(swept, count_all_pairs(&pairs, center), "round {round}");
            total += swept;
        }
        assert!(
            total > 0,
            "the cases must contain crossings to mean anything"
        );
    }

    #[test]
    fn touching_and_collinear_lines_are_not_crossings() {
        // A line ending on another line, and two collinear lines on one axis: neither is a proper crossing.
        let points = [
            (0.0, 0.0),
            (10.0, 0.0),
            (5.0, 0.0),
            (5.0, 5.0),
            (20.0, 0.0),
            (30.0, 0.0),
        ];
        let center = |id: &str| points[id[1..].parse::<usize>().unwrap()];
        let pairs = vec![
            ("n0".to_string(), "n1".to_string()),
            ("n2".to_string(), "n3".to_string()),
            ("n4".to_string(), "n5".to_string()),
        ];
        assert_eq!(projected_crossing_count(&pairs, center), 0);
        assert_eq!(count_all_pairs(&pairs, center), 0);
    }
}

#[cfg(test)]
mod tie_tests {
    use super::*;

    /// The key and the comparison quantize the end-to-end length the same way, so values within one hundredth are a
    /// tie for both: neither candidate is published over the other on that objective.
    #[test]
    fn end_to_end_ties_are_the_same_in_the_key_and_the_comparison() {
        let quality = |end_to_end: f64| Quality {
            bends: 0,
            edge_node_hits: 0,
            routed_crossings: 0,
            shared_route_pairs: 0,
            sibling_overlaps: 0,
            projected_crossings: 0,
            near_node_segments: 0,
            route_length: 0.,
            area: 0.,
            movement: 0.,
            end_to_end,
        };
        let objectives = [Objective::EndToEnd];
        let (a, b) = (quality(10.001), quality(10.004));
        assert!(!better_by(&a, &b, &objectives));
        assert!(!better_by(&b, &a, &objectives));
        assert_eq!(
            end_to_end_units(a.end_to_end),
            end_to_end_units(b.end_to_end)
        );
        let (c, d) = (quality(10.00), quality(10.02));
        assert!(better_by(&c, &d, &objectives));
        assert!(end_to_end_units(c.end_to_end) < end_to_end_units(d.end_to_end));
    }

    #[test]
    fn flat_candidate_stopped_during_compaction_returns_no_drawing() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let graph: Graph = serde_json::from_str(
            &std::fs::read_to_string(root.join("benchmarks/inputs/state-tcp.json")).unwrap(),
        )
        .unwrap();
        let base = compute(&graph, None, &BTreeSet::new(), &LayoutOptions::default()).unwrap();
        let mut search = Default::default();
        assert!(flat_candidate_until(&base, &|| true, &mut search)
            .unwrap()
            .is_none());
        assert!(flat_candidate_until(&base, &|| false, &mut search)
            .unwrap()
            .is_some());
    }

    #[test]
    fn affected_edges_include_incident_and_route_crossing_edges_only() {
        let graph: Graph = serde_json::from_value(serde_json::json!({
            "nodes": [
                {"id": "a", "kind": "symbol", "label": "A", "parentId": null},
                {"id": "b", "kind": "symbol", "label": "B", "parentId": null},
                {"id": "c", "kind": "symbol", "label": "C", "parentId": null},
                {"id": "d", "kind": "symbol", "label": "D", "parentId": null}
            ],
            "edges": [
                {"id": "e1", "kind": "calls", "source": "a", "target": "b"},
                {"id": "e2", "kind": "calls", "source": "b", "target": "c"},
                {"id": "e3", "kind": "calls", "source": "a", "target": "c"},
                {"id": "e4", "kind": "calls", "source": "c", "target": "d"}
            ]
        }))
        .unwrap();
        let rect = |x: f64, y: f64| Rect {
            x,
            y,
            width: 20.,
            height: 20.,
        };
        let old: BTreeMap<String, Rect> = [
            ("a", rect(0., 40.)),
            ("b", rect(100., 40.)),
            ("c", rect(200., 40.)),
            ("d", rect(200., 300.)),
        ]
        .into_iter()
        .map(|(id, r)| (id.to_string(), r))
        .collect();
        let mut new = old.clone();
        new.insert("b".into(), rect(100., 190.));
        // e3 runs straight through b's old box; e4 stays far below it.
        let routes = vec![
            Route::new(
                "e1",
                vec![Point { x: 20., y: 50. }, Point { x: 100., y: 50. }],
            ),
            Route::new(
                "e2",
                vec![Point { x: 120., y: 50. }, Point { x: 200., y: 50. }],
            ),
            Route::new(
                "e3",
                vec![Point { x: 20., y: 50. }, Point { x: 200., y: 50. }],
            ),
            Route::new(
                "e4",
                vec![Point { x: 220., y: 310. }, Point { x: 300., y: 310. }],
            ),
        ];
        let affected = affected_edges(&graph, &routes, &old, &new, &["b"]);
        assert_eq!(
            affected,
            ["e1", "e2", "e3"].into_iter().map(String::from).collect()
        );
    }

    #[test]
    fn channel_local_move_onto_another_node_is_refused_not_published() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let graph: Graph = serde_json::from_str(
            &std::fs::read_to_string(root.join("benchmarks/inputs/state-tcp.json")).unwrap(),
        )
        .unwrap();
        let options = LayoutOptions {
            routing_engine: RoutingEngine::Channel,
            ..LayoutOptions::default()
        };
        let base = compute(&graph, None, &BTreeSet::new(), &options).unwrap();
        let leaves: Vec<String> = graph
            .nodes
            .iter()
            .filter(|n| {
                !graph
                    .nodes
                    .iter()
                    .any(|c| c.parent_id.as_deref() == Some(n.id.as_str()))
            })
            .map(|n| n.id.clone())
            .collect();
        let (mover, target) = (&leaves[0], &leaves[1]);
        // Put the first leaf exactly on the second one: a hard overlap that no route can resolve.
        let mut boxes = base.boxes.clone();
        let target_box = boxes[target].clone();
        boxes.insert(mover.clone(), target_box);
        let mut search = Default::default();
        let port_context = ports::PortContext::new(&base.graph);
        assert!(
            local_channel_candidate(
                &base,
                &boxes,
                &[mover.as_str()],
                &|| false,
                &mut search,
                &port_context
            )
            .is_none(),
            "an overlapping placement is refused, so the caller falls back explicitly"
        );
    }

    #[test]
    fn channel_local_move_keeps_unchanged_routes_and_composes_a_valid_result() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let graph: Graph = serde_json::from_str(
            &std::fs::read_to_string(root.join("benchmarks/inputs/state-tcp.json")).unwrap(),
        )
        .unwrap();
        let options = LayoutOptions {
            routing_engine: RoutingEngine::Channel,
            ..LayoutOptions::default()
        };
        let base = compute(&graph, None, &BTreeSet::new(), &options).unwrap();
        let leaf = graph
            .nodes
            .iter()
            .find(|n| {
                !graph
                    .nodes
                    .iter()
                    .any(|c| c.parent_id.as_deref() == Some(n.id.as_str()))
            })
            .map(|n| n.id.clone())
            .unwrap();
        let mut boxes = base.boxes.clone();
        boxes.get_mut(&leaf).unwrap().x += 12.;
        let mut search = Default::default();
        let port_context = ports::PortContext::new(&base.graph);
        let candidate = local_channel_candidate(
            &base,
            &boxes,
            &[leaf.as_str()],
            &|| false,
            &mut search,
            &port_context,
        )
        .expect("the local transaction places its routes");
        assert!(candidate.geometry_issues.is_empty());
        let old = absolute_all(&base.graph, &base.boxes);
        let new = absolute_all(&base.graph, &boxes);
        let changed = affected_edges(&base.graph, &base.routes, &old, &new, &[leaf.as_str()]);
        for route in base.routes.iter().filter(|r| !changed.contains(&r.id)) {
            let kept = candidate.routes.iter().find(|r| r.id == route.id).unwrap();
            assert_eq!(
                kept.points, route.points,
                "unchanged route {} keeps its geometry",
                route.id
            );
        }
    }
}

#[cfg(test)]
mod structure_fixture_tests {
    use super::*;

    fn fixture(name: &str) -> Graph {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        serde_json::from_str(
            &std::fs::read_to_string(root.join("examples/fixtures/structure").join(name)).unwrap(),
        )
        .unwrap()
    }

    /// The candidate tracks sit beyond an inflated obstacle by the track spacing when a clearance is required, and by the
    /// prototype's 12 otherwise; the prototype value keeps default output unchanged.
    #[test]
    fn the_candidate_track_offset_follows_the_required_clearance() {
        let plain = routing_params(&LayoutOptions {
            required_clearance: None,
            ..LayoutOptions::default()
        });
        assert_eq!(plain.rail_offset, 12.);
        // The default requires a clearance (ADR 0005), so its tracks lie a track spacing beyond the inflated obstacle.
        assert_eq!(
            routing_params(&LayoutOptions::default()).rail_offset,
            LayoutOptions::default().track_spacing
        );
        let required = routing_params(&LayoutOptions {
            required_clearance: Some(9.),
            ..LayoutOptions::default()
        });
        assert_eq!(required.rail_offset, LayoutOptions::default().track_spacing);
    }

    /// The legacy routing-only job honours the stop signal: a stop during its search returns no snapshot, and the work up to
    /// the stop is still counted.
    #[test]
    fn the_legacy_routing_only_job_is_interruptible() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let graph: Graph = serde_json::from_str(
            &std::fs::read_to_string(root.join("benchmarks/inputs/state-tcp.json")).unwrap(),
        )
        .unwrap();
        let snapshot = compute(
            &graph,
            None,
            &BTreeSet::new(),
            &LayoutOptions {
                layered_construction: false,
                hierarchical_ordering: false,
                ..LayoutOptions::default()
            },
        )
        .unwrap();
        let (complete, full) = reroute_counted(&snapshot, true, &|| false);
        assert!(complete.is_ok());
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let stop = || calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) >= 3;
        let (interrupted, partial) = reroute_counted(&snapshot, true, &stop);
        assert!(interrupted.is_err(), "the stop was not honoured");
        assert!(
            partial.legacy_candidates > 0 && partial.legacy_candidates < full.legacy_candidates
        );
    }

    /// With component packing, the components of every level are consecutive blocks along the cross axis: read from top to
    /// bottom, the component indices of each level never decrease. The layout has no geometry issues.
    #[test]
    fn packed_components_occupy_consecutive_blocks_of_each_level() {
        let graph = fixture("disconnected.json");
        let options = LayoutOptions {
            component_packing: true,
            ..LayoutOptions::default()
        };
        let snapshot = compute(&graph, None, &BTreeSet::new(), &options).unwrap();
        assert!(
            snapshot.geometry_issues.is_empty(),
            "{:?}",
            snapshot.geometry_issues
        );
        // Chains a-b-c and d-e-f are components 0 and 1; the isolated node is component 2.
        let component = |id: &str| match id {
            "a" | "b" | "c" => 0,
            "d" | "e" | "f" => 1,
            "iso" => 2,
            other => panic!("unexpected node {other}"),
        };
        let mut levels: BTreeMap<i64, Vec<(f64, usize)>> = BTreeMap::new();
        for (id, rect) in &snapshot.boxes {
            levels
                .entry(rect.x.round() as i64)
                .or_default()
                .push((rect.y, component(id)));
        }
        for (x, mut row) in levels {
            row.stable_sort_by(|a, b| a.0.total_cmp(&b.0));
            assert!(
                row.windows(2).all(|w| w[0].1 <= w[1].1),
                "level at x={x}: components interleave {row:?}"
            );
        }
    }

    /// An empty graph lays out without a diagnostic and keeps the requested options (report: the empty view of a host
    /// looked like a warning).
    #[test]
    fn an_empty_graph_lays_out_without_a_diagnostic() {
        let graph: Graph = serde_json::from_str(r#"{"nodes": [], "edges": []}"#).unwrap();
        let snapshot = compute(&graph, None, &BTreeSet::new(), &LayoutOptions::default()).unwrap();
        assert!(
            snapshot.layout_diagnostics.is_empty(),
            "{:?}",
            snapshot.layout_diagnostics
        );
        assert!(snapshot.options.single_pass && snapshot.options.abstract_routing);
        assert!(snapshot.boxes.is_empty());
    }

    /// A container with a chain a → b → c and `isolated` unconnected children, laid out with or without `isolatedGrid`.
    fn isolated_layout(isolated: usize, grid: bool) -> Snapshot {
        let mut nodes = vec![
            serde_json::json!({"id": "file", "kind": "file", "label": "file", "parentId": null}),
        ];
        for id in ["a", "b", "c"]
            .into_iter()
            .map(String::from)
            .chain((0..isolated).map(|i| format!("i{i:02}")))
        {
            nodes.push(
                serde_json::json!({"id": id, "kind": "function", "label": id, "parentId": "file"}),
            );
        }
        let edges = serde_json::json!([
            {"id": "ab", "kind": "calls", "source": "a", "target": "b"},
            {"id": "bc", "kind": "calls", "source": "b", "target": "c"}
        ]);
        let graph: Graph =
            serde_json::from_value(serde_json::json!({"nodes": nodes, "edges": edges})).unwrap();
        let options = LayoutOptions {
            isolated_grid: grid,
            ..LayoutOptions::default()
        };
        let snapshot = compute(&graph, None, &BTreeSet::new(), &options).unwrap();
        assert!(
            snapshot.geometry_issues.is_empty(),
            "{:?}",
            snapshot.geometry_issues
        );
        snapshot
    }

    /// `isolatedGrid`: twenty unconnected children stand in a grid of several columns after the connected chain instead
    /// of in one column, and the chain is laid out exactly as without them (the same boxes, up to a shift).
    #[test]
    fn isolated_children_form_a_grid_after_the_connected_part() {
        let columns = |s: &Snapshot| {
            s.boxes
                .iter()
                .filter(|(id, _)| id.starts_with('i'))
                .map(|(_, r)| r.x.round() as i64)
                .collect::<BTreeSet<_>>()
        };
        let before = isolated_layout(20, false);
        assert_eq!(columns(&before).len(), 1, "without the option: one column");
        let grid = isolated_layout(20, true);
        let xs = columns(&grid);
        assert!(xs.len() >= 3, "a grid of several columns: {xs:?}");
        let chain_end = ["a", "b", "c"]
            .iter()
            .map(|id| grid.boxes[*id].x + grid.boxes[*id].width)
            .fold(f64::MIN, f64::max);
        assert!(
            xs.iter().all(|&x| x as f64 >= chain_end),
            "the grid stands after the chain"
        );
        let alone = isolated_layout(0, true);
        let at = |s: &Snapshot, id: &str| {
            (
                s.boxes[id].x - s.boxes["a"].x,
                s.boxes[id].y - s.boxes["a"].y,
            )
        };
        for id in ["b", "c"] {
            assert_eq!(at(&grid, id), at(&alone, id), "{id} relative to a");
        }
        // The container is much less tall than with the one column.
        let height = |s: &Snapshot| s.boxes["file"].height;
        assert!(
            height(&grid) * 2. < height(&before),
            "{} vs {}",
            height(&grid),
            height(&before)
        );
    }

    /// Every structure fixture places without geometry issues: no overlapping nodes, no missing boxes, and one route
    /// per edge with the same ids. Components and cross-links are placed, not dropped. The disconnected fixture
    /// shares levels between its chains today (see `structure::analyse_graph`); this test does not assert how they
    /// are arranged, only that the placement is valid.
    #[test]
    fn structure_fixtures_place_without_overlaps() {
        for name in [
            "singleton.json",
            "disconnected.json",
            "forest.json",
            "tree-cross-link.json",
        ] {
            let graph = fixture(name);
            let snapshot =
                compute(&graph, None, &BTreeSet::new(), &LayoutOptions::default()).unwrap();
            assert!(
                snapshot.geometry_issues.is_empty(),
                "{name}: {:?}",
                snapshot.geometry_issues
            );
            assert_eq!(
                snapshot.boxes.len(),
                graph.nodes.len(),
                "{name}: every node is boxed"
            );
            let mut route_ids: Vec<&str> = snapshot.routes.iter().map(|r| r.id.as_str()).collect();
            let mut edge_ids: Vec<&str> = graph.edges.iter().map(|e| e.id.as_str()).collect();
            route_ids.sort_unstable();
            edge_ids.sort_unstable();
            assert_eq!(route_ids, edge_ids, "{name}: one route per edge");
        }
    }
}

#[cfg(test)]
mod shape_tests {
    use super::*;

    fn graph(shape: &str) -> Graph {
        let shape_field = if shape.is_empty() {
            String::new()
        } else {
            format!(",\"shape\":\"{shape}\"")
        };
        serde_json::from_str(&format!(
            r#"{{"defaultDirection":"lr","containerDirections":{{}},"nodes":[{{"id":"a","kind":"symbol","label":"A","parentId":null{shape_field}}},{{"id":"b","kind":"symbol","label":"B","parentId":null}}],"edges":[{{"id":"ab","kind":"flow","source":"a","target":"b"}}]}}"#
        ))
        .unwrap()
    }

    /// A circle leaf is as large on both axes: the larger of its requested sides. A square is the same. A rectangle, the
    /// default, keeps its size; the serialized default is omitted.
    #[test]
    fn circle_and_square_leaves_are_square_and_rect_leaves_are_unchanged() {
        let options = LayoutOptions::default();
        for (shape, square) in [("circle", true), ("square", true), ("", false)] {
            let g = graph(shape);
            let s = compute(&g, None, &BTreeSet::new(), &options).unwrap();
            let a = &s.boxes["a"];
            if square {
                assert_eq!(a.width, a.height, "{shape}: {a:?}");
            } else {
                assert_ne!(a.width, a.height, "rect keeps its default size: {a:?}");
            }
        }
        let text = serde_json::to_string(&graph("")).unwrap();
        assert!(
            !text.contains("\"shape\""),
            "the default shape is omitted: {text}"
        );
        let text = serde_json::to_string(&graph("circle")).unwrap();
        assert!(text.contains("\"shape\":\"circle\""), "{text}");
    }

    fn circle_pair(shape_b: &str) -> Graph {
        let shape_field = if shape_b.is_empty() {
            String::new()
        } else {
            format!(",\"shape\":\"{shape_b}\"")
        };
        serde_json::from_str(&format!(
            r#"{{"defaultDirection":"lr","containerDirections":{{}},"nodes":[{{"id":"a","kind":"symbol","label":"A","parentId":null,"shape":"circle"}},{{"id":"b","kind":"symbol","label":"B","parentId":null{shape_field}}}],"edges":[{{"id":"ab","kind":"flow","source":"a","target":"b"}}]}}"#
        ))
        .unwrap()
    }

    /// A circle port lies on its outline: its distance from the circle's centre is the radius, and the port faces its
    /// neighbour.
    #[test]
    fn a_circle_port_lies_on_the_outline_facing_its_neighbour() {
        let g = circle_pair("");
        let s = compute(&g, None, &BTreeSet::new(), &LayoutOptions::default()).unwrap();
        let port = s.resolved_ports.iter().find(|p| p.node_id == "a").unwrap();
        let absolute = absolute_all(&g, &s.boxes);
        let r = &absolute["a"];
        let centre = (r.x + r.width / 2., r.y + r.height / 2.);
        let radius = r.width.min(r.height) / 2.;
        let distance = (port.position.x - centre.0).p_hypot(port.position.y - centre.1);
        assert!(
            (distance - radius).abs() < 1e-6,
            "port at {distance}, radius {radius}"
        );
        let peer = &absolute["b"];
        assert!(peer.x > r.x + r.width / 2.);
        assert_eq!(port.side, PortSide::Right);
    }

    /// Two circles in diagonally neighbouring boxes do not collide, although their boxes overlap; a rectangle in the same
    /// place does collide.
    #[test]
    fn circles_are_checked_by_their_disc_not_their_box() {
        let g: Graph = serde_json::from_str(
            r#"{"nodes":[{"id":"a","kind":"symbol","label":"A","parentId":null,"shape":"circle"},{"id":"b","kind":"symbol","label":"B","parentId":null,"shape":"circle"}],"edges":[]}"#,
        )
        .unwrap();
        let mut boxes = BTreeMap::new();
        boxes.insert(
            "a".to_string(),
            Rect {
                x: 0.,
                y: 0.,
                width: 100.,
                height: 100.,
            },
        );
        boxes.insert(
            "b".to_string(),
            Rect {
                x: 90.,
                y: 90.,
                width: 100.,
                height: 100.,
            },
        );
        let issues =
            arqlet_scene::validate_geometry(&g, &boxes, arqlet_scene::GeometryRules::default());
        assert!(
            issues.iter().all(|i| i.kind != "node_overlap"),
            "{issues:?}"
        );
        let mut rects = g.clone();
        for n in &mut rects.nodes {
            n.shape = arqlet_model::NodeShape::Rect;
        }
        let issues =
            arqlet_scene::validate_geometry(&rects, &boxes, arqlet_scene::GeometryRules::default());
        assert!(issues.iter().any(|i| i.kind == "node_overlap"));
    }
}

#[cfg(test)]
mod routing_declaration_tests {
    use super::*;

    fn pair(routing: &str) -> Graph {
        serde_json::from_str(&format!(
            r#"{{"nodes":[{{"id":"a","kind":"node","label":"A","parentId":null}},{{"id":"b","kind":"node","label":"B","parentId":null}}],"edges":[{{"id":"ab","kind":"flow","source":"a","target":"b"}}],"defaultRouting":"{routing}"}}"#
        ))
        .unwrap()
    }

    /// The routing style `bus` draws the edges of one source as one fan (ADR 0005, amendment C): they leave it by one
    /// port and share the way to where they branch off; the graph keeps no bus, the scene shows the fan's junction.
    #[test]
    fn the_bus_style_draws_a_fan_on_one_trunk() {
        let graph: Graph = serde_json::from_str(
            r#"{"nodes":[{"id":"a","kind":"node","label":"A","parentId":null},{"id":"x","kind":"node","label":"X","parentId":null},{"id":"y","kind":"node","label":"Y","parentId":null},{"id":"z","kind":"node","label":"Z","parentId":null}],"edges":[{"id":"ax","kind":"flow","source":"a","target":"x"},{"id":"ay","kind":"flow","source":"a","target":"y"},{"id":"az","kind":"flow","source":"a","target":"z"}],"defaultRouting":"bus"}"#,
        )
        .unwrap();
        let buses = graph.effective_buses();
        assert_eq!(buses.len(), 1);
        assert_eq!(buses[0].id, "fan:source:a");
        assert!(graph.buses.is_empty(), "the graph keeps no bus");
        assert!(
            graph.default_routing.as_ref().unwrap().orthogonal_only(),
            "bus is laid out by single pass like orthogonal"
        );
        let s = compute(&graph, None, &BTreeSet::new(), &LayoutOptions::default()).unwrap();
        let starts: BTreeSet<(i64, i64)> = s
            .routes
            .iter()
            .map(|r| (r.points[0].x.round() as i64, r.points[0].y.round() as i64))
            .collect();
        assert_eq!(starts.len(), 1, "one port for the fan: {:?}", s.routes);
        assert!(
            !s.layout_diagnostics.iter().any(|d| d.starts_with("Bus ")),
            "{:?}",
            s.layout_diagnostics
        );
        let scene = arqlet_scene::build_scene(&s).unwrap();
        assert_eq!(scene.buses.len(), 1);
        assert!(
            !scene.junctions.is_empty(),
            "the fan branches at a junction"
        );
    }

    /// A declared straight root draws each edge as one segment, with the layout option left at its default.
    #[test]
    fn a_declared_straight_root_draws_straight_segments() {
        let s = compute(
            &pair("straight"),
            None,
            &BTreeSet::new(),
            &LayoutOptions::default(),
        )
        .unwrap();
        assert_eq!(s.routes.len(), 1);
        assert_eq!(s.routes[0].points.len(), 2);
    }

    /// An option that routes differently from an authored requirement is a conflict, named with both sources.
    #[test]
    fn a_conflicting_option_is_refused() {
        let g: Graph = serde_json::from_str(
            r#"{"nodes":[{"id":"g","kind":"group","label":"G","parentId":null},{"id":"a","kind":"node","label":"A","parentId":"g"},{"id":"b","kind":"node","label":"B","parentId":"g"}],"edges":[{"id":"ab","kind":"flow","source":"a","target":"b"}],"containerRouting":{"g":"orthogonal"}}"#,
        )
        .unwrap();
        let options = LayoutOptions {
            edge_routing: Some(EdgeRouting::Straight),
            ..LayoutOptions::default()
        };
        let err = compute(&g, None, &BTreeSet::new(), &options).unwrap_err();
        assert!(err.contains("routing conflict for g"), "{err}");
    }

    /// A container's routing requirement is drawn: its inner edge is a straight segment (two points) in the drawing.
    #[test]
    fn a_container_routing_is_drawn_for_its_inner_edges() {
        let g: Graph = serde_json::from_str(
            r#"{"nodes":[{"id":"g","kind":"group","label":"G","parentId":null},{"id":"a","kind":"node","label":"A","parentId":"g"},{"id":"b","kind":"node","label":"B","parentId":"g"}],"edges":[{"id":"ab","kind":"flow","source":"a","target":"b"}],"containerRouting":{"g":"straight"}}"#,
        )
        .unwrap();
        let laid = compute(&g, None, &BTreeSet::new(), &LayoutOptions::default()).unwrap();
        let route = laid.routes.iter().find(|r| r.id == "ab").unwrap();
        assert_eq!(route.points.len(), 2, "{:?}", route.points);
    }

    /// A declared rounded root keeps the orthogonal routes and marks them for the scene; plain orthogonal does not.
    #[test]
    fn a_rounded_root_marks_its_routes_in_the_scene() {
        let plain = compute(
            &pair("orthogonal"),
            None,
            &BTreeSet::new(),
            &LayoutOptions::default(),
        )
        .unwrap();
        let rounded = compute(
            &pair("roundedOrthogonal"),
            None,
            &BTreeSet::new(),
            &LayoutOptions::default(),
        )
        .unwrap();
        assert_eq!(plain.routes[0].points, rounded.routes[0].points);
        assert!(!arqlet_scene::build_scene(&plain).unwrap().routes[0].rounded);
        assert!(arqlet_scene::build_scene(&rounded).unwrap().routes[0].rounded);
    }

    /// A list that names both orthogonal styles keeps the plain baseline; a list with only the rounded one rounds.
    #[test]
    fn a_list_with_orthogonal_stays_plain() {
        let rounded = |list: &str| {
            let g: Graph = serde_json::from_str(&format!(
                r#"{{"nodes":[{{"id":"a","kind":"node","label":"A","parentId":null}},{{"id":"b","kind":"node","label":"B","parentId":null}}],"edges":[{{"id":"ab","kind":"flow","source":"a","target":"b"}}],"defaultRouting":{list}}}"#
            ))
            .unwrap();
            let s = compute(&g, None, &BTreeSet::new(), &LayoutOptions::default()).unwrap();
            arqlet_scene::build_scene(&s).unwrap().routes[0].rounded
        };
        assert!(!rounded(r#"["orthogonal","roundedOrthogonal"]"#));
        assert!(rounded(r#"["roundedOrthogonal"]"#));
        assert!(!rounded(r#""auto""#));
    }

    /// A polyline root keeps the routes of the layout and draws them pulled taut in the scene: the ends stay, no segment
    /// enters a node it does not belong to, and the polyline has no more points than the orthogonal route.
    #[test]
    fn a_polyline_root_pulls_the_scene_routes_taut() {
        let graph = |routing: &str| -> Graph {
            serde_json::from_str(&format!(
                r#"{{"nodes":[{{"id":"a","kind":"node","label":"A","parentId":null}},{{"id":"b","kind":"node","label":"B","parentId":null}},{{"id":"c","kind":"node","label":"C","parentId":null}},{{"id":"d","kind":"node","label":"D","parentId":null}}],"edges":[{{"id":"ab","kind":"flow","source":"a","target":"b"}},{{"id":"ac","kind":"flow","source":"a","target":"c"}},{{"id":"bd","kind":"flow","source":"b","target":"d"}},{{"id":"cd","kind":"flow","source":"c","target":"d"}},{{"id":"ad","kind":"flow","source":"a","target":"d"}}],"defaultRouting":"{routing}"}}"#
            ))
            .unwrap()
        };
        // Polyline is not a single-pass style: it pulls the route of the pipeline before single pass taut (ADR 0016).
        let legacy = LayoutOptions {
            single_pass_auto: false,
            single_pass: false,
            abstract_routing: false,
            ..LayoutOptions::default()
        };
        let draw = |routing: &str| {
            let s = compute(&graph(routing), None, &BTreeSet::new(), &legacy).unwrap();
            arqlet_scene::build_scene(&s).unwrap()
        };
        let plain = draw("orthogonal");
        let taut = draw("polyline");
        assert_eq!(plain.routes.len(), taut.routes.len());
        for (a, b) in plain.routes.iter().zip(&taut.routes) {
            assert_eq!(a.points.first(), b.points.first());
            assert_eq!(a.points.last(), b.points.last());
            assert!(b.points.len() <= a.points.len(), "{}", a.id);
            assert!(!b.rounded);
            for w in b.points.windows(2) {
                for n in &taut.nodes {
                    if n.node.id == a.source || n.node.id == a.target {
                        continue;
                    }
                    let r = arqlet_scene::geom::Rect {
                        x0: n.bounds.x,
                        y0: n.bounds.y,
                        x1: n.bounds.x + n.bounds.width,
                        y1: n.bounds.y + n.bounds.height,
                    };
                    assert!(
                        !arqlet_scene::geom::enters(&w[0], &w[1], &r),
                        "{} enters {}",
                        a.id,
                        n.node.id
                    );
                }
            }
        }
        assert!(plain
            .routes
            .iter()
            .zip(&taut.routes)
            .any(|(a, b)| b.points.len() < a.points.len()));
    }

    /// A rounded polyline draws the pulled route, marked rounded, and keeps the bends further from the nodes than a plain
    /// polyline does.
    #[test]
    fn a_rounded_polyline_is_pulled_taut_and_marked_rounded() {
        let draw = |routing: &str| {
            let g: Graph = serde_json::from_str(&format!(
                r#"{{"nodes":[{{"id":"a","kind":"node","label":"A","parentId":null}},{{"id":"b","kind":"node","label":"B","parentId":null}},{{"id":"c","kind":"node","label":"C","parentId":null}}],"edges":[{{"id":"ab","kind":"flow","source":"a","target":"b"}},{{"id":"ac","kind":"flow","source":"a","target":"c"}},{{"id":"bc","kind":"flow","source":"b","target":"c"}}],"defaultRouting":"{routing}"}}"#
            ))
            .unwrap();
            let s = compute(&g, None, &BTreeSet::new(), &LayoutOptions::default()).unwrap();
            arqlet_scene::build_scene(&s).unwrap()
        };
        let plain = draw("polyline");
        let rounded = draw("roundedPolyline");
        assert!(plain.routes.iter().all(|r| !r.rounded));
        assert!(rounded.routes.iter().all(|r| r.rounded));
        for (a, b) in plain.routes.iter().zip(&rounded.routes) {
            assert_eq!(a.points.first(), b.points.first());
            assert_eq!(a.points.last(), b.points.last());
        }
    }

    /// A self-loop on a circle leaves and returns at two different points of its border, on every routing style.
    #[test]
    fn a_self_loop_on_a_circle_has_two_distinct_ports() {
        for routing in ["orthogonal", "straight"] {
            let g: Graph = serde_json::from_str(&format!(
                r#"{{"nodes":[{{"id":"a","kind":"node","label":"A","parentId":null,"shape":"circle"}},{{"id":"b","kind":"node","label":"B","parentId":null}}],"edges":[{{"id":"ab","kind":"flow","source":"a","target":"b"}},{{"id":"aa","kind":"flow","source":"a","target":"a"}}],"defaultRouting":"{routing}"}}"#
            ))
            .unwrap();
            let s = compute(&g, None, &BTreeSet::new(), &LayoutOptions::default()).unwrap();
            let port = |endpoint: &str| {
                s.resolved_ports
                    .iter()
                    .find(|p| p.edge_id == "aa" && p.endpoint == endpoint)
                    .map(|p| (p.position.x, p.position.y))
                    .unwrap()
            };
            let (from, to) = (port("source"), port("target"));
            assert!(
                (from.0 - to.0).p_hypot(from.1 - to.1) > 10.,
                "{routing}: {from:?} {to:?}"
            );
            let route = s.routes.iter().find(|r| r.id == "aa").unwrap();
            assert!(route.points.len() > 2, "{routing}: {:?}", route.points);
        }
    }

    /// A free direction (`auto`) chooses an orientation per area, and the snapshot says which. A declared direction chooses nothing, so
    /// nothing is recorded and the output of such a layout is unchanged.
    #[test]
    fn the_orientation_a_free_direction_chose_is_in_the_snapshot() {
        let graph = |direction: &str| -> Graph {
            serde_json::from_str(&format!(
                r#"{{"nodes":[{{"id":"g","kind":"n","label":"G","parentId":null}},{{"id":"a","kind":"n","label":"A","parentId":"g"}},{{"id":"b","kind":"n","label":"B","parentId":"g"}},{{"id":"c","kind":"n","label":"C","parentId":"g"}}],"edges":[{{"id":"ab","kind":"f","source":"a","target":"b"}},{{"id":"bc","kind":"f","source":"b","target":"c"}}],"defaultDirection":"{direction}"}}"#
            ))
            .unwrap()
        };
        let free = compute(
            &graph("auto"),
            None,
            &BTreeSet::new(),
            &LayoutOptions::default(),
        )
        .unwrap();
        assert!(
            free.area_orientations.contains_key("<root>"),
            "{:?}",
            free.area_orientations
        );
        assert!(
            free.area_orientations.contains_key("g"),
            "{:?}",
            free.area_orientations
        );
        let declared = compute(
            &graph("lr"),
            None,
            &BTreeSet::new(),
            &LayoutOptions::default(),
        )
        .unwrap();
        assert!(declared.area_orientations.is_empty());
        assert!(serde_json::to_value(&declared)
            .unwrap()
            .get("areaOrientations")
            .is_none());
        // An edit that places only one area again keeps the choice of the others.
        let dirty: BTreeSet<String> = ["g".to_string()].into();
        let again = compute(
            &graph("auto"),
            Some(&free),
            &dirty,
            &LayoutOptions::default(),
        )
        .unwrap();
        assert_eq!(again.area_orientations, free.area_orientations);
    }

    /// Loops do not disturb the arrangement of any strategy: the drawing is complete, finite, and every loop is its own route
    /// with bends, also in a tree (where the tree skeleton ignores loops) and in an organic area.
    #[test]
    fn several_loops_are_drawn_in_every_strategy() {
        for strategy in ["none", "organic", "tree", "radial"] {
            let direction = if matches!(strategy, "radial" | "organic") {
                "auto"
            } else {
                "lr"
            };
            let g: Graph = serde_json::from_str(&format!(
                r#"{{"nodes":[{{"id":"a","kind":"n","label":"A","parentId":null}},{{"id":"b","kind":"n","label":"B","parentId":null}},{{"id":"c","kind":"n","label":"C","parentId":null,"shape":"circle"}}],"edges":[{{"id":"ab","kind":"f","source":"a","target":"b"}},{{"id":"ac","kind":"f","source":"a","target":"c"}},{{"id":"a1","kind":"f","source":"a","target":"a"}},{{"id":"a2","kind":"f","source":"a","target":"a"}},{{"id":"b1","kind":"f","source":"b","target":"b"}},{{"id":"c1","kind":"f","source":"c","target":"c"}},{{"id":"c2","kind":"f","source":"c","target":"c"}}],"defaultStrategy":"{strategy}","defaultDirection":"{direction}"}}"#
            ))
            .unwrap();
            let s = compute(&g, None, &BTreeSet::new(), &LayoutOptions::default())
                .unwrap_or_else(|e| panic!("{strategy}: {e}"));
            assert_eq!(s.boxes.len(), 3, "{strategy}");
            assert!(
                s.boxes
                    .values()
                    .all(|b| [b.x, b.y, b.width, b.height].iter().all(|v| v.is_finite())),
                "{strategy}"
            );
            for id in ["a1", "a2", "b1", "c1", "c2"] {
                let route = s
                    .routes
                    .iter()
                    .find(|r| r.id == id)
                    .unwrap_or_else(|| panic!("{strategy}: no route {id}"));
                assert!(route.bundle_of.is_none(), "{strategy}: {id}");
                assert!(
                    route.points.len() > 2,
                    "{strategy}: {id} {:?}",
                    route.points
                );
                assert!(
                    route
                        .points
                        .iter()
                        .all(|p| p.x.is_finite() && p.y.is_finite()),
                    "{strategy}: {id}"
                );
            }
        }
    }

    /// A label the user put somewhere stays there while the place is free; where it is not, the label is placed again and the
    /// issue says so.
    #[test]
    fn a_label_stays_where_the_user_put_it_while_the_place_is_free() {
        let g: Graph = serde_json::from_str(
            r#"{"nodes":[{"id":"a","kind":"n","label":"A","parentId":null},{"id":"b","kind":"n","label":"B","parentId":null}],"edges":[{"id":"ab","kind":"f","source":"a","target":"b"}]}"#,
        )
        .unwrap();
        let mut options = LayoutOptions::default();
        options.edge_labels.insert(
            "ab".into(),
            LabelSpec {
                text: "calls".into(),
                width: 60.,
                height: 18.,
                anchor: false,
            },
        );
        let base = compute(&g, None, &BTreeSet::new(), &options).unwrap();
        let automatic = base
            .labels
            .iter()
            .find(|l| l.id == "ab")
            .unwrap()
            .bounds
            .clone();
        // A free place far from everything.
        options
            .label_positions
            .insert("ab".into(), Point { x: 900., y: 700. });
        let moved = compute(&g, None, &BTreeSet::new(), &options).unwrap();
        let at = &moved.labels.iter().find(|l| l.id == "ab").unwrap().bounds;
        assert_eq!((at.x, at.y), (900., 700.));
        assert!(!moved
            .routing_issues
            .iter()
            .any(|i| i.contains("does not fit")));
        // On top of a node the place is not free: the label is placed again, as without a position, and the issue says so.
        let node = &base.boxes["a"];
        options.label_positions.insert(
            "ab".into(),
            Point {
                x: node.x + 5.,
                y: node.y + 5.,
            },
        );
        let blocked = compute(&g, None, &BTreeSet::new(), &options).unwrap();
        let again = &blocked.labels.iter().find(|l| l.id == "ab").unwrap().bounds;
        assert_eq!((again.x, again.y), (automatic.x, automatic.y));
        assert!(
            blocked
                .routing_issues
                .iter()
                .any(|i| i.contains("label ab does not fit")),
            "{:?}",
            blocked.routing_issues
        );
    }

    /// Complete bundling merges parallel edges, but never the loops of one node.
    #[test]
    fn loops_of_one_node_are_not_bundled() {
        let g: Graph = serde_json::from_str(
            r#"{"nodes":[{"id":"a","kind":"node","label":"A","parentId":null},{"id":"b","kind":"node","label":"B","parentId":null}],"edges":[{"id":"p1","kind":"f","source":"a","target":"b"},{"id":"p2","kind":"f","source":"a","target":"b"},{"id":"l1","kind":"f","source":"a","target":"a"},{"id":"l2","kind":"f","source":"a","target":"a"}]}"#,
        )
        .unwrap();
        let route = |id: &str| Route::new(id, vec![Point { x: 0., y: 0. }, Point { x: 1., y: 1. }]);
        let routes = bundle_complete(&g, vec![route("p1"), route("p2"), route("l1"), route("l2")]);
        let leader_of = |id: &str| {
            routes
                .iter()
                .find(|r| r.id == id)
                .unwrap()
                .bundle_of
                .clone()
        };
        assert_eq!(leader_of("p2").as_deref(), Some("p1"));
        assert_eq!((leader_of("l1"), leader_of("l2")), (None, None));
    }

    /// The metrics measure the drawn geometry: with a polyline style the bends are those of the pulled route, and the
    /// default configuration measures the routes as they are.
    #[test]
    fn the_published_drawing_is_what_the_scene_draws() {
        let build = |routing: Option<&str>| {
            let style = routing.map_or(String::new(), |r| format!(r#","defaultRouting":"{r}""#));
            let g: Graph = serde_json::from_str(&format!(
                r#"{{"nodes":[{{"id":"a","kind":"node","label":"A","parentId":null}},{{"id":"b","kind":"node","label":"B","parentId":null}},{{"id":"c","kind":"node","label":"C","parentId":null}}],"edges":[{{"id":"ab","kind":"flow","source":"a","target":"b"}},{{"id":"ac","kind":"flow","source":"a","target":"c"}},{{"id":"bc","kind":"flow","source":"b","target":"c"}}]{style}}}"#
            ))
            .unwrap();
            compute(&g, None, &BTreeSet::new(), &LayoutOptions::default()).unwrap()
        };
        let points_of = |s: &Snapshot| -> Vec<(String, Vec<(f64, f64)>)> {
            published_drawing(s)
                .edges
                .iter()
                .map(|e| (e.id.clone(), e.points.iter().map(|p| (p.x, p.y)).collect()))
                .collect()
        };
        let routes_of = |s: &Snapshot| -> Vec<(String, Vec<(f64, f64)>)> {
            s.routes
                .iter()
                .map(|r| (r.id.clone(), r.points.iter().map(|p| (p.x, p.y)).collect()))
                .collect()
        };
        let corners_of = |s: &Snapshot| -> Vec<(String, Vec<(f64, f64)>)> {
            arqlet_scene::build_corner_scene(s)
                .unwrap()
                .routes
                .iter()
                .map(|r| (r.id.clone(), r.points.iter().map(|p| (p.x, p.y)).collect()))
                .collect()
        };
        // The default measures the routes as the router produced them.
        let plain = build(None);
        assert_eq!(points_of(&plain), routes_of(&plain));
        // A polyline style measures the pulled route, and a rounded one its corners, not the samples of its arcs.
        let taut = build(Some("polyline"));
        assert_eq!(points_of(&taut), corners_of(&taut));
        let rounded = build(Some("roundedPolyline"));
        assert_eq!(points_of(&rounded), corners_of(&rounded));
    }

    /// The polyline is drawn only when no plainer non-straight style is listed with it.
    #[test]
    fn a_list_with_a_plainer_style_is_not_drawn_as_polyline() {
        use arqlet_model::RoutingStyle::*;
        let list = |styles: &[RoutingStyle]| RoutingConstraint::Allowed(styles.to_vec());
        assert!(list(&[Polyline]).picks(Polyline));
        assert!(!list(&[Polyline, Orthogonal]).picks(Polyline));
        assert!(!list(&[Polyline, RoundedOrthogonal]).picks(Polyline));
        assert!(list(&[RoundedPolyline]).picks(RoundedPolyline));
        assert!(list(&[RoundedPolyline]).rounds());
        assert!(!list(&[RoundedPolyline, Polyline]).rounds());
        assert!(list(&[Polyline, Straight]).picks(Polyline));
        assert!(!RoutingConstraint::Auto.picks(Polyline));
    }

    /// The crossing markers of a pulled route lie on the border of their container and on the route that is drawn, not
    /// on the orthogonal route they were first found on.
    #[test]
    fn polyline_crossings_lie_on_the_drawn_route() {
        let g: Graph = serde_json::from_str(
            r#"{"nodes":[{"id":"g1","kind":"group","label":"G1","parentId":null},{"id":"g2","kind":"group","label":"G2","parentId":null},{"id":"a","kind":"node","label":"A","parentId":"g1"},{"id":"a2","kind":"node","label":"A2","parentId":"g1"},{"id":"b","kind":"node","label":"B","parentId":"g2"},{"id":"b2","kind":"node","label":"B2","parentId":"g2"}],"edges":[{"id":"ab","kind":"flow","source":"a","target":"b"},{"id":"a2b2","kind":"flow","source":"a2","target":"b2"},{"id":"ab2","kind":"flow","source":"a","target":"b2"},{"id":"a2b","kind":"flow","source":"a2","target":"b"}],"defaultRouting":"polyline"}"#,
        )
        .unwrap();
        let s = compute(&g, None, &BTreeSet::new(), &LayoutOptions::default()).unwrap();
        let scene = arqlet_scene::build_scene(&s).unwrap();
        assert!(!scene.crossings.is_empty());
        for c in &scene.crossings {
            let container = scene
                .nodes
                .iter()
                .find(|n| n.node.id == c.container_id)
                .unwrap();
            let b = &container.bounds;
            let on_border = ((c.position.x - b.x).abs() < 1e-6
                || (c.position.x - (b.x + b.width)).abs() < 1e-6
                || (c.position.y - b.y).abs() < 1e-6
                || (c.position.y - (b.y + b.height)).abs() < 1e-6)
                && c.position.x >= b.x - 1e-6
                && c.position.x <= b.x + b.width + 1e-6
                && c.position.y >= b.y - 1e-6
                && c.position.y <= b.y + b.height + 1e-6;
            assert!(
                on_border,
                "{c:?} is not on the border of {}",
                c.container_id
            );
            let route = scene.routes.iter().find(|r| r.id == c.edge_id).unwrap();
            let on_route = route.points.windows(2).any(|w| {
                let cross = (w[1].x - w[0].x) * (c.position.y - w[0].y)
                    - (w[1].y - w[0].y) * (c.position.x - w[0].x);
                let len = (w[1].x - w[0].x).p_hypot(w[1].y - w[0].y).max(1.);
                cross.abs() / len < 1e-6
                    && c.position.x >= w[0].x.min(w[1].x) - 1e-6
                    && c.position.x <= w[0].x.max(w[1].x) + 1e-6
                    && c.position.y >= w[0].y.min(w[1].y) - 1e-6
                    && c.position.y <= w[0].y.max(w[1].y) + 1e-6
            });
            assert!(on_route, "{c:?} is not on the drawn route {}", c.edge_id);
        }
    }

    /// Every named style is drawn: `bus` was the last one refused as undrawn.
    #[test]
    fn every_named_style_is_drawn() {
        let err = compute(
            &pair("bus"),
            None,
            &BTreeSet::new(),
            &LayoutOptions::default(),
        );
        // Every named style is drawn now (`bus` since #132): none is refused as undrawn.
        assert!(err.is_ok(), "{err:?}");
    }
}

#[cfg(test)]
mod routing_style_tests {
    use super::*;

    /// Root straight, one container orthogonal: the edges inside the container are orthogonal, the outer edge is a
    /// straight segment. The drawing mixes the styles and is not refused.
    #[test]
    fn a_drawing_mixes_straight_and_orthogonal_edges_by_area() {
        let g: Graph = serde_json::from_str(
            r#"{"nodes":[{"id":"g","kind":"group","label":"G","parentId":null},{"id":"a","kind":"node","label":"A","parentId":"g"},{"id":"b","kind":"node","label":"B","parentId":"g"},{"id":"c","kind":"node","label":"C","parentId":null}],"edges":[{"id":"ab","kind":"flow","source":"a","target":"b"},{"id":"ac","kind":"flow","source":"a","target":"c"}],"defaultRouting":"straight","containerRouting":{"g":"orthogonal"}}"#,
        )
        .unwrap();
        let s = compute(&g, None, &BTreeSet::new(), &LayoutOptions::default()).unwrap();
        assert_eq!(s.straight_edges, vec!["ac".to_string()]);
        let ac = s.routes.iter().find(|r| r.id == "ac").unwrap();
        assert_eq!(ac.points.len(), 2);
        let ab = s.routes.iter().find(|r| r.id == "ab").unwrap();
        assert!(
            ab.points
                .windows(2)
                .all(|w| w[0].x == w[1].x || w[0].y == w[1].y),
            "orthogonal segments only"
        );
    }

    /// The list order is no preference: the same allowed set gives the same drawing in either order.
    #[test]
    fn allowed_list_order_does_not_change_the_drawing() {
        let make = |list: &str| -> Graph {
            serde_json::from_str(&format!(
                r#"{{"nodes":[{{"id":"a","kind":"node","label":"A","parentId":null}},{{"id":"b","kind":"node","label":"B","parentId":null}},{{"id":"c","kind":"node","label":"C","parentId":null}}],"edges":[{{"id":"ab","kind":"flow","source":"a","target":"b"}},{{"id":"bc","kind":"flow","source":"b","target":"c"}}],"defaultRouting":{list}}}"#
            ))
            .unwrap()
        };
        let one = compute(
            &make(r#"["straight","orthogonal"]"#),
            None,
            &BTreeSet::new(),
            &LayoutOptions::default(),
        )
        .unwrap();
        let two = compute(
            &make(r#"["orthogonal","straight"]"#),
            None,
            &BTreeSet::new(),
            &LayoutOptions::default(),
        )
        .unwrap();
        assert_eq!(one.straight_edges, two.straight_edges);
        let points = |s: &Snapshot| {
            s.routes
                .iter()
                .map(|r| r.points.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(points(&one), points(&two));
    }

    /// An explicit root `orthogonal` is a binding requirement: a container's legacy straight option conflicts with it by name.
    #[test]
    fn the_legacy_option_conflicts_with_an_authored_orthogonal_root() {
        let g: Graph = serde_json::from_str(
            r#"{"nodes":[{"id":"a","kind":"node","label":"A","parentId":null},{"id":"b","kind":"node","label":"B","parentId":null}],"edges":[{"id":"ab","kind":"flow","source":"a","target":"b"}],"defaultRouting":"orthogonal"}"#,
        )
        .unwrap();
        let options = LayoutOptions {
            edge_routing: Some(EdgeRouting::Straight),
            ..LayoutOptions::default()
        };
        let err = compute(&g, None, &BTreeSet::new(), &options).unwrap_err();
        assert!(err.contains("routing conflict for the root"), "{err}");
    }

    /// The legacy option applies where nothing is authored: the root edge takes it, and the container's own entry is kept.
    #[test]
    fn the_legacy_option_applies_only_where_nothing_is_authored() {
        let g: Graph = serde_json::from_str(
            r#"{"nodes":[{"id":"g","kind":"group","label":"G","parentId":null},{"id":"a","kind":"node","label":"A","parentId":"g"},{"id":"b","kind":"node","label":"B","parentId":"g"},{"id":"c","kind":"node","label":"C","parentId":null},{"id":"d","kind":"node","label":"D","parentId":null}],"edges":[{"id":"ab","kind":"flow","source":"a","target":"b"},{"id":"cd","kind":"flow","source":"c","target":"d"}],"containerRouting":{"g":"straight"}}"#,
        )
        .unwrap();
        // The option agrees with the container's entry, so no conflict; it decides the root's edge.
        let options = LayoutOptions {
            edge_routing: Some(EdgeRouting::Straight),
            ..LayoutOptions::default()
        };
        let s = compute(&g, None, &BTreeSet::new(), &options).unwrap();
        assert_eq!(s.straight_edges, vec!["ab".to_string(), "cd".to_string()]);
        let plain = compute(&g, None, &BTreeSet::new(), &LayoutOptions::default()).unwrap();
        assert_eq!(
            plain.straight_edges,
            vec!["ab".to_string()],
            "without the option the root edge is orthogonal"
        );
    }
}

#[cfg(test)]
mod auto_choice_tests {
    use super::*;

    /// The fixture with its routing replaced: `routing` is a style name, or a JSON value written as text.
    fn with_routing(json: &str, root: &str, container: Option<(&str, &str)>) -> Graph {
        let mut v: serde_json::Value = serde_json::from_str(json).unwrap();
        v["defaultRouting"] = serde_json::from_str(root).unwrap();
        if let Some((id, value)) = container {
            v["containerRouting"] = serde_json::json!({ id: serde_json::from_str::<serde_json::Value>(value).unwrap() });
        }
        serde_json::from_value(v).unwrap()
    }

    fn drawn(json: &str, root: &str, container: Option<(&str, &str)>) -> Snapshot {
        compute(
            &with_routing(json, root, container),
            None,
            &BTreeSet::new(),
            &LayoutOptions {
                layered_construction: false,
                hierarchical_ordering: false,
                ..LayoutOptions::default()
            },
        )
        .unwrap()
    }

    /// Where a straight segment scores better than the orthogonal route it replaces (no bends), `auto` draws it straight,
    /// and its conflict key equals the one of drawing the whole graph straight.
    #[test]
    fn auto_draws_straight_when_it_scores_better() {
        let json = include_str!("../../../examples/fixtures/routing/auto-straight-wins.json");
        let auto = drawn(json, "\"auto\"", None);
        assert!(
            auto.straight_edges.contains(&"ab".to_string()),
            "{:?}",
            auto.straight_edges
        );
        let straight = drawn(json, "\"straight\"", None);
        assert_eq!(published_key(&auto), published_key(&straight));
    }

    /// Where a straight segment would run through a node, `auto` keeps the orthogonal route, and the drawing has no routing
    /// issue.
    #[test]
    fn auto_keeps_orthogonal_when_straight_would_cross_a_node() {
        let json = include_str!("../../../examples/fixtures/routing/auto-orthogonal-wins.json");
        let auto = drawn(json, "\"auto\"", None);
        assert!(
            !auto.straight_edges.contains(&"ab".to_string()),
            "{:?}",
            auto.straight_edges
        );
        assert!(auto.routing_issues.is_empty(), "{:?}", auto.routing_issues);
    }

    /// The refinement keeps the straight edges on their ports and their style, and the orthogonal edges orthogonal.
    #[test]
    fn refinement_keeps_straight_edges_on_their_ports() {
        let json = include_str!("../../../examples/fixtures/routing/auto-two-areas.json");
        let before = drawn(json, "\"auto\"", Some(("g", "\"auto\"")));
        assert!(!before.straight_edges.is_empty());
        let after = reroute(&before);
        assert_eq!(after.straight_edges, before.straight_edges);
        for id in &after.straight_edges {
            let route = after.routes.iter().find(|r| &r.id == id).unwrap();
            let end = |endpoint: &str| {
                after
                    .resolved_ports
                    .iter()
                    .find(|p| &p.edge_id == id && p.endpoint == endpoint)
                    .unwrap()
                    .position
                    .clone()
            };
            assert_eq!(
                route.points,
                vec![end("source"), end("target")],
                "straight edge {id}"
            );
        }
        for route in after
            .routes
            .iter()
            .filter(|r| !after.straight_edges.contains(&r.id))
        {
            assert!(
                route
                    .points
                    .windows(2)
                    .all(|w| w[0].x == w[1].x || w[0].y == w[1].y),
                "orthogonal {}",
                route.id
            );
        }
    }

    /// Two areas, one choice each. The automatic result is the best of the fixed combinations of the root and the container
    /// (by the conflict key), and it draws no routing issue. The choice is per area in sequence, not a global search.
    #[test]
    fn auto_matches_the_best_combination_of_two_areas() {
        let json = include_str!("../../../examples/fixtures/routing/auto-two-areas.json");
        let auto = drawn(json, "\"auto\"", Some(("g", "\"auto\"")));
        assert!(auto.routing_issues.is_empty(), "{:?}", auto.routing_issues);
        let auto_key = published_key(&auto).unwrap();
        let mut best: Option<Vec<i64>> = None;
        for root in ["\"straight\"", "\"orthogonal\""] {
            for inner in ["\"straight\"", "\"orthogonal\"", "\"auto\""] {
                let key = published_key(&drawn(json, root, Some(("g", inner)))).unwrap();
                if best.as_ref().is_none_or(|b| key < *b) {
                    best = Some(key);
                }
            }
        }
        assert_eq!(Some(auto_key), best);
    }
}

#[cfg(test)]
mod second_gate_tests {
    use super::*;

    #[test]
    fn the_second_gate_error_round_trips_its_counts() {
        let error = format!(
            "{SECOND_GATE_OVER}{} crossings, {} boxes",
            1_234_567_u64, 89_u64
        );
        assert_eq!(parse_second_gate_over(&error), Some((1_234_567, 89)));
        assert_eq!(parse_second_gate_over("Local toggle declined: x"), None);
        assert_eq!(
            parse_second_gate_over(&format!("{SECOND_GATE_OVER}x crossings, 1 boxes")),
            None
        );
    }

    #[test]
    fn the_gate_asks_for_a_tier_and_names_the_target() {
        let mut options = LayoutOptions::default();
        assert!(second_gate_request(&options).is_none());
        options.level_of_detail = Some(arqlet_model::LevelOfDetail {
            detail_second_gate: Some(arqlet_model::detail::SecondGate::Warn),
            ..Default::default()
        });
        assert!(second_gate_request(&options).is_none(), "no tier, no gate");
        let level = options.level_of_detail.as_mut().unwrap();
        level.detail = Some(arqlet_model::detail::DetailTier::Full);
        assert_eq!(second_gate_request(&options).unwrap().2, 250_000);
        options.level_of_detail.as_mut().unwrap().detail_target_ms = Some(40);
        assert_eq!(second_gate_request(&options).unwrap().2, 40_000);
    }
}
