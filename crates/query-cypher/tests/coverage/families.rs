//! The metamorphic families (#500, step 2b): the same question spelled two ways must give the same rows, and the two spellings
//! must cost about the same (a stated bound on the ratio of their steps on the graphs of the cliff check).
//!
//! Rows are compared on the small random graphs, steps on the cliff graphs. A wrong answer always fails. A cost that differs by
//! more than `COST_BOUND` (or a spelling the guard refuses where the other runs) fails unless `allow.txt` lists the family with
//! a reason: each such line is a finding of the matrix.

use crate::dims::{Case, Tweak};
use crate::run::{self, canonical, facts, Allow, Run, SMALL_STEPS};
use crate::store::MemStore;
use crate::{Item, Tier};
use arqlet_query_cypher::lower;
use serde_json::Value as Json;

/// Two equivalent spellings cost within this factor of each other (plus `COST_SLACK` steps, for the constant part).
pub const COST_BOUND: u64 = 4;
pub const COST_SLACK: u64 = 200;
/// The budget of a run of the cost check of a spelling, per node of the graph.
pub const FAMILY_STEPS_PER_NODE: u64 = 400;

#[derive(Clone, Copy, PartialEq)]
enum Cmp {
    /// The same rows (a multiset unless ordered; the same number where a `LIMIT` cuts in the plan's order).
    Same,
    /// The first spelling is the second with a `LIMIT`: its rows are the prefix (a subset of the right size when unordered),
    /// and it costs at most a quarter more (the capped attempts of a first-k run that found too few rows).
    Prefix { skip: usize, k: usize },
}

pub struct Instance {
    pub family: &'static str,
    pub base: String,
    pub a: String,
    pub b: String,
    /// A wrong answer: never listed.
    pub rows: Result<(), String>,
    /// A spelling refused, or the cost out of bound: can be listed.
    pub cost: Result<(), String>,
    /// Steps on the cliff graphs: (nodes, first spelling, second spelling).
    pub steps: Vec<(usize, Option<u64>, Option<u64>)>,
    pub allowed: Option<String>,
    /// The rows were compared on at least one small graph.
    pub compared: bool,
}

impl Instance {
    pub fn failure(&self) -> Option<String> {
        let head = format!(
            "{} on {}:\n    {}\n    {}",
            self.family, self.base, self.a, self.b
        );
        if let Err(e) = &self.rows {
            return Some(format!("{head}\n    {e}"));
        }
        match (&self.cost, &self.allowed) {
            (Err(e), None) => Some(format!("{head}\n    {e} (not in allow.txt)")),
            _ => None,
        }
    }
}

struct Spec<'a> {
    family: &'static str,
    base: &'a str,
    a: String,
    b: String,
    cmp: Cmp,
    ordered: bool,
    cut: bool,
    facts: Vec<(String, String)>,
}

fn evaluate(
    s: Spec,
    tier: &Tier,
    graphs: &[(usize, MemStore)],
    stores: &[MemStore],
    allow: &Allow,
) -> Instance {
    let mut inst = Instance {
        family: s.family,
        base: s.base.to_string(),
        a: s.a.clone(),
        b: s.b.clone(),
        rows: Ok(()),
        cost: Ok(()),
        steps: Vec::new(),
        allowed: None,
        compared: false,
    };
    let (pa, pb) = (lower(&s.a), lower(&s.b));
    let (pa, pb) = match (pa, pb) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(_), Err(_)) => return inst,
        (Ok(_), Err(e)) => {
            inst.cost = Err(format!("the second spelling is refused: {}", e.message));
            return finish(inst, &s, allow);
        }
        (Err(e), Ok(_)) => {
            inst.cost = Err(format!("the first spelling is refused: {}", e.message));
            return finish(inst, &s, allow);
        }
    };
    for g in stores {
        let (ra, rb) = (run::run(&pa, g, SMALL_STEPS), run::run(&pb, g, SMALL_STEPS));
        let (Run::Rows(ra), Run::Rows(rb)) = (ra.run, rb.run) else {
            continue;
        };
        inst.compared = true;
        let ok = match s.cmp {
            Cmp::Same if s.cut => ra.len() == rb.len(),
            Cmp::Same => canonical(&ra, s.ordered) == canonical(&rb, s.ordered),
            Cmp::Prefix { skip, k } => {
                let full = &rb;
                let want = full.len().saturating_sub(skip).min(k);
                if s.ordered {
                    ra[..] == full[skip.min(full.len())..skip.min(full.len()) + want]
                } else {
                    let all: Vec<String> = full.iter().map(Json::to_string).collect();
                    ra.len() == want && ra.iter().all(|r| all.contains(&r.to_string()))
                }
            }
        };
        if !ok {
            inst.rows = Err(format!(
                "different rows on a small graph:\n      {ra:?}\n      {rb:?}"
            ));
            return inst;
        }
    }
    // The cost, on the smallest cliff graph (the two smallest nightly).
    for (n, g) in graphs.iter().take(if tier.nightly { 2 } else { 1 }) {
        let budget = FAMILY_STEPS_PER_NODE * *n as u64;
        let (ra, rb) = (run::run(&pa, g, budget), run::run(&pb, g, budget));
        let sa = matches!(ra.run, Run::Rows(_)).then_some(ra.steps);
        let sb = matches!(rb.run, Run::Rows(_)).then_some(rb.steps);
        inst.steps.push((*n, sa, sb));
        let (ca, cb) = (sa.unwrap_or(budget + 1), sb.unwrap_or(budget + 1));
        let bad = match s.cmp {
            Cmp::Same => ca.max(cb) > COST_BOUND * ca.min(cb) + COST_SLACK,
            // A capped attempt that found too few rows is paid before the whole run (see `Run::rows_from`): at most a quarter more.
            Cmp::Prefix { .. } => ca > cb + cb / 4 + COST_SLACK,
        };
        if bad && inst.cost.is_ok() {
            inst.cost = Err(format!(
                "{} steps against {} on {n} nodes (bound {COST_BOUND}x)",
                run::show_steps(sa),
                run::show_steps(sb)
            ));
        }
    }
    finish(inst, &s, allow)
}

fn finish(mut inst: Instance, s: &Spec, allow: &Allow) -> Instance {
    if inst.cost.is_err() {
        let mut f = s.facts.clone();
        f.push(("family".to_string(), s.family.to_string()));
        inst.allowed = allow.reason(&f).map(|r| r.to_string());
    }
    inst
}

/// The families that apply to a case, each as the tweak that makes the second spelling.
fn applicable(case: &Case) -> Vec<(&'static str, Tweak, Cmp)> {
    use crate::dims::*;
    let mut out = Vec::new();
    let t = |f: &dyn Fn(&mut Tweak)| {
        let mut t = Tweak::default();
        f(&mut t);
        t
    };
    let (pat, proj) = (case.get(PAT), case.get(PROJ));
    if pat == "var" && proj == "edges" {
        out.push((
            "unwind-r-vs-relationships",
            t(&|t| t.rels_via_path = true),
            Cmp::Same,
        ));
    }
    if matches!(pat, "var" | "pathvar") && proj == "edges" && case.get(CLAUSE) == "match" {
        // The plain spellings of the edge ids of a path (#768): the ids by a comprehension, and the list named first.
        out.push(("edge-ids-listed", t(&|t| t.ids_listed = true), Cmp::Same));
        out.push(("list-renamed", t(&|t| t.list_renamed = true), Cmp::Same));
    }
    if !(pat == "shortest" && proj == "edges") {
        out.push(("reversed-direction", t(&|t| t.reverse = true), Cmp::Same));
    }
    if case.get(LIMIT) != "no" {
        let skip = case.get(SKIP).parse().unwrap_or(0);
        let k = case.get(LIMIT).parse().unwrap_or(0);
        out.push((
            "limit-is-a-prefix",
            t(&|t| t.no_limit = true),
            Cmp::Prefix { skip, k },
        ));
    }
    if case.get(FILTER) != "redundant" {
        out.push(("redundant-where", t(&|t| t.extra_where = true), Cmp::Same));
    }
    if matches!(pat, "shortest" | "allshortest") && case.get(END) == "bound" {
        out.push(("end-in-where", t(&|t| t.end_in_where = true), Cmp::Same));
    }
    if matches!(proj, "count" | "countby") && case.get(DISTINCT) == "yes" {
        out.push(("count-node-vs-id", t(&|t| t.count_node = true), Cmp::Same));
    }
    if pat != "fixed" && case.get(LO) == "1" {
        out.push(("star-spelling", t(&|t| t.short_star = true), Cmp::Same));
    }
    if case.get(TYPES) == "K|L" {
        out.push(("type-order", t(&|t| t.rev_types = true), Cmp::Same));
    }
    out
}

pub fn instances(
    items: &[Item],
    tier: &Tier,
    graphs: &[(usize, MemStore)],
    stores: &[MemStore],
    allow: &Allow,
) -> Vec<Instance> {
    let mut out = Vec::new();
    for item in items {
        if item.refused() {
            continue;
        }
        for (family, tweak, cmp) in applicable(&item.case) {
            let (a, b) = (item.case.query(&Tweak::default()), item.case.query(&tweak));
            let plan = item.plan_class;
            out.push(evaluate(
                Spec {
                    family,
                    base: &item.id,
                    a,
                    b,
                    cmp,
                    ordered: item.case.ordered(),
                    cut: item.case.cut_without_order(),
                    facts: facts(&item.case, plan, item.step_class, &item.why, tier.nightly),
                },
                tier,
                graphs,
                stores,
                allow,
            ));
        }
    }
    // `shortestPath` against the shortest path found by ordering the paths: the length of the path between two nodes.
    for (dir, types, hops) in [
        ("->", ":K", "8"),
        ("<-", ":K", "8"),
        ("->", "", "8"),
        ("-", "", "6"),
    ] {
        let (l, r) = match dir {
            "<-" => ("<-", "-"),
            "-" => ("-", "-"),
            _ => ("-", "->"),
        };
        let a = format!(
            "MATCH p = shortestPath((a {{id: 'n1'}}){l}[{types}*..{hops}]{r}(b {{id: 'n3'}})) RETURN length(p) AS v"
        );
        let b = format!(
            "MATCH p = (a {{id: 'n1'}}){l}[{types}*1..{hops}]{r}(b {{id: 'n3'}}) RETURN length(p) AS v ORDER BY v LIMIT 1"
        );
        out.push(evaluate(
            Spec {
                family: "shortest-vs-order-limit-1",
                base: "explicit",
                a,
                b,
                cmp: Cmp::Same,
                ordered: true,
                cut: false,
                facts: Vec::new(),
            },
            tier,
            graphs,
            stores,
            allow,
        ));
    }
    out
}
