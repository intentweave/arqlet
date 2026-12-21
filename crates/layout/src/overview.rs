//! Provisional: the cluster overview (ADR 0018). A light layout of a whole graph as points, for graphs far larger than the
//! box pipeline handles: every node is a disc, the containment hierarchy is the cluster hierarchy, and each container's
//! children are arranged by a force simulation inside the container's disc, level by level from the leaves up. No boxes,
//! ports, routes, labels or repair.
//!
//! The work splits into independent jobs, so a host may run them in parallel: [`hierarchy`] reads the graph once, [`levels`]
//! groups the containers by height (every container of one level depends only on lower levels), [`arrange`] lays out one
//! container's children in its own frame, and [`assemble`] places every frame. [`overview`] runs them in order.
//!
//! Deterministic: every pass runs in index order and nothing depends on scheduling, so the result is the same for any
//! order in which the jobs of one level run.
use crate::organic::QuadTree;
use arqlet_model::math::PortableMath;
use arqlet_model::StableSort;
use arqlet_model::{Edge, Graph};
use std::collections::{BTreeMap, BTreeSet};

mod continuation;
pub mod cut;
mod leiden;
pub mod naming;
pub use arqlet_model::CommunityAlgorithm;
pub use continuation::{carry, clusters_by_id, clusters_by_id_within, continue_by_id};

/// Provisional (#237, ADR 0018 addendum of 2026-11-28): how communities are found: the algorithm (Louvain, the default,
/// or Leiden) and the resolution γ of modularity (1, the default: larger values give smaller communities).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Detection {
    pub algorithm: CommunityAlgorithm,
    pub resolution: f64,
    /// Provisional (#469): the most links (pairs of members, as an opened cluster would draw them) a cluster may hold. A
    /// cluster with more is divided again into nested communities, recursively, until each holds at most this many or no
    /// division helps. `None` (the default): clusters are not divided again.
    pub max_links: Option<usize>,
}

impl Default for Detection {
    fn default() -> Self {
        Self {
            algorithm: CommunityAlgorithm::Louvain,
            resolution: 1.,
            max_links: None,
        }
    }
}

/// Provisional (#237): the communities of `k` nodes with weighted links, level by level, as `detection` finds them
/// (`result[l][c]`: the community at level l + 1 of community c at level l; numbered by their first node). The
/// clustering of `with_communities` runs this per container; public for measurements. `None` when the meter stops it.
pub fn community_levels(
    k: usize,
    links: &[(usize, usize, f64)],
    detection: &Detection,
    meter: &mut dyn Meter,
) -> Option<Vec<Vec<usize>>> {
    match detection.algorithm {
        CommunityAlgorithm::Louvain => louvain(k, links, detection.resolution, meter),
        CommunityAlgorithm::Leiden => leiden::leiden(k, links, detection.resolution, meter),
    }
}

/// Provisional (#211, ADR 0018 addendum): counts deterministic units of work at the safe points of the overview's
/// iterative phases (a Louvain sweep, a force tick, a separation round). `false` means the work must stop there; the
/// piece is then discarded whole. Counted in `u64`, so that WASM (32-bit `usize`) counts the same.
pub trait Meter {
    fn spend(&mut self, units: u64) -> bool;
}

/// A meter that never stops (the overview without a budget).
pub struct Unlimited;

impl Meter for Unlimited {
    fn spend(&mut self, _: u64) -> bool {
        true
    }
}

/// A meter that stops once more than `limit` units are spent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Limit {
    pub limit: u64,
    pub used: u64,
}

impl Limit {
    pub fn new(limit: u64) -> Self {
        Self { limit, used: 0 }
    }
}

impl Meter for Limit {
    fn spend(&mut self, units: u64) -> bool {
        self.used = self.used.saturating_add(units);
        self.used <= self.limit
    }
}

/// Provisional (#211): the work budget of one overview, spent in a fixed order (clustering container by container, then
/// the arrangement level by level, in index order within a level). The first piece that does not fit into what is left
/// ends the budgeted work (`exhausted`); `used` counts the work of the pieces that fit, and never exceeds `limit`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Budget {
    pub limit: u64,
    pub used: u64,
    /// The share of `used` that went into clustering.
    pub clustering: u64,
    pub exhausted: bool,
    /// Containers whose communities were not computed because the budget was used up.
    pub unclustered: Vec<Container>,
    /// The piece that did not fit: its phase (`clustering` or `arrangement`) and container.
    pub stopped: Option<(&'static str, Container)>,
}

impl Budget {
    pub fn new(limit: u64) -> Self {
        Self {
            limit,
            used: 0,
            clustering: 0,
            exhausted: false,
            unclustered: Vec::new(),
            stopped: None,
        }
    }

    /// A budget nothing exceeds: counts the work, never stops it.
    pub fn unlimited() -> Self {
        Self::new(u64::MAX)
    }

    /// What is left (0 once exhausted).
    pub fn remaining(&self) -> u64 {
        if self.exhausted {
            0
        } else {
            self.limit.saturating_sub(self.used)
        }
    }

    /// Runs one piece of `phase` in `container` with what is left: its result when it fit (its work is counted), else
    /// `None`, and the budget is exhausted. Nothing runs once it is.
    pub fn piece<R>(
        &mut self,
        phase: &'static str,
        container: Container,
        f: impl FnOnce(&mut dyn Meter) -> Option<R>,
    ) -> Option<R> {
        if self.exhausted {
            return None;
        }
        let mut meter = Limit::new(self.remaining());
        match f(&mut meter) {
            Some(r) => {
                self.accept(phase, meter.used);
                Some(r)
            }
            None => {
                self.stop(phase, container);
                None
            }
        }
    }

    /// Counts the work of a piece that fit.
    pub fn accept(&mut self, phase: &'static str, units: u64) {
        self.used = self.used.saturating_add(units);
        if phase == "clustering" {
            self.clustering = self.clustering.saturating_add(units);
        }
    }

    /// The piece of `phase` in `container` did not fit: the budgeted work ends here.
    pub fn stop(&mut self, phase: &'static str, container: Container) {
        if !self.exhausted {
            self.exhausted = true;
            self.stopped = Some((phase, container));
        }
    }
}

/// The units per child of a Barnes–Hut tick (the tree's depth and the gravity): the bit length of `k` plus 2, that is
/// `⌊log₂ k⌋ + 3` for `k ≥ 1`.
fn tree_units(k: usize) -> u64 {
    2 + u64::from(64 - (k as u64).leading_zeros())
}

/// Provisional options of the overview.
#[derive(Clone, Debug, PartialEq)]
pub struct OverviewOptions {
    /// The radius of a leaf's disc.
    pub node_radius: f64,
    /// The free space kept between two discs of one container.
    pub gap: f64,
    /// The free space between a container's border and its children.
    pub padding: f64,
    /// The ticks of each container's force simulation.
    pub ticks: usize,
    /// The many-body repulsion per unit of a disc's area (d3's charge, scaled by area), and the pull towards the
    /// container's centre (d3's `forceX`/`forceY` strength). Weak repulsion and strong gravity pack the discs tightly;
    /// the collision keeps them apart.
    pub charge: f64,
    pub gravity: f64,
    /// Containers with more children than this are split into communities (`with_communities`); 0 never.
    pub communities: usize,
    /// Provisional (#237): how the communities are found (Louvain at resolution 1 by default).
    pub detection: Detection,
    /// Satellites are gathered with their hub (`with_satellites`) when at least this share of their edges goes to it;
    /// 0 (the default) never.
    pub satellites: f64,
    /// A container with a single child takes that child's disc, without padding of its own, so that a chain of single
    /// children (a package holding one module holding one file) is one disc a viewer draws once. Off by default.
    pub chains: bool,
    /// Provisional (`busRows`): per bus node (shape `busLine`) its members, by node index. In every container, the
    /// members of such a bus that it holds are set in one row after the forces (across x or y, whichever they spread more
    /// along, in the order they lay), so its line runs through them; the bus's own disc goes beside the row. Empty: off.
    pub rows: BTreeMap<usize, Vec<usize>>,
}

impl Default for OverviewOptions {
    fn default() -> Self {
        Self {
            node_radius: 4.,
            gap: 2.,
            padding: 6.,
            ticks: 300,
            charge: 0.05,
            gravity: 0.1,
            communities: 120,
            detection: Detection::default(),
            satellites: 0.,
            chains: false,
            rows: BTreeMap::new(),
        }
    }
}

/// What a host gives the overview besides the graph (ADR 0018, addendum): radii it sets for some nodes (a structured
/// cluster needs the room of its layered layout), and the positions of a previous overview of the same graph to start
/// from, so that a change moves the drawing as little as the forces allow.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OverviewHints {
    /// Radii by node index, in place of the leaf radius or the container's arrangement.
    pub radius: BTreeMap<usize, f64>,
    /// A previous overview to start from: absolute centres and radii by node index (for a changed graph, as
    /// `clusters_by_id` and `continue_by_id` read them).
    pub start: Option<Previous>,
}

/// The places of a previous overview (its `x`, `y` and `radius`), by node index. A container none of whose children
/// changed its radius keeps its arrangement exactly; in any other, the children keep their places and only make room
/// (`make_room`): no forces run and the container is not centred again.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Previous {
    pub centre: Vec<(f64, f64)>,
    pub radius: Vec<f64>,
    /// In a container whose children changed radius, settle instead of only making room: a short, cool force
    /// simulation from the previous places (`SETTLE_ALPHA`) closes the gaps a shrinking child leaves, and the container
    /// is centred again. Meant for a host that animates the change; without it, moving only what must move is calmer.
    pub settle: bool,
    /// Provisional (#907): settle bounded by the change. In a container that changed, the children that kept their
    /// radius and have a place stay exactly where they are; only the new children and those that changed radius move
    /// (a short, cool force simulation, `SETTLE_ALPHA`, then a separation that moves only them), and the container is
    /// centred again (not the top level). A container that did not change costs nothing, so the work follows the
    /// changed containers and their ancestors. Takes the place of `settle` where set.
    pub bounded: bool,
    /// Provisional: nodes the user moved, by index, to their new absolute centres. Each one's container settles from its
    /// previous places with the moved node held where it was put (the first one of a container; the others are only
    /// put), and is not centred again, so that nothing else jumps.
    pub moved: BTreeMap<usize, (f64, f64)>,
    /// Provisional (ADR 0034): nodes that keep their earlier absolute places across a switch of partition, the most
    /// important first (a focus, then its neighbours). In a container with carried children, each child that is or holds
    /// an anchor is held where it started while the others settle around it, and the first of them keeps its absolute
    /// place (`anchored`). Empty: as without anchors.
    pub anchors: Vec<usize>,
    /// Provisional: nodes without a place in their container, by index (new, or moved there from elsewhere): placed
    /// among the others, which make room (or settle). A node with `centre` and `radius` keeps its inner arrangement all
    /// the same. A container whose children are all here is arranged as without a start.
    pub anew: BTreeSet<usize>,
    /// Provisional: containers that changed although no radius of a child tells it (a child left, or children no longer
    /// fit together): they make room, or settle, like those with a changed radius.
    pub changed: BTreeSet<Container>,
    /// Provisional (#235): containers whose interior is arranged anew inside their disc, each with the radius of that
    /// disc (`f64::INFINITY`: no disc to keep, the top level or a container without an earlier place). The children
    /// are arranged as without a start (`arrange_metered` with `None`); when they lie inside the disc (the container's
    /// padding may shrink), the container keeps
    /// the disc's radius, so nothing outside it moves; otherwise it is arranged as without `fill` and says so
    /// (`Arrangement::filled`). Not recursive: a filled container inside another keeps its own disc too.
    pub fill: BTreeMap<Container, f64>,
    /// Provisional (#235): a container kept as it was keeps its earlier radius exactly when that still holds its
    /// children (up to rounding), instead of measuring it again from the rounded places (which can differ by a
    /// hundredth, and shrinks a disc with free room, such as one filled earlier). Set with `fill`, so that every place
    /// outside the filled containers is answered as it was given; such a kept container also costs no work
    /// (`arrange_metered`), so that the budget of a fill goes to the fills.
    pub keep_radii: bool,
    /// Provisional (#239): nodes of `anew` that start from an earlier place all the same (`continuation::carry`): their
    /// entry's absolute centre, or for a container without an entry the weighted centre of what it holds. A container
    /// with such a child arranges its children from those places with the forces (`CARRY_ALPHA`), separates them and is
    /// centred again, its shift carried to its parent, so that what it holds keeps its absolute place as far as the
    /// forces allow. Empty: every node of `anew` is placed anew (`place_anew`), as before.
    pub carried: BTreeSet<usize>,
}

/// Provisional (#235): what became of a container named in `Previous::fill`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Filled {
    /// Arranged anew inside its disc, which kept its radius.
    InDisc,
    /// The new arrangement needed this radius, more than the disc has: arranged as without `fill`.
    Unfit(f64),
}

impl Previous {
    /// The radius of a container kept as it was: measured from its children, or with `keep_radii` its earlier radius
    /// when that holds them (up to rounding).
    fn kept_radius(&self, container: Container, measured: f64) -> f64 {
        match container {
            Container::Node(c)
                if self.keep_radii
                    && !self.anew.contains(&c)
                    && measured <= self.radius[c] + SAME_RADIUS =>
            {
                self.radius[c]
            }
            _ => measured,
        }
    }
}

/// An arrangement after a move (`Previous::moved`): the whole arrangement follows the anchor back to where it was (the
/// separation may have pushed it), and with `recentre` the container is centred on its children again and reports how
/// far its centre moved (`shift`), which its parent adds, so that the anchor keeps its absolute place.
fn anchored(
    mut x: Vec<(f64, f64)>,
    r: &[f64],
    options: &OverviewOptions,
    overlaps: usize,
    (anchor, at): (usize, (f64, f64)),
    recentre: bool,
    meter: &mut dyn Meter,
) -> Option<Arrangement> {
    let (dx, dy) = (at.0 - x[anchor].0, at.1 - x[anchor].1);
    for p in &mut x {
        p.0 += dx;
        p.1 += dy;
    }
    in_place(x, r, options, overlaps, recentre, meter)
}

/// An arrangement whose children keep their places in the container's previous frame: with `recentre` the container is
/// centred on them again and reports how far its centre moved (`shift`), which its parent adds; without it the disc
/// stays centred where it was and holds them.
fn in_place(
    mut x: Vec<(f64, f64)>,
    r: &[f64],
    options: &OverviewOptions,
    overlaps: usize,
    recentre: bool,
    meter: &mut dyn Meter,
) -> Option<Arrangement> {
    let (cx, cy) = if recentre {
        enclosing_centre(&x, r, meter)?
    } else {
        (0., 0.)
    };
    for p in &mut x {
        p.0 -= cx;
        p.1 -= cy;
    }
    let reach = x
        .iter()
        .zip(r)
        .map(|(p, ri)| (p.0 * p.0 + p.1 * p.1).sqrt() + ri)
        .fold(0., f64::max);
    Some(Arrangement {
        positions: x,
        radius: reach + options.padding,
        overlaps,
        shift: (cx, cy),
        filled: None,
    })
}

/// After a level is arranged: a container centred again on its children (`Arrangement::shift`) stands that much further
/// from its previous place, which its parent's arrangement starts from.
pub fn carry_shifts(
    hints: &mut OverviewHints,
    level: &[Container],
    arrangements: &BTreeMap<Container, Arrangement>,
) {
    let Some(start) = hints.start.as_mut() else {
        return;
    };
    for container in level {
        if let (Container::Node(n), Some(a)) = (container, arrangements.get(container)) {
            if a.shift != (0., 0.) {
                start.centre[*n].0 += a.shift.0;
                start.centre[*n].1 += a.shift.1;
            }
        }
    }
}

/// The starting temperature of a settling simulation: the forces only settle what changed.
const SETTLE_ALPHA: f64 = 0.3;

/// The starting temperature after the user moved a node (`Previous::moved`): cooler than a settling, so that the others
/// follow the moved one and make room without arranging themselves anew.
const DRAG_ALPHA: f64 = 0.1;

/// The starting temperature of a container that holds carried children (`Previous::carried`, #239): that of a settling.
/// Measured against a full start (1, as a fresh layout) on generated switches (`benchmarks/overview/partition-switch.mjs`,
/// results of 2026-11-28): the nodes moved less in five of six kinds of switch, more only where Louvain divides a new
/// group anew.
const CARRY_ALPHA: f64 = SETTLE_ALPHA;

/// The starting temperature of a container that holds carried clusters made now (#255): their centres are the centres
/// of members from all over the earlier drawing, so they start close together and the container is arranged as a fresh
/// layout (1). Measured against `CARRY_ALPHA` in `benchmarks/results/overview-carry-clusters-20261213.md`.
const CLUSTER_ALPHA: f64 = 1.;

/// Provisional (#750): a container with carried children whose reach about its pivot (the first anchor, else the centre
/// of what it holds) exceeds this multiple of the radius of the area its children need has them drawn together to it
/// before the forces run. The reach about a pivot is up to twice the enclosing radius; measured, a disc stays within
/// 1.4 of a fresh one (`benchmarks/results/overview-carry-disc-750-20261215.md`).
const LOOSE_CARRY: f64 = 1.5;

/// Two radii are the same when they differ by at most this much. A host passes back a previous response, whose numbers are
/// rounded to hundredths, and an unchanged container measures its radius again from rounded places.
const SAME_RADIUS: f64 = 0.02;

/// Provisional (#907): the ticks of the cool simulation of a bounded settle (at most; fewer when `ticks` is lower). The
/// start is cool (`SETTLE_ALPHA`) and most children are held, so the full schedule only costs.
const BOUNDED_TICKS: usize = 60;

/// A container whose children are arranged together: a node with children, or the root, whose children are the nodes
/// without a parent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Container {
    Root,
    Node(usize),
}

/// Provisional (#376): the ids of a hierarchy's nodes in index order. The first ones may be those of a graph that is held
/// elsewhere (`share`: the source's `Arc<Graph>`), which are then named by index instead of copied; the rest (groups,
/// references and clusters a lens or the overview added) are the hierarchy's own.
#[derive(Clone, Debug, Default)]
pub struct Ids {
    head: Option<std::sync::Arc<Graph>>,
    tail: Vec<String>,
}

impl Ids {
    fn head_len(&self) -> usize {
        self.head.as_ref().map_or(0, |g| g.nodes.len())
    }

    pub fn len(&self) -> usize {
        self.head_len() + self.tail.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn get(&self, i: usize) -> Option<&String> {
        match &self.head {
            Some(g) if i < g.nodes.len() => Some(&g.nodes[i].id),
            _ => self.tail.get(i - self.head_len()),
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &String> + '_ {
        self.head
            .iter()
            .flat_map(|g| g.nodes.iter().map(|n| &n.id))
            .chain(self.tail.iter())
    }

    /// The ids as a list (a copy).
    pub fn to_vec(&self) -> Vec<String> {
        self.iter().cloned().collect()
    }

    /// Provisional (#513): ids whose first ones are the nodes of `graph` (named by index, not held) and the rest `tail`; what a hierarchy
    /// read back from a snapshot has, where `share` would have to find the graph's ids in a list first.
    pub fn shared(graph: &std::sync::Arc<Graph>, tail: Vec<String>) -> Ids {
        Ids {
            head: Some(graph.clone()),
            tail,
        }
    }

    /// The ids of `graph`'s nodes, named by index instead of held, when the first ids are exactly those (else unchanged).
    /// Returns whether they were shared.
    pub fn share(&mut self, graph: &std::sync::Arc<Graph>) -> bool {
        let n = graph.nodes.len();
        if self.head.is_some()
            || self.tail.len() < n
            || !graph.nodes.iter().zip(&self.tail).all(|(a, b)| a.id == *b)
        {
            return false;
        }
        self.tail.drain(..n);
        self.tail.shrink_to_fit();
        self.head = Some(graph.clone());
        true
    }

    /// The heap the ids hold themselves (the shared graph's is its own).
    pub fn heap_bytes(&self) -> usize {
        self.tail.capacity() * std::mem::size_of::<String>()
            + self.tail.iter().map(|s| s.capacity()).sum::<usize>()
    }
}

impl From<Vec<String>> for Ids {
    fn from(tail: Vec<String>) -> Self {
        Ids { head: None, tail }
    }
}

impl std::ops::Index<usize> for Ids {
    type Output = String;
    fn index(&self, i: usize) -> &String {
        self.get(i).expect("index out of range")
    }
}

impl PartialEq for Ids {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().zip(other.iter()).all(|(a, b)| a == b)
    }
}

/// The containment hierarchy of a graph, with its edges aggregated per container.
#[derive(Clone, Debug)]
pub struct Hierarchy {
    /// Node ids in input order; every index below refers to this order.
    pub ids: Ids,
    pub parent: Vec<Option<usize>>,
    /// The children of every node, and of the root, in input order.
    pub children: Vec<Vec<usize>>,
    pub roots: Vec<usize>,
    /// The resolved edges as node index pairs, in input order (self-loops and parallel edges kept).
    pub edges: Vec<(usize, usize)>,
    /// How many edges each of `edges` stands for (`Edge::weight`, 1 when left out).
    pub weights: Vec<f64>,
    /// Per container (the root last, at index `ids.len()`): the links between its children that the edges below it make,
    /// as (child, child, number of edges by weight), each pair once with the smaller child index first, in index order. An edge
    /// counts in the container that is the lowest common ancestor of its ends; an edge between a container and its own
    /// descendant, and a self-loop, count nowhere.
    pub links: Vec<Vec<(usize, usize, f64)>>,
    /// The number of nodes from the graph: the nodes after them are clusters the overview added (`with_communities`).
    pub real: usize,
}

impl Hierarchy {
    fn slot(&self, container: Container) -> usize {
        match container {
            Container::Root => self.ids.len(),
            Container::Node(i) => i,
        }
    }

    pub fn members(&self, container: Container) -> &[usize] {
        match container {
            Container::Root => &self.roots,
            Container::Node(i) => &self.children[i],
        }
    }

    pub fn container_links(&self, container: Container) -> &[(usize, usize, f64)] {
        &self.links[self.slot(container)]
    }
}

/// The index of every node of a graph by id.
///
/// Provisional (#262): interned by hash (`arqlet_model::ids::IdIndex`), the last node of an id as collecting into a map had it.
fn index_of(graph: &Graph) -> arqlet_model::ids::IdIndex<'_> {
    arqlet_model::ids::IdIndex::last(graph.nodes.iter().map(|node| node.id.as_str()))
}

/// The ends of an edge as node indices, when both are nodes of the graph.
fn ends_of(index: &arqlet_model::ids::IdIndex<'_>, e: &Edge) -> Option<(usize, usize)> {
    Some((
        index.get(e.source.as_str())?,
        index.get(e.target.as_deref()?)?,
    ))
}

/// Provisional: the edges behind `Hierarchy::edges` of `hierarchy(graph)` (and of the hierarchies made from it, which
/// keep them), in the same order.
pub fn resolved_edges(graph: &Graph) -> Vec<&Edge> {
    resolved_edge_positions(graph)
        .into_iter()
        .map(|i| &graph.edges[i])
        .collect()
}

/// Provisional (#376): the positions in `graph.edges` of `resolved_edges(graph)`, for a holder that keeps the positions and
/// reads the edges from the graph it shares (a lens view).
pub fn resolved_edge_positions(graph: &Graph) -> Vec<usize> {
    let index = index_of(graph);
    graph
        .edges
        .iter()
        .enumerate()
        .filter(|(_, e)| ends_of(&index, e).is_some())
        .map(|(i, _)| i)
        .collect()
}

/// Reads the hierarchy of a graph that `arqlet_model::validate` accepted. Unresolved edges (no target) are left out.
pub fn hierarchy(graph: &Graph) -> Hierarchy {
    let index = index_of(graph);
    let parent: Vec<Option<usize>> = graph
        .nodes
        .iter()
        .map(|node| node.parent_id.as_deref().and_then(|p| index.get(p)))
        .collect();
    let (edges, weights): (Vec<(usize, usize)>, Vec<f64>) = graph
        .edges
        .iter()
        .filter_map(|e| Some((ends_of(&index, e)?, e.count() as f64)))
        .unzip();
    let ids: Vec<String> = graph.nodes.iter().map(|node| node.id.clone()).collect();
    build(ids, parent, edges, weights, graph.nodes.len())
}

/// The children, roots and links of a hierarchy given by its parents. `real` is the number of nodes from the graph; the
/// nodes after them are clusters the overview added (communities).
fn build(
    ids: Vec<String>,
    parent: Vec<Option<usize>>,
    edges: Vec<(usize, usize)>,
    weights: Vec<f64>,
    real: usize,
) -> Hierarchy {
    let n = ids.len();
    let mut children = vec![Vec::new(); n];
    let mut roots = Vec::new();
    for (i, p) in parent.iter().enumerate() {
        match p {
            Some(p) => children[*p].push(i),
            None => roots.push(i),
        }
    }
    let mut depth = vec![0usize; n];
    for i in 0..n {
        let mut d = 0;
        let mut at = parent[i];
        while let Some(p) = at {
            d += 1;
            at = parent[p];
        }
        depth[i] = d;
    }
    let mut counted: Vec<BTreeMap<(usize, usize), f64>> = vec![BTreeMap::new(); n + 1];
    for (&(a, b), &w) in edges.iter().zip(&weights) {
        if a == b {
            continue;
        }
        // Climb from the deeper end until both ends are children of one container.
        let (mut u, mut v) = (a, b);
        while depth[u] > depth[v] {
            u = parent[u].unwrap();
        }
        while depth[v] > depth[u] {
            v = parent[v].unwrap();
        }
        if u == v {
            // One end is an ancestor of the other.
            continue;
        }
        while parent[u] != parent[v] {
            u = parent[u].unwrap();
            v = parent[v].unwrap();
        }
        let slot = parent[u].unwrap_or(n);
        *counted[slot].entry((u.min(v), u.max(v))).or_default() += w;
    }
    let links = counted
        .into_iter()
        .map(|m| m.into_iter().map(|((a, b), w)| (a, b, w)).collect())
        .collect();
    Hierarchy {
        ids: ids.into(),
        parent,
        children,
        roots,
        edges,
        weights,
        links,
        real,
    }
}

/// The fewest nodes a community needs to become a cluster of its own: smaller ones would only add rings around a
/// handful of points.
const MIN_COMMUNITY: usize = 8;

/// The prefix of the ids of the clusters `with_communities` adds.
pub const COMMUNITY_PREFIX: &str = "community:";

/// Splits every container with more than `threshold` children (the root included; a flat graph is one such container)
/// into communities of its children, found by Louvain on the links between them (Blondel, Guillaume, Lambiotte and
/// Lefebvre, "Fast unfolding of communities in large networks", 2008; reimplemented, deterministic: nodes in index order,
/// ties to the smaller community number). Every level of the Louvain hierarchy becomes a level of clusters, so a flat graph gets
/// the nested clusters the overview and the drill-down need. A community of fewer than `MIN_COMMUNITY` nodes is no
/// cluster; children without links are gathered in one cluster. Added clusters come after the graph's nodes, with ids `community:<container>:<level>.<k>`.
/// `threshold` 0 leaves the hierarchy as it is.
pub fn with_communities(h: Hierarchy, threshold: usize) -> Result<Hierarchy, String> {
    with_communities_except(h, threshold, &Hubs::default())
}

/// Provisional: the children Louvain leaves out (`with_communities_except`): those with at least `min_links` links in
/// their container (by weight, as Louvain counts them), and those named. A hub stays a direct child of its container;
/// its links do not pull the others into one community.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hubs {
    pub min_links: Option<f64>,
    /// A share of a container's linked children: those with the most links (ties by order), at least one.
    pub top: Option<f64>,
    pub nodes: std::collections::BTreeSet<String>,
}

impl Hubs {
    pub fn is_empty(&self) -> bool {
        self.min_links.is_none() && self.top.is_none() && self.nodes.is_empty()
    }
}

/// `with_communities`, leaving the `hubs` out of Louvain: they stay direct children of their container, and their links
/// count for no community. Without hubs the same as `with_communities`.
pub fn with_communities_except(
    h: Hierarchy,
    threshold: usize,
    hubs: &Hubs,
) -> Result<Hierarchy, String> {
    with_communities_where(
        h,
        threshold,
        hubs,
        &Detection::default(),
        &|_| true,
        &mut Budget::unlimited(),
    )
}

/// Provisional (#211): `with_communities_except` within a work budget. Each container's Louvain is one piece: one that
/// does not fit into what is left is discarded and its container, and every container after it, stays unsplit
/// (`Budget::unclustered`). Within budget the same as `with_communities_except`. `detection` chooses the algorithm and
/// the resolution (#237); its default is Louvain at resolution 1, as `with_communities_except`.
pub fn with_communities_within(
    h: Hierarchy,
    threshold: usize,
    hubs: &Hubs,
    detection: &Detection,
    budget: &mut Budget,
) -> Result<Hierarchy, String> {
    with_communities_where(h, threshold, hubs, detection, &|_| true, budget)
}

/// `with_communities_except`, splitting only the containers `split` names, with `detection`, within `budget`.
fn with_communities_where(
    h: Hierarchy,
    threshold: usize,
    hubs: &Hubs,
    detection: &Detection,
    split: &dyn Fn(Container) -> bool,
    budget: &mut Budget,
) -> Result<Hierarchy, String> {
    if threshold == 0 {
        return Ok(h);
    }
    let n = h.ids.len();
    let mut ids = h.ids.to_vec();
    let mut parent = h.parent.clone();
    let taken: std::collections::BTreeSet<String> = h.ids.to_vec().into_iter().collect();
    let containers: Vec<Container> = (0..n)
        .filter(|&i| h.children[i].len() > threshold)
        .map(Container::Node)
        .chain((h.roots.len() > threshold).then_some(Container::Root))
        .filter(|&c| split(c))
        .collect();
    for container in containers {
        let members = h.members(container).to_vec();
        let owner = match container {
            Container::Root => None,
            Container::Node(i) => Some(i),
        };
        let name = owner.map_or("#".to_string(), |i| h.ids[i].clone());
        let local: BTreeMap<usize, usize> =
            members.iter().enumerate().map(|(k, &m)| (m, k)).collect();
        let all_links: Vec<(usize, usize, f64)> = h
            .container_links(container)
            .iter()
            .map(|&(a, b, w)| (local[&a], local[&b], w))
            .collect();
        let member_ids: Vec<&str> = members.iter().map(|&m| h.ids[m].as_str()).collect();
        let made = match container_clusters(
            &name,
            container,
            &member_ids,
            all_links,
            hubs,
            detection,
            &|id| taken.contains(id),
            budget,
        )? {
            ContainerOutcome::Left => continue,
            ContainerOutcome::OverBudget => {
                // Over budget: the container stays as it is, its hubs included.
                budget.unclustered.push(container);
                continue;
            }
            ContainerOutcome::Clusters(made) => made,
        };
        let base = ids.len();
        for (id, under) in &made.clusters {
            ids.push(id.clone());
            parent.push(under.map(|k| base + k).or(owner));
        }
        for (k, &m) in members.iter().enumerate() {
            if let Some(cluster) = made.member[k] {
                parent[m] = Some(base + cluster);
            }
        }
    }
    Ok(build(ids, parent, h.edges, h.weights, h.real))
}

/// For every node, the edges with exactly one end in its subtree (by weight).
fn outward_edges(h: &Hierarchy) -> Vec<f64> {
    let n = h.ids.len();
    let mut outward = vec![0.; n];
    let ancestors = |mut i: usize| {
        let mut chain = vec![i];
        while let Some(p) = h.parent[i] {
            chain.push(p);
            i = p;
        }
        chain
    };
    for (&(a, b), &w) in h.edges.iter().zip(&h.weights) {
        if a == b {
            continue;
        }
        let (up_a, up_b) = (ancestors(a), ancestors(b));
        let common: std::collections::BTreeSet<usize> = up_a.iter().copied().collect();
        let shared: std::collections::BTreeSet<usize> = up_b
            .iter()
            .copied()
            .filter(|x| common.contains(x))
            .collect();
        for x in up_a.iter().chain(&up_b) {
            if !shared.contains(x) {
                outward[*x] += w;
            }
        }
    }
    outward
}

/// Gathers satellites with their hub (provisional, off by default): in every container (the root included), a child
/// that has at least `share` of its edges (those leaving its subtree) to one sibling is a satellite of that sibling.
/// Satellites of a satellite belong to its hub; in a ring of satellites the one with the most edges is the hub (ties to
/// the smaller index). A hub with satellites becomes a cluster `community:<container>:sat.<k>` holding them, named by
/// the hub (`cluster_labels`), unless it would hold the whole container. `share` 0 leaves the hierarchy as it is.
pub fn with_satellites(h: Hierarchy, share: f64) -> Result<Hierarchy, String> {
    with_satellites_where(h, share, &|_| true)
}

/// `with_satellites`, in the containers `split` names only.
fn with_satellites_where(
    h: Hierarchy,
    share: f64,
    split: &dyn Fn(Container) -> bool,
) -> Result<Hierarchy, String> {
    if share <= 0. {
        return Ok(h);
    }
    let n = h.ids.len();
    let outward = outward_edges(&h);
    let mut ids = h.ids.to_vec();
    let mut parent = h.parent.clone();
    let taken: std::collections::BTreeSet<String> = h.ids.to_vec().into_iter().collect();
    let containers: Vec<Container> = (0..n)
        .filter(|&i| h.children[i].len() > 2)
        .map(Container::Node)
        .chain((h.roots.len() > 2).then_some(Container::Root))
        .filter(|&c| split(c))
        .collect();
    for container in containers {
        let members = h.members(container);
        // The strongest sibling of every member, with the number of edges to it.
        let mut strongest: BTreeMap<usize, (usize, f64)> = BTreeMap::new();
        for &(a, b, w) in h.container_links(container) {
            for (from, to) in [(a, b), (b, a)] {
                let best = strongest.entry(from).or_insert((to, 0.));
                if w > best.1 || (w == best.1 && to < best.0) {
                    *best = (to, w);
                }
            }
        }
        let satellite_of: BTreeMap<usize, usize> = strongest
            .iter()
            .filter(|(&m, &(_, w))| outward[m] > 0. && w >= share * outward[m])
            .map(|(&m, &(to, _))| (m, to))
            .collect();
        // Each satellite's hub: follow the satellites until a node that is none, or round a ring to its strongest node.
        let mut hub_of: BTreeMap<usize, usize> = BTreeMap::new();
        for &m in satellite_of.keys() {
            let mut path = vec![m];
            let mut at = satellite_of[&m];
            while let Some(&next) = satellite_of.get(&at) {
                if let Some(start) = path.iter().position(|&x| x == at) {
                    let ring = &path[start..];
                    at = *ring
                        .iter()
                        .max_by(|&&x, &&y| outward[x].total_cmp(&outward[y]).then(y.cmp(&x)))
                        .unwrap();
                    break;
                }
                path.push(at);
                at = next;
            }
            hub_of.insert(m, at);
        }
        let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (&m, &hub) in &hub_of {
            if m != hub {
                groups.entry(hub).or_default().push(m);
            }
        }
        let owner = match container {
            Container::Root => None,
            Container::Node(i) => Some(i),
        };
        let name = owner.map_or("#".to_string(), |i| h.ids[i].clone());
        for (k, (hub, satellites)) in groups.into_iter().enumerate() {
            if satellites.len() + 1 >= members.len() {
                continue;
            }
            let cluster = add_cluster(
                &mut ids,
                &mut parent,
                &taken,
                &name,
                &format!("sat.{k}"),
                owner,
            )?;
            for m in std::iter::once(hub).chain(satellites) {
                parent[m] = Some(cluster);
            }
        }
    }
    Ok(build(ids, parent, h.edges, h.weights, h.real))
}

/// Names for the clusters the overview added (from index `h.real` on), after their most connected member: the node of
/// the graph below the cluster, reached through added clusters only, with the most edges leaving its subtree (ties to the
/// smaller index). A community reads `≈ <name>`, a hub with its satellites `<name> +<satellites>`. A community inside
/// another named after the same member takes the next one, so that nested communities do not share a name.
pub fn cluster_labels(h: &Hierarchy, labels: &[&str]) -> Vec<String> {
    cluster_labels_with(h, labels, &naming::NamingRule::MostConnected)
}

/// `cluster_labels` under another naming rule (#296, provisional): `MostConnected` is `cluster_labels` itself. A hub with its
/// satellites is named as before under every rule.
pub fn cluster_labels_with(
    h: &Hierarchy,
    labels: &[&str],
    rule: &naming::NamingRule,
) -> Vec<String> {
    let outward = outward_edges(h);
    let name = |i: usize| -> String {
        match labels.get(i) {
            Some(l) if !l.is_empty() => l.to_string(),
            _ => h.ids[i].rsplit('/').next().unwrap_or(&h.ids[i]).to_string(),
        }
    };
    let satellites = |c: usize| {
        h.ids[c]
            .rsplit(':')
            .next()
            .is_some_and(|l| l.starts_with("sat."))
    };
    let depth = |mut i: usize| {
        let mut d = 0;
        while let Some(p) = h.parent[i] {
            d += 1;
            i = p;
        }
        d
    };
    // Outer clusters first, so that an inner one knows the members its enclosing communities are named after.
    let mut order: Vec<usize> = (h.real..h.ids.len()).collect();
    order.stable_sort_by_key(|&c| (depth(c), c));
    let mut namesake: BTreeMap<usize, usize> = BTreeMap::new();
    let mut out = vec![String::new(); h.ids.len() - h.real];
    for c in order {
        let mut members = Vec::new();
        let mut stack = vec![c];
        while let Some(x) = stack.pop() {
            for &child in &h.children[x] {
                if child < h.real {
                    members.push(child);
                } else {
                    stack.push(child);
                }
            }
        }
        members.stable_sort_by(|&x, &y| outward[y].total_cmp(&outward[x]).then(x.cmp(&y)));
        // Hubs go behind the others (a stable partition keeps the order by connection), unless every member is one.
        if let naming::NamingRule::HubsExcluded { hub } = rule {
            if !satellites(c) && members.iter().any(|&m| !hub[m]) {
                members.retain(|&m| !hub[m]);
            }
        }
        let Some(&best) = members.first() else {
            continue;
        };
        if let naming::NamingRule::MostCommon { value } = rule {
            if !satellites(c) {
                if let Some((v, n)) = naming::most_common(&members, value) {
                    namesake.insert(c, best);
                    out[c - h.real] = format!("≈ {}", naming::with_share(&v, n, members.len()));
                    continue;
                }
            }
        }
        if satellites(c) {
            namesake.insert(c, best);
            out[c - h.real] = format!("{} +{}", name(best), h.children[c].len() - 1);
            continue;
        }
        let mut taken = std::collections::BTreeSet::new();
        let mut at = h.parent[c];
        while let Some(a) = at {
            if a >= h.real && !satellites(a) {
                if let Some(&m) = namesake.get(&a) {
                    taken.insert(m);
                }
            }
            at = h.parent[a];
        }
        let chosen = members
            .iter()
            .copied()
            .find(|m| !taken.contains(m))
            .unwrap_or(best);
        namesake.insert(c, chosen);
        out[c - h.real] = format!("≈ {}", name(chosen));
    }
    out
}

/// What `container_clusters` makes of one container.
pub enum ContainerOutcome {
    /// The container stays as it is (mostly children without links, or no community found worth a cluster).
    Left,
    /// Louvain did not fit into the budget.
    OverBudget,
    Clusters(ContainerClusters),
}

/// The clusters of one container (provisional): in the order they are made, each with the cluster it sits in (a local
/// index into `clusters`; `None`: the container itself), and for every member (by its place in the container) the cluster
/// it joins, if any.
#[derive(Clone, Debug, PartialEq)]
pub struct ContainerClusters {
    pub clusters: Vec<(String, Option<usize>)>,
    pub member: Vec<Option<usize>>,
}

/// Provisional: the communities of one container, as `with_communities_within` makes them for it, from what they depend
/// on alone: the container's name (`#` for the root), its members' ids in order, and the links between its members
/// (local indices, each pair once with the smaller first, in index order), plus the hubs and the detection. The ids of
/// the clusters are `community:<name>:<label>`; `taken` says whether the graph has a node of an id (such a cluster is
/// refused). A container's clusters depend on nothing else, so a container whose members and links are the same has the
/// same clusters, and a host that keeps them need compute only the containers that changed.
#[allow(clippy::too_many_arguments)]
pub fn container_clusters(
    name: &str,
    container: Container,
    member_ids: &[&str],
    all_links: Vec<(usize, usize, f64)>,
    hubs: &Hubs,
    detection: &Detection,
    taken: &dyn Fn(&str) -> bool,
    budget: &mut Budget,
) -> Result<ContainerOutcome, String> {
    let count = member_ids.len();
    // Hubs: named, or with at least `min_links` links here; their links are left out of Louvain.
    let mut hub = vec![false; count];
    if !hubs.is_empty() {
        let mut strength = vec![0.; count];
        for &(a, b, w) in &all_links {
            strength[a] += w;
            strength[b] += w;
        }
        for k in 0..count {
            hub[k] = hubs.nodes.contains(member_ids[k])
                || hubs.min_links.is_some_and(|min| strength[k] >= min);
        }
        // The share `top` of the linked children with the most links (ties by their order here).
        if let Some(share) = hubs.top.filter(|s| *s > 0.) {
            let mut linked: Vec<usize> = (0..count).filter(|&k| strength[k] > 0.).collect();
            linked.stable_sort_by(|&a, &b| strength[b].total_cmp(&strength[a]).then(a.cmp(&b)));
            let take = ((linked.len() as f64 * share.min(1.)).ceil() as usize)
                .max(1)
                .min(linked.len());
            for &k in &linked[..take] {
                hub[k] = true;
            }
        }
    }
    let links: Vec<(usize, usize, f64)> = all_links
        .into_iter()
        .filter(|&(a, b, _)| !hub[a] && !hub[b])
        .collect();
    let mut linked = vec![false; count];
    for &(a, b, _) in &links {
        linked[a] = true;
        linked[b] = true;
    }
    // A container whose children are mostly without links (a file of type declarations, say) has no communities
    // to find: splitting it would only add a level that gathers the unlinked ones.
    let others = count - hub.iter().filter(|h| **h).count();
    if linked.iter().filter(|l| **l).count() * 2 < others {
        return Ok(ContainerOutcome::Left);
    }
    // The levels of Louvain (or Leiden), from the members up: `levels[l][c]` is the community at level l + 1 of
    // community c at level l (level 0: the members).
    let Some(levels) = budget.piece("clustering", container, |meter| {
        community_levels(count, &links, detection, meter)
    }) else {
        return Ok(ContainerOutcome::OverBudget);
    };
    let mut clusters: Vec<(String, Option<usize>)> = Vec::new();
    let mut add = |label: &str, under: Option<usize>| -> Result<usize, String> {
        let id = format!("{COMMUNITY_PREFIX}{name}:{label}");
        if taken(&id) {
            return Err(format!(
                "A node of the graph has the id of a community: {id}"
            ));
        }
        clusters.push((id, under));
        Ok(clusters.len() - 1)
    };
    let cluster_of = level_clusters(&levels, count, "", &mut add)?;
    // Members: under their community's cluster at the lowest level, if any; members without links together.
    let lowest = cluster_of.last();
    let mut unlinked = None;
    let alone = (0..count).filter(|&k| !linked[k] && !hub[k]).count();
    let mut member: Vec<Option<usize>> = vec![None; count];
    for k in 0..count {
        // A hub stays a direct child of the container.
        if hub[k] {
            continue;
        }
        if !linked[k] {
            if alone >= 2 {
                if unlinked.is_none() {
                    unlinked = Some(add("unlinked", None)?);
                }
                member[k] = unlinked;
            }
            continue;
        }
        if let (Some(lowest), Some(first)) = (lowest, levels.first()) {
            if let Some(cluster) = lowest[first[k]] {
                member[k] = Some(cluster);
            }
        }
    }
    let mut made = ContainerClusters { clusters, member };
    if let Some(max) = detection.max_links {
        // The clusters too dense to open are divided again (#469); the work is metered as a piece of its own. When it does not
        // fit, the clusters Louvain made stay as they are (the budget is spent either way).
        let mut nested = made.clone();
        let mut failed = None;
        let done = budget.piece("clustering", container, |meter| {
            match divide_dense(&mut nested, name, &links, max, detection, taken, meter) {
                Ok(done) => done,
                Err(e) => {
                    failed = Some(e);
                    Some(())
                }
            }
        });
        if let Some(e) = failed {
            return Err(e);
        }
        if done.is_some() {
            made = nested;
        }
    }
    Ok(ContainerOutcome::Clusters(made))
}

/// The clusters of the levels of a clustering of `count` nodes (`levels` as `community_levels` gives them), top down so that
/// every cluster's parent exists when it is made: `add(label, under)` makes one (labels `<prefix><level>.<community>`) and
/// the result is, per level from the top down, the cluster of each community (`None`: none of its own, so none above it
/// either: it belongs to the container). A community smaller than `MIN_COMMUNITY` is no cluster, nor one that only repeats
/// its child, nor the top level when it holds everything.
fn level_clusters(
    levels: &[Vec<usize>],
    count: usize,
    prefix: &str,
    add: &mut dyn FnMut(&str, Option<usize>) -> Result<usize, String>,
) -> Result<Vec<Vec<Option<usize>>>, String> {
    let mut cluster_of: Vec<Vec<Option<usize>>> = Vec::new();
    let mut sizes: Vec<Vec<usize>> = vec![vec![1; count]];
    for level in levels {
        let n = level.iter().copied().max().map_or(0, |m| m + 1);
        let mut size = vec![0usize; n];
        for (c, &up) in level.iter().enumerate() {
            size[up] += sizes.last().unwrap()[c];
        }
        sizes.push(size);
    }
    // How many communities of the level below each community holds: a community holding one is no cluster.
    let mut parts: Vec<Vec<usize>> = Vec::new();
    for level in levels {
        let n = level.iter().copied().max().map_or(0, |m| m + 1);
        let mut part = vec![0usize; n];
        for &up in level {
            part[up] += 1;
        }
        parts.push(part);
    }
    for (l, part) in parts.iter().enumerate().rev() {
        let mut made = vec![None; part.len()];
        for c in 0..part.len() {
            if sizes[l + 1][c] < MIN_COMMUNITY || part[c] < 2 {
                continue;
            }
            let under = match cluster_of.last() {
                // The cluster of the level above that holds it, else the container.
                Some(above) => {
                    let up = levels[l + 1][c];
                    above[up]
                }
                None => None,
            };
            // The top level holding everything is the container itself.
            if l + 1 == levels.len() && part.len() == 1 {
                continue;
            }
            made[c] = Some(add(&format!("{prefix}{}.{c}", l + 1), under)?);
        }
        // A community without a cluster passes its parent down.
        if let Some(above) = cluster_of.last() {
            for c in 0..part.len() {
                if made[c].is_none() {
                    made[c] = above[levels[l + 1][c]];
                }
            }
        }
        cluster_of.push(made);
    }
    Ok(cluster_of)
}

/// Provisional (#469): divides again the clusters a container got that are too dense to open: a lowest cluster whose members
/// have more than `max_links` links between them is clustered on those links alone, into clusters nested in it, and so on
/// for each of those, until every lowest cluster holds at most `max_links` links or no division helps (Louvain finds
/// no community of `MIN_COMMUNITY` members). `links` are the container's links without its hubs, by local index. A link is a
/// pair of distinct members, once for both directions and however many edges it stands for (parallel edges, both
/// directions): what an opened cluster draws, one route per pair; self-loops lie inside a box and do not count. Only the
/// lowest clusters are divided: members that sit directly in a mid-level cluster (no community of their own below it) stay
/// there, and a cluster is divided no deeper than `MAX_NESTING` levels, nor when its new clusters are not smaller than it.
/// Depends on the container's own members and links, as the clusters above do, so the incremental patch's cache stays
/// exact. Ids are `community:<name>:<label of the cluster>/<level>.<k>`. `Ok(None)` when the meter stops it.
/// The deepest nesting `divide_dense` makes below the clusters Louvain's levels gave.
const MAX_NESTING: usize = 8;

fn divide_dense(
    made: &mut ContainerClusters,
    name: &str,
    links: &[(usize, usize, f64)],
    max_links: usize,
    detection: &Detection,
    taken: &dyn Fn(&str) -> bool,
    meter: &mut dyn Meter,
) -> Result<Option<()>, String> {
    let count = made.member.len();
    let mut has_child = vec![false; made.clusters.len()];
    for (_, under) in &made.clusters {
        if let Some(u) = under {
            has_child[*u] = true;
        }
    }
    // The lowest clusters with their members and the links between them (container-local indices).
    let mut by_cluster: BTreeMap<usize, (Vec<usize>, Vec<(usize, usize, f64)>)> = BTreeMap::new();
    for (k, m) in made.member.iter().enumerate() {
        if let Some(c) = m.filter(|&c| !has_child[c] && !made.clusters[c].0.ends_with(":unlinked"))
        {
            by_cluster.entry(c).or_default().0.push(k);
        }
    }
    for &(a, b, w) in links {
        if let (Some(x), Some(y)) = (made.member[a], made.member[b]) {
            if x == y {
                if let Some(entry) = by_cluster.get_mut(&x) {
                    entry.1.push((a, b, w));
                }
            }
        }
    }
    let mut work: Vec<(usize, usize, Vec<usize>, Vec<(usize, usize, f64)>)> = by_cluster
        .into_iter()
        .map(|(c, (m, l))| (c, 0, m, l))
        .collect();
    let mut next = 0;
    let mut local = vec![usize::MAX; count];
    while next < work.len() {
        let (c, depth, members, induced) = std::mem::take(&mut work[next]);
        next += 1;
        // Distinct pairs only: a self-loop lies inside a box, nothing is drawn for it.
        let drawn = induced.iter().filter(|&&(a, b, _)| a != b).count();
        if drawn <= max_links || members.len() < 2 * MIN_COMMUNITY || depth >= MAX_NESTING {
            continue;
        }
        for (i, &k) in members.iter().enumerate() {
            local[k] = i;
        }
        let renumbered: Vec<(usize, usize, f64)> = induced
            .iter()
            .map(|&(a, b, w)| (local[a], local[b], w))
            .collect();
        for &k in &members {
            local[k] = usize::MAX;
        }
        let Some(levels) = community_levels(members.len(), &renumbered, detection, meter) else {
            return Ok(None);
        };
        let prefix = format!(
            "{}/",
            made.clusters[c]
                .0
                .strip_prefix(&format!("{COMMUNITY_PREFIX}{name}:"))
                .unwrap_or(&made.clusters[c].0)
        );
        let first_new = made.clusters.len();
        let cluster_of = {
            let clusters = &mut made.clusters;
            let mut add = |label: &str, under: Option<usize>| -> Result<usize, String> {
                let id = format!("{COMMUNITY_PREFIX}{name}:{label}");
                if taken(&id) {
                    return Err(format!(
                        "A node of the graph has the id of a community: {id}"
                    ));
                }
                clusters.push((id, Some(under.unwrap_or(c))));
                Ok(clusters.len() - 1)
            };
            level_clusters(&levels, members.len(), &prefix, &mut add)?
        };
        if made.clusters.len() == first_new {
            continue;
        }
        // The members under the lowest of the new clusters that hold them.
        if let (Some(lowest), Some(bottom)) = (cluster_of.last(), levels.first()) {
            for (i, &k) in members.iter().enumerate() {
                if let Some(cluster) = lowest[bottom[i]] {
                    made.member[k] = Some(cluster);
                }
            }
        }
        // The new lowest clusters are divided again if they are still too dense.
        let mut child = vec![false; made.clusters.len()];
        for (_, under) in &made.clusters[first_new..] {
            if let Some(u) = under {
                child[*u] = true;
            }
        }
        let mut again: BTreeMap<usize, (Vec<usize>, Vec<(usize, usize, f64)>)> = BTreeMap::new();
        for &k in &members {
            if let Some(x) = made.member[k].filter(|&x| x >= first_new && !child[x]) {
                again.entry(x).or_default().0.push(k);
            }
        }
        for &(a, b, w) in &induced {
            if let (Some(x), Some(y)) = (made.member[a], made.member[b]) {
                if x == y {
                    if let Some(entry) = again.get_mut(&x) {
                        entry.1.push((a, b, w));
                    }
                }
            }
        }
        // A new cluster that holds as many members as the one it came from makes no progress: not divided again.
        work.extend(
            again
                .into_iter()
                .filter(|(_, (m, _))| m.len() < members.len())
                .map(|(c, (m, l))| (c, depth + 1, m, l)),
        );
    }
    Ok(Some(()))
}

/// Adds a cluster `community:<container>:<label>` under `under`; refused when the graph has a node of that id.
fn add_cluster(
    ids: &mut Vec<String>,
    parent: &mut Vec<Option<usize>>,
    taken: &std::collections::BTreeSet<String>,
    container: &str,
    label: &str,
    under: Option<usize>,
) -> Result<usize, String> {
    let id = format!("{COMMUNITY_PREFIX}{container}:{label}");
    if taken.contains(&id) {
        return Err(format!(
            "A node of the graph has the id of a community: {id}"
        ));
    }
    ids.push(id);
    parent.push(under);
    Ok(ids.len() - 1)
}

/// Louvain on `k` nodes with weighted links: the community of every node, level by level (`result[l][c]`: the community
/// at level l + 1 of community c at level l), until a level merges nothing. Communities are numbered in order of their
/// first node, so the result depends only on the input. Nodes without links stay alone. `None` when the meter stops it
/// (units: per level the links read and aggregated, per sweep the nodes and the links visited). `resolution` is the γ of
/// modularity; at 1 the gain is multiplied by exactly 1, so the default results are those before it existed.
fn louvain(
    k: usize,
    links: &[(usize, usize, f64)],
    resolution: f64,
    meter: &mut dyn Meter,
) -> Option<Vec<Vec<usize>>> {
    let mut result = Vec::new();
    let mut nodes = k;
    let mut edges: BTreeMap<(usize, usize), f64> = BTreeMap::new();
    for &(a, b, w) in links {
        *edges.entry((a.min(b), a.max(b))).or_default() += w;
    }
    for _ in 0..32 {
        if !meter.spend(nodes as u64 + edges.len() as u64) {
            return None;
        }
        // Adjacency with self-loops kept (the inside of an aggregated community), and degrees.
        let mut adjacent: Vec<Vec<(usize, f64)>> = vec![Vec::new(); nodes];
        let mut degree = vec![0f64; nodes];
        let mut total = 0.;
        for (&(a, b), &w) in &edges {
            if a == b {
                adjacent[a].push((a, w));
                degree[a] += 2. * w;
            } else {
                adjacent[a].push((b, w));
                adjacent[b].push((a, w));
                degree[a] += w;
                degree[b] += w;
            }
            total += 2. * w;
        }
        if total == 0. {
            break;
        }
        let mut community: Vec<usize> = (0..nodes).collect();
        let mut tot = degree.clone();
        let mut weight_to = vec![0f64; nodes];
        let mut touched: Vec<usize> = Vec::new();
        let sweep = nodes as u64 + adjacent.iter().map(|a| a.len() as u64).sum::<u64>();
        for _ in 0..64 {
            if !meter.spend(sweep) {
                return None;
            }
            let mut moved = false;
            for i in 0..nodes {
                let own = community[i];
                tot[own] -= degree[i];
                for &(j, w) in &adjacent[i] {
                    if j == i {
                        continue;
                    }
                    let c = community[j];
                    if weight_to[c] == 0. {
                        touched.push(c);
                    }
                    weight_to[c] += w;
                }
                // The gain of joining c, less what is common to all choices: k_i,in(c) - γ tot(c) k_i / 2m.
                let gain = |c: usize, w: f64| w - resolution * tot[c] * degree[i] / total;
                let mut best = own;
                let mut best_gain = gain(own, weight_to[own]);
                touched.sort_unstable();
                for &c in &touched {
                    let g = gain(c, weight_to[c]);
                    // Only a real gain moves a node; candidates come in ascending order, so a tie keeps the smaller.
                    if g > best_gain + 1e-12 {
                        best = c;
                        best_gain = g;
                    }
                }
                for &c in &touched {
                    weight_to[c] = 0.;
                }
                weight_to[own] = 0.;
                touched.clear();
                tot[best] += degree[i];
                if best != own {
                    community[i] = best;
                    moved = true;
                }
            }
            if !moved {
                break;
            }
        }
        // Number the communities in order of their first node.
        let mut number: BTreeMap<usize, usize> = BTreeMap::new();
        let mut renamed = vec![0usize; nodes];
        for i in 0..nodes {
            let next = number.len();
            renamed[i] = *number.entry(community[i]).or_insert(next);
        }
        let count = number.len();
        if count == nodes {
            break;
        }
        let mut aggregated: BTreeMap<(usize, usize), f64> = BTreeMap::new();
        for (&(a, b), &w) in &edges {
            let (ca, cb) = (renamed[a], renamed[b]);
            *aggregated.entry((ca.min(cb), ca.max(cb))).or_default() += w;
        }
        result.push(renamed);
        edges = aggregated;
        nodes = count;
    }
    Some(result)
}

/// The containers grouped by height: level 0 holds the containers whose children are all leaves, and every container
/// comes after all containers below it. The root is alone on the last level. Within a level, containers are in index order.
pub fn levels(h: &Hierarchy) -> Vec<Vec<Container>> {
    let n = h.ids.len();
    let mut height = vec![0usize; n];
    // Children have larger depth; visiting nodes from the deepest makes every child's height known before its parent's.
    let mut order: Vec<usize> = (0..n).collect();
    let depth: Vec<usize> = (0..n)
        .map(|i| {
            let (mut d, mut at) = (0, h.parent[i]);
            while let Some(p) = at {
                d += 1;
                at = h.parent[p];
            }
            d
        })
        .collect();
    order.stable_sort_by(|a, b| depth[*b].cmp(&depth[*a]).then(a.cmp(b)));
    for &i in &order {
        if !h.children[i].is_empty() {
            height[i] = 1 + h.children[i].iter().map(|&c| height[c]).max().unwrap_or(0);
        }
    }
    let top = height.iter().copied().max().unwrap_or(0);
    let mut result: Vec<Vec<Container>> = vec![Vec::new(); top];
    for i in 0..n {
        if height[i] > 0 {
            result[height[i] - 1].push(Container::Node(i));
        }
    }
    result.retain(|level| !level.is_empty());
    result.push(vec![Container::Root]);
    result
}

/// One container laid out in its own frame: its children's centres (in the order of `Hierarchy::members`) relative to the
/// centre of its disc, and the disc's radius.
#[derive(Clone, Debug, PartialEq)]
pub struct Arrangement {
    pub positions: Vec<(f64, f64)>,
    pub radius: f64,
    /// Pairs of children whose discs (with the gap) still overlap after the final separation. Normally 0.
    pub overlaps: usize,
    /// How far the container's centre moves from its previous place (with `Previous::moved`: the container is centred on
    /// its children again, and its parent places it this much further, so a held child stays where it was put).
    pub shift: (f64, f64),
    /// Provisional (#235): for a container named in `Previous::fill`, whether it was filled; `None` otherwise.
    pub filled: Option<Filled>,
}

/// The share of the velocity lost per tick (d3-force: 0.4). The model follows d3-force; no code is copied.
const VELOCITY_DECAY: f64 = 0.4;
/// The share of an overlap that one tick of the collision removes, and the rounds of the final separation.
const COLLIDE_STRENGTH: f64 = 0.7;
const SEPARATION_ROUNDS: usize = 600;
const STRETCH_EVERY: usize = 12;
const STRETCH: f64 = 1.02;

/// `OverviewOptions::rows` in one container (`members` with their `local` indices, places `x`, radii `r`): the members of
/// each bus it holds, two or more and not yet in a row, in one row through their centroid, spaced by their radii and the
/// gap, in the order of their places along the row's axis (ties by index); the bus's disc beside the row's middle.
/// Whether anything moved.
fn in_rows(
    members: &[usize],
    local: &BTreeMap<usize, usize>,
    x: &mut [(f64, f64)],
    r: &[f64],
    options: &OverviewOptions,
) -> bool {
    if options.rows.is_empty() {
        return false;
    }
    let mut placed: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
    let mut moved = false;
    for &bus in members {
        let Some(of) = options.rows.get(&bus) else {
            continue;
        };
        let row: Vec<usize> = of
            .iter()
            .filter_map(|m| local.get(m).copied())
            .filter(|j| !placed.contains(j))
            .collect();
        if row.len() < 2 {
            continue;
        }
        let n = row.len() as f64;
        let cx = row.iter().map(|&j| x[j].0).sum::<f64>() / n;
        let cy = row.iter().map(|&j| x[j].1).sum::<f64>() / n;
        let sxx: f64 = row.iter().map(|&j| (x[j].0 - cx) * (x[j].0 - cx)).sum();
        let syy: f64 = row.iter().map(|&j| (x[j].1 - cy) * (x[j].1 - cy)).sum();
        let across = sxx >= syy;
        let mut order = row.clone();
        order.stable_sort_by(|&a, &b| {
            let (pa, pb) = if across {
                (x[a].0, x[b].0)
            } else {
                (x[a].1, x[b].1)
            };
            pa.total_cmp(&pb).then(a.cmp(&b))
        });
        let width: f64 = order.iter().map(|&j| 2. * r[j]).sum::<f64>() + options.gap * (n - 1.);
        let mut at = -width / 2.;
        for &j in &order {
            let t = at + r[j];
            x[j] = if across { (cx + t, cy) } else { (cx, cy + t) };
            at += 2. * r[j] + options.gap;
            placed.insert(j);
        }
        // The bus's disc (not drawn when it is a line) beside the row's middle, out of its way.
        if let Some(&b) = local.get(&bus) {
            let reach = order.iter().map(|&j| r[j]).fold(0., f64::max) + r[b] + options.gap;
            x[b] = if across {
                (cx, cy + reach)
            } else {
                (cx + reach, cy)
            };
        }
        moved = true;
    }
    moved
}

/// Lays out the children of `container`, whose discs have the radii `radius` (indexed by node; leaves carry the leaf
/// radius, containers the radius their own arrangement gave). Starts from a phyllotaxis spiral in the order of a
/// breadth-first walk over the links (so linked children start near each other), then runs a force simulation: springs on
/// the links, a Barnes–Hut many-body repulsion weighted by each disc's area, a gravity towards the centre and a collision
/// of the discs. A final separation removes what overlap is left. With `start` (absolute centres by node, see
/// `OverviewHints::start`) the children start from their places relative to the container's previous centre, cooler; and
/// when no child's radius changed, the previous arrangement is kept as it was. Children without a previous place
/// (`Previous::anew`) are put among the others first (`place_anew`); with none that has one, the container is arranged as
/// without `start`.
pub fn arrange(
    h: &Hierarchy,
    container: Container,
    radius: &[f64],
    options: &OverviewOptions,
    start: Option<&Previous>,
) -> Arrangement {
    arrange_metered(h, container, radius, options, start, &mut Unlimited)
        .expect("an unlimited meter never stops")
}

/// Whether a container continued from `previous` changed: a child without a previous place, a change named in
/// `Previous::changed`, or a child with a place whose radius changed.
fn changed_in(
    previous: &Previous,
    container: Container,
    members: &[usize],
    radius: &[f64],
) -> bool {
    members.iter().any(|m| previous.anew.contains(m))
        || previous.changed.contains(&container)
        || members.iter().any(|&m| {
            !previous.anew.contains(&m) && (radius[m] - previous.radius[m]).abs() > SAME_RADIUS
        })
}

/// Provisional (#211): `arrange` counting its work on `meter` (the start, every force tick, every separation round, the
/// enclosing circle; ADR 0018, addendum of 2026-11-27). `None` when the meter stops it; otherwise the same arrangement
/// as `arrange`.
///
/// A container named in `Previous::fill` (#235) is first arranged as without a start; that arrangement is taken when
/// its children lie inside the disc, its padding giving way first (`Filled::InDisc`, the disc's radius kept), else the
/// container is arranged as without `fill` (`Filled::Unfit`). Both attempts count on the meter.
pub fn arrange_metered(
    h: &Hierarchy,
    container: Container,
    radius: &[f64],
    options: &OverviewOptions,
    start: Option<&Previous>,
    meter: &mut dyn Meter,
) -> Option<Arrangement> {
    let Some(&disc) = start.and_then(|p| p.fill.get(&container)) else {
        return arrange_core(h, container, radius, options, start, meter);
    };
    let fresh = arrange_core(h, container, radius, options, None, meter)?;
    // It fits when its children lie inside the disc: the container's own padding gives way first, never the disc.
    let reach = h
        .members(container)
        .iter()
        .zip(&fresh.positions)
        .map(|(&m, p)| (p.0 * p.0 + p.1 * p.1).sqrt() + radius[m])
        .fold(0., f64::max);
    if reach <= disc {
        return Some(Arrangement {
            radius: if disc.is_finite() { disc } else { fresh.radius },
            filled: Some(Filled::InDisc),
            ..fresh
        });
    }
    let kept = arrange_core(h, container, radius, options, start, meter)?;
    Some(Arrangement {
        filled: Some(Filled::Unfit(fresh.radius)),
        ..kept
    })
}

/// `arrange_metered` without `Previous::fill`.
fn arrange_core(
    h: &Hierarchy,
    container: Container,
    radius: &[f64],
    options: &OverviewOptions,
    start: Option<&Previous>,
    meter: &mut dyn Meter,
) -> Option<Arrangement> {
    let members = h.members(container);
    let k = members.len();
    let local: BTreeMap<usize, usize> = members.iter().enumerate().map(|(i, &m)| (m, i)).collect();
    let r: Vec<f64> = members.iter().map(|&m| radius[m]).collect();
    if k == 0 {
        return Some(Arrangement {
            positions: Vec::new(),
            radius: options.node_radius,
            overlaps: 0,
            shift: (0., 0.),
            filled: None,
        });
    }
    if k == 1 {
        return Some(Arrangement {
            positions: vec![(0., 0.)],
            radius: r[0] + if options.chains { 0. } else { options.padding },
            overlaps: 0,
            shift: (0., 0.),
            filled: None,
        });
    }
    let links: Vec<(usize, usize, f64)> = h
        .container_links(container)
        .iter()
        .map(|&(a, b, w)| (local[&a], local[&b], w))
        .collect();
    // The start: reading the children and their links (a kept arrangement costs no more). In a fill request
    // (`Previous::keep_radii`) a container kept as it was costs nothing: that work would repeat unchanged in every
    // round of a host that fills container by container, and eat the budget its fills need (#235).
    let free = start.is_some_and(|p| {
        p.keep_radii
            && p.moved.is_empty()
            && members.iter().any(|m| !p.anew.contains(m))
            && !changed_in(p, container, members, radius)
    });
    if !free && !meter.spend(k as u64 + links.len() as u64) {
        return None;
    }
    // Whether anything of a previous arrangement is there to continue from (a carried child's place counts, #239).
    let start = start.filter(|p| {
        members
            .iter()
            .any(|m| !p.anew.contains(m) || p.carried.contains(m))
    });
    let mut x = match start {
        Some(previous) => {
            let origin = match container {
                Container::Root => (0., 0.),
                Container::Node(c) => previous.centre[c],
            };
            let mut x: Vec<(f64, f64)> = members
                .iter()
                .map(|&m| {
                    (
                        previous.centre[m].0 - origin.0,
                        previous.centre[m].1 - origin.1,
                    )
                })
                .collect();
            let placed: Vec<bool> = members
                .iter()
                .map(|m| !previous.anew.contains(m) || previous.carried.contains(m))
                .collect();
            let carrying = members.iter().any(|m| previous.carried.contains(m));
            let changed = changed_in(previous, container, members, radius);
            place_anew(&mut x, &placed, &r, &links, options.gap);
            let x = x;
            // A child the user moved: put where it was put, held there while the others settle around it.
            let held = members
                .iter()
                .enumerate()
                .filter_map(|(j, m)| previous.moved.get(m).map(|&p| (j, p)))
                .collect::<Vec<_>>();
            // A child that holds a moved node (its ancestor): it keeps the place its own arrangement gave it, so that
            // the moved node stays where it was put.
            let carrier = held.is_empty().then(|| {
                members.iter().position(|&m| {
                    previous.moved.keys().any(|&n| {
                        let mut at = h.parent[n];
                        while let Some(p) = at {
                            if p == m {
                                return true;
                            }
                            at = h.parent[p];
                        }
                        false
                    })
                })
            });
            let recentre = container != Container::Root;
            if !held.is_empty() {
                let mut x = x;
                for &(j, p) in &held {
                    x[j] = (p.0 - origin.0, p.1 - origin.1);
                }
                let (pin, at) = (held[0].0, x[held[0].0]);
                if !simulate_held(&mut x, &r, &links, options, DRAG_ALPHA, &[pin], meter) {
                    return None;
                }
                let overlaps = separate(&mut x, &r, options.gap, meter)?;
                return anchored(x, &r, options, overlaps, (pin, at), recentre, meter);
            }
            if let Some(Some(j)) = carrier {
                // The others make room for the carrier, which keeps its place.
                let at = x[j];
                let mut x = x;
                let overlaps = if changed {
                    make_room(&mut x, &r, options.gap, meter)?
                } else {
                    0
                };
                return anchored(x, &r, options, overlaps, (j, at), recentre, meter);
            }
            if carrying {
                // Children that are or hold an anchor stay where they started, the first anchor's holder first.
                let mut pins: Vec<usize> = Vec::new();
                for &a in &previous.anchors {
                    let mut at = Some(a);
                    while let Some(n) = at {
                        if let Some(j) = members.iter().position(|&m| m == n) {
                            if !pins.contains(&j) {
                                pins.push(j);
                            }
                            break;
                        }
                        at = h.parent[n];
                    }
                }
                let before = pins.first().map(|&j| x[j]);
                // Children carried from another partition (#239): the forces gather them from their places, then the
                // separation; the container is centred again and its parent places it by the shift, so that they keep
                // their absolute places as far as the forces let them (the top level stays centred on the origin).
                let mut x = x;
                // Members carried from places far apart would keep that distance and the disc would hold them (#750):
                // drawn together about the first pin (which stays) or the centre, down to `LOOSE_CARRY` times the
                // radius of the area they need; the forces and the separation spread them as far as they must.
                let pivot = pins.first().map_or_else(|| centre(&x, &r), |&j| x[j]);
                let reach = x
                    .iter()
                    .zip(&r)
                    .map(|(p, ri)| ((p.0 - pivot.0).powi(2) + (p.1 - pivot.1).powi(2)).sqrt() + ri)
                    .fold(0., f64::max);
                let need = r
                    .iter()
                    .map(|ri| (ri + options.gap / 2.).powi(2))
                    .sum::<f64>()
                    .sqrt();
                if reach > LOOSE_CARRY * need {
                    let s = LOOSE_CARRY * need / reach;
                    for p in &mut x {
                        p.0 = pivot.0 + (p.0 - pivot.0) * s;
                        p.1 = pivot.1 + (p.1 - pivot.1) * s;
                    }
                }
                let alpha = if members.iter().any(|&m| {
                    previous.carried.contains(&m) && continuation::made_now(h, previous, m)
                }) {
                    CLUSTER_ALPHA
                } else {
                    CARRY_ALPHA
                };
                if !simulate_held(&mut x, &r, &links, options, alpha, &pins, meter) {
                    return None;
                }
                let mut overlaps = separate(&mut x, &r, options.gap, meter)?;
                if in_rows(members, &local, &mut x, &r, options) {
                    if !meter.spend(k as u64) {
                        return None;
                    }
                    overlaps = separate(&mut x, &r, options.gap, meter)?;
                }
                if let (Some(at), Some(&pin)) = (before, pins.first()) {
                    return anchored(x, &r, options, overlaps, (pin, at), recentre, meter);
                }
                return in_place(x, &r, options, overlaps, recentre, meter);
            }
            if !changed {
                // Kept as it was: only the radius is measured again (it may have been set by a host before).
                let reach = x
                    .iter()
                    .zip(&r)
                    .map(|(p, ri)| (p.0 * p.0 + p.1 * p.1).sqrt() + ri)
                    .fold(0., f64::max);
                return Some(Arrangement {
                    positions: x,
                    radius: previous.kept_radius(container, reach + options.padding),
                    overlaps: 0,
                    shift: (0., 0.),
                    filled: None,
                });
            }
            if previous.bounded {
                // Bounded settle (#907): the children that kept their radius stay; the others settle among them.
                let mut x = x;
                let pinned: Vec<bool> = members
                    .iter()
                    .enumerate()
                    .map(|(j, m)| {
                        !previous.anew.contains(m)
                            && (r[j] - previous.radius[*m]).abs() <= SAME_RADIUS
                    })
                    .collect();
                let mut overlaps = 0;
                if pinned.iter().any(|p| !p) {
                    let held: Vec<usize> = (0..k).filter(|&j| pinned[j]).collect();
                    let short = OverviewOptions {
                        ticks: options.ticks.min(BOUNDED_TICKS),
                        ..options.clone()
                    };
                    if !simulate_held(&mut x, &r, &links, &short, SETTLE_ALPHA, &held, meter) {
                        return None;
                    }
                    overlaps = separate_pinned(&mut x, &r, options.gap, &pinned, meter)?;
                    if overlaps > 0 {
                        overlaps = separate(&mut x, &r, options.gap, meter)?;
                    }
                }
                return in_place(
                    x,
                    &r,
                    options,
                    overlaps,
                    container != Container::Root,
                    meter,
                );
            }
            if previous.settle {
                // The forces settle the container again, from where its children are.
                x
            } else {
                // A child changed its radius: the others make room, and nothing else moves (no forces, no new centre), so
                // that a change the user made does not shift what is around it more than it must.
                let mut x = x;
                let overlaps = make_room(&mut x, &r, options.gap, meter)?;
                let reach = x
                    .iter()
                    .zip(&r)
                    .map(|(p, ri)| (p.0 * p.0 + p.1 * p.1).sqrt() + ri)
                    .fold(0., f64::max);
                return Some(Arrangement {
                    positions: x,
                    radius: reach + options.padding,
                    overlaps,
                    shift: (0., 0.),
                    filled: None,
                });
            }
        }
        None => spiral(&r, &links, options.gap),
    };
    let alpha = if start.is_some() { SETTLE_ALPHA } else { 1. };
    if !simulate_held(&mut x, &r, &links, options, alpha, &[], meter) {
        return None;
    }
    let mut overlaps = separate(&mut x, &r, options.gap, meter)?;
    if in_rows(members, &local, &mut x, &r, options) {
        if !meter.spend(k as u64) {
            return None;
        }
        overlaps = separate(&mut x, &r, options.gap, meter)?;
    }
    // Centre the disc on (nearly) the smallest circle around the children, and take the radius that holds them.
    let (cx, cy) = enclosing_centre(&x, &r, meter)?;
    for p in &mut x {
        p.0 -= cx;
        p.1 -= cy;
    }
    let reach = x
        .iter()
        .zip(&r)
        .map(|(p, ri)| (p.0 * p.0 + p.1 * p.1).sqrt() + ri)
        .fold(0., f64::max);
    Some(Arrangement {
        positions: x,
        radius: reach + options.padding,
        overlaps,
        shift: (0., 0.),
        filled: None,
    })
}

/// Provisional (#211): what a container not arranged within the work budget gets instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fallback {
    /// The same as `arrange` (a container of at most one child costs nothing to arrange).
    Same,
    /// The unchanged arrangement of a continuation, kept as it was (as `arrange` keeps it).
    Kept,
    /// The children packed in rows (`packed`).
    Packed,
}

/// Provisional (#211): the arrangement of a container that the work budget left out, without forces and not budgeted
/// (`O(k log k)`): with at most one child as `arrange`; an unchanged container of a continuation as it was, with the
/// children the user moved at their new places when they overlap nothing there; any other with its children packed in
/// rows (`packed`). No overlaps, every child inside the container's disc.
pub fn fallback(
    h: &Hierarchy,
    container: Container,
    radius: &[f64],
    options: &OverviewOptions,
    start: Option<&Previous>,
) -> (Arrangement, Fallback) {
    let members = h.members(container);
    let k = members.len();
    if k <= 1 {
        return (
            arrange(h, container, radius, options, start),
            Fallback::Same,
        );
    }
    let r: Vec<f64> = members.iter().map(|&m| radius[m]).collect();
    let start = start.filter(|p| members.iter().any(|m| !p.anew.contains(m)));
    // Kept as it was, with the children the user moved (`Previous::moved`) put where they were put, if that overlaps
    // nothing; the container is not centred again, so the moved nodes keep their absolute places. Else packed.
    let kept = start
        .filter(|previous| !changed_in(previous, container, members, radius))
        .and_then(|previous| {
            let origin = match container {
                Container::Root => (0., 0.),
                Container::Node(c) => previous.centre[c],
            };
            let x: Vec<(f64, f64)> = members
                .iter()
                .map(|&m| {
                    let at = previous.moved.get(&m).unwrap_or(&previous.centre[m]);
                    (at.0 - origin.0, at.1 - origin.1)
                })
                .collect();
            let moved: Vec<usize> = (0..k)
                .filter(|&j| previous.moved.contains_key(&members[j]))
                .collect();
            let clear = moved.iter().all(|&j| {
                (0..k).all(|i| {
                    i == j || {
                        let (dx, dy) = (x[i].0 - x[j].0, x[i].1 - x[j].1);
                        (dx * dx + dy * dy).sqrt() >= r[i] + r[j] + options.gap
                    }
                })
            });
            clear.then_some(x)
        });
    let (x, kind) = match kept {
        Some(x) => (x, Fallback::Kept),
        None => {
            let local: BTreeMap<usize, usize> =
                members.iter().enumerate().map(|(i, &m)| (m, i)).collect();
            let links: Vec<(usize, usize, f64)> = h
                .container_links(container)
                .iter()
                .map(|&(a, b, w)| (local[&a], local[&b], w))
                .collect();
            (packed(&r, &links, options.gap), Fallback::Packed)
        }
    };
    let reach = x
        .iter()
        .zip(&r)
        .map(|(p, ri)| (p.0 * p.0 + p.1 * p.1).sqrt() + ri)
        .fold(0., f64::max);
    // Kept with no child moved: the radius as `arrange` keeps it.
    let radius = match start {
        Some(previous)
            if kind == Fallback::Kept
                && !members.iter().any(|m| previous.moved.contains_key(m)) =>
        {
            previous.kept_radius(container, reach + options.padding)
        }
        _ => reach + options.padding,
    };
    (
        Arrangement {
            positions: x,
            radius,
            overlaps: 0,
            shift: (0., 0.),
            filled: None,
        },
        kind,
    )
}

/// The children in rows, centred on the origin: in the order of `walk_order` (linked children side by side), each in a
/// square of its diameter and a little more than the gap, the rows as high as their largest square and about as wide as
/// the squares' total area is square. The squares do not overlap, so neither do the discs (with the gap).
fn packed(r: &[f64], links: &[(usize, usize, f64)], gap: f64) -> Vec<(f64, f64)> {
    let side = |i: usize| 2. * r[i] + gap * 1.01;
    let order = walk_order(r.len(), links);
    let width = order.iter().map(|&i| side(i) * side(i)).sum::<f64>().sqrt();
    let mut x = vec![(0., 0.); r.len()];
    let mut row: Vec<usize> = Vec::new();
    let (mut along, mut top) = (0., 0.);
    let (mut left, mut right, mut bottom) = (f64::INFINITY, f64::NEG_INFINITY, 0f64);
    let mut flush = |row: &mut Vec<usize>, top: &mut f64, x: &mut [(f64, f64)]| {
        let height = row.iter().map(|&i| side(i)).fold(0., f64::max);
        let mut at = 0.;
        for &i in row.iter() {
            x[i] = (at + side(i) / 2., *top + height / 2.);
            left = left.min(at);
            at += side(i);
            right = right.max(at);
        }
        *top += height;
        bottom = bottom.max(*top);
        row.clear();
    };
    for &i in &order {
        if !row.is_empty() && along + side(i) > width {
            flush(&mut row, &mut top, &mut x);
            along = 0.;
        }
        row.push(i);
        along += side(i);
    }
    flush(&mut row, &mut top, &mut x);
    let (cx, cy) = ((left + right) / 2., bottom / 2.);
    for p in &mut x {
        p.0 -= cx;
        p.1 -= cy;
    }
    x
}

/// Places the children without a previous place (`placed` false) among those with one, in the container's frame. One
/// linked to placed children goes to their centre (weighted by the links); more than one at the same strongest neighbour
/// spread on a spiral about it. One without such a link goes outside what is there, and those linked to it follow it. The
/// caller removes the overlaps.
fn place_anew(
    x: &mut [(f64, f64)],
    placed: &[bool],
    r: &[f64],
    links: &[(usize, usize, f64)],
    gap: f64,
) {
    if !placed.contains(&false) {
        return;
    }
    let k = x.len();
    let mut adjacent: Vec<Vec<(usize, f64)>> = vec![Vec::new(); k];
    for &(a, b, w) in links {
        adjacent[a].push((b, w));
        adjacent[b].push((a, w));
    }
    let golden = std::f64::consts::PI * (3. - 5f64.sqrt());
    let mut done = placed.to_vec();
    let mut queue: std::collections::VecDeque<usize> = (0..k)
        .filter(|&j| !done[j] && adjacent[j].iter().any(|&(i, _)| done[i]))
        .collect();
    // Per strongest neighbour, how many were put about it and the area they take.
    let mut piles: BTreeMap<usize, (usize, f64)> = BTreeMap::new();
    // The area of the disc about the origin that holds what was there, which those without a link go round.
    let reach = (0..k)
        .filter(|&j| placed[j])
        .map(|j| (x[j].0 * x[j].0 + x[j].1 * x[j].1).sqrt() + r[j])
        .fold(0., f64::max);
    let (mut outer, mut outside) = (reach * reach, 0usize);
    let mut next = 0;
    loop {
        while let Some(j) = queue.pop_front() {
            if done[j] {
                continue;
            }
            let (mut sx, mut sy, mut weight) = (0., 0., 0.);
            let mut strongest: Option<(usize, f64)> = None;
            for &(i, w) in adjacent[j].iter().filter(|&&(i, _)| done[i]) {
                sx += x[i].0 * w;
                sy += x[i].1 * w;
                weight += w;
                if strongest.is_none_or(|(s, most)| w > most || (w == most && i < s)) {
                    strongest = Some((i, w));
                }
            }
            let Some((anchor, _)) = strongest else {
                continue;
            };
            let pile = piles.entry(anchor).or_default();
            let distance = pile.1.sqrt() * 1.2;
            let angle = pile.0 as f64 * golden;
            x[j] = (
                sx / weight + distance * angle.p_cos(),
                sy / weight + distance * angle.p_sin(),
            );
            *pile = (pile.0 + 1, pile.1 + (r[j] + gap) * (r[j] + gap));
            done[j] = true;
            queue.extend(adjacent[j].iter().map(|&(i, _)| i).filter(|&i| !done[i]));
        }
        while next < k && done[next] {
            next += 1;
        }
        if next == k {
            break;
        }
        let j = next;
        outer += (r[j] + gap) * (r[j] + gap);
        let distance = (outer.sqrt() * 1.2).max(reach + r[j] + gap);
        let angle = outside as f64 * golden;
        x[j] = (distance * angle.p_cos(), distance * angle.p_sin());
        outside += 1;
        done[j] = true;
        queue.extend(adjacent[j].iter().map(|&(i, _)| i).filter(|&i| !done[i]));
    }
}

/// Start positions on a phyllotaxis spiral (as d3-force places nodes without a position), each child at the distance that
/// leaves the area of the discs before it free, in the order of a breadth-first walk over the links from the most linked
/// child (ties: the smaller index); unlinked children follow in index order.
fn spiral(r: &[f64], links: &[(usize, usize, f64)], gap: f64) -> Vec<(f64, f64)> {
    let k = r.len();
    let order = walk_order(k, links);
    let golden = std::f64::consts::PI * (3. - 5f64.sqrt());
    let mut x = vec![(0., 0.); k];
    let mut area = 0.;
    for (slot, &i) in order.iter().enumerate() {
        let size = r[i] + gap;
        area += size * size;
        let distance = area.sqrt() * 1.2;
        let angle = slot as f64 * golden;
        x[i] = (distance * angle.p_cos(), distance * angle.p_sin());
    }
    x
}

/// The order of a breadth-first walk over the links from the most linked child (ties: the smaller index); unlinked
/// children follow in index order.
fn walk_order(k: usize, links: &[(usize, usize, f64)]) -> Vec<usize> {
    let mut adjacent: Vec<Vec<usize>> = vec![Vec::new(); k];
    let mut weight = vec![0f64; k];
    for &(a, b, w) in links {
        adjacent[a].push(b);
        adjacent[b].push(a);
        weight[a] += w;
        weight[b] += w;
    }
    let mut seeds: Vec<usize> = (0..k).collect();
    seeds.stable_sort_by(|a, b| weight[*b].total_cmp(&weight[*a]).then(a.cmp(b)));
    let mut order = Vec::with_capacity(k);
    let mut seen = vec![false; k];
    for seed in seeds {
        if seen[seed] {
            continue;
        }
        seen[seed] = true;
        let mut queue = std::collections::VecDeque::from([seed]);
        while let Some(i) = queue.pop_front() {
            order.push(i);
            for &j in &adjacent[i] {
                if !seen[j] {
                    seen[j] = true;
                    queue.push_back(j);
                }
            }
        }
    }
    order
}

/// The force simulation of `arrange`, with one child (`held`) kept where it is, as d3-force's fixed positions: it pushes
/// and pulls the others but does not move. False when the meter stops it (counted per tick: the links, the Barnes–Hut
/// tree and gravity per child, and the pairs the collision examines).
fn simulate_held(
    x: &mut [(f64, f64)],
    r: &[f64],
    links: &[(usize, usize, f64)],
    options: &OverviewOptions,
    start_alpha: f64,
    held: &[usize],
    meter: &mut dyn Meter,
) -> bool {
    let pins: Vec<(usize, (f64, f64))> = held.iter().map(|&h| (h, x[h])).collect();
    let k = x.len();
    let ticks = options.ticks.max(1);
    let mut degree = vec![0f64; k];
    for &(a, b, w) in links {
        degree[a] += w;
        degree[b] += w;
    }
    // A disc repels by its area, so a large cluster keeps more room around it.
    let mass: Vec<f64> = r.iter().map(|ri| (ri + options.gap).powi(2)).collect();
    let mut v = vec![(0f64, 0f64); k];
    let decay = 1. - 0.001f64.p_powf(1. / ticks as f64);
    let mut alpha = start_alpha;
    for _ in 0..ticks {
        alpha -= alpha * decay;
        // Springs, d3's link force: the rest length leaves the gap between the discs, the strength is the share of the
        // link in the smaller end's links, and the move is biased towards the end with fewer links.
        for &(a, b, w) in links {
            let dx = x[b].0 + v[b].0 - x[a].0 - v[a].0;
            let dy = x[b].1 + v[b].1 - x[a].1 - v[a].1;
            let l = (dx * dx + dy * dy).sqrt();
            if l == 0. {
                continue;
            }
            let rest = r[a] + r[b] + 2. * options.gap;
            let strength = (w / degree[a].min(degree[b])).min(1.);
            let f = (l - rest) / l * alpha * strength;
            let (fx, fy) = (dx * f, dy * f);
            let bias = degree[a] / (degree[a] + degree[b]);
            v[b].0 -= fx * bias;
            v[b].1 -= fy * bias;
            v[a].0 += fx * (1. - bias);
            v[a].1 += fy * (1. - bias);
        }
        // Many-body repulsion, and gravity towards the centre.
        let tree = QuadTree::new_weighted(x, &mass);
        let mut stack = Vec::new();
        for i in 0..k {
            let (fx, fy) = tree.force_with(x, i, -options.charge * alpha, &mut stack);
            v[i].0 += fx - x[i].0 * options.gravity * alpha;
            v[i].1 += fy - x[i].1 * options.gravity * alpha;
        }
        let (_, examined) = collide(x, &mut v, r, options.gap, COLLIDE_STRENGTH);
        if !meter.spend(links.len() as u64 + k as u64 * tree_units(k) + examined) {
            return false;
        }
        for i in 0..k {
            v[i].0 *= 1. - VELOCITY_DECAY;
            v[i].1 *= 1. - VELOCITY_DECAY;
            x[i].0 += v[i].0;
            x[i].1 += v[i].1;
        }
        for &(h, at) in &pins {
            x[h] = at;
            v[h] = (0., 0.);
        }
    }
    true
}

/// Pushes overlapping discs (with the gap) apart on the predicted positions `x + v`: each pair loses `strength` of its
/// overlap along the line between the centres, the smaller disc moving more. Candidates come from a sweep over the discs
/// sorted by their left edge. Returns the number of overlapping pairs found, and of the pairs examined.
fn collide(
    x: &[(f64, f64)],
    v: &mut [(f64, f64)],
    r: &[f64],
    gap: f64,
    strength: f64,
) -> (usize, u64) {
    let k = x.len();
    let p: Vec<(f64, f64)> = (0..k).map(|i| (x[i].0 + v[i].0, x[i].1 + v[i].1)).collect();
    let mut order: Vec<usize> = (0..k).collect();
    order.stable_sort_by(|a, b| {
        (p[*a].0 - r[*a])
            .total_cmp(&(p[*b].0 - r[*b]))
            .then(a.cmp(b))
    });
    let mut found = 0;
    let mut examined = 0u64;
    for (s, &i) in order.iter().enumerate() {
        let right = p[i].0 + r[i] + gap;
        for &j in &order[s + 1..] {
            if p[j].0 - r[j] >= right {
                break;
            }
            examined += 1;
            let (dx, dy) = (p[j].0 - p[i].0, p[j].1 - p[i].1);
            let reach = r[i] + r[j] + gap;
            let l2 = dx * dx + dy * dy;
            if l2 >= reach * reach {
                continue;
            }
            found += 1;
            let l = l2.sqrt();
            // Coincident centres part along a fixed direction that depends only on the pair.
            let (ux, uy) = if l > 1e-9 {
                (dx / l, dy / l)
            } else {
                let angle = (i.min(j) * 31 + i.max(j) * 17) as f64;
                (angle.p_cos(), angle.p_sin())
            };
            let overlap = (reach - l) * strength;
            let (mi, mj) = (r[i] * r[i], r[j] * r[j]);
            let (si, sj) = (mj / (mi + mj), mi / (mi + mj));
            v[i].0 -= ux * overlap * si;
            v[i].1 -= uy * overlap * si;
            v[j].0 += ux * overlap * sj;
            v[j].1 += uy * overlap * sj;
        }
    }
    (found, examined)
}

/// Rounds of full collision steps until no discs overlap. When a stretch of `STRETCH_EVERY` rounds leaves overlaps (a dense
/// pack relaxes slowly pair by pair), the positions are stretched by `STRETCH` about their centre, which lengthens every
/// distance; so the separation ends, after at most `SEPARATION_ROUNDS` rounds. Returns the overlapping pairs left.
fn separate(x: &mut [(f64, f64)], r: &[f64], gap: f64, meter: &mut dyn Meter) -> Option<usize> {
    let k = x.len();
    for round in 0..SEPARATION_ROUNDS {
        let mut v = vec![(0f64, 0f64); k];
        // A little more than the gap, so that rounding does not leave touching discs counted as overlaps.
        let (found, examined) = collide(x, &mut v, r, gap * 1.01, 1.);
        if !meter.spend(k as u64 + examined) {
            return None;
        }
        if found == 0 {
            return Some(0);
        }
        for i in 0..k {
            x[i].0 += v[i].0;
            x[i].1 += v[i].1;
        }
        if round % STRETCH_EVERY == STRETCH_EVERY - 1 {
            let (cx, cy) = centre(x, r);
            for p in x.iter_mut() {
                p.0 = cx + (p.0 - cx) * STRETCH;
                p.1 = cy + (p.1 - cy) * STRETCH;
            }
        }
    }
    let mut v = vec![(0f64, 0f64); k];
    let (found, examined) = collide(x, &mut v, r, gap, 0.);
    meter.spend(k as u64 + examined).then_some(found)
}

/// `separate` for a container in a bounded settle (#907): the children marked `pinned` do not move, the others make room.
/// Returns the overlapping pairs left (the caller separates all children then).
fn separate_pinned(
    x: &mut [(f64, f64)],
    r: &[f64],
    gap: f64,
    pinned: &[bool],
    meter: &mut dyn Meter,
) -> Option<usize> {
    let k = x.len();
    for _ in 0..SEPARATION_ROUNDS {
        let mut v = vec![(0f64, 0f64); k];
        let (found, examined) = collide(x, &mut v, r, gap * 1.01, 1.);
        if !meter.spend(k as u64 + examined) {
            return None;
        }
        if found == 0 {
            return Some(0);
        }
        for i in 0..k {
            if !pinned[i] {
                x[i].0 += v[i].0 * 2.;
                x[i].1 += v[i].1 * 2.;
            }
        }
    }
    let mut v = vec![(0f64, 0f64); k];
    let (found, examined) = collide(x, &mut v, r, gap, 0.);
    meter.spend(k as u64 + examined).then_some(found)
}

/// The rounds of the approximation of the smallest enclosing circle.
const ENCLOSING_ROUNDS: usize = 256;

/// Nearly the centre of the smallest circle around the discs: from the weighted centre, each round moves the centre a
/// shrinking share (1 / (round + 2)) of the way to the farthest point of the disc that reaches farthest (Bădoiu and
/// Clarkson, "Smaller core-sets for balls", SODA 2003, for points; the farthest point of a disc stands for the disc).
/// Only the centre is approximate: the radius is always measured from it, so every disc is held.
fn enclosing_centre(x: &[(f64, f64)], r: &[f64], meter: &mut dyn Meter) -> Option<(f64, f64)> {
    let mut c = centre(x, r);
    let reach =
        |c: (f64, f64), i: usize| ((x[i].0 - c.0).powi(2) + (x[i].1 - c.1).powi(2)).sqrt() + r[i];
    let worst = |c: (f64, f64)| (0..x.len()).map(|i| reach(c, i)).fold(0., f64::max);
    let (mut best, mut best_reach) = (c, worst(c));
    for round in 0..ENCLOSING_ROUNDS {
        if !meter.spend(2 * x.len() as u64) {
            return None;
        }
        let far = (0..x.len())
            .max_by(|&a, &b| reach(c, a).total_cmp(&reach(c, b)).then(b.cmp(&a)))
            .unwrap();
        let (dx, dy) = (x[far].0 - c.0, x[far].1 - c.1);
        let l = (dx * dx + dy * dy).sqrt();
        if l < 1e-12 {
            break;
        }
        // The point of the farthest disc farthest from the centre.
        let point = (x[far].0 + dx / l * r[far], x[far].1 + dy / l * r[far]);
        let step = 1. / (round as f64 + 2.);
        c = (c.0 + (point.0 - c.0) * step, c.1 + (point.1 - c.1) * step);
        let w = worst(c);
        if w < best_reach {
            (best, best_reach) = (c, w);
        }
    }
    Some(best)
}

/// Removes the overlaps of discs that start from their previous places, moving them as little as it can: rounds of
/// full collision steps without any other force (the larger disc of a pair moves less), up to `SEPARATION_ROUNDS`; only
/// if that does not end it, `separate` (which may stretch) finishes. Returns the overlapping pairs left.
fn make_room(x: &mut [(f64, f64)], r: &[f64], gap: f64, meter: &mut dyn Meter) -> Option<usize> {
    let k = x.len();
    for _ in 0..SEPARATION_ROUNDS {
        let mut v = vec![(0f64, 0f64); k];
        let (found, examined) = collide(x, &mut v, r, gap * 1.01, 1.);
        if !meter.spend(k as u64 + examined) {
            return None;
        }
        if found == 0 {
            return Some(0);
        }
        for i in 0..k {
            x[i].0 += v[i].0;
            x[i].1 += v[i].1;
        }
    }
    separate(x, r, gap, meter)
}

/// The centre of discs weighted by their area.
fn centre(x: &[(f64, f64)], r: &[f64]) -> (f64, f64) {
    let mass: f64 = r.iter().map(|ri| ri * ri).sum();
    (
        x.iter().zip(r).map(|(p, ri)| p.0 * ri * ri).sum::<f64>() / mass,
        x.iter().zip(r).map(|(p, ri)| p.1 * ri * ri).sum::<f64>() / mass,
    )
}

/// The overview of a whole graph: every node's centre and radius in one frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Overview {
    pub x: Vec<f64>,
    pub y: Vec<f64>,
    pub radius: Vec<f64>,
    /// The radius of the root's disc, which is centred on the origin.
    pub root_radius: f64,
    /// Overlapping pairs left over all containers (normally 0).
    pub overlaps: usize,
}

/// Places every container's frame: the root's children at their arranged positions, every other node at its container's
/// centre plus its arranged position. `arrangements` holds one entry per container of `levels` (in any order).
pub fn assemble(
    h: &Hierarchy,
    arrangements: &BTreeMap<Container, Arrangement>,
    options: &OverviewOptions,
    hints: &OverviewHints,
) -> Overview {
    let n = h.ids.len();
    let mut x = vec![0f64; n];
    let mut y = vec![0f64; n];
    let radius = radii(h, arrangements, options, hints);
    let mut stack: Vec<(Container, (f64, f64))> = vec![(Container::Root, (0., 0.))];
    while let Some((container, origin)) = stack.pop() {
        let Some(arrangement) = arrangements.get(&container) else {
            continue;
        };
        for (&m, p) in h.members(container).iter().zip(&arrangement.positions) {
            x[m] = origin.0 + p.0;
            y[m] = origin.1 + p.1;
            if !h.children[m].is_empty() {
                stack.push((Container::Node(m), (x[m], y[m])));
            }
        }
    }
    Overview {
        x,
        y,
        radius,
        root_radius: arrangements.get(&Container::Root).map_or(0., |a| a.radius),
        overlaps: arrangements.values().map(|a| a.overlaps).sum(),
    }
}

/// The radii the containers of one level need from the levels below: leaves have the leaf radius, containers the radius
/// of their arrangement, and a node with a radius in `hints` that radius.
pub fn radii(
    h: &Hierarchy,
    arrangements: &BTreeMap<Container, Arrangement>,
    options: &OverviewOptions,
    hints: &OverviewHints,
) -> Vec<f64> {
    let mut radius = vec![options.node_radius; h.ids.len()];
    for (container, arrangement) in arrangements {
        if let Container::Node(i) = container {
            radius[*i] = arrangement.radius;
        }
    }
    for (&i, &r) in &hints.radius {
        radius[i] = r;
    }
    radius
}

/// The whole overview, serially. A host that runs the jobs of one level in parallel gets the same result.
pub fn overview(
    graph: &Graph,
    options: &OverviewOptions,
    hints: &OverviewHints,
) -> (Hierarchy, Overview) {
    let h = with_communities_where(
        hierarchy(graph),
        options.communities,
        &Hubs::default(),
        &options.detection,
        &|_| true,
        &mut Budget::unlimited(),
    )
    .unwrap_or_else(|_| hierarchy(graph));
    let mut arrangements = BTreeMap::new();
    let mut hints = hints.clone();
    for level in levels(&h) {
        let radius = radii(&h, &arrangements, options, &hints);
        for &container in &level {
            let start = hints.start.as_ref();
            arrangements.insert(container, arrange(&h, container, &radius, options, start));
        }
        carry_shifts(&mut hints, &level, &arrangements);
    }
    let hints = &hints;
    let result = assemble(&h, &arrangements, options, hints);
    (h, result)
}

/// Provisional (#236, ADR 0018 addendum of 2026-11-28): how well each container of a hierarchy holds its edges, and the
/// modularity of the partition at each depth.
///
/// The edges are the hierarchy's resolved edges (`Hierarchy::edges`: unresolved edges are not in it), undirected, each
/// counting its weight (`Hierarchy::weights`, `Edge::weight`, 1 when left out); parallel edges count each. A container's
/// *block* is the container node itself and everything below it. At depth `d` the nodes form the partition whose blocks
/// are the blocks of the nodes at depth `d` (top-level nodes have depth 0), with every node above depth `d` a block of
/// its own; the root (all nodes, one block) is depth -1.
///
/// With `m` the sum of all weights, `in(B)` the weight of the edges with both ends in block `B` (a self-loop counts once)
/// and `deg(B)` the sum of the weights of the edge ends in `B` (a self-loop counts twice, so `deg(B) = 2 in(B) + cut(B)`):
///
/// - `inner = in(B)`, `touching = deg(B) - in(B)` (edges with at least one end in `B`), `share = inner / touching` (0
///   when no edge touches the block),
/// - `modularity = in(B) / m - (deg(B) / 2m)^2`, the block's term of the modularity at its depth (Newman and Girvan),
/// - per depth `d`: `Q_d`, the sum of the terms of all blocks of its partition (containers, leaves at depth `d` and the
///   nodes above it as their own blocks), summed in node index order.
///
/// An edge between a container and a node below it lies inside the container's block (not inside the child's). With
/// `m = 0` every share and modularity is 0. The counts are exact (`u64`); the quotients are computed in the same order
/// on every target, so the numbers are the same natively and in WASM.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ContainerStats {
    /// The sum of the weights of all edges (`m`).
    pub weight: u64,
    /// The root first, then every node with children in index order.
    pub containers: Vec<Container>,
    /// Each container's depth: -1 for the root, 0 for a top-level node.
    pub depth: Vec<i64>,
    pub inner: Vec<u64>,
    pub touching: Vec<u64>,
    pub share: Vec<f64>,
    pub modularity: Vec<f64>,
    /// `Q_d` for every depth from 0 to the deepest container's (empty without containers below the root).
    pub depth_modularity: Vec<f64>,
}

/// The `ContainerStats` of a hierarchy.
pub fn container_stats(h: &Hierarchy) -> ContainerStats {
    let n = h.ids.len();
    let depth: Vec<usize> = (0..n)
        .map(|i| {
            let (mut d, mut at) = (0usize, h.parent[i]);
            while let Some(p) = at {
                d += 1;
                at = h.parent[p];
            }
            d
        })
        .collect();
    // Per node: its block's inner weight and degree, and its own self-loops and degree (as a block of its own).
    let (mut inner, mut deg) = (vec![0u64; n], vec![0u64; n]);
    let (mut loops, mut own) = (vec![0u64; n], vec![0u64; n]);
    let mut m = 0u64;
    for (&(a, b), &w) in h.edges.iter().zip(&h.weights) {
        // The weights are `Edge::count()` (a `u32` at most) as `f64`, so whole numbers: the cast is exact.
        debug_assert!(
            w.fract() == 0.0 && w >= 0.0,
            "edge weight {w} is not a count"
        );
        let w = w as u64;
        m += w;
        own[a] += w;
        own[b] += w;
        if a == b {
            loops[a] += w;
        }
        for end in [a, b] {
            let mut at = Some(end);
            while let Some(x) = at {
                deg[x] += w;
                at = h.parent[x];
            }
        }
        // The lowest block holding both ends (a node is its own ancestor), if any below the root.
        let (mut u, mut v) = (a, b);
        while depth[u] > depth[v] {
            u = h.parent[u].unwrap();
        }
        while depth[v] > depth[u] {
            v = h.parent[v].unwrap();
        }
        let mut common = Some(u);
        while u != v {
            match (h.parent[u], h.parent[v]) {
                (Some(p), Some(q)) => {
                    u = p;
                    v = q;
                    common = Some(p);
                }
                _ => {
                    common = None;
                    break;
                }
            }
        }
        while let Some(x) = common {
            inner[x] += w;
            common = h.parent[x];
        }
    }
    let term = |i: u64, d: u64| -> f64 {
        if m == 0 {
            return 0.;
        }
        let mf = m as f64;
        let q = d as f64 / (2. * mf);
        i as f64 / mf - q * q
    };
    let share = |i: u64, t: u64| if t == 0 { 0. } else { i as f64 / t as f64 };
    let mut s = ContainerStats {
        weight: m,
        ..ContainerStats::default()
    };
    let push = |s: &mut ContainerStats, c: Container, d: i64, i: u64, dg: u64| {
        let t = dg - i;
        s.containers.push(c);
        s.depth.push(d);
        s.inner.push(i);
        s.touching.push(t);
        s.share.push(share(i, t));
        s.modularity.push(term(i, dg));
    };
    push(&mut s, Container::Root, -1, m, 2 * m);
    let mut deepest: Option<usize> = None;
    for i in 0..n {
        if !h.children[i].is_empty() {
            push(
                &mut s,
                Container::Node(i),
                depth[i] as i64,
                inner[i],
                deg[i],
            );
            deepest = Some(deepest.map_or(depth[i], |d| d.max(depth[i])));
        }
    }
    if let Some(deepest) = deepest {
        s.depth_modularity = (0..=deepest)
            .map(|k| {
                let mut q = 0.;
                for i in 0..n {
                    if depth[i] == k {
                        q += term(inner[i], deg[i]);
                    } else if depth[i] < k {
                        q += term(loops[i], own[i]);
                    }
                }
                q
            })
            .collect();
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use arqlet_model::{Edge, Node};

    fn node(id: &str, parent: Option<&str>) -> Node {
        Node {
            apex: Default::default(),
            points: None,
            id: id.into(),
            kind: "n".into(),
            label: id.into(),
            parent_id: parent.map(Into::into),
            shape: Default::default(),
        }
    }

    fn edge(id: &str, s: &str, t: Option<&str>) -> Edge {
        Edge {
            id: id.into(),
            kind: "e".into(),
            source: s.into(),
            target: t.map(Into::into),
            weight: None,
        }
    }

    fn graph(nodes: Vec<Node>, edges: Vec<Edge>) -> Graph {
        let mut g: Graph = serde_json::from_str(r#"{"nodes":[],"edges":[]}"#).unwrap();
        g.nodes = nodes.into();
        g.edges = edges.into();
        g
    }

    /// A flat container of `n` members with `m` seeded random links (pairs once, smaller first).
    fn random_links(n: usize, m: usize) -> Vec<(usize, usize, f64)> {
        let mut state = 7u64;
        let mut next = |bound: usize| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((state >> 33) as usize) % bound
        };
        let mut seen = std::collections::BTreeSet::new();
        while seen.len() < m {
            let (a, b) = (next(n), next(n));
            if a != b {
                seen.insert((a.min(b), a.max(b)));
            }
        }
        seen.into_iter().map(|(a, b)| (a, b, 1.)).collect()
    }

    fn clusters_of(
        n: usize,
        links: &[(usize, usize, f64)],
        max_links: Option<usize>,
    ) -> ContainerClusters {
        let ids: Vec<String> = (0..n).map(|k| format!("m{k:03}")).collect();
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        let detection = Detection {
            max_links,
            ..Detection::default()
        };
        match container_clusters(
            "#",
            Container::Root,
            &refs,
            links.to_vec(),
            &Hubs::default(),
            &detection,
            &|_| false,
            &mut Budget::unlimited(),
        )
        .unwrap()
        {
            ContainerOutcome::Clusters(made) => made,
            _ => panic!("clusters expected"),
        }
    }

    fn clusters_with(
        n: usize,
        links: &[(usize, usize, f64)],
        detection: &Detection,
        hubs: &Hubs,
    ) -> ContainerClusters {
        let ids: Vec<String> = (0..n).map(|k| format!("m{k:03}")).collect();
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        match container_clusters(
            "#",
            Container::Root,
            &refs,
            links.to_vec(),
            hubs,
            detection,
            &|_| false,
            &mut Budget::unlimited(),
        )
        .unwrap()
        {
            ContainerOutcome::Clusters(made) => made,
            _ => panic!("clusters expected"),
        }
    }

    fn well_formed(made: &ContainerClusters) {
        let ids: std::collections::BTreeSet<&String> =
            made.clusters.iter().map(|(id, _)| id).collect();
        assert_eq!(ids.len(), made.clusters.len(), "ids are unique");
        for (k, (_, under)) in made.clusters.iter().enumerate() {
            assert!(under.is_none_or(|u| u < k), "parents come first");
        }
        for m in made.member.iter().flatten() {
            assert!(*m < made.clusters.len());
        }
    }

    #[test]
    fn a_clique_a_star_and_loops_terminate_and_stay_well_formed_under_a_small_limit() {
        let detection = Detection {
            max_links: Some(10),
            ..Detection::default()
        };
        // A clique cannot be divided by modularity into anything smaller that holds fewer links than it: no panic, no loop.
        let clique: Vec<(usize, usize, f64)> = (0..40)
            .flat_map(|a| (a + 1..40).map(move |b| (a, b, 1.)))
            .collect();
        let made = clusters_with(40, &clique, &detection, &Hubs::default());
        well_formed(&made);
        assert_eq!(
            made,
            clusters_with(40, &clique, &detection, &Hubs::default())
        );
        // A star: one centre linked to every other member.
        let star: Vec<(usize, usize, f64)> = (1..60).map(|b| (0, b, 1.)).collect();
        well_formed(&clusters_with(60, &star, &detection, &Hubs::default()));
        // Two cliques joined by one link.
        let mut two: Vec<(usize, usize, f64)> = (0..20)
            .flat_map(|a| (a + 1..20).map(move |b| (a, b, 1.)))
            .chain((20..40).flat_map(|a| (a + 1..40).map(move |b| (a, b, 1.))))
            .collect();
        two.push((0, 20, 1.));
        well_formed(&clusters_with(40, &two, &detection, &Hubs::default()));
    }

    #[test]
    fn parallel_edges_and_self_loops_do_not_count_as_links() {
        let links = random_links(300, 1800);
        let limit = Detection {
            max_links: Some(links.len()),
            ..Detection::default()
        };
        // Weights (parallel edges) and self-loops add no link: nothing exceeds a limit of the number of pairs.
        let mut heavy: Vec<(usize, usize, f64)> =
            links.iter().map(|&(a, b, _)| (a, b, 5.)).collect();
        heavy.extend((0..300).map(|k| (k, k, 3.)));
        let flat = clusters_with(300, &heavy, &Detection::default(), &Hubs::default());
        let capped = clusters_with(300, &heavy, &limit, &Hubs::default());
        assert_eq!(flat, capped);
        // One link fewer than the pairs there are divides.
        let tight = Detection {
            max_links: Some(links.len() - 1),
            ..Detection::default()
        };
        let divided = clusters_with(300, &heavy, &tight, &Hubs::default());
        well_formed(&divided);
    }

    #[test]
    fn the_limit_works_with_leiden_and_with_hubs() {
        let links = random_links(300, 1800);
        let leiden = Detection {
            algorithm: CommunityAlgorithm::Leiden,
            max_links: Some(40),
            ..Detection::default()
        };
        let flat = clusters_with(
            300,
            &links,
            &Detection {
                max_links: None,
                ..leiden
            },
            &Hubs::default(),
        );
        let nested = clusters_with(300, &links, &leiden, &Hubs::default());
        well_formed(&nested);
        assert!(nested.clusters.len() >= flat.clusters.len());
        assert_eq!(
            nested,
            clusters_with(300, &links, &leiden, &Hubs::default())
        );
        // Hubs stay direct children of the container, whatever is divided below.
        let hubs = Hubs {
            top: Some(0.05),
            ..Hubs::default()
        };
        let detection = Detection {
            max_links: Some(40),
            ..Detection::default()
        };
        let with_hubs = clusters_with(300, &links, &detection, &hubs);
        well_formed(&with_hubs);
        let hubbed = (0..300).filter(|&k| with_hubs.member[k].is_none()).count();
        assert!(hubbed >= 1);
        assert_eq!(with_hubs, clusters_with(300, &links, &detection, &hubs));
    }

    #[test]
    fn a_meter_that_stops_the_nesting_keeps_the_clusters_of_louvain() {
        let links = random_links(300, 1800);
        let ids: Vec<String> = (0..300).map(|k| format!("m{k:03}")).collect();
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        let flat = clusters_with(300, &links, &Detection::default(), &Hubs::default());
        // A budget that fits Louvain on the container but not the second pass.
        let mut probe = Budget::unlimited();
        let _ = container_clusters(
            "#",
            Container::Root,
            &refs,
            links.clone(),
            &Hubs::default(),
            &Detection::default(),
            &|_| false,
            &mut probe,
        );
        let mut budget = Budget::new(probe.used + 1);
        let detection = Detection {
            max_links: Some(40),
            ..Detection::default()
        };
        match container_clusters(
            "#",
            Container::Root,
            &refs,
            links,
            &Hubs::default(),
            &detection,
            &|_| false,
            &mut budget,
        )
        .unwrap()
        {
            ContainerOutcome::Clusters(made) => assert_eq!(made, flat),
            _ => panic!("the clusters of Louvain stay"),
        }
    }

    #[test]
    fn dense_clusters_are_divided_again_into_nested_clusters_until_they_fit() {
        let links = random_links(300, 1800);
        let flat = clusters_of(300, &links, None);
        let nested = clusters_of(300, &links, Some(40));
        // Without the limit the clusters are those of Louvain alone; with it more, nested in them.
        assert!(flat.clusters.iter().all(|(id, _)| !id.contains('/')));
        assert!(nested.clusters.len() > flat.clusters.len());
        assert_eq!(&nested.clusters[..flat.clusters.len()], &flat.clusters[..]);
        assert!(nested.clusters.iter().any(|(id, _)| id.contains('/')));
        // Ids are unique, every parent is an earlier cluster, every member keeps a cluster.
        let ids: std::collections::BTreeSet<&String> =
            nested.clusters.iter().map(|(id, _)| id).collect();
        assert_eq!(ids.len(), nested.clusters.len());
        for (k, (_, under)) in nested.clusters.iter().enumerate() {
            assert!(under.is_none_or(|u| u < k));
        }
        for (k, m) in nested.member.iter().enumerate() {
            assert_eq!(m.is_some(), flat.member[k].is_some(), "member {k}");
        }
        // Each lowest cluster holds at most `max_links` links, or could not be divided further (fewer than two small
        // communities); with 300 members at 6 links each, 40 is reachable.
        let mut has_child = vec![false; nested.clusters.len()];
        for (_, under) in &nested.clusters {
            if let Some(u) = under {
                has_child[*u] = true;
            }
        }
        for c in (0..nested.clusters.len()).filter(|&c| !has_child[c]) {
            let inside = links
                .iter()
                .filter(|&&(a, b, _)| nested.member[a] == Some(c) && nested.member[b] == Some(c))
                .count();
            assert!(inside <= 40, "cluster {c} holds {inside} links");
        }
        // The same twice, and with a limit nothing exceeds, the same as without.
        assert_eq!(nested, clusters_of(300, &links, Some(40)));
        assert_eq!(flat, clusters_of(300, &links, Some(links.len())));
    }

    /// Top-level nodes and edges given as (source, target), ids e0, e1, ….
    fn graph_of(nodes: &[&str], edges: &[(&str, &str)]) -> Graph {
        graph(
            nodes.iter().map(|n| node(n, None)).collect(),
            edges
                .iter()
                .enumerate()
                .map(|(k, (s, t))| edge(&format!("e{k}"), s, Some(t)))
                .collect(),
        )
    }

    /// Two clusters of three leaves, linked inside, one edge between them, a cycle, a self-loop, a parallel edge, an
    /// unresolved edge and an edge from a container to its own child.
    fn sample() -> Graph {
        graph(
            vec![
                node("a", None),
                node("a1", Some("a")),
                node("a2", Some("a")),
                node("a3", Some("a")),
                node("b", None),
                node("b1", Some("b")),
                node("b2", Some("b")),
                node("b3", Some("b")),
                node("solo", None),
            ],
            vec![
                edge("e1", "a1", Some("a2")),
                edge("e2", "a2", Some("a3")),
                edge("e3", "a3", Some("a1")),
                edge("e4", "b1", Some("b2")),
                edge("e5", "b1", Some("b2")),
                edge("e6", "a1", Some("b3")),
                edge("self", "b3", Some("b3")),
                edge("open", "b2", None),
                edge("down", "a", Some("a2")),
            ],
        )
    }

    #[test]
    fn edges_are_aggregated_at_their_lowest_common_container() {
        let h = hierarchy(&sample());
        // Unresolved edges are left out; the rest keep input order, self-loop and parallel edge included.
        assert_eq!(h.edges.len(), 8);
        let a = &h.links[0];
        assert_eq!(a, &vec![(1, 2, 1.), (1, 3, 1.), (2, 3, 1.)]);
        assert_eq!(h.links[4], vec![(5, 6, 2.)]);
        // The root sees one link between the clusters; the self-loop and the edge into its own container count nowhere.
        assert_eq!(h.container_links(Container::Root), &[(0, 4, 1.)]);
        assert_eq!(
            levels(&h),
            vec![
                vec![Container::Node(0), Container::Node(4)],
                vec![Container::Root]
            ]
        );
    }

    #[test]
    fn discs_do_not_overlap_and_children_stay_inside_their_container() {
        let options = OverviewOptions::default();
        let (h, o) = overview(&sample(), &options, &OverviewHints::default());
        assert_eq!(o.overlaps, 0);
        for i in 0..h.ids.len() {
            assert!(o.x[i].is_finite() && o.y[i].is_finite());
            if let Some(p) = h.parent[i] {
                let d = ((o.x[i] - o.x[p]).powi(2) + (o.y[i] - o.y[p]).powi(2)).sqrt();
                assert!(
                    d + o.radius[i] <= o.radius[p] + 1e-9,
                    "{} leaves {}",
                    h.ids[i],
                    h.ids[p]
                );
            }
            for j in i + 1..h.ids.len() {
                if h.parent[i] == h.parent[j] {
                    let d = ((o.x[i] - o.x[j]).powi(2) + (o.y[i] - o.y[j]).powi(2)).sqrt();
                    assert!(
                        d >= o.radius[i] + o.radius[j] + options.gap,
                        "{} meets {}",
                        h.ids[i],
                        h.ids[j]
                    );
                }
            }
        }
        assert!(o.root_radius > o.radius[0]);
    }

    #[test]
    fn linked_children_end_closer_than_unlinked_ones() {
        // One container of 30 leaves: a ring of 10 linked leaves and 20 isolated ones.
        let mut nodes = vec![node("c", None)];
        let mut edges = Vec::new();
        for i in 0..30 {
            nodes.push(node(&format!("n{i}"), Some("c")));
        }
        for i in 0..10 {
            edges.push(edge(
                &format!("e{i}"),
                &format!("n{i}"),
                Some(&format!("n{}", (i + 1) % 10)),
            ));
        }
        let (_, o) = overview(
            &graph(nodes, edges),
            &OverviewOptions::default(),
            &OverviewHints::default(),
        );
        let distance =
            |a: usize, b: usize| ((o.x[a] - o.x[b]).powi(2) + (o.y[a] - o.y[b]).powi(2)).sqrt();
        let linked: f64 = (0..10)
            .map(|i| distance(1 + i, 1 + (i + 1) % 10))
            .sum::<f64>()
            / 10.;
        let unlinked: f64 = (10..29).map(|i| distance(1 + i, 2 + i)).sum::<f64>() / 19.;
        assert!(linked < unlinked, "linked {linked} unlinked {unlinked}");
    }

    #[test]
    fn the_result_does_not_depend_on_the_order_of_the_jobs_of_a_level() {
        let g = sample();
        let options = OverviewOptions::default();
        let (h, serial) = overview(&g, &options, &OverviewHints::default());
        let mut arrangements = BTreeMap::new();
        for level in levels(&h) {
            let radius = radii(&h, &arrangements, &options, &OverviewHints::default());
            for container in level.into_iter().rev() {
                arrangements.insert(container, arrange(&h, container, &radius, &options, None));
            }
        }
        assert_eq!(
            assemble(&h, &arrangements, &options, &OverviewHints::default()),
            serial
        );
    }

    #[test]
    fn a_flat_graph_is_one_container() {
        let nodes = (0..50).map(|i| node(&format!("n{i}"), None)).collect();
        let edges = (0..49)
            .map(|i| {
                edge(
                    &format!("e{i}"),
                    &format!("n{i}"),
                    Some(&format!("n{}", i + 1)),
                )
            })
            .collect();
        let (h, o) = overview(
            &graph(nodes, edges),
            &OverviewOptions::default(),
            &OverviewHints::default(),
        );
        assert_eq!(levels(&h), vec![vec![Container::Root]]);
        assert_eq!(o.overlaps, 0);
    }

    fn previous(o: &Overview) -> Previous {
        Previous {
            centre: o.x.iter().copied().zip(o.y.iter().copied()).collect(),
            radius: o.radius.clone(),
            settle: false,
            ..Previous::default()
        }
    }

    #[test]
    fn a_larger_radius_makes_room_and_a_warm_start_keeps_the_rest_in_place() {
        let options = OverviewOptions::default();
        let g = sample();
        let (h, before) = overview(&g, &options, &OverviewHints::default());
        // Cluster a (index 0) is shown structured and needs three times its room.
        let hints = OverviewHints {
            radius: BTreeMap::from([(0, before.radius[0] * 3.)]),
            start: Some(previous(&before)),
        };
        let (_, after) = overview(&g, &options, &hints);
        assert_eq!(after.radius[0], before.radius[0] * 3.);
        assert_eq!(after.overlaps, 0);
        // The top-level discs still keep their gap.
        let d = ((after.x[0] - after.x[4]).powi(2) + (after.y[0] - after.y[4]).powi(2)).sqrt();
        assert!(d >= after.radius[0] + after.radius[4] + options.gap);
        // Inside cluster b nothing changed: its children keep their places relative to its centre.
        for c in [5, 6, 7] {
            let rel = |o: &Overview| (o.x[c] - o.x[4], o.y[c] - o.y[4]);
            let (p, q) = (rel(&before), rel(&after));
            assert!(
                (p.0 - q.0).abs() < 1e-6 && (p.1 - q.1).abs() < 1e-6,
                "{} moved inside b",
                h.ids[c]
            );
        }
        // Switching back: without the radius, the cluster shrinks to its own arrangement again.
        let back = OverviewHints {
            radius: BTreeMap::new(),
            start: Some(previous(&after)),
        };
        let (_, restored) = overview(&g, &options, &back);
        assert!((restored.radius[0] - before.radius[0]).abs() < 1e-6);
        assert_eq!(restored.overlaps, 0);
        // A warm start from its own result keeps everything.
        let again = OverviewHints {
            radius: BTreeMap::new(),
            start: Some(previous(&before)),
        };
        let (_, settled) = overview(&g, &options, &again);
        let moved = (0..h.ids.len())
            .map(|i| {
                ((settled.x[i] - before.x[i]).powi(2) + (settled.y[i] - before.y[i]).powi(2)).sqrt()
            })
            .fold(0., f64::max);
        assert!(moved < 1e-6, "moved {moved}");
    }

    #[test]
    fn satellites_gather_with_their_hub_and_clusters_are_named_after_it() {
        // Hub h with satellites a, b (all their edges go to h); c and d are linked to h and to each other, so neither
        // is a satellite at share 1.
        let graph = graph_of(
            &["h", "a", "b", "c", "d"],
            &[
                ("a", "h"),
                ("b", "h"),
                ("h", "a"),
                ("c", "h"),
                ("c", "d"),
                ("d", "h"),
                ("d", "c"),
            ],
        );
        let h = with_satellites(hierarchy(&graph), 1.).unwrap();
        assert_eq!(h.ids.len(), 6, "one cluster for h, a and b");
        let cluster = 5;
        assert_eq!(h.ids[cluster], "community:#:sat.0");
        let mut held = h.children[cluster].clone();
        held.stable_sort();
        assert_eq!(held, vec![0, 1, 2]);
        assert_eq!(h.parent[3], None);
        assert_eq!(
            cluster_labels(&h, &["Hub", "", "", "", ""]),
            vec!["Hub +2".to_string()]
        );
        // Off by default, and a share no satellite reaches changes nothing.
        let off = with_satellites(hierarchy(&graph), 0.).unwrap();
        assert_eq!((off.ids.len(), off.parent), (5, hierarchy(&graph).parent));
        assert_eq!(OverviewOptions::default().satellites, 0.);
    }

    #[test]
    fn a_chain_of_single_children_shares_one_disc() {
        // f holds only p, p holds only q, q holds two leaves.
        let g = graph(
            vec![
                node("f", None),
                node("p", Some("f")),
                node("q", Some("p")),
                node("s1", Some("q")),
                node("s2", Some("q")),
            ],
            vec![],
        );
        let chained = OverviewOptions {
            chains: true,
            ..OverviewOptions::default()
        };
        let (_, o) = overview(&g, &chained, &OverviewHints::default());
        assert_eq!(
            (o.radius[0], o.radius[1]),
            (o.radius[2], o.radius[2]),
            "f, p and q: one disc"
        );
        assert_eq!((o.x[0], o.y[0]), (o.x[2], o.y[2]));
        let (_, plain) = overview(&g, &OverviewOptions::default(), &OverviewHints::default());
        assert!(
            plain.radius[0] > plain.radius[1] && plain.radius[1] > plain.radius[2],
            "off by default: padding per level"
        );
        assert_eq!(
            plain.radius[2], o.radius[2],
            "what the chain holds is laid out the same"
        );
    }

    #[test]
    fn a_nested_community_is_not_named_like_the_one_around_it() {
        // Two levels of communities by hand: an outer cluster (index 3) holding c and an inner one (4) with hub and b;
        // all three have two edges, so the smaller index wins.
        let graph = graph_of(
            &["hub", "b", "c"],
            &[("b", "hub"), ("c", "hub"), ("c", "b")],
        );
        let mut ids: Vec<String> = ["hub", "b", "c"].iter().map(|s| s.to_string()).collect();
        ids.push("community:#:2.0".into());
        ids.push("community:#:1.0".into());
        let parent = vec![Some(4), Some(4), Some(3), None, Some(3)];
        let base = hierarchy(&graph);
        let h = build(ids, parent, base.edges, base.weights, 3);
        assert_eq!(
            cluster_labels(&h, &[]),
            vec!["≈ hub".to_string(), "≈ b".to_string()],
            "the inner one holds hub and b; hub names the outer one already"
        );
    }

    #[test]
    fn satellites_in_a_ring_go_to_the_strongest_and_never_take_the_whole_container() {
        // a and b only link each other: a ring of two; with nothing else in the container no cluster is made.
        let pair = graph_of(&["a", "b", "x"], &[("a", "b"), ("b", "a"), ("a", "b")]);
        let h = with_satellites(hierarchy(&pair), 1.).unwrap();
        assert_eq!(h.ids.len(), 4);
        assert_eq!(cluster_labels(&h, &[]), vec!["a +1".to_string()]);
        let only = graph_of(&["a", "b", "c"], &[("a", "b"), ("c", "b")]);
        assert_eq!(
            with_satellites(hierarchy(&only), 1.).unwrap().ids.len(),
            3,
            "b, a and c would be everything"
        );
    }

    #[test]
    fn a_flat_graph_gets_its_communities_as_clusters() {
        // Three dense groups of 50 nodes (each connected), a bridge between each two, and 10 nodes without edges.
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        for g in 0..3 {
            for i in 0..50 {
                nodes.push(node(&format!("g{g}n{i}"), None));
                for j in 0..i {
                    if (i + j) % 3 != 0 {
                        edges.push(edge(
                            &format!("g{g}e{i}-{j}"),
                            &format!("g{g}n{i}"),
                            Some(&format!("g{g}n{j}")),
                        ));
                    }
                }
            }
            edges.push(edge(
                &format!("bridge{g}"),
                &format!("g{g}n0"),
                Some(&format!("g{}n1", (g + 1) % 3)),
            ));
        }
        for i in 0..10 {
            nodes.push(node(&format!("alone{i}"), None));
        }
        let g = graph(nodes, edges);
        let h = with_communities(hierarchy(&g), 120).unwrap();
        assert_eq!(h.real, 160);
        assert!(h.ids.len() > 160, "no communities added");
        // Every clique ends in one cluster that holds nothing of the other cliques.
        let top = |mut i: usize| {
            while let Some(p) = h.parent[i] {
                if h.parent[p].is_none() {
                    return p;
                }
                i = p;
            }
            i
        };
        for c in 0..3 {
            let cluster = top(c * 50);
            assert!(
                h.ids[cluster].starts_with(COMMUNITY_PREFIX),
                "{}",
                h.ids[cluster]
            );
            for i in 0..50 {
                assert_eq!(top(c * 50 + i), cluster, "clique {c} split");
            }
            for other in (0..3).filter(|o| *o != c) {
                assert_ne!(top(other * 50), cluster);
            }
        }
        // The ten nodes without edges are gathered in one cluster.
        let unlinked = h.parent[150].unwrap();
        assert!(h.ids[unlinked].ends_with(":unlinked"));
        assert!((150..160).all(|i| h.parent[i] == Some(unlinked)));
        // Deterministic, and laid out without overlaps; a threshold of 0 leaves the hierarchy alone.
        assert_eq!(with_communities(hierarchy(&g), 120).unwrap().ids, h.ids);
        let (_, o) = overview(&g, &OverviewOptions::default(), &OverviewHints::default());
        assert_eq!(o.overlaps, 0);
        assert_eq!(with_communities(hierarchy(&g), 0).unwrap().ids.len(), 160);
    }

    #[test]
    fn growing_without_touching_anyone_moves_nothing_else() {
        let options = OverviewOptions::default();
        let g = sample();
        let (h, before) = overview(&g, &options, &OverviewHints::default());
        // Cluster a grows by one hundredth of the gap: it touches nobody, so nobody moves, not even a's own children.
        let hints = OverviewHints {
            radius: BTreeMap::from([(0, before.radius[0] + options.gap / 100.)]),
            start: Some(previous(&before)),
        };
        let (_, after) = overview(&g, &options, &hints);
        for i in 0..h.ids.len() {
            assert_eq!(
                (after.x[i], after.y[i]),
                (before.x[i], before.y[i]),
                "{} moved",
                h.ids[i]
            );
        }
    }

    #[test]
    fn settling_closes_the_gap_a_shrinking_cluster_leaves() {
        let options = OverviewOptions::default();
        let g = sample();
        let (_, before) = overview(&g, &options, &OverviewHints::default());
        // Cluster a grows to five times its room, then is let go again: once only making room, once settling.
        let grow = OverviewHints {
            radius: BTreeMap::from([(0, before.radius[0] * 5.)]),
            start: Some(previous(&before)),
        };
        let (_, grown) = overview(&g, &options, &grow);
        let back = |settle| OverviewHints {
            radius: BTreeMap::new(),
            start: Some(Previous {
                settle,
                ..previous(&grown)
            }),
        };
        let (_, kept) = overview(&g, &options, &back(false));
        let (_, settled) = overview(&g, &options, &back(true));
        assert_eq!(kept.overlaps + settled.overlaps, 0);
        // Only making room leaves the gap: the root stays as large as with the grown cluster; settling closes it.
        assert!(
            kept.root_radius > before.root_radius * 1.5,
            "{} {}",
            kept.root_radius,
            before.root_radius
        );
        assert!(
            settled.root_radius < kept.root_radius * 0.8,
            "{} {}",
            settled.root_radius,
            kept.root_radius
        );
        // Deterministic.
        assert_eq!(overview(&g, &options, &back(true)).1, settled);
    }

    #[test]
    fn a_container_of_mostly_unlinked_children_is_not_split() {
        // 150 top-level nodes, of which only 20 are linked (a chain): no communities, no `unlinked` cluster.
        let nodes = (0..150).map(|i| node(&format!("n{i}"), None)).collect();
        let edges = (0..19)
            .map(|i| {
                edge(
                    &format!("e{i}"),
                    &format!("n{i}"),
                    Some(&format!("n{}", i + 1)),
                )
            })
            .collect();
        let h = with_communities(hierarchy(&graph(nodes, edges)), 120).unwrap();
        assert_eq!(h.ids.len(), 150);
    }

    /// A flat graph of `rings` rings of `size` nodes, each with chords, and one edge between neighbouring rings.
    fn rings(rings: usize, size: usize) -> Graph {
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        for r in 0..rings {
            for i in 0..size {
                nodes.push(node(&format!("r{r}n{i}"), None));
                for d in [1, 3] {
                    edges.push(edge(
                        &format!("r{r}e{i}-{d}"),
                        &format!("r{r}n{i}"),
                        Some(&format!("r{r}n{}", (i + d) % size)),
                    ));
                }
            }
            edges.push(edge(
                &format!("x{r}"),
                &format!("r{r}n0"),
                Some(&format!("r{}n1", (r + 1) % rings)),
            ));
        }
        graph(nodes, edges)
    }

    #[test]
    fn a_metered_arrangement_is_the_same_until_its_limit_stops_it() {
        let h = hierarchy(&rings(3, 40));
        let options = OverviewOptions::default();
        let radius = radii(&h, &BTreeMap::new(), &options, &OverviewHints::default());
        let whole = arrange(&h, Container::Root, &radius, &options, None);
        let mut counted = Limit::new(u64::MAX);
        let metered =
            arrange_metered(&h, Container::Root, &radius, &options, None, &mut counted).unwrap();
        assert_eq!(metered, whole);
        let used = counted.used;
        assert!(used > 0);
        // Exactly that much is enough; one unit less stops it.
        let mut exact = Limit::new(used);
        assert_eq!(
            arrange_metered(&h, Container::Root, &radius, &options, None, &mut exact),
            Some(whole)
        );
        let mut short = Limit::new(used - 1);
        assert_eq!(
            arrange_metered(&h, Container::Root, &radius, &options, None, &mut short),
            None
        );
    }

    #[test]
    fn a_budget_leaves_containers_unsplit_from_the_first_that_does_not_fit() {
        let g = rings(4, 50);
        let full = with_communities(hierarchy(&g), 20).unwrap();
        let mut counted = Budget::unlimited();
        let within = with_communities_within(
            hierarchy(&g),
            20,
            &Hubs::default(),
            &Detection::default(),
            &mut counted,
        )
        .unwrap();
        assert_eq!(within.ids, full.ids);
        assert_eq!(within.parent, full.parent);
        assert!(counted.clustering > 0 && counted.used == counted.clustering);
        assert!(!counted.exhausted && counted.unclustered.is_empty());
        let mut short = Budget::new(counted.clustering - 1);
        let cut = with_communities_within(
            hierarchy(&g),
            20,
            &Hubs::default(),
            &Detection::default(),
            &mut short,
        )
        .unwrap();
        assert_eq!(cut.ids.len(), 200, "the top level stays unsplit");
        assert_eq!(short.used, 0);
        assert!(short.exhausted);
        assert_eq!(short.unclustered, vec![Container::Root]);
        assert_eq!(short.stopped, Some(("clustering", Container::Root)));
    }

    #[test]
    fn packed_discs_of_any_size_do_not_overlap_and_stay_in_their_container() {
        // Radii from a leaf to large clusters, linked in a chain and partly unlinked.
        let r: Vec<f64> = (0..60)
            .map(|i| match i % 7 {
                0 => 40.,
                3 => 13.5,
                _ => 4.,
            })
            .collect();
        let links: Vec<(usize, usize, f64)> = (0..40).map(|i| (i, i + 1, 1.)).collect();
        let gap = 2.;
        let x = packed(&r, &links, gap);
        for i in 0..r.len() {
            for j in i + 1..r.len() {
                let d = ((x[i].0 - x[j].0).powi(2) + (x[i].1 - x[j].1).powi(2)).sqrt();
                assert!(d >= r[i] + r[j] + gap, "{i} and {j} overlap");
            }
        }
        let mut v = vec![(0., 0.); r.len()];
        assert_eq!(collide(&x, &mut v, &r, gap, 0.).0, 0);
        // The fallback of a container holds them all within its padding.
        let h = hierarchy(&rings(2, 30));
        let options = OverviewOptions::default();
        let radius = radii(&h, &BTreeMap::new(), &options, &OverviewHints::default());
        let (a, how) = fallback(&h, Container::Root, &radius, &options, None);
        assert_eq!(how, Fallback::Packed);
        assert_eq!(a.overlaps, 0);
        for p in &a.positions {
            assert!(
                (p.0 * p.0 + p.1 * p.1).sqrt() + options.node_radius
                    <= a.radius - options.padding + 1e-9
            );
        }
    }

    /// #235: a filled container takes its new arrangement only when every child lies inside its disc, whatever the
    /// padding; with padding 0 a disc a hair smaller than the children's reach leaves it unfit.
    #[test]
    fn a_fill_never_lets_a_child_stick_out_of_its_disc() {
        let h = hierarchy(&sample());
        let options = OverviewOptions {
            padding: 0.,
            ..OverviewOptions::default()
        };
        let a = Container::Node(0);
        let radius = vec![options.node_radius; h.ids.len()];
        let fresh = arrange(&h, a, &radius, &options, None);
        let reach = fresh
            .positions
            .iter()
            .map(|p| (p.0 * p.0 + p.1 * p.1).sqrt() + options.node_radius)
            .fold(0., f64::max);
        let n = h.ids.len();
        let start = |disc: f64| Previous {
            centre: vec![(0., 0.); n],
            radius: vec![disc; n],
            fill: [(a, disc)].into_iter().collect(),
            keep_radii: true,
            ..Previous::default()
        };
        let inside = arrange(&h, a, &radius, &options, Some(&start(reach)));
        assert_eq!(inside.filled, Some(Filled::InDisc));
        assert_eq!(inside.radius, reach);
        // Within the old tolerance of the radius, yet a child would stick out: unfit.
        let short = reach - 0.01;
        let out = arrange(&h, a, &radius, &options, Some(&start(short)));
        assert!(
            matches!(out.filled, Some(Filled::Unfit(r)) if r >= reach),
            "{:?}",
            out.filled
        );
    }
}

/// Provisional: the line of every node of shape `busLine` (`bus[i]`: node `i` is one) in a laid-out overview, from the
/// resolved `edges` (index pairs), the clusters (`parent`) and the centres `x`, `y`: the line runs across x or across y,
/// whichever the bus's members in its own cluster (the nodes at the other end of its edges, other buses left out) spread
/// more along, through their centroid, from the first to the last one's projection; every member taps it at its projection, clamped to the line
/// (a member in another cluster at the line's nearest point). A bus with fewer than two members in its cluster gets a
/// line of `2 * half` across its own centre. Pure and deterministic (no roots or trigonometry: the line is axis-parallel).
pub fn bus_lines(
    bus: Vec<bool>,
    parent: &[Option<usize>],
    edges: &[(usize, usize)],
    x: &[f64],
    y: &[f64],
    half: f64,
) -> Vec<arqlet_model::OverviewBusLine> {
    if !bus.iter().any(|&b| b) {
        return Vec::new();
    }
    let mut members: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &(a, b) in edges {
        let (is_a, is_b) = (
            bus.get(a).copied().unwrap_or(false),
            bus.get(b).copied().unwrap_or(false),
        );
        if is_a && !is_b {
            members.entry(a).or_default().push(b);
        } else if is_b && !is_a {
            members.entry(b).or_default().push(a);
        }
    }
    let mut out = Vec::new();
    for (i, _) in bus.iter().enumerate().filter(|(_, &b)| b) {
        let mut m = members.remove(&i).unwrap_or_default();
        m.sort_unstable();
        m.dedup();
        // The line follows the members in the bus's own cluster (a member elsewhere, as a gateway or a node on two buses,
        // would stretch it across the drawing); the others tap it at its nearest point. With fewer than two there, the
        // line is a short one across the bus's own centre.
        let local: Vec<usize> = m
            .iter()
            .copied()
            .filter(|&j| parent.get(j) == parent.get(i))
            .collect();
        let along = &local;
        let (cx, cy, dx, dy, lo, hi) = if along.len() >= 2 {
            let n = along.len() as f64;
            let cx = along.iter().map(|&j| x[j]).sum::<f64>() / n;
            let cy = along.iter().map(|&j| y[j]).sum::<f64>() / n;
            // The axis the members spread more along: across x or across y, so that the line and every tap are
            // orthogonal (a tap meets the line at a right angle).
            let (mut sxx, mut syy) = (0., 0.);
            for &j in along.iter() {
                let (u, v) = (x[j] - cx, y[j] - cy);
                sxx += u * u;
                syy += v * v;
            }
            let (dx, dy) = if sxx >= syy { (1., 0.) } else { (0., 1.) };
            let t: Vec<f64> = along
                .iter()
                .map(|&j| (x[j] - cx) * dx + (y[j] - cy) * dy)
                .collect();
            let lo = t.iter().copied().fold(f64::INFINITY, f64::min);
            let hi = t.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            if hi - lo > 1e-9 {
                (cx, cy, dx, dy, lo, hi)
            } else {
                (cx, cy, dx, dy, -half, half)
            }
        } else {
            (x[i], y[i], 1., 0., -half, half)
        };
        let mut feet = Vec::with_capacity(m.len() * 2);
        for &j in &m {
            let t = ((x[j] - cx) * dx + (y[j] - cy) * dy).clamp(lo, hi);
            feet.extend([cx + t * dx, cy + t * dy]);
        }
        out.push(arqlet_model::OverviewBusLine {
            node: i as u32,
            x1: cx + lo * dx,
            y1: cy + lo * dy,
            x2: cx + hi * dx,
            y2: cy + hi * dy,
            taps: m.iter().map(|&j| j as u32).collect(),
            feet,
        });
    }
    out
}
