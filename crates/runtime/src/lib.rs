//! Import, bounded view selection and revision-checked editing.
#[cfg(test)]
use arqlet_model::math::PortableMath;
use arqlet_model::StableSort;
pub(crate) mod batch;
pub(crate) mod binary;
pub mod bookmark;
pub mod budget;
pub(crate) mod build;
pub mod build_frame;
pub mod cap;
/// Provisional (phase timings): the clock a host installs for `timings: true` (`arqlet_model::clock`).
pub use arqlet_model::clock;
pub mod change_marks;
pub mod changes;
pub(crate) mod column_load;
pub mod columns;
pub mod components;
pub mod containers;
pub mod content;
pub mod coordinator;
pub(crate) mod deferred;
pub mod demand;
pub mod details;
pub mod diff;
pub mod engine_session;
pub mod estimate;
pub mod execution;
mod fields;
pub mod filter;
pub mod find;
mod focus;
pub mod frame;
pub mod graph_form;
pub mod guard;
mod hidden_rows;
pub mod hierarchy;
pub mod history;
pub mod holds;
pub mod host;
mod import_stream;
pub(crate) mod join;
mod lens_parents;
mod lens_query;
mod lens_render;
mod lens_rows;
mod lens_share;
mod lens_state;
pub(crate) mod lookup;
pub mod memory;
mod names;
mod orientation;
pub mod overlay_view;
pub mod overview;
pub mod patch;
pub mod peek;
pub mod port_edit;
pub mod property_columns;
mod property_index;
pub mod protocol;
pub mod query;
pub(crate) mod reads;
pub mod rows;
mod scene_difference;
pub mod scope;
pub mod session;
pub mod session_store;
pub mod settle;
pub mod shared_sessions;
pub mod shared_views;
mod simulate;
pub use simulate::{
    MAX_NODES as SIMULATE_MAX_NODES, MAX_STEPS_PER_CALL as SIMULATE_MAX_STEPS_PER_CALL,
};
mod row_lift;
mod subgraph;
mod toggle_carry;
pub mod trace;
pub mod views;
mod warm_import;

use execution::{
    ArchiveEntry, CandidateId, CandidateOutcome, CandidateRecord, Exclusion, InputIdentity,
    JobReport, Publication, StrategyCapabilities, WorkCounters,
};

/// The number of archive entries a refinement keeps.
pub const ARCHIVE_CAPACITY: usize = 8;

/// The bounded archive kept while a refinement reduces its candidates: the best `ARCHIVE_CAPACITY` measured candidates by
/// key, ties by candidate order, one entry per distinct geometry. It follows the rule of `archive_indices` and is kept
/// during the run, so every publication can carry it. Metadata only.
#[derive(Default)]
struct Archive {
    /// Best first. Each entry keeps its snapshot, so the archive can be refined; publications carry only the metadata.
    slots: Vec<(ArchiveEntry, Snapshot)>,
    seen: BTreeSet<String>,
    candidates: usize,
}

impl Archive {
    /// A candidate that produced no snapshot: it takes a position, but cannot enter the archive.
    fn skip(&mut self) {
        self.candidates += 1;
    }

    /// The metadata of the entries, best first.
    fn metadata(&self) -> Vec<ArchiveEntry> {
        self.slots.iter().map(|(entry, _)| entry.clone()).collect()
    }

    /// A candidate with a snapshot. Its geometry is recorded as seen even when unmeasurable, as the log's duplicate rule
    /// does; only a measured candidate can enter the archive.
    fn observe(&mut self, strategy: &str, option: &Snapshot, key: Option<&[i64]>) {
        let index = self.candidates;
        self.candidates += 1;
        let Some(fingerprint) = geometry_fingerprint(option) else {
            return;
        };
        if !self.seen.insert(fingerprint.clone()) {
            return;
        }
        let Some(key) = key else {
            return;
        };
        self.slots.push((
            ArchiveEntry {
                index,
                strategy: strategy.to_string(),
                key: key.to_vec(),
                geometry_fingerprint: fingerprint,
            },
            option.clone(),
        ));
        self.slots
            .stable_sort_by(|a, b| a.0.key.cmp(&b.0.key).then(a.0.index.cmp(&b.0.index)));
        self.slots.truncate(ARCHIVE_CAPACITY);
    }
}
use arqlet_model::*;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[cfg(all(feature = "benchmark-timings", not(target_arch = "wasm32")))]
fn stage_timer_start() -> std::time::Instant {
    std::time::Instant::now()
}

#[cfg(not(all(feature = "benchmark-timings", not(target_arch = "wasm32"))))]
fn stage_timer_start() {}

#[cfg(all(feature = "benchmark-timings", not(target_arch = "wasm32")))]
fn stage_elapsed_nanos(start: std::time::Instant) -> u64 {
    u64::try_from(start.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

#[cfg(not(all(feature = "benchmark-timings", not(target_arch = "wasm32"))))]
fn stage_elapsed_nanos(_: ()) -> u64 {
    0
}

/// Upper bound for host-requested parallelism. Results never depend on the value.
pub const MAX_THREADS: usize = 8;

pub fn import_view(json: &str, limit: usize) -> Result<Snapshot, String> {
    let graph: Graph = serde_json::from_str(json).map_err(|e| e.to_string())?;
    import_graph(graph, limit)
}

/// The largest view an import may select (nodes, before the ancestors of the selected nodes are added).
pub const MAX_VIEW_LIMIT: usize = 10_000;

/// Selects the view of an import: the connected neighbourhood of the most connected node, then, when that neighbourhood
/// is exhausted before the limit, the neighbourhood of the next most connected node, until the limit is reached. A
/// graph whose nodes form one component is selected exactly as before. Ancestors of the selected nodes are added after.
/// The layout options an import starts from: the defaults, with the keys of `patch` set (as `configure` sets them).
/// #710: a key of `options.hidden` in a request that the filter does not know is refused (as `filter` refuses it), not left out.
/// Only requests are checked: a stored snapshot or bookmark is read as it was.
pub(crate) fn check_hidden_keys(options: &serde_json::Value) -> Result<(), String> {
    let known = ["nodeKinds", "nodes", "edgeKinds", "compact"];
    match options
        .get("hidden")
        .and_then(|h| h.as_object())
        .and_then(|h| h.keys().find(|k| !known.contains(&k.as_str())))
    {
        Some(key) => Err(format!(
            "options: hidden has no key {key:?} (nodeKinds, nodes, edgeKinds, compact)"
        )),
        None => Ok(()),
    }
}

/// The layout options of a JSON object of overrides over the defaults. Used by the import operation and the bench tool.
pub fn options_from_patch(patch: &serde_json::Value) -> Result<LayoutOptions, String> {
    check_hidden_keys(patch)?;
    let mut merged = serde_json::to_value(LayoutOptions::default()).map_err(|e| e.to_string())?;
    for (key, value) in patch.as_object().ok_or("Options must be an object")? {
        merged[key] = value.clone();
    }
    let mut options: LayoutOptions = serde_json::from_value(merged).map_err(|e| e.to_string())?;
    options.normalize_container_sizing();
    options.validate_container_sizing()?;
    options.validate_grouping()?;
    options.normalize_communities();
    options.validate_communities()?;
    Ok(options)
}

pub fn import_graph(graph: Graph, limit: usize) -> Result<Snapshot, String> {
    import_graph_with(graph, limit, &LayoutOptions::default())
}

/// An import with options: the rows, ports and labels a notation needs are checked by the first layout (ADR 0011).
pub fn import_graph_with(
    graph: Graph,
    limit: usize,
    options: &LayoutOptions,
) -> Result<Snapshot, String> {
    import_graph_counted(graph, limit, options).map(|(snapshot, _)| snapshot)
}

/// The source graph as the view projects it (provisional): the groups the data gives (`groups`) and then the communities
/// of the containers that are still large (`communities`) as containers of their own (`arqlet_layout::communities`). Only
/// the view sees them; the snapshot keeps the source graph itself, and every projection derives them again.
pub fn structured<'a>(
    source: &'a Graph,
    options: &LayoutOptions,
) -> Result<std::borrow::Cow<'a, Graph>, String> {
    let compact = options.hidden.compacts();
    // The grouping priority first (ADR 0022 §2): a non-default one hands the rest of the projection another tree.
    let prioritized = !arqlet_model::grouping::is_default(&options.grouping_priority);
    if !derives_groups(options) && !prioritized && !options.swimlanes_on() {
        if !compact {
            return Ok(std::borrow::Cow::Borrowed(source));
        }
        // A compacting filter: the view without what it hides.
        return Ok(std::borrow::Cow::Owned(filter::without_hidden(
            source,
            &options.hidden.removal(),
        )));
    }
    // Provisional (#262): each step hands the graph on as it is when it changes nothing (a copy of a million-node graph
    // for every step otherwise); the result equals what the copying steps gave.
    use std::borrow::Cow;
    // Provisional (#1115): the lanes of `swimlanes` are taken out of the tree (bands of their pool).
    let source: Cow<'a, Graph> = match options
        .swimlanes
        .as_ref()
        .filter(|_| options.swimlanes_on())
    {
        Some(lanes) => Cow::Owned(arqlet_layout::communities::with_swimlanes(
            source,
            lanes,
            &options.collapsed_lanes,
        )?),
        None => Cow::Borrowed(source),
    };
    let source: Cow<'a, Graph> = if prioritized {
        Cow::Owned(arqlet_layout::communities::with_grouping_priority(
            &source,
            &options.grouping_priority,
        )?)
    } else {
        source
    };
    // Provisional (#727): the collapsed lanes of the first criterion are containers the projection collapses.
    let source: Cow<'a, Graph> = if options.collapsed_lanes.is_empty() || options.swimlanes_on() {
        source
    } else {
        Cow::Owned(arqlet_layout::communities::with_collapsed_lanes(
            &source,
            &options.grouping_priority,
            &options.collapsed_lanes,
        )?)
    };
    let given: Cow<'a, Graph> = if options.groups.is_empty() {
        source
    } else {
        Cow::Owned(arqlet_layout::communities::with_given_groups(
            &source,
            &options.groups,
        )?)
    };
    // Provisional (#855): the focus set as one container of the root area (`focusBlock`).
    let given: Cow<'a, Graph> = match focus_block(options) {
        Some(set) => match arqlet_layout::communities::with_focus_block(&given, set) {
            Some(blocked) => Cow::Owned(blocked),
            None => given,
        },
        None => given,
    };
    let grouped = arqlet_layout::communities::with_community_containers_cow(
        given,
        options.communities,
        &hubs_of(&options.community_hubs),
        &detection_of(options)?,
    )?;
    // Containers shown in part (`reveal`): the children not shown gathered in a rest.
    let view: Cow<'a, Graph> = if options.partial.is_empty() {
        grouped
    } else {
        Cow::Owned(arqlet_layout::communities::with_partial(
            &grouped,
            &options.partial,
        )?)
    };
    Ok(if compact {
        Cow::Owned(filter::without_hidden(&view, &options.hidden.removal()))
    } else {
        view
    })
}

/// Provisional: the groups and communities the view of `graph` adds (`structured` with `options`' `groups`,
/// `communities` and `communityHubs`), as the `groups` option takes them: for every node that one of them holds, the path
/// of their labels from its container down (outermost first). Computed once by a host (in a backend, for a large graph),
/// kept with the graph, and given back as `groups`, it makes the view's containers without Louvain: an import with these
/// groups and the same `communities` divides nothing further. The containers are then of kind `group` (ids `group:…`),
/// with the same members and labels; two of one container whose labels are equal are told apart by ` (2)`, ` (3)`, … in
/// the order of the view.
pub fn community_groups(
    graph: &Graph,
    options: &LayoutOptions,
) -> Result<BTreeMap<String, Vec<String>>, String> {
    validate(graph)?;
    let structure_only = LayoutOptions {
        groups: options.groups.clone(),
        communities: options.communities,
        community_hubs: options.community_hubs.clone(),
        community_algorithm: options.community_algorithm,
        community_resolution: options.community_resolution,
        community_links: options.community_links,
        ..LayoutOptions::default()
    };
    let view = structured(graph, &structure_only)?;
    let original: BTreeSet<&str> = graph.nodes.iter().map(|n| n.id.as_str()).collect();
    let parent: BTreeMap<&str, Option<&str>> = view
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    // A name for every added container, unique among the added containers of its parent.
    let mut used: BTreeMap<(Option<&str>, String), usize> = BTreeMap::new();
    let mut name: BTreeMap<&str, String> = BTreeMap::new();
    for node in view
        .nodes
        .iter()
        .filter(|n| !original.contains(n.id.as_str()))
    {
        let seen = used
            .entry((node.parent_id.as_deref(), node.label.clone()))
            .or_insert(0);
        *seen += 1;
        let unique = if *seen == 1 {
            node.label.clone()
        } else {
            format!("{} ({})", node.label, seen)
        };
        name.insert(node.id.as_str(), unique);
    }
    let mut groups = BTreeMap::new();
    for node in &graph.nodes {
        let mut path = Vec::new();
        let mut at = parent.get(node.id.as_str()).copied().flatten();
        while let Some(p) = at {
            match name.get(p) {
                Some(n) => path.push(n.clone()),
                None => break,
            }
            at = parent.get(p).copied().flatten();
        }
        if !path.is_empty() {
            path.reverse();
            groups.insert(node.id.clone(), path);
        }
    }
    Ok(groups)
}

/// How `communities` finds them (#237): the algorithm and the resolution (1 when unset; else a finite number > 0), for
/// the layout crate.
pub(crate) fn detection_of(
    options: &LayoutOptions,
) -> Result<arqlet_layout::overview::Detection, String> {
    let (algorithm, resolution) = (options.community_algorithm, options.community_resolution);
    let resolution = resolution.unwrap_or(1.);
    if !(resolution.is_finite() && resolution > 0.) {
        return Err("communityResolution must be a number > 0".into());
    }
    Ok(arqlet_layout::overview::Detection {
        algorithm,
        resolution,
        max_links: options.community_links,
    })
}

/// The hubs `communities` leaves out (`LayoutOptions::community_hubs`), for the layout crate.
pub(crate) fn hubs_of(hubs: &arqlet_model::CommunityHubs) -> arqlet_layout::overview::Hubs {
    arqlet_layout::overview::Hubs {
        min_links: hubs.min_links.map(f64::from),
        top: hubs.top,
        nodes: hubs.nodes.iter().cloned().collect(),
    }
}

/// The number of resolved edges of the source graph whose ends have different parents (not siblings): the edges `liftEdges`
/// would lift in a view that shows everything.
pub fn edges_between_non_siblings(graph: &Graph) -> usize {
    edges_between_non_siblings_up_to(graph, usize::MAX)
}

/// `edges_between_non_siblings`, counted up to `limit` (it stops there): enough to compare with a threshold.
fn edges_between_non_siblings_up_to(graph: &Graph, limit: usize) -> usize {
    let parent: std::collections::HashMap<&str, Option<&str>> = graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    graph
        .edges
        .iter()
        .filter(|e| {
            e.target.as_deref().is_some_and(|t| {
                match (parent.get(e.source.as_str()), parent.get(t)) {
                    (Some(a), Some(b)) => a != b,
                    _ => false,
                }
            })
        })
        .take(limit)
        .count()
}

/// The edges a view of `graph` with `options` could lift, counted up to `limit`: with groups the view derives itself
/// (communities, given groups, partial rests), any resolved edge may join two of them, so every resolved edge counts; otherwise
/// the edges between non-siblings of the source's own containers. Review of #435: counting only the source's parents gave 0 on a
/// flat graph with communities, so `"auto"` turned the default rule around there and such views never toggled locally.
fn liftable_edges_up_to(graph: &Graph, options: &LayoutOptions, limit: usize) -> usize {
    if derives_groups(options) {
        graph
            .edges
            .iter()
            .filter(|e| e.target.is_some())
            .take(limit)
            .count()
    } else {
        edges_between_non_siblings_up_to(graph, limit)
    }
}

/// Provisional (ADR 0037): `liftEdges: "auto"` is decided once per import from the graph: edges are lifted when at least
/// `liftEdgesFrom` (default `DEFAULT_LIFT_EDGES_FROM`) edges join nodes that are not siblings; the snapshot's options then
/// carry `true` or `false`, so every later operation of the view (toggle, patch, details) uses the same answer. Deterministic;
/// it depends on the graph and the options, never on a viewport or on zoom.
fn resolve_lift_edges(graph: &Graph, options: &LayoutOptions) -> Option<LayoutOptions> {
    if options.lift_edges != Some(arqlet_model::LiftEdges::Auto) {
        return None;
    }
    let from = options
        .lift_edges_from
        .unwrap_or(arqlet_model::DEFAULT_LIFT_EDGES_FROM);
    let mut resolved = options.clone();
    resolved.lift_edges = Some(if liftable_edges_up_to(graph, options, from) >= from {
        arqlet_model::LiftEdges::On
    } else {
        arqlet_model::LiftEdges::Off
    });
    Some(resolved)
}

/// Whether the view adds containers of its own (communities, given groups, rests of partly shown containers).
fn derives_groups(options: &LayoutOptions) -> bool {
    options.communities > 0
        || !options.groups.is_empty()
        || !options.partial.is_empty()
        || focus_block(options).is_some()
}

/// Provisional (#855): the members of the focus set when the view holds them as one block.
pub(crate) fn focus_block(options: &LayoutOptions) -> Option<&[String]> {
    (options.focus_block && !options.focus_set.is_empty()).then_some(options.focus_set.as_slice())
}

/// Whether the view abstracts (provisional): with derived groups or an initial collapse, the edges between collapsed
/// containers are drawn by one route per pair with their weights (`merge_aggregated_pairs`).
pub(crate) fn abstracts(options: &LayoutOptions) -> bool {
    derives_groups(options) || options.level_of_detail.is_some() || options.lifts_edges()
}

/// Whether the projection draws the edges a collapsed container aggregates once per pair: with a node budget, and when
/// the view abstracts (its collapsed boxes gather many edges).
fn aggregates(options: &LayoutOptions) -> bool {
    options.visible_node_budget > 0 || abstracts(options)
}

/// The containers the first view of an import shows collapsed, besides a node budget's: those `level_of_detail` names
/// (at a depth or deeper, of a kind), else the groups and communities the view added.
/// With the view's index, built once by the caller.
fn initially_collapsed_indexed(
    view: &Graph,
    index: &GraphIndex,
    options: &LayoutOptions,
) -> BTreeSet<String> {
    initially_collapsed_counted(view, index, options).0
}

/// `initially_collapsed_indexed` that also returns the edges the first view draws (only with a budget; else `None`).
fn initially_collapsed_counted(
    view: &Graph,
    index: &GraphIndex,
    options: &LayoutOptions,
) -> (BTreeSet<String>, Option<usize>) {
    let depth = |i: usize| {
        let mut d = 0;
        let mut at = index.parent[i];
        while let Some(p) = at {
            d += 1;
            at = index.parent[p];
        }
        d
    };
    let named: BTreeSet<String> = view
        .nodes
        .iter()
        .enumerate()
        .filter(|(i, _)| index.container[*i])
        .filter(|(i, n)| match &options.level_of_detail {
            Some(c) => c.depth.is_some_and(|d| depth(*i) >= d) || c.kinds.contains(&n.kind),
            None => {
                n.kind == arqlet_layout::communities::COMMUNITY_KIND
                    || n.kind == arqlet_layout::communities::GROUP_KIND
            }
        })
        .map(|(_, n)| n.id.clone())
        .collect();
    // A budget (`nodes`, `edges`) opens the others level by level while the first view stays within it.
    match &options.level_of_detail {
        Some(level) if level.budgeted() => {
            let (collapsed, drawn) = budget::level_budget_collapse_counted(
                view,
                index,
                &named,
                level.nodes.unwrap_or(usize::MAX),
                level.edges.unwrap_or(usize::MAX),
                options.lifts_edges(),
            );
            (collapsed, Some(drawn))
        }
        _ => (named, None),
    }
}

/// The view of the snapshot's source without the decisions that restructure it (nothing shown in part or hidden), and
/// the containers an import with the snapshot's options starts collapsed in it (a compact bookmark keeps the difference).
pub(crate) fn default_view(
    snapshot: &Snapshot,
) -> Result<(std::sync::Arc<Graph>, BTreeSet<String>), String> {
    let mut options = snapshot.options.clone();
    options.partial.clear();
    options.hidden = Default::default();
    let (view, _, _) = structure_of(snapshot, &options)?;
    let mut collapsed = if options.visible_node_budget > 0 {
        budget::initial_collapse(&view, options.visible_node_budget)
    } else {
        BTreeSet::new()
    };
    if abstracts(&options) {
        collapsed.extend(initially_collapsed_indexed(
            &view,
            &GraphIndex::of(&view),
            &options,
        ));
    }
    Ok((view, collapsed))
}

/// The view of a source graph (`project_view`).
pub struct View {
    /// The structured graph (`structured`): the source graph with the communities as containers (shared, as the
    /// snapshot's `structure` keeps it).
    pub graph: std::sync::Arc<Graph>,
    /// The collapsed containers that still exist in it (a community can be gone after the graph changed).
    pub collapsed: BTreeSet<String>,
    /// The projection that is laid out.
    pub projected: Graph,
    /// With communities: what each edge that stands for collapsed content represents (`aggregate_weights`).
    pub weights: BTreeMap<String, AggregateWeight>,
}

/// The edges a collapsed container aggregates, merged: with communities, one edge per pair of visible ends for both
/// directions, with its weights; else (node budget) one per pair and direction.
fn merge_view(
    view: &Graph,
    projected: Graph,
    options: &LayoutOptions,
) -> (Graph, BTreeMap<String, AggregateWeight>) {
    if abstracts(options) {
        let projected = if options.lifts_edges() {
            arqlet_view::lift_edges(projected)
        } else {
            projected
        };
        arqlet_view::merge_aggregated_pairs(view, projected)
    } else {
        (
            arqlet_view::merge_aggregated(view, projected),
            BTreeMap::new(),
        )
    }
}

/// The view of a source graph: the structured graph, the collapsed containers that still exist in it (others are
/// dropped from the set), and the projection. With `merge`, the edges a collapsed container aggregates are merged when
/// `aggregates` holds (`merge_view`). (Edits other than `toggle` do not merge under a node budget, as before communities
/// existed; with communities every view merges.)
pub fn project_view(
    source: &Graph,
    collapsed: &[String],
    options: &LayoutOptions,
    merge: bool,
) -> Result<View, String> {
    let view = std::sync::Arc::new(structured(source, options)?.into_owned());
    project_view_on(view, None, collapsed, options, merge)
}

/// `project_view` on a graph structured already (`structure_of`); with its index when an earlier view projected it (so it
/// is valid).
fn project_view_on(
    view: std::sync::Arc<Graph>,
    validated: Option<&GraphIndex>,
    collapsed: &[String],
    options: &LayoutOptions,
    merge: bool,
) -> Result<View, String> {
    let filtered = derives_groups(options) || options.hidden.compacts();
    // The containers are looked at only under a filter (#262: a view of a million nodes collected them for nothing). With
    // the view's index (valid for it) a container is a flag; else the parents of the nodes are collected.
    let collected: Option<BTreeSet<&str>> = (filtered && validated.is_none()).then(|| {
        view.nodes
            .iter()
            .filter_map(|n| n.parent_id.as_deref())
            .collect()
    });
    let is_container = |id: &str| match (validated, &collected) {
        (Some(index), _) => index.node.get(id).is_some_and(|i| index.container[i]),
        (None, Some(set)) => set.contains(id),
        (None, None) => true,
    };
    let collapsed: BTreeSet<String> = collapsed
        .iter()
        .filter(|id| !filtered || is_container(id.as_str()))
        .cloned()
        .collect();
    // Provisional (#727): the collapsed lanes follow from the options, in one place.
    let collapsed = with_lane_boxes(&view, options, collapsed);
    // Provisional (#262): an abstracting view's projection, lift and merge by pair in one walk over the edges.
    if let Some(index) = validated {
        if merge && aggregates(options) && abstracts(options) {
            if let Some((mut projected, weights)) = arqlet_view::project_merged_indexed(
                &view,
                index,
                &collapsed,
                options.lifts_edges(),
            )? {
                orientation::turn_ports(&mut projected, options);
                return Ok(View {
                    graph: view,
                    collapsed,
                    projected,
                    weights,
                });
            }
        }
    }
    let mut projected = match validated {
        Some(index) => arqlet_view::project_indexed(&view, index, &collapsed)?,
        None => arqlet_view::project(&view, &collapsed)?,
    };
    let mut weights = BTreeMap::new();
    if merge && aggregates(options) {
        (projected, weights) = merge_view(&view, projected, options);
    }
    orientation::turn_ports(&mut projected, options);
    Ok(View {
        graph: view,
        collapsed,
        projected,
        weights,
    })
}

/// The key of the options `structured` depends on: a structured view is valid for the same source and the same key.
fn structure_key(options: &LayoutOptions) -> String {
    // Every option `structured` reads, the grouping priority included: a kept structure made under another priority
    // would be another tree.
    serde_json::to_string(&(
        &options.groups,
        options.communities,
        &options.community_hubs,
        options.community_algorithm,
        options.community_resolution,
        options.community_links,
        // What is shown in part is derived from the structure (`structure_of`), except under a compacting filter, which
        // removes nodes after the rests are made.
        if options.hidden.compacts() {
            Some(&options.partial)
        } else {
            None
        },
        &options.hidden,
        &options.grouping_priority,
        &options.collapsed_lanes,
        &options.swimlanes,
        focus_block(options),
    ))
    .expect("options serialize")
}

/// Provisional (#260, #262): the lookup of a view derived from another by dropping and renumbering some nodes (`remap`: the new
/// index of an old node, `None` for one that goes) and adding the nodes from `fresh_from` on. When no node moves or goes (a
/// reveal, a patch that only adds) it is the old table with the new ids placed in a copy; otherwise the table of the new view
/// is built. The same lookup `GraphIndex::of_shared(new_view)` builds: the first node of an id.
pub(crate) fn lookup_after(
    old: &arqlet_model::NodeLookup,
    new_view: &std::sync::Arc<Graph>,
    remap: &dyn Fn(usize) -> Option<usize>,
    fresh_from: usize,
    unchanged: bool,
) -> arqlet_model::NodeLookup {
    let ids = |p: usize| new_view.nodes[p].id.as_str();
    let len = new_view.nodes.len();
    let table = match old {
        // No node moves or goes: the old table with a tail of the new ids (nothing copied).
        arqlet_model::NodeLookup::Shared { table, .. } if unchanged => {
            table.extended(len, fresh_from, ids)
        }
        // Some go or move: the slots renumbered, only the new ids hashed.
        arqlet_model::NodeLookup::Shared { table, .. } => {
            table.renumbered(len, fresh_from, remap, ids)
        }
        _ => arqlet_model::ids::Table::first(len, ids).0,
    };
    arqlet_model::NodeLookup::Shared {
        graph: new_view.clone(),
        table,
    }
}

/// Provisional (#260): the structure's view with the rests of `partial` made (`arqlet_layout::communities::with_partial`),
/// and the index of that view, made from the structure's index instead of by walking the whole view: the children not
/// shown move into a node `rest:<container>`, which comes after the others.
fn with_rests(
    base: &ViewStructure,
    partial: &BTreeMap<String, Vec<String>>,
) -> Result<(std::sync::Arc<Graph>, GraphIndex), String> {
    use arqlet_layout::communities::{REST_KIND, REST_PREFIX};
    let view = &base.view;
    let index = &base.index;
    let n = view.nodes.len();
    // The children of the containers named, by index (in the order of the nodes).
    let wanted: BTreeMap<usize, usize> = partial
        .keys()
        .enumerate()
        .filter_map(|(slot, c)| index.node.get(c.as_str()).map(|i| (i, slot)))
        .collect();
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); partial.len()];
    if !wanted.is_empty() {
        for (i, p) in index.parent.iter().enumerate() {
            if let Some(slot) = p.and_then(|p| wanted.get(&p)) {
                children[*slot].push(i);
            }
        }
    }
    let mut nodes = view.nodes.clone();
    let mut parent = index.parent.clone();
    let mut added: Vec<Node> = Vec::new();
    for (slot, (container, shown)) in partial.iter().enumerate() {
        let rest = format!("{REST_PREFIX}{container}");
        if index.node.contains_key(rest.as_str()) {
            return Err(format!("A node of the graph has the id of a rest: {rest}"));
        }
        let Some(at) = index.node.get(container.as_str()) else {
            continue;
        };
        let hidden: Vec<usize> = children[slot]
            .iter()
            .copied()
            .filter(|&i| !shown.contains(&nodes[i].id))
            .collect();
        if hidden.is_empty() {
            continue;
        }
        let place = n + added.len();
        for &i in &hidden {
            nodes[i].parent_id = Some(rest.clone());
            parent[i] = Some(place);
        }
        added.push(Node {
            apex: Default::default(),
            points: None,
            id: rest,
            kind: REST_KIND.into(),
            label: format!("+{} more", hidden.len()),
            parent_id: Some(container.clone()),
            shape: Default::default(),
        });
        parent.push(Some(at));
    }
    let mut container = index.container.clone();
    for _ in &added {
        container.push(true);
    }
    nodes.extend(added);
    let graph = std::sync::Arc::new(view.clone_with_nodes(nodes));
    let node = lookup_after(&index.node, &graph, &Some, n, true);
    Ok((
        graph,
        GraphIndex {
            node,
            parent,
            container,
            ends: index.ends.clone(),
        },
    ))
}

/// Provisional (ADR 0019): the snapshot's source graph as the view structures it with `options`, and the structure to keep
/// with the next snapshot. Taken from `snapshot.structure` when that was made for the same shared source graph and the
/// same structure options (`structure_key`); otherwise computed (`structured`) and returned to be kept. A snapshot without
/// a shared source (`source_graph` unset) structures its graph each time.
pub(crate) fn structure_of(
    snapshot: &Snapshot,
    options: &LayoutOptions,
) -> Result<
    (
        std::sync::Arc<Graph>,
        Option<std::sync::Arc<ViewStructure>>,
        bool,
    ),
    String,
> {
    structure_of_parts(
        snapshot.source_graph.as_ref(),
        &snapshot.graph,
        snapshot.structure.as_ref(),
        options,
    )
}

/// `structure_of` from the parts of a snapshot it reads (its shared source graph, its graph, its kept structure), for a
/// caller that has them without a snapshot (a patch has the new source and the structure it made, not a copy of the view).
pub(crate) fn structure_of_parts(
    source: Option<&std::sync::Arc<Graph>>,
    graph: &Graph,
    kept_structure: Option<&std::sync::Arc<ViewStructure>>,
    options: &LayoutOptions,
) -> Result<
    (
        std::sync::Arc<Graph>,
        Option<std::sync::Arc<ViewStructure>>,
        bool,
    ),
    String,
> {
    let Some(source) = source else {
        let view = structured(graph, options)?.into_owned();
        return Ok((std::sync::Arc::new(view), None, false));
    };
    let key = structure_key(options);
    // Shown in part: derived from the structure without it (a compacting filter keeps `partial` in the key instead).
    let derive = !options.partial.is_empty() && !options.hidden.compacts();
    let none = BTreeMap::new();
    let wanted = if derive { &options.partial } else { &none };
    let mut base = None;
    if let Some(kept) = kept_structure
        .filter(|kept| std::sync::Arc::ptr_eq(kept.source.flat(), source) && kept.key == key)
    {
        if kept.partial == *wanted {
            return Ok((kept.view.clone(), Some(kept.clone()), kept.validated));
        }
        let under = kept.base.as_ref().unwrap_or(kept);
        if !derive {
            return Ok((under.view.clone(), Some(under.clone()), under.validated));
        }
        base = Some(under.clone());
    }
    let base = match base {
        Some(base) => base,
        None => {
            let structure_options = LayoutOptions {
                partial: if derive {
                    BTreeMap::new()
                } else {
                    options.partial.clone()
                },
                ..options.clone()
            };
            let view = match structured(source, &structure_options)? {
                std::borrow::Cow::Borrowed(_) => source.clone(),
                std::borrow::Cow::Owned(view) => std::sync::Arc::new(view),
            };
            std::sync::Arc::new(ViewStructure {
                source: arqlet_model::Whole::Flat(source.clone()),
                key,
                index: std::sync::Arc::new(GraphIndex::of_shared(view.clone())),
                view,
                validated: false,
                source_validated: kept_structure.is_some_and(|kept| {
                    std::sync::Arc::ptr_eq(kept.source.flat(), source) && kept.source_validated
                }),
                partial: BTreeMap::new(),
                base: None,
                cache: None,
            })
        }
    };
    if !derive {
        return Ok((base.view.clone(), Some(base), false));
    }
    // The rests are made on the structure's view: the same graph `structured` makes with `partial`, and its index.
    let (view, index) = with_rests(&base, &options.partial)?;
    let kept = std::sync::Arc::new(ViewStructure {
        source: arqlet_model::Whole::Flat(source.clone()),
        key: base.key.clone(),
        index: std::sync::Arc::new(index),
        view: view.clone(),
        // A view made of a valid one by rests (unique ids checked) is valid.
        validated: base.validated,
        source_validated: base.source_validated,
        partial: options.partial.clone(),
        base: Some(base.clone()),
        cache: None,
    });
    let validated = kept.validated;
    Ok((view, Some(kept), validated))
}

/// Provisional: with a node budget (`LevelOfDetail::nodes`) and no `communities` of its own, a container with more
/// children than the budget is divided into communities, so that the hierarchy can keep the first view within it where
/// it alone cannot (a flat graph above all). The options of the snapshot carry it, so later views keep the communities.
fn budget_communities(options: &LayoutOptions) -> Option<LayoutOptions> {
    let nodes = options.level_of_detail.as_ref()?.nodes?;
    (options.communities == 0).then(|| LayoutOptions {
        communities: nodes.max(2),
        ..options.clone()
    })
}

/// Provisional (#460): what the search over the candidate divisions of a level aims at.
#[derive(Clone, Copy)]
enum Goal {
    /// `edgesBindCommunities`: a first view that draws at most this many routes.
    Edges(usize),
    /// The detail tier `auto`: a first view whose estimated layout time is at most this many microseconds.
    Estimate { target_us: u64 },
}

/// Provisional (#460, step 2): the tier and target (milliseconds) `levelOfDetail.detail` asks for.
fn detail_tier(options: &LayoutOptions) -> Option<(arqlet_model::detail::DetailTier, u64)> {
    let level = options.level_of_detail.as_ref()?;
    let tier = level.detail?;
    let target = level
        .detail_target_ms
        .unwrap_or(arqlet_model::detail::DEFAULT_TARGET_MS)
        .max(1);
    Some((tier, target))
}

/// Provisional (#460): options that carry the tier's earlier choice (`detail_chosen`: a snapshot's, a restore, another view of
/// the source) without it, so that the tier decides again with the current target. The user's own `communities` and `hubRefs`
/// are not touched: only a value equal to the recorded choice is taken back. `None` when there is nothing to take back.
fn detail_reset(options: &LayoutOptions) -> Option<LayoutOptions> {
    let (tier, _) = detail_tier(options)?;
    let chosen = options.level_of_detail.as_ref()?.detail_chosen.as_ref()?;
    let mut out = options.clone();
    if tier == arqlet_model::detail::DetailTier::Auto {
        if chosen.communities.is_some_and(|c| c == out.communities) {
            out.communities = 0;
        }
        if chosen.hub_refs.is_some() && chosen.hub_refs == out.hub_refs {
            out.hub_refs = None;
        }
        if chosen.community_links.is_some() && chosen.community_links == out.community_links {
            out.community_links = None;
        }
    }
    out.level_of_detail.as_mut()?.detail_chosen = None;
    Some(out)
}

/// Provisional (#460, step 2): with the tier `auto`, the budgets the target allows stand where the options give none: the
/// boxes the target allows on their own and the routes it allows on their own. The first view then opens no container that
/// the target could not hold, and the search below divides what is left.
fn detail_options(options: &LayoutOptions) -> Option<LayoutOptions> {
    let (tier, target) = detail_tier(options)?;
    if tier != arqlet_model::detail::DetailTier::Auto {
        return None;
    }
    let target_us = target.saturating_mul(1000);
    let mut out = options.clone();
    let level = out.level_of_detail.as_mut()?;
    if level.nodes.is_none() {
        let boxes = target_us / arqlet_model::detail::BOX_US;
        level.nodes = Some(usize::try_from(boxes).unwrap_or(usize::MAX).max(1));
    }
    if level.edges.is_none() {
        let routes = arqlet_model::detail::max_routes(1, target_us).unwrap_or(0);
        level.edges = Some(usize::try_from(routes).unwrap_or(usize::MAX).max(1));
    }
    Some(out)
}

/// Provisional (#460): the goal of the search over divisions: the tier `auto` first, else `edgesBindCommunities` with `edges`;
/// without `communities` of the options' own either way.
fn search_goal(options: &LayoutOptions) -> Option<Goal> {
    let level = options.level_of_detail.as_ref()?;
    if let Some((arqlet_model::detail::DetailTier::Auto, target)) = detail_tier(options) {
        return Some(Goal::Estimate {
            target_us: target.saturating_mul(1000),
        });
    }
    (level.edges_bind_communities && options.communities == 0)
        .then_some(level.edges)
        .flatten()
        .map(Goal::Edges)
}

/// The boxes a view shows: its leaves and collapsed containers (a container with a child in the view is a frame).
fn visible_boxes(view: &Graph) -> usize {
    let parents: BTreeSet<&str> = view
        .nodes
        .iter()
        .filter_map(|n| n.parent_id.as_deref())
        .collect();
    view.nodes
        .iter()
        .filter(|n| !parents.contains(n.id.as_str()))
        .count()
}

/// The edges `hubRefs: min` takes out of a view (`arqlet_layout::hub_refs`): those with an end of at least `min` edges
/// between two distinct nodes of the view. `degrees` is the sorted list of the degrees (descending) with the edges' ends.
fn hub_degrees(view: &Graph) -> (BTreeMap<&str, usize>, Vec<(&str, &str)>) {
    let present: BTreeSet<&str> = view.nodes.iter().map(|n| n.id.as_str()).collect();
    let mut degree: BTreeMap<&str, usize> = BTreeMap::new();
    let mut ends = Vec::new();
    for e in &view.edges {
        let Some(t) = e.target.as_deref() else {
            continue;
        };
        if e.source == t || !present.contains(e.source.as_str()) || !present.contains(t) {
            continue;
        }
        *degree.entry(e.source.as_str()).or_default() += 1;
        *degree.entry(t).or_default() += 1;
        ends.push((e.source.as_str(), t));
    }
    (degree, ends)
}

fn hub_taken(degree: &BTreeMap<&str, usize>, ends: &[(&str, &str)], min: usize) -> usize {
    let hub = |id: &str| degree.get(id).is_some_and(|&d| d >= min);
    ends.iter().filter(|(a, b)| hub(a) || hub(b)).count()
}

/// Provisional (#460): the `hubRefs` threshold that brings a view of `boxes` boxes within `target_us` where aggregation could
/// not: the largest `min` (the fewest hubs) after which at most the routes the target allows are drawn. `None` when no
/// threshold does (the boxes alone are over the target, or the loops that stay are too many).
fn hub_refs_to_fit(view: &Graph, boxes: usize, target_us: u64) -> Option<usize> {
    let allowed = arqlet_model::detail::max_routes(boxes as u64, target_us)?;
    let (degree, ends) = hub_degrees(view);
    let total = view.edges.len();
    let mut values: Vec<usize> = degree.values().copied().collect();
    values.sort_unstable();
    values.dedup();
    // A smaller `min` takes more edges, so it fits where a larger one may not: the first value that does not fit, by bisection
    // over the distinct degrees, and the one before it is the answer.
    let drawn = |min: usize| (total - hub_taken(&degree, &ends, min)) as u64;
    let (mut lo, mut hi) = (0, values.len());
    while lo < hi {
        let mid = (lo + hi) / 2;
        if drawn(values[mid]) <= allowed {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo.checked_sub(1).map(|i| values[i])
}

/// Whether two structured views divide their containers the same way (the same nodes with the same parents; the ids of
/// communities name the container and the cluster, so equal ids with equal parents are the same partition).
fn same_partition(a: &Graph, b: &Graph) -> bool {
    a.nodes.len() == b.nodes.len()
        && a.nodes
            .iter()
            .zip(&b.nodes)
            .all(|(x, y)| x.id == y.id && x.parent_id == y.parent_id)
}

thread_local! {
    static LINEAR_SEARCH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static PREPARED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Provisional, for tests (#460): how many candidates the searches of this thread prepared in full, and back to 0.
#[doc(hidden)]
pub fn take_prepared_candidates() -> usize {
    PREPARED.with(|p| p.replace(0))
}

/// Provisional, for tests (#971): how many seals of a chunked build on this thread were read into the compact columns without the
/// flat graph (`import_stream::defer_seal_streamed`), and back to 0. The answers of the two ways are byte-identical, so only this
/// shows which one ran.
#[doc(hidden)]
pub fn take_streamed_seals() -> usize {
    import_stream::take_streamed_seals()
}

/// Provisional, for tests (#600): how many snapshot files on this thread were read into the compact columns
/// (`import_stream::defer_load_file`), and back to 0. The answers of the two ways are byte-identical.
#[doc(hidden)]
pub fn take_streamed_loads() -> usize {
    import_stream::take_streamed_loads()
}

/// Provisional, for tests (#460): the search over thresholds prepares every candidate and compares after preparing (the
/// reference the faster search is tested against) while set, for this thread.
#[doc(hidden)]
pub fn set_linear_search(on: bool) {
    LINEAR_SEARCH.with(|l| l.set(on));
}

fn linear_search() -> bool {
    LINEAR_SEARCH.with(|l| l.get())
}

/// Provisional (#460): the import of a view whose `edges` budget binds. `base` are the options as given (single pass applied),
/// without the communities the `nodes` budget derives and without the lifting resolved; each candidate derives them as an
/// import does. The candidates are what `nodes` alone gives (or no division), then thresholds of `communities` from just under
/// the widest container, halved down to 2. Each candidate is prepared as the import would prepare it (selection within
/// `limit`, structure, first view), so the edges counted are those of the first view that is drawn, whatever the limit, the
/// partition of the selected graph or the containers an edge pulls in. A candidate that divides like the one before is not
/// prepared again; the first whose view draws at most `budget` edges is the import. When none does, the import is the
/// candidate with the fewest drawn edges (the earlier, so the larger threshold, among equals): that can be threshold 2, the
/// finest division, with the view still over the budget, or no division at all. The prepared view of the chosen candidate
/// is the import's own; nothing is structured again.
///
/// A choice of no division stores the widest container's size as `communities` (a threshold that divides nothing now), so that
/// the snapshot's options stay the choice: an import of a changed graph with them does not search again and a partition does not
/// change by itself (a container that outgrows the threshold is divided, as for every `communities`).
#[allow(clippy::too_many_arguments)]
fn prepare_selection_searching(
    graph_in: std::sync::Arc<Graph>,
    found: &dyn Fn() -> Result<arqlet_model::Resolved, String>,
    select: &dyn Fn(&Graph, usize) -> BTreeSet<String>,
    omitted: usize,
    limit: usize,
    base: &LayoutOptions,
    goal: Goal,
) -> Result<PreparedImport, String> {
    // Provisional (#469): the budget the clusters of a division the search chooses are divided by again where opening one alone
    // would draw more routes than it allows. Only where the search derives the division (no `communities` of the options' own,
    // so that a division the user chose stays as flat as they made it, and `detail_reset` can take back what is recorded) and
    // with no `communityLinks` of their own.
    let links_budget: Option<usize> = (base.communities == 0 && base.community_links.is_none())
        .then(|| match goal {
            Goal::Edges(budget) => Some(budget),
            Goal::Estimate { .. } => base.level_of_detail.as_ref().and_then(|l| l.edges),
        })
        .flatten()
        .filter(|&links| links > 0);
    let candidate = |communities: Option<usize>| -> LayoutOptions {
        let derived = match communities {
            Some(communities) => Some(LayoutOptions {
                communities,
                ..base.clone()
            }),
            None => budget_communities(base),
        };
        let options = derived.as_ref().unwrap_or(base);
        let mut options = resolve_lift_edges(&graph_in, options).unwrap_or_else(|| options.clone());
        if options.communities > 0 {
            options.community_links = links_budget.or(options.community_links);
        }
        options
    };
    // The most children of any container (the top level too): below that nothing is divided.
    let mut children: BTreeMap<Option<&str>, usize> = BTreeMap::new();
    for n in &graph_in.nodes {
        *children.entry(n.parent_id.as_deref()).or_default() += 1;
    }
    // The child counts of the containers, sorted, so that the containers over a threshold are counted by a search; the map
    // (keyed by ids) is not kept through the candidates.
    let mut counts: Vec<usize> = children.values().copied().collect();
    drop(children);
    counts.sort_unstable();
    let widest = counts.last().copied().unwrap_or(0);
    // Provisional (#460): how many containers a threshold divides. Louvain finds the clusters of a container whatever the
    // threshold (`with_communities_within` reads the hierarchy of the graph, not of the clusters it adds), so the structure of
    // a threshold is a function of the set of containers with more than that many children, and these sets are nested: two
    // thresholds divide the same containers exactly when they divide as many. Only where the structure is made from the
    // graph's own hierarchy (no `groups`, grouping priority or `partial` between it and the communities).
    let plain = base.groups.is_empty()
        && base.partial.is_empty()
        && arqlet_model::grouping::is_default(&base.grouping_priority)
        && !base.swimlanes_on()
        && !linear_search();
    let divided = |threshold: usize| counts.len() - counts.partition_point(|&c| c <= threshold);
    let first = candidate(None);
    let by_nodes = first.communities;
    let mut thresholds = vec![None];
    // The containers each threshold divides, by the number of them (`None`: no communities at all, which no other candidate
    // equals).
    let mut divides: BTreeMap<Option<usize>, Option<usize>> = BTreeMap::new();
    divides.insert(None, (by_nodes > 0).then(|| divided(by_nodes)));
    // Options with `communities` of their own are not divided again (the tier `auto` still reaches hub references).
    if widest >= 3 && base.communities == 0 {
        let mut at = if by_nodes > 0 {
            by_nodes.min(widest - 1)
        } else {
            widest - 1
        }
        .max(2);
        loop {
            if at != by_nodes {
                thresholds.push(Some(at));
                divides.insert(Some(at), Some(divided(at)));
            }
            if at <= 2 {
                break;
            }
            at = (at / 2).max(2);
        }
    }
    // What a candidate costs (the drawn routes, or the estimated microseconds) and what it may cost.
    let (allowed, cost): (u64, &dyn Fn(&Graph) -> u64) = match goal {
        Goal::Edges(budget) => (budget as u64, &|view| view.edges.len() as u64),
        Goal::Estimate { target_us } => (target_us, &|view| {
            // The edges of the hubs the options' own `hubRefs` takes out are stubs, not routes.
            let taken = match base.hub_refs.filter(|&m| m >= 1) {
                Some(min) => {
                    let (degree, ends) = hub_degrees(view);
                    hub_taken(&degree, &ends, min)
                }
                None => 0,
            };
            arqlet_model::detail::estimate_us(
                visible_boxes(view) as u64,
                (view.edges.len() - taken) as u64,
            )
        }),
    };
    // (cost, the prepared import) of the best so far, and the structure of the last candidate prepared.
    let mut best: Option<(u64, PreparedImport)> = None;
    let mut last: Option<std::sync::Arc<Graph>> = None;
    // What `last` divides, when `last` kept every node of the source (its view is then the structure of the whole graph, which
    // a candidate dividing the same containers makes again: the old comparison below would skip it after preparing it).
    let mut last_divides: Option<usize> = None;
    for threshold in thresholds {
        let now = divides[&threshold];
        if plain && now.is_some() && now == last_divides {
            continue;
        }
        let options = if threshold.is_none() {
            first.clone()
        } else {
            candidate(threshold)
        };
        PREPARED.with(|p| p.set(p.get() + 1));
        let prepared = prepare_selection(
            graph_in.clone(),
            || found(),
            select,
            omitted,
            limit,
            &options,
        )?;
        let PreparedImport::Projected {
            shared,
            projected,
            bounded,
            ..
        } = &prepared
        else {
            return Ok(prepared);
        };
        let kept_all = bounded.is_none();
        if last.as_ref().is_some_and(|l| same_partition(l, shared)) {
            continue;
        }
        last = Some(shared.clone());
        last_divides = if kept_all { now } else { None };
        let drawn = cost(projected);
        if best.as_ref().is_none_or(|(d, _)| drawn < *d) {
            best = Some((drawn, prepared));
        }
        if drawn <= allowed {
            break;
        }
    }
    let (best_cost, mut chosen) = best.expect("the first candidate is prepared");
    // Where aggregation cannot bring the view within the target: the edges of the hubs as stubs (`hubRefs`), counted and named.
    if let (Goal::Estimate { target_us }, true) = (goal, best_cost > allowed) {
        if let PreparedImport::Projected {
            projected, options, ..
        } = &mut chosen
        {
            if options.hub_refs.is_none() {
                options.hub_refs = hub_refs_to_fit(projected, visible_boxes(projected), target_us);
            }
        }
    }
    if let PreparedImport::Projected { options, key, .. } = &mut chosen {
        if options.communities == 0 && widest >= 3 {
            options.communities = widest;
            // The same division budget as a candidate with communities has, so that a container that outgrows the threshold
            // later (a patch) is divided as an import of the changed graph with these options divides it.
            options.community_links = links_budget.or(options.community_links);
            *key = structure_key(options);
        }
    }
    Ok(chosen)
}

/// The options of a layout that tries single pass (`LayoutOptions::single_pass_auto`).
fn single_pass_options(options: &LayoutOptions) -> LayoutOptions {
    LayoutOptions {
        abstract_routing: true,
        single_pass: true,
        ..options.clone()
    }
}

/// `import_graph_with` that also returns the stage work of the first layout, for reports of where an import's time goes.
/// The view of an import within `limit` nodes: the connected neighbourhood of the most connected node, then of the next,
/// until the limit is reached (see `import_graph_counted`).
pub(crate) fn select_connected(graph: &Graph, limit: usize) -> BTreeSet<String> {
    select_connected_by(
        graph.edges.len(),
        |k| {
            let e = &graph.edges[k];
            (e.source.as_str(), e.target.as_ref().unwrap().as_str())
        },
        graph.nodes.iter().map(|n| n.id.as_str()),
        limit,
    )
}

/// `select_connected` over edges and nodes read by position (#839: a loader that holds the columns of the graph and no typed
/// graph reads the ends of an edge from its ids). `end_at(k)` is the source and the target of edge `k`; `nodes` the ids in order.
pub(crate) fn select_connected_by<'a>(
    edge_count: usize,
    end_at: impl Fn(usize) -> (&'a str, &'a str),
    nodes: impl Iterator<Item = &'a str>,
    limit: usize,
) -> BTreeSet<String> {
    select_ranked(edge_count, end_at, nodes, limit)
        .into_iter()
        .map(str::to_string)
        .collect()
}

/// `select_connected_by` over any key whose order is the order of the ids (#971: the positions of the nodes of a graph held in the
/// order of its ids, with no id string at all).
pub(crate) fn select_ranked<K: Ord + Copy>(
    edge_count: usize,
    end_at: impl Fn(usize) -> (K, K),
    nodes: impl Iterator<Item = K>,
    limit: usize,
) -> BTreeSet<K> {
    // #839: by rank in id order, as `select_visible` does, not by a map of cloned id strings (190 MB of an import's peak on
    // 180,000 nodes). The ranks stand for the ids wherever the order of ids decides: the order of the seeds among equals and the
    // order in which a node's neighbours are taken. The selection is the one by ids.
    let mut ids: Vec<K> = Vec::with_capacity(edge_count * 2);
    for k in 0..edge_count {
        let (s, t) = end_at(k);
        ids.push(s);
        ids.push(t);
    }
    ids.sort_unstable();
    ids.dedup();
    ids.shrink_to_fit();
    let rank = |id: K| ids.binary_search(&id).ok().map(|r| r as u32);
    // The distinct neighbours of each id with an edge (a self-loop makes the id its own neighbour once), ascending.
    let mut pairs: Vec<(u32, u32)> = Vec::with_capacity(edge_count * 2);
    for k in 0..edge_count {
        let (s, t) = end_at(k);
        let (s, t) = (
            rank(s).expect("an end is in the list"),
            rank(t).expect("an end is in the list"),
        );
        pairs.push((s, t));
        pairs.push((t, s));
    }
    pairs.sort_unstable();
    pairs.dedup();
    let mut off = vec![0u32; ids.len() + 1];
    for &(a, _) in &pairs {
        off[a as usize + 1] += 1;
    }
    for r in 0..ids.len() {
        off[r + 1] += off[r];
    }
    let row = |r: u32| &pairs[off[r as usize] as usize..off[r as usize + 1] as usize];
    // Seeds: the ids with edges, most connected first (ties: smaller ID), then the nodes without edges in input order.
    let mut seeds: Vec<u32> = (0..ids.len() as u32).collect();
    seeds.stable_sort_by(|&a, &b| row(b).len().cmp(&row(a).len()).then_with(|| a.cmp(&b)));
    let mut chosen = vec![false; ids.len()];
    let mut count = 0usize;
    for seed in seeds {
        if count >= limit {
            break;
        }
        let mut queue = VecDeque::from([seed]);
        while let Some(r) = queue.pop_front() {
            if std::mem::replace(&mut chosen[r as usize], true) {
                continue;
            }
            count += 1;
            if count >= limit {
                break;
            }
            queue.extend(row(r).iter().map(|p| p.1).filter(|&n| !chosen[n as usize]));
        }
    }
    let mut selected: BTreeSet<K> = chosen
        .iter()
        .enumerate()
        .filter(|(_, c)| **c)
        .map(|(r, _)| ids[r])
        .collect();
    for id in nodes.filter(|id| rank(*id).is_none()) {
        if selected.len() >= limit {
            break;
        }
        selected.insert(id);
    }
    selected
}

/// Provisional (#919): the view of an import within `limit` nodes in the host's order: the first `limit` distinct ids of `order`
/// (every one a node of the graph; one that `hidden` hides, by id or by kind, is passed over and does not count; a container is
/// one node, its members are not implied), then, when the list is shorter, the nodes of the engine's selection that are not named,
/// by id. Deterministic; no node is chosen by the engine's order before one the host ranks.
pub(crate) fn select_ordered(
    graph: &Graph,
    limit: usize,
    order: &[String],
    hidden: &arqlet_model::Hidden,
) -> BTreeSet<String> {
    let kinds: BTreeMap<&str, &str> = if hidden.node_kinds.is_empty() {
        BTreeMap::new()
    } else {
        graph
            .nodes
            .iter()
            .map(|n| (n.id.as_str(), n.kind.as_str()))
            .collect()
    };
    let shown = |id: &String| {
        !hidden.nodes.contains(id)
            && kinds
                .get(id.as_str())
                .is_none_or(|k| !hidden.node_kinds.iter().any(|h| h == k))
    };
    let mut selected = BTreeSet::new();
    for id in order.iter().filter(|id| shown(id)) {
        if selected.len() >= limit {
            break;
        }
        selected.insert(id.clone());
    }
    if selected.len() < limit {
        for id in select_connected(graph, limit) {
            if selected.len() >= limit {
                break;
            }
            selected.insert(id);
        }
    }
    selected
}

/// Provisional (#919): the refusals of `options.importOrder` against the graph it selects from (an import, a view of a shared
/// source, a sealed build): a view that abstracts under a limit below the node count, and an id that is no node. Nothing is
/// looked at without a list.
pub(crate) fn check_import_order(
    graph: &Graph,
    limit: usize,
    given: &LayoutOptions,
    options: &LayoutOptions,
) -> Result<(), String> {
    if given.import_order.is_empty() {
        return Ok(());
    }
    if abstracts(options) && graph.nodes.len() > limit {
        return Err("options: importOrder does not combine with a view that abstracts (grouping, levelOfDetail, lifted edges) under a limit below the node count".into());
    }
    let ids: BTreeSet<&str> = graph.nodes.iter().map(|n| n.id.as_str()).collect();
    match given
        .import_order
        .iter()
        .find(|id| !ids.contains(id.as_str()))
    {
        Some(id) => Err(format!(
            "options: importOrder names {id:?}, which is no node of the graph"
        )),
        None => Ok(()),
    }
}

/// Provisional: the view of an import within `limit`, counting what the first view shows when it abstracts (level of
/// detail, communities, groups). A container the view starts collapsed counts once and keeps its whole content, so that
/// it can be opened; a container an edge reaches while none of its content is selected keeps its content too and starts
/// collapsed (the second set). Otherwise as `select_connected`: the most connected neighbourhoods first, then the rest
/// in input order.
/// Also returns the structured graph it computed (when structuring changed the graph), its index and the containers the
/// first view shows collapsed, for the import to reuse when the selection keeps every node.
///
/// Walks the structured graph by index (`GraphIndex`); a node's rank in id order stands for its id wherever the order of
/// ids decided (the order of the seeds among equals, of a node's neighbours), so the selection is the one by ids.
/// What a selection chose of a graph's nodes: flags by position (`select_visible`, which finds nodes by index) or ids
/// (`select_connected`). Provisional (#262).
enum Selection {
    Flags(Vec<bool>),
    Ids(BTreeSet<String>),
}

#[allow(clippy::type_complexity)]
fn select_visible(
    graph: &std::sync::Arc<Graph>,
    found: arqlet_model::Resolved,
    limit: usize,
    options: &LayoutOptions,
) -> Result<
    (
        Selection,
        BTreeSet<String>,
        Option<Graph>,
        GraphIndex,
        BTreeSet<String>,
    ),
    String,
> {
    let view = structured(graph, options)?;
    // The view's nodes and edges stand where the graph's do (the first of them are the graph's, the edges are the same
    // list) unless a filter removes some or a grouping priority makes another tree.
    let same_order = !options.hidden.compacts()
        && !options.swimlanes_on()
        && arqlet_model::grouping::is_default(&options.grouping_priority);
    // A view that is the graph itself is indexed through the graph's `Arc` (no copy of the ids, no sort), and the import keeps
    // that index with the structure (#262).
    let index = match &view {
        std::borrow::Cow::Borrowed(_) => GraphIndex::resolved(graph.clone(), found),
        std::borrow::Cow::Owned(view) => GraphIndex::of(view),
    };
    // Provisional (#727): the collapsed lanes of the options are collapsed in the first view.
    let collapsed = with_lane_boxes(
        &view,
        options,
        initially_collapsed_indexed(&view, &index, options),
    );
    let n = view.nodes.len();
    let closed: Vec<bool> = {
        let mut closed = vec![false; n];
        for id in &collapsed {
            if let Some(i) = index.node.get(id.as_str()) {
                closed[i] = true;
            }
        }
        closed
    };
    // What stands for a node in the first view: the outermost collapsed node among itself and its ancestors, or itself.
    // `outer[x]`: that outermost collapsed node, once known (`Some(None)` when there is none).
    let mut outer: Vec<Option<Option<usize>>> = vec![None; n];
    for start in 0..n {
        let mut chain = Vec::new();
        let mut at = Some(start);
        while let Some(x) = at {
            if outer[x].is_some() {
                break;
            }
            chain.push(x);
            at = index.parent[x];
        }
        for &x in chain.iter().rev() {
            let above = index.parent[x].and_then(|p| outer[p].expect("parent resolved first"));
            outer[x] = Some(above.or(closed[x].then_some(x)));
        }
    }
    let unit: Vec<usize> = outer
        .iter()
        .enumerate()
        .map(|(x, o)| o.expect("every node resolved").unwrap_or(x))
        .collect();
    drop(outer);
    // The units' rank in id order, and the unit of each rank: ids decide the order of the seeds among equals and of a
    // node's neighbours, and only the units (what the first view shows) are ever compared, so only they are sorted.
    let mut by_rank: Vec<usize> = (0..n).filter(|&x| unit[x] == x).collect();
    by_rank.sort_unstable_by(|&a, &b| {
        view.nodes[a]
            .id
            .cmp(&view.nodes[b].id)
            .then_with(|| a.cmp(&b))
    });
    let mut rank = vec![0u32; n];
    for (r, &i) in by_rank.iter().enumerate() {
        rank[i] = r as u32;
    }
    let units = by_rank.len();
    // Interned for this pass (#262): the first node of an id, as `index.node` has it, found by hash. Needed only when the
    // view's positions are not the graph's.
    let table = (!same_order)
        .then(|| arqlet_model::ids::IdIndex::first(view.nodes.iter().map(|n| n.id.as_str())));
    let node_of = |id: &str| table.as_ref().unwrap().get(id).expect("a node of the view");
    // The view's node standing for the graph's node `k`, and the view's ends of the graph's edge `k`.
    let at_node = |k: usize| {
        if same_order {
            k
        } else {
            node_of(&graph.nodes[k].id)
        }
    };
    let ends_of = |k: usize| -> (usize, usize) {
        if same_order {
            let (a, b) = index.ends[k];
            (a.expect("a resolved edge"), b.expect("a resolved edge"))
        } else {
            let e = &graph.edges[k];
            (node_of(&e.source), node_of(e.target.as_ref().unwrap()))
        }
    };
    // Each unit's neighbouring units by rank, once each, in rank order.
    let mut neighbors: Vec<Vec<u32>> = vec![Vec::new(); units];
    for k in 0..graph.edges.len() {
        let (a, b) = ends_of(k);
        let (a, b) = (rank[unit[a]], rank[unit[b]]);
        neighbors[a as usize].push(b);
        neighbors[b as usize].push(a);
    }
    for ns in &mut neighbors {
        ns.sort_unstable();
        ns.dedup();
    }
    let mut seeds: Vec<u32> = (0..units as u32)
        .filter(|&r| !neighbors[r as usize].is_empty())
        .collect();
    seeds.stable_sort_by(|a, b| {
        neighbors[*b as usize]
            .len()
            .cmp(&neighbors[*a as usize].len())
            .then_with(|| a.cmp(b))
    });
    // Then what has no edges, in input order: every leaf's unit once.
    let mut seen: Vec<bool> = vec![false; units];
    for &s in &seeds {
        seen[s as usize] = true;
    }
    for k in 0..graph.nodes.len() {
        let i = at_node(k);
        if index.container[i] {
            continue;
        }
        let u = rank[unit[i]];
        if !seen[u as usize] {
            seen[u as usize] = true;
            seeds.push(u);
        }
    }
    let mut chosen = vec![false; units];
    let mut count = 0usize;
    for seed in seeds {
        if count >= limit {
            break;
        }
        let mut queue = VecDeque::from([seed]);
        while let Some(r) = queue.pop_front() {
            if chosen[r as usize] {
                continue;
            }
            chosen[r as usize] = true;
            count += 1;
            if count >= limit {
                break;
            }
            queue.extend(
                neighbors[r as usize]
                    .iter()
                    .filter(|m| !chosen[**m as usize])
                    .copied(),
            );
        }
    }
    // Back to the graph's nodes: every node whose unit is selected, a collapsed container with all it holds.
    let mut selected: Vec<bool> = (0..graph.nodes.len())
        .map(|k| chosen[rank[unit[at_node(k)]] as usize])
        .collect();
    // A selected container that is not collapsed and holds nothing selected (an edge reached it): whole, collapsed.
    let mut holds_selected = vec![false; n];
    for k in 0..graph.nodes.len() {
        if !selected[k] {
            continue;
        }
        let mut at = index.parent[at_node(k)];
        while let Some(p) = at {
            if holds_selected[p] {
                break;
            }
            holds_selected[p] = true;
            at = index.parent[p];
        }
    }
    let mut pulled_at = vec![false; n];
    let mut pulled = BTreeSet::new();
    for (r, &i) in by_rank.iter().enumerate() {
        if !chosen[r] {
            continue;
        }
        if index.container[i] && !closed[i] && !holds_selected[i] {
            pulled_at[i] = true;
            pulled.insert(view.nodes[i].id.clone());
        }
    }
    if !pulled.is_empty() {
        for k in 0..graph.nodes.len() {
            let mut at = index.parent[at_node(k)];
            while let Some(p) = at {
                if pulled_at[p] {
                    selected[k] = true;
                    break;
                }
                at = index.parent[p];
            }
        }
    }
    let view = match view {
        std::borrow::Cow::Owned(view) => Some(view),
        std::borrow::Cow::Borrowed(_) => None,
    };
    Ok((Selection::Flags(selected), pulled, view, index, collapsed))
}

pub fn import_graph_counted(
    mut graph: Graph,
    limit: usize,
    options: &LayoutOptions,
) -> Result<(Snapshot, arqlet_layout::SearchCounters), String> {
    let open = take_open_edges(&mut graph, options);
    let mut focused;
    let options = if options.focus_set.is_empty() {
        options
    } else {
        focused = options.clone();
        focus::apply(&graph, None, None, &mut focused)?;
        &focused
    };
    let (mut snapshot, counters) = layout_prepared(prepare_import_timed(graph, limit, options)?)?;
    focus::check_held(&snapshot)?;
    snapshot.open_edges = open;
    Ok((snapshot, counters))
}

/// Provisional (#447): with `appearance.openEnds` other than `hidden`, the edges that have no target or a target the graph does
/// not have, for the scene. An edge to an id the graph lacks is taken out of the graph (an import refuses it otherwise); an edge
/// without a target stays, and is left out of the layout as always. Without the option: nothing is looked at.
pub(crate) fn take_open_edges(
    graph: &mut Graph,
    options: &LayoutOptions,
) -> Vec<arqlet_model::Edge> {
    if options.appearance.open_ends == arqlet_model::OpenEnds::Hidden {
        return Vec::new();
    }
    let ids: BTreeSet<String> = graph.nodes.iter().map(|n| n.id.clone()).collect();
    // The option relaxes a missing target only: an edge whose source is missing stays, and the import refuses it as ever.
    let dangling = |e: &arqlet_model::Edge| {
        ids.contains(&e.source) && e.target.as_deref().is_some_and(|t| !ids.contains(t))
    };
    let open: Vec<arqlet_model::Edge> = graph
        .edges
        .iter()
        .filter(|e| ids.contains(&e.source) && (e.target.is_none() || dangling(e)))
        .cloned()
        .collect();
    graph.edges.retain(|e| !dangling(e));
    open
}

/// Provisional (#723): an import that continues from `places` (the centres of earlier boxes by node id; `start` of the request).
/// The organic areas hold the boxes of the nodes that have a place and put the others next to their neighbours
/// (`organicWarmStart`, forced on for this layout; the snapshot records the option as it was given). The answer is that of an
/// import: revision 0, no base revision. Places of ids the graph does not have are not read.
pub(crate) fn import_graph_continuing(
    mut graph: Graph,
    limit: usize,
    options: &LayoutOptions,
    places: &BTreeMap<String, (f64, f64)>,
) -> Result<Snapshot, String> {
    if options.separate_containers {
        return Err("start is not built for separateContainers".into());
    }
    let open = take_open_edges(&mut graph, options);
    let mut focused;
    let options = if options.focus_set.is_empty() {
        options
    } else {
        focused = options.clone();
        focus::apply(&graph, None, None, &mut focused)?;
        &focused
    };
    let mut prepared = prepare_import_timed(graph, limit, options)?;
    prepared.layout_options_mut().organic_warm_start = true;
    // The places as boxes of no size: an organic area reads the centre of an earlier box.
    let earlier = Snapshot {
        boxes: places
            .iter()
            .map(|(id, &(x, y))| {
                (
                    id.clone(),
                    arqlet_model::Rect {
                        x,
                        y,
                        width: 0.,
                        height: 0.,
                    },
                )
            })
            .collect(),
        ..engine_session::empty_snapshot()
    };
    let (mut snapshot, _) = lay_out_prepared_from(prepared, Some(&earlier)).map_err(|(e, _)| e)?;
    focus::check_held(&snapshot)?;
    snapshot.open_edges = open;
    snapshot.options.organic_warm_start = options.organic_warm_start;
    snapshot.revision = 0;
    snapshot.layout_version = 0;
    snapshot.base_revision = None;
    Ok(snapshot)
}

/// Provisional (#350): the import up to its layout, for a session that makes the layout later: the placeholder snapshot
/// (`PreparedImport::placeholder`) and what the layout needs besides it.
pub(crate) fn defer_import(
    mut graph: Graph,
    limit: usize,
    options: &LayoutOptions,
) -> Result<(Snapshot, deferred::Initial), String> {
    let open = take_open_edges(&mut graph, options);
    let (mut snapshot, initial) =
        defer_prepared(prepare_import_timed(graph, limit, options)?, limit);
    snapshot.open_edges = open;
    Ok((snapshot, initial))
}

/// `defer_import` of a prepared import (a view over a shared source that opens without laying out, ADR 0033 step 2).
pub(crate) fn defer_prepared(
    mut prepared: PreparedImport,
    limit: usize,
) -> (Snapshot, deferred::Initial) {
    let laid_out = prepared.take_laid_out();
    // (#583) The placeholder holds the whole graph (chunked); the prepared import does not hold it a second time. (#839) The prepared
    // import lets go first, so that the chunks take the graph's nodes and edges where this is its last holder: no copy of every id.
    let whole = prepared.release_whole();
    let mut snapshot = prepared.placeholder(laid_out);
    if let Some(whole) = whole {
        snapshot.full_graph = Some(std::sync::Arc::new(arqlet_model::SourceGraph::from_shared(
            whole,
        )));
    }
    (snapshot, deferred::Initial { prepared, limit })
}

/// What an import lays out, prepared without laying it out: the selection, the structure and the projection of the first
/// view (`prepare_import`). The memory estimate (`estimate`) reads the size of the view from it; `layout_prepared` lays it
/// out. Split from `import_graph_counted` without a change of what it computes.
#[derive(Clone)]
pub(crate) enum PreparedImport {
    /// A view that abstracts or aggregates: the projection of the structured graph with its first collapsed containers.
    Projected {
        source: std::sync::Arc<Graph>,
        shared: std::sync::Arc<Graph>,
        index: std::sync::Arc<GraphIndex>,
        collapsed: BTreeSet<String>,
        projected: Graph,
        options: LayoutOptions,
        key: String,
        omitted: usize,
        bounded: Option<Bounds>,
        /// Provisional (#460): what the detail tier did, recorded in the snapshot.
        detail: Option<arqlet_model::detail::DetailReport>,
        /// Provisional (#481): what a second try needs (`detailSecondGate: simplify`); `None` otherwise.
        retry: Option<std::sync::Arc<Retry>>,
        /// Provisional (#528): the table of `source`'s edge ids that validation built, kept for the structure's patch cache so
        /// that the first write in place does not hash them again. Only for a source that is the validated graph with every edge
        /// still in it (no unresolved edge dropped, no selection).
        edge_table: Option<arqlet_model::ids::Table>,
    },
    /// The selected graph, laid out as it is.
    Plain {
        graph: Graph,
        options: LayoutOptions,
        omitted: usize,
        bounded: Option<Bounds>,
        /// Provisional (#460): the report of the tier, with the estimate and no search (a view that does not abstract).
        detail: Option<arqlet_model::detail::DetailReport>,
        /// Provisional (#481): what a second try needs (`detailSecondGate: simplify`); `None` otherwise.
        retry: Option<std::sync::Arc<Retry>>,
    },
}

/// Provisional (#481): what prepares an import again with a tighter detail target, where the second gate stopped its layout: the
/// graph as the first preparation took it (resolved, shared), the count of edges it left out, the view limit and the options as
/// they were given. Kept only with `detailSecondGate: simplify` on the tier `auto`.
pub(crate) struct Retry {
    graph: std::sync::Arc<Graph>,
    omitted: usize,
    limit: usize,
    options: LayoutOptions,
}

/// Whether an import with these options may be stopped by the second gate and prepared again (see `Retry`).
fn second_gate_retries(options: &LayoutOptions) -> bool {
    options.level_of_detail.as_ref().is_some_and(|l| {
        l.detail_second_gate == Some(arqlet_model::detail::SecondGate::Simplify)
            && l.detail == Some(arqlet_model::detail::DetailTier::Auto)
    })
}

/// Provisional (#349): what a bounded import keeps beside its selection: the whole graph, the node count of it and the limit
/// the selection was made with.
#[derive(Clone)]
pub(crate) struct Bounds {
    pub whole: usize,
    pub full: std::sync::Arc<Graph>,
    pub limit: usize,
    /// (#583) `full` was let go (`release_whole`) and is a shell until `restore_whole` takes the graph back.
    pub released: bool,
}

impl Bounds {
    /// Sets what a snapshot of a bounded import records.
    pub(crate) fn record(self, snapshot: &mut Snapshot) {
        snapshot.source_bounded = Some(self.whole);
        // A released whole graph is a shell: the placeholder's chunks stay the snapshot's (`lay_out_first`).
        if !self.released {
            snapshot.full_graph = Some(std::sync::Arc::new(
                arqlet_model::SourceGraph::from_shared(self.full),
            ));
        }
        snapshot.view_limit = Some(self.limit);
    }
}

impl PreparedImport {
    /// Provisional (#350): takes the graph the import lays out (leaving a graph without nodes, ports and edges), for a
    /// deferred import whose placeholder snapshot holds it until the layout is made.
    pub(crate) fn take_laid_out(&mut self) -> Graph {
        let slot = match self {
            PreparedImport::Projected { projected, .. } => projected,
            PreparedImport::Plain { graph, .. } => graph,
        };
        let shell = slot.shell();
        std::mem::replace(slot, shell)
    }

    /// Puts the graph back that `take_laid_out` took.
    pub(crate) fn put_laid_out(&mut self, graph: Graph) {
        match self {
            PreparedImport::Projected { projected, .. } => *projected = graph,
            PreparedImport::Plain { graph: slot, .. } => *slot = graph,
        }
    }

    /// (#583) Lets go of the whole graph of a bounded import (the pending first layout of a session holds it in the placeholder
    /// snapshot, chunked, and the import would hold it flat as well: the structure twice until the first layout).
    pub(crate) fn release_whole(&mut self) -> Option<std::sync::Arc<Graph>> {
        // With `detailSecondGate: simplify` the retry record holds the same graph (`Retry.graph`): letting `full` go would free
        // nothing and the first layout would then copy the graph again, so such an import keeps it (a limit, noted in the
        // results file of #583).
        if self.retry().is_some() {
            return None;
        }
        let bounds = self.bounds_mut()?;
        bounds.released = true;
        let shell = std::sync::Arc::new(bounds.full.shell());
        Some(std::mem::replace(&mut bounds.full, shell))
    }

    /// (#583) Whether the whole graph was let go (`release_whole`): the layout does not read it, and the snapshot it makes keeps
    /// the placeholder's chunks (`lay_out_first`) instead of a flat copy of the graph made for the layout and chunked again.
    pub(crate) fn whole_released(&mut self) -> bool {
        self.bounds_mut().is_some_and(|b| b.released)
    }

    /// (#583) The whole graph a bounded import holds flat (`release_whole` lets it go); `None` for an import without a bound.
    pub(crate) fn held_whole(&self) -> Option<&Graph> {
        match self {
            PreparedImport::Projected { bounded, .. } | PreparedImport::Plain { bounded, .. } => {
                bounded.as_ref().map(|b| &*b.full)
            }
        }
    }

    fn bounds_mut(&mut self) -> Option<&mut Bounds> {
        match self {
            PreparedImport::Projected { bounded, .. } | PreparedImport::Plain { bounded, .. } => {
                bounded.as_mut()
            }
        }
    }

    /// Provisional (#481): keeps what a second try needs.
    fn set_retry(&mut self, kept: Option<std::sync::Arc<Retry>>) {
        match self {
            PreparedImport::Projected { retry, .. } | PreparedImport::Plain { retry, .. } => {
                *retry = kept;
            }
        }
    }

    /// Provisional (#481): what a second try needs, if the second gate may stop this import.
    fn retry(&self) -> Option<std::sync::Arc<Retry>> {
        match self {
            PreparedImport::Projected { retry, .. } | PreparedImport::Plain { retry, .. } => {
                retry.clone()
            }
        }
    }

    /// Provisional (#481): the report of the detail tier.
    fn detail_report(&self) -> Option<&arqlet_model::detail::DetailReport> {
        match self {
            PreparedImport::Projected { detail, .. } | PreparedImport::Plain { detail, .. } => {
                detail.as_ref()
            }
        }
    }

    /// Provisional (#481): the layout options of the view.
    fn layout_options_mut(&mut self) -> &mut LayoutOptions {
        match self {
            PreparedImport::Projected { options, .. } | PreparedImport::Plain { options, .. } => {
                options
            }
        }
    }

    /// The snapshot a request that does not need the drawing reads while the first layout is pending (#350): the graph the
    /// import lays out (`graph`, taken by `take_laid_out`), the source graph, the options, and what the import left out. It
    /// has no geometry; `layout_prepared` makes the snapshot an immediate import gives.
    pub(crate) fn placeholder(&self, graph: Graph) -> Snapshot {
        let mut snapshot = engine_session::empty_snapshot();
        snapshot.engine_version = arqlet_model::ENGINE_VERSION.into();
        snapshot.graph = graph;
        let bounded = match self {
            PreparedImport::Projected {
                source,
                collapsed,
                options,
                omitted,
                bounded,
                ..
            } => {
                snapshot.source_graph = Some(source.clone());
                snapshot.collapsed_ids = collapsed.iter().cloned().collect();
                snapshot.options = options.clone();
                snapshot.omitted_unresolved_edges = *omitted;
                bounded
            }
            PreparedImport::Plain {
                options,
                omitted,
                bounded,
                ..
            } => {
                // (#387) The graph the view shows is its own source: shared from the placeholder on, so that a key recorded
                // for the source graph (`revisionKey`) binds to it before the first layout, which keeps it.
                snapshot.source_graph = Some(std::sync::Arc::new(snapshot.graph.clone()));
                snapshot.options = options.clone();
                snapshot.omitted_unresolved_edges = *omitted;
                bounded
            }
        };
        if let Some(bounded) = bounded {
            // The selection is the view's source graph (the whole graph is `full_graph`): the reads that take the tree above the
            // visible boxes from it (`ViewMap`) answer as they do after the layout. Only a selection (at most the view limit).
            if snapshot.source_graph.is_none() {
                snapshot.source_graph = Some(std::sync::Arc::new(snapshot.graph.clone()));
            }
            bounded.clone().record(&mut snapshot);
        }
        snapshot
    }

    /// The graph the import lays out.
    pub(crate) fn laid_out(&self) -> &Graph {
        match self {
            PreparedImport::Projected { projected, .. } => projected,
            PreparedImport::Plain { graph, .. } => graph,
        }
    }
}

/// Provisional (phase timings, #880): `prepare_import`, its time reported as the `prepare` phase.
fn prepare_import_timed(
    graph: Graph,
    limit: usize,
    options: &LayoutOptions,
) -> Result<PreparedImport, String> {
    let started = arqlet_model::clock::now();
    let prepared = prepare_import(graph, limit, options);
    if let (Some(start), Some(now)) = (started, arqlet_model::clock::now()) {
        arqlet_model::clock::add(arqlet_model::clock::Phases {
            prepare: now - start,
            ..Default::default()
        });
    }
    prepared
}

/// The import up to its layout: validation, selection within the limit, the structure and the first view's projection.
pub(crate) fn prepare_import(
    mut graph: Graph,
    limit: usize,
    options: &LayoutOptions,
) -> Result<PreparedImport, String> {
    if limit == 0 || limit > MAX_VIEW_LIMIT {
        return Err(format!("View limit must be between 1 and {MAX_VIEW_LIMIT}"));
    }
    let given = options;
    let single_pass = options
        .single_pass_auto
        .then(|| single_pass_options(options));
    let options = single_pass.as_ref().unwrap_or(options);
    let reset = detail_reset(options);
    let options = reset.as_ref().unwrap_or(options);
    let user = options;
    let tiered = detail_options(options);
    let options = tiered.as_ref().unwrap_or(options);
    let bind = search_goal(options);
    let base = options;
    let budgeted = budget_communities(options);
    let options = budgeted.as_ref().unwrap_or(options);
    let lifted = resolve_lift_edges(&graph, options);
    let options = lifted.as_ref().unwrap_or(options);
    // #145: a bus given with taps is a shared medium whatever its `edges` hold.
    graph.taps_as_media();
    // What validation resolved (positions of parents and ends, the table of ids) indexes the graph below, without another
    // lookup of an id (#262).
    let found = arqlet_model::validate_resolved(&graph)?;
    hidden_rows::check_option_rows(&graph, options)?;
    orientation::check(&graph, options)?;
    // Provisional (#919): the host's order of the nodes (`options.importOrder`) replaces the engine's order of the selection.
    check_import_order(&graph, limit, given, options)?;
    let ordered = |g: &Graph, l: usize| select_ordered(g, l, &given.import_order, &given.hidden);
    let select: &dyn Fn(&Graph, usize) -> BTreeSet<String> = if given.import_order.is_empty() {
        &select_connected
    } else {
        &ordered
    };
    options.validate_grouping()?;
    arqlet_model::grouping::validate(&options.grouping_priority, &graph.memberships)?;
    let omitted = graph.edges.iter().filter(|e| e.target.is_none()).count();
    resolved_source(&mut graph);
    let graph = std::sync::Arc::new(graph);
    // Provisional (#481): kept for a second try (the graph is shared then, so a view that was its only owner clones it once).
    let retry = second_gate_retries(given).then(|| {
        std::sync::Arc::new(Retry {
            graph: graph.clone(),
            omitted,
            limit,
            options: given.clone(),
        })
    });
    if let Some(goal) = bind {
        // The resolved graph is cloned for every candidate that selects by what it shows.
        let resolved = || Ok(found.clone());
        let mut prepared =
            prepare_selection_searching(graph, &resolved, select, omitted, limit, base, goal)?;
        record_detail(&mut prepared, base, user);
        prepared.set_retry(retry);
        return Ok(prepared);
    }
    let mut prepared = prepare_selection(graph, || Ok(found), select, omitted, limit, options)?;
    record_detail(&mut prepared, options, user);
    prepared.set_retry(retry);
    Ok(prepared)
}

/// Provisional (ADR 0033 step 2, #366): `prepare_import` for a graph that was prepared before (made a whole graph by an
/// earlier import: taps, resolved edges) and is shared, not owned: the views of one source each select from the same `Arc`
/// without a copy of it. `omitted` is the count the first import found. The graph is not validated again (the source did so
/// when it was imported; only an abstracting view that must select by what it shows resolves it, `Resolved`); the view's options
/// are checked as an import's. `select` is `select_connected`, or a kept answer of it for this graph and limit.
pub(crate) fn prepare_import_shared(
    graph: std::sync::Arc<Graph>,
    select: &dyn Fn(&Graph, usize) -> BTreeSet<String>,
    omitted: usize,
    limit: usize,
    options: &LayoutOptions,
) -> Result<PreparedImport, String> {
    if limit == 0 || limit > MAX_VIEW_LIMIT {
        return Err(format!("View limit must be between 1 and {MAX_VIEW_LIMIT}"));
    }
    let given = options;
    let single_pass = options
        .single_pass_auto
        .then(|| single_pass_options(options));
    let options = single_pass.as_ref().unwrap_or(options);
    let reset = detail_reset(options);
    let options = reset.as_ref().unwrap_or(options);
    let user = options;
    let tiered = detail_options(options);
    let options = tiered.as_ref().unwrap_or(options);
    let bind = search_goal(options);
    let base = options;
    let budgeted = budget_communities(options);
    let options = budgeted.as_ref().unwrap_or(options);
    let lifted = resolve_lift_edges(&graph, options);
    let options = lifted.as_ref().unwrap_or(options);
    hidden_rows::check_option_rows(&graph, options)?;
    orientation::check(&graph, options)?;
    options.validate_grouping()?;
    arqlet_model::grouping::validate(&options.grouping_priority, &graph.memberships)?;
    // Provisional (#919): the host's order replaces the kept selection of the source (which is the engine's order).
    check_import_order(&graph, limit, given, options)?;
    let ordered = |g: &Graph, l: usize| select_ordered(g, l, &given.import_order, &given.hidden);
    let select: &dyn Fn(&Graph, usize) -> BTreeSet<String> = if given.import_order.is_empty() {
        select
    } else {
        &ordered
    };
    let again = graph.clone();
    let retry = second_gate_retries(given).then(|| {
        std::sync::Arc::new(Retry {
            graph: graph.clone(),
            omitted,
            limit,
            options: given.clone(),
        })
    });
    if let Some(goal) = bind {
        let mut prepared = prepare_selection_searching(
            graph,
            &move || arqlet_model::validate_resolved(&again),
            select,
            omitted,
            limit,
            base,
            goal,
        )?;
        record_detail(&mut prepared, base, user);
        prepared.set_retry(retry);
        return Ok(prepared);
    }
    let mut prepared = prepare_selection(
        graph,
        move || arqlet_model::validate_resolved(&again),
        select,
        omitted,
        limit,
        options,
    )?;
    record_detail(&mut prepared, options, user);
    prepared.set_retry(retry);
    Ok(prepared)
}

/// Provisional (#460): the report of the detail tier for the view an import prepared (none without the option): the cost
/// estimate of the first view as it will be drawn, and what the tier did. Every edge is accounted for: the lines drawn are
/// `drawnRoutes` (aggregated, with weights), `hubRefs` are stubs, and the rest lie inside a box; `sourceEdges` is the sum.
/// `sourceEdges` counts the edges of the imported selection (with a `limit` below the node count, `sourceBounded` says the
/// selection is smaller than the graph). `simplified` is true only for what the tier itself added: communities it chose,
/// `hubRefs` it set, and, with budgets it derived, containers it collapsed that no `depth` or `kinds` of the options names.
/// `user` are the options without the tier's earlier choice and without the budgets it derives; with `auto` the chosen
/// options get the user's budgets back and the tier's choice recorded (`detail_chosen`).
fn record_detail(prepared: &mut PreparedImport, options: &LayoutOptions, user: &LayoutOptions) {
    let Some((tier, target_ms)) = detail_tier(options) else {
        return;
    };
    let auto = tier == arqlet_model::detail::DetailTier::Auto;
    let user_level = user.level_of_detail.as_ref();
    let hub_taken_in =
        |view: &Graph, chosen: &LayoutOptions| match chosen.hub_refs.filter(|&m| m >= 1) {
            Some(min) => {
                let (degree, ends) = hub_degrees(view);
                hub_taken(&degree, &ends, min)
            }
            None => 0,
        };
    match prepared {
        PreparedImport::Projected {
            source,
            shared,
            index,
            projected,
            options: chosen,
            collapsed,
            detail,
            ..
        } => {
            let taken = hub_taken_in(projected, chosen);
            let boxes = visible_boxes(projected);
            let drawn = projected.edges.len() - taken;
            let source_edges = source.edges.iter().filter(|e| e.target.is_some()).count();
            let mut report = arqlet_model::detail::DetailReport::new(
                tier,
                target_ms,
                boxes,
                drawn,
                source_edges,
            );
            let communities = projected
                .nodes
                .iter()
                .filter(|n| n.kind == arqlet_layout::communities::COMMUNITY_KIND)
                .count();
            report.communities = communities;
            report.hub_refs = taken;
            let user_nodes = user_level.and_then(|l| l.nodes);
            let user_edges = user_level.and_then(|l| l.edges);
            let tier_hub_refs = auto && user.hub_refs.is_none() && chosen.hub_refs.is_some();
            let tier_communities = auto
                && communities > 0
                && user.communities == 0
                && user_nodes.is_none_or(|n| chosen.communities != n.max(2));
            // Containers the derived budgets collapsed: none that the options' `depth` or `kinds` name, and no community or
            // group (those are the options' own, or counted above).
            let tier_collapse = auto && user_nodes.is_none() && user_edges.is_none() && {
                let named = |position: usize| {
                    let kind = shared.nodes[position].kind.as_str();
                    let mut depth = 0;
                    let mut at = index.parent[position];
                    while let Some(p) = at {
                        depth += 1;
                        at = index.parent[p];
                    }
                    kind == arqlet_layout::communities::COMMUNITY_KIND
                        || kind == arqlet_layout::communities::GROUP_KIND
                        || kind == arqlet_layout::communities::REST_KIND
                        || user_level.is_some_and(|l| {
                            l.depth.is_some_and(|d| depth >= d) || l.kinds.iter().any(|k| k == kind)
                        })
                };
                collapsed
                    .iter()
                    .filter_map(|id| index.node.get(id.as_str()))
                    .any(|position| !named(position))
            };
            report.simplified = (tier_hub_refs && taken > 0) || tier_communities || tier_collapse;
            *detail = Some(report);
            if auto {
                // The budgets the tier derived are not the options' own: the snapshot keeps the user's, and the tier's choice
                // beside them, so that a later target is honoured.
                if let Some(level) = chosen.level_of_detail.as_mut() {
                    level.nodes = user_nodes;
                    level.edges = user_edges;
                    let choice = arqlet_model::detail::DetailChosen {
                        communities: (user.communities == 0 && chosen.communities > 0)
                            .then_some(chosen.communities),
                        hub_refs: tier_hub_refs.then_some(chosen.hub_refs).flatten(),
                        community_links: (user.community_links.is_none()
                            && user.communities == 0
                            && chosen.communities > 0)
                            .then_some(chosen.community_links)
                            .flatten(),
                    };
                    level.detail_chosen = (choice != Default::default()).then_some(choice);
                }
            }
        }
        PreparedImport::Plain {
            graph,
            options: chosen,
            detail,
            ..
        } => {
            // A view that does not abstract has no division to search: the estimate and the verdict only.
            let taken = hub_taken_in(graph, chosen);
            let routes = graph.edges.iter().filter(|e| e.target.is_some()).count();
            *detail = Some(arqlet_model::detail::DetailReport::new(
                tier,
                target_ms,
                visible_boxes(graph),
                routes - taken.min(routes),
                routes,
            ));
            if let Some(report) = detail {
                report.hub_refs = taken;
            }
        }
    }
}

/// The rest of `prepare_import`: selection, structure and projection of the first view, on a prepared graph.
fn prepare_selection(
    graph_in: std::sync::Arc<Graph>,
    found: impl FnOnce() -> Result<arqlet_model::Resolved, String>,
    select: &dyn Fn(&Graph, usize) -> BTreeSet<String>,
    omitted: usize,
    limit: usize,
    options: &LayoutOptions,
) -> Result<PreparedImport, String> {
    // With an abstracting view, the limit counts what the first view shows (`select_visible`); otherwise the most
    // connected neighbourhoods of the graph's nodes.
    // What the selection structured already: reused below when it keeps every node (the graph is then the same).
    let graph: &Graph = &graph_in;
    let mut prepared: Option<(Option<Graph>, GraphIndex, BTreeSet<String>)> = None;
    let mut edge_table: Option<arqlet_model::ids::Table> = None;
    let (selected, pulled) = if abstracts(options) && graph.nodes.len() > limit {
        let found = found()?;
        // (#528) Shares the slots with the one in `found` (a handle, not a copy).
        edge_table = options.expect_writes.then(|| found.edge_table.clone());
        let (selected, pulled, view, index, collapsed) =
            select_visible(&graph_in, found, limit, options)?;
        prepared = Some((view, index, collapsed));
        (selected, pulled)
    } else {
        (Selection::Ids(select(graph, limit)), BTreeSet::new())
    };
    let whole = graph.nodes.len();
    // Provisional (#262): the selection is applied on positions. The graph is validated (ids are unique), so an interned
    // table finds every node, parent and end by hash, and the flags below stand for the sets of ids they replace.
    let (keep_node, keep_port, keep_edge, all_edges) = {
        // The index the selection made describes this graph itself when its view is the graph (nothing structured): it
        // has every position already, so no table is built (#262).
        let own = match &prepared {
            Some((None, index, _)) => Some(index),
            _ => None,
        };
        let table = own
            .is_none()
            .then(|| arqlet_model::ids::IdIndex::first(graph.nodes.iter().map(|n| n.id.as_str())));
        let position = |id: &str| -> usize {
            match (own, &table) {
                (Some(index), _) => index.node.get(id),
                (None, Some(table)) => table.get(id),
                (None, None) => unreachable!("one of the two finds positions"),
            }
            .expect("a selected id is a node of the graph")
        };
        let mut keep = match &selected {
            Selection::Flags(flags) => flags.clone(),
            Selection::Ids(ids) => {
                let mut keep = vec![false; graph.nodes.len()];
                for id in ids {
                    keep[position(id)] = true;
                }
                keep
            }
        };
        // Every selected node's ancestors. A walk stops at an ancestor selected already: it is either selected itself (and
        // walks up on its own turn) or was added by a walk that went on up.
        let parent: std::borrow::Cow<'_, [Option<usize>]> = match own {
            Some(index) => std::borrow::Cow::Borrowed(&index.parent),
            None => std::borrow::Cow::Owned(
                graph
                    .nodes
                    .iter()
                    .map(|n| n.parent_id.as_deref().map(position))
                    .collect(),
            ),
        };
        // A node a walk added is an ancestor whose own ancestors that walk added already, so walking from it adds nothing.
        for start in 0..keep.len() {
            if !keep[start] {
                continue;
            }
            let mut at = parent[start];
            while let Some(p) = at {
                if keep[p] {
                    break;
                }
                keep[p] = true;
                at = parent[p];
            }
        }
        let keep_port: Vec<bool> = graph
            .ports
            .iter()
            .map(|port| keep[position(&port.node_id)])
            .collect();
        let keep_edge: Vec<bool> = match own {
            Some(index) => index
                .ends
                .iter()
                .map(|&(a, b)| {
                    keep[a.expect("a resolved edge")] && keep[b.expect("a resolved edge")]
                })
                .collect(),
            None => graph
                .edges
                .iter()
                .map(|e| keep[position(&e.source)] && keep[position(e.target.as_ref().unwrap())])
                .collect(),
        };
        let all_edges = keep_edge.iter().all(|&k| k);
        (keep, keep_port, keep_edge, all_edges)
    };
    // A selection that keeps every node keeps every port and edge too, and the graph stays as it is (shared with the index
    // the selection made, if it made one for the graph itself); otherwise the graph is made smaller.
    let everything = keep_node.iter().all(|&k| k);
    let mut shared_graph = None;
    let mut owned: Option<Graph> = None;
    let mut full: Option<std::sync::Arc<Graph>> = None;
    if everything {
        shared_graph = Some(graph_in);
    } else {
        // The selection's index (it holds the graph) is no longer needed: nothing is reused when a node goes.
        prepared = None;
        // Provisional (#349): the whole graph stays as the session's graph (`Snapshot::full_graph`); the selection is a copy
        // of its kept parts. Its other fields are copied by `shell`, which leaves the lists out, so the copy does not clone
        // them; the whole graph itself is the shared `Arc` (never copied: the views of one source share it, ADR 0033).
        let whole_graph = &*graph_in;
        let nodes = &whole_graph.nodes;
        let ports = &whole_graph.ports;
        let edges = &whole_graph.edges;
        let edge_ports = &whole_graph.edge_ports;
        let mut graph = whole_graph.shell();
        graph.nodes = nodes
            .iter()
            .zip(&keep_node)
            .filter(|(_, &k)| k)
            .map(|(n, _)| n.clone())
            .collect();
        graph.ports = ports
            .iter()
            .zip(&keep_port)
            .filter(|(_, &k)| k)
            .map(|(p, _)| p.without_forwards())
            .collect();
        // Only when an edge goes: a list that nothing leaves stays the one the structured view shares (#263).
        graph.edges = if all_edges {
            edges.clone()
        } else {
            edges
                .iter()
                .zip(&keep_edge)
                .filter(|(_, &k)| k)
                .map(|(e, _)| e.clone())
                .collect::<Vec<_>>()
                .into()
        };
        if !edge_ports.is_empty() {
            let kept: BTreeSet<&str> = graph.edges.iter().map(|e| e.id.as_str()).collect();
            graph.edge_ports = edge_ports
                .iter()
                .filter(|b| kept.contains(b.edge_id.as_str()))
                .cloned()
                .collect();
        }
        // The source graph is kept with the snapshot (and a session) for its lifetime; the lists a selection builds keep room.
        graph.shrink_to_fit();
        full = Some(graph_in.clone());
        owned = Some(graph);
    }
    let bounded = full.map(|full| Bounds {
        whole,
        full,
        limit,
        released: false,
    });
    // Experimental (global layering, iteration 1): within a node budget the first view collapses containers, the
    // outermost first, and a collapsed container takes the size estimated from its content. A grouping priority other
    // than the parent hierarchy (ADR 0022, M1) projects another tree, so it takes this path too.
    if aggregates(options)
        || options.swimlanes_on()
        || !arqlet_model::grouping::is_default(&options.grouping_priority)
    {
        // The source graph shared, and its structure kept with the snapshot for the next views (`structure_of`).
        let reuse = prepared.filter(|_| everything);
        // The view is the source graph itself, which `validate` accepted above and the selection did not change (it kept every
        // node and so every edge): validating it again would only repeat that.
        let view_is_source = matches!(reuse, Some((None, ..)));
        let source = shared_graph
            .take()
            .unwrap_or_else(|| std::sync::Arc::new(owned.take().expect("a graph")));
        let (shared, first) = match reuse {
            Some((Some(view), index, collapsed)) => {
                (std::sync::Arc::new(view), Some((index, collapsed)))
            }
            Some((None, index, collapsed)) => (source.clone(), Some((index, collapsed))),
            None => match structured(&source, options)? {
                std::borrow::Cow::Borrowed(_) => (source.clone(), None),
                std::borrow::Cow::Owned(view) => (std::sync::Arc::new(view), None),
            },
        };
        let (index, first_collapsed) = match first {
            // The ids the selection's index kept are dropped for the graph itself (#263).
            Some((index, collapsed)) => (
                std::sync::Arc::new(index.into_shared(shared.clone())),
                Some(collapsed),
            ),
            None => (
                std::sync::Arc::new(GraphIndex::of_shared(shared.clone())),
                None,
            ),
        };
        let view = shared.as_ref();
        // The first view: within a node budget, the outermost containers collapsed; and those `initially_collapsed` names.
        let mut collapsed = if options.visible_node_budget > 0 {
            budget::initial_collapse(&view, options.visible_node_budget)
        } else {
            BTreeSet::new()
        };
        if abstracts(options) {
            collapsed.extend(
                first_collapsed
                    .unwrap_or_else(|| initially_collapsed_indexed(view, &index, options)),
            );
            // Containers an edge pulled in without their content selected: whole, and collapsed (`select_visible`).
            collapsed.extend(
                pulled
                    .into_iter()
                    .filter(|id| index.node.contains_key(id.as_str())),
            );
        }
        let collapsed = with_lane_boxes(view, options, collapsed);
        // Validated once, then projected by index; the index is kept with the structure.
        if !view_is_source {
            arqlet_model::validate(view)?;
        }
        let (mut projected, weights) = merge_view(
            view,
            arqlet_view::project_indexed(view, &index, &collapsed)?,
            options,
        );
        orientation::turn_ports(&mut projected, options);
        let key = structure_key(options);
        let options = view_options(view, &collapsed, options, &weights);
        return Ok(PreparedImport::Projected {
            source,
            shared,
            index,
            collapsed,
            projected,
            options,
            key,
            omitted,
            bounded,
            detail: None,
            retry: None,
            // The source is the graph validated when the selection kept every node (it is then `graph_in` itself), and the
            // table lists every edge of it when none was dropped as unresolved.
            edge_table: edge_table.filter(|_| everything && omitted == 0),
        });
    }
    // Nothing of the selection's index is used: the graph is the only owner.
    drop(prepared);
    let graph = match owned {
        Some(graph) => graph,
        None => {
            let shared = shared_graph.expect("the shared graph");
            std::sync::Arc::try_unwrap(shared).unwrap_or_else(|shared| (*shared).clone())
        }
    };
    Ok(PreparedImport::Plain {
        graph,
        options: options.clone(),
        omitted,
        bounded,
        detail: None,
        retry: None,
    })
}

/// Lays out a prepared import (`prepare_import`).
fn layout_prepared(
    prepared: PreparedImport,
) -> Result<(Snapshot, arqlet_layout::SearchCounters), String> {
    layout_prepared_keeping(prepared).map_err(|(error, _)| error)
}

/// `layout_prepared`, handing the prepared import back when its layout is refused (a deferred import keeps its state, #350).
///
/// Provisional (#481): with `detailSecondGate: simplify` on the tier `auto`, a layout the second gate stopped before the plan and
/// the channel growth is made again once, from a view prepared with a target tightened by the ratio the first estimate was under
/// (`detail::tightened_target_ms`); the second try only warns. Where that view is no smaller, or cannot be prepared, the first
/// view is laid out with the gate set to warn.
pub(crate) fn layout_prepared_keeping(
    prepared: PreparedImport,
) -> Result<(Snapshot, arqlet_layout::SearchCounters), (String, PreparedImport)> {
    let Some(retry) = prepared.retry() else {
        return lay_out_prepared(prepared);
    };
    let mut prepared = prepared;
    // The gate may stop only this layout, the first of the import, which is prepared again here: the flag is set around it
    // and taken off whatever comes back (a deferred import keeps its options, a snapshot records them).
    set_gate_stop(&mut prepared, true);
    match lay_out_prepared(prepared) {
        Err((error, mut prepared)) => {
            set_gate_stop(&mut prepared, false);
            match arqlet_layout::parse_second_gate_over(&error) {
                Some(counts) => second_try(prepared, &retry, counts),
                None => Err((error, prepared)),
            }
        }
        Ok((mut snapshot, stages)) => {
            if let Some(level) = snapshot.options.level_of_detail.as_mut() {
                level.second_gate_stop = false;
            }
            Ok((snapshot, stages))
        }
    }
}

fn set_gate_stop(prepared: &mut PreparedImport, on: bool) {
    if let Some(level) = prepared.layout_options_mut().level_of_detail.as_mut() {
        level.second_gate_stop = on;
    }
}

/// The second try of `layout_prepared_keeping`: `counts` are the crossings and boxes the second gate stopped at.
fn second_try(
    mut prepared: PreparedImport,
    retry: &Retry,
    (crossings, boxes): (u64, u64),
) -> Result<(Snapshot, arqlet_layout::SearchCounters), (String, PreparedImport)> {
    use arqlet_model::detail as d;
    let second_us = d::second_estimate_us(crossings, boxes);
    let (target_ms, first_us, before) = match prepared.detail_report() {
        Some(report) => (
            report.target_ms,
            d::estimate_us(report.boxes as u64, report.drawn_routes as u64),
            Some((report.boxes, report.drawn_routes)),
        ),
        None => (d::DEFAULT_TARGET_MS, 0, None),
    };
    let mut options = retry.options.clone();
    if let Some(level) = options.level_of_detail.as_mut() {
        level.detail_target_ms = Some(d::tightened_target_ms(target_ms, first_us, second_us));
        level.detail_second_gate = Some(d::SecondGate::Warn);
    }
    let again = prepare_import_shared(
        retry.graph.clone(),
        &select_connected,
        retry.omitted,
        retry.limit,
        &options,
    )
    .ok()
    .filter(|again| again.detail_report().map(|r| (r.boxes, r.drawn_routes)) != before);
    let Some(again) = again else {
        // Nothing smaller to lay out: the first view, with the gate set to warn.
        if let Some(level) = prepared.layout_options_mut().level_of_detail.as_mut() {
            level.detail_second_gate = Some(d::SecondGate::Warn);
        }
        let (mut snapshot, stages) = lay_out_prepared(prepared)?;
        restore_gate(&mut snapshot, &retry.options);
        return Ok((snapshot, stages));
    };
    let (mut snapshot, stages) = match lay_out_prepared(again) {
        Ok(laid) => laid,
        Err((error, _)) => return Err((error, prepared)),
    };
    // The snapshot records the user's target and gate, not the tightened ones; the report says what the first try found.
    restore_gate(&mut snapshot, &retry.options);
    if let Some(report) = snapshot.detail.as_mut() {
        report.target_ms = target_ms;
        report.within_target = d::estimate_us(report.boxes as u64, report.drawn_routes as u64)
            <= target_ms.saturating_mul(1000);
        // The second try judged itself against its tightened target: the verdict is the user's target's.
        if let Some(second) = report.second.as_mut() {
            let over = d::second_estimate_us(second.crossings, second.boxes)
                > target_ms.saturating_mul(1000);
            second.action = if over {
                d::SecondGateAction::Warned
            } else {
                d::SecondGateAction::Simplified
            };
            second.stopped_estimate_ms = Some(second_us.div_ceil(1000));
            second.stopped_crossings = Some(crossings);
        }
    }
    snapshot
        .layout_diagnostics
        .retain(|note| !note.starts_with(SECOND_GATE_NOTE));
    if let Some(report) = snapshot.detail.as_ref() {
        if let Some(second) = report.second.as_ref() {
            if second.action == d::SecondGateAction::Warned {
                snapshot
                    .layout_diagnostics
                    .push(second_gate_note(second, report.target_ms));
            }
        }
    }
    Ok((snapshot, stages))
}

const SECOND_GATE_NOTE: &str = "Detail second gate: ";

/// The layout diagnostic of a second gate that found its view over the target.
fn second_gate_note(second: &arqlet_model::detail::SecondGateReport, target_ms: u64) -> String {
    let tried = second
        .stopped_estimate_ms
        .map(|ms| format!("; a simpler view was tried after an estimate of {ms} ms"))
        .unwrap_or_default();
    format!(
        "{SECOND_GATE_NOTE}{} crossings and {} boxes after the ordering, about {} ms, over the target of {target_ms} ms \
         (the first estimate was {} ms){tried}",
        second.crossings, second.boxes, second.estimate_ms, second.first_estimate_ms
    )
}

/// Puts the user's second gate and target back into the options a snapshot records after a second try laid out another view.
fn restore_gate(snapshot: &mut Snapshot, given: &LayoutOptions) {
    let wanted = given.level_of_detail.as_ref();
    if let Some(level) = snapshot.options.level_of_detail.as_mut() {
        level.detail_second_gate = wanted.and_then(|l| l.detail_second_gate);
        level.detail_target_ms = wanted.and_then(|l| l.detail_target_ms);
    }
}

fn lay_out_prepared(
    prepared: PreparedImport,
) -> Result<(Snapshot, arqlet_layout::SearchCounters), (String, PreparedImport)> {
    lay_out_prepared_from(prepared, None)
}

/// `lay_out_prepared`, continuing from the places of `earlier` when it is given (provisional, #723: `start` of an import). The
/// layout sees a patch that places every node, so a node with an earlier box is held by an organic area (`organicWarmStart`).
fn lay_out_prepared_from(
    prepared: PreparedImport,
    earlier: Option<&Snapshot>,
) -> Result<(Snapshot, arqlet_layout::SearchCounters), (String, PreparedImport)> {
    let all_dirty = |g: &Graph| -> BTreeSet<String> {
        if earlier.is_some() {
            g.nodes.iter().map(|n| n.id.clone()).collect()
        } else {
            BTreeSet::new()
        }
    };
    // Provisional (ADR 0038, `separateContainers`): the containers of a level are laid out concurrently; what the option does
    // not support goes the usual way below, which says so in the diagnostics.
    let separate = match &prepared {
        PreparedImport::Projected {
            projected, options, ..
        } if options.separate_containers => Some((projected, options)),
        PreparedImport::Plain { graph, options, .. } if options.separate_containers => {
            Some((graph, options))
        }
        _ => None,
    };
    if let Some((graph, options)) = separate.filter(|_| earlier.is_none()) {
        if let Ok(snapshot) = layout_separate(graph, options, import_threads()) {
            return Ok(finish_layout(
                prepared,
                snapshot,
                arqlet_layout::SearchCounters::default(),
            ));
        }
    }
    // Provisional (#967): the layout sees the declared ports of oriented nodes turned; a plain import's graph stays the
    // source as it is (the turn is made on a copy).
    let laid = match &prepared {
        PreparedImport::Projected {
            projected, options, ..
        } => arqlet_layout::compute_counted(projected, earlier, &all_dirty(projected), options),
        PreparedImport::Plain { graph, options, .. } if !options.node_orientation.is_empty() => {
            let mut turned = graph.clone();
            orientation::turn_ports(&mut turned, options);
            arqlet_layout::compute_counted(&turned, earlier, &all_dirty(&turned), options)
        }
        PreparedImport::Plain { graph, options, .. } => {
            arqlet_layout::compute_counted(graph, earlier, &all_dirty(graph), options)
        }
    };
    match laid {
        Ok((snapshot, stages)) => Ok(finish_layout(prepared, snapshot, stages)),
        Err(error) => Err((error, prepared)),
    }
}

/// Provisional (#481): the second gate's figures into the report of the tier, and a layout diagnostic where it is over the target.
fn record_second_gate(snapshot: &mut Snapshot, stages: &arqlet_layout::SearchCounters) {
    use arqlet_model::detail as d;
    let (Some((crossings, boxes)), Some(report)) = (stages.second_gate, snapshot.detail.as_mut())
    else {
        return;
    };
    let second_us = d::second_estimate_us(crossings, boxes);
    let first_us = d::estimate_us(report.boxes as u64, report.drawn_routes as u64);
    let over = second_us > report.target_ms.saturating_mul(1000);
    let second = d::SecondGateReport {
        crossings,
        boxes,
        estimate_ms: second_us.div_ceil(1000),
        first_estimate_ms: report.estimate_ms,
        under_predicted: second_us > first_us,
        action: if over {
            d::SecondGateAction::Warned
        } else {
            d::SecondGateAction::Within
        },
        stopped_estimate_ms: None,
        stopped_crossings: None,
    };
    let note = over.then(|| second_gate_note(&second, report.target_ms));
    report.second = Some(second);
    snapshot.layout_diagnostics.extend(note);
}

/// What an import records in the snapshot its layout made.
fn finish_layout(
    prepared: PreparedImport,
    snapshot: Snapshot,
    stages: arqlet_layout::SearchCounters,
) -> (Snapshot, arqlet_layout::SearchCounters) {
    match prepared {
        PreparedImport::Projected {
            source,
            shared,
            index,
            collapsed,
            projected,
            options,
            key,
            omitted,
            bounded,
            detail,
            edge_table,
            ..
        } => {
            let mut snapshot = snapshot;
            snapshot.detail = detail;
            record_second_gate(&mut snapshot, &stages);
            drop(projected);
            // The view's lists keep the room the projection grew them to (a third of a 300 000-node graph's edge list
            // for a view of 3 000 edges): trimmed, as the source graph is (#263).
            snapshot.graph.shrink_to_fit();
            snapshot.graph.edges.trim();
            snapshot.source_graph = Some(source.clone());
            // An import that already shows containers in part made `shared` with their rests; the kept structure is the one
            // without them (`structure_of`), so it is made at the first view that needs it.
            let shown_in_part = !options.partial.is_empty() && !options.hidden.compacts();
            snapshot.structure = (!shown_in_part).then(|| {
                std::sync::Arc::new(ViewStructure {
                    source: arqlet_model::Whole::Flat(source),
                    key,
                    index,
                    view: shared,
                    validated: true,
                    source_validated: true,
                    partial: BTreeMap::new(),
                    base: None,
                    // (#528) The edge ids' table validation built: the first patch in place takes it instead of hashing them.
                    cache: edge_table.map(|table| {
                        std::sync::Arc::new(arqlet_model::PatchCache {
                            edge_table: Some(table),
                            ..Default::default()
                        })
                    }),
                })
            });
            snapshot.collapsed_ids = collapsed.into_iter().collect();
            snapshot.omitted_unresolved_edges = omitted;
            if let Some(bounded) = bounded {
                bounded.record(&mut snapshot);
            }
            // A first view over its budget says by how much and why: everything is collapsed that can be, so the rest is
            // the top level (and the edges between what it shows).
            if let Some(level) = options.level_of_detail.as_ref().filter(|l| l.budgeted()) {
                let boxes = snapshot.graph.nodes.len();
                let top = snapshot
                    .graph
                    .nodes
                    .iter()
                    .filter(|n| n.parent_id.is_none())
                    .count();
                if let Some(budget) = level.nodes.filter(|&b| boxes > b) {
                    snapshot.layout_diagnostics.push(format!(
                        "First view: {boxes} boxes, {} over the node budget of {budget}: the top level alone has {top} \
                         (set communities to divide it)",
                        boxes - budget
                    ));
                }
                let edges = snapshot.graph.edges.len();
                if let Some(budget) = level.edges.filter(|&b| edges > b) {
                    snapshot.layout_diagnostics.push(format!(
                        "First view: {edges} edges, {} over the edge budget of {budget}: the edges between the top-level \
                         boxes alone are that many",
                        edges - budget
                    ));
                }
            }
            (snapshot, stages)
        }
        PreparedImport::Plain {
            graph,
            omitted,
            bounded,
            detail,
            ..
        } => {
            let mut snapshot = snapshot;
            snapshot.detail = detail;
            record_second_gate(&mut snapshot, &stages);
            snapshot.source_graph = Some(graph.into());
            snapshot.omitted_unresolved_edges = omitted;
            if let Some(bounded) = bounded {
                bounded.record(&mut snapshot);
            }
            (snapshot, stages)
        }
    }
}
pub fn add_node(
    snapshot: &Snapshot,
    expected_revision: u64,
    source_id: &str,
    label: &str,
) -> Result<Snapshot, String> {
    if snapshot.schema_version != 1 || snapshot.engine_version != arqlet_model::ENGINE_VERSION {
        return Err("Incompatible snapshot".into());
    }
    if snapshot.revision != expected_revision {
        return Err("Stale edit revision".into());
    }
    validate(&snapshot.graph)?;
    if snapshot
        .graph
        .nodes
        .iter()
        .any(|n| !snapshot.boxes.contains_key(&n.id))
    {
        return Err("Incomplete snapshot geometry".into());
    }
    let source = snapshot
        .graph
        .nodes
        .iter()
        .find(|n| n.id == source_id)
        .ok_or("Unknown source node")?;
    let mut graph = snapshot
        .source_graph
        .as_deref()
        .unwrap_or(&snapshot.graph)
        .clone();
    let id = format!("local:{}", snapshot.revision + 1);
    // Also in the whole graph of a bounded view (#349).
    if graph.nodes.iter().any(|n| n.id == id)
        || snapshot.whole_graph().nodes.iter().any(|n| n.id == id)
    {
        return Err("Local node ID collision".into());
    }
    // The parent in the source graph: in the view it may be a community, which only the view has.
    let parent_id = graph
        .nodes
        .iter()
        .find(|n| n.id == source_id)
        .map_or_else(|| source.parent_id.clone(), |n| n.parent_id.clone());
    graph.nodes.push(Node {
        apex: Default::default(),
        points: None,
        id: id.clone(),
        kind: "symbol".into(),
        label: label.chars().take(80).collect(),
        parent_id,
        shape: Default::default(),
    });
    graph.edges.push(Edge {
        id: format!("local-edge:{}", snapshot.revision + 1),
        kind: "calls".into(),
        source: source_id.into(),
        target: Some(id.clone()),
        weight: None,
    });
    let View {
        graph: view,
        collapsed,
        projected,
        weights,
    } = project_view(
        &graph,
        &snapshot.collapsed_ids,
        &snapshot.options,
        abstracts(&snapshot.options),
    )?;
    // The new node's containers in the view (communities included) are placed again.
    let mut dirty = BTreeSet::new();
    let mut parent = view
        .nodes
        .iter()
        .find(|n| n.id == id)
        .and_then(|n| n.parent_id.clone());
    while let Some(p) = parent {
        parent = view
            .nodes
            .iter()
            .find(|n| n.id == p)
            .and_then(|n| n.parent_id.clone());
        dirty.insert(p);
    }
    let options = if abstracts(&snapshot.options) {
        view_options(&view, &collapsed, &snapshot.options, &weights)
    } else {
        snapshot.options.clone()
    };
    let mut result = arqlet_layout::compute(&projected, Some(snapshot), &dirty, &options)?;
    result.source_graph = Some(graph.into());
    result.inherit_bounds(snapshot);
    result.collapsed_ids = collapsed.into_iter().collect();
    Ok(result)
}

/// The layout options of a view: under a node budget, collapsed containers sized from their content. Not for communities:
/// measured on a flat call graph (1 866 nodes), content-sized collapsed communities made the first view 35 106 px wide
/// against 4 560 with plain boxes, and opening one moved the others as much either way. With communities, the weights of
/// the merged edges (`aggregate_weights`, replacing those of the previous view).
fn view_options(
    view: &Graph,
    collapsed: &BTreeSet<String>,
    options: &LayoutOptions,
    weights: &BTreeMap<String, AggregateWeight>,
) -> LayoutOptions {
    let mut options = options.clone();
    // Provisional (#727): a collapsed lane the view does not have as a box (no such lane any more) is no state.
    if !options.collapsed_lanes.is_empty() {
        let by = lane_dimension(&options);
        options.collapsed_lanes.retain(|l| {
            by.as_ref()
                .is_some_and(|by| collapsed.contains(&arqlet_model::grouping::container_id(by, l)))
        });
    }
    if options.visible_node_budget > 0 {
        options.collapsed_sizes = budget::estimated_sizes(view, collapsed);
    }
    if abstracts(&options) {
        options.aggregate_weights = weights.clone();
    }
    // Provisional: the bus trees grow from the roots of the whole graph, each shown by the visible node that holds it.
    if view
        .nodes
        .iter()
        .any(|n| n.shape == arqlet_model::NodeShape::BusLine)
    {
        let parent: BTreeMap<&str, Option<&str>> = view
            .nodes
            .iter()
            .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
            .collect();
        options.bus_roots = arqlet_layout::bus_roots(view)
            .into_iter()
            .map(|root| {
                let mut shown = root.clone();
                let mut at = parent.get(root.as_str()).copied().flatten();
                while let Some(p) = at {
                    if collapsed.contains(p) {
                        shown = p.to_string();
                    }
                    at = parent.get(p).copied().flatten();
                }
                shown
            })
            .collect();
    }
    options
}
/// What a toggle starts from: the view's source graph (with communities, those too) and the snapshot carrying the structure
/// found for it, so the view below does not compute it again. Stale and incompatible snapshots are refused.
fn toggle_base(
    snapshot: &Snapshot,
    expected: u64,
    layout: u64,
) -> Result<(std::sync::Arc<Graph>, std::borrow::Cow<'_, Snapshot>), String> {
    if snapshot.schema_version != 1 || snapshot.engine_version != arqlet_model::ENGINE_VERSION {
        return Err("Incompatible snapshot".into());
    }
    if snapshot.revision != expected || snapshot.layout_version != layout {
        return Err("Stale view request".into());
    }
    let (source, kept, _) = structure_of(snapshot, &snapshot.options)?;
    let snapshot = match &kept {
        Some(kept)
            if !snapshot
                .structure
                .as_ref()
                .is_some_and(|s| std::sync::Arc::ptr_eq(s, kept)) =>
        {
            std::borrow::Cow::Owned(Snapshot {
                structure: Some(kept.clone()),
                ..snapshot.clone()
            })
        }
        _ => std::borrow::Cow::Borrowed(snapshot),
    };
    Ok((source, snapshot))
}

/// Provisional (#727): the refusal of a toggle of a lane. Lanes (`groupingPriority` `render: lanes`) are bands, not nodes of the
/// view: `id` names one (its dimension or one of its groups) or it does not.
pub(crate) fn lane_refusal(source: &Graph, options: &LayoutOptions, id: &str) -> Option<String> {
    options
        .grouping_priority
        .iter()
        .filter(|c| c.render == arqlet_model::GroupingRendering::Lanes)
        .filter_map(|c| source.memberships.dimension(&c.by))
        .find(|d| d.id == id || d.groups.iter().any(|g| g.id == id))
        .map(|d| {
            format!(
                "{id} is a lane of {} (groupingPriority as: lanes): lanes are bands, not containers, and cannot be collapsed yet",
                d.id
            )
        })
}

/// Provisional (#727, #1115): the dimension whose groups `options.collapsed_lanes` names: the first criterion drawn as lanes, or
/// under `swimlanes` the dimension of the view's lanes.
fn lane_dimension(options: &LayoutOptions) -> Option<String> {
    if options.swimlanes_on() {
        Some(arqlet_model::grouping::SWIM_DIMENSION.to_string())
    } else {
        options.grouping_priority.first().map(|c| c.by.clone())
    }
}

/// Provisional (#727): the ids of the real nodes of `source` (no lane box), when `options` draws lanes: a node with the id of a
/// lane group is toggled as the node, and one with the id of a lane box is refused (`lane_target`).
fn real_ids<'a>(source: &'a Graph, options: &LayoutOptions) -> BTreeSet<&'a str> {
    if !options
        .grouping_priority
        .iter()
        .any(|c| c.render == arqlet_model::GroupingRendering::Lanes)
    {
        return BTreeSet::new();
    }
    source
        .nodes
        .iter()
        .filter(|n| n.kind != arqlet_layout::communities::LANE_KIND)
        .map(|n| n.id.as_str())
        .collect()
}

/// Provisional (#727): what `id` names among the lanes of `options` (criteria `as: lanes`): `Ok(group)` for a group of the first
/// criterion that a toggle collapses (`id` is the group's box `membership:<dimension>/<group>`, or the group's id when no real
/// node (`real`) has that id), `Err` with the reason for a lane that is not collapsible (a dimension, a lane of another
/// criterion, a grid with phases, a node with the id of the lane's box), `None` for no lane.
pub(crate) fn lane_target(
    source: &Graph,
    options: &LayoutOptions,
    real: &BTreeSet<&str>,
    id: &str,
) -> Option<Result<String, String>> {
    let lanes: Vec<(usize, &arqlet_model::GroupingCriterion)> = options
        .grouping_priority
        .iter()
        .enumerate()
        .filter(|(_, c)| c.render == arqlet_model::GroupingRendering::Lanes)
        .collect();
    for (at, c) in lanes {
        let Some(d) = source.memberships.dimension(&c.by) else {
            continue;
        };
        let by_group = !real.contains(id);
        if d.id == id && by_group {
            return Some(Err(format!(
                "{id} is the dimension of a lane criterion (groupingPriority as: lanes): toggle one of its groups"
            )));
        }
        let Some(g) = d.groups.iter().find(|g| {
            arqlet_model::grouping::container_id(&d.id, &g.id) == id || (by_group && g.id == id)
        }) else {
            continue;
        };
        let second_lanes = options
            .grouping_priority
            .get(1)
            .is_some_and(|c| c.render == arqlet_model::GroupingRendering::Lanes);
        let boxed = arqlet_model::grouping::container_id(&d.id, &g.id);
        return Some(
            if at != 0 || c.by == arqlet_model::grouping::PARENT || second_lanes {
                Err(format!(
                "{id} is a lane of {} that is not collapsible: only the lanes of the first criterion, without phases (a second criterion as lanes), collapse (#727)",
                d.id
            ))
            } else if real.contains(boxed.as_str()) {
                Err(format!(
                "A node of the graph has the id {boxed} of the box of the lane {}: the lane cannot be collapsed (#727)",
                g.id
            ))
            } else if g.members.is_empty() {
                Err(format!("The lane {id} has no members"))
            } else {
                Ok(g.id.clone())
            },
        );
    }
    None
}

/// The groups of the first criterion whose lanes collapse (no phases), at `depth` in the dimension (`None`: every one): the lanes
/// `ContainerSet::All` and `Depth` take. A group collapses its own nodes only; a child group is a lane of its own.
fn collapsible_lanes(
    source: &Graph,
    options: &LayoutOptions,
    real: &BTreeSet<&str>,
    depth: Option<usize>,
) -> Vec<String> {
    let Some(first) = options.grouping_priority.first() else {
        return Vec::new();
    };
    let Some(d) = source.memberships.dimension(&first.by) else {
        return Vec::new();
    };
    let depth_of = |id: &str| {
        let mut depth = 0usize;
        let mut at = d
            .groups
            .iter()
            .find(|g| g.id == id)
            .and_then(|g| g.parent.as_deref());
        while let Some(p) = at {
            depth += 1;
            if depth > d.groups.len() {
                break;
            }
            at = d
                .groups
                .iter()
                .find(|g| g.id == p)
                .and_then(|g| g.parent.as_deref());
        }
        depth
    };
    d.groups
        .iter()
        .filter(|g| depth.is_none_or(|n| depth_of(&g.id) == n))
        .filter(|g| {
            let boxed = arqlet_model::grouping::container_id(&d.id, &g.id);
            lane_target(source, options, real, &boxed) == Some(Ok(g.id.clone()))
        })
        .map(|g| g.id.clone())
        .collect()
}

/// Sets lane `group` (of the first criterion) collapsed or expanded (`None`: the other way) in `options`. The box of the lane
/// and the collapsed ids follow from the options (`with_lane_boxes`). Whether it changed.
fn set_lane(options: &mut LayoutOptions, group: &str, collapse: Option<bool>) -> bool {
    let was = options.collapsed_lanes.iter().any(|l| l == group);
    let now = collapse.unwrap_or(!was);
    if now == was {
        return false;
    }
    if now {
        options.collapsed_lanes.push(group.to_string());
        options.collapsed_lanes.stable_sort();
    } else {
        options.collapsed_lanes.retain(|l| l != group);
    }
    true
}

/// Provisional (#727): the collapsed ids of a view whose lanes `options.collapsed_lanes` collapses: the box of each of those
/// lanes that `view` has (kind `lane`) is in the set, and an id of the box form `membership:...` that `view` does not have (a
/// lane that is none any more, a grouping priority that changed) is out of it.
fn with_lane_boxes(
    view: &Graph,
    options: &LayoutOptions,
    mut collapsed: BTreeSet<String>,
) -> BTreeSet<String> {
    let prefix = arqlet_model::grouping::CONTAINER_PREFIX;
    if options.collapsed_lanes.is_empty() && !collapsed.iter().any(|id| id.starts_with(prefix)) {
        return collapsed;
    }
    let present: BTreeMap<&str, &str> = view
        .nodes
        .iter()
        .filter(|n| n.id.starts_with(prefix))
        .map(|n| (n.id.as_str(), n.kind.as_str()))
        .collect();
    collapsed.retain(|id| !id.starts_with(prefix) || present.contains_key(id.as_str()));
    if let Some(by) = lane_dimension(options) {
        for lane in &options.collapsed_lanes {
            let boxed = arqlet_model::grouping::container_id(&by, lane);
            if present.get(boxed.as_str()) == Some(&arqlet_layout::communities::LANE_KIND) {
                collapsed.insert(boxed);
            }
        }
    }
    collapsed
}

/// Change only view state. Hidden nodes and original edge endpoints remain canonical.
pub fn toggle_container(
    snapshot: &Snapshot,
    expected: u64,
    layout: u64,
    id: &str,
) -> Result<Snapshot, String> {
    let (source, snapshot) = toggle_base(snapshot, expected, layout)?;
    let snapshot: &Snapshot = &snapshot;
    let source = source.as_ref();
    // Provisional (#1115): a lane of `swimlanes` (its id, or the id of its box) collapses into one aggregated box of its
    // stripe, and expands again. The lanes are containers of the snapshot's source graph only.
    if let Some(lanes) = snapshot
        .options
        .swimlanes
        .as_ref()
        .filter(|_| snapshot.options.swimlanes_on())
    {
        let raw = snapshot.source_graph.as_deref().unwrap_or(&snapshot.graph);
        let by = arqlet_model::grouping::SWIM_DIMENSION;
        let lane = arqlet_layout::communities::swimlane_ids(raw, lanes)
            .into_iter()
            .find(|l| l == id || arqlet_model::grouping::container_id(by, l) == id);
        if let Some(lane) = lane {
            let mut options = snapshot.options.clone();
            set_lane(&mut options, &lane, None);
            return relayout_collapsed(snapshot, &options, snapshot.collapsed_ids.clone(), &[]);
        }
    }
    // Provisional (#727): a lane collapses into one aggregated box of its band, and expands again.
    let real = real_ids(source, &snapshot.options);
    if let Some(lane) = lane_target(source, &snapshot.options, &real, id) {
        let group = lane?;
        let mut options = snapshot.options.clone();
        set_lane(&mut options, &group, None);
        return relayout_collapsed(snapshot, &options, snapshot.collapsed_ids.clone(), &[]);
    }
    if !snapshot.graph.nodes.iter().any(|n| n.id == id) {
        return Err("Container is not visible".into());
    }
    if !source
        .nodes
        .iter()
        .any(|n| n.parent_id.as_deref() == Some(id))
    {
        return Err("Not a container".into());
    }
    let mut collapsed: Vec<String> = snapshot.collapsed_ids.clone();
    let mut options = snapshot.options.clone();
    // The rest of a partly shown container: opening it shows every child of the container again.
    if let Some(container) = id.strip_prefix(arqlet_layout::communities::REST_PREFIX) {
        options.partial.remove(container);
        collapsed.retain(|c| c != id);
        return relayout_collapsed(snapshot, &options, collapsed, &[container.to_string()]);
    }
    // A container toggled as a whole is shown whole when it opens again.
    if options.partial.remove(id).is_some() {
        let rest = format!("{}{id}", arqlet_layout::communities::REST_PREFIX);
        collapsed.retain(|c| *c != rest);
    }
    let expanding = collapsed.iter().any(|c| c == id);
    if expanding {
        collapsed.retain(|c| c != id);
    } else {
        collapsed.push(id.to_string());
    }
    let opened = if expanding {
        vec![id.to_string()]
    } else {
        Vec::new()
    };
    relayout_collapsed(snapshot, &options, collapsed, &opened)
}

/// Provisional (#727): which containers a batch toggle names.
pub(crate) enum ContainerSet {
    /// Every container the view shows (open ones to collapse, closed ones to expand).
    All,
    /// The containers of the view at one depth (top level containers are at depth 0).
    Depth(usize),
    /// Provisional (#825): the containers at depth below `n` (levels 0 to n-1); expanding opens a closed one's hidden ones too.
    Above(usize),
    /// The containers named, in order; each must be shown by the view.
    Ids(Vec<String>),
}

/// Provisional (#727, ADR 0049 addendum A5): collapses (`collapse`) or expands the containers of `set` in one layout. A container
/// already in the state asked for is left as it is, and nothing to do answers the snapshot as it was. The view is the same as
/// after toggling the shown ones of the set one by one (the deepest first to collapse, the outermost first to expand), except for a
/// container shown in part (`LayoutOptions::partial`): the batch opens it whole, one toggle of its rest opens only the rest. Expanding
/// `All` opens every container, also those a closed one hides.
pub(crate) fn toggle_containers(
    snapshot: &Snapshot,
    expected: u64,
    layout: u64,
    set: &ContainerSet,
    collapse: bool,
) -> Result<Snapshot, String> {
    let (source, snapshot) = toggle_base(snapshot, expected, layout)?;
    let snapshot: &Snapshot = &snapshot;
    let source = source.as_ref();
    let parent: BTreeMap<&str, Option<&str>> = source
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let containers: BTreeSet<&str> = parent.values().flatten().copied().collect();
    let depth = |id: &str| {
        let mut depth = 0usize;
        let mut at = parent.get(id).copied().flatten();
        while let Some(p) = at {
            depth += 1;
            at = parent.get(p).copied().flatten();
        }
        depth
    };
    let shown: BTreeSet<&str> = snapshot.graph.nodes.iter().map(|n| n.id.as_str()).collect();
    // Provisional (#727): the lanes the set names (groups of the first criterion), in the order named.
    let real = real_ids(source, &snapshot.options);
    let mut lanes: Vec<String> = Vec::new();
    let mut chosen: Vec<&str> = match set {
        ContainerSet::Ids(ids) => {
            for id in ids {
                if let Some(lane) = lane_target(source, &snapshot.options, &real, id) {
                    lanes.push(lane?);
                    continue;
                }
                if !shown.contains(id.as_str()) {
                    return Err(format!("Container {id} is not visible"));
                }
                if !containers.contains(id.as_str()) {
                    return Err(format!("{id} is not a container"));
                }
            }
            ids.iter()
                .filter(|id| lane_target(source, &snapshot.options, &real, id).is_none())
                .map(String::as_str)
                .collect()
        }
        ContainerSet::All | ContainerSet::Depth(_) | ContainerSet::Above(_) => source
            .nodes
            .iter()
            .map(|n| n.id.as_str())
            .filter(|id| containers.contains(id) && shown.contains(id))
            .filter(|id| match set {
                ContainerSet::Depth(d) => depth(id) == *d,
                ContainerSet::Above(d) => depth(id) < *d,
                _ => true,
            })
            .collect(),
    };
    let mut seen = BTreeSet::new();
    chosen.retain(|id| seen.insert(*id));
    match set {
        ContainerSet::All => lanes = collapsible_lanes(source, &snapshot.options, &real, None),
        ContainerSet::Depth(d) => {
            lanes = collapsible_lanes(source, &snapshot.options, &real, Some(*d));
        }
        // The lanes above depth `d`, as the containers above it.
        ContainerSet::Above(d) => {
            for at in 0..*d {
                lanes.extend(collapsible_lanes(
                    source,
                    &snapshot.options,
                    &real,
                    Some(at),
                ));
            }
        }
        ContainerSet::Ids(_) => {}
    }
    let before: BTreeSet<String> = snapshot.collapsed_ids.iter().cloned().collect();
    let mut collapsed = before.clone();
    let mut options = snapshot.options.clone();
    let mut opened = Vec::new();
    for lane in &lanes {
        set_lane(&mut options, lane, Some(collapse));
    }
    if !collapse && matches!(set, ContainerSet::All) {
        let lane_boxes: BTreeSet<String> = snapshot
            .options
            .collapsed_lanes
            .iter()
            .filter_map(|l| {
                let by = lane_dimension(&snapshot.options)?;
                Some(arqlet_model::grouping::container_id(&by, l))
            })
            .collect();
        opened = collapsed
            .iter()
            .filter(|id| shown.contains(id.as_str()) && !lane_boxes.contains(*id))
            .cloned()
            .collect();
        collapsed.clear();
        options.partial.clear();
        options.collapsed_lanes.clear();
    } else if let (false, ContainerSet::Above(d)) = (collapse, set) {
        // Every closed container above depth `d` opens, those a closed one hides included (the outermost first, as one by one).
        let hidden: Vec<String> = collapsed
            .iter()
            .filter(|id| containers.contains(id.as_str()) && depth(id) < *d)
            .cloned()
            .collect();
        for id in hidden {
            options.partial.remove(&id);
            collapsed.remove(&format!("{}{id}", arqlet_layout::communities::REST_PREFIX));
            collapsed.remove(&id);
            if shown.contains(id.as_str()) {
                opened.push(id);
            }
        }
    } else {
        for id in chosen {
            // A container toggled as a whole is shown whole when it opens again (as `toggle_container`).
            if options.partial.remove(id).is_some() {
                collapsed.remove(&format!("{}{id}", arqlet_layout::communities::REST_PREFIX));
            }
            if collapse {
                collapsed.insert(id.to_string());
            } else if collapsed.remove(id) {
                opened.push(id.to_string());
            }
        }
    }
    if collapsed == before
        && options.partial == snapshot.options.partial
        && options.collapsed_lanes == snapshot.options.collapsed_lanes
    {
        return Ok(snapshot.clone());
    }
    relayout_collapsed(snapshot, &options, collapsed.into_iter().collect(), &opened)
}

/// Provisional (ADR 0037, #440): whether `localToggleAuto` makes this toggle try the local path: the option is on, `localToggle` is
/// not (that one always tries), the view lifts its edges and has at least `liftEdgesFrom` of them between non-siblings (the same
/// conditions the local path itself has), and the rule of `arqlet_model::detail::local_toggle_rule` accepts the new view `view`.
fn local_toggle_auto_attempts(canonical: &Graph, view: &Graph, options: &LayoutOptions) -> bool {
    if !options.local_toggle_auto
        || options.local_toggle
        || options.separate_containers
        || !options.lifts_edges()
        // The local path declines these anyway (`pins, bundles, buses, hubs or straight edges`): not worth the attempt, and
        // the routes of the estimate would not be the routes drawn (`hubRefs` take stubs out).
        || options.hub_refs.is_some()
        || options.bundling != arqlet_model::Bundling::None
        || !options.pins.is_empty()
        || !options.focus_places.is_empty()
        || options.fixed_blocks
    {
        return false;
    }
    let routes = view.edges.iter().filter(|e| e.target.is_some()).count() as u64;
    if !arqlet_model::detail::local_toggle_rule(visible_boxes(view) as u64, routes).attempt {
        return false;
    }
    let from = options
        .lift_edges_from
        .unwrap_or(arqlet_model::DEFAULT_LIFT_EDGES_FROM);
    liftable_edges_up_to(canonical, options, from) >= from
}

/// `kept` marked as validated (with its base): a projection of it succeeded, so the next views skip its validation.
fn validated_structure(kept: &std::sync::Arc<ViewStructure>) -> std::sync::Arc<ViewStructure> {
    if kept.validated {
        return kept.clone();
    }
    std::sync::Arc::new(ViewStructure {
        source: kept.source.clone(),
        key: kept.key.clone(),
        view: kept.view.clone(),
        validated: true,
        source_validated: kept.source_validated,
        index: kept.index.clone(),
        partial: kept.partial.clone(),
        base: kept.base.as_ref().map(validated_structure),
        cache: kept.cache.clone(),
    })
}

thread_local! {
    /// Provisional (#727): set while a `toggle` that asked for `start.carry` runs (`toggle_carry`), so that a layout that continues
    /// the earlier one without a note of its own says so. Never set for any other request: the default answers are unchanged.
    pub(crate) static CARRY_ASKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The view with `collapsed` as its collapsed containers, `opened` the ones that were expanded (`toggle`, `reveal`).
fn relayout_collapsed(
    snapshot: &Snapshot,
    options: &LayoutOptions,
    collapsed: Vec<String>,
    opened: &[String],
) -> Result<Snapshot, String> {
    // The view's own source graph: the result shares it, and its structure when the options keep it.
    let canonical = snapshot.source_graph.as_deref().unwrap_or(&snapshot.graph);
    let (structure, kept, validated) = structure_of(snapshot, options)?;
    let index = kept
        .as_ref()
        .filter(|_| validated)
        .map(|kept| kept.index.clone());
    let expanding = !opened.is_empty();
    let lane_change = options.collapsed_lanes != snapshot.options.collapsed_lanes;
    // With a node budget or communities, the edges a collapsed container aggregates are drawn once per pair, and the
    // collapsed containers keep sizes estimated from their content.
    let View {
        graph: source,
        collapsed,
        projected: graph,
        weights,
    } = project_view_on(structure, index.as_deref(), &collapsed, options, true)?;
    let options = view_options(&source, &collapsed, options, &weights);
    // Provisional (ADR 0037, #440): `localToggleAuto` decides here, from the new view, whether this toggle tries the local path:
    // then it runs as `localToggle` with `localToggleWiden`, and the snapshot gets the options it was asked with back.
    let asked = options;
    let options = if local_toggle_auto_attempts(canonical, &graph, &asked) {
        let mut with = asked.clone();
        with.local_toggle = true;
        with.local_toggle_widen = true;
        with
    } else {
        asked.clone()
    };
    // Provisional (#727): a lane that collapses or opens changes the tree under the layout (a box of the band comes or goes);
    // the local toggle continues a drawing of the same tree, so such a toggle lays the view out whole (`toggle` with
    // `start.carry` says so: `declined`).
    let options = if lane_change {
        let mut whole = options;
        whole.local_toggle = false;
        whole.local_toggle_auto = false;
        whole
    } else {
        options
    };
    // Expanding within a node budget is local (global layering plan, step 2 of the first view): the drawing continues the
    // earlier one; only the container and the areas around it are placed again (they start from their earlier order), the
    // other containers keep their boxes and plans, and the routes whose ends moved together are carried along.
    // Not for groups, communities or an initial collapse: there the local layout was slower and worse than laying out
    // the view again (at 50 000 nodes, opening 22 groups: 9.6 s and 484 routes handed to the completing router, against
    // 1.4 s and 19; it moved 220 of 291 boxes anyway), so their view is laid out from scratch and depends only on the
    // graph and the view, not on the order of the toggles (benchmarks/results/toggle-layout-20261112.md).
    // Provisional (`localToggle`, ADR 0037): also a collapse, and a view without a node budget, continues the drawing; a
    // layout that declines (pins, buses, an edge across containers, too many routes to repair) is made as before.
    let changed: Vec<String> = if options.local_toggle {
        let before: BTreeSet<&String> = snapshot.collapsed_ids.iter().collect();
        let after: BTreeSet<&String> = collapsed.iter().collect();
        before
            .symmetric_difference(&after)
            .map(|s| (*s).clone())
            .collect()
    } else {
        opened.to_vec()
    };
    // Provisional (ADR 0037): not in a view below the lifting threshold (`liftEdgesFrom` edges between nodes that are not
    // siblings): a full layout there takes a few milliseconds and keeps the bends, and a local one gains little.
    let continued = options.local_toggle
        && !changed.is_empty()
        && abstracts(&options)
        && liftable_edges_up_to(
            canonical,
            &options,
            options
                .lift_edges_from
                .unwrap_or(arqlet_model::DEFAULT_LIFT_EDGES_FROM),
        ) >= options
            .lift_edges_from
            .unwrap_or(arqlet_model::DEFAULT_LIFT_EDGES_FROM);
    let local = continued || (expanding && options.visible_node_budget > 0 && !lane_change);
    let attempt = |opened: &[String], options: &LayoutOptions| {
        let mut dirty: BTreeSet<String> = opened.iter().cloned().collect();
        for id in opened {
            let mut at = source
                .nodes
                .iter()
                .find(|n| &n.id == id)
                .and_then(|n| n.parent_id.clone());
            while let Some(p) = at {
                at = source
                    .nodes
                    .iter()
                    .find(|n| n.id == p)
                    .and_then(|n| n.parent_id.clone());
                dirty.insert(p);
            }
        }
        arqlet_layout::compute(&graph, Some(snapshot), &dirty, options)
    };
    // Provisional (ADR 0038, round 3): with `separateContainers`, `localToggle` and edges that are not lifted (`crossingEdges`
    // `individual`, `bundled` or `auto`), the view is laid out container by container and only the containers whose input
    // changed are laid out again (the opened or closed one, the containers above it, and those with an edge to it that is
    // not a bundle); the others are taken from the cache the earlier layout left in the snapshot. What the layout does not
    // support (it says why) is laid out as before.
    let separated = if options.local_toggle
        && options.separate_containers
        && !options.lifts_edges()
        && !changed.is_empty()
    {
        let previous = snapshot.separate_cache.as_deref();
        match layout_separate_cached(&graph, &options, import_threads(), previous) {
            Ok((mut laid, stats)) => {
                laid.layout_diagnostics.push(if previous.is_some() {
                    format!(
                        "Local toggle: separate containers, {} of {} containers laid out again, {} taken over, {} carried",
                        stats.laid_out,
                        stats.laid_out + stats.reused + stats.carried,
                        stats.reused,
                        stats.carried
                    )
                } else {
                    "Local toggle declined: no earlier layout of the containers (the snapshot was loaded or not made with localToggle); laid out whole".to_string()
                });
                Some(laid)
            }
            Err(_) => None,
        }
    } else {
        None
    };
    // Provisional (#828): a request that asked to keep the places (`toggle_carry`) and opens containers makes room where the
    // local toggle does not continue the drawing (a small view, edges that are not lifted): see `arqlet_layout::make_room`.
    let carry_room = CARRY_ASKED.with(std::cell::Cell::get) && expanding;
    let mut result = if let Some(laid) = separated {
        laid
    } else if continued {
        let mut with = options.clone();
        with.continue_toggle = true;
        match attempt(&changed, &with) {
            Err(e) if e.starts_with(arqlet_layout::LOCAL_TOGGLE_DECLINED) => {
                match carry_room
                    .then(|| arqlet_layout::make_room(&graph, snapshot, opened, &options))
                {
                    Some(Ok(room)) => room,
                    other => {
                        let mut full =
                            arqlet_layout::compute(&graph, None, &BTreeSet::new(), &options)?;
                        full.layout_diagnostics.push(match other {
                            Some(Err(why)) => format!("{e}; {why}"),
                            _ => e,
                        });
                        full
                    }
                }
            }
            other => {
                let mut kept = other?;
                kept.options.continue_toggle = false;
                kept
            }
        }
    } else if local {
        let mut laid = attempt(opened, &options)?;
        // Provisional (#727): a request that asked to keep the places (`toggle_carry`) is told that this layout continued the
        // earlier one (only the opened area and those above it were laid out again, under `visibleNodeBudget`).
        if CARRY_ASKED.with(std::cell::Cell::get) {
            laid.layout_diagnostics
                .push("Local toggle: incremental layout of the opened area".to_string());
        }
        laid
    } else {
        match carry_room.then(|| arqlet_layout::make_room(&graph, snapshot, opened, &options)) {
            Some(Ok(room)) => room,
            other => {
                let mut full = arqlet_layout::compute(&graph, None, &BTreeSet::new(), &options)?;
                if let Some(Err(why)) = other {
                    full.layout_diagnostics.push(why);
                }
                full
            }
        }
    };
    // The options of the request, not those the rule tried it with.
    result.options.local_toggle = asked.local_toggle;
    result.options.local_toggle_widen = asked.local_toggle_widen;
    result.graph.shrink_to_fit();
    result.graph.edges.trim();
    // The same source graph, shared: the view changed, not the graph.
    result.source_graph = Some(
        snapshot
            .source_graph
            .clone()
            .unwrap_or_else(|| std::sync::Arc::new(canonical.clone())),
    );
    // Projected once without error: the structured graph is valid, and the next views skip its validation.
    result.structure = kept.map(|kept| validated_structure(&kept));
    result.collapsed_ids = collapsed.into_iter().collect();
    result.revision = snapshot.revision;
    result.base_revision = Some(snapshot.revision);
    result.layout_version = snapshot
        .layout_version
        .checked_add(1)
        .ok_or("Layout version overflow")?;
    result.omitted_unresolved_edges = snapshot.omitted_unresolved_edges;
    result.inherit_bounds(snapshot);
    Ok(result)
}
/// Provisional (path cut-out, step 2): makes the nodes `ids` visible by expanding the collapsed containers that hold them
/// (in the view: communities and groups too); everything else stays as it is. With `partial`, a container opened this way
/// shows only the children on the way to those nodes, the others gathered in a collapsed rest (`LayoutOptions::partial`);
/// a node in a rest is moved out of it. Without, the containers open whole. Nodes that are visible already change nothing,
/// and the snapshot comes back as it was. A view request: stale revisions are refused.
pub fn reveal_nodes(
    snapshot: &Snapshot,
    expected: u64,
    layout: u64,
    ids: &[String],
    partial: bool,
) -> Result<Snapshot, String> {
    if snapshot.schema_version != 1 || snapshot.engine_version != arqlet_model::ENGINE_VERSION {
        return Err("Incompatible snapshot".into());
    }
    if snapshot.revision != expected || snapshot.layout_version != layout {
        return Err("Stale view request".into());
    }
    let canonical = snapshot.source_graph.as_deref().unwrap_or(&snapshot.graph);
    // The view without its rests: the way from each node up to the top.
    let mut options = snapshot.options.clone();
    let shown_in_part = std::mem::take(&mut options.partial);
    // The snapshot's own structure when it has one (its base, when shown in part): not structured again.
    let (base, _, _) = structure_of(snapshot, &options)?;
    let parent: BTreeMap<&str, Option<&str>> = base
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let mut collapsed: Vec<String> = snapshot.collapsed_ids.clone();
    let mut partly = shown_in_part.clone();
    let mut opened = BTreeSet::new();
    for id in ids {
        // A node of the view, or a bus given as data (`Graph.buses` with `taps` and no node of its own): its line is drawn
        // once the container it belongs to (`parent_id`) is open, so revealing it opens the containers above it.
        let (mut at, mut child_is_node) = match parent.get(id.as_str()) {
            Some(up) => (*up, true),
            None => match canonical
                .buses
                .iter()
                .find(|b| b.id == *id && !b.taps.is_empty())
            {
                Some(bus) => (
                    bus.parent_id.as_deref().filter(|p| parent.contains_key(p)),
                    false,
                ),
                None => return Err(format!("Unknown node: {id}")),
            },
        };
        let mut child = id.as_str();
        while let Some(p) = at {
            let closed = collapsed.iter().any(|c| c == p);
            if closed || partly.contains_key(p) {
                if partial {
                    let shown = partly.entry(p.to_string()).or_default();
                    // A bus is not a child node: its container opens in part, its line drawn with the taps at the rest.
                    if child_is_node && !shown.iter().any(|c| c == child) {
                        shown.push(child.to_string());
                    }
                } else {
                    partly.remove(p);
                }
                if closed {
                    opened.insert(p.to_string());
                }
            }
            child = p;
            child_is_node = true;
            at = parent.get(p).copied().flatten();
        }
    }
    if opened.is_empty() && partly == shown_in_part {
        return Ok(snapshot.clone());
    }
    collapsed.retain(|c| !opened.contains(c));
    // Every rest starts collapsed; the rests of containers no longer shown in part go.
    for container in partly.keys() {
        let rest = format!("{}{container}", arqlet_layout::communities::REST_PREFIX);
        if !collapsed.contains(&rest) {
            collapsed.push(rest);
        }
    }
    collapsed.retain(
        |c| match c.strip_prefix(arqlet_layout::communities::REST_PREFIX) {
            Some(container) => partly.contains_key(container),
            None => true,
        },
    );
    options.partial = partly;
    let mut opened: Vec<String> = opened.into_iter().collect();
    if opened.is_empty() {
        // Only what a rest holds changed: the partly shown containers are placed again.
        opened = options.partial.keys().cloned().collect();
    }
    relayout_collapsed(snapshot, &options, collapsed, &opened)
}

/// Provisional (paging): the next `count` children of a container shown in part (`LayoutOptions::partial`), in the order
/// of the graph, that its rest (`+N more`) still holds; revealed as `reveal` with `partial` does. A collapsed container
/// opens in part with its first page (#146). Unknown containers and containers shown whole are refused; a rest that is
/// empty after it goes.
pub fn reveal_more(
    snapshot: &Snapshot,
    expected: u64,
    layout: u64,
    container: &str,
    count: usize,
) -> Result<Snapshot, String> {
    let none = Vec::new();
    let shown = match snapshot.options.partial.get(container) {
        Some(shown) => shown,
        None if snapshot.collapsed_ids.iter().any(|c| c == container) => &none,
        None => {
            return Err(format!(
                "{container} is neither collapsed nor shown in part"
            ))
        }
    };
    let mut base_options = snapshot.options.clone();
    base_options.partial.clear();
    let (base, _, _) = structure_of(snapshot, &base_options)?;
    let next: Vec<String> = base
        .nodes
        .iter()
        .filter(|n| n.parent_id.as_deref() == Some(container) && !shown.contains(&n.id))
        .take(count.max(1))
        .map(|n| n.id.clone())
        .collect();
    if next.is_empty() {
        return Ok(snapshot.clone());
    }
    // The last page: the container is shown whole again, without its rest.
    let all = base
        .nodes
        .iter()
        .filter(|n| n.parent_id.as_deref() == Some(container))
        .count();
    let last = shown.len() + next.len() >= all;
    reveal_nodes(snapshot, expected, layout, &next, !last)
}

pub fn set_direction(
    snapshot: &Snapshot,
    expected: u64,
    layout: u64,
    container: Option<&str>,
    direction: Option<DirectionConstraint>,
) -> Result<Snapshot, String> {
    if snapshot.revision != expected || snapshot.layout_version != layout {
        return Err("Stale direction request".into());
    }
    if snapshot.schema_version != 1 || snapshot.engine_version != arqlet_model::ENGINE_VERSION {
        return Err("Incompatible snapshot".into());
    }
    let mut source = snapshot
        .source_graph
        .as_deref()
        .unwrap_or(&snapshot.graph)
        .clone();
    if let Some(id) = container {
        if !source
            .nodes
            .iter()
            .any(|n| n.parent_id.as_deref() == Some(id))
        {
            return Err("Not a container".into());
        }
        if let Some(value) = direction {
            source.container_directions.insert(id.into(), value);
        } else {
            source.container_directions.remove(id);
        }
    } else {
        source.default_direction = direction.ok_or("Root requires a direction")?;
    }
    recompute_source(snapshot, source, false)
}

/// Recomputes the view from an edited source graph: the revision stays, the layout version advances, and a custom change
/// leaves its preset.
fn recompute_source(
    snapshot: &Snapshot,
    source: Graph,
    retry_single_pass: bool,
) -> Result<Snapshot, String> {
    let communities = abstracts(&snapshot.options);
    let View {
        graph: view,
        collapsed,
        projected: graph,
        weights,
    } = project_view(
        &source,
        &snapshot.collapsed_ids,
        &snapshot.options,
        communities,
    )?;
    // A direction change is a custom change: the snapshot no longer matches its preset.
    let mut options = if communities {
        view_options(&view, &collapsed, &snapshot.options, &weights)
    } else {
        snapshot.options.clone()
    };
    options.config_id = None;
    // A strategy switch (#717) tries single pass again, as an import does: the options of a snapshot that fell back from it
    // (an organic root) would otherwise keep the legacy pipeline for the layered drawing.
    if retry_single_pass && options.single_pass_auto {
        options = single_pass_options(&options);
    }
    // Provisional (#843): an edit of the source (direction, strategy, routing) changes the layout: the focus set is placed afresh.
    focus::apply(&graph, Some(&source), None, &mut options)?;
    let mut result = arqlet_layout::compute(&graph, None, &BTreeSet::new(), &options)?;
    result.source_graph = Some(source.into());
    result.collapsed_ids = collapsed.into_iter().collect();
    result.revision = snapshot.revision;
    result.base_revision = Some(snapshot.revision);
    result.layout_version = snapshot
        .layout_version
        .checked_add(1)
        .ok_or("Version overflow")?;
    result.omitted_unresolved_edges = snapshot.omitted_unresolved_edges;
    result.inherit_bounds(snapshot);
    Ok(result)
}

/// Sets or inherits the layout strategy of the root or of a container. The request names the same way as direction: a
/// container without a value inherits again.
pub fn set_strategy(
    snapshot: &Snapshot,
    expected: u64,
    layout: u64,
    container: Option<&str>,
    strategy: Option<StrategyConstraint>,
) -> Result<Snapshot, String> {
    if snapshot.revision != expected || snapshot.layout_version != layout {
        return Err("Stale strategy request".into());
    }
    if snapshot.schema_version != 1 || snapshot.engine_version != arqlet_model::ENGINE_VERSION {
        return Err("Incompatible snapshot".into());
    }
    let mut source = snapshot
        .source_graph
        .as_deref()
        .unwrap_or(&snapshot.graph)
        .clone();
    if let Some(id) = container {
        if !source
            .nodes
            .iter()
            .any(|n| n.parent_id.as_deref() == Some(id))
        {
            return Err("Not a container".into());
        }
        match strategy {
            Some(value) => {
                source.container_strategies.insert(id.into(), value);
            }
            None => {
                source.container_strategies.remove(id);
            }
        }
    } else {
        source.default_strategy = strategy.ok_or("Root requires a strategy")?;
    }
    recompute_source(snapshot, source, true)
}

/// Sets or clears the routing constraint of a container, or of the root (`None` clears it: nothing is declared, and the
/// layout's fallback applies). A container entry that is cleared inherits again.
pub fn set_routing(
    snapshot: &Snapshot,
    expected: u64,
    layout: u64,
    container: Option<&str>,
    routing: Option<arqlet_model::RoutingConstraint>,
) -> Result<Snapshot, String> {
    if snapshot.revision != expected || snapshot.layout_version != layout {
        return Err("Stale routing request".into());
    }
    if snapshot.schema_version != 1 || snapshot.engine_version != arqlet_model::ENGINE_VERSION {
        return Err("Incompatible snapshot".into());
    }
    let mut source = snapshot
        .source_graph
        .as_deref()
        .unwrap_or(&snapshot.graph)
        .clone();
    match container {
        Some(id) => {
            if !source
                .nodes
                .iter()
                .any(|n| n.parent_id.as_deref() == Some(id))
            {
                return Err("Not a container".into());
            }
            match routing {
                Some(value) => {
                    source.container_routing.insert(id.into(), value);
                }
                None => {
                    source.container_routing.remove(id);
                }
            }
        }
        None => source.default_routing = routing,
    }
    recompute_source(snapshot, source, false)
}

/// Recomputes the view with new options. The graph revision stays; the layout version advances.
/// The authored fixed sizes (ADR 0010) that the children do not fit: a fixed axis below the extent the children need,
/// with the padding of the geometry rules. The conflict names the container and the size it would need, and the boxes
/// keep the authored size.
pub(crate) fn fixed_size_conflicts(
    graph: &Graph,
    boxes: &BTreeMap<String, Rect>,
    sizing: &BTreeMap<String, ContainerSizing>,
) -> Vec<GeometryIssue> {
    let padding = arqlet_scene::GeometryRules::default().padding;
    let mut issues = Vec::new();
    for (id, entry) in sizing {
        if !boxes.contains_key(id) {
            continue;
        }
        let children: Vec<&Rect> = graph
            .nodes
            .iter()
            .filter(|n| n.parent_id.as_deref() == Some(id.as_str()))
            .filter_map(|n| boxes.get(&n.id))
            .collect();
        if children.is_empty() {
            continue;
        }
        let right = children
            .iter()
            .map(|r| r.x + r.width)
            .fold(f64::MIN, f64::max)
            + padding;
        let bottom = children
            .iter()
            .map(|r| r.y + r.height)
            .fold(f64::MIN, f64::max)
            + padding;
        for (axis, fixed, need) in [
            ("width", entry.width, right),
            ("height", entry.height, bottom),
        ] {
            let Some(AxisSize::Fixed(value)) = fixed else {
                continue;
            };
            if need > value + 1e-6 {
                issues.push(GeometryIssue {
                    kind: "container-fixed-below-content".into(),
                    node_ids: vec![id.clone()],
                    message: format!(
                        "fixed {axis} {value} is below the required {}; the children do not fit",
                        need.ceil()
                    ),
                });
            }
        }
    }
    issues
}

/// A measured size within this many units of the size already in use is not a change (the same tolerance the page used
/// before the engine took it over). The measurement's revision is still recorded.
pub const MEASURE_TOLERANCE: f64 = 4.0;

fn recompute_with(snapshot: &Snapshot, options: &LayoutOptions) -> Result<Snapshot, String> {
    recompute_for(snapshot, options, false)
}

/// `recompute_with` for a drawing that is compared with another one (`arqlet_layout::compute_compared`).
fn recompute_compared(snapshot: &Snapshot, options: &LayoutOptions) -> Result<Snapshot, String> {
    recompute_for(snapshot, options, true)
}

fn recompute_for(
    snapshot: &Snapshot,
    options: &LayoutOptions,
    compared: bool,
) -> Result<Snapshot, String> {
    // The configId is a label, not a geometry input: it is compared like appearance.
    let mut geometry_options = options.clone();
    geometry_options.appearance = snapshot.options.appearance.clone();
    geometry_options.config_id = snapshot.options.config_id.clone();
    // The revision of a measurement says which report is newest; it does not change the layout. A change that carries
    // nothing else is recorded and does not advance the layout version, so work that waits for this layout stays valid.
    let mut only_revisions = options.clone();
    only_revisions.geometry_revisions = snapshot.options.geometry_revisions.clone();
    if only_revisions == snapshot.options {
        let mut result = snapshot.clone();
        result.options = options.clone();
        result.recomputed_containers.clear();
        return Ok(result);
    }
    geometry_options.geometry_revisions = snapshot.options.geometry_revisions.clone();
    if geometry_options == snapshot.options {
        let mut result = snapshot.clone();
        result.options = options.clone();
        // Provisional (#772): the declared ports without an edge follow the option, which is no geometry input.
        if options.appearance.declared_ports != snapshot.options.appearance.declared_ports {
            arqlet_layout::refresh_declared_ports(&mut result);
        }
        result.base_revision = Some(snapshot.revision);
        result.layout_version = snapshot
            .layout_version
            .checked_add(1)
            .ok_or("Layout version overflow")?;
        result.recomputed_containers.clear();
        return Ok(result);
    }
    let dirty = local_dirty(snapshot, options);
    if compared {
        recompute_layout_with(snapshot, options, dirty, arqlet_layout::compute_compared)
    } else {
        recompute_layout(snapshot, options, dirty)
    }
}

/// Whether an area of the graph is arranged organically: only there a continuation holds the unedited nodes in place.
fn uses_organic(graph: &Graph) -> bool {
    let organic = |c: &StrategyConstraint| c.default_choice() == LayoutStrategy::Organic;
    organic(&graph.default_strategy) || graph.container_strategies.values().any(organic)
}

/// The edited nodes and the containers above them: the set a continuation re-places, as `add_node` marks the parent chain.
fn dirty_with_ancestors(
    graph: &Graph,
    edited: impl IntoIterator<Item = String>,
) -> BTreeSet<String> {
    let parents: BTreeMap<&str, Option<&str>> = graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let mut dirty = BTreeSet::new();
    for id in edited {
        let mut current = Some(id.as_str().to_string());
        while let Some(node) = current {
            if !dirty.insert(node.clone()) {
                break;
            }
            current = parents
                .get(node.as_str())
                .copied()
                .flatten()
                .map(str::to_string);
        }
    }
    dirty
}

/// The nodes a change of options touches when it is local: pins and requested sizes, nothing else. Only these nodes and the
/// containers above them are placed again; every other area keeps its boxes. `None` for any other change, which re-places
/// every node.
fn local_dirty(snapshot: &Snapshot, options: &LayoutOptions) -> Option<BTreeSet<String>> {
    let source = snapshot.source_graph.as_deref().unwrap_or(&snapshot.graph);
    let mut rest = options.clone();
    rest.pins = snapshot.options.pins.clone();
    rest.order_hints = snapshot.options.order_hints.clone();
    rest.node_sizes = snapshot.options.node_sizes.clone();
    // The revision of a measurement says which report is newest; it is not a layout input.
    rest.geometry_revisions = snapshot.options.geometry_revisions.clone();
    rest.appearance = snapshot.options.appearance.clone();
    rest.config_id = snapshot.options.config_id.clone();
    rest.folded_compartments = snapshot.options.folded_compartments.clone();
    if rest != snapshot.options {
        return None;
    }
    let mut edited = BTreeSet::new();
    // Provisional (#1150): a node whose folded compartments changed is resized, like a node whose size was measured.
    for id in snapshot
        .options
        .folded_compartments
        .keys()
        .chain(options.folded_compartments.keys())
    {
        if snapshot.options.folded_compartments.get(id) != options.folded_compartments.get(id) {
            edited.insert(id.clone());
        }
    }
    for id in snapshot.options.pins.keys().chain(options.pins.keys()) {
        let before = snapshot.options.pins.get(id);
        let after = options.pins.get(id);
        if before.map(|p| (p.x, p.y)) != after.map(|p| (p.x, p.y)) {
            edited.insert(id.clone());
        }
    }
    for id in snapshot
        .options
        .order_hints
        .keys()
        .chain(options.order_hints.keys())
    {
        if snapshot.options.order_hints.get(id) != options.order_hints.get(id) {
            edited.insert(id.clone());
        }
    }
    for id in snapshot
        .options
        .node_sizes
        .keys()
        .chain(options.node_sizes.keys())
    {
        let before = snapshot.options.node_sizes.get(id);
        let after = options.node_sizes.get(id);
        if before.map(|z| (z.width, z.height)) != after.map(|z| (z.width, z.height)) {
            edited.insert(id.clone());
        }
    }
    if edited.is_empty() {
        return None;
    }
    Some(dirty_with_ancestors(source, edited))
}

/// Lays out the snapshot's source graph again with `options`, starting from the snapshot's positions (a warm start). With
/// `dirty` only those nodes (and the containers above them) are placed again; `None` places every node.
fn recompute_layout(
    snapshot: &Snapshot,
    options: &LayoutOptions,
    dirty: Option<BTreeSet<String>>,
) -> Result<Snapshot, String> {
    recompute_layout_with(snapshot, options, dirty, arqlet_layout::compute)
}

/// A layout function: `arqlet_layout::compute` or `compute_compared`.
type Compute =
    fn(&Graph, Option<&Snapshot>, &BTreeSet<String>, &LayoutOptions) -> Result<Snapshot, String>;

fn recompute_layout_with(
    snapshot: &Snapshot,
    options: &LayoutOptions,
    dirty: Option<BTreeSet<String>>,
    compute: Compute,
) -> Result<Snapshot, String> {
    let source = snapshot
        .source_graph
        .as_deref()
        .unwrap_or(&snapshot.graph)
        .clone();
    let communities = abstracts(options);
    let View {
        graph: view,
        collapsed,
        projected: graph,
        weights,
    } = project_view(&source, &snapshot.collapsed_ids, options, communities)?;
    let sized;
    let options = if communities {
        sized = view_options(&view, &collapsed, options, &weights);
        &sized
    } else {
        options
    };
    // Warm start: children begin where the previous layout put them. Every node is placed again, so that a changed size or
    // a changed container reaches the drawing; only the start positions are taken from the previous layout.
    let dirty = dirty.unwrap_or_else(|| graph.nodes.iter().map(|n| n.id.clone()).collect());
    let mut result = compute(&graph, Some(snapshot), &dirty, options)?;
    result.source_graph = Some(source.into());
    result.collapsed_ids = collapsed.into_iter().collect();
    result.revision = snapshot.revision;
    result.base_revision = Some(snapshot.revision);
    result.layout_version = snapshot
        .layout_version
        .checked_add(1)
        .ok_or("Layout version overflow")?;
    result.omitted_unresolved_edges = snapshot.omitted_unresolved_edges;
    // `snapshot` carries the whole graph as it was before an edit that changed the source graph (`followed_full`).
    result.source_bounded = snapshot.source_bounded;
    result.view_limit = snapshot.view_limit;
    result.full_graph = snapshot.full_graph.clone();
    Ok(result)
}

/// Sets the outline of a node (`rect`, `square` or `circle`) and recomputes. The other nodes keep their positions as a warm
/// start; the node's own geometry follows its new outline. A shape that is already set changes nothing.
pub fn set_shape(
    snapshot: &Snapshot,
    expected: u64,
    layout: u64,
    node: &str,
    shape: NodeShape,
) -> Result<Snapshot, String> {
    set_shape_with(snapshot, expected, layout, node, shape, None, None)
}

/// Provisional (#771): `set_shape` with the geometry a triangle (`apex`) or a polygon (`points`) needs. `apex` belongs to a
/// triangle and `points` to a polygon (anything else is refused); a polygon needs points, given now or held already.
/// Changing to another shape clears what the old shape kept. A triangle or polygon cannot hold children.
pub fn set_shape_with(
    snapshot: &Snapshot,
    expected: u64,
    layout: u64,
    node: &str,
    shape: NodeShape,
    apex: Option<arqlet_model::Apex>,
    points: Option<Vec<[f64; 2]>>,
) -> Result<Snapshot, String> {
    check_current(snapshot, expected, layout)?;
    if apex.is_some() && shape != NodeShape::Triangle {
        return Err("`apex` belongs to shape triangle".into());
    }
    if points.is_some() && shape != NodeShape::Polygon {
        return Err("`points` belong to shape polygon".into());
    }
    let mut source = snapshot
        .source_graph
        .as_deref()
        .unwrap_or(&snapshot.graph)
        .clone();
    let target = source
        .nodes
        .iter_mut()
        .find(|n| n.id == node)
        .ok_or_else(|| format!("Unknown node in shape change: {node}"))?;
    if target.shape == shape
        && apex.is_none_or(|a| a == target.apex)
        && points
            .as_ref()
            .is_none_or(|p| target.points.as_deref() == Some(p))
    {
        return Ok(snapshot.clone());
    }
    target.shape = shape;
    // Provisional (#771): the apex belongs to a triangle and the corners to a polygon; what the old shape kept is cleared, and
    // a polygon without corners is refused.
    target.apex = if shape == NodeShape::Triangle {
        apex.unwrap_or(target.apex)
    } else {
        Default::default()
    };
    target.points = if shape == NodeShape::Polygon {
        points.map(Box::new).or_else(|| target.points.take())
    } else {
        None
    };
    target.check_shape()?;
    if matches!(shape, NodeShape::Triangle | NodeShape::Polygon)
        && source
            .nodes
            .iter()
            .any(|n| n.parent_id.as_deref() == Some(node))
    {
        return Err(format!(
            "Node {node} holds children: shape triangle or polygon cannot hold children"
        ));
    }
    orientation::check(&source, &snapshot.options)?;
    let dirty = uses_organic(&source).then(|| dirty_with_ancestors(&source, [node.to_string()]));
    let mut changed = snapshot.clone();
    changed.source_graph = Some(source.into());
    changed.inherit_bounds(snapshot);
    recompute_layout(&changed, &snapshot.options, dirty)
}

fn check_current(snapshot: &Snapshot, expected: u64, layout: u64) -> Result<(), String> {
    if snapshot.schema_version != 1 || snapshot.engine_version != arqlet_model::ENGINE_VERSION {
        return Err("Incompatible snapshot".into());
    }
    if snapshot.revision != expected || snapshot.layout_version != layout {
        return Err("Stale options request".into());
    }
    Ok(())
}

/// Applies a partial options object. A `preset` key first sets the candidate scope; explicit keys
/// then override it. Unknown keys are rejected by the options schema.
/// Provisional (drag API): pins `node` at `position` (in its parent's frame), or at the place it has now when `position`
/// is `None`; `unpin` releases its pin instead. A pin is binding for the layout (`LayoutOptions::pins`); the view is laid
/// out again as `configure` does. Unknown or hidden nodes are refused.
pub fn pin_node(
    snapshot: &Snapshot,
    expected: u64,
    layout: u64,
    node: &str,
    position: Option<arqlet_model::Point>,
    unpin: bool,
) -> Result<Snapshot, String> {
    check_current(snapshot, expected, layout)?;
    let mut pins = snapshot.options.pins.clone();
    if unpin {
        if pins.remove(node).is_none() {
            return Ok(snapshot.clone());
        }
    } else {
        let at = match position {
            Some(p) => p,
            None => {
                let b = snapshot
                    .boxes
                    .get(node)
                    .ok_or_else(|| format!("Unknown or hidden node: {node}"))?;
                arqlet_model::Point { x: b.x, y: b.y }
            }
        };
        if !snapshot.boxes.contains_key(node) {
            return Err(format!("Unknown or hidden node: {node}"));
        }
        if pins.get(node) == Some(&at) {
            return Ok(snapshot.clone());
        }
        pins.insert(node.to_string(), at);
    }
    configure_snapshot(
        snapshot,
        expected,
        layout,
        &serde_json::json!({ "pins": pins }),
    )
}

pub fn configure_snapshot(
    snapshot: &Snapshot,
    expected: u64,
    layout: u64,
    patch: &serde_json::Value,
) -> Result<Snapshot, String> {
    check_current(snapshot, expected, layout)?;
    if patch.get("keepBoxes").is_some() {
        return labels_in_place(snapshot, patch);
    }
    let mut options = snapshot.options.clone();
    if let Some(value) = patch.get("configSet") {
        if patch.as_object().is_none_or(|p| p.len() != 1) {
            return Err("Apply configSet separately from option overrides".into());
        }
        let config: ConfigSet = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        config.apply(&mut options)?;
        // Applying the set that is already active changes nothing, so it does not advance the layout version.
        if options == snapshot.options {
            return Ok(snapshot.clone());
        }
        return recompute_with(snapshot, &options);
    }
    check_hidden_keys(patch)?;
    // Any option change outside a config set makes the options custom: the preset identity no longer holds.
    options.config_id = None;
    if let Some(name) = patch.get("preset").and_then(|p| p.as_str()) {
        let preset = LayoutOptions::preset(name).ok_or("Unknown preset")?;
        options.candidates = preset.candidates;
        options.routing_candidate = preset.routing_candidate;
    }
    let mut merged = serde_json::to_value(&options).map_err(|e| e.to_string())?;
    for (key, value) in patch.as_object().ok_or("Options must be an object")? {
        if key == "preset" {
            continue;
        }
        // Provisional (#843): `focusSet: null` (or `[]`) clears the set.
        if key == "focusSet" && value.is_null() {
            merged[key] = serde_json::json!([]);
            continue;
        }
        if key == "containerSizing" {
            // Per container (ADR 0010): an entry replaces that container's size, null removes it, and the others stay.
            let entries = value
                .as_object()
                .ok_or("containerSizing must be an object keyed by container ID")?;
            let mut sizing = merged
                .get("containerSizing")
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default();
            for (id, entry) in entries {
                if entry.is_null() {
                    sizing.remove(id);
                } else {
                    sizing.insert(id.clone(), entry.clone());
                }
            }
            merged["containerSizing"] = serde_json::Value::Object(sizing);
            continue;
        }
        merged[key] = value.clone();
    }
    let mut options: LayoutOptions = serde_json::from_value(merged).map_err(|e| e.to_string())?;
    if patch.get("singlePassAuto") == Some(&serde_json::Value::Bool(true)) {
        options = single_pass_options(&options);
    }
    options.normalize_container_sizing();
    options.validate_container_sizing()?;
    options.validate_grouping()?;
    options.normalize_communities();
    options.validate_communities()?;
    arqlet_model::grouping::validate(
        &options.grouping_priority,
        &snapshot
            .source_graph
            .as_deref()
            .unwrap_or(&snapshot.graph)
            .memberships,
    )?;
    options.normalize_lanes(
        &snapshot
            .source_graph
            .as_deref()
            .unwrap_or(&snapshot.graph)
            .memberships,
    );
    // Provisional (#843): the places of a focus set follow the set and every change of the layout options.
    if options.focus_set != snapshot.options.focus_set
        || (!options.focus_set.is_empty() && focus::layout_changed(&snapshot.options, &options))
    {
        focus::apply(
            &snapshot.graph,
            snapshot.source_graph.as_deref(),
            Some(snapshot),
            &mut options,
        )?;
    }
    focus::refuse_pins(&options)?;
    hidden_rows::check_snapshot_rows(snapshot, &options)?;
    if snapshot.compact_whole.is_none() && !snapshot.chunked_pending() {
        orientation::check(snapshot.whole_graph(), &options)?;
    }
    hidden_rows::check_view_ids(snapshot, "Pin", options.pins.keys())?;
    hidden_rows::check_view_ids(snapshot, "Order hint", options.order_hints.keys())?;
    hidden_rows::check_view_ids(snapshot, "Layer hint", options.layer_hints.keys())?;
    validate_pins(&snapshot.graph, &options.pins)?;
    validate_order_hints(&snapshot.graph, &options.order_hints)?;
    validate_layer_hints(&snapshot.graph, &options.layer_hints)?;
    let after = recompute_with(snapshot, &options)?;
    focus::check_held(&after)?;
    Ok(after)
}

/// Provisional (#1040): `configure` with `{keepBoxes: true, edgeLabels?, bundleLabels?}` switches the labels on (or off, or changes
/// them) for the drawing as it is. The labels are placed in the free space of the drawing, so every box, port and route keeps its
/// place and size (the layout version counts the change). A label that finds no place is not drawn: the scene's `labelsOmitted`
/// names it. Room for the labels is not made: a later layout of the view (any edit that lays it out again) reserves it and may
/// move boxes, as with `edgeLabels` in the options of the import. Refused, naming the cause: `keepBoxes` other than `true`, any
/// other key, labels that are not valid sizes, and a view that is not whole in memory.
fn labels_in_place(snapshot: &Snapshot, patch: &serde_json::Value) -> Result<Snapshot, String> {
    let object = patch.as_object().ok_or("Options must be an object")?;
    if object.get("keepBoxes") != Some(&serde_json::Value::Bool(true)) {
        return Err("keepBoxes must be true".into());
    }
    if let Some(key) = object.keys().find(|k| {
        !["keepBoxes", "edgeLabels", "bundleLabels", "edgeEndLabels"].contains(&k.as_str())
    }) {
        return Err(format!(
            "keepBoxes keeps the drawing as it is: it takes edgeLabels, bundleLabels and edgeEndLabels only, not {key:?}"
        ));
    }
    if snapshot.compact_whole.is_some() || snapshot.chunked_pending() {
        return Err("keepBoxes needs the whole view in memory".into());
    }
    let mut options = snapshot.options.clone();
    if let Some(value) = object.get("edgeLabels") {
        options.edge_labels =
            serde_json::from_value(value.clone()).map_err(|e| format!("edgeLabels: {e}"))?;
    }
    if let Some(value) = object.get("bundleLabels") {
        options.bundle_labels = value.as_bool().ok_or("bundleLabels must be a boolean")?;
    }
    if let Some(value) = object.get("edgeEndLabels") {
        options.edge_end_labels =
            serde_json::from_value(value.clone()).map_err(|e| format!("edgeEndLabels: {e}"))?;
    }
    for label in options.edge_labels.values().chain(
        options
            .edge_end_labels
            .values()
            .flat_map(|e| e.source.iter().chain(e.target.iter())),
    ) {
        if ![label.width, label.height]
            .iter()
            .all(|v| v.is_finite() && *v > 0. && *v <= 10000.)
        {
            return Err("Invalid label dimensions".into());
        }
    }
    options.config_id = None;
    if options == snapshot.options {
        return Ok(snapshot.clone());
    }
    let mut result = snapshot.clone();
    result.options = options;
    arqlet_layout::place_labels_in_place(&mut result);
    result.base_revision = Some(snapshot.revision);
    result.layout_version = snapshot
        .layout_version
        .checked_add(1)
        .ok_or("Layout version overflow")?;
    result.recomputed_containers.clear();
    Ok(result)
}

/// A drag of one node on a drawing that single pass made (`single_pass_auto`), or on one with backbone buses that fell
/// back from it (`arqlet_layout::retries_single_pass`): the pipeline that drew that one keeps a drop's order too (#205). Its steps move the node and route again only what the move touches (its edges, and the routes into its old or
/// new box), as a preview, so that the edges follow the node and the drawing stays as it was made
/// (`arqlet_layout::preview_move`). A release turns the drop into an order hint: the node stands after the sibling whose
/// place across the flow is before the drop's, in its rank, and the layout is made again. A finish without release pins
/// the node where it was dropped, which leaves single pass (unless `pinsInSinglePass` takes the pin). A cancel puts the
/// node back. `None` for every other gesture, which the pins handle.
fn move_on_single_pass(snapshot: &Snapshot, step: &MoveStep) -> Option<Result<Snapshot, String>> {
    let options = &snapshot.options;
    let active = snapshot.gesture.as_ref().filter(|g| g.active);
    let preview = |position: &Point, gesture: Gesture| -> Result<Snapshot, String> {
        if !snapshot.boxes.contains_key(&step.node) {
            return Err(format!("Unknown node: {}", step.node));
        }
        // The node at the pointer, and its edges routed again around the drawing as it is.
        let mut result = arqlet_layout::preview_move(snapshot, &step.node, position);
        result.base_revision = Some(snapshot.revision);
        result.layout_version = snapshot
            .layout_version
            .checked_add(1)
            .ok_or("Layout version overflow")?;
        result.gesture = Some(gesture);
        Ok(result)
    };
    match step.phase {
        MovePhase::Begin => {
            let takes = (options.single_pass && options.single_pass_auto)
                || arqlet_layout::retries_single_pass(snapshot);
            if !takes || !step.others.is_empty() || active.is_some() {
                return None;
            }
            Some((|| {
                if let Some(last) = snapshot
                    .gesture
                    .as_ref()
                    .filter(|g| g.id == step.gesture_id)
                {
                    if step.seq <= last.seq {
                        return Err(
                            "Stale move step: the gesture already applied a later step".into()
                        );
                    }
                }
                let position = step
                    .position
                    .as_ref()
                    .ok_or("A move begins with a position")?;
                let at = snapshot
                    .boxes
                    .get(&step.node)
                    .ok_or_else(|| format!("Unknown node: {}", step.node))?;
                preview(
                    position,
                    Gesture {
                        id: step.gesture_id.clone(),
                        seq: step.seq,
                        node: step.node.clone(),
                        active: true,
                        previous: options.pins.get(&step.node).cloned(),
                        previous_others: BTreeMap::new(),
                        ending: false,
                        origin: Some(Point { x: at.x, y: at.y }),
                    },
                )
            })())
        }
        MovePhase::Update | MovePhase::Finish | MovePhase::Cancel => {
            let open = active.filter(|g| g.id == step.gesture_id && g.node == step.node)?;
            let origin = open.origin.clone()?;
            Some((|| {
                if step.seq <= open.seq {
                    return Err("Stale move step: the gesture already applied a later step".into());
                }
                let mut next = open.clone();
                next.seq = step.seq;
                if let MovePhase::Update = step.phase {
                    let position = step.position.as_ref().ok_or("An update needs a position")?;
                    return preview(position, next);
                }
                next.active = false;
                next.origin = None;
                let dropped = snapshot
                    .boxes
                    .get(&step.node)
                    .cloned()
                    .ok_or("Unknown node")?;
                let dropped = step.position.clone().unwrap_or(Point {
                    x: dropped.x,
                    y: dropped.y,
                });
                // The layout continues the drawing from before the gesture.
                let mut from = snapshot.clone();
                if let Some(rect) = from.boxes.get_mut(&step.node) {
                    rect.x = origin.x;
                    rect.y = origin.y;
                }
                from.gesture = None;
                let mut options = snapshot.options.clone();
                match step.phase {
                    MovePhase::Cancel => {
                        let mut result = preview(&origin, next)?;
                        result.gesture.as_mut().expect("set by preview").active = false;
                        return Ok(result);
                    }
                    MovePhase::Finish if !step.release => {
                        options.pins.insert(step.node.clone(), dropped);
                    }
                    _ => {
                        // A released node loses its pin (`pinsInSinglePass` keeps a pinned view on single pass).
                        options.pins.remove(&step.node);
                        if let Some(hint) = drop_order(snapshot, &step.node, &dropped) {
                            options.order_hints.insert(step.node.clone(), hint);
                        }
                    }
                }
                focus::refuse_pins(&options)?;
                validate_pins(&snapshot.graph, &options.pins)?;
                let mut result = recompute_with(&from, &options)?;
                result.gesture = Some(next);
                Ok(result)
            })())
        }
    }
}

/// The order a drop chooses in the node's rank: after the last other node of the rank whose middle across the flow lies
/// before the middle of the dropped box, in the frame of its parent. `None` when the node is in no stored rank.
fn drop_order(snapshot: &Snapshot, node: &str, dropped: &Point) -> Option<arqlet_model::OrderHint> {
    let parent = snapshot
        .graph
        .nodes
        .iter()
        .find(|n| n.id == node)?
        .parent_id
        .clone()
        .unwrap_or_else(|| "<root>".into());
    let plan = snapshot.layered_plans.get(&parent)?;
    let rank = plan
        .ranks
        .iter()
        .find(|ids| ids.iter().any(|id| id == node))?;
    let size = snapshot.boxes.get(node)?;
    let middle = |x: f64, y: f64, width: f64, height: f64| {
        if plan.vertical {
            x + width / 2.
        } else {
            y + height / 2.
        }
    };
    let drop = middle(dropped.x, dropped.y, size.width, size.height);
    let after = rank
        .iter()
        .filter(|id| id.as_str() != node)
        .filter_map(|id| {
            snapshot
                .boxes
                .get(id)
                .map(|r| (id, middle(r.x, r.y, r.width, r.height)))
        })
        .filter(|(_, at)| *at < drop)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(id, _)| id.clone());
    Some(arqlet_model::OrderHint { after })
}

/// Applies one step of a move gesture and recomputes the layout with the pins it leaves. The recomputation is the full
/// one: an interactive preview is the host's job, and the engine's result is the binding geometry.
pub fn move_node(
    snapshot: &Snapshot,
    expected: u64,
    layout: u64,
    step: &MoveStep,
) -> Result<Snapshot, String> {
    check_current(snapshot, expected, layout)?;
    if let Some(result) = move_on_single_pass(snapshot, step) {
        return result;
    }
    let mut options = snapshot.options.clone();
    let current = snapshot.gesture.clone();
    let active = current.as_ref().filter(|g| g.active);
    let gesture = match step.phase {
        MovePhase::Begin => {
            if active.is_some() {
                return Err("Another move gesture is active; finish or cancel it first".into());
            }
            if let Some(last) = current.as_ref().filter(|g| g.id == step.gesture_id) {
                if step.seq <= last.seq {
                    return Err("Stale move step: the gesture already applied a later step".into());
                }
            }
            let position = step
                .position
                .clone()
                .ok_or("A move begins with a position")?;
            // A container moves like a leaf: its pin is in its parent's frame, and its children keep their positions in
            // its frame, so they move with it (ADR 0009, section 4).
            let previous = options.pins.get(&step.node).cloned();
            options.pins.insert(step.node.clone(), position);
            if step.others.contains_key(&step.node) {
                return Err("The moved nodes name the grabbed node twice".into());
            }
            let mut previous_others = BTreeMap::new();
            for (id, at) in &step.others {
                previous_others.insert(id.clone(), options.pins.get(id).cloned());
                options.pins.insert(id.clone(), at.clone());
            }
            Gesture {
                id: step.gesture_id.clone(),
                seq: step.seq,
                node: step.node.clone(),
                active: true,
                previous,
                previous_others,
                ending: false,
                origin: None,
            }
        }
        MovePhase::Update | MovePhase::Finish | MovePhase::Cancel => {
            let open = active
                .filter(|g| g.id == step.gesture_id && g.node == step.node)
                .ok_or("No active move gesture with this id for this node")?;
            if step.seq <= open.seq {
                return Err("Stale move step: the gesture already applied a later step".into());
            }
            let mut next = open.clone();
            next.seq = step.seq;
            // The moved set is the one the gesture began with; an update names the same nodes.
            let began: BTreeSet<&String> = open.previous_others.keys().collect();
            if matches!(step.phase, MovePhase::Update)
                && step.others.keys().collect::<BTreeSet<_>>() != began
            {
                return Err("An update must move the nodes the gesture began with".into());
            }
            match step.phase {
                MovePhase::Update => {
                    let position = step.position.clone().ok_or("An update needs a position")?;
                    options.pins.insert(step.node.clone(), position);
                    for (id, at) in &step.others {
                        options.pins.insert(id.clone(), at.clone());
                    }
                }
                MovePhase::Finish => {
                    if step.release {
                        options.pins.remove(&step.node);
                        for id in open.previous_others.keys() {
                            options.pins.remove(id);
                        }
                    }
                    next.active = false;
                }
                MovePhase::Cancel => {
                    match &open.previous {
                        Some(previous) => {
                            options.pins.insert(step.node.clone(), previous.clone());
                        }
                        None => {
                            options.pins.remove(&step.node);
                        }
                    }
                    for (id, previous) in &open.previous_others {
                        match previous {
                            Some(previous) => {
                                options.pins.insert(id.clone(), previous.clone());
                            }
                            None => {
                                options.pins.remove(id);
                            }
                        }
                    }
                    next.active = false;
                }
                MovePhase::Begin => unreachable!("begin is handled above"),
            }
            next
        }
    };
    focus::refuse_pins(&options)?;
    validate_pins(&snapshot.graph, &options.pins)?;
    // The layout reads an active gesture of the snapshot it continues as "this is a step of a drag" and repairs locally. The
    // steps between the begin and the end are such steps; the step that ends the gesture continues a snapshot marked as
    // ending (a moderate repair), and the begin one without the gesture (a complete repair).
    let ended;
    let from = match step.phase {
        MovePhase::Update => snapshot,
        // The step that ends the gesture continues from a snapshot marked as ending: a moderate repair.
        MovePhase::Finish | MovePhase::Cancel => {
            ended = Snapshot {
                gesture: snapshot
                    .gesture
                    .clone()
                    .map(|g| Gesture { ending: true, ..g }),
                ..snapshot.clone()
            };
            &ended
        }
        MovePhase::Begin => {
            ended = Snapshot {
                gesture: None,
                ..snapshot.clone()
            };
            &ended
        }
    };
    // The end of a gesture that changes no pin (no release) would be answered without a layout (`recompute_with` sees the
    // same options), and the conflicts the local repair of the last step left would stand. The end repairs them: the
    // dragged node and its ancestors are laid out again, which the moderate repair of an ending gesture follows.
    // A force-directed drag settles after the drop by its own steps instead.
    let unresolved = matches!(step.phase, MovePhase::Finish | MovePhase::Cancel)
        && !options.force_directed
        && !snapshot.geometry_issues.is_empty();
    let mut result = if unresolved && options == snapshot.options {
        recompute_layout(
            from,
            &options,
            Some(dirty_with_ancestors(&snapshot.graph, [step.node.clone()])),
        )?
    } else {
        recompute_with(from, &options)?
    };
    result.gesture = Some(gesture);
    Ok(result)
}

/// Pins name nodes of the graph, leaves or containers, and carry finite positions in the parent's frame. A pinned
/// container keeps its place; its children are still laid out inside it. An unknown node is refused explicitly.
/// An order hint names a node and a sibling under the same parent (`LayoutOptions::order_hints`).
pub fn validate_order_hints(
    graph: &Graph,
    hints: &BTreeMap<String, arqlet_model::OrderHint>,
) -> Result<(), String> {
    let parents: BTreeMap<&str, Option<&str>> = graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    for (id, hint) in hints {
        let parent = parents
            .get(id.as_str())
            .ok_or_else(|| format!("Order hint names an unknown node: {id}"))?;
        if let Some(after) = &hint.after {
            if after == id || parents.get(after.as_str()) != Some(parent) {
                return Err(format!(
                    "Order hint of {id} must name a sibling, not {after}"
                ));
            }
        }
    }
    Ok(())
}

/// A layer hint names a leaf of the graph (`LayoutOptions::layer_hints`); a container or an unknown node is refused.
pub fn validate_layer_hints(
    graph: &Graph,
    hints: &BTreeMap<String, arqlet_model::LayerHint>,
) -> Result<(), String> {
    if hints.is_empty() {
        return Ok(());
    }
    let parents: BTreeSet<&str> = graph
        .nodes
        .iter()
        .filter_map(|n| n.parent_id.as_deref())
        .collect();
    let ids: BTreeSet<&str> = graph.nodes.iter().map(|n| n.id.as_str()).collect();
    for id in hints.keys() {
        if !ids.contains(id.as_str()) {
            return Err(format!("Layer hint names an unknown node: {id}"));
        }
        if parents.contains(id.as_str()) {
            return Err(format!("Layer hint names a container: {id}"));
        }
    }
    Ok(())
}

pub fn validate_pins(graph: &Graph, pins: &BTreeMap<String, Point>) -> Result<(), String> {
    let ids: BTreeSet<&str> = if pins.is_empty() {
        BTreeSet::new()
    } else {
        graph.nodes.iter().map(|n| n.id.as_str()).collect()
    };
    for (id, point) in pins {
        if !ids.contains(id.as_str()) {
            return Err(format!("Pin names an unknown node: {id}"));
        }
        if !point.x.is_finite() || !point.y.is_finite() {
            return Err(format!("Pin position of {id} must be finite"));
        }
    }
    Ok(())
}

/// Merges the measured leaf sizes reported by the visualization and recomputes the layout.
pub fn measure_snapshot(
    snapshot: &Snapshot,
    expected: u64,
    layout: u64,
    sizes: BTreeMap<String, NodeSize>,
) -> Result<Snapshot, String> {
    check_current(snapshot, expected, layout)?;
    let known: BTreeSet<&str> = snapshot.graph.nodes.iter().map(|n| n.id.as_str()).collect();
    for (id, size) in &sizes {
        if !known.contains(id.as_str()) {
            return Err(format!("Unknown node in measurement: {id}"));
        }
        if ![size.width, size.height]
            .iter()
            .all(|v| v.is_finite() && *v > 0.)
        {
            return Err(format!("Invalid measurement for {id}"));
        }
    }
    let mut options = snapshot.options.clone();
    options.node_sizes.extend(sizes);
    recompute_with(snapshot, &options)
}

/// Provisional (#725): the text of nodes, `LayoutOptions::node_text`, set through `measure`. Each text is lines (`\n`) with the
/// width and height the host measured; the box of its node grows to hold it under the title, as for `options.nodeText`. A node the
/// graph lacks or a size that is not positive, finite and at most 10000 refuses the whole request.
pub fn measure_node_text(
    snapshot: &Snapshot,
    expected: u64,
    layout: u64,
    text: BTreeMap<String, arqlet_model::LabelSpec>,
) -> Result<Snapshot, String> {
    check_current(snapshot, expected, layout)?;
    let known: BTreeSet<&str> = snapshot.graph.nodes.iter().map(|n| n.id.as_str()).collect();
    for (id, spec) in &text {
        if !known.contains(id.as_str()) {
            return Err(format!("Unknown node in measurement: {id}"));
        }
        if ![spec.width, spec.height]
            .iter()
            .all(|v| v.is_finite() && *v > 0. && *v <= 10000.)
        {
            return Err(format!("Invalid measurement for {id}"));
        }
    }
    let mut options = snapshot.options.clone();
    options.node_text.extend(text);
    recompute_with(snapshot, &options)
}

/// Provisional (#1150): folds (`true`) or unfolds (`false`) compartments of nodes' rows, `LayoutOptions::folded_compartments`.
/// A node without rows or a compartment its rows lack refuses the whole request, as does a stale revision. A fold that
/// changes nothing keeps the drawing and still advances the layout version, as the other measurements that only restate
/// options do.
pub fn fold_compartments(
    snapshot: &Snapshot,
    expected: u64,
    layout: u64,
    folds: BTreeMap<String, BTreeMap<String, bool>>,
) -> Result<Snapshot, String> {
    check_current(snapshot, expected, layout)?;
    let mut options = snapshot.options.clone();
    for (node, names) in folds {
        for (name, fold) in names {
            let known = options.node_rows.get(&node).is_some_and(|rows| {
                rows.iter()
                    .any(|r| r.compartment.as_deref() == Some(name.as_str()))
            });
            if !known {
                return Err(format!("Unknown compartment {name} of node {node}"));
            }
            let folded = options.folded_compartments.entry(node.clone()).or_default();
            if fold {
                folded.insert(name);
            } else {
                folded.remove(&name);
            }
        }
    }
    options
        .folded_compartments
        .retain(|_, folded| !folded.is_empty());
    recompute_with(snapshot, &options)
}

/// Applies geometry observations from the consumer: for each element the realized outline and the revision of that
/// measurement. It is the typed form of `measure_snapshot` and updates the same state (`node_sizes`), plus the latest revision
/// per element. Nothing is applied when any measurement is refused:
/// - an unknown element, a non-finite or non-positive extent, or an outline of another kind than the node's shape (the shape
///   is a requirement; change it with `set_shape` first);
/// - a revision older than the one already applied for that element, which is a late measurement and is never applied silently.
///   The same revision again is accepted, so a retry is harmless.
pub fn measure_contours(
    snapshot: &Snapshot,
    expected: u64,
    layout: u64,
    measurements: BTreeMap<String, Measurement>,
) -> Result<Snapshot, String> {
    check_current(snapshot, expected, layout)?;
    let shapes: BTreeMap<&str, NodeShape> = snapshot
        .graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.shape))
        .collect();
    let mut refused = Vec::new();
    for (id, measurement) in &measurements {
        let Some(&shape) = shapes.get(id.as_str()) else {
            return Err(format!("Unknown node in measurement: {id}"));
        };
        if !measurement.contour.is_valid() {
            return Err(format!("Invalid measurement for {id}"));
        }
        if !measurement.contour.fits(shape) {
            return Err(format!(
                "The reported outline of {id} does not match its shape ({shape:?}); change the shape first"
            ));
        }
        if let Some(&current) = snapshot.options.geometry_revisions.get(id) {
            if measurement.geometry_revision < current {
                refused.push(format!(
                    "{id} (revision {}, current {current})",
                    measurement.geometry_revision
                ));
            }
        }
    }
    if !refused.is_empty() {
        return Err(format!("Stale measurement for {}", refused.join(", ")));
    }
    let mut options = snapshot.options.clone();
    for (id, measurement) in measurements {
        let size = measurement.contour.size();
        // The size in use: an earlier report, else the box the layout gave the node.
        let in_use = snapshot
            .options
            .node_sizes
            .get(&id)
            .map(|s| (s.width, s.height))
            .or_else(|| snapshot.boxes.get(&id).map(|b| (b.width, b.height)));
        let unchanged = in_use.is_some_and(|(w, h)| {
            (size.width - w).abs() <= MEASURE_TOLERANCE
                && (size.height - h).abs() <= MEASURE_TOLERANCE
        });
        if !unchanged {
            options.node_sizes.insert(id.clone(), size);
        }
        options
            .geometry_revisions
            .insert(id, measurement.geometry_revision);
    }
    recompute_with(snapshot, &options)
}

/// Compare bounded ordering/placement candidates using geometry and stability.
/// Graph revision stays unchanged while layout version advances.
pub fn refine_snapshot(
    snapshot: &Snapshot,
    expected: u64,
    layout_version: u64,
) -> Result<Snapshot, String> {
    refine_snapshot_with(snapshot, expected, layout_version, 1)
}

/// `threads` changes only wall-clock time. Candidates are evaluated concurrently, but the
/// selection runs in fixed candidate order, so the result is identical for every thread count.
pub fn refine_snapshot_with(
    snapshot: &Snapshot,
    expected: u64,
    layout_version: u64,
    threads: usize,
) -> Result<Snapshot, String> {
    refine_snapshot_until(snapshot, expected, layout_version, threads, None)
}

/// A supplied stop callback is checked before each candidate starts and inside the placement search. Candidates
/// that already started run to their next checkpoint, and completed candidates remain eligible. Parallel evaluation
/// is unchanged; only the stop signal is shared, so the selection is still fixed-order.
pub fn refine_snapshot_until(
    snapshot: &Snapshot,
    expected: u64,
    layout_version: u64,
    threads: usize,
    stop: Option<&(dyn Fn() -> bool + Sync)>,
) -> Result<Snapshot, String> {
    refine_snapshot_limited(snapshot, expected, layout_version, threads, stop, None)
}

/// Refinement with a deterministic work budget: `work` counts candidate jobs (orderings, routing, search, and the
/// global routing rounds) in their fixed order. The same budget cuts at the same job on every run and on every
/// target, unlike a time budget. `work_limited` in the report says whether the budget dropped any job.
/// Placement search has its own deterministic budget (`placementSearch`).
pub fn refine_snapshot_limited(
    snapshot: &Snapshot,
    expected: u64,
    layout_version: u64,
    threads: usize,
    stop: Option<&(dyn Fn() -> bool + Sync)>,
    work: Option<usize>,
) -> Result<Snapshot, String> {
    refinement_core(
        "",
        snapshot,
        expected,
        layout_version,
        threads,
        stop,
        work,
        &mut |_: &Publication| {},
    )
    .map(|(refined, _)| refined)
}

/// Refinement that also returns its `JobReport` (input identity, candidate IDs, aggregate and per-candidate
/// work counters). `job_id` is an opaque host value that is echoed back and never affects the result.
pub fn refine_snapshot_job(
    job_id: &str,
    snapshot: &Snapshot,
    expected: u64,
    layout_version: u64,
    threads: usize,
    stop: Option<&(dyn Fn() -> bool + Sync)>,
    work: Option<usize>,
) -> Result<(Snapshot, JobReport), String> {
    refine_snapshot_progressive(
        job_id,
        snapshot,
        expected,
        layout_version,
        threads,
        stop,
        work,
        &mut |_: &Publication| {},
    )
}

/// `refine_snapshot_job` that also publishes every accepted improvement over the input as soon as it is selected.
/// The result is the last publication, or the input. Publications never increase the conflict key, and a stop
/// signal ends the job after the candidate in progress; the host discards publications whose identity is stale.
#[allow(clippy::too_many_arguments)]
pub fn refine_snapshot_progressive(
    job_id: &str,
    snapshot: &Snapshot,
    expected: u64,
    layout_version: u64,
    threads: usize,
    stop: Option<&(dyn Fn() -> bool + Sync)>,
    work: Option<usize>,
    publish: &mut dyn FnMut(&Publication),
) -> Result<(Snapshot, JobReport), String> {
    let (mut refined, mut report) = refinement_core(
        job_id,
        snapshot,
        expected,
        layout_version,
        threads,
        stop,
        work,
        publish,
    )?;
    // Optimize-time crossing step: routes that cross each other are separated when the drawing allows it. It belongs to
    // the job (what the Optimize button delivers), not to the refinement core that the diagnostics compare against. A stop
    // signal skips it; drawings with straight edges keep their straight edges, so the step is skipped there.
    let cancelled = stop.is_some_and(|stop| stop());
    // `singlePass` constructs once: no later correction of the constructed routes.
    if snapshot.straight_edges.is_empty() && !cancelled && !snapshot.options.single_pass {
        let started = stage_timer_start();
        if let Some(mut better) = arqlet_layout::relieve_crossings(&refined)? {
            // The report describes the drawing that is delivered, so its `after` quality is taken again.
            let after =
                arqlet_layout::quality_with(&better, snapshot, &snapshot.options.objectives);
            if let Some(report) = better.optimization.as_mut() {
                report.after = after;
            }
            refined = better;
        }
        report.counters.relieve_nanos = stage_elapsed_nanos(started);
    }
    Ok((refined, report))
}

/// The refinement without the Optimize-time crossing step: the candidates and the selection, and the straight edges of the
/// input. The diagnostics (candidate logs, archives) and the layout tests compare against this.
#[allow(clippy::too_many_arguments)]
fn refinement_core(
    job_id: &str,
    snapshot: &Snapshot,
    expected: u64,
    layout_version: u64,
    threads: usize,
    stop: Option<&(dyn Fn() -> bool + Sync)>,
    work: Option<usize>,
    publish: &mut dyn FnMut(&Publication),
) -> Result<(Snapshot, JobReport), String> {
    let (refined, report, _, _) = refine_logged(
        job_id,
        snapshot,
        expected,
        layout_version,
        threads,
        stop,
        work,
        false,
        publish,
    )?;
    // A straight edge that the snapshot declares stays straight: the orthogonal routes of the refinement do not replace it.
    // The set comes from the input: the refinement's own result does not carry it.
    let mut refined = refined;
    if !snapshot.straight_edges.is_empty() {
        let straight: BTreeSet<String> = snapshot.straight_edges.iter().cloned().collect();
        arqlet_layout::apply_straight_edges(&mut refined, &straight)?;
    }
    Ok((refined, report))
}

/// Refinement with the candidate log: every complete candidate of the run, in reduction order. The result is the same
/// snapshot `refine_snapshot_progressive` returns for the same budget; the log is diagnostics only.
pub fn refine_snapshot_logged(
    snapshot: &Snapshot,
    expected: u64,
    layout_version: u64,
    threads: usize,
    work: Option<usize>,
) -> Result<(Snapshot, JobReport, Vec<CandidateRecord>), String> {
    refine_logged(
        "logged",
        snapshot,
        expected,
        layout_version,
        threads,
        None,
        work,
        true,
        &mut |_| {},
    )
    .map(|(refined, report, records, _)| (refined, report, records))
}

/// The progressive refinement. With `logging`, each candidate the reduction sees is also recorded; the recording only
/// reads values the selection already has, so it never changes the selected candidate.
fn refine_logged(
    job_id: &str,
    snapshot: &Snapshot,
    expected: u64,
    layout_version: u64,
    threads: usize,
    stop: Option<&(dyn Fn() -> bool + Sync)>,
    work: Option<usize>,
    logging: bool,
    publish: &mut dyn FnMut(&Publication),
) -> Result<(Snapshot, JobReport, Vec<CandidateRecord>, Vec<ArchiveEntry>), String> {
    let interrupted = std::sync::atomic::AtomicBool::new(false);
    let should_stop = || {
        if interrupted.load(std::sync::atomic::Ordering::Relaxed) {
            return true;
        }
        if stop.is_some_and(|f| f()) {
            interrupted.store(true, std::sync::atomic::Ordering::Relaxed);
            return true;
        }
        false
    };
    if snapshot.schema_version != 1 || snapshot.engine_version != arqlet_model::ENGINE_VERSION {
        return Err("Incompatible snapshot".into());
    }
    if snapshot.revision != expected || snapshot.layout_version != layout_version {
        return Err("Stale refinement request".into());
    }
    if snapshot.graph.nodes.len() > 1000 || snapshot.graph.edges.len() > 2000 {
        return Err("Prototype refinement size limit exceeded".into());
    }
    validate_requirements(snapshot)?;
    validate(&snapshot.graph)?;
    // The owner of a held membership group has no plan (ADR 0022 M3b); such a drawing is kept as it is below.
    if snapshot.options.abstract_routing && snapshot.held_groups.is_empty() {
        arqlet_layout::constructive::abstract_realization::completion::check_capability(snapshot)?;
    }
    if snapshot
        .graph
        .nodes
        .iter()
        .any(|n| !snapshot.boxes.contains_key(&n.id))
    {
        return Err("Incomplete snapshot geometry".into());
    }
    for r in snapshot.boxes.values() {
        if ![r.x, r.y, r.width, r.height].iter().all(|v| v.is_finite())
            || r.width <= 0.
            || r.height <= 0.
        {
            return Err("Invalid geometry".into());
        }
    }
    let current_issues = arqlet_scene::validate_geometry(
        &snapshot.graph,
        &snapshot.boxes,
        arqlet_scene::GeometryRules::default(),
    );
    let input_valid = current_issues.is_empty();
    let mut have_valid = input_valid;
    let before = arqlet_layout::quality_with(snapshot, snapshot, &snapshot.options.objectives);
    let mut best = before.clone();
    let mut candidate = snapshot.clone();
    candidate.geometry_issues = current_issues;
    candidate.recomputed_containers.clear();
    let mut strategy = "keep-existing".to_string();
    // A drawing that holds membership groups (ADR 0022 M3b) keeps them: a candidate is laid out without holding, and the
    // quality criteria would prefer it. Until candidates hold too, such a drawing is not refined.
    let work = if snapshot.held_groups.is_empty() {
        work
    } else {
        Some(0)
    };
    // Ordering strategies plus routing-only; each job depends only on the input snapshot.
    let (planned, excluded) = plan_first_stage(snapshot);
    let (jobs, mut work_limited) = allocate_first_stage(planned, work);
    let mut work_used = jobs.len();
    let planned: Vec<(CandidateId, Job)> = candidate_ids(&jobs).into_iter().zip(jobs).collect();
    let mut completed = Vec::new();
    let mut candidate_work = Vec::new();
    let mut routing_rounds = 0;
    let mut work_total = WorkCounters::default();
    let mut records: Vec<CandidateRecord> = Vec::new();
    // Candidates are chosen by the shared conflict key (the published result's measure), not by the engine's
    // quality: a candidate that cannot be measured is not eligible.
    // One measurement of the input gives its key and, when the input is kept, its near-node pairs.
    // `singlePass` plans no candidate and no global round, so nothing is compared with the key and the input is kept.
    let compared = !(snapshot.options.single_pass && planned.is_empty());
    let input_evaluation = if input_valid && compared {
        arqlet_layout::published_evaluation(snapshot).ok()
    } else {
        None
    };
    let input_hugs = input_evaluation.as_ref().map(|(_, m)| m.hug_pairs);
    let mut best_key = input_evaluation.map(|(key, _)| key);
    // The input's key is measured once; `best_key` always holds the key of `candidate`, so the gate reuses both.
    let input_key = best_key.clone();
    // Whether the incumbent's published drawing has no near-node pairs, when its evaluation measured it.
    let mut best_clear: Option<bool> = None;
    let input = InputIdentity::new(
        snapshot.revision,
        snapshot.layout_version,
        &snapshot.options,
    )?;
    let mut sequence = 0;
    // Publishes an accepted improvement over the input. It carries the same identity fields the final result gets.
    let mut archive = Archive::default();
    let mut emit = |option: &Snapshot,
                    name: &str,
                    key: Vec<i64>,
                    quality: &arqlet_model::Quality,
                    evaluated: usize,
                    archive: &[ArchiveEntry]| {
        sequence += 1;
        let mut published = option.clone();
        published.source_graph = snapshot.source_graph.clone();
        published.collapsed_ids = snapshot.collapsed_ids.clone();
        published.revision = snapshot.revision;
        published.base_revision = Some(snapshot.revision);
        published.layout_version = snapshot.layout_version.saturating_add(1);
        published.omitted_unresolved_edges = snapshot.omitted_unresolved_edges;
        published.inherit_bounds(snapshot);
        // The report of an earlier edit does not describe a refined result.
        published.edit_report = None;
        published.optimization = Some(OptimizationReport {
            before: before.clone(),
            after: quality.clone(),
            candidates_evaluated: evaluated,
            interrupted: false,
            work_limited: false,
            stop_reason: None,
            strategy: name.to_string(),
        });
        // The score of the published result: its shadow tiers, measured on the same drawing as its key.
        let shadow = arqlet_layout::shadow_evaluation(&published).ok();
        publish(&Publication {
            archive: archive.to_vec(),
            hard_violations: shadow.as_ref().map(|e| e.hard_violations),
            shadow_total: shadow.as_ref().map(|e| e.total),
            job_id: job_id.to_string(),
            sequence,
            strategy: name.to_string(),
            key,
            candidates_evaluated: evaluated,
            input: input.clone(),
            snapshot: published,
        });
    };
    // Candidates are evaluated in batches of `threads` (one at a time on a single thread). A batch runs concurrently,
    // and its results are reduced in configured order, so the selection is identical for every batch size. A candidate
    // that has not started when the stop signal is set is skipped; a running one stops at its own checkpoints.
    let mut started = 0;
    let mut count = 1;
    // On WASM the candidates of a batch run one after another, so a batch of more than one only delays the first result.
    let batch_size = if cfg!(target_arch = "wasm32") {
        1
    } else {
        threads.max(1)
    };
    'candidates: for batch in planned.chunks(batch_size) {
        if should_stop() {
            break;
        }
        let evaluated = parallel_map(batch, threads, |(id, job)| {
            if should_stop() {
                return None;
            }
            let mut work = WorkCounters::default();
            let result =
                evaluate_against_until(snapshot, snapshot, *job, None, &should_stop, &mut work);
            // A candidate that finished while the stop signal was set is discarded: it may be an interrupted search.
            let finished = (!should_stop()).then_some(result);
            Some((id.clone(), work, finished))
        });
        let measured = evaluated.iter().flatten().count();
        started += measured;
        count += measured;
        for (id, work, finished) in evaluated.into_iter().flatten() {
            // Once the stop signal fires, no further candidate is measured or selected.
            if should_stop() {
                break 'candidates;
            }
            work_total.add_work(&work);
            candidate_work.push(execution::CandidateWork {
                candidate: id.clone(),
                counters: work.clone(),
            });
            let Some(result) = finished else {
                continue;
            };
            completed.push(id.clone());
            let origin = Origin {
                input: &input,
                phase: "candidate",
                round: None,
                id: Some(id),
                parent: "input".into(),
            };
            let Some((name, option, q, key, clear)) = result? else {
                archive.skip();
                if logging {
                    log_candidate(&mut records, &origin, None, &work, None, None);
                }
                continue;
            };
            archive.observe(&name, &option, key.as_deref());
            let index = logging.then(|| {
                log_candidate(
                    &mut records,
                    &origin,
                    Some(&name),
                    &work,
                    Some(&option),
                    key.clone(),
                )
            });
            let Some(key) = key else {
                continue;
            };
            if !have_valid
                || best_key
                    .as_ref()
                    .is_none_or(|known| arqlet_layout::improves(&key, known))
            {
                have_valid = true;
                let improves_input = input_key
                    .as_ref()
                    .is_none_or(|known| arqlet_layout::improves(&key, known));
                best_key = Some(key.clone());
                best_clear = clear;
                best = q.clone();
                candidate = option;
                strategy = name.clone();
                mark(&mut records, index, |r| r.accepted = true);
                if improves_input {
                    emit(&candidate, &name, key, &best, count, &archive.metadata());
                    mark(&mut records, index, |r| r.published = true);
                }
            }
        }
    }
    // Archive refinement (opt-in): the archive entries after the incumbent each get one routing pass, in archive order.
    // The entries are chosen by their archive rank alone, not by whether they were published; the incumbent's geometry is
    // skipped. A pass that beats the incumbent wins under the shared key, like any round.
    if snapshot.options.archive_refinement > 0 && !should_stop() {
        let incumbent = geometry_fingerprint(&candidate);
        let mut runners: Vec<(String, Snapshot)> = archive
            .slots
            .iter()
            .filter(|(entry, _)| Some(&entry.geometry_fingerprint) != incumbent.as_ref())
            .take(snapshot.options.archive_refinement)
            .map(|(entry, option)| (entry.strategy.clone(), option.clone()))
            .collect();
        let allowed = work.map_or(usize::MAX, |limit| limit.saturating_sub(work_used));
        if runners.len() > allowed {
            runners.truncate(allowed);
            work_limited = true;
        }
        work_used += runners.len();
        count += runners.len();
        let results = parallel_map(&runners, threads, |(name, option)| {
            let mut work = WorkCounters::default();
            let (routed, search) = arqlet_layout::reroute_counted(option, true, &should_stop);
            work.absorb_search(&search);
            (name.clone(), work, routed)
        });
        // An interrupted pass is discarded whole, like an interrupted round.
        if !should_stop() {
            let mut winner: Option<(
                String,
                Snapshot,
                arqlet_model::Quality,
                Vec<i64>,
                Option<usize>,
            )> = None;
            for (name, work, routed) in results {
                work_total.add_work(&work);
                let origin = Origin {
                    input: &input,
                    phase: "archive",
                    round: None,
                    id: None,
                    parent: name.clone(),
                };
                let Ok(option) = routed else {
                    archive.skip();
                    continue;
                };
                let routed_name = format!("routed-{name}");
                let key = arqlet_layout::published_key(&option).ok();
                archive.observe(&routed_name, &option, key.as_deref());
                let index = logging.then(|| {
                    log_candidate(
                        &mut records,
                        &origin,
                        Some(&routed_name),
                        &work,
                        Some(&option),
                        key.clone(),
                    )
                });
                let Some(key) = key else {
                    continue;
                };
                let beats_best = best_key
                    .as_ref()
                    .is_none_or(|known| arqlet_layout::improves(&key, known));
                let beats_winner = winner
                    .as_ref()
                    .is_none_or(|(_, _, _, known, _)| arqlet_layout::improves(&key, known));
                if beats_best && beats_winner {
                    let q = arqlet_layout::quality_with(
                        &option,
                        snapshot,
                        &snapshot.options.objectives,
                    );
                    winner = Some((routed_name, option, q, key, index));
                }
            }
            if let Some((name, option, q, key, index)) = winner {
                let improves_input = input_key
                    .as_ref()
                    .is_none_or(|known| arqlet_layout::improves(&key, known));
                have_valid = true;
                best = q.clone();
                best_key = Some(key.clone());
                best_clear = None;
                candidate = option;
                strategy = name.clone();
                mark(&mut records, index, |r| r.accepted = true);
                if improves_input {
                    emit(&candidate, &name, key, &best, count, &archive.metadata());
                    mark(&mut records, index, |r| r.published = true);
                }
            }
        }
    }
    // `singlePass` excludes the routing jobs from the first stage; the global rounds rerun them, so they are skipped too.
    let global_rounds = if snapshot.options.single_pass {
        0
    } else {
        GLOBAL_ROUNDS
    };
    for _ in 0..global_rounds {
        if should_stop() {
            break;
        }
        let channel = snapshot.options.routing_engine == RoutingEngine::Channel;
        let round_jobs: Vec<Job> = [Job::Routing, Job::RoutingLast]
            .into_iter()
            .filter(|job| {
                let capabilities = job.capabilities();
                capabilities.global_rounds && (channel || !capabilities.channel_engine)
            })
            .collect();
        if work.is_some_and(|limit| work_used + round_jobs.len() > limit) {
            work_limited = true;
            break;
        }
        work_used += round_jobs.len();
        count += 1;
        routing_rounds += 1;
        let current = candidate.clone();
        // The incumbent's measurement, against the same reference as the round's results.
        let known_key = best_key.clone();
        let known = known_key.as_deref().map(|key| (&best, key, best_clear));
        let results = parallel_map(&round_jobs, threads, |&job| {
            let mut work = WorkCounters::default();
            let result =
                evaluate_against_until(&current, snapshot, job, known, &should_stop, &mut work);
            (work, result)
        });
        // An interrupted round is discarded whole; the last complete candidate stays the result.
        if should_stop() {
            break;
        }
        let mut round: Option<(
            String,
            Snapshot,
            arqlet_model::Quality,
            Vec<i64>,
            Option<bool>,
            Option<usize>,
        )> = None;
        for (work, result) in results {
            work_total.add_work(&work);
            let origin = Origin {
                input: &input,
                phase: "round",
                round: Some(routing_rounds),
                id: None,
                parent: strategy.clone(),
            };
            let Some((name, option, q, key, clear)) = result? else {
                archive.skip();
                if logging {
                    log_candidate(&mut records, &origin, None, &work, None, None);
                }
                continue;
            };
            archive.observe(&name, &option, key.as_deref());
            let index = logging.then(|| {
                log_candidate(
                    &mut records,
                    &origin,
                    Some(&name),
                    &work,
                    Some(&option),
                    key.clone(),
                )
            });
            let Some(key) = key else {
                continue;
            };
            let beats_best = best_key
                .as_ref()
                .is_none_or(|known| arqlet_layout::improves(&key, known));
            let beats_round = round
                .as_ref()
                .is_none_or(|(_, _, _, r, _, _)| arqlet_layout::improves(&key, r));
            if beats_best && beats_round {
                round = Some((name, option, q, key, clear, index));
            }
        }
        let Some((name, option, q, key, clear, index)) = round else {
            break;
        };
        let improves_input = input_key
            .as_ref()
            .is_none_or(|known| arqlet_layout::improves(&key, known));
        have_valid = true;
        best = q.clone();
        best_key = Some(key.clone());
        best_clear = clear;
        candidate = option;
        strategy = name.clone();
        mark(&mut records, index, |r| r.accepted = true);
        if improves_input {
            emit(&candidate, &name, key, &best, count, &archive.metadata());
            mark(&mut records, index, |r| r.published = true);
        }
    }
    // Published-result gate: the refined result replaces the input only if its shared conflict key is strictly
    // smaller in the configured objective order. An equal key keeps the input; so does a failed measurement.
    if input_valid {
        if let (Some(input_key), Some(output_key)) = (input_key, best_key.clone()) {
            if output_key >= input_key && strategy != "keep-existing" {
                candidate = snapshot.clone();
                best = before.clone();
                strategy = "keep-existing".into();
            }
        }
    }
    // The final result is the last accepted candidate, unless the gate kept the input.
    if strategy != "keep-existing" {
        let last = records.iter().rposition(|r| r.accepted);
        mark(&mut records, last, |r| r.selected = true);
    }
    if !have_valid {
        let diagnostic = format!(
            "No valid placement candidate; retained the existing geometry with {} reported geometry issue(s)",
            candidate.geometry_issues.len()
        );
        if !candidate.routing_issues.contains(&diagnostic) {
            candidate.routing_issues.push(diagnostic);
        }
    }
    // A required clearance that the result still violates is reported, never hidden: the refinement keeps the input when
    // no candidate qualifies, and the diagnostic says why the input did not meet the requirement.
    let known_hugs = if strategy == "keep-existing" {
        input_hugs
    } else {
        None
    };
    for issue in [
        unmet_clearance_issue(&candidate, known_hugs),
        extent_issue(&candidate),
    ]
    .into_iter()
    .flatten()
    {
        if !candidate.routing_issues.contains(&issue) {
            candidate.routing_issues.push(issue);
        }
    }
    candidate.edit_report = None;
    candidate.optimization = Some(OptimizationReport {
        before,
        after: best,
        candidates_evaluated: count,
        interrupted: should_stop(),
        work_limited,
        // A stop callback without a time budget is a cancellation; the time-budget path relabels it below.
        stop_reason: if should_stop() {
            Some(arqlet_model::StopReason::Cancelled)
        } else if work_limited {
            Some(arqlet_model::StopReason::WorkBudget)
        } else {
            None
        },
        strategy,
    });
    candidate.source_graph = snapshot.source_graph.clone();
    candidate.collapsed_ids = snapshot.collapsed_ids.clone();
    candidate.revision = snapshot.revision;
    candidate.layout_version = snapshot
        .layout_version
        .checked_add(1)
        .ok_or("Layout version overflow")?;
    candidate.base_revision = Some(snapshot.revision);
    candidate.omitted_unresolved_edges = snapshot.omitted_unresolved_edges;
    candidate.inherit_bounds(snapshot);
    let report = JobReport {
        job_id: job_id.to_string(),
        input: InputIdentity::new(
            snapshot.revision,
            snapshot.layout_version,
            &snapshot.options,
        )?,
        excluded: excluded.clone(),
        counters: WorkCounters {
            candidates_started: started,
            candidates_completed: completed.len(),
            routing_rounds,
            ..work_total
        },
        candidate_work,
        completed,
    };
    Ok((candidate, report, records, archive.metadata()))
}

/// Where a logged candidate came from.
struct Origin<'a> {
    input: &'a InputIdentity,
    phase: &'static str,
    round: Option<usize>,
    id: Option<CandidateId>,
    parent: String,
}

/// Appends one record and returns its index. `option` is `None` when the job produced no candidate; `key` is `None`
/// when the candidate could not be measured.
fn log_candidate(
    records: &mut Vec<CandidateRecord>,
    origin: &Origin,
    name: Option<&str>,
    work: &WorkCounters,
    option: Option<&Snapshot>,
    key: Option<Vec<i64>>,
) -> usize {
    let metrics = option.and_then(|s| arqlet_layout::published_metrics(s).ok());
    let required = option.is_some_and(|o| o.options.required_clearance.is_some());
    let shadow = metrics.as_ref().and_then(|m| {
        arqlet_scene::quality::evaluate_with(
            m,
            &arqlet_scene::quality::QualityModel::shadow_default(),
            required,
        )
        .ok()
    });
    let geometry_fingerprint = option.and_then(geometry_fingerprint);
    let duplicate_of = geometry_fingerprint.as_ref().and_then(|f| {
        records
            .iter()
            .position(|r| r.geometry_fingerprint.as_ref() == Some(f))
    });
    let outcome = match (option, &key) {
        (None, _) => CandidateOutcome::NoResult,
        (Some(_), None) => CandidateOutcome::Unmeasurable,
        (Some(_), Some(_)) => CandidateOutcome::Measured,
    };
    records.push(CandidateRecord {
        index: records.len(),
        input: origin.input.clone(),
        phase: origin.phase,
        round: origin.round,
        id: origin.id.clone(),
        strategy: name.map(String::from),
        parent: origin.parent.clone(),
        outcome,
        hard_violations: shadow.as_ref().map(|e| e.hard_violations),
        metrics,
        key,
        shadow_total: shadow.map(|e| e.total),
        work: work.clone(),
        geometry_fingerprint,
        duplicate_of,
        snapshot: option.cloned(),
        accepted: false,
        selected: false,
        published: false,
    });
    records.len() - 1
}

/// Sets a flag on the record at `index`, when there is one.
fn mark(
    records: &mut [CandidateRecord],
    index: Option<usize>,
    set: impl FnOnce(&mut CandidateRecord),
) {
    if let Some(record) = index.and_then(|i| records.get_mut(i)) {
        set(record);
    }
}

/// FNV-1a over the serialized boxes and routes: equal fingerprints mean identical drawn geometry.
fn geometry_fingerprint(snapshot: &Snapshot) -> Option<String> {
    let bytes = serde_json::to_vec(&(&snapshot.boxes, &snapshot.routes)).ok()?;
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    });
    Some(format!("{hash:016x}"))
}

/// Plans the first stage from the strategies' declared capabilities against the view's options and structure. Returns the
/// planned jobs, in the order they always ran, and the exclusions: each strategy that is not planned, with the reason.
/// Options state what is requested or allowed; the planner decides what applies to this view. Budget cuts are not
/// exclusions; they are reported by `work_limited`.
fn plan_first_stage(snapshot: &Snapshot) -> (Vec<Job>, Vec<Exclusion>) {
    let options = &snapshot.options;
    let channel = options.routing_engine == RoutingEngine::Channel;
    let has_containers = snapshot.graph.nodes.iter().any(|n| n.parent_id.is_some());
    let mut planned = Vec::new();
    let mut excluded = Vec::new();
    let mut exclude = |job: Job, reason: &str| {
        excluded.push(Exclusion {
            strategy: job.capabilities().name,
            reason: reason.to_string(),
        })
    };
    if options.single_pass {
        for job in [
            Job::Ordering(0),
            Job::Routing,
            Job::RoutingLast,
            Job::RoutingExtended,
            Job::Search,
            Job::FlatRegion,
            Job::OtherPortPlacement,
            Job::RowPortMiddle,
            Job::UnpackedComponents,
            Job::RoutedOrdering(0),
        ] {
            exclude(job, "singlePass constructs once");
        }
        return (planned, excluded);
    }
    planned.extend(options.candidates.iter().map(|m| Job::Ordering(*m)));
    if options.routing_candidate {
        planned.push(Job::Routing);
        if channel {
            planned.push(Job::RoutingLast);
        } else {
            exclude(Job::RoutingLast, "needs the channel routing engine");
        }
    } else {
        exclude(Job::Routing, "routingCandidate is off");
        exclude(Job::RoutingLast, "routingCandidate is off");
    }
    if !options.extended_conflict_selection {
        exclude(Job::RoutingExtended, "extendedConflictSelection is off");
    } else if !channel {
        exclude(Job::RoutingExtended, "needs the channel routing engine");
    } else {
        planned.push(Job::RoutingExtended);
    }
    if options.placement_search > 0 {
        planned.push(Job::Search);
    } else {
        exclude(Job::Search, "placementSearch is 0");
    }
    if !options.flat_region {
        exclude(Job::FlatRegion, "flatRegion is off");
    } else if has_containers {
        exclude(Job::FlatRegion, "needs a graph without containers");
    } else {
        planned.push(Job::FlatRegion);
    }
    // Optimized ports are a preference, not a rule: the symmetric layout of the same boxes is also a candidate, and
    // the shared key decides. The default (symmetric) has no alternative, so its outputs do not change.
    if options.port_placement == PortPlacement::Optimized {
        planned.push(Job::OtherPortPlacement);
    } else {
        exclude(Job::OtherPortPlacement, "portPlacement is not optimized");
    }
    // Row ports ordered by their peers are a preference: the middle of each row is the alternative (ADR 0011).
    let has_row_ports = snapshot.graph.ports.iter().any(|p| p.row.is_some());
    if !has_row_ports {
        exclude(Job::RowPortMiddle, "no port is bound to a row");
    } else if options.row_port_order == arqlet_model::RowPortOrder::Peer {
        planned.push(Job::RowPortMiddle);
    } else {
        exclude(Job::RowPortMiddle, "rowPortOrder is middle");
    }
    // Component packing is a preference too: the unpacked layout is the alternative, and only a container with more than
    // one component has anything to unpack.
    let multi_component = arqlet_layout::structure::analyse_graph(&snapshot.graph)
        .iter()
        .any(|p| p.structure.components.len() > 1);
    if !options.component_packing {
        exclude(Job::UnpackedComponents, "componentPacking is off");
    } else if !multi_component {
        exclude(
            Job::UnpackedComponents,
            "no container has more than one component",
        );
    } else {
        planned.push(Job::UnpackedComponents);
    }
    // Opt-in: each ordering candidate also competes in its routed form.
    if options.routed_candidates {
        planned.extend(options.candidates.iter().map(|m| Job::RoutedOrdering(*m)));
    } else {
        exclude(Job::RoutedOrdering(0), "routedCandidates is off");
    }
    (planned, excluded)
}

/// The first-stage allocation under a job budget (`work`, counted in jobs). When the budget cuts the plan, the jobs that
/// most often gave the best candidate run first (`budget_rank`); the rest are dropped. The flag says whether the budget
/// cut anything. Without a cut the planned order is kept, so reduction order and ties are the same as an unbudgeted run.
fn allocate_first_stage(mut jobs: Vec<Job>, limit: Option<usize>) -> (Vec<Job>, bool) {
    match limit {
        Some(limit) if jobs.len() > limit => {
            jobs.stable_sort_by_key(|job| budget_rank(*job));
            jobs.truncate(limit);
            (jobs, true)
        }
        _ => (jobs, false),
    }
}

/// How early a job runs under a budget; lower runs first, ties keep the planned order. The ranks are how often each job
/// gave the best first-stage candidate on the tune views (`benchmarks/allocation_simulation.py`): routing 0.6, orderings 2
/// and 4 0.2, ordering 3 0.1, ordering 1 0.0. Judged on the judge views, they reach the best candidate with a budget of 2
/// on 6 of 10 views (planned order 4) and of 3 on 9 of 10 (planned order 5). Provisional: ten views each.
fn budget_rank(job: Job) -> usize {
    match job {
        Job::Routing => 0,
        Job::Ordering(2) | Job::Ordering(4) => 1,
        Job::Ordering(3) => 2,
        Job::Ordering(1) => 3,
        _ => 4,
    }
}

/// Rejects requirement values the geometry cannot take. A non-finite or non-positive clearance or extent is invalid. A
/// clearance whose inflation would overflow the coordinates is refused. Large but representable values are respected as
/// given: no requirement is capped automatically.
fn validate_requirements(snapshot: &Snapshot) -> Result<(), String> {
    if let Some(clearance) = snapshot.options.required_clearance {
        if !(clearance.is_finite() && clearance > 0.) {
            return Err("Required clearance must be a positive number".into());
        }
        let largest = snapshot
            .boxes
            .values()
            .flat_map(|r| [r.x, r.y, r.x + r.width, r.y + r.height])
            .fold(0., |m: f64, v| m.max(v.abs()));
        // Obstacles are inflated by the clearance and routes lie a track further out. Distances between them are squared,
        // so the inflated magnitude must stay finite when squared as well.
        let inflated = largest + 4. * clearance + 4. * snapshot.options.track_spacing;
        if !(inflated * inflated).is_finite() {
            return Err(
                "Required clearance is too large for the coordinates of this layout".into(),
            );
        }
    }
    if let Some(extent) = snapshot.options.max_extent {
        if !(extent.is_finite() && extent > 0.) {
            return Err("Maximum extent must be a positive number".into());
        }
    }
    Ok(())
}

/// The diagnostic for a drawing whose larger extent exceeds the requested limit. The refinement does not search for
/// extent, so this reports the result as it is; it does not prove that no layout within the limit exists.
fn extent_issue(snapshot: &Snapshot) -> Option<String> {
    let limit = snapshot.options.max_extent?;
    let x0 = snapshot
        .boxes
        .values()
        .map(|r| r.x)
        .fold(f64::INFINITY, f64::min);
    let y0 = snapshot
        .boxes
        .values()
        .map(|r| r.y)
        .fold(f64::INFINITY, f64::min);
    let x1 = snapshot
        .boxes
        .values()
        .map(|r| r.x + r.width)
        .fold(f64::NEG_INFINITY, f64::max);
    let y1 = snapshot
        .boxes
        .values()
        .map(|r| r.y + r.height)
        .fold(f64::NEG_INFINITY, f64::max);
    let extent = (x1 - x0).max(y1 - y0);
    (extent > limit).then(|| {
        format!("extent limit {limit} exceeded: the drawing spans {extent:.0} units; this does not prove that no layout within the limit exists")
    })
}

/// The diagnostic for a required clearance that the snapshot's drawn routes still violate, or `None` when it is met or
/// not required. A refinement that finds no qualifying candidate keeps its input, so this reports the violation.
/// `known_hugs` is the near-node count of an earlier measurement of the same drawing, if any.
fn unmet_clearance_issue(snapshot: &Snapshot, known_hugs: Option<usize>) -> Option<String> {
    let clearance = snapshot.options.required_clearance?;
    let hugs = known_hugs.unwrap_or_else(|| {
        arqlet_layout::published_metrics(snapshot).map_or(usize::MAX, |m| m.hug_pairs)
    });
    (hugs > 0)
        .then(|| format!("required clearance {clearance} not met: {hugs} near-node pairs remain"))
}

/// The bounded archive of a refinement: the indices of the best `capacity` measured candidates, best first. Candidates
/// are ordered by conflict key, then by log index, so ties resolve the same way for every thread count. A geometry that
/// repeats an earlier candidate is skipped, and the archive never holds more than `capacity` entries.
pub fn archive_indices(records: &[CandidateRecord], capacity: usize) -> Vec<usize> {
    let mut measured: Vec<&CandidateRecord> = records
        .iter()
        .filter(|r| r.outcome == CandidateOutcome::Measured && r.duplicate_of.is_none())
        .collect();
    measured.stable_sort_by(|a, b| a.key.cmp(&b.key).then(a.index.cmp(&b.index)));
    measured
        .into_iter()
        .take(capacity)
        .map(|r| r.index)
        .collect()
}

/// Candidate IDs for planned jobs, in configured order. The occurrence counts earlier identical entries.
fn candidate_ids(jobs: &[Job]) -> Vec<CandidateId> {
    jobs.iter()
        .enumerate()
        .map(|(index, job)| {
            let (strategy, parameter) = job.strategy();
            let occurrence = jobs[..index]
                .iter()
                .filter(|other| other.strategy() == (strategy, parameter))
                .count();
            CandidateId {
                strategy,
                parameter,
                occurrence,
            }
        })
        .collect()
}

static IMPORT_THREADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
static IMPORT_SIMPLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Round 4 steps switched off for a measurement: bit 0 `insideBorders`, bit 1 `absorbJogs`.
static IMPORT_ROUND4_OFF: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static IMPORT_HYBRID_LEAST: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(usize::MAX);
static IMPORT_HYBRID_PER_CHILD: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(usize::MAX);
/// 0: the layout decides, 1: the proxy plan per level, 2: the global order.
static IMPORT_PLAN: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
// Per thread, not per process: the integration tests run in one binary, in parallel, and a layout on another thread must not
// replace the statistics a test is about to read. A layout stores them on the thread that called it.
thread_local! {
    static SEPARATE_STATS: std::cell::RefCell<Option<arqlet_layout::separate::Stats>> =
        const { std::cell::RefCell::new(None) };
}

/// Provisional (ADR 0038, spike): the number of threads an import with `separateContainers` lays out the containers of a
/// level with (1 by default; capped at `MAX_THREADS`). The answer does not depend on it. A process-wide setting because the
/// import request carries no thread count yet.
#[doc(hidden)]
pub fn set_import_threads(threads: usize) {
    IMPORT_THREADS.store(
        threads.clamp(1, MAX_THREADS),
        std::sync::atomic::Ordering::Relaxed,
    );
}

/// Provisional (ADR 0038, spike): lay the containers out without the layout pipeline (`arqlet_layout::separate::Variant`).
#[doc(hidden)]
pub fn set_import_simple(simple: bool) {
    IMPORT_SIMPLE.store(simple, std::sync::atomic::Ordering::Relaxed);
}

/// Provisional (ADR 0038, round 3, spike): the plan of the ports' order (`arqlet_layout::separate::Variant::global_plan`):
/// `None` lets the layout decide, `Some(false)` the proxy plan per level, `Some(true)` the global order.
#[doc(hidden)]
pub fn set_import_plan(global: Option<bool>) {
    let value = match global {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    };
    IMPORT_PLAN.store(value, std::sync::atomic::Ordering::Relaxed);
}

/// Provisional (ADR 0038, round 4, spike): switch the steps of round 4 off for a measurement
/// (`arqlet_layout::separate::Variant::plain_borders`, `keep_jogs`).
#[doc(hidden)]
pub fn set_import_round4_off(plain_borders: bool, keep_jogs: bool, plain_order: bool) {
    IMPORT_ROUND4_OFF.store(
        u8::from(plain_borders) | (u8::from(keep_jogs) << 1) | (u8::from(plain_order) << 2),
        std::sync::atomic::Ordering::Relaxed,
    );
}

/// Provisional (ADR 0038, spike): the hybrid threshold (`arqlet_layout::separate::Variant::hybrid`); `None` turns it off.
#[doc(hidden)]
pub fn set_import_hybrid(hybrid: Option<(usize, usize)>) {
    let (least, per_child) = hybrid.unwrap_or((usize::MAX, usize::MAX));
    IMPORT_HYBRID_LEAST.store(least, std::sync::atomic::Ordering::Relaxed);
    IMPORT_HYBRID_PER_CHILD.store(per_child, std::sync::atomic::Ordering::Relaxed);
}

fn import_threads() -> usize {
    IMPORT_THREADS.load(std::sync::atomic::Ordering::Relaxed)
}

/// Provisional (ADR 0038, spike): the times of the last layout with `separateContainers` called on this thread, for drivers.
#[doc(hidden)]
pub fn take_separate_stats() -> Option<arqlet_layout::separate::Stats> {
    SEPARATE_STATS.with(|last| last.borrow_mut().take())
}

/// Provisional (ADR 0038, round 3, for drivers): the view an import with `limit` and `options` would lay out (selection,
/// projection), without laying it out.
pub fn import_view_graph(
    graph: Graph,
    limit: usize,
    options: &LayoutOptions,
) -> Result<Graph, String> {
    Ok(match prepare_import(graph, limit, options)? {
        PreparedImport::Projected { projected, .. } => projected,
        PreparedImport::Plain { graph, .. } => graph,
    })
}

/// Provisional (ADR 0038, spike): the layout of `graph` with every container on its own
/// (`arqlet_layout::separate`), the containers of a level on `threads` threads (`parallel_map`, serial on `wasm32`). `Err`
/// says why the option does not apply; the caller lays out as a whole.
pub fn layout_separate(
    graph: &Graph,
    options: &LayoutOptions,
    threads: usize,
) -> Result<Snapshot, String> {
    layout_separate_cached(graph, options, threads, None).map(|(snapshot, _)| snapshot)
}

/// Provisional (ADR 0038, round 3): `layout_separate` that continues an earlier layout (`previous`, the
/// `Snapshot::separate_cache` of it): a container whose input did not change is taken over, not laid out again. The drawing is
/// the one `layout_separate` makes. Also the statistics of the layout (containers laid out, taken over).
pub fn layout_separate_cached(
    graph: &Graph,
    options: &LayoutOptions,
    threads: usize,
    previous: Option<&arqlet_model::SeparateCache>,
) -> Result<(Snapshot, arqlet_layout::separate::Stats), String> {
    let variant = {
        let least = IMPORT_HYBRID_LEAST.load(std::sync::atomic::Ordering::Relaxed);
        let per_child = IMPORT_HYBRID_PER_CHILD.load(std::sync::atomic::Ordering::Relaxed);
        arqlet_layout::separate::Variant {
            simple: IMPORT_SIMPLE.load(std::sync::atomic::Ordering::Relaxed),
            plain_borders: IMPORT_ROUND4_OFF.load(std::sync::atomic::Ordering::Relaxed) & 1 != 0,
            keep_jogs: IMPORT_ROUND4_OFF.load(std::sync::atomic::Ordering::Relaxed) & 2 != 0,
            plain_order: IMPORT_ROUND4_OFF.load(std::sync::atomic::Ordering::Relaxed) & 4 != 0,
            hybrid: (least != usize::MAX).then_some((least, per_child)),
            global_plan: match IMPORT_PLAN.load(std::sync::atomic::Ordering::Relaxed) {
                1 => Some(false),
                2 => Some(true),
                _ => None,
            },
        }
    };
    let (snapshot, stats) = arqlet_layout::separate::compute_with_cache(
        graph,
        options,
        &|items, f| parallel_map(items, threads, |c| f(c)),
        variant,
        previous,
    )?;
    SEPARATE_STATS.with(|last| *last.borrow_mut() = Some(stats.clone()));
    Ok((snapshot, stats))
}

/// `layout_separate` in a given version of the layout of a container (`arqlet_layout::separate::Variant`).
pub fn layout_separate_variant(
    graph: &Graph,
    options: &LayoutOptions,
    threads: usize,
    variant: arqlet_layout::separate::Variant,
) -> Result<Snapshot, String> {
    let (snapshot, stats) = arqlet_layout::separate::compute_with_variant(
        graph,
        options,
        &|items, f| parallel_map(items, threads, |c| f(c)),
        variant,
    )?;
    SEPARATE_STATS.with(|last| *last.borrow_mut() = Some(stats));
    Ok(snapshot)
}

/// Maps `items` in order. Native builds split the work across scoped threads; WASM runs serially.
fn parallel_map<T, R, F>(items: &[T], threads: usize, f: F) -> Vec<R>
where
    T: Sync,
    R: Send,
    F: Fn(&T) -> R + Sync,
{
    #[cfg(not(target_arch = "wasm32"))]
    {
        if threads > 1 && items.len() > 1 {
            let next = std::sync::atomic::AtomicUsize::new(0);
            let (sender, receiver) = std::sync::mpsc::channel();
            return std::thread::scope(|scope| {
                for _ in 0..threads.min(items.len()) {
                    let sender = sender.clone();
                    let next = &next;
                    let f = &f;
                    scope.spawn(move || loop {
                        let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        if index >= items.len() {
                            break;
                        }
                        sender
                            .send((index, f(&items[index])))
                            .expect("candidate result receiver stays alive");
                    });
                }
                drop(sender);
                let mut results: Vec<Option<R>> =
                    std::iter::repeat_with(|| None).take(items.len()).collect();
                for (index, result) in receiver {
                    results[index] = Some(result);
                }
                results
                    .into_iter()
                    .map(|result| result.expect("every candidate index is dispatched once"))
                    .collect()
            });
        }
    }
    let _ = threads;
    items.iter().map(f).collect()
}

/// One refinement job: an ordering strategy (by mode number) or the routing-only candidate.
#[derive(Clone, Copy)]
enum Job {
    /// The flat-region candidate (A4b experiment): only when `flatRegion` is set.
    FlatRegion,
    Ordering(usize),
    Routing,
    /// The same boxes with the other port placement (see `with_other_port_placement`).
    OtherPortPlacement,
    /// The same boxes with the row ports of a notation at the middle of their rows (ADR 0011): the alternative to the
    /// ordering by the peers, which the shared key compares.
    RowPortMiddle,
    /// The same view with component packing off: the alternative when `componentPacking` is set; the key decides.
    UnpackedComponents,
    /// An ordering candidate re-routed before the key compares it (opt-in, `routedCandidates`).
    RoutedOrdering(usize),
    /// Routing-only with the last congestion round (channel views): the baseline next to `Routing`.
    RoutingLast,
    /// Routing with the extended conflict selection (experimental, P1): only when `extendedConflictSelection` is set.
    RoutingExtended,
    Search,
}

impl Job {
    /// The declared capabilities of this strategy. The first-stage gates in `refine_logged` and the round job list
    /// implement these declarations; `capabilities_match_the_planned_jobs` checks them.
    fn capabilities(self) -> StrategyCapabilities {
        let (name, first_stage, global_rounds, channel_engine, option) = match self {
            Job::Ordering(_) => ("ordering", true, false, false, None),
            Job::RoutedOrdering(_) => (
                "routed-ordering",
                true,
                false,
                false,
                Some("routedCandidates"),
            ),
            Job::Routing => ("routing", true, true, false, Some("routingCandidate")),
            Job::RoutingLast => ("routing-last", true, true, true, Some("routingCandidate")),
            Job::RoutingExtended => (
                "routing-extended",
                true,
                false,
                true,
                Some("extendedConflictSelection"),
            ),
            Job::Search => ("search", true, false, false, Some("placementSearch")),
            Job::FlatRegion => ("flat-region", true, false, false, Some("flatRegion")),
            Job::OtherPortPlacement => (
                "other-port-placement",
                true,
                false,
                false,
                Some("portPlacement"),
            ),
            Job::RowPortMiddle => ("row-port-middle", true, false, false, Some("rowPortOrder")),
            Job::UnpackedComponents => (
                "unpacked-components",
                true,
                false,
                false,
                Some("componentPacking"),
            ),
        };
        StrategyCapabilities {
            name,
            first_stage,
            global_rounds,
            channel_engine,
            option,
            graph: if matches!(self, Job::FlatRegion) {
                "flat"
            } else {
                "any"
            },
            port_override: matches!(self, Job::FlatRegion).then_some("angular"),
        }
    }

    /// Fixed strategy name and stable parameter; the basis of `CandidateId`.
    fn strategy(self) -> (&'static str, usize) {
        match self {
            Job::Ordering(mode) => ("ordering", mode),
            Job::RoutedOrdering(mode) => ("routed-ordering", mode),
            Job::Routing => ("routing", 0),
            Job::RoutingLast => ("routing-last", 0),
            Job::RoutingExtended => ("routing-extended", 0),
            Job::Search => ("search", 0),
            Job::FlatRegion => ("flat-region", 0),
            Job::OtherPortPlacement => ("other-port-placement", 0),
            Job::RowPortMiddle => ("row-port-middle", 0),
            Job::UnpackedComponents => ("unpacked-components", 0),
        }
    }
}

/// Runs `job` on `input` and scores the result against `reference` (movement is measured from it).
/// Returns `None` when the candidate violates geometry rules; such candidates are never accepted. `work` accumulates
/// the search work of this job (A* expansions for routing jobs, placement trials for the placement search).
/// An evaluated candidate: its strategy name, the snapshot, its quality, its published conflict key, and whether its
/// published drawing has no near-node pairs (`None` when it was not measured).
type Evaluated = (
    String,
    Snapshot,
    arqlet_model::Quality,
    Option<Vec<i64>>,
    Option<bool>,
);

/// The measurement of a job's input, when it is known: its quality against the same reference, its published key, and
/// whether it has no near-node pairs. A job whose result is the input itself takes them over instead of measuring again.
type KnownInput<'a> = Option<(&'a arqlet_model::Quality, &'a [i64], Option<bool>)>;

fn evaluate_against_until(
    input: &Snapshot,
    reference: &Snapshot,
    job: Job,
    known: KnownInput<'_>,
    stop: &(dyn Fn() -> bool + Sync),
    work: &mut WorkCounters,
) -> Result<Option<Evaluated>, String> {
    let started = stage_timer_start();
    let result = evaluate_job(input, reference, job, known, stop, work);
    work.job_nanos = work.job_nanos.saturating_add(stage_elapsed_nanos(started));
    result
}

fn evaluate_job(
    input: &Snapshot,
    reference: &Snapshot,
    job: Job,
    known: KnownInput<'_>,
    stop: &(dyn Fn() -> bool + Sync),
    work: &mut WorkCounters,
) -> Result<Option<Evaluated>, String> {
    let snapshot = input;
    let (name, mut option) = match job {
        Job::Ordering(mode) => {
            let name = arqlet_layout::CANDIDATES
                .iter()
                .find(|(m, _)| *m == mode)
                .map_or("unknown", |(_, name)| name);
            let (candidate, search) = arqlet_layout::candidate_from(
                &snapshot.graph,
                mode,
                &snapshot.options,
                stop,
                &snapshot.layered_plans,
            )?;
            work.absorb_search(&search);
            let Some(candidate) = candidate else {
                return Ok(None);
            };
            (name.to_string(), candidate)
        }
        Job::RoutedOrdering(mode) => {
            // The ordering candidate, then a routing pass on it: its layout competes with its own routing.
            let name = arqlet_layout::CANDIDATES
                .iter()
                .find(|(m, _)| *m == mode)
                .map_or("unknown", |(_, name)| name);
            let (candidate, search) = arqlet_layout::candidate_from(
                &snapshot.graph,
                mode,
                &snapshot.options,
                stop,
                &snapshot.layered_plans,
            )?;
            work.absorb_search(&search);
            let Some(candidate) = candidate else {
                return Ok(None);
            };
            let (routed, search) = arqlet_layout::reroute_counted(&candidate, true, stop);
            work.absorb_search(&search);
            let Ok(routed) = routed else {
                return Ok(None);
            };
            (format!("routed-{name}"), routed)
        }
        Job::FlatRegion => {
            let mut search = arqlet_layout::SearchCounters::default();
            let flat = arqlet_layout::flat_candidate_until(snapshot, stop, &mut search)?;
            work.absorb_search(&search);
            match flat {
                Some(candidate) => ("flat-region".to_string(), candidate),
                None => return Ok(None),
            }
        }
        // An interrupted routing search yields no candidate, but the work it did before the stop is still counted.
        Job::Routing => {
            let (routed, search) = arqlet_layout::reroute_counted(snapshot, true, stop);
            work.absorb_search(&search);
            let Ok(routed) = routed else {
                return Ok(None);
            };
            ("routing-only".to_string(), routed)
        }
        Job::RoutingExtended => {
            let (routed, search) = arqlet_layout::reroute_extended_counted(snapshot, stop);
            work.absorb_search(&search);
            let Ok(routed) = routed else {
                return Ok(None);
            };
            ("routing-extended".to_string(), routed)
        }
        Job::RoutingLast => {
            let (routed, search) = arqlet_layout::reroute_counted(snapshot, false, stop);
            work.absorb_search(&search);
            let Ok(routed) = routed else {
                return Ok(None);
            };
            ("routing-last-round".to_string(), routed)
        }
        Job::RowPortMiddle => {
            // The same pipeline with the row ports at the middle of their rows, then refined as the view is refined.
            let mut middle = snapshot.options.clone();
            middle.row_port_order = arqlet_model::RowPortOrder::Middle;
            let computed = recompute_compared(snapshot, &middle)?;
            let refined = refine_snapshot_limited(
                &computed,
                computed.revision,
                computed.layout_version,
                1,
                Some(stop),
                None,
            )?;
            ("row-port-middle".to_string(), refined)
        }
        Job::OtherPortPlacement => {
            // The full symmetric pipeline for this view: recompute from the source graph with symmetric ports, then refine
            // it exactly as a symmetric view is refined. A symmetric view has no alternative, so this does not recurse.
            let mut symmetric = snapshot.options.clone();
            symmetric.port_placement = PortPlacement::Symmetric;
            let computed = recompute_compared(snapshot, &symmetric)?;
            // The nested refinement checks the same stop signal; an interrupted one is discarded by the caller.
            let refined = refine_snapshot_limited(
                &computed,
                computed.revision,
                computed.layout_version,
                1,
                Some(stop),
                None,
            )?;
            ("symmetric-ports".to_string(), refined)
        }
        Job::UnpackedComponents => {
            // The same view with component packing off, recomputed from the source graph and refined as usual.
            let mut unpacked = snapshot.options.clone();
            unpacked.component_packing = false;
            let computed = recompute_compared(snapshot, &unpacked)?;
            let refined = refine_snapshot_limited(
                &computed,
                computed.revision,
                computed.layout_version,
                1,
                Some(stop),
                None,
            )?;
            ("unpacked-components".to_string(), refined)
        }
        Job::Search => {
            let mut search = arqlet_layout::SearchCounters::default();
            let placement_started = stage_timer_start();
            let result = arqlet_layout::search_placement_counted(
                snapshot,
                snapshot.options.placement_search,
                stop,
                &mut search,
            );
            work.placement_nanos = work
                .placement_nanos
                .saturating_add(stage_elapsed_nanos(placement_started));
            let (searched, trials) = result?;
            work.placement_trials += trials;
            work.absorb_search(&search);
            ("placement-search".to_string(), searched)
        }
    };
    let scoring_started = stage_timer_start();
    let scored = (|| {
        option.geometry_issues = arqlet_scene::validate_geometry(
            &option.graph,
            &option.boxes,
            arqlet_scene::GeometryRules::default(),
        );
        // Authored fixed sizes below their content are reported and kept (ADR 0010); only other issues make a candidate
        // ineligible.
        option.geometry_issues.extend(fixed_size_conflicts(
            &option.graph,
            &option.boxes,
            &option.options.container_sizing,
        ));
        if is_ineligible_geometry(
            &option.geometry_issues,
            &option.graph,
            &option.options.container_sizing,
        ) {
            return Ok(None);
        }
        if option.options.abstract_routing
            && matches!(job, Job::Ordering(_) | Job::RoutedOrdering(_))
            && arqlet_layout::constructive::abstract_realization::completion::has_strict_track_conflicts(&option)
        {
            return Ok(None);
        }
        // A result that is its input, byte for byte, has the input's measurement. With a required clearance it is eligible
        // when the input keeps the clearance, and otherwise not: it repairs none of the input's own violations (below).
        if let Some((quality, key, clear)) = known {
            if serde_json::to_vec(&option).ok() == serde_json::to_vec(snapshot).ok() {
                match (option.options.required_clearance, clear) {
                    (None, _) | (Some(_), Some(true)) => {
                        work.reused_evaluations += 1;
                        return Ok(Some((
                            name,
                            option,
                            quality.clone(),
                            Some(key.to_vec()),
                            clear,
                        )));
                    }
                    (Some(_), Some(false)) => {
                        work.reused_evaluations += 1;
                        return Ok(None);
                    }
                    (Some(_), None) => {}
                }
            }
        }
        // A required clearance is a hard constraint: a candidate with near-node proximity is eligible only as a repair of an
        // input that has more hard violations in total (overlapping edges, for one). It then stays an open conflict, reported
        // as unmet by `unmet_clearance_issue`. An unmeasurable candidate is not eligible.
        // The key and the metric of the candidate from one measurement (`published_evaluation`); the key goes to the
        // selection with the candidate.
        let evaluation = arqlet_layout::published_evaluation(&option);
        if option.options.required_clearance.is_some() {
            match &evaluation {
                Ok((_, metrics)) if metrics.hug_pairs == 0 => {}
                Ok((_, metrics)) => {
                    let input = arqlet_layout::published_metrics(snapshot)
                        .map(|m| arqlet_layout::hard_violations(&m, true))
                        .unwrap_or(0);
                    if arqlet_layout::hard_violations(metrics, true) >= input {
                        return Ok(None);
                    }
                }
                Err(_) => return Ok(None),
            }
        }
        let quality = arqlet_layout::quality_with(&option, reference, &snapshot.options.objectives);
        let (key, clear) = match evaluation {
            Ok((key, metrics)) => (Some(key), Some(metrics.hug_pairs == 0)),
            Err(_) => (None, None),
        };
        Ok(Some((name, option, quality, key, clear)))
    })();
    work.scoring_nanos = work
        .scoring_nanos
        .saturating_add(stage_elapsed_nanos(scoring_started));
    scored
}

/// Global rounds: after the candidates, the routing pass runs again on the current best. A round keeps its
/// single best result only if the configured objectives improve; the loop ends when a round improves
/// nothing, or after `GLOBAL_ROUNDS`. The placement search is not repeated: it is the expensive pass
/// and runs once, in the candidate stage.
const GLOBAL_ROUNDS: usize = 3;

/// Scene v1 for a snapshot: `{ok, scene}`. The scene is a projection; it never changes the snapshot.
/// Shared metric set for any drawing (see arqlet_scene::metrics). Engine-independent: the input is
/// absolute node rectangles and edge polylines, whatever engine produced them.
/// The legacy dispatcher's form (`dispatch_legacy`); the protocol answers with a typed value now.
#[cfg(test)]
fn metrics_response(v: &serde_json::Value) -> String {
    let result = serde_json::from_value::<arqlet_scene::metrics::Drawing>(v["drawing"].clone())
        .map_err(|e| e.to_string())
        .and_then(|drawing| arqlet_scene::metrics::measure(&drawing))
        .and_then(|metrics| serde_json::to_value(metrics).map_err(|e| e.to_string()));
    match result {
        Ok(metrics) => serde_json::json!({"ok": true, "metrics": metrics}).to_string(),
        Err(e) => serde_json::json!({"ok": false, "error": e}).to_string(),
    }
}

/// The conflicts of one route in a drawing (`{ok, conflicts}`): the per-route view of the shared metrics.
fn route_conflicts_response(v: &serde_json::Value) -> String {
    let result = serde_json::from_value::<arqlet_scene::metrics::Drawing>(v["drawing"].clone())
        .map_err(|e| e.to_string())
        .and_then(|drawing| {
            arqlet_scene::metrics::route_conflicts(
                &drawing,
                v["edgeId"].as_str().unwrap_or_default(),
            )
        })
        .and_then(|conflicts| serde_json::to_value(conflicts).map_err(|e| e.to_string()));
    match result {
        Ok(conflicts) => serde_json::json!({"ok": true, "conflicts": conflicts}).to_string(),
        Err(e) => serde_json::json!({"ok": false, "error": e}).to_string(),
    }
}

mod reproduce;

/// Curated reference operations (provisional C0). Validation and canonical text belong to the reference crate; this
/// only maps JSON to them. A structurally invalid document is an error, never a report.
fn reference_response(op: &str, v: &serde_json::Value) -> String {
    let result: Result<serde_json::Value, String> = match op {
        "referenceCreate" => serde_json::from_value::<Snapshot>(v["snapshot"].clone())
            .map_err(|e| e.to_string())
            .and_then(|snapshot| {
                arqlet_reference::create(&snapshot, v["referenceId"].as_str().unwrap_or_default())
            })
            .and_then(|document| serde_json::to_value(document).map_err(|e| e.to_string()))
            .map(|reference| serde_json::json!({"reference": reference})),
        "referenceRefresh" => arqlet_reference::refresh(&v["reference"])
            .and_then(|document| serde_json::to_value(document).map_err(|e| e.to_string()))
            .map(|reference| serde_json::json!({"reference": reference})),
        "referenceReroute" => arqlet_reference::reroute(&v["reference"])
            .and_then(|document| serde_json::to_value(document).map_err(|e| e.to_string()))
            .map(|reference| serde_json::json!({"reference": reference})),
        "referenceValidate" => arqlet_reference::validate(&v["reference"])
            .and_then(|report| serde_json::to_value(report).map_err(|e| e.to_string()))
            .map(|report| serde_json::json!({"report": report})),
        "referenceSvg" => serde_json::from_value::<arqlet_reference::document::ReferenceDocument>(
            v["reference"].clone(),
        )
        .map_err(|e| e.to_string())
        .and_then(|document| arqlet_reference::svg::export(&document))
        .map(|svg| serde_json::json!({"svg": svg})),
        "referenceFromSvg" => arqlet_reference::svg::import(v["svg"].as_str().unwrap_or_default())
            .and_then(|document| serde_json::to_value(document).map_err(|e| e.to_string()))
            .map(|reference| serde_json::json!({"reference": reference})),
        "referenceReproduce" => reproduce::reproduce(v),
        "referenceRepair" => reproduce::repair(v),
        _ => arqlet_reference::canonical_text(&v["reference"])
            .map(|canonical| serde_json::json!({"canonical": canonical})),
    };
    match result {
        Ok(mut body) => {
            body["ok"] = serde_json::json!(true);
            body.to_string()
        }
        Err(e) => serde_json::json!({"ok": false, "error": e}).to_string(),
    }
}

/// The layout diagnostics an `elkLayout` answer passes on beside the translation's: those a caller of an ELK-style call
/// can act on (single pass not used, shared tracks given up); the rest stay in the snapshot.
fn elk_reports(diagnostic: &str) -> bool {
    diagnostic.starts_with("Single pass was not used")
        || diagnostic == arqlet_layout::SHARED_TRACKS_FALLBACK
}

/// Provisional: lays out a graph given in the JSON form ELK uses (`arqlet_elk`) and returns it with the layout written in,
/// as ELK returns it, with the diagnostics of what had no counterpart and of the layout (a fallback, for example). The request
/// may add Arqlet `options` (they win over the translated ones), `refine: true` to refine the layout, `threads`, and
/// `snapshot: true` to get the Arqlet snapshot as well.
fn elk_response(v: &serde_json::Value) -> String {
    let result = (|| -> Result<serde_json::Value, String> {
        // Provisional: a graph that asks for its model order gets ids in input order, so that ties follow the input;
        // the answer has the given ids again.
        let (ordered, back) = if arqlet_elk::wants_model_order(&v["graph"]) {
            let (graph, back) = arqlet_elk::in_model_order(&v["graph"]);
            (Some(graph), back)
        } else {
            (None, Default::default())
        };
        let elk = ordered.as_ref().unwrap_or(&v["graph"]);
        // Phase timings (#152): the translation in and out, and a refinement, apart from the layout.
        let ms_since = |start: Option<f64>| match (start, arqlet_model::clock::now()) {
            (Some(start), Some(now)) if now > start => now - start,
            _ => 0.,
        };
        let started = arqlet_model::clock::now();
        let translation = arqlet_elk::translate(elk)?;
        let mut translating = ms_since(started);
        let graph: Graph =
            serde_json::from_value(translation.graph.clone()).map_err(|e| e.to_string())?;
        let mut patch = translation.options.clone();
        if let Some(extra) = v.get("options").and_then(serde_json::Value::as_object) {
            for (key, value) in extra {
                patch[key] = value.clone();
            }
        }
        let options = options_from_patch(&patch)?;
        let limit = graph.nodes.len().max(1);
        if limit > MAX_VIEW_LIMIT {
            return Err(format!(
                "An ELK graph may have at most {MAX_VIEW_LIMIT} nodes"
            ));
        }
        let mut snapshot = import_graph_with(graph, limit, &options)?;
        if v["refine"].as_bool() == Some(true) {
            let threads = v["threads"]
                .as_u64()
                .unwrap_or(1)
                .clamp(1, MAX_THREADS as u64) as usize;
            let started = arqlet_model::clock::now();
            snapshot = refine_snapshot_with(
                &snapshot,
                snapshot.revision,
                snapshot.layout_version,
                threads,
            )?;
            arqlet_model::clock::add(arqlet_model::clock::Phases {
                refinement: ms_since(started),
                ..Default::default()
            });
        }
        let diagnostics: Vec<String> = translation
            .diagnostics
            .iter()
            .cloned()
            .chain(
                snapshot
                    .layout_diagnostics
                    .iter()
                    .filter(|d| elk_reports(d))
                    .cloned(),
            )
            .chain(snapshot.geometry_issues.iter().map(|i| i.message.clone()))
            .collect();
        let started = arqlet_model::clock::now();
        let written = arqlet_elk::write_back(elk, &snapshot, &translation);
        translating += ms_since(started);
        arqlet_model::clock::add(arqlet_model::clock::Phases {
            elk_translation: translating,
            ..Default::default()
        });
        let mut out = serde_json::json!({
            "graph": written,
            "diagnostics": diagnostics,
        });
        if !back.is_empty() {
            // The given ids again (the evaluation `snapshot` below keeps the ordered ones).
            arqlet_elk::restore_ids(&mut out["graph"], &back);
            arqlet_elk::restore_ids(&mut out["diagnostics"], &back);
        }
        // For evaluation: the Arqlet snapshot behind the result, for the `metrics` operation.
        if v["snapshot"].as_bool() == Some(true) {
            out["snapshot"] = serde_json::to_value(&snapshot).map_err(|e| e.to_string())?;
        }
        Ok(out)
    })();
    match result {
        Ok(mut value) => {
            value["ok"] = serde_json::json!(true);
            value.to_string()
        }
        Err(error) => serde_json::json!({"ok": false, "error": error}).to_string(),
    }
}

/// The component prototype as an operation: refines a flat graph component by component and returns the chosen snapshot
/// (the composition or the joint layout, whichever the shared key prefers) with the per-component report.
fn component_response(v: &serde_json::Value) -> String {
    let graph: Graph = match serde_json::from_value(v["graph"].clone()) {
        Ok(graph) => graph,
        Err(e) => return serde_json::json!({"ok": false, "error": e.to_string()}).to_string(),
    };
    let options: LayoutOptions = if v["options"].is_null() {
        LayoutOptions::default()
    } else {
        match serde_json::from_value(v["options"].clone()) {
            Ok(options) => options,
            Err(e) => return serde_json::json!({"ok": false, "error": e.to_string()}).to_string(),
        }
    };
    if let Err(e) = hidden_rows::check_option_rows(&graph, &options) {
        return serde_json::json!({"ok": false, "error": e}).to_string();
    }
    match components::refine_by_components(&graph, &options) {
        Ok(result) => serde_json::json!({
            "ok": true,
            "chosen": result.chosen,
            "components": result.components.iter().map(|c| serde_json::json!({
                "nodes": c.nodes,
                "strategy": c.strategy,
                "key": c.key,
            })).collect::<Vec<_>>(),
            "composedKey": result.composed_key,
            "jointKey": result.joint_key,
            "snapshot": result.snapshot,
        })
        .to_string(),
        Err(e) => serde_json::json!({"ok": false, "error": e}).to_string(),
    }
}

/// The container prototype as an operation: refines a flat graph with one container of leaf children under a fixed boundary,
/// and returns the chosen snapshot (the composition or the joint layout) with its report.
fn container_response(v: &serde_json::Value) -> String {
    let graph: Graph = match serde_json::from_value(v["graph"].clone()) {
        Ok(graph) => graph,
        Err(e) => return serde_json::json!({"ok": false, "error": e.to_string()}).to_string(),
    };
    let options: LayoutOptions = if v["options"].is_null() {
        LayoutOptions::default()
    } else {
        match serde_json::from_value(v["options"].clone()) {
            Ok(options) => options,
            Err(e) => return serde_json::json!({"ok": false, "error": e.to_string()}).to_string(),
        }
    };
    if let Err(e) = hidden_rows::check_option_rows(&graph, &options) {
        return serde_json::json!({"ok": false, "error": e}).to_string();
    }
    match containers::refine_by_fixed_boundary(&graph, &options) {
        Ok(result) => serde_json::json!({
            "ok": true,
            "chosen": result.chosen,
            "container": result.container,
            "interiorStrategy": result.interior_strategy,
            "outerStrategy": result.outer_strategy,
            "composedKey": result.composed_key,
            "jointKey": result.joint_key,
            "snapshot": result.snapshot,
        })
        .to_string(),
        Err(e) => serde_json::json!({"ok": false, "error": e}).to_string(),
    }
}

/// The common entry: reads the structure of the graph, refines it by the path that applies, and reports the decision with
/// the paths that did not apply.
fn structured_response(v: &serde_json::Value) -> String {
    match structured_result(v) {
        Ok(reply) => reply.to_string(),
        Err(e) => serde_json::json!({"ok": false, "error": e}).to_string(),
    }
}

/// The structured optimization of the current view. The request is the view's snapshot and the revision and layout
/// version it was read at; the adapter derives the graph and options from the snapshot. The result follows the same
/// revision rules as `refine`: same graph revision, base revision the request's revision, layout version plus one. The
/// decision travels with it, so a lost composition is reported, not hidden.
fn structured_result(v: &serde_json::Value) -> Result<serde_json::Value, String> {
    let snapshot: Snapshot =
        serde_json::from_value(v["snapshot"].clone()).map_err(|e| e.to_string())?;
    let expected = v["expectedRevision"].as_u64();
    let layout = v["expectedLayoutVersion"].as_u64().unwrap_or(0);
    if snapshot.revision != expected.unwrap_or(u64::MAX) || snapshot.layout_version != layout {
        return Err("Stale refinement request".into());
    }
    if snapshot.schema_version != 1 || snapshot.engine_version != arqlet_model::ENGINE_VERSION {
        return Err("Incompatible snapshot".into());
    }
    if snapshot.graph.nodes.len() > 1000 || snapshot.graph.edges.len() > 2000 {
        return Err("Prototype refinement size limit exceeded".into());
    }
    validate_requirements(&snapshot)?;
    validate(&snapshot.graph)?;
    let (mut result, decision) =
        coordinator::refine_structured(&snapshot.graph, &snapshot.options)?;
    result.revision = snapshot.revision;
    result.base_revision = Some(snapshot.revision);
    result.layout_version = snapshot.layout_version.saturating_add(1);
    result.source_graph = snapshot.source_graph.clone();
    result.collapsed_ids = snapshot.collapsed_ids.clone();
    result.omitted_unresolved_edges = snapshot.omitted_unresolved_edges;
    result.inherit_bounds(&snapshot);
    // What the search chose for an area whose strategy is not fixed: the drawing shows it, so the settings can name it.
    for (part, name) in &decision.strategies {
        let (area, node) = if part == "root" {
            ("<root>", None)
        } else {
            (part.as_str(), Some(part.as_str()))
        };
        let free = !matches!(
            snapshot.graph.strategy_constraint(node),
            StrategyConstraint::Fixed(_)
        );
        if let (true, Some(strategy)) = (free, arqlet_model::strategy_from_name(name)) {
            result.area_strategies.insert(area.to_string(), strategy);
        }
    }
    let key = |k: &Option<Vec<i64>>| k.as_ref().map(|k| serde_json::json!(k));
    Ok(serde_json::json!({
        "ok": true,
        "route": decision.route,
        "notApplied": decision.not_applied.iter().map(|(path, reason)| serde_json::json!({
            "path": path,
            "reason": reason,
        })).collect::<Vec<_>>(),
        "decision": {
            "route": decision.route,
            "composedKey": key(&decision.composed_key),
            "jointKey": key(&decision.joint_key),
            "details": decision.details.iter().map(|(part, strategy)| serde_json::json!({
                "part": part,
                "strategy": strategy,
            })).collect::<Vec<_>>(),
        },
        "snapshot": result,
    }))
}

/// The legacy dispatcher's form (`dispatch_legacy`); the protocol answers with a typed value now.
#[cfg(test)]
fn scene_response(v: &serde_json::Value) -> String {
    let result = serde_json::from_value::<Snapshot>(v["snapshot"].clone())
        .map_err(|e| e.to_string())
        .and_then(|snapshot| filter::scene_of(&snapshot))
        .and_then(|scene| serde_json::to_value(scene).map_err(|e| e.to_string()));
    match result {
        Ok(scene) => serde_json::json!({"ok": true, "scene": scene}).to_string(),
        Err(e) => serde_json::json!({"ok": false, "error": e}).to_string(),
    }
}

fn refine_request(
    snapshot: &Snapshot,
    expected: u64,
    version: u64,
    threads: usize,
    budget: Option<&serde_json::Value>,
    work: Option<&serde_json::Value>,
) -> Result<Snapshot, String> {
    // A work budget is deterministic and works on every target; it may be combined with a time budget.
    let work = match work {
        None | Some(serde_json::Value::Null) => None,
        Some(value) => Some(
            value
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or("workBudget must be a non-negative integer")?,
        ),
    };
    let Some(budget) = budget else {
        return refine_snapshot_limited(snapshot, expected, version, threads, None, work);
    };
    let millis = budget
        .as_u64()
        .ok_or("budgetMs must be a non-negative integer")?;
    #[cfg(not(target_arch = "wasm32"))]
    {
        let start = std::time::Instant::now();
        let duration = std::time::Duration::from_millis(millis);
        let mut refined = refine_snapshot_limited(
            snapshot,
            expected,
            version,
            threads,
            Some(&|| start.elapsed() >= duration),
            work,
        )?;
        if let Some(report) = refined.optimization.as_mut().filter(|r| r.interrupted) {
            report.stop_reason = Some(arqlet_model::StopReason::TimeBudget);
        }
        Ok(refined)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = millis;
        Err("budgetMs requires a host clock; use native dispatch or refine_snapshot_until with a host callback".into())
    }
}

/// `dispatch` for hosts that take progressive results. For `refineProgressive` (request fields as for `refine`, plus a
/// host `jobId`), every accepted improvement is handed to `publish` as a JSON message while the refinement is still
/// running: `{ok, publication: {jobId, sequence, strategy, key, candidatesEvaluated, input, snapshot}}`. The response
/// is the final `{ok, jobId, snapshot}`. Every other operation behaves exactly like `dispatch`.
pub fn dispatch_streaming(input: &str, publish: &mut dyn FnMut(&str)) -> String {
    // Only a request that names the operation is read as a JSON value here: reading every request so (an import's graph
    // as a value takes several times its typed size) raised the WASM engine's peak for nothing (ADR 0024, C3).
    // A request whose key is written with JSON escapes (`"refine\u0050rogressive"`) is answered as a plain refinement.
    if !input.contains("\"refineProgressive\"") {
        return dispatch(input);
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(input) else {
        return dispatch(input);
    };
    if v["op"].as_str() != Some("refineProgressive") {
        return dispatch(input);
    }
    let job_id = v["jobId"].as_str().unwrap_or("").to_string();
    let result = (|| -> Result<Snapshot, String> {
        let threads = v["threads"]
            .as_u64()
            .unwrap_or(1)
            .clamp(1, MAX_THREADS as u64) as usize;
        let mut snapshot: Snapshot =
            serde_json::from_value(v["snapshot"].clone()).map_err(|e| e.to_string())?;
        if snapshot.pending_limit.is_some() {
            return Err(
                "layoutPending: the snapshot was exported with its layout pending (no drawing)"
                    .into(),
            );
        }
        // As `protocol::handle` does for every operation: the layout sees a bus line as a node, the answers give the view.
        arqlet_layout::expand_bus_lines(&mut snapshot);
        let expected = v["expectedRevision"]
            .as_u64()
            .ok_or("Missing expectedRevision")?;
        let version = v["expectedLayoutVersion"]
            .as_u64()
            .ok_or("Missing expectedLayoutVersion")?;
        let (mut refined, _) = refine_snapshot_progressive(
            &job_id,
            &snapshot,
            expected,
            version,
            threads,
            None,
            None,
            &mut |p: &Publication| {
                // Every streamed publication is the best layout found so far; the job's final result is the response itself.
                let envelope = arqlet_model::PublicationEnvelope {
                    job_id: p.job_id.clone(),
                    sequence: p.sequence,
                    kind: arqlet_model::PublicationKind::Best,
                    strategy: p.strategy.clone(),
                    key: p.key.clone(),
                    candidates_evaluated: p.candidates_evaluated,
                    input: arqlet_model::PublicationInput {
                        graph_revision: p.input.graph_revision,
                        base_layout_version: p.input.base_layout_version,
                        options_key: p.input.options_key.clone(),
                    },
                    snapshot: {
                        let mut view = p.snapshot.clone();
                        arqlet_layout::apply_bus_lines(&mut view);
                        view
                    },
                    publication_version: execution::PUBLICATION_VERSION,
                    score: arqlet_model::PublicationScore {
                        quality_version: arqlet_scene::quality::QUALITY_VERSION,
                        hard_violations: p.hard_violations,
                        shadow_total: p.shadow_total,
                    },
                    archive: p
                        .archive
                        .iter()
                        .map(|e| arqlet_model::ArchiveSummary {
                            index: e.index,
                            strategy: e.strategy.clone(),
                            key: e.key.clone(),
                            geometry_fingerprint: e.geometry_fingerprint.clone(),
                        })
                        .collect(),
                };
                let message = serde_json::json!({"ok": true, "publication": envelope});
                publish(&message.to_string());
            },
        )?;
        arqlet_layout::apply_bus_lines(&mut refined);
        Ok(refined)
    })();
    match result {
        Ok(s) => serde_json::json!({"ok": true, "jobId": job_id, "snapshot": s}).to_string(),
        Err(e) => serde_json::json!({"ok": false, "error": e}).to_string(),
    }
}

/// JSON transport shared by browser WASM, the native command and the backend.
/// Every operation accepts an optional `threads` field (clamped to 1..=MAX_THREADS).
/// The response is `{ok, snapshot}` or `{ok:false, error}`; it never panics on bad input.
/// The engine's one entry point: a JSON request in, a JSON answer out (ADR 0019: through the typed [`protocol`]).
/// The source graph a snapshot keeps of an import's graph when the selection keeps every node: without unresolved edges,
/// and with the port bindings of the edges that remain. Applied by the import, and to a source a host hands back
/// (`protocol::Delivery`), so both have the same fingerprint.
pub fn resolved_source(graph: &mut Graph) {
    graph.edges.retain(|e| e.target.is_some());
    if !graph.edge_ports.is_empty() {
        let kept: BTreeSet<&str> = graph.edges.iter().map(|e| e.id.as_str()).collect();
        let ports: Vec<EdgePorts> = graph
            .edge_ports
            .iter()
            .filter(|b| kept.contains(b.edge_id.as_str()))
            .cloned()
            .collect();
        graph.edge_ports = ports;
    }
}

pub fn dispatch(input: &str) -> String {
    // Provisional (phase timings): `timings: true` on a request adds where its time went to the answer.
    if asks_for_timings(input) {
        // The request is read as if it had no `timings` field, without writing it out again: a whole JSON value of it
        // and its text again would take several times its size at the peak (#247).
        return timed(|| dispatch_untimed(input, true));
    }
    dispatch_untimed(input, false)
}

/// Provisional (#600, ADR 0046 section 3.3): `dispatch` with bytes beside the request and the answer, outside any session (the
/// framed call of `lw_run_framed`, `dispatchFramed` and `layout-command --framed`). One operation takes a buffer: `import` with
/// `bytes: true`, whose graph is the graph file (`kind` 1) in `bytes` (`maxFileBytes` and `verifyCrc` as for a session's import);
/// the answer is the one of `dispatch` for the same request with that graph as `graph` (the snapshot is in the answer's JSON), and
/// there are no bytes beside it. `query` with `bytes: true` (feature `query`) runs over the graph file in place, without building the
/// graph (`query_graph_file`). A buffer beside any other request is refused (`unexpectedBytes`), `bytes: true` without a buffer
/// or on an operation that needs a session (`load`, `export`) too; a refused file (`badBinary`, `unsupportedFormat`,
/// `engineMismatch`, `tooLarge`) is the answer of the session's import of the same bytes. A request without a buffer is `dispatch`.
pub fn dispatch_with(input: &str, bytes: &[u8]) -> (String, Option<Vec<u8>>) {
    let wants = input.contains("\"bytes\"");
    if !wants && bytes.is_empty() {
        return (dispatch(input), None);
    }
    let refuse = |error: &str, reason: &str| {
        (
            serde_json::json!({"ok": false, "error": error, "reason": reason}).to_string(),
            None,
        )
    };
    let Ok(mut v) = serde_json::from_str::<serde_json::Value>(input) else {
        return (dispatch(input), None);
    };
    if v["op"] == "query" && v["bytes"] == true {
        return (query_graph_file(&v, bytes), None);
    }
    let takes = v["op"] == "import" && v["bytes"] == true;
    if !takes {
        if !bytes.is_empty() {
            return refuse(
                "unexpectedBytes",
                "only {\"op\": \"import\", \"bytes\": true} takes a buffer outside a session",
            );
        }
        if v["bytes"] == true {
            return refuse(
                "badRequest",
                "bytes: true needs a session (load, export) or an import: this request takes no buffer without one",
            );
        }
        return (dispatch(input), None);
    }
    if bytes.is_empty() {
        return refuse("badBinary", "import with bytes: true needs the graph file");
    }
    if v.get("graph").is_some() {
        return refuse(
            "badRequest",
            "import takes `graph` or `bytes: true`, not both",
        );
    }
    let limits = match engine_session::EngineSession::decode_limits(&v) {
        Ok(limits) => limits,
        Err(refusal) => return (refusal.to_string(), None),
    };
    // A 32-bit build (WASM) refuses a file whose counts claim more than its memory can hold, as a session does.
    if cfg!(target_pointer_width = "32") {
        match arqlet_model::binary::claimed_graph(bytes, &limits) {
            Ok(claim) => {
                let bound = binary::claimed_model(&claim);
                if bound > (1u64 << 31) {
                    return (cap::refusal(bound, 1u64 << 31, 0).to_string(), None);
                }
            }
            Err(e) => return (binary::refusal(&e).to_string(), None),
        }
    }
    let graph = match arqlet_model::binary::decode_graph(bytes, &limits) {
        Ok(graph) => graph,
        Err(e) => return (binary::refusal(&e).to_string(), None),
    };
    let Ok(graph) = serde_json::to_value(&graph) else {
        return refuse("badRequest", "the graph file does not make a graph");
    };
    if let Some(map) = v.as_object_mut() {
        for key in ["bytes", "maxFileBytes", "verifyCrc"] {
            map.remove(key);
        }
        map.insert("graph".into(), graph);
    }
    (dispatch(&v.to_string()), None)
}

/// Provisional (#600, ADR 0046 "Decided for step 5"): `query` with `bytes: true` over the graph file in `bytes`, read in place
/// (`GraphView`, with `LKUP` when the file has it): the answer of `query` on the graph the file holds, without building that graph.
/// `maxFileBytes` and `verifyCrc` are the file limits of `import`; a refused file is the refusal of `import` for the same bytes.
fn query_graph_file(v: &serde_json::Value, bytes: &[u8]) -> String {
    let refuse = |error: &str, reason: &str| {
        serde_json::json!({"ok": false, "error": error, "reason": reason}).to_string()
    };
    if bytes.is_empty() {
        return refuse("badBinary", "query with bytes: true needs the graph file");
    }
    if v.get("snapshot").is_some() || v.get("graph").is_some() {
        return refuse(
            "badRequest",
            "query takes a `snapshot`, a `graph`, or `bytes: true`, not several",
        );
    }
    let limits = match engine_session::EngineSession::decode_limits(v) {
        Ok(limits) => limits,
        Err(refusal) => return refusal.to_string(),
    };
    // A 32-bit build (WASM) refuses a file whose counts claim more than its memory can hold, as `import` does.
    if cfg!(target_pointer_width = "32") {
        if let Some(refusal) = binary::view_cap_refusal(bytes, &limits, 1u64 << 31) {
            return refusal.to_string();
        }
    }
    let view = match arqlet_model::binary::GraphView::open(bytes, &limits) {
        Ok(view) => view,
        Err(e) => return binary::refusal(&e).to_string(),
    };
    // The file is served only if `import` would take it, with the words of `import`'s refusal.
    if let Err(error) = view.validate() {
        return serde_json::json!({"ok": false, "error": error}).to_string();
    }
    let mut request = v.clone();
    if let Some(map) = request.as_object_mut() {
        for key in ["bytes", "maxFileBytes", "verifyCrc"] {
            map.remove(key);
        }
    }
    query::query_view(&view, &request)
        .unwrap_or_else(|error| serde_json::json!({"ok": false, "error": error}))
        .to_string()
}

/// Whether a request text has a top-level `timings` field that is `true` (read without building a value of the rest).
pub(crate) fn asks_for_timings(input: &str) -> bool {
    input.contains("\"timings\"")
        && protocol::peek_field(input, "timings").and_then(|t| t.as_bool()) == Some(true)
}

/// Runs `run` (one request) and adds `timings` to its answer when a host installed a clock (`arqlet_model::clock`): the
/// whole request, the layouts in it and their phases, in ms. Without a clock the answer is as it is.
pub fn timed(run: impl FnOnce() -> String) -> String {
    let Some(start) = arqlet_model::clock::now() else {
        return run();
    };
    let _ = arqlet_model::clock::take();
    let answer = run();
    let total = arqlet_model::clock::now().map_or(0., |now| now - start);
    let p = arqlet_model::clock::take();
    let Ok(mut v) = serde_json::from_str::<serde_json::Value>(&answer) else {
        return answer;
    };
    let round = |ms: f64| (ms * 1000.).round() / 1000.;
    if let Some(map) = v.as_object_mut() {
        map.insert(
            "timings".into(),
            serde_json::json!({
                "total": round(total),
                "layout": round(p.layout),
                "placement": round(p.placement),
                "organicStress": round(p.organic_stress),
                "separation": round(p.separation),
                "repair": round(p.repair),
                "portResolution": round(p.port_resolution),
                "routing": round(p.routing),
                "plan": round(p.plan),
                "channelGrowth": round(p.channel_growth),
                "construction": round(p.construction),
                "fallbackRouting": round(p.fallback_routing),
                "finalization": round(p.finalization),
                "buses": round(p.buses),
                "edgeStyles": round(p.edge_styles),
                "exchange": round(p.exchange),
                "finishing": round(p.finishing),
                "abandoned": round(p.abandoned),
                "reroute": round(p.reroute),
                "assembly": round(p.assembly),
                "corridorGaps": round(p.corridor_gaps),
                "prepare": round(p.prepare),
                // Provisional (#880): what no phase accounts for, so the phases add up to `total`.
                "other": round((total - p.accounted()).max(0.)),
                "elkTranslation": round(p.elk_translation),
                "refinement": round(p.refinement),
            }),
        );
        // Provisional (#497): the phases of a batch commit, only when there was one.
        if p.batch_net > 0. || p.batch_change > 0. {
            v["timings"]["batchNet"] = serde_json::json!(round(p.batch_net));
            v["timings"]["batchChange"] = serde_json::json!(round(p.batch_change));
        }
    }
    v.to_string()
}

fn dispatch_untimed(input: &str, strip_timings: bool) -> String {
    // Provisional (#827): a snapshot exported with its layout pending (`pendingLimit`) has no drawing; only a session's `load`
    // makes it again, so a request that carries one is refused by name.
    if input.contains("\"pendingLimit\"") {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(input) {
            if v["snapshot"]["pendingLimit"].is_number() {
                return serde_json::json!({"ok": false, "error": "layoutPending",
                    "reason": "the snapshot was exported with its layout pending (no drawing): load it into a session, which lays it out on first use"})
                .to_string();
            }
        }
    }
    // Provisional (ADR 0049 addendum, #726): the operation `lens`, answered without a session (the lens snapshot is the state).
    if protocol::peek_op_early(input).as_deref() == Some("lens") {
        return match serde_json::from_str::<serde_json::Value>(input) {
            Ok(v) => lens_render::lens_response(&v).to_string(),
            Err(e) => serde_json::json!({"ok": false, "error": e.to_string()}).to_string(),
        };
    }
    // Provisional (ADR 0023, D1): the difference between the scenes of two snapshots.
    if protocol::peek_op_early(input).as_deref() == Some("sceneDifference") {
        return match serde_json::from_str::<serde_json::Value>(input) {
            Ok(v) => scene_difference::response(&v).to_string(),
            Err(e) => serde_json::json!({"ok": false, "error": e.to_string()}).to_string(),
        };
    }
    // Provisional (#843): a `configure` that keeps the places (`start`), for a focus set that grows.
    if input.contains("\"focusSet\"")
        && input.contains("\"start\"")
        && protocol::peek_op_early(input).as_deref() == Some("configure")
    {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(input) {
            if v["options"].get("focusSet").is_some() {
                return focus::response(&v).to_string();
            }
        }
    }
    // Provisional (#723): an `import` that continues from earlier places (`start`).
    if input.contains("\"start\"")
        && protocol::peek_op_early(input).as_deref() == Some("import")
        && protocol::peek_field(input, "start").is_some_and(|s| !s.is_null())
    {
        if let Err(error) = protocol::refuse_deferred_import(input)
            .and_then(|()| protocol::refuse_graph_form(input))
        {
            return protocol::Response::Error(error).to_json();
        }
        return match serde_json::from_str::<serde_json::Value>(input) {
            Ok(v) => warm_import::response(&v).to_string(),
            Err(e) => serde_json::json!({"ok": false, "error": e.to_string()}).to_string(),
        };
    }
    // Provisional (#727): a `toggle` that keeps the places (`start`) or sets many containers (`containers`).
    if (input.contains("\"start\"") || input.contains("\"containers\""))
        && matches!(
            protocol::peek_op_early(input).as_deref(),
            Some("toggle" | "reveal")
        )
        // As a top-level key (a node id or a property of that name does not count).
        && (protocol::peek_field(input, "containers").is_some()
            || protocol::peek_field(input, "start").is_some_and(|s| !s.is_null()))
    {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(input) {
            if toggle_carry::wants(&v) {
                return toggle_carry::response(&v).to_string();
            }
        }
    }
    // Provisional (#1153): a row of a box as an edge, and back.
    if (input.contains("\"liftRow\"") || input.contains("\"dropRow\""))
        && row_lift::is_op(protocol::peek_op_early(input).as_deref())
    {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(input) {
            return row_lift::response(&v).to_string();
        }
    }
    // Provisional (ADR 0024, C3): the estimate reads the request it estimates in one pass, beside the protocol.
    if estimate::is_estimate(input) {
        if strip_timings {
            // The estimate measures its request's text: without the `timings` field, as it always did.
            if let Ok(mut v) = serde_json::from_str::<serde_json::Value>(input) {
                if let Some(map) = v.as_object_mut() {
                    map.remove("timings");
                }
                return estimate::estimate_response(&v.to_string());
            }
        }
        return estimate::estimate_response(input);
    }
    if let Err(error) =
        protocol::refuse_deferred_import(input).and_then(|()| protocol::refuse_graph_form(input))
    {
        return protocol::Response::Error(error).to_json();
    }
    // Provisional (phase timings, #880): reading the request and writing the answer are the `exchange` phase.
    let exchange = |since: Option<f64>| {
        if let (Some(start), Some(now)) = (since, arqlet_model::clock::now()) {
            arqlet_model::clock::add(arqlet_model::clock::Phases {
                exchange: now - start,
                ..Default::default()
            });
        }
    };
    let read_from = arqlet_model::clock::now();
    let read = protocol::Request::from_json_delivered_with(input, strip_timings);
    exchange(read_from);
    match read {
        Ok((request, delivery)) => {
            let import = matches!(request, protocol::Request::Import { .. });
            let response = delivery.deliver(protocol::handle(request));
            // Provisional (#349): the import of a bounded view says what the view keeps and leaves out.
            if let (true, protocol::Response::Snapshot(s)) = (import, &response) {
                if let Some(counts) = import_counts(s) {
                    let mut answer = serde_json::json!({"ok": true, "snapshot": s});
                    if let (Some(map), Some(extra)) = (answer.as_object_mut(), counts.as_object()) {
                        map.extend(extra.clone());
                    }
                    let written_from = arqlet_model::clock::now();
                    let text = answer.to_string();
                    exchange(written_from);
                    return text;
                }
            }
            let written_from = arqlet_model::clock::now();
            let text = response.to_json();
            exchange(written_from);
            text
        }
        Err(error) => protocol::Response::Error(error).to_json(),
    }
}

/// Provisional (#349): what the import of a bounded view keeps in the view and leaves out of it, in roots, nodes and edges
/// (an edge counts when it has a target): `{"kept": {...}, "dropped": {...}}`. `None` when the view keeps every node (the
/// answer of such an import is as it always was). The whole graph is the snapshot's `full_graph`, the view's the selection.
pub(crate) fn import_counts(snapshot: &Snapshot) -> Option<serde_json::Value> {
    let full = snapshot.full_graph.as_deref()?;
    let whole = (
        full.nodes()
            .iter()
            .filter(|n| n.parent_id.is_none())
            .count(),
        full.nodes().len(),
        full.edges().iter().filter(|e| e.target.is_some()).count(),
    );
    Some(import_counts_of(snapshot, whole))
}

/// `import_counts` where the whole graph is counted by the caller (roots, nodes, edges with a target): a loader that holds the
/// compact columns and no `full_graph` (#839).
pub(crate) fn import_counts_of(
    snapshot: &Snapshot,
    whole: (usize, usize, usize),
) -> serde_json::Value {
    // The selection: the view's source graph (a deferred import has not made it a snapshot's yet: the graph it lays out).
    let selection = snapshot.source_graph.as_deref().unwrap_or(&snapshot.graph);
    let count = |g: &Graph| {
        (
            g.nodes.iter().filter(|n| n.parent_id.is_none()).count(),
            g.nodes.len(),
            g.edges.iter().filter(|e| e.target.is_some()).count(),
        )
    };
    let kept = count(selection);
    let record = |(roots, nodes, edges): (usize, usize, usize)| serde_json::json!({"roots": roots, "nodes": nodes, "edges": edges});
    serde_json::json!({
        "kept": record(kept),
        "dropped": record((
            whole.0.saturating_sub(kept.0),
            whole.1.saturating_sub(kept.1),
            whole.2.saturating_sub(kept.2),
        )),
    })
}

/// The dispatcher before the protocol was typed, kept for the test that compares both answer for answer.
#[cfg(test)]
pub(crate) fn dispatch_legacy(input: &str) -> String {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(input) {
        if v["op"].as_str() == Some("optionDefaults") {
            // The engine defaults. The UI reads them instead of copying values; absent keys are defaults too.
            let mut options =
                serde_json::to_value(arqlet_model::LayoutOptions::default()).unwrap_or_default();
            options["layeredConstruction"] = serde_json::json!(true);
            options["hierarchicalOrdering"] = serde_json::json!(true);
            return serde_json::json!({"ok": true, "options": options}).to_string();
        }
        if v["op"].as_str() == Some("scene") {
            return scene_response(&v);
        }
        if v["op"].as_str() == Some("trace") {
            return trace::trace_response(&v).to_string();
        }
        if v["op"].as_str() == Some("neighbourhood") {
            return trace::neighbourhood_response(&v).to_string();
        }
        if v["op"].as_str() == Some("details") {
            return details::details_response(&v).to_string();
        }
        if v["op"].as_str() == Some("find") {
            return find::find_response(&v).to_string();
        }
        if v["op"].as_str() == Some("peek") {
            return peek::peek_response(&v).to_string();
        }
        if v["op"].as_str() == Some("digest") {
            return find::digest_response(&v).to_string();
        }
        if matches!(v["op"].as_str(), Some("compactBookmark" | "readBookmark")) {
            return bookmark::bookmark_response(&v).to_string();
        }
        if v["op"].as_str() == Some("componentRefine") {
            return component_response(&v);
        }
        if v["op"].as_str() == Some("elkLayout") {
            return elk_response(&v);
        }
        if v["op"].as_str() == Some("overview") {
            let threads = v["threads"]
                .as_u64()
                .unwrap_or(1)
                .clamp(1, MAX_THREADS as u64) as usize;
            return overview::overview_response(&v, threads).to_string();
        }
        if v["op"].as_str() == Some("containerRefine") {
            return container_response(&v);
        }
        if v["op"].as_str() == Some("structuredRefine") {
            return structured_response(&v);
        }
        if v["op"].as_str() == Some("metrics") {
            return metrics_response(&v);
        }
        if v["op"].as_str() == Some("intent") {
            // The decisions of a snapshot as one value, for a host that keeps an undo stack.
            return match serde_json::from_value::<Snapshot>(v["snapshot"].clone()) {
                Ok(snapshot) => {
                    serde_json::json!({"ok": true, "intent": history::intent_of(&snapshot)})
                        .to_string()
                }
                Err(e) => serde_json::json!({"ok": false, "error": e.to_string()}).to_string(),
            };
        }
        if v["op"].as_str() == Some("routeConflicts") {
            return route_conflicts_response(&v);
        }
        if let Some(
            op @ ("referenceCreate" | "referenceRefresh" | "referenceReroute" | "referenceValidate"
            | "referenceCanonical" | "referenceSvg" | "referenceFromSvg"
            | "referenceReproduce" | "referenceRepair"),
        ) = v["op"].as_str()
        {
            return reference_response(op, &v);
        }
    }
    let result = (|| -> Result<Snapshot, String> {
        let v: serde_json::Value = serde_json::from_str(input).map_err(|e| e.to_string())?;
        let threads = v["threads"]
            .as_u64()
            .unwrap_or(1)
            .clamp(1, MAX_THREADS as u64) as usize;
        if v["op"].as_str() == Some("import") {
            let graph: Graph =
                serde_json::from_value(v["graph"].clone()).map_err(|e| e.to_string())?;
            let limit = usize::try_from(v["limit"].as_u64().ok_or("Missing limit")?)
                .map_err(|e| e.to_string())?;
            let options = match v.get("options") {
                Some(patch) => options_from_patch(patch)?,
                None => LayoutOptions::default(),
            };
            return import_graph_with(graph, limit, &options);
        }
        let snapshot: Snapshot =
            serde_json::from_value(v["snapshot"].clone()).map_err(|e| e.to_string())?;
        let expected = v["expectedRevision"]
            .as_u64()
            .ok_or("Missing expectedRevision")?;
        match v["op"].as_str() {
            Some("direction") => set_direction(
                &snapshot,
                expected,
                v["expectedLayoutVersion"]
                    .as_u64()
                    .ok_or("Missing expectedLayoutVersion")?,
                v["nodeId"].as_str(),
                if v["direction"].is_null() {
                    None
                } else {
                    Some(
                        serde_json::from_value(v["direction"].clone())
                            .map_err(|e| e.to_string())?,
                    )
                },
            ),
            Some("strategy") => set_strategy(
                &snapshot,
                expected,
                v["expectedLayoutVersion"]
                    .as_u64()
                    .ok_or("Missing expectedLayoutVersion")?,
                v["nodeId"].as_str(),
                if v["strategy"].is_null() {
                    None
                } else {
                    Some(arqlet_model::parse_strategy(&v["strategy"]).map_err(|e| e.to_string())?)
                },
            ),
            Some("routing") => set_routing(
                &snapshot,
                expected,
                v["expectedLayoutVersion"]
                    .as_u64()
                    .ok_or("Missing expectedLayoutVersion")?,
                v["nodeId"].as_str(),
                if v["routing"].is_null() {
                    None
                } else {
                    Some(arqlet_model::parse_routing(&v["routing"]).map_err(|e| e.to_string())?)
                },
            ),
            Some("move") => move_node(
                &snapshot,
                expected,
                v["expectedLayoutVersion"]
                    .as_u64()
                    .ok_or("Missing expectedLayoutVersion")?,
                &serde_json::from_value(v.clone()).map_err(|e| e.to_string())?,
            ),
            Some("add") => add_node(
                &snapshot,
                expected,
                v["sourceId"].as_str().ok_or("Missing sourceId")?,
                v["label"].as_str().unwrap_or("New node"),
            ),
            Some("toggle") => toggle_container(
                &snapshot,
                expected,
                v["expectedLayoutVersion"]
                    .as_u64()
                    .ok_or("Missing expectedLayoutVersion")?,
                v["nodeId"].as_str().ok_or("Missing nodeId")?,
            ),
            Some("reveal") => reveal_nodes(
                &snapshot,
                expected,
                v["expectedLayoutVersion"]
                    .as_u64()
                    .ok_or("Missing expectedLayoutVersion")?,
                &serde_json::from_value::<Vec<String>>(v["nodeIds"].clone())
                    .map_err(|_| "Missing nodeIds")?,
                v["partial"].as_bool().unwrap_or(true),
            ),
            Some("configure") => configure_snapshot(
                &snapshot,
                expected,
                v["expectedLayoutVersion"]
                    .as_u64()
                    .ok_or("Missing expectedLayoutVersion")?,
                &v["options"],
            ),
            Some("port") => port_edit::set_port(
                &snapshot,
                expected,
                v["expectedLayoutVersion"]
                    .as_u64()
                    .ok_or("Missing expectedLayoutVersion")?,
                v["edgeId"].as_str().ok_or("Missing edgeId")?,
                v["endpoint"].as_str().ok_or("Missing endpoint")?,
                if v["side"].is_null() {
                    None
                } else {
                    Some((
                        serde_json::from_value(v["side"].clone()).map_err(|e| e.to_string())?,
                        v["offset"].as_f64().ok_or("Missing offset")?,
                    ))
                },
            ),
            Some("settle") => settle::settle_snapshot(
                &snapshot,
                expected,
                v["expectedLayoutVersion"]
                    .as_u64()
                    .ok_or("Missing expectedLayoutVersion")?,
            ),
            Some("pin") => pin_node(
                &snapshot,
                expected,
                v["expectedLayoutVersion"]
                    .as_u64()
                    .ok_or("Missing expectedLayoutVersion")?,
                v["nodeId"].as_str().ok_or("Missing nodeId")?,
                match v.get("position") {
                    None | Some(serde_json::Value::Null) => None,
                    Some(p) => Some(
                        serde_json::from_value(p.clone())
                            .map_err(|_| "pin: position must be {x, y}")?,
                    ),
                },
                v["unpin"].as_bool().unwrap_or(false),
            ),
            Some("restore") => history::restore_intent(
                &snapshot,
                expected,
                v["expectedLayoutVersion"]
                    .as_u64()
                    .ok_or("Missing expectedLayoutVersion")?,
                &serde_json::from_value(v["intent"].clone()).map_err(|e| e.to_string())?,
            ),
            Some("shape") => set_shape_with(
                &snapshot,
                expected,
                v["expectedLayoutVersion"]
                    .as_u64()
                    .ok_or("Missing expectedLayoutVersion")?,
                v["nodeId"].as_str().ok_or("Missing nodeId")?,
                serde_json::from_value(v["shape"].clone()).map_err(|e| e.to_string())?,
                serde_json::from_value(v["apex"].clone()).map_err(|e| e.to_string())?,
                serde_json::from_value(v["points"].clone()).map_err(|e| e.to_string())?,
            ),
            // Typed geometry observations (`measurements`: outline and revision per element) or, as before, plain `sizes`.
            Some("measure") if v.get("measurements").is_some() => measure_contours(
                &snapshot,
                expected,
                v["expectedLayoutVersion"]
                    .as_u64()
                    .ok_or("Missing expectedLayoutVersion")?,
                serde_json::from_value(v["measurements"].clone()).map_err(|e| e.to_string())?,
            ),
            Some("measure") => measure_snapshot(
                &snapshot,
                expected,
                v["expectedLayoutVersion"]
                    .as_u64()
                    .ok_or("Missing expectedLayoutVersion")?,
                serde_json::from_value(v["sizes"].clone()).map_err(|e| e.to_string())?,
            ),
            // Without a publication callback the progressive operation is a plain refinement with the same result.
            Some("refine") | Some("refineProgressive") => refine_request(
                &snapshot,
                expected,
                v["expectedLayoutVersion"]
                    .as_u64()
                    .ok_or("Missing expectedLayoutVersion")?,
                threads,
                v.get("budgetMs"),
                v.get("workBudget"),
            ),
            _ => Err("Unsupported operation".into()),
        }
    })();
    match result {
        Ok(s) => serde_json::json!({"ok":true,"snapshot":s}).to_string(),
        Err(e) => serde_json::json!({"ok":false,"error":e}).to_string(),
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn elk_layout_passes_on_the_shared_tracks_fallback() {
        // The fallback of `sharedTracks` (laid out again without them) reaches an ELK-style caller, as a single pass that
        // was not used does; other layout diagnostics stay in the snapshot.
        assert!(super::elk_reports(arqlet_layout::SHARED_TRACKS_FALLBACK));
        assert!(super::elk_reports("Single pass was not used: organic area"));
        assert!(!super::elk_reports(
            "First view: 3 boxes, 1 over the node budget of 2"
        ));
    }

    use super::*;

    /// #839: the selection by ranks equals the earlier one by a map of id strings (kept here as the reference), on graphs
    /// with cycles, self-loops, parallel edges, ties in degree and nodes without edges.
    #[test]
    fn select_connected_equals_the_selection_by_id_maps() {
        fn by_maps(graph: &Graph, limit: usize) -> BTreeSet<String> {
            let mut neighbors: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
            for e in &graph.edges {
                let t = e.target.as_ref().unwrap();
                neighbors
                    .entry(e.source.clone())
                    .or_default()
                    .insert(t.clone());
                neighbors
                    .entry(t.clone())
                    .or_default()
                    .insert(e.source.clone());
            }
            let mut seeds: Vec<String> = neighbors.keys().cloned().collect();
            seeds.stable_sort_by(|a, b| {
                neighbors[b]
                    .len()
                    .cmp(&neighbors[a].len())
                    .then_with(|| a.cmp(b))
            });
            seeds.extend(
                graph
                    .nodes
                    .iter()
                    .filter(|n| !neighbors.contains_key(&n.id))
                    .map(|n| n.id.clone()),
            );
            let mut selected = BTreeSet::new();
            for seed in seeds {
                if selected.len() >= limit {
                    break;
                }
                let mut queue = VecDeque::from([seed]);
                while let Some(id) = queue.pop_front() {
                    if !selected.insert(id.clone()) {
                        continue;
                    }
                    if selected.len() >= limit {
                        break;
                    }
                    if let Some(ns) = neighbors.get(&id) {
                        queue.extend(ns.iter().filter(|n| !selected.contains(*n)).cloned());
                    }
                }
            }
            selected
        }
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move |m: u64| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 33) % m
        };
        for round in 0..40u64 {
            let n = 1 + next(30) as usize;
            let ids: Vec<String> = (0..n).map(|i| format!("n{}", (i * 7 + 3) % 31)).collect();
            let mut ids = ids;
            ids.stable_sort();
            ids.dedup();
            let n = ids.len();
            let edge_count = next(3 * n as u64) as usize;
            let mut json_edges = Vec::new();
            for k in 0..edge_count {
                // Edges among the first nodes only, so that others stay without edges; self-loops and parallels occur.
                let span = 1 + (n as u64 * (1 + round % 3)) / 3;
                let (s, t) = (next(span.min(n as u64)), next(span.min(n as u64)));
                json_edges.push(format!(
                    r#"{{"id":"e{k}","kind":"k","source":"{}","target":"{}"}}"#,
                    ids[s as usize], ids[t as usize]
                ));
            }
            let json_nodes: Vec<String> = ids
                .iter()
                .rev()
                .map(|i| format!(r#"{{"id":"{i}","kind":"k","label":"{i}"}}"#))
                .collect();
            let json = format!(
                r#"{{"nodes":[{}],"edges":[{}]}}"#,
                json_nodes.join(","),
                json_edges.join(",")
            );
            let graph: Graph = serde_json::from_str(&json).unwrap();
            for limit in [1, 2, 3, 5, 8, 13, n, n + 4] {
                assert_eq!(
                    select_connected(&graph, limit),
                    by_maps(&graph, limit),
                    "round {round}, limit {limit}: {json}"
                );
            }
        }
    }

    /// The pipeline before single pass became the default (ADR 0016). These tests exercise its refinement portfolio, its
    /// placement search and their reports, which single pass does not run.
    fn legacy() -> LayoutOptions {
        LayoutOptions {
            single_pass_auto: false,
            single_pass: false,
            abstract_routing: false,
            // The port passes are on by default since 0.21; the tests of this module pin the drawing before it.
            align_ports: false,
            spread_ports: false,
            keep_ports_off_corners: false,
            ..LayoutOptions::default()
        }
    }

    fn import_graph(graph: Graph, limit: usize) -> Result<Snapshot, String> {
        import_graph_with(graph, limit, &legacy())
    }

    fn import_view(json: &str, limit: usize) -> Result<Snapshot, String> {
        let graph: Graph = serde_json::from_str(json).map_err(|e| e.to_string())?;
        import_graph(graph, limit)
    }

    fn previous_pipeline_options() -> LayoutOptions {
        LayoutOptions {
            layered_construction: false,
            hierarchical_ordering: false,
            ..legacy()
        }
    }

    fn import_previous_view(json: &str, limit: usize) -> Result<Snapshot, String> {
        let graph: Graph = serde_json::from_str(json).map_err(|error| error.to_string())?;
        import_graph_with(graph, limit, &previous_pipeline_options())
    }

    fn deterministic_work(
        c: &WorkCounters,
    ) -> (
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
    ) {
        (
            c.candidates_started,
            c.candidates_completed,
            c.routing_rounds,
            c.astar_expansions,
            c.astar_searches,
            c.largest_astar_search,
            c.placement_trials,
            c.legacy_candidates,
            c.legacy_grid_pops,
            c.corridor_gap_calculations,
            c.clearance_widening_rounds,
            c.clearance_widening_noop_rounds,
        )
    }

    // Deliberately overlapping boxes keep these fallback tests bounded: they use the full graph inputs without running
    // their expensive initial layout.
    fn invalid_snapshot(graph_json: &str) -> Snapshot {
        let graph: Graph = serde_json::from_str(graph_json).unwrap();
        let boxes: BTreeMap<String, Rect> = graph
            .nodes
            .iter()
            .map(|n| {
                (
                    n.id.clone(),
                    Rect {
                        x: 0.,
                        y: 0.,
                        width: 100.,
                        height: 100.,
                    },
                )
            })
            .collect();
        let routes = graph
            .edges
            .iter()
            .filter(|e| e.target.is_some())
            .map(|e| {
                Route::new(
                    e.id.clone(),
                    vec![Point { x: 0., y: 0. }, Point { x: 10., y: 10. }],
                )
            })
            .collect();
        let omitted_unresolved_edges = graph.edges.iter().filter(|e| e.target.is_none()).count();
        Snapshot {
            labels: Vec::new(),
            routing_issues: Vec::new(),
            layout_diagnostics: Vec::new(),
            organic_grids: BTreeMap::new(),
            corridor_gaps: Vec::new(),
            placement_boxes: BTreeMap::new(),
            placement_plans: BTreeMap::new(),
            edit_report: None,
            area_orientations: BTreeMap::new(),
            area_strategies: BTreeMap::new(),
            route_conflicts: Vec::new(),
            schema_version: 1,
            engine_version: arqlet_model::ENGINE_VERSION.into(),
            revision: 0,
            layout_version: 0,
            base_revision: None,
            options: legacy(),
            graph,
            source_graph: None,
            collapsed_ids: Vec::new(),
            boxes,
            routes,
            recomputed_containers: Vec::new(),
            optimization: None,
            omitted_unresolved_edges,
            open_edges: Vec::new(),
            source_bounded: None,
            full_graph: None,
            view_limit: None,
            pending_limit: None,
            partial: None,
            structure: None,
            separate_cache: None,
            compact_whole: None,
            compact_delta: None,
            source_digest: None,
            geometry_issues: Vec::new(),
            resolved_ports: Vec::new(),
            boundary_crossings: Vec::new(),
            straight_edges: Vec::new(),
            bus_boxes: BTreeMap::new(),
            bus_lines: BTreeMap::new(),
            bus_taps: Default::default(),
            hub_refs: Vec::new(),
            detail: None,
            gesture: None,
            layered_plans: Default::default(),
            held_groups: Vec::new(),
            holding: None,
            overlay: None,
        }
    }

    fn assert_invalid_input_is_retained(snapshot: Snapshot) {
        let previous_boxes = snapshot.boxes.clone();
        let previous_routes = snapshot.routes.clone();
        let (retained, report) = refine_snapshot_job(
            "phase0-no-candidate",
            &snapshot,
            snapshot.revision,
            snapshot.layout_version,
            1,
            None,
            Some(0),
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(&retained.boxes).unwrap(),
            serde_json::to_value(previous_boxes).unwrap()
        );
        assert_eq!(
            serde_json::to_value(&retained.routes).unwrap(),
            serde_json::to_value(previous_routes).unwrap()
        );
        assert!(!retained.geometry_issues.is_empty());
        assert!(retained
            .routing_issues
            .iter()
            .any(|issue| issue.contains("retained the existing geometry")));
        assert_eq!(
            retained.optimization.as_ref().unwrap().strategy,
            "keep-existing"
        );
        assert_eq!(report.counters.candidates_started, 0);
    }

    #[test]
    fn mixed_large_graph_keeps_complete_input_when_no_candidate_is_valid() {
        let snapshot = invalid_snapshot(include_str!(
            "../../../examples/fixtures/phase0/mixed-large.json"
        ));
        assert_invalid_input_is_retained(snapshot);
    }

    #[test]
    fn nested_tree_radial_graph_keeps_complete_input_when_no_candidate_is_valid() {
        let snapshot = invalid_snapshot(include_str!(
            "../../../benchmarks/inputs/nested-tree-radial.json"
        ));
        assert_invalid_input_is_retained(snapshot);
    }

    #[test]
    fn refinement_keeps_invalid_input_when_all_candidates_are_ineligible() {
        let mut snapshot = import_view(&fixture(), 20).unwrap();
        let pin = Point { x: 0., y: 0. };
        for id in ["a", "b"] {
            snapshot.options.pins.insert(id.into(), pin.clone());
            let rect = snapshot.boxes.get_mut(id).unwrap();
            rect.x = pin.x;
            rect.y = pin.y;
        }
        let previous_boxes = serde_json::to_value(&snapshot.boxes).unwrap();
        let previous_routes = serde_json::to_value(&snapshot.routes).unwrap();
        let (retained, report) = refine_snapshot_job(
            "phase0-all-ineligible",
            &snapshot,
            snapshot.revision,
            snapshot.layout_version,
            1,
            None,
            None,
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(&retained.boxes).unwrap(),
            previous_boxes
        );
        assert_eq!(
            serde_json::to_value(&retained.routes).unwrap(),
            previous_routes
        );
        assert!(!retained.geometry_issues.is_empty());
        assert_eq!(
            retained.optimization.as_ref().unwrap().strategy,
            "keep-existing"
        );
        assert!(report.counters.candidates_completed > 0);
    }

    #[test]
    fn small_view_work_counters_stay_within_the_phase0_guard() {
        let snapshot = import_view(&fixture(), 20).unwrap();
        let (_, report) = refine_snapshot_job(
            "phase0-work-guard",
            &snapshot,
            snapshot.revision,
            snapshot.layout_version,
            1,
            None,
            None,
        )
        .unwrap();
        let counters = &report.counters;
        assert!(counters.legacy_candidates <= 50_000);
        assert!(
            counters.clearance_widening_rounds <= report.candidate_work.len() * 4,
            "unexpected clearance widening work: {} rounds across {} candidates",
            counters.clearance_widening_rounds,
            report.candidate_work.len()
        );
        assert!(counters.corridor_gap_calculations <= report.candidate_work.len() * 4);
        #[cfg(feature = "benchmark-timings")]
        assert!(report.candidate_work.iter().any(|candidate| {
            candidate.counters.placement_nanos > 0
                && candidate.counters.port_resolution_nanos > 0
                && candidate.counters.routing_nanos > 0
                && candidate.counters.scoring_nanos > 0
        }));
    }

    #[test]
    fn incremental_clearance_option_is_omitted_unless_enabled() {
        let defaults = serde_json::to_value(legacy()).unwrap();
        assert!(defaults.get("incrementalClearanceWidening").is_none());
        let enabled = LayoutOptions {
            incremental_clearance_widening: true,
            ..legacy()
        };
        assert_eq!(
            serde_json::to_value(enabled).unwrap()["incrementalClearanceWidening"],
            true
        );
    }

    #[test]
    fn cancelled_refinement_keeps_complete_geometry_and_rejects_stale_requests() {
        let snapshot = import_view(&fixture(), 20).unwrap();
        let next = refine_snapshot_until(
            &snapshot,
            snapshot.revision,
            snapshot.layout_version,
            4,
            Some(&|| true),
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(&next.boxes).unwrap(),
            serde_json::to_value(&snapshot.boxes).unwrap()
        );
        assert_eq!(
            serde_json::to_value(&next.routes).unwrap(),
            serde_json::to_value(&snapshot.routes).unwrap()
        );
        assert_eq!(next.revision, snapshot.revision);
        assert_eq!(next.layout_version, snapshot.layout_version + 1);
        let report = next.optimization.unwrap();
        assert!(report.interrupted);
        assert_eq!(report.candidates_evaluated, 1);
        assert!(refine_snapshot_until(
            &snapshot,
            snapshot.revision,
            snapshot.layout_version + 1,
            1,
            Some(&|| true)
        )
        .is_err());
    }

    #[test]
    fn placement_cancellation_returns_a_complete_nonworse_snapshot() {
        use std::cell::Cell;
        let snapshot = import_view(&dense_graph().to_string(), 100).unwrap();
        let checks = Cell::new(0);
        let stop = || {
            checks.set(checks.get() + 1);
            checks.get() >= 8
        };
        let next = arqlet_layout::search_placement_until(&snapshot, 200, &stop).unwrap();
        assert!(checks.get() >= 8);
        assert!(next.geometry_issues.is_empty());
        assert_eq!(next.routes.len(), snapshot.routes.len());
        let before =
            arqlet_layout::quality_with(&snapshot, &snapshot, &snapshot.options.objectives);
        let after = arqlet_layout::quality_with(&next, &snapshot, &snapshot.options.objectives);
        assert!(!arqlet_layout::better_by(
            &before,
            &after,
            &snapshot.options.objectives
        ));
    }

    #[test]
    fn native_zero_budget_is_reported_and_invalid_budget_rejected() {
        let snapshot = import_view(&fixture(), 20).unwrap();
        let mut request = serde_json::json!({"op":"refine", "snapshot":snapshot,
            "expectedRevision":snapshot.revision,"expectedLayoutVersion":snapshot.layout_version,"budgetMs":0});
        let result: serde_json::Value =
            serde_json::from_str(&dispatch(&request.to_string())).unwrap();
        assert_eq!(result["ok"], true);
        assert_eq!(result["snapshot"]["optimization"]["interrupted"], true);
        request["budgetMs"] = serde_json::json!(-1);
        let result: serde_json::Value =
            serde_json::from_str(&dispatch(&request.to_string())).unwrap();
        assert_eq!(result["ok"], false);
    }

    fn fixture() -> String {
        serde_json::json!({"nodes":[{"id":"root","kind":"directory","label":"root","parentId":null},{"id":"a","kind":"symbol","label":"A","parentId":"root"},{"id":"b","kind":"symbol","label":"B","parentId":"root"}],"edges":[{"id":"1","kind":"calls","source":"a","target":"b"},{"id":"2","kind":"calls","source":"b","target":"a"},{"id":"3","kind":"calls","source":"a","target":"a"},{"id":"4","kind":"calls","source":"a","target":"b"},{"id":"5","kind":"calls","source":"a","target":null}]}).to_string()
    }
    #[test]
    fn import_keeps_cycles_and_parallel_edges_but_omits_unresolved() {
        let s = import_view(&fixture(), 20).unwrap();
        assert_eq!(s.graph.edges.len(), 4);
        assert_eq!(s.routes.len(), 4);
        assert_eq!(s.omitted_unresolved_edges, 1);
        assert!(s.boxes.values().all(|r| r.x.is_finite() && r.width > 0.));
    }
    #[test]
    fn roundtrip_edit_and_stale_rejection() {
        let s = import_view(&fixture(), 20).unwrap();
        let s: Snapshot = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        let next = add_node(&s, 0, "a", "Added").unwrap();
        assert_eq!(next.revision, 1);
        assert_eq!(next.graph.nodes.len(), 4);
        assert!(add_node(&next, 0, "a", "Stale").is_err());
        assert_eq!(next.base_revision, Some(0));
    }
    /// Cyclic, multi-edge graph large enough that the parallel candidate split uses several threads.
    pub(crate) fn dense_graph() -> serde_json::Value {
        let nodes: Vec<_> = (0..16)
            .map(|i| serde_json::json!({"id":format!("n{i}"),"kind":"symbol","label":format!("N{i}"),"parentId":null}))
            .collect();
        let edges: Vec<_> = (0..16)
            .flat_map(|i| [(i * 7 + 3) % 16, (i * 5 + 1) % 16].map(|t| (i, t)))
            .enumerate()
            .map(|(k, (s, t))| serde_json::json!({"id":format!("e{k}"),"kind":"calls","source":format!("n{s}"),"target":format!("n{t}")}))
            .collect();
        serde_json::json!({"nodes":nodes,"edges":edges})
    }
    #[test]
    fn import_operation_matches_native_import() {
        let request = serde_json::json!({"op":"import","graph":serde_json::from_str::<serde_json::Value>(&fixture()).unwrap(),"limit":20});
        let response: serde_json::Value =
            serde_json::from_str(&dispatch(&request.to_string())).unwrap();
        assert_eq!(response["ok"], true);
        let direct = import_view(&fixture(), 20).unwrap();
        assert_eq!(
            response["snapshot"]["graph"],
            serde_json::to_value(&direct.graph).unwrap()
        );
        assert_eq!(
            response["snapshot"]["boxes"],
            serde_json::to_value(&direct.boxes).unwrap()
        );
        let missing = dispatch(r#"{"op":"import","graph":{"nodes":[],"edges":[]}}"#);
        assert!(missing.contains("\"ok\":false"));
    }
    #[test]
    fn refinement_is_identical_for_any_thread_count() {
        let s = import_view(&dense_graph().to_string(), 40).unwrap();
        let request = |threads: usize| {
            serde_json::json!({"op":"refine","snapshot":s,"expectedRevision":s.revision,"expectedLayoutVersion":s.layout_version,"threads":threads}).to_string()
        };
        let serial = dispatch(&request(1));
        assert!(serial.contains("\"ok\":true"));
        for threads in [2, 4, MAX_THREADS, 1000] {
            assert_eq!(dispatch(&request(threads)), serial, "threads = {threads}");
        }
    }
    #[test]
    fn stop_callback_that_never_fires_matches_unstopped_refinement() {
        let s = import_view(&dense_graph().to_string(), 40).unwrap();
        let unstopped =
            refine_snapshot_limited(&s, s.revision, s.layout_version, 4, None, None).unwrap();
        for threads in [1, 4] {
            let stopped =
                refine_snapshot_until(&s, s.revision, s.layout_version, threads, Some(&|| false))
                    .unwrap();
            assert_eq!(
                serde_json::to_string(&stopped).unwrap(),
                serde_json::to_string(&unstopped).unwrap(),
                "threads = {threads}"
            );
        }
    }

    #[test]
    fn published_improvements_strictly_decrease_and_end_at_the_result() {
        let s = import_view(&dense_graph().to_string(), 40).unwrap();
        let input_key = arqlet_layout::published_key(&s).unwrap();
        for threads in [1, 4] {
            let mut published: Vec<execution::Publication> = Vec::new();
            let (refined, _) = refine_snapshot_progressive(
                "",
                &s,
                s.revision,
                s.layout_version,
                threads,
                None,
                None,
                &mut |p: &execution::Publication| published.push(p.clone()),
            )
            .unwrap();
            // The fixture must actually improve, or the checks below would prove nothing.
            assert!(
                !published.is_empty(),
                "the fixture publishes at least one improvement"
            );
            for (k, p) in published.iter().enumerate() {
                assert_eq!(p.sequence, k + 1);
                assert!(p.key < input_key, "each publication improves on the input");
                assert_eq!(p.input.graph_revision, s.revision);
                if k > 0 {
                    assert!(p.key < published[k - 1].key, "keys strictly decrease");
                }
            }
            if let Some(last) = published.last() {
                assert_eq!(
                    serde_json::to_value(&last.snapshot.boxes).unwrap(),
                    serde_json::to_value(&refined.boxes).unwrap(),
                    "the last publication is the result (threads {threads})"
                );
                assert_eq!(
                    serde_json::to_value(&last.snapshot.routes).unwrap(),
                    serde_json::to_value(&refined.routes).unwrap()
                );
            }
        }
    }

    #[test]
    fn streaming_dispatch_hands_each_publication_over_before_the_response() {
        let s = import_view(&dense_graph().to_string(), 40).unwrap();
        let request = serde_json::json!({"op": "refineProgressive", "jobId": "job-7",
            "snapshot": s, "expectedRevision": s.revision, "expectedLayoutVersion": s.layout_version,
            "threads": 2});
        let mut messages: Vec<serde_json::Value> = Vec::new();
        let response = dispatch_streaming(&request.to_string(), &mut |m: &str| {
            messages.push(serde_json::from_str(m).unwrap());
        });
        let response: serde_json::Value = serde_json::from_str(&response).unwrap();
        assert_eq!(response["ok"], true);
        assert_eq!(response["jobId"], "job-7");
        assert!(
            !messages.is_empty(),
            "the fixture publishes at least one improvement"
        );
        for (k, m) in messages.iter().enumerate() {
            assert_eq!(m["publication"]["jobId"], "job-7");
            assert_eq!(m["publication"]["sequence"], k + 1);
            assert_eq!(m["publication"]["publicationVersion"], 4);
            assert_eq!(m["publication"]["kind"], "best");
            assert!(m["publication"]["archive"].is_array());
            assert_eq!(m["publication"]["score"]["qualityVersion"], 2);
            assert!(m["publication"]["score"]["hardViolations"].is_u64());
            assert!(m["publication"]["score"]["shadowTotal"].is_i64());
        }
        assert_eq!(
            messages.last().unwrap()["publication"]["snapshot"]["boxes"],
            response["snapshot"]["boxes"]
        );
        // Other operations keep their plain response.
        let plain = dispatch_streaming(
            &serde_json::json!({"op": "optionDefaults"}).to_string(),
            &mut |_: &str| panic!("only refineProgressive publishes"),
        );
        assert!(plain.contains("\"ok\":true"));
    }
    #[test]
    fn channel_routes_respect_containers_and_stay_orthogonal() {
        // workflow-dag: five stage containers hold most nodes. Edges between stages must pass around the foreign
        // stages through the corridors outside them; none may fall back to a diagonal or pass through a node.
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let graph: Graph = serde_json::from_str(
            &std::fs::read_to_string(root.join("benchmarks/inputs/workflow-dag.json")).unwrap(),
        )
        .unwrap();
        let mut s = import_graph_with(graph, 100, &previous_pipeline_options()).unwrap();
        s.options.routing_engine = RoutingEngine::Channel;
        let base = arqlet_layout::compute(&s.graph, None, &BTreeSet::new(), &s.options).unwrap();
        let drawn = base
            .graph
            .edges
            .iter()
            .filter(|e| e.target.is_some())
            .count();
        assert_eq!(base.routes.len(), drawn, "every drawn edge has a route");
        for route in &base.routes {
            for w in route.points.windows(2) {
                assert!(
                    (w[0].x - w[1].x).abs() < 1e-6 || (w[0].y - w[1].y).abs() < 1e-6,
                    "route {} has a diagonal segment",
                    route.id
                );
            }
        }
        assert!(
            base.routing_issues.is_empty(),
            "no route passes a node or a foreign container: {:?}",
            base.routing_issues.iter().take(3).collect::<Vec<_>>()
        );
    }

    #[test]
    fn extended_conflict_selection_removes_a_crossing_the_shared_selection_keeps() {
        // state-order: the default channel refinement keeps three crossing pairs; re-routing the crossing routes with a
        // crossing cost removes one, and the published key takes that candidate.
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let graph: Graph = serde_json::from_str(
            &std::fs::read_to_string(root.join("benchmarks/inputs/state-order.json")).unwrap(),
        )
        .unwrap();
        let mut s = import_graph_with(graph, 100, &previous_pipeline_options()).unwrap();
        s.options.routing_engine = RoutingEngine::Channel;
        let refine = |s: &Snapshot| {
            refine_snapshot_limited(s, s.revision, s.layout_version, 1, None, None).unwrap()
        };
        let plain = refine(&s);
        s.options.extended_conflict_selection = true;
        let extended = refine(&s);
        let crossings = |s: &Snapshot| s.optimization.as_ref().unwrap().after.routed_crossings;
        assert!(crossings(&extended) < crossings(&plain));
        assert_eq!(
            extended.optimization.as_ref().unwrap().strategy,
            "routing-extended"
        );
    }

    #[test]
    fn an_interrupted_extended_selection_keeps_a_complete_result() {
        let mut s = import_view(&dense_graph().to_string(), 40).unwrap();
        s.options.routing_engine = RoutingEngine::Channel;
        s.options.extended_conflict_selection = true;
        let (refined, report) = refine_snapshot_job(
            "",
            &s,
            s.revision,
            s.layout_version,
            1,
            Some(&|| true),
            None,
        )
        .unwrap();
        assert!(!report
            .completed
            .iter()
            .any(|c| c.strategy == "routing-extended"));
        let drawn: BTreeSet<&str> = refined
            .graph
            .edges
            .iter()
            .filter(|e| e.target.is_some())
            .map(|e| e.id.as_str())
            .collect();
        let routed: BTreeSet<&str> = refined.routes.iter().map(|r| r.id.as_str()).collect();
        assert!(drawn.is_subset(&routed), "every drawn edge keeps a route");
    }

    #[test]
    fn extended_conflict_selection_adds_a_candidate_and_is_off_by_default() {
        let mut s = import_view(&dense_graph().to_string(), 40).unwrap();
        s.options.routing_engine = RoutingEngine::Channel;
        let (plain, plain_report) =
            refine_snapshot_job("", &s, s.revision, s.layout_version, 1, None, None).unwrap();
        assert!(!plain_report
            .completed
            .iter()
            .any(|c| c.strategy == "routing-extended"));
        s.options.extended_conflict_selection = true;
        let (extended, extended_report) =
            refine_snapshot_job("", &s, s.revision, s.layout_version, 1, None, None).unwrap();
        assert!(extended_report
            .completed
            .iter()
            .any(|c| c.strategy == "routing-extended"));
        // The extra candidate is chosen by the published key like every other candidate.
        let key = |snapshot: &Snapshot| arqlet_layout::published_key(snapshot).unwrap();
        assert!(
            key(&extended) <= key(&plain),
            "the published key does not get worse"
        );
        // The option is serialized only when it is set, so default snapshots keep their bytes.
        let default_json =
            serde_json::to_string(&import_view(&dense_graph().to_string(), 40).unwrap().options)
                .unwrap();
        assert!(!default_json.contains("extendedConflictSelection"));
    }

    #[test]
    fn job_report_is_identical_for_any_thread_count_and_echoes_job_id() {
        // The channel router is the only engine with A* expansions; the default legacy engine adds none.
        let mut s = import_view(&dense_graph().to_string(), 40).unwrap();
        s.options.routing_engine = RoutingEngine::Channel;
        let run = |threads: usize| {
            let (refined, report) = refine_snapshot_job(
                "job-1",
                &s,
                s.revision,
                s.layout_version,
                threads,
                None,
                None,
            )
            .unwrap();
            (serde_json::to_string(&refined).unwrap(), report)
        };
        let (serial_geometry, serial_report) = run(1);
        for threads in [2, MAX_THREADS] {
            let (geometry, report) = run(threads);
            assert_eq!(geometry, serial_geometry, "threads = {threads}");
            assert_eq!(report.job_id, serial_report.job_id);
            assert_eq!(report.input, serial_report.input);
            assert_eq!(report.completed, serial_report.completed);
            assert_eq!(report.excluded, serial_report.excluded);
            assert_eq!(
                deterministic_work(&report.counters),
                deterministic_work(&serial_report.counters),
                "threads = {threads}"
            );
            assert_eq!(
                report
                    .candidate_work
                    .iter()
                    .map(|w| (&w.candidate, deterministic_work(&w.counters)))
                    .collect::<Vec<_>>(),
                serial_report
                    .candidate_work
                    .iter()
                    .map(|w| (&w.candidate, deterministic_work(&w.counters)))
                    .collect::<Vec<_>>(),
                "threads = {threads}"
            );
        }
        assert_eq!(serial_report.job_id, "job-1");
        assert_eq!(serial_report.input.graph_revision, s.revision);
        assert_eq!(serial_report.input.base_layout_version, s.layout_version);
        let counters = &serial_report.counters;
        assert_eq!(counters.candidates_started, counters.candidates_completed);
        assert_eq!(serial_report.completed.len(), counters.candidates_completed);
        assert!(counters.candidates_started > 0);
        assert!(counters.routing_rounds > 0);
        assert!(counters.astar_expansions > 0);
    }

    #[test]
    fn immediate_stop_starts_no_candidate_and_keeps_the_input_geometry() {
        let s = import_view(&dense_graph().to_string(), 40).unwrap();
        let (refined, report) = refine_snapshot_job(
            "",
            &s,
            s.revision,
            s.layout_version,
            4,
            Some(&|| true),
            None,
        )
        .unwrap();
        assert_eq!(report.counters, WorkCounters::default());
        assert!(report.completed.is_empty());
        assert_eq!(
            serde_json::to_value(&refined.boxes).unwrap(),
            serde_json::to_value(&s.boxes).unwrap()
        );
    }

    #[test]
    fn an_interrupted_routing_search_publishes_no_partial_routes() {
        let mut s = import_view(&dense_graph().to_string(), 40).unwrap();
        s.options.routing_engine = RoutingEngine::Channel;
        // The stop signal fires after a few checks, while routing candidates are still in progress.
        let checks = std::sync::atomic::AtomicUsize::new(0);
        let stop = || checks.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 3;
        let (refined, report) =
            refine_snapshot_job("", &s, s.revision, s.layout_version, 1, Some(&stop), None)
                .unwrap();
        assert!(report.counters.candidates_completed < report.counters.candidates_started);
        assert!(refined.optimization.as_ref().is_some_and(|r| r.interrupted));
        let drawn: BTreeSet<&str> = refined
            .graph
            .edges
            .iter()
            .filter(|e| e.target.is_some())
            .map(|e| e.id.as_str())
            .collect();
        let routed: BTreeSet<&str> = refined.routes.iter().map(|r| r.id.as_str()).collect();
        assert!(
            drawn.is_subset(&routed),
            "every drawn edge keeps a complete route"
        );
    }

    #[test]
    fn an_ordering_candidate_stopped_mid_construction_returns_no_snapshot() {
        let s = import_view(&dense_graph().to_string(), 40).unwrap();
        let mode = arqlet_layout::CANDIDATES[0].0;
        let (stopped, _) =
            arqlet_layout::candidate_until(&s.graph, mode, &s.options, &|| true).unwrap();
        assert!(stopped.is_none());
        let (finished, _) =
            arqlet_layout::candidate_until(&s.graph, mode, &s.options, &|| false).unwrap();
        assert!(finished.is_some());
        // With the channel router, the ordering candidate's own routing is counted.
        let mut channel = s.options.clone();
        channel.routing_engine = RoutingEngine::Channel;
        let (_, search) =
            arqlet_layout::candidate_until(&s.graph, mode, &channel, &|| false).unwrap();
        assert!(search.expansions > 0);
    }

    #[test]
    fn placement_search_re_routes_are_counted_in_the_report() {
        let mut s = import_view(&dense_graph().to_string(), 40).unwrap();
        s.options.routing_engine = RoutingEngine::Channel;
        let report = |s: &Snapshot| {
            refine_snapshot_job("", s, s.revision, s.layout_version, 1, None, None)
                .unwrap()
                .1
                .counters
        };
        let without = report(&s);
        s.options.placement_search = 20;
        let with = report(&s);
        assert!(with.placement_trials > 0);
        assert!(with.astar_expansions > without.astar_expansions);
        assert!(with.astar_searches > without.astar_searches);
        assert!(with.largest_astar_search > 0);
        assert!(with.largest_astar_search <= with.astar_expansions);
    }

    #[test]
    fn placement_search_counts_its_trials_in_the_report() {
        let mut s = import_view(&dense_graph().to_string(), 40).unwrap();
        s.options.placement_search = 20;
        let (_, report) =
            refine_snapshot_job("", &s, s.revision, s.layout_version, 1, None, None).unwrap();
        assert!(report.counters.placement_trials > 0);
        assert!(report.counters.placement_trials <= 20);
    }

    #[test]
    fn candidate_ids_count_repeated_strategies_in_configured_order() {
        let ids = candidate_ids(&[
            Job::Ordering(1),
            Job::Routing,
            Job::Ordering(1),
            Job::Ordering(2),
        ]);
        let names: Vec<_> = ids
            .iter()
            .map(|id| (id.strategy, id.parameter, id.occurrence))
            .collect();
        assert_eq!(
            names,
            vec![
                ("ordering", 1, 0),
                ("routing", 0, 0),
                ("ordering", 1, 1),
                ("ordering", 2, 0)
            ]
        );
    }

    /// Two edges between the same endpoints plus one edge in the opposite direction.
    fn parallel_graph() -> serde_json::Value {
        serde_json::json!({"nodes":[
            {"id":"a","kind":"symbol","label":"A","parentId":null},
            {"id":"b","kind":"symbol","label":"B","parentId":null}],
          "edges":[
            {"id":"e1","kind":"calls","source":"a","target":"b"},
            {"id":"e2","kind":"calls","source":"a","target":"b"},
            {"id":"e3","kind":"calls","source":"b","target":"a"}]})
    }
    #[test]
    fn measurement_updates_merge_and_labels_reserve_free_rectangles() {
        let initial = import_graph(serde_json::from_value(parallel_graph()).unwrap(), 10).unwrap();
        let first = measure_snapshot(
            &initial,
            initial.revision,
            initial.layout_version,
            BTreeMap::from([(
                "a".into(),
                NodeSize {
                    width: 240.,
                    height: 70.,
                },
            )]),
        )
        .unwrap();
        let second = measure_snapshot(
            &first,
            first.revision,
            first.layout_version,
            BTreeMap::from([(
                "b".into(),
                NodeSize {
                    width: 220.,
                    height: 60.,
                },
            )]),
        )
        .unwrap();
        assert_eq!(second.boxes["a"].width, 240.);
        assert_eq!(second.boxes["b"].width, 220.);
        let labelled = configure_snapshot(
            &second,
            second.revision,
            second.layout_version,
            &serde_json::json!({"edgeLabels":{"e1":{"text":"calls","width":48,"height":22}},
                "portLabels":{"auto:e1:source":{"text":"out","width":32,"height":22}}}),
        )
        .unwrap();
        assert_eq!(labelled.labels.len(), 2);
        for label in &labelled.labels {
            for route in &labelled.routes {
                assert!(!arqlet_routing::hits(route, &label.bounds));
            }
            for rect in labelled.boxes.values() {
                assert!(
                    label.bounds.x >= rect.x + rect.width
                        || label.bounds.x + label.bounds.width <= rect.x
                        || label.bounds.y >= rect.y + rect.height
                        || label.bounds.y + label.bounds.height <= rect.y
                );
            }
        }
        assert!(configure_snapshot(
            &second,
            second.revision,
            second.layout_version,
            &serde_json::json!({"edgeLabels":{"e1":{"text":"bad","width":-1,"height":22}}})
        )
        .is_err());
    }
    #[test]
    fn bundling_preserves_explicit_port_contracts() {
        let mut graph: Graph = serde_json::from_value(parallel_graph()).unwrap();
        graph.ports.push(Port {
            id: "out".into(),
            node_id: "a".into(),
            side: PortSide::Bottom,
            offset: 0.3,
            row: None,
            forwards: Vec::new(),
        });
        graph.edge_ports.push(EdgePorts {
            edge_id: "e2".into(),
            source_port: Some("out".into()),
            target_port: None,
            ..Default::default()
        });
        let snapshot = import_graph(graph, 10).unwrap();
        let bundled = configure_snapshot(
            &snapshot,
            snapshot.revision,
            snapshot.layout_version,
            &serde_json::json!({"bundling":"complete"}),
        )
        .unwrap();
        assert!(bundled.routes.iter().all(|r| r.bundle_of.is_none()));
        let port = bundled
            .resolved_ports
            .iter()
            .find(|p| p.id == "out")
            .unwrap();
        let route = bundled.routes.iter().find(|r| r.id == "e2").unwrap();
        assert_eq!(route.points[0].x, port.position.x);
        assert_eq!(route.points[0].y, port.position.y);
    }
    #[test]
    fn config_sets_are_strict_and_preserve_measurements_and_geometry() {
        let initial = import_graph(serde_json::from_value(parallel_graph()).unwrap(), 10).unwrap();
        let measured = measure_snapshot(
            &initial,
            initial.revision,
            initial.layout_version,
            BTreeMap::from([(
                "a".into(),
                NodeSize {
                    width: 240.,
                    height: 70.,
                },
            )]),
        )
        .unwrap();
        let mut config = ConfigSet::from_options("test".into(), &measured.options);
        config.appearance.as_mut().unwrap().show_ports = false;
        let apply = |value: serde_json::Value| {
            configure_snapshot(
                &measured,
                measured.revision,
                measured.layout_version,
                &serde_json::json!({"configSet":value}),
            )
        };
        let value = serde_json::to_value(&config).unwrap();
        let changed = apply(value.clone()).unwrap();
        assert!(!changed.options.appearance.show_ports);
        assert_eq!(changed.options.node_sizes, measured.options.node_sizes);
        assert_eq!(
            serde_json::to_value(&changed.routes).unwrap(),
            serde_json::to_value(&measured.routes).unwrap()
        );
        assert_eq!(
            ConfigSet::from_options("test".into(), &changed.options),
            config
        );
        for (path, bad) in [
            ("schemaVersion", serde_json::json!(2)),
            ("unknown", serde_json::json!(true)),
        ] {
            let mut v = value.clone();
            v[path] = bad;
            assert!(apply(v).is_err());
        }
        let mut v = value.clone();
        v["routing"]["style"] = serde_json::json!("curved");
        assert!(apply(v).is_err());
        let mut v = value.clone();
        v["layout"]["algorithm"] = serde_json::json!("sequence");
        assert!(apply(v).is_err());
        let mut v = value.clone();
        v["layout"]["candidates"] = serde_json::json!([1, 1]);
        assert!(apply(v).is_err());
    }
    #[test]
    fn complete_bundling_shares_one_route_with_weight() {
        let mut graph: Graph = serde_json::from_value(parallel_graph()).unwrap();
        graph.default_direction = DirectionConstraint::Fixed(Orientation::Lr);
        let snapshot = import_graph(graph, 10).unwrap();
        let options = LayoutOptions {
            bundling: Bundling::Complete,
            ..legacy()
        };
        let bundled = configure_snapshot(
            &snapshot,
            snapshot.revision,
            snapshot.layout_version,
            &serde_json::json!({"bundling": "complete"}),
        )
        .unwrap();
        assert_eq!(bundled.options, options);
        let leader = bundled.routes.iter().find(|r| r.id == "e1").unwrap();
        let member = bundled.routes.iter().find(|r| r.id == "e2").unwrap();
        assert_eq!(leader.weight, 2);
        assert!(leader.bundle_of.is_none());
        assert_eq!(member.bundle_of.as_deref(), Some("e1"));
        assert_eq!(member.points.len(), leader.points.len());
        // The reverse edge is a different direction and is not bundled.
        let reverse = bundled.routes.iter().find(|r| r.id == "e3").unwrap();
        assert_eq!(reverse.weight, 1);
        assert!(reverse.bundle_of.is_none());
        // Drawn-route metrics do not count members separately.
        let quality = arqlet_layout::quality(&bundled, &bundled);
        assert_eq!(quality.shared_route_pairs, 0);
    }
    /// Bundle members must end where their leader's drawn route ends, both after layout and after
    /// the routing-only refinement, which recomputes ports.
    #[test]
    fn bundle_members_share_the_leader_endpoints_after_layout_and_refinement() {
        let mut graph: Graph = serde_json::from_value(parallel_graph()).unwrap();
        graph.default_direction = DirectionConstraint::Fixed(Orientation::Lr);
        let snapshot = import_graph(graph, 10).unwrap();
        let bundled = configure_snapshot(
            &snapshot,
            snapshot.revision,
            snapshot.layout_version,
            &serde_json::json!({"bundling": "complete"}),
        )
        .unwrap();
        let refined = refine_snapshot(&bundled, bundled.revision, bundled.layout_version).unwrap();
        for snap in [&bundled, &refined] {
            let position = |edge: &str, endpoint: &str| {
                snap.resolved_ports
                    .iter()
                    .find(|p| p.edge_id == edge && p.endpoint == endpoint)
                    .unwrap()
                    .position
                    .clone()
            };
            for endpoint in ["source", "target"] {
                let (leader, member) = (position("e1", endpoint), position("e2", endpoint));
                assert_eq!(
                    (leader.x, leader.y),
                    (member.x, member.y),
                    "{endpoint} port of member differs"
                );
            }
            let leader_route = snap.routes.iter().find(|r| r.id == "e1").unwrap();
            assert_eq!(leader_route.points[0].y, position("e1", "source").y);
        }
    }
    /// A hub with many incoming edges, the case in the exported view where arrowheads piled up.
    fn hub_snapshot(sources: usize) -> Snapshot {
        let mut nodes =
            vec![serde_json::json!({"id":"hub","kind":"symbol","label":"Hub","parentId":null})];
        let mut edges = Vec::new();
        for i in 0..sources {
            nodes.push(serde_json::json!({"id":format!("s{i}"),"kind":"symbol","label":format!("S{i}"),"parentId":null}));
            edges.push(serde_json::json!({"id":format!("e{i}"),"kind":"calls","source":format!("s{i}"),"target":"hub"}));
        }
        let graph: Graph = serde_json::from_value(serde_json::json!({
            "defaultDirection":"lr","nodes":nodes,"edges":edges}))
        .unwrap();
        import_graph(graph, 100).unwrap()
    }
    #[test]
    fn port_spacing_grows_nodes_until_every_side_has_room() {
        let base = hub_snapshot(12);
        // Spacing 20 needs 11 slots × 20 = 220 along the busiest side, wider than the default 180.
        let spaced = configure_snapshot(
            &base,
            base.revision,
            base.layout_version,
            &serde_json::json!({"minPortSpacing": 20}),
        )
        .unwrap();
        let hub = spaced.boxes["hub"].clone();
        assert!(
            hub.width >= 220. - 1e-6 || hub.height >= 220. - 1e-6,
            "hub {hub:?} was not grown for its ports"
        );
        // Ports on each side of the hub keep at least the requested spacing.
        for side in [
            PortSide::Left,
            PortSide::Right,
            PortSide::Top,
            PortSide::Bottom,
        ] {
            let mut along: Vec<f64> = spaced
                .resolved_ports
                .iter()
                .filter(|p| p.node_id == "hub" && p.side == side)
                .map(|p| {
                    if matches!(side, PortSide::Left | PortSide::Right) {
                        p.position.y
                    } else {
                        p.position.x
                    }
                })
                .collect();
            along.stable_sort_by(f64::total_cmp);
            for pair in along.windows(2) {
                assert!(
                    pair[1] - pair[0] >= 20. - 1e-6,
                    "{side:?} ports too close: {pair:?}"
                );
            }
        }
        assert!(!spaced
            .routing_issues
            .iter()
            .any(|i| i.contains("nicht erreichbar")));
        assert!(
            base.boxes["hub"].height >= 54.,
            "the hierarchical pipeline must retain the prototype minimum size"
        );
    }
    #[test]
    fn placement_grid_puts_boxes_and_positions_on_grid_lines() {
        let base = hub_snapshot(6);
        let gridded = configure_snapshot(
            &base,
            base.revision,
            base.layout_version,
            &serde_json::json!({"placementGrid": 8}),
        )
        .unwrap();
        assert!(gridded.options.layered_construction);
        for rect in gridded.boxes.values() {
            for v in [rect.x, rect.y, rect.width, rect.height] {
                assert!(
                    ((v / 8.).round() * 8. - v).abs() < 1e-9,
                    "{v} is off the grid"
                );
            }
        }
    }
    /// Free positioning must keep containers' padding and header: the slide once let a child touch the
    /// container's far edge, which made every candidate invalid.
    #[test]
    fn free_placement_keeps_container_geometry_valid() {
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        for (c, container) in ["left", "right"].iter().enumerate() {
            nodes.push(serde_json::json!({"id":container,"kind":"container","label":container,"parentId":null}));
            for i in 0..3 {
                nodes.push(serde_json::json!({"id":format!("{container}{i}"),"kind":"symbol","label":format!("n{c}{i}"),"parentId":container}));
            }
        }
        for i in 0..3 {
            edges.push(serde_json::json!({"id":format!("e{i}"),"kind":"calls","source":format!("left{i}"),"target":format!("right{}", 2 - i)}));
        }
        let graph: Graph = serde_json::from_value(serde_json::json!({
            "defaultDirection":"lr","containerDirections":{"left":"tb","right":"tb"},
            "nodes":nodes,"edges":edges}))
        .unwrap();
        let base = import_graph(graph, 20).unwrap();
        let slid = configure_snapshot(
            &base,
            base.revision,
            base.layout_version,
            &serde_json::json!({"freePlacement": true}),
        )
        .unwrap();
        assert!(
            slid.geometry_issues.is_empty(),
            "{:?}",
            slid.geometry_issues
        );
        let refined = refine_snapshot(&slid, slid.revision, slid.layout_version);
        assert!(refined.is_ok(), "{:?}", refined.err());
    }
    /// The placement search is a refinement candidate: its result must keep valid geometry and must
    /// never be worse than the view it started from under the configured objectives.
    #[test]
    fn placement_search_keeps_geometry_and_is_never_worse() {
        let base = import_view(&dense_graph().to_string(), 40).unwrap();
        let searched = configure_snapshot(
            &base,
            base.revision,
            base.layout_version,
            &serde_json::json!({"placementSearch": 60}),
        )
        .unwrap();
        assert!(searched
            .layout_diagnostics
            .iter()
            .any(|message| message.contains("placementSearch")));
        let refined =
            refine_snapshot(&searched, searched.revision, searched.layout_version).unwrap();
        assert!(
            refined.geometry_issues.is_empty(),
            "{:?}",
            refined.geometry_issues
        );
        let report = refined.optimization.as_ref().unwrap();
        assert!(
            !arqlet_layout::better_by(&report.before, &report.after, &refined.options.objectives),
            "refinement made the view worse"
        );
    }
    /// With a placement grid, the placement search may only move nodes onto grid lines.
    #[test]
    fn placement_search_respects_the_placement_grid() {
        let base = import_view(&dense_graph().to_string(), 40).unwrap();
        let gridded = configure_snapshot(
            &base,
            base.revision,
            base.layout_version,
            &serde_json::json!({"placementGrid": 8, "placementSearch": 80}),
        )
        .unwrap();
        assert!(gridded.options.layered_construction);
        assert!(gridded
            .layout_diagnostics
            .iter()
            .any(|message| message.contains("placementGrid")));
        let refined = refine_snapshot(&gridded, gridded.revision, gridded.layout_version).unwrap();
        assert!(
            refined.geometry_issues.is_empty(),
            "{:?}",
            refined.geometry_issues
        );
        for rect in refined.boxes.values() {
            for v in [rect.x, rect.y] {
                assert!(
                    ((v / 8.).round() * 8. - v).abs() < 1e-9,
                    "{v} is off the grid"
                );
            }
        }
    }
    #[test]
    fn default_options_are_omitted_from_serialized_snapshot() {
        // The public default (single pass, ADR 0016), not this module's `legacy` import.
        let snapshot = super::import_view(&fixture(), 20).unwrap();
        let json = serde_json::to_value(&snapshot).unwrap();
        assert!(json.get("options").is_none());
        assert!(serde_json::to_value(&snapshot.routes[0])
            .unwrap()
            .get("weight")
            .is_none());
    }
    #[test]
    fn configure_changes_candidates_and_advances_layout_version() {
        let snapshot = import_view(&fixture(), 20).unwrap();
        let fast = configure_snapshot(
            &snapshot,
            snapshot.revision,
            snapshot.layout_version,
            &serde_json::json!({"preset": "fast"}),
        )
        .unwrap();
        assert_eq!(fast.options.candidates, vec![1]);
        assert_eq!(fast.layout_version, snapshot.layout_version + 1);
        assert_eq!(fast.revision, snapshot.revision);
        let refined = refine_snapshot(&fast, fast.revision, fast.layout_version).unwrap();
        // Baseline, ordering, routing candidate, and one global routing round.
        assert_eq!(refined.optimization.unwrap().candidates_evaluated, 4);
        assert!(
            configure_snapshot(&snapshot, snapshot.revision, 99, &serde_json::json!({})).is_err()
        );
        assert!(configure_snapshot(
            &snapshot,
            snapshot.revision,
            snapshot.layout_version,
            &serde_json::json!({"preset": "unknown"})
        )
        .is_err());
    }
    #[test]
    fn shortest_direction_picks_the_smaller_end_to_end_sum() {
        let mut graph: Graph = serde_json::from_value(parallel_graph()).unwrap();
        graph.default_direction = DirectionConstraint::Free;
        graph.default_strategy = StrategyConstraint::Fixed(LayoutStrategy::Shortest);
        let snapshot = import_graph(graph, 10).unwrap();
        // Both layouts are valid; the chosen one must not have a longer end-to-end sum than the other. The candidates of a
        // free direction keep channels at least the layer gap wide (`channelsByDemand` narrows only fixed flows), so they
        // are compared with fixed directions laid out the same way.
        let wide = arqlet_model::LayoutOptions {
            channels_by_demand: false,
            ..Default::default()
        };
        let mut lr: Graph = serde_json::from_value(parallel_graph()).unwrap();
        lr.default_direction = DirectionConstraint::Fixed(Orientation::Lr);
        let lr_snapshot = import_graph_with(lr, 10, &wide).unwrap();
        let mut tb: Graph = serde_json::from_value(parallel_graph()).unwrap();
        tb.default_direction = DirectionConstraint::Fixed(Orientation::Tb);
        let tb_snapshot = import_graph_with(tb, 10, &wide).unwrap();
        let span = |s: &Snapshot| {
            let c = |id: &str| {
                (
                    s.boxes[id].x + s.boxes[id].width / 2.,
                    s.boxes[id].y + s.boxes[id].height / 2.,
                )
            };
            let (a, b) = (c("a"), c("b"));
            (a.0 - b.0).p_hypot(a.1 - b.1)
        };
        assert!((span(&snapshot) - span(&lr_snapshot).min(span(&tb_snapshot))).abs() < 1e-9);
    }
    #[test]
    fn measured_node_sizes_change_geometry_and_reject_unknown_nodes() {
        let snapshot = import_view(&fixture(), 20).unwrap();
        let measured = measure_snapshot(
            &snapshot,
            snapshot.revision,
            snapshot.layout_version,
            BTreeMap::from([(
                "a".to_string(),
                NodeSize {
                    width: 400.,
                    height: 90.,
                },
            )]),
        )
        .unwrap();
        assert_eq!(measured.boxes["a"].width, 400.);
        assert_eq!(measured.boxes["a"].height, 90.);
        assert_eq!(measured.layout_version, snapshot.layout_version + 1);
        assert!(measure_snapshot(
            &snapshot,
            snapshot.revision,
            snapshot.layout_version,
            BTreeMap::from([(
                "missing".to_string(),
                NodeSize {
                    width: 1.,
                    height: 1.
                }
            )])
        )
        .is_err());
        assert!(measure_snapshot(
            &snapshot,
            snapshot.revision,
            snapshot.layout_version,
            BTreeMap::from([(
                "a".to_string(),
                NodeSize {
                    width: 0.,
                    height: 1.
                }
            )])
        )
        .is_err());
    }
    fn geometry_of(snapshot: &Snapshot) -> String {
        serde_json::to_string(&(&snapshot.boxes, &snapshot.routes)).unwrap()
    }
    fn contour(width: f64, height: f64, revision: u64) -> BTreeMap<String, Measurement> {
        BTreeMap::from([(
            "a".to_string(),
            Measurement {
                contour: Contour::Rect { width, height },
                geometry_revision: revision,
            },
        )])
    }
    #[test]
    fn a_measurement_that_changes_nothing_does_not_lay_out_again() {
        let snapshot = import_view(&fixture(), 20).unwrap();
        let (w, h) = (snapshot.boxes["a"].width, snapshot.boxes["a"].height);
        // The size the layout already gave the node, reported with a revision: recorded, not laid out.
        let same = measure_contours(
            &snapshot,
            snapshot.revision,
            snapshot.layout_version,
            contour(w, h, 1),
        )
        .unwrap();
        assert_eq!(same.layout_version, snapshot.layout_version);
        assert_eq!(geometry_of(&same), geometry_of(&snapshot));
        assert_eq!(same.options.geometry_revisions["a"], 1);
        assert!(same.options.node_sizes.is_empty());
        // The same size again with a newer revision, and a change within the tolerance: still no layout.
        let again =
            measure_contours(&same, same.revision, same.layout_version, contour(w, h, 2)).unwrap();
        assert_eq!(again.layout_version, snapshot.layout_version);
        assert_eq!(again.options.geometry_revisions["a"], 2);
        let near = measure_contours(
            &again,
            again.revision,
            again.layout_version,
            contour(w + MEASURE_TOLERANCE, h, 3),
        )
        .unwrap();
        assert_eq!(near.layout_version, snapshot.layout_version);
        assert!(near.options.node_sizes.is_empty());
        // A change beyond the tolerance lays out, and a late report is still refused.
        let grown = measure_contours(
            &near,
            near.revision,
            near.layout_version,
            contour(w + MEASURE_TOLERANCE + 1., h, 4),
        )
        .unwrap();
        assert_eq!(grown.layout_version, snapshot.layout_version + 1);
        assert_eq!(grown.boxes["a"].width, w + MEASURE_TOLERANCE + 1.);
        assert!(measure_contours(
            &grown,
            grown.revision,
            grown.layout_version,
            contour(w, h, 3)
        )
        .unwrap_err()
        .contains("Stale measurement"));
    }
    /// A pin or a requested size lays out only the node's area and the containers above it, and routes only the edges the change
    /// touches. The boxes are those a complete layout gives with the same options. The routes may differ from a complete
    /// routing, but they must be as valid (no more node hits or overlaps), and the routes of edges the change does not touch
    /// stay as they were.
    #[test]
    fn a_local_edit_places_like_a_complete_layout_and_routes_validly() {
        let mut fewer = false;
        for path in [
            "../../examples/fixtures/structure/nested.json",
            "../../examples/fixtures/structure/container.json",
            "../../examples/fixtures/structure/portfolio-nested.json",
        ] {
            let text = std::fs::read_to_string(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path),
            )
            .unwrap();
            let base = import_previous_view(&text, 200).unwrap();
            let leaves: Vec<String> = base
                .graph
                .nodes
                .iter()
                .filter(|n| {
                    !base
                        .graph
                        .nodes
                        .iter()
                        .any(|c| c.parent_id.as_deref() == Some(n.id.as_str()))
                })
                .map(|n| n.id.clone())
                .collect();
            for id in leaves {
                let at = base.boxes[&id].clone();
                let mut options = base.options.clone();
                options.pins.insert(
                    id.clone(),
                    Point {
                        x: at.x + 30.,
                        y: at.y + 10.,
                    },
                );
                options.node_sizes.insert(
                    id.clone(),
                    NodeSize {
                        width: at.width + 20.,
                        height: at.height,
                    },
                );
                let local = recompute_with(&base, &options).unwrap();
                let complete = recompute_layout(&base, &options, None).unwrap();
                let boxes_of = |s: &Snapshot| serde_json::to_string(&s.boxes).unwrap();
                assert_eq!(boxes_of(&local), boxes_of(&complete), "{path}: {id}");
                let hard = |s: &Snapshot| {
                    let m = arqlet_scene::metrics::measure(&arqlet_layout::published_drawing(s))
                        .unwrap();
                    m.line_node_hits
                        + m.container_traversals
                        + m.sibling_overlaps
                        + m.cross_branch_overlaps
                };
                assert!(
                    hard(&local) <= hard(&complete),
                    "{path}: {id}: {} against {}",
                    hard(&local),
                    hard(&complete)
                );
                let same_as_base = |s: &Snapshot| {
                    s.routes
                        .iter()
                        .filter(|r| {
                            base.routes.iter().find(|b| b.id == r.id).is_some_and(|b| {
                                serde_json::to_string(&b.points).unwrap()
                                    == serde_json::to_string(&r.points).unwrap()
                            })
                        })
                        .count()
                };
                assert!(
                    same_as_base(&local) >= same_as_base(&complete),
                    "{path}: {id}"
                );
                assert!(
                    local.recomputed_containers.len() <= complete.recomputed_containers.len(),
                    "{path}: {id}"
                );
                fewer |= local.recomputed_containers.len() < complete.recomputed_containers.len();
            }
        }
        assert!(
            fewer,
            "a local edit never laid out fewer areas than a complete layout"
        );
    }
    /// The contract of a local edit (it may differ from a complete layout): it never leaves the drawing with more routes through
    /// nodes than it had, or than a complete layout with the same options has; the routes of edges the edit does not touch stay
    /// as they were; and the same edit on the same drawing gives the same result.
    #[test]
    fn a_local_edit_never_leaves_the_drawing_worse_and_is_deterministic() {
        for path in [
            "../../examples/fixtures/congestion-trap.json",
            "../../examples/fixtures/structure/nested.json",
            "../../examples/fixtures/structure/portfolio-nested.json",
        ] {
            let text = std::fs::read_to_string(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path),
            )
            .unwrap();
            let base = import_previous_view(&text, 200).unwrap();
            let hitting = |s: &Snapshot| {
                arqlet_routing::routes_hitting_nodes(
                    &s.graph,
                    &arqlet_layout::absolute_all(&s.graph, &s.boxes),
                    &s.routes,
                    arqlet_routing::Params::default(),
                )
            };
            let leaves: Vec<String> = base
                .graph
                .nodes
                .iter()
                .filter(|n| {
                    !base
                        .graph
                        .nodes
                        .iter()
                        .any(|c| c.parent_id.as_deref() == Some(n.id.as_str()))
                })
                .map(|n| n.id.clone())
                .collect();
            for id in leaves {
                let at = base.boxes[&id].clone();
                for grow in [40., 600.] {
                    let mut options = base.options.clone();
                    options.node_sizes.insert(
                        id.clone(),
                        NodeSize {
                            width: at.width + grow,
                            height: at.height,
                        },
                    );
                    let local = recompute_with(&base, &options).unwrap();
                    let again = recompute_with(&base, &options).unwrap();
                    assert_eq!(
                        geometry_of(&local),
                        geometry_of(&again),
                        "{path}: {id}: deterministic"
                    );
                    let complete = recompute_layout(&base, &options, None).unwrap();
                    assert!(
                        hitting(&local) <= hitting(&base).max(hitting(&complete)),
                        "{path}: {id} +{grow}: {} routes through nodes, base {}, complete {}",
                        hitting(&local),
                        hitting(&base),
                        hitting(&complete)
                    );
                    let same = |s: &Snapshot| {
                        s.routes
                            .iter()
                            .filter(|r| {
                                base.routes.iter().find(|b| b.id == r.id).is_some_and(|b| {
                                    serde_json::to_string(&b.points).unwrap()
                                        == serde_json::to_string(&r.points).unwrap()
                                })
                            })
                            .count()
                    };
                    assert!(
                        same(&local) >= same(&complete),
                        "{path}: {id} +{grow}: {} routes kept, a complete layout keeps {}",
                        same(&local),
                        same(&complete)
                    );
                }
            }
        }
    }
    /// The report of a local edit says what was kept and made again; a complete layout and a refined result carry none; a new node
    /// is a local edit too (its edge has no earlier route, every other route is kept or carried).
    #[test]
    fn the_report_of_a_local_edit_counts_the_routes_and_a_new_node_is_local() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../examples/fixtures/structure/portfolio-nested.json"),
        )
        .unwrap();
        let base = import_view(&text, 200).unwrap();
        assert!(
            base.edit_report.is_none(),
            "a complete layout has no report"
        );
        let leaf = base
            .graph
            .nodes
            .iter()
            .find(|n| {
                !base
                    .graph
                    .nodes
                    .iter()
                    .any(|c| c.parent_id.as_deref() == Some(n.id.as_str()))
            })
            .unwrap()
            .id
            .clone();
        let at = base.boxes[&leaf].clone();
        let mut options = base.options.clone();
        options.node_sizes.insert(
            leaf.clone(),
            NodeSize {
                width: at.width + 40.,
                height: at.height,
            },
        );
        let edited = recompute_with(&base, &options).unwrap();
        let report = edited
            .edit_report
            .clone()
            .expect("a local edit reports its work");
        assert_eq!(
            report.routes_kept + report.routes_rerouted,
            edited
                .routes
                .iter()
                .filter(|r| r.bundle_of.is_none())
                .count()
        );
        assert!(report.routes_kept > 0, "{report:?}");
        assert!(
            report.routes_through_nodes
                <= report
                    .routes_through_nodes_before
                    .max(report.routes_through_nodes)
        );
        // A new node: the report exists, the new edge is routed, the others are kept or carried.
        let added = add_node(&base, base.revision, &leaf, "Added").unwrap();
        let report = added
            .edit_report
            .clone()
            .expect("adding a node is a local edit");
        assert!(
            report.routes_rerouted >= 1 && report.routes_kept > 0,
            "{report:?}"
        );
        assert_eq!(added.graph.nodes.len(), base.graph.nodes.len() + 1);
        // A refinement does not carry the report of the edit.
        let refined =
            refine_snapshot_with(&edited, edited.revision, edited.layout_version, 1).unwrap();
        assert!(refined.edit_report.is_none());
    }
    #[test]
    fn appearance_and_labels_do_not_change_the_layout_identity() {
        let snapshot = import_view(&fixture(), 20).unwrap();
        let mut options = snapshot.options.clone();
        options.config_id = Some("labelled@1".to_string());
        let relabelled = recompute_with(&snapshot, &options).unwrap();
        assert_eq!(geometry_of(&relabelled), geometry_of(&snapshot));
    }
    #[test]
    fn objective_order_decides_the_refinement_choice() {
        let snapshot = import_view(&fixture(), 20).unwrap();
        // A: shorter but one routed crossing. B: longer and crossing-free.
        let base = arqlet_layout::quality(&snapshot, &snapshot);
        let mut a = base.clone();
        a.route_length = 10.;
        a.routed_crossings = 1;
        let mut b = base;
        b.route_length = 100.;
        b.routed_crossings = 0;
        // Default order: crossings come first, so B wins.
        assert!(arqlet_layout::better_by(
            &b,
            &a,
            &arqlet_model::DEFAULT_OBJECTIVES
        ));
        assert!(!arqlet_layout::better_by(
            &a,
            &b,
            &arqlet_model::DEFAULT_OBJECTIVES
        ));
        // Length first reverses the decision for the same two layouts.
        let length_first = [Objective::Cost, Objective::RoutedCrossings];
        assert!(arqlet_layout::better_by(&a, &b, &length_first));
    }
    /// Every preset in the repository is a strict config set, applies, and names itself `<id>@<version>`.
    #[test]
    fn shipped_presets_parse_apply_and_are_named() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../benchmarks/presets");
        let mut seen = 0;
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let preset: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            let id = preset["id"].as_str().unwrap();
            let version = preset["version"].as_u64().unwrap();
            let mut options = legacy();
            let config: ConfigSet = serde_json::from_value(preset["configSet"].clone())
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            config
                .apply(&mut options)
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            assert_eq!(options.config_id, Some(format!("{id}@{version}")));
            assert!(preset["graph"]["defaultDirection"].is_string());
            assert!(preset["budgetMs"].is_u64() && preset["refine"].is_boolean());
            seen += 1;
        }
        assert_eq!(seen, 5);
    }
    /// The engine's quality counts are the shared metrics in their own units: routed crossings are crossing pairs
    /// plus shared-endpoint pairs, and edge-node hits are line-node hits plus foreign container traversals.
    /// This pins that correspondence, so either side changing alone fails here.
    #[test]
    fn engine_counts_are_the_shared_metrics_in_their_units() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../packages/viewer/fixtures/state-tcp.snapshot.json");
        let snapshot: Snapshot =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let quality =
            arqlet_layout::quality_with(&snapshot, &snapshot, &arqlet_model::DEFAULT_OBJECTIVES);
        let measured = arqlet_scene::metrics::measure(&drawing_of(&snapshot)).unwrap();
        assert_eq!(
            quality.edge_node_hits,
            measured.line_node_hits + measured.container_traversals
        );
        assert_eq!(
            quality.routed_crossings,
            measured.crossing_pairs + measured.shared_endpoint_crossing_pairs
        );
    }

    /// Absolute geometry of a snapshot for the shared metrics (the same mapping as benchmarks/profile_runner.py).
    fn drawing_of(snapshot: &Snapshot) -> arqlet_scene::metrics::Drawing {
        let parents: BTreeMap<&str, Option<&str>> = snapshot
            .graph
            .nodes
            .iter()
            .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
            .collect();
        let containers: BTreeSet<&str> = parents.values().flatten().copied().collect();
        let absolute = |id: &str| {
            let mut rect = snapshot.boxes[id].clone();
            let mut parent = parents[id];
            while let Some(p) = parent {
                rect.x += snapshot.boxes[p].x;
                rect.y += snapshot.boxes[p].y;
                parent = parents[p];
            }
            rect
        };
        let nodes = snapshot
            .graph
            .nodes
            .iter()
            .map(|n| {
                let rect = absolute(&n.id);
                arqlet_scene::metrics::DrawNode {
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
        let routes: BTreeMap<&str, &Route> =
            snapshot.routes.iter().map(|r| (r.id.as_str(), r)).collect();
        let port = |edge: &str, endpoint: &str| {
            snapshot
                .resolved_ports
                .iter()
                .find(|p| p.edge_id == edge && p.endpoint == endpoint)
                .map(|p| p.id.clone())
        };
        let edges = snapshot
            .graph
            .edges
            .iter()
            .filter(|e| e.target.is_some())
            .filter_map(|e| {
                let route = routes.get(e.id.as_str())?;
                if route.bundle_of.is_some() {
                    return None;
                }
                Some(arqlet_scene::metrics::DrawEdge {
                    id: e.id.clone(),
                    source: e.source.clone(),
                    target: e.target.clone()?,
                    points: route.points.clone(),
                    source_port: port(&e.id, "source"),
                    target_port: port(&e.id, "target"),
                    bundle_id: None,
                })
            })
            .collect();
        arqlet_scene::metrics::Drawing {
            nodes,
            edges,
            track_spacing: arqlet_scene::metrics::DEFAULT_TRACK_SPACING,
            buses: Vec::new(),
        }
    }
    /// A stopped refinement says why: the work budget, the time budget, or nothing when it completed.
    #[test]
    fn stop_reason_names_what_stopped_the_refinement() {
        let imported = import_view(&fixture(), 20).unwrap();
        let reason = |s: &Snapshot| s.optimization.as_ref().unwrap().stop_reason;
        let complete =
            refine_snapshot(&imported, imported.revision, imported.layout_version).unwrap();
        assert_eq!(reason(&complete), None);
        let work = refine_snapshot_limited(
            &imported,
            imported.revision,
            imported.layout_version,
            1,
            None,
            Some(1),
        )
        .unwrap();
        assert_eq!(reason(&work), Some(arqlet_model::StopReason::WorkBudget));
        let time = refine_request(
            &imported,
            imported.revision,
            imported.layout_version,
            1,
            Some(&serde_json::json!(0)),
            None,
        )
        .unwrap();
        assert_eq!(reason(&time), Some(arqlet_model::StopReason::TimeBudget));
    }

    /// A work budget counts candidate jobs in a fixed order: the same budget gives the same snapshot every time, it
    /// reports when it cut work, and a budget that covers all jobs changes nothing.
    #[test]
    fn work_budget_is_deterministic_and_reported() {
        let imported = import_view(&fixture(), 20).unwrap();
        let limited = |work: usize| {
            refine_snapshot_limited(
                &imported,
                imported.revision,
                imported.layout_version,
                1,
                None,
                Some(work),
            )
            .unwrap()
        };
        let one = limited(1);
        assert!(one.optimization.as_ref().unwrap().work_limited);
        assert_eq!(
            serde_json::to_vec(&one).unwrap(),
            serde_json::to_vec(&limited(1)).unwrap(),
            "the same budget gives the same snapshot"
        );
        let unlimited =
            refine_snapshot(&imported, imported.revision, imported.layout_version).unwrap();
        let generous = limited(10_000);
        assert!(!generous.optimization.as_ref().unwrap().work_limited);
        assert_eq!(
            serde_json::to_vec(&generous).unwrap(),
            serde_json::to_vec(&unlimited).unwrap(),
            "a budget that covers every job changes nothing"
        );
    }

    /// Logging changes nothing: under a deterministic work budget the logged run returns the same bytes as the plain run
    /// for one and for four threads, and the log itself is identical for both thread counts.
    #[test]
    fn candidate_log_does_not_change_the_result_and_is_thread_invariant() {
        let imported = import_view(&fixture(), 20).unwrap();
        let summary = |records: &[CandidateRecord]| -> Vec<String> {
            records
                .iter()
                .map(|r| {
                    format!(
                        "{} {} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {} {} {} {:?}",
                        r.index,
                        r.phase,
                        r.round,
                        r.strategy,
                        r.outcome,
                        r.key,
                        r.hard_violations,
                        r.shadow_total,
                        r.geometry_fingerprint,
                        r.accepted,
                        r.selected,
                        r.published,
                        r.duplicate_of,
                    )
                })
                .collect()
        };
        for work in [None, Some(1), Some(10_000)] {
            let mut logs = Vec::new();
            for threads in [1, 4] {
                let plain = refine_snapshot_limited(
                    &imported,
                    imported.revision,
                    imported.layout_version,
                    threads,
                    None,
                    work,
                )
                .unwrap();
                let (logged, _, records) = refine_snapshot_logged(
                    &imported,
                    imported.revision,
                    imported.layout_version,
                    threads,
                    work,
                )
                .unwrap();
                assert_eq!(
                    serde_json::to_vec(&plain).unwrap(),
                    serde_json::to_vec(&logged).unwrap(),
                    "logging changed the result (work {work:?}, threads {threads})"
                );
                assert!(!records.is_empty(), "the run logged no candidates");
                logs.push(summary(&records));
            }
            assert_eq!(
                logs[0], logs[1],
                "the log depends on the thread count (work {work:?})"
            );
        }
    }

    /// The selected record is the final result: one record, with the result's geometry, when a candidate was selected;
    /// none when the input is kept. Every accepted record is a measured candidate, and duplicates point backwards.
    #[test]
    fn the_selected_record_is_the_final_geometry() {
        let imported = import_view(&fixture(), 20).unwrap();
        let (refined, _, records) = refine_snapshot_logged(
            &imported,
            imported.revision,
            imported.layout_version,
            1,
            None,
        )
        .unwrap();
        let selected: Vec<_> = records.iter().filter(|r| r.selected).collect();
        let kept = refined.optimization.as_ref().unwrap().strategy == "keep-existing";
        if kept {
            assert!(selected.is_empty());
        } else {
            assert_eq!(selected.len(), 1);
            assert_eq!(
                selected[0].geometry_fingerprint,
                geometry_fingerprint(&refined),
                "the selected record has the result's geometry"
            );
        }
        for record in &records {
            if record.accepted {
                assert_eq!(record.outcome, CandidateOutcome::Measured);
            }
            if let Some(first) = record.duplicate_of {
                assert!(first < record.index);
                assert_eq!(
                    records[first].geometry_fingerprint,
                    record.geometry_fingerprint
                );
            }
        }
    }

    /// A required clearance is a hard constraint: whatever the refinement publishes has no route within that clearance of
    /// a foreign node, or the input is kept as it was. The same request also rejects a non-positive clearance.
    #[test]
    fn a_required_clearance_is_never_published_violated() {
        let mut imported = import_view(&fixture(), 20).unwrap();
        imported.options.required_clearance = Some(20.);
        let (refined, _, _) = refine_snapshot_logged(
            &imported,
            imported.revision,
            imported.layout_version,
            1,
            None,
        )
        .unwrap();
        let hugs = arqlet_layout::published_metrics(&refined)
            .unwrap()
            .hug_pairs;
        let kept = refined.optimization.as_ref().unwrap().strategy == "keep-existing";
        assert!(
            hugs == 0 || kept,
            "a published result has {hugs} near-node pairs"
        );
        imported.options.required_clearance = Some(0.);
        assert!(refine_snapshot_logged(
            &imported,
            imported.revision,
            imported.layout_version,
            1,
            None,
        )
        .is_err());
    }

    /// A required clearance that the input violates is reported as a routing issue, not silently dropped.
    #[test]
    fn an_unmet_required_clearance_is_reported() {
        let mut snapshot = import_graph_with(
            serde_json::from_value(dense_graph()).unwrap(),
            40,
            &previous_pipeline_options(),
        )
        .unwrap();
        assert!(
            unmet_clearance_issue(&snapshot, None).is_none(),
            "no clearance is required"
        );
        snapshot.options.required_clearance = Some(12.);
        let issue = unmet_clearance_issue(&snapshot, None)
            .expect("the default layout violates a clearance of 12");
        assert!(
            issue.starts_with("required clearance 12 not met:"),
            "{issue}"
        );
    }

    /// Invalid requirement values are refused; large valid ones are respected, not capped.
    #[test]
    fn requirement_values_are_validated_not_capped() {
        let base = import_graph(serde_json::from_value(dense_graph()).unwrap(), 40).unwrap();
        let refine = |clearance: f64| {
            let mut s = base.clone();
            s.options.required_clearance = Some(clearance);
            refine_snapshot_logged(&s, s.revision, s.layout_version, 1, None).map(|(r, _, _)| r)
        };
        for invalid in [f64::NAN, f64::INFINITY, -1., 0.] {
            assert!(refine(invalid).is_err(), "{invalid} is refused");
        }
        assert!(
            refine(1e300).is_err(),
            "an inflation that overflows is refused"
        );
        assert!(
            refine(1e6).is_ok(),
            "a large valid clearance is respected, not capped"
        );
        assert!(
            refine(1e12).is_ok(),
            "a clearance far beyond any drawing is still respected"
        );
    }

    /// A drawing larger than the extent limit reports it; the limit is never enforced by the search.
    #[test]
    fn an_extent_above_the_limit_is_reported() {
        let mut s = import_graph(serde_json::from_value(dense_graph()).unwrap(), 40).unwrap();
        s.options.max_extent = Some(10.);
        let issue = extent_issue(&s).expect("the default layout is larger than 10 units");
        assert!(issue.starts_with("extent limit 10 exceeded"), "{issue}");
        s.options.max_extent = Some(1e9);
        assert!(extent_issue(&s).is_none());
        s.options.max_extent = Some(-1.);
        assert!(refine_snapshot_logged(&s, s.revision, s.layout_version, 1, None).is_err());
    }

    /// Every publication carries the archive as it stands then: sorted by key, bounded, one entry per geometry, and its best
    /// entry is no worse than the published result. The archive of the last logged run equals `archive_indices`.
    #[test]
    fn publications_carry_the_bounded_archive() {
        let imported = import_previous_view(&fixture(), 20).unwrap();
        let mut publications = Vec::new();
        let (_, _, records, final_archive) = refine_logged(
            "archive",
            &imported,
            imported.revision,
            imported.layout_version,
            1,
            None,
            None,
            true,
            &mut |p: &Publication| publications.push(p.clone()),
        )
        .unwrap();
        assert!(
            !publications.is_empty(),
            "the fixture publishes improvements"
        );
        for p in &publications {
            assert!(p.archive.len() <= ARCHIVE_CAPACITY);
            assert!(
                p.archive.windows(2).all(|w| w[0].key <= w[1].key),
                "archive is ordered"
            );
            let fingerprints: BTreeSet<_> =
                p.archive.iter().map(|e| &e.geometry_fingerprint).collect();
            assert_eq!(
                fingerprints.len(),
                p.archive.len(),
                "one entry per geometry"
            );
            assert!(
                p.archive[0].key <= p.key,
                "the archive's best entry is no worse than the publication"
            );
        }
        // The archive kept during the run is the archive of the log, entry for entry.
        let log_archive: Vec<(usize, String, Vec<i64>)> =
            archive_indices(&records, ARCHIVE_CAPACITY)
                .iter()
                .map(|&i| {
                    (
                        records[i].index,
                        records[i].strategy.clone().unwrap(),
                        records[i].key.clone().unwrap(),
                    )
                })
                .collect();
        let run_archive: Vec<(usize, String, Vec<i64>)> = final_archive
            .iter()
            .map(|e| (e.index, e.strategy.clone(), e.key.clone()))
            .collect();
        assert_eq!(run_archive, log_archive);
    }

    /// The legacy work counters are deterministic: the same job on the same input counts the same work, and a run stopped
    /// early still reports the work it did before the stop.
    #[test]
    fn legacy_work_counters_are_reproducible_and_survive_an_interruption() {
        let graph: Graph = serde_json::from_value(dense_graph()).unwrap();
        let options = previous_pipeline_options();
        let (complete, first) =
            arqlet_layout::candidate_until(&graph, 1, &options, &|| false).unwrap();
        assert!(complete.is_some());
        assert!(
            first.legacy_candidates > 0,
            "the legacy router evaluated no candidate: {first:?}"
        );
        let (_, second) = arqlet_layout::candidate_until(&graph, 1, &options, &|| false).unwrap();
        assert_eq!(first.legacy_candidates, second.legacy_candidates);
        assert_eq!(first.legacy_grid_pops, second.legacy_grid_pops);
        assert_eq!(
            first.clearance_widening_rounds,
            second.clearance_widening_rounds
        );
        #[cfg(feature = "benchmark-timings")]
        {
            assert!(first.routing_nanos > 0);
            assert!(second.routing_nanos > 0);
        }
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let stop = || calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) >= 3;
        let (interrupted, partial) =
            arqlet_layout::candidate_until(&graph, 1, &options, &stop).unwrap();
        assert!(interrupted.is_none(), "the stop was not reached");
        assert!(
            partial.legacy_candidates > 0,
            "the work before the stop is reported"
        );
        assert!(partial.legacy_candidates < first.legacy_candidates);
    }

    /// A budget that cuts the plan runs the likeliest job first; a budget that does not cut leaves the plan unchanged.
    #[test]
    fn the_first_stage_budget_runs_the_likeliest_jobs_first() {
        let names = |(jobs, cut): (Vec<Job>, bool)| {
            (jobs.iter().map(|j| j.strategy()).collect::<Vec<_>>(), cut)
        };
        let plan = || vec![Job::Ordering(1), Job::Routing, Job::Search];
        let all = vec![("ordering", 1), ("routing", 0), ("search", 0)];
        assert_eq!(
            names(allocate_first_stage(plan(), Some(2))),
            (vec![("routing", 0), ("ordering", 1)], true)
        );
        assert_eq!(
            names(allocate_first_stage(plan(), Some(3))),
            (all.clone(), false)
        );
        assert_eq!(names(allocate_first_stage(plan(), None)), (all, false));
    }

    /// Stopped in the middle of a run, the refinement still returns complete geometry that is no worse than its input,
    /// and its archive holds measured candidates only.
    #[test]
    fn a_mid_run_stop_keeps_a_complete_archive_and_result() {
        let snapshot = import_view(&fixture(), 20).unwrap();
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let stop = || calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) >= 25;
        let (refined, _, records, _) = refine_logged(
            "cancel",
            &snapshot,
            snapshot.revision,
            snapshot.layout_version,
            1,
            Some(&stop),
            None,
            true,
            &mut |_| {},
        )
        .unwrap();
        assert!(
            refined.optimization.as_ref().unwrap().interrupted,
            "the stop was not reached"
        );
        assert!(
            !records.is_empty(),
            "the stop fired before any candidate finished"
        );
        assert!(refined.geometry_issues.is_empty());
        assert!(
            arqlet_layout::published_key(&refined).unwrap()
                <= arqlet_layout::published_key(&snapshot).unwrap()
        );
        let archive = archive_indices(&records, 4);
        assert!(archive
            .iter()
            .all(|&i| records[i].outcome == CandidateOutcome::Measured));
    }

    /// With component packing set, the unpacked alternative is planned where a container has several components, and the
    /// key decides between the two layouts.
    #[test]
    fn the_unpacked_alternative_runs_where_a_container_has_components() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let graph: Graph = serde_json::from_str(
            &std::fs::read_to_string(root.join("benchmarks/inputs/bpmn-pools.json")).unwrap(),
        )
        .unwrap();
        let mut snapshot = import_graph(graph, 100).unwrap();
        snapshot.options.component_packing = true;
        let (_, report, records) = refine_snapshot_logged(
            &snapshot,
            snapshot.revision,
            snapshot.layout_version,
            1,
            None,
        )
        .unwrap();
        assert!(
            records.iter().any(|r| r
                .id
                .as_ref()
                .is_some_and(|id| id.strategy == "unpacked-components")),
            "the unpacked alternative is in the log"
        );
        assert!(!report
            .excluded
            .iter()
            .any(|e| e.strategy == "unpacked-components"));
    }

    /// A strategy that does not apply to the view is excluded with the reason, not silently dropped.
    #[test]
    fn inapplicable_strategies_are_excluded_with_a_reason() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let graph: Graph = serde_json::from_str(
            &std::fs::read_to_string(root.join("examples/fixtures/structure/disconnected.json"))
                .unwrap(),
        )
        .unwrap();
        // A limit of 3 selects one component of this graph: the view has no second component to pack, so the packing
        // strategy is excluded with its reason.
        let mut snapshot = import_graph(graph, 3).unwrap();
        snapshot.options.component_packing = true;
        let (_, report, _) = refine_snapshot_logged(
            &snapshot,
            snapshot.revision,
            snapshot.layout_version,
            1,
            None,
        )
        .unwrap();
        let reason = |name: &str| {
            report
                .excluded
                .iter()
                .find(|e| e.strategy == name)
                .map(|e| e.reason.as_str())
        };
        assert_eq!(
            reason("unpacked-components"),
            Some("no container has more than one component")
        );
        assert_eq!(
            reason("routing-last"),
            Some("needs the channel routing engine")
        );
        assert_eq!(reason("flat-region"), Some("flatRegion is off"));
    }

    /// With `routedCandidates` each ordering candidate also competes in its routed form; without it none is planned.
    #[test]
    fn routed_ordering_candidates_are_planned_only_when_requested() {
        let base = import_graph(serde_json::from_value(dense_graph()).unwrap(), 40).unwrap();
        let routed_names = |snapshot: &Snapshot| {
            refine_snapshot_logged(
                snapshot,
                snapshot.revision,
                snapshot.layout_version,
                1,
                None,
            )
            .unwrap()
            .2
            .iter()
            .filter_map(|r| {
                r.id.as_ref()
                    .filter(|id| id.strategy == "routed-ordering")
                    .map(|id| id.parameter)
            })
            .collect::<Vec<_>>()
        };
        assert!(routed_names(&base).is_empty());
        let mut on = base.clone();
        on.options.routed_candidates = true;
        let planned = routed_names(&on);
        assert_eq!(
            planned,
            on.options.candidates.clone(),
            "one routed job per ordering mode"
        );
    }

    #[test]
    fn the_hierarchical_default_keeps_every_configured_ordering_candidate() {
        let snapshot = import_graph(serde_json::from_value(dense_graph()).unwrap(), 40).unwrap();
        assert!(snapshot.options.layered_construction);
        let (planned, _) = plan_first_stage(&snapshot);
        let candidates: Vec<_> = planned
            .iter()
            .filter_map(|job| match job {
                Job::Ordering(candidate) => Some(*candidate),
                _ => None,
            })
            .collect();
        assert_eq!(candidates, snapshot.options.candidates);
    }

    /// The common entry picks the path by structure and reports what did not apply; its result is the joint layout's key or
    /// better.
    #[test]
    fn the_structured_entry_reports_its_decision() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let graph: Graph = serde_json::from_str(
            &std::fs::read_to_string(root.join("examples/fixtures/structure/container.json"))
                .unwrap(),
        )
        .unwrap();
        let laid = arqlet_layout::compute(&graph, None, &BTreeSet::new(), &legacy()).unwrap();
        let (view, _, _) =
            refine_snapshot_logged(&laid, laid.revision, laid.layout_version, 1, None).unwrap();
        let reply: serde_json::Value = serde_json::from_str(&dispatch(
            &serde_json::json!({
                "op": "structuredRefine",
                "snapshot": view,
                "expectedRevision": view.revision,
                "expectedLayoutVersion": view.layout_version,
            })
            .to_string(),
        ))
        .unwrap();
        assert_eq!(reply["ok"], true, "{reply}");
        assert!(
            matches!(reply["route"].as_str(), Some("container" | "joint")),
            "{reply}"
        );
        assert_eq!(reply["snapshot"]["baseRevision"], view.revision);
        assert_eq!(reply["snapshot"]["layoutVersion"], view.layout_version + 1);
        let stale = serde_json::from_str::<serde_json::Value>(&dispatch(
            &serde_json::json!({
                "op": "structuredRefine",
                "snapshot": view,
                "expectedRevision": view.revision + 1,
                "expectedLayoutVersion": view.layout_version,
            })
            .to_string(),
        ))
        .unwrap();
        assert_eq!(stale["ok"], false);
        assert!(reply["notApplied"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["path"] == "components"));
        assert_eq!(reply["snapshot"]["boxes"].as_object().unwrap().len(), 6);
    }

    /// The container operation publishes the chosen snapshot with its report, through the same dispatch.
    #[test]
    fn the_container_operation_publishes_the_chosen_result() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let graph: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(root.join("examples/fixtures/structure/container.json"))
                .unwrap(),
        )
        .unwrap();
        let reply: serde_json::Value = serde_json::from_str(&dispatch(
            &serde_json::json!({"op": "containerRefine", "graph": graph}).to_string(),
        ))
        .unwrap();
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(reply["container"], "box");
        assert!(reply["chosen"] == "composed" || reply["chosen"] == "joint");
        assert_eq!(reply["snapshot"]["boxes"].as_object().unwrap().len(), 6);
        assert_eq!(reply["snapshot"]["routes"].as_array().unwrap().len(), 4);
        let bad = serde_json::from_str::<serde_json::Value>(&dispatch(
            &serde_json::json!({"op": "containerRefine", "graph": {"nodes": 1}}).to_string(),
        ))
        .unwrap();
        assert_eq!(bad["ok"], false);
    }

    /// The component operation publishes the chosen snapshot with its report, through the same dispatch as the other operations.
    #[test]
    fn the_component_operation_publishes_the_chosen_result() {
        let graph = serde_json::json!({
            "nodes": [
                {"id": "a", "kind": "symbol", "label": "a", "parentId": null},
                {"id": "b", "kind": "symbol", "label": "b", "parentId": null},
                {"id": "c", "kind": "symbol", "label": "c", "parentId": null},
                {"id": "d", "kind": "symbol", "label": "d", "parentId": null}
            ],
            "edges": [
                {"id": "1", "kind": "flow", "source": "a", "target": "b"},
                {"id": "2", "kind": "flow", "source": "c", "target": "d"}
            ]
        });
        let reply: serde_json::Value = serde_json::from_str(&dispatch(
            &serde_json::json!({"op": "componentRefine", "graph": graph}).to_string(),
        ))
        .unwrap();
        assert_eq!(reply["ok"], true, "{reply}");
        assert!(reply["chosen"] == "composed" || reply["chosen"] == "joint");
        assert_eq!(reply["components"].as_array().unwrap().len(), 2);
        assert_eq!(reply["snapshot"]["boxes"].as_object().unwrap().len(), 4);
        assert_eq!(reply["snapshot"]["routes"].as_array().unwrap().len(), 2);
        let bad = serde_json::from_str::<serde_json::Value>(&dispatch(
            &serde_json::json!({"op": "componentRefine", "graph": {"nodes": 1}}).to_string(),
        ))
        .unwrap();
        assert_eq!(bad["ok"], false);
    }

    /// Acceptance for archive refinement: a runner-up that was not the first-stage favourite wins after one limited routing
    /// pass, under the shared key, and the result is no worse than without the pass. On org-chart the routed runner-up wins.
    #[test]
    fn an_archive_runner_up_can_win_after_one_routing_pass() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let graph: Graph = serde_json::from_str(
            &std::fs::read_to_string(root.join("benchmarks/inputs/org-chart.json")).unwrap(),
        )
        .unwrap();
        // The archive pass is checked without a required clearance: the claim about org-chart was measured with
        // proximity as a weighted term. Under the default clearance the fixture does not show a winning runner-up.
        let base = import_graph_with(
            graph,
            100,
            &LayoutOptions {
                required_clearance: None,
                ..previous_pipeline_options()
            },
        )
        .unwrap();
        let key = |s: &Snapshot| arqlet_layout::published_key(s).unwrap();
        let (plain, _, _) =
            refine_snapshot_logged(&base, base.revision, base.layout_version, 1, None).unwrap();
        let mut limited = base.clone();
        limited.options.archive_refinement = 1;
        let (refined, _, records) =
            refine_snapshot_logged(&limited, base.revision, base.layout_version, 1, None).unwrap();
        assert!(
            records.iter().any(|r| r.phase == "archive" && r.accepted),
            "an archive pass won"
        );
        assert!(
            key(&refined) < key(&plain),
            "the runner-up improves the key"
        );
    }

    /// The declared capabilities name every strategy the planner can produce, once, with the same names as the job
    /// identities, and the round jobs are exactly the declared round strategies.
    #[test]
    fn capabilities_match_the_planned_jobs() {
        let jobs = [
            Job::Ordering(1),
            Job::Routing,
            Job::RoutingLast,
            Job::RoutingExtended,
            Job::Search,
            Job::FlatRegion,
            Job::OtherPortPlacement,
            Job::UnpackedComponents,
            Job::RoutedOrdering(1),
        ];
        let mut names = BTreeSet::new();
        for job in jobs {
            let capabilities = job.capabilities();
            assert_eq!(capabilities.name, job.strategy().0);
            assert!(names.insert(capabilities.name), "duplicate strategy name");
            assert!(capabilities.first_stage);
            assert_eq!(
                capabilities.global_rounds,
                matches!(job, Job::Routing | Job::RoutingLast),
                "{} has a different round set",
                capabilities.name
            );
            if matches!(job, Job::RoutingLast | Job::RoutingExtended) {
                assert!(capabilities.channel_engine);
            }
            // The flat region is the only strategy that needs a flat graph and overrides the port placement, and both
            // are declared, so a reader sees the contract without opening the adapter.
            let flat = matches!(job, Job::FlatRegion);
            assert_eq!(capabilities.graph == "flat", flat);
            assert_eq!(capabilities.port_override.is_some(), flat);
        }
    }

    /// The archive is bounded, ordered by key with the index as tie-break, and its best entry is the selected candidate
    /// (the selection keeps the smallest key among the measured candidates).
    #[test]
    fn the_archive_is_bounded_ordered_and_starts_with_the_selection() {
        let imported = import_view(&fixture(), 20).unwrap();
        let (refined, _, records) = refine_snapshot_logged(
            &imported,
            imported.revision,
            imported.layout_version,
            1,
            None,
        )
        .unwrap();
        let archive = archive_indices(&records, 3);
        assert!(archive.len() <= 3);
        let keys: Vec<_> = archive.iter().map(|&i| records[i].key.clone()).collect();
        assert!(
            keys.windows(2).all(|w| w[0] <= w[1]),
            "archive is not ordered"
        );
        if let Some(selected) = records.iter().find(|r| r.selected) {
            assert_eq!(archive.first(), Some(&selected.index));
            assert_eq!(
                geometry_fingerprint(&refined),
                selected.geometry_fingerprint
            );
        }
        assert!(archive_indices(&records, 0).is_empty());
    }

    /// Property over fixtures and presets: a refined result never publishes a higher shared conflict key than its
    /// input. The congestion trap (three parallel edges through one corridor beside a wall) is hand-built; the
    /// state machine is a frozen input. The largest preset (qualitaet) is covered by the benchmark matrix instead.
    #[test]
    fn refinement_never_publishes_a_worse_key_than_its_input() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let presets = root.join("benchmarks/presets");
        let graphs = [
            root.join("examples/fixtures/congestion-trap.json"),
            root.join("benchmarks/inputs/state-tcp.json"),
        ];
        for path in graphs {
            let graph: Graph =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            let imported = import_graph(graph, 100).unwrap();
            for entry in std::fs::read_dir(&presets).unwrap() {
                let file = entry.unwrap().path();
                let preset: serde_json::Value =
                    serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
                if preset["id"] == "qualitaet" {
                    continue;
                }
                let input = configure_snapshot(
                    &imported,
                    imported.revision,
                    imported.layout_version,
                    &serde_json::json!({"configSet": preset["configSet"].clone()}),
                )
                .unwrap();
                let refined =
                    refine_snapshot(&input, input.revision, input.layout_version).unwrap();
                let before = arqlet_layout::published_key(&input).unwrap();
                let after = arqlet_layout::published_key(&refined).unwrap();
                assert!(
                    after <= before,
                    "{} with {}: key {:?} is worse than input {:?}",
                    path.display(),
                    file.display(),
                    after,
                    before
                );
            }
        }
    }
    /// Optimized ports are never published worse than symmetric ones under the shared key: the refined optimized view
    /// is compared with the refined symmetric view of the same source, and the better one is kept.
    #[test]
    fn optimized_ports_are_never_worse_than_symmetric() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let graph: Graph = serde_json::from_str(
            &std::fs::read_to_string(root.join("benchmarks/inputs/state-tcp.json")).unwrap(),
        )
        .unwrap();
        let imported = import_graph(graph, 100).unwrap();
        let view = |placement: &str| {
            let configured = configure_snapshot(
                &imported,
                imported.revision,
                imported.layout_version,
                &serde_json::json!({"portPlacement": placement}),
            )
            .unwrap();
            refine_snapshot(&configured, configured.revision, configured.layout_version).unwrap()
        };
        let symmetric = view("symmetric");
        let optimized = view("optimized");
        assert!(
            arqlet_layout::published_key(&optimized).unwrap()
                <= arqlet_layout::published_key(&symmetric).unwrap(),
            "the optimized view publishes a key no worse than the symmetric one"
        );
    }

    /// A layout preset leaves the user's display preference alone; a direction change is a custom change.
    #[test]
    fn presets_keep_appearance_and_direction_changes_clear_the_name() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../benchmarks/presets");
        let preset: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("lesbar.json")).unwrap())
                .unwrap();
        let snapshot = import_view(&fixture(), 20).unwrap();
        let hidden = configure_snapshot(
            &snapshot,
            snapshot.revision,
            snapshot.layout_version,
            &serde_json::json!({"appearance": {"showPorts": false}}),
        )
        .unwrap();
        let named = configure_snapshot(
            &hidden,
            hidden.revision,
            hidden.layout_version,
            &serde_json::json!({"configSet": preset["configSet"].clone()}),
        )
        .unwrap();
        assert!(
            !named.options.appearance.show_ports,
            "the preset keeps the port display"
        );
        let turned = set_direction(
            &named,
            named.revision,
            named.layout_version,
            None,
            Some(DirectionConstraint::Fixed(Orientation::Tb)),
        )
        .unwrap();
        assert_eq!(
            turned.options.config_id, None,
            "a manual direction change is custom"
        );
    }

    /// Clearing the name or changing only the display does not recompute the layout.
    #[test]
    fn display_and_name_changes_keep_the_geometry() {
        let snapshot = import_view(&fixture(), 20).unwrap();
        let hidden = configure_snapshot(
            &snapshot,
            snapshot.revision,
            snapshot.layout_version,
            &serde_json::json!({"appearance": {"showPorts": false}}),
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(&hidden.boxes).unwrap(),
            serde_json::to_value(&snapshot.boxes).unwrap()
        );
        assert_eq!(
            serde_json::to_value(&hidden.routes).unwrap(),
            serde_json::to_value(&snapshot.routes).unwrap()
        );
    }
    /// A config set names the options; any custom change clears the name, and reapplying the same set
    /// keeps the snapshot as it is (no new layout version).
    #[test]
    fn config_id_follows_config_sets_and_clears_on_custom_changes() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../benchmarks/presets");
        let preset: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("lesbar.json")).unwrap())
                .unwrap();
        let config = preset["configSet"].clone();
        let snapshot = import_view(&fixture(), 20).unwrap();
        let named = configure_snapshot(
            &snapshot,
            snapshot.revision,
            snapshot.layout_version,
            &serde_json::json!({"configSet": config}),
        )
        .unwrap();
        assert_eq!(named.options.config_id.as_deref(), Some("lesbar@1"));
        let again = configure_snapshot(
            &named,
            named.revision,
            named.layout_version,
            &serde_json::json!({"configSet": config}),
        )
        .unwrap();
        assert_eq!(
            again.layout_version, named.layout_version,
            "reapplying is a no-op"
        );
        let custom = configure_snapshot(
            &named,
            named.revision,
            named.layout_version,
            &serde_json::json!({"bundling": "none"}),
        )
        .unwrap();
        assert_eq!(custom.options.config_id, None);
    }
    /// The viewer fixtures are engine output: scene fixtures must equal what the engine builds from
    /// the snapshot fixtures, so the JavaScript tests cannot drift from the Rust geometry.
    #[test]
    fn viewer_scene_fixtures_match_the_engine() {
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/viewer/fixtures");
        for name in ["state-tcp", "bpmn-pools"] {
            let snapshot: Snapshot = serde_json::from_str(
                &std::fs::read_to_string(dir.join(format!("{name}.snapshot.json"))).unwrap(),
            )
            .unwrap();
            let expected: serde_json::Value = serde_json::from_str(
                &std::fs::read_to_string(dir.join(format!("{name}.scene.json"))).unwrap(),
            )
            .unwrap();
            // The scene as the engine answers it (with the runtime's child counts).
            let actual = serde_json::to_value(filter::scene_of(&snapshot).unwrap()).unwrap();
            // JavaScript writes 318, Rust writes 318.0: compare numbers as floats.
            assert_eq!(
                as_floats(actual),
                as_floats(expected),
                "{name} scene fixture is stale"
            );
        }
    }
    fn as_floats(value: serde_json::Value) -> serde_json::Value {
        match value {
            serde_json::Value::Number(n) => serde_json::json!(n.as_f64()),
            serde_json::Value::Array(items) => items.into_iter().map(as_floats).collect(),
            serde_json::Value::Object(map) => {
                map.into_iter().map(|(k, v)| (k, as_floats(v))).collect()
            }
            other => other,
        }
    }
    #[test]
    fn malformed_parent_is_rejected() {
        let mut v: serde_json::Value = serde_json::from_str(&fixture()).unwrap();
        v["nodes"][0]["parentId"] = serde_json::json!("a");
        assert!(import_view(&v.to_string(), 20).is_err());
    }
    #[test]
    fn refinement_preserves_graph_revision_and_rejects_stale_layout() {
        let s = import_view(&fixture(), 20).unwrap();
        let refined = refine_snapshot(&s, s.revision, s.layout_version).unwrap();
        assert_eq!(refined.revision, s.revision);
        assert_eq!(refined.layout_version, s.layout_version + 1);
        assert_eq!(
            serde_json::to_value(&refined.graph).unwrap(),
            serde_json::to_value(&s.graph).unwrap()
        );
        assert!(refine_snapshot(&refined, s.revision, s.layout_version).is_err());
        let edited = add_node(&refined, refined.revision, "a", "After refine").unwrap();
        assert_eq!(edited.revision, s.revision + 1);
    }
    #[test]
    fn refinement_improves_crossed_two_layer_fixture() {
        let graph = Graph {
            default_direction: DirectionConstraint::Fixed(Orientation::Lr),
            container_directions: BTreeMap::new(),
            default_strategy: Default::default(),
            container_strategies: Default::default(),
            default_routing: Default::default(),
            container_routing: Default::default(),
            ports: vec![],
            edge_ports: vec![],
            nodes: ["a", "b", "c", "d"]
                .iter()
                .map(|id| Node {
                    apex: Default::default(),
                    points: None,
                    id: (*id).into(),
                    kind: "symbol".into(),
                    label: (*id).into(),
                    parent_id: None,
                    shape: Default::default(),
                })
                .collect(),
            edges: vec![
                Edge {
                    id: "ad".into(),
                    kind: "calls".into(),
                    source: "a".into(),
                    target: Some("d".into()),
                    weight: None,
                },
                Edge {
                    id: "bc".into(),
                    kind: "calls".into(),
                    source: "b".into(),
                    target: Some("c".into()),
                    weight: None,
                },
            ]
            .into(),
            buses: Vec::new(),
            memberships: Default::default(),
        };
        let s =
            arqlet_layout::compute(&graph, None, &BTreeSet::new(), &previous_pipeline_options())
                .unwrap();
        let refined = refine_snapshot(&s, 0, 0).unwrap();
        let length = |s: &Snapshot| {
            s.routes
                .iter()
                .flat_map(|r| r.points.windows(2))
                .map(|w| (w[0].x - w[1].x).abs() + (w[0].y - w[1].y).abs())
                .sum::<f64>()
        };
        assert!(length(&refined) < length(&s));
        let again = refine_snapshot(&refined, 0, 1).unwrap();
        assert_eq!(
            serde_json::to_value(&again.boxes).unwrap(),
            serde_json::to_value(&refined.boxes).unwrap()
        );
    }
    #[test]
    fn refinement_repairs_overlapping_input_and_does_not_trust_cached_diagnostics() {
        let mut s = import_view(&fixture(), 20).unwrap();
        let a = s.boxes["a"].clone();
        s.boxes.insert("b".into(), a);
        s.geometry_issues.clear();
        assert!(!arqlet_scene::validate_geometry(
            &s.graph,
            &s.boxes,
            arqlet_scene::GeometryRules::default()
        )
        .is_empty());
        let repaired = refine_snapshot(&s, s.revision, s.layout_version).unwrap();
        assert!(repaired.geometry_issues.is_empty());
        assert!(arqlet_scene::validate_geometry(
            &repaired.graph,
            &repaired.boxes,
            arqlet_scene::GeometryRules::default()
        )
        .is_empty());
        assert_ne!(repaired.optimization.unwrap().strategy, "keep-existing");
    }
    #[test]
    fn collapse_refine_expand_preserves_canonical_graph() {
        let original = import_view(&fixture(), 20).unwrap();
        let collapsed = toggle_container(&original, 0, 0, "root").unwrap();
        assert_eq!(collapsed.graph.nodes.len(), 1);
        assert!(collapsed.graph.edges.is_empty());
        assert_eq!(collapsed.revision, original.revision);
        assert!(toggle_container(&collapsed, 0, 0, "root").is_err());
        let refined = refine_snapshot(&collapsed, 0, collapsed.layout_version).unwrap();
        let expanded = toggle_container(&refined, 0, refined.layout_version, "root").unwrap();
        assert_eq!(
            serde_json::to_value(&expanded.graph).unwrap(),
            serde_json::to_value(&original.graph).unwrap()
        );
        assert!(expanded.geometry_issues.is_empty());
    }
    #[test]
    fn external_edges_and_edits_survive_collapsed_view() {
        let mut input: serde_json::Value = serde_json::from_str(&fixture()).unwrap();
        input["nodes"].as_array_mut().unwrap().push(
            serde_json::json!({"id":"outside","kind":"symbol","label":"Outside","parentId":null}),
        );
        input["edges"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({"id":"cross","kind":"calls","source":"a","target":"outside"}));
        let original = import_view(&input.to_string(), 20).unwrap();
        let collapsed = toggle_container(&original, 0, 0, "root").unwrap();
        let edge = collapsed
            .graph
            .edges
            .iter()
            .find(|e| e.id == "cross")
            .unwrap();
        assert_eq!(edge.source, "root");
        assert_eq!(edge.target.as_deref(), Some("outside"));
        let edited = add_node(&collapsed, 0, "outside", "Added while closed").unwrap();
        let expanded =
            toggle_container(&edited, edited.revision, edited.layout_version, "root").unwrap();
        assert!(expanded.graph.nodes.iter().any(|n| n.id == "a"));
        assert!(expanded.graph.nodes.iter().any(|n| n.id == "local:1"));
        assert_eq!(
            expanded
                .graph
                .edges
                .iter()
                .find(|e| e.id == "cross")
                .unwrap()
                .source,
            "a"
        );
        assert_eq!(expanded.graph.edges.len(), original.graph.edges.len() + 1);
    }
    /// Reversed orientations are the mirror images of the forward ones on their rank axis: a chain a -> b runs leftwards
    /// under `rl` and upwards under `bt`, every route stays complete, and the geometry is valid.
    #[test]
    fn reversed_orientations_mirror_the_forward_arrangement() {
        let s = import_view(&fixture(), 20).unwrap();
        let rl = set_direction(
            &s,
            0,
            0,
            None,
            Some(DirectionConstraint::Fixed(Orientation::Rl)),
        )
        .unwrap();
        assert!(rl.boxes["b"].x < rl.boxes["a"].x, "rl runs right to left");
        assert_eq!(rl.boxes["b"].y, rl.boxes["a"].y);
        assert!(rl.geometry_issues.is_empty(), "{:?}", rl.geometry_issues);
        assert_eq!(rl.routes.len(), s.routes.len());
        let bt = set_direction(
            &s,
            0,
            0,
            None,
            Some(DirectionConstraint::Fixed(Orientation::Bt)),
        )
        .unwrap();
        assert!(bt.boxes["b"].y < bt.boxes["a"].y, "bt runs bottom to top");
        assert_eq!(bt.boxes["b"].x, bt.boxes["a"].x);
        assert!(bt.geometry_issues.is_empty(), "{:?}", bt.geometry_issues);
        assert_eq!(bt.routes.len(), s.routes.len());
    }

    #[test]
    fn directions_inherit_override_and_survive_collapse() {
        let s = import_view(&fixture(), 20).unwrap();
        let tb = set_direction(
            &s,
            0,
            0,
            None,
            Some(DirectionConstraint::Fixed(Orientation::Tb)),
        )
        .unwrap();
        assert!(tb.boxes["b"].y > tb.boxes["a"].y);
        assert_eq!(tb.boxes["b"].x, tb.boxes["a"].x);
        assert_eq!(
            direction_for(&tb.graph, Some("root")),
            Mode::Orientation(Orientation::Tb)
        );
        let lr = set_direction(
            &tb,
            0,
            tb.layout_version,
            Some("root"),
            Some(DirectionConstraint::Fixed(Orientation::Lr)),
        )
        .unwrap();
        assert!(lr.boxes["b"].x > lr.boxes["a"].x);
        let closed = toggle_container(&lr, 0, lr.layout_version, "root").unwrap();
        let opened = toggle_container(&closed, 0, closed.layout_version, "root").unwrap();
        assert_eq!(
            direction_for(&opened.graph, Some("root")),
            Mode::Orientation(Orientation::Lr)
        );
        let inherited =
            set_direction(&opened, 0, opened.layout_version, Some("root"), None).unwrap();
        assert_eq!(
            direction_for(&inherited.graph, Some("root")),
            Mode::Orientation(Orientation::Tb)
        );
        let hybrid = set_direction(
            &inherited,
            0,
            inherited.layout_version,
            None,
            Some(DirectionConstraint::Free),
        )
        .unwrap();
        assert!(hybrid.geometry_issues.is_empty());
        assert!(set_direction(
            &hybrid,
            0,
            0,
            None,
            Some(DirectionConstraint::Fixed(Orientation::Lr))
        )
        .is_err());
    }
}

#[cfg(test)]
mod container_sizing_runtime_tests {
    use super::*;

    fn nested() -> Snapshot {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let graph: Graph = serde_json::from_str(
            &std::fs::read_to_string(root.join("examples/fixtures/structure/nested.json")).unwrap(),
        )
        .unwrap();
        import_graph(graph, 10).unwrap()
    }

    /// Configures the view and refines it with the structured entry, as the playground does after an edit: container
    /// sizes take effect in the composition, not in the flat recomputation.
    fn configured(snapshot: &Snapshot, patch: serde_json::Value) -> Result<Snapshot, String> {
        let configured =
            configure_snapshot(snapshot, snapshot.revision, snapshot.layout_version, &patch)?;
        let reply: serde_json::Value = serde_json::from_str(&dispatch(
            &serde_json::json!({
                "op": "structuredRefine",
                "snapshot": configured,
                "expectedRevision": configured.revision,
                "expectedLayoutVersion": configured.layout_version,
            })
            .to_string(),
        ))
        .unwrap();
        assert_eq!(reply["ok"], true, "{reply}");
        Ok(serde_json::from_value(reply["snapshot"].clone()).unwrap())
    }

    #[test]
    fn a_pinned_child_outside_the_content_stays_inside_under_a_fixed_width() {
        let mut base = nested();
        base.options
            .pins
            .insert("a".into(), arqlet_model::Point { x: 1600., y: 40. });
        let fixed = configured(
            &base,
            serde_json::json!({"containerSizing": {"inner": {"width": {"fixed": 2916}}}}),
        )
        .unwrap();
        assert!(
            !fixed
                .geometry_issues
                .iter()
                .any(|i| i.kind == "container_bounds"
                    && i.node_ids.first().map(String::as_str) == Some("a")),
            "{:?}",
            fixed.geometry_issues
        );
    }

    #[test]
    fn a_pinned_grandchild_stays_inside_a_fixed_ancestor() {
        // The dragged leaf sits in `inner`, which sits in `outer`: the fixed width of `outer` is the border that holds it.
        let mut base = nested();
        base.options
            .pins
            .insert("a".into(), arqlet_model::Point { x: 1600., y: 40. });
        let fixed = configured(
            &base,
            serde_json::json!({"containerSizing": {"outer": {"width": {"fixed": 2916}}}}),
        )
        .unwrap();
        let outer = fixed.boxes["outer"].clone();
        let a = fixed.boxes["a"].clone();
        assert!(
            a.x + a.width <= outer.x + outer.width + 1e-6,
            "a {a:?} outside outer {outer:?}: {:?}",
            fixed.geometry_issues
        );
    }

    #[test]
    fn a_pinned_child_outside_the_content_enlarges_its_container() {
        // A dragged leaf keeps its pin; the container must still hold it, or the drop would leave it outside its border.
        let base = nested();
        let mut options = base.options.clone();
        options
            .pins
            .insert("a".into(), arqlet_model::Point { x: 900., y: 40. });
        let laid = arqlet_layout::compute(&base.graph, None, &BTreeSet::new(), &options).unwrap();
        let issues = arqlet_scene::validate_geometry(
            &base.graph,
            &laid.boxes,
            arqlet_scene::GeometryRules::default(),
        );
        assert!(
            !issues.iter().any(|i| i.kind == "container_bounds"
                && i.node_ids.first().map(String::as_str) == Some("a")),
            "{issues:?}"
        );
    }

    #[test]
    fn an_import_fills_its_limit_from_several_components() {
        // The dataset has no edges between its areas: one neighbourhood cannot reach the limit, so the import continues
        // with the next most connected node.
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let graph: Graph = serde_json::from_str(
            &std::fs::read_to_string(root.join("benchmarks/inputs/nested-tree-radial.json"))
                .unwrap(),
        )
        .unwrap();
        let snapshot = import_graph(graph, 60).unwrap();
        assert!(
            snapshot.graph.nodes.len() >= 60,
            "{}",
            snapshot.graph.nodes.len()
        );
    }

    #[test]
    fn the_view_limit_is_capped_at_ten_thousand() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let graph: Graph = serde_json::from_str(
            &std::fs::read_to_string(root.join("examples/fixtures/structure/nested.json")).unwrap(),
        )
        .unwrap();
        assert!(import_graph(graph.clone(), MAX_VIEW_LIMIT).is_ok());
        assert_eq!(
            import_graph(graph, MAX_VIEW_LIMIT + 1).unwrap_err(),
            "View limit must be between 1 and 10000"
        );
    }

    #[test]
    fn a_fixed_size_below_its_content_is_refined_and_kept_as_a_named_conflict() {
        // A fixed size the children do not fit is an authored conflict (ADR 0010): the search must still produce a
        // layout, keep the fixed size, and name the conflict. It must not refuse the whole view.
        let base = nested();
        let refined = configured(
            &base,
            serde_json::json!({"containerSizing": {"inner": {"width": {"fixed": 20}}}}),
        )
        .unwrap();
        assert!((refined.boxes["inner"].width - 20.).abs() < 1e-6);
        assert!(
            refined
                .geometry_issues
                .iter()
                .any(|i| i.kind == "container-fixed-below-content"),
            "{:?}",
            refined.geometry_issues
        );
    }

    #[test]
    fn a_minimum_on_an_inner_container_grows_it_and_its_ancestor() {
        let base = nested();
        let before = base.boxes["inner"].width;
        let grown = configured(
            &base,
            serde_json::json!({"containerSizing": {"inner": {"width": {"min": before + 200.}}}}),
        )
        .unwrap();
        assert!((grown.boxes["inner"].width - (before + 200.)).abs() < 1e-6);
        assert!(grown.boxes["outer"].width >= grown.boxes["inner"].width);
    }

    #[test]
    fn a_fixed_size_below_its_content_is_kept_and_reported() {
        // The plain layout keeps the authored size; the geometry validator reports the children that do not fit.
        // The structured refinement refuses such a layout explicitly (see ADR 0010, open items), so only the plain one is
        // checked here.
        let base = nested();
        let mut options = base.options.clone();
        options.container_sizing.insert(
            "inner".into(),
            ContainerSizing {
                width: Some(AxisSize::Fixed(20.)),
                height: None,
            },
        );
        let laid = arqlet_layout::compute(&base.graph, None, &BTreeSet::new(), &options).unwrap();
        assert!((laid.boxes["inner"].width - 20.).abs() < 1e-6);
        let issues = arqlet_scene::validate_geometry(
            &base.graph,
            &laid.boxes,
            arqlet_scene::GeometryRules::default(),
        );
        assert!(
            issues
                .iter()
                .any(|i| i.node_ids.iter().any(|id| id == "inner")),
            "{issues:?}"
        );
    }

    #[test]
    fn a_fixed_size_below_its_content_is_named_with_the_size_it_needs() {
        let base = nested();
        let mut options = base.options.clone();
        options.container_sizing.insert(
            "inner".into(),
            ContainerSizing {
                width: Some(AxisSize::Fixed(20.)),
                height: None,
            },
        );
        let laid = arqlet_layout::compute(&base.graph, None, &BTreeSet::new(), &options).unwrap();
        let conflicts = fixed_size_conflicts(&base.graph, &laid.boxes, &options.container_sizing);
        assert_eq!(conflicts.len(), 1, "{conflicts:?}");
        assert_eq!(conflicts[0].kind, "container-fixed-below-content");
        assert_eq!(conflicts[0].node_ids, vec!["inner".to_string()]);
        assert!(
            conflicts[0].message.contains("below the required"),
            "{}",
            conflicts[0].message
        );
        assert!(is_authored_conflict(
            &conflicts[0],
            &options.container_sizing
        ));
    }

    /// The playground sets a container's routing through the `routing` operation and then shows the accepted drawing: the
    /// inner edge of the container must be drawn straight.
    #[test]
    fn a_container_routing_set_through_the_operation_is_drawn() {
        let base = nested();
        let reply: serde_json::Value = serde_json::from_str(&dispatch(
            &serde_json::json!({
                "op": "routing",
                "snapshot": base,
                "nodeId": "inner",
                "routing": "straight",
                "expectedRevision": base.revision,
                "expectedLayoutVersion": base.layout_version,
            })
            .to_string(),
        ))
        .unwrap();
        assert_eq!(reply["ok"], true, "{reply}");
        let drawn: Snapshot = serde_json::from_value(reply["snapshot"].clone()).unwrap();
        let inner_edge = drawn.routes.iter().find(|r| r.id == "2").unwrap();
        assert_eq!(inner_edge.points.len(), 2, "{:?}", inner_edge.points);
        // The playground draws the scene of the snapshot, so the scene must carry the same straight edge.
        let scene: serde_json::Value = serde_json::from_str(&dispatch(
            &serde_json::json!({"op": "scene", "snapshot": drawn}).to_string(),
        ))
        .unwrap();
        let scene_edge = scene["scene"]["routes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == "2")
            .unwrap();
        assert_eq!(
            scene_edge["points"].as_array().unwrap().len(),
            2,
            "{scene_edge}"
        );
        assert!(
            drawn.straight_edges.contains(&"2".to_string()),
            "{:?}",
            drawn.straight_edges
        );
        // The background refinement that the playground runs after an edit must keep the straight edge.
        let refined: serde_json::Value = serde_json::from_str(&dispatch(
            &serde_json::json!({
                "op": "refine",
                "snapshot": drawn,
                "expectedRevision": drawn.revision,
                "expectedLayoutVersion": drawn.layout_version,
            })
            .to_string(),
        ))
        .unwrap();
        let refined_snapshot: Snapshot =
            serde_json::from_value(refined["snapshot"].clone()).unwrap();
        assert!(
            refined_snapshot.straight_edges.contains(&"2".to_string()),
            "refined set {:?}",
            refined_snapshot.straight_edges
        );
        let refined_edge = refined_snapshot
            .routes
            .iter()
            .find(|r| r.id == "2")
            .unwrap();
        assert_eq!(
            refined_edge.points.len(),
            2,
            "refinement reroutes: {:?}",
            refined_edge.points
        );
    }

    #[test]
    fn the_plain_layout_also_honours_a_minimum() {
        let base = nested();
        let mut options = base.options.clone();
        options.container_sizing.insert(
            "inner".into(),
            ContainerSizing {
                width: Some(AxisSize::Min(900.)),
                height: None,
            },
        );
        let laid = arqlet_layout::compute(&base.graph, None, &BTreeSet::new(), &options).unwrap();
        assert!(
            laid.boxes["inner"].width >= 900. - 1e-6,
            "{:?}",
            laid.boxes["inner"]
        );
    }

    #[test]
    fn an_entry_replaces_only_its_container_and_null_removes_it() {
        let base = nested();
        let both = configured(
            &base,
            serde_json::json!({"containerSizing": {
                "inner": {"width": {"min": 300}},
                "outer": {"height": {"min": 400}}
            }}),
        )
        .unwrap();
        let only_outer = configured(
            &both,
            serde_json::json!({"containerSizing": {"inner": null}}),
        )
        .unwrap();
        assert_eq!(
            only_outer
                .options
                .container_sizing
                .keys()
                .collect::<Vec<_>>(),
            vec!["outer"]
        );
        assert!((only_outer.boxes["outer"].height - 400.).abs() < 1e-6);
    }

    #[test]
    fn an_invalid_size_is_rejected_before_layout() {
        let base = nested();
        assert!(configured(
            &base,
            serde_json::json!({"containerSizing": {"inner": {"width": {"min": -5}}}})
        )
        .is_err());
        assert!(configured(&base, serde_json::json!({"containerSizing": {"inner": 7}})).is_err());
        assert_eq!(base.revision, base.revision);
    }
}

#[cfg(test)]
mod detail_tier_tests {
    use super::*;
    use arqlet_model::detail::{estimate_us, max_routes};

    fn graph(nodes: usize, edges: &[(usize, usize)]) -> Graph {
        serde_json::from_value(serde_json::json!({
            "nodes": (0..nodes).map(|i| serde_json::json!({"id": format!("n{i}"), "kind": "k", "label": "l"})).collect::<Vec<_>>(),
            "edges": edges.iter().enumerate().map(|(i, (a, b))| serde_json::json!({
                "id": format!("e{i}"), "kind": "k", "source": format!("n{a}"), "target": format!("n{b}")})).collect::<Vec<_>>(),
        }))
        .unwrap()
    }

    #[test]
    fn hub_references_take_the_fewest_hubs_that_fit() {
        // Three hubs (n0..n2) joined to 60 leaves each, and a chain of 40 plain edges among other nodes.
        let mut edges = Vec::new();
        for h in 0..3 {
            for l in 0..60 {
                edges.push((h, 10 + h * 60 + l));
            }
        }
        for i in 0..40 {
            edges.push((300 + i, 301 + i));
        }
        let g = graph(400, &edges);
        let boxes = visible_boxes(&g);
        assert_eq!(boxes, 400);
        // A target that allows the chain and a hub or two, but not all 220 edges.
        let target = estimate_us(boxes as u64, 100);
        let allowed = max_routes(boxes as u64, target).unwrap() as usize;
        let min = hub_refs_to_fit(&g, boxes, target).expect("hubs fit");
        let (degree, ends) = hub_degrees(&g);
        assert!(g.edges.len() - hub_taken(&degree, &ends, min) <= allowed);
        // The fewest hubs: the next larger threshold does not fit.
        if let Some(larger) = degree.values().copied().filter(|&d| d > min).min() {
            assert!(g.edges.len() - hub_taken(&degree, &ends, larger) > allowed);
        }
        // A target the boxes alone exceed cannot be reached by hubs.
        assert_eq!(hub_refs_to_fit(&g, boxes, 1), None);
    }
}
