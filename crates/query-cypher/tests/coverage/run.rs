//! Running a generated query: its rows, the plan it takes (read from `explain`), the steps it counts on the graphs of the
//! cliff check, and the classes the support matrix reports.

use crate::dims::Case;
use crate::store::MemStore;
use arqlet_query::{execute_counted, explain, ErrorClass, Limits, Plan, Value};
use serde_json::Value as Json;
use std::collections::BTreeMap;

/// The budget of a run on a small graph: a case that runs out of it (a walk over every path of a dense graph) is skipped.
pub const SMALL_STEPS: u64 = 400_000;

/// The work a shape may do per node of the cliff graph before it counts as out of budget. A linear shape does a constant
/// number of steps per node (a search from one node meets one component of twenty nodes and forty edges, and a shape may pair every node of it with every other).
pub const STEPS_PER_NODE: u64 = 2000;

pub fn limits(max_steps: u64) -> Limits {
    Limits {
        max_steps,
        max_rows: 2_000_000,
        max_hops: 64,
        stop: None,
    }
}

pub fn to_json(v: &Value) -> Json {
    match v {
        Value::Null => Json::Null,
        Value::Bool(b) => Json::Bool(*b),
        Value::Int(i) => Json::from(*i),
        Value::Float(f) => serde_json::Number::from_f64(*f).map_or(Json::Null, Json::Number),
        Value::String(s) => Json::String(s.clone()),
        // Lists are sorted: the order of a `collect` is the plan's business.
        Value::List(items) => {
            let mut v: Vec<Json> = items.iter().map(to_json).collect();
            v.sort_by_key(|j| j.to_string());
            Json::Array(v)
        }
        other => Json::String(format!("{other:?}")),
    }
}

pub enum Run {
    Rows(Vec<Json>),
    /// The work budget (or the rows limit) ran out.
    Budget,
    Failed(String),
}

pub struct Ran {
    pub run: Run,
    pub steps: u64,
    pub rows: u64,
}

/// Runs a plan to its end (no partial answer) within `max_steps`; the rows are in the order the plan gave them.
pub fn run(plan: &Plan, g: &MemStore, max_steps: u64) -> Ran {
    let (r, steps) = execute_counted(plan, g, &BTreeMap::new(), limits(max_steps), false);
    let rows = r.as_ref().map_or(0, |(set, ..)| set.rows.len() as u64);
    let run = match r {
        Ok((set, ..)) => Run::Rows(
            set.rows
                .iter()
                .map(|row| Json::Array(row.iter().map(to_json).collect()))
                .collect(),
        ),
        Err(e) if e.class == ErrorClass::Limit => Run::Budget,
        Err(e) => Run::Failed(format!("{:?}: {}", e.class, e.message)),
    };
    Ran { run, steps, rows }
}

/// The rows as a multiset (sorted) or in their order.
pub fn canonical(rows: &[Json], ordered: bool) -> Vec<Json> {
    let mut v = rows.to_vec();
    if !ordered {
        v.sort_by_key(|j| j.to_string());
    }
    v
}

/// How the executor runs the variable-length step of a query: from `explain`, on a store with the seeks of a real one.
///
/// This parses the wording of `explain` ("path walk (edge-unique DFS)", "breadth-first reach", "shortest path (breadth-first").
/// If that wording changes, every shape reads as `hop`: the `MIN_FAST_*` ratchet in `main.rs` is the guard that then fails.
pub struct PlanClass {
    /// `walk`, `bfs`, `bfs-edges` (the edges of a reach set), `shortest`, `hop` (no variable-length step).
    pub class: &'static str,
    /// For a walk, the reason `explain` gives.
    pub why: String,
}

pub fn plan_class(plan: &Plan, g: &MemStore) -> PlanClass {
    let text = explain(plan, g, &BTreeMap::new());
    let mut class = "hop";
    let mut why = String::new();
    for line in text.lines() {
        if let Some(i) = line.find("path walk (edge-unique DFS): ") {
            class = "walk";
            why = line[i + "path walk (edge-unique DFS): ".len()..]
                .split(';')
                .next()
                .unwrap_or("")
                .to_string();
        } else if class != "walk" {
            if line.contains("breadth-first reach of the edges") {
                class = "bfs-edges";
            } else if line.contains("breadth-first reach") {
                class = "bfs";
            } else if line.contains("shortest path (breadth-first") {
                class = "shortest";
            }
        }
    }
    PlanClass { class, why }
}

/// A plan the executor does not walk path by path.
pub fn is_fast(class: &str) -> bool {
    matches!(class, "bfs" | "bfs-edges" | "shortest")
}

/// What a shape did on the cliff graphs.
pub struct Cliff {
    /// The steps on each graph, `None` where it ran out of its budget.
    pub steps: Vec<Option<u64>>,
    /// The rows it answered on the last graph (0 when it ran out).
    pub rows: u64,
}

/// The steps of a plan on each cliff graph; an error that is not a limit is a failure.
pub fn cliff_steps(plan: &Plan, graphs: &[(usize, MemStore)]) -> Result<Cliff, String> {
    let mut out = Cliff {
        steps: Vec::new(),
        rows: 0,
    };
    for (n, g) in graphs {
        // A shape that ran out of its budget on a smaller graph runs out on a larger: not run again.
        if out.steps.last() == Some(&None) {
            out.steps.push(None);
            continue;
        }
        let r = run(plan, g, STEPS_PER_NODE * *n as u64);
        match r.run {
            Run::Rows(_) => {
                out.steps.push(Some(r.steps));
                out.rows = r.rows;
            }
            Run::Budget => out.steps.push(None),
            Run::Failed(m) => return Err(format!("on {n} nodes: {m}")),
        }
    }
    Ok(out)
}

/// The nodes and edges of one component of the cliff graph (twenty nodes, forty edges): what a search from one node touches.
pub const TOUCHED_PER_START: u64 = 60;

/// How many steps per node, start and row a shape may count and still be linear in what it touches.
pub const WORK_FACTOR: u64 = 12;

/// `linear`: the steps grow no faster than the nodes and stay within `WORK_FACTOR` times the nodes, the searches (`starts`
/// of them, each touching one component) and the rows. `heavy`: they do not grow but are above that (a walk counts the paths,
/// not the nodes and edges). `superlinear`: they grow faster than the nodes. `budget`: it ran out at some size.
pub fn step_class(sizes: &[usize], c: &Cliff, starts_last: u64) -> &'static str {
    let steps = &c.steps;
    if steps.iter().any(|s| s.is_none()) {
        return "budget";
    }
    let (first, last) = (steps[0].unwrap_or(0), steps[steps.len() - 1].unwrap_or(0));
    let (n0, n1) = (sizes[0] as u64, sizes[sizes.len() - 1] as u64);
    // The last size may use at most 1.5 times what the nodes' growth allows, plus a little for the constant part.
    if last * n0 * 2 > first * n1 * 3 + 2 * n0 * 64 {
        return "superlinear";
    }
    if last > WORK_FACTOR * (n1 + starts_last * TOUCHED_PER_START + c.rows) {
        return "heavy";
    }
    "linear"
}

/// `1234` or `budget`.
pub fn show_steps(s: Option<u64>) -> String {
    s.map_or("budget".to_string(), |s| s.to_string())
}

/// The allow file: lines of `term term ... # reason`, a term being `dim=level`, `plan=<class>`, `class=<step class>` or
/// `family=<name>`. A case or an instance is covered when it has every term of a line.
pub struct Allow {
    entries: Vec<(Vec<(String, String)>, String)>,
    used: std::cell::RefCell<Vec<bool>>,
}

impl Allow {
    pub fn load() -> Allow {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/coverage/allow.txt");
        let text = std::fs::read_to_string(&path).expect("tests/coverage/allow.txt");
        let mut entries = Vec::new();
        for (i, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (terms, reason) = line.split_once('#').unwrap_or_else(|| {
                panic!("allow.txt line {}: a reason after `#` is required", i + 1)
            });
            let terms = terms
                .split_whitespace()
                .map(|t| {
                    let (k, v) = t
                        .split_once('=')
                        .unwrap_or_else(|| panic!("allow.txt line {}: `{t}` is no term", i + 1));
                    (k.to_string(), v.to_string())
                })
                .collect();
            entries.push((terms, reason.trim().to_string()));
        }
        let used = std::cell::RefCell::new(vec![false; entries.len()]);
        Allow { entries, used }
    }

    /// The reason of the first entry whose terms all hold for `facts` (`name=value` pairs).
    pub fn reason(&self, facts: &[(String, String)]) -> Option<&str> {
        let i = self
            .entries
            .iter()
            .position(|(terms, _)| terms.iter().all(|t| facts.contains(t)))?;
        self.used.borrow_mut()[i] = true;
        Some(self.entries[i].1.as_str())
    }

    /// The lines no case or instance matched. A line with the term `tier=nightly` (or `tier=pr`) only matches in that tier and is
    /// only asked for there.
    pub fn unused(&self, nightly: bool) -> Vec<String> {
        let used = self.used.borrow();
        self.entries
            .iter()
            .enumerate()
            .filter(|(i, (terms, _))| {
                let other = if nightly { "pr" } else { "nightly" };
                !used[*i] && !terms.contains(&("tier".to_string(), other.to_string()))
            })
            .map(|(_, (terms, r))| {
                let t: Vec<String> = terms.iter().map(|(k, v)| format!("{k}={v}")).collect();
                format!("{} # {}", t.join(" "), r)
            })
            .collect()
    }
}

/// The facts of a case for the allow file: its dimensions, the plan class, the step class and the reason of a walk.
pub fn facts(
    case: &Case,
    plan: &str,
    class: &str,
    why: &str,
    nightly: bool,
) -> Vec<(String, String)> {
    let mut f: Vec<(String, String)> = crate::dims::DIMS
        .iter()
        .enumerate()
        .map(|(d, dim)| (dim.name.to_string(), case.get(d).to_string()))
        .collect();
    f.push(("plan".to_string(), plan.to_string()));
    f.push(("class".to_string(), class.to_string()));
    f.push(("why".to_string(), slug(why)));
    f.push((
        "tier".to_string(),
        if nightly { "nightly" } else { "pr" }.to_string(),
    ));
    f
}

/// The first words of the reason a plan walks, lower case and joined by `-`: `min-2-edge-uniqueness`.
pub fn slug(why: &str) -> String {
    why.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .take(4)
        .map(|w| w.to_lowercase())
        .collect::<Vec<_>>()
        .join("-")
}
