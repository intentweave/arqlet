//! Provisional (#513, ADR 0034 section 12): the derived data of a revision as an optional part of a snapshot (the lens set's `derived`).
//!
//! The object holds what it was made from (`engine`, `digest`, `revision`), the index (per lens: the groups' nodes, the positions of the resolved
//! edges, the hierarchies as columns) with a checksum of its decoded numbers and texts, and pictures (results of the layout phase of small
//! requests). On load nothing is applied before every check passed: the engine version, the digest of the source's graph as it is now (`Source::digest`; not `origin`), the
//! shape of every part, the checksum. A set that fails any of them is read without its derived data and the answer says why.
use super::derived::{MAX_BASES, MAX_FRESH};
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

/// A hierarchy from its columns on `graph` and the lens's group nodes, checked for shape: every index names a node of it, the columns agree in length,
/// no node is its own ancestor, the counts add up without overflow. The columns are untrusted (the checksum is not keyed): nothing here may panic,
/// loop or allocate more than the columns themselves hold.
fn hierarchy_of_data(
    d: HierarchyData,
    graph: &std::sync::Arc<Graph>,
    group_ids: &[String],
) -> Result<overview::Hierarchy, String> {
    let bad = |what: &str| format!("the index's hierarchy is not valid ({what})");
    if d.ids_tail.len() > MAX_OVERVIEW_NODES {
        return Err(bad("too many clusters"));
    }
    let mut tail: Vec<String> = group_ids.to_vec();
    tail.extend(d.ids_tail);
    // The ids of the groups and clusters are distinct and none is a node's id of the graph (an id names one node).
    {
        let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
        if !tail.iter().all(|id| seen.insert(id.as_str()))
            || graph.nodes.iter().any(|n| seen.contains(n.id.as_str()))
        {
            return Err(bad("ids"));
        }
    }
    let n = graph.nodes.len() + tail.len();
    // The nodes from the graph are the graph's and the lens's groups; the clusters the overview added come after them.
    let real = graph.nodes.len() + group_ids.len();
    if d.real != real || d.parent.len() != n || d.link_counts.len() != n + 1 {
        return Err(bad("lengths"));
    }
    let mut parent: Vec<Option<usize>> = Vec::with_capacity(n);
    for (i, &p) in d.parent.iter().enumerate() {
        if p == -1 {
            parent.push(None);
            continue;
        }
        match usize::try_from(p) {
            Ok(p) if p < n && p != i => parent.push(Some(p)),
            _ => return Err(bad("parent")),
        }
    }
    // No cycle among the parents (the layout walks up from a node to its root): every node is on a chain that ends at a root.
    // 0: not seen, 1: on the chain being walked, 2: known to end at a root.
    let mut state = vec![0u8; n];
    for start in 0..n {
        let mut at = start;
        loop {
            match state[at] {
                2 => break,
                1 => return Err(bad("parent cycle")),
                _ => state[at] = 1,
            }
            match parent[at] {
                Some(p) => at = p,
                None => break,
            }
        }
        let mut at = start;
        while state[at] == 1 {
            state[at] = 2;
            match parent[at] {
                Some(p) => at = p,
                None => break,
            }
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
        Some(w) if w.len() == edges.len() && w.iter().all(|w| w.is_finite()) => w,
        Some(_) => return Err(bad("weights")),
        None => vec![1.0; edges.len()],
    };
    // The counts are summed in u64 with a check (a sum of u32 may pass the 32 bits of a usize in WASM) and must name exactly the links there are.
    let mut total: u64 = 0;
    for &c in &d.link_counts {
        total = total
            .checked_add(u64::from(c))
            .ok_or_else(|| bad("link counts"))?;
    }
    if total != d.link_a.len() as u64
        || d.link_b.len() != d.link_a.len()
        || d.link_w.len() != d.link_a.len()
        || d.link_a.iter().chain(&d.link_b).any(|&e| e as usize >= n)
        || d.link_w.iter().any(|w| !w.is_finite())
    {
        return Err(bad("links"));
    }
    let mut links: Vec<Vec<(usize, usize, f64)>> = Vec::with_capacity(n + 1);
    let mut at = 0usize;
    for &count in &d.link_counts {
        let end = at
            .checked_add(count as usize)
            .filter(|&end| end <= d.link_a.len())
            .ok_or_else(|| bad("link counts"))?;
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

/// Whether `key` is the key of a hierarchy index entry of the lens `base_key` names: the hierarchy key (`hierarchy_key`) is an object whose
/// groups and compressGroups are the ones of the base's key, so a hierarchy cannot be filed under the key of another lens.
fn fresh_key_names_base(key: &str, base_key: &str) -> bool {
    let (Ok(k), Ok(b)) = (
        serde_json::from_str::<Value>(key),
        serde_json::from_str::<Value>(base_key),
    ) else {
        return false;
    };
    let (Some(k), Some(b)) = (k.as_object(), b.as_object()) else {
        return false;
    };
    [
        "communities",
        "satellites",
        "groups",
        "compressGroups",
        "hubs",
    ]
    .iter()
    .all(|f| k.contains_key(*f))
        && b.len()
            == 2 + usize::from(b.contains_key("containment"))
                + usize::from(b.contains_key("referenceEdges"))
        && k.get("referenceEdges") == b.get("referenceEdges")
        && k.get("groups") == b.get("groups")
        && k.get("compressGroups") == b.get("compressGroups")
        && k.get("containment") == b.get("containment")
        && (k.contains_key("split") == k.contains_key("containment"))
        && k.get("split").is_none_or(|n| {
            n.is_null()
                || n.as_u64()
                    .is_some_and(|n| (1..=u64::from(u32::MAX)).contains(&n))
        })
}

/// Whether `key` is a base key as `hierarchy_of` writes it: an object of the groups (absent or a digest `g:...`) and compressGroups.
fn base_key_valid(key: &str) -> bool {
    let Ok(Value::Object(b)) = serde_json::from_str::<Value>(key) else {
        return false;
    };
    // Provisional (#530): a containment lens's key also has `containment: true`.
    b.len()
        == 2 + usize::from(b.contains_key("containment"))
            + usize::from(b.contains_key("referenceEdges"))
        && b.get("containment").is_none_or(|c| c == &Value::Bool(true))
        && b.get("referenceEdges").is_none_or(|c| c == "attributed")
        && b.contains_key("compressGroups")
        && match b.get("groups") {
            Some(Value::Null) => true,
            Some(Value::String(g)) => g.starts_with("g:"),
            _ => false,
        }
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

/// The places of a picture, checked: `n` is the count of the hierarchy's nodes (at most twice the nodes an overview takes, for the clusters), `at` strictly
/// increasing and below `n`, the columns as long as `at`. `shown` is the number of nodes the picture's overview shows.
fn places_of_data(d: PlacesData, shown: usize) -> Result<Places, String> {
    let bad = |what: &str| format!("a picture's places are not valid ({what})");
    if d.n > 2 * MAX_OVERVIEW_NODES || d.n < shown {
        return Err(bad("size"));
    }
    if d.at.len() > d.n
        || d.x.len() != d.at.len()
        || d.y.len() != d.at.len()
        || d.r.len() != d.at.len()
    {
        return Err(bad("lengths"));
    }
    if !d.at.windows(2).all(|w| w[0] < w[1]) || d.at.last().is_some_and(|&i| i as usize >= d.n) {
        return Err(bad("positions"));
    }
    let mut p = Places {
        x: vec![0.; d.n],
        y: vec![0.; d.n],
        r: vec![-1.; d.n],
    };
    for (k, &i) in d.at.iter().enumerate() {
        let i = i as usize;
        p.x[i] = d.x[k];
        p.y[i] = d.y[k];
        p.r[i] = d.r[k];
    }
    Ok(p)
}

/// The columns of a picture's overview agree with its ids (an answer is read by index, and this one comes from a snapshot).
fn picture_valid(o: &Overview) -> bool {
    let n = o.ids.len();
    n <= 2 * MAX_OVERVIEW_NODES
        && o.labels.len() == n
        && o.parent.len() == n
        && o.x.len() == n
        && o.y.len() == n
        && o.r.len() == n
        && o.kind.len() == n
        && o.kind.iter().all(|&k| (k as usize) < o.kinds.len())
        && o.parent.iter().all(|&p| p >= -1 && (p as i128) < n as i128)
        && o.edges.len() % 2 == 0
        && o.edges.iter().all(|&e| (e as usize) < n)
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
                // A lens of parent rows (#908) keeps its parents beside the nodes: left out, built again from the lens.
                let Grouped::Shared {
                    tail,
                    resolved,
                    parents: None,
                    ..
                } = &*base.grouped
                else {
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
            // The entries are taken first (shared handles): serialising does not hold the lock of the results.
            let entries = self.with_results(|results| results.entries());
            {
                for (key, overview, places) in &entries {
                    if !what.whole && overview.ids.len() > what.node_budget {
                        report.pictures_left_out += 1;
                        continue;
                    }
                    let places = match &**places {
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
                        overview: (**overview).clone(),
                        places,
                    });
                }
            }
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
    /// source's own, of the graph it holds now), the shape of every part and the index's checksum; **nothing is applied unless all of them hold**, and the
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
            if index.bases.len() > MAX_BASES || index.fresh.len() > MAX_FRESH {
                return Err("the index holds more entries than an index keeps".into());
            }
            if check_of(&index.bases, &index.fresh) != index.check {
                return Err(
                    "the index does not match its checksum (the snapshot is damaged)".into(),
                );
            }
            for b in index.bases {
                if !base_key_valid(&b.key) {
                    return Err("the index's base has a key that is not a lens key".into());
                }
                if b.given < graph.nodes.len() || b.given > graph.nodes.len() + b.grouped.tail.len()
                {
                    return Err("the index's base has an impossible node count".into());
                }
                if b.grouped.tail.len() > MAX_OVERVIEW_NODES {
                    return Err("the index's base has too many group nodes".into());
                }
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
                            parents: None,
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
                if !fresh_key_names_base(&f.key, &f.base) {
                    return Err(
                        "the index's hierarchy has a key that does not name its base".into(),
                    );
                }
                let h = match (f.same_as_base, f.hierarchy) {
                    (Some(same), None) if same == f.base => base.h.clone(),
                    (None, Some(h)) => {
                        let Grouped::Shared { tail, .. } = &*base.grouped else {
                            return Err("the index's base shares no graph".into());
                        };
                        let group_ids: Vec<String> = tail.iter().map(|n| n.id.clone()).collect();
                        let h = hierarchy_of_data(h, graph, &group_ids)?;
                        // The edges are the base's (the clusters add nodes, never edges).
                        if h.edges != base.h.edges || h.weights != base.h.weights {
                            return Err(
                                "the index's hierarchy has other edges than its base".into()
                            );
                        }
                        Arc::new(h)
                    }
                    _ => return Err("the index's hierarchy is neither a base nor columns".into()),
                };
                fresh.push((f.key, f.base, h, f.clustering));
            }
            report.bases = bases.len();
            report.fresh = fresh.len();
        }
        let mut pictures = Vec::new();
        // The pictures are decoded into columns of their own: their count and their estimated bytes together stay within what the result cache keeps.
        if snapshot.pictures.len() > super::cache::MAX_ENTRIES {
            return Err("the derived data holds more pictures than the cache keeps".into());
        }
        let mut total_bytes: usize = 0;
        for p in snapshot.pictures {
            let claimed = p
                .places
                .as_ref()
                .map_or(0, |d| d.n.saturating_mul(3 * std::mem::size_of::<f64>()));
            total_bytes = total_bytes.saturating_add(claimed);
            if total_bytes > super::cache::MAX_BYTES {
                return Err("the pictures are larger than the result cache keeps".into());
            }
            let (Ok(a), Ok(b)) = (
                u64::from_str_radix(&p.key[0], 16),
                u64::from_str_radix(&p.key[1], 16),
            ) else {
                return Err("a picture's key is not valid".into());
            };
            if !picture_valid(&p.overview) {
                return Err("a picture's overview is not valid".into());
            }
            let shown = p.overview.ids.len();
            let places = p.places.map(|d| places_of_data(d, shown)).transpose()?;
            let bytes =
                cache::overview_bytes(&p.overview) + places.as_ref().map_or(0, Places::heap_bytes);
            total_bytes = total_bytes.saturating_add(bytes.saturating_sub(claimed));
            if total_bytes > super::cache::MAX_BYTES {
                return Err("the pictures are larger than the result cache keeps".into());
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overview::OverviewSession;
    use serde_json::json;

    fn graph() -> Arc<Graph> {
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        for t in 0..3 {
            nodes.push(json!({"id": format!("t{t}"), "kind": "dir", "label": "t"}));
            for l in 0..60 {
                nodes.push(json!({"id": format!("t{t}/n{l}"), "kind": "fn", "label": "n", "parentId": format!("t{t}")}));
                edges.push(json!({"id": format!("t{t}/e{l}"), "kind": "call", "source": format!("t{t}/n{l}"), "target": format!("t{t}/n{}", (l + 1) % 60)}));
            }
            edges.push(json!({"id": format!("x{t}"), "kind": "call", "source": format!("t{t}/n0"), "target": format!("t{}/n3", (t + 1) % 3)}));
        }
        Arc::new(serde_json::from_value(json!({"nodes": nodes, "edges": edges})).unwrap())
    }

    /// A derived object a session of `graph` produced (index with a clustered hierarchy, and pictures with places), as a decoded snapshot.
    fn made() -> (Arc<Graph>, Snapshot) {
        let graph = graph();
        let derived = Arc::new(RevisionDerived::default());
        let mut session = OverviewSession::default();
        for extra in [json!({}), json!({"nodeBudget": 4})] {
            let mut r = json!({"op": "overview", "options": {"communities": 10}});
            for (k, v) in extra.as_object().unwrap() {
                r[k] = v.clone();
            }
            let answer =
                session.run_arc_derived(&r, Some((graph.clone(), Some(derived.clone()))), 1, None);
            assert_eq!(answer["ok"], json!(true), "{answer}");
        }
        let what = DerivedExport {
            index: true,
            pictures: true,
            node_budget: 100_000,
            whole: true,
        };
        let (text, _) = derived.export_text(&graph, "e", "d", 1, &what).unwrap();
        (graph, serde_json::from_str(&text).unwrap())
    }

    fn load(graph: &Arc<Graph>, mut snapshot: Snapshot) -> Result<ExportReport, String> {
        if let Some(index) = snapshot.index.as_mut() {
            // A valid checksum: the checksum is not keyed, so a crafted set can carry one.
            index.check = check_of(&index.bases, &index.fresh);
        }
        let text = serde_json::to_string(&snapshot).unwrap();
        RevisionDerived::default().import_text(graph, "e", "d", &text)
    }

    fn refused(what: &str, change: impl FnOnce(&mut Snapshot)) {
        let (graph, mut snapshot) = made();
        change(&mut snapshot);
        let reason = load(&graph, snapshot).expect_err(what);
        assert!(!reason.is_empty(), "{what}");
    }

    #[test]
    fn what_the_session_made_loads() {
        let (graph, snapshot) = made();
        let index = snapshot.index.as_ref().unwrap();
        assert!(!index.fresh.is_empty());
        assert!(snapshot.pictures.iter().any(|p| p.places.is_some()));
        load(&graph, snapshot).unwrap();
    }

    #[test]
    fn a_parent_cycle_is_refused() {
        refused("cycle", |s| {
            let p = &mut s.index.as_mut().unwrap().bases[0].hierarchy.parent;
            p[0] = 1;
            p[1] = 0;
        });
        refused("self parent", |s| {
            s.index.as_mut().unwrap().bases[0].hierarchy.parent[2] = 2;
        });
        refused("cycle in a fresh hierarchy", |s| {
            let f = s
                .index
                .as_mut()
                .unwrap()
                .fresh
                .iter_mut()
                .find(|f| f.hierarchy.is_some())
                .expect("a clustered hierarchy");
            let p = &mut f.hierarchy.as_mut().unwrap().parent;
            p[3] = 4;
            p[4] = 5;
            p[5] = 3;
        });
    }

    #[test]
    fn wrapping_link_counts_and_bad_columns_are_refused() {
        refused("counts wrap", |s| {
            let h = &mut s.index.as_mut().unwrap().bases[0].hierarchy;
            for c in h.link_counts.iter_mut() {
                *c = u32::MAX;
            }
        });
        refused("counts exceed the links", |s| {
            let h = &mut s.index.as_mut().unwrap().bases[0].hierarchy;
            h.link_counts[0] += 1;
        });
        refused("real", |s| {
            s.index.as_mut().unwrap().bases[0].hierarchy.real += 1
        });
        refused("given", |s| {
            s.index.as_mut().unwrap().bases[0].given = usize::MAX
        });
        refused("parent out of range", |s| {
            s.index.as_mut().unwrap().bases[0].hierarchy.parent[0] = i64::MAX;
        });
        refused("nan weight", |s| {
            s.index.as_mut().unwrap().bases[0].hierarchy.link_w[0] = f64::NAN;
        });
    }

    #[test]
    fn a_key_that_does_not_name_its_hierarchy_is_refused() {
        refused("fresh key of another lens", |s| {
            let f = &mut s.index.as_mut().unwrap().fresh[0];
            let mut k: Value = serde_json::from_str(&f.key).unwrap();
            k["groups"] = json!("g:1:00000000000000000000000000000000");
            f.key = k.to_string();
        });
        refused("fresh key is not a key", |s| {
            s.index.as_mut().unwrap().fresh[0].key = "x".into();
        });
        refused("base key is not a lens key", |s| {
            s.index.as_mut().unwrap().bases[0].key = "{}".into();
        });
    }

    fn places(s: &mut Snapshot) -> &mut PlacesData {
        s.pictures
            .iter_mut()
            .find_map(|p| p.places.as_mut().filter(|p| p.at.len() > 1))
            .expect("a picture with places")
    }

    #[test]
    fn places_that_are_not_places_are_refused() {
        refused("huge n", |s| places(s).n = usize::MAX / 2);
        refused("n below the shown nodes", |s| places(s).n = 1);
        refused("decreasing at", |s| places(s).at.reverse());
        refused("repeated at", |s| {
            let p = places(s);
            p.at[1] = p.at[0];
        });
        refused("at out of range", |s| {
            let p = places(s);
            let n = p.n as u32;
            *p.at.last_mut().unwrap() = n;
        });
        refused("short columns", |s| {
            places(s).x.pop();
        });
        refused("overview columns", |s| {
            s.pictures[0].overview.x.pop();
        });
    }

    /// The sequence of `made()`, then a carry: the answers of a session over `derived`.
    fn sequence(graph: &Arc<Graph>, derived: Arc<RevisionDerived>) -> Vec<Value> {
        let mut session = OverviewSession::default();
        let mut out = Vec::new();
        let base = json!({"op": "overview", "options": {"communities": 10}});
        let mut cut = base.clone();
        cut["nodeBudget"] = json!(4);
        let mut carry = base.clone();
        carry["start"] = json!({"carry": true});
        for r in [&base, &cut, &carry] {
            let mut a =
                session.run_arc_derived(r, Some((graph.clone(), Some(derived.clone()))), 1, None);
            a.as_object_mut().map(|m| m.remove("timings"));
            out.push(a);
        }
        out
    }

    #[test]
    fn a_picture_with_too_few_places_is_a_miss_not_a_panic() {
        let (graph, mut snapshot) = made();
        let fresh = sequence(&graph, Arc::new(RevisionDerived::default()));
        let pic = snapshot
            .pictures
            .iter_mut()
            .find(|p| p.places.is_some())
            .expect("a cut picture");
        let shown = pic.overview.ids.len();
        pic.places = Some(PlacesData {
            n: shown,
            at: (0..shown as u32).collect(),
            x: pic.overview.x.clone(),
            y: pic.overview.y.clone(),
            r: pic.overview.r.clone(),
        });
        let text = {
            if let Some(index) = snapshot.index.as_mut() {
                index.check = check_of(&index.bases, &index.fresh);
            }
            serde_json::to_string(&snapshot).unwrap()
        };
        let derived = Arc::new(RevisionDerived::default());
        derived.import_text(&graph, "e", "d", &text).unwrap();
        let got = sequence(&graph, derived);
        for (g, f) in got.iter().zip(&fresh) {
            for (k, v) in g.as_object().unwrap() {
                if let (Some(a), Some(b)) = (v.as_object(), f[k].as_object()) {
                    for (k2, v2) in a.iter().filter(|(k2, _)| *k2 != "version") {
                        assert_eq!(Some(v2), b.get(k2), "field {k}.{k2}");
                    }
                } else {
                    assert_eq!(Some(v), f.get(k), "field {k}");
                }
            }
        }
    }

    #[test]
    fn many_large_pictures_are_refused_before_they_are_decoded() {
        for count in [1usize, 5, 1000] {
            let (graph, mut snapshot) = made();
            let proto = snapshot.pictures.iter().position(|p| p.places.is_some());
            let proto = snapshot.pictures.swap_remove(proto.unwrap());
            let mut pictures = vec![proto];
            while pictures.len() < count {
                let k = pictures.len();
                let mut p = PictureData {
                    key: [format!("{k:016x}"), format!("{k:016x}")],
                    overview: pictures[0].overview.clone(),
                    places: None,
                };
                p.places = Some(PlacesData {
                    n: 2 * MAX_OVERVIEW_NODES,
                    at: vec![],
                    x: vec![],
                    y: vec![],
                    r: vec![],
                });
                pictures.push(p);
            }
            snapshot.pictures = pictures;
            if count > 1 {
                let reason = load(&graph, snapshot).expect_err("too many or too large");
                assert!(!reason.is_empty());
            } else {
                load(&graph, snapshot).unwrap();
            }
        }
    }
}
