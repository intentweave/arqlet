//! Provisional: the `overview` operation (ADR 0018). Lays out a whole graph as discs in its containment hierarchy
//! (`arqlet_layout::overview`), running the containers of one level in parallel on native builds. The result is the same
//! for any thread count.
use arqlet_layout::overview::{
    self, Arrangement, Budget, Container, Fallback, Filled, Meter, OverviewHints, OverviewOptions,
    Previous,
};
use arqlet_model::StableSort;
use arqlet_model::{
    validate, ConfigSet, DetailsAnswer, EdgeDetails, FindAnswer, FindMatch, Graph, NodeDetails,
    OverBudget, Overview, OverviewConfig, OverviewContainerStats, OverviewContinuation,
    OverviewFill, OverviewIntent, OverviewMovement, OverviewPlace, OverviewPositions,
    OverviewRepresentation, OverviewStats, OverviewWork,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

mod cache;
mod carry;
mod derived;
mod export;
mod labels;
mod node_labels;
mod routes;
pub(crate) use carry::carry;
pub use derived::RevisionDerived;
pub use export::{DerivedExport, ExportReport, PICTURE_NODES};
mod color;
mod cut;
mod naming;
mod ports;
mod reads;

/// Provisional (#513): the most results the result cache keeps per session (least recently used out first).
pub const RESULT_CACHE_ENTRIES: usize = cache::MAX_ENTRIES;

/// Provisional (#513): the most estimated bytes the results of one session may take together.
pub const RESULT_CACHE_BYTES: usize = cache::MAX_BYTES;

/// Provisional (#513): whether a result of `estimated_bytes` (estimated) would be kept.
pub fn result_cache_admits(estimated_bytes: usize) -> bool {
    cache::Cache::<Option<Places>>::admits(estimated_bytes)
}

/// The largest graph the operation accepts (nodes). A guard against unbounded requests, not a measured limit.
pub const MAX_OVERVIEW_NODES: usize = 1_000_000;

fn options_of(v: &Value) -> Result<OverviewOptions, String> {
    let mut options = OverviewOptions::default();
    let Some(o) = v.get("options") else {
        return Ok(options);
    };
    let o = o.as_object().ok_or("Overview options must be an object")?;
    for (key, value) in o {
        match key.as_str() {
            "nodeRadius" | "gap" | "padding" | "charge" | "gravity" => {
                let x = value
                    .as_f64()
                    .filter(|x| x.is_finite() && *x >= 0.)
                    .ok_or_else(|| format!("Overview option {key} must be a number >= 0"))?;
                match key.as_str() {
                    "nodeRadius" => options.node_radius = x.max(0.01),
                    "gap" => options.gap = x,
                    "charge" => options.charge = x,
                    "gravity" => options.gravity = x,
                    _ => options.padding = x,
                }
            }
            // Groups the data gives and hubs are read by `hierarchy_of`, which builds the clusters with them.
            "groups" | "hubs" => {}
            // Provisional (#296): how a community is named; read again by `lay_out`.
            "naming" => {
                naming::rule_of(v)?;
            }
            // Provisional (#296, section 17): read again by `lay_out`; labels only, so not in the hierarchy key.
            "colorBy" => {
                color::source_of(v)?;
            }
            // Provisional (#714): read again by `lay_out`; labels only, so not in the hierarchy key.
            "edgeLabels" => {
                labels::of(v)?;
            }
            // Provisional (#1042): read again by `lay_out`; routes only, so not in the hierarchy key.
            "edgeRoutes" => {
                routes::option(value)?;
            }
            // Provisional (#296, section 17): purity of the clusters under the naming rule's partition.
            "purity" => {
                color::purity_of(v)?;
            }
            // Provisional (#355): read by `hierarchy_of`, with the groups.
            "compressGroups" => {
                value
                    .as_bool()
                    .ok_or("Overview option compressGroups must be true or false")?;
            }
            // Provisional (#530, ADR 0034 section 13): read by `hierarchy_of` (`containment_split`).
            "containment" => {
                containment_option(value)?;
            }
            // Provisional (#464, ADR 0034 section 15): read by `build_base` (it needs the groups).
            "referenceEdges" => {
                reference_edges_option(value)?;
            }
            // Provisional (#532): the size of a leaf's box, read below with `leafShape`.
            "boxWidth" | "boxHeight" => {
                value
                    .as_f64()
                    .filter(|x| x.is_finite() && *x > 0.)
                    .ok_or_else(|| format!("Overview option {key} must be a number > 0"))?;
            }
            // Provisional (#906): read where the graph is ordered (`canonical_order_of`); here only checked.
            "canonicalOrder" => {
                value
                    .as_bool()
                    .ok_or("Overview option canonicalOrder must be true or false")?;
            }
            "chains" => {
                options.chains = value
                    .as_bool()
                    .ok_or("Overview option chains must be true or false")?;
            }
            // Provisional: the members of every bus line in a row (`OverviewOptions::rows`, filled with the graph).
            "busRows" => {
                if value
                    .as_bool()
                    .ok_or("Overview option busRows must be true or false")?
                {
                    options.rows.insert(usize::MAX, Vec::new());
                }
            }
            "satellites" => {
                options.satellites = value.as_f64().filter(|x| (0. ..=1.).contains(x)).ok_or(
                    "Overview option satellites must be a share between 0 and 1 (0: never)",
                )?;
            }
            "communities" => {
                // At most `u32::MAX`: the default lens divides at this number, and a hierarchy key's `split` is a `u32`.
                options.communities =
                    value.as_u64().filter(|n| *n <= u64::from(u32::MAX)).ok_or(
                        "Overview option communities must be a number of children (0: never)",
                    )? as usize;
            }
            // Provisional (#237): the algorithm and the resolution the communities are found with.
            "communityAlgorithm" => {
                options.detection.algorithm = serde_json::from_value(value.clone())
                    .map_err(|_| "Overview option communityAlgorithm must be louvain or leiden")?;
            }
            "communityResolution" => {
                options.detection.resolution = value
                    .as_f64()
                    .filter(|x| x.is_finite() && *x > 0.)
                    .ok_or("Overview option communityResolution must be a number > 0")?;
            }
            "ticks" => {
                options.ticks = value
                    .as_u64()
                    .filter(|t| (1..=10_000).contains(t))
                    .ok_or("Overview option ticks must be between 1 and 10000")?
                    as usize;
            }
            _ => return Err(format!("Unknown overview option: {key}")),
        }
    }
    // Provisional (#532): a leaf drawn as a box takes the disc that encloses it as its radius.
    match leaf_box_of(v)? {
        Some((width, height)) => {
            if o.contains_key("nodeRadius") {
                return Err("Overview leafShape box does not combine with nodeRadius: the box gives the radius".into());
            }
            options.node_radius = box_radius(width, height);
        }
        None => {
            for key in ["boxWidth", "boxHeight"] {
                if o.contains_key(key) {
                    return Err(format!("Overview option {key} needs leafShape box"));
                }
            }
        }
    }
    // Provisional (#712): refused here when malformed; placed by `lay_out`.
    node_labels::of(v)?;
    Ok(options)
}

/// Provisional (#532, ADR 0034 section 14): the default size of a leaf's box.
const BOX_WIDTH: f64 = 40.;
const BOX_HEIGHT: f64 = 24.;

/// Provisional (#532): the box of a leaf when the request says `leafShape: "box"` (its width and height, from the options
/// `boxWidth` and `boxHeight`); `None` for discs (`"disc"`, null or left out).
fn leaf_box_of(v: &Value) -> Result<Option<(f64, f64)>, String> {
    match v.get("leafShape") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s == "disc" => Ok(None),
        Some(Value::String(s)) if s == "box" || s == "ports" => {
            let size = |key: &str, default: f64| {
                v["options"]
                    .get(key)
                    .and_then(Value::as_f64)
                    .unwrap_or(default)
            };
            Ok(Some((
                size("boxWidth", BOX_WIDTH),
                size("boxHeight", BOX_HEIGHT),
            )))
        }
        Some(_) => Err("Overview leafShape must be \"disc\", \"box\" or \"ports\"".into()),
    }
}

/// Provisional (#532, second step): whether the request draws leaves as boxes with rows and ports (`leafShape: "ports"`).
fn ports_level(v: &Value) -> Result<bool, String> {
    leaf_box_of(v)?;
    Ok(v.get("leafShape").and_then(Value::as_str) == Some("ports"))
}

/// The radius of the disc that encloses a box (its half diagonal).
fn box_radius(width: f64, height: f64) -> f64 {
    use arqlet_model::math::PortableMath;
    width.p_hypot(height) / 2.
}

/// Provisional (#211): the work budget of a request (`workBudget`) and what to do when it runs out (`overBudget`).
#[derive(Clone, Copy, Debug)]
struct WorkRequest {
    limit: u64,
    refuse: bool,
}

fn work_of(v: &Value) -> Result<Option<WorkRequest>, String> {
    let limit = match v.get("workBudget") {
        None | Some(Value::Null) => None,
        Some(value) => Some(
            value
                .as_u64()
                .ok_or("Overview workBudget must be a non-negative integer")?,
        ),
    };
    let over: Option<OverBudget> = match v.get("overBudget") {
        None | Some(Value::Null) => None,
        Some(value) => Some(
            serde_json::from_value(value.clone())
                .map_err(|_| "Overview overBudget must be answer or refuse")?,
        ),
    };
    match (limit, over) {
        (None, Some(_)) => Err("Overview overBudget needs a workBudget".into()),
        (None, None) => Ok(None),
        (Some(limit), over) => Ok(Some(WorkRequest {
            limit,
            refuse: over == Some(OverBudget::Refuse),
        })),
    }
}

/// The budget of a request: unlimited without `workBudget` (the work is counted all the same).
fn budget_of(work: Option<WorkRequest>) -> Budget {
    work.map_or_else(Budget::unlimited, |w| Budget::new(w.limit))
}

/// A container as the answer names it: its node index, -1 for the top level.
fn container_index(container: Container) -> i64 {
    match container {
        Container::Root => -1,
        Container::Node(i) => i as i64,
    }
}

/// The refusal of a request with `overBudget: refuse` whose budget ran out (a stable prefix for hosts).
fn refusal(h: &overview::Hierarchy, budget: &Budget) -> String {
    let (phase, container) = budget.stopped.unwrap_or(("arrangement", Container::Root));
    let name = match container {
        Container::Root => "the top level".to_string(),
        Container::Node(i) => h.ids.get(i).cloned().unwrap_or_default(),
    };
    format!(
        "Overview work budget exhausted: the {phase} of {name} did not fit into the {} units left of {} ({} used)",
        budget.limit.saturating_sub(budget.used),
        budget.limit,
        budget.used
    )
}

/// The meter of one container arranged in parallel (#211): it stops at its own limit (the level's remaining budget)
/// and once the work of the whole level together exceeds that limit. `own` tells the first from the second.
#[cfg(not(target_arch = "wasm32"))]
struct Shared<'a> {
    used: u64,
    limit: u64,
    total: &'a std::sync::atomic::AtomicU64,
    own: bool,
}

#[cfg(not(target_arch = "wasm32"))]
impl Meter for Shared<'_> {
    fn spend(&mut self, units: u64) -> bool {
        self.used = self.used.saturating_add(units);
        if self.used > self.limit {
            self.own = true;
            return false;
        }
        let total = self
            .total
            .fetch_add(units, std::sync::atomic::Ordering::Relaxed)
            .saturating_add(units);
        total <= self.limit
    }
}

/// Arranges one level within the budget (#211, ADR 0018 addendum): the containers in index order, each with what is
/// left, until the first that does not fit; it and all after it get `None` (the caller's fallback). With threads the
/// containers run in parallel first (`Shared`), then are taken in index order; one stopped only by the level's shared
/// counter while all before it fit is arranged again with what is left. The result depends only on each container's
/// own work, so it is the same for any number of threads.
fn arrange_level(
    level: &[Container],
    threads: usize,
    budget: &mut Budget,
    arrange: &(dyn Fn(Container, &mut dyn Meter) -> Option<Arrangement> + Sync),
) -> Vec<Option<Arrangement>> {
    #[cfg(not(target_arch = "wasm32"))]
    if threads > 1 && level.len() > 1 && !budget.exhausted {
        let limit = budget.remaining();
        let total = std::sync::atomic::AtomicU64::new(0);
        let tried = crate::parallel_map(level, threads, |&container| {
            let mut meter = Shared {
                used: 0,
                limit,
                total: &total,
                own: false,
            };
            let done = arrange(container, &mut meter);
            (done, meter.used, meter.own)
        });
        let mut out = Vec::with_capacity(level.len());
        for (&container, (done, used, own)) in level.iter().zip(tried) {
            let done = match done {
                _ if budget.exhausted => None,
                Some(a) if used <= budget.remaining() => {
                    budget.accept("arrangement", used);
                    Some(a)
                }
                Some(_) => {
                    budget.stop("arrangement", container);
                    None
                }
                // Over the whole level's limit on its own: it does not fit into what is left either.
                None if own => {
                    budget.stop("arrangement", container);
                    None
                }
                None => budget.piece("arrangement", container, |meter| arrange(container, meter)),
            };
            out.push(done);
        }
        return out;
    }
    let _ = threads;
    level
        .iter()
        .map(|&container| budget.piece("arrangement", container, |meter| arrange(container, meter)))
        .collect()
}

/// The places of a request with `start.nodes`, the clusters of the hierarchy that were kept from them, and how many
/// nodes the graph had before the groups of `groups` were added (#239: only those are measured in `movement`).
type FromPlaces = (BTreeMap<String, OverviewPlace>, BTreeSet<usize>, usize);

/// The hints of a request: `radii` (node id → radius, for clusters a host shows structured) and `start` to continue
/// from: `{x, y, r}` of a previous overview of the same graph, in its node order, or `{nodes}`, its places by node id,
/// of this graph or an earlier one (read by `hierarchy_of`). With the latter also what became of the places.
///
/// `cut`: the work budget left containers unsplit (#211), so the hierarchy may lack clusters the host knows. Then a
/// start by index whose arrays do not fit the hierarchy is left out (the overview is laid out without it), and so is a
/// radius for an added cluster (`community:…`) the hierarchy does not have; both are reported (`Ignored`) instead of
/// refused.
fn hints_of(
    v: &Value,
    h: &overview::Hierarchy,
    from_places: Option<&FromPlaces>,
    cut: bool,
    options: &OverviewOptions,
) -> Result<(OverviewHints, Option<OverviewContinuation>, Ignored), String> {
    let mut hints = OverviewHints::default();
    let mut continuation = None;
    let mut ignored = Ignored::default();
    let index: BTreeMap<&str, usize> = if v.get("radii").is_some() || v.get("start").is_some() {
        h.ids
            .iter()
            .enumerate()
            .map(|(i, id)| (id.as_str(), i))
            .collect()
    } else {
        BTreeMap::new()
    };
    if let Some(radii) = v.get("radii") {
        for (id, r) in radii
            .as_object()
            .ok_or("Overview radii must be an object")?
        {
            let Some(&i) = index.get(id.as_str()) else {
                if cut && id.starts_with(overview::COMMUNITY_PREFIX) {
                    ignored.radii.push(id.clone());
                    continue;
                }
                return Err(format!("Overview radius for an unknown node: {id}"));
            };
            let r = r
                .as_f64()
                .filter(|r| r.is_finite() && *r > 0.)
                .ok_or_else(|| format!("Overview radius of {id} must be a number > 0"))?;
            hints.radius.insert(i, r);
        }
    }
    // A start by index for other nodes than the hierarchy has, after the budget cut the clustering: left out.
    let unfit = from_places.is_none()
        && ["x", "y", "r"].iter().any(|k| {
            v["start"][*k]
                .as_array()
                .is_some_and(|list| list.len() != h.ids.len())
        });
    let start = v.get("start").filter(|_| {
        if cut && unfit {
            ignored.start = true;
        }
        !ignored.start
    });
    // A start left out takes its fill along: every id it names is reported as ignored (#235; with an empty index
    // none names a container, and `fillTop` is left out with the start).
    if ignored.start {
        if let Some(named) = v.get("start") {
            fill_of(named, h, &BTreeMap::new(), &mut ignored)?;
        }
    }
    if let Some(start) = start {
        // `carry` (#239): nodes placed anew start from their earlier places; only with places by id.
        let carry = carry_of(start)?;
        if carry && from_places.is_none() {
            return Err("Overview start carry needs places by id (start.nodes)".into());
        }
        let mut previous = match from_places {
            Some((places, kept, _)) => {
                let (mut previous, mut report) = overview::continue_by_id(h, places, kept);
                if carry {
                    report.carried = Some(overview::carry(
                        h,
                        places,
                        kept,
                        &mut previous,
                        options.padding,
                    ));
                }
                continuation = Some(report);
                previous
            }
            None => {
                let numbers = |key: &str| -> Result<Vec<f64>, String> {
                    let list = start[key]
                        .as_array()
                        .ok_or_else(|| format!("Overview start needs {key}"))?;
                    if list.len() != h.ids.len() {
                        return Err(format!(
                            "Overview start {key} has {} values for {} nodes; it must come from the same graph",
                            list.len(),
                            h.ids.len()
                        ));
                    }
                    list.iter()
                        .map(|x| {
                            x.as_f64().filter(|x| x.is_finite()).ok_or_else(|| {
                                format!("Overview start {key} must be finite numbers")
                            })
                        })
                        .collect()
                };
                let (x, y, r) = (numbers("x")?, numbers("y")?, numbers("r")?);
                Previous {
                    centre: x.into_iter().zip(y).collect(),
                    radius: r,
                    ..Previous::default()
                }
            }
        };
        // Provisional (ADR 0034): `focus` (and its neighbours) keep their earlier places as anchors across the switch.
        if let Some(focus) = focus_of(v)? {
            let at = *index
                .get(focus.as_str())
                .ok_or_else(|| format!("Overview focus {focus} is not a node of the overview"))?;
            if from_places.is_none_or(|(places, _, _)| !places.contains_key(&focus)) {
                return Err(format!(
                    "Overview focus {focus} has no earlier place (start.nodes or start.carry)"
                ));
            }
            previous.anchors.push(at);
            if FOCUS_NEIGHBOURS {
                let mut near: Vec<usize> = h
                    .edges
                    .iter()
                    .filter_map(|&(a, b)| {
                        (a == at && b != at)
                            .then_some(b)
                            .or((b == at && a != at).then_some(a))
                    })
                    .filter(|n| !previous.anew.contains(n) || previous.carried.contains(n))
                    .filter(|&n| h.parent[n] == h.parent[at])
                    .collect();
                near.sort_unstable();
                near.dedup();
                previous.anchors.extend(near);
            }
        }
        // `settle: true` lets the changed containers settle again (for a host that animates the change).
        // Provisional (#907): `settle: "changed"` settles only what changed (`Previous::bounded`).
        previous.settle = start["settle"].as_bool().unwrap_or(false);
        previous.bounded = start["settle"].as_str() == Some("changed");
        if let Some(moved) = start.get("moved") {
            previous.moved = moved
                .as_object()
                .ok_or("Overview start moved must be an object: node id -> {x, y}")?
                .iter()
                .map(|(id, p)| {
                    let i = *index
                        .get(id.as_str())
                        .ok_or_else(|| format!("Overview start moved an unknown node: {id}"))?;
                    if previous.anew.contains(&i) {
                        return Err(format!(
                            "Overview start moved {id}, which has no earlier place in its cluster"
                        ));
                    }
                    let at = |k: &str| {
                        p[k].as_f64().filter(|v| v.is_finite()).ok_or_else(|| {
                            format!("Overview start moved {id} needs finite x and y")
                        })
                    };
                    Ok((i, (at("x")?, at("y")?)))
                })
                .collect::<Result<_, String>>()?;
        }
        if let Some(named) = fill_of(start, h, &index, &mut ignored)? {
            for container in named {
                // The disc it keeps: the radius a host gives it now, else its earlier one; none for the top level and
                // for a container without an earlier place.
                let disc = match container {
                    Container::Node(i) if !previous.anew.contains(&i) => {
                        hints.radius.get(&i).copied().unwrap_or(previous.radius[i])
                    }
                    _ => f64::INFINITY,
                };
                previous.fill.insert(container, disc);
            }
            // A moved node inside a filled container would not stay where it was put.
            for &m in previous.moved.keys() {
                let inside = previous.fill.contains_key(&Container::Root)
                    || std::iter::successors(h.parent[m], |&p| h.parent[p])
                        .any(|p| previous.fill.contains_key(&Container::Node(p)));
                if inside {
                    return Err(format!(
                        "Overview start moved {}, which lies inside a container it fills",
                        h.ids[m]
                    ));
                }
            }
            previous.keep_radii = true;
        }
        hints.start = Some(previous);
    }
    if let (None, Some(focus)) = (&hints.start, focus_of(v)?) {
        return Err(format!(
            "Overview focus {focus} has no earlier place (start.nodes or start.carry)"
        ));
    }
    Ok((hints, continuation, ignored))
}

/// Whether `focus` anchors, besides the node, its linked neighbours that its new group holds too (ADR 0034). Measured
/// (`benchmarks/results/lenses-20261202.md`): all neighbours as anchors moved every node more; those of its group do not.
const FOCUS_NEIGHBOURS: bool = true;

/// `focus` of a request (ADR 0034, provisional): the id of the node that keeps its earlier place.
fn focus_of(v: &Value) -> Result<Option<String>, String> {
    match v.get("focus") {
        None | Some(Value::Null) => Ok(None),
        // Provisional (#464, ADR 0034 section 15): a reference's id anchors that reference's place (before, the node's primary).
        Some(Value::String(id)) => Ok(Some(id.clone())),
        Some(_) => Err("Overview focus must be a node id".into()),
    }
}

/// `start.carry` of a request (#239).
fn carry_of(start: &Value) -> Result<bool, String> {
    match start.get("carry") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err("Overview start carry must be true or false".into()),
    }
}

/// How far the graph's own nodes (`given` of them, before the groups) moved from their entries (#239), measured on the
/// answered (rounded) centres.
fn movement_of(
    h: &overview::Hierarchy,
    places: &BTreeMap<String, OverviewPlace>,
    given: usize,
    x: &[f64],
    y: &[f64],
    root_radius: f64,
    plan: Option<&cut::Plan>,
) -> OverviewMovement {
    let mut moves: Vec<f64> = (0..given.min(h.real))
        .filter(|&i| plan.is_none_or(|p| p.shown(i)))
        .filter_map(|i| {
            let p = places.get(&h.ids[i])?;
            Some((x[i] - p.x).hypot(y[i] - p.y))
        })
        .collect();
    moves.stable_sort_by(f64::total_cmp);
    let median = if moves.is_empty() {
        0.
    } else if moves.len() % 2 == 1 {
        moves[moves.len() / 2]
    } else {
        (moves[moves.len() / 2 - 1] + moves[moves.len() / 2]) / 2.
    };
    let max = moves.last().copied().unwrap_or(0.);
    let share = |d: f64| {
        if root_radius > 0. {
            (d / root_radius * 10_000.).round() / 10_000.
        } else {
            0.
        }
    };
    OverviewMovement {
        nodes: moves.len() as u32,
        median: round(median),
        max: round(max),
        median_share: share(median),
        max_share: share(max),
    }
}

/// `start.fill` and `start.fillTop` of a request (#235): the containers named, or `None` when it names none of the two.
/// Ids that name no container (no node, or a node without children) are left out and listed in `ignored.fill`.
fn fill_of(
    start: &Value,
    h: &overview::Hierarchy,
    index: &BTreeMap<&str, usize>,
    ignored: &mut Ignored,
) -> Result<Option<Vec<Container>>, String> {
    let ids = match start.get("fill") {
        None | Some(Value::Null) => None,
        Some(Value::Array(list)) => Some(
            list.iter()
                .map(|id| {
                    id.as_str()
                        .ok_or("Overview start fill must be a list of node ids")
                })
                .collect::<Result<Vec<&str>, _>>()?,
        ),
        Some(_) => return Err("Overview start fill must be a list of node ids".into()),
    };
    let top = match start.get("fillTop") {
        None | Some(Value::Null) => None,
        Some(value) => Some(
            value
                .as_bool()
                .ok_or("Overview start fillTop must be true or false")?,
        ),
    };
    if ids.is_none() && top.is_none() {
        return Ok(None);
    }
    let mut named = Vec::new();
    if top == Some(true) {
        named.push(Container::Root);
    }
    let mut left_out = Vec::new();
    for id in ids.unwrap_or_default() {
        match index.get(id) {
            Some(&i) if !h.children[i].is_empty() => named.push(Container::Node(i)),
            _ => left_out.push(id.to_string()),
        }
    }
    ignored.fill = Some(left_out);
    Ok(Some(named))
}

/// What a request's hints asked for that a hierarchy cut by the work budget does not have (#211, `hints_of`), and the
/// ids in `start.fill` that name no container (#235; `Some` when the request names containers to fill).
#[derive(Default)]
struct Ignored {
    start: bool,
    radii: Vec<String>,
    fill: Option<Vec<String>>,
}

/// `start.nodes` of a request, when it has them: node id → `{x, y, r, parent?}`.
fn places_of(v: &Value) -> Result<Option<BTreeMap<String, OverviewPlace>>, String> {
    let Some(start) = v.get("start") else {
        return Ok(None);
    };
    let Some(nodes) = start.get("nodes") else {
        return Ok(None);
    };
    if ["x", "y", "r"].iter().any(|k| start.get(k).is_some()) {
        return Err(
            "Overview start takes x, y and r (by node index) or nodes (by node id), not both"
                .into(),
        );
    }
    nodes
        .as_object()
        .ok_or("Overview start nodes must be an object: node id -> {x, y, r, parent?}")?
        .iter()
        .map(|(id, p)| {
            // As the typed `OverviewPlace` (`deny_unknown_fields`): a misspelt key is refused, not ignored (#241).
            let entry = p.as_object().ok_or_else(|| {
                format!("Overview start nodes {id} must be an object: {{x, y, r, parent?}}")
            })?;
            if let Some(key) = entry
                .keys()
                .find(|k| !["x", "y", "r", "parent"].contains(&k.as_str()))
            {
                return Err(format!(
                    "Overview start nodes {id} has an unknown key: {key} (x, y, r and parent only)"
                ));
            }
            let at = |k: &str| p[k].as_f64().filter(|v| v.is_finite());
            let parent = match p.get("parent") {
                None | Some(Value::Null) => None,
                Some(Value::String(parent)) => Some(parent.clone()),
                Some(_) => return Err(format!("Overview start nodes {id} parent must be an id")),
            };
            match (at("x"), at("y"), at("r").filter(|r| *r >= 0.)) {
                (Some(x), Some(y), Some(r)) => Ok((id.clone(), OverviewPlace { x, y, r, parent })),
                _ => Err(format!(
                    "Overview start nodes {id} needs finite x, y and r >= 0"
                )),
            }
        })
        .collect::<Result<_, String>>()
        .map(Some)
}

/// The representation values of a request (ADR 0018, addendum; ADR 0015): `intent` (the user's decisions by node id)
/// and the `overview` part of `configSet` (rules by node kind, and whether the zoom decides the rest). A decision for a
/// node the graph does not have is refused; a rule for a kind the graph does not have is reported, not refused (a config
/// set serves many graphs).
fn representation_of(
    v: &Value,
    h: &overview::Hierarchy,
    kinds: &[&str],
) -> Result<OverviewRepresentation, String> {
    let intent: OverviewIntent = match v.get("intent") {
        Some(i) => {
            serde_json::from_value(i.clone()).map_err(|e| format!("Overview intent: {e}"))?
        }
        None => OverviewIntent::default(),
    };
    let config: OverviewConfig = match v.get("configSet") {
        Some(c) => {
            let set: ConfigSet =
                serde_json::from_value(c.clone()).map_err(|e| format!("Config set: {e}"))?;
            set.overview.unwrap_or_default()
        }
        None => OverviewConfig::default(),
    };
    let known: std::collections::BTreeSet<&str> = h.ids.iter().map(String::as_str).collect();
    if let Some(id) = intent
        .decisions
        .keys()
        .find(|id| !known.contains(id.as_str()))
    {
        return Err(format!("Overview decision for an unknown node: {id}"));
    }
    let unknown_kinds = config
        .rules
        .keys()
        .filter(|k| !kinds.contains(&k.as_str()))
        .cloned()
        .collect();
    Ok(OverviewRepresentation {
        decisions: intent.decisions,
        rules: config.rules,
        auto: config.auto.unwrap_or(true),
        unknown_kinds,
        // The level of detail, when the config set gives one.
        level_of_detail: config.level_of_detail,
    })
}

/// Rounds a coordinate to hundredths, which keeps the response small; the layout itself is computed in full precision.
pub(super) fn round(x: f64) -> f64 {
    (x * 100.).round() / 100.
}

/// The overview of a graph: `{ok, overview}` with the nodes as parallel arrays (index = input order).
pub fn overview_response(v: &Value, threads: usize) -> Value {
    match overview_of(v, threads) {
        Ok(overview) => json!({"ok": true, "overview": overview}),
        Err(e) => json!({"ok": false, "error": e}),
    }
}

/// Provisional (#829 part 2): `busRelation: {relation, container?, members?}` makes the buses of a relation the top level of the
/// overview: the graph is drawn as the organic bus lens draws it (one bus line per group of the relation, its members tapped on it,
/// in a row; a member of several groups once with a tap on each, or with `members: "perGroup"` once per group) and the clusters
/// give way (no communities, no groups). Returns the graph of that drawing and the request without `busRelation` and `graph`, with
/// the options that draw it (`busRows`, `communities` 0, `leafShape` box unless given). Refused with groups of the request's own.
fn bus_top_level(v: &Value, graph: &Graph) -> Result<Option<(Graph, Value)>, String> {
    let Some(bus) = v.get("busRelation").filter(|b| !b.is_null()) else {
        return Ok(None);
    };
    let bus = bus
        .as_object()
        .ok_or("Overview busRelation must be {relation, container?, members?}")?;
    if let Some(key) = bus
        .keys()
        .find(|k| !["relation", "container", "members"].contains(&k.as_str()))
    {
        return Err(format!(
            "Overview busRelation has the key {key}; it is {{relation, container, members}}"
        ));
    }
    if v["options"].get("groups").is_some_and(|g| !g.is_null())
        || v.get("lens").is_some_and(|l| !l.is_null())
    {
        return Err("Overview busRelation does not combine with groups or a lens: the buses are the top level".into());
    }
    let by = json!({"relation": bus.get("relation"), "container": bus.get("container").unwrap_or(&json!("target"))});
    let mut render = json!({"strategy": "layered", "as": "bus"});
    if let Some(members) = bus.get("members") {
        render["members"] = members.clone();
    }
    let lens = json!({"grouping": [{"by": by}], "render": render});
    let resolved = crate::lens_render::resolve(graph, &lens)
        .map_err(|e| format!("Overview busRelation: {e}"))?;
    let mut rest = without_graph(v);
    rest["busRelation"] = Value::Null;
    if !rest["options"].is_object() {
        rest["options"] = json!({});
    }
    rest["options"]["busRows"] = json!(true);
    rest["options"]["communities"] = json!(0);
    if rest.get("leafShape").is_none_or(Value::is_null) {
        rest["leafShape"] = json!("box");
    }
    Ok(Some((resolved.derived, rest)))
}

pub(crate) fn overview_of(v: &Value, threads: usize) -> Result<Overview, String> {
    let graph = graph_of(v)?;
    let bus_v;
    let (graph, v) = match bus_top_level(v, &graph)? {
        Some((g, rest)) => {
            bus_v = rest;
            (g, &bus_v)
        }
        None => (graph, v),
    };
    let lensed;
    let v = match resolve_lens(v, None, None)?.0 {
        Some(resolved) => {
            lensed = resolved;
            &lensed
        }
        None => v,
    };
    refuse_string_groups(v)?;
    let options = options_of(v)?;
    if v.get("refines").is_some_and(|r| !r.is_null()) {
        return Err(
            "Overview refines needs a session: a request without one has no earlier picture".into(),
        );
    }
    let work = work_of(v)?;
    let mut budget = budget_of(work);
    // Provisional (ADR 0050): a lens with a subgraph lays out its members (and the edges among them) only.
    let (graph, report) = match v.get("subgraph").filter(|s| !s.is_null()) {
        Some(subgraph) => {
            let (members, report) = crate::subgraph::restrict(&graph, subgraph)?;
            (members, Some(report))
        }
        None => (graph, None),
    };
    // A one-off request keeps nothing: its own derived data is dropped with it.
    let source = std::sync::Arc::new(graph);
    let key = hierarchy_key(v, &options);
    let (graph, h, from_places) = hierarchy_of(
        &source,
        &derived::RevisionDerived::default(),
        &key,
        v,
        &options,
        &mut budget,
    )?;
    lay_out(
        &source,
        &graph,
        &h,
        from_places.as_ref(),
        v,
        &options,
        threads,
        work.map(|w| (w, budget)),
    )
    .map(|(mut overview, _)| {
        hint_large(v, &mut overview);
        overview.subgraph = report;
        overview
    })
}

/// Provisional (#555): an answer to a request without a `nodeBudget` that holds `OVERVIEW_HINT_NODES` nodes or more carries the hint that a
/// budget would give a first picture sooner. Nothing else of the answer changes. A continuation (`refines`, or `start.carry`) has an
/// earlier picture: the last step of a progressive sequence has no budget, and the host has followed the advice already.
fn hint_large(v: &Value, overview: &mut Overview) {
    let continues = v.get("refines").is_some_and(|r| !r.is_null())
        || v.get("start")
            .and_then(|s| s.get("carry"))
            .is_some_and(|c| c.as_bool() == Some(true));
    if !continues
        && overview.cut.is_none()
        && !v.get("nodeBudget").is_some_and(|b| !b.is_null())
        && overview.ids.len() >= arqlet_model::OVERVIEW_HINT_NODES
    {
        overview.hint = Some(arqlet_model::OverviewHint {
            nodes: u32::try_from(overview.ids.len()).unwrap_or(u32::MAX),
            suggested_node_budget: arqlet_model::OVERVIEW_HINT_BUDGET,
        });
    }
}

/// Provisional (#490): the epochs of sessions, in the order the sessions of this process (or module) start answering. Never a clock
/// or a random value, so a sequence of requests gives the same answers on every platform.
fn next_epoch() -> u64 {
    static EPOCHS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    EPOCHS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1
}

/// Provisional (#490): the start of the error of a request whose `refines` names a layout version the session has left.
const STALE_REFINEMENT: &str = "Stale refinement";

/// Provisional (ADR 0034): the request with what its `lens` defines. `lenses` maps a name to a lens, `{groups?, options?,
/// configSet?, intent?}` (nothing else); `lens` picks one (from this request's `lenses`, else `known`, those the session
/// registered) and applies all of it. The request's own `options` merge key by key with the lens's; a key (`groups`
/// included) or a `configSet` or `intent` that both give is refused, so a lens never silently loses to the request or
/// the other way round. The first part is `None` when the request names no lens (it is then used as it is), the second
/// when it gives no `lenses`. The copy has no `graph`.
fn resolve_lens(
    v: &Value,
    known: Option<&Value>,
    own: Option<(&str, Value)>,
) -> Result<(Option<Value>, Option<Value>), String> {
    if v.get("options").is_some_and(|o| !o.is_object()) {
        return Err("Overview options must be an object".into());
    }
    let given = match v.get("lenses") {
        None | Some(Value::Null) => None,
        Some(l) if l.is_object() => Some(l.clone()),
        Some(_) => return Err("Overview lenses must map a name to a lens".into()),
    };
    let lens = match v.get("lens") {
        None | Some(Value::Null) => None,
        Some(Value::String(name)) => Some(name.as_str()),
        Some(_) => return Err("Overview lens must be the name of a lens".into()),
    };
    let Some(name) = lens else {
        return Ok((None, given));
    };
    // Provisional (#488): `own` is the one lens a lens view hands over by reference (no copy of its groups in the request).
    // Its groups are moved into the request, not copied.
    let (own_def, mut own_groups) = match own {
        Some((n, mut d)) if given.is_none() && n == name => {
            let groups = d.as_object_mut().and_then(|m| m.remove("groups"));
            (Some(d), groups)
        }
        _ => (None, None),
    };
    let definition = own_def
        .as_ref()
        .or_else(|| given.as_ref().or(known).and_then(|l| l.get(name)))
        .ok_or_else(|| format!("Overview lens {name} is not among the lenses"))?;
    let definition = definition.as_object().ok_or_else(|| {
        format!("Overview lens {name} must be an object {{subgraph?, groups?, options?, configSet?, intent?, depth?}}")
    })?;
    if let Some(key) = definition.keys().find(|k| {
        ![
            "subgraph",
            "groups",
            "parents",
            "options",
            "configSet",
            "intent",
            "depth",
        ]
        .contains(&k.as_str())
    }) {
        return Err(format!(
            "Overview lens {name} has the key {key}; a lens is {{subgraph?, groups?, parents?, options?, configSet?, intent?, depth?}} (groups alone are not a lens)"
        ));
    }
    // Provisional (ADR 0050, step 1): the subgraph the lens selects, checked here and evaluated over the graph the request lays out.
    if let Some(subgraph) = definition.get("subgraph").filter(|s| !s.is_null()) {
        crate::subgraph::check(subgraph).map_err(|e| format!("Overview lens {name}: {e}"))?;
    }
    let mut resolved = without_graph(v);
    // The lenses of the request were read; nothing after this looks at them (they hold the groups once more).
    if let Some(map) = resolved.as_object_mut() {
        map.remove("lenses");
    }
    if !resolved["options"].is_object() {
        resolved["options"] = json!({});
    }
    let mut from_lens = serde_json::Map::new();
    let mut replaces_parents = false;
    if let Some(o) = definition.get("options") {
        let o = o
            .as_object()
            .ok_or_else(|| format!("Overview lens {name}: options must be an object"))?;
        from_lens.extend(o.iter().map(|(k, v)| (k.clone(), v.clone())));
    }
    // Provisional (#908): `parents` rows are the lens's groups, read here as the paths `groups` would give.
    if let Some(parents) = definition.get("parents").filter(|p| !p.is_null()) {
        if own_groups.is_some() || definition.get("groups").is_some_and(|g| !g.is_null()) {
            return Err(format!(
                "Overview lens {name} gives groups and parents; give one of them"
            ));
        }
        own_groups = Some(
            crate::lens_parents::expand(parents, true)
                .map_err(|e| format!("Overview lens {name}: {e}"))?,
        );
        // The rows are the whole hierarchy of this lens: the graph's `parentId` does not enter it (a node without a row is at the top).
        replaces_parents = true;
    }
    if let Some(groups) = own_groups
        .take()
        .or_else(|| definition.get("groups").cloned())
    {
        if from_lens.contains_key("groups") {
            return Err(format!(
                "Overview lens {name} gives groups twice (groups and options.groups)"
            ));
        }
        from_lens.insert("groups".into(), groups);
    }
    // `depth` (ADR 0034): the groups below that depth fold into their ancestor, so a node stays a direct child of the
    // group at the cut (0: no groups at all). Cut before the groups are read, so that `compressGroups` runs after.
    if let Some(depth) = definition.get("depth").filter(|d| !d.is_null()) {
        let depth = depth
            .as_u64()
            .ok_or_else(|| format!("Overview lens {name}: depth must be a number of levels >= 0"))?
            as usize;
        if let Some(Value::Object(groups)) = from_lens.get_mut("groups") {
            for path in groups.values_mut() {
                if let Value::Array(steps) = path {
                    // A list of paths (multiple membership, #376) is cut path by path; emptied paths go and paths
                    // that are the same after the cut are one (the first stays).
                    if steps.first().is_some_and(Value::is_array) {
                        let mut kept: Vec<Value> = Vec::new();
                        for each in steps.iter_mut() {
                            if let Value::Array(each) = each {
                                each.truncate(depth);
                            }
                            if each.as_array().is_some_and(|e| !e.is_empty())
                                && !kept.contains(each)
                            {
                                kept.push(each.clone());
                            }
                        }
                        *steps = kept;
                    } else {
                        steps.truncate(depth);
                    }
                }
            }
        }
    }
    if replaces_parents {
        resolved["groupsReplaceParents"] = json!(true);
    }
    for (key, value) in from_lens {
        if resolved["options"].get(&key).is_some() {
            return Err(format!(
                "Overview: the lens {name} and the request both give options.{key}; give it in one place"
            ));
        }
        resolved["options"][key] = value;
    }
    for key in ["configSet", "intent", "subgraph"] {
        let Some(value) = definition.get(key) else {
            continue;
        };
        if resolved.get(key).is_some_and(|x| !x.is_null()) {
            return Err(format!(
                "Overview: the lens {name} and the request both give {key}; give it in one place"
            ));
        }
        resolved[key] = value.clone();
    }
    Ok((Some(resolved), given))
}

/// Provisional (#430): whether `definition` is a lens ADR 0034 reads (its keys, its options and depth), as `resolve_lens` checks it.
pub(crate) fn check_lens(name: &str, definition: &Value) -> Result<(), String> {
    check_lens_owned(name, definition.clone())
}

/// Provisional (#488): `check_lens` for a definition the caller has no further use for (no copy of its groups is made).
pub(crate) fn check_lens_owned(name: &str, mut definition: Value) -> Result<(), String> {
    // Provisional (#908): parent rows are checked as rows (no paths are made of them: a request does that).
    if let Some(parents) = definition
        .as_object_mut()
        .and_then(|m| m.remove("parents"))
        .filter(|p| !p.is_null())
    {
        let twice = definition.get("groups").is_some_and(|g| !g.is_null())
            || definition["options"]
                .get("groups")
                .is_some_and(|g| !g.is_null());
        if twice {
            return Err(format!(
                "Overview lens {name} gives groups and parents; give one of them"
            ));
        }
        crate::lens_parents::expand(&parents, false)
            .map_err(|e| format!("Overview lens {name}: {e}"))?;
    }
    resolve_lens(&json!({"lens": name}), None, Some((name, definition))).map(|_| ())
}

/// What the host holds of the last answer's data: the flags of `edgeData`, `containerStats`, `edgeIds` and `shownBy`, and the leaf box.
type EdgeData = (bool, bool, bool, bool, Option<(f64, f64)>);

/// Provisional (#376): the places (`x`, `y`, `r`, as answered) of an overview's last layout, as numbers (a JSON value of them costs
/// about 32 bytes a number).
#[derive(Clone, Default, PartialEq)]
struct Places {
    x: Vec<f64>,
    y: Vec<f64>,
    r: Vec<f64>,
}

impl Places {
    fn json(&self) -> Value {
        json!({"x": self.x, "y": self.y, "r": self.r})
    }

    fn column(&self, key: &str) -> Value {
        match key {
            "x" => json!(self.x),
            "y" => json!(self.y),
            _ => json!(self.r),
        }
    }

    fn heap_bytes(&self) -> usize {
        (self.x.capacity() + self.y.capacity() + self.r.capacity()) * std::mem::size_of::<f64>()
    }
}

/// Provisional (#376): the graph with the groups a hierarchy was made on, as far as the overview reads it afterwards (the nodes' kind,
/// label and shape, the resolved edges, the number of edges). `Shared` is what a session keeps when the hierarchy's first nodes are
/// those of the graph it holds: the groups and references the lens added and the positions of the resolved edges, and no copy of the
/// graph's nodes or edges; `Owned` is the whole graph with its groups (a one-off request, a graph whose buses were expanded).
pub(crate) enum Grouped {
    Owned(Graph),
    Shared {
        base: std::sync::Arc<Graph>,
        /// The nodes after those of `base`: references and groups.
        tail: Vec<arqlet_model::Node>,
        /// The positions in `base.edges` of the resolved edges (`Hierarchy::edges`, in order).
        resolved: Vec<u32>,
        /// Provisional (#908): for a lens of parent rows, the parent of each node of `base` and `tail` (an index into them, `u32::MAX`
        /// for the top), which replaces the graph's `parentId` that `base` still has.
        parents: Option<Vec<u32>>,
    },
}

impl Grouped {
    fn nodes(&self) -> impl Iterator<Item = &arqlet_model::Node> + '_ {
        let (head, tail): (&[arqlet_model::Node], &[arqlet_model::Node]) = match self {
            Grouped::Owned(g) => (&g.nodes, &[]),
            Grouped::Shared { base, tail, .. } => (&base.nodes, tail),
        };
        head.iter().chain(tail.iter())
    }

    /// Provisional (#908): the parent of every node (of the graph's, then the groups') as this lens's rows give it: an index, `None`
    /// at the top. `None` when the lens is not one of parent rows (the graph's `parentId` is then the hierarchy's).
    fn lens_parents(&self) -> Option<Vec<Option<usize>>> {
        match self {
            Grouped::Shared {
                parents: Some(p), ..
            } => Some(
                p.iter()
                    .map(|&i| (i != u32::MAX).then_some(i as usize))
                    .collect(),
            ),
            Grouped::Shared { .. } => None,
            Grouped::Owned(g) => {
                let at: std::collections::HashMap<&str, usize> = g
                    .nodes
                    .iter()
                    .enumerate()
                    .map(|(i, n)| (n.id.as_str(), i))
                    .collect();
                Some(
                    g.nodes
                        .iter()
                        .map(|n| n.parent_id.as_deref().and_then(|p| at.get(p).copied()))
                        .collect(),
                )
            }
        }
    }

    /// The node `i` of the graph's nodes followed by the groups' and references'.
    fn node(&self, i: usize) -> &arqlet_model::Node {
        match self {
            Grouped::Owned(g) => &g.nodes[i],
            Grouped::Shared { base, tail, .. } => match i.checked_sub(base.nodes.len()) {
                Some(j) => &tail[j],
                None => &base.nodes[i],
            },
        }
    }

    fn edge_count(&self) -> usize {
        match self {
            Grouped::Owned(g) => g.edges.len(),
            Grouped::Shared { base, .. } => base.edges.len(),
        }
    }

    fn resolved_edges(&self) -> Vec<&arqlet_model::Edge> {
        match self {
            Grouped::Owned(g) => overview::resolved_edges(g),
            Grouped::Shared { base, resolved, .. } => {
                resolved.iter().map(|&i| &base.edges[i as usize]).collect()
            }
        }
    }

    fn bus_flags(&self) -> Vec<bool> {
        self.nodes()
            .map(|n| n.shape == arqlet_model::NodeShape::BusLine)
            .collect()
    }

    /// The heap held beyond the shared graph.
    fn heap_bytes(&self) -> usize {
        match self {
            Grouped::Owned(g) => crate::memory::graph(g),
            Grouped::Shared {
                tail,
                resolved,
                parents,
                ..
            } => {
                parents
                    .as_ref()
                    .map_or(0, |p| p.capacity() * std::mem::size_of::<u32>())
                    + tail.capacity() * std::mem::size_of::<arqlet_model::Node>()
                    + tail
                        .iter()
                        .map(|n| {
                            n.id.capacity()
                                + n.kind.capacity()
                                + n.label.capacity()
                                + n.parent_id.as_ref().map_or(0, |p| p.capacity())
                        })
                        .sum::<usize>()
                    + resolved.capacity() * std::mem::size_of::<u32>()
            }
        }
    }

    /// The groups of `graph` (made on `base`) kept beside `base` instead of as a copy, and the hierarchy's ids named by index, when
    /// the first nodes of both are `base`'s; unchanged otherwise.
    fn sharing(
        graph: Graph,
        h: &mut overview::Hierarchy,
        base: Option<&std::sync::Arc<Graph>>,
        replaces_parents: bool,
    ) -> Grouped {
        let Some(base) = base else {
            return Grouped::Owned(graph);
        };
        let n = base.nodes.len();
        let same = graph.nodes.len() >= n
            && graph.edges.len() == base.edges.len()
            && graph.ports.is_empty()
            && graph.nodes.iter().zip(&base.nodes).all(|(a, b)| {
                a.id == b.id && a.kind == b.kind && a.label == b.label && a.shape == b.shape
            });
        if !same || !h.ids.share(base) {
            return Grouped::Owned(graph);
        }
        let resolved = overview::resolved_edge_positions(&graph)
            .into_iter()
            .map(|i| i as u32)
            .collect();
        // The groups' parents are in `graph` (made detached from the base's `parentId`); the base's nodes keep the source's.
        let parents = replaces_parents.then(|| {
            let at: std::collections::HashMap<&str, u32> = graph
                .nodes
                .iter()
                .enumerate()
                .map(|(i, n)| (n.id.as_str(), i as u32))
                .collect();
            graph
                .nodes
                .iter()
                .map(|n| {
                    n.parent_id
                        .as_deref()
                        .and_then(|p| at.get(p).copied())
                        .unwrap_or(u32::MAX)
                })
                .collect::<Vec<u32>>()
        });
        let mut tail = graph.nodes;
        tail.drain(..n);
        tail.shrink_to_fit();
        Grouped::Shared {
            base: base.clone(),
            tail: tail.into_vec(),
            resolved,
            parents,
        }
    }
}

/// The graph of a request, checked.
pub(crate) fn graph_of(v: &Value) -> Result<Graph, String> {
    // Read from the value in place: a clone of it first would hold the graph's JSON twice (#263).
    let graph =
        <Graph as serde::Deserialize>::deserialize(&v["graph"]).map_err(|e| e.to_string())?;
    checked_graph(graph)
}

/// A shared graph, checked as a request's graph is (size and validity), without a copy.
fn checked_arc(graph: std::sync::Arc<Graph>) -> Result<std::sync::Arc<Graph>, String> {
    if graph.nodes.len() > MAX_OVERVIEW_NODES {
        return Err(format!(
            "An overview takes at most {MAX_OVERVIEW_NODES} nodes"
        ));
    }
    validate(&graph)?;
    Ok(graph)
}

/// A request's graph, checked (size and validity).
pub(crate) fn checked_graph(graph: Graph) -> Result<Graph, String> {
    if graph.nodes.len() > MAX_OVERVIEW_NODES {
        return Err(format!(
            "An overview takes at most {MAX_OVERVIEW_NODES} nodes"
        ));
    }
    validate(&graph)?;
    Ok(graph)
}

/// The request without its `graph` (which nothing after the graph's reading looks at): a copy of the rest, not of the
/// graph's JSON (#263).
fn without_graph(v: &Value) -> Value {
    match v {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(key, _)| key.as_str() != "graph")
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// The options the cluster hierarchy depends on (and nothing else): a session lays out again on the hierarchy it has
/// while they stay the same.
/// The groups, which are most of a lens's weight, are kept as their digest (length and hash of their text): a key that held them
/// would hold a copy of them beside the lens's own, twice (the session's key and the last layout's).
/// Provisional (#908): the groups are a lens's parent rows, which replace the graph's `parentId` in this lens.
fn replaces_parents_of(v: &Value) -> bool {
    v.get("groupsReplaceParents").and_then(Value::as_bool) == Some(true)
}

fn hierarchy_key(v: &Value, options: &OverviewOptions) -> Value {
    let mut key = json!({
        "communities": options.communities,
        "communityAlgorithm": options.detection.algorithm,
        "communityResolution": options.detection.resolution,
        "satellites": options.satellites,
        "groups": v["options"].get("groups").map(groups_digest),
        "compressGroups": v["options"].get("compressGroups"),
        "hubs": v["options"].get("hubs"),
    });
    // Provisional (#296): only when given, so the key of a request without a naming rule is the one it was.
    if let Some(naming) = v["options"].get("naming").filter(|n| !n.is_null()) {
        key["naming"] = naming.clone();
    }
    // Provisional (#530): only a containment lens has these keys, so the key of every other lens is as it was.
    if containment_of(v) {
        key["containment"] = json!(true);
        key["split"] = json!(containment_split_of(v));
    }
    // Provisional (#464): only a lens with attributed reference edges has this key.
    if reference_edges_of(v) {
        key["referenceEdges"] = json!("attributed");
    }
    // Provisional (#906): only a request with the option has this key.
    if canonical_order_of(v) {
        key["canonicalOrder"] = json!(true);
    }
    if replaces_parents_of(v) {
        key["replacesParents"] = json!(true);
    }
    // Provisional (ADR 0050): only a lens with a subgraph has this key (the hash of the expression), as the hierarchy is of the members.
    if let Some(subgraph) = v.get("subgraph").filter(|s| !s.is_null()) {
        if let Ok(hash) = crate::subgraph::hash(subgraph) {
            key["subgraph"] = json!(hash);
        }
    }
    key
}

/// Provisional (#906): whether the request orders the graph's nodes and edges by id before the overview is made (`canonicalOrder`).
fn canonical_order_of(v: &Value) -> bool {
    v["options"]
        .get("canonicalOrder")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// Provisional (#906): the graph with its nodes and edges ordered by id (byte order of the id; ids are unique), so that the overview
/// does not depend on the order a session's history left the lists in.
fn in_id_order(graph: &Graph) -> Graph {
    let mut sorted = graph.clone();
    sorted.nodes.stable_sort_by(|a, b| a.id.cmp(&b.id));
    sorted.edges.stable_sort_by(|a, b| a.id.cmp(&b.id));
    sorted
}

/// Provisional (#464, ADR 0034 section 15): reads the option `referenceEdges`: `"none"` (false here) or `"attributed"` (true).
fn reference_edges_option(value: &Value) -> Result<bool, String> {
    match value.as_str() {
        Some("none") => Ok(false),
        Some("attributed") => Ok(true),
        _ => Err("Overview option referenceEdges must be \"none\" or \"attributed\"".into()),
    }
}

/// Whether the request attributes edges to references (`options.referenceEdges: "attributed"`; read from a request `options_of` accepted).
fn reference_edges_of(v: &Value) -> bool {
    v["options"]
        .get("referenceEdges")
        .and_then(|r| reference_edges_option(r).ok())
        .unwrap_or(false)
}

/// The `split` of the default containment lens (ADR 0034 section 13): the number of children the old default, `communities`, divided at.
pub const DEFAULT_CONTAINMENT_SPLIT: u64 = 120;

/// Provisional (#530, ADR 0034 section 13): whether the request follows the containment. It does unless it says `containment: false`:
/// a request without the option opens on the containment lens, `{split: 120}` (the default decided on 2026-12-12).
fn containment_of(v: &Value) -> bool {
    match v["options"].get("containment") {
        Some(Value::Bool(b)) => *b,
        _ => true,
    }
}

/// Provisional (#530): reads the option `containment`: `true`, `false`, or `{split: N}` with N a whole number of at least 1.
/// Returns the split (`None`: nothing is divided).
fn containment_option(value: &Value) -> Result<Option<u64>, String> {
    const MESSAGE: &str = "Overview option containment must be true, false or {split: N} with N a whole number of at least 1";
    match value {
        Value::Bool(_) => Ok(None),
        Value::Object(o) => {
            if o.keys().any(|k| k != "split") {
                return Err(MESSAGE.to_string());
            }
            match o.get("split") {
                None => Ok(None),
                Some(n) => match n.as_u64() {
                    Some(n) if (1..=u64::from(u32::MAX)).contains(&n) => Ok(Some(n)),
                    _ => Err(MESSAGE.to_string()),
                },
            }
        }
        _ => Err(MESSAGE.to_string()),
    }
}

/// The `split` of a containment request (`None`: never divide; read from a request that `options_of` accepted). Without the option
/// the default lens divides at the request's `communities` when it gives one (0: never), else at `DEFAULT_CONTAINMENT_SPLIT`.
fn containment_split_of(v: &Value) -> Option<u64> {
    match v["options"].get("containment") {
        None => match v["options"].get("communities").and_then(Value::as_u64) {
            Some(0) => None,
            Some(n) => Some(n),
            None => Some(DEFAULT_CONTAINMENT_SPLIT),
        },
        Some(c) => containment_option(c).ok().flatten(),
    }
}

/// Provisional (#530): the number of children above which a container is divided into communities. Without the containment mode
/// `options.communities`. In it the containment is the hierarchy: a container is divided only when it has more children than
/// `containment.split` (0, never, without one; the request's `nodeBudget` plays no part), and a graph without any containment
/// (every node a root) as the default does, with `options.communities`.
fn containment_split(v: &Value, options: &OverviewOptions, h: &overview::Hierarchy) -> usize {
    if !containment_of(v) {
        return options.communities;
    }
    if h.parent.iter().all(Option::is_none) {
        return options.communities;
    }
    let over = containment_split_of(v).map_or(0, |b| usize::try_from(b).unwrap_or(usize::MAX));
    // No container above it: the hierarchy is the containment as it stands (0 keeps no cluster, and skips the work of looking for them).
    if h.roots.len() <= over && h.children.iter().all(|c| c.len() <= over) {
        0
    } else {
        over
    }
}

/// Provisional (#376): a request's `groups` must be the object the data gives, never a string: a string is the digest form
/// `groups_digest` makes internally, and a request that passed it through would match a hierarchy by digest unchecked.
fn refuse_string_groups(v: &Value) -> Result<(), String> {
    match v["options"].get("groups") {
        Some(Value::String(_)) => Err("Overview option groups must be an object mapping node ids to a path (or to a list of paths); a string is refused".into()),
        _ => Ok(()),
    }
}

/// Provisional (#376): the digest of a groups value, as a string `g:<length>:<hash>` of its text.
fn groups_digest(groups: &Value) -> Value {
    match groups {
        Value::String(s) if s.starts_with("g:") => groups.clone(),
        _ => {
            // 128 bits (two lanes): the digest keys the hierarchy index, which every client of one source shares.
            let text = groups.to_string();
            let mut hash = cache::Hasher::new();
            hash.text(&text);
            let (a, b) = hash.finish().parts();
            json!(format!("g:{}:{a:016x}{b:016x}", text.len()))
        }
    }
}

/// A hierarchy key as an older snapshot wrote it (with the groups in it) in the form `hierarchy_key` makes.
fn compact_key(mut key: Value) -> Value {
    if let Some(groups) = key.get_mut("groups").filter(|g| !g.is_null()) {
        *groups = groups_digest(groups);
    }
    key
}

/// Provisional (#513, ADR 0034 section 12): what the hierarchy index keeps per lens: the graph with the groups the data gives (`Grouped`,
/// shared) and its *base* hierarchy, the containment before communities, satellites and places. `given` is the number of nodes the graph had
/// before the groups (the buses expanded).
pub(crate) struct Base {
    grouped: std::sync::Arc<Grouped>,
    h: std::sync::Arc<overview::Hierarchy>,
    given: usize,
}

/// The graph with the groups the data gives and its base hierarchy (what `hierarchy_of` builds first, and what the index keeps).
fn build_base(graph: &std::sync::Arc<Graph>, v: &Value) -> Result<Base, String> {
    let ordered;
    let graph = if canonical_order_of(v) {
        ordered = std::sync::Arc::new(in_id_order(graph));
        &ordered
    } else {
        graph
    };
    // Provisional (#908): a lens of parent rows replaces the graph's `parentId` (the source graph is not touched, and no copy of
    // it is made to clear it: the groups are made detached from it).
    let replace = replaces_parents_of(v);
    // Groups the data gives (node id → path of group names), as containers of kind `group`, the same as an import's
    // `groups`; communities then divide what is still large.
    let given_groups: BTreeMap<String, arqlet_model::GroupPaths> = match v["options"].get("groups") {
        Some(g) => serde::Deserialize::deserialize(g).map_err(|e: serde_json::Error| {
            format!(
                "Overview option groups must map node ids to a path (or, for several groups, a list of paths) whose steps are a name or {{id, label?}} (no other keys): {e}"
            )
        })?,
        None => Default::default(),
    };
    let steps = |path: Vec<arqlet_model::GroupStep>| -> Vec<arqlet_layout::communities::GroupStep> {
        path.into_iter()
            .map(|step| match step {
                arqlet_model::GroupStep::Name(name) => (None, name),
                arqlet_model::GroupStep::Identified(g) => {
                    let name = g.label.unwrap_or_else(|| g.id.clone());
                    (Some(g.id), name)
                }
            })
            .collect()
    };
    // Multiple membership (ADR 0034, #376): the first path of a list is the primary place, the others are references.
    let attribute = reference_edges_of(v);
    let mut any_list = false;
    let mut groups: BTreeMap<String, Vec<arqlet_layout::communities::GroupStep>> = BTreeMap::new();
    let mut others: BTreeMap<String, Vec<Vec<arqlet_layout::communities::GroupStep>>> =
        BTreeMap::new();
    for (node, paths) in given_groups {
        match paths {
            arqlet_model::GroupPaths::One(path) => {
                groups.insert(node, steps(path));
            }
            arqlet_model::GroupPaths::Several(mut paths) => {
                any_list = true;
                if paths.is_empty() {
                    continue;
                }
                let first = paths.remove(0);
                groups.insert(node.clone(), steps(first));
                if !paths.is_empty() {
                    others.insert(node, paths.into_iter().map(&steps).collect());
                }
            }
        }
    }
    // Provisional (#464): `referenceEdges` without a list of paths would do nothing and is likely a mistake.
    if attribute && !any_list {
        return Err(
            "Overview option referenceEdges: \"attributed\" needs a list of paths in groups (a node in several groups)"
                .into(),
        );
    }
    let compress = v["options"]
        .get("compressGroups")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    // #147: buses given as data (`Graph.buses` with taps) are nodes of shape `busLine` with one edge per tap, as the
    // layout and `trace` see them, so the overview draws their bus lines too.
    let t_groups = arqlet_model::clock::now();
    let expanded = arqlet_layout::with_bus_nodes(graph);
    let given = expanded.as_ref().unwrap_or(graph).nodes.len();
    let make_groups = if replace {
        arqlet_layout::communities::with_detached_group_references
    } else {
        arqlet_layout::communities::with_group_references
    };
    let (with_groups, _) = make_groups(
        expanded.as_ref().unwrap_or(graph),
        &groups,
        &others,
        compress,
        attribute,
    )?;
    // The groups are in the graph now: do not hold them through the clustering (#488).
    drop((groups, others));
    arqlet_model::clock::mark("hierGroups", t_groups);
    let t_base = arqlet_model::clock::now();
    let mut h = overview::hierarchy(&with_groups);
    arqlet_model::clock::mark("hierBase", t_base);
    let t_share = arqlet_model::clock::now();
    // Attributed edges are the groups' own (their ends moved onto references): the graph's edge list is not shared then.
    let grouped = Grouped::sharing(
        with_groups,
        &mut h,
        Some(graph).filter(|_| !attribute),
        replace,
    );
    arqlet_model::clock::mark("hierShare", t_share);
    Ok(Base {
        grouped: std::sync::Arc::new(grouped),
        h: std::sync::Arc::new(h),
        given,
    })
}

/// The ids of `h` named by index in the shared graph of `grouped`, when it shares one (the hierarchies made from the base keep what the base has).
fn share_ids(grouped: &Grouped, h: &mut overview::Hierarchy) {
    if let Grouped::Shared { base, .. } = grouped {
        h.ids.share(base);
    }
}

type Built = (
    std::sync::Arc<Grouped>,
    std::sync::Arc<overview::Hierarchy>,
    Option<FromPlaces>,
);

/// The graph with the groups the data gives, and its cluster hierarchy: with `start.nodes`, the clusters of those
/// places continue (`clusters_by_id`). Louvain runs within `budget` (#211).
///
/// Provisional (#513, ADR 0034 section 12): from the revision's hierarchy index. The graph with its groups and its base hierarchy
/// are built once per lens and kept (`derived`); a request without places takes the kept hierarchy of its options whole, and one with
/// places clones the base and clusters it from them. The hierarchy built is the one the same steps gave before the index.
fn hierarchy_of(
    graph: &std::sync::Arc<Graph>,
    derived: &derived::RevisionDerived,
    key: &Value,
    v: &Value,
    options: &OverviewOptions,
    budget: &mut Budget,
) -> Result<Built, String> {
    let mut base_key_value =
        json!({"groups": key["groups"], "compressGroups": key["compressGroups"]});
    // Provisional (#530): the containment mode is part of the lens's key (a plain lens keeps its key).
    if containment_of(v) {
        base_key_value["containment"] = json!(true);
    }
    // Provisional (#464): attribution changes the base's edges, so it is part of the lens's base key.
    if reference_edges_of(v) {
        base_key_value["referenceEdges"] = json!("attributed");
    }
    if canonical_order_of(v) {
        base_key_value["canonicalOrder"] = json!(true);
    }
    if replaces_parents_of(v) {
        base_key_value["replacesParents"] = json!(true);
    }
    let base_key = base_key_value.to_string();
    let base = match derived.base(&base_key) {
        Some(base) => base,
        None => {
            let base = std::sync::Arc::new(build_base(graph, v)?);
            derived.put_base(base_key.clone(), base)
        }
    };
    // Hubs: left out of Louvain, so that one hub does not pull its container into one community.
    let hubs: arqlet_model::CommunityHubs = match v["options"].get("hubs") {
        Some(h) => serde_json::from_value(h.clone())
            .map_err(|e| format!("Overview option hubs must be {{minLinks?, nodes?}}: {e}"))?,
        None => Default::default(),
    };
    let hubs = crate::hubs_of(&hubs);
    let split_over = containment_split(v, options, &base.h);
    if let Some(places) = places_of(v)? {
        let t_clusters = arqlet_model::clock::now();
        let (mut h, kept) = overview::clusters_by_id_within(
            (*base.h).clone(),
            &places,
            split_over,
            &hubs,
            &options.detection,
            options.satellites,
            budget,
        )?;
        arqlet_model::clock::mark("hierClusters", t_clusters);
        share_ids(&base.grouped, &mut h);
        return Ok((
            base.grouped.clone(),
            std::sync::Arc::new(h),
            Some((places, kept, base.given)),
        ));
    }
    let fresh_key = key.to_string();
    if let Some((h, clustering)) = derived
        .fresh(&fresh_key)
        .filter(|(_, clustering)| *clustering <= budget.limit)
    {
        budget.accept("clustering", clustering);
        return Ok((base.grouped.clone(), h, None));
    }
    let t_clusters = arqlet_model::clock::now();
    let mut h = overview::with_satellites(
        overview::with_communities_within(
            (*base.h).clone(),
            split_over,
            &hubs,
            &options.detection,
            budget,
        )?,
        options.satellites,
    )?;
    arqlet_model::clock::mark("hierClusters", t_clusters);
    share_ids(&base.grouped, &mut h);
    // Neither communities nor satellites added a cluster: the base itself (one hierarchy held, not two).
    let h = if h.ids.len() == base.h.ids.len() && h.parent == base.h.parent {
        base.h.clone()
    } else {
        std::sync::Arc::new(h)
    };
    // Only a complete clustering is kept: a hierarchy with containers the budget left unsplit is not the one a request without budget gets.
    let h = if !budget.exhausted {
        derived.put_fresh(fresh_key, base_key, h, budget.clustering)
    } else {
        h
    };
    Ok((base.grouped.clone(), h, None))
}

/// Lays out a hierarchy (of `graph`, with its groups) as the request `v` says (options, hints, representation). With a
/// work budget (#211; its request and the budget the clustering left), the containers are arranged within it and the
/// answer reports the work.
fn lay_out(
    source: &Graph,
    graph: &Grouped,
    h: &overview::Hierarchy,
    from_places: Option<&FromPlaces>,
    v: &Value,
    options: &OverviewOptions,
    threads: usize,
    work: Option<(WorkRequest, Budget)>,
) -> Result<(Overview, Option<Places>), String> {
    // Provisional (#490): a node budget lays out the nodes it shows; more roots than the budget are wrapped first.
    let cutting = cut::request_of(v)?;
    let wrapped;
    if cutting.is_some() && h.ids.iter().any(|id| id == overview::cut::REST_ID) {
        return Err(format!(
            "Overview nodeBudget gathers the roots it leaves out in a container with the id {}; a node of the graph has that id",
            overview::cut::REST_ID
        ));
    }
    // Provisional (#296): computed on the hierarchy before a budget wraps and cuts it.
    let lens_parents = replaces_parents_of(v)
        .then(|| graph.lens_parents())
        .flatten();
    let lens = lens_parents.as_deref().map(|parents| naming::LensTree {
        parents,
        grouped: graph,
    });
    let colored = color::of(v, h, source, lens.as_ref())?;
    let uncut = h;
    let h = match cutting.as_ref().and_then(|c| c.wrapped(h)) {
        Some(w) => {
            wrapped = w;
            &wrapped
        }
        None => h,
    };
    let (refuse, mut budget) = match work {
        Some((request, budget)) => (request.refuse, Some(budget)),
        None => (false, None),
    };
    // Refused before the hints are read: a hierarchy cut by the budget may not fit them.
    if refuse && budget.as_ref().is_some_and(|b| b.exhausted) {
        return Err(refusal(h, budget.as_ref().unwrap()));
    }
    let cut = budget.as_ref().is_some_and(|b| !b.unclustered.is_empty());
    let t_hints = arqlet_model::clock::now();
    let (mut hints, continuation, ignored) = hints_of(v, h, from_places, cut, options)?;
    // Provisional (#532, second step): the rows of the leaves give their boxes' sizes; a leaf's radius is the half diagonal of its own box
    // (one a host gives in `radii` wins).
    let node_rows = ports::read_rows(v, h, source)?;
    for (i, list) in node_rows.values() {
        if !list.is_empty() {
            let (w, hgt) = ports::box_of(list);
            hints.radius.entry(*i).or_insert_with(|| box_radius(w, hgt));
        }
    }
    arqlet_model::clock::mark("hints", t_hints);
    let carried = continuation.as_ref().is_some_and(|c| c.carried.is_some());
    let plan = cutting.map(|c| c.plan(h, options, &mut hints));
    let mut packed: Vec<i64> = Vec::new();
    // What became of the containers to fill (#235).
    let (mut filled, mut unfit): (Vec<i64>, Vec<(i64, f64)>) = (Vec::new(), Vec::new());
    let mut over: Vec<i64> = Vec::new();
    // `edgeData`: each edge's kind and weight in the answer.
    let edge_data = edge_data_of(v)?;
    let leaf_box = leaf_box_of(v)?;
    if leaf_box.is_some() && flag_of(v, "edgeIds")? {
        return Err(
            "Overview leafShape box does not combine with edgeIds: a merged edge has no single id"
                .into(),
        );
    }
    // `containerStats` (#236): the inner-edge share and modularity per container, of the hierarchy alone.
    let container_stats = flag_of(v, "containerStats")?.then(|| stats_of(h));
    // `busRows`: the members of every node of shape `busLine`, from the resolved edges (other buses left out).
    let rows_wanted = options.rows.contains_key(&usize::MAX);
    let mut options = options.clone();
    if rows_wanted {
        options.rows.clear();
        let bus = graph.bus_flags();
        let is_bus = |i: usize| bus.get(i).copied().unwrap_or(false);
        for &(a, b) in &h.edges {
            if is_bus(a) && !is_bus(b) {
                options.rows.entry(a).or_default().push(b);
            } else if is_bus(b) && !is_bus(a) {
                options.rows.entry(b).or_default().push(a);
            }
        }
        for members in options.rows.values_mut() {
            members.sort_unstable();
            members.dedup();
        }
    }
    let options = &options;
    let mut levels = overview::levels(&h);
    if let Some(plan) = &plan {
        for level in &mut levels {
            level.retain(|&c| plan.arranges(c));
        }
        levels.retain(|level| !level.is_empty());
    }
    let mut arrangements: BTreeMap<Container, Arrangement> = BTreeMap::new();
    let t_arrange = arqlet_model::clock::now();
    for level in &levels {
        let radius = overview::radii(&h, &arrangements, &options, &hints);
        let done = match budget.as_mut() {
            None => crate::parallel_map(level, threads, |&container| {
                overview::arrange(&h, container, &radius, &options, hints.start.as_ref())
            }),
            Some(budget) => {
                let start = hints.start.as_ref();
                let tried = arrange_level(level, threads, budget, &|container, meter| {
                    overview::arrange_metered(&h, container, &radius, &options, start, meter)
                });
                if refuse && budget.exhausted {
                    return Err(refusal(h, budget));
                }
                level
                    .iter()
                    .zip(tried)
                    .map(|(&container, done)| {
                        done.unwrap_or_else(|| {
                            let (a, how) =
                                overview::fallback(&h, container, &radius, &options, start);
                            // A container to fill that the budget left out keeps its places, and is listed as
                            // packed so that the host asks again (#235).
                            // A container to fill that the budget left out (#235): kept, or packed if it changed
                            // too; reported in `fill.overBudget`.
                            if a.filled.is_none()
                                && start.is_some_and(|p| p.fill.contains_key(&container))
                            {
                                over.push(container_index(container));
                            }
                            if how == Fallback::Packed {
                                packed.push(container_index(container));
                            }
                            a
                        })
                    })
                    .collect()
            }
        };
        for (&container, a) in level.iter().zip(&done) {
            match a.filled {
                Some(Filled::InDisc) => filled.push(container_index(container)),
                Some(Filled::Unfit(needed)) => {
                    unfit.push((container_index(container), round(needed)))
                }
                None => {}
            }
        }
        arrangements.extend(level.iter().copied().zip(done));
        overview::carry_shifts(&mut hints, level, &arrangements);
    }
    arqlet_model::clock::mark("arrangement", t_arrange);
    packed.sort_unstable();
    filled.sort_unstable();
    unfit.sort_unstable_by_key(|&(c, _)| c);
    over.sort_unstable();
    let fill = ignored.fill.map(|ignored| OverviewFill {
        filled,
        over_budget: over,
        unfit: unfit.iter().map(|&(c, _)| c).collect(),
        needed: unfit.iter().map(|&(_, r)| r).collect(),
        ignored,
    });
    let work = budget.map(|b| {
        let mut unclustered: Vec<i64> = b.unclustered.iter().map(|&c| container_index(c)).collect();
        unclustered.sort_unstable();
        OverviewWork {
            budget: b.limit,
            used: b.used,
            clustering: b.clustering,
            limited: b.exhausted,
            unclustered,
            packed,
            start_ignored: ignored.start,
            radii_ignored: ignored.radii,
        }
    });
    let t_assemble = arqlet_model::clock::now();
    let o = overview::assemble(&h, &arrangements, &options, &hints);
    arqlet_model::clock::mark("assemble", t_assemble);
    let t_arrays = arqlet_model::clock::now();
    let parent: Vec<i64> = h
        .parent
        .iter()
        .map(|p| p.map_or(-1, |p| p as i64))
        .collect();
    let edges: Vec<u32> = h
        .edges
        .iter()
        .flat_map(|&(a, b)| [a as u32, b as u32])
        .collect();
    // The links of every container between its children, flat: child, child, number of edges.
    let mut links: Vec<f64> = Vec::new();
    for l in &h.links {
        for &(a, b, w) in l {
            links.extend([a as f64, b as f64, w]);
        }
    }
    let containers = arrangements.len() - 1;
    // Node kinds as a table and an index per node, for rules of the data (ADR 0018, addendum).
    let mut kinds: Vec<&str> = Vec::new();
    let mut kind_index: BTreeMap<&str, u32> = BTreeMap::new();
    // Clusters the overview added are of kind `community`.
    let kind: Vec<u32> = graph
        .nodes()
        .map(|node| node.kind.as_str())
        .chain(std::iter::repeat_n("community", h.ids.len() - h.real))
        .map(|k| {
            *kind_index.entry(k).or_insert_with(|| {
                kinds.push(k);
                kinds.len() as u32 - 1
            })
        })
        .collect();
    let representation = representation_of(v, h, &kinds)?;
    let labels: Vec<&str> = graph.nodes().map(|n| n.label.as_str()).collect();
    // Kinds as a table in order of first use, as for nodes; weights only when an edge counts more than once.
    let (mut edge_kinds, mut edge_kind, mut edge_weight) = (None, None, None);
    if edge_data {
        let resolved = graph.resolved_edges();
        let mut table: Vec<String> = Vec::new();
        let mut at: BTreeMap<&str, u32> = BTreeMap::new();
        edge_kind = Some(
            resolved
                .iter()
                .map(|e| {
                    *at.entry(e.kind.as_str()).or_insert_with(|| {
                        table.push(e.kind.clone());
                        table.len() as u32 - 1
                    })
                })
                .collect(),
        );
        edge_kinds = Some(table);
        edge_weight = resolved
            .iter()
            .any(|e| e.count() > 1)
            .then(|| resolved.iter().map(|e| e.count() as u32).collect());
    }
    // `edgeIds` (#241): the resolved edges' ids, indexed as `edges`.
    let edge_ids = flag_of(v, "edgeIds")?.then(|| {
        graph
            .resolved_edges()
            .iter()
            .map(|e| e.id.clone())
            .collect::<Vec<String>>()
    });
    let count = |n: usize| n as u32;
    let (x, y) = (
        o.x.iter().map(|&x| round(x)).collect::<Vec<f64>>(),
        o.y.iter().map(|&y| round(y)).collect::<Vec<f64>>(),
    );
    let root_radius = round(o.root_radius);
    let shown_by = flag_of(v, "shownBy")?.then(|| shown_by_of(h, &kinds, &kind, &representation));
    let movement = match from_places {
        Some((places, _, given)) if carried => Some(movement_of(
            h,
            places,
            *given,
            &x,
            &y,
            root_radius,
            plan.as_ref(),
        )),
        _ => None,
    };
    // `focus` (ADR 0034): the anchor holds when the focus node is where it was; else say how far it moved.
    let (focus_held, focus_displacement) = match (focus_of(v)?, from_places) {
        (Some(focus), Some((places, _, _))) => {
            let at = h
                .ids
                .iter()
                .position(|id| *id == focus)
                .filter(|&i| plan.as_ref().is_none_or(|p| p.shown(i)));
            match (at, places.get(&focus)) {
                (Some(at), Some(place)) => {
                    let d = round((x[at] - place.x).hypot(y[at] - place.y));
                    (Some(d <= 0.02), (d > 0.02).then_some(d))
                }
                _ => (None, None),
            }
        }
        _ => (None, None),
    };
    let references = references_of(h, &kinds, &kind);
    // Only a lens that asks for attributed edges says how many of its nodes are references: other answers stay as they were.
    let reference_count = references
        .as_ref()
        .filter(|_| reference_edges_of(v))
        .map(|r| count(r.reference.len()));
    let ignored_samples = ignored_samples_of(v)?;
    let mut overview = Overview {
        schema_version: 1,
        representation,
        ids: h.ids.to_vec(),
        // Each node's label, so that a viewer names nodes as the data does; the clusters the overview added are named
        // after their most connected member (`cluster_labels`).
        labels: labels
            .iter()
            .map(|l| l.to_string())
            .chain(naming::cluster_labels(
                h,
                &labels,
                naming::rule_of(v)?.as_ref(),
                source,
                lens.as_ref(),
                &naming::hubs(v)?,
            ))
            .collect(),
        parent,
        x,
        y,
        r: o.radius.iter().map(|&r| round(r)).collect(),
        root_radius,
        kinds: kinds.iter().map(|k| k.to_string()).collect(),
        kind,
        bus_lines: overview::bus_lines(
            graph.bus_flags(),
            &h.parent,
            &h.edges,
            &o.x,
            &o.y,
            options.node_radius,
        )
        .into_iter()
        .map(|mut l| {
            for v in [&mut l.x1, &mut l.y1, &mut l.x2, &mut l.y2] {
                *v = round(*v);
            }
            l.feet.iter_mut().for_each(|v| *v = round(*v));
            l
        })
        .collect(),
        edges,
        links,
        stats: OverviewStats {
            nodes: count(h.ids.len()),
            containers: count(containers),
            communities: count(h.ids.len() - h.real),
            levels: count(levels.len()),
            edges: count(h.edges.len()),
            unresolved_edges: count(graph.edge_count() - h.edges.len()),
            overlaps: count(o.overlaps),
            references: reference_count,
        },
        box_width: leaf_box.map(|(w, _)| leaf_column(h, w, &node_rows, true)),
        box_height: leaf_box.map(|(_, hgt)| leaf_column(h, hgt, &node_rows, false)),
        ports: None,
        rows: None,
        edge_kinds,
        edge_kind,
        edge_weight,
        edge_ids,
        merged_edges: None,
        edge_origins: None,
        container_stats,
        continuation,
        work,
        fill,
        movement,
        focus_held,
        focus_displacement,
        shown_by,
        references,
        ignored_counts: None,
        colors: None,
        purity: None,
        cut: None,
        version: None,
        hint: None,
        placed_labels: None,
        labels_omitted: None,
        labels_dropped: None,
        subgraph: None,
        routes: None,
    };
    // Provisional (#714): the boxes of the labelled edges, before the cut folds edges (a folded edge is not drawn).
    if let Some(specs) = labels::of(v)? {
        let drawn: Vec<labels::Drawn> = graph
            .resolved_edges()
            .iter()
            .zip(&h.edges)
            .filter(|(_, &(a, b))| plan.as_ref().is_none_or(|p| p.shown(a) && p.shown(b)))
            .map(|(e, &ends)| labels::Drawn { id: &e.id, ends })
            .collect();
        let (placed, omitted) =
            labels::place(&specs, &drawn, &overview.x, &overview.y, &overview.r);
        overview.placed_labels = Some(placed);
        overview.labels_omitted = (!omitted.is_empty()).then_some(omitted);
    }
    if let Some(samples) = ignored_samples {
        compact_ignored(&mut overview, samples);
    }
    // The nodes the budget left out leave the answer; a session keeps the places of all of them (radius -1 for those).
    let full = plan.map(|plan| plan.apply(&mut overview, h, levels.len(), edge_data));
    if let Some(colored) = colored {
        colored.place(&mut overview, uncut, full.is_some());
    }
    if leaf_box.is_some() {
        merge_parallel_edges(&mut overview, full.is_none());
    }
    if ports_level(v)? {
        ports::attach(&mut overview, source, &node_rows);
    }
    ports::attach_rows(&mut overview, &node_rows);
    name_merged_edges(&mut overview, graph);
    // Provisional (#1042): the routes of the edges that the answer holds, after the cut and the merge of parallel lines.
    if routes::of(v)? {
        overview.routes = Some(routes::attach(&overview));
    }
    // Provisional (#712): the labels of the nodes that the answer holds, after the cut and the edge labels.
    if let Some(request) = node_labels::of(v)? {
        node_labels::place(&request, &mut overview)?;
    }
    arqlet_model::clock::mark("arrays", t_arrays);
    Ok((overview, full))
}

/// Provisional (#532): one size per node, `size` for a leaf and 0 for a container; a leaf with rows (`nodeRows`, the second step) has
/// the size its rows need (the width with `width`, else the height).
fn leaf_column(
    h: &overview::Hierarchy,
    size: f64,
    rows: &ports::NodeRows,
    width: bool,
) -> Vec<f64> {
    let mut sized: BTreeMap<usize, f64> = BTreeMap::new();
    for (i, list) in rows.values() {
        if !list.is_empty() {
            let (w, hgt) = ports::box_of(list);
            sized.insert(*i, if width { w } else { hgt });
        }
    }
    h.children
        .iter()
        .enumerate()
        .map(|(i, c)| {
            if c.is_empty() {
                round(sized.get(&i).copied().unwrap_or(size))
            } else {
                0.
            }
        })
        .collect()
}

/// Provisional (#532): edges between the same two nodes in the same direction become one edge: the kind of the first, the weights
/// added (when the answer has them), in the order of the first. The two directions stay two edges and a self-loop stays one.
///
/// Provisional (#731): with `named` (the lines are the graph's resolved edges, so no node budget has aggregated them), the edges
/// each line stands for are kept for `mergedEdges`.
fn merge_parallel_edges(o: &mut Overview, named: bool) {
    let mut at: std::collections::HashMap<(u32, u32), usize> = std::collections::HashMap::new();
    let (mut edges, mut kinds, mut weights): (Vec<u32>, Vec<u32>, Vec<u32>) =
        (Vec::new(), Vec::new(), Vec::new());
    let mut origins = arqlet_model::OverviewEdgeOrigins::default();
    for (k, pair) in o.edges.chunks_exact(2).enumerate() {
        let weight = o.edge_weight.as_ref().map_or(1, |w| w[k]);
        match at.get(&(pair[0], pair[1])) {
            Some(&pos) => {
                weights[pos] = weights[pos].saturating_add(weight);
                let first = origins.first[pos];
                origins
                    .more
                    .entry(pos as u32)
                    .or_insert_with(|| vec![first])
                    .push(k as u32);
            }
            None => {
                at.insert((pair[0], pair[1]), weights.len());
                origins.first.push(k as u32);
                edges.extend([pair[0], pair[1]]);
                kinds.push(o.edge_kind.as_ref().map_or(0, |ks| ks[k]));
                weights.push(weight);
            }
        }
    }
    if let (Some(table), true) = (&o.edge_kinds, o.edge_kind.is_some()) {
        // Keep only the kinds a remaining edge uses, in order of first use.
        let mut used: Vec<String> = Vec::new();
        let mut at: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
        for k in &mut kinds {
            *k = *at.entry(*k).or_insert_with(|| {
                used.push(table[*k as usize].clone());
                used.len() as u32 - 1
            });
        }
        o.edge_kinds = Some(used);
    }
    if o.edge_kind.is_some() {
        o.edge_kind = Some(kinds);
        o.edge_weight = weights.iter().any(|&w| w > 1).then_some(weights);
    }
    o.stats.edges = (edges.len() / 2) as u32;
    o.edges = edges;
    o.edge_origins = named.then_some(origins);
}

/// Provisional (#731): names the edges of the lines that stand for more than one (`mergedEdges`), from the origins the stages that
/// merge left. Nothing is added when no line merges, so an answer without parallel edges is as it was.
fn name_merged_edges(o: &mut Overview, graph: &Grouped) {
    let Some(origins) = o.edge_origins.take() else {
        return;
    };
    let resolved = graph.resolved_edges();
    let merged: Vec<arqlet_model::OverviewMergedEdge> = origins
        .more
        .iter()
        .filter(|(_, members)| members.len() > 1)
        .map(|(&k, members)| {
            let mut members = members.clone();
            members.sort_unstable();
            let mut kinds: Vec<String> = Vec::new();
            let mut kind_counts: BTreeMap<String, u32> = BTreeMap::new();
            for &m in &members {
                let kind = &resolved[m as usize].kind;
                *kind_counts.entry(kind.clone()).or_insert(0) += 1;
                if !kinds.contains(kind) {
                    kinds.push(kind.clone());
                }
            }
            arqlet_model::OverviewMergedEdge {
                edge: k,
                edge_ids: members
                    .iter()
                    .map(|&m| resolved[m as usize].id.clone())
                    .collect(),
                kinds,
                kind_counts,
                count: members.len() as u32,
            }
        })
        .collect();
    o.merged_edges = (!merged.is_empty()).then_some(merged);
}

/// Whether a request is answered with positions only: `positionsOnly`, and not `shownBy` (the mapping depends on the
/// representation, which may have changed, so the whole overview is answered).
fn positions_only(v: &Value) -> bool {
    v["positionsOnly"].as_bool() == Some(true)
        && v["shownBy"].as_bool() != Some(true)
        // The values depend on the request's source (section 17), as the mapping of `shownBy` does.
        && v["options"].get("colorBy").is_none_or(Value::is_null)
        // Provisional (#714): the boxes follow the places.
        && v["options"].get("edgeLabels").is_none_or(Value::is_null)
        // Provisional (#1042): the routes follow the places.
        && v["options"].get("edgeRoutes").is_none_or(Value::is_null)
        && v["options"]
            .get("purity")
            .is_none_or(|p| p.is_null() || p == &Value::Bool(false))
        // Provisional (#532, second step): the ports follow the places, so level 3 answers whole.
        && v["leafShape"].as_str() != Some("ports")
        && v.get("focus").is_none_or(Value::is_null)
}

/// The references of a multiple membership (ADR 0034, #376), read from the hierarchy: a leaf of kind `reference` with
/// the id `ref:<id of an ancestor group>:<node id>` whose node is a real node of the overview. (A community the
/// clustering put between the group and the leaf does not matter: the id names the group.) `None` without any.
fn references_of(
    h: &overview::Hierarchy,
    kinds: &[&str],
    kind: &[u32],
) -> Option<arqlet_model::OverviewReferences> {
    use arqlet_layout::communities::{REFERENCE_KIND, REFERENCE_PREFIX};
    let at: std::collections::HashMap<&str, usize> = h
        .ids
        .iter()
        .take(h.real)
        .enumerate()
        .map(|(i, id)| (id.as_str(), i))
        .collect();
    let mut found = arqlet_model::OverviewReferences::default();
    for (i, id) in h.ids.iter().enumerate().take(h.real) {
        if !id.starts_with(REFERENCE_PREFIX) || kinds[kind[i] as usize] != REFERENCE_KIND {
            continue;
        }
        let Some((group, node)) = arqlet_layout::communities::parse_reference(id) else {
            continue;
        };
        let node = std::iter::successors(h.parent[i], |&p| h.parent[p])
            .any(|p| h.ids[p] == group)
            .then(|| at.get(node.as_str()).copied())
            .flatten()
            .filter(|&of| kinds[kind[of] as usize] != REFERENCE_KIND);
        if let Some(of) = node.filter(|&of| of != i) {
            found.reference.push(i as u32);
            found.of.push(of as u32);
        }
    }
    (!found.reference.is_empty()).then_some(found)
}

/// `shownBy` (#355): for every node, the outermost ancestor (or itself) that the representation collapses, else itself.
fn shown_by_of(
    h: &overview::Hierarchy,
    kinds: &[&str],
    kind: &[u32],
    representation: &OverviewRepresentation,
) -> Vec<u32> {
    use arqlet_model::Representation::{Collapsed, Organic};
    // Depth of a node (the top level is 0).
    let depth = |mut i: usize| {
        let mut d = 0;
        while let Some(p) = h.parent[i] {
            d += 1;
            i = p;
        }
        d
    };
    let lod = representation.level_of_detail.as_ref();
    let collapsed = |i: usize| {
        // The order user, rules, level of detail (as the viewer's): a decision, else the rule of the kind (a
        // `structured` rule does not decide), else the level of detail's depth and kinds.
        let kind_name = kinds[kind[i] as usize];
        match representation
            .decisions
            .get(&h.ids[i])
            .or_else(|| representation.rules.get(kind_name))
        {
            Some(&Collapsed) => return true,
            Some(&Organic) => return false,
            Some(_) | None => {}
        }
        if let Some(l) = lod {
            if l.depth.is_some_and(|d| depth(i) >= d) {
                return true;
            }
            if l.kinds.iter().any(|k| k == kind_name) {
                return true;
            }
        }
        false
    };
    (0..h.ids.len())
        .map(|i| {
            let mut shown = i;
            let mut up = h.parent[i];
            while let Some(p) = up {
                if collapsed(p) {
                    shown = p;
                }
                up = h.parent[p];
            }
            shown as u32
        })
        .collect()
}

/// `ignoredSamples` of a request (#355): how many ids of each list of ignored ids to keep, or none.
fn ignored_samples_of(v: &Value) -> Result<Option<usize>, String> {
    match v.get("ignoredSamples") {
        None | Some(Value::Null) => Ok(None),
        Some(n) => n
            .as_u64()
            .map(|n| Some(n as usize))
            .ok_or_else(|| "Overview ignoredSamples must be a non-negative integer".into()),
    }
}

/// Cuts the lists of ignored ids of `overview` to `samples` ids each, with the totals in `ignored_counts`.
fn compact_ignored(overview: &mut Overview, samples: usize) {
    let mut counts = arqlet_model::OverviewIgnoredCounts::default();
    if let Some(c) = overview.continuation.as_mut() {
        counts.start = c.ignored.len() as u32;
        c.ignored.truncate(samples);
    }
    if let Some(f) = overview.fill.as_mut() {
        counts.fill = f.ignored.len() as u32;
        f.ignored.truncate(samples);
    }
    if let Some(w) = overview.work.as_mut() {
        counts.radii = w.radii_ignored.len() as u32;
        w.radii_ignored.truncate(samples);
    }
    overview.ignored_counts = Some(counts);
}

/// The `edgeData` of a request.
fn edge_data_of(v: &Value) -> Result<bool, String> {
    // Provisional (#532): leaves as boxes turn it on when the request does not say (an explicit false is honoured).
    match v.get("edgeData") {
        None | Some(Value::Null) => Ok(leaf_box_of(v)?.is_some()),
        _ => flag_of(v, "edgeData"),
    }
}

/// A flag of a request (false when left out or null).
fn flag_of(v: &Value, key: &str) -> Result<bool, String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(format!("Overview {key} must be true or false")),
    }
}

/// The `containerStats` of an answer (#236): `overview::container_stats` with the containers as the answer names them.
fn stats_of(h: &overview::Hierarchy) -> OverviewContainerStats {
    let s = overview::container_stats(h);
    OverviewContainerStats {
        weight: s.weight,
        container: s.containers.into_iter().map(container_index).collect(),
        depth: s.depth,
        inner: s.inner.into_iter().map(|w| w as f64).collect(),
        touching: s.touching.into_iter().map(|w| w as f64).collect(),
        share: s.share,
        modularity: s.modularity,
        depth_modularity: s.depth_modularity,
    }
}

/// Provisional (ADR 0019 for the overview): what an engine session keeps of an overview between requests: the graph,
/// the cluster hierarchy with the options it was built with, and the last positions. A host sends the graph once; later
/// requests leave it out, and a `start` without positions (`{"settle": …}` or `{}`) continues from the last layout, if
/// the options the clusters depend on (`communities`, `satellites`, `groups`) are the same. A `start` with `nodes`
/// (places by id) continues from those instead, with their clusters and with a new graph too; later requests with a
/// `start` build on these clusters, one without clusters the graph anew. The
/// answers are the same as those of `dispatch` given the graph and the positions in full.
#[derive(Default)]
pub struct OverviewSession {
    graph: Option<std::sync::Arc<Graph>>,
    /// The options the hierarchy depends on, the graph with its groups, the hierarchy, and whether its clusters are
    /// those of places by id (`start.nodes`) instead of the graph's own.
    hierarchy: Option<(
        Value,
        std::sync::Arc<Grouped>,
        std::sync::Arc<overview::Hierarchy>,
        bool,
    )>,
    /// The clustering work of that hierarchy (#211), charged again when a request with a work budget reuses it, and
    /// whether its clustering was complete (a hierarchy with containers the budget left unsplit is not reused).
    clustering: (u64, bool),
    /// The cluster options and the positions (`x`, `y`, `r`, as answered) of the last layout, and whether it was
    /// answered with the edges' data and with the containers' stats (`edgeData`, `containerStats`).
    last: Option<(Value, Places, EdgeData)>,
    /// The numbers of the last answer to a request with `columns: true`; dropped by the next request.
    columns: Option<crate::columns::OverviewColumns>,
    /// Provisional (ADR 0034): the lenses (name → `groups`) the last request that gave `lenses` registered.
    lenses: Option<Value>,
    /// Provisional (#430): the ids and parents of the clusters a restored session continues from while it has built no
    /// hierarchy yet (`restore`); `places_to_carry` reads them as it reads the hierarchy's. Dropped when a hierarchy is built.
    restored: Option<(overview::Ids, Vec<Option<usize>>)>,
    /// Provisional (#490): the layout version (it counts the accepted overviews of this session), and whether the last one was cut by
    /// a node budget (its places then hold -1 as the radius of the nodes it left out).
    version: u64,
    /// The epoch of that version (0: none yet); see `arqlet_model::OverviewVersion`.
    epoch: u64,
    last_cut: bool,
    /// Provisional (#513, ADR 0034 section 12): what is derived from the revision of the graph this session holds (the hierarchy index and the
    /// results of the layout phase), shared with the other holders of that revision; a graph handed over with its own derived data
    /// (`derived_shared`: a lens view's source) is counted with the source, not with the session.
    derived: std::sync::Arc<derived::RevisionDerived>,
    derived_shared: bool,
    /// What this session's own lookups of the result cache found (the cache is shared, so its own counters are of every holder).
    cache_hits: u64,
    cache_misses: u64,
    /// Provisional (#740, ADR 0050): the last restriction of a subgraph lens, with the derived data of the members.
    subgraph: Option<SubgraphKept>,
    subgraph_hits: u64,
    subgraph_misses: u64,
}

/// A restriction a session keeps (#740): the members of the expression with hash `q` over `source`, which is that graph itself
/// (compared by identity, so a new revision is never served), and what is derived from the members (so that the result cache hits).
struct SubgraphKept {
    source: std::sync::Arc<Graph>,
    q: String,
    members: std::sync::Arc<Graph>,
    derived: std::sync::Arc<derived::RevisionDerived>,
    report: arqlet_model::OverviewSubgraph,
}

impl OverviewSession {
    /// Provisional (#513): drops the kept results (the session's revision moved).
    pub fn drop_results(&mut self) {
        self.derived.clear_results();
    }

    /// Provisional (#513): the derived data this session reads and fills (shared with the other views of its revision, when it was handed one).
    pub fn derived(&self) -> &std::sync::Arc<derived::RevisionDerived> {
        &self.derived
    }

    /// Provisional (#740): what this session's lookups of the kept restriction of a subgraph lens found: (hits, misses).
    pub fn subgraph_cache_stats(&self) -> (u64, u64) {
        (self.subgraph_hits, self.subgraph_misses)
    }

    /// Provisional (#513): what the result cache holds and has served: (entries, hits, misses).
    pub fn result_cache_stats(&self) -> (usize, u64, u64) {
        (
            self.derived.result_stats().0,
            self.cache_hits,
            self.cache_misses,
        )
    }

    /// The heap the overview session holds: its graph, the graph with its groups and the last answer (estimated, see
    /// `crate::memory`).
    pub fn heap_estimate(&self) -> usize {
        self.heap_estimate_beside(None)
    }

    /// `heap_estimate`, leaving out the graph when it is the shared object `shared` (a lens view's weight beside its source's).
    pub fn heap_estimate_beside(&self, shared: Option<&std::sync::Arc<Graph>>) -> usize {
        self.graph
            .as_ref()
            .filter(|g| !shared.is_some_and(|s| std::sync::Arc::ptr_eq(s, g)))
            .map_or(0, |g| crate::memory::graph(g))
            + self.hierarchy.as_ref().map_or(0, |(options, graph, h, _)| {
                crate::memory::value(options)
                    + Self::alone(graph, |g| g.heap_bytes())
                    + Self::alone(h, |h| crate::memory::hierarchy(h))
            })
            + self.lenses.as_ref().map_or(0, crate::memory::value)
            + self.derived_heap()
            + self
                .last
                .as_ref()
                .map_or(0, |(a, b, _)| crate::memory::value(a) + b.heap_bytes())
    }

    /// Provisional (#488): the parts of `heap_estimate_beside`, by name (the sum is its value).
    pub fn heap_parts_beside(
        &self,
        shared: Option<&std::sync::Arc<Graph>>,
    ) -> Vec<(&'static str, usize)> {
        let (key, grouped, hierarchy) =
            self.hierarchy.as_ref().map_or((0, 0, 0), |(o, g, h, _)| {
                (
                    crate::memory::value(o),
                    Self::alone(g, |g| g.heap_bytes()),
                    Self::alone(h, |h| crate::memory::hierarchy(h)),
                )
            });
        let (last, places) = self.last.as_ref().map_or((0, 0), |(a, b, _)| {
            (crate::memory::value(a), b.heap_bytes())
        });
        vec![
            (
                "overviewGraph",
                self.graph
                    .as_ref()
                    .filter(|g| !shared.is_some_and(|s| std::sync::Arc::ptr_eq(s, g)))
                    .map_or(0, |g| crate::memory::graph(g)),
            ),
            ("hierarchyKey", key),
            ("groupedSource", grouped),
            ("hierarchy", hierarchy),
            (
                "sessionLenses",
                self.lenses.as_ref().map_or(0, crate::memory::value),
            ),
            ("lastOptions", last),
            ("places", places),
            ("resultCache", self.derived_results_heap()),
            ("hierarchyIndex", self.derived_index_heap()),
        ]
    }

    /// An object held by this session alone is counted with it; one that the hierarchy index or another view holds too is counted once, by the
    /// holder of the derived data (an estimate: an object the index dropped while a session still holds it is counted by that session).
    fn alone<T>(held: &std::sync::Arc<T>, heap: impl Fn(&T) -> usize) -> usize {
        if std::sync::Arc::strong_count(held) == 1 {
            heap(held)
        } else {
            0
        }
    }

    fn derived_results_heap(&self) -> usize {
        if self.derived_shared {
            0
        } else {
            self.derived.results_bytes()
        }
    }

    fn derived_index_heap(&self) -> usize {
        if self.derived_shared {
            0
        } else {
            self.derived.index_bytes()
        }
    }

    fn derived_heap(&self) -> usize {
        self.derived_results_heap() + self.derived_index_heap()
    }

    /// Whether the session has a graph for an overview.
    pub fn is_open(&self) -> bool {
        self.graph.is_some()
    }

    /// The graph of the session's overview, if it has one.
    pub fn graph(&self) -> Option<&Graph> {
        self.graph.as_deref()
    }

    /// Provisional (#430): the shared graph object of the session, if it has one.
    pub fn graph_arc(&self) -> Option<&std::sync::Arc<Graph>> {
        self.graph.as_ref()
    }

    /// The columns of the last request with `columns: true` (provisional, ADR 0019 step 4), valid until the next request.
    pub fn columns(&self) -> Option<&crate::columns::OverviewColumns> {
        self.columns.as_ref()
    }

    /// Answers one `overview` request (`{ok, overview}`, or `{ok: false, error}`); a refused request changes nothing.
    /// With `"columns": true` the numeric arrays stay in the session (`columns()`) and the answer's `overview` lists them.
    pub fn run(&mut self, v: &Value, threads: usize) -> Value {
        self.run_with(v, None, threads)
    }

    /// `run` for a request whose `graph` was read into its type apart from the rest of the request (`graph`; `v` holds
    /// everything else, #263): the answer is that of `run` on the request with the graph in it, without a JSON value of the
    /// graph.
    pub fn run_with(&mut self, v: &Value, graph: Option<Graph>, threads: usize) -> Value {
        self.run_arc(v, graph.map(std::sync::Arc::new), threads)
    }

    /// Provisional (#430): `run_with` for a graph that is a shared object (a lens view's source graph: no copy). The graph is
    /// checked as a request's is (size, validity). The answer is the one `run_with` gives for the same graph.
    pub fn run_arc(
        &mut self,
        v: &Value,
        graph: Option<std::sync::Arc<Graph>>,
        threads: usize,
    ) -> Value {
        self.run_arc_lens(v, graph, threads, None)
    }

    /// Provisional (#488): `run_arc` for a lens view: the view's lens (`name`, definition) is given by reference, so the request
    /// does not hold a copy of the definition (its groups are most of the request's weight).
    pub fn run_arc_lens(
        &mut self,
        v: &Value,
        graph: Option<std::sync::Arc<Graph>>,
        threads: usize,
        own: Option<(&str, Value)>,
    ) -> Value {
        self.run_arc_derived(v, graph.map(|g| (g, None)), threads, own)
    }

    /// Provisional (#513): `run_arc_lens` where the graph comes with the derived data of its revision (a source's), which the session then shares.
    pub fn run_arc_derived(
        &mut self,
        v: &Value,
        graph: Option<(
            std::sync::Arc<Graph>,
            Option<std::sync::Arc<derived::RevisionDerived>>,
        )>,
        threads: usize,
        own: Option<(&str, Value)>,
    ) -> Value {
        if let Err(e) = refuse_string_groups(v) {
            return json!({"ok": false, "error": e});
        }
        self.columns = None;
        let columnar = v["columns"].as_bool() == Some(true);
        match self.overview(v, graph, threads, own) {
            Ok((overview, same)) if columnar => {
                let columns =
                    crate::columns::OverviewColumns::of(overview, same && positions_only(v));
                let answer = json!({"ok": true, "overview": columns.describe()});
                self.columns = Some(columns);
                answer
            }
            // `positionsOnly`: on the clusters of the last overview, only what moves (`OverviewPositions`); the host keeps
            // the rest from its last answer.
            Ok((overview, true)) if positions_only(v) => {
                json!({"ok": true, "overview": OverviewPositions::of(overview)})
            }
            Ok((overview, _)) => {
                let t = arqlet_model::clock::now();
                let answer = json!({"ok": true, "overview": overview});
                arqlet_model::clock::mark("answerValue", t);
                answer
            }
            Err(e) if e.starts_with(STALE_REFINEMENT) => {
                json!({"ok": false, "stale": true, "error": e})
            }
            Err(e) => json!({"ok": false, "error": e}),
        }
    }

    /// Provisional (#430): lets go of the lenses the last request registered (a lens view hands its lens with every request).
    pub fn forget_lenses(&mut self) {
        self.lenses = None;
    }

    /// Provisional (#430): what a session needs to continue from its last overview without the hierarchy: the options the clusters
    /// depend on (`key`), the places (`last`: `x`, `y`, `r`), the flags of the answer's extras, and the clusters' ids and parents
    /// (indices). `None` before the first overview.
    pub fn export_state(&self) -> Option<Value> {
        let (key, last, flags) = self.last.as_ref()?;
        let (ids, parents): (&overview::Ids, &Vec<Option<usize>>) =
            match (&self.hierarchy, &self.restored) {
                (Some((_, _, h, _)), _) => (&h.ids, &h.parent),
                (None, Some((ids, parents))) => (ids, parents),
                (None, None) => return None,
            };
        let mut state = json!({"key": key, "last": last.json(),
            "flags": [flags.0, flags.1, flags.2, flags.3], "ids": ids.to_vec(), "parents": parents});
        if let Some((w, h)) = flags.4 {
            state["leafBox"] = json!([w, h]);
        }
        Some(state)
    }

    /// Provisional (#430): the session of `export_state` again on `graph` (the graph the state was made on; the caller checks it).
    /// The hierarchy is built by the next request; places and clusters of the state serve a request that continues from them.
    pub fn restore(
        &mut self,
        graph: std::sync::Arc<Graph>,
        derived: Option<std::sync::Arc<derived::RevisionDerived>>,
        state: &Value,
    ) -> Result<(), String> {
        let bad = || "The overview state of the snapshot is not valid".to_string();
        let graph = checked_arc(graph)?;
        let flags = state["flags"].as_array().ok_or_else(bad)?;
        let flag = |i: usize| flags.get(i).and_then(Value::as_bool).ok_or_else(bad);
        let leaf_box = match state.get("leafBox") {
            None | Some(Value::Null) => None,
            Some(b) => Some((
                b[0].as_f64().ok_or_else(bad)?,
                b[1].as_f64().ok_or_else(bad)?,
            )),
        };
        let flags = (flag(0)?, flag(1)?, flag(2)?, flag(3)?, leaf_box);
        let ids: Vec<String> = serde_json::from_value(state["ids"].clone()).map_err(|_| bad())?;
        let parents: Vec<Option<usize>> =
            serde_json::from_value(state["parents"].clone()).map_err(|_| bad())?;
        let given = &state["last"];
        // A snapshot comes from a host: every parent must name another cluster and every place must be a number, or
        // a later request that carries the places would index past the clusters.
        let column = |k: &str| -> Option<Vec<f64>> {
            let a = given[k].as_array().filter(|a| a.len() == ids.len())?;
            a.iter().map(Value::as_f64).collect()
        };
        let (x, y, r) = (column("x"), column("y"), column("r"));
        let parents_valid = parents
            .iter()
            .enumerate()
            .all(|(i, p)| p.is_none_or(|p| p < ids.len() && p != i));
        let (Some(x), Some(y), Some(r)) = (x, y, r) else {
            return Err(bad());
        };
        if parents.len() != ids.len() || !parents_valid {
            return Err(bad());
        }
        let last = Places { x, y, r };
        self.graph = Some(graph);
        self.hierarchy = None;
        self.clustering = (0, false);
        self.columns = None;
        // The derived data is of the graph given: the revision's own when it comes with one (a lens view), else a new one.
        self.derived_shared = derived.is_some();
        // A revision's own data is not emptied by a view that restores onto it: other views and a snapshot's pictures are served from it.
        self.derived = derived.unwrap_or_default();
        self.last = Some((compact_key(state["key"].clone()), last, flags));
        self.restored = Some((ids.into(), parents));
        // Another life of the session: versions handed out before are stale. Its last overview is not known to be cut.
        self.epoch = 0;
        self.version = 0;
        self.last_cut = false;
        Ok(())
    }

    /// Provisional (#356): the places by id of the last overview with each node's parent, as `start: {carry: true}` continues from them
    /// (the `start.nodes` of a request); an error before the first overview.
    pub(crate) fn carry_nodes(&self) -> Result<Value, String> {
        self.places_to_carry(&json!({"start": {"carry": true}}), false)?
            .ok_or_else(|| "No overview to continue from".into())
    }

    /// The places by id of the last overview, with each node's parent, for a request whose `start` gives no positions and
    /// asks to `carry` (#239), or comes with a new graph (#241: a session given another graph with `start: {}` continues
    /// from its own last places by id, as the graph may differ from the one those places belong to); `None` for any other
    /// request.
    fn places_to_carry(&self, v: &Value, has_graph: bool) -> Result<Option<Value>, String> {
        let Some(start) = v.get("start").filter(|s| s.is_object()) else {
            return Ok(None);
        };
        let wanted = carry_of(start)? || has_graph;
        if !wanted || start.get("x").is_some() || start.get("nodes").is_some() {
            return Ok(None);
        }
        let clusters = match (&self.hierarchy, &self.restored) {
            (Some((_, _, h, _)), _) => Some((&h.ids, &h.parent)),
            (None, Some((ids, parent))) => Some((ids, parent)),
            (None, None) => None,
        };
        let (Some((ids, parent)), Some((_, last, _))) = (clusters, &self.last) else {
            return Err("No overview to continue from: lay out without start first.".into());
        };
        // Places of another length than the hierarchy (never made by a session, but a snapshot's kept picture may be crafted): nothing to carry.
        if last.r.len() != ids.len() || last.x.len() != ids.len() || last.y.len() != ids.len() {
            return Err("No overview to continue from: lay out without start first.".into());
        }
        // A node a node budget left out (radius -1) has no place to carry.
        let nodes: serde_json::Map<String, Value> = ids
            .iter()
            .enumerate()
            .filter(|&(i, _)| last.r[i] >= 0.)
            .map(|(i, id)| {
                let mut place = json!({"x": last.x[i], "y": last.y[i], "r": last.r[i]});
                if let Some(p) = parent[i] {
                    place["parent"] = json!(ids[p]);
                }
                (id.clone(), place)
            })
            .collect();
        Ok(Some(Value::Object(nodes)))
    }

    /// The overview, and whether it was laid out on the clusters of the session's last overview, with the same
    /// `edgeData` (so that a positions-only answer is enough).
    fn overview(
        &mut self,
        v: &Value,
        graph: Option<(
            std::sync::Arc<Graph>,
            Option<std::sync::Arc<derived::RevisionDerived>>,
        )>,
        threads: usize,
        own: Option<(&str, Value)>,
    ) -> Result<(Overview, bool), String> {
        if v.get("busRelation").is_some_and(|b| !b.is_null()) {
            // The graph of the request is drawn as buses: the session continues from that drawing as from any other graph.
            if graph.is_some() || v.get("graph").is_none() {
                return Err("Overview busRelation needs the graph in the request itself (not a shared or kept one)".into());
            }
            let g = graph_of(v)?;
            if let Some((derived, rest)) = bus_top_level(v, &g)? {
                return self.overview(
                    &rest,
                    Some((std::sync::Arc::new(derived), None)),
                    threads,
                    own,
                );
            }
        }
        let options = options_of(v)?;
        // Provisional (#490): a refinement of a picture the session has since left is refused, not applied.
        let refines: Option<arqlet_model::OverviewVersion> = match v.get("refines") {
            None | Some(Value::Null) => None,
            Some(r) => Some(
                serde_json::from_value(r.clone())
                    .map_err(|_| "Overview refines must be a layout version {epoch, n}")?,
            ),
        };
        if let Some(r) = refines.filter(|r| r.epoch != self.epoch || r.n != self.version) {
            return Err(format!(
                "{STALE_REFINEMENT}: the request refines layout version {}.{}, the session is at {}.{}",
                r.epoch, r.n, self.epoch, self.version
            ));
        }
        let versioned = refines.is_some() || v.get("nodeBudget").is_some_and(|b| !b.is_null());
        let has_graph = graph.is_some() || v.get("graph").is_some();
        let t_graph = arqlet_model::clock::now();
        let (new_graph, handed) = match graph {
            Some((graph, derived)) => (Some(checked_arc(graph)?), derived),
            None if has_graph => (Some(std::sync::Arc::new(graph_of(v)?)), None),
            None => (None, None),
        };
        arqlet_model::clock::mark("graphCheck", t_graph);
        // What is derived from a graph (the hierarchy index and the results) belongs to that graph (#513): another graph, another revision, other
        // derived data; the session takes it over when the request is accepted.
        let derived_shared = handed.is_some();
        let derived = match (&new_graph, handed) {
            (Some(_), Some(handed)) => handed,
            (Some(_), None) => std::sync::Arc::new(derived::RevisionDerived::default()),
            (None, _) => self.derived.clone(),
        };
        let graph = match (&new_graph, &self.graph) {
            (Some(g), _) | (None, Some(g)) => g,
            (None, None) => {
                return Err(
                    "The session has no overview yet: send the first overview with its graph."
                        .into(),
                )
            }
        };
        // A lens (ADR 0034) is its groups: the rest of the request, and the session's hierarchy key, see them as `groups`.
        let lensed;
        let (v, new_lenses) = match resolve_lens(v, self.lenses.as_ref(), own)? {
            (Some(resolved), registered) => {
                lensed = resolved;
                (&lensed, registered)
            }
            (None, registered) => (v, registered),
        };
        // Also the groups a lens gives: checked before the session's hierarchy key is computed from them.
        refuse_string_groups(v)?;
        // Provisional (ADR 0050): a lens with a subgraph lays out its members only. They are computed from the graph the session
        // holds, which stays as it is; the hierarchy key names the expression, and nothing derived from the whole graph is used.
        let mut kept_now: Option<SubgraphKept> = None;
        let (restricted, subgraph_report, members_derived) =
            match v.get("subgraph").filter(|s| !s.is_null()) {
                Some(subgraph) => {
                    let q = crate::subgraph::hash(subgraph)?;
                    match self
                        .subgraph
                        .as_ref()
                        .filter(|k| k.q == q && std::sync::Arc::ptr_eq(&k.source, graph))
                    {
                        Some(k) => {
                            self.subgraph_hits += 1;
                            (
                                Some(k.members.clone()),
                                Some(k.report.clone()),
                                Some(k.derived.clone()),
                            )
                        }
                        None => {
                            self.subgraph_misses += 1;
                            let (members, report) = crate::subgraph::restrict(graph, subgraph)?;
                            let kept = SubgraphKept {
                                source: graph.clone(),
                                q,
                                members: std::sync::Arc::new(members),
                                derived: std::sync::Arc::new(derived::RevisionDerived::default()),
                                report,
                            };
                            let out = (
                                Some(kept.members.clone()),
                                Some(kept.report.clone()),
                                Some(kept.derived.clone()),
                            );
                            kept_now = Some(kept);
                            out
                        }
                    }
                }
                None => (None, None, None),
            };
        let (layout_graph, layout_derived) = match (&restricted, &members_derived) {
            (Some(g), Some(d)) => (g, d),
            _ => (graph, &derived),
        };
        // A focus continues from the last overview by id, as `start: {carry: true}` (ADR 0034).
        let focused;
        let v = if focus_of(v)?.is_some() && v.get("start").is_none() {
            let mut request = without_graph(v);
            request["start"] = json!({"carry": true});
            focused = request;
            &focused
        } else {
            v
        };
        // `start: {carry: true}` without positions (#239): continue by id from the last overview, with each node's
        // parent, as a host sends `start.nodes` from that answer; also after the groups or the graph changed.
        let carried;
        let v = match self.places_to_carry(v, has_graph)? {
            Some(nodes) => {
                let mut request = without_graph(v);
                request["start"]["nodes"] = nodes;
                carried = request;
                &carried
            }
            None => v,
        };
        // The hierarchy the session has, while the graph and the options it depends on stay the same; places by id bring
        // their own clusters, and a request without `start` does not build on those of earlier places.
        let key = hierarchy_key(v, &options);
        let by_id = v["start"].get("nodes").is_some();
        let continues = v.get("start").is_some();
        let work = work_of(v)?;
        let mut budget = budget_of(work);
        // A hierarchy is reused only if its clustering was complete and fits this budget: then `dispatch` would build the
        // same one with the same work, which is charged.
        let (clustered, complete) = self.clustering;
        let reuse = new_graph.is_none()
            && !by_id
            && complete
            && clustered <= budget.limit
            && self
                .hierarchy
                .as_ref()
                .is_some_and(|(k, _, _, from_places)| *k == key && (continues || !from_places));
        let built = if reuse {
            budget.accept("clustering", clustered);
            None
        } else {
            let t = arqlet_model::clock::now();
            let built = hierarchy_of(layout_graph, layout_derived, &key, v, &options, &mut budget)?;
            arqlet_model::clock::mark("hierarchy", t);
            Some(built)
        };
        let clustering = (budget.clustering, !budget.exhausted);
        let (grouped, h, from_places) = match (&built, &self.hierarchy) {
            (Some((g, h, from_places)), _) => (g, h, from_places.as_ref()),
            (None, Some((_, g, h, _))) => (g, h, None),
            (None, None) => return Err("The overview session lost its hierarchy".into()),
        };
        // A start without positions continues from the last layout of the same clusters. The layout reads no groups (the
        // hierarchy has them), so the request it gets leaves them out: no further copy of the lens's groups (#488).
        let mut request = without_graph(v);
        if let Some(options) = request.get_mut("options").and_then(Value::as_object_mut) {
            options.remove("groups");
        }
        if let Some(start) = request.get_mut("start").and_then(Value::as_object_mut) {
            if !start.contains_key("x") && !start.contains_key("nodes") {
                if self.last_cut {
                    return Err(
                        "The last overview was cut by a node budget: continue it with start.carry."
                            .into(),
                    );
                }
                let last =
                    match (&new_graph, &self.last) {
                        (None, Some((clusters, last, _))) if *clusters == key => last,
                        (None, Some(_)) => return Err(
                            "The clusters changed since the last overview; lay out without start."
                                .into(),
                        ),
                        _ => {
                            return Err(
                                "No overview to continue from: lay out without start first.".into(),
                            )
                        }
                    };
                for key in ["x", "y", "r"] {
                    start.insert(key.into(), last.column(key));
                }
            }
        }
        // Provisional (#513): the layout of an identical request on the same graph is a pure function of what it reads, so a
        // result kept under that key is the one recomputing gives. A request with a work budget is not cached (its budget is
        // spent on the way).
        let t_key = arqlet_model::clock::now();
        let cache_key = work.is_none().then(|| {
            let mut hash = cache::Hasher::new();
            hash.object_without(&request, &["refines", "threads"]);
            hash.value(&v["options"]["groups"]);
            hash.value(&key);
            hash.u64(h.ids.len() as u64);
            hash.u64(h.real as u64);
            hash.u64(from_places.is_some() as u64);
            // The clusters themselves, not only their number: a hierarchy built from places and then reused must never share a
            // key with one that has other cluster ids (labels follow from the ids and the graph).
            for id in h.ids.iter() {
                hash.text(id);
            }
            for p in &h.parent {
                hash.u64(p.map_or(u64::MAX, |p| p as u64));
            }
            hash.u64(h.edges.len() as u64);
            for &(a, b) in &h.edges {
                hash.u64(a as u64);
                hash.u64(b as u64);
            }
            hash.finish()
        });
        arqlet_model::clock::mark("cacheKey", t_key);
        let t_get = arqlet_model::clock::now();
        // A kept picture comes from a snapshot that may be crafted (#513): its places must cover every node of this hierarchy (a cut answer's
        // places do, an uncut answer has one node per hierarchy node), else it is a miss and the layout is computed.
        let served = cache_key
            .and_then(|k| layout_derived.result(k))
            .filter(|(o, p)| {
                p.as_ref()
                    .as_ref()
                    .map_or(o.ids.len(), |p| p.r.len().min(p.x.len()).min(p.y.len()))
                    == h.ids.len()
            });
        if cache_key.is_some() {
            if served.is_some() {
                self.cache_hits += 1;
            } else {
                self.cache_misses += 1;
            }
        }
        arqlet_model::clock::mark("cacheGet", t_get);
        let (mut overview, full) = match served {
            // The copy is made here, outside the lock of the derived data's results.
            Some((o, p)) => (
                std::sync::Arc::try_unwrap(o).unwrap_or_else(|a| (*a).clone()),
                std::sync::Arc::try_unwrap(p).unwrap_or_else(|a| (*a).clone()),
            ),
            None => {
                let t = arqlet_model::clock::now();
                let laid = lay_out(
                    layout_graph,
                    grouped,
                    h,
                    from_places,
                    &request,
                    &options,
                    threads,
                    work.map(|w| (w, budget)),
                )?;
                arqlet_model::clock::mark("layOut", t);
                if let Some(k) = cache_key {
                    let t = arqlet_model::clock::now();
                    let bytes = cache::overview_bytes(&laid.0)
                        + laid.1.as_ref().map_or(0, Places::heap_bytes);
                    if cache::Cache::<Option<Places>>::admits(bytes) {
                        layout_derived.put_result(k, laid.0.clone(), laid.1.clone(), bytes);
                    }
                    arqlet_model::clock::mark("cacheStore", t);
                }
                laid
            }
        };
        let cut_now = full.is_some();
        // The same clusters as the last overview of this session: its ids, labels, parents, kinds, edges and links hold,
        // and so do the edges' data and the containers' stats (#236, of the hierarchy alone), which the host has when that
        // answer was asked with the same flags.
        let edge_data = (
            edge_data_of(v)?,
            flag_of(v, "containerStats")?,
            flag_of(v, "edgeIds")?,
            flag_of(v, "shownBy")?,
            leaf_box_of(v)?,
        );
        let same_clusters = new_graph.is_none()
            && !cut_now
            && !self.last_cut
            && self
                .last
                .as_ref()
                .is_some_and(|(clusters, _, data)| *clusters == key && *data == edge_data)
            && self
                .hierarchy
                .as_ref()
                .is_some_and(|(_, _, last, _)| last.ids == h.ids && last.parent == h.parent);
        // Accepted: keep what the next request builds on.
        let last = (
            key.clone(),
            full.unwrap_or_else(|| Places {
                x: overview.x.clone(),
                y: overview.y.clone(),
                r: overview.r.clone(),
            }),
            edge_data,
        );
        if let Some((g, h, from_places)) = built {
            self.hierarchy = Some((key, g, h, from_places.is_some()));
            self.clustering = clustering;
            self.restored = None;
        }
        let new_graph_given = new_graph.is_some();
        // The kept restriction is of the graph the session holds after this request.
        if kept_now.is_some() {
            self.subgraph = kept_now;
        }
        if let Some(k) = &self.subgraph {
            if new_graph
                .as_ref()
                .is_some_and(|g| !std::sync::Arc::ptr_eq(&k.source, g))
            {
                self.subgraph = None;
            }
        }
        if let Some(g) = new_graph {
            self.graph = Some(g);
            self.derived = derived;
            self.derived_shared = derived_shared;
        }
        if new_lenses.is_some() {
            self.lenses = new_lenses;
        }
        self.last = Some(last);
        self.last_cut = cut_now;
        // A new session, or one given another graph, starts a new epoch: versions of an earlier life are stale.
        if self.epoch == 0 || new_graph_given {
            self.epoch = next_epoch();
            self.version = 0;
        }
        self.version += 1;
        if versioned {
            overview.version = Some(arqlet_model::OverviewVersion {
                epoch: self.epoch,
                n: self.version,
            });
        }
        hint_large(v, &mut overview);
        overview.subgraph = subgraph_report;
        Ok((overview, same_clusters))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A session keeps the groups beside the graph it holds and names the graph's nodes by index (#376): no copy of the nodes.
    #[test]
    fn a_session_with_groups_keeps_no_copy_of_the_graphs_nodes() {
        let nodes: Vec<Value> = (0..30)
            .map(|i| json!({"id": format!("n{i}"), "kind": "fn", "label": format!("n{i}"), "parentId": null}))
            .collect();
        let edges: Vec<Value> = (0..30)
            .map(|i| json!({"id": format!("e{i}"), "kind": "call", "source": format!("n{i}"), "target": format!("n{}", (i * 7 + 1) % 30)}))
            .collect();
        let groups: serde_json::Map<String, Value> = (0..30)
            .map(|i| (format!("n{i}"), json!([format!("g{}", i % 3)])))
            .collect();
        let mut session = OverviewSession::default();
        let answer = session.run(
            &json!({"graph": {"nodes": nodes, "edges": edges}, "options": {"communities": 0, "groups": groups}}),
            1,
        );
        assert_eq!(answer["ok"], json!(true), "{answer}");
        let (_, grouped, h, _) = session.hierarchy.as_ref().unwrap();
        match &**grouped {
            Grouped::Shared { tail, resolved, .. } => {
                assert_eq!((tail.len(), resolved.len()), (3, 30));
            }
            Grouped::Owned(_) => panic!("the hierarchy copied the graph"),
        }
        // Its ids: the graph's by index, the three groups its own.
        assert_eq!(h.ids.len(), 33);
        assert!(h.ids.heap_bytes() < 33 * 24, "{}", h.ids.heap_bytes());
        assert_eq!(h.ids[5], "n5");
    }

    /// A request whose `groups` is a string (a digest, `g:<len>:<hash>`, or any other text) is refused, and the session keeps
    /// what it had: the hierarchy key is not computed from it, so no hierarchy is reused by digest (#442 review).
    #[test]
    fn an_overview_request_with_string_groups_is_refused_and_changes_nothing() {
        let nodes: Vec<Value> = (0..12)
            .map(|i| json!({"id": format!("n{i}"), "kind": "fn", "label": format!("n{i}"), "parentId": null}))
            .collect();
        let edges: Vec<Value> = (0..12)
            .map(|i| json!({"id": format!("e{i}"), "kind": "call", "source": format!("n{i}"), "target": format!("n{}", (i + 1) % 12)}))
            .collect();
        let groups: serde_json::Map<String, Value> = (0..12)
            .map(|i| (format!("n{i}"), json!([format!("g{}", i % 2)])))
            .collect();
        let graph = json!({"nodes": nodes, "edges": edges});
        let mut session = OverviewSession::default();
        let first = session.run(
            &json!({"graph": graph, "options": {"communities": 0, "groups": groups}}),
            1,
        );
        assert_eq!(first["ok"], json!(true), "{first}");
        let before = session.export_state();
        let digest = groups_digest(&json!(groups));
        for given in [digest, json!("g:3:0000000000000000"), json!("text")] {
            let answer = session.run(
                &json!({"options": {"communities": 0, "groups": given}, "start": {"carry": true}}),
                1,
            );
            assert_eq!(answer["ok"], json!(false), "{answer}");
            assert!(
                answer["error"]
                    .as_str()
                    .unwrap()
                    .contains("groups must be an object"),
                "{answer}"
            );
            assert_eq!(session.export_state(), before);
        }
        // The same refusal for the stateless operation.
        let stateless = overview_response(
            &json!({"graph": {"nodes": [], "edges": []}, "options": {"groups": "g:0:0"}}),
            1,
        );
        assert_eq!(stateless["ok"], json!(false), "{stateless}");
        assert!(
            stateless["error"]
                .as_str()
                .unwrap()
                .contains("groups must be an object"),
            "{stateless}"
        );
    }
}
