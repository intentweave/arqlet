//! Provisional (#513, ADR 0034 section 12): the derived data of a revision as an optional part of a snapshot (the lens set's `derived`).
//!
//! The object holds what it was made from (`engine`, `digest`, `revision`), the index (per lens: the groups' nodes, the positions of the resolved
//! edges, the hierarchies as columns) with a checksum of its decoded numbers and texts, and pictures (results of the layout phase of small
//! requests). On load nothing is applied before every check passed: the engine version, the digest of the graph the source was opened with, the
//! shape of every part, the checksum. A set that fails any of them is read without its derived data and the answer says why.
use super::*;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// What the snapshot of a revision may carry (`exportLenses`' `derived`): the index, and the kept results of requests that are no larger than `node_budget` shown nodes
/// (`whole` lifts the bound: a whole large overview is never carried unless it is asked for).
#[derive(Clone, Debug, Default)]
pub struct DerivedExport {
    pub index: bool,
    pub pictures: bool,
    pub node_budget: usize,
    pub whole: bool,
}

/// Default bound of a picture in shown nodes.
pub const PICTURE_NODES: usize = 2000;

impl DerivedExport {
    /// Reads `derived` of a request: `true` (index and pictures), or `{index?: bool, pictures?: bool | {nodeBudget?: n, whole?: bool}}`.
    pub fn of(v: &Value) -> Result<Option<DerivedExport>, String> {
        let bad = || {
            "derived must be true or {index?: bool, pictures?: bool | {nodeBudget?: number, whole?: bool}}"
                .to_string()
        };
        let mut out = DerivedExport {
            index: true,
            pictures: true,
            node_budget: PICTURE_NODES,
            whole: false,
        };
        match v {
            Value::Null | Value::Bool(false) => return Ok(None),
            Value::Bool(true) => {}
            Value::Object(map) => {
                if let Some(extra) = map
                    .keys()
                    .find(|k| !["index", "pictures"].contains(&k.as_str()))
                {
                    return Err(format!("derived has no field `{extra}`"));
                }
                if let Some(i) = map.get("index") {
                    out.index = i.as_bool().ok_or_else(bad)?;
                }
                match map.get("pictures") {
                    None | Some(Value::Bool(true)) => {}
                    Some(Value::Bool(false)) | Some(Value::Null) => out.pictures = false,
                    Some(Value::Object(p)) => {
                        if let Some(extra) = p
                            .keys()
                            .find(|k| !["nodeBudget", "whole"].contains(&k.as_str()))
                        {
                            return Err(format!("derived.pictures has no field `{extra}`"));
                        }
                        if let Some(n) = p.get("nodeBudget") {
                            out.node_budget = n.as_u64().ok_or_else(bad)? as usize;
                        }
                        if let Some(w) = p.get("whole") {
                            out.whole = w.as_bool().ok_or_else(bad)?;
                        }
                    }
                    Some(_) => return Err(bad()),
                }
            }
            _ => return Err(bad()),
        }
        Ok(Some(out))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HierarchyData {
    real: usize,
    /// The ids after the graph's nodes and the lens's groups (the clusters the overview added).
    ids_tail: Vec<String>,
    /// -1: none.
    parent: Vec<i64>,
    /// Flat pairs.
    edges: Vec<u32>,
    /// Absent: all 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    weights: Option<Vec<f64>>,
    link_counts: Vec<u32>,
    link_a: Vec<u32>,
    link_b: Vec<u32>,
    link_w: Vec<f64>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GroupedData {
    tail: Vec<arqlet_model::Node>,
    resolved: Vec<u32>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BaseData {
    key: String,
    given: usize,
    grouped: GroupedData,
    hierarchy: HierarchyData,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FreshData {
    key: String,
    /// The key of the base it was made on.
    base: String,
    clustering: u64,
    /// The key of the base whose hierarchy this one is (no cluster was added).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    same_as_base: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hierarchy: Option<HierarchyData>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct IndexData {
    bases: Vec<BaseData>,
    fresh: Vec<FreshData>,
    /// A digest of the decoded numbers and texts above (not of the text, which a host may write differently).
    check: String,
}

/// The places of a cut answer: the shown nodes' only (the others have radius -1 and no place).
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PlacesData {
    n: usize,
    at: Vec<u32>,
    x: Vec<f64>,
    y: Vec<f64>,
    r: Vec<f64>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PictureData {
    key: [String; 2],
    overview: Overview,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    places: Option<PlacesData>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Snapshot {
    engine: String,
    digest: String,
    revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    index: Option<IndexData>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pictures: Vec<PictureData>,
}

fn hierarchy_data(
    h: &overview::Hierarchy,
    graph_nodes: usize,
    group_nodes: usize,
) -> HierarchyData {
    let mut links = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for container in &h.links {
        links.0.push(container.len() as u32);
        for &(a, b, w) in container {
            links.1.push(a as u32);
            links.2.push(b as u32);
            links.3.push(w);
        }
    }
    HierarchyData {
        real: h.real,
        ids_tail: h
            .ids
            .iter()
            .skip(graph_nodes + group_nodes)
            .cloned()
            .collect(),
        parent: h
            .parent
            .iter()
            .map(|p| p.map_or(-1, |p| p as i64))
            .collect(),
        edges: h
            .edges
            .iter()
            .flat_map(|&(a, b)| [a as u32, b as u32])
            .collect(),
        weights: (!h.weights.iter().all(|&w| w == 1.0)).then(|| h.weights.clone()),
        link_counts: links.0,
        link_a: links.1,
        link_b: links.2,
        link_w: links.3,
    }
}

/// A hierarchy from its columns on `graph` and the lens's group nodes, checked for shape: every index names a node of it, the columns agree in length.
fn hierarchy_of_data(
    d: HierarchyData,
    graph: &std::sync::Arc<Graph>,
    group_ids: &[String],
) -> Result<overview::Hierarchy, String> {
    let bad = |what: &str| format!("the index's hierarchy is not valid ({what})");
    let mut tail: Vec<String> = group_ids.to_vec();
    tail.extend(d.ids_tail);
    let n = graph.nodes.len() + tail.len();
    if d.parent.len() != n || d.real > n || d.link_counts.len() != n + 1 {
        return Err(bad("lengths"));
    }
    let mut parent: Vec<Option<usize>> = Vec::with_capacity(n);
    for (i, &p) in d.parent.iter().enumerate() {
        match p {
            -1 => parent.push(None),
            p if p >= 0 && (p as usize) < n && p as usize != i => parent.push(Some(p as usize)),
            _ => return Err(bad("parent")),
        }
    }
    if d.edges.len() % 2 != 0 || d.edges.iter().any(|&e| e as usize >= n) {
        return Err(bad("edges"));
    }
    let edges: Vec<(usize, usize)> = d
        .edges
        .chunks_exact(2)
        .map(|p| (p[0] as usize, p[1] as usize))
        .collect();
    let weights = match d.weights {
        Some(w) if w.len() == edges.len() => w,
        Some(_) => return Err(bad("weights")),
        None => vec![1.0; edges.len()],
    };
    let total: usize = d.link_counts.iter().map(|&c| c as usize).sum();
    if d.link_a.len() != total
        || d.link_b.len() != total
        || d.link_w.len() != total
        || d.link_a.iter().chain(&d.link_b).any(|&e| e as usize >= n)
    {
        return Err(bad("links"));
    }
    let mut links: Vec<Vec<(usize, usize, f64)>> = Vec::with_capacity(n + 1);
    let mut at = 0;
    for &count in &d.link_counts {
        let end = at + count as usize;
        links.push(
            (at..end)
                .map(|k| (d.link_a[k] as usize, d.link_b[k] as usize, d.link_w[k]))
                .collect(),
        );
        at = end;
    }
    let mut children = vec![Vec::new(); n];
    let mut roots = Vec::new();
    for (i, p) in parent.iter().enumerate() {
        match p {
            Some(p) => children[*p].push(i),
            None => roots.push(i),
        }
    }
    Ok(overview::Hierarchy {
        ids: overview::Ids::shared(graph, tail),
        parent,
        children,
        roots,
        edges,
        weights,
        links,
        real: d.real,
    })
}

/// A digest of the decoded index (numbers and texts, in order), 128 bits.
fn check_of(bases: &[BaseData], fresh: &[FreshData]) -> String {
    let mut hash = cache::Hasher::new();
    let hierarchy = |hash: &mut cache::Hasher, h: &HierarchyData| {
        hash.u64(h.real as u64);
        hash.u64(h.ids_tail.len() as u64);
        for id in &h.ids_tail {
            hash.text(id);
        }
        for &p in &h.parent {
            hash.u64(p as u64);
        }
        for &e in &h.edges {
            hash.u64(e as u64);
        }
        hash.u64(h.weights.as_ref().map_or(u64::MAX, |w| w.len() as u64));
        for w in h.weights.iter().flatten() {
            hash.u64(w.to_bits());
        }
        for &c in &h.link_counts {
            hash.u64(c as u64);
        }
        for k in 0..h.link_a.len() {
            hash.u64(h.link_a[k] as u64);
            hash.u64(h.link_b[k] as u64);
            hash.u64(h.link_w[k].to_bits());
        }
    };
    for b in bases {
        hash.text(&b.key);
        hash.u64(b.given as u64);
        hash.u64(b.grouped.tail.len() as u64);
        for n in &b.grouped.tail {
            hash.text(&n.id);
            hash.text(&n.kind);
            hash.text(&n.label);
            hash.text(n.parent_id.as_deref().unwrap_or(""));
        }
        for &r in &b.grouped.resolved {
            hash.u64(r as u64);
        }
        hierarchy(&mut hash, &b.hierarchy);
    }
    for f in fresh {
        hash.text(&f.key);
        hash.text(&f.base);
        hash.u64(f.clustering);
        hash.text(f.same_as_base.as_deref().unwrap_or(""));
        if let Some(h) = &f.hierarchy {
            hierarchy(&mut hash, h);
        }
    }
    let (a, b) = hash.finish().parts();
    format!("{a:016x}{b:016x}")
}

fn places_data(p: &Places) -> Option<PlacesData> {
    let at: Vec<u32> = (0..p.r.len())
        .filter(|&i| p.r[i] != -1.)
        .map(|i| i as u32)
        .collect();
    // Only a cut answer's places are carried this way: the nodes left out have no place (x and y of 0).
    let hidden_placeless = (0..p.r.len()).all(|i| p.r[i] != -1. || (p.x[i] == 0. && p.y[i] == 0.));
    hidden_placeless.then(|| PlacesData {
        n: p.r.len(),
        x: at.iter().map(|&i| p.x[i as usize]).collect(),
        y: at.iter().map(|&i| p.y[i as usize]).collect(),
        r: at.iter().map(|&i| p.r[i as usize]).collect(),
        at,
    })
}

fn places_of_data(d: PlacesData) -> Result<Places, String> {
    let bad = || "a picture's places are not valid".to_string();
    if d.x.len() != d.at.len() || d.y.len() != d.at.len() || d.r.len() != d.at.len() {
        return Err(bad());
    }
    let mut p = Places {
        x: vec![0.; d.n],
        y: vec![0.; d.n],
        r: vec![-1.; d.n],
    };
    for (k, &i) in d.at.iter().enumerate() {
        let i = i as usize;
        if i >= d.n {
            return Err(bad());
        }
        p.x[i] = d.x[k];
        p.y[i] = d.y[k];
        p.r[i] = d.r[k];
    }
    Ok(p)
}

/// What an export left out, for the host to read.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ExportReport {
    pub bases: usize,
    pub fresh: usize,
    pub pictures: usize,
    /// Pictures not carried: larger than the bound, or with places the sparse form cannot carry.
    pub pictures_left_out: usize,
    /// Index entries not carried (a graph with expanded buses holds its own copy: no index for it).
    pub index_left_out: usize,
}

impl RevisionDerived {
    /// The derived data of this revision as the text of a snapshot's `derived` object. `graph` is the revision's graph, `digest` its source digest, `revision` the
    /// source revision; the text is the only thing that leaves the object (never a handle to it).
    pub fn export_text(
        &self,
        graph: &Graph,
        engine: &str,
        digest: &str,
        revision: u64,
        what: &DerivedExport,
    ) -> Result<(String, ExportReport), String> {
        let mut report = ExportReport::default();
        let index = what.index.then(|| {
            let mut bases = Vec::new();
            let mut fresh = Vec::new();
            for (key, base) in self.bases() {
                let Grouped::Shared { tail, resolved, .. } = &*base.grouped else {
                    report.index_left_out += 1;
                    continue;
                };
                bases.push(BaseData {
                    key: key.clone(),
                    given: base.given,
                    grouped: GroupedData {
                        tail: tail.clone(),
                        resolved: resolved.clone(),
                    },
                    hierarchy: hierarchy_data(&base.h, graph.nodes.len(), tail.len()),
                });
            }
            for (key, base_key, h, clustering) in self.all_fresh() {
                let Some(base) = bases.iter().find(|b| b.key == base_key) else {
                    report.index_left_out += 1;
                    continue;
                };
                let same = self
                    .bases()
                    .into_iter()
                    .any(|(k, b)| k == base_key && Arc::ptr_eq(&b.h, &h));
                fresh.push(FreshData {
                    key,
                    base: base_key,
                    clustering,
                    same_as_base: same.then(|| base.key.clone()),
                    hierarchy: (!same)
                        .then(|| hierarchy_data(&h, graph.nodes.len(), base.grouped.tail.len())),
                });
            }
            report.bases = bases.len();
            report.fresh = fresh.len();
            IndexData {
                check: check_of(&bases, &fresh),
                bases,
                fresh,
            }
        });
        let mut pictures = Vec::new();
        if what.pictures {
            self.with_results(|results| {
                for (key, overview, places) in results.entries() {
                    if !what.whole && overview.ids.len() > what.node_budget {
                        report.pictures_left_out += 1;
                        continue;
                    }
                    let places = match places {
                        None => None,
                        Some(p) => match places_data(p) {
                            Some(d) => Some(d),
                            None => {
                                report.pictures_left_out += 1;
                                continue;
                            }
                        },
                    };
                    let (a, b) = key.parts();
                    pictures.push(PictureData {
                        key: [format!("{a:016x}"), format!("{b:016x}")],
                        overview: overview.clone(),
                        places,
                    });
                }
            });
            report.pictures = pictures.len();
        }
        let snapshot = Snapshot {
            engine: engine.to_string(),
            digest: digest.to_string(),
            revision,
            index,
            pictures,
        };
        let text = serde_json::to_string(&snapshot).map_err(|e| e.to_string())?;
        Ok((text, report))
    }

    /// Reads the `derived` object of a snapshot into this revision's derived data. Checks, in this order, the engine version, the digest of the graph (`digest`: the
    /// source's own, of the graph it was opened with), the shape of every part and the index's checksum; **nothing is applied unless all of them hold**, and the
    /// reason is the error. `Ok` says what was taken.
    pub fn import_text(
        &self,
        graph: &std::sync::Arc<Graph>,
        engine: &str,
        digest: &str,
        text: &str,
    ) -> Result<ExportReport, String> {
        let snapshot: Snapshot = serde_json::from_str(text)
            .map_err(|e| format!("the derived data of the snapshot is not readable: {e}"))?;
        if snapshot.engine != engine {
            return Err(format!(
                "the derived data was made by engine {} and this is {engine}",
                snapshot.engine
            ));
        }
        if snapshot.digest != digest {
            return Err(
                "the derived data is of another graph than the source (its digest differs)".into(),
            );
        }
        // Decode everything first, apply afterwards.
        let mut report = ExportReport::default();
        let mut bases: Vec<(String, Arc<Base>)> = Vec::new();
        let mut fresh: Vec<(String, String, Arc<overview::Hierarchy>, u64)> = Vec::new();
        if let Some(index) = snapshot.index {
            if check_of(&index.bases, &index.fresh) != index.check {
                return Err(
                    "the index does not match its checksum (the snapshot is damaged)".into(),
                );
            }
            for b in index.bases {
                if b.grouped
                    .resolved
                    .iter()
                    .any(|&r| r as usize >= graph.edges.len())
                {
                    return Err("the index names an edge the graph lacks".into());
                }
                let group_ids: Vec<String> = b.grouped.tail.iter().map(|n| n.id.clone()).collect();
                let h = hierarchy_of_data(b.hierarchy, graph, &group_ids)?;
                if h.edges.len() != b.grouped.resolved.len() {
                    return Err(
                        "the index's edges and the positions of the resolved edges differ".into(),
                    );
                }
                bases.push((
                    b.key,
                    Arc::new(Base {
                        grouped: Arc::new(Grouped::Shared {
                            base: graph.clone(),
                            tail: b.grouped.tail,
                            resolved: b.grouped.resolved,
                        }),
                        h: Arc::new(h),
                        given: b.given,
                    }),
                ));
            }
            for f in index.fresh {
                let Some((_, base)) = bases.iter().find(|(k, _)| *k == f.base) else {
                    return Err("the index's hierarchy names a base it lacks".into());
                };
                let h = match (f.same_as_base, f.hierarchy) {
                    (Some(same), None) if same == f.base => base.h.clone(),
                    (None, Some(h)) => {
                        let Grouped::Shared { tail, .. } = &*base.grouped else {
                            return Err("the index's base shares no graph".into());
                        };
                        let group_ids: Vec<String> = tail.iter().map(|n| n.id.clone()).collect();
                        Arc::new(hierarchy_of_data(h, graph, &group_ids)?)
                    }
                    _ => return Err("the index's hierarchy is neither a base nor columns".into()),
                };
                fresh.push((f.key, f.base, h, f.clustering));
            }
            report.bases = bases.len();
            report.fresh = fresh.len();
        }
        let mut pictures = Vec::new();
        for p in snapshot.pictures {
            let (Ok(a), Ok(b)) = (
                u64::from_str_radix(&p.key[0], 16),
                u64::from_str_radix(&p.key[1], 16),
            ) else {
                return Err("a picture's key is not valid".into());
            };
            let places = p.places.map(places_of_data).transpose()?;
            let bytes =
                cache::overview_bytes(&p.overview) + places.as_ref().map_or(0, Places::heap_bytes);
            pictures.push((cache::Key::from_parts(a, b), p.overview, places, bytes));
        }
        report.pictures = pictures.len();
        for (key, base) in bases {
            self.put_base(key, base);
        }
        for (key, base, h, clustering) in fresh {
            self.put_fresh(key, base, h, clustering);
        }
        for (key, overview, places, bytes) in pictures {
            self.put_result(key, overview, places, bytes);
        }
        Ok(report)
    }
}
