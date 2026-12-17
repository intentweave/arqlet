//! Provisional (#296, ADR 0034 section 17): the option `colorBy` of an overview and the purity of its clusters.
//!
//! `colorBy` gives every member a value of a second partition (the kind, the ancestor at a depth, the group of a membership
//! dimension) as an index into a table in byte order; a cluster has the most common value of its members. The purity of a
//! cluster is the share of that value among its members (those `naming` counts). Both are computed on the whole hierarchy, before a
//! node budget cuts it, and the cut answer takes the entries of the nodes it shows by id. Labels only: the clusters and their places
//! do not depend on the option, which is part of the result cache's key through the request's options and of no other key.
use super::naming::{self, Rule};
use arqlet_layout::overview::Hierarchy;
use arqlet_model::{Graph, Overview, OverviewColors, OverviewPurity};
use serde_json::Value;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A source of values as the request gives it.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Source {
    Kind,
    /// The ancestor (or the node itself) at this depth of the containment.
    Depth(usize),
    Dimension(String),
}

const REASON: &str =
    "Overview option colorBy must be \"kind\", \"depth:<k>\" or \"dimension:<id>\"";

/// Whether `options.purity` asks for the purity of the clusters under the naming rule's partition (without `colorBy`).
pub(super) fn purity_of(v: &Value) -> Result<bool, String> {
    match v["options"].get("purity") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err("Overview option purity must be true or false".into()),
    }
}

/// The text and the source `options.colorBy` gives, `None` when it is not there.
pub(super) fn source_of(v: &Value) -> Result<Option<(String, Source)>, String> {
    let Some(value) = v["options"].get("colorBy").filter(|c| !c.is_null()) else {
        return Ok(None);
    };
    let text = value.as_str().ok_or(REASON)?;
    let source = match text {
        "kind" => Ok(Source::Kind),
        _ => {
            if let Some(k) = text.strip_prefix("depth:") {
                let k = k
                    .parse::<usize>()
                    .ok()
                    .filter(|_| k.bytes().all(|b| b.is_ascii_digit()))
                    .ok_or(REASON)?;
                Ok(Source::Depth(k))
            } else if let Some(id) = text.strip_prefix("dimension:").filter(|id| !id.is_empty()) {
                Ok(Source::Dimension(id.into()))
            } else {
                Err(format!("{REASON}, not \"{text}\""))
            }
        }
    }?;
    Ok(Some((text.to_string(), source)))
}

/// What the answer's `colors` and `purity` are, for the nodes of the whole hierarchy.
pub(super) struct Colored {
    colors: Option<OverviewColors>,
    purity: Option<OverviewPurity>,
}

/// The value of source node `i`, per source.
fn values_of<'a>(
    source: &'a Graph,
    by: &Source,
    lens: Option<&naming::LensTree<'a>>,
) -> Result<Vec<Option<Cow<'a, str>>>, String> {
    let nodes = &source.nodes;
    Ok(match by {
        Source::Kind => nodes
            .iter()
            .map(|n| (!n.kind.is_empty()).then_some(Cow::Borrowed(n.kind.as_str())))
            .collect(),
        Source::Depth(k) if lens.is_some() => {
            // A lens of parent rows (#908): the depth in the lens's hierarchy, not in the graph's `parentId`.
            let lens = lens.expect("checked");
            (0..nodes.len())
                .map(|i| {
                    let mut chain = vec![i];
                    let mut at = i;
                    while let Some(p) = lens.parents.get(at).copied().flatten() {
                        if chain.len() > lens.parents.len() {
                            break;
                        }
                        chain.push(p);
                        at = p;
                    }
                    let depth = chain.len() - 1;
                    (*k <= depth)
                        .then(|| Cow::Borrowed(lens.grouped.node(chain[depth - k]).id.as_str()))
                })
                .collect()
        }
        Source::Depth(k) => {
            let by_id = naming::id_index(source);
            (0..nodes.len())
                .map(|i| {
                    // The chain from the node up; a walk longer than the graph is a cycle of `parentId`.
                    let mut chain = vec![nodes[i].id.as_str()];
                    let mut at = i;
                    while let Some(&p) = nodes[at].parent_id.as_deref().and_then(|p| by_id.get(p)) {
                        if chain.len() > nodes.len() {
                            break;
                        }
                        chain.push(nodes[p].id.as_str());
                        at = p;
                    }
                    let depth = chain.len() - 1;
                    (*k <= depth).then(|| Cow::Borrowed(chain[depth - k]))
                })
                .collect()
        }
        Source::Dimension(id) => {
            let dimension = source.memberships.dimension(id).ok_or_else(|| {
                format!(
                    "Overview option colorBy dimension:{id} is not declared in the graph's memberships"
                )
            })?;
            // The first declared group that lists a node.
            let mut group: HashMap<&str, &str> = HashMap::new();
            for g in &dimension.groups {
                for m in &g.members {
                    group.entry(m.as_str()).or_insert(g.id.as_str());
                }
            }
            nodes
                .iter()
                .map(|n| group.get(n.id.as_str()).map(|g| Cow::Borrowed(*g)))
                .collect()
        }
    })
}

/// The colours and the purity of an overview of `source` on the hierarchy `h` (before any cut): `None` when the request asks for
/// neither (no `colorBy`, and no `naming` rule that is a partition).
pub(super) fn of<'a>(
    v: &Value,
    h: &Hierarchy,
    source: &'a Graph,
    lens: Option<&naming::LensTree<'a>>,
) -> Result<Option<Colored>, String> {
    let by = source_of(v)?;
    let rule = naming::rule_of(v)?.filter(|r| !matches!(r, Rule::HubsExcluded));
    let asked = purity_of(v)?;
    if asked && by.is_none() && rule.is_none() {
        return Err("Overview option purity needs colorBy, or a naming rule that is a partition (\"parent\" or \"property:<key>\")".into());
    }
    let (text, values): (String, Vec<Option<Cow<str>>>) = match (&by, &rule) {
        (Some((text, by)), _) => (text.clone(), values_of(source, by, lens)?),
        (None, Some(rule)) if asked => {
            let by_id = naming::id_index(source);
            let text = match rule {
                Rule::Property(key) => format!("naming:property:{key}"),
                _ => "naming:parent".to_string(),
            };
            (
                text,
                (0..source.nodes.len())
                    .map(|i| naming::value_of(rule, source, &by_id, i, lens).map(Cow::Owned))
                    .collect(),
            )
        }
        _ => return Ok(None),
    };
    // The hierarchy's real nodes are the graph's, then the groups and references a lens added.
    debug_assert!(values.len() <= h.real);
    // The table in byte order, so that an index orders as its text does (a tie goes to the smaller index).
    let table: BTreeSet<&str> = values.iter().flatten().map(|c| c.as_ref()).collect();
    let table: Vec<&str> = table.into_iter().collect();
    let at: HashMap<&str, i64> = table
        .iter()
        .enumerate()
        .map(|(i, t)| (*t, i as i64))
        .collect();
    let known = values.len().min(h.real);
    let mut color: Vec<i64> = (0..h.ids.len())
        .map(|i| {
            if i < known {
                values[i].as_deref().map_or(-1, |t| at[t])
            } else {
                -1
            }
        })
        .collect();
    let mut share = vec![-1.; h.ids.len()];
    for c in h.real..h.ids.len() {
        // The members `naming` counts: the real nodes below the cluster, through nested clusters.
        let mut members = 0u64;
        let mut count: BTreeMap<i64, u64> = BTreeMap::new();
        let mut stack = vec![c];
        while let Some(x) = stack.pop() {
            for &child in &h.children[x] {
                if child < h.real {
                    members += 1;
                    if color[child] >= 0 {
                        *count.entry(color[child]).or_default() += 1;
                    }
                } else {
                    stack.push(child);
                }
            }
        }
        // The most common value; the smaller index (text) wins a tie.
        let best = count
            .iter()
            .fold(None, |best: Option<(i64, u64)>, (&value, &n)| {
                best.filter(|b| b.1 >= n).or(Some((value, n)))
            });
        if let Some((value, n)) = best {
            color[c] = value;
            share[c] = super::round(n as f64 / members as f64);
        } else if members > 0 {
            share[c] = 0.;
        }
    }
    Ok(Some(Colored {
        colors: by.is_some().then(|| OverviewColors {
            source: text.clone(),
            values: table.iter().map(|t| t.to_string()).collect(),
            color,
        }),
        purity: Some(OverviewPurity {
            source: text,
            share,
        }),
    }))
}

impl Colored {
    /// Puts the colours and the purity in the answer `o`. `h` is the hierarchy it was laid out from. With a `cut` the answer holds
    /// some of its nodes: their entries are taken by id, and a node `h` has not (the container that gathers the roots a budget left
    /// out) has none.
    pub(super) fn place(self, o: &mut Overview, h: &Hierarchy, cut: bool) {
        let at: Option<Vec<Option<usize>>> = cut.then(|| {
            let index: HashMap<&str, usize> = h
                .ids
                .iter()
                .enumerate()
                .map(|(i, id)| (id.as_str(), i))
                .collect();
            o.ids
                .iter()
                .map(|id| index.get(id.as_str()).copied())
                .collect()
        });
        fn pick<T: Copy>(all: Vec<T>, at: &Option<Vec<Option<usize>>>, none: T) -> Vec<T> {
            match at {
                None => all,
                Some(at) => at.iter().map(|i| i.map_or(none, |i| all[i])).collect(),
            }
        }
        o.colors = self.colors.map(|c| {
            let color = pick(c.color, &at, -1);
            if at.is_none() {
                return OverviewColors { color, ..c };
            }
            // A cut answer's table holds the values its shown nodes use, in byte order (the indices ascend with the text).
            let used: std::collections::BTreeSet<i64> =
                color.iter().copied().filter(|&c| c >= 0).collect();
            let renumber: HashMap<i64, i64> = used
                .iter()
                .enumerate()
                .map(|(n, &u)| (u, n as i64))
                .collect();
            OverviewColors {
                source: c.source,
                values: used.iter().map(|&u| c.values[u as usize].clone()).collect(),
                color: color
                    .iter()
                    .map(|c| renumber.get(c).copied().unwrap_or(-1))
                    .collect(),
            }
        });
        o.purity = self.purity.map(|p| OverviewPurity {
            share: pick(p.share, &at, -1.),
            ..p
        });
    }
}
