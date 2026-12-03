//! Diagnostic for #257 (provisional, ADR 0035 draft): how stable is the abstract plan under a small patch?
//! Production path untouched. For a graph (a JSON file or the synthetic nested one) it lays out the whole graph (as an import
//! leaves it, `arqlet_layout::layered_plans`), applies small patches, lays out again and compares the abstract plans
//! (`abstract_routing::build`) before and after:
//!   content   a container keeps its content: same flow, ranks (border and side nodes left out), chains, reversed links
//!   contract  a container keeps its border contract: the border and side nodes by rank and order (edge ids)
//!   subtree   the container and all containers below it keep both (its inside could stay physically fixed)
//!   path/lane an edge keeps its sections / its sections and its lane assignments (channel, lanes, slot)
//! Local share (an estimate): units of placement (elements of the ranks) and of routing (sections, assignments) that lie in
//! areas whose subtree is stable (and whose own units are equal), as a share of all units; the rest is what a block-wise
//! relayout would recompute.
//!
//!   cargo run --profile fast -p arqlet-runtime --example border_contract -- synthetic N SAMPLES | file PATH SAMPLES
//!
//! Prints one JSON line per patch kind (means over the samples).
use arqlet_layout::abstract_routing::{self, Plan};
use arqlet_layout::layered_plan::{AreaPlan, LayeredPlans};
use arqlet_model::{Graph, LayoutOptions};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

struct Rng(u64);
impl Rng {
    fn next(&mut self, bound: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % bound.max(1)
    }
}

fn synthetic(n: usize) -> Value {
    // package > dir (5) > file (5) > symbol (8): 231 nodes per package; edges: 70 % in a file, 15 % in a package, 15 % across.
    let (dirs, files, syms) = (5, 5, 8);
    let per = 1 + dirs * (1 + files * (1 + syms));
    let pkgs = (n / per).max(2);
    let mut rng = Rng(1);
    let mut nodes = vec![];
    let mut leaves: Vec<(usize, String)> = vec![];
    let node = |id: &str, kind: &str, parent: Option<&str>| {
        let mut v = json!({"id": id, "kind": kind, "label": id});
        if let Some(p) = parent {
            v["parentId"] = json!(p);
        }
        v
    };
    for p in 0..pkgs {
        let pid = format!("p{p}");
        nodes.push(node(&pid, "package", None));
        for d in 0..dirs {
            let did = format!("p{p}d{d}");
            nodes.push(node(&did, "dir", Some(&pid)));
            for f in 0..files {
                let fid = format!("p{p}d{d}f{f}");
                nodes.push(node(&fid, "file", Some(&did)));
                for s in 0..syms {
                    let sid = format!("{fid}s{s}");
                    nodes.push(node(&sid, "fn", Some(&fid)));
                    leaves.push((p, sid));
                }
            }
        }
    }
    let mut edges = vec![];
    let total = leaves.len() * 3 / 2;
    for i in 0..total {
        let a = rng.next(leaves.len());
        let (p, ref src) = leaves[a];
        let roll = rng.next(100);
        let b = if roll < 70 {
            a / syms * syms + rng.next(syms)
        } else if roll < 85 {
            p * dirs * files * syms + rng.next(dirs * files * syms)
        } else {
            rng.next(leaves.len())
        };
        if a == b {
            continue;
        }
        edges.push(
            json!({"id": format!("e{i}"), "kind": "calls", "source": src, "target": leaves[b].1}),
        );
    }
    json!({"nodes": nodes, "edges": edges})
}

#[derive(Clone, Copy, Debug)]
enum Patch {
    OneInFile,
    OneAcross,
    TenInOne,
    TenSpread,
    RemoveNear,
    RemoveAcross,
}

const PATCHES: [Patch; 6] = [
    Patch::OneInFile,
    Patch::OneAcross,
    Patch::TenInOne,
    Patch::TenSpread,
    Patch::RemoveNear,
    Patch::RemoveAcross,
];

fn parent_of(doc: &Value) -> BTreeMap<String, Option<String>> {
    doc["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            (
                n["id"].as_str().unwrap().to_string(),
                n.get("parentId").and_then(|p| p.as_str()).map(String::from),
            )
        })
        .collect()
}

fn apply(doc: &Value, patch: Patch, rng: &mut Rng, tag: usize) -> Value {
    let mut doc = doc.clone();
    let parents = parent_of(&doc);
    let containers: BTreeSet<&String> = parents.values().flatten().collect();
    let leaves: Vec<String> = parents
        .keys()
        .filter(|k| !containers.contains(k))
        .cloned()
        .collect();
    let pick = |rng: &mut Rng| leaves[rng.next(leaves.len())].clone();
    let add = |doc: &mut Value, id: String, parent: Option<String>, other: &str, k: usize| {
        let mut n = json!({"id": id, "kind": "fn", "label": id});
        if let Some(p) = parent {
            n["parentId"] = json!(p);
        }
        doc["nodes"].as_array_mut().unwrap().push(n);
        doc["edges"].as_array_mut().unwrap().push(
            json!({"id": format!("pe{tag}_{k}"), "kind": "calls", "source": id, "target": other}),
        );
    };
    match patch {
        Patch::OneInFile => {
            let l = pick(rng);
            add(&mut doc, format!("pn{tag}"), parents[&l].clone(), &l, 0);
        }
        Patch::OneAcross => {
            let l = pick(rng);
            let other = pick(rng);
            add(&mut doc, format!("pn{tag}"), parents[&l].clone(), &other, 0);
        }
        Patch::TenInOne => {
            let l = pick(rng);
            for k in 0..10 {
                add(&mut doc, format!("pn{tag}_{k}"), parents[&l].clone(), &l, k);
            }
        }
        Patch::TenSpread => {
            for k in 0..10 {
                let l = pick(rng);
                add(&mut doc, format!("pn{tag}_{k}"), parents[&l].clone(), &l, k);
            }
        }
        Patch::RemoveNear | Patch::RemoveAcross => {
            let edges = doc["edges"].as_array().unwrap();
            let near = matches!(patch, Patch::RemoveNear);
            let cands: Vec<usize> = (0..edges.len())
                .filter(|&i| {
                    let (s, t) = (
                        edges[i]["source"].as_str().unwrap(),
                        edges[i]["target"].as_str(),
                    );
                    let Some(t) = t else { return false };
                    (parents.get(s) == parents.get(t)) == near
                })
                .collect();
            if !cands.is_empty() {
                let i = cands[rng.next(cands.len())];
                doc["edges"].as_array_mut().unwrap().remove(i);
            }
        }
    }
    doc
}

fn graph(doc: &Value) -> Graph {
    serde_json::from_value(doc.clone()).expect("graph")
}

struct Layout {
    plans: LayeredPlans,
    plan: Plan,
    millis: u128,
}

fn lay_out(doc: &Value) -> Layout {
    let g = graph(doc);
    let options = LayoutOptions::default();
    let t = Instant::now();
    let plans = arqlet_layout::layered_plans(&g, &options);
    let millis = t.elapsed().as_millis();
    let plan = abstract_routing::build(&g, &plans).expect("abstract plan");
    Layout {
        plans,
        plan,
        millis,
    }
}

fn content_key(plan: &AreaPlan) -> String {
    let skip: BTreeSet<&String> = plan.borders.values().chain(plan.sides.values()).collect();
    let ranks: Vec<Vec<&String>> = plan
        .ranks
        .iter()
        .map(|r| r.iter().filter(|e| !skip.contains(e)).collect::<Vec<_>>())
        .filter(|r| !r.is_empty())
        .collect();
    format!(
        "{}{}{:?}{:?}{:?}",
        plan.vertical, plan.reversed, ranks, plan.chains, plan.reversed_links
    )
}

/// The membership of the ranks and the chains, without the order inside a rank (what stays when only the order moves).
fn content_set_key(plan: &AreaPlan) -> String {
    let skip: BTreeSet<&String> = plan.borders.values().chain(plan.sides.values()).collect();
    let ranks: Vec<BTreeSet<&String>> = plan
        .ranks
        .iter()
        .map(|r| {
            r.iter()
                .filter(|e| !skip.contains(e))
                .collect::<BTreeSet<_>>()
        })
        .filter(|r| !r.is_empty())
        .collect();
    format!(
        "{}{}{:?}{:?}",
        plan.vertical, plan.reversed, ranks, plan.chains
    )
}

fn contract_key(plan: &AreaPlan) -> String {
    let by_dummy: BTreeMap<&String, (&str, &String)> = plan
        .borders
        .iter()
        .map(|(e, d)| (d, ("b", e)))
        .chain(plan.sides.iter().map(|(e, d)| (d, ("s", e))))
        .collect();
    let rows: Vec<(usize, Vec<(&str, &String)>)> = plan
        .ranks
        .iter()
        .enumerate()
        .map(|(i, r)| {
            (
                i,
                r.iter()
                    .filter_map(|e| by_dummy.get(e).copied())
                    .collect::<Vec<_>>(),
            )
        })
        .filter(|(_, r)| !r.is_empty())
        .collect();
    format!("{rows:?}")
}

/// Per area: (elements of the ranks, sections, assignments).
fn units(l: &Layout) -> BTreeMap<String, (usize, usize, usize)> {
    let mut u: BTreeMap<String, (usize, usize, usize)> = BTreeMap::new();
    for (a, p) in &l.plans {
        u.entry(a.clone()).or_default().0 = p.ranks.iter().map(Vec::len).sum();
    }
    for e in &l.plan.edges {
        for s in &e.sections {
            u.entry(s.area.clone()).or_default().1 += 1;
        }
    }
    for c in &l.plan.channels {
        u.entry(c.area.clone()).or_default().2 += c.assignments.len();
    }
    u
}

fn edge_keys(l: &Layout) -> BTreeMap<String, (String, String)> {
    let mut lanes: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for c in &l.plan.channels {
        for a in &c.assignments {
            lanes.entry(a.edge.as_str()).or_default().push(format!(
                "{}/{}/{:?}/{:?}/{}",
                c.area, c.rank, a.from, a.to, a.slot
            ));
        }
    }
    l.plan
        .edges
        .iter()
        .map(|e| {
            (
                e.edge.clone(),
                (
                    format!("{:?}", e.sections),
                    format!("{:?}", lanes.get(e.edge.as_str())),
                ),
            )
        })
        .collect()
}

#[derive(Default)]
struct Row {
    containers: f64,
    content: f64,
    content_set: f64,
    contract: f64,
    both: f64,
    subtree: f64,
    edges: f64,
    path: f64,
    lane: f64,
    place_local: f64,
    route_local: f64,
    changed_areas: f64,
    after_ms: f64,
}

fn stable(
    a: &str,
    own: &BTreeMap<&str, (bool, bool)>,
    children: &BTreeMap<&str, Vec<&str>>,
) -> bool {
    if own.get(a).is_some_and(|o| !(o.0 && o.1)) {
        return false;
    }
    children
        .get(a)
        .is_none_or(|cs| cs.iter().all(|c| stable(c, own, children)))
}

/// `doc` is the patched graph (a patch adds leaves or edges only, so its containment is the one of both layouts).
fn compare(doc: &Value, before: &Layout, after: &Layout) -> Row {
    let parents = parent_of(doc);
    let mut children: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (c, p) in &parents {
        if let Some(p) = p {
            children.entry(p.as_str()).or_default().push(c.as_str());
        }
    }
    let areas: Vec<&String> = before
        .plans
        .keys()
        .filter(|k| after.plans.contains_key(*k) && k.as_str() != "<root>")
        .collect();
    let mut own: BTreeMap<&str, (bool, bool)> = BTreeMap::new();
    for a in &areas {
        let (x, y) = (&before.plans[*a], &after.plans[*a]);
        own.insert(
            a.as_str(),
            (
                content_key(x) == content_key(y),
                contract_key(x) == contract_key(y),
            ),
        );
    }
    if std::env::var_os("BC_DEBUG").is_some() {
        let (mut r, mut r_set, mut c, mut rl, mut d) = (0, 0, 0, 0, 0);
        for a in &areas {
            let (x, y) = (&before.plans[*a], &after.plans[*a]);
            r += (x.ranks != y.ranks) as usize;
            fn sorted(p: &AreaPlan) -> Vec<BTreeSet<&String>> {
                p.ranks.iter().map(|v| v.iter().collect()).collect()
            }
            r_set += (sorted(x) != sorted(y)) as usize;
            c += (x.chains != y.chains) as usize;
            rl += (x.reversed_links != y.reversed_links) as usize;
            d += (x.borders != y.borders || x.sides != y.sides) as usize;
        }
        eprintln!("differ: ranks {r} (as sets {r_set}) chains {c} reversed {rl} borders/sides {d}");
    }
    let n = areas.len() as f64;
    let pct = |k: usize| 100. * k as f64 / n.max(1.);
    let sub: BTreeSet<&str> = areas
        .iter()
        .map(|a| a.as_str())
        .filter(|a| stable(a, &own, &children))
        .collect();
    let (ub, ua) = (units(before), units(after));
    let (mut tp, mut tr, mut lp, mut lr) = (0f64, 0f64, 0f64, 0f64);
    for (a, v) in &ua {
        tp += v.0 as f64;
        tr += (v.1 + v.2) as f64;
        if sub.contains(a.as_str()) && ub.get(a) == Some(v) {
            lp += v.0 as f64;
            lr += (v.1 + v.2) as f64;
        }
    }
    let (eb, ea) = (edge_keys(before), edge_keys(after));
    let shared: Vec<_> = eb.iter().filter(|(k, _)| ea.contains_key(*k)).collect();
    let path = shared.iter().filter(|(k, v)| ea[*k].0 == v.0).count();
    let lane = shared.iter().filter(|(k, v)| ea[*k] == **v).count();
    let e = shared.len().max(1) as f64;
    Row {
        containers: n,
        content: pct(own.values().filter(|o| o.0).count()),
        content_set: pct(areas
            .iter()
            .filter(|a| content_set_key(&before.plans[**a]) == content_set_key(&after.plans[**a]))
            .count()),
        contract: pct(own.values().filter(|o| o.1).count()),
        both: pct(own.values().filter(|o| o.0 && o.1).count()),
        subtree: pct(sub.len()),
        edges: shared.len() as f64,
        path: 100. * path as f64 / e,
        lane: 100. * lane as f64 / e,
        place_local: 100. * lp / tp.max(1.),
        route_local: 100. * lr / tr.max(1.),
        changed_areas: n - sub.len() as f64,
        after_ms: after.millis as f64,
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (name, doc, samples) = match args.first().map(String::as_str) {
        Some("synthetic") => {
            let n: usize = args[1].parse().unwrap();
            (
                format!("synthetic-{n}"),
                synthetic(n),
                args[2].parse::<usize>().unwrap(),
            )
        }
        Some("file") => {
            let text = std::fs::read_to_string(&args[1]).unwrap();
            let doc: Value = serde_json::from_str(&text).unwrap();
            let name = std::path::Path::new(&args[1])
                .file_stem()
                .unwrap()
                .to_string_lossy()
                .to_string();
            (name, doc, args[2].parse::<usize>().unwrap())
        }
        _ => panic!("usage: synthetic N SAMPLES | file PATH SAMPLES"),
    };
    let before = lay_out(&doc);
    let control = compare(&doc, &before, &lay_out(&doc));
    println!(
        "{}",
        json!({"graph": name, "nodes": doc["nodes"].as_array().unwrap().len(),
               "edges": doc["edges"].as_array().unwrap().len(), "areas": before.plans.len(),
               "layoutMs": before.millis, "controlSubtreePct": control.subtree, "controlLanePct": control.lane})
    );
    for patch in PATCHES {
        let mut rng = Rng(7);
        let mut sum = Row::default();
        for s in 0..samples {
            let patched = apply(&doc, patch, &mut rng, s);
            let after = lay_out(&patched);
            let r = compare(&patched, &before, &after);
            sum.containers += r.containers;
            sum.content += r.content;
            sum.content_set += r.content_set;
            sum.contract += r.contract;
            sum.both += r.both;
            sum.subtree += r.subtree;
            sum.edges += r.edges;
            sum.path += r.path;
            sum.lane += r.lane;
            sum.place_local += r.place_local;
            sum.route_local += r.route_local;
            sum.changed_areas += r.changed_areas;
            sum.after_ms += r.after_ms;
        }
        let k = samples as f64;
        let r = |x: f64| (x / k * 10.).round() / 10.;
        println!(
            "{}",
            json!({"graph": name, "patch": format!("{patch:?}"), "samples": samples, "containers": r(sum.containers),
                   "contentPct": r(sum.content), "contentSetPct": r(sum.content_set), "contractPct": r(sum.contract), "bothPct": r(sum.both),
                   "subtreeStablePct": r(sum.subtree), "changedAreas": r(sum.changed_areas),
                   "edgesCompared": r(sum.edges), "pathPct": r(sum.path), "lanePct": r(sum.lane),
                   "placementLocalPct": r(sum.place_local), "routingLocalPct": r(sum.route_local),
                   "afterMs": r(sum.after_ms)})
        );
    }
}
