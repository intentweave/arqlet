//! Provisional (#1203, part (b) of #1006 and #1008): the evaluation of rules that a graph holds, over any
//! [`GraphStore`](arqlet_query::GraphStore). Pure and synchronous; no layout, no engine.
//!
//! - [`decision_table`]: causes, gates and effects as a table of the combinations of the causes, with gaps and conflicts.
//! - [`rule_dependencies`]: which rule triggers which, the cycles of that relation, attributes written by several rules
//!   under conditions that can hold together, and attributes that are written and never read.
//!
//! The graph (node `kind`s and edge `kind`s; other kinds are not looked at):
//! - Logic: nodes `cause` and `gate` (the operator is the property `op`, else the label: `AND`, `OR`, `NOT`, or `∧ ∨ ¬`),
//!   edges `flow` and `negated` (the input is negated) into a gate.
//! - Decision table: nodes `effect`; every edge into an effect is one rule: `flow` and `negated` set the effect, `clears`
//!   sets it to false.
//! - Rule dependencies: nodes `rule`; `writes` goes from a rule to an attribute, `reads` from an attribute to what reads it.
//!   A rule's condition, if it is given as data, is its one incoming `flow` or `negated` edge from a cause or gate.
//!
//! Every list is in the order of the store (nodes and edges), so an answer depends on nothing but the graph and the request.
//! Findings have the shape of the viewer's findings overlay (`{kind, elements, text}`).
#![forbid(unsafe_code)]

mod decision_table;
mod graph;
mod rules;

pub use decision_table::{decision_table, Column, DecisionTable, Item, Setting, TableRequest};
pub use graph::{Constraint, ConstraintType};
pub use rules::{rule_dependencies, RuleReport, RulesRequest, Trigger};

use serde::Serialize;

/// The causes of one table, or of one pair of rules, unless the request says otherwise.
pub const DEFAULT_MAX_CAUSES: usize = 12;
/// The most causes a request may ask for: 65 536 combinations.
pub const MAX_CAUSES: usize = 16;
/// The most cells (columns times causes and effects) of a table.
pub const MAX_CELLS: usize = 1 << 21;
/// The trigger relations, and the pairs of rules that write one attribute, unless the request says otherwise.
pub const DEFAULT_MAX_PAIRS: usize = 10_000;

/// Something found, in the shape of the viewer's findings overlay (`findings.js`, `cause-effect.js`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Finding {
    /// `gap`, `conflict`, `unchecked` or `cycle`.
    pub kind: &'static str,
    /// Node and edge ids; for a table, column ids, effect ids and `column/effect`.
    pub elements: Vec<String>,
    pub text: String,
    /// A conflict that could not be decided: a condition is not given as data, or has too many causes.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub possible: bool,
    /// The pairs of rules of a write conflict.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pairs: Vec<[String; 2]>,
}

impl Finding {
    fn new(kind: &'static str, elements: Vec<String>, text: String) -> Finding {
        Finding {
            kind,
            elements,
            text,
            possible: false,
            pairs: Vec::new(),
        }
    }
}

/// Why there is no answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Refusal {
    /// `limit` (too large), `graph` (not a rule graph) or `request`.
    pub code: &'static str,
    pub message: String,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for Refusal {}

fn refuse<T>(code: &'static str, message: impl Into<String>) -> Result<T, Refusal> {
    Err(Refusal {
        code,
        message: message.into(),
    })
}

fn max_causes(asked: Option<usize>) -> Result<usize, Refusal> {
    match asked {
        Some(n) if n > MAX_CAUSES => refuse(
            "request",
            format!("`max_causes` is {n}; it can be at most {MAX_CAUSES}"),
        ),
        other => Ok(other.unwrap_or(DEFAULT_MAX_CAUSES)),
    }
}
