//! The rule dependencies (#1008 part b).

use crate::graph::{Constraint, Rules};
use crate::{max_causes, refuse, Finding, Refusal, DEFAULT_MAX_PAIRS};
use arqlet_query::GraphStore;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct RulesRequest {
    pub constraints: Vec<Constraint>,
    /// The node kinds whose reading counts as a check of an attribute. `None`: `rule` and `invariant`.
    pub checkers: Option<Vec<String>>,
    /// `None`: [`DEFAULT_MAX_CAUSES`](crate::DEFAULT_MAX_CAUSES).
    pub max_causes: Option<usize>,
    /// `None`: [`DEFAULT_MAX_PAIRS`].
    pub max_pairs: Option<usize>,
}

/// `from` writes `attributes` that `to` reads.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Trigger {
    pub from: String,
    pub to: String,
    pub attributes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RuleReport {
    pub triggers: Vec<Trigger>,
    /// Write conflicts and unchecked attributes in the order of the attributes, then cycles in the order of their first rule.
    pub findings: Vec<Finding>,
}

#[derive(Clone, Copy, PartialEq)]
enum Overlap {
    Yes,
    No,
    /// A condition is not given.
    Unknown,
    /// The conditions have more causes than the limit.
    TooLarge,
}

#[derive(Default)]
struct Attribute {
    writers: BTreeSet<usize>,
    readers: BTreeSet<usize>,
}

/// The trigger relation, its cycles, the write conflicts and the attributes that nothing checks.
pub fn rule_dependencies(
    store: &dyn GraphStore,
    request: &RulesRequest,
) -> Result<RuleReport, Refusal> {
    let limit = max_causes(request.max_causes)?;
    let max_pairs = request.max_pairs.unwrap_or(DEFAULT_MAX_PAIRS);
    let checkers: Vec<&str> = match &request.checkers {
        Some(kinds) => kinds.iter().map(String::as_str).collect(),
        None => vec!["rule", "invariant"],
    };
    let rules = Rules::read(store, &request.constraints)?;
    let is_rule = |n: usize| rules.nodes[n].kind == "rule";
    let id = |n: usize| rules.nodes[n].id.clone();

    let mut attributes: BTreeMap<usize, Attribute> = BTreeMap::new();
    for e in &rules.edges {
        match e.kind.as_str() {
            "writes" if is_rule(e.source) => {
                if is_rule(e.target) {
                    return refuse(
                        "graph",
                        format!(
                            "`{}`: `writes` goes from a rule to an attribute, not to a rule",
                            e.id
                        ),
                    );
                }
                attributes
                    .entry(e.target)
                    .or_default()
                    .writers
                    .insert(e.source);
            }
            "reads" => {
                if is_rule(e.source) {
                    return refuse(
                        "graph",
                        format!(
                            "`{}`: `reads` goes from an attribute to its reader, not from a rule",
                            e.id
                        ),
                    );
                }
                attributes
                    .entry(e.source)
                    .or_default()
                    .readers
                    .insert(e.target);
            }
            _ => {}
        }
    }
    attributes.retain(|_, a| !a.writers.is_empty());

    let mut conditions = BTreeMap::new();
    for rule in rules.of_kind("rule") {
        let mut inputs = rules.inputs(rule);
        if let Some(condition) = inputs.next() {
            if inputs.next().is_some() {
                return refuse("graph", format!("rule `{}` has more than one condition edge: give it one condition, a gate where several causes count", id(rule)));
            }
            conditions.insert(rule, condition);
        }
    }

    let mut triggers: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
    for (&attribute, a) in &attributes {
        for &from in &a.writers {
            for &to in a.readers.iter().filter(|&&r| is_rule(r)) {
                triggers.entry((from, to)).or_default().push(attribute);
                if triggers.len() > max_pairs {
                    return refuse(
                        "limit",
                        format!("more than {max_pairs} trigger relations; raise `max_pairs`"),
                    );
                }
            }
        }
    }

    let all_causes: Vec<usize> = rules.of_kind("cause").collect();
    let overlap = |a: usize, b: usize| {
        let (Some(&x), Some(&y)) = (conditions.get(&a), conditions.get(&b)) else {
            return Overlap::Unknown;
        };
        let cone = rules.cone(&[rules.edges[x].source, rules.edges[y].source], true);
        let causes: Vec<usize> = all_causes.iter().copied().filter(|&c| cone[c]).collect();
        if causes.len() > limit {
            return Overlap::TooLarge;
        }
        let mut found = Overlap::No;
        rules.combinations(&causes, &cone, |_, values| {
            if rules.carries(x, values) && rules.carries(y, values) {
                found = Overlap::Yes;
            }
            found == Overlap::No
        });
        found
    };

    let mut findings = Vec::new();
    let mut decided = BTreeMap::new();
    let mut pairs_seen = 0usize;
    for (&attribute, a) in &attributes {
        let writers: Vec<usize> = a.writers.iter().copied().collect();
        let count = writers.len();
        pairs_seen = pairs_seen.saturating_add(count.saturating_mul(count - 1) / 2);
        if pairs_seen > max_pairs {
            return refuse("limit", format!("more than {max_pairs} pairs of rules write the same attribute; raise `max_pairs`"));
        }
        let (mut certain, mut possible, mut too_large) = (Vec::new(), Vec::new(), false);
        for (i, &x) in writers.iter().enumerate() {
            for &y in &writers[i + 1..] {
                match *decided.entry((x, y)).or_insert_with(|| overlap(x, y)) {
                    Overlap::Yes => certain.push((x, y)),
                    Overlap::No => {}
                    Overlap::Unknown => possible.push((x, y)),
                    Overlap::TooLarge => {
                        too_large = true;
                        possible.push((x, y));
                    }
                }
            }
        }
        for (pairs, maybe) in [(certain, false), (possible, true)] {
            if pairs.is_empty() {
                continue;
            }
            let involved: BTreeSet<usize> = pairs.iter().flat_map(|&(x, y)| [x, y]).collect();
            let mut elements = vec![id(attribute)];
            elements.extend(
                rules.nodes[attribute]
                    .into
                    .iter()
                    .map(|&e| &rules.edges[e])
                    .filter(|e| e.kind == "writes" && involved.contains(&e.source))
                    .map(|e| e.id.clone()),
            );
            let names: Vec<String> = involved.iter().map(|&r| id(r)).collect();
            let mut text = format!("{} write {}", list(&names), id(attribute));
            if maybe {
                text = format!("possible conflict: {text}");
                if too_large {
                    text = format!(
                        "{text} (more causes than the limit of {limit} in some conditions)"
                    );
                }
            }
            let mut finding = Finding::new("conflict", elements, text);
            finding.possible = maybe;
            finding.pairs = pairs.iter().map(|&(x, y)| [id(x), id(y)]).collect();
            findings.push(finding);
        }
    }
    for (&attribute, a) in &attributes {
        if !a
            .readers
            .iter()
            .any(|&r| checkers.contains(&rules.nodes[r].kind.as_str()))
        {
            let text = format!(
                "{} is written and never read by a {}",
                id(attribute),
                checkers.join(" or ")
            );
            findings.push(Finding::new("unchecked", vec![id(attribute)], text));
        }
    }

    let mut next = vec![Vec::new(); rules.nodes.len()];
    for &(from, to) in triggers.keys() {
        next[from].push(to);
    }
    let found = cycles(&next);
    // The elements of every cycle from one pass over the attributes and one over the edges.
    let mut cycle_of = vec![None; rules.nodes.len()];
    for (c, members) in found.iter().enumerate() {
        for &rule in members {
            cycle_of[rule] = Some(c);
        }
    }
    let (mut written, mut read) = (BTreeSet::new(), BTreeSet::new());
    for (&attribute, a) in &attributes {
        written.extend(
            a.writers
                .iter()
                .filter_map(|&w| Some((cycle_of[w]?, attribute))),
        );
        read.extend(
            a.readers
                .iter()
                .filter_map(|&r| Some((cycle_of[r]?, attribute))),
        );
    }
    let mut edges = vec![Vec::new(); found.len()];
    for e in &rules.edges {
        let inside = match e.kind.as_str() {
            "writes" => cycle_of[e.source].filter(|&c| read.contains(&(c, e.target))),
            "reads" => cycle_of[e.target].filter(|&c| written.contains(&(c, e.source))),
            _ => None,
        };
        if let Some(c) = inside {
            edges[c].push(e.id.clone());
        }
    }
    for (cycle, edges) in found.into_iter().zip(edges) {
        let names: Vec<String> = cycle.iter().map(|&r| id(r)).collect();
        let text = match names.as_slice() {
            [only] => format!("{only} triggers itself"),
            _ => format!("{} trigger each other", list(&names)),
        };
        let mut elements = names;
        elements.extend(edges);
        findings.push(Finding::new("cycle", elements, text));
    }

    let triggers = triggers
        .into_iter()
        .map(|((from, to), shared)| Trigger {
            from: id(from),
            to: id(to),
            attributes: shared.into_iter().map(id).collect(),
        })
        .collect();
    Ok(RuleReport { triggers, findings })
}

fn list(names: &[String]) -> String {
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.concat(),
    }
}

/// The strongly connected components that hold a cycle (two nodes or more, or a node with an edge to itself), each
/// ascending, ordered by their first node. Tarjan's algorithm with a stack of its own.
fn cycles(next: &[Vec<usize>]) -> Vec<Vec<usize>> {
    const UNSEEN: usize = usize::MAX;
    let (mut index, mut low) = (vec![UNSEEN; next.len()], vec![0; next.len()]);
    let mut open = vec![false; next.len()];
    let (mut stack, mut out, mut count) = (Vec::new(), Vec::new(), 0);
    for root in 0..next.len() {
        if index[root] != UNSEEN {
            continue;
        }
        let mut calls = vec![(root, 0)];
        while let Some(&mut (n, ref mut at)) = calls.last_mut() {
            if *at == 0 && index[n] == UNSEEN {
                index[n] = count;
                low[n] = count;
                count += 1;
                stack.push(n);
                open[n] = true;
            }
            if let Some(&m) = next[n].get(*at) {
                *at += 1;
                if index[m] == UNSEEN {
                    calls.push((m, 0));
                } else if open[m] {
                    low[n] = low[n].min(index[m]);
                }
                continue;
            }
            calls.pop();
            if let Some(&(parent, _)) = calls.last() {
                low[parent] = low[parent].min(low[n]);
            }
            if low[n] == index[n] {
                let mut component = Vec::new();
                while let Some(m) = stack.pop() {
                    open[m] = false;
                    component.push(m);
                    if m == n {
                        break;
                    }
                }
                if component.len() > 1 || next[n].contains(&n) {
                    component.sort_unstable();
                    out.push(component);
                }
            }
        }
    }
    out.sort();
    out
}
