//! Query coverage (#500, part of #411): generated queries over the dimensions of `dims.rs`, chosen by a covering array
//! (pairwise on a pull request, 3-way nightly), and three checks of each:
//!
//! - **results**: the plan the query takes, the path walk and (through `examples/cypher/generated.jsonl` and
//!   `oracle.py --check`) the Python oracle give the same rows on small random graphs;
//! - **spellings**: equivalent spellings (`families`) give the same rows and a cost within a stated bound;
//! - **cliffs**: each shape runs on growing synthetic graphs and its steps are counted (the executor's own work counter, no
//!   clock): linear in the nodes, refused, or listed in `allow.txt` as walk, known expensive.
//!
//! It writes the support matrix (`docs/query-support-matrix.md`) and holds the ratchet of the shapes with a fast plan. The
//! regression corpus is `examples/cypher/regressions/cases.jsonl`: its cases go through the same checks.
//!
//! `ARQLET_COVERAGE_TIER=nightly`: 3-way, four graphs per case, and 100k nodes in the cliff check.
//! `ARQLET_PIN=1`: write `generated.jsonl` and the matrix. `ARQLET_MATRIX_OUT=path`: also write the matrix there.

mod dims;
mod families;
mod matrix;
mod run;
mod store;

use arqlet_query::Plan;
use arqlet_query_cypher::lower;
use dims::{covering_array, Case, Tweak, DIMS};
use run::{canonical, cliff_steps, plan_class, step_class, Allow, Run, SMALL_STEPS};
use serde_json::{json, Value as Json};
use std::path::PathBuf;
use std::sync::OnceLock;
use store::MemStore;

pub struct Tier {
    pub nightly: bool,
    pub t: usize,
    pub seeds: Vec<u64>,
    pub sizes: Vec<usize>,
}

fn tier() -> Tier {
    let nightly = std::env::var("ARQLET_COVERAGE_TIER").is_ok_and(|v| v == "nightly");
    if nightly {
        Tier {
            nightly,
            t: 3,
            seeds: vec![1, 2, 3, 4],
            sizes: vec![1_000, 10_000, 100_000],
        }
    } else {
        Tier {
            nightly,
            t: 2,
            seeds: vec![1, 2],
            sizes: vec![1_000, 10_000],
        }
    }
}

fn repo(path: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path)
}

/// Where a case comes from.
pub enum Origin {
    Generated,
    Corpus { note: String, budget: Option<u64> },
}

/// One query of the matrix and everything the checks learned about it.
pub struct Item {
    pub id: String,
    pub case: Case,
    pub origin: Origin,
    pub query: String,
    /// The plan, or why the query was refused.
    pub plan: Result<Plan, String>,
    pub plan_class: &'static str,
    pub why: String,
    pub steps: Vec<Option<u64>>,
    pub step_class: &'static str,
    /// The reason of the allow file, for a shape that is not linear.
    pub allowed: Option<String>,
    /// The cliff check could not run the query.
    pub error: Option<String>,
}

impl Item {
    pub fn refused(&self) -> bool {
        self.plan.is_err()
    }
    pub fn fast(&self) -> bool {
        self.plan.is_ok() && run::is_fast(self.plan_class)
    }
    pub fn walk(&self) -> bool {
        self.plan.is_ok() && self.plan_class == "walk"
    }
}

pub struct Analysis {
    pub tier: Tier,
    pub items: Vec<Item>,
    pub uncoverable: usize,
    pub generated: usize,
    pub results: Vec<ResultCheck>,
    pub families: Vec<families::Instance>,
    pub budgets: Vec<String>,
    /// The lines of allow.txt that no case or instance matched.
    pub unused_allow: Vec<String>,
}

/// The results check of one item on one graph.
pub struct ResultCheck {
    pub id: String,
    pub seed: u64,
    /// `None`: the rows agree (or the walk was out of budget: skipped).
    pub failure: Option<String>,
    pub skipped: bool,
    pub rows: Vec<Json>,
    pub store: usize,
}

fn corpus() -> Vec<(String, String, Option<u64>, Case)> {
    let text = std::fs::read_to_string(repo("examples/cypher/regressions/cases.jsonl"))
        .expect("examples/cypher/regressions/cases.jsonl");
    let mut out = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let v: Json = serde_json::from_str(line).expect("a JSON case");
        let named: Vec<(String, String)> = v["dims"]
            .as_object()
            .expect("dims")
            .iter()
            .map(|(k, l)| (k.clone(), l.as_str().expect("a level").to_string()))
            .collect();
        let id = v["id"].as_str().expect("id").to_string();
        let case = Case::from_named(&named).unwrap_or_else(|e| panic!("{id}: {e}"));
        out.push((
            id,
            v["note"].as_str().unwrap_or("").to_string(),
            v["budget"].as_u64(),
            case,
        ));
    }
    out
}

fn small_graphs(seeds: &[u64]) -> Vec<MemStore> {
    seeds.iter().map(|s| MemStore::small(*s)).collect()
}

fn analysis() -> &'static Analysis {
    static A: OnceLock<Analysis> = OnceLock::new();
    A.get_or_init(build)
}

fn build() -> Analysis {
    let started = std::time::Instant::now();
    let tier = tier();
    let (rows, uncoverable) = covering_array(tier.t);
    let generated = rows.len();
    let graphs: Vec<(usize, MemStore)> = tier
        .sizes
        .iter()
        .map(|n| (*n, MemStore::components(*n)))
        .collect();
    let allow = Allow::load();
    let mut inputs: Vec<(String, Case, Origin)> = rows
        .into_iter()
        .enumerate()
        .map(|(i, lv)| (format!("g{i:03}"), Case::new(lv), Origin::Generated))
        .collect();
    for (id, note, budget, case) in corpus() {
        inputs.push((id, case, Origin::Corpus { note, budget }));
    }
    let mut items = Vec::new();
    for (id, case, origin) in inputs {
        let query = case.query(&Tweak::default());
        let plan = lower(&query).map_err(|e| e.message);
        let mut item = Item {
            id,
            case,
            origin,
            query,
            plan: Err(String::new()),
            plan_class: "hop",
            why: String::new(),
            steps: Vec::new(),
            step_class: "refused",
            allowed: None,
            error: None,
        };
        if let Ok(p) = &plan {
            let pc = plan_class(p, &graphs[0].1);
            item.plan_class = pc.class;
            item.why = pc.why;
            match cliff_steps(p, &graphs) {
                Ok(c) => {
                    let n = *tier.sizes.last().expect("a size");
                    let starts = match item.case.get(dims::START) {
                        "bound" => 1,
                        "label" => graphs.last().map_or(0, |(_, g)| {
                            g.labels.iter().filter(|l| **l == "A").count() as u64
                        }),
                        _ => n as u64,
                    };
                    item.step_class = step_class(&tier.sizes, &c, starts);
                    item.steps = c.steps;
                }
                Err(e) => item.error = Some(e),
            }
            if item.step_class != "linear" {
                let facts = run::facts(
                    &item.case,
                    item.plan_class,
                    item.step_class,
                    &item.why,
                    tier.nightly,
                );
                item.allowed = allow.reason(&facts).map(|r| r.to_string());
            }
        }
        item.plan = plan;
        items.push(item);
    }

    let t_cliff = started.elapsed();
    // The results: the plan, the walk, and the rows kept for the oracle.
    let stores = small_graphs(&tier.seeds);
    let mut results = Vec::new();
    for item in &items {
        let Ok(plan) = &item.plan else { continue };
        let walk = item.case.can_force_walk().then(|| {
            lower(&item.case.query(&Tweak {
                force_walk: true,
                ..Tweak::default()
            }))
        });
        for (k, g) in stores.iter().enumerate() {
            let a = run::run(plan, g, SMALL_STEPS);
            let mut rc = ResultCheck {
                id: item.id.clone(),
                seed: tier.seeds[k],
                failure: None,
                skipped: false,
                rows: Vec::new(),
                store: k,
            };
            let Run::Rows(a_rows) = a.run else {
                rc.skipped = matches!(a.run, Run::Budget);
                if let Run::Failed(m) = a.run {
                    rc.failure = Some(format!("{}: {m}", item.query));
                }
                results.push(rc);
                continue;
            };
            let ordered = item.case.ordered();
            if let Some(w) = &walk {
                match w {
                    Err(e) => {
                        rc.failure =
                            Some(format!("{}: the walk spelling is refused: {e}", item.query))
                    }
                    Ok(wp) => match run::run(wp, g, SMALL_STEPS).run {
                        Run::Rows(b_rows) => {
                            let same = if item.case.cut_without_order() {
                                a_rows.len() == b_rows.len()
                            } else {
                                canonical(&a_rows, ordered) == canonical(&b_rows, ordered)
                            };
                            if !same {
                                rc.failure = Some(format!(
                                    "{}\n  graph seed {}\n  own plan: {a_rows:?}\n  walk:     {b_rows:?}",
                                    item.query, rc.seed
                                ));
                            }
                        }
                        Run::Budget => {}
                        Run::Failed(m) => {
                            rc.failure = Some(format!("{}: the walk failed: {m}", item.query))
                        }
                    },
                }
            }
            rc.rows = canonical(&a_rows, ordered);
            results.push(rc);
        }
    }

    let t_results = started.elapsed();
    let families = families::instances(&items, &tier, &graphs, &stores, &allow);
    let t_families = started.elapsed();
    let budgets = budget_checks(&items, &graphs[0].1);
    if std::env::var_os("ARQLET_COVERAGE_TIMES").is_some() {
        eprintln!("coverage: {} items; cliff {t_cliff:?}, results {t_results:?}, families {t_families:?}, all {:?}", items.len(), started.elapsed());
    }
    let unused_allow = allow.unused(tier.nightly);
    Analysis {
        tier,
        items,
        uncoverable,
        generated,
        results,
        families,
        budgets,
        unused_allow,
    }
}

/// The corpus cases that name a budget: a partial answer within it is a part of the full one, never both truncated and
/// exceeded, and the whole answer when the budget was enough.
fn budget_checks(items: &[Item], g: &MemStore) -> Vec<String> {
    use arqlet_query::execute_partial_report;
    let mut failures = Vec::new();
    for item in items {
        let (
            Origin::Corpus {
                budget: Some(b), ..
            },
            Ok(plan),
        ) = (&item.origin, &item.plan)
        else {
            continue;
        };
        let full = run::run(plan, g, run::STEPS_PER_NODE * g.labels.len() as u64);
        let Run::Rows(full) = full.run else { continue };
        let ordered = item.case.ordered();
        let r = execute_partial_report(plan, g, &Default::default(), run::limits(*b));
        match r {
            Err(e) => {
                // A limit error is an answer too, for a budget in a place the partial answer does not reach.
                if e.class != arqlet_query::ErrorClass::Limit {
                    failures.push(format!("{}: budget {b}: {e}", item.id));
                }
            }
            Ok((set, truncated, exceeded)) => {
                let rows: Vec<Json> = set
                    .rows
                    .iter()
                    .map(|r| Json::Array(r.iter().map(run::to_json).collect()))
                    .collect();
                if truncated && exceeded {
                    failures.push(format!(
                        "{}: budget {b}: truncated and exceeded both set",
                        item.id
                    ));
                } else if !truncated && !item.case.cut_without_order() {
                    if canonical(&rows, ordered) != canonical(&full, ordered) {
                        failures.push(format!(
                            "{}: budget {b}: a complete answer differs from the full one",
                            item.id
                        ));
                    }
                } else if truncated {
                    let aggregate =
                        matches!(item.case.get(dims::PROJ), "count" | "countby" | "reach");
                    let all: Vec<String> = full.iter().map(|r| r.to_string()).collect();
                    if !aggregate && rows.iter().any(|r| !all.contains(&r.to_string())) {
                        failures.push(format!(
                            "{}: budget {b}: a truncated row is not a row of the full answer",
                            item.id
                        ));
                    }
                }
            }
        }
    }
    failures
}

#[test]
fn the_covering_array_covers_every_allowed_combination() {
    // Not vacuous: rebuild the set of combinations by brute force over the rows for a small t.
    let (rows, _) = covering_array(2);
    assert!(rows.len() > 20, "{} rows", rows.len());
    for row in &rows {
        let p: Vec<Option<usize>> = row.iter().map(|l| Some(*l)).collect();
        assert!(dims::valid(&p), "an invalid row {row:?}");
    }
    // Every pair of levels of two dimensions, where some allowed assignment has them, occurs.
    for d1 in 0..DIMS.len() {
        for d2 in d1 + 1..DIMS.len() {
            for l1 in 0..DIMS[d1].levels.len() {
                for l2 in 0..DIMS[d2].levels.len() {
                    let mut p = vec![None; DIMS.len()];
                    p[d1] = Some(l1);
                    p[d2] = Some(l2);
                    if dims::completable(&p) {
                        let hit = rows.iter().any(|r| r[d1] == l1 && r[d2] == l2);
                        assert!(
                            hit,
                            "{}={} {}={} never occurs",
                            DIMS[d1].name, DIMS[d1].levels[l1], DIMS[d2].name, DIMS[d2].levels[l2]
                        );
                    }
                }
            }
        }
    }
    // Deterministic.
    assert_eq!(rows, covering_array(2).0);
}

#[test]
fn generated_queries_are_valid_cypher_or_refused_with_a_reason() {
    let a = analysis();
    let mut syntax = Vec::new();
    for item in &a.items {
        if let Err(m) = &item.plan {
            if m.is_empty() {
                syntax.push(format!("{}: refused without a reason", item.query));
            }
            // A query the grammar builds must parse: a refusal for syntax is a bug of the generator.
            if arqlet_query_cypher::check(&item.query)
                .err()
                .is_some_and(|e| e.class == arqlet_query::ErrorClass::Syntax)
            {
                syntax.push(format!("{}: {m}", item.query));
            }
        }
    }
    assert!(syntax.is_empty(), "{}", syntax.join("\n"));
}

#[test]
fn the_plan_and_the_walk_give_the_same_rows() {
    let a = analysis();
    let failures: Vec<&str> = a
        .results
        .iter()
        .filter_map(|r| r.failure.as_deref())
        .collect();
    assert!(
        failures.is_empty(),
        "{} of {}:\n{}",
        failures.len(),
        a.results.len(),
        failures.join("\n")
    );
    // Not vacuous: most cases ran to the end.
    let skipped = a.results.iter().filter(|r| r.skipped).count();
    assert!(
        skipped * 5 <= a.results.len(),
        "{skipped} of {} runs were out of budget",
        a.results.len()
    );
}

/// `examples/cypher/generated.jsonl`: the generated and corpus cases of the pull request tier on two small graphs, with the
/// rows the engine gave. `oracle.py --check` computes each from the graph and the spec alone and compares.
fn generated_jsonl(a: &Analysis) -> String {
    let stores = small_graphs(&a.tier.seeds);
    let mut out = String::new();
    for (k, g) in stores.iter().enumerate() {
        let nodes: Vec<Json> = (0..g.labels.len())
            .map(|i| json!({"id": format!("n{i}"), "label": g.labels[i], "w": g.w[i]}))
            .collect();
        let edges: Vec<Json> = g
            .edges
            .iter()
            .enumerate()
            .map(|(i, (s, t, ty))| json!({"id": format!("e{i}"), "source": s, "target": t, "type": ty, "w": i % 3}))
            .collect();
        out.push_str(
            &json!({"kind": "graph", "seed": a.tier.seeds[k], "nodes": nodes, "edges": edges})
                .to_string(),
        );
        out.push('\n');
    }
    for r in &a.results {
        if r.skipped || r.failure.is_some() {
            continue;
        }
        let item = a.items.iter().find(|i| i.id == r.id).expect("item");
        out.push_str(
            &json!({
                "kind": "case",
                "id": r.id,
                "seed": r.seed,
                "query": item.query,
                "spec": item.case.spec(),
                "ordered": item.case.ordered(),
                "rows": r.rows,
            })
            .to_string(),
        );
        out.push('\n');
    }
    out
}

#[test]
fn the_oracle_file_is_current() {
    let a = analysis();
    if a.tier.nightly {
        return;
    }
    let got = generated_jsonl(a);
    let path = repo("examples/cypher/generated.jsonl");
    if std::env::var_os("ARQLET_PIN").is_some() {
        std::fs::write(&path, &got).expect("write generated.jsonl");
        return;
    }
    let want = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        want == got,
        "examples/cypher/generated.jsonl differs from the generated cases (ARQLET_PIN=1 cargo test -p arqlet-query-cypher --test coverage, then python3 examples/cypher/oracle.py --check); first differences:\n{}",
        first_diff(&want, &got)
    );
}

#[test]
fn equivalent_spellings_give_the_same_rows_at_a_similar_cost() {
    let a = analysis();
    let failures: Vec<String> = a.families.iter().filter_map(|f| f.failure()).collect();
    assert!(
        failures.is_empty(),
        "{} of {} instances:\n{}",
        failures.len(),
        a.families.len(),
        failures.join("\n")
    );
    assert!(
        a.families.len() >= 40,
        "only {} instances",
        a.families.len()
    );
}

#[test]
fn every_shape_is_linear_refused_or_listed() {
    let a = analysis();
    let bad: Vec<String> = a
        .items
        .iter()
        .filter(|i| {
            i.error.is_some() || (!i.refused() && i.step_class != "linear" && i.allowed.is_none())
        })
        .map(|i| {
            format!(
                "{} {}: plan={} class={} why={} hi={} steps {:?} ({})",
                i.id,
                i.query,
                i.plan_class,
                i.step_class,
                run::slug(&i.why),
                i.case.get(dims::HI),
                i.steps,
                i.error.as_deref().unwrap_or("not in allow.txt")
            )
        })
        .collect();
    assert!(bad.is_empty(), "{} shapes:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn every_allow_line_matches_something() {
    let a = analysis();
    assert!(
        a.unused_allow.is_empty(),
        "lines of allow.txt that no shape or spelling matched (remove them, or tag a nightly-only line with tier=nightly):\n{}",
        a.unused_allow.join("\n")
    );
}

#[test]
fn partial_answers_stay_inside_the_full_one() {
    let a = analysis();
    assert!(a.budgets.is_empty(), "{}", a.budgets.join("\n"));
}

/// The first lines that differ between two texts, for a failure message (a CI-only difference must be diagnosable).
fn first_diff(want: &str, got: &str) -> String {
    let (w, g): (Vec<&str>, Vec<&str>) = (want.lines().collect(), got.lines().collect());
    let mut out = Vec::new();
    for i in 0..w.len().max(g.len()) {
        if w.get(i) != g.get(i) {
            out.push(format!(
                "  line {}:\n    committed: {}\n    this run:  {}",
                i + 1,
                w.get(i).unwrap_or(&"(none)"),
                g.get(i).unwrap_or(&"(none)")
            ));
            if out.len() == 6 {
                break;
            }
        }
    }
    out.join("\n")
}

/// The ratchet: the shapes with a fast plan only go up, the walks only go down. Raise `MIN_FAST` (and lower `MAX_WALK`) with
/// the matrix when a change gives more.
const MIN_FAST_PAIRWISE: usize = 16;
const MAX_WALK_PAIRWISE: usize = 22;
const MIN_FAST_3WAY: usize = 103;
const MAX_WALK_3WAY: usize = 116;

#[test]
fn the_shapes_with_a_fast_plan_only_go_up() {
    let a = analysis();
    let generated = a
        .items
        .iter()
        .filter(|i| matches!(i.origin, Origin::Generated));
    let fast = generated.clone().filter(|i| i.fast()).count();
    let walk = generated.filter(|i| i.walk()).count();
    let (min_fast, max_walk) = if a.tier.nightly {
        (MIN_FAST_3WAY, MAX_WALK_3WAY)
    } else {
        (MIN_FAST_PAIRWISE, MAX_WALK_PAIRWISE)
    };
    assert!(
        fast >= min_fast,
        "{fast} shapes with a fast plan, the ratchet is {min_fast}"
    );
    assert!(
        walk <= max_walk,
        "{walk} shapes on the walk, the ratchet is {max_walk}"
    );
    if fast > min_fast || walk < max_walk {
        eprintln!("ratchet: raise MIN_FAST to {fast} and lower MAX_WALK to {walk}");
    }
}

#[test]
fn the_support_matrix_is_current() {
    let a = analysis();
    let text = matrix::render(a);
    if let Some(out) = std::env::var_os("ARQLET_MATRIX_OUT") {
        std::fs::write(out, &text).expect("write the matrix");
    }
    if a.tier.nightly {
        return;
    }
    let path = repo("docs/query-support-matrix.md");
    if std::env::var_os("ARQLET_PIN").is_some() {
        std::fs::write(&path, &text).expect("write the matrix");
        return;
    }
    let want = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        want == text,
        "docs/query-support-matrix.md is not the matrix of this run (ARQLET_PIN=1 cargo test -p arqlet-query-cypher --test coverage); first differences:\n{}",
        first_diff(&want, &text)
    );
}
