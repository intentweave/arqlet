//! Provisional (#490): the node budget of the `overview` operation (`nodeBudget`, `expand`). The layout runs on the nodes the budget
//! shows (`arqlet_layout::overview::cut`): a collapsed container is one disc whose radius is what its content would need, and
//! nothing below it is arranged. The answer holds the shown nodes only and says what it left out (`Overview::cut`).
use super::Places;
use arqlet_layout::overview::{
    self, cut::Cut, Container, Hierarchy, OverviewHints, OverviewOptions,
};
use arqlet_model::{Overview, OverviewCut, OverviewReferences};
use serde_json::Value;
use std::collections::HashMap;

/// A request's budget and the containers it opens.
pub(super) struct CutRequest {
    budget: usize,
    expand: Vec<String>,
}

/// The node budget of a request, if it has one. Fields the cut answer cannot keep consistent are refused, not ignored.
pub(super) fn request_of(v: &Value) -> Result<Option<CutRequest>, String> {
    let expand = match v.get("expand") {
        None | Some(Value::Null) => None,
        Some(Value::Array(ids)) => Some(
            ids.iter()
                .map(|id| {
                    id.as_str()
                        .map(String::from)
                        .ok_or("Overview expand must be a list of node ids")
                })
                .collect::<Result<Vec<_>, _>>()?,
        ),
        Some(_) => return Err("Overview expand must be a list of node ids".into()),
    };
    let budget = match v.get("nodeBudget") {
        None | Some(Value::Null) => {
            return if expand.is_some() {
                Err("Overview expand needs a nodeBudget".into())
            } else {
                Ok(None)
            }
        }
        Some(b) => b
            .as_u64()
            .filter(|b| *b >= 1)
            .ok_or("Overview nodeBudget must be a number of nodes >= 1")?
            .min(usize::MAX as u64) as usize,
    };
    for key in [
        "workBudget",
        "overBudget",
        "containerStats",
        "edgeIds",
        "shownBy",
    ] {
        if v.get(key)
            .is_some_and(|x| !x.is_null() && x != &Value::Bool(false))
        {
            return Err(format!(
                "Overview nodeBudget does not combine with {key}: a cut answer holds the shown nodes only"
            ));
        }
    }
    if v["options"]
        .get("busRows")
        .is_some_and(|b| b == &Value::Bool(true))
    {
        return Err("Overview nodeBudget does not combine with busRows".into());
    }
    if let Some(start) = v.get("start").filter(|s| s.is_object()) {
        if start.get("fill").is_some() || start.get("fillTop").is_some() {
            return Err("Overview nodeBudget does not combine with start.fill".into());
        }
    }
    Ok(Some(CutRequest {
        budget,
        expand: expand.unwrap_or_default(),
    }))
}

impl CutRequest {
    /// With more roots than the budget: the hierarchy with the largest ones kept and the others in `cut:rest` (unless the
    /// request opens that container, which shows every root).
    pub(super) fn wrapped(&self, h: &Hierarchy) -> Option<Hierarchy> {
        if self.expand.iter().any(|id| id == overview::cut::REST_ID) || h.roots.len() <= self.budget
        {
            return None;
        }
        overview::cut::wrap_roots(h, self.budget.saturating_sub(1))
    }

    /// What the budget shows of `h`; sets the radius of every collapsed container in `hints` (what its content would need,
    /// unless the request gave one), so the arrangement above it leaves room for it.
    pub(super) fn plan(
        self,
        h: &Hierarchy,
        options: &OverviewOptions,
        hints: &mut OverviewHints,
    ) -> Plan {
        let index: HashMap<&str, usize> = if self.expand.is_empty() {
            HashMap::new()
        } else {
            h.ids
                .iter()
                .enumerate()
                .map(|(i, id)| (id.as_str(), i))
                .collect()
        };
        let mut forced = Vec::new();
        let mut ignored = Vec::new();
        for id in &self.expand {
            match index.get(id.as_str()) {
                Some(&i) if !h.children[i].is_empty() => forced.push(i),
                // The container of the roots a budget gathered is opened by not gathering them (`wrapped`).
                None if id == overview::cut::REST_ID => {}
                _ => ignored.push(id.clone()),
            }
        }
        let cut = overview::cut::cut(h, self.budget, &forced);
        for i in 0..h.ids.len() {
            if cut.shown[i] && !cut.open[i] && !h.children[i].is_empty() {
                // The disc its content would fill: the area of `below` discs, packed at about 0.6.
                let r = (options.node_radius + options.gap / 2.)
                    * ((f64::from(cut.below[i]) + 1.) / 0.6).sqrt();
                hints.radius.entry(i).or_insert(r.max(options.node_radius));
            }
        }
        let rest = (h.ids.len() > h.real && h.ids[h.ids.len() - 1] == overview::cut::REST_ID)
            .then(|| h.ids.len() - 1);
        Plan {
            budget: self.budget,
            cut,
            ignored,
            rest,
        }
    }
}

/// The nodes a request shows, and what it left out.
pub(super) struct Plan {
    budget: usize,
    cut: Cut,
    ignored: Vec<String>,
    rest: Option<usize>,
}

impl Plan {
    /// Whether the arrangement of a container is needed (the root always is).
    pub(super) fn arranges(&self, container: Container) -> bool {
        match container {
            Container::Root => true,
            Container::Node(i) => self.cut.open[i],
        }
    }

    pub(super) fn shown(&self, i: usize) -> bool {
        self.cut.shown[i]
    }

    /// The answer of the cut: `o` (over all nodes of `h`) reduced to the shown nodes. Returns the places of every node, with
    /// radius -1 for those left out (what a session continues from).
    pub(super) fn apply(
        self,
        o: &mut Overview,
        h: &Hierarchy,
        levels: usize,
        edge_data: bool,
    ) -> Places {
        let n = h.ids.len();
        let shown = &self.cut.shown;
        // The places of the hierarchy the session keeps: without the container that gathers the roots of a wrap (it is made for
        // this answer and is not in that hierarchy).
        let kept = n - usize::from(self.rest.is_some());
        let full = Places {
            x: o.x[..kept].to_vec(),
            y: o.y[..kept].to_vec(),
            r: (0..kept)
                .map(|i| if shown[i] { o.r[i] } else { -1. })
                .collect(),
        };
        let mut index = vec![u32::MAX; n];
        let mut keep: Vec<usize> = Vec::new();
        for i in 0..n {
            if shown[i] {
                index[i] = keep.len() as u32;
                keep.push(i);
            }
        }
        // The shown node that stands for each node: itself, or the collapsed container above it.
        let lift: Vec<usize> = (0..n)
            .map(|i| {
                let mut at = i;
                while !shown[at] {
                    at = h.parent[at].unwrap_or(at);
                }
                at
            })
            .collect();
        fn pick<T: Clone>(all: &[T], keep: &[usize]) -> Vec<T> {
            keep.iter().map(|&i| all[i].clone()).collect()
        }
        o.ids = pick(&o.ids, &keep);
        o.labels = pick(&o.labels, &keep);
        o.x = pick(&o.x, &keep);
        o.y = pick(&o.y, &keep);
        o.r = pick(&o.r, &keep);
        o.kind = pick(&o.kind, &keep);
        if let Some(w) = o.box_width.take() {
            o.box_width = Some(pick(&w, &keep));
        }
        if let Some(h) = o.box_height.take() {
            o.box_height = Some(pick(&h, &keep));
        }
        o.parent = keep
            .iter()
            .map(|&i| h.parent[i].map_or(-1, |p| i64::from(index[p])))
            .collect();
        if let Some(rest) = self.rest {
            let at = index[rest] as usize;
            o.labels[at] = format!("+{} more", h.children[rest].len());
            let kind = o
                .kinds
                .iter()
                .position(|k| k == "aggregate")
                .unwrap_or_else(|| {
                    o.kinds.push("aggregate".into());
                    o.kinds.len() - 1
                });
            o.kind[at] = kind as u32;
        }
        // Edges between shown nodes stay as they are; those with an end below a collapsed container become one edge per pair of
        // shown nodes (kind of the first, weights added), and those inside one container are counted.
        let mut edges: Vec<u32> = Vec::new();
        let mut kinds: Vec<u32> = Vec::new();
        let mut weights: Vec<u32> = Vec::new();
        let mut at: HashMap<(usize, usize), usize> = HashMap::new();
        let mut inside = 0u32;
        for (k, &(a, b)) in h.edges.iter().enumerate() {
            let weight = o.edge_weight.as_ref().map_or(1, |w| w[k]);
            let kind = o.edge_kind.as_ref().map_or(0, |ks| ks[k]);
            if shown[a] && shown[b] {
                edges.extend([index[a], index[b]]);
                kinds.push(kind);
                weights.push(weight);
                continue;
            }
            let (la, lb) = (lift[a], lift[b]);
            if la == lb {
                inside += 1;
            } else if let Some(&pos) = at.get(&(la, lb)) {
                weights[pos] = weights[pos].saturating_add(weight);
            } else {
                at.insert((la, lb), kinds.len());
                edges.extend([index[la], index[lb]]);
                kinds.push(kind);
                weights.push(weight);
            }
        }
        if edge_data {
            o.edge_weight = weights.iter().any(|&w| w > 1).then_some(weights);
            o.edge_kind = Some(kinds);
        }
        o.stats.edges = (edges.len() / 2) as u32;
        o.edges = edges;
        // The links of an open container between its children: both ends shown.
        let mut links = Vec::new();
        for t in o.links.chunks_exact(3) {
            let (a, b) = (t[0] as usize, t[1] as usize);
            if shown[a] && shown[b] {
                links.extend([f64::from(index[a]), f64::from(index[b]), t[2]]);
            }
        }
        o.links = links;
        let bus_lines = o.bus_lines.len() as u32;
        o.bus_lines.clear();
        if let Some(references) = o.references.take() {
            let kept: Vec<(u32, u32)> = references
                .reference
                .iter()
                .zip(&references.of)
                .filter(|(&a, &b)| shown[a as usize] && shown[b as usize])
                .map(|(&a, &b)| (index[a as usize], index[b as usize]))
                .collect();
            if o.stats.references.is_some() {
                o.stats.references = (!kept.is_empty()).then_some(kept.len() as u32);
            }
            if !kept.is_empty() {
                o.references = Some(OverviewReferences {
                    reference: kept.iter().map(|p| p.0).collect(),
                    of: kept.iter().map(|p| p.1).collect(),
                });
            }
        }
        let open = (0..n).filter(|&i| self.cut.open[i]).count();
        let added = keep.iter().filter(|&&i| i >= h.real).count();
        o.stats.nodes = keep.len() as u32;
        o.stats.containers = open as u32;
        o.stats.communities = (added - usize::from(self.rest.is_some())) as u32;
        o.stats.levels = levels as u32;
        let (collapsed, hidden): (Vec<u32>, Vec<u32>) = keep
            .iter()
            .filter(|&&i| !h.children[i].is_empty() && !self.cut.open[i])
            .map(|&i| (index[i], self.cut.below[i]))
            .unzip();
        o.cut = Some(OverviewCut {
            budget: self.budget.min(u32::MAX as usize) as u32,
            total: (n - usize::from(self.rest.is_some())) as u32,
            shown: keep.len() as u32,
            collapsed,
            hidden,
            edges_inside: inside,
            rest: self.rest.map(|r| index[r]),
            bus_lines_left_out: bus_lines,
            expand_ignored: self.ignored,
        });
        full
    }
}
