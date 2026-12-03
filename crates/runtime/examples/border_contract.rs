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
use arqlet_layout::border_contract;
use arqlet_layout::layered_plan::LayeredPlans;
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

/// `doc` is the patched graph (a patch adds leaves or edges only, so its containment is the one of both layouts).
fn compare(doc: &Value, before: &Layout, after: &Layout) -> Row {
    let area_of: BTreeMap<String, String> = parent_of(doc)
        .into_iter()
        .map(|(id, p)| (id, p.unwrap_or_else(|| "<root>".into())))
        .collect();
    let st = border_contract::compare(
        &border_contract::contracts(&before.plans),
        &border_contract::contracts(&after.plans),
        &area_of,
    );
    let count = |set: &BTreeSet<String>| set.iter().filter(|a| a.as_str() != "<root>").count();
    let root = before.plans.contains_key("<root>") && after.plans.contains_key("<root>");
    let n = (st.compared - usize::from(root)) as f64;
    let pct = |k: usize| 100. * k as f64 / n.max(1.);
    let sub: BTreeSet<&str> = st.subtree.iter().map(String::as_str).collect();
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
        content: pct(count(&st.content)),
        content_set: pct(count(&st.membership)),
        contract: pct(count(&st.contract)),
        both: pct(count(&st.both)),
        subtree: pct(count(&st.subtree)),
        edges: shared.len() as f64,
        path: 100. * path as f64 / e,
        lane: 100. * lane as f64 / e,
        place_local: 100. * lp / tp.max(1.),
        route_local: 100. * lr / tr.max(1.),
        changed_areas: n - count(&st.subtree) as f64,
        after_ms: after.millis as f64,
    }
}

/// The patch path (`stableOrder`, ADR 0035): the patched graph laid out as an import, as today's patch (the earlier drawing,
/// every node placed again) and as that patch with `stableOrder`; stability of the plans against the drawing before the patch,
/// and the quality of each result.
fn patch_path(name: &str, doc: &Value, samples: usize) {
    use arqlet_layout::layered_plan::AreaPlan;
    let contracts_of =
        |s: &arqlet_model::Snapshot| -> BTreeMap<String, border_contract::AreaContract> {
            s.layered_plans
                .iter()
                .filter_map(|(a, p)| {
                    AreaPlan::from_stored(p).map(|p| (a.clone(), border_contract::contract_of(&p)))
                })
                .collect()
        };
    let run = |g: &Graph, previous: Option<&arqlet_model::Snapshot>, stable: bool| {
        let options = LayoutOptions {
            stable_order: stable,
            ..LayoutOptions::default()
        };
        let dirty: BTreeSet<String> = g.nodes.iter().map(|n| n.id.clone()).collect();
        let t = Instant::now();
        let s = arqlet_layout::compute(g, previous, &dirty, &options).expect("layout");
        (s, t.elapsed().as_millis() as f64)
    };
    let base = graph(doc);
    let (before, before_ms) = run(&base, None, false);
    let before_contracts = contracts_of(&before);
    println!(
        "{}",
        json!({"graph": name, "nodes": base.nodes.len(), "edges": base.edges.len(),
               "storedAreas": before.layered_plans.len(), "importMs": before_ms})
    );
    for patch in PATCHES {
        let mut rng = Rng(7);
        let mut acc: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
        for s in 0..samples {
            let patched = apply(doc, patch, &mut rng, s);
            let g = graph(&patched);
            let area_of: BTreeMap<String, String> = parent_of(&patched)
                .into_iter()
                .map(|(id, p)| (id, p.unwrap_or_else(|| "<root>".into())))
                .collect();
            let variants = [
                ("import", run(&g, None, false)),
                ("patch", run(&g, Some(&before), false)),
                ("stable", run(&g, Some(&before), true)),
            ];
            for (label, (snap, ms)) in &variants {
                let m = arqlet_layout::published_metrics(snap).expect("metrics");
                let st = border_contract::compare(&before_contracts, &contracts_of(snap), &area_of);
                if std::env::var_os("BC_DEBUG").is_some() {
                    eprintln!(
                        "{label}: compared {} content {} membership {} contract {} subtree {}",
                        st.compared,
                        st.content.len(),
                        st.membership.len(),
                        st.contract.len(),
                        st.subtree.len()
                    );
                }
                if std::env::var_os("BC_DEBUG2").is_some() && *label == "stable" {
                    let after = contracts_of(snap);
                    for (a, b) in &before_contracts {
                        if let Some(x) = after.get(a).filter(|_| !st.membership.contains(a)) {
                            eprintln!(
                                "area {a}: before {:?} after {:?} vertical {} {} reversed {} {}",
                                b.ranks.iter().map(Vec::len).collect::<Vec<_>>(),
                                x.ranks.iter().map(Vec::len).collect::<Vec<_>>(),
                                b.vertical,
                                x.vertical,
                                b.reversed,
                                x.reversed
                            );
                        }
                    }
                }
                let n = (st.compared as f64 - 1.).max(1.);
                let count = |set: &BTreeSet<String>| {
                    set.iter().filter(|a| a.as_str() != "<root>").count() as f64
                };
                let mut put = |key: &'static str, v: f64| acc.entry(key).or_default().push(v);
                let k = |suffix: &str| -> &'static str {
                    Box::leak(format!("{label}.{suffix}").into_boxed_str())
                };
                put(k("subtreePct"), 100. * count(&st.subtree) / n);
                put(k("bothPct"), 100. * count(&st.both) / n);
                put(k("contractPct"), 100. * count(&st.contract) / n);
                put(k("membershipPct"), 100. * count(&st.membership) / n);
                put(k("crossings"), m.crossings as f64);
                put(k("bends"), m.bends as f64);
                put(k("lineNodeHits"), m.line_node_hits as f64);
                put(k("ms"), *ms);
            }
        }
        let mean = |v: &Vec<f64>| (v.iter().sum::<f64>() / v.len() as f64 * 10.).round() / 10.;
        let out: BTreeMap<String, f64> =
            acc.iter().map(|(k, v)| (k.to_string(), mean(v))).collect();
        println!(
            "{}",
            json!({"graph": name, "patch": format!("{patch:?}"), "samples": samples, "mean": out})
        );
    }
}

/// `patchtime`: the time of one patch (kind from `BC_PATCH`, default a node and an edge in a file) laid out three ways: an
/// import, `stableOrder` with every node placed again (today's fallback), and `stableOrder` with `fixedBlocks`. Phase times
/// need `--features benchmark-timings`. Quality is that of `published_metrics`; `BC_VARIANTS` (comma list of
/// import,stable,fixed) selects the variants.
fn patch_time(name: &str, doc: &Value, samples: usize, kind: Patch) {
    let base = graph(doc);
    let all = |g: &Graph| -> BTreeSet<String> { g.nodes.iter().map(|n| n.id.clone()).collect() };
    let (before, _) = arqlet_layout::compute_counted(
        &base,
        None,
        &all(&base),
        &LayoutOptions {
            stable_order: true,
            fixed_blocks: true,
            ..LayoutOptions::default()
        },
    )
    .expect("import");
    let variants = std::env::var("BC_VARIANTS").unwrap_or_else(|_| "import,stable,fixed".into());
    let mut rng = Rng(7);
    for s in 0..samples {
        let patched = apply(doc, kind, &mut rng, s);
        let g = graph(&patched);
        for label in variants.split(',') {
            let (previous, options) = match label {
                "import" => (None, LayoutOptions::default()),
                "stable" => (
                    Some(&before),
                    LayoutOptions {
                        stable_order: true,
                        ..LayoutOptions::default()
                    },
                ),
                _ => (
                    Some(&before),
                    LayoutOptions {
                        stable_order: true,
                        fixed_blocks: true,
                        ..LayoutOptions::default()
                    },
                ),
            };
            let t = Instant::now();
            let (snap, c) =
                arqlet_layout::compute_counted(&g, previous, &all(&g), &options).expect("layout");
            let ms = t.elapsed().as_secs_f64() * 1000.;
            let m = arqlet_layout::published_metrics(&snap).expect("metrics");
            let n = |x: u64| (x as f64 / 1e6).round();
            println!(
                "{}",
                json!({"graph": name, "patch": format!("{kind:?}"), "sample": s, "variant": label,
                       "nodes": g.nodes.len(), "ms": ms.round(), "placementMs": n(c.placement_nanos),
                       "routingMs": n(c.routing_nanos), "constructionMs": n(c.abstract_completion.construction_nanos),
                       "growthMs": n(c.abstract_completion.growth_nanos), "planMs": n(c.abstract_completion.abstract_plan_nanos),
                       "crossings": m.crossings, "bends": m.bends, "lineNodeHits": m.line_node_hits,
                       "diagnostics": snap.layout_diagnostics.iter().filter(|d| d.contains("ixed block")).collect::<Vec<_>>()})
            );
        }
    }
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let patch_mode = args.first().map(String::as_str) == Some("patchpath");
    if patch_mode {
        args.remove(0);
    }
    let time_mode = args.first().map(String::as_str) == Some("patchtime");
    if time_mode {
        args.remove(0);
    }
    // `import synthetic N 1`: one default import (factor-ten spike, 2026-12-03); prints the counters as one JSON line.
    if args.first().map(String::as_str) == Some("import") {
        args.remove(0);
        let n: usize = args[1].parse().unwrap();
        let doc = synthetic(n);
        if let Some(path) = std::env::var_os("BC_DUMP") {
            std::fs::write(path, serde_json::to_vec(&doc).unwrap()).unwrap(); // the graph, for other engines
            if std::env::var_os("BC_DUMP_ONLY").is_some() {
                return;
            }
        }
        let g = graph(&doc);
        let dirty: BTreeSet<String> = g.nodes.iter().map(|x| x.id.clone()).collect();
        if let Some(ms) = std::env::var("BC_WAIT_MS")
            .ok()
            .and_then(|v| v.parse().ok())
        {
            std::thread::sleep(std::time::Duration::from_millis(ms)); // time to attach `sample`
        }
        let t = Instant::now();
        let (snap, c) = arqlet_layout::compute_counted(&g, None, &dirty, &LayoutOptions::default())
            .expect("layout");
        let ms = t.elapsed().as_secs_f64() * 1000.;
        let m = arqlet_layout::published_metrics(&snap).expect("metrics");
        let t = Instant::now();
        let serialized = serde_json::to_vec(&snap).unwrap_or_default();
        let bytes = serialized.len();
        // FNV-1a of the snapshot JSON: equal for equal output (the quadratic hunt compares builds by it).
        let hash = serialized.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
        });
        let ser_ms = t.elapsed().as_secs_f64() * 1000.;
        let q = |x: u64| (x as f64 / 1e6 * 10.).round() / 10.;
        let a = &c.abstract_completion;
        println!(
            "{}",
            json!({"nodes": g.nodes.len(), "edges": g.edges.len(), "layoutMs": ms.round(), "serializeMs": ser_ms.round(),
                   "snapshotBytes": bytes, "snapshotHash": format!("{hash:016x}"), "placementMs": q(c.placement_nanos), "routingMs": q(c.routing_nanos),
                   "portResolutionMs": q(c.port_resolution_nanos), "repairMs": q(c.repair_nanos),
                   "separationMs": q(c.separation_nanos), "corridorGapMs": q(c.corridor_gap_nanos),
                   "planMs": q(a.abstract_plan_nanos), "growthMs": q(a.growth_nanos), "constructionMs": q(a.construction_nanos),
                   "seedPrepMs": q(a.seed_preparation_nanos), "fallbackMs": q(a.fallback_nanos),
                   "trackRepairMs": q(a.track_repair_nanos), "finalizationMs": q(a.finalization_nanos),
                   "trackConflictMs": q(a.track_conflict_check_nanos),
                   "layoutPasses": c.layout_passes, "placementPasses": c.placement_passes, "orderingPasses": c.ordering_passes,
                   "crossings": m.crossings, "bends": m.bends, "lineNodeHits": m.line_node_hits})
        );
        return;
    }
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
    if patch_mode {
        patch_path(&name, &doc, samples);
        return;
    }
    if time_mode {
        let kind = match std::env::var("BC_PATCH").as_deref() {
            Ok("OneAcross") => Patch::OneAcross,
            Ok("TenInOne") => Patch::TenInOne,
            Ok("TenSpread") => Patch::TenSpread,
            Ok("RemoveNear") => Patch::RemoveNear,
            Ok("RemoveAcross") => Patch::RemoveAcross,
            _ => Patch::OneInFile,
        };
        patch_time(&name, &doc, samples, kind);
        return;
    }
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
