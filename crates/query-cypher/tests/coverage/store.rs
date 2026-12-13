//! The stores of the coverage tests: an in-memory graph with adjacency lists and the seeks of a real store (id, label), so that
//! the plan a query takes here is the plan it takes on a graph of the model. Small random graphs for the results, and a
//! synthetic graph for the cliff check.

use arqlet_query::{Direction, EdgeId, EdgeRef, GraphStore, NodeId, Value};

/// A small deterministic generator (xorshift): the same sequence on every platform.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

pub struct MemStore {
    pub labels: Vec<&'static str>,
    pub w: Vec<i64>,
    /// source, target, type
    pub edges: Vec<(u32, u32, &'static str)>,
    out: Vec<Vec<EdgeRef>>,
    inn: Vec<Vec<EdgeRef>>,
    both: Vec<Vec<EdgeRef>>,
    by_label: Vec<(&'static str, Vec<NodeId>)>,
}

impl MemStore {
    pub fn new(
        labels: Vec<&'static str>,
        w: Vec<i64>,
        edges: Vec<(u32, u32, &'static str)>,
    ) -> MemStore {
        let n = labels.len();
        let mut out = vec![Vec::new(); n];
        let mut inn = vec![Vec::new(); n];
        let mut both = vec![Vec::new(); n];
        for (i, (s, t, _)) in edges.iter().enumerate() {
            let edge = EdgeId(i as u32);
            out[*s as usize].push(EdgeRef {
                edge,
                other: NodeId(*t),
            });
            inn[*t as usize].push(EdgeRef {
                edge,
                other: NodeId(*s),
            });
            both[*s as usize].push(EdgeRef {
                edge,
                other: NodeId(*t),
            });
            if s != t {
                both[*t as usize].push(EdgeRef {
                    edge,
                    other: NodeId(*s),
                });
            }
        }
        let mut by_label: Vec<(&'static str, Vec<NodeId>)> = Vec::new();
        for (i, l) in labels.iter().enumerate() {
            match by_label.iter_mut().find(|(k, _)| k == l) {
                Some((_, v)) => v.push(NodeId(i as u32)),
                None => by_label.push((l, vec![NodeId(i as u32)])),
            }
        }
        MemStore {
            labels,
            w,
            edges,
            out,
            inn,
            both,
            by_label,
        }
    }

    /// A small random graph (5 to 8 nodes, about twice as many edges): self-loops, parallel edges and cycles occur.
    pub fn small(seed: u64) -> MemStore {
        let mut rng = Rng::new(seed);
        let n = 5 + rng.below(4) as usize;
        let m = n + rng.below(n as u64 + 4) as usize;
        let labels = (0..n)
            .map(|_| if rng.below(2) == 0 { "A" } else { "B" })
            .collect();
        let w = (0..n).map(|_| rng.below(3) as i64).collect();
        let edges = (0..m)
            .map(|_| {
                (
                    rng.below(n as u64) as u32,
                    rng.below(n as u64) as u32,
                    if rng.below(3) == 0 { "L" } else { "K" },
                )
            })
            .collect();
        MemStore::new(labels, w, edges)
    }

    /// The graph of the cliff check: `n` nodes in components of `COMPONENT` nodes, every node with two out-edges into its own
    /// component (types `K` and `L`). A search from one node meets at most one component, so the work a linear shape does
    /// per node is a constant, and the steps of the whole graph grow in proportion to `n`.
    pub fn components(n: usize) -> MemStore {
        const COMPONENT: usize = 20;
        let mut rng = Rng::new(7);
        let labels = (0..n).map(|i| if i % 3 == 1 { "B" } else { "A" }).collect();
        let w = (0..n).map(|i| (i % 3) as i64).collect();
        let mut edges = Vec::with_capacity(2 * n);
        for i in 0..n {
            let base = i / COMPONENT * COMPONENT;
            let size = COMPONENT.min(n - base) as u64;
            for _ in 0..2 {
                let t = base as u64 + rng.below(size);
                edges.push((
                    i as u32,
                    t as u32,
                    if rng.below(3) == 0 { "L" } else { "K" },
                ));
            }
        }
        MemStore::new(labels, w, edges)
    }
}

impl GraphStore for MemStore {
    fn node_count(&self) -> usize {
        self.labels.len()
    }
    fn node_label(&self, n: NodeId) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::from(self.labels[n.0 as usize])
    }
    fn node_property(&self, n: NodeId, key: &str) -> Value {
        match key {
            "id" => Value::String(format!("n{}", n.0)),
            "w" => Value::Int(self.w[n.0 as usize]),
            _ => Value::Null,
        }
    }
    fn edge_count(&self) -> usize {
        self.edges.len()
    }
    fn edge_type(&self, e: EdgeId) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::from(self.edges[e.0 as usize].2)
    }
    fn edge_property(&self, e: EdgeId, key: &str) -> Value {
        match key {
            "id" => Value::String(format!("e{}", e.0)),
            "w" => Value::Int(i64::from(e.0 % 3)),
            _ => Value::Null,
        }
    }
    fn edges_of(&self, node: NodeId, direction: Direction) -> Vec<EdgeRef> {
        let i = node.0 as usize;
        match direction {
            Direction::Out => self.out[i].clone(),
            Direction::In => self.inn[i].clone(),
            Direction::Both => self.both[i].clone(),
        }
    }
    fn nodes_by_id(&self, id: &str) -> Option<Vec<NodeId>> {
        let Some(k) = id.strip_prefix('n').and_then(|k| k.parse::<u32>().ok()) else {
            return Some(Vec::new());
        };
        // The canonical spelling only: "n01" is no id.
        if format!("n{k}") != id || k as usize >= self.labels.len() {
            return Some(Vec::new());
        }
        Some(vec![NodeId(k)])
    }
    fn nodes_labelled(&self, label: &str) -> Option<Vec<NodeId>> {
        Some(
            self.by_label
                .iter()
                .find(|(l, _)| *l == label)
                .map(|(_, v)| v.clone())
                .unwrap_or_default(),
        )
    }
    fn property_reads_cleanly(&self, _key: &str) -> bool {
        true
    }
}
