//! Measurement for the default of `localToggle` and the lifting rule (ADR 0037, benchmarks/results/local-toggle-default-20261204.md);
//! derived from `toggle_declines.rs`, with the configurations (a) today, (b) `localToggle` + `liftEdges`, (c) `localToggle` +
//! `liftEdges: "auto"` and the import time and quality per configuration.
//! For a graph (a dataset file or the synthetic nested one), a view variant and a sample of its containers: make the container
//! visible (its closed ancestors are opened first, unmeasured), toggle it, then toggle it back, with `localToggle` on and
//! with it off (the full layout), and print one JSON line per measured toggle: whether it was local, the decline reason,
//! times, quality of both, and the share of edges across containers in the result.
//!
//!   cargo run --release -p arqlet-runtime --example toggle_default -- NAME GRAPH.json|synthetic:N VARIANT MAX CONFIG [ONLY_KIND]
//!
//! CONFIG: `today` (nothing set), `lift0` (`lift` with the local path in small views too), `strict-` before a configuration
//! (the full shared-line check), `lift` (`localToggle`, `liftEdges: true`), `auto:T` (`localToggle`, `liftEdges: "auto"`,
//! `liftEdgesFrom: T`), `nolift` (`localToggle`, `liftEdges: false`).
//!
//! A `rule-` prefix (`rule-lift`) measures `localToggleAuto` (the rule of ADR 0037, #440) instead of `localToggle`; the diagnostic of a
//! toggle the rule skipped is absent and the row's status is `not-attempted`.
//!
//! VARIANT: `collapsed` (levelOfDetail depth 0), `open1` (depth 1: the top level open), `open-all` (depth 99: everything
//! open); each with the suffix `-cross` the edges are not lifted (edges between containers stay real edges).
use arqlet_model::{Graph, LayoutOptions, LevelOfDetail, Snapshot};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Instant;

fn toggle(s: &Snapshot, id: &str) -> Result<(Snapshot, f64), String> {
    let t = Instant::now();
    let r = arqlet_runtime::toggle_container(s, s.revision, s.layout_version, id)?;
    Ok((r, t.elapsed().as_secs_f64() * 1000.))
}

fn reason(s: &Snapshot) -> (&'static str, String) {
    if let Some(d) = s
        .layout_diagnostics
        .iter()
        .find(|d| d.starts_with("Local toggle declined: "))
    {
        let text = d.trim_start_matches("Local toggle declined: ");
        let category = if text.starts_with("work budget") {
            "work budget (deterministic step limit)"
        } else if text.contains("had to be repaired") {
            "more than a quarter of the routes repaired"
        } else if text.contains("share a line against") {
            "route pairs share a line (gate)"
        } else if text.contains("geometry issues against") {
            "more geometry issues than before (gate)"
        } else if text.contains("runs through the box") {
            "a new route runs through a box of its area (gate)"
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

fn metrics(s: &Snapshot) -> (usize, usize, usize) {
    let m = arqlet_layout::published_metrics(s).expect("metrics");
    (m.crossings, m.bends, m.line_node_hits)
}

/// (edges without a route, routes whose ends are not at the boxes of the edge's source and target in that direction). Routes
/// with the id of the edge or a bundle that carries it count as present; the check of direction is on the end points, with a
/// tolerance of 2 units around the box.
fn completeness(s: &Snapshot) -> (usize, usize) {
    let abs = arqlet_layout::absolute_all(&s.graph, &s.boxes);
    let routes: BTreeMap<&str, &arqlet_model::Route> =
        s.routes.iter().map(|r| (r.id.as_str(), r)).collect();
    let near = |p: &arqlet_model::Point, id: &str| {
        abs.get(id).is_none_or(|r| {
            p.x >= r.x - 2.
                && p.x <= r.x + r.width + 2.
                && p.y >= r.y - 2.
                && p.y <= r.y + r.height + 2.
        })
    };
    let (mut missing, mut wrong) = (0, 0);
    for e in s.graph.edges.iter() {
        let Some(t) = e.target.as_deref() else {
            continue;
        };
        match routes.get(e.id.as_str()) {
            None => missing += 1,
            Some(r) if r.points.len() < 2 => missing += 1,
            Some(r) => {
                if r.bundle_of.is_none()
                    && !(near(&r.points[0], &e.source) && near(r.points.last().unwrap(), t))
                {
                    wrong += 1;
                }
            }
        }
    }
    (missing, wrong)
}

fn hard(s: &Snapshot) -> usize {
    let m = arqlet_layout::published_metrics(s).expect("metrics");
    arqlet_layout::hard_violations(&m, s.options.required_clearance.is_some())
}

fn hard_parts(s: &Snapshot) -> [usize; 6] {
    let m = arqlet_layout::published_metrics(s).expect("metrics");
    [
        m.sibling_overlaps,
        m.cross_branch_overlaps,
        m.line_node_hits,
        m.container_traversals,
        m.shared_line_pairs,
        if s.options.required_clearance.is_some() {
            m.hug_pairs
        } else {
            0
        },
    ]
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
    let config = args[4].clone();
    let only = args.get(5).cloned();
    let doc: Value = match source.strip_prefix("synthetic:") {
        Some(n) => synthetic(n.parse().unwrap()),
        None => serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap(),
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
    let mut on_options = LayoutOptions {
        // `rule-` (ADR 0037, #440): `localToggleAuto` instead of `localToggle`, the rule decides per toggle.
        local_toggle: config != "today" && !config.starts_with("rule-"),
        local_toggle_auto: config.starts_with("rule-"),
        // The full shared-line check of the result is off by default; `strict-` in front of a configuration turns it on (the
        // local check against new shared lines is part of `localToggle` itself since ADR 0037's second measurement).
        local_toggle_strict: config.starts_with("strict-"),
        // `widen-` in front of a configuration turns on the widening of channels (`localToggleWiden`).
        local_toggle_widen: config.starts_with("widen-"),
        ..options.clone()
    };
    let config_name = config.clone();
    let config = config
        .trim_start_matches("strict-")
        .trim_start_matches("widen-")
        .trim_start_matches("rule-")
        .to_string();
    match config.as_str() {
        "lift" => on_options.lift_edges = Some(arqlet_model::LiftEdges::On),
        // Lifted, and the local path also in views below the lifting threshold.
        "lift0" => {
            on_options.lift_edges = Some(arqlet_model::LiftEdges::On);
            on_options.lift_edges_from = Some(0);
        }
        "nolift" => on_options.lift_edges = Some(arqlet_model::LiftEdges::Off),
        c if c.starts_with("auto:") => {
            on_options.lift_edges = Some(arqlet_model::LiftEdges::Auto);
            on_options.lift_edges_from = Some(c[5..].parse().unwrap());
        }
        _ => {}
    }
    // The fresh layout of the same view state: the configuration's options without `localToggle`.
    let options = LayoutOptions {
        local_toggle: false,
        local_toggle_auto: false,
        ..on_options.clone()
    };
    let nonsib = arqlet_runtime::edges_between_non_siblings(&graph);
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
    // `TOGGLE_OFFSET=n` starts the sample n containers later (another sample of the same view).
    let offset: usize = std::env::var("TOGGLE_OFFSET")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    // `TOGGLE_CONTAINERS=a,b` measures only these containers (of the sample's step: set `max` high enough).
    let only_containers: Option<Vec<String>> = std::env::var("TOGGLE_CONTAINERS")
        .ok()
        .map(|v| v.split(',').map(str::to_string).collect());
    let sample: Vec<&str> = containers
        .iter()
        .copied()
        .skip(offset)
        .step_by(step)
        .filter(|c| {
            only_containers
                .as_ref()
                .is_none_or(|o| o.iter().any(|x| x == c))
        })
        .collect();
    let t_import = Instant::now();
    let imported = arqlet_runtime::import_graph_with(graph.clone(), 10_000, &on_options);
    let import_ms = t_import.elapsed().as_secs_f64() * 1000.;
    let (s_on, s_off) = match (
        imported,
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
    println!(
        "{}",
        json!({"view": name, "variant": variant, "summary": true, "nodes": graph.nodes.len(), "containers": containers.len(),
               "sampled": sample.len(), "visibleAtStart": s_on.boxes.len(),
               "config": config_name, "importMs": (import_ms * 100.).round() / 100., "nonSiblingEdges": nonsib,
               "lifted": s_on.options.lifts_edges(), "importCrossings": metrics(&s_on).0, "importBends": metrics(&s_on).1,
               "importHits": metrics(&s_on).2, "importGeometryIssues": s_on.geometry_issues.len(),
               "importMissing": completeness(&s_on).0, "importWrongDirection": completeness(&s_on).1, "importHard": hard(&s_on)})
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
            let hard_before = hard(&on);
            let (a, b) = (toggle(&on, c), toggle(&off, c));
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
                    json!({"view": name, "variant": variant, "config": config_name, "container": c, "kind": kind, "round": round,
                           "depth": chain.len(), "othersOpen": others_open, "status": status, "reason": why,
                           "localDiag": a.layout_diagnostics.iter().find(|d| d.starts_with("Local toggle")).cloned(),
                           "msOn": (ms_on * 100.).round() / 100., "msOff": (ms_off * 100.).round() / 100.,
                           "crossingsOn": qa.0, "bendsOn": qa.1, "hitsOn": qa.2,
                           "crossingsOff": qb.0, "bendsOff": qb.1, "hitsOff": qb.2,
                           "geometryIssuesOn": a.geometry_issues.len(), "geometryIssuesOff": b.geometry_issues.len(),
                           "crossEdges": cross, "edges": edges, "visible": a.boxes.len(),
                           "missingOn": completeness(&a).0, "wrongDirOn": completeness(&a).1,
                           "missingOff": completeness(&b).0, "wrongDirOff": completeness(&b).1,
                           "hardOn": hard(&a), "hardOff": hard(&b), "hardBefore": hard_before,
                           "hardPartsOn": hard_parts(&a), "hardPartsOff": hard_parts(&b),
                           "sharedLenOn": arqlet_layout::published_metrics(&a).unwrap().shared_line_length,
                           "sharedLenOff": arqlet_layout::published_metrics(&b).unwrap().shared_line_length})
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
