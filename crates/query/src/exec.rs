//! The executor (provisional, ADR 0021): runs a [`Plan`] over a [`GraphStore`], one operation after the other, on rows.
//!
//! It is synchronous, pure and deterministic. It never iterates a hash map to produce output: groups come out in the
//! order they were first seen, ties in a sort keep the order of the input, and nodes are visited in the store's order.
//! Hash maps are used only to find a group; their order is never read.
//!
//! Semantics fixed here (ADR 0021 item 6): three-valued logic; `null` ordered last when ascending and first when
//! descending; integer overflow and integer division by zero are errors (`Runtime`); `sum` and `avg` add in input
//! order; `collect` keeps input order; a result that would be `NaN` is an error until its rules are decided in the
//! fixtures. Mixed-type ordering and the comparison of an integer with a float beyond 2^53 are provisional.

use crate::adjacency::{AdjRow, Adjacency};
use crate::functions::{self, weight};
use crate::plan::{
    AggFunc, Aggregate, BinOp, CmpOp, Column, Exists, Expand, Expr, Function, Op, Plan, Shortest,
    Slot, SortKey,
};
use crate::store::{Direction, EdgeRef, GraphStore, PropertyRange};
use crate::value::{EdgeId, NodeId, Value};
use crate::{ErrorClass, QueryError};
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

/// The limits of one execution (ADR 0021 item 11). The defaults are provisional: they are set by measurement in M2.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// The work budget in deterministic steps: rows considered or produced by any operation. Never milliseconds, so that
    /// an answer does not depend on the machine.
    pub max_steps: u64,
    /// The most rows any operation may hold.
    pub max_rows: usize,
    /// The most edges a path of an unbounded `*` may have; a longer one is a limit error (provisional).
    pub max_hops: u32,
    /// Provisional (#353): asked every [`STOP_EVERY`] steps; when it answers `true` the query stops with a limit error whose
    /// message is [`CANCELLED`]. The host's cancel flag is behind it (a plain function, so that `Limits` stays `Copy` and
    /// this crate takes no host API). `None`: never asked, and the cost is one test of the option per step.
    pub stop: Option<fn() -> bool>,
}

/// How many steps pass between two calls of [`Limits::stop`].
pub const STOP_EVERY: u64 = 1024;

/// The message of the limit error of a query that [`Limits::stop`] stopped.
pub const CANCELLED: &str = "cancelled";

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_steps: 20_000_000,
            max_rows: 2_000_000,
            max_hops: 64,
            stop: None,
        }
    }
}

/// The answer of a query: its columns, and one vector of values per row, in the order of the columns.
#[derive(Clone, Debug, PartialEq)]
pub struct ResultSet {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
}

type Row = Vec<Value>;

thread_local! {
    static ONE_SIDED: Cell<bool> = const { Cell::new(false) };
}

/// The reference of the tests (#429), not a feature (cargo feature `test-hooks`, off by default): with `on`, point-to-point `shortestPath` and `allShortestPaths` in
/// queries run on this thread search from the start alone, one search per pair, as they did before the bidirectional
/// search, and share no search between rows. The answers are the same, the steps are what the bidirectional gain is
/// measured against.
#[doc(hidden)]
#[cfg(feature = "test-hooks")]
pub fn one_sided_shortest_reference(on: bool) {
    ONE_SIDED.with(|c| c.set(on));
}

/// The parents of a breadth-first search for shortest paths: per node reached, the edges that reach it and the node before.
type Parents = HashMap<NodeId, Vec<(EdgeId, NodeId)>>;

/// When a one-sided search for shortest paths may stop before it has run out of nodes (#429).
#[derive(Clone, Copy)]
enum Stop<'a> {
    Never,
    /// Once every node of the set is reached.
    All(&'a HashSet<NodeId>),
}

/// One side of the bidirectional search for the shortest paths between two nodes.
struct Side {
    direction: Direction,
    dist: HashMap<NodeId, u64>,
    parents: Parents,
    frontier: Vec<NodeId>,
    depth: u64,
}

impl Side {
    fn new(root: NodeId, direction: Direction) -> Side {
        Side {
            direction,
            dist: HashMap::from([(root, 0)]),
            parents: HashMap::new(),
            frontier: vec![root],
            depth: 0,
        }
    }
}

/// The direction the other way round (an edge read from its other end).
fn reversed(direction: Direction) -> Direction {
    match direction {
        Direction::Out => Direction::In,
        Direction::In => Direction::Out,
        Direction::Both => Direction::Both,
    }
}

/// A group is rows with the same bound start (or the same bound end), at least this many.
const SHARED_MIN: usize = 2;

/// The searches that several rows of one `Shortest` share (#429): rows with the same bound start (a search forward that
/// stops once it has reached all their ends), rows with the same bound end (a search backward, stopping at all their
/// starts), and rows of a free end with the same start. A group first runs the bidirectional search per row; once those
/// have cost as much as a search over the whole graph could (twice the number of edges), the rest of the group is read off
/// one search that stops when it has reached them all: never much more than twice the cheaper of the two. Planned over the rows of the step before it runs; only when the
/// relationship's properties read nothing from the row, so that the edges that fit do not depend on it.
struct SharedSearches {
    /// Rows per start and per end (pairs of two different nodes), and per start for a free end.
    by_from: HashMap<NodeId, usize>,
    by_to: HashMap<NodeId, usize>,
    /// Per group (the node of the search, forward or not): the ends not answered yet, each with the number of rows that
    /// still need it (a row answered per pair is taken out), and the rows left. The shared search runs for these only.
    targets: HashMap<(NodeId, bool), HashMap<NodeId, usize>>,
    rows: HashMap<(NodeId, bool), usize>,
    found: HashMap<(NodeId, bool), Parents>,
    /// The steps the bidirectional searches of a group have cost so far.
    spent: HashMap<(NodeId, bool), u64>,
    /// The search of a free end, kept for a start that comes again.
    free: HashMap<NodeId, std::rc::Rc<(Parents, Vec<NodeId>)>>,
}

impl SharedSearches {
    fn plan(s: &Shortest, rows: &[Row]) -> SharedSearches {
        let x = &s.expand;
        let mut shared = SharedSearches {
            by_from: HashMap::new(),
            by_to: HashMap::new(),
            targets: HashMap::new(),
            rows: HashMap::new(),
            found: HashMap::new(),
            spent: HashMap::new(),
            free: HashMap::new(),
        };
        if !x
            .props
            .iter()
            .all(|(_, e)| matches!(e, Expr::Literal(_) | Expr::Param(_)))
        {
            return shared;
        }
        let ends = |row: &Row| match (&row[x.from], x.to_bound.then(|| &row[x.to])) {
            (Value::Node(from), Some(Value::Node(to))) if from != to => Some((*from, Some(*to))),
            (Value::Node(from), None) => Some((*from, None)),
            _ => None,
        };
        for row in rows {
            match ends(row) {
                Some((from, Some(to))) => {
                    *shared.by_from.entry(from).or_insert(0) += 1;
                    *shared.by_to.entry(to).or_insert(0) += 1;
                }
                Some((from, None)) => *shared.by_from.entry(from).or_insert(0) += 1,
                None => {}
            }
        }
        for row in rows {
            if let Some((from, Some(to))) = ends(row) {
                if let Some((key, forward)) = shared.group_of(from, to) {
                    let end = if forward { to } else { from };
                    shared
                        .targets
                        .entry((key, forward))
                        .or_default()
                        .entry(end)
                        .and_modify(|n| *n += 1)
                        .or_insert(1);
                    *shared.rows.entry((key, forward)).or_insert(0) += 1;
                }
            }
        }
        shared
    }

    /// The group of a pair: the start when enough rows share it, else the end when enough rows share it. The node of the
    /// search, and whether it runs forward (from the start).
    fn group_of(&self, from: NodeId, to: NodeId) -> Option<(NodeId, bool)> {
        if self.by_from.get(&from).copied().unwrap_or(0) >= SHARED_MIN {
            Some((from, true))
        } else if self.by_to.get(&to).copied().unwrap_or(0) >= SHARED_MIN {
            Some((to, false))
        } else {
            None
        }
    }

    /// Whether the rest of the group is read off one search: it exists, or the searches per row cost `limit` already.
    fn shared(&self, key: NodeId, forward: bool, limit: u64) -> bool {
        self.found.contains_key(&(key, forward))
            || self.spent.get(&(key, forward)).copied().unwrap_or(0) >= limit
    }

    fn spend(&mut self, key: NodeId, forward: bool, steps: u64) {
        *self.spent.entry((key, forward)).or_insert(0) += steps;
    }

    /// The ends of the group that no row has been answered for yet.
    fn targets(&self, key: NodeId, forward: bool) -> HashSet<NodeId> {
        self.targets[&(key, forward)].keys().copied().collect()
    }

    fn put(&mut self, key: NodeId, forward: bool, parents: Parents) {
        self.found.insert((key, forward), parents);
    }

    fn get(&self, key: NodeId, forward: bool) -> &Parents {
        &self.found[&(key, forward)]
    }

    /// A row of the group has been answered, per pair or from the shared search; the last one frees the search, and an end
    /// that no row needs any more is not waited for.
    fn done(&mut self, key: NodeId, forward: bool, end: NodeId) {
        let ends = self.targets.get_mut(&(key, forward)).expect("a group");
        if let Some(n) = ends.get_mut(&end) {
            *n -= 1;
            if *n == 0 {
                ends.remove(&end);
            }
        }
        let left = self.rows.get_mut(&(key, forward)).expect("a group row");
        *left -= 1;
        if *left == 0 {
            self.found.remove(&(key, forward));
        }
    }

    /// Whether a free-end start comes again in the rows (its search is kept).
    fn repeats(&self, from: NodeId) -> bool {
        self.by_from.get(&from).copied().unwrap_or(0) >= 2
    }

    /// A row of a free end has been read; the last row of that start frees its search.
    fn left(&mut self, from: NodeId) {
        if let Some(n) = self.by_from.get_mut(&from) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                self.free.remove(&from);
            }
        }
    }
}

/// Runs `plan` over `store`. `params` are the values of the `$name` parameters.
pub fn execute(
    plan: &Plan,
    store: &dyn GraphStore,
    params: &BTreeMap<String, Value>,
    limits: Limits,
) -> Result<ResultSet, QueryError> {
    run_plan(plan, store, params, limits, false).map(|(result, _, _)| result)
}

/// [`execute`] that answers with what it has when the work budget (`Limits::max_steps`) or the rows limit runs out in an
/// expansion (any `Expand`, fixed or variable length) of the query's main pipeline (provisional, #351), instead of failing.
/// The result is then `(rows, true)`:
///
/// - the rows the expansion had produced when the budget ran out, in the order it produced them (breadth first for a step
///   that goes by [`reach_only`]: the nearest end nodes first), are its rows; so are the first `max_rows` of them when it
///   finds more than the rows limit allows (a walk over many paths);
/// - the operations after it run on those rows within one further allowance: from the cut on the budget of the whole query
///   is three times `max_steps` (the cut used about one, so the rest share at least two). Only the first cut is made;
/// - when the operations after the first expansion run out of budget (a sort, a `DISTINCT`, an aggregation; #406), the
///   answer is that of the longest prefix of the expansion's rows, in the order it produced them, for which they fit
///   (see `tail_partial`), marked truncated (or, when the prefix is the whole expansion, complete with `exceeded`, see [`execute_partial_report`]): the same rule whether or not the expansion itself was cut, so that a larger
///   budget does not give fewer rows than a smaller one;
///
/// so the answer has the query's own shape (projection, sort, aggregation) over what was found; a count or a list is of
/// what was found, not complete. For a given budget the answer is the same every time. Everything else is the error as
/// before: the hop limit of an unbounded `*`, an error of the query itself, a budget that runs out in another operation, in a
/// second expansion after the cut, or in a branch of `UNION` or `OPTIONAL MATCH`. A budget that runs out inside an `EXISTS`
/// is a cut of the step or filter that evaluates it (#424). A query that stays within its budget gives exactly the result of `execute`, with `false`.
pub fn execute_partial(
    plan: &Plan,
    store: &dyn GraphStore,
    params: &BTreeMap<String, Value>,
    limits: Limits,
) -> Result<(ResultSet, bool), QueryError> {
    run_plan(plan, store, params, limits, true).map(|(result, truncated, _)| (result, truncated))
}

/// [`execute_partial`] that also says whether the answer is complete but needed more than `max_steps` (provisional, #406):
/// `(rows, truncated, exceeded)`. `exceeded` is true when the expansion was whole but the operations after it ran past the
/// budget and finished within the extended allowance; the rows are then the full answer (`truncated` false). It is false
/// for a cut answer (`truncated` true) and for one within the budget.
pub fn execute_partial_report(
    plan: &Plan,
    store: &dyn GraphStore,
    params: &BTreeMap<String, Value>,
    limits: Limits,
) -> Result<(ResultSet, bool, bool), QueryError> {
    run_plan(plan, store, params, limits, true)
}

/// [`execute_partial_report`] (with `partial`) or [`execute`] (without) that also gives the steps the run counted, whether it
/// succeeded or not (provisional, #411): deterministic, the primary measure of the work a query did. A run that failed on the
/// work budget counts one step more than the budget. Not part of the answer unless a host asks for it.
pub fn execute_counted(
    plan: &Plan,
    store: &dyn GraphStore,
    params: &BTreeMap<String, Value>,
    limits: Limits,
    partial: bool,
) -> (Result<(ResultSet, bool, bool), QueryError>, u64) {
    let (result, steps) = run_plan_counted(plan, store, params, limits, partial);
    (result, steps)
}

fn run_plan(
    plan: &Plan,
    store: &dyn GraphStore,
    params: &BTreeMap<String, Value>,
    limits: Limits,
    partial: bool,
) -> Result<(ResultSet, bool, bool), QueryError> {
    run_plan_counted(plan, store, params, limits, partial).0
}

fn run_plan_counted(
    plan: &Plan,
    store: &dyn GraphStore,
    params: &BTreeMap<String, Value>,
    limits: Limits,
    partial: bool,
) -> (Result<(ResultSet, bool, bool), QueryError>, u64) {
    let (result, steps, _) = run_plan_open(plan, store, params, limits, partial);
    (result, steps)
}

/// [`execute_counted`] that also gives the [`Frontier`] of the run (provisional, ADR 0044 stage 8a): the nodes whose edges the
/// run read through an open end of the store ([`GraphStore::open_end`]). A store without open ends gives an empty frontier and
/// the same result and steps as `execute_counted`. A run that read an open end saw an incomplete graph: its result (rows or
/// error) is not an answer, only the frontier is; the host loads the adjacency of those nodes and runs the query again.
pub fn execute_frontier(
    plan: &Plan,
    store: &dyn GraphStore,
    params: &BTreeMap<String, Value>,
    limits: Limits,
    partial: bool,
) -> (
    Result<(ResultSet, bool, bool), QueryError>,
    u64,
    crate::demand::Frontier,
) {
    run_plan_open(plan, store, params, limits, partial)
}

#[allow(clippy::type_complexity)]
fn run_plan_open(
    plan: &Plan,
    store: &dyn GraphStore,
    params: &BTreeMap<String, Value>,
    limits: Limits,
    partial: bool,
) -> (
    Result<(ResultSet, bool, bool), QueryError>,
    u64,
    crate::demand::Frontier,
) {
    let first = run_once(plan, store, params, limits, partial, true);
    // Two equal values of different kinds (`1` and `1.0`) met in a group of a projection that went breadth first on an
    // end node's property (#414): which one is kept depends on the order of the rows, so the query runs again on the walk.
    if first.2 {
        let (result, steps, _, second) = run_once(plan, store, params, limits, partial, false);
        // What either run read through an open end is demanded (a sorted union, so the demand does not depend on the order).
        let mut frontier = first.3;
        frontier.nodes.extend(second.nodes);
        return (result, first.1.saturating_add(steps), frontier);
    }
    (first.0, first.1, first.3)
}

#[allow(clippy::type_complexity)]
fn run_once(
    plan: &Plan,
    store: &dyn GraphStore,
    params: &BTreeMap<String, Value>,
    limits: Limits,
    partial: bool,
    props_reach: bool,
) -> (
    Result<(ResultSet, bool, bool), QueryError>,
    u64,
    bool,
    crate::demand::Frontier,
) {
    let run = Run {
        props_reach,
        edge_slot: Cell::new(None),
        edge_shared: Cell::new(false),
        optional_reach: Cell::new(None),
        first_path: RefCell::new(None),
        exists_sets: RefCell::new(HashMap::new()),
        param_sets: RefCell::new(HashMap::new()),
        literal_sets: RefCell::new(HashMap::new()),
        guard: Cell::new(false),
        mixed: Cell::new(false),
        budget: Cell::new(limits.max_steps),
        nested: Cell::new(0),
        partial,
        truncated: Cell::new(false),
        exceeded: Cell::new(false),
        over_steps: Cell::new(false),
        store,
        params,
        limits,
        steps: Cell::new(0),
        slots: Cell::new(plan.slots),
        locals: RefCell::new(Vec::new()),
        adj: RefCell::new(Adjacency::new(store.node_count())),
        first_only: Cell::new(false),
        cap: Cell::new(usize::MAX),
        cap_hit: Cell::new(false),
        cap_stopped: Cell::new(false),
    };
    let result = run
        .run(plan)
        .map(|result| (result, run.truncated.get(), run.exceeded.get()));
    let frontier = crate::demand::Frontier {
        nodes: run.adj.borrow().frontier().clone(),
    };
    (result, run.steps.get(), run.mixed.get(), frontier)
}

/// What a run knows of one `EXISTS` with a variable-length step (#415): the steps its start nodes cost one by one so far,
/// and, once those exceeded the cost of one search from the targets, the answer for every node.
#[derive(Default)]
struct MultiSource {
    spent: u64,
    /// `(target, reaches)` per node: the node matches the far end of the pattern; the node has a path of `1..=max` edges to
    /// a target (a target itself is decided by its own search).
    built: Option<(Vec<bool>, Vec<bool>)>,
}

struct Run<'a> {
    /// Whether a projection or grouping of an end node's properties may go breadth first (#414); off for the second run.
    props_reach: bool,
    /// The multi-source answers of the `EXISTS` subqueries of this run (#415), by the address of the `Exists`.
    exists_sets: RefCell<HashMap<usize, MultiSource>>,
    /// The membership sets of the list parameters of `x IN $list` (#575), by the name of the parameter: built once per run.
    param_sets: RefCell<HashMap<String, Rc<ListSet>>>,
    /// The same for a long literal list, by the address of its `Expr` and the address of its items (checked on reuse).
    literal_sets: RefCell<HashMap<usize, (usize, Rc<ListSet>)>>,
    /// While the expansion of an edge reach runs (#404): the slot its `UNWIND` binds. The step then binds one row per edge
    /// seen within the depth instead of one per path.
    edge_slot: Cell<Option<Slot>>,
    /// With `edge_slot`: the rest of the plan reads nothing but the edge, so an edge is kept once for all the start nodes
    /// of the step (#411), not once per start node.
    edge_shared: Cell<bool>,
    /// The index, inside the next `OPTIONAL MATCH`, of the variable-length step that goes breadth first (#411).
    optional_reach: Cell<Option<usize>>,
    /// Set by `rows_range` right before the variable-length step that is the first path of a `LIMIT 1` runs (#313, see
    /// [`first_path_decision`]) with the `WHERE` conditions on the end node that the search tests; the step takes it (and
    /// clears it) when it starts.
    first_path: RefCell<Option<Vec<Expr>>>,
    /// Set when a step went breadth first by that rule: the dedups then keep what they merge, to notice `1` against `1.0`.
    guard: Cell<bool>,
    /// Set when a dedup or a group merged two values that are equal but not the same (`1` and `1.0`).
    mixed: Cell<bool>,
    /// The work budget in force: `limits.max_steps`, and after the cut of a partial answer three times that in all.
    budget: Cell<u64>,
    /// How deep inside an `EXISTS` the run is: its exhaustion is no cut of the step that evaluates it.
    nested: Cell<u32>,
    /// Whether a variable-length step may answer with the rows it has when the work budget runs out.
    partial: bool,
    /// Set when it did.
    truncated: Cell<bool>,
    /// Set when the answer is complete but the operations after the expansion needed the extended allowance (#406).
    exceeded: Cell<bool>,
    /// Set by the tick that went over the work budget, so that this error is told from the other limit errors.
    over_steps: Cell<bool>,
    store: &'a dyn GraphStore,
    params: &'a BTreeMap<String, Value>,
    limits: Limits,
    /// Counted in a cell: an expression that goes through a list counts too.
    steps: Cell<u64>,
    slots: Cell<usize>,
    /// The variables of the comprehensions being evaluated, innermost last: each with its slot and its current item.
    locals: RefCell<Vec<(usize, Value)>>,
    /// The edges of the nodes the traversals touched, read from the store once.
    adj: RefCell<Adjacency>,
    /// Set while the last step of an existence test runs: a variable-length step may stop at its first end node.
    first_only: Cell<bool>,
    /// First-k (#413): while the operations before a `LIMIT` run for a prefix of the rows, how many rows each producer (a scan,
    /// an expansion) hands on at most; `usize::MAX` otherwise.
    cap: Cell<usize>,
    /// Set when a producer stopped at the cap, so the rows are a prefix of the full run's and maybe not all of them.
    cap_hit: Cell<bool>,
    /// Set by `arrive` right before it returns the error that unwinds a walk at the cap; the expansion that called it takes
    /// the rows found so far (no real error ever sets it).
    cap_stopped: Cell<bool>,
}

impl<'a> Run<'a> {
    fn run(&self, plan: &Plan) -> Result<ResultSet, QueryError> {
        let rows = self.rows(plan, true)?;
        Ok(ResultSet {
            columns: plan.columns.iter().map(|c| c.name.clone()).collect(),
            rows: rows
                .iter()
                .map(|row| {
                    plan.columns
                        .iter()
                        .map(|Column { slot, .. }| row[*slot].clone())
                        .collect()
                })
                .collect(),
        })
    }

    /// The rows after the last operation of `plan`.
    fn rows(&self, plan: &Plan, main: bool) -> Result<Vec<Row>, QueryError> {
        let rows: Vec<Row> = vec![vec![Value::Null; self.slots.get()]];
        self.rows_from(plan, 0, rows, main)
    }

    /// The rows after the last operation of `plan`, starting with `rows` before `plan.ops[start]`.
    ///
    /// First-k (provisional, #413): when a `LIMIT` follows only operations that hand on their rows one by one (see
    /// [`first_k_range`]), the operations before it run for a prefix of the rows first: each scan and expansion stops after
    /// `cap` rows, and the cap grows (times four) until the prefix holds `skip + limit` rows or nothing was cut. The rows are
    /// those of the full run, in its order, so `SKIP` and `LIMIT` then give its answer; only the work that was not needed is left
    /// out (and, with it, the errors it would have met).
    fn rows_from(
        &self,
        plan: &Plan,
        start: usize,
        rows: Vec<Row>,
        main: bool,
    ) -> Result<Vec<Row>, QueryError> {
        if start == 0 && !self.partial && self.nested.get() == 0 && self.cap.get() == usize::MAX {
            if let Some((end, need)) = self.first_k(plan) {
                let mut cap = need.saturating_mul(2).max(8);
                // An attempt that stops at the cap and finds too few rows is run again with a larger cap, so what it did is
                // paid twice (#411). Once eight times the cap would reach the nodes the first scan can produce, and the whole
                // run is estimated to fit well within the budget (its walks are short: see `Run::whole_run_fits`), the run is
                // the whole one (no cap): the attempts before it then each took at most an eighth of the scan's rows, and
                // together a tenth or so more of the work than the run without `LIMIT` (where the first nodes cost what the
                // others do; measured in `benchmarks/results/query-findings-2-20261210.md`). Where the paths of one start
                // can be many (a long walk), the cap stays: it is what stops the walk.
                let first_scan = self.first_scan_size(plan);
                let mut fits = None;
                let prefix = loop {
                    if cap != usize::MAX && first_scan.is_some_and(|n| cap.saturating_mul(8) >= n) {
                        // Decided only here, where it matters: it reads every node's edges once.
                        let n = first_scan.unwrap_or(0);
                        if *fits.get_or_insert_with(|| self.whole_run_fits(plan, end, n)) {
                            cap = usize::MAX;
                        }
                    }
                    self.cap.set(cap);
                    self.cap_hit.set(false);
                    let found = self.rows_range(plan, 0, end, rows.clone(), main);
                    self.cap.set(usize::MAX);
                    let found = found?;
                    if !self.cap_hit.get() || found.len() >= need {
                        break found;
                    }
                    cap = cap.saturating_mul(4);
                };
                return self.rows_range(plan, end, plan.ops.len(), prefix, main);
            }
        }
        self.rows_range(plan, start, plan.ops.len(), rows, main)
    }

    /// An upper bound of the rows the first scan of `plan` can hand on: the nodes of its label, or all nodes; `None` when the
    /// plan does not start with a scan.
    fn first_scan_size(&self, plan: &Plan) -> Option<usize> {
        let Some(Op::ScanNodes { label, .. }) = plan.ops.first() else {
            return None;
        };
        Some(match label {
            Some(l) => self
                .store
                .label_counts()
                .and_then(|counts| counts.into_iter().find(|(k, _)| k == l).map(|(_, n)| n))
                .unwrap_or(self.store.node_count()),
            None => self.store.node_count(),
        })
    }

    /// Whether the operations `plan.ops[..end]`, started from `n` rows of the first scan, cost at most an eighth of the work
    /// budget by this count: every expansion multiplies the rows by the largest number of edges any node lists in its direction
    /// (the maximum degree, read from the store once, one read of each node's edges that is not counted as steps), a variable-length one by the sum of its
    /// powers up to its depth (the hop limit for an unbounded `*`). The rows and walks are then bounded, so a hub cannot
    /// exceed it; the steps per row are a constant of the operation, so the comparison with the budget is still an estimate.
    /// It says `false` unless `plan.ops[..end]` holds only the first `ScanNodes` and `Expand`, `CheckNode`, `Project`,
    /// `Distinct` and a `Filter` without `EXISTS`: a second scan (a cartesian product), an `UNWIND` (a list of any length) or an
    /// `EXISTS` (a search per row) is work the count does not include, so such a run keeps its cap. Integer arithmetic that
    /// saturates, so the answer is the same on every platform.
    fn whole_run_fits(&self, plan: &Plan, end: usize, n: usize) -> bool {
        let mut scans = 0;
        for op in &plan.ops[..end] {
            let counted = match op {
                Op::ScanNodes { .. } => {
                    scans += 1;
                    scans == 1
                }
                Op::Filter(e) => !expr_has_exists(e),
                Op::Expand(_) | Op::CheckNode { .. } | Op::Project { .. } | Op::Distinct(_) => true,
                _ => false,
            };
            if !counted {
                return false;
            }
        }
        // The largest degree in each direction an expansion uses (one read of every node's edges for all of them).
        let wanted = |d: Direction| {
            plan.ops[..end]
                .iter()
                .any(|op| matches!(op, Op::Expand(x) if x.direction == d))
        };
        let dirs = [Direction::Out, Direction::In, Direction::Both].map(|d| (d, wanted(d)));
        let mut degrees = [1u128; 3];
        if dirs.iter().any(|(_, w)| *w) {
            let mut edges = Vec::new();
            for i in 0..self.store.node_count() {
                for (k, (d, w)) in dirs.iter().enumerate() {
                    if *w {
                        edges.clear();
                        self.store.edges_into(NodeId(i as u32), *d, &mut edges);
                        degrees[k] = degrees[k].max(edges.len() as u128);
                    }
                }
            }
        }
        let mut cost = n as u128;
        for op in &plan.ops[..end] {
            let Op::Expand(x) = op else { continue };
            let d = match x.direction {
                Direction::Out => degrees[0],
                Direction::In => degrees[1],
                Direction::Both => degrees[2],
            };
            let factor = match x.hops {
                None => d,
                Some((_, max)) => {
                    let depth = max.map_or(self.limits.max_hops, |m| m.min(self.limits.max_hops));
                    let (mut layer, mut sum) = (1u128, 1u128);
                    for _ in 0..depth {
                        layer = layer.saturating_mul(d);
                        sum = sum.saturating_add(layer);
                        if sum > u128::from(u64::MAX) {
                            break;
                        }
                    }
                    sum
                }
            };
            cost = cost.saturating_mul(factor);
        }
        cost <= u128::from(self.limits.max_steps / 8)
    }

    /// Where the first-k run of `plan` ends and how many rows it needs (`skip + limit`), or `None` when it does not apply or
    /// the counts are not plain numbers (the operations then run as they are and report the error).
    fn first_k(&self, plan: &Plan) -> Option<(usize, usize)> {
        let (end, limit) = first_k_range(plan)?;
        let steps = self.steps.get();
        let counts = (|| {
            let skip = match plan.ops.get(end) {
                Some(Op::Skip(e)) => self.count(e, "SKIP").ok()?,
                _ => 0,
            };
            Some(skip.saturating_add(self.count(limit, "LIMIT").ok()?))
        })();
        self.steps.set(steps);
        Some((end, counts?))
    }

    /// The rows after `plan.ops[..end]`, starting with `rows` before `plan.ops[start]`.
    fn rows_range(
        &self,
        plan: &Plan,
        start: usize,
        end: usize,
        mut rows: Vec<Row>,
        main: bool,
    ) -> Result<Vec<Row>, QueryError> {
        let mut i = start;
        while i < end {
            let op = &plan.ops[i];
            let edge = match op {
                Op::Expand(_) => self.edge_reach_here(plan, i),
                _ => None,
            };
            let reach = edge.is_none() && matches!(op, Op::Expand(_)) && self.reach_here(plan, i);
            // The first path of a `LIMIT 1` (#313): a search that stops at the first end node, not a walk over the paths.
            *self.first_path.borrow_mut() =
                if edge.is_none() && !reach && matches!(op, Op::Expand(_)) {
                    self.first_path_here(plan, i)
                } else {
                    None
                };
            if let Op::Optional(inner) = op {
                // A variable-length step of an `OPTIONAL MATCH` (#411): decided with the operations of the pattern and the
                // ones after it as one list; the null row of a start that reaches nothing is the `Optional`'s, unchanged.
                self.optional_reach.set(
                    optional_reach_plan(plan, i, inner)
                        .and_then(|(syn, k)| self.reach_here(&syn, k).then_some(k)),
                );
            }
            // Fused steps (#322): the answer and the steps counted are those of the operations one by one.
            let (next, used) = match op {
                Op::ScanNodes { slot, label, props } => {
                    if let Some(out) = self.edge_seek_start(plan, i, &rows)? {
                        rows = out;
                        self.within_row_limit(rows.len())?;
                        i += 2;
                        continue;
                    }
                    if i == 0 {
                        if let Some((out, used)) = self.ordered_from_index(plan)? {
                            rows = out;
                            self.within_row_limit(rows.len())?;
                            i += used;
                            continue;
                        }
                        if edge_count_shape(plan) {
                            if let Some(out) = self.edge_count_from_store(plan)? {
                                rows = out;
                                self.within_row_limit(rows.len())?;
                                i += 3;
                                continue;
                            }
                        }
                        if let Some(Op::Aggregate { keys, aggregates }) = plan.ops.get(1) {
                            if let Some(out) =
                                self.counts_from_index(*slot, label, props, keys, aggregates)?
                            {
                                rows = out;
                                self.within_row_limit(rows.len())?;
                                i += 2;
                                continue;
                            }
                        }
                    }
                    // The `WHERE` right after the scan is fused into it; one after the relationships of the pattern only
                    // names the nodes to start from (#379).
                    let (filter, fusable) = match plan.ops.get(i + 1) {
                        Some(Op::Filter(e)) => (Some(e), true),
                        _ => (later_filter(&plan.ops[i + 1..]), false),
                    };
                    self.scan_nodes(*slot, label, props, filter, fusable, rows)?
                }
                Op::Sort(keys) => {
                    let (skip, limit) = match (plan.ops.get(i + 1), plan.ops.get(i + 2)) {
                        (Some(Op::Skip(s)), Some(Op::Limit(l))) => (Some(s), Some(l)),
                        (Some(Op::Limit(l)), _) => (None, Some(l)),
                        _ => (None, None),
                    };
                    match limit {
                        Some(limit) => self.sort_top(keys, skip, limit, rows)?,
                        None => (self.sort(keys, rows)?, 1),
                    }
                }
                Op::Expand(x) if self.partial && main => {
                    let first = !self.truncated.get();
                    self.edge_slot.set(edge.map(|(slot, _)| slot));
                    self.edge_shared
                        .set(edge.is_some() && edge_rest_reads_only(plan, i, edge));
                    let out = self.expand_partial(x, rows, reach);
                    self.edge_slot.set(None);
                    self.edge_shared.set(false);
                    let out = out?;
                    let used = edge.map_or(1, |(_, used)| used);
                    if first {
                        // The first expansion: what follows it may run out of budget too (#406).
                        return self.tail_partial(plan, i + used, out, main);
                    }
                    (out, used)
                }
                Op::Expand(_) if edge.is_some() => {
                    // The edges of a reach set (#404): the expansion and the `UNWIND` of its list are one step.
                    self.edge_slot.set(edge.map(|(slot, _)| slot));
                    self.edge_shared.set(edge_rest_reads_only(plan, i, edge));
                    let out = self.apply_op(op, rows, false);
                    self.edge_slot.set(None);
                    self.edge_shared.set(false);
                    (out?, edge.map_or(1, |(_, used)| used))
                }
                _ => (self.apply_op(op, rows, reach)?, 1),
            };
            rows = next;
            self.within_row_limit(rows.len())?;
            i += used;
        }
        Ok(rows)
    }

    /// [`reach_only`] for this run; notes when the step goes breadth first only by the rule for end-node properties.
    fn reach_here(&self, plan: &Plan, i: usize) -> bool {
        if reach_decision_with(plan, i, false).is_ok() {
            return true;
        }
        if self.props_reach && reach_decision_with(plan, i, true).is_ok() {
            self.guard.set(true);
            return true;
        }
        false
    }

    /// The slot of the `UNWIND` and the number of operations the step takes (the step, an optional projection of its path,
    /// the `UNWIND`) when the variable-length step at `i` and that `UNWIND` go breadth first as the edges of a reach set
    /// (#404, #313); notes when it is by the rule for end-node properties.
    fn edge_reach_here(&self, plan: &Plan, i: usize) -> Option<(Slot, usize)> {
        let (at, _) = edge_reach_shape(plan, i)?;
        let Some(Op::Unwind { slot, .. }) = plan.ops.get(at) else {
            return None;
        };
        let used = at + 1 - i;
        if edge_reach_decision(plan, i, false).is_ok() {
            return Some((*slot, used));
        }
        if self.props_reach && edge_reach_decision(plan, i, true).is_ok() {
            self.guard.set(true);
            return Some((*slot, used));
        }
        None
    }

    /// Whether the variable-length step at `i` is the first path of a `LIMIT 1` (#313, see [`first_path_decision`]).
    fn first_path_here(&self, plan: &Plan, i: usize) -> Option<Vec<Expr>> {
        let steps = self.steps.get();
        let one = |e: &Expr| matches!(self.count(e, "LIMIT"), Ok(1));
        let ok = first_path_decision(plan, i, &one).is_ok();
        self.steps.set(steps);
        ok.then(|| first_path_filters(plan, i).into_iter().cloned().collect())
    }

    /// Whether a producer that has `found` rows stops (first-k, #413); then the rows are a prefix, and it says so.
    fn capped(&self, found: usize) -> bool {
        let stop = found >= self.cap.get() && self.nested.get() == 0;
        if stop {
            self.cap_hit.set(true);
        }
        stop
    }

    /// `n` steps of the work budget, one after the other: where a scan would have counted them one by one, it stops at
    /// the same step with the same message.
    fn tick_each(&self, n: u64) -> Result<(), QueryError> {
        let steps = self.steps.get();
        self.check_stop(steps, n)?;
        if steps.saturating_add(n) > self.budget.get() {
            let at = self.budget.get().saturating_add(1);
            self.steps.set(at);
            self.over_steps.set(self.partial || self.nested.get() == 0);
            return Err(QueryError::limit(format!(
                "stopped after {at} steps (the work budget is {})",
                self.budget.get()
            )));
        }
        self.steps.set(steps + n);
        Ok(())
    }

    /// A constant (a literal or a parameter) that is a string, for an id seek; `None` for anything else, so that the scan
    /// decides (it also owns every error a bad parameter gives).
    /// The nodes whose `id` is the string that the first property of a node pattern, `{id: <expression of the row>}`, has for
    /// this row, ascending (#429); `None` when the pattern's first property is not an `id`, the row's value is not a string, or
    /// the store cannot seek, so that the scan decides.
    fn row_id_seek(&self, props: &[(String, Expr)], row: &Row) -> Option<Vec<NodeId>> {
        let (key, expr) = props.first()?;
        if key != "id" {
            return None;
        }
        match self.eval(expr, row) {
            Ok(Value::String(id)) => self.store.nodes_by_id(&id),
            _ => None,
        }
    }

    fn anchor_string(&self, expr: &Expr) -> Option<String> {
        if !matches!(expr, Expr::Literal(_) | Expr::Param(_)) {
            return None;
        }
        match self.eval(expr, &vec![Value::Null; self.slots.get()]) {
            Ok(Value::String(s)) => Some(s),
            _ => None,
        }
    }

    /// The nodes of the ids a `WHERE` conjunct names (a string, or with `in_list` a list of strings; a literal or a parameter),
    /// ascending; `None` when the store cannot seek or the constant is anything else, so that the scan decides.
    fn id_candidates(&self, expr: &Expr, in_list: bool) -> Option<Vec<NodeId>> {
        if !in_list {
            let id = self.anchor_string(expr)?;
            return self.store.nodes_by_id(&id);
        }
        let Value::List(items) = self.anchor_value(expr)? else {
            return None;
        };
        let mut nodes: Vec<NodeId> = Vec::new();
        for item in &items {
            let Value::String(id) = item else {
                return None;
            };
            nodes.extend(self.store.nodes_by_id(id)?);
        }
        nodes.sort_unstable();
        nodes.dedup();
        Some(nodes)
    }

    /// `MATCH (n[:L] {id: X})` and `MATCH (n[:L]) WHERE n.id = X [AND …]` (X a literal or parameter), and label scans:
    /// visits only the candidate nodes (the nodes of that id, the nodes of that label, the nodes a property seek names), in
    /// the order of the scan. Every seek counts what it does (provisional, #390 for the id seek, #416 for the others): one step
    /// for the lookup of each input row and one for each candidate it yields (and one more for each of them the fused `WHERE`
    /// filter is evaluated for), so that a work budget below the node count serves an anchored query; its rows, their order
    /// and the row limit are the scan's. Returns the rows and how many operations it took (2 when the `WHERE` filter was
    /// fused in).
    fn scan_nodes(
        &self,
        slot: Slot,
        label: &Option<String>,
        props: &[(String, Expr)],
        filter: Option<&Expr>,
        fusable: bool,
        rows: Vec<Row>,
    ) -> Result<(Vec<Row>, usize), QueryError> {
        let n = self.store.node_count();
        // The first condition on `id` (as property, or as the leftmost conjunct of the WHERE): the seek.
        let mut seek: Option<(Vec<NodeId>, bool)> = None;
        if let Some((key, expr)) = props.first() {
            if key == "id" {
                if let Some(found) = self
                    .anchor_string(expr)
                    .and_then(|id| self.store.nodes_by_id(&id))
                {
                    seek = Some((found, false));
                }
            } else if let Some(found) = self.property_seek(key, expr) {
                // The properties of the pattern are checked for every node, in order; the seek only names the candidates.
                seek = Some((found.nodes, false));
            }
        } else if let Some(filter) = filter {
            if let Some((expr, in_list)) = id_conjunct(filter, slot) {
                if let Some(found) = self.id_candidates(expr, in_list) {
                    seek = Some((found, true));
                } else if in_list && fusable {
                    if let Some(found) = self.filter_seek(filter, slot) {
                        seek = Some((found, true));
                    }
                }
            } else if fusable {
                if let Some(found) = self.filter_seek(filter, slot) {
                    seek = Some((found, true));
                }
            }
        }
        // The label list, to count the rows a fused filter would have seen and to scan a label.
        let labelled = match label {
            Some(l) => self.store.nodes_labelled(l),
            None => None,
        };
        let fuse = match &seek {
            Some((_, true)) => fusable && (label.is_none() || labelled.is_some()),
            _ => false,
        };
        // A seek named by the `WHERE` leaves out nodes the scan would have handed on: the scan's row limit still applies (#379).
        let from_filter = matches!(seek, Some((_, true)));
        let candidates: Option<Vec<NodeId>> = match seek {
            Some((found, _)) => Some(found),
            None => labelled.clone(),
        };
        let Some(candidates) = candidates else {
            // No index to use: the scan as it was.
            let mut out = Vec::new();
            for row in &rows {
                // An `id` that the row decides (`UNWIND $ids AS x MATCH (a {id: x})`, #429) is a seek for this row, where a
                // scan would read every node for each of them: the same nodes in the same order, as the checks below see.
                if let Some(found) = self.row_id_seek(props, row) {
                    self.tick(1)?;
                    // The scan asks `capped` at every node, so a row that finds no node still marks the cap as hit.
                    if found.is_empty() && n > 0 && self.capped(out.len()) {
                        return Ok((out, 1));
                    }
                    for node in found {
                        if self.capped(out.len()) {
                            return Ok((out, 1));
                        }
                        self.tick(1)?;
                        if self.node_matches(node, label, props, row)? {
                            let mut next = row.clone();
                            next[slot] = Value::Node(node);
                            out.push(next);
                        }
                    }
                    continue;
                }
                for i in 0..n {
                    if self.capped(out.len()) {
                        return Ok((out, 1));
                    }
                    self.tick(1)?;
                    let node = NodeId(i as u32);
                    if self.node_matches(node, label, props, row)? {
                        let mut next = row.clone();
                        next[slot] = Value::Node(node);
                        out.push(next);
                    }
                }
            }
            return Ok((out, 1));
        };
        let per_row = match (&labelled, label) {
            (Some(list), Some(_)) => list.len(),
            _ => n,
        };
        // A seek or a label index charges what it reads (#416, as the id seek since #390): one step for the lookup of each
        // input row and one for each candidate it yields (and one more for each of them the fused `WHERE` filter is evaluated
        // for). The rows, their order and the row limit are the scan's.
        let mut out = Vec::new();
        let mut kept: Vec<(usize, usize)> = Vec::new(); // (row, out index), for a fused filter
        for (r, row) in rows.iter().enumerate() {
            self.tick_each(1)?;
            for c in &candidates {
                if !fuse && self.capped(out.len()) {
                    return Ok((out, 1));
                }
                self.tick_each(1)?;
                if self.node_matches(*c, label, props, row)? {
                    let mut next = row.clone();
                    next[slot] = Value::Node(*c);
                    if fuse {
                        kept.push((r, out.len()));
                    }
                    out.push(next);
                }
            }
        }
        if !fuse {
            if from_filter && (label.is_none() || labelled.is_some()) {
                self.within_row_limit(per_row.saturating_mul(rows.len()))?;
            }
            return Ok((out, 1));
        }
        // The scan alone would have handed on `per_row` rows for every row, then the filter ticked once for each.
        self.within_row_limit(per_row.saturating_mul(rows.len()))?;
        let filter = filter.expect("fused with a filter");
        let mut result = Vec::new();
        for (_, index) in kept {
            self.tick_each(1)?;
            if truth(&self.eval(filter, &out[index])?, "WHERE")? == Some(true) {
                result.push(std::mem::take(&mut out[index]));
            }
        }
        Ok((result, 2))
    }

    /// A constant (a literal or a parameter, or a list of them) for a seek; `None` for anything else, so that the scan decides.
    fn anchor_value(&self, expr: &Expr) -> Option<Value> {
        let constant = |e: &Expr| matches!(e, Expr::Literal(_) | Expr::Param(_));
        let ok = match expr {
            Expr::List(items) => items.iter().all(constant),
            e => constant(e),
        };
        if !ok {
            return None;
        }
        self.eval(expr, &vec![Value::Null; self.slots.get()]).ok()
    }

    /// The nodes whose payload property `key` equals the constant `expr` (provisional, #304), when the store seeks it.
    fn property_seek(&self, key: &str, expr: &Expr) -> Option<crate::store::PropertySeek> {
        match self.anchor_value(expr)? {
            Value::List(_)
            | Value::Null
            | Value::Map(_)
            | Value::Node(_)
            | Value::Edge(_)
            | Value::Path(_) => None,
            value => self.store.nodes_with_property(key, &value),
        }
    }

    /// The candidates of a `WHERE` whose leftmost condition is `n.key = X`, `n.key IN [X, …]`, `n.key < X` (also `<=`, `>`, `>=`,
    /// and the constant on the left) or `n.key STARTS WITH X` on a payload key with a constant: the nodes where it is true, ascending (provisional, #304). A rejected row has nothing after the condition
    /// evaluated when the condition is the whole `WHERE`, or when it is false (not null) for every node that is not a
    /// candidate: that is what `total` says.
    fn filter_seek(&self, filter: &Expr, slot: Slot) -> Option<Vec<NodeId>> {
        self.filter_seek_side(filter, slot, false)
            .map(|ids| ids.into_iter().map(NodeId).collect())
    }

    /// [`Run::filter_seek`] for the nodes (`edges` false) or for the edges (`edges` true, #539) of the store: the positions
    /// that the seeks of the store name, ascending.
    fn filter_seek_side(&self, filter: &Expr, slot: Slot, edges: bool) -> Option<Vec<u32>> {
        fn leftmost(filter: &Expr) -> (&Expr, bool) {
            match filter {
                Expr::Binary(BinOp::And, left, _) => (leftmost(left).0, false),
                other => (other, true),
            }
        }
        let (condition, exact) = leftmost(filter);
        let on_slot = |e: &Expr| matches!(e, Expr::Property(base, _) if **base == Expr::Slot(slot));
        let key_of = |e: &Expr| match e {
            Expr::Property(_, key) => key.clone(),
            _ => String::new(),
        };
        let found = match condition {
            Expr::Compare(a, links) => {
                let [(op, b)] = links.as_slice() else {
                    return None;
                };
                let (property, constant, flipped) = if on_slot(a) {
                    (&**a, b, false)
                } else if on_slot(b) {
                    (b, &**a, true)
                } else {
                    return None;
                };
                if *op == CmpOp::Eq {
                    self.seek_equal(edges, &key_of(property), constant)?
                } else {
                    // `c < n.k` is `n.k > c`.
                    let op = match (op, flipped) {
                        (CmpOp::Ne, _) => return None,
                        (op, false) => *op,
                        (CmpOp::Lt, true) => CmpOp::Gt,
                        (CmpOp::Gt, true) => CmpOp::Lt,
                        (CmpOp::Le, true) => CmpOp::Ge,
                        (CmpOp::Ge, true) => CmpOp::Le,
                        (op, true) => *op,
                    };
                    let value = match self.anchor_value(constant)? {
                        v @ (Value::Int(_)
                        | Value::Float(_)
                        | Value::String(_)
                        | Value::Bool(_)) => v,
                        _ => return None,
                    };
                    let range = match op {
                        CmpOp::Lt => PropertyRange::Lt(value),
                        CmpOp::Le => PropertyRange::Le(value),
                        CmpOp::Gt => PropertyRange::Gt(value),
                        _ => PropertyRange::Ge(value),
                    };
                    self.seek_range(edges, &key_of(property), &range)?
                }
            }
            Expr::Binary(BinOp::StartsWith, property, prefix) if on_slot(property) => {
                let Value::String(prefix) = self.anchor_value(prefix)? else {
                    return None;
                };
                self.seek_range(edges, &key_of(property), &PropertyRange::StartsWith(prefix))?
            }
            Expr::In(property, list) if on_slot(property) => {
                let key = key_of(property);
                let Value::List(items) = self.anchor_value(list)? else {
                    return None;
                };
                let mut nodes: Vec<u32> = Vec::new();
                let mut total = true;
                for item in &items {
                    if matches!(item, Value::List(_) | Value::Null | Value::Map(_)) {
                        return None;
                    }
                    let one = self.seek_equal_value(edges, &key, item)?;
                    total &= one.1;
                    nodes.extend(one.0);
                }
                nodes.sort_unstable();
                nodes.dedup();
                (nodes, total)
            }
            _ => return None,
        };
        (exact || found.1).then_some(found.0)
    }

    /// The positions of the nodes (or edges) whose property `key` equals the constant `expr`, with whether all have a value.
    fn seek_equal(&self, edges: bool, key: &str, expr: &Expr) -> Option<(Vec<u32>, bool)> {
        match self.anchor_value(expr)? {
            Value::List(_)
            | Value::Null
            | Value::Map(_)
            | Value::Node(_)
            | Value::Edge(_)
            | Value::Path(_) => None,
            value => self.seek_equal_value(edges, key, &value),
        }
    }

    fn seek_equal_value(&self, edges: bool, key: &str, value: &Value) -> Option<(Vec<u32>, bool)> {
        if edges {
            let found = self.store.edges_with_property(key, value)?;
            Some((found.edges.iter().map(|e| e.0).collect(), found.total))
        } else {
            let found = self.store.nodes_with_property(key, value)?;
            Some((found.nodes.iter().map(|n| n.0).collect(), found.total))
        }
    }

    fn seek_range(
        &self,
        edges: bool,
        key: &str,
        range: &PropertyRange,
    ) -> Option<(Vec<u32>, bool)> {
        if edges {
            let found = self.store.edges_in_range(key, range)?;
            Some((found.edges.iter().map(|e| e.0).collect(), found.total))
        } else {
            let found = self.store.nodes_in_range(key, range)?;
            Some((found.nodes.iter().map(|n| n.0).collect(), found.total))
        }
    }

    /// A pattern of one relationship that starts from nodes nobody anchors, `MATCH ()-[r:T {k: v}]->()` or the same with
    /// `WHERE r.k > v` (the scan at `plan.ops[i]` and the one-hop expansion after it), starts from the edges that the store
    /// names for the condition instead of from every node (provisional, #539). The rows, their order (by the node the
    /// expansion starts at, then by edge) and the row limit are the scan's; steps are one for the lookup of each input row
    /// and one for each candidate edge. Not done (the scan decides) when the store cannot seek the key, when the run keeps
    /// only a prefix of the rows (a `LIMIT` without `ORDER BY`, `overBudget: "answer"`) or is inside `EXISTS`.
    ///
    /// The candidates are named, mapped to (start node, edge, other end) and sorted once per call, before the loop over the
    /// input rows, so with many input rows (a second `MATCH`) the cost is the rows' own, rows × candidates, and no sort per
    /// row. An `OPTIONAL MATCH` runs its pattern through `apply_op` row by row and never calls this: the seek is not taken
    /// there (#546), so nothing is sorted per row either.
    fn edge_seek_start(
        &self,
        plan: &Plan,
        i: usize,
        rows: &[Row],
    ) -> Result<Option<Vec<Row>>, QueryError> {
        if self.partial || self.nested.get() != 0 || self.cap.get() != usize::MAX {
            return Ok(None);
        }
        let Some(shape) = edge_seek_shape(plan, i) else {
            return Ok(None);
        };
        let Op::ScanNodes { slot, .. } = &plan.ops[i] else {
            return Ok(None);
        };
        let x = shape.expand;
        let mut candidates: Option<Vec<u32>> = None;
        if let Some((key, expr)) = shape.equal {
            // The properties of the pattern are checked for every candidate, in order; the seek only names them.
            candidates = self.seek_equal(true, key, expr).map(|found| found.0);
        }
        if candidates.is_none() {
            if let Some(filter) = shape.filter {
                candidates = self.filter_seek_side(filter, x.rel, true);
            }
        }
        let Some(candidates) = candidates else {
            return Ok(None);
        };
        // (start node of the expansion, edge, the node at the other end), in the order the scan meets them: by start node,
        // then by edge. A self-loop is one step of an undirected expansion.
        let mut pairs: Vec<(u32, u32, u32)> = Vec::with_capacity(candidates.len());
        for &e in &candidates {
            let Some((source, target)) = self.store.edge_ends(EdgeId(e)) else {
                return Ok(None);
            };
            match x.direction {
                Direction::Out => pairs.push((source.0, e, target.0)),
                Direction::In => pairs.push((target.0, e, source.0)),
                Direction::Both => {
                    pairs.push((source.0, e, target.0));
                    if source != target {
                        pairs.push((target.0, e, source.0));
                    }
                }
            }
        }
        pairs.sort_unstable();
        // The scan hands on every node, whatever follows.
        self.within_row_limit(self.store.node_count().saturating_mul(rows.len()))?;
        let mut out = Vec::new();
        for row in rows {
            self.tick_each(1)?;
            for &(start, e, other) in &pairs {
                self.tick_each(1)?;
                let edge = EdgeId(e);
                if !self.edge_fits(x, edge, row, &[])? {
                    continue;
                }
                let mut next = row.clone();
                next[*slot] = Value::Node(NodeId(start));
                next[x.rel] = Value::Edge(edge);
                next[x.to] = Value::Node(NodeId(other));
                out.push(next);
                self.within_row_limit(out.len())?;
            }
        }
        Ok(Some(out))
    }

    /// `MATCH (n[:L]) [WHERE n.k IS NOT NULL] RETURN … ORDER BY n.k [DESC] [SKIP s] LIMIT k` as the first operations of a plan
    /// (provisional, #304), read from the store's order of `k`: the page only, with the steps and limits of the operations one
    /// by one. Used only when those operations would run to the end within the budget and the row limit (otherwise they run
    /// as they are and say what stops them), and when the page is a cut of the rows. Returns the rows and the operations taken.
    fn ordered_from_index(&self, plan: &Plan) -> Result<Option<(Vec<Row>, usize)>, QueryError> {
        let ops = &plan.ops;
        let Some(Op::ScanNodes { slot, label, props }) = ops.first() else {
            return Ok(None);
        };
        if !props.is_empty() {
            return Ok(None);
        }
        let is_property = |e: &Expr| -> Option<String> {
            match e {
                Expr::Property(base, key) if **base == Expr::Slot(*slot) => Some(key.clone()),
                _ => None,
            }
        };
        let mut at = 1;
        let mut present_key: Option<String> = None;
        if let Some(Op::Filter(Expr::IsNull(inner, true))) = ops.get(at) {
            present_key = Some(match is_property(inner) {
                Some(k) => k,
                None => return Ok(None),
            });
            at += 1;
        }
        let mut project: Option<&Vec<(Expr, Slot)>> = None;
        if let Some(Op::Project {
            items,
            distinct: false,
        }) = ops.get(at)
        {
            for (expr, _) in items {
                let clean = match expr {
                    Expr::Slot(s) => s == slot,
                    e => is_property(e).is_some_and(|k| self.store.property_reads_cleanly(&k)),
                };
                if !clean {
                    return Ok(None);
                }
            }
            project = Some(items);
            at += 1;
        }
        let Some(Op::Sort(keys)) = ops.get(at) else {
            return Ok(None);
        };
        let [sort] = keys.as_slice() else {
            return Ok(None);
        };
        let key = match &sort.expr {
            Expr::Slot(p) => {
                let Some((e, _)) = project.and_then(|items| items.iter().find(|(_, s)| s == p))
                else {
                    return Ok(None);
                };
                match is_property(e) {
                    Some(k) => k,
                    None => return Ok(None),
                }
            }
            e => match is_property(e) {
                Some(k) => k,
                None => return Ok(None),
            },
        };
        if present_key.as_ref().is_some_and(|k| *k != key) {
            return Ok(None);
        }
        at += 1;
        let (skip, limit) = match (ops.get(at), ops.get(at + 1)) {
            (Some(Op::Skip(s)), Some(Op::Limit(l))) => (Some(s), l),
            (Some(Op::Limit(l)), _) => (None, l),
            _ => return Ok(None),
        };
        let used = at + if skip.is_some() { 2 } else { 1 };
        // The counts as `sort_top` reads them (a bad count is reported by the plain operations).
        let steps = self.steps.get();
        let counts = (|| -> Result<(usize, usize), QueryError> {
            let s = match skip {
                Some(e) => self.count(e, "SKIP")?,
                None => 0,
            };
            Ok((s, self.count(limit, "LIMIT")?))
        })();
        self.steps.set(steps);
        let Ok((skipped, take)) = counts else {
            return Ok(None);
        };
        let Some(page) = self.store.nodes_ordered_by(
            &key,
            label.as_deref(),
            sort.descending,
            present_key.is_some(),
            skipped,
            take,
        ) else {
            return Ok(None);
        };
        let after_scan = page.candidates;
        let at_sort = if present_key.is_some() {
            page.with_value
        } else {
            page.candidates
        };
        if skipped.saturating_add(take) >= at_sort {
            return Ok(None);
        }
        // The steps are what the index reads (#416): one for the lookup, one for each entry it passes (the skipped ones and the
        // page). The scan, filter and sort the plan replaces would have counted every node and every row. The row limit is theirs.
        if after_scan > self.limits.max_rows || at_sort > self.limits.max_rows {
            return Ok(None);
        }
        let total = 1u64
            .saturating_add(skipped as u64)
            .saturating_add(page.nodes.len() as u64);
        self.tick_each(total)?;
        let mut rows = Vec::with_capacity(page.nodes.len());
        for node in &page.nodes {
            let mut row = vec![Value::Null; self.slots.get()];
            row[*slot] = Value::Node(*node);
            if let Some(items) = project {
                let source = row.clone();
                for (expr, to) in items {
                    row[*to] = self.eval(expr, &source)?;
                }
            }
            rows.push(row);
        }
        Ok(Some((rows, used)))
    }

    /// `MATCH ()-[r]->() RETURN count(*)` (see [`edge_count_shape`]), first operations of the plan, answered with the store's
    /// number of edges (provisional, #417): one step for the read. `None` when the scan or the expansion alone would stop on the
    /// row limit (the operations run as they are and say so).
    fn edge_count_from_store(&self, plan: &Plan) -> Result<Option<Vec<Row>>, QueryError> {
        let Some(Op::Aggregate { aggregates, .. }) = plan.ops.get(2) else {
            return Ok(None);
        };
        let edges = self.store.edge_count();
        if edges > self.limits.max_rows || self.store.node_count() > self.limits.max_rows {
            return Ok(None);
        }
        self.tick_each(1)?;
        let mut row = vec![Value::Null; self.slots.get()];
        for a in aggregates {
            row[a.slot] = Value::Int(edges as i64);
        }
        Ok(Some(vec![row]))
    }

    /// `MATCH (n) RETURN labels(n) | n.kind, count(*) | count(n)` and `MATCH (n:L) RETURN count(*)`, first operations of the
    /// plan, read from the store's label counts. The groups come in the order a scan meets them, and the steps are those
    /// of what it reads (#416). `None` when it does not apply (the operations run as they are).
    fn counts_from_index(
        &self,
        slot: Slot,
        label: &Option<String>,
        props: &[(String, Expr)],
        keys: &[(Expr, Slot)],
        aggregates: &[Aggregate],
    ) -> Result<Option<Vec<Row>>, QueryError> {
        if !props.is_empty() {
            return Ok(None);
        }
        let counts_only = aggregates.iter().all(|a| {
            a.func == AggFunc::Count
                && !a.distinct
                && match &a.arg {
                    None => true,
                    Some(Expr::Slot(s)) => *s == slot,
                    _ => false,
                }
        });
        let by_label = match keys {
            [] => false,
            [(Expr::Property(base, key), _)]
                if label.is_none() && key == "kind" && **base == Expr::Slot(slot) =>
            {
                true
            }
            [(Expr::Call(Function::Labels, args), _)]
                if label.is_none() && args.as_slice() == [Expr::Slot(slot)] =>
            {
                true
            }
            _ => return Ok(None),
        };
        if !counts_only {
            return Ok(None);
        }
        let Some(counts) = self.store.label_counts() else {
            return Ok(None);
        };
        let n = self.store.node_count();
        let matched = match label {
            Some(l) => counts.iter().find(|(c, _)| c == l).map_or(0, |(_, k)| *k),
            None => n,
        };
        // The scan alone would stop at this many rows; let the operations say so.
        if matched > self.limits.max_rows {
            return Ok(None);
        }
        // What it reads (#416): one step for the lookup and one for each count it takes (the groups, or the one label's).
        self.tick_each(1)?;
        self.tick_each(if by_label { counts.len() as u64 } else { 1 })?;
        let count = |k: usize| Value::Int(k as i64);
        let mut out = Vec::new();
        if !by_label {
            let mut row = vec![Value::Null; self.slots.get()];
            for a in aggregates {
                row[a.slot] = count(matched);
            }
            out.push(row);
        } else {
            let key = match &keys[0].0 {
                Expr::Call(..) => 1,
                _ => 0,
            };
            for (name, k) in counts {
                let mut row = vec![Value::Null; self.slots.get()];
                row[keys[0].1] = if key == 1 {
                    Value::List(vec![Value::String(name)])
                } else {
                    Value::String(name)
                };
                for a in aggregates {
                    row[a.slot] = count(k);
                }
                out.push(row);
            }
        }
        Ok(Some(out))
    }

    /// `ORDER BY … [SKIP s] LIMIT k` as one step when fewer than all rows are kept: a bounded heap of the `s + k` best
    /// rows, ties broken by the order the rows came in (what the stable sort of all rows gives). The key values are
    /// computed in the same order and with the same steps as in the sort. Returns the rows and how many operations it took;
    /// when it does not apply (a bad count, or nothing to cut) it runs the plain sort and takes one.
    fn sort_top(
        &self,
        sort_keys: &[SortKey],
        skip: Option<&Expr>,
        limit: &Expr,
        rows: Vec<Row>,
    ) -> Result<(Vec<Row>, usize), QueryError> {
        let steps = self.steps.get();
        let counts = (|| -> Result<(usize, usize), QueryError> {
            let s = match skip {
                Some(e) => self.count(e, "SKIP")?,
                None => 0,
            };
            Ok((s, self.count(limit, "LIMIT")?))
        })();
        // A count that is wrong is reported after the sort has run, as ever; so the plain operations decide.
        let kept = match counts {
            Ok((s, k)) if s.saturating_add(k) < rows.len() => Some((s, s + k)),
            _ => None,
        };
        self.steps.set(steps);
        let Some((skipped, kept)) = kept else {
            return Ok((self.sort(sort_keys, rows)?, 1));
        };
        let used = if skip.is_some() { 3 } else { 2 };
        let mut heap: std::collections::BinaryHeap<Ranked> =
            std::collections::BinaryHeap::with_capacity(kept + 1);
        for (seq, row) in rows.into_iter().enumerate() {
            self.tick(1)?;
            let mut values = Vec::with_capacity(sort_keys.len());
            for key in sort_keys {
                values.push(self.eval(&key.expr, &row)?);
            }
            let item = Ranked {
                keys: sort_keys,
                values,
                seq,
                row,
            };
            if heap.len() < kept {
                heap.push(item);
            } else if heap.peek().is_some_and(|worst| item < *worst) {
                heap.pop();
                heap.push(item);
            }
        }
        // The steps and the limits of the operations after the sort: the same counts, evaluated again.
        let out: Vec<Row> = heap
            .into_sorted_vec()
            .into_iter()
            .skip(skipped)
            .map(|r| r.row)
            .collect();
        if let Some(e) = skip {
            self.count(e, "SKIP")?;
        }
        self.count(limit, "LIMIT")?;
        Ok((out, used))
    }

    fn within_row_limit(&self, rows: usize) -> Result<(), QueryError> {
        if rows > self.limits.max_rows {
            return Err(QueryError::limit(format!(
                "stopped: more than {} rows (the row limit) after {} steps",
                self.limits.max_rows,
                self.steps.get()
            )));
        }
        Ok(())
    }

    /// `UNION`: every branch under the same budget, one after the other.
    fn union(&self, branches: &[Plan], distinct: bool) -> Result<Vec<Row>, QueryError> {
        let slots = self.slots.get();
        let mut seen = HashSet::new(); // only to find a row seen before; never iterated
        let mut out: Vec<Row> = Vec::new();
        for branch in branches {
            self.slots.set(branch.slots);
            let rows = self.rows(branch, false);
            self.slots.set(slots);
            for row in rows? {
                self.tick(1)?;
                let mut next = vec![Value::Null; slots];
                for (to, column) in next.iter_mut().zip(&branch.columns) {
                    *to = row[column.slot].clone();
                }
                if distinct && !seen.insert(group_key(next.iter())) {
                    continue;
                }
                out.push(next);
                self.within_row_limit(out.len())?;
            }
        }
        Ok(out)
    }

    fn adj_row(&self, node: NodeId, direction: Direction) -> AdjRow<'a> {
        self.adj.borrow_mut().range(self.store, node, direction)
    }

    #[inline]
    fn adj_edge(&self, row: &AdjRow<'_>, position: usize) -> EdgeRef {
        match row {
            AdjRow::Direct(r) => r.get(position),
            AdjRow::Lazy {
                start,
                len: _,
                direction,
            } => self.adj.borrow().edge(*direction, start + position),
        }
    }

    /// `EXISTS`: whether the sub-plan gives a row for `outer`. Depth first, one row at a time, so that it stops at the
    /// first row that gets through every operation; the steps counted are those of the candidates looked at, which
    /// depend on the store's order only.
    fn exists(&self, e: &Exists, outer: &Row) -> Result<bool, QueryError> {
        self.tick(1)?;
        let multi = exists_multi_decision(e).ok();
        if let Some((_, from)) = multi {
            if let Value::Node(a) = &outer[from] {
                if let Some(answer) = self.multi_answer(e, *a) {
                    return Ok(answer);
                }
            }
        }
        let steps_before = self.steps.get();
        let mut row = vec![Value::Null; e.plan.slots];
        for (from, to) in &e.imports {
            row[*to] = outer[*from].clone();
        }
        let before = self.slots.replace(e.plan.slots);
        // The edge reach of an outer step (`edge_slot`) is not the sub-plan's: it must not turn its steps into one.
        let edge_slot = self.edge_slot.take();
        self.nested.set(self.nested.get() + 1);
        let found = self.exists_from(&e.plan, 0, row);
        self.edge_slot.set(edge_slot);
        self.nested.set(self.nested.get() - 1);
        self.slots.set(before);
        let found = found?;
        if let Some((x, _)) = multi {
            self.multi_account(e, x, self.steps.get().saturating_sub(steps_before))?;
        }
        Ok(found)
    }

    /// The answer of the multi-source search for the start node `a`, once built (#415); `None` before, and for a node that is
    /// a target itself (its own search decides: a path of one or more edges from it, or a closed one).
    fn multi_answer(&self, e: &Exists, a: NodeId) -> Option<bool> {
        let sets = self.exists_sets.borrow();
        let (target, reaches) = sets.get(&(e as *const Exists as usize))?.built.as_ref()?;
        let i = a.0 as usize;
        if target[i] {
            None
        } else {
            Some(reaches[i])
        }
    }

    /// Adds the steps one start node's search cost and, when the searches so far cost more than one search from the targets
    /// would (the nodes and edges of the store), builds that search: the answer for every later start node is then a lookup.
    /// Steps are deterministic, so is the moment of the switch; the cost is at most twice that of the searches alone.
    fn multi_account(&self, e: &Exists, x: &Expand, used: u64) -> Result<(), QueryError> {
        let key = e as *const Exists as usize;
        {
            let mut sets = self.exists_sets.borrow_mut();
            let state = sets.entry(key).or_default();
            state.spent = state.spent.saturating_add(used);
            let one_search =
                (self.store.node_count() as u64).saturating_add(self.store.edge_count() as u64);
            if state.built.is_some() || state.spent <= one_search {
                return Ok(());
            }
        }
        self.nested.set(self.nested.get() + 1);
        let built = self.multi_build(e, x);
        self.nested.set(self.nested.get() - 1);
        let built = built?;
        if let Some(state) = self.exists_sets.borrow_mut().get_mut(&key) {
            state.built = Some(built);
        }
        Ok(())
    }

    /// One breadth-first search from all targets at once over the reversed step (#415). A node not a target has a path of
    /// `1..=max` edges to a target exactly when this search reaches it within `max` edges: a shortest such walk is a simple
    /// path, so it uses no edge twice, and the edges the step may take depend on nothing in the outer row (see
    /// [`exists_multi_decision`]).
    fn multi_build(&self, e: &Exists, x: &Expand) -> Result<(Vec<bool>, Vec<bool>), QueryError> {
        let n = self.store.node_count();
        let row = vec![Value::Null; e.plan.slots];
        let max = x.hops.and_then(|(_, m)| m).map(u64::from);
        let mut target = vec![false; n];
        let mut queue: Vec<(NodeId, u64)> = Vec::new();
        for i in 0..n {
            self.tick(1)?;
            let node = NodeId(i as u32);
            if self.node_matches(node, &x.to_label, &x.to_props, &row)? {
                target[i] = true;
                queue.push((node, 0));
            }
        }
        let mut seen = target.clone();
        let mut reaches = vec![false; n];
        let reverse = match x.direction {
            Direction::Out => Direction::In,
            Direction::In => Direction::Out,
            Direction::Both => Direction::Both,
        };
        let mut next = 0;
        while next < queue.len() {
            let (node, depth) = queue[next];
            next += 1;
            if max == Some(depth) {
                continue;
            }
            let adjr = self.adj_row(node, reverse);
            for position in 0..adjr.len() {
                let found = self.adj_edge(&adjr, position);
                self.tick(1)?;
                if !self.edge_fits(x, found.edge, &row, &[])? {
                    continue;
                }
                let other = found.other.0 as usize;
                if !seen[other] {
                    seen[other] = true;
                    reaches[other] = true;
                    queue.push((found.other, depth + 1));
                }
            }
        }
        Ok((target, reaches))
    }

    fn exists_from(&self, plan: &Plan, i: usize, row: Row) -> Result<bool, QueryError> {
        let Some(op) = plan.ops.get(i) else {
            return Ok(true);
        };
        match op {
            Op::ScanNodes { slot, label, props } => {
                for n in 0..self.store.node_count() {
                    self.tick(1)?;
                    let node = NodeId(n as u32);
                    if self.node_matches(node, label, props, &row)? {
                        let mut next = row.clone();
                        next[*slot] = Value::Node(node);
                        if self.exists_from(plan, i + 1, next)? {
                            return Ok(true);
                        }
                    }
                }
                Ok(false)
            }
            Op::CheckNode { slot, label, props } => {
                self.tick(1)?;
                match &row[*slot] {
                    Value::Node(node) if self.node_matches(*node, label, props, &row)? => {
                        self.exists_from(plan, i + 1, row)
                    }
                    _ => Ok(false),
                }
            }
            Op::Filter(expr) => {
                self.tick(1)?;
                if truth(&self.eval(expr, &row)?, "WHERE")? == Some(true) {
                    self.exists_from(plan, i + 1, row)
                } else {
                    Ok(false)
                }
            }
            Op::Expand(x) if x.hops.is_none() => {
                let Value::Node(from) = &row[x.from] else {
                    return Ok(false);
                };
                let adjr = self.adj_row(*from, x.direction);
                for position in 0..adjr.len() {
                    let found = self.adj_edge(&adjr, position);
                    self.tick(1)?;
                    if !self.edge_fits(x, found.edge, &row, &[])? {
                        continue;
                    }
                    let mut out = Vec::new();
                    self.arrive(x, &row, found.other, &[found.edge], false, &mut out)?;
                    for next in out {
                        if self.exists_from(plan, i + 1, next)? {
                            return Ok(true);
                        }
                    }
                }
                Ok(false)
            }
            // A variable-length step, `OPTIONAL MATCH`, `UNWIND` and a projection give their rows at once. A step nobody
            // observes goes breadth first, and the last one stops at its first end node.
            other => {
                let reach = matches!(other, Op::Expand(_)) && exists_reach(plan, i);
                let last = i + 1 == plan.ops.len();
                let before = self.first_only.replace(last && reach);
                let rows = self.apply_op(other, vec![row], reach);
                self.first_only.set(before);
                for next in rows? {
                    if self.exists_from(plan, i + 1, next)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            }
        }
    }

    /// The look at `Limits::stop`: when `n` more steps after `before` cross a multiple of `STOP_EVERY`.
    #[inline]
    fn check_stop(&self, before: u64, n: u64) -> Result<(), QueryError> {
        if let Some(stop) = self.limits.stop {
            if before / STOP_EVERY != before.saturating_add(n) / STOP_EVERY && stop() {
                return Err(QueryError::limit(CANCELLED));
            }
        }
        Ok(())
    }

    fn tick(&self, n: usize) -> Result<(), QueryError> {
        self.check_stop(self.steps.get(), n as u64)?;
        let steps = self.steps.get().saturating_add(n as u64);
        self.steps.set(steps);
        if steps > self.budget.get() {
            self.over_steps.set(self.partial || self.nested.get() == 0);
            return Err(QueryError::limit(format!(
                "stopped after {steps} steps (the work budget is {})",
                self.budget.get()
            )));
        }
        Ok(())
    }

    /// `reach`: the operation is an `Expand` whose paths and row multiplicity nothing after it can observe (see
    /// [`reach_only`]), so a variable-length step may visit each end node once.
    fn apply_op(&self, op: &Op, rows: Vec<Row>, reach: bool) -> Result<Vec<Row>, QueryError> {
        match op {
            Op::ScanNodes { slot, label, props } => {
                Ok(self.scan_nodes(*slot, label, props, None, false, rows)?.0)
            }
            Op::CheckNode { slot, label, props } => {
                let mut out = Vec::new();
                for row in rows {
                    self.tick(1)?;
                    let keep = match &row[*slot] {
                        Value::Node(node) => self.node_matches(*node, label, props, &row)?,
                        _ => false,
                    };
                    if keep {
                        out.push(row);
                    }
                }
                Ok(out)
            }
            Op::Expand(x) => {
                let mut out = Vec::new();
                match self.expand(x, &rows, reach, &mut out) {
                    // A first-k run stopped at its cap (#413): the rows found are the prefix.
                    Err(_) if self.cap_stopped.replace(false) => {}
                    other => other?,
                }
                Ok(out)
            }
            Op::Shortest(s) => {
                let mut out = Vec::new();
                // `shortestPath` with a path predicate that is not per element (#518): the search goes through the shortest
                // paths in the documented order (as `allShortestPaths` does) and keeps the first that passes the predicate.
                let widened;
                let (s, one) = match &s.filter {
                    Some(f) if !s.all && !f.accept.is_empty() => {
                        widened = Shortest {
                            all: true,
                            ..s.clone()
                        };
                        (&widened, true)
                    }
                    _ => (s, false),
                };
                let mut shared = SharedSearches::plan(s, &rows);
                for row in &rows {
                    self.shortest(s, row, &mut shared, one, &mut out)?;
                }
                Ok(out)
            }
            Op::Optional(inner) => {
                let mut out = Vec::new();
                let reach_at = self.optional_reach.take();
                for row in rows {
                    let mut found = vec![row.clone()];
                    for (j, op) in inner.iter().enumerate() {
                        found = self.apply_op(op, found, reach_at == Some(j))?;
                    }
                    if found.is_empty() {
                        // Nothing matched: the row stays once, and what the pattern would have bound stays null.
                        out.push(row);
                    } else {
                        out.extend(found);
                    }
                }
                Ok(out)
            }
            Op::Filter(expr) => {
                let mut out = Vec::new();
                for row in rows {
                    self.tick(1)?;
                    if truth(&self.eval(expr, &row)?, "WHERE")? == Some(true) {
                        out.push(row);
                    }
                }
                Ok(out)
            }
            Op::Unwind { expr, slot } => {
                let mut out = Vec::new();
                for row in &rows {
                    match self.eval(expr, row)? {
                        Value::Null => {}
                        Value::List(items) => {
                            for item in items {
                                self.tick(1)?;
                                let mut next = row.clone();
                                next[*slot] = item;
                                out.push(next);
                            }
                        }
                        other => {
                            return Err(QueryError::runtime(format!(
                                "UNWIND expects a list, not a {}",
                                other.kind()
                            )))
                        }
                    }
                }
                Ok(out)
            }
            Op::Project { items, distinct } => {
                let mut out = Vec::with_capacity(rows.len());
                let mut seen = Dedup::new(self.guard.get());
                for row in &rows {
                    self.tick(1)?;
                    let mut next = row.clone();
                    for (expr, slot) in items {
                        next[*slot] = self.eval(expr, row)?;
                    }
                    if *distinct
                        && !seen.first(items.iter().map(|(_, slot)| &next[*slot]), &self.mixed)
                    {
                        continue;
                    }
                    out.push(next);
                }
                Ok(out)
            }
            Op::Distinct(slots) => {
                let mut seen = Dedup::new(self.guard.get());
                let mut out = Vec::new();
                for row in rows {
                    self.tick(1)?;
                    if seen.first(slots.iter().map(|s| &row[*s]), &self.mixed) {
                        out.push(row);
                    }
                }
                Ok(out)
            }
            Op::Aggregate { keys, aggregates } => self.aggregate(keys, aggregates, rows),
            Op::Sort(sort_keys) => self.sort(sort_keys, rows),
            Op::Skip(expr) => {
                let n = self.count(expr, "SKIP")?;
                Ok(rows.into_iter().skip(n).collect())
            }
            Op::Limit(expr) => {
                let n = self.count(expr, "LIMIT")?;
                Ok(rows.into_iter().take(n).collect())
            }
            Op::Union { branches, distinct } => self.union(branches, *distinct),
        }
    }

    /// The rows of an `Expand` over `rows`, appended to `out` as they are found.
    fn expand(
        &self,
        x: &Expand,
        rows: &[Row],
        reach: bool,
        out: &mut Vec<Row>,
    ) -> Result<(), QueryError> {
        let first_path = self.first_path.borrow_mut().take();
        let mut shared: Option<HashSet<u32>> = self.edge_shared.get().then(HashSet::new);
        for row in rows {
            let &Value::Node(from) = &row[x.from] else {
                continue;
            };
            match x.hops {
                None => {
                    let adjr = self.adj_row(from, x.direction);
                    for position in 0..adjr.len() {
                        let found = self.adj_edge(&adjr, position);
                        self.tick(1)?;
                        if !self.edge_fits(x, found.edge, row, &[])? {
                            continue;
                        }
                        let path = [found.edge];
                        self.arrive(x, row, found.other, &path, false, out)?;
                    }
                }
                Some((min, max)) => {
                    let max = max.map(u64::from);
                    if let Some(e) = self.edge_slot.get() {
                        self.reach_edges(x, e, row, from, max, shared.as_mut(), out)?;
                        continue;
                    }
                    if reach && min <= 1 && !x.rel_bound {
                        self.reach(x, row, from, min == 0, max, out)?;
                        continue;
                    }
                    if let (Some(filters), true) = (&first_path, min <= 1 && !x.rel_bound) {
                        self.first_path(x, row, from, min == 0, max, filters, out)?;
                        continue;
                    }
                    self.walk(x, row, from, &mut Vec::new(), u64::from(min), max, out)
                        .map_err(|e| self.walk_hint(e, min >= 2))?;
                }
            }
        }
        Ok(())
    }

    /// `shortestPath` and `allShortestPaths` for one row (provisional, #427): a breadth-first search from the start node, level
    /// by level, over the edges that fit, in the store's order; a node keeps the edge and the node it was first reached from
    /// (all the edges that reach it at its own level, for `all`). It stops at the level that reaches the end node (for one
    /// path: at the moment it does), so the work follows the search and not the graph: one step per edge looked at, and
    /// one per step back along a parent when the paths are read off.
    ///
    /// A path is a list of edges from the start to the end. Among equal paths, `shortestPath` takes the one that follows
    /// the first parent (the first edge in the order of the search) at every node, read from the end back to the start; so
    /// the choice depends on the store's edge order only. `allShortestPaths` gives every path of the minimal length, in
    /// the order of the parents of the end node, then of the parents of those, and so on back to the start (the first
    /// parent first), which is the lexicographic order of the choices made from the end.
    fn shortest(
        &self,
        s: &Shortest,
        row: &Row,
        shared: &mut SharedSearches,
        one: bool,
        out: &mut Vec<Row>,
    ) -> Result<(), QueryError> {
        let x = &s.expand;
        let (min, _) = x.hops.unwrap_or((1, None));
        let Value::Node(from) = row[x.from] else {
            return Ok(());
        };
        self.tick(1)?;
        // The nodes of a path all pass the node predicates of the `WHERE` (#518), the ends too.
        if !self.node_passes(s, from, row)? {
            return Ok(());
        }
        // With `one` the paths of a pair are offered in order, and the first that the path predicate accepts is the row (the
        // closure then ends the enumeration of this pair with `stop()`).
        let push = |out: &mut Vec<Row>, to: NodeId, edges: Vec<EdgeId>| -> Result<(), QueryError> {
            let mut next = row.clone();
            next[x.rel] = Value::List(edges.into_iter().map(Value::Edge).collect());
            if !x.to_bound {
                next[x.to] = Value::Node(to);
            }
            if one {
                if let Some(f) = &s.filter {
                    if let Some((slot, build)) = &f.path {
                        next[*slot] = self.eval(build, &next)?;
                    }
                    for accept in &f.accept {
                        self.tick(1)?;
                        if truth(&self.eval(accept, &next)?, "WHERE")? != Some(true) {
                            return Ok(());
                        }
                    }
                }
            }
            out.push(next);
            self.within_row_limit(out.len())?;
            if one {
                return Err(stop());
            }
            Ok(())
        };
        if x.to_bound {
            let Value::Node(to) = row[x.to] else {
                return Ok(());
            };
            if !self.node_passes(s, to, row)? {
                return Ok(());
            }
            if from == to {
                // Neo4j gives no path for a start equal to the end; a minimum of 0 asks for the path of no edges.
                return if min == 0 {
                    stopped(push(out, to, Vec::new()))
                } else {
                    Ok(())
                };
            }
            // Many ends of one start, or many starts of one end (a batch): one search for the group, stopping when it has
            // reached them all, and the paths read off it for each row.
            if ONE_SIDED.with(Cell::get) {
                let ends = HashSet::from([to]);
                let (parents, _) =
                    self.shortest_search(s, row, from, x.direction, Stop::All(&ends))?;
                if parents.contains_key(&to) {
                    stopped(
                        self.shortest_paths(s, &parents, from, to, true, &mut |edges| {
                            push(out, to, edges)
                        }),
                    )?;
                }
                return Ok(());
            }
            let group = shared.group_of(from, to);
            let limit = 2 * self.store.edge_count() as u64;
            if let Some((key, forward)) = group.filter(|&(k, f)| shared.shared(k, f, limit)) {
                if !shared.found.contains_key(&(key, forward)) {
                    let ends = shared.targets(key, forward);
                    let direction = if forward {
                        x.direction
                    } else {
                        reversed(x.direction)
                    };
                    let (parents, _) =
                        self.shortest_search(s, row, key, direction, Stop::All(&ends))?;
                    shared.put(key, forward, parents);
                }
                let parents = shared.get(key, forward);
                let (root, end) = if forward { (from, to) } else { (to, from) };
                if parents.contains_key(&end) {
                    stopped(
                        self.shortest_paths(s, parents, root, end, forward, &mut |edges| {
                            push(out, to, edges)
                        }),
                    )?;
                }
                shared.done(key, forward, if forward { to } else { from });
                return Ok(());
            }
            let before = self.steps.get();
            stopped(self.shortest_between(s, row, from, to, &mut |edges| push(out, to, edges)))?;
            if let Some((key, forward)) = group {
                shared.spend(key, forward, self.steps.get() - before);
                shared.done(key, forward, if forward { to } else { from });
            }
            return Ok(());
        }
        // A free end node: one search from the start gives the shortest paths to every node it reaches (#411), in the order
        // the search finds them (the start itself first, for a minimum of 0), where one search per pair of nodes would
        // give the same rows at the cost of the whole graph for every start. A start that repeats in the rows (a batch
        // with the same id twice) is searched once.
        let found = match shared.free.get(&from) {
            Some(found) => found.clone(),
            None => {
                let found = std::rc::Rc::new(self.shortest_search(
                    s,
                    row,
                    from,
                    x.direction,
                    Stop::Never,
                )?);
                if shared.repeats(from) {
                    shared.free.insert(from, found.clone());
                }
                found
            }
        };
        let (parents, order) = (&found.0, &found.1);
        let candidates = (min == 0)
            .then_some(from)
            .into_iter()
            .chain(order.iter().copied());
        for to in candidates {
            if !self.node_matches(to, &x.to_label, &x.to_props, row)? {
                continue;
            }
            if to == from {
                stopped(push(out, to, Vec::new()))?;
            } else {
                stopped(
                    self.shortest_paths(s, parents, from, to, true, &mut |edges| {
                        push(out, to, edges)
                    }),
                )?;
            }
        }
        shared.left(from);
        Ok(())
    }

    /// The shortest paths between two nodes that differ (point to point), by a breadth-first search from both ends that
    /// always grows the side whose frontier has fewer edges to look at, a whole level at a time, and stops at the level
    /// where they meet: the work follows about `2 * b^(d/2)` edges for branching `b` and distance `d`, where a search from
    /// the start alone looks at about `b^d` (#429). The backward side follows the edges the other way round. The nodes where
    /// they meet are those of the level just grown that the other side has reached; every shortest path goes through
    /// exactly one of them at the same position, so the paths are, for each meeting node, every forward path to it followed
    /// by every backward path from it (for `shortestPath` the first meeting node, one path of each side), without repeats.
    /// One step per edge looked at, as in [`Run::shortest_search`]. A side that has run out of nodes, or a total of the
    /// maximum edges without a meeting, ends it with no path; an unbounded `*` that needs more edges than the hop limit is
    /// the limit error.
    fn shortest_between(
        &self,
        s: &Shortest,
        row: &Row,
        from: NodeId,
        to: NodeId,
        found: &mut dyn FnMut(Vec<EdgeId>) -> Result<(), QueryError>,
    ) -> Result<(), QueryError> {
        let x = &s.expand;
        let (_, max) = x.hops.unwrap_or((1, None));
        let mut fwd = Side::new(from, x.direction);
        let mut bwd = Side::new(to, reversed(x.direction));
        let meeting = loop {
            if fwd.frontier.is_empty() || bwd.frontier.is_empty() {
                return Ok(());
            }
            let total = fwd.depth + bwd.depth;
            match max {
                Some(m) if total >= u64::from(m) => return Ok(()),
                None if total >= u64::from(self.limits.max_hops) => {
                    let cap = self.limits.max_hops;
                    return Err(QueryError::limit(format!(
                        "stopped: a path of an unbounded `*` is longer than {cap} edges (the hop limit)"
                    )));
                }
                _ => {}
            }
            let forward = self.frontier_cost(&fwd) <= self.frontier_cost(&bwd);
            let hits = if forward {
                self.grow(s, row, &mut fwd, &bwd.dist)?
            } else {
                self.grow(s, row, &mut bwd, &fwd.dist)?
            };
            if !hits.is_empty() {
                break hits;
            }
        };
        for meet in meeting {
            let mut behind: Vec<Vec<EdgeId>> = Vec::new();
            self.paths_back(s, &bwd.parents, to, meet, false, &mut |edges| {
                behind.push(edges);
                Ok(())
            })?;
            self.paths_back(s, &fwd.parents, from, meet, true, &mut |edges| {
                for later in &behind {
                    self.tick(1)?;
                    let mut whole = edges.clone();
                    whole.extend_from_slice(later);
                    found(whole)?;
                }
                Ok(())
            })?;
            if !s.all {
                break;
            }
        }
        Ok(())
    }

    /// How many edges the next level of a side looks at.
    fn frontier_cost(&self, side: &Side) -> usize {
        side.frontier
            .iter()
            .map(|&n| self.adj_row(n, side.direction).len())
            .sum()
    }

    /// One level of a side of [`Run::shortest_between`]: each node reached first over an edge that fits keeps the edge and
    /// the node it came from (all of those of its own level for `all`). Returns the new nodes that `other` has reached
    /// (for one path, stops at the first).
    fn grow(
        &self,
        s: &Shortest,
        row: &Row,
        side: &mut Side,
        other: &HashMap<NodeId, u64>,
    ) -> Result<Vec<NodeId>, QueryError> {
        let x = &s.expand;
        side.depth += 1;
        let depth = side.depth;
        let mut hits = Vec::new();
        let mut next = Vec::new();
        'level: for &node in &side.frontier {
            let adjr = self.adj_row(node, side.direction);
            for position in 0..adjr.len() {
                let edge = self.adj_edge(&adjr, position);
                self.tick(1)?;
                match side.dist.get(&edge.other) {
                    Some(&d) if d < depth => continue,
                    Some(_) if !s.all => continue,
                    _ => {}
                }
                if !self.edge_fits(x, edge.edge, row, &[])?
                    || !self.edge_passes(s, edge.edge, row)?
                {
                    continue;
                }
                match side.dist.get(&edge.other) {
                    None => {
                        if !self.node_passes(s, edge.other, row)? {
                            continue;
                        }
                        side.dist.insert(edge.other, depth);
                        side.parents.insert(edge.other, vec![(edge.edge, node)]);
                        next.push(edge.other);
                        if other.contains_key(&edge.other) {
                            hits.push(edge.other);
                            if !s.all {
                                break 'level;
                            }
                        }
                    }
                    Some(_) => side
                        .parents
                        .get_mut(&edge.other)
                        .expect("a node with a distance has parents")
                        .push((edge.edge, node)),
                }
            }
        }
        side.frontier = next;
        Ok(hits)
    }

    /// The breadth-first search of [`Run::shortest`] from `from` over edges in `direction`: the parents of every node reached
    /// (the edge and the node before it; all of them at the node's own level for `all`), and the nodes reached in the order
    /// found. With [`Stop::All`] it stops once it has reached every node of the set (for one path: at the moment the last is
    /// reached; for `all`: at the end of that level, so the parents of the targets are complete).
    fn shortest_search(
        &self,
        s: &Shortest,
        row: &Row,
        from: NodeId,
        direction: Direction,
        stop: Stop,
    ) -> Result<(Parents, Vec<NodeId>), QueryError> {
        let x = &s.expand;
        let (_, max) = x.hops.unwrap_or((1, None));
        let mut parents: Parents = HashMap::new();
        let mut dist: HashMap<NodeId, u64> = HashMap::new();
        let mut order: Vec<NodeId> = Vec::new();
        dist.insert(from, 0);
        let mut left = match stop {
            Stop::All(targets) => targets.len(),
            Stop::Never => usize::MAX,
        };
        let mut frontier = vec![from];
        let mut depth = 0u64;
        while !frontier.is_empty() && left > 0 && max.is_none_or(|m| depth < u64::from(m)) {
            if max.is_none() && depth >= u64::from(self.limits.max_hops) {
                let cap = self.limits.max_hops;
                return Err(QueryError::limit(format!(
                    "stopped: a path of an unbounded `*` is longer than {cap} edges (the hop limit)"
                )));
            }
            depth += 1;
            let mut next = Vec::new();
            'level: for &node in &frontier {
                let adjr = self.adj_row(node, direction);
                for position in 0..adjr.len() {
                    let found = self.adj_edge(&adjr, position);
                    self.tick(1)?;
                    match dist.get(&found.other) {
                        Some(&d) if d < depth => continue,
                        Some(_) if !s.all => continue,
                        _ => {}
                    }
                    if !self.edge_fits(x, found.edge, row, &[])?
                        || !self.edge_passes(s, found.edge, row)?
                    {
                        continue;
                    }
                    match dist.get(&found.other) {
                        None => {
                            if !self.node_passes(s, found.other, row)? {
                                continue;
                            }
                            dist.insert(found.other, depth);
                            parents.insert(found.other, vec![(found.edge, node)]);
                            next.push(found.other);
                            order.push(found.other);
                            if let Stop::All(targets) = stop {
                                if targets.contains(&found.other) {
                                    left -= 1;
                                    if left == 0 && !s.all {
                                        break 'level;
                                    }
                                }
                            }
                        }
                        Some(_) => parents
                            .get_mut(&found.other)
                            .expect("a node with a distance has parents")
                            .push((found.edge, node)),
                    }
                }
            }
            frontier = next;
        }
        Ok((parents, order))
    }

    /// The paths between `root` (where the search started) and `end` (one, or all of the minimal length) read off the
    /// parents of [`Run::shortest_search`], each as a list of edges: from `root` to `end` when `from_start`, else from `end`
    /// to `root` (a search that ran over the edges the other way round).
    fn shortest_paths(
        &self,
        s: &Shortest,
        parents: &Parents,
        root: NodeId,
        end: NodeId,
        from_start: bool,
        found: &mut dyn FnMut(Vec<EdgeId>) -> Result<(), QueryError>,
    ) -> Result<(), QueryError> {
        self.paths_back(s, parents, root, end, from_start, found)
    }

    /// The paths from `node` back along the parents to `root`, each as a list of edges: from `root` to `node` when
    /// `from_root` (the parents of a search that started at `root`), else from `node` to `root` (the parents of a search
    /// that ran from `root` over the edges the other way round). One step per parent followed and per path.
    fn paths_back(
        &self,
        s: &Shortest,
        parents: &Parents,
        root: NodeId,
        node: NodeId,
        from_root: bool,
        found: &mut dyn FnMut(Vec<EdgeId>) -> Result<(), QueryError>,
    ) -> Result<(), QueryError> {
        let mut path: Vec<EdgeId> = Vec::new();
        let mut stack: Vec<(NodeId, usize)> = vec![(node, 0)];
        while let Some(top) = stack.last_mut() {
            let at = top.0;
            if at == root {
                let mut edges = path.clone();
                if from_root {
                    edges.reverse();
                }
                self.tick(1)?;
                found(edges)?;
                stack.pop();
                path.pop();
                continue;
            }
            let options = &parents[&at];
            if top.1 >= options.len() || (!s.all && top.1 >= 1) {
                stack.pop();
                path.pop();
                continue;
            }
            let (edge, before) = options[top.1];
            top.1 += 1;
            self.tick(1)?;
            path.push(edge);
            stack.push((before, 0));
        }
        Ok(())
    }

    /// [`Run::expand`] for a run that may answer partially (see [`execute_partial`]): when the work budget runs out inside
    /// the step, the rows it has found are its rows, the budget of the query becomes three times `max_steps` for the operations after it, and the
    /// answer is marked truncated; only the first cut is made. Any other error is returned as it is.
    fn expand_partial(
        &self,
        x: &Expand,
        rows: Vec<Row>,
        reach: bool,
    ) -> Result<Vec<Row>, QueryError> {
        let mut out = Vec::new();
        let first = !self.truncated.get();
        self.over_steps.set(false);
        let cut = match self.expand(x, &rows, reach, &mut out) {
            Ok(()) => false,
            Err(_) if first && self.over_steps.get() => true,
            Err(e) => return Err(e),
        };
        // The rows held reached their limit before (or as) the budget did: a walk finds many paths. The first ones.
        let held = first && out.len() > self.limits.max_rows;
        if cut || held {
            out.truncate(self.limits.max_rows);
            self.truncated.set(true);
            self.over_steps.set(false);
            // One allowance for everything after the cut: the query's total is at most three times `max_steps`.
            self.budget.set(self.limits.max_steps.saturating_mul(3));
        }
        Ok(out)
    }

    /// The operations `plan.ops[start..]` over the rows `found` of the first expansion of a partial run (provisional, #406).
    /// When they run out of the work budget, the answer is that of the longest prefix of `found` (in the order the step
    /// produced the rows) whose rest of the query fits an allowance of its own, marked truncated: `3 * max_steps` in all
    /// when the expansion was cut, else the steps the expansion used plus `2 * max_steps`. The allowance does not depend
    /// on how far the expansion got, and the rows of each prefix are those of the shorter one and more, so a larger
    /// budget never gives fewer rows than a smaller one (as far as the cost of the rest grows with its input). The prefix
    /// is found by bisection, each probe running the rest of the query once; this happens only when the budget ran out.
    /// Any other error is returned as it is.
    fn tail_partial(
        &self,
        plan: &Plan,
        start: usize,
        found: Vec<Row>,
        main: bool,
    ) -> Result<Vec<Row>, QueryError> {
        let steps = self.steps.get();
        let budget = self.budget.get();
        let truncated = self.truncated.get();
        self.over_steps.set(false);
        let first = match self.rows_from(plan, start, found.clone(), main) {
            Err(e) if self.over_steps.get() => e,
            other => return other,
        };
        let allowance = if truncated {
            budget
        } else {
            steps.saturating_add(self.limits.max_steps.saturating_mul(2))
        };
        let mut best: Option<(Vec<Row>, u64, usize)> = None;
        // After a cut the whole of `found` failed above, within this very allowance; else it may fit the larger one.
        let (mut lo, mut hi) = (0usize, found.len() + usize::from(!truncated));
        if !truncated {
            // The first probe of the bisection would be the middle; but a whole expansion usually fits the larger allowance
            // (the budget was run out by a little), and the bisection then goes up through about log2(rows) probes that
            // each run most of the rest (#552). The whole one first: when it fits it is the longest prefix, the answer the
            // bisection ends at (as far as the cost of the rest grows with its input), for one run instead of many.
            self.steps.set(steps);
            self.budget.set(allowance);
            self.truncated.set(truncated);
            self.over_steps.set(false);
            self.exists_sets.borrow_mut().clear();
            match self.rows_from(plan, start, found.clone(), main) {
                Ok(rows) => {
                    best = Some((rows, self.steps.get(), found.len()));
                    lo = found.len() + 1;
                }
                Err(_) if self.over_steps.get() => hi = found.len(),
                Err(e) => return Err(e),
            }
        }
        // Invariant: the rest fails for `hi` rows (or `hi` is past the end), and may fit for fewer.
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            self.steps.set(steps);
            self.budget.set(allowance);
            self.truncated.set(truncated);
            self.over_steps.set(false);
            // Each probe starts as a run of its own: what an `EXISTS` learned in another probe must not change its steps.
            self.exists_sets.borrow_mut().clear();
            match self.rows_from(plan, start, found[..mid].to_vec(), main) {
                Ok(rows) => {
                    best = Some((rows, self.steps.get(), mid));
                    lo = mid + 1;
                }
                Err(_) if self.over_steps.get() => hi = mid,
                Err(e) => return Err(e),
            }
        }
        // `lo` is one past the longest prefix that fit (0 when even the empty one failed).
        let Some((rows, used, kept)) = best else {
            self.steps.set(steps);
            self.budget.set(budget);
            self.truncated.set(truncated);
            return Err(first);
        };
        self.steps.set(used);
        self.budget.set(allowance);
        if kept == found.len() && !truncated {
            // Every row of a whole expansion went through the rest: the answer is complete, only the budget was exceeded.
            self.exceeded.set(true);
        } else {
            self.truncated.set(true);
        }
        self.over_steps.set(false);
        Ok(rows)
    }

    /// The non-negative integer of a `SKIP` or `LIMIT`.
    fn count(&self, expr: &Expr, what: &str) -> Result<usize, QueryError> {
        let empty = vec![Value::Null; self.slots.get()];
        match self.eval(expr, &empty)? {
            Value::Int(n) if n >= 0 => Ok(usize::try_from(n).unwrap_or(usize::MAX)),
            Value::Int(_) => Err(QueryError::runtime(format!(
                "{what} takes a non-negative integer"
            ))),
            other => Err(QueryError::runtime(format!(
                "{what} takes an integer, not a {}",
                other.kind()
            ))),
        }
    }

    fn node_matches(
        &self,
        node: NodeId,
        label: &Option<String>,
        props: &[(String, Expr)],
        row: &Row,
    ) -> Result<bool, QueryError> {
        if let Some(label) = label {
            if self.store.node_label(node) != label.as_str() {
                return Ok(false);
            }
        }
        for (key, expr) in props {
            let wanted = self.eval(expr, row)?;
            if equals(&self.store.node_property(node, key), &wanted) != Some(true) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether the edge passes the per-edge predicates of the `WHERE` of a path selector (#518): `all(r IN relationships(p)
    /// WHERE pred)` wants `pred` true for it, `none(...)` false for it (null is neither).
    fn edge_passes(&self, s: &Shortest, edge: EdgeId, row: &Row) -> Result<bool, QueryError> {
        match &s.filter {
            Some(f) if !f.edges.is_empty() => self.element_passes(&f.edges, Value::Edge(edge), row),
            _ => Ok(true),
        }
    }

    /// [`Run::edge_passes`] for the nodes of the path (`nodes(p)`), the start and the end included.
    fn node_passes(&self, s: &Shortest, node: NodeId, row: &Row) -> Result<bool, QueryError> {
        match &s.filter {
            Some(f) if !f.nodes.is_empty() => self.element_passes(&f.nodes, Value::Node(node), row),
            _ => Ok(true),
        }
    }

    fn element_passes(
        &self,
        predicates: &[(usize, Expr, bool)],
        element: Value,
        row: &Row,
    ) -> Result<bool, QueryError> {
        for (slot, predicate, wanted) in predicates {
            self.tick(1)?;
            self.locals.borrow_mut().push((*slot, element.clone()));
            let value = self.eval(predicate, row);
            self.locals.borrow_mut().pop();
            if truth(&value?, "WHERE")? != Some(*wanted) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether an edge may be taken by a step: its type, the edges already used in this pattern or path, its properties.
    fn edge_fits(
        &self,
        x: &Expand,
        edge: EdgeId,
        row: &Row,
        path: &[EdgeId],
    ) -> Result<bool, QueryError> {
        if !x.types.is_empty() && !x.types.iter().any(|t| *self.store.edge_type(edge) == **t) {
            return Ok(false);
        }
        // A relationship is used once within the pattern of one MATCH, and once within a path.
        if path.contains(&edge) || x.distinct_from.iter().any(|s| uses_edge(&row[*s], edge)) {
            return Ok(false);
        }
        self.edge_matches(edge, &x.props, row)
    }

    /// The step arrived at `node` over `path`: emits a row when the node fits the far end of the pattern.
    fn arrive(
        &self,
        x: &Expand,
        row: &Row,
        node: NodeId,
        path: &[EdgeId],
        as_list: bool,
        out: &mut Vec<Row>,
    ) -> Result<(), QueryError> {
        if x.to_bound && row[x.to] != Value::Node(node) {
            return Ok(());
        }
        if !self.node_matches(node, &x.to_label, &x.to_props, row)? {
            return Ok(());
        }
        let mut next = row.clone();
        let taken = if as_list {
            Value::List(path.iter().map(|e| Value::Edge(*e)).collect())
        } else {
            Value::Edge(path[0])
        };
        if x.rel_bound && row[x.rel] != taken {
            return Ok(());
        }
        next[x.rel] = taken;
        if !x.to_bound {
            next[x.to] = Value::Node(node);
        }
        out.push(next);
        if out.len() >= self.cap.get() && self.nested.get() == 0 {
            // First-k (#413): enough rows from this step; unwind the walk with what it has.
            self.cap_hit.set(true);
            self.cap_stopped.set(true);
            return Err(QueryError::limit("first-k cap".to_string()));
        }
        Ok(())
    }

    /// A variable-length step: depth-first over paths that use no edge twice, in the order of the store. A path of `min`
    /// to `max` edges ends at a row. Unbounded (`*`) goes as deep as `Limits::max_hops`; a path that could go on beyond
    /// it stops the query with a limit error instead of being cut off silently.
    #[allow(clippy::too_many_arguments)]
    fn walk(
        &self,
        x: &Expand,
        row: &Row,
        node: NodeId,
        path: &mut Vec<EdgeId>,
        min: u64,
        max: Option<u64>,
        out: &mut Vec<Row>,
    ) -> Result<(), QueryError> {
        if self.first_only.get() && !out.is_empty() {
            return Ok(());
        }
        let depth = path.len() as u64;
        if depth >= min {
            self.tick(1)?;
            self.arrive(x, row, node, path, true, out)?;
        }
        if max == Some(depth) {
            return Ok(());
        }
        let cap = u64::from(self.limits.max_hops);
        let adjr = self.adj_row(node, x.direction);
        for position in 0..adjr.len() {
            let found = self.adj_edge(&adjr, position);
            self.tick(1)?;
            if !self.edge_fits(x, found.edge, row, path)? {
                continue;
            }
            if max.is_none() && depth >= cap {
                return Err(QueryError::limit(format!(
                    "stopped: a path of an unbounded `*` is longer than {cap} edges (the hop limit)"
                )));
            }
            path.push(found.edge);
            self.walk(x, row, found.other, path, min, max, out)?;
            path.pop();
        }
        Ok(())
    }

    /// The first path of a variable-length step of `min` 0 or 1 that a `LIMIT 1` keeps (#313, see [`first_path_decision`]):
    /// a breadth-first search from the start node over the edges that fit, level by level in the order of the store, that
    /// stops at the first node that fits the far end of the pattern (the start itself first, with `min` 0). The row is that
    /// node with the path back along the first parent at every node, the one `shortestPath` gives. One step per edge looked
    /// at and one per step back along a parent, so the work follows the search and not the number of paths.
    ///
    /// A path of the search is simple, so it uses no edge twice, and what fits an edge and the far end depends on the row
    /// only: every node a walk of `1..=max` edges ends at is found by the search (at its distance, `<= max`). So no row
    /// here means no row for the walk, except for the start node itself, which a walk reaches through a closed trail of one
    /// or more edges: when the start fits the far end and `min` is 1 and the search found nothing else, the walk answers
    /// (its first closed trail, not a shortest one). With such a start the search may also return a longer path to another
    /// node where a closed trail back to the start is shorter; it is a path the walk finds too.
    /// Unbounded `*` fails at the hop limit as `shortestPath` does, where the search is still going on.
    #[allow(clippy::too_many_arguments)]
    fn first_path(
        &self,
        x: &Expand,
        row: &Row,
        from: NodeId,
        with_start: bool,
        max: Option<u64>,
        filters: &[Expr],
        out: &mut Vec<Row>,
    ) -> Result<(), QueryError> {
        self.tick(1)?;
        let ends = |node: NodeId| -> Result<bool, QueryError> {
            if (x.to_bound && row[x.to] != Value::Node(node))
                || !self.node_matches(node, &x.to_label, &x.to_props, row)?
            {
                return Ok(false);
            }
            if filters.is_empty() {
                return Ok(true);
            }
            // The `WHERE` conditions after the step, which read the nodes and not the path: tested here, and again by their
            // own operations on the row that is handed on.
            let mut probe = row.clone();
            probe[x.to] = Value::Node(node);
            for filter in filters {
                if truth(&self.eval(filter, &probe)?, "WHERE")? != Some(true) {
                    return Ok(false);
                }
            }
            Ok(true)
        };
        let start_ends = ends(from)?;
        if with_start && start_ends {
            return self.arrive(x, row, from, &[], true, out);
        }
        // One end node known (#411, after #429): bound by the row, or the one node that the id of the pattern's far end names
        // (`(b {id: 'n9'})` is one lookup). The first path is a shortest one, so it is searched from both ends, as
        // `shortestPath` between two nodes is. The end must fit the far end and the conditions, else there is no row.
        let target = if ONE_SIDED.with(Cell::get) {
            None
        } else if x.to_bound {
            match row[x.to] {
                Value::Node(to) => Some(to),
                _ => None,
            }
        } else {
            match self.row_id_seek(&x.to_props, row).as_deref() {
                Some([only]) => {
                    self.tick(1)?;
                    Some(*only)
                }
                // No node has that id: nothing fits the far end (the start itself was tested above).
                Some([]) => {
                    self.tick(1)?;
                    return Ok(());
                }
                _ => None,
            }
        };
        if let Some(to) = target.filter(|to| *to != from) {
            if !ends(to)? {
                return Ok(());
            }
            let s = Shortest {
                expand: x.clone(),
                all: false,
                filter: None,
            };
            let mut path: Option<Vec<EdgeId>> = None;
            self.shortest_between(&s, row, from, to, &mut |edges| {
                path.get_or_insert(edges);
                Ok(())
            })?;
            return match path {
                Some(edges) => self.arrive(x, row, to, &edges, true, out),
                None => Ok(()),
            };
        }
        let mut parent: HashMap<u32, (EdgeId, NodeId)> = HashMap::new();
        let mut seen: HashSet<u32> = HashSet::new(); // only to find a node seen before; never iterated
        seen.insert(from.0);
        let mut queue = vec![(from, 0u64)];
        let mut next = 0;
        while next < queue.len() {
            let (node, depth) = queue[next];
            next += 1;
            if max == Some(depth) {
                continue;
            }
            if max.is_none() && depth >= u64::from(self.limits.max_hops) {
                let cap = self.limits.max_hops;
                return Err(QueryError::limit(format!(
                    "stopped: a path of an unbounded `*` is longer than {cap} edges (the hop limit)"
                )));
            }
            let adjr = self.adj_row(node, x.direction);
            for position in 0..adjr.len() {
                let found = self.adj_edge(&adjr, position);
                self.tick(1)?;
                if !self.edge_fits(x, found.edge, row, &[])? || !seen.insert(found.other.0) {
                    continue;
                }
                parent.insert(found.other.0, (found.edge, node));
                if ends(found.other)? {
                    let mut edges = Vec::new();
                    let mut at = found.other;
                    while at != from {
                        self.tick(1)?;
                        let (edge, before) = parent[&at.0];
                        edges.push(edge);
                        at = before;
                    }
                    edges.reverse();
                    return self.arrive(x, row, found.other, &edges, true, out);
                }
                queue.push((found.other, depth + 1));
            }
        }
        if start_ends && !with_start {
            // Only a closed trail back to the start is left: the walk finds it (or none).
            self.walk(x, row, from, &mut Vec::new(), 1, max, out)
                .map_err(|e| self.walk_hint(e, false))?;
        }
        Ok(())
    }

    /// The error of a path walk that ran out of the work budget, with the spelling that does not walk every path. A
    /// minimum of 2 or more (`min_two`) is no reach set: an end node one edge away or the start itself needs a trail of at
    /// least two edges that does not repeat an edge, which no search over (node, depth) decides (#411).
    fn walk_hint(&self, e: QueryError, min_two: bool) -> QueryError {
        if self.over_steps.get() && e.class == ErrorClass::Limit {
            let more = if min_two {
                "; a minimum of 2 or more is not a reach set (a trail may not repeat an edge): bound the depth (`*2..n`), or use `*1..n` where the ends one edge away may be included"
            } else {
                ""
            };
            QueryError::limit(format!(
                "{}; a variable-length path walks every path: use shortestPath((a)-[*..n]-(b)) for one path between two nodes, or UNWIND r AS e for the edges of a reach set{more}",
                e.message
            ))
        } else {
            e
        }
    }

    /// A variable-length step of `min` 0 or 1 whose paths nobody observes (see [`reach_only`]): breadth-first with a
    /// visited set, one row per end node instead of one per path, each edge looked at once per start. Linear in the
    /// nodes and edges it reaches where `walk` is exponential in the hops.
    ///
    /// Same end nodes as `walk`, because the edges a step may take do not depend on the path (their type, properties and
    /// `distinct_from` depend on the row only): a node at distance `d` from the start is reached by a walk of `d` edges
    /// that is a shortest one, hence a simple path, which uses no edge twice; and a node `walk` reaches is at some
    /// distance `<= max`. The start itself is an end node at 0 edges (`min` 0), or through a closed walk of at least one
    /// edge, which [`Run::closed_walk`] finds. Only the order and the number of rows differ.
    fn reach(
        &self,
        x: &Expand,
        row: &Row,
        from: NodeId,
        with_start: bool,
        max: Option<u64>,
        out: &mut Vec<Row>,
    ) -> Result<(), QueryError> {
        if with_start {
            self.tick(1)?;
            self.arrive(x, row, from, &[], true, out)?;
        }
        let mut seen: HashSet<u32> = HashSet::new(); // only to find a node seen before; never iterated
        seen.insert(from.0);
        let mut queue = vec![(from, 0u64)];
        let mut next = 0;
        let mut closed: Option<u64> = None; // the shortest closed walk back to the start found so far
                                            // For `Both` with `min` 1: the distinct edges that fit, and whether `max` cut the search short; together with the
                                            // nodes seen they tell whether the component is a tree, which has no closed walk.
        let mut fitting: HashSet<u32> = HashSet::new();
        let mut cut = false;
        while next < queue.len() {
            if self.first_only.get() && !out.is_empty() {
                return Ok(());
            }
            let (node, depth) = queue[next];
            next += 1;
            if max == Some(depth) {
                cut = true;
                continue;
            }
            let adjr = self.adj_row(node, x.direction);
            for position in 0..adjr.len() {
                let found = self.adj_edge(&adjr, position);
                self.tick(1)?;
                if !self.edge_fits(x, found.edge, row, &[])? {
                    continue;
                }
                if !with_start && x.direction == Direction::Both {
                    fitting.insert(found.edge.0);
                }
                if found.other == from {
                    closed.get_or_insert(depth + 1);
                }
                if seen.insert(found.other.0) {
                    self.tick(1)?;
                    queue.push((found.other, depth + 1));
                    self.arrive(x, row, found.other, &[], true, out)?;
                }
            }
        }
        if !with_start {
            // `min` is 1: the start is an end node only through a walk of one or more edges back to itself.
            let len = if x.direction == Direction::Both {
                if !cut && fitting.len() < seen.len() {
                    // Everything reachable was seen, with at most nodes - 1 edges: a tree, no closed walk.
                    None
                } else {
                    seen.clear();
                    self.closed_trail(x, row, from, max, &mut seen)?
                }
            } else {
                closed.filter(|len| max.is_none_or(|m| *len <= m))
            };
            if len.is_some() {
                self.tick(1)?;
                self.arrive(x, row, from, &[], true, out)?;
            }
        }
        Ok(())
    }

    /// The edges of a reach set (#404): `min` 0 or 1, the end node unconstrained, and `UNWIND r AS e` followed by nothing but
    /// a `DISTINCT` or `count(DISTINCT)` of `e` (see [`edge_reach_decision`]). One row per edge, with `e` bound to it, instead
    /// of one per path and edge.
    ///
    /// Exact: an edge of an edge-unique path of up to `max` edges leaves a node at distance `d <= max - 1` (its position `k`
    /// in the path is at least the distance of the node it leaves plus one), so the search looks at it and it fits (what
    /// fits depends on the row only). Conversely an edge `e` looked at leaves `u` at distance `d <= max - 1`: a shortest
    /// path to `u` is simple, and either `e` is not on it, so it plus `e` is a path of `d + 1 <= max` edges holding `e`, or
    /// (`both`, `e` the last edge into `u`) it is itself such a path. Every prefix of a path is a path of the same kind, and
    /// the end node is not constrained, so every such path is one the walk would unwind. The rows come in the order of the
    /// search (by distance, then by the order of the edges); the language leaves the order of a `DISTINCT` without `ORDER BY`
    /// open. Unbounded `*` answers where the walk would stop at the hop limit, as for the nodes.
    fn reach_edges(
        &self,
        x: &Expand,
        e_slot: Slot,
        row: &Row,
        from: NodeId,
        max: Option<u64>,
        shared: Option<&mut HashSet<u32>>,
        out: &mut Vec<Row>,
    ) -> Result<(), QueryError> {
        let mut seen: HashSet<u32> = HashSet::new(); // nodes; only to find one seen before
        seen.insert(from.0);
        let mut own: HashSet<u32> = HashSet::new();
        let edges = shared.unwrap_or(&mut own);
        let mut queue = vec![(from, 0u64)];
        let mut next = 0;
        while next < queue.len() {
            let (node, depth) = queue[next];
            next += 1;
            if max == Some(depth) {
                continue;
            }
            let adjr = self.adj_row(node, x.direction);
            for position in 0..adjr.len() {
                let found = self.adj_edge(&adjr, position);
                self.tick(1)?;
                if !self.edge_fits(x, found.edge, row, &[])? {
                    continue;
                }
                if edges.insert(found.edge.0) {
                    self.tick(1)?;
                    let mut bound = row.clone();
                    bound[e_slot] = Value::Edge(found.edge);
                    out.push(bound);
                }
                if seen.insert(found.other.0) {
                    queue.push((found.other, depth + 1));
                }
            }
        }
        Ok(())
    }

    /// (With `edge_shared` an edge is also kept once for all the start nodes: the rest of the plan reads nothing but the edge,
    /// so the rows of a later start node that carry the same edge would be dropped by its `DISTINCT` anyway, and a label
    /// start over a large graph no longer holds one row per start node and edge before it, #411.)
    ///
    /// The length of the shortest closed walk that leaves `from` and returns to it over edges that are all different, or
    /// `None` when there is none within `max` edges. Only for `Both`, where the way back must not be the edge that led
    /// out: for every edge of `from`, a shortest path from its far end back to `from` that avoids that edge.
    fn closed_trail(
        &self,
        x: &Expand,
        row: &Row,
        from: NodeId,
        max: Option<u64>,
        seen: &mut HashSet<u32>,
    ) -> Result<Option<u64>, QueryError> {
        let adjr = self.adj_row(from, Direction::Both);
        let mut best: Option<u64> = None;
        for position in 0..adjr.len() {
            let first = self.adj_edge(&adjr, position);
            self.tick(1)?;
            if !self.edge_fits(x, first.edge, row, &[])? {
                continue;
            }
            let limit = best.map_or(max, |b| Some(b.saturating_sub(1)));
            if first.other == from {
                best = Some(1);
                break;
            }
            // Breadth-first from the far end, without `first`.
            seen.clear();
            seen.insert(first.other.0);
            let mut queue = vec![(first.other, 1u64)];
            let mut next = 0;
            'search: while next < queue.len() {
                let (node, depth) = queue[next];
                next += 1;
                if limit.is_some_and(|l| depth >= l) {
                    continue;
                }
                let inner = self.adj_row(node, Direction::Both);
                for p in 0..inner.len() {
                    let found = self.adj_edge(&inner, p);
                    self.tick(1)?;
                    if found.edge == first.edge || !self.edge_fits(x, found.edge, row, &[])? {
                        continue;
                    }
                    if found.other == from {
                        best = Some(depth + 1);
                        break 'search;
                    }
                    if seen.insert(found.other.0) {
                        queue.push((found.other, depth + 1));
                    }
                }
            }
        }
        Ok(best.filter(|len| max.is_none_or(|m| *len <= m)))
    }

    fn edge_matches(
        &self,
        edge: EdgeId,
        props: &[(String, Expr)],
        row: &Row,
    ) -> Result<bool, QueryError> {
        for (key, expr) in props {
            let wanted = self.eval(expr, row)?;
            if equals(&self.store.edge_property(edge, key), &wanted) != Some(true) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn sort(&self, sort_keys: &[SortKey], rows: Vec<Row>) -> Result<Vec<Row>, QueryError> {
        let mut keyed = Vec::with_capacity(rows.len());
        for row in rows {
            self.tick(1)?;
            let mut values = Vec::with_capacity(sort_keys.len());
            for key in sort_keys {
                values.push(self.eval(&key.expr, &row)?);
            }
            keyed.push((values, row));
        }
        // A stable sort: rows that compare equal keep the order they came in.
        keyed.sort_by(|(a, _), (b, _)| {
            for (i, key) in sort_keys.iter().enumerate() {
                let c = null_last(&a[i], &b[i]);
                let c = if key.descending { c.reverse() } else { c };
                if c != Ordering::Equal {
                    return c;
                }
            }
            Ordering::Equal
        });
        Ok(keyed.into_iter().map(|(_, row)| row).collect())
    }

    fn aggregate(
        &self,
        keys: &[(Expr, usize)],
        aggregates: &[Aggregate],
        rows: Vec<Row>,
    ) -> Result<Vec<Row>, QueryError> {
        struct Group {
            keys: Vec<Value>,
            accs: Vec<Acc>,
        }
        let mut groups: Vec<Group> = Vec::new();
        let mut index: HashMap<String, usize> = HashMap::new(); // only to find a group; never iterated
        let new_accs = || {
            aggregates
                .iter()
                .map(|a| Acc::new(a.func, a.distinct))
                .collect::<Vec<_>>()
        };
        for row in &rows {
            self.tick(1)?;
            let mut key_values = Vec::with_capacity(keys.len());
            for (expr, _) in keys {
                key_values.push(self.eval(expr, row)?);
            }
            let id = group_key(key_values.iter());
            let at = match index.get(&id) {
                Some(&at) => {
                    if self.guard.get() && !same_values(&groups[at].keys, &key_values) {
                        self.mixed.set(true);
                    }
                    at
                }
                None => {
                    groups.push(Group {
                        keys: key_values,
                        accs: new_accs(),
                    });
                    index.insert(id, groups.len() - 1);
                    groups.len() - 1
                }
            };
            for (acc, agg) in groups[at].accs.iter_mut().zip(aggregates) {
                let value = match &agg.arg {
                    Some(expr) => Some(self.eval(expr, row)?),
                    None => None,
                };
                acc.add(value)?;
            }
        }
        // Without keys an empty input still gives one row: `count(*)` over nothing is 0.
        if keys.is_empty() && groups.is_empty() {
            groups.push(Group {
                keys: Vec::new(),
                accs: new_accs(),
            });
        }
        let mut out = Vec::with_capacity(groups.len());
        for group in groups {
            let mut row = vec![Value::Null; self.slots.get()];
            for ((_, slot), value) in keys.iter().zip(group.keys) {
                row[*slot] = value;
            }
            for (agg, acc) in aggregates.iter().zip(group.accs) {
                row[agg.slot] = acc.finish();
            }
            out.push(row);
        }
        Ok(out)
    }

    /// The membership set of a constant list on the right of `IN` (a parameter, or a literal list of at least
    /// [`SET_MIN`] items), built on first use and shared by every row of the run (#575): the list is neither cloned nor
    /// scanned per row. `None` when the expression is not such a list (a missing parameter or one that is no list takes the
    /// ordinary path, with its errors).
    fn constant_list_set(&self, list: &Expr) -> Option<Rc<ListSet>> {
        match list {
            Expr::Param(name) => {
                if let Some(set) = self.param_sets.borrow().get(name) {
                    return Some(set.clone());
                }
                let Some(Value::List(items)) = self.params.get(name) else {
                    return None;
                };
                let set = Rc::new(ListSet::new(items));
                self.param_sets
                    .borrow_mut()
                    .insert(name.clone(), set.clone());
                Some(set)
            }
            Expr::Literal(Value::List(items)) if items.len() >= SET_MIN => {
                let key = list as *const Expr as usize;
                let data = items.as_ptr() as usize;
                if let Some((at, set)) = self.literal_sets.borrow().get(&key) {
                    if *at == data && set.len == items.len() {
                        return Some(set.clone());
                    }
                }
                let set = Rc::new(ListSet::new(items));
                self.literal_sets
                    .borrow_mut()
                    .insert(key, (data, set.clone()));
                Some(set)
            }
            _ => None,
        }
    }

    fn eval(&self, expr: &Expr, row: &Row) -> Result<Value, QueryError> {
        Ok(match expr {
            Expr::Literal(v) => v.clone(),
            Expr::Param(name) => self.params.get(name).cloned().ok_or_else(|| {
                QueryError::runtime(format!("the parameter ${name} was not supplied"))
            })?,
            Expr::Slot(slot) => match self.local(*slot) {
                Some(item) => item,
                None => row[*slot].clone(),
            },
            Expr::Property(base, key) => {
                self.with_value(base, row, |base| self.property(base, key))?
            }
            Expr::Map(entries) => {
                let mut map = BTreeMap::new();
                let mut bytes = 16u64;
                for (key, expr) in entries {
                    let value = self.eval(expr, row)?;
                    bytes = bytes.saturating_add(key.len() as u64 + weight(&value) as u64);
                    functions::fits(bytes)?;
                    map.insert(key.clone(), value);
                }
                Value::Map(map)
            }
            Expr::Index(base, index) => {
                let index = self.eval(index, row)?;
                self.with_value(base, row, |base| self.index(base, &index))?
            }
            Expr::Slice(list, from, to) => self.slice(list, from.as_deref(), to.as_deref(), row)?,
            Expr::Comprehension {
                slot,
                list,
                filter,
                map,
            } => self.comprehension(*slot, list, filter.as_deref(), map.as_deref(), row)?,
            Expr::List(items) => {
                // Weighed item by item: the list is refused before it holds much more than the limit.
                let mut values = Vec::with_capacity(items.len());
                let mut bytes = 16u64;
                for item in items {
                    let value = self.eval(item, row)?;
                    bytes = bytes.saturating_add(weight(&value) as u64);
                    functions::fits(bytes)?;
                    values.push(value);
                }
                Value::List(values)
            }
            Expr::Call(function, args) => self.call(*function, args, row)?,
            Expr::Exists(e) => Value::Bool(self.exists(e, row)?),
            Expr::Not(x) => match truth(&self.eval(x, row)?, "NOT")? {
                None => Value::Null,
                Some(b) => Value::Bool(!b),
            },
            Expr::Neg(x) => match self.eval(x, row)? {
                Value::Null => Value::Null,
                Value::Int(i) => Value::Int(
                    i.checked_neg()
                        .ok_or_else(|| QueryError::runtime("integer overflow"))?,
                ),
                Value::Float(f) => float(-f)?,
                other => {
                    return Err(QueryError::runtime(format!(
                        "cannot negate a {}",
                        other.kind()
                    )))
                }
            },
            Expr::Binary(op, a, b) => self.binary(*op, a, b, row)?,
            Expr::Compare(left, chain) => {
                let mut left = self.eval(left, row)?;
                let mut result = Some(true);
                for (op, right) in chain {
                    let right = self.eval(right, row)?;
                    result = and(result, compare_op(*op, &left, &right));
                    left = right;
                }
                bool_or_null(result)
            }
            Expr::IsNull(x, negated) => Value::Bool(self.eval(x, row)?.is_null() != *negated),
            Expr::In(x, list) => {
                let needle = self.eval(x, row)?;
                if let Some(set) = self.constant_list_set(list) {
                    return Ok(bool_or_null(set.contains(&needle)));
                }
                match self.eval(list, row)? {
                    Value::Null => Value::Null,
                    Value::List(items) => bool_or_null(list_contains(&items, &needle)),
                    other => {
                        return Err(QueryError::runtime(format!(
                            "IN expects a list, not a {}",
                            other.kind()
                        )))
                    }
                }
            }
            Expr::HasLabel(x, label) => match self.eval(x, row)? {
                Value::Null => Value::Null,
                Value::Node(node) => Value::Bool(*self.store.node_label(node) == **label),
                other => {
                    return Err(QueryError::runtime(format!(
                        "a {} has no label",
                        other.kind()
                    )))
                }
            },
            Expr::Case {
                scrutinee,
                alternatives,
                default,
            } => {
                let scrutinee = match scrutinee {
                    Some(s) => Some(self.eval(s, row)?),
                    None => None,
                };
                for (when, then) in alternatives {
                    let when = self.eval(when, row)?;
                    let hit = match &scrutinee {
                        Some(s) => equals(s, &when) == Some(true),
                        None => truth(&when, "CASE WHEN")? == Some(true),
                    };
                    if hit {
                        return self.eval(then, row);
                    }
                }
                match default {
                    Some(d) => self.eval(d, row)?,
                    None => Value::Null,
                }
            }
        })
    }

    /// The current item of the comprehension variable in `slot`, if `slot` is one.
    fn local(&self, slot: usize) -> Option<Value> {
        let locals = self.locals.borrow();
        locals
            .iter()
            .rev()
            .find(|(s, _)| *s == slot)
            .map(|(_, item)| item.clone())
    }

    /// Calls `read` on the value of an expression. A variable, of the row or of a comprehension, is read in place: a list
    /// or a map that is only looked into is not copied. `read` evaluates nothing (the comprehension variables are borrowed
    /// while it runs).
    fn with_value<T>(
        &self,
        expr: &Expr,
        row: &Row,
        read: impl FnOnce(&Value) -> Result<T, QueryError>,
    ) -> Result<T, QueryError> {
        if let Expr::Slot(slot) = expr {
            let locals = self.locals.borrow();
            return match locals.iter().rev().find(|(s, _)| s == slot) {
                Some((_, item)) => read(item),
                None => read(&row[*slot]),
            };
        }
        read(&self.eval(expr, row)?)
    }

    /// `base.key`.
    fn property(&self, base: &Value, key: &str) -> Result<Value, QueryError> {
        Ok(match base {
            Value::Null => Value::Null,
            Value::Node(node) => self.store.node_property(*node, key),
            Value::Edge(edge) => self.store.edge_property(*edge, key),
            Value::Map(map) => map.get(key).cloned().unwrap_or(Value::Null),
            other => {
                return Err(QueryError::runtime(format!(
                    "cannot read the property `{key}` of a {}",
                    other.kind()
                )))
            }
        })
    }

    /// `base[index]`.
    fn index(&self, base: &Value, index: &Value) -> Result<Value, QueryError> {
        match (base, index) {
            (Value::Null, _) | (_, Value::Null) => Ok(Value::Null),
            (Value::List(items), Value::Int(i)) => {
                let at = if *i < 0 {
                    (items.len() as i64).saturating_add(*i)
                } else {
                    *i
                };
                Ok(usize::try_from(at)
                    .ok()
                    .and_then(|at| items.get(at))
                    .cloned()
                    .unwrap_or(Value::Null))
            }
            (Value::Map(_) | Value::Node(_) | Value::Edge(_), Value::String(key)) => {
                self.property(base, key)
            }
            _ => Err(QueryError::runtime(format!(
                "cannot index a {} with a value of type {}",
                base.kind(),
                index.kind()
            ))),
        }
    }

    /// `list[from..to]`; null when the list or a bound is null.
    fn slice(
        &self,
        list: &Expr,
        from: Option<&Expr>,
        to: Option<&Expr>,
        row: &Row,
    ) -> Result<Value, QueryError> {
        // A bound as written: `Some(None)` when it is null.
        let bound = |expr: Option<&Expr>| -> Result<Option<Option<i64>>, QueryError> {
            let Some(expr) = expr else { return Ok(None) };
            match self.eval(expr, row)? {
                Value::Null => Ok(Some(None)),
                Value::Int(i) => Ok(Some(Some(i))),
                other => Err(QueryError::runtime(format!(
                    "a slice takes integers, not a {}",
                    other.kind()
                ))),
            }
        };
        let (from, to) = (bound(from)?, bound(to)?);
        self.with_value(list, row, |list| {
            let items = match list {
                Value::Null => return Ok(Value::Null),
                Value::List(items) => items,
                other => {
                    return Err(QueryError::runtime(format!(
                        "cannot slice a {}",
                        other.kind()
                    )))
                }
            };
            let length = items.len() as i64;
            // A position within the list: from the end when negative, never outside it.
            let at = |bound: Option<Option<i64>>, missing: i64| -> Option<usize> {
                let i = match bound {
                    None => missing,
                    Some(None) => return None,
                    Some(Some(i)) if i < 0 => length.saturating_add(i),
                    Some(Some(i)) => i,
                };
                Some(i.clamp(0, length) as usize)
            };
            Ok(match (at(from, 0), at(to, length)) {
                (Some(from), Some(to)) => Value::List(items[from..to.max(from)].to_vec()),
                _ => Value::Null,
            })
        })
    }

    /// `[x IN list WHERE filter | map]`. Every item visited is a step of the work budget.
    fn comprehension(
        &self,
        slot: usize,
        list: &Expr,
        filter: Option<&Expr>,
        map: Option<&Expr>,
        row: &Row,
    ) -> Result<Value, QueryError> {
        let items = match self.eval(list, row)? {
            Value::Null => return Ok(Value::Null),
            Value::List(items) => items,
            other => {
                return Err(QueryError::runtime(format!(
                    "a list comprehension goes through a list, not a {}",
                    other.kind()
                )))
            }
        };
        let mut out = Vec::new();
        let mut bytes = 16u64;
        for item in items {
            self.tick(1)?;
            self.locals.borrow_mut().push((slot, item));
            let found = self.comprehended(slot, filter, map, row);
            self.locals.borrow_mut().pop();
            if let Some(value) = found? {
                bytes = bytes.saturating_add(weight(&value) as u64);
                functions::fits(bytes)?;
                out.push(value);
            }
        }
        Ok(Value::List(out))
    }

    /// What one item of a comprehension gives, if it passes the filter.
    fn comprehended(
        &self,
        slot: usize,
        filter: Option<&Expr>,
        map: Option<&Expr>,
        row: &Row,
    ) -> Result<Option<Value>, QueryError> {
        if let Some(filter) = filter {
            if truth(&self.eval(filter, row)?, "WHERE")? != Some(true) {
                return Ok(None);
            }
        }
        Ok(match map {
            Some(map) => Some(self.eval(map, row)?),
            None => self.local(slot),
        })
    }

    fn call(&self, function: Function, args: &[Expr], row: &Row) -> Result<Value, QueryError> {
        if function == Function::Coalesce {
            for arg in args {
                let value = self.eval(arg, row)?;
                if !value.is_null() {
                    return Ok(value);
                }
            }
            return Ok(Value::Null);
        }
        let values = args
            .iter()
            .map(|a| self.eval(a, row))
            .collect::<Result<Vec<_>, _>>()?;
        let wrong = |wanted: &str, got: &Value| {
            QueryError::runtime(format!(
                "`{}` expects {wanted}, not a {}",
                function.name(),
                got.kind()
            ))
        };
        match (function, values.as_slice()) {
            (
                Function::Id
                | Function::Type
                | Function::Labels
                | Function::StartNode
                | Function::EndNode,
                [Value::Null],
            ) => Ok(Value::Null),
            (Function::StartNode | Function::EndNode, [Value::Edge(e)]) => {
                // The ends as the store keeps them (source, target), whatever direction the pattern walked the edge in.
                let (source, target) = self.store.edge_ends(*e).ok_or_else(|| {
                    QueryError::unsupported(format!(
                        "`{}`: this store cannot say where a relationship starts and ends",
                        function.name()
                    ))
                })?;
                Ok(Value::Node(if function == Function::StartNode {
                    source
                } else {
                    target
                }))
            }
            (Function::StartNode | Function::EndNode, [other]) => {
                Err(wrong("a relationship", other))
            }
            (Function::Id, [Value::Node(n)]) => Ok(self.store.node_property(*n, "id")),
            (Function::Id, [Value::Edge(e)]) => Ok(self.store.edge_property(*e, "id")),
            (Function::Id, [other]) => Err(wrong("a node or a relationship", other)),
            (Function::Type, [Value::Edge(e)]) => {
                Ok(Value::String(self.store.edge_type(*e).to_string()))
            }
            (Function::Type, [other]) => Err(wrong("a relationship", other)),
            (Function::Labels, [Value::Node(n)]) => Ok(Value::List(vec![Value::String(
                self.store.node_label(*n).to_string(),
            )])),
            (Function::Labels, [other]) => Err(wrong("a node", other)),
            (
                Function::AllOf | Function::AnyOf | Function::NoneOf | Function::SingleOf,
                [Value::Null],
            ) => Ok(Value::Null),
            (
                Function::AllOf | Function::AnyOf | Function::NoneOf | Function::SingleOf,
                [Value::List(items)],
            ) => quantify(function, items),
            (
                Function::AllOf | Function::AnyOf | Function::NoneOf | Function::SingleOf,
                [other],
            ) => Err(wrong("a list", other)),
            (Function::Nodes | Function::Relationships | Function::Length, [Value::Null]) => {
                Ok(Value::Null)
            }
            (Function::Nodes, [Value::Path(p)]) => Ok(Value::List(
                p.nodes.iter().map(|n| Value::Node(*n)).collect(),
            )),
            (Function::Relationships, [Value::Path(p)]) => Ok(Value::List(
                p.edges.iter().map(|e| Value::Edge(*e)).collect(),
            )),
            (Function::Length, [Value::Path(p)]) => Ok(Value::Int(p.edges.len() as i64)),
            (Function::Nodes | Function::Relationships | Function::Length, [other]) => {
                Err(wrong("a path", other))
            }
            (Function::PathOf, [Value::Node(start), taken, Value::Bool(reversed)]) => {
                self.path_of(*start, taken, *reversed)
            }
            (Function::PathOf, _) => Ok(Value::Null),
            _ => functions::call(function, values),
        }
    }

    /// The path that starts at `start` and takes `taken` (an edge or a list of edges), each edge from the node the one
    /// before ended at; reversed (so that it reads from the other end) when `reversed`. One step per edge.
    fn path_of(&self, start: NodeId, taken: &Value, reversed: bool) -> Result<Value, QueryError> {
        let mut edges: Vec<EdgeId> = match taken {
            Value::Edge(e) => vec![*e],
            Value::List(items) => items
                .iter()
                .map(|i| match i {
                    Value::Edge(e) => Ok(*e),
                    other => Err(QueryError::runtime(format!(
                        "a path takes relationships, not a {}",
                        other.kind()
                    ))),
                })
                .collect::<Result<_, _>>()?,
            _ => return Ok(Value::Null),
        };
        let mut nodes = vec![start];
        let mut here = start;
        for &edge in &edges {
            self.tick(1)?;
            // One step for every neighbour looked at, so that the search along a hub is charged to the budget.
            let adjr = self.adj_row(here, Direction::Both);
            let mut found = None;
            for p in 0..adjr.len() {
                self.tick(1)?;
                let f = self.adj_edge(&adjr, p);
                if f.edge == edge {
                    found = Some(f);
                    break;
                }
            }
            let found = found.ok_or_else(|| {
                QueryError::runtime("a path takes a relationship that does not leave its node")
            })?;
            here = found.other;
            nodes.push(here);
        }
        if reversed {
            nodes.reverse();
            edges.reverse();
        }
        Ok(Value::path(nodes, edges))
    }

    fn binary(&self, op: BinOp, a: &Expr, b: &Expr, row: &Row) -> Result<Value, QueryError> {
        match op {
            BinOp::And | BinOp::Or | BinOp::Xor => {
                let left = truth(&self.eval(a, row)?, "a logical operator")?;
                // The right side is not evaluated when the left decides: `false AND x` and `true OR x`.
                match (op, left) {
                    (BinOp::And, Some(false)) => return Ok(Value::Bool(false)),
                    (BinOp::Or, Some(true)) => return Ok(Value::Bool(true)),
                    _ => {}
                }
                let right = truth(&self.eval(b, row)?, "a logical operator")?;
                Ok(bool_or_null(match op {
                    BinOp::And => and(left, right),
                    BinOp::Or => or(left, right),
                    _ => match (left, right) {
                        (Some(l), Some(r)) => Some(l != r),
                        _ => None,
                    },
                }))
            }
            BinOp::StartsWith | BinOp::EndsWith | BinOp::Contains => {
                let (l, r) = (self.eval(a, row)?, self.eval(b, row)?);
                Ok(match (&l, &r) {
                    (Value::String(l), Value::String(r)) => Value::Bool(match op {
                        BinOp::StartsWith => l.starts_with(r.as_str()),
                        BinOp::EndsWith => l.ends_with(r.as_str()),
                        _ => l.contains(r.as_str()),
                    }),
                    // A string operator on anything else, or on null, is null.
                    _ => Value::Null,
                })
            }
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => {
                let (l, r) = (self.eval(a, row)?, self.eval(b, row)?);
                arithmetic(op, l, r)
            }
        }
    }
}

/// Whether a slot's value is the edge, or a path (list) holding it.
fn uses_edge(v: &Value, edge: EdgeId) -> bool {
    match v {
        Value::Edge(e) => *e == edge,
        Value::List(items) => items.iter().any(|i| uses_edge(i, edge)),
        _ => false,
    }
}

/// `all`, `any`, `none` and `single` over the values of the predicate, one per item (#518), with openCypher's three-valued
/// logic. A value other than a boolean or null is an error (a predicate is a boolean).
///
/// - `all`: false when some item gave false, else null when some gave null, else true (true for no item).
/// - `any`: true when some gave true, else null when some gave null, else false.
/// - `none`: false when some gave true, else null when some gave null, else true.
/// - `single`: false when two or more gave true; with exactly one true, null if some gave null (the null might be a second
///   true), else true; with no true, null if some gave null (it might be the one), else false.
///
/// Decided here (the TCK has no case for a null in `single`): the rules above give the answer that every way of reading
/// the nulls as booleans agrees on, and null where those ways disagree.
fn quantify(function: Function, items: &[Value]) -> Result<Value, QueryError> {
    let (mut trues, mut falses, mut nulls) = (0usize, 0usize, 0usize);
    for item in items {
        match item {
            Value::Bool(true) => trues += 1,
            Value::Bool(false) => falses += 1,
            Value::Null => nulls += 1,
            other => {
                return Err(QueryError::runtime(format!(
                    "the predicate of `{}` must give a boolean or null, not a {}",
                    function.name(),
                    other.kind()
                )))
            }
        }
    }
    let answer = match function {
        Function::AllOf => {
            if falses > 0 {
                Some(false)
            } else if nulls > 0 {
                None
            } else {
                Some(true)
            }
        }
        Function::AnyOf => {
            if trues > 0 {
                Some(true)
            } else if nulls > 0 {
                None
            } else {
                Some(false)
            }
        }
        Function::NoneOf => {
            if trues > 0 {
                Some(false)
            } else if nulls > 0 {
                None
            } else {
                Some(true)
            }
        }
        _ => {
            if trues > 1 {
                Some(false)
            } else if nulls > 0 {
                None
            } else {
                Some(trues == 1)
            }
        }
    };
    Ok(answer.map_or(Value::Null, Value::Bool))
}

/// What ends the enumeration of the paths of one pair early (the first path that a path predicate accepts, #518): an error
/// that [`stopped`] turns back into `Ok`, where the enumeration was started. It never leaves [`Run::shortest`].
const STOP: &str = "\u{0}stop";

fn stop() -> QueryError {
    QueryError::runtime(STOP)
}

fn stopped(result: Result<(), QueryError>) -> Result<(), QueryError> {
    match result {
        Err(e) if e.message == STOP => Ok(()),
        other => other,
    }
}

// ---- three-valued logic -------------------------------------------------------------------------------------------

fn truth(v: &Value, what: &str) -> Result<Option<bool>, QueryError> {
    match v {
        Value::Null => Ok(None),
        Value::Bool(b) => Ok(Some(*b)),
        other => Err(QueryError::runtime(format!(
            "{what} expects a boolean, not a {}",
            other.kind()
        ))),
    }
}

fn bool_or_null(v: Option<bool>) -> Value {
    v.map_or(Value::Null, Value::Bool)
}

fn and(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    match (a, b) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), Some(true)) => Some(true),
        _ => None,
    }
}

fn or(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    match (a, b) {
        (Some(true), _) | (_, Some(true)) => Some(true),
        (Some(false), Some(false)) => Some(false),
        _ => None,
    }
}

// ---- equality and ordering ----------------------------------------------------------------------------------------

fn as_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Int(i) => Some(*i as f64),
        Value::Float(f) => Some(*f),
        _ => None,
    }
}

/// A literal list is turned into a set for `IN` from this many items on (#575).
const SET_MIN: usize = 16;

/// 2^53: `equals` compares an integer with a float as `f64`, so strictly below this magnitude the integers and the
/// integral floats form one key space. At 2^53 itself they do not: the integer 2^53 + 1 rounds to the float 2^53, so a
/// number of magnitude 2^53 or more is left to the scan (as needle) and never keyed (as item).
const EXACT: i64 = 1 << 53;

/// The key of a number in the set: its integer value when its magnitude is below 2^53 (exact in both `i64` and `f64`).
fn number_key(v: &Value) -> Option<i64> {
    match v {
        Value::Int(i) if (-EXACT + 1..EXACT).contains(i) => Some(*i),
        Value::Float(f) if f.fract() == 0.0 && f.abs() < EXACT as f64 => Some(*f as i64),
        _ => None,
    }
}

/// `needle IN items` with the three-valued logic of Cypher (the scan the set stands in for).
fn list_contains(items: &[Value], needle: &Value) -> Option<bool> {
    let mut result = Some(false);
    for item in items {
        match equals(needle, item) {
            Some(true) => return Some(true),
            None => result = None,
            Some(false) => {}
        }
    }
    result
}

/// The membership of a constant list, O(1) per needle for strings, booleans and the numbers that `equals` compares
/// exactly. A needle of any other kind (floats with a fraction, huge integers, NaN, lists, maps, nodes) is looked up by the
/// scan it replaces; such items can never equal a keyed needle. The answers are those of [`list_contains`].
struct ListSet {
    len: usize,
    numbers: HashSet<i64>,
    strings: HashSet<String>,
    has_true: bool,
    has_false: bool,
    has_null: bool,
    /// The whole list, for a needle that is not keyed.
    all: Vec<Value>,
}

impl ListSet {
    fn new(items: &[Value]) -> ListSet {
        let mut set = ListSet {
            len: items.len(),
            numbers: HashSet::new(),
            strings: HashSet::new(),
            has_true: false,
            has_false: false,
            has_null: false,
            all: items.to_vec(),
        };
        for item in items {
            match item {
                Value::Null => set.has_null = true,
                Value::Bool(true) => set.has_true = true,
                Value::Bool(false) => set.has_false = true,
                Value::String(s) => {
                    set.strings.insert(s.clone());
                }
                other => {
                    if let Some(k) = number_key(other) {
                        set.numbers.insert(k);
                    }
                }
            }
        }
        set
    }

    fn contains(&self, needle: &Value) -> Option<bool> {
        let hit = match needle {
            Value::Null => return if self.len == 0 { Some(false) } else { None },
            Value::Bool(true) => self.has_true,
            Value::Bool(false) => self.has_false,
            Value::String(s) => self.strings.contains(s),
            other => match number_key(other) {
                Some(k) => self.numbers.contains(&k),
                None => return list_contains(&self.all, needle),
            },
        };
        if hit {
            Some(true)
        } else if self.has_null {
            None
        } else {
            Some(false)
        }
    }
}

/// The equality of Cypher: `None` (null) when either side is null, an integer equals the float of the same value, a
/// value of another kind is not equal.
pub(crate) fn equals(a: &Value, b: &Value) -> Option<bool> {
    match (a, b) {
        (Value::Null, _) | (_, Value::Null) => None,
        (Value::Int(x), Value::Int(y)) => Some(x == y),
        (Value::Int(_) | Value::Float(_), Value::Int(_) | Value::Float(_)) => {
            Some(as_f64(a) == as_f64(b))
        }
        (Value::Bool(x), Value::Bool(y)) => Some(x == y),
        (Value::String(x), Value::String(y)) => Some(x == y),
        (Value::Node(x), Value::Node(y)) => Some(x == y),
        (Value::Edge(x), Value::Edge(y)) => Some(x == y),
        (Value::Path(x), Value::Path(y)) => Some(x == y),
        (Value::List(x), Value::List(y)) => {
            if x.len() != y.len() {
                return Some(false);
            }
            let mut result = Some(true);
            for (p, q) in x.iter().zip(y) {
                match equals(p, q) {
                    Some(false) => return Some(false),
                    None => result = None,
                    Some(true) => {}
                }
            }
            result
        }
        (Value::Map(x), Value::Map(y)) => {
            if !x.keys().eq(y.keys()) {
                return Some(false);
            }
            let mut result = Some(true);
            for (p, q) in x.values().zip(y.values()) {
                match equals(p, q) {
                    Some(false) => return Some(false),
                    None => result = None,
                    Some(true) => {}
                }
            }
            result
        }
        _ => Some(false),
    }
}

/// The ordering of two values for `<`, `>`, `<=`, `>=`: defined for two numbers, two strings and two booleans; `None`
/// (null) for anything else.
fn order(a: &Value, b: &Value) -> Option<Ordering> {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => Some(x.cmp(y)),
        (Value::Int(_) | Value::Float(_), Value::Int(_) | Value::Float(_)) => {
            as_f64(a)?.partial_cmp(&as_f64(b)?)
        }
        (Value::String(x), Value::String(y)) => Some(x.as_str().cmp(y.as_str())),
        (Value::Bool(x), Value::Bool(y)) => Some(x.cmp(y)),
        _ => None,
    }
}

fn compare_op(op: CmpOp, a: &Value, b: &Value) -> Option<bool> {
    match op {
        CmpOp::Eq => equals(a, b),
        CmpOp::Ne => equals(a, b).map(|e| !e),
        _ => order(a, b).map(|o| match op {
            CmpOp::Lt => o == Ordering::Less,
            CmpOp::Gt => o == Ordering::Greater,
            CmpOp::Le => o != Ordering::Greater,
            _ => o != Ordering::Less,
        }),
    }
}

/// A total order for `ORDER BY`, `min` and `max`: by the kind of value first (a provisional rank), then within a kind.
fn total_order(a: &Value, b: &Value) -> Ordering {
    fn rank(v: &Value) -> u8 {
        match v {
            Value::Map(_) => 0,
            Value::List(_) => 1,
            Value::String(_) => 2,
            Value::Bool(_) => 3,
            Value::Int(_) | Value::Float(_) => 4,
            Value::Node(_) => 5,
            Value::Edge(_) => 6,
            Value::Path(_) => 7,
            Value::Null => 8,
        }
    }
    match rank(a).cmp(&rank(b)) {
        Ordering::Equal => {}
        other => return other,
    }
    match (a, b) {
        (Value::List(x), Value::List(y)) => {
            for (p, q) in x.iter().zip(y) {
                match null_last(p, q) {
                    Ordering::Equal => {}
                    other => return other,
                }
            }
            x.len().cmp(&y.len())
        }
        // Maps: by their keys, then by the values of those keys (provisional).
        (Value::Map(x), Value::Map(y)) => x.keys().cmp(y.keys()).then_with(|| {
            x.values()
                .zip(y.values())
                .map(|(p, q)| null_last(p, q))
                .find(|o| *o != Ordering::Equal)
                .unwrap_or(Ordering::Equal)
        }),
        (Value::Node(x), Value::Node(y)) => x.cmp(y),
        (Value::Edge(x), Value::Edge(y)) => x.cmp(y),
        (Value::Path(x), Value::Path(y)) => {
            x.nodes.cmp(&y.nodes).then_with(|| x.edges.cmp(&y.edges))
        }
        _ => order(a, b).unwrap_or(Ordering::Equal),
    }
}

/// A row of a top-k sort with the key values and its place in the input: the order of the stable sort.
struct Ranked<'k> {
    keys: &'k [SortKey],
    values: Vec<Value>,
    seq: usize,
    row: Row,
}

impl Ord for Ranked<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        for (i, key) in self.keys.iter().enumerate() {
            let c = null_last(&self.values[i], &other.values[i]);
            let c = if key.descending { c.reverse() } else { c };
            if c != Ordering::Equal {
                return c;
            }
        }
        self.seq.cmp(&other.seq)
    }
}

impl PartialOrd for Ranked<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Ranked<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Ranked<'_> {}

/// The first operation `Filter` of the `WHERE` of the pattern a scan starts: after only relationships, node checks and
/// other scans (nothing that could change or end the rows for a reason of its own, #379).
pub(crate) fn later_filter(ops: &[Op]) -> Option<&Expr> {
    for op in ops {
        match op {
            Op::Expand(_) | Op::CheckNode { .. } | Op::ScanNodes { .. } => {}
            Op::Filter(e) => return Some(e),
            _ => return None,
        }
    }
    None
}

/// The expression `X` of the leftmost conjunct `n.id = X` (or `X = n.id`, `id(n) = X`, `elementId(n) = X`), or with `true`
/// `n.id IN X` (also `id(n) IN X`), of a `WHERE`, for the variable in `slot`. When that conjunct is not true the whole
/// condition is not true, so a row it rejects needs no evaluation of the rest.
pub(crate) fn id_conjunct(filter: &Expr, slot: Slot) -> Option<(&Expr, bool)> {
    let is_id = |e: &Expr| match e {
        Expr::Property(base, key) => key == "id" && **base == Expr::Slot(slot),
        Expr::Call(Function::Id, args) => matches!(args.as_slice(), [Expr::Slot(s)] if *s == slot),
        _ => false,
    };
    match filter {
        Expr::Binary(BinOp::And, left, _) => id_conjunct(left, slot),
        Expr::Compare(a, links) => {
            let [(CmpOp::Eq, b)] = links.as_slice() else {
                return None;
            };
            if is_id(a) {
                Some((b, false))
            } else if is_id(b) {
                Some((a, false))
            } else {
                None
            }
        }
        Expr::In(a, list) if is_id(a) => Some((list, true)),
        _ => None,
    }
}

/// `total_order` with null greater than everything: last when ascending, first when descending.
fn null_last(a: &Value, b: &Value) -> Ordering {
    match (a.is_null(), b.is_null()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => total_order(a, b),
    }
}

/// A string that is equal for values that group together: null with null, 1 with 1.0, and so on.
/// Whether two values are the same value, not only equal: floats by their bits (`-0.0` and `0.0`, which `group_key` puts in
/// one group, differ), also inside lists and maps.
fn identical(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Float(x), Value::Float(y)) => x.to_bits() == y.to_bits(),
        (Value::List(x), Value::List(y)) => same_values(x, y),
        (Value::Map(x), Value::Map(y)) => {
            x.len() == y.len()
                && x.iter()
                    .zip(y)
                    .all(|((kx, vx), (ky, vy))| kx == ky && identical(vx, vy))
        }
        _ => a == b,
    }
}

fn same_values(a: &[Value], b: &[Value]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| identical(x, y))
}

/// The distinct rows seen so far, by group key. With `guard`, it keeps the values of the first row of each key and notes
/// when a later row with the same key has other values (`1` against `1.0`: equal, but not the same value).
struct Dedup {
    seen: HashMap<String, Vec<Value>>, // only to find a key; never iterated
    guard: bool,
}

impl Dedup {
    fn new(guard: bool) -> Dedup {
        Dedup {
            seen: HashMap::new(),
            guard,
        }
    }

    /// Whether the values are new (their group key was not seen).
    fn first<'a>(&mut self, values: impl Iterator<Item = &'a Value>, mixed: &Cell<bool>) -> bool {
        let values: Vec<&Value> = values.collect();
        let key = group_key(values.iter().copied());
        match self.seen.get(&key) {
            Some(kept) => {
                let same = kept.len() == values.len()
                    && kept.iter().zip(&values).all(|(a, b)| identical(a, b));
                if self.guard && !same {
                    mixed.set(true);
                }
                false
            }
            None => {
                let kept = if self.guard {
                    values.into_iter().cloned().collect()
                } else {
                    Vec::new()
                };
                self.seen.insert(key, kept);
                true
            }
        }
    }
}

fn group_key<'a>(values: impl Iterator<Item = &'a Value>) -> String {
    fn push(v: &Value, out: &mut String) {
        match v {
            Value::Null => out.push_str("n;"),
            Value::Bool(b) => out.push_str(if *b { "t;" } else { "f;" }),
            Value::Int(i) => out.push_str(&format!("i{i};")),
            Value::Float(f) if f.fract() == 0.0 && f.abs() < 9.0e15 => {
                out.push_str(&format!("i{};", *f as i64))
            }
            Value::Float(f) => out.push_str(&format!("d{:016x};", f.to_bits())),
            Value::String(s) => out.push_str(&format!("s{}:{s};", s.len())),
            Value::List(items) => {
                out.push('[');
                for item in items {
                    push(item, out);
                }
                out.push_str("];");
            }
            Value::Map(entries) => {
                out.push('{');
                for (key, value) in entries {
                    out.push_str(&format!("{}:{key}", key.len()));
                    push(value, out);
                }
                out.push_str("};");
            }
            Value::Node(n) => out.push_str(&format!("N{};", n.0)),
            Value::Edge(e) => out.push_str(&format!("E{};", e.0)),
            Value::Path(p) => {
                out.push('P');
                for n in &p.nodes {
                    out.push_str(&format!("N{},", n.0));
                }
                for e in &p.edges {
                    out.push_str(&format!("E{},", e.0));
                }
                out.push(';');
            }
        }
    }
    let mut out = String::new();
    for v in values {
        push(v, &mut out);
    }
    out
}

// ---- arithmetic ----------------------------------------------------------------------------------------------------

/// A float result; `NaN` is an error until its rules are decided in the fixtures (ADR 0021 item 6).
fn float(f: f64) -> Result<Value, QueryError> {
    if f.is_nan() {
        Err(QueryError::runtime(
            "the result is NaN; the rules for NaN are not decided yet (ADR 0021 item 6)",
        ))
    } else {
        Ok(Value::Float(f))
    }
}

fn overflow() -> QueryError {
    QueryError::runtime("integer overflow")
}

fn arithmetic(op: BinOp, l: Value, r: Value) -> Result<Value, QueryError> {
    if l.is_null() || r.is_null() {
        return Ok(Value::Null);
    }
    // `+` with a list on either side: two lists joined, or a value put at the end or the start.
    if op == BinOp::Add && (matches!(l, Value::List(_)) || matches!(r, Value::List(_))) {
        // The result's weight: two lists joined have one list around their items, not two.
        let joined = matches!(l, Value::List(_)) && matches!(r, Value::List(_));
        let bytes = weight(&l) as u64 + weight(&r) as u64 - if joined { 16 } else { 0 };
        functions::fits(bytes)?;
        return Ok(Value::List(match (l, r) {
            (Value::List(mut x), Value::List(y)) => {
                x.extend(y);
                x
            }
            (Value::List(mut x), y) => {
                x.push(y);
                x
            }
            (x, Value::List(y)) => std::iter::once(x).chain(y).collect(),
            (x, y) => vec![x, y], // unreachable: one side is a list
        }));
    }
    match (&l, &r) {
        (Value::Int(x), Value::Int(y)) => {
            let (x, y) = (*x, *y);
            let v = match op {
                BinOp::Add => x.checked_add(y),
                BinOp::Sub => x.checked_sub(y),
                BinOp::Mul => x.checked_mul(y),
                BinOp::Div | BinOp::Mod if y == 0 => {
                    return Err(QueryError::runtime("division by zero"))
                }
                BinOp::Div => x.checked_div(y),
                _ => x.checked_rem(y),
            };
            v.map(Value::Int).ok_or_else(overflow)
        }
        (Value::Int(_) | Value::Float(_), Value::Int(_) | Value::Float(_)) => {
            let (x, y) = (as_f64(&l).unwrap_or(0.0), as_f64(&r).unwrap_or(0.0));
            float(match op {
                BinOp::Add => x + y,
                BinOp::Sub => x - y,
                BinOp::Mul => x * y,
                BinOp::Div => x / y,
                _ => x % y,
            })
        }
        (Value::String(x), Value::String(y)) if op == BinOp::Add => {
            functions::fits(x.len() as u64 + y.len() as u64 + 16)?;
            Ok(Value::String(format!("{x}{y}")))
        }
        _ => Err(QueryError::runtime(format!(
            "cannot apply the operator to a {} and a {}",
            l.kind(),
            r.kind()
        ))),
    }
}

// ---- aggregates -----------------------------------------------------------------------------------------------------

enum State {
    Count(i64),
    Sum {
        int: i64,
        float: f64,
        is_float: bool,
    },
    Extreme(Option<Value>),
    Avg {
        sum: f64,
        n: u64,
    },
    /// The values and their weight with the list around them.
    Collect(Vec<Value>, u64),
}

struct Acc {
    func: AggFunc,
    state: State,
    seen: Option<HashSet<String>>, // for DISTINCT
}

impl Acc {
    fn new(func: AggFunc, distinct: bool) -> Acc {
        Acc {
            func,
            state: match func {
                AggFunc::Count => State::Count(0),
                AggFunc::Sum => State::Sum {
                    int: 0,
                    float: 0.0,
                    is_float: false,
                },
                AggFunc::Min | AggFunc::Max => State::Extreme(None),
                AggFunc::Avg => State::Avg { sum: 0.0, n: 0 },
                AggFunc::Collect => State::Collect(Vec::new(), 16),
            },
            seen: distinct.then(HashSet::new),
        }
    }

    /// `None` is `count(*)`: a row without a value.
    fn add(&mut self, value: Option<Value>) -> Result<(), QueryError> {
        let Some(value) = value else {
            if let State::Count(n) = &mut self.state {
                *n += 1;
            }
            return Ok(());
        };
        if value.is_null() {
            return Ok(()); // an aggregate over a column ignores null
        }
        if let Some(seen) = &mut self.seen {
            if !seen.insert(group_key(std::iter::once(&value))) {
                return Ok(());
            }
        }
        match &mut self.state {
            State::Count(n) => *n += 1,
            State::Sum {
                int,
                float,
                is_float,
            } => match value {
                Value::Int(i) if !*is_float => *int = int.checked_add(i).ok_or_else(overflow)?,
                Value::Int(i) => *float += i as f64,
                Value::Float(f) => {
                    if !*is_float {
                        *is_float = true;
                        *float = *int as f64;
                    }
                    *float += f;
                }
                other => {
                    return Err(QueryError::runtime(format!(
                        "cannot sum a {}",
                        other.kind()
                    )))
                }
            },
            State::Avg { sum, n } => match as_f64(&value) {
                Some(f) => {
                    *sum += f;
                    *n += 1;
                }
                None => {
                    return Err(QueryError::runtime(format!(
                        "cannot average a {}",
                        value.kind()
                    )))
                }
            },
            State::Extreme(best) => {
                let better = match best {
                    None => true,
                    Some(b) => {
                        let o = total_order(&value, b);
                        if self.func == AggFunc::Min {
                            o == Ordering::Less
                        } else {
                            o == Ordering::Greater
                        }
                    }
                };
                if better {
                    *best = Some(value);
                }
            }
            State::Collect(items, bytes) => {
                *bytes = bytes.saturating_add(weight(&value) as u64);
                functions::fits(*bytes)?;
                items.push(value);
            }
        }
        Ok(())
    }

    fn finish(self) -> Value {
        match self.state {
            State::Count(n) => Value::Int(n),
            State::Sum {
                int,
                float,
                is_float,
            } => {
                if is_float {
                    Value::Float(float)
                } else {
                    Value::Int(int)
                }
            }
            State::Avg { sum, n } => {
                if n == 0 {
                    Value::Null
                } else {
                    Value::Float(sum / n as f64)
                }
            }
            State::Extreme(best) => best.unwrap_or(Value::Null),
            State::Collect(items, _) => Value::List(items),
        }
    }
}

/// Where the first-k run of `plan` ends and its `LIMIT` (provisional, #413): the first `LIMIT` of the plan, when everything
/// before it (and before the `SKIP` just ahead of it) hands on rows one by one in the order it gets them (scans, checks,
/// expansions, filters, `UNWIND`, projections, `DISTINCT`), and no sort, aggregation, `OPTIONAL` or other `SKIP` stands between.
/// The operations before it then give a prefix of the rows of the full run in the same order. `None` otherwise.
pub(crate) fn first_k_range(plan: &Plan) -> Option<(usize, &Expr)> {
    let at = plan.ops.iter().position(|o| matches!(o, Op::Limit(_)))?;
    let Op::Limit(limit) = &plan.ops[at] else {
        return None;
    };
    let end = match at.checked_sub(1).map(|p| &plan.ops[p]) {
        Some(Op::Skip(_)) => at - 1,
        _ => at,
    };
    let streams = |o: &Op| {
        matches!(
            o,
            Op::ScanNodes { .. }
                | Op::CheckNode { .. }
                | Op::Expand(_)
                | Op::Filter(_)
                | Op::Unwind { .. }
                | Op::Project { .. }
                | Op::Distinct(_)
        )
    };
    let producer = |o: &Op| matches!(o, Op::ScanNodes { .. } | Op::Expand(_));
    (end > 0 && plan.ops[..end].iter().all(streams) && plan.ops[..end].iter().any(producer))
        .then_some((end, limit))
}

/// Whether `e` holds an `EXISTS` anywhere.
fn expr_has_exists(e: &Expr) -> bool {
    if matches!(e, Expr::Exists(_)) {
        return true;
    }
    let mut found = false;
    e.for_each_child(&mut |c| found = found || expr_has_exists(c));
    found
}

/// Whether the first operations of `plan` are `MATCH (a)-[r]->(b) RETURN count(*)` (also `<-`, and `count(r)`, `count(a)`,
/// `count(b)`): a scan of all nodes with nothing to check, one unrestricted hop out (or in) to a fresh node, and a plain count.
/// Every edge of the store is then one row, so the count is the store's edge count (provisional, #417). `Both` is not: a
/// self-loop is listed once, every other edge twice.
pub(crate) fn edge_count_shape(plan: &Plan) -> bool {
    let (
        Some(Op::ScanNodes { slot, label, props }),
        Some(Op::Expand(x)),
        Some(Op::Aggregate { keys, aggregates }),
    ) = (plan.ops.first(), plan.ops.get(1), plan.ops.get(2))
    else {
        return false;
    };
    label.is_none()
        && props.is_empty()
        && x.from == *slot
        && x.direction != Direction::Both
        && x.types.is_empty()
        && x.props.is_empty()
        && !x.to_bound
        && !x.rel_bound
        && x.to_label.is_none()
        && x.to_props.is_empty()
        && x.distinct_from.is_empty()
        && x.hops.is_none()
        && keys.is_empty()
        && aggregates.iter().all(|a| {
            a.func == AggFunc::Count
                && !a.distinct
                && match &a.arg {
                    None => true,
                    Some(Expr::Slot(s)) => *s == x.from || *s == x.rel || *s == x.to,
                    _ => false,
                }
        })
}

/// Whether the variable-length step `plan.ops[i]` may visit each end node once instead of walking every path: the list of
/// edges it binds is read by nothing, and what follows makes the order and multiplicity of its rows unobservable.
/// Deliberately narrow, after any filters and non-distinct projections that do not read the list:
///
/// - an aggregation that groups by nothing the step binds and holds only `count(DISTINCT x)`; or
/// - a `RETURN DISTINCT` / `WITH DISTINCT` projection of plain slots (the end node, or values that do not depend on the
///   step) followed at once by a `Sort` whose keys include every one of those slots, so that the order is total over the
///   distinct rows and the first-arrival order of the walk (which `DISTINCT` keeps) is not visible; `Skip`, `Limit` and
///   `Distinct` may follow the sort. A projection of properties of the end node stays on the walk (`1` and `1.0` group
///   together, and which of them a `DISTINCT` keeps would depend on the order), and so does a sort over some of the
///   columns, or a `Skip` or `Limit` between the projection and the sort;
/// - the same projection of plain slots with no `Sort` after it (#405), followed only by `Skip`, `Limit`, `Distinct` or such
///   an aggregation: the rows then come in the order of the breadth-first search (input row, distance from the start, order
///   of the edges), deterministic but not the walk's order; the language leaves it open without `ORDER BY`. `min` 2 and more,
///   a projection of a property of the end node and a bound list of edges stay on the walk. (`1` and `1.0` aside, sort keys that are equal
///   mean group-equal values; the comparison of an integer with a float beyond 2^53 is provisional, see the module doc.)
///
/// Anything else keeps the path-by-path walk, whose rows, their number and their order are the specified ones.
#[cfg(test)]
fn reach_only(plan: &Plan, i: usize) -> bool {
    reach_decision(plan, i).is_ok()
}

/// [`reach_only`] with its reason (provisional, #411): `Ok(())` when the step goes breadth first, else why it stays on the
/// path-by-path walk. The reasons are fixed strings (the plan text shows them, so they are part of the output).
pub(crate) fn reach_decision(plan: &Plan, i: usize) -> Result<(), &'static str> {
    reach_decision_with(plan, i, true)
}

/// [`reach_decision`] with the rule for end-node properties (#414) on or off. On, a `DISTINCT` projection may be of any
/// expression that does not read the list of edges (so of properties of the end node), and an aggregation may group by
/// such expressions: the rows are then a function of the set of end nodes per input row. Equal values of different kinds
/// (`1` and `1.0`) in one group would make the value kept depend on the order, so the run notes such a merge and runs the
/// query again on the walk (see `run_plan_counted`).
pub(crate) fn reach_decision_with(plan: &Plan, i: usize, props: bool) -> Result<(), &'static str> {
    let Op::Expand(x) = &plan.ops[i] else {
        return Err("not a variable-length step");
    };
    let Some((min, _)) = x.hops else {
        return Err("not a variable-length step");
    };
    if min > 1 {
        return Err("min >= 2 (edge uniqueness makes (node, depth) states inexact)");
    }
    if x.rel_bound {
        return Err("the list of edges is bound already");
    }
    if plan.columns.iter().any(|c| c.slot == x.rel) {
        return Err("the list of edges of the path is returned");
    }
    decide_rest(plan, i + 1, x.to, &[x.rel], props)
}

/// Where the `UNWIND` of the edges of the variable-length step at `i` is, and the slots that hold the path in between
/// (#404, #313): `(index of the UNWIND, hidden slots)`. Two spellings: `MATCH (a)-[r*1..n]->(b) UNWIND r AS e`, the
/// `UNWIND` right after the step; and `MATCH p = (a)-[*1..n]->(b) UNWIND relationships(p) AS e`, a projection of the path
/// of the step (a single `pathOf` of the step's own start and list of edges) and then the `UNWIND` of its relationships.
/// The path is the list of the same edges, so `e` runs over the same edges; the hidden slot `p` is not computed.
pub(crate) fn edge_reach_shape(plan: &Plan, i: usize) -> Option<(usize, Vec<Slot>)> {
    let Some(Op::Expand(x)) = plan.ops.get(i) else {
        return None;
    };
    // Between the step and the `UNWIND`, projections that only rename its list: the path of the step (`pathOf`), and the
    // list turned the other way (`reverse`, #411: a named list of a step searched from the right end). Their slots are
    // hidden; the `UNWIND` reads the list, a turned list, or the relationships of the path.
    let (mut lists, mut paths, mut hidden) = (vec![x.rel], Vec::new(), Vec::new());
    let mut at = i + 1;
    while let Some(Op::Project {
        items,
        distinct: false,
    }) = plan.ops.get(at)
    {
        let [(e, slot)] = items.as_slice() else {
            return None;
        };
        match e {
            Expr::Call(Function::Reverse, args) if matches!(args.as_slice(), [Expr::Slot(s)] if lists.contains(s)) =>
            {
                lists.push(*slot);
            }
            // A rename of the list or of the path (`WITH r AS rs`, `WITH p`, `WITH relationships(p) AS rs`, #768).
            Expr::Slot(s) if lists.contains(s) => lists.push(*slot),
            Expr::Slot(s) if paths.contains(s) => paths.push(*slot),
            Expr::Call(Function::Relationships, args) if matches!(args.as_slice(), [Expr::Slot(p)] if paths.contains(p)) =>
            {
                lists.push(*slot);
            }
            Expr::Call(Function::PathOf, args) => {
                let [Expr::Slot(from), Expr::Slot(rel), Expr::Literal(Value::Bool(_))] =
                    args.as_slice()
                else {
                    return None;
                };
                if *from != x.from || *rel != x.rel {
                    return None;
                }
                paths.push(*slot);
            }
            _ => return None,
        }
        hidden.push(*slot);
        at += 1;
    }
    match plan.ops.get(at)? {
        Op::Unwind {
            expr: Expr::Slot(s),
            ..
        } if lists.contains(s) => Some((at, hidden)),
        Op::Unwind {
            expr: Expr::Call(Function::Relationships, args),
            ..
        } if matches!(args.as_slice(), [Expr::Slot(p)] if paths.contains(p)) => Some((at, hidden)),
        _ => None,
    }
}

/// Whether the variable-length step `plan.ops[i]` and the `UNWIND` of its list of edges that follows it (see
/// [`edge_reach_shape`]) may go breadth first as the edges of a reach set (#404), with the reason when not. `props` as for
/// [`reach_decision_with`].
pub(crate) fn edge_reach_decision(plan: &Plan, i: usize, props: bool) -> Result<(), &'static str> {
    let Op::Expand(x) = &plan.ops[i] else {
        return Err("not a variable-length step");
    };
    let Some((min, _)) = x.hops else {
        return Err("not a variable-length step");
    };
    let Some((at, hidden)) = edge_reach_shape(plan, i) else {
        return Err(
            "no UNWIND of the list of edges (or of relationships(p) of the path) follows the step",
        );
    };
    let Op::Unwind { slot, .. } = &plan.ops[at] else {
        return Err("no UNWIND follows the step");
    };
    if min > 1 {
        return Err("min >= 2 (the edges of paths of at least two edges need the walk)");
    }
    if x.rel_bound {
        return Err("the list of edges is bound already");
    }
    if x.to_bound || x.to_label.is_some() || !x.to_props.is_empty() {
        return Err("the end node is constrained (only the edges of paths that end at a matching node count)");
    }
    if plan
        .columns
        .iter()
        .any(|c| c.slot == x.rel || c.slot == x.to || hidden.contains(&c.slot))
    {
        return Err("the list of edges, the path or the end node of the path is returned");
    }
    let mut hide = vec![x.rel, x.to];
    hide.extend(hidden);
    decide_rest(plan, at + 1, *slot, &hide, props)
}

/// What names the edges of a pattern that starts from nodes nobody anchors (#539, see [`Run::edge_seek_start`]).
pub(crate) struct EdgeSeekShape<'a> {
    pub expand: &'a Expand,
    /// The first property of the relationship pattern, `{key: value}`.
    pub equal: Option<(&'a str, &'a Expr)>,
    /// The `WHERE` right after the expansion.
    pub filter: Option<&'a Expr>,
}

/// The scan at `plan.ops[i]` of all the nodes (no label, no property), followed by a one-hop expansion that leaves its far
/// node free (no label, no property, not bound, not the same variable) and uses no other relationship's edges: the shape
/// for which a seek on the relationship's properties can name the edges (#539). `None` for any other plan.
pub(crate) fn edge_seek_shape(plan: &Plan, i: usize) -> Option<EdgeSeekShape<'_>> {
    let Op::ScanNodes {
        slot,
        label: None,
        props,
    } = plan.ops.get(i)?
    else {
        return None;
    };
    if !props.is_empty() {
        return None;
    }
    let Op::Expand(x) = plan.ops.get(i + 1)? else {
        return None;
    };
    if x.from != *slot
        || x.to == x.from
        || x.hops.is_some()
        || x.to_bound
        || x.rel_bound
        || x.to_label.is_some()
        || !x.to_props.is_empty()
        || !x.distinct_from.is_empty()
    {
        return None;
    }
    let equal = x.props.first().map(|(k, e)| (k.as_str(), e));
    let filter = match plan.ops.get(i + 2) {
        Some(Op::Filter(e)) => Some(e),
        _ => None,
    };
    (equal.is_some() || filter.is_some()).then_some(EdgeSeekShape {
        expand: x,
        equal,
        filter,
    })
}

/// The `WHERE` conditions between the variable-length step `plan.ops[i]` and the `LIMIT` ([`first_path_decision`] has checked
/// that they read neither the path nor anything computed after the step): the search for the first path tests them on each end node it finds.
pub(crate) fn first_path_filters(plan: &Plan, i: usize) -> Vec<&Expr> {
    plan.ops[i + 1..]
        .iter()
        .take_while(|op| !matches!(op, Op::Limit(_)))
        .filter_map(|op| match op {
            Op::Filter(e) => Some(e),
            _ => None,
        })
        .collect()
}

/// Whether the variable-length step `plan.ops[i]` is the first path of a `LIMIT 1` (#313), with the reason when not: a
/// query that wants one path between two nodes (or from a node to the first one that fits) and not the order of a walk.
/// All of:
///
/// - `min` is 0 or 1, the list of edges is not bound already and the step is the only relationship of its `MATCH`
///   (`distinct_from` is empty);
/// - what follows it is `WHERE` conditions that read neither the list of edges nor a value computed after the step (they
///   decide on the start and end nodes, so the search tests them) and projections without `DISTINCT`, then the `LIMIT` at once (no `SKIP`, no `ORDER BY`, no later
///   filter, no aggregation: nothing may choose among the paths or drop the first one), and that `LIMIT` is 1 (`one`
///   says so for an expression).
///
/// The row is then the first of the search, a path of the fewest edges to the first end node that fits (the one
/// `shortestPath` gives), and no longer the first of the depth-first walk. Without an `ORDER BY` the language leaves the
/// order of the rows open, and which path `LIMIT 1` keeps is not specified; the choice is deterministic (the store's order).
/// The rows of the query and their number otherwise do not change: one row for the first start node that has a path, none
/// when no start node has one. Exception: a start that fits the far end through a closed trail (see [`Run::first_path`]).
pub(crate) fn first_path_decision(
    plan: &Plan,
    i: usize,
    one: &dyn Fn(&Expr) -> bool,
) -> Result<(), &'static str> {
    let Some(Op::Expand(x)) = plan.ops.get(i) else {
        return Err("not a variable-length step");
    };
    let Some((min, _)) = x.hops else {
        return Err("not a variable-length step");
    };
    if min > 1 {
        return Err("min >= 2 (the first path of the search may be shorter than the minimum)");
    }
    if x.rel_bound {
        return Err("the list of edges is bound already");
    }
    if !x.distinct_from.is_empty() {
        return Err("the pattern has another relationship (edges must differ within it)");
    }
    // The slots the step's own list of edges and the projections after it bind: a condition may not read them (the search
    // tests the conditions on an end node before any path exists).
    let mut bound = vec![x.rel];
    for op in &plan.ops[i + 1..] {
        match op {
            Op::Filter(e) => {
                let mut reads = false;
                expr_slots(e, &mut |s| reads |= bound.contains(&s));
                if reads {
                    return Err("a filter reads the path or a value computed after the step");
                }
            }
            Op::Project {
                items,
                distinct: false,
            } => bound.extend(items.iter().map(|(_, slot)| *slot)),
            Op::Limit(e) if one(e) => return Ok(()),
            Op::Limit(_) => return Err("the LIMIT is not 1"),
            _ => {
                return Err("an operation between the step and a LIMIT 1 is not a plain projection")
            }
        }
    }
    Err("no LIMIT 1 after the step")
}

/// The part of [`reach_decision_with`] after the step: whether the operations from `plan.ops[from]` on leave the rows of
/// the step unobservable apart from the set of `end` values per input row. `rels` are the slots nothing may read (the list
/// of edges; for the edges of a reach set also the end node).
fn decide_rest(
    plan: &Plan,
    from: usize,
    end: Slot,
    rels: &[Slot],
    props: bool,
) -> Result<(), &'static str> {
    let mentions = |e: &Expr, slots: &[Slot]| {
        let mut found = false;
        expr_slots(e, &mut |s| found |= slots.contains(&s));
        found
    };
    // A path variable that nothing reads (#411) is as hidden as the list of edges it is made of: it joins `rels`, so a later
    // read of it keeps the walk.
    let mut rels: Vec<Slot> = rels.to_vec();
    let mut tainted = vec![end];
    // Slots that hold the id of the end node (a string): a function of the end node alone, equal exactly when the ids are.
    let mut ids: Vec<Slot> = Vec::new();
    for (j, op) in plan.ops.iter().enumerate().skip(from) {
        match op {
            Op::Filter(e) => {
                if mentions(e, &rels) {
                    return Err("a filter reads the list of edges of the path");
                }
            }
            Op::Project {
                items,
                distinct: false,
            } => {
                for (e, slot) in items {
                    // The path of the step itself, which nothing may read from here on.
                    if matches!(e, Expr::Call(Function::PathOf | Function::Reverse, _))
                        && mentions(e, &rels)
                        && !rels.contains(slot)
                    {
                        rels.push(*slot);
                        continue;
                    }
                    if rels.contains(slot) || mentions(e, &rels) {
                        return Err("a projection reads the list of edges of the path");
                    }
                    if mentions(e, &tainted) {
                        tainted.push(*slot);
                        if is_end_id(e, end) {
                            ids.push(*slot);
                        }
                    }
                }
            }
            Op::Project {
                items,
                distinct: true,
            } => {
                // Plain slots only: the end node, or a slot the step did not touch.
                let plain = items.iter().all(|(e, slot)| {
                    !rels.contains(slot)
                        && ((props && !mentions(e, &rels))
                            || is_end_id(e, end)
                            || matches!(id_of(e), Some(s) if s != end && !tainted.contains(&s) && !rels.contains(&s))
                            || matches!(e, Expr::Slot(s) if *s == end || ids.contains(s) || (!tainted.contains(s) && !rels.contains(s))))
                });
                // Without a sort (#405) the rows keep the order the step finds them in: breadth first (by input row, then
                // by distance from the start, then by the order of the edges), deterministic but not the walk's order. The
                // language leaves it unspecified without `ORDER BY`.
                let sorted = matches!(plan.ops.get(j + 1), Some(Op::Sort(_)));
                let (covered, blind) = match plan.ops.get(j + 1) {
                    Some(Op::Sort(keys)) => (
                        items
                            .iter()
                            .all(|(_, slot)| keys.iter().any(|k| k.expr == Expr::Slot(*slot))),
                        // What the kept row carries besides the projected slots is the first arrival's: nothing may read it.
                        keys.iter()
                            .all(|k| !mentions(&k.expr, &tainted) && !mentions(&k.expr, &rels)),
                    ),
                    _ => (true, true),
                };
                let columns = plan
                    .columns
                    .iter()
                    .all(|c| !tainted.contains(&c.slot) && !rels.contains(&c.slot));
                // The rows after the projection and the sort are the same rows in the same order for both plans, so an
                // aggregation of them that reads nothing the step bound (`collect(i)` of the sorted distinct ids) is too.
                let mut rest = true;
                for op in &plan.ops[(j + 1 + usize::from(sorted))..] {
                    match op {
                        Op::Skip(e) | Op::Limit(e) => rest &= !mentions(e, &rels),
                        Op::Distinct(slots) => rest &= !slots.iter().any(|s| rels.contains(s)),
                        Op::Aggregate { keys, aggregates } => {
                            let reads = |e: &Expr| mentions(e, &tainted) || mentions(e, &rels);
                            rest &= keys.iter().all(|(e, _)| !reads(e))
                                && aggregates
                                    .iter()
                                    .all(|a| a.arg.as_ref().is_none_or(|e| !reads(e)));
                            break;
                        }
                        _ => rest = false,
                    }
                }
                if !plain {
                    return Err(
                        "non-id projection (a property or expression of the end node, or the path)",
                    );
                }
                if !covered {
                    return Err("ORDER BY does not cover every projected column");
                }
                if !blind {
                    return Err("ORDER BY reads the end node or the path");
                }
                if !columns {
                    return Err("a returned column depends on the step");
                }
                if !rest {
                    return Err("an operation after the projection is not SKIP, LIMIT, DISTINCT or a count over plain slots");
                }
                return Ok(());
            }
            Op::Sort(keys) => {
                // `WITH id(b) AS i ORDER BY i RETURN collect(DISTINCT i)` (or `count`): the ids come out in the order of the
                // sort, each once, whatever the number of paths to each. The primary key is the id; the keys after it only
                // break ties between rows with the same id, which `DISTINCT` merges.
                let Some(Op::Aggregate {
                    keys: groups,
                    aggregates,
                }) = plan.ops.get(j + 1)
                else {
                    return Err(
                        "ORDER BY without a DISTINCT aggregate after it (the rows would keep the walk's order)",
                    );
                };
                let primary = match keys.first().map(|k| &k.expr) {
                    Some(Expr::Slot(s)) if ids.contains(s) => *s,
                    _ => return Err("the primary ORDER BY key is not the id of the end node"),
                };
                let reads = |e: &Expr| mentions(e, &tainted) || mentions(e, &rels);
                let ok = keys[1..].iter().all(|k| !reads(&k.expr))
                    && groups.is_empty()
                    && aggregates.iter().all(|a| {
                        matches!(a.func, AggFunc::Count | AggFunc::Collect)
                            && a.distinct
                            && !rels.contains(&a.slot)
                            && a.arg == Some(Expr::Slot(primary))
                    })
                    && plan
                        .columns
                        .iter()
                        .all(|c| !tainted.contains(&c.slot) && !rels.contains(&c.slot));
                return if ok {
                    Ok(())
                } else {
                    Err("the aggregate after ORDER BY is not count/collect(DISTINCT id of the end node)")
                };
            }
            Op::Aggregate { keys, aggregates } => {
                let ok = keys.iter().all(|(e, slot)| {
                    !rels.contains(slot) && (props || !mentions(e, &tainted)) && !mentions(e, &rels)
                }) && aggregates.iter().all(|a| {
                    a.distinct
                        && !rels.contains(&a.slot)
                        && match a.func {
                            AggFunc::Count => a.arg.as_ref().is_some_and(|e| !mentions(e, &rels)),
                            // The ids of the end nodes, each once (#411): the same list in the order of the search, which the
                            // language leaves open without an `ORDER BY`. Only the id: the first of two equal values of
                            // different kinds is the one that stays, and ids are strings.
                            AggFunc::Collect => a.arg.as_ref().is_some_and(|e| {
                                is_end_id(e, end) || matches!(e, Expr::Slot(s) if ids.contains(s))
                            }),
                            _ => false,
                        }
                });
                return if ok {
                    Ok(())
                } else {
                    Err("the aggregation is not count(DISTINCT x) or collect(DISTINCT id of the end node) grouped by nothing the step binds")
                };
            }
            _ => {
                return Err(
                    "an operation after the step is not a filter, projection or aggregation",
                )
            }
        }
    }
    Err("no DISTINCT projection or count(DISTINCT) after the step: every path is returned")
}

/// Whether an `EXISTS` may be answered for many start nodes by one search from its targets (#415), with the step and the slot
/// of the outer row its start is imported from, or why not. The subquery must be one variable-length step of `min` 0 or 1
/// from an imported node to a free node (not bound to the outer row), whose type, property and end-node conditions are
/// constants (literals or parameters), so that the targets and the edges the step may take are the same for every start node.
pub(crate) fn exists_multi_decision(e: &Exists) -> Result<(&Expand, Slot), &'static str> {
    let [Op::Expand(x)] = e.plan.ops.as_slice() else {
        return Err("the pattern is not one step");
    };
    let Some((min, _)) = x.hops else {
        return Err("not a variable-length step");
    };
    if min > 1 {
        return Err("min >= 2");
    }
    if x.rel_bound || x.to_bound || !x.distinct_from.is_empty() {
        return Err(
            "the relationship or the end node is bound, or must differ from another relationship",
        );
    }
    let constant = |(_, v): &(String, Expr)| matches!(v, Expr::Literal(_) | Expr::Param(_));
    if !x.props.iter().all(constant) || !x.to_props.iter().all(constant) {
        return Err("a property condition is not a constant");
    }
    match e.imports.iter().find(|(_, to)| *to == x.from) {
        Some((outer, _)) => Ok((x, *outer)),
        None => Err("the start of the step is not imported"),
    }
}

/// Whether the variable-length step at `i` of an existence test may go breadth first: nothing after it reads the edges of
/// its path (the rest are steps and filters that neither name its relationship slot nor must differ from it).
fn exists_reach(plan: &Plan, i: usize) -> bool {
    exists_decision(plan, i).is_ok()
}

/// [`exists_reach`] with its reason (provisional, #411).
pub(crate) fn exists_decision(plan: &Plan, i: usize) -> Result<(), &'static str> {
    let Op::Expand(x) = &plan.ops[i] else {
        return Err("not a variable-length step");
    };
    let Some((min, _)) = x.hops else {
        return Err("not a variable-length step");
    };
    if min > 1 {
        return Err("min >= 2");
    }
    if x.rel_bound {
        return Err("the list of edges is bound already");
    }
    let mentions = |e: &Expr| {
        let mut found = false;
        expr_slots(e, &mut |s| found |= s == x.rel);
        found
    };
    let ok = plan.ops[i + 1..].iter().all(|op| match op {
        Op::Filter(e) => !mentions(e),
        Op::CheckNode { props, .. } => props.iter().all(|(_, e)| !mentions(e)),
        Op::Expand(y) => {
            y.rel != x.rel
                && !y.distinct_from.contains(&x.rel)
                && y.props.iter().chain(&y.to_props).all(|(_, e)| !mentions(e))
        }
        _ => false,
    });
    if ok {
        Ok(())
    } else {
        Err("something after the step reads the list of edges or is not a filter, node check or step")
    }
}

/// The operations of an `OPTIONAL MATCH` at `plan.ops[i]` followed by the operations after it as one plan, with the index of
/// its variable-length step, when the pattern is `CheckNode`s, that step, the path variable and `WHERE` filters (#411): the step may go breadth
/// first when it would in that plan. What the `OPTIONAL MATCH` adds is the row of a start that reaches nothing, once, with
/// nulls; the distinct end nodes of the search are those the walk finds, filters included, so the rest sees the same set.
pub(crate) fn optional_reach_plan(plan: &Plan, i: usize, inner: &[Op]) -> Option<(Plan, usize)> {
    let k = inner
        .iter()
        .position(|o| matches!(o, Op::Expand(x) if x.hops.is_some()))?;
    let shape = inner[..k].iter().all(|o| matches!(o, Op::CheckNode { .. }))
        && inner[k + 1..].iter().all(|o| {
            matches!(o, Op::Filter(_))
                || matches!(o, Op::Project { items, distinct: false }
                    if matches!(items.as_slice(), [(Expr::Call(Function::PathOf | Function::Reverse, _), _)]))
        });
    shape.then(|| {
        (
            Plan {
                slots: plan.slots,
                ops: inner.iter().chain(&plan.ops[i + 1..]).cloned().collect(),
                columns: plan.columns.clone(),
            },
            k,
        )
    })
}

/// Whether everything after the fused edge reach that starts at `plan.ops[i]` reads nothing but the edge of its `UNWIND` and
/// what the later operations compute themselves (#411): then rows that differ only in the start node, or in anything else
/// bound before the step, give the same values downstream, and the `DISTINCT` that [`edge_reach_decision`] requires removes
/// the repeats. An edge may then be kept once for all the rows of the step.
fn edge_rest_reads_only(plan: &Plan, i: usize, edge: Option<(Slot, usize)>) -> bool {
    let Some((e_slot, used)) = edge else {
        return false;
    };
    let mut known = vec![e_slot];
    let mut ok = true;
    let reads = |e: &Expr, known: &[Slot], ok: &mut bool| {
        expr_slots(e, &mut |s| *ok &= known.contains(&s));
    };
    for op in &plan.ops[i + used..] {
        match op {
            Op::Filter(e) | Op::Skip(e) | Op::Limit(e) => reads(e, &known, &mut ok),
            Op::Project { items, .. } => {
                for (e, _) in items {
                    reads(e, &known, &mut ok);
                }
                known.extend(items.iter().map(|(_, slot)| *slot));
            }
            Op::Aggregate { keys, aggregates } => {
                for (e, _) in keys {
                    reads(e, &known, &mut ok);
                }
                for a in aggregates {
                    if let Some(e) = &a.arg {
                        reads(e, &known, &mut ok);
                    }
                    ok &= a.distinct;
                }
                known.extend(keys.iter().map(|(_, slot)| *slot));
                known.extend(aggregates.iter().map(|a| a.slot));
            }
            Op::Distinct(slots) => ok &= slots.iter().all(|s| known.contains(s)),
            Op::Sort(keys) => keys.iter().for_each(|k| reads(&k.expr, &known, &mut ok)),
            _ => ok = false,
        }
    }
    ok && plan.columns.iter().all(|c| known.contains(&c.slot))
}

/// The slot whose element's id `e` reads: `id(x)`, `elementId(x)` or `x.id`. The store's `id` is a string (see
/// [`GraphStore::node_property`]), so equal ids are the same value (`1` and `1.0` cannot meet).
fn id_of(e: &Expr) -> Option<Slot> {
    match e {
        Expr::Call(Function::Id, args) => match args.as_slice() {
            [Expr::Slot(s)] => Some(*s),
            _ => None,
        },
        Expr::Property(base, key) if key == "id" => match **base {
            Expr::Slot(s) => Some(s),
            _ => None,
        },
        _ => None,
    }
}

/// Whether `e` reads the id of the node in slot `to`.
fn is_end_id(e: &Expr, to: Slot) -> bool {
    id_of(e) == Some(to)
}

/// Calls `f` on every slot an expression reads.
fn expr_slots(e: &Expr, f: &mut dyn FnMut(Slot)) {
    if let Expr::Slot(s) = e {
        f(*s);
    }
    if let Expr::Comprehension { slot, .. } = e {
        f(*slot);
    }
    if let Expr::Exists(x) = e {
        x.imports.iter().for_each(|(from, _)| f(*from));
    }
    e.for_each_child(&mut |c| expr_slots(c, f));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::Aggregate;
    use crate::store::{Direction, EdgeRef};
    use crate::value::EdgeId;

    /// Three nodes: a (kind K, n = 1), b (kind K, n = 2), c (kind L, no n).
    struct Tiny;

    impl GraphStore for Tiny {
        fn node_count(&self) -> usize {
            3
        }
        fn node_label(&self, node: NodeId) -> std::borrow::Cow<'_, str> {
            std::borrow::Cow::from(["K", "K", "L"][node.0 as usize])
        }
        fn node_property(&self, node: NodeId, key: &str) -> Value {
            match (node.0, key) {
                (_, "id") => Value::String(["a", "b", "c"][node.0 as usize].to_string()),
                (0, "n") => Value::Int(1),
                (1, "n") => Value::Int(2),
                _ => Value::Null,
            }
        }
        fn edge_count(&self) -> usize {
            EDGES.len()
        }
        fn edge_type(&self, edge: EdgeId) -> std::borrow::Cow<'_, str> {
            std::borrow::Cow::from(EDGES[edge.0 as usize].2)
        }
        fn edge_property(&self, edge: EdgeId, key: &str) -> Value {
            match key {
                "id" => Value::String(format!("e{}", edge.0)),
                "since" => Value::Int(edge.0 as i64 + 1),
                _ => Value::Null,
            }
        }
        fn edges_of(&self, node: NodeId, direction: Direction) -> Vec<EdgeRef> {
            let mut out = Vec::new();
            for (i, (source, target, _)) in EDGES.iter().enumerate() {
                let (outgoing, incoming) = (*source == node.0, *target == node.0);
                let wanted = match direction {
                    Direction::Out => outgoing,
                    Direction::In => incoming,
                    Direction::Both => outgoing || incoming,
                };
                if wanted {
                    // For Both the other end of a non-loop edge is whichever end is not the node.
                    let other = if outgoing && direction != Direction::In {
                        *target
                    } else {
                        *source
                    };
                    out.push(EdgeRef {
                        edge: EdgeId(i as u32),
                        other: NodeId(other),
                    });
                }
            }
            out
        }
    }

    /// e0: a to b (R), e1: a to b (R, parallel), e2: b to c (S), e3: c to c (R, a self-loop).
    const EDGES: [(u32, u32, &str); 4] = [(0, 1, "R"), (0, 1, "R"), (1, 2, "S"), (2, 2, "R")];

    fn lit(v: Value) -> Expr {
        Expr::Literal(v)
    }

    fn run(plan: &Plan) -> Result<ResultSet, QueryError> {
        execute(plan, &Tiny, &BTreeMap::new(), Limits::default())
    }

    /// `UNWIND` of the literals, projected into slot 1 by `expr` over slot 0.
    fn over(items: Vec<Value>, expr: Expr) -> Plan {
        Plan {
            slots: 2,
            ops: vec![
                Op::Unwind {
                    expr: lit(Value::List(items)),
                    slot: 0,
                },
                Op::Project {
                    items: vec![(expr, 1)],
                    distinct: false,
                },
            ],
            columns: vec![Column {
                name: "r".into(),
                slot: 1,
            }],
        }
    }

    fn col(plan: &Plan) -> Vec<Value> {
        run(plan)
            .unwrap()
            .rows
            .into_iter()
            .map(|mut r| r.remove(0))
            .collect()
    }

    #[test]
    fn three_valued_logic_follows_cypher() {
        let t = lit(Value::Bool(true));
        let f = lit(Value::Bool(false));
        let n = lit(Value::Null);
        let and =
            |a: &Expr, b: &Expr| Expr::Binary(BinOp::And, Box::new(a.clone()), Box::new(b.clone()));
        let or =
            |a: &Expr, b: &Expr| Expr::Binary(BinOp::Or, Box::new(a.clone()), Box::new(b.clone()));
        let eval = |e: Expr| col(&over(vec![Value::Int(0)], e)).remove(0);
        assert_eq!(eval(and(&n, &f)), Value::Bool(false));
        assert_eq!(eval(and(&n, &t)), Value::Null);
        assert_eq!(eval(or(&n, &t)), Value::Bool(true));
        assert_eq!(eval(or(&n, &f)), Value::Null);
        assert_eq!(eval(Expr::Not(Box::new(n.clone()))), Value::Null);
    }

    #[test]
    fn comparing_with_null_is_null_and_a_filter_drops_the_row() {
        let plan = Plan {
            slots: 1,
            ops: vec![
                Op::ScanNodes {
                    slot: 0,
                    label: None,
                    props: vec![],
                },
                Op::Filter(Expr::Compare(
                    Box::new(Expr::Property(Box::new(Expr::Slot(0)), "n".into())),
                    vec![(CmpOp::Gt, lit(Value::Int(1)))],
                )),
            ],
            columns: vec![Column {
                name: "n".into(),
                slot: 0,
            }],
        };
        // a: 1 > 1 is false, b: 2 > 1 is true, c: null > 1 is null.
        assert_eq!(run(&plan).unwrap().rows, vec![vec![Value::Node(NodeId(1))]]);
    }

    #[test]
    fn in_follows_the_null_rules() {
        let list = |v: Vec<Value>| Box::new(lit(Value::List(v)));
        let x = |v: Value| Box::new(lit(v));
        let eval = |e: Expr| col(&over(vec![Value::Int(0)], e)).remove(0);
        assert_eq!(
            eval(Expr::In(
                x(Value::Int(1)),
                list(vec![Value::Int(1), Value::Null])
            )),
            Value::Bool(true)
        );
        assert_eq!(
            eval(Expr::In(
                x(Value::Int(2)),
                list(vec![Value::Int(1), Value::Null])
            )),
            Value::Null
        );
        assert_eq!(
            eval(Expr::In(x(Value::Int(2)), list(vec![Value::Int(1)]))),
            Value::Bool(false)
        );
        assert_eq!(
            eval(Expr::In(x(Value::Null), list(vec![]))),
            Value::Bool(false)
        );
        assert_eq!(
            eval(Expr::In(x(Value::Null), list(vec![Value::Int(1)]))),
            Value::Null
        );
    }

    #[test]
    fn an_integer_equals_the_float_of_the_same_value() {
        assert_eq!(equals(&Value::Int(1), &Value::Float(1.0)), Some(true));
        assert_eq!(
            equals(&Value::Int(1), &Value::String("1".into())),
            Some(false)
        );
        assert_eq!(equals(&Value::Null, &Value::Null), None);
    }

    #[test]
    fn integer_overflow_and_division_by_zero_are_errors_not_wraps() {
        let add = Expr::Binary(
            BinOp::Add,
            Box::new(Expr::Slot(0)),
            Box::new(lit(Value::Int(1))),
        );
        let e = run(&over(vec![Value::Int(i64::MAX)], add)).unwrap_err();
        assert_eq!(e.class, crate::ErrorClass::Runtime);
        let div = Expr::Binary(
            BinOp::Div,
            Box::new(lit(Value::Int(1))),
            Box::new(Expr::Slot(0)),
        );
        assert!(run(&over(vec![Value::Int(0)], div))
            .unwrap_err()
            .message
            .contains("division by zero"));
        let fdiv = Expr::Binary(
            BinOp::Div,
            Box::new(lit(Value::Float(0.0))),
            Box::new(lit(Value::Float(0.0))),
        );
        assert!(run(&over(vec![Value::Int(0)], fdiv))
            .unwrap_err()
            .message
            .contains("NaN"));
    }

    #[test]
    fn integer_division_truncates_and_arithmetic_mixes_integers_and_floats() {
        let d = |a: i64, b: i64| {
            Expr::Binary(
                BinOp::Div,
                Box::new(lit(Value::Int(a))),
                Box::new(lit(Value::Int(b))),
            )
        };
        assert_eq!(
            col(&over(vec![Value::Int(0)], d(7, 2))),
            vec![Value::Int(3)]
        );
        assert_eq!(
            col(&over(vec![Value::Int(0)], d(-7, 2))),
            vec![Value::Int(-3)]
        );
        let m = Expr::Binary(
            BinOp::Mul,
            Box::new(lit(Value::Int(2))),
            Box::new(lit(Value::Float(1.5))),
        );
        assert_eq!(col(&over(vec![Value::Int(0)], m)), vec![Value::Float(3.0)]);
    }

    #[test]
    fn order_by_puts_null_last_ascending_and_first_descending_and_keeps_ties_in_order() {
        let sorted = |descending: bool| {
            let plan = Plan {
                slots: 1,
                ops: vec![
                    Op::ScanNodes {
                        slot: 0,
                        label: None,
                        props: vec![],
                    },
                    Op::Sort(vec![SortKey {
                        expr: Expr::Property(Box::new(Expr::Slot(0)), "n".into()),
                        descending,
                    }]),
                ],
                columns: vec![Column {
                    name: "n".into(),
                    slot: 0,
                }],
            };
            run(&plan)
                .unwrap()
                .rows
                .into_iter()
                .map(|mut r| r.remove(0))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            sorted(false),
            vec![
                Value::Node(NodeId(0)),
                Value::Node(NodeId(1)),
                Value::Node(NodeId(2))
            ]
        );
        assert_eq!(
            sorted(true),
            vec![
                Value::Node(NodeId(2)),
                Value::Node(NodeId(1)),
                Value::Node(NodeId(0))
            ]
        );
    }

    #[test]
    fn aggregates_over_nothing_and_over_groups() {
        let count_all = |label: Option<&str>| Plan {
            slots: 2,
            ops: vec![
                Op::ScanNodes {
                    slot: 0,
                    label: label.map(str::to_string),
                    props: vec![],
                },
                Op::Aggregate {
                    keys: vec![],
                    aggregates: vec![Aggregate {
                        func: AggFunc::Count,
                        arg: None,
                        distinct: false,
                        slot: 1,
                    }],
                },
            ],
            columns: vec![Column {
                name: "c".into(),
                slot: 1,
            }],
        };
        assert_eq!(col(&count_all(None)), vec![Value::Int(3)]);
        // No node has this label: without keys there is still one row, with 0.
        assert_eq!(col(&count_all(Some("Z"))), vec![Value::Int(0)]);
        // Grouped by label: K twice, L once, in the order first seen.
        let grouped = Plan {
            slots: 3,
            ops: vec![
                Op::ScanNodes {
                    slot: 0,
                    label: None,
                    props: vec![],
                },
                Op::Aggregate {
                    keys: vec![(Expr::Property(Box::new(Expr::Slot(0)), "n".into()), 1)],
                    aggregates: vec![Aggregate {
                        func: AggFunc::Count,
                        arg: None,
                        distinct: false,
                        slot: 2,
                    }],
                },
            ],
            columns: vec![
                Column {
                    name: "n".into(),
                    slot: 1,
                },
                Column {
                    name: "c".into(),
                    slot: 2,
                },
            ],
        };
        assert_eq!(
            run(&grouped).unwrap().rows,
            vec![
                vec![Value::Int(1), Value::Int(1)],
                vec![Value::Int(2), Value::Int(1)],
                vec![Value::Null, Value::Int(1)],
            ]
        );
    }

    #[test]
    fn sum_adds_integers_exactly_and_overflow_is_an_error() {
        let sum = |values: Vec<Value>| {
            let plan = Plan {
                slots: 2,
                ops: vec![
                    Op::Unwind {
                        expr: lit(Value::List(values)),
                        slot: 0,
                    },
                    Op::Aggregate {
                        keys: vec![],
                        aggregates: vec![Aggregate {
                            func: AggFunc::Sum,
                            arg: Some(Expr::Slot(0)),
                            distinct: false,
                            slot: 1,
                        }],
                    },
                ],
                columns: vec![Column {
                    name: "s".into(),
                    slot: 1,
                }],
            };
            run(&plan).map(|r| r.rows[0][0].clone())
        };
        assert_eq!(sum(vec![Value::Int(1), Value::Int(2)]), Ok(Value::Int(3)));
        assert_eq!(
            sum(vec![Value::Int(1), Value::Float(0.5)]),
            Ok(Value::Float(1.5))
        );
        assert_eq!(sum(vec![]), Ok(Value::Int(0)));
        assert!(sum(vec![Value::Int(i64::MAX), Value::Int(1)]).is_err());
    }

    #[test]
    fn the_work_budget_stops_a_query_and_says_so() {
        let plan = Plan {
            slots: 2,
            ops: vec![
                Op::ScanNodes {
                    slot: 0,
                    label: None,
                    props: vec![],
                },
                Op::ScanNodes {
                    slot: 1,
                    label: None,
                    props: vec![],
                },
            ],
            columns: vec![],
        };
        let tight = Limits {
            max_steps: 5,
            max_rows: 1_000,
            ..Limits::default()
        };
        let e = execute(&plan, &Tiny, &BTreeMap::new(), tight).unwrap_err();
        assert_eq!(e.class, crate::ErrorClass::Limit);
        assert!(e.message.contains("stopped after"), "{e}");
        let rows = Limits {
            max_steps: 1_000,
            max_rows: 4,
            ..Limits::default()
        };
        assert_eq!(
            execute(&plan, &Tiny, &BTreeMap::new(), rows)
                .unwrap_err()
                .class,
            crate::ErrorClass::Limit
        );
    }

    #[test]
    fn a_negative_limit_and_a_missing_parameter_are_errors() {
        let plan = |limit: Expr| Plan {
            slots: 1,
            ops: vec![Op::Limit(limit)],
            columns: vec![],
        };
        assert!(run(&plan(lit(Value::Int(-1)))).is_err());
        assert!(run(&plan(Expr::Param("n".into())))
            .unwrap_err()
            .message
            .contains("$n"));
        let params = BTreeMap::from([("n".to_string(), Value::Int(0))]);
        assert!(execute(
            &plan(Expr::Param("n".into())),
            &Tiny,
            &params,
            Limits::default()
        )
        .unwrap()
        .rows
        .is_empty());
    }

    fn expand(from: usize, rel: usize, to: usize, direction: Direction, types: &[&str]) -> Expand {
        Expand {
            from,
            rel,
            to,
            direction,
            types: types.iter().map(|t| t.to_string()).collect(),
            props: vec![],
            to_bound: false,
            rel_bound: false,
            to_label: None,
            to_props: vec![],
            distinct_from: vec![],
            hops: None,
        }
    }

    fn scan(slot: usize) -> Op {
        Op::ScanNodes {
            slot,
            label: None,
            props: vec![],
        }
    }

    fn count_rows(plan: &Plan) -> usize {
        run(plan).unwrap().rows.len()
    }

    fn plan_of(slots: usize, ops: Vec<Op>) -> Plan {
        Plan {
            slots,
            ops,
            columns: vec![],
        }
    }

    #[test]
    fn a_directed_pattern_follows_edges_in_their_direction_and_counts_parallel_edges() {
        // (a)-[r:R]->(b): e0, e1 (parallel) and e3 (the self-loop).
        assert_eq!(
            count_rows(&plan_of(
                3,
                vec![scan(0), Op::Expand(expand(0, 1, 2, Direction::Out, &["R"]))]
            )),
            3
        );
        // (b)<-[r:R]-(a): the same three edges read from the other end.
        assert_eq!(
            count_rows(&plan_of(
                3,
                vec![scan(0), Op::Expand(expand(0, 1, 2, Direction::In, &["R"]))]
            )),
            3
        );
        // Type alternatives, [:R|S]: all four edges.
        assert_eq!(
            count_rows(&plan_of(
                3,
                vec![
                    scan(0),
                    Op::Expand(expand(0, 1, 2, Direction::Out, &["R", "S"]))
                ]
            )),
            4
        );
        // No type: all four.
        assert_eq!(
            count_rows(&plan_of(
                3,
                vec![scan(0), Op::Expand(expand(0, 1, 2, Direction::Out, &[]))]
            )),
            4
        );
    }

    #[test]
    fn an_undirected_pattern_matches_a_self_loop_once_and_every_other_edge_twice() {
        // e0, e1, e2 twice each, e3 once: 7.
        assert_eq!(
            count_rows(&plan_of(
                3,
                vec![scan(0), Op::Expand(expand(0, 1, 2, Direction::Both, &[]))]
            )),
            7
        );
    }

    #[test]
    fn a_bound_end_turns_the_expansion_into_a_check() {
        // (a)-[r]->(a): only the self-loop.
        let mut x = expand(0, 1, 0, Direction::Out, &[]);
        x.to_bound = true;
        let result = run(&plan_of(2, vec![scan(0), Op::Expand(x)])).unwrap();
        assert_eq!(result.rows.len(), 1);
    }

    #[test]
    fn a_relationship_is_used_once_within_one_pattern() {
        // (x)-[r1]->(y)-[r2]->(z): (e0,e2), (e1,e2), (e2,e3); the pair (e3,e3) is the same edge twice.
        let two_steps = |distinct: bool| {
            let first = expand(0, 1, 2, Direction::Out, &[]);
            let mut second = expand(2, 3, 4, Direction::Out, &[]);
            if distinct {
                second.distinct_from = vec![1];
            }
            plan_of(5, vec![scan(0), Op::Expand(first), Op::Expand(second)])
        };
        assert_eq!(count_rows(&two_steps(true)), 3);
        assert_eq!(count_rows(&two_steps(false)), 4);
    }

    #[test]
    fn edge_properties_filter_and_can_be_read() {
        let mut x = expand(0, 1, 2, Direction::Out, &["R"]);
        x.props = vec![("since".to_string(), lit(Value::Int(2)))]; // e1
        let plan = Plan {
            slots: 3,
            ops: vec![scan(0), Op::Expand(x)],
            columns: vec![Column {
                name: "id".into(),
                slot: 1,
            }],
        };
        assert_eq!(run(&plan).unwrap().rows, vec![vec![Value::Edge(EdgeId(1))]]);
        let read = Plan {
            slots: 3,
            ops: vec![
                scan(0),
                Op::Expand(expand(0, 1, 2, Direction::Out, &["S"])),
                Op::Project {
                    items: vec![(Expr::Property(Box::new(Expr::Slot(1)), "id".into()), 0)],
                    distinct: false,
                },
            ],
            columns: vec![Column {
                name: "id".into(),
                slot: 0,
            }],
        };
        assert_eq!(
            run(&read).unwrap().rows,
            vec![vec![Value::String("e2".into())]]
        );
    }

    fn var(min: u32, max: Option<u32>, direction: Direction) -> Op {
        let mut x = expand(0, 1, 2, direction, &[]);
        x.hops = Some((min, max));
        Op::Expand(x)
    }

    #[test]
    fn a_variable_length_step_counts_paths_that_use_no_edge_twice() {
        // *1..2 over e0 e1 (a to b, parallel), e2 (b to c), e3 (c loop): from a 2 + 2, from b 1 + 1, from c 1.
        let rows = |op| count_rows(&plan_of(3, vec![scan(0), op]));
        assert_eq!(rows(var(1, Some(2), Direction::Out)), 7);
        // Unbounded: also a-b-c-loop twice more (e0 e2 e3, e1 e2 e3): 9 paths of one or more edges.
        assert_eq!(rows(var(1, None, Direction::Out)), 9);
        // *0..0 is the empty path once per node, with an empty list of edges.
        let zero = run(&plan_of(3, vec![scan(0), var(0, Some(0), Direction::Out)])).unwrap();
        assert_eq!(zero.rows.len(), 3);
    }

    #[test]
    fn a_path_holds_its_edges_in_order() {
        let plan = Plan {
            slots: 3,
            ops: vec![
                Op::ScanNodes {
                    slot: 0,
                    label: None,
                    props: vec![("id".to_string(), lit(Value::String("a".into())))],
                },
                var(2, Some(2), Direction::Out),
            ],
            columns: vec![Column {
                name: "path".into(),
                slot: 1,
            }],
        };
        let edges =
            |a: u32, b: u32| Value::List(vec![Value::Edge(EdgeId(a)), Value::Edge(EdgeId(b))]);
        assert_eq!(
            run(&plan).unwrap().rows,
            vec![vec![edges(0, 2)], vec![edges(1, 2)]]
        );
    }

    #[test]
    fn an_unbounded_step_that_could_go_on_stops_at_the_hop_limit_and_says_so() {
        let plan = plan_of(3, vec![scan(0), var(1, None, Direction::Out)]);
        let tight = Limits {
            max_hops: 1,
            ..Limits::default()
        };
        let e = execute(&plan, &Tiny, &BTreeMap::new(), tight).unwrap_err();
        assert_eq!(e.class, crate::ErrorClass::Limit);
        assert!(e.message.contains("hop limit"), "{e}");
        // A bounded step is not cut by that limit.
        let bounded = plan_of(3, vec![scan(0), var(1, Some(3), Direction::Out)]);
        assert!(execute(&bounded, &Tiny, &BTreeMap::new(), tight).is_ok());
    }

    #[test]
    fn optional_keeps_a_row_without_a_match_once_with_nulls() {
        // For every node: the S edge it starts. Only b has one.
        let optional = Op::Optional(vec![Op::Expand(expand(0, 1, 2, Direction::Out, &["S"]))]);
        let plan = Plan {
            slots: 3,
            ops: vec![scan(0), optional],
            columns: vec![Column {
                name: "to".into(),
                slot: 2,
            }],
        };
        assert_eq!(
            run(&plan).unwrap().rows,
            vec![
                vec![Value::Null],
                vec![Value::Node(NodeId(2))],
                vec![Value::Null],
            ]
        );
    }

    /// A generated multigraph: `nodes` nodes (one label), edges between random ends, so that self-loops, parallel edges
    /// and cycles occur. Types alternate R and S. Only the structure is read.
    struct Gen {
        nodes: u32,
        edges: Vec<(u32, u32)>,
    }

    impl Gen {
        fn new(seed: u64, nodes: u32, edges: u32) -> Self {
            let mut state = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let mut next = |m: u32| {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                ((state >> 33) % u64::from(m)) as u32
            };
            let edges = (0..edges).map(|_| (next(nodes), next(nodes))).collect();
            Gen { nodes, edges }
        }

        fn complete(nodes: u32) -> Self {
            let mut edges = Vec::new();
            for a in 0..nodes {
                for b in 0..nodes {
                    if a != b {
                        edges.push((a, b));
                    }
                }
            }
            Gen { nodes, edges }
        }
    }

    impl GraphStore for Gen {
        fn node_count(&self) -> usize {
            self.nodes as usize
        }
        fn node_label(&self, node: NodeId) -> std::borrow::Cow<'_, str> {
            std::borrow::Cow::from(["K", "L"][node.0 as usize % 2])
        }
        fn node_property(&self, node: NodeId, key: &str) -> Value {
            match key {
                "n" => Value::Int(i64::from(node.0 % 3)),
                // Equal but not the same value: `1` on even nodes, `1.0` on odd ones.
                "z" => Value::Float(if node.0 % 2 == 0 { 0.0 } else { -0.0 }),
                "m" => {
                    if node.0 % 2 == 0 {
                        Value::Int(1)
                    } else {
                        Value::Float(1.0)
                    }
                }
                // Five ids over the nodes: from the sixth node on they repeat, as ids of a loose export may.
                "id" => Value::String(format!("i{}", node.0 % 5)),
                _ => Value::Null,
            }
        }
        fn edge_count(&self) -> usize {
            self.edges.len()
        }
        fn edge_type(&self, edge: EdgeId) -> std::borrow::Cow<'_, str> {
            std::borrow::Cow::from(["R", "S"][edge.0 as usize % 2])
        }
        fn edge_property(&self, edge: EdgeId, key: &str) -> Value {
            match key {
                "w" => Value::Int(i64::from(edge.0 % 3)),
                _ => Value::Null,
            }
        }
        fn edges_of(&self, node: NodeId, direction: Direction) -> Vec<EdgeRef> {
            let mut out = Vec::new();
            for (i, (source, target)) in self.edges.iter().enumerate() {
                let (outgoing, incoming) = (*source == node.0, *target == node.0);
                let wanted = match direction {
                    Direction::Out => outgoing,
                    Direction::In => incoming,
                    Direction::Both => outgoing || incoming,
                };
                if wanted {
                    let other = if outgoing && direction != Direction::In {
                        *target
                    } else {
                        *source
                    };
                    out.push(EdgeRef {
                        edge: EdgeId(i as u32),
                        other: NodeId(other),
                    });
                }
            }
            out
        }
    }

    /// `MATCH (a)-[r*min..max]->(b) RETURN a, count(DISTINCT b)`. With `observed` the plan also reads the list of edges
    /// `r` in a filter that is always true, which keeps the path-by-path walk, the reference.
    fn distinct_count(
        types: &[&str],
        min: u32,
        max: Option<u32>,
        direction: Direction,
        observed: bool,
    ) -> Plan {
        let mut x = expand(0, 1, 2, direction, types);
        x.hops = Some((min, max));
        let mut ops = vec![scan(0), Op::Expand(x)];
        if observed {
            ops.push(Op::Filter(Expr::IsNull(Box::new(Expr::Slot(1)), true)));
        }
        ops.push(Op::Aggregate {
            keys: vec![(Expr::Slot(0), 3)],
            aggregates: vec![Aggregate {
                func: AggFunc::Count,
                arg: Some(Expr::Slot(2)),
                distinct: true,
                slot: 4,
            }],
        });
        Plan {
            slots: 5,
            ops,
            columns: vec![
                Column {
                    name: "a".into(),
                    slot: 3,
                },
                Column {
                    name: "n".into(),
                    slot: 4,
                },
            ],
        }
    }

    #[test]
    fn only_a_step_nobody_observes_takes_the_breadth_first_path() {
        let fast = distinct_count(&[], 1, Some(3), Direction::Out, false);
        let slow = distinct_count(&[], 1, Some(3), Direction::Out, true);
        assert!(reach_only(&fast, 1));
        assert!(!reach_only(&slow, 1));
        // min 2 keeps the walk, as does a plan that returns the nodes themselves (their order is observable).
        assert!(!reach_only(
            &distinct_count(&[], 2, Some(3), Direction::Out, false),
            1
        ));
        let mut distinct_rows = fast.clone();
        distinct_rows.ops[2] = Op::Distinct(vec![2]);
        assert!(!reach_only(&distinct_rows, 1));
    }

    #[test]
    fn breadth_first_end_nodes_equal_the_path_walk_on_cycles_loops_and_parallel_edges() {
        let mut compared = 0;
        for seed in 0..12u64 {
            // Few edges over few nodes: loops, parallel edges, cycles, and some nodes without edges.
            let graph = Gen::new(seed, 6, 3 + seed as u32 % 7);
            for direction in [Direction::Out, Direction::In, Direction::Both] {
                for types in [&[][..], &["R"][..]] {
                    for min in 0..=4 {
                        for max in [Some(0), Some(1), Some(2), Some(3), Some(5), None] {
                            let run_one = |observed| {
                                execute(
                                    &distinct_count(types, min, max, direction, observed),
                                    &graph,
                                    &BTreeMap::new(),
                                    Limits::default(),
                                )
                                .unwrap()
                                .rows
                            };
                            assert_eq!(
                                run_one(false),
                                run_one(true),
                                "seed {seed} {direction:?} {types:?} *{min}..{max:?}"
                            );
                            compared += 1;
                        }
                    }
                }
            }
        }
        assert_eq!(compared, 12 * 3 * 2 * 5 * 6);
    }

    /// `MATCH (a)-[r*min..max]->(b) RETURN b.<key> AS k, count(DISTINCT b) AS c` (grouped) or `RETURN DISTINCT b.<key> AS k`
    /// (`grouped` false). With `observed` the list of edges is read in a filter that is always true: the walk.
    fn by_property(
        key: &str,
        grouped: bool,
        min: u32,
        max: Option<u32>,
        direction: Direction,
        observed: bool,
    ) -> Plan {
        let mut x = expand(0, 1, 2, direction, &[]);
        x.hops = Some((min, max));
        let mut ops = vec![scan(0), Op::Expand(x)];
        if observed {
            ops.push(Op::Filter(Expr::IsNull(Box::new(Expr::Slot(1)), true)));
        }
        let prop = Expr::Property(Box::new(Expr::Slot(2)), key.into());
        let mut columns = vec![Column {
            name: "k".into(),
            slot: 3,
        }];
        if grouped {
            ops.push(Op::Aggregate {
                keys: vec![(prop, 3)],
                aggregates: vec![Aggregate {
                    func: AggFunc::Count,
                    arg: Some(Expr::Slot(2)),
                    distinct: true,
                    slot: 4,
                }],
            });
            columns.push(Column {
                name: "c".into(),
                slot: 4,
            });
        } else {
            ops.push(Op::Project {
                items: vec![(prop, 3)],
                distinct: true,
            });
        }
        Plan {
            slots: 5,
            ops,
            columns,
        }
    }

    #[test]
    fn grouping_and_distinct_over_end_node_properties_go_breadth_first_and_equal_the_walk() {
        let sorted = |mut rows: Vec<Vec<Value>>| {
            rows.sort_by_key(|r| format!("{r:?}"));
            rows
        };
        let mut compared = 0;
        for seed in 0..6u64 {
            let graph = Gen::new(seed + 140, 7, 4 + seed as u32 % 6);
            for grouped in [true, false] {
                for direction in [Direction::Out, Direction::In, Direction::Both] {
                    for (min, max) in [
                        (0, Some(2)),
                        (1, Some(3)),
                        (1, None),
                        (2, Some(3)),
                        (3, None),
                    ] {
                        let fast = by_property("n", grouped, min, max, direction, false);
                        let slow = by_property("n", grouped, min, max, direction, true);
                        assert_eq!(reach_only(&fast, 1), min <= 1);
                        assert!(!reach_only(&slow, 1));
                        let go = |p: &Plan| {
                            sorted(
                                execute(p, &graph, &BTreeMap::new(), Limits::default())
                                    .unwrap()
                                    .rows,
                            )
                        };
                        assert_eq!(
                            go(&fast),
                            go(&slow),
                            "seed {seed} {direction:?} *{min}..{max:?}"
                        );
                        compared += 1;
                    }
                }
            }
        }
        assert_eq!(compared, 6 * 2 * 3 * 5);
    }

    #[test]
    fn identical_is_bit_exact_for_floats_also_inside_lists_and_maps() {
        assert!(!identical(&Value::Float(0.0), &Value::Float(-0.0)));
        assert!(identical(&Value::Float(1.5), &Value::Float(1.5)));
        assert!(!identical(&Value::Int(1), &Value::Float(1.0)));
        let list = |f| Value::List(vec![Value::Float(f)]);
        assert!(!identical(&list(0.0), &list(-0.0)));
        let map = |f| Value::Map([("k".to_string(), Value::Float(f))].into_iter().collect());
        assert!(!identical(&map(0.0), &map(-0.0)));
        assert!(identical(&map(2.0), &map(2.0)));
    }

    #[test]
    fn a_zero_and_a_negative_zero_in_one_group_run_again_on_the_walk() {
        // `0.0` on the even nodes, `-0.0` on the odd ones: one group by `group_key`, so the kept value depends on the order.
        let graph = Gen::complete(5);
        let plan = |observed| by_property("z", false, 1, Some(2), Direction::Out, observed);
        let go = |p: &Plan| {
            execute(p, &graph, &BTreeMap::new(), Limits::default())
                .unwrap()
                .rows
        };
        assert_eq!(go(&plan(false)), go(&plan(true)));
        let (_, steps) = execute_counted(
            &plan(false),
            &graph,
            &BTreeMap::new(),
            Limits::default(),
            false,
        );
        let once = run_once(
            &plan(false),
            &graph,
            &BTreeMap::new(),
            Limits::default(),
            false,
            true,
        )
        .1;
        assert!(steps > once, "the retry is counted: {steps} > {once}");
    }

    #[test]
    fn equal_values_of_different_kinds_in_one_group_run_again_on_the_walk() {
        // `1` on the even nodes, `1.0` on the odd ones: they group together, and which one a group keeps depends on the
        // order of the rows. The breadth-first run notices the merge and the query runs again on the walk, whose answer
        // (first arrival, depth first) is the specified one, so both spellings answer alike.
        let graph = Gen::complete(5);
        for grouped in [true, false] {
            let fast = by_property("m", grouped, 1, Some(2), Direction::Out, false);
            let slow = by_property("m", grouped, 1, Some(2), Direction::Out, true);
            let go = |p: &Plan| {
                execute(p, &graph, &BTreeMap::new(), Limits::default())
                    .unwrap()
                    .rows
            };
            assert_eq!(go(&fast), go(&slow), "grouped {grouped}");
            let (_, steps) =
                execute_counted(&fast, &graph, &BTreeMap::new(), Limits::default(), false);
            let (_, once) = {
                // The steps of the breadth-first run alone are fewer than the total, which includes the second run.
                let r = run_once(
                    &fast,
                    &graph,
                    &BTreeMap::new(),
                    Limits::default(),
                    false,
                    true,
                );
                (r.0.is_ok(), r.1)
            };
            assert!(steps > once, "the retry is counted: {steps} > {once}");
        }
    }

    /// `MATCH (a)-[r*min..max]->(b) UNWIND r AS e RETURN DISTINCT id(e) AS i` (`count` false) or `RETURN count(DISTINCT e)`.
    /// With `observed` the list of edges is read in a filter that is always true (the walk); with `label` the end node
    /// has a label, so the plan stays on the walk.
    fn edge_ids(
        count: bool,
        min: u32,
        max: Option<u32>,
        direction: Direction,
        observed: bool,
        label: bool,
    ) -> Plan {
        let mut x = expand(0, 1, 2, direction, &[]);
        x.hops = Some((min, max));
        if label {
            x.to_label = Some("K".into());
        }
        let mut ops = vec![scan(0), Op::Expand(x)];
        if observed {
            ops.push(Op::Filter(Expr::IsNull(Box::new(Expr::Slot(1)), true)));
        }
        ops.push(Op::Unwind {
            expr: Expr::Slot(1),
            slot: 3,
        });
        if count {
            ops.push(Op::Aggregate {
                keys: vec![],
                aggregates: vec![Aggregate {
                    func: AggFunc::Count,
                    arg: Some(Expr::Slot(3)),
                    distinct: true,
                    slot: 4,
                }],
            });
        } else {
            ops.push(Op::Project {
                items: vec![(Expr::Call(Function::Id, vec![Expr::Slot(3)]), 4)],
                distinct: true,
            });
        }
        Plan {
            slots: 5,
            ops,
            columns: vec![Column {
                name: "c".into(),
                slot: 4,
            }],
        }
    }

    #[test]
    fn the_edges_of_a_reach_set_go_breadth_first_and_equal_the_walk() {
        let sorted = |mut rows: Vec<Vec<Value>>| {
            rows.sort_by_key(|r| format!("{r:?}"));
            rows
        };
        let mut compared = 0;
        let mut fast_plans = 0;
        for seed in 0..8u64 {
            let graph = Gen::new(seed + 200, 6, 3 + seed as u32 % 7);
            for count in [false, true] {
                for direction in [Direction::Out, Direction::In, Direction::Both] {
                    for min in 0..=3 {
                        for max in [Some(1), Some(2), Some(3), Some(5), None] {
                            if max.is_some_and(|m| m < min) {
                                continue;
                            }
                            let fast = edge_ids(count, min, max, direction, false, false);
                            let slow = edge_ids(count, min, max, direction, true, false);
                            let ends = edge_ids(count, min, max, direction, false, true);
                            assert_eq!(
                                edge_reach_decision(&fast, 1, true).is_ok(),
                                min <= 1,
                                "*{min}..{max:?}"
                            );
                            assert!(edge_reach_decision(&slow, 1, true).is_err());
                            assert!(edge_reach_decision(&ends, 1, true).is_err());
                            fast_plans += usize::from(min <= 1);
                            let go = |p: &Plan| {
                                sorted(
                                    execute(p, &graph, &BTreeMap::new(), Limits::default())
                                        .unwrap()
                                        .rows,
                                )
                            };
                            assert_eq!(
                                go(&fast),
                                go(&slow),
                                "seed {seed} {direction:?} *{min}..{max:?}"
                            );
                            compared += 1;
                        }
                    }
                }
            }
        }
        assert!(
            compared > 500 && fast_plans > 150,
            "{compared} {fast_plans}"
        );
    }

    /// The budget of a walk that is meant to run out on a dense graph: far above what the breadth-first plans of these
    /// tests need (under 2000 steps), far below the default, whose run to the end held gigabytes of rows (three such
    /// tests at once shut the CI runner down).
    fn walk_budget() -> Limits {
        Limits {
            max_steps: 200_000,
            ..Limits::default()
        }
    }

    #[test]
    fn the_edges_of_a_reach_set_cost_the_edges_looked_at_where_the_walk_runs_out_of_budget() {
        let graph = Gen::complete(8);
        let fast = edge_ids(true, 1, Some(12), Direction::Out, false, false);
        let rows = execute(&fast, &graph, &BTreeMap::new(), Limits::default())
            .unwrap()
            .rows;
        assert_eq!(rows, vec![vec![Value::Int(56)]]);
        let walk = edge_ids(true, 1, Some(12), Direction::Out, true, false);
        let e = execute(&walk, &graph, &BTreeMap::new(), walk_budget()).unwrap_err();
        assert_eq!(e.class, crate::ErrorClass::Limit);
        let (_, steps) = execute_counted(&fast, &graph, &BTreeMap::new(), Limits::default(), true);
        assert!(steps < 2000, "{steps}");
    }

    #[test]
    fn the_start_is_its_own_end_node_only_through_a_closed_walk_that_reuses_no_edge() {
        let count_of = |graph: &Gen, direction| {
            let plan = distinct_count(&[], 1, Some(2), direction, false);
            let rows = execute(&plan, graph, &BTreeMap::new(), Limits::default())
                .unwrap()
                .rows;
            rows.into_iter().map(|r| r[1].clone()).collect::<Vec<_>>()
        };
        // One edge a to b, undirected: a-e-b-e-a would reuse e, so a is not its own end node (only b is one).
        let single = Gen {
            nodes: 2,
            edges: vec![(0, 1)],
        };
        assert_eq!(count_of(&single, Direction::Both), vec![Value::Int(1); 2]);
        // A parallel edge closes the walk: a, b each reach b, a and themselves.
        let parallel = Gen {
            nodes: 2,
            edges: vec![(0, 1), (0, 1)],
        };
        assert_eq!(count_of(&parallel, Direction::Both), vec![Value::Int(2); 2]);
        // A self-loop: a is its own end node with one edge.
        let looped = Gen {
            nodes: 1,
            edges: vec![(0, 0)],
        };
        assert_eq!(count_of(&looped, Direction::Both), vec![Value::Int(1)]);
        assert_eq!(count_of(&looped, Direction::Out), vec![Value::Int(1)]);
    }

    #[test]
    fn the_breadth_first_step_is_linear_where_the_walk_is_exponential() {
        // Eight nodes, every ordered pair joined: *1..12 has billions of edge-unique paths, and 8 end nodes.
        let graph = Gen::complete(8);
        let plan = distinct_count(&[], 1, Some(12), Direction::Out, false);
        let rows = execute(&plan, &graph, &BTreeMap::new(), Limits::default())
            .unwrap()
            .rows;
        assert_eq!(rows.len(), 8);
        assert!(rows.iter().all(|r| r[1] == Value::Int(8)));
        // The walk runs out of the work budget; the budget is deterministic, so the error is too.
        let walk = distinct_count(&[], 1, Some(12), Direction::Out, true);
        let e = execute(&walk, &graph, &BTreeMap::new(), walk_budget()).unwrap_err();
        assert_eq!(e.class, crate::ErrorClass::Limit);
        // The breadth-first step is bound by the budget too, and stops at the same step count every time.
        let tight = Limits {
            max_steps: 100,
            ..Limits::default()
        };
        let a = execute(&plan, &graph, &BTreeMap::new(), tight).unwrap_err();
        let b = execute(&plan, &graph, &BTreeMap::new(), tight).unwrap_err();
        assert_eq!(
            (a.class, &a.message),
            (crate::ErrorClass::Limit, &b.message)
        );
    }

    /// Variants of the plan of `distinct_count`, each with the shape the fast path allows and one the step's other plan
    /// details exercise: 0 a relationship bound earlier in the same `MATCH` (`distinct_from`), 1 the end bound (`to_bound`),
    /// 2 end label and properties and edge properties, 3 no grouping key, 4 a projection and a `WHERE` on the end variable.
    fn variant(
        kind: u32,
        min: u32,
        max: Option<u32>,
        direction: Direction,
        observed: bool,
    ) -> (Plan, usize) {
        let mut x = expand(0, 1, 2, direction, &[]);
        x.hops = Some((min, max));
        let mut ops = vec![scan(0)];
        match kind {
            0 => {
                ops.push(Op::Expand(expand(0, 5, 6, direction, &[])));
                x.distinct_from = vec![5];
            }
            1 => {
                ops.push(scan(2));
                x.to_bound = true;
            }
            2 => {
                x.to_label = Some("L".into());
                x.to_props = vec![("n".into(), lit(Value::Int(1)))];
                x.props = vec![("w".into(), lit(Value::Int(1)))];
            }
            _ => {}
        }
        let at = ops.len();
        ops.push(Op::Expand(x));
        let mut arg = Expr::Slot(2);
        if kind == 4 {
            ops.push(Op::Filter(Expr::Compare(
                Box::new(Expr::Property(Box::new(Expr::Slot(2)), "n".into())),
                vec![(CmpOp::Ne, lit(Value::Int(0)))],
            )));
            ops.push(Op::Project {
                items: vec![(Expr::Property(Box::new(Expr::Slot(2)), "n".into()), 7)],
                distinct: false,
            });
            arg = Expr::Slot(7);
        }
        if observed {
            ops.push(Op::Filter(Expr::IsNull(Box::new(Expr::Slot(1)), true)));
        }
        let keys = if kind == 3 {
            vec![]
        } else {
            vec![(Expr::Slot(0), 3)]
        };
        let mut columns = vec![Column {
            name: "n".into(),
            slot: 4,
        }];
        if kind != 3 {
            columns.insert(
                0,
                Column {
                    name: "a".into(),
                    slot: 3,
                },
            );
        }
        ops.push(Op::Aggregate {
            keys,
            aggregates: vec![Aggregate {
                func: AggFunc::Count,
                arg: Some(arg),
                distinct: true,
                slot: 4,
            }],
        });
        (
            Plan {
                slots: 8,
                ops,
                columns,
            },
            at,
        )
    }

    #[test]
    fn breadth_first_equals_the_walk_for_bound_relationships_ends_filters_and_projections() {
        let mut compared = 0;
        for seed in 0..6u64 {
            let graph = Gen::new(seed + 40, 6, 3 + seed as u32 % 5);
            for kind in 0..5 {
                for direction in [Direction::Out, Direction::In, Direction::Both] {
                    for min in 0..=1 {
                        for max in [Some(1), Some(2), Some(4), None] {
                            let (fast, at) = variant(kind, min, max, direction, false);
                            assert!(reach_only(&fast, at), "kind {kind} is eligible");
                            let (slow, at) = variant(kind, min, max, direction, true);
                            assert!(!reach_only(&slow, at));
                            let go = |p: &Plan| {
                                execute(p, &graph, &BTreeMap::new(), Limits::default())
                                    .unwrap()
                                    .rows
                            };
                            assert_eq!(
                                go(&fast),
                                go(&slow),
                                "seed {seed} kind {kind} {direction:?} *{min}..{max:?}"
                            );
                            compared += 1;
                        }
                    }
                }
            }
        }
        assert_eq!(compared, 6 * 5 * 3 * 2 * 4);
    }

    #[test]
    fn a_tree_component_has_no_closed_walk_and_costs_no_search_per_edge() {
        // A star of 40 leaves around node 0, undirected, *1..: the start is no end node of itself. The answer is the
        // same as the walk's, and the work is the one pass over the tree (about 2 * 40 edge looks plus the leaves).
        let star = Gen {
            nodes: 41,
            edges: (1..41).map(|b| (0, b)).collect(),
        };
        let fast = distinct_count(&[], 1, None, Direction::Both, false);
        let slow = distinct_count(&[], 1, None, Direction::Both, true);
        let go = |p: &Plan, limits| execute(p, &star, &BTreeMap::new(), limits);
        let rows = go(&fast, Limits::default()).unwrap().rows;
        assert_eq!(rows, go(&slow, Limits::default()).unwrap().rows);
        assert_eq!(rows[0], vec![Value::Node(NodeId(0)), Value::Int(40)]);
        // A leaf reaches the hub and the other leaves, not itself: 40 ends from the hub, 40 from a leaf.
        assert_eq!(rows[1][1], Value::Int(40));
        // Within a budget that the per-edge searches (40 searches of 80 looks each, per start) would exceed.
        let tight = Limits {
            max_steps: 41 + 41 * (2 * 40 + 41 + 41) + 41 * 4,
            ..Limits::default()
        };
        assert!(go(&fast, tight).is_ok());
    }

    /// `MATCH (a)-[r*min..max]->(b) RETURN DISTINCT ... ORDER BY ...` as the front end lowers it: the distinct projection,
    /// the sort, then `Skip`, `Limit` and the final `Distinct`. Kinds: 0 `b` ordered by `b`; 1 `a, b` ordered by `b DESC,
    /// a`; 2 as 0 with `LIMIT 3`; 3 as 1 with `SKIP 1 LIMIT 2`; 4 (not eligible) `a, b` ordered by `b` only; 5 (not
    /// eligible) a `LIMIT` between the projection and the sort; 6 `b.n` ordered by itself (eligible since #414, with the retry on the walk when `1` and `1.0` meet).
    fn distinct_sorted(
        kind: u32,
        min: u32,
        max: Option<u32>,
        direction: Direction,
        observed: bool,
    ) -> (Plan, usize) {
        let mut x = expand(0, 1, 2, direction, &[]);
        x.hops = Some((min, max));
        let mut ops = vec![scan(0), Op::Expand(x)];
        if observed {
            ops.push(Op::Filter(Expr::IsNull(Box::new(Expr::Slot(1)), true)));
        }
        let key = |slot, descending| SortKey {
            expr: Expr::Slot(slot),
            descending,
        };
        let items = match kind {
            1 | 3 | 4 => vec![(Expr::Slot(0), 5), (Expr::Slot(2), 6)],
            6 => vec![(Expr::Property(Box::new(Expr::Slot(2)), "n".into()), 6)],
            _ => vec![(Expr::Slot(2), 6)],
        };
        let columns: Vec<Column> = items
            .iter()
            .map(|(_, slot)| Column {
                name: format!("c{slot}"),
                slot: *slot,
            })
            .collect();
        ops.push(Op::Project {
            items,
            distinct: true,
        });
        if kind == 5 {
            ops.push(Op::Limit(lit(Value::Int(3))));
        }
        ops.push(Op::Sort(match kind {
            1 | 3 => vec![key(6, true), key(5, false)],
            _ => vec![key(6, false)],
        }));
        match kind {
            2 => ops.push(Op::Limit(lit(Value::Int(3)))),
            3 => {
                ops.push(Op::Skip(lit(Value::Int(1))));
                ops.push(Op::Limit(lit(Value::Int(2))));
            }
            _ => {}
        }
        ops.push(Op::Distinct(columns.iter().map(|c| c.slot).collect()));
        (
            Plan {
                slots: 8,
                ops,
                columns,
            },
            1,
        )
    }

    #[test]
    fn distinct_with_a_total_order_takes_the_breadth_first_path_and_equals_the_walk() {
        let mut compared = 0;
        for seed in 0..6u64 {
            let graph = Gen::new(seed + 80, 6, 3 + seed as u32 % 5);
            for kind in 0..7 {
                for direction in [Direction::Out, Direction::In, Direction::Both] {
                    for min in 0..=1 {
                        for max in [Some(1), Some(2), Some(4), None] {
                            let (plan, at) = distinct_sorted(kind, min, max, direction, false);
                            assert_eq!(reach_only(&plan, at), kind < 4 || kind == 6, "kind {kind}");
                            let (slow, at) = distinct_sorted(kind, min, max, direction, true);
                            assert!(!reach_only(&slow, at));
                            let go = |p: &Plan| {
                                execute(p, &graph, &BTreeMap::new(), Limits::default())
                                    .unwrap()
                                    .rows
                            };
                            assert_eq!(
                                go(&plan),
                                go(&slow),
                                "seed {seed} kind {kind} {direction:?} *{min}..{max:?}"
                            );
                            compared += 1;
                        }
                    }
                }
            }
        }
        assert_eq!(compared, 6 * 7 * 3 * 2 * 4);
    }

    /// `MATCH (a)-[r*min..max]->(b)` followed by a projection of the id of `b` as the front end lowers it. Kinds
    /// (eligible): 0 `RETURN DISTINCT id(b) ORDER BY id(b)`; 1 `RETURN DISTINCT b.id ORDER BY b.id DESC`; 2 `RETURN DISTINCT
    /// a, id(b) ORDER BY id(b), a`; 3 `WITH DISTINCT id(b) AS i ORDER BY i RETURN collect(i)`; 4 `WITH id(b) AS i ORDER BY i
    /// RETURN collect(DISTINCT i)`; 5 the same with `count(DISTINCT i)`; 6 `RETURN count(DISTINCT id(b))`; 7 `WITH id(b)
    /// AS i ORDER BY i DESC, a RETURN collect(DISTINCT i)`; 8 `RETURN DISTINCT id(b)` (eligible since #405: breadth-first order). Not eligible, because the order or the multiplicity shows:
    /// 9 `RETURN collect(DISTINCT id(b))`, 10 the sort of kind 4 by `a`
    /// only, 11 `collect(i)` (not distinct) after the sort of kind 4, 12 kind 4 grouped by `a`.
    fn id_query(
        kind: u32,
        min: u32,
        max: Option<u32>,
        direction: Direction,
        observed: bool,
    ) -> (Plan, usize) {
        let mut x = expand(0, 1, 2, direction, &[]);
        x.hops = Some((min, max));
        let mut ops = vec![scan(0), Op::Expand(x)];
        if observed {
            ops.push(Op::Filter(Expr::IsNull(Box::new(Expr::Slot(1)), true)));
        }
        let id = Expr::Call(Function::Id, vec![Expr::Slot(2)]);
        let prop = Expr::Property(Box::new(Expr::Slot(2)), "id".into());
        let key = |slot, descending| SortKey {
            expr: Expr::Slot(slot),
            descending,
        };
        let aggregate = |func, distinct, arg: Expr, keys: Vec<(Expr, usize)>| Op::Aggregate {
            keys,
            aggregates: vec![Aggregate {
                func,
                arg: Some(arg),
                distinct,
                slot: 7,
            }],
        };
        let mut columns = vec![Column {
            name: "c".into(),
            slot: 6,
        }];
        match kind {
            0..=2 | 8 => {
                let items = match kind {
                    1 => vec![(prop, 6)],
                    2 => vec![(Expr::Slot(0), 5), (id, 6)],
                    _ => vec![(id, 6)],
                };
                columns = items
                    .iter()
                    .map(|(_, slot)| Column {
                        name: format!("c{slot}"),
                        slot: *slot,
                    })
                    .collect();
                ops.push(Op::Project {
                    items,
                    distinct: true,
                });
                if kind != 8 {
                    ops.push(Op::Sort(match kind {
                        1 => vec![key(6, true)],
                        2 => vec![key(6, false), key(5, false)],
                        _ => vec![key(6, false)],
                    }));
                }
                ops.push(Op::Distinct(columns.iter().map(|c| c.slot).collect()));
            }
            3 => {
                ops.push(Op::Project {
                    items: vec![(id, 6)],
                    distinct: true,
                });
                ops.push(Op::Sort(vec![key(6, false)]));
                ops.push(aggregate(AggFunc::Collect, false, Expr::Slot(6), vec![]));
                columns = vec![Column {
                    name: "ids".into(),
                    slot: 7,
                }];
            }
            6 | 9 => {
                let func = if kind == 6 {
                    AggFunc::Count
                } else {
                    AggFunc::Collect
                };
                ops.push(aggregate(func, true, id, vec![]));
                columns = vec![Column {
                    name: "ids".into(),
                    slot: 7,
                }];
            }
            _ => {
                ops.push(Op::Project {
                    items: vec![(id, 6)],
                    distinct: false,
                });
                ops.push(Op::Sort(match kind {
                    7 => vec![key(6, true), key(0, false)],
                    10 => vec![key(0, false)],
                    _ => vec![key(6, false)],
                }));
                let func = if kind == 5 {
                    AggFunc::Count
                } else {
                    AggFunc::Collect
                };
                let groups = if kind == 12 {
                    columns.insert(
                        0,
                        Column {
                            name: "a".into(),
                            slot: 5,
                        },
                    );
                    vec![(Expr::Slot(0), 5)]
                } else {
                    vec![]
                };
                ops.push(aggregate(func, kind != 11, Expr::Slot(6), groups));
                columns.retain(|c| c.slot != 6);
                columns.push(Column {
                    name: "ids".into(),
                    slot: 7,
                });
            }
        }
        (
            Plan {
                slots: 8,
                ops,
                columns,
            },
            1,
        )
    }

    #[test]
    fn projections_of_the_end_nodes_id_take_the_breadth_first_path_and_equal_the_walk() {
        let eligible = |kind| matches!(kind, 0..=9);
        let mut compared = 0;
        for seed in 0..10u64 {
            // Six or seven nodes with five ids (so two nodes share one), loops, parallel edges, cycles.
            let graph = Gen::new(seed + 120, 6 + seed as u32 % 2, 3 + seed as u32 % 8);
            for kind in 0..13 {
                for direction in [Direction::Out, Direction::In, Direction::Both] {
                    for min in 0..=1 {
                        for max in [Some(1), Some(2), Some(4), None] {
                            let (plan, at) = id_query(kind, min, max, direction, false);
                            assert_eq!(reach_only(&plan, at), eligible(kind), "kind {kind}");
                            let (slow, at) = id_query(kind, min, max, direction, true);
                            assert!(!reach_only(&slow, at));
                            let go = |p: &Plan| {
                                execute(p, &graph, &BTreeMap::new(), Limits::default()).unwrap()
                            };
                            let (fast_rows, slow_rows) = (go(&plan), go(&slow));
                            if kind == 8 || kind == 9 {
                                // No order is asked for (#405, #411): the breadth-first plan finds the same rows (the same
                                // ids in a list) in its own order.
                                let sorted = |r: &ResultSet| {
                                    let mut v: Vec<String> = r
                                        .rows
                                        .iter()
                                        .map(|row| {
                                            let mut row = row.clone();
                                            for cell in &mut row {
                                                if let Value::List(items) = cell {
                                                    items.sort_by(total_order);
                                                }
                                            }
                                            format!("{row:?}")
                                        })
                                        .collect();
                                    v.sort();
                                    v
                                };
                                assert_eq!(sorted(&fast_rows), sorted(&slow_rows));
                                compared += 1;
                                continue;
                            }
                            assert_eq!(
                                fast_rows, slow_rows,
                                "seed {seed} kind {kind} {direction:?} *{min}..{max:?}"
                            );
                            compared += 1;
                        }
                    }
                }
            }
        }
        assert_eq!(compared, 10 * 13 * 3 * 2 * 4);
    }

    #[test]
    fn the_ids_of_the_end_nodes_of_a_dense_graph_are_linear_and_sorted() {
        // Eight nodes, every ordered pair joined: *1..12 has billions of paths; the ids are i0..i4, each once.
        let graph = Gen::complete(8);
        let (plan, _) = id_query(0, 1, Some(12), Direction::Out, false);
        let rows = execute(&plan, &graph, &BTreeMap::new(), Limits::default())
            .unwrap()
            .rows;
        let want: Vec<Vec<Value>> = (0..5)
            .map(|i| vec![Value::String(format!("i{i}"))])
            .collect();
        assert_eq!(rows, want);
        let (slow, _) = id_query(0, 1, Some(12), Direction::Out, true);
        let e = execute(&slow, &graph, &BTreeMap::new(), walk_budget()).unwrap_err();
        assert_eq!(e.class, crate::ErrorClass::Limit);
    }

    #[test]
    fn at_the_step_limit_a_partial_answer_is_what_was_found_and_deterministic() {
        let graph = Gen::new(7, 40, 120);
        let (plan, _) = id_query(4, 1, Some(6), Direction::Both, false);
        let params = BTreeMap::new();
        let full = execute(&plan, &graph, &params, Limits::default()).unwrap();
        // Within the budget: the same rows as `execute`, not truncated.
        let (same, truncated) = execute_partial(&plan, &graph, &params, Limits::default()).unwrap();
        assert_eq!((&same, truncated), (&full, false));
        // Over it: `execute` fails as before, `execute_partial` answers with what the first starts reached.
        let tight = Limits {
            max_steps: 400,
            ..Limits::default()
        };
        let e = execute(&plan, &graph, &params, tight).unwrap_err();
        assert_eq!(e.class, crate::ErrorClass::Limit);
        assert!(e.message.starts_with("stopped after 401 steps"));
        let (part, truncated) = execute_partial(&plan, &graph, &params, tight).unwrap();
        assert!(truncated);
        assert_eq!(
            execute_partial(&plan, &graph, &params, tight).unwrap(),
            (part.clone(), true)
        );
        // Found ids are real ids of the full answer, in its order.
        let (Value::List(some), Value::List(all)) = (&part.rows[0][0], &full.rows[0][0]) else {
            panic!("lists expected");
        };
        assert!(!some.is_empty() && some.len() <= all.len());
        assert!(some.iter().all(|i| all.contains(i)));
        assert!(some
            .windows(2)
            .all(|w| format!("{:?}", w[0]) <= format!("{:?}", w[1])));
        // A larger budget finds at least as much.
        let more = Limits {
            max_steps: 800,
            ..Limits::default()
        };
        let (bigger, _) = execute_partial(&plan, &graph, &params, more).unwrap();
        let Value::List(bigger) = &bigger.rows[0][0] else {
            panic!("list expected");
        };
        assert!(bigger.len() >= some.len());
        // The path-by-path walk answers partially as well, with the rows of its first paths (here counted); each operation
        // after the step shares the allowance of the cut.
        let dense = Gen::complete(8);
        let (walk, _) = id_query(6, 1, Some(12), Direction::Out, true);
        let budget = Limits {
            max_steps: 2_000,
            ..Limits::default()
        };
        assert!(execute(&walk, &dense, &params, budget).is_err());
        let (counted, truncated) = execute_partial(&walk, &dense, &params, budget).unwrap();
        assert!(truncated);
        assert!(matches!(counted.rows[0][0], Value::Int(n) if n > 0));
        // The rows limit: the step answers with its first rows (the walk's order), marked.
        let rows_only = Limits {
            max_rows: 10,
            ..Limits::default()
        };
        let (many, _) = id_query(8, 1, Some(3), Direction::Out, false);
        assert!(execute(&many, &dense, &params, rows_only).is_err());
        let (some, truncated) = execute_partial(&many, &dense, &params, rows_only).unwrap();
        assert!(truncated && !some.rows.is_empty() && some.rows.len() <= 10);
    }

    #[test]
    fn a_larger_budget_never_answers_less_also_when_it_runs_out_after_the_expansion() {
        // #406: the sort, the `DISTINCT` and the aggregation after the step run out of budget as well, and answer
        // partly, so that the answer grows with the budget (`observed`: the walk; else the breadth-first plan).
        let graph = Gen::new(11, 12, 30);
        let params = BTreeMap::new();
        let size = |r: &ResultSet| match r.rows.as_slice() {
            [row] => match &row[row.len() - 1] {
                Value::List(items) => items.len() as i64,
                Value::Int(n) => *n,
                _ => 1,
            },
            rows => rows.len() as i64,
        };
        let mut cut_after = 0;
        for kind in [0, 1, 2, 3, 4, 5, 6, 8] {
            for observed in [false, true] {
                let (plan, _) = id_query(kind, 1, Some(4), Direction::Both, observed);
                let mut last: Option<i64> = None;
                for max_steps in (20..6_000u64).step_by(61) {
                    let limits = Limits {
                        max_steps,
                        ..Limits::default()
                    };
                    match execute_partial_report(&plan, &graph, &params, limits) {
                        Ok((rows, truncated, exceeded)) => {
                            if let Ok(full) = execute(&plan, &graph, &params, limits) {
                                assert_eq!((&full, false, false), (&rows, truncated, exceeded));
                            } else {
                                // Cut, or whole but over the budget: never both, and never neither.
                                assert!(truncated != exceeded, "kind {kind} at {max_steps}");
                                cut_after += 1;
                            }
                            let n = size(&rows);
                            if let Some(before) = last {
                                assert!(
                                    n >= before,
                                    "kind {kind} observed {observed}: {n} rows at {max_steps} steps after {before}"
                                );
                            }
                            last = Some(n);
                        }
                        // Only before the first expansion has produced anything; never after an answer.
                        Err(e) => {
                            assert_eq!(e.class, crate::ErrorClass::Limit);
                            assert!(
                                last.is_none(),
                                "kind {kind} observed {observed}: error at {max_steps} steps after an answer"
                            );
                        }
                    }
                }
                assert!(last.is_some(), "kind {kind} observed {observed}");
            }
        }
        assert!(cut_after > 0);
    }

    /// `MATCH (a) WHERE EXISTS { (a)-[*min..max]->(b:L {n: 1}) } RETURN a`; with `constant` false the property condition is
    /// `coalesce(1)`, which is the same value but not a constant of the plan, so every start node has its own search.
    fn exists_reach_plan(
        min: u32,
        max: Option<u32>,
        direction: Direction,
        types: &[&str],
        constant: bool,
        value: i64,
    ) -> Plan {
        use crate::plan::Exists;
        let mut x = expand(0, 1, 2, direction, types);
        x.hops = Some((min, max));
        x.to_label = Some("L".into());
        let one = if constant {
            lit(Value::Int(value))
        } else {
            Expr::Call(Function::Coalesce, vec![lit(Value::Int(value))])
        };
        x.to_props = vec![("n".into(), one)];
        let sub = Plan {
            slots: 3,
            ops: vec![Op::Expand(x)],
            columns: vec![],
        };
        Plan {
            slots: 2,
            ops: vec![
                scan(0),
                Op::Filter(Expr::Exists(Box::new(Exists {
                    plan: sub,
                    imports: vec![(0, 0)],
                }))),
            ],
            columns: vec![Column {
                name: "a".into(),
                slot: 0,
            }],
        }
    }

    #[test]
    fn exists_with_a_variable_length_step_is_answered_by_one_search_from_the_targets_and_equals_the_per_start_search(
    ) {
        let exists_of = |p: &Plan| match &p.ops[1] {
            Op::Filter(Expr::Exists(e)) => (**e).clone(),
            _ => unreachable!(),
        };
        let mut compared = 0;
        for seed in 0..10u64 {
            // Larger than the cost of one search after a few start nodes, so the switch happens inside the query.
            let graph = Gen::new(seed + 300, 12 + seed as u32 % 5, 6 + seed as u32 * 2 % 17);
            for direction in [Direction::Out, Direction::In, Direction::Both] {
                for types in [&[][..], &["R"][..]] {
                    for min in 0..=2 {
                        for max in [Some(1), Some(2), Some(4), None] {
                            let fast = exists_reach_plan(min, max, direction, types, true, 1);
                            let slow = exists_reach_plan(min, max, direction, types, false, 1);
                            assert_eq!(exists_multi_decision(&exists_of(&fast)).is_ok(), min <= 1);
                            assert!(exists_multi_decision(&exists_of(&slow)).is_err());
                            let go = |p: &Plan| {
                                execute(p, &graph, &BTreeMap::new(), Limits::default())
                                    .unwrap()
                                    .rows
                            };
                            assert_eq!(
                                go(&fast),
                                go(&slow),
                                "seed {seed} {direction:?} {types:?} *{min}..{max:?}"
                            );
                            compared += 1;
                        }
                    }
                }
            }
        }
        assert_eq!(compared, 10 * 3 * 2 * 3 * 4);
    }

    #[test]
    fn exists_with_many_start_nodes_costs_one_search_where_one_search_per_start_node_does_not() {
        // 400 nodes and no target: every start node searches the part of the graph it reaches (a large one) for nothing.
        let graph = Gen::new(7, 400, 1200);
        let fast = exists_reach_plan(1, Some(6), Direction::Out, &[], true, 7);
        let slow = exists_reach_plan(1, Some(6), Direction::Out, &[], false, 7);
        let (a, fast_steps) =
            execute_counted(&fast, &graph, &BTreeMap::new(), Limits::default(), false);
        let (b, slow_steps) =
            execute_counted(&slow, &graph, &BTreeMap::new(), Limits::default(), false);
        assert_eq!(a.unwrap().0.rows, b.unwrap().0.rows);
        assert!(
            fast_steps * 3 < slow_steps,
            "one search: {fast_steps}, per start: {slow_steps}"
        );
    }

    #[test]
    fn a_budget_that_runs_out_inside_an_exists_cuts_the_step_that_evaluates_it() {
        use crate::plan::Exists;
        let graph = Gen::complete(8);
        // `MATCH (a)-[r*1..3 {w: EXISTS { (a)-->() }}]->(b) RETURN count(*)`, the test evaluated by the step's own filter.
        let sub = Plan {
            slots: 3,
            ops: vec![Op::Expand(expand(0, 1, 2, Direction::Out, &[]))],
            columns: vec![],
        };
        let mut x = expand(0, 1, 2, Direction::Out, &[]);
        x.hops = Some((1, Some(3)));
        x.props = vec![(
            "w".into(),
            Expr::Exists(Box::new(Exists {
                plan: sub,
                imports: vec![(0, 0)],
            })),
        )];
        let plan = Plan {
            slots: 5,
            ops: vec![
                scan(0),
                Op::Expand(x),
                Op::Aggregate {
                    keys: vec![],
                    aggregates: vec![Aggregate {
                        func: AggFunc::Count,
                        arg: None,
                        distinct: false,
                        slot: 3,
                    }],
                },
            ],
            columns: vec![Column {
                name: "n".into(),
                slot: 3,
            }],
        };
        let params = BTreeMap::new();
        // #424: the budget that runs out inside the test is a cut of the step that evaluates it, as one in the step itself:
        // never the error, and a larger budget never gives fewer rows (the count of a cut answer only grows).
        let mut cut = 0;
        let mut last = 0i64;
        for max_steps in 9..300 {
            let limits = Limits {
                max_steps,
                ..Limits::default()
            };
            let (rows, truncated) = execute_partial(&plan, &graph, &params, limits).unwrap();
            let n = match &rows.rows[0][0] {
                Value::Int(n) => *n,
                other => panic!("count {other:?}"),
            };
            assert!(n >= last, "budget {max_steps}: {n} after {last}");
            last = n;
            cut += usize::from(truncated);
        }
        assert!(cut > 0, "no budget cut the answer");
    }
}
