//! Provisional (#929): a graph from columns. A Rust host that has its nodes and edges as arrays builds the `Graph` from them
//! directly, without a `serde_json::Value` per node. The graph is the one the JSON of the same lists reads as.
use crate::{Edge, EdgePorts, Graph, Node, Port};

/// Provisional (#929): the columns of a graph. Each node column has one entry per node and each edge column one per edge; the
/// strings may be `&str`, `String` or anything else that is `AsRef<str>`. `parents` and `targets` are `None` for a node at the
/// top level and for an unresolved edge. `edge_weights` may be left empty (no edge has a weight). Ports and edge ports are
/// few and come as the rows they are. Every other field of the graph (directions, routing, buses, memberships) is its default:
/// set it on the graph afterwards.
#[derive(Clone, Copy, Debug)]
pub struct GraphColumns<'a, S: AsRef<str> = &'a str> {
    pub node_ids: &'a [S],
    pub node_kinds: &'a [S],
    pub node_labels: &'a [S],
    pub node_parents: &'a [Option<S>],
    pub edge_ids: &'a [S],
    pub edge_kinds: &'a [S],
    pub edge_sources: &'a [S],
    pub edge_targets: &'a [Option<S>],
    pub edge_weights: &'a [Option<u32>],
}

impl<S: AsRef<str>> Default for GraphColumns<'_, S> {
    fn default() -> Self {
        GraphColumns {
            node_ids: &[],
            node_kinds: &[],
            node_labels: &[],
            node_parents: &[],
            edge_ids: &[],
            edge_kinds: &[],
            edge_sources: &[],
            edge_targets: &[],
            edge_weights: &[],
        }
    }
}

fn same_length(name: &str, len: usize, expected: usize, of: &str) -> Result<(), String> {
    if len == expected {
        Ok(())
    } else {
        Err(format!(
            "column {name} has {len} entries, the {of} have {expected}"
        ))
    }
}

impl Graph {
    /// Provisional (#929): the graph of `columns`, with `ports` and `edge_ports` as given. Refused when a column's length is not
    /// the number of nodes (`node_ids`) or of edges (`edge_ids`), naming the column. Duplicate ids and unknown ends are kept as
    /// they are, as the JSON reading keeps them.
    pub fn from_columns<S: AsRef<str>>(
        columns: GraphColumns<'_, S>,
        ports: Vec<Port>,
        edge_ports: Vec<EdgePorts>,
    ) -> Result<Graph, String> {
        let nodes = columns.node_ids.len();
        for (name, len) in [
            ("node_kinds", columns.node_kinds.len()),
            ("node_labels", columns.node_labels.len()),
            ("node_parents", columns.node_parents.len()),
        ] {
            same_length(name, len, nodes, "node ids")?;
        }
        let edges = columns.edge_ids.len();
        for (name, len) in [
            ("edge_kinds", columns.edge_kinds.len()),
            ("edge_sources", columns.edge_sources.len()),
            ("edge_targets", columns.edge_targets.len()),
        ] {
            same_length(name, len, edges, "edge ids")?;
        }
        if !columns.edge_weights.is_empty() {
            same_length(
                "edge_weights",
                columns.edge_weights.len(),
                edges,
                "edge ids",
            )?;
        }
        let own = |s: &S| s.as_ref().to_owned();
        let node_list: Vec<Node> = (0..nodes)
            .map(|i| Node {
                id: own(&columns.node_ids[i]),
                kind: own(&columns.node_kinds[i]),
                label: own(&columns.node_labels[i]),
                parent_id: columns.node_parents[i].as_ref().map(own),
                shape: Default::default(),
                apex: Default::default(),
                points: None,
            })
            .collect();
        let edge_list: Vec<Edge> = (0..edges)
            .map(|i| Edge {
                id: own(&columns.edge_ids[i]),
                kind: own(&columns.edge_kinds[i]),
                source: own(&columns.edge_sources[i]),
                target: columns.edge_targets[i].as_ref().map(own),
                weight: columns.edge_weights.get(i).copied().flatten(),
            })
            .collect();
        Ok(Graph {
            default_direction: Default::default(),
            container_directions: Default::default(),
            default_strategy: Default::default(),
            container_strategies: Default::default(),
            default_routing: None,
            container_routing: Default::default(),
            ports,
            edge_ports,
            nodes: node_list.into(),
            edges: edge_list.into(),
            buses: Vec::new(),
            memberships: Default::default(),
        })
    }
}
