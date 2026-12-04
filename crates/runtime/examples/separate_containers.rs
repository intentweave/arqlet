//! Measurement driver of the spike for `separateContainers` (ADR 0038, provisional): the import of one graph laid out as a whole
//! (today's default, single pass) and with every container on its own at 1 and N threads, with the quality of each drawing.
//!
//!   cargo run --release -p arqlet-runtime --features benchmark-timings --example separate_containers -- \
//!       synthetic N RUNS THREADS | file PATH LIMIT RUNS THREADS [skip-default]
//!
//! Prints one JSON line per mode (`default`, `separate-t1`, `separate-tN`): the minimum wall time of the layout over RUNS,
//! the metrics of the drawing (bends, crossings, area, line-node hits, geometry issues, edges whose route does not run from
//! its source to its target), the phases of the separate layout (prepare, plan, levels, root, assemble, the containers' work)
//! and whether the drawing is byte-identical between the thread counts. THREADS is the larger thread count (8).
use arqlet_model::{Graph, LayoutOptions, Rect, Snapshot};
use serde_json::{json, Value};
use std::collections::BTreeMap;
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

/// package > dir (5) > file (5) > symbol (8): 231 nodes per package; edges: 70 % in a file, 15 % in a package, 15 % across
/// (the form of `border_contract`, seed 1).
fn synthetic(n: usize) -> Value {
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

fn absolute(snapshot: &Snapshot) -> BTreeMap<String, Rect> {
    arqlet_layout::absolute_all(&snapshot.graph, &snapshot.boxes)
}

/// Edges whose route does not begin on the box of its source and end on the box of its target (1 unit of slack), and the
/// edges without a route.
fn endpoint_errors(snapshot: &Snapshot) -> (usize, usize) {
    let rects = absolute(snapshot);
    let on = |r: &Rect, p: &arqlet_model::Point| {
        p.x >= r.x - 1.
            && p.x <= r.x + r.width + 1.
            && p.y >= r.y - 1.
            && p.y <= r.y + r.height + 1.
    };
    let routes: BTreeMap<&str, &arqlet_model::Route> =
        snapshot.routes.iter().map(|r| (r.id.as_str(), r)).collect();
    let (mut wrong, mut missing) = (0, 0);
    for e in snapshot.graph.edges.iter() {
        let Some(route) = routes.get(e.id.as_str()) else {
            missing += 1;
            continue;
        };
        let (Some(first), Some(last)) = (route.points.first(), route.points.last()) else {
            missing += 1;
            continue;
        };
        let (Some(s), Some(t)) = (
            rects.get(&e.source),
            e.target.as_ref().and_then(|t| rects.get(t)),
        ) else {
            missing += 1;
            continue;
        };
        if !on(s, first) || !on(t, last) {
            wrong += 1;
        }
    }
    (wrong, missing)
}

fn debug_hits(snapshot: &Snapshot) {
    let rects = absolute(snapshot);
    let parents: std::collections::BTreeSet<&str> = snapshot
        .graph
        .nodes
        .iter()
        .filter_map(|n| n.parent_id.as_deref())
        .collect();
    let leaves: Vec<(&str, &Rect)> = snapshot
        .graph
        .nodes
        .iter()
        .filter(|n| !parents.contains(n.id.as_str()))
        .filter_map(|n| rects.get(&n.id).map(|r| (n.id.as_str(), r)))
        .collect();
    let mut shown = 0;
    for route in &snapshot.routes {
        for w in route.points.windows(2) {
            let (x0, x1) = (w[0].x.min(w[1].x), w[0].x.max(w[1].x));
            let (y0, y1) = (w[0].y.min(w[1].y), w[0].y.max(w[1].y));
            for (id, r) in &leaves {
                if x1 > r.x + 0.5
                    && x0 < r.x + r.width - 0.5
                    && y1 > r.y + 0.5
                    && y0 < r.y + r.height - 0.5
                    && shown < 6
                {
                    shown += 1;
                    let e = snapshot
                        .graph
                        .edges
                        .iter()
                        .find(|e| e.id == route.id)
                        .unwrap();
                    eprintln!(
                        "HIT edge {} ({} -> {:?}) through {} {:?}; segment {:?}->{:?}\n  route {:?}",
                        route.id, e.source, e.target, id, r, w[0], w[1],
                        route.points.iter().map(|p| (p.x.round(), p.y.round())).collect::<Vec<_>>()
                    );
                }
            }
        }
    }
}

fn quality(snapshot: &Snapshot) -> Value {
    if std::env::var("SEPARATE_HITS").is_ok() {
        debug_hits(snapshot);
    }
    let (wrong, missing) = endpoint_errors(snapshot);
    match arqlet_layout::published_metrics(snapshot) {
        Ok(m) => json!({
            "bends": m.bends, "crossings": m.crossings, "area": m.area.round(), "width": m.width.round(),
            "height": m.height.round(), "lineNodeHits": m.line_node_hits, "length": m.length.round(),
            "containerTraversals": m.container_traversals, "siblingOverlaps": m.sibling_overlaps,
            "crossBranchOverlaps": m.cross_branch_overlaps, "geometryIssues": snapshot.geometry_issues.len(),
            "endpointErrors": wrong, "missingRoutes": missing,
            "routingIssues": snapshot.routing_issues.len(),
            "passThroughRoot": snapshot.routing_issues.iter().filter(|m| m.starts_with("<root>:") && m.contains("passes through")).count(),
            "passThroughInner": snapshot.routing_issues.iter().filter(|m| !m.starts_with("<root>:") && m.contains("passes through")).count(),
            "firstIssues": snapshot.routing_issues.iter().filter(|m| !m.contains("Abstract capacity") && !m.contains("Single pass:")).take(6).map(|m| m.chars().take(160).collect::<String>()).collect::<Vec<_>>(),
        }),
        Err(e) => json!({"metricsError": e, "endpointErrors": wrong, "missingRoutes": missing}),
    }
}

fn load_average() -> f64 {
    std::process::Command::new("sh")
        .arg("-c")
        .arg("uptime | sed 's/.*load averages*: //' | awk '{print $1}' | tr , .")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(-1.)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (graph_value, name, limit, runs, threads, skip_default): (
        Value,
        String,
        usize,
        usize,
        usize,
        bool,
    ) = match args.first().map(String::as_str) {
        Some("synthetic") => {
            let n: usize = args[1].parse().unwrap();
            let doc = synthetic(n);
            if let Ok(path) = std::env::var("SEPARATE_DUMP") {
                std::fs::write(path, doc.to_string()).unwrap();
            }
            let count = doc["nodes"].as_array().unwrap().len();
            (
                doc,
                format!("synthetic-{n}"),
                count,
                args[2].parse().unwrap(),
                args[3].parse().unwrap(),
                args.get(4).map(String::as_str) == Some("skip-default"),
            )
        }
        Some("file") => {
            let text = std::fs::read_to_string(&args[1]).unwrap();
            let name = std::path::Path::new(&args[1])
                .file_stem()
                .unwrap()
                .to_string_lossy()
                .to_string();
            (
                serde_json::from_str(&text).unwrap(),
                name,
                args[2].parse().unwrap(),
                args[3].parse().unwrap(),
                args[4].parse().unwrap(),
                args.get(5).map(String::as_str) == Some("skip-default"),
            )
        }
        _ => panic!("synthetic N RUNS THREADS | file PATH LIMIT RUNS THREADS [skip-default]"),
    };
    let graph: Graph = serde_json::from_value(graph_value).unwrap();
    let load = load_average();
    let mut identical: Option<bool> = None;
    let mut first_json: Option<String> = None;
    let modes: Vec<(String, bool, usize)> = {
        let mut v = vec![];
        if !skip_default {
            v.push(("default".to_string(), false, 1));
        }
        v.push(("separate-t1".to_string(), true, 1));
        v.push((format!("separate-t{threads}"), true, threads));
        v
    };
    for (mode, separate, t) in modes {
        let options = LayoutOptions {
            separate_containers: separate,
            ..Default::default()
        };
        arqlet_runtime::set_import_threads(t);
        arqlet_runtime::set_import_hybrid(std::env::var("SEPARATE_HYBRID").ok().and_then(|v| {
            let (a, b) = v.split_once(',')?;
            Some((a.parse().ok()?, b.parse().ok()?))
        }));
        arqlet_runtime::set_import_simple(
            std::env::var("SEPARATE_VARIANT").is_ok_and(|v| v == "simple"),
        );
        let mut best = f64::MAX;
        let mut times = vec![];
        let mut snapshot: Option<Snapshot> = None;
        let mut stats = None;
        for _ in 0..runs.max(1) {
            let g = graph.clone();
            let started = Instant::now();
            // A synthetic graph is laid out directly (the import's view limit is 10 000 nodes); a file goes through the import.
            let result = if name.starts_with("synthetic") {
                let all: std::collections::BTreeSet<String> =
                    g.nodes.iter().map(|n| n.id.clone()).collect();
                if separate {
                    arqlet_runtime::layout_separate(&g, &options, t)
                        .map(|s| (s, Default::default()))
                } else {
                    arqlet_layout::compute_counted(&g, None, &all, &options)
                }
            } else {
                arqlet_runtime::import_graph_counted(g, limit, &options)
            };
            let ms = started.elapsed().as_secs_f64() * 1000.;
            times.push((ms * 10.).round() / 10.);
            let (s, _) = match result {
                Ok(r) => r,
                Err(e) => {
                    println!("{}", json!({"form": name, "mode": mode, "error": e}));
                    break;
                }
            };
            if ms < best {
                best = ms;
                stats = arqlet_runtime::take_separate_stats();
            }
            snapshot = Some(s);
        }
        let Some(s) = snapshot else { continue };
        if separate {
            let text = serde_json::to_string(&s).unwrap();
            match &first_json {
                None => first_json = Some(text),
                Some(first) => identical = Some(*first == text),
            }
        }
        let ns = |n: u64| (n as f64 / 1e5).round() / 10.;
        let phases = stats.map(|st| {
            let root = st.level_nanos.last().copied().unwrap_or(0);
            let inner: u64 = st.level_nanos.iter().rev().skip(1).sum();
            json!({
                "prepareMs": ns(st.prepare_nanos), "planMs": ns(st.plan_nanos),
                "levelsMs": st.level_nanos.iter().map(|n| ns(*n)).collect::<Vec<_>>(),
                "innerWallMs": ns(inner), "rootMs": ns(root), "assembleMs": ns(st.assemble_nanos),
                "containerWorkMs": ns(st.container_work_nanos), "containers": st.containers, "globalPlan": st.global_plan,
                "rootPhasesMs": st.root_phases.iter().map(|(k, v)| json!([k, ns(*v)])).collect::<Vec<_>>(),
            })
        });
        let diagnostics: Vec<&String> = s
            .layout_diagnostics
            .iter()
            .filter(|d| d.starts_with("separateContainers"))
            .collect();
        println!(
            "{}",
            json!({
                "form": name, "mode": mode, "threads": t, "nodes": s.graph.nodes.len(),
                "edges": s.graph.edges.len(), "layoutMs": (best * 10.).round() / 10., "runsMs": times,
                "load1": load, "quality": quality(&s), "phases": phases, "diagnostics": diagnostics,
                "identicalAcrossThreads": if mode.starts_with("separate-t") && t > 1 { json!(identical) } else { Value::Null },
            })
        );
    }
}
