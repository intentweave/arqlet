//! Provisional (#376, ADR 0034 section 7): `find` and `details` on a lens view, in the lens's terms.
//!
//! A lens view has no layered drawing (the snapshot the layered reads take their answer from), so these two reads are answered from what
//! the view has: the source's graph, the content, and the cluster hierarchy of its last overview. The request and the answer are those
//! of the layered reads (`FindAnswer`, `DetailsAnswer`), with these meanings:
//!
//! - **Which nodes.** Every item of the lens's hierarchy: the nodes of the source (ids, labels and kinds as in the source), the groups
//!   the lens made (their ids are the clusters' ids; kind `group`, label the group's name), the references of a multiple membership
//!   (kind `reference`) and the communities the overview added (kind `community`, named as the overview names them).
//! - **`parents`** are the lens's containers above the item, outermost first (the groups, not the source's containment).
//! - **`shownAs`** is the item itself: every item of a lens is a disc of the overview.
//! - **`children`, `descendants`** are counted in the lens's hierarchy; `incoming` and `outgoing` count the edges of the source graph
//!   at the item itself (none for a group or a community); `collapsed` is false; `bounds` is the disc's square in the overview's
//!   coordinates, from the places of the last overview; `route` is null (the overview draws no lines of its own).
//! - **`edgeId`** names an edge of the source graph (its ends and kind, properties from the content); `limit` as for the layered reads.
//!
//! The work budget (`maxSteps`, `overBudget`) counts one step per item looked at (`find`) or below the item (`details`).
use super::*;
use crate::guard::{ReadBudget, Steps};
use arqlet_model::StableSort;

/// What a read of a lens view needs beside the session: the content.
type Content = crate::content::Content;

impl OverviewSession {
    /// The hierarchy and the last places of the view's last overview, for a read in the lens's terms.
    fn lens_state(&self) -> Result<(&Grouped, &overview::Hierarchy, &Places), String> {
        match (&self.hierarchy, &self.last) {
            (Some((_, grouped, h, _)), Some((_, places, _))) => Ok((&**grouped, &**h, places)),
            _ => Err("The view has no overview yet: send an `overview` request first".into()),
        }
    }

    /// The lens containers above item `i`, outermost first.
    fn lens_parents(h: &overview::Hierarchy, i: usize) -> Vec<String> {
        let mut parents = Vec::new();
        let mut at = h.parent[i];
        while let Some(p) = at {
            if parents.len() > h.ids.len() {
                break;
            }
            parents.push(h.ids[p].clone());
            at = h.parent[p];
        }
        parents.reverse();
        parents
    }

    /// Provisional (#464, ADR 0034 section 15): when item `i` is a reference, the index of its node. `at` is the lookup of ids, made on first use.
    fn reference_node<'a>(
        h: &'a overview::Hierarchy,
        kinds: &[&str],
        i: usize,
        at: &mut Option<BTreeMap<&'a str, usize>>,
    ) -> Option<usize> {
        if kinds.get(i).copied() != Some(arqlet_layout::communities::REFERENCE_KIND) {
            return None;
        }
        let (_, node) = arqlet_layout::communities::parse_reference(&h.ids[i])?;
        let at = at.get_or_insert_with(|| {
            (0..kinds.len())
                .filter(|&j| kinds[j] != arqlet_layout::communities::REFERENCE_KIND)
                .map(|j| (h.ids[j].as_str(), j))
                .collect()
        });
        at.get(node.as_str()).copied()
    }

    /// The label and kind of every item (the clusters the overview added are named as it names them).
    fn lens_names<'a>(
        grouped: &'a Grouped,
        h: &overview::Hierarchy,
    ) -> (Vec<&'a str>, Vec<String>, Vec<&'a str>) {
        let labels: Vec<&str> = grouped.nodes().map(|n| n.label.as_str()).collect();
        let communities = overview::cluster_labels(h, &labels);
        let kinds: Vec<&str> = grouped.nodes().map(|n| n.kind.as_str()).collect();
        (labels, communities, kinds)
    }

    /// `find` in the lens's terms (module documentation): the request of the layered `find` (`query`, `key`, `limit`, `nodeKinds`,
    /// `maxSteps`, `overBudget`).
    pub(crate) fn lens_find(&self, v: &Value, content: &Content) -> Result<Value, String> {
        let (grouped, h, _) = self.lens_state()?;
        let key = v["key"].as_str();
        let query = v["query"]
            .as_str()
            .ok_or("Missing query")?
            .trim()
            .to_lowercase();
        if query.is_empty() {
            return Err("Find needs a query".into());
        }
        let limit = match v.get("limit") {
            None | Some(Value::Null) => crate::find::DEFAULT_LIMIT,
            Some(l) => l
                .as_u64()
                .ok_or("Find limit must be a whole number")?
                .min(usize::MAX as u64) as usize,
        };
        let kinds: Option<BTreeSet<String>> = match v.get("nodeKinds") {
            None | Some(Value::Null) => None,
            Some(k) => Some(
                serde_json::from_value(k.clone())
                    .map_err(|_| "Find nodeKinds must be a list of node kinds")?,
            ),
        };
        let steps = Steps::new(ReadBudget::of(v, "Find")?);
        let (labels, communities, node_kinds) = Self::lens_names(grouped, h);
        let label_of = |i: usize| -> &str {
            labels
                .get(i)
                .copied()
                .unwrap_or_else(|| communities[i - labels.len()].as_str())
        };
        let kind_of = |i: usize| -> &str { node_kinds.get(i).copied().unwrap_or("community") };
        // Ranked as (rank, label in lower case, id), so that equal matches come in a fixed order.
        let mut found: Vec<(u8, String, usize)> = (0..h.ids.len())
            .take_while(|_| steps.spend(1))
            .filter(|&i| kinds.as_ref().is_none_or(|k| k.contains(kind_of(i))))
            .filter_map(|i| {
                let label = label_of(i).to_lowercase();
                if let Some(key) = key {
                    let value = content.side(true).value(&h.ids[i], key)?;
                    let best = crate::find::rank(&crate::find::searchable(&value)?, &query)?;
                    return Some((best, label, i));
                }
                let best = match (
                    crate::find::rank(&label, &query),
                    crate::find::rank(&h.ids[i].to_lowercase(), &query),
                ) {
                    (Some(a), Some(b)) => a.min(b),
                    (Some(a), None) | (None, Some(a)) => a,
                    (None, None) => return None,
                };
                Some((best, label, i))
            })
            .collect();
        found.stable_sort_by(|a, b| (a.0, &a.1, &h.ids[a.2]).cmp(&(b.0, &b.1, &h.ids[b.2])));
        let total = found.len();
        found.truncate(limit);
        // Provisional (#464, ADR 0034 section 15): a match at a reference is a match of its node (`place` names the reference).
        let mut at: Option<BTreeMap<&str, usize>> = None;
        let matches = found
            .into_iter()
            .map(|(_, _, i)| {
                let node = Self::reference_node(h, &node_kinds, i, &mut at);
                let n = node.unwrap_or(i);
                FindMatch {
                    id: h.ids[n].clone(),
                    label: label_of(i).to_string(),
                    kind: kind_of(n).to_string(),
                    parents: Self::lens_parents(h, i),
                    shown_as: Some(h.ids[i].clone()),
                    value: key.and_then(|key| content.side(true).value(&h.ids[n], key)),
                    place: node.map(|_| h.ids[i].clone()),
                }
            })
            .collect();
        crate::trace::answered(&FindAnswer {
            matches,
            total,
            content_revision: key.map(|_| content.revision),
            truncated: steps.finish("Find")?,
        })
    }

    /// `details` in the lens's terms (module documentation): `nodeId` or `edgeId`, `maxSteps`, `overBudget`.
    pub(crate) fn lens_details(&self, v: &Value, content: &Content) -> Result<Value, String> {
        let (grouped, h, places) = self.lens_state()?;
        let node_id = v["nodeId"].as_str();
        let edge_id = v["edgeId"].as_str();
        if node_id.is_some() == edge_id.is_some() {
            return Err("Details need either nodeId or edgeId".into());
        }
        if let Some(limit) = v.get("limit").filter(|l| !l.is_null()) {
            limit
                .as_u64()
                .ok_or("Details limit must be a whole number")?;
        }
        let steps = Steps::new(ReadBudget::of(v, "Details")?);
        let graph = self
            .graph
            .as_ref()
            .ok_or("The view has no graph: send an `overview` request first")?;
        let mut answer = DetailsAnswer::default();
        if let Some(id) = node_id {
            let i = h
                .ids
                .iter()
                .position(|x| x == id)
                .ok_or_else(|| format!("Unknown node: {id}"))?;
            let (labels, communities, kinds) = Self::lens_names(grouped, h);
            // Provisional (#464): a reference id answers for its node; `place` names the reference.
            let place = Self::reference_node(h, &kinds, i, &mut None).map(|n| (n, id.to_string()));
            let (i, id) = match &place {
                Some((n, _)) => (*n, h.ids[*n].as_str()),
                None => (i, id),
            };
            let label = labels
                .get(i)
                .copied()
                .unwrap_or_else(|| communities[i - labels.len()].as_str());
            let mut descendants = 0usize;
            let mut stack: Vec<usize> = h.children[i].clone();
            while let Some(n) = stack.pop() {
                if !steps.spend(1) {
                    break;
                }
                descendants += 1;
                stack.extend(&h.children[n]);
            }
            let (x, y, r) = (places.x[i], places.y[i], places.r[i]);
            answer.node = Some(NodeDetails {
                id: id.to_string(),
                kind: kinds.get(i).copied().unwrap_or("community").to_string(),
                label: label.to_string(),
                parents: Self::lens_parents(h, i),
                shown_as: Some(id.to_string()),
                bounds: Some(arqlet_model::Rect {
                    x: x - r,
                    y: y - r,
                    width: 2. * r,
                    height: 2. * r,
                }),
                collapsed: false,
                children: h.children[i].len(),
                descendants,
                incoming: graph
                    .edges
                    .iter()
                    .filter(|e| e.target.as_deref() == Some(id))
                    .count(),
                outgoing: graph.edges.iter().filter(|e| e.source == id).count(),
                properties: content.node(id).unwrap_or_default(),
                groupings: Vec::new(),
                place: place.map(|(_, p)| p),
            });
        }
        if let Some(id) = edge_id {
            let edge = graph
                .edges
                .iter()
                .find(|e| e.id == id)
                .ok_or_else(|| format!("Unknown edge: {id}"))?;
            answer.edge = Some(EdgeDetails {
                id: edge.id.clone(),
                kind: edge.kind.clone(),
                source: edge.source.clone(),
                target: edge.target.clone(),
                route: None,
                properties: content.edge(id).unwrap_or_default(),
            });
        }
        answer.content_revision = Some(content.revision).filter(|_| !content.is_empty());
        answer.truncated = steps.finish("Details")?;
        crate::trace::answered(&answer)
    }
}
