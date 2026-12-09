//! Property tests of the query layer (#385, step 3 of #411), on the harness of `arqlet-testkit`: seeded generators of small
//! graphs (self-loops, parallel edges, cycles, repeated ids, integers and floats that compare equal) and of queries of the
//! supported shapes, and four named properties over them:
//!
//! - `query_fast_plan_equals_path_walk`: a query answers the same on its own plan (breadth first where it can) and on the
//!   path walk (forced by a `WHERE` that reads the list of edges): the same rows in the same order when the `ORDER BY` fixes
//!   the order, else the same multiset.
//! - `query_larger_budget_never_gives_fewer_rows`: with the partial answer, a larger `maxSteps` never answers fewer rows
//!   (nor a smaller count), never fails where a smaller one answered, an answer that was complete stays the same, and
//!   `truncated` and `exceededBudget` are never both set.
//! - `query_fast_plan_work_is_linear`: a query whose plan goes breadth first counts at most `WORK_FACTOR` times (the nodes, start nodes
//!   times the nodes and edges of the graph, and the rows it answers) steps. The path walk does not stay within it
//!   (`the_work_bound_catches_the_path_walk`).
//! - `query_limit_without_order_by_is_a_prefix`: the rows of a query with `LIMIT k` and no `ORDER BY` are the first `k` rows
//!   of the same query without the `LIMIT`, on either plan.
//!
//! The counterexamples found are kept as fixed tests at the end. Cases are fixed by seed; see `arqlet_testkit` for
//! `ARQLET_PROPTEST_CASES`. Not compared with the Python oracle here (its fixtures are fixed files, `examples/cypher/`).

use arqlet_query::{
    execute_counted, explain, Direction, EdgeId, EdgeRef, ErrorClass, GraphStore, Limits, NodeId,
    Plan, Value,
};
use arqlet_query_cypher::lower;
use arqlet_testkit::{check, replay, Config, Outcome, Source};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// The factor of the work property: steps <= WORK_FACTOR * (nodes + starts * (nodes + edges) + rows + 1). Measured on the
/// generated cases (see `work_ratio_stays_far_below_the_factor`), the most a fast plan used was about a quarter of it.
const WORK_FACTOR: u64 = 12;

#[derive(Clone, Debug)]
struct Graph {
    labels: Vec<&'static str>,
    ids: Vec<u8>,
    w: Vec<i64>,
    x: Vec<Value>,
    edges: Vec<(&'static str, u32, u32)>,
}

impl GraphStore for Graph {
    fn node_count(&self) -> usize {
        self.labels.len()
    }
    fn node_label(&self, n: NodeId) -> &str {
        self.labels[n.0 as usize]
    }
    fn node_property(&self, n: NodeId, key: &str) -> Value {
        let i = n.0 as usize;
        match key {
            "id" => Value::String(format!("n{}", self.ids[i])),
            "w" => Value::Int(self.w[i]),
            "x" => self.x[i].clone(),
            _ => Value::Null,
        }
    }
    fn edge_count(&self) -> usize {
        self.edges.len()
    }
    fn edge_type(&self, e: EdgeId) -> &str {
        self.edges[e.0 as usize].0
    }
    fn edge_property(&self, e: EdgeId, key: &str) -> Value {
        match key {
            "id" => Value::String(format!("e{}", e.0)),
            "w" => Value::Int(i64::from(e.0 % 3)),
            _ => Value::Null,
        }
    }
    fn edges_of(&self, node: NodeId, direction: Direction) -> Vec<EdgeRef> {
        let mut out = Vec::new();
        for (i, (_, s, t)) in self.edges.iter().enumerate() {
            let edge = EdgeId(i as u32);
            let (from, to) = (*s == node.0, *t == node.0);
            match direction {
                Direction::Out if from => out.push(EdgeRef {
                    edge,
                    other: NodeId(*t),
                }),
                Direction::In if to => out.push(EdgeRef {
                    edge,
                    other: NodeId(*s),
                }),
                Direction::Both if from || to => out.push(EdgeRef {
                    edge,
                    other: NodeId(if from { *t } else { *s }),
                }),
                _ => {}
            }
        }
        out
    }
}

/// A graph of `1..=max_nodes` nodes and `0..=max_edges` edges. Ids repeat (three values), `x` mixes integers and floats that
/// compare equal.
fn graph(src: &mut Source, max_nodes: usize, max_edges: usize) -> Graph {
    let n = 1 + src.index(max_nodes);
    let m = src.index(max_edges + 1);
    Graph {
        labels: (0..n).map(|_| *src.pick(&["A", "A", "B"])).collect(),
        ids: (0..n).map(|_| src.below(3) as u8).collect(),
        w: (0..n).map(|_| src.below(3) as i64).collect(),
        x: (0..n)
            .map(|_| {
                let v = src.below(3) as i64;
                if src.chance(1, 4) {
                    Value::Float(v as f64)
                } else {
                    Value::Int(v)
                }
            })
            .collect(),
        edges: (0..m)
            .map(|_| {
                (
                    *src.pick(&["K", "L", "K"]),
                    src.below(n as u64) as u32,
                    src.below(n as u64) as u32,
                )
            })
            .collect(),
    }
}

/// Equal values of different kinds (`1` and `1.0`) in one group make a breadth-first run start again on the walk (#414, on
/// purpose, see `reach_decision_with`); the work bound is for the runs that do not, so it uses integers only.
fn ints_only(mut g: Graph) -> Graph {
    for v in &mut g.x {
        if let Value::Float(f) = v {
            *v = Value::Int(*f as i64);
        }
    }
    g
}

/// A generated query: the pattern, and a tail with its properties.
#[derive(Clone, Debug)]
struct Shape {
    start_label: &'static str,
    end_label: &'static str,
    dir: usize,
    types: &'static str,
    min: u32,
    max: Option<u32>,
    /// A condition on the end node (`""` for none).
    filter: &'static str,
    tail: Tail,
}

/// The shapes of the tail. `{R}` is nothing here: each variant builds its own text.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Tail {
    /// `RETURN DISTINCT <expr> AS v [ORDER BY v] [LIMIT k]`
    Distinct(&'static str, bool, Option<u32>),
    /// `RETURN DISTINCT a.id AS s, <expr> AS v`
    DistinctPair(&'static str),
    /// `RETURN count(DISTINCT <expr>) AS n`
    Count(&'static str),
    /// `RETURN a.id AS s, count(DISTINCT <expr>) AS n ORDER BY s, n`
    CountBy(&'static str),
    /// `UNWIND r AS e RETURN DISTINCT <e.id> [ORDER BY] [LIMIT]` (the end node unconstrained)
    EdgeIds(bool, Option<u32>),
    /// `UNWIND r AS e RETURN count(DISTINCT e) AS n`
    EdgeCount,
    /// `RETURN id(b) AS v [LIMIT k]`: a row per path, no DISTINCT (only for the first-k property)
    PerPath(Option<u32>),
}

const END_EXPRS: &[&str] = &["id(b)", "b.id", "b.w", "b.x", "b"];

fn shape(src: &mut Source, edges: usize) -> Shape {
    let tail = match src.below(8) {
        0 | 1 => Tail::Distinct(
            src.pick(END_EXPRS),
            src.chance(1, 2),
            src.chance(1, 3).then(|| 1 + src.below(4) as u32),
        ),
        2 => Tail::DistinctPair(src.pick(END_EXPRS)),
        3 => Tail::Count(src.pick(END_EXPRS)),
        4 => Tail::CountBy(src.pick(&["b", "id(b)", "b.w"])),
        5 => Tail::EdgeIds(
            src.chance(1, 2),
            src.chance(1, 3).then(|| 1 + src.below(4) as u32),
        ),
        6 => Tail::EdgeCount,
        _ => Tail::PerPath(src.chance(1, 2).then(|| 1 + src.below(4) as u32)),
    };
    let min = src.below(3) as u32;
    let edge_tail = matches!(tail, Tail::EdgeIds(..) | Tail::EdgeCount);
    Shape {
        start_label: *src.pick(&["", "", ":A"]),
        end_label: if edge_tail {
            ""
        } else {
            *src.pick(&["", "", ":B"])
        },
        dir: src.index(3),
        types: *src.pick(&["", ":K", ":K|L"]),
        min,
        max: if edges <= 5 && src.chance(1, 4) {
            None
        } else {
            Some(min + src.below(4) as u32)
        },
        filter: if edge_tail {
            ""
        } else {
            *src.pick(&[
                "",
                "",
                "b.w >= 1",
                "b.id <> 'n0'",
                "EXISTS { MATCH (b)-[:K]->() }",
                "NOT EXISTS { MATCH (b)<--() }",
            ])
        },
        tail,
    }
}

impl Shape {
    fn order_is_total(&self) -> bool {
        matches!(
            self.tail,
            Tail::Distinct(_, true, _)
                | Tail::CountBy(_)
                | Tail::EdgeIds(true, _)
                | Tail::EdgeCount
                | Tail::Count(_)
        )
    }
    fn aggregates(&self) -> bool {
        matches!(
            self.tail,
            Tail::Count(_) | Tail::CountBy(_) | Tail::EdgeCount
        )
    }
    /// The same shape without its `LIMIT`.
    fn unlimited(&self) -> Shape {
        let tail = match self.tail {
            Tail::Distinct(e, o, _) => Tail::Distinct(e, o, None),
            Tail::EdgeIds(o, _) => Tail::EdgeIds(o, None),
            Tail::PerPath(_) => Tail::PerPath(None),
            t => t,
        };
        Shape {
            tail,
            ..self.clone()
        }
    }
    fn limit(&self) -> Option<u32> {
        match self.tail {
            Tail::Distinct(_, _, l) | Tail::EdgeIds(_, l) | Tail::PerPath(l) => l,
            _ => None,
        }
    }
    fn has_order_by(&self) -> bool {
        matches!(
            self.tail,
            Tail::Distinct(_, true, _) | Tail::EdgeIds(true, _) | Tail::CountBy(_)
        )
    }

    /// The query text; `walk` adds a condition that reads the list of edges, which keeps the path-by-path walk.
    fn text(&self, walk: bool) -> String {
        let (l, r) = [("-", "->"), ("<-", "-"), ("-", "-")][self.dir];
        let hops = match self.max {
            Some(m) => format!("*{}..{m}", self.min),
            None => format!("*{}..", self.min),
        };
        let mut conds: Vec<&str> = Vec::new();
        if !self.filter.is_empty() {
            conds.push(self.filter);
        }
        if walk {
            conds.push("size(r) >= 0");
        }
        let wh = if conds.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", conds.join(" AND "))
        };
        let head = format!(
            "MATCH (a{}){l}[r{}{hops}]{r}(b{}){wh}",
            self.start_label, self.types, self.end_label
        );
        let limit = |l: Option<u32>| l.map(|k| format!(" LIMIT {k}")).unwrap_or_default();
        let tail = match self.tail {
            Tail::Distinct(e, ordered, l) => format!(
                "RETURN DISTINCT {e} AS v{}{}",
                if ordered { " ORDER BY v" } else { "" },
                limit(l)
            ),
            Tail::DistinctPair(e) => format!("RETURN DISTINCT a.id AS s, {e} AS v"),
            Tail::Count(e) => format!("RETURN count(DISTINCT {e}) AS n"),
            Tail::CountBy(e) => format!("RETURN a.id AS s, count(DISTINCT {e}) AS n ORDER BY s, n"),
            Tail::EdgeIds(ordered, l) => format!(
                "UNWIND r AS e RETURN DISTINCT e.id AS v{}{}",
                if ordered { " ORDER BY v" } else { "" },
                limit(l)
            ),
            Tail::EdgeCount => "UNWIND r AS e RETURN count(DISTINCT e) AS n".to_string(),
            Tail::PerPath(l) => format!("RETURN id(b) AS v{}", limit(l)),
        };
        format!("{head} {tail}")
    }
}

type Rows = Vec<Vec<Value>>;

fn run(plan: &Plan, g: &Graph, limits: Limits) -> (Result<(Rows, bool, bool), ErrorClass>, u64) {
    let (r, steps) = execute_counted(plan, g, &BTreeMap::new(), limits, true);
    (
        r.map(|(set, t, e)| (set.rows, t, e)).map_err(|e| e.class),
        steps,
    )
}

fn sorted(rows: &Rows) -> Vec<String> {
    let mut out: Vec<String> = rows.iter().map(|r| format!("{r:?}")).collect();
    out.sort();
    out
}

fn lowered(text: &str) -> Result<Plan, String> {
    lower(text).map_err(|e| format!("{text}: does not lower: {}", e.message))
}

/// The walk of a generated query may be long; a case in which a plan runs out of this budget is skipped.
const WALK_STEPS: Limits = Limits {
    max_steps: 400_000,
    max_rows: 2_000_000,
    max_hops: 64,
    stop: None,
};

/// The smaller budget of the prefix property (four runs per case): a case that runs out of it is skipped and counted.
const FIRST_K_STEPS: Limits = Limits {
    max_steps: 60_000,
    max_rows: 2_000_000,
    max_hops: 64,
    stop: None,
};

static EQ_CASES: AtomicU32 = AtomicU32::new(0);
static EQ_COMPARED: AtomicU32 = AtomicU32::new(0);
static EQ_FAST: AtomicU32 = AtomicU32::new(0);
static PREFIX_CASES: AtomicU32 = AtomicU32::new(0);
static PREFIX_COMPARED: AtomicU32 = AtomicU32::new(0);

fn equal_results(src: &mut Source) -> Outcome {
    let g = graph(src, 7, 12);
    let mut s = shape(src, g.edges.len());
    // Without a total order a LIMIT picks rows that differ by plan: that comparison is the prefix property's business.
    if s.limit().is_some() && !s.has_order_by() {
        s = s.unlimited();
    }
    let (fast_q, walk_q) = (s.text(false), s.text(true));
    let (fast, walk) = (lowered(&fast_q)?, lowered(&walk_q)?);
    EQ_CASES.fetch_add(1, Relaxed);
    if explain(&fast, &g, &BTreeMap::new()).contains("breadth-first reach") {
        EQ_FAST.fetch_add(1, Relaxed);
    }
    let (a, _) = run(&fast, &g, WALK_STEPS);
    let (b, _) = run(&walk, &g, WALK_STEPS);
    if a.as_ref().err() == Some(&ErrorClass::Limit) || b.as_ref().err() == Some(&ErrorClass::Limit)
    {
        return Ok(());
    }
    EQ_COMPARED.fetch_add(1, Relaxed);
    let (Ok((a, ..)), Ok((b, ..))) = (&a, &b) else {
        return Err(format!(
            "{fast_q} on {g:?}: a plan failed: {:?} / {:?}",
            a.as_ref().err(),
            b.as_ref().err()
        ));
    };
    let same = if s.order_is_total() {
        a == b
    } else {
        sorted(a) == sorted(b)
    };
    if same {
        Ok(())
    } else {
        Err(format!(
            "{fast_q}\n  on {g:?}\n  own plan: {a:?}\n  walk:     {b:?}"
        ))
    }
}

#[test]
fn query_fast_plan_equals_path_walk() {
    check(
        "query_fast_plan_equals_path_walk",
        Config::cases(1500),
        equal_results,
    );
    // Not vacuous: most cases are compared (the rest ran out of the walk's budget) and many take the breadth-first plan.
    let (cases, compared, fast) = (
        EQ_CASES.load(Relaxed),
        EQ_COMPARED.load(Relaxed),
        EQ_FAST.load(Relaxed),
    );
    assert!(
        compared * 10 >= cases * 8,
        "only {compared} of {cases} cases compared"
    );
    assert!(
        fast * 10 >= cases * 2,
        "only {fast} of {cases} cases took the breadth-first plan"
    );
}

fn budget(src: &mut Source) -> Outcome {
    let g = graph(src, 7, 12);
    let s = shape(src, g.edges.len());
    let q = s.text(false);
    let plan = lowered(&q)?;
    let mut b = [1 + src.below(40), 1 + src.below(300), 1 + src.below(3000)];
    b.sort();
    let mut last: Option<(u64, Option<Rows>, bool)> = None;
    for steps in b {
        let mut failed: Option<ErrorClass> = None;
        let limits = Limits {
            max_steps: steps,
            ..Limits::default()
        };
        let (r, _) = run(&plan, &g, limits);
        let answer = match r {
            Ok((rows, truncated, exceeded)) => {
                if truncated && exceeded {
                    return Err(format!("{q}\n  on {g:?}\n  maxSteps {steps}: truncated and exceededBudget both set"));
                }
                Some((rows, truncated))
            }
            Err(c) => {
                failed = Some(c);
                None
            }
        };
        if let Some((before_steps, before, before_truncated)) = &last {
            match (before, &answer) {
                // Known limit #424 (documented at `execute_partial`): a budget that runs out inside an `EXISTS` is an error, so a
                // larger budget can fail where a smaller one answered a cut. Excused only when the failure is a limit error and
                // the same query without the `EXISTS` filter runs within this budget (so the expansion fits and the budget ran
                // out in the subquery). Remove when #424 is fixed.
                (Some(_), None)
                    if s.filter.contains("EXISTS") && failed == Some(ErrorClass::Limit) && {
                        let plain = Shape {
                            filter: "",
                            ..s.clone()
                        };
                        lowered(&plain.text(false)).is_ok_and(|p| run(&p, &g, limits).0.is_ok())
                    } => {}
                (Some(_), None) => {
                    return Err(format!(
                        "{q}\n  on {g:?}\n  maxSteps {before_steps} answered, {steps} failed"
                    ));
                }
                (Some(small), Some((big, big_truncated))) => {
                    if !s.aggregates() && big.len() < small.len() {
                        return Err(format!(
                            "{q}\n  on {g:?}\n  maxSteps {before_steps}: {} rows, {steps}: {} rows",
                            small.len(),
                            big.len()
                        ));
                    }
                    if !before_truncated && (small != big || *big_truncated) {
                        return Err(format!(
                            "{q}\n  on {g:?}\n  complete at {before_steps} but {steps} answers {big:?} (truncated {big_truncated})"
                        ));
                    }
                    if matches!(s.tail, Tail::Count(_) | Tail::EdgeCount)
                        && (small.len() != 1 || big.len() != 1)
                    {
                        return Err(format!(
                            "{q}\n  on {g:?}\n  a count answers one row: {small:?} at {before_steps}, {big:?} at {steps}"
                        ));
                    }
                    if let (true, [Value::Int(x)], [Value::Int(y)]) = (
                        matches!(s.tail, Tail::Count(_) | Tail::EdgeCount),
                        small.first().map_or(&[][..], |r| r.as_slice()),
                        big.first().map_or(&[][..], |r| r.as_slice()),
                    ) {
                        if y < x {
                            return Err(format!(
                                "{q}\n  on {g:?}\n  count {x} at {before_steps}, {y} at {steps}"
                            ));
                        }
                    }
                }
                _ => {}
            }
        }
        last = Some((
            steps,
            answer.as_ref().map(|a| a.0.clone()),
            answer.as_ref().is_some_and(|a| a.1),
        ));
    }
    Ok(())
}

#[test]
fn query_larger_budget_never_gives_fewer_rows() {
    check(
        "query_larger_budget_never_gives_fewer_rows",
        Config::cases(1500),
        budget,
    );
}

/// A larger graph and a deeper search than the equality property, so that the path walk would be far over the bound.
fn work(src: &mut Source) -> Outcome {
    let g = ints_only(graph(src, 14, 40));
    let mut s = shape(src, g.edges.len());
    s.max = Some(s.max.unwrap_or(6).max(4));
    let q = s.text(false);
    let plan = lowered(&q)?;
    if !explain(&plan, &g, &BTreeMap::new()).contains("breadth-first reach") {
        return Ok(());
    }
    let starts = if s.start_label.is_empty() {
        g.labels.len()
    } else {
        g.labels.iter().filter(|l| **l == "A").count()
    } as u64;
    let (r, steps) = run(&plan, &g, Limits::default());
    let rows = match r {
        Ok((rows, ..)) => rows.len() as u64,
        Err(c) => return Err(format!("{q}\n  on {g:?}\n  failed: {c:?}")),
    };
    let bound = WORK_FACTOR
        * (g.labels.len() as u64
            + starts * (g.labels.len() as u64 + g.edges.len() as u64)
            + rows
            + 1);
    if steps <= bound {
        Ok(())
    } else {
        Err(format!("{q}\n  on {g:?}\n  {steps} steps for {starts} starts, {} nodes, {} edges, {rows} rows (bound {bound})", g.labels.len(), g.edges.len()))
    }
}

#[test]
fn query_fast_plan_work_is_linear() {
    check("query_fast_plan_work_is_linear", Config::cases(1500), work);
}

#[test]
fn the_work_bound_catches_the_path_walk() {
    // Ten nodes, every ordered pair joined, eight hops: the walk counts far more steps than the bound allows.
    let n = 10u32;
    let edges: Vec<_> = (0..n)
        .flat_map(|a| (0..n).filter(move |b| *b != a).map(move |b| ("K", a, b)))
        .collect();
    let g = Graph {
        labels: vec!["A"; n as usize],
        ids: (0..n as u8).collect(),
        w: vec![0; n as usize],
        x: vec![Value::Int(0); n as usize],
        edges,
    };
    let s = Shape {
        start_label: "",
        end_label: "",
        dir: 0,
        types: "",
        min: 1,
        max: Some(8),
        filter: "",
        tail: Tail::Count("id(b)"),
    };
    let bound =
        WORK_FACTOR * (u64::from(n) + u64::from(n) * (u64::from(n) + g.edges.len() as u64) + 1);
    let limits = Limits {
        max_steps: 3_000_000,
        ..Limits::default()
    };
    let fast = run(&lowered(&s.text(false)).unwrap(), &g, limits);
    assert!(
        fast.0.is_ok() && fast.1 <= bound,
        "{} steps, bound {bound}",
        fast.1
    );
    let walk = run(&lowered(&s.text(true)).unwrap(), &g, limits);
    assert!(
        walk.1 > bound,
        "the walk took {} steps, bound {bound}",
        walk.1
    );
}

#[test]
fn work_ratio_stays_far_below_the_factor() {
    // Documents the margin of WORK_FACTOR: the worst ratio of steps to the bound's unit over the work property's cases.
    let mut worst = 0.0f64;
    let mut fast = 0;
    for case in 0..400u64 {
        let mut src = Source::from_seed(case);
        let g = ints_only(graph(&mut src, 14, 40));
        let mut s = shape(&mut src, g.edges.len());
        s.max = Some(s.max.unwrap_or(6).max(4));
        let plan = lowered(&s.text(false)).unwrap();
        if !explain(&plan, &g, &BTreeMap::new()).contains("breadth-first reach") {
            continue;
        }
        fast += 1;
        let starts = g.labels.len() as u64;
        let (r, steps) = run(&plan, &g, Limits::default());
        let rows = r.map(|r| r.0.len()).unwrap_or(0) as u64;
        let unit = g.labels.len() as u64
            + starts * (g.labels.len() as u64 + g.edges.len() as u64)
            + rows
            + 1;
        worst = worst.max(steps as f64 / unit as f64);
    }
    assert!(
        fast >= 80,
        "only {fast} of 400 cases took the breadth-first plan: the work property would be vacuous"
    );
    assert!(worst < WORK_FACTOR as f64 / 2.0, "worst ratio {worst}");
}

fn first_k(src: &mut Source) -> Outcome {
    let g = graph(src, 7, 12);
    let mut s = shape(src, g.edges.len());
    // A shape with a LIMIT and no ORDER BY; the aggregations have none.
    s.tail = match s.tail {
        Tail::Distinct(e, _, _) => Tail::Distinct(e, false, Some(1 + src.below(4) as u32)),
        Tail::EdgeIds(_, _) => Tail::EdgeIds(false, Some(1 + src.below(4) as u32)),
        Tail::PerPath(_) => Tail::PerPath(Some(1 + src.below(4) as u32)),
        _ => Tail::PerPath(Some(1 + src.below(4) as u32)),
    };
    if matches!(s.tail, Tail::EdgeIds(..)) {
        s.end_label = "";
        s.filter = "";
    }
    let k = s.limit().unwrap() as usize;
    for walk in [false, true] {
        let (with, without) = (s.text(walk), s.unlimited().text(walk));
        PREFIX_CASES.fetch_add(1, Relaxed);
        let (a, _) = run(&lowered(&with)?, &g, FIRST_K_STEPS);
        let (b, _) = run(&lowered(&without)?, &g, FIRST_K_STEPS);
        if a.as_ref().err() == Some(&ErrorClass::Limit)
            || b.as_ref().err() == Some(&ErrorClass::Limit)
        {
            continue;
        }
        PREFIX_COMPARED.fetch_add(1, Relaxed);
        let (Ok((a, ..)), Ok((b, ..))) = (a, b) else {
            return Err(format!("{with}\n  on {g:?}\n  failed"));
        };
        // `LIMIT 1` straight after a variable-length step keeps the first path of a breadth-first search (#313, see
        // `first_path_decision`): one of the rows of the full run, and a row exactly when the full run has one.
        if k == 1
            && !walk
            && explain(&lowered(&with)?, &g, &BTreeMap::new()).contains("first path of a LIMIT 1")
        {
            if a.len() != b.len().min(1) || a.first().is_some_and(|row| !b.contains(row)) {
                return Err(format!(
                    "{with}\n  on {g:?}\n  limited: {a:?}\n  all:     {b:?}"
                ));
            }
            continue;
        }
        if a != b[..k.min(b.len())] {
            return Err(format!(
                "{with}\n  on {g:?}\n  limited: {a:?}\n  all:     {b:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn query_limit_without_order_by_is_a_prefix() {
    check(
        "query_limit_without_order_by_is_a_prefix",
        Config::cases(500),
        first_k,
    );
    let (cases, compared) = (PREFIX_CASES.load(Relaxed), PREFIX_COMPARED.load(Relaxed));
    assert!(
        compared * 10 >= cases * 8,
        "only {compared} of {cases} runs compared"
    );
}

#[test]
fn replay_is_available_for_regressions() {
    // Counterexamples found are replayed with `replay(&[...], equal_results)`; the empty tape is the smallest case.
    assert!(replay(&[], equal_results).is_ok());
}

/// Counterexample of `query_larger_budget_never_gives_fewer_rows` (shrunk, then written out), issue #424: the budget that runs
/// out inside an `EXISTS` is an error by design (`execute_partial`), so a budget of 5 answers a cut and 118 fails. The test
/// states only what must hold either way, so that a fix does not turn it red.
#[test]
fn exists_budget_is_not_monotone() {
    let g = Graph {
        labels: vec!["A"; 5],
        ids: vec![0; 5],
        w: vec![0; 5],
        x: vec![Value::Int(0); 5],
        edges: [
            (0, 0),
            (1, 1),
            (1, 1),
            (0, 0),
            (0, 0),
            (0, 0),
            (0, 0),
            (1, 2),
            (0, 0),
            (0, 0),
        ]
        .iter()
        .map(|&(a, b)| ("K", a, b))
        .collect(),
    };
    let plan = lowered(
        "MATCH (a)-[r*2..2]->(b) WHERE EXISTS { MATCH (b)-[:K]->() } RETURN DISTINCT a.id AS s, id(b) AS v",
    )
    .unwrap();
    let at = |max_steps| {
        run(
            &plan,
            &g,
            Limits {
                max_steps,
                ..Limits::default()
            },
        )
        .0
    };
    // Documents the state of #424 without pinning the numbers: remove this test, and the `EXISTS` exception in
    // `budget`, when #424 is fixed. A fix makes 118 answer; until then it is a limit error. Any other class is a regression.
    assert!(at(5).is_ok());
    let big = at(118);
    assert!(big.is_ok() || big.unwrap_err() == ErrorClass::Limit, "#424");
}

/// `WHERE size(r) >= 0` is what the properties use to force the path walk: for every tail and for the shapes around it the
/// plan text says walk (never breadth first), and without it a breadth-first plan exists for some of them.
#[test]
fn size_of_the_list_of_edges_forces_the_walk_for_every_tail() {
    let tails = [
        Tail::Distinct("id(b)", true, Some(2)),
        Tail::Distinct("b.x", false, None),
        Tail::DistinctPair("b.w"),
        Tail::Count("b"),
        Tail::CountBy("id(b)"),
        Tail::EdgeIds(true, None),
        Tail::EdgeCount,
        Tail::PerPath(Some(2)),
    ];
    let g = Graph {
        labels: vec!["A", "B"],
        ids: vec![0, 1],
        w: vec![0, 1],
        x: vec![Value::Int(0), Value::Int(1)],
        edges: vec![("K", 0, 1)],
    };
    let mut fast_somewhere = 0;
    for tail in tails {
        for (min, max) in [(0, Some(2)), (1, Some(3)), (1, None)] {
            for dir in 0..3 {
                let s = Shape {
                    start_label: "",
                    end_label: "",
                    dir,
                    types: "",
                    min,
                    max,
                    filter: "",
                    tail,
                };
                let walk = explain(&lowered(&s.text(true)).unwrap(), &g, &BTreeMap::new());
                assert!(!walk.contains("breadth-first"), "{}\n{walk}", s.text(true));
                assert!(walk.contains("path walk"), "{}\n{walk}", s.text(true));
                let own = explain(&lowered(&s.text(false)).unwrap(), &g, &BTreeMap::new());
                fast_somewhere += own.contains("breadth-first") as u32;
            }
        }
    }
    assert!(fast_somewhere > 20, "{fast_somewhere}");
}
