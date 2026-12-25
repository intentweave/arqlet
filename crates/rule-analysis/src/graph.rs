//! The graph read once from the store, and the logic of its causes and gates.

use crate::{refuse, Refusal};
use arqlet_query::{Direction, GraphStore, NodeId, Value};
use serde::Deserialize;

/// A constraint between causes, as the cause-effect graph draws it (`cause-effect.js`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub enum ConstraintType {
    /// Exclusive: at most one holds.
    E,
    /// Inclusive: at least one holds.
    I,
    /// One and only one holds.
    O,
    /// The first member requires all the others.
    R,
    /// Masks between effects: not evaluated, refused.
    M,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Constraint {
    #[serde(rename = "type")]
    pub kind: ConstraintType,
    pub members: Vec<String>,
}

pub(crate) struct Node {
    pub id: String,
    pub kind: String,
    pub label: String,
    /// The edges that end here, in edge order.
    pub into: Vec<usize>,
}

pub(crate) struct Edge {
    pub id: String,
    pub kind: String,
    pub source: usize,
    pub target: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Op {
    And,
    Or,
    Not,
}

/// The nodes and edges of the store, in its order.
pub(crate) struct Rules {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    /// The gates, inputs before the gates that use them.
    gates: Vec<(usize, Op)>,
    constraints: Vec<(ConstraintType, Vec<usize>)>,
}

fn text(value: Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s),
        _ => None,
    }
}

/// An edge that carries the value of a cause or gate.
pub(crate) fn is_input(kind: &str) -> bool {
    kind == "flow" || kind == "negated"
}

impl Rules {
    pub fn read(store: &dyn GraphStore, constraints: &[Constraint]) -> Result<Rules, Refusal> {
        let mut nodes = Vec::with_capacity(store.node_count());
        let mut found = Vec::with_capacity(store.edge_count());
        for n in 0..store.node_count() {
            let node = NodeId(n as u32);
            let Some(id) = text(store.node_property(node, "id")) else {
                return refuse("graph", format!("node {n} has no string id"));
            };
            if store.open_end(node, Direction::In) || store.open_end(node, Direction::Out) {
                return refuse(
                    "graph",
                    format!("`{id}` has edges that are not loaded: the analysis needs the whole rule graph"),
                );
            }
            for edge in store.edges_of(node, Direction::In) {
                found.push((edge.edge, edge.other.0 as usize, n));
            }
            nodes.push(Node {
                id,
                kind: store.node_label(node).into_owned(),
                label: text(store.node_property(node, "label")).unwrap_or_default(),
                into: Vec::new(),
            });
        }
        found.sort_by_key(|&(edge, ..)| edge.0);
        let mut edges = Vec::with_capacity(found.len());
        for (edge, source, target) in found {
            let Some(id) = text(store.edge_property(edge, "id")) else {
                return refuse("graph", format!("edge {} has no string id", edge.0));
            };
            nodes[target].into.push(edges.len());
            edges.push(Edge {
                id,
                kind: store.edge_type(edge).into_owned(),
                source,
                target,
            });
        }
        let mut rules = Rules {
            nodes,
            edges,
            gates: Vec::new(),
            constraints: Vec::new(),
        };
        rules.check_inputs()?;
        rules.order_gates(store)?;
        rules.resolve(constraints)?;
        Ok(rules)
    }

    pub fn of_kind<'a>(&'a self, kind: &'a str) -> impl Iterator<Item = usize> + 'a {
        (0..self.nodes.len()).filter(move |&n| self.nodes[n].kind == kind)
    }

    fn check_inputs(&self) -> Result<(), Refusal> {
        for e in &self.edges {
            let (source, target) = (&self.nodes[e.source], &self.nodes[e.target]);
            let logic = is_input(&e.kind) || e.kind == "clears";
            let message = match target.kind.as_str() {
                "cause" if logic => format!(
                    "`{}` ends at `{}`, a cause: a cause is an input",
                    e.id, target.id
                ),
                "gate" if e.kind == "clears" => {
                    format!("`{}`: `clears` can only end at an effect", e.id)
                }
                "gate" | "effect" | "rule"
                    if logic && !matches!(source.kind.as_str(), "cause" | "gate") =>
                {
                    format!(
                        "`{}` starts at `{}`, which is neither a cause nor a gate",
                        e.id, source.id
                    )
                }
                _ => continue,
            };
            return refuse("graph", message);
        }
        Ok(())
    }

    /// Checks every gate and orders them by their inputs (depth first with a stack of its own); a cycle is refused.
    fn order_gates(&mut self, store: &dyn GraphStore) -> Result<(), Refusal> {
        let mut ops = vec![None; self.nodes.len()];
        for n in self.of_kind("gate") {
            let node = &self.nodes[n];
            let name =
                text(store.node_property(NodeId(n as u32), "op")).unwrap_or(node.label.clone());
            let op = match name.to_ascii_lowercase().as_str() {
                "and" | "∧" => Op::And,
                "or" | "∨" => Op::Or,
                "not" | "¬" => Op::Not,
                _ => {
                    return refuse(
                        "graph",
                        format!("gate `{}`: `{name}` is not AND, OR or NOT", node.id),
                    )
                }
            };
            let inputs = self.inputs(n).count();
            if inputs == 0 {
                return refuse("graph", format!("gate `{}` has no input", node.id));
            }
            if op == Op::Not && inputs != 1 {
                return refuse(
                    "graph",
                    format!(
                        "gate `{}`: NOT takes exactly one input, it has {inputs}",
                        node.id
                    ),
                );
            }
            ops[n] = Some(op);
        }
        // 0: not seen, 1: on the path, 2: done.
        let mut state = vec![0u8; self.nodes.len()];
        let mut order = Vec::new();
        for start in 0..self.nodes.len() {
            let mut stack = vec![start];
            while let Some(&n) = stack.last() {
                let Some(op) = ops[n] else {
                    stack.pop();
                    continue;
                };
                match state[n] {
                    0 => {
                        state[n] = 1;
                        for e in self.inputs(n) {
                            let source = self.edges[e].source;
                            if state[source] == 1 {
                                return refuse(
                                    "graph",
                                    format!(
                                        "the gates have a cycle through `{}`",
                                        self.nodes[source].id
                                    ),
                                );
                            }
                            stack.push(source);
                        }
                    }
                    1 => {
                        state[n] = 2;
                        order.push((n, op));
                        stack.pop();
                    }
                    _ => {
                        stack.pop();
                    }
                }
            }
        }
        self.gates = order;
        Ok(())
    }

    fn resolve(&mut self, constraints: &[Constraint]) -> Result<(), Refusal> {
        if constraints.is_empty() {
            return Ok(());
        }
        let causes: std::collections::BTreeMap<&str, usize> = self
            .of_kind("cause")
            .map(|n| (self.nodes[n].id.as_str(), n))
            .collect();
        let mut out = Vec::new();
        for c in constraints {
            if c.kind == ConstraintType::M {
                return refuse("request", "constraint M masks effects and is not evaluated");
            }
            if c.members.len() < 2 {
                return refuse("request", "a constraint needs at least two members");
            }
            let members = c
                .members
                .iter()
                .map(|m| match causes.get(m.as_str()) {
                    Some(&n) => Ok(n),
                    None => refuse("request", format!("constraint member `{m}` is not a cause")),
                })
                .collect::<Result<_, _>>()?;
            out.push((c.kind, members));
        }
        self.constraints = out;
        Ok(())
    }

    /// The `flow` and `negated` edges into a node.
    pub fn inputs(&self, n: usize) -> impl Iterator<Item = usize> + '_ {
        self.nodes[n]
            .into
            .iter()
            .copied()
            .filter(|&e| is_input(&self.edges[e].kind))
    }

    /// Whether the edge carries true: its source's value, negated for `negated`.
    pub fn carries(&self, e: usize, values: &[bool]) -> bool {
        let edge = &self.edges[e];
        values[edge.source] != (edge.kind == "negated")
    }

    /// The nodes the `roots` depend on, the roots included; with `linked` also the causes that share a constraint.
    pub fn cone(&self, roots: &[usize], linked: bool) -> Vec<bool> {
        let mut seen = vec![false; self.nodes.len()];
        let mut todo = roots.to_vec();
        while let Some(n) = todo.pop() {
            if std::mem::replace(&mut seen[n], true) {
                continue;
            }
            if self.nodes[n].kind != "cause" {
                todo.extend(
                    self.nodes[n]
                        .into
                        .iter()
                        .map(|&e| &self.edges[e])
                        .filter(|e| is_input(&e.kind) || e.kind == "clears")
                        .map(|e| e.source),
                );
            } else if linked {
                for (_, members) in &self.constraints {
                    if members.contains(&n) {
                        todo.extend(members);
                    }
                }
            }
        }
        seen
    }

    /// Calls `visit(k, values)` for every combination of `causes` that the constraints allow: `k` counts all combinations
    /// from 0, the first cause is its highest bit, and `values` holds every cause and gate of the cone, by node. Stops when
    /// `visit` returns false.
    pub fn combinations(
        &self,
        causes: &[usize],
        cone: &[bool],
        mut visit: impl FnMut(usize, &[bool]) -> bool,
    ) {
        let gates: Vec<(usize, Op)> = self
            .gates
            .iter()
            .copied()
            .filter(|&(n, _)| cone[n])
            .collect();
        let mut values = vec![false; self.nodes.len()];
        for k in 0..1usize << causes.len() {
            for (i, &c) in causes.iter().enumerate() {
                values[c] = k >> (causes.len() - 1 - i) & 1 == 1;
            }
            // A constraint counts when all of its members are among the causes (the cone is closed under them).
            let allowed = self.constraints.iter().all(|(kind, members)| {
                if !members.iter().all(|&m| cone[m]) {
                    return true;
                }
                let holding = members.iter().filter(|&&m| values[m]).count();
                match kind {
                    ConstraintType::E => holding <= 1,
                    ConstraintType::I => holding >= 1,
                    ConstraintType::O => holding == 1,
                    ConstraintType::R => {
                        !values[members[0]] || members[1..].iter().all(|&m| values[m])
                    }
                    ConstraintType::M => true,
                }
            });
            if !allowed {
                continue;
            }
            for &(n, op) in &gates {
                let mut inputs = self.inputs(n).map(|e| self.carries(e, &values));
                let value = match op {
                    Op::And => inputs.all(|v| v),
                    Op::Or => inputs.any(|v| v),
                    Op::Not => !inputs.any(|v| v),
                };
                values[n] = value;
            }
            if !visit(k, &values) {
                return;
            }
        }
    }
}
