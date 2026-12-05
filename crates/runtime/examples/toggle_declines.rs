//! Decline statistics of `localToggle` (provisional; benchmarks/results/toggle-declines-20261203.md).
//! For a graph (a dataset file or the synthetic nested one), a view variant and a sample of its containers: make the container
//! visible (its closed ancestors are opened first, unmeasured), toggle it, then toggle it back, with `localToggle` on and
//! with it off (the full layout), and print one JSON line per measured toggle: whether it was local, the decline reason,
//! times, quality of both, and the share of edges across containers in the result.
//!
//!   cargo run --release -p arqlet-runtime --example toggle_declines -- NAME GRAPH.json|synthetic:N VARIANT MAX [ONLY_KIND]
//!
//! VARIANT: `collapsed` (levelOfDetail depth 0), `open1` (depth 1: the top level open), `open-all` (depth 99: everything
//! open); each with the suffix `-cross` the edges are not lifted (edges between containers stay real edges); with the suffix
//! `-individual`, `-bundled` or `-auto` (round 3, ADR 0038) the view is laid out with `separateContainers` and that
//! `crossingEdges`, and a toggle counts as local when the containers are laid out again selectively (`Local toggle:`).
//! `synthetic-dep:N` is the synthetic graph with the edges across packages along 4 dependencies of each package.
use arqlet_model::{Graph, LayoutOptions, LevelOfDetail, Snapshot};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Instant;

fn toggle(s: &Snapshot, id: &str) -> Result<(Snapshot, f64), String> {
    let t = Instant::now();
    let r = arqlet_runtime::toggle_container(s, s.revision, s.layout_version, id)?;
    Ok((r, t.elapsed().as_secs_f64() * 1000.))
}

/// The phases of the separate layout a toggle just made (needs `--features benchmark-timings`), in milliseconds.
fn phases() -> Value {
    let ns = |n: u64| (n as f64 / 1e4).round() / 100.;
    match arqlet_runtime::take_separate_stats() {
        Some(st) => json!({
            "prepare": ns(st.prepare_nanos), "plan": ns(st.plan_nanos),
            "levels": st.level_nanos.iter().map(|n| ns(*n)).collect::<Vec<_>>(), "assemble": ns(st.assemble_nanos),
        }),
        None => Value::Null,
    }
}

fn reason(s: &Snapshot) -> (&'static str, String) {
    if let Some(d) = s
        .layout_diagnostics
        .iter()
        .find(|d| d.starts_with("Local toggle declined: "))
    {
        let text = d.trim_start_matches("Local toggle declined: ");
        let category = if text.contains("had to be repaired") {
            "more than a quarter of the routes repaired"
        } else if text.starts_with("route of") && text.contains("meet its ports") {
            "a route does not meet its port"
        } else if text.starts_with("route of") {
            "a route is not orthogonal"
        } else if text.starts_with("no route for edge") {
            "an edge without a route"
        } else if text.starts_with("no port for edge")
            || text.starts_with("no resolved port")
            || text.starts_with("no earlier port")
            || text.contains("without an earlier box")
            || text.contains("without a box")
        {
            "a port is missing"
        } else if text.starts_with("pins, bundles") {
            "pins, bundles, buses, hubs or straight edges"
        } else if text.starts_with("an edge between nodes of different containers") {
            "an edge between containers"
        } else if text.starts_with("an area without a layered plan") {
            "an area without a layered plan"
        } else if text.starts_with("earlier drawing without routes") {
            "earlier drawing without routes"
        } else {
            "other"
        };
        return ("declined", format!("{category}|{text}"));
    }
    if s.layout_diagnostics
        .iter()
        .any(|d| d.starts_with("Local toggle:"))
    {
        return ("local", String::new());
    }
    ("not-attempted", String::new())
}

/// The containers a toggle with `separateContainers` laid out again, took over and carried (from its diagnostic).
fn taken(s: &Snapshot) -> (usize, usize, usize) {
    let Some(d) = s
        .layout_diagnostics
        .iter()
        .find(|d| d.starts_with("Local toggle: separate containers, "))
    else {
        return (0, 0, 0);
    };
    let n: Vec<usize> = d
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|t| t.parse().ok())
        .collect();
    // "N of M containers laid out again, K taken over, C carried"
    (
        n.first().copied().unwrap_or(0),
        n.get(2).copied().unwrap_or(0),
        n.get(3).copied().unwrap_or(0),
    )
}

fn metrics(s: &Snapshot) -> (usize, usize, usize) {
    let m = arqlet_layout::published_metrics(s).expect("metrics");
    (m.crossings, m.bends, m.line_node_hits)
}

fn cross_share(s: &Snapshot) -> (usize, usize) {
    let parent: BTreeMap<&str, Option<&str>> = s
        .graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let mut cross = 0;
    let mut all = 0;
    for e in s.graph.edges.iter() {
        let Some(t) = e.target.as_deref() else {
            continue;
        };
        all += 1;
        if parent.get(e.source.as_str()) != parent.get(t) {
            cross += 1;
        }
    }
    (cross, all)
}

fn main() {
    arqlet_model::clock::install(|| 0.);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (name, source, variant) = (&args[0], &args[1], &args[2]);
    let max: usize = args[3].parse().unwrap();
    let only = args.get(4).cloned();
    let doc: Value = if let Some(n) = source.strip_prefix("synthetic-dep:") {
        std::env::set_var("SYNTH_DEPS", "4");
        synthetic(n.parse().unwrap())
    } else if let Some(n) = source.strip_prefix("synthetic:") {
        synthetic(n.parse().unwrap())
    } else {
        serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap()
    };
    let graph: Graph = match serde_json::from_value(doc) {
        Ok(g) => g,
        Err(e) => {
            println!(
                "{}",
                json!({"view": name, "variant": variant, "error": format!("graph: {e}")})
            );
            return;
        }
    };
    // Round 4: the suffix `-carry` turns `carryToggle` on for the continued layout (the full layout it is compared with is unchanged).
    let carry = variant.ends_with("-carry");
    let variant = &variant.trim_end_matches("-carry").to_string();
    let depth = match variant.as_str() {
        "collapsed" => 0,
        v if v.starts_with("open-all") => 99,
        _ => 1,
    };
    let mut options = LayoutOptions {
        level_of_detail: Some(LevelOfDetail {
            depth: Some(depth),
            ..LevelOfDetail::default()
        }),
        ..LayoutOptions::default()
    };
    if variant.ends_with("-cross") {
        options.lift_edges = Some(arqlet_model::LiftEdges::Off);
    }
    for (suffix, mode) in [
        ("-individual", arqlet_model::CrossingEdges::Individual),
        ("-bundled", arqlet_model::CrossingEdges::Bundled),
        ("-auto", arqlet_model::CrossingEdges::Auto),
    ] {
        if variant.ends_with(suffix) {
            options.separate_containers = true;
            options.crossing_edges = Some(mode);
        }
    }
    let on_options = LayoutOptions {
        local_toggle: true,
        carry_toggle: carry,
        ..options.clone()
    };
    let parent: BTreeMap<&str, &str> = graph
        .nodes
        .iter()
        .filter_map(|n| Some((n.id.as_str(), n.parent_id.as_deref()?)))
        .collect();
    let mut containers: Vec<&str> = graph
        .nodes
        .iter()
        .filter(|n| {
            graph
                .nodes
                .iter()
                .any(|m| m.parent_id.as_deref() == Some(n.id.as_str()))
        })
        .map(|n| n.id.as_str())
        .collect();
    containers.sort();
    let step = containers.len().div_ceil(max.max(1)).max(1);
    let sample: Vec<&str> = containers.iter().copied().step_by(step).collect();
    let (s_on, s_off) = match (
        arqlet_runtime::import_graph_with(graph.clone(), 10_000, &on_options),
        arqlet_runtime::import_graph_with(graph.clone(), 10_000, &options),
    ) {
        (Ok(a), Ok(b)) => (a, b),
        (a, b) => {
            println!(
                "{}",
                json!({"view": name, "variant": variant, "containers": containers.len(),
                       "error": format!("import: {:?} {:?}", a.err(), b.err())})
            );
            return;
        }
    };
    if std::env::var("TOGGLE_DIAG").is_ok() {
        for d in s_on
            .layout_diagnostics
            .iter()
            .filter(|d| d.starts_with("separateContainers") || d.starts_with("Local toggle"))
        {
            eprintln!("IMPORT DIAGNOSTIC: {d}");
        }
    }
    println!(
        "{}",
        json!({"view": name, "variant": variant, "summary": true, "nodes": graph.nodes.len(), "containers": containers.len(),
               "sampled": sample.len(), "visibleAtStart": s_on.boxes.len()})
    );
    for c in sample {
        // The closed ancestors, outermost first.
        let mut chain = Vec::new();
        let mut at = parent.get(c).copied();
        while let Some(p) = at {
            chain.push(p);
            at = parent.get(p).copied();
        }
        chain.reverse();
        let mut on = s_on.clone();
        let mut off = s_off.clone();
        let mut ok = true;
        let mut opened = 0;
        for a in &chain {
            if on.collapsed_ids.iter().any(|x| x == a) {
                match (toggle(&on, a), toggle(&off, a)) {
                    (Ok((x, _)), Ok((y, _))) => {
                        on = x;
                        off = y;
                        opened += 1;
                    }
                    (x, y) => {
                        println!(
                            "{}",
                            json!({"view": name, "variant": variant, "container": c, "error": format!("ancestor {a}: {:?} {:?}", x.err(), y.err())})
                        );
                        ok = false;
                        break;
                    }
                }
            }
        }
        if !ok {
            continue;
        }
        let others_open =
            on.collapsed_ids.len() != s_on.collapsed_ids.len() || opened > 0 || depth > 0;
        for round in 0..2 {
            let kind = if on.collapsed_ids.iter().any(|x| x == c) {
                "expand"
            } else {
                "collapse"
            };
            let a = toggle(&on, c);
            let phases_on = phases();
            let b = toggle(&off, c);
            let (Ok((a, ms_on)), Ok((b, ms_off))) = (a, b) else {
                println!(
                    "{}",
                    json!({"view": name, "variant": variant, "container": c, "kind": kind, "error": "toggle failed"})
                );
                break;
            };
            let (status, why) = reason(&a);
            let (qa, qb) = (metrics(&a), metrics(&b));
            let (cross, edges) = cross_share(&a);
            if only.as_deref().is_none_or(|k| k == kind) {
                println!(
                    "{}",
                    json!({"view": name, "variant": variant, "container": c, "kind": kind, "round": round,
                           "depth": chain.len(), "othersOpen": others_open, "status": status, "reason": why,
                           "msOn": (ms_on * 100.).round() / 100., "msOff": (ms_off * 100.).round() / 100.,
                           "crossingsOn": qa.0, "bendsOn": qa.1, "hitsOn": qa.2,
                           "crossingsOff": qb.0, "bendsOff": qb.1, "hitsOff": qb.2,
                           "geometryIssuesOn": a.geometry_issues.len(), "geometryIssuesOff": b.geometry_issues.len(),
                           "crossEdges": cross, "edges": edges, "visible": a.boxes.len(),
                           "containersLaidOut": taken(&a).0, "containersTakenOver": taken(&a).1, "containersCarried": taken(&a).2, "phasesMs": phases_on})
                );
            }
            on = a;
            off = b;
        }
    }
}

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
    let dependencies: usize = std::env::var("SYNTH_DEPS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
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
    let per_pkg = dirs * files * syms;
    let depends: Vec<Vec<usize>> = (0..pkgs)
        .map(|p| {
            let mut v: Vec<usize> = vec![];
            while v.len() < dependencies.min(pkgs - 1) {
                let q = rng.next(pkgs);
                if q != p && !v.contains(&q) {
                    v.push(q);
                }
            }
            v
        })
        .collect();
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
        } else if dependencies > 0 {
            let q = depends[p][rng.next(depends[p].len())];
            q * per_pkg + rng.next(per_pkg)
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
