//! The decision table (#1006 part b).

use crate::graph::{Constraint, Rules};
use crate::{max_causes, refuse, Finding, Refusal, MAX_CELLS};
use arqlet_query::GraphStore;
use serde::{Deserialize, Serialize, Serializer};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct TableRequest {
    /// The reduced table of one effect: only the causes it depends on (worked back from it).
    pub effect: Option<String>,
    pub constraints: Vec<Constraint>,
    /// `None`: [`DEFAULT_MAX_CAUSES`](crate::DEFAULT_MAX_CAUSES).
    pub max_causes: Option<usize>,
}

/// A row of the table: a cause or an effect.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Item {
    pub id: String,
    pub label: String,
}

/// What a combination does to an effect: `true`, `false` or `"both"` in JSON (and null when no rule fires).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    Set,
    Cleared,
    Both,
}

impl Serialize for Setting {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Setting::Set => serializer.serialize_bool(true),
            Setting::Cleared => serializer.serialize_bool(false),
            Setting::Both => serializer.serialize_str("both"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Column {
    /// `K<n>`: the number of the combination among all of them, so that constraints do not renumber the columns.
    pub id: String,
    pub causes: BTreeMap<String, bool>,
    pub effects: BTreeMap<String, Option<Setting>>,
    /// The elements the combination lights: true causes and gates, set or cleared effects, and the edges that carry true.
    pub path: Vec<String>,
}

/// The input of the viewer's `decisionTable`, with the findings it marks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DecisionTable {
    pub causes: Vec<Item>,
    pub effects: Vec<Item>,
    pub columns: Vec<Column>,
    pub findings: Vec<Finding>,
}

/// The table of the combinations of the causes, with a finding for every column without an effect (`gap`) and every effect
/// that a column both sets and clears (`conflict`).
pub fn decision_table(
    store: &dyn GraphStore,
    request: &TableRequest,
) -> Result<DecisionTable, Refusal> {
    let limit = max_causes(request.max_causes)?;
    let rules = Rules::read(store, &request.constraints)?;
    let effects: Vec<usize> = match &request.effect {
        None => rules.of_kind("effect").collect(),
        Some(id) => match rules.of_kind("effect").find(|&n| rules.nodes[n].id == *id) {
            Some(n) => vec![n],
            None => return refuse("request", format!("`{id}` is not an effect")),
        },
    };
    let lit = rules.cone(&effects, false);
    let (cone, causes) = match request.effect {
        None => (
            vec![true; rules.nodes.len()],
            rules.of_kind("cause").collect::<Vec<_>>(),
        ),
        Some(_) => {
            let cone = rules.cone(&effects, true);
            let causes = rules.of_kind("cause").filter(|&c| cone[c]).collect();
            (cone, causes)
        }
    };
    if causes.len() > limit {
        return refuse(
            "limit",
            format!(
                "{} causes make 2^{} combinations; the limit is {limit} causes: ask for the reduced table of one `effect`, or raise `max_causes`",
                causes.len(),
                causes.len()
            ),
        );
    }
    // Every column holds a value per cause and effect: many effects make a large answer even with few causes.
    let cells = (causes.len() + effects.len()) << causes.len();
    if cells > MAX_CELLS {
        return refuse(
            "limit",
            format!("the table would have {cells} cells; the limit is {MAX_CELLS}: ask for the reduced table of one `effect`"),
        );
    }
    let lit_nodes: Vec<usize> = (0..rules.nodes.len()).filter(|&n| lit[n]).collect();
    let lit_gates: Vec<usize> = rules.of_kind("gate").filter(|&g| lit[g]).collect();
    let item = |&n: &usize| Item {
        id: rules.nodes[n].id.clone(),
        label: rules.nodes[n].label.clone(),
    };
    let id = |n: usize| rules.nodes[n].id.clone();
    let mut columns = Vec::new();
    let mut findings = Vec::new();
    rules.combinations(&causes, &cone, |k, values| {
        let column = format!("K{}", k + 1);
        let mut carrying = BTreeSet::new();
        let mut settings = BTreeMap::new();
        let mut unset = BTreeSet::new();
        for &effect in &effects {
            let (mut sets, mut clears) = (false, false);
            for &e in &rules.nodes[effect].into {
                let clearing = rules.edges[e].kind == "clears";
                let input = clearing || crate::graph::is_input(&rules.edges[e].kind);
                if input && rules.carries(e, values) {
                    carrying.insert(e);
                    clears |= clearing;
                    sets |= !clearing;
                }
            }
            let setting = match (sets, clears) {
                (true, true) => Some(Setting::Both),
                (true, false) => Some(Setting::Set),
                (false, true) => Some(Setting::Cleared),
                (false, false) => None,
            };
            if setting.is_none() {
                unset.insert(effect);
            }
            settings.insert(id(effect), setting);
        }
        for &gate in lit_gates.iter().filter(|&&g| values[g]) {
            carrying.extend(rules.inputs(gate).filter(|&e| rules.carries(e, values)));
        }
        // An effect is lit when a rule fires, a cause or gate when it is true.
        let path = lit_nodes
            .iter()
            .copied()
            .filter(|&n| match rules.nodes[n].kind.as_str() {
                "effect" => !unset.contains(&n),
                _ => values[n],
            })
            .map(id)
            .chain(carrying.iter().map(|&e| rules.edges[e].id.clone()))
            .collect();
        if !effects.is_empty() && settings.values().all(Option::is_none) {
            let held: Vec<&str> = causes
                .iter()
                .filter(|&&c| values[c])
                .map(|&c| rules.nodes[c].id.as_str())
                .collect();
            let when = if held.is_empty() {
                "no cause holds".to_string()
            } else {
                format!("the causes that hold are {}", held.join(", "))
            };
            findings.push(Finding::new(
                "gap",
                vec![column.clone()],
                format!("{column}: no effect when {when}"),
            ));
        }
        for &effect in &effects {
            let effect = id(effect);
            if settings[&effect] == Some(Setting::Both) {
                findings.push(Finding::new(
                    "conflict",
                    vec![column.clone(), effect.clone(), format!("{column}/{effect}")],
                    format!("{column}: {effect} is both set and cleared"),
                ));
            }
        }
        columns.push(Column {
            causes: causes.iter().map(|&c| (id(c), values[c])).collect(),
            effects: settings,
            path,
            id: column,
        });
        true
    });
    Ok(DecisionTable {
        causes: causes.iter().map(item).collect(),
        effects: effects.iter().map(item).collect(),
        columns,
        findings,
    })
}
