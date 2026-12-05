//! Measurement of `toggle` in a large layered view (provisional; benchmarks/results/toggle-local-*.md).
//! A synthetic package > dir > file > symbol graph, imported fully collapsed (`levelOfDetail` depth 0), then
//! expand a top-level container, expand a deep container (ancestors open), collapse. One JSON line per case and run:
//! total ms, phase times (host clock), crossings, bends, line-node hits, area, moved boxes, snapshot revision rules.
//!
//!   cargo run --release -p arqlet-runtime --example toggle_baseline -- N REPS [OPTIONS_JSON [cycles]]
//!
//! With `cycles`, REPS is the number of expand/collapse cycles (p0, then p0d0 inside it, closed again in reverse) on one
//! drawing: one line per cycle with the time of its four toggles, the area, and how many boxes moved against the start.
//!
//! `OPTIONS_JSON` is a patch over the defaults (for example `{"localToggle": true}`).
use arqlet_model::{Graph, LayoutOptions, LevelOfDetail, Snapshot};
use serde_json::{json, Value};
use std::time::Instant;

fn now() -> f64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.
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
    // Round 3: `SYNTH_DEPS=4` sends the edges across packages along 4 fixed dependencies of the package (as `separate_containers`
    // `synthetic-dep`): the same graph as there. Unset: a random leaf anywhere (the form of the earlier measurements).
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

fn moved(a: &Snapshot, b: &Snapshot) -> (usize, usize) {
    let mut same = 0;
    let mut moved = 0;
    for (id, bx) in &b.boxes {
        if let Some(old) = a.boxes.get(id) {
            if old == bx {
                same += 1;
            } else {
                moved += 1;
            }
        }
    }
    (same, moved)
}

fn area(s: &Snapshot) -> f64 {
    let (mut w, mut h) = (0f64, 0f64);
    for (id, b) in &s.boxes {
        if s.graph
            .nodes
            .iter()
            .any(|n| &n.id == id && n.parent_id.is_none())
        {
            w = w.max(b.x + b.width);
            h = h.max(b.y + b.height);
        }
    }
    (w * h).round()
}

fn toggle(s: &Snapshot, id: &str) -> (Snapshot, f64, arqlet_model::clock::Phases) {
    let _ = arqlet_model::clock::take();
    let t = Instant::now();
    let r = arqlet_runtime::toggle_container(s, s.revision, s.layout_version, id).expect("toggle");
    let ms = t.elapsed().as_secs_f64() * 1000.;
    (r, ms, arqlet_model::clock::take())
}

fn report(
    case: &str,
    n: usize,
    rep: usize,
    before: &Snapshot,
    after: &Snapshot,
    ms: f64,
    p: arqlet_model::clock::Phases,
) {
    let m = arqlet_layout::published_metrics(after).expect("metrics");
    let (same, mv) = moved(before, after);
    let bytes = serde_json::to_vec(after).map(|v| v.len()).unwrap_or(0);
    let r = |x: f64| (x * 10.).round() / 10.;
    println!(
        "{}",
        json!({"case": case, "nodes": n, "rep": rep, "ms": r(ms), "layoutMs": r(p.layout), "placementMs": r(p.placement),
               "planMs": r(p.plan), "growthMs": r(p.channel_growth), "constructionMs": r(p.construction),
               "fallbackMs": r(p.fallback_routing), "finalizationMs": r(p.finalization), "portMs": r(p.port_resolution),
               "routingMs": r(p.routing), "crossings": m.crossings, "bends": m.bends, "lineNodeHits": m.line_node_hits,
               "visibleBoxes": after.boxes.len(), "area": area(after), "boxesSame": same, "boxesMoved": mv,
               "routes": after.graph.edges.len(), "snapshotBytes": bytes,
               "diagnostics": after.layout_diagnostics.iter().take(3).collect::<Vec<_>>()})
    );
}

fn main() {
    arqlet_model::clock::install(now);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let n: usize = args[0].parse().unwrap();
    let reps: usize = args[1].parse().unwrap();
    let mut options = LayoutOptions::default();
    if let Some(patch) = args.get(2) {
        let v: Value = serde_json::from_str(patch).unwrap();
        options = arqlet_runtime::options_from_patch(&v).expect("options");
    }
    options.level_of_detail = Some(LevelOfDetail {
        depth: Some(0),
        ..LevelOfDetail::default()
    });
    let doc = synthetic(n);
    let nodes = doc["nodes"].as_array().unwrap().len();
    let graph: Graph = serde_json::from_value(doc).unwrap();
    if args.get(3).map(String::as_str) == Some("cycles") {
        let start = arqlet_runtime::import_graph_with(graph, 10_000, &options).expect("import");
        let mut current = start.clone();
        for cycle in 0..reps {
            let mut total = 0.;
            let mut last = None;
            for id in ["p0", "p0d0", "p0d0", "p0"] {
                let (next, ms, _) = toggle(&current, id);
                total += ms;
                last = Some(next.clone());
                current = next;
            }
            let end = last.unwrap();
            let m = arqlet_layout::published_metrics(&end).expect("metrics");
            let (same, moved) = moved(&start, &end);
            println!(
                "{}",
                json!({"cycle": cycle, "nodes": nodes, "ms": (total * 10.).round() / 10., "area": area(&end), "crossings": m.crossings,
                       "bends": m.bends, "lineNodeHits": m.line_node_hits, "boxesSameAsStart": same, "boxesMovedFromStart": moved,
                       "geometryIssues": end.geometry_issues.len(),
                       "local": end.layout_diagnostics.iter().any(|d| d.starts_with("Local toggle:"))})
            );
        }
        return;
    }
    for rep in 0..reps {
        let t = Instant::now();
        let _ = arqlet_model::clock::take();
        let s0 =
            arqlet_runtime::import_graph_with(graph.clone(), 10_000, &options).expect("import");
        let import_ms = t.elapsed().as_secs_f64() * 1000.;
        println!(
            "{}",
            json!({"case": "import-collapsed", "nodes": nodes, "rep": rep, "ms": import_ms.round(),
            "visibleBoxes": s0.boxes.len(), "phases": format!("{:?}", arqlet_model::clock::take())})
        );
        // A: expand a top-level container from the fully collapsed state.
        let (a, ms, p) = toggle(&s0, "p0");
        report("expand-top", nodes, rep, &s0, &a, ms, p);
        if let Ok(path) = std::env::var("DUMP_EXPAND") {
            let edges: Vec<_> = a
                .graph
                .edges
                .iter()
                .map(|e| json!([e.id, e.source, e.target, e.weight]))
                .collect();
            let nodes: Vec<_> = a
                .graph
                .nodes
                .iter()
                .map(|n| json!([n.id, n.parent_id]))
                .collect();
            std::fs::write(path, json!({"nodes": nodes, "edges": edges}).to_string()).unwrap();
        }
        // C1: collapse it again.
        let (c, ms, p) = toggle(&a, "p0");
        report("collapse-top", nodes, rep, &a, &c, ms, p);
        // B: deep container with the ancestors open (p1, p1d1 open first).
        let (b1, _, _) = toggle(&s0, "p1");
        let (b2, _, _) = toggle(&b1, "p1d1");
        let (b3, ms, p) = toggle(&b2, "p1d1f1");
        report("expand-deep", nodes, rep, &b2, &b3, ms, p);
        let (b4, ms, p) = toggle(&b3, "p1d1f1");
        report("collapse-deep", nodes, rep, &b3, &b4, ms, p);
        // a second top-level container while another is open
        let (d, ms, p) = toggle(&b2, "p2");
        report("expand-top-second", nodes, rep, &b2, &d, ms, p);
    }
}
