//! Driver of the comparison oracle (issue #452, step 1): scripted, seeded chains of toggles, reveals or patches, replayed in one
//! Arqlet mode; one JSON line per step with the drawing as the oracle's metric code (`benchmarks/eval/oracle-stability.mjs`) reads it.
//! Evaluation only; provisional. The chain is generated from the view the snapshot shows, so every mode of one graph, state and
//! seed gets the same steps (the oracle driver checks this with the `graphHash` of each step).
//!
//!   oracle_chain graph N                                 the synthetic graph of the drivers (patch_chain, toggle_default) as JSON
//!   oracle_chain import N LIMIT REPS                     in-process time of the default import of the bounded view (one warm-up, REPS runs; step 2)
//!   oracle_chain toggle N STATE STEPS SEED MODE [view]   STATE collapsed|open1; MODE auto|widen|control
//!   oracle_chain patch  N STEPS SEED MODE [view]         MODE localPatch|control (the plain view, limit 10 000)
//!
//! A last argument `view`: every line also carries the view graph (edges with ends) so other engines can lay out the same view.
use arqlet_model::{Graph, GraphPatch, LayoutOptions, LevelOfDetail, Snapshot};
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

/// One write in the view the snapshot shows.
fn write(s: &Snapshot, rng: &mut Rng, tag: usize, mix: &str) -> Option<GraphPatch> {
    let g = &s.graph;
    let parents: BTreeSet<&str> = g
        .nodes
        .iter()
        .filter_map(|n| n.parent_id.as_deref())
        .collect();
    let leaves: Vec<&str> = g
        .nodes
        .iter()
        .filter(|n| !parents.contains(n.id.as_str()))
        .map(|n| n.id.as_str())
        .collect();
    let parent: BTreeMap<&str, Option<&str>> = g
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let edges: Vec<&arqlet_model::Edge> = g.edges.iter().filter(|e| e.target.is_some()).collect();
    let pick = |v: &[&str], rng: &mut Rng| v[rng.next(v.len())].to_string();
    let roll = rng.next(100);
    let value: Value = match mix {
        "across" => {
            let a = pick(&leaves, rng);
            let others: Vec<&str> = leaves
                .iter()
                .copied()
                .filter(|l| parent[l] != parent[a.as_str()])
                .collect();
            let b = pick(&others, rng);
            json!({"edges": [{"id": format!("pe{tag}"), "kind": "calls", "source": a, "target": b}]})
        }
        _ => match roll {
            0..=29 => {
                let a = pick(&leaves, rng);
                let others: Vec<&str> = leaves
                    .iter()
                    .copied()
                    .filter(|l| parent[l] != parent[a.as_str()])
                    .collect();
                let b = pick(&others, rng);
                json!({"edges": [{"id": format!("pe{tag}"), "kind": "calls", "source": a, "target": b}]})
            }
            30..=44 => {
                let a = pick(&leaves, rng);
                let same: Vec<&str> = leaves
                    .iter()
                    .copied()
                    .filter(|l| *l != a && parent[l] == parent[a.as_str()])
                    .collect();
                if same.is_empty() {
                    return None;
                }
                let b = pick(&same, rng);
                json!({"edges": [{"id": format!("pe{tag}"), "kind": "calls", "source": a, "target": b}]})
            }
            45..=64 => {
                let e = edges[rng.next(edges.len())];
                json!({"removeEdges": [e.id]})
            }
            65..=69 => json!({"removeNodes": [pick(&leaves, rng)]}),
            70..=79 => {
                let e = edges[rng.next(edges.len())];
                json!({"changeEdges": [{"id": e.id, "weight": 1 + rng.next(9)}]})
            }
            80..=89 => {
                json!({"changeNodes": [{"id": pick(&leaves, rng), "label": format!("l{tag}")}]})
            }
            _ => {
                if mix == "edges" {
                    let e = edges[rng.next(edges.len())];
                    json!({"removeEdges": [e.id]})
                } else {
                    let open: Vec<&str> = parents.iter().copied().collect();
                    let at = pick(&open, rng);
                    let to = pick(&leaves, rng);
                    let id = format!("pn{tag}");
                    json!({"nodes": [{"id": id, "kind": "fn", "label": id, "parentId": at}],
                           "edges": [{"id": format!("pn{tag}e"), "kind": "calls", "source": id, "target": to}]})
                }
            }
        },
    };
    serde_json::from_value(value).ok()
}

fn dump(s: &Snapshot, view: bool) -> Value {
    let abs = arqlet_layout::absolute_all(&s.graph, &s.boxes);
    let nodes: Vec<Value> = s
        .graph
        .nodes
        .iter()
        .filter_map(|n| {
            let r = abs.get(&n.id)?;
            Some(json!([n.id, r.x, r.y, r.width, r.height, n.parent_id]))
        })
        .collect();
    let routes: BTreeMap<&str, &arqlet_model::Route> = s
        .routes
        .iter()
        .filter(|r| r.bundle_of.is_none())
        .map(|r| (r.id.as_str(), r))
        .collect();
    let mut edges = vec![];
    // The hash covers every property of every node and edge of the view graph (ids, ends, kinds, labels, weights, ...).
    let mut hash: u64 = 1469598103934665603;
    let mut mix = |text: &str| {
        for b in text.bytes() {
            hash = (hash ^ b as u64).wrapping_mul(1099511628211);
        }
    };
    for n in s.graph.nodes.iter() {
        mix(&serde_json::to_string(n).unwrap_or_default());
    }
    for e in s.graph.edges.iter() {
        mix(&serde_json::to_string(e).unwrap_or_default());
        let Some(t) = e.target.as_deref() else {
            continue;
        };
        let pts: Vec<f64> = routes
            .get(e.id.as_str())
            .map(|r| r.points.iter().flat_map(|p| [p.x, p.y]).collect())
            .unwrap_or_default();
        if view {
            edges.push(json!([e.id, pts, e.source, t]));
        } else {
            edges.push(json!([e.id, pts]));
        }
    }
    let dir = serde_json::to_value(&s.graph).unwrap()["defaultDirection"].clone();
    json!({"nodes": nodes, "edges": edges, "graphHash": format!("{hash:016x}"), "direction": dir,
           "boxes": s.boxes.len(), "routes": s.routes.len()})
}

fn diag(s: &Snapshot, prefix: &str) -> String {
    s.layout_diagnostics
        .iter()
        .find(|d| d.starts_with(prefix))
        .cloned()
        .unwrap_or_default()
}

fn main() {
    arqlet_model::clock::install(|| 0.);
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let view = args.last().map(String::as_str) == Some("view");
    if view {
        args.pop();
    }
    let n: usize = args[1].parse().unwrap();
    if args[0] == "graph" {
        println!("{}", synthetic(n));
        return;
    }
    let graph: Graph = serde_json::from_value(synthetic(n)).expect("graph");
    if args[0] == "import" {
        let limit: usize = args[2].parse().unwrap();
        let reps: usize = args[3].parse().unwrap();
        for rep in 0..=reps {
            let t = Instant::now();
            let s =
                arqlet_runtime::import_graph_with(graph.clone(), limit, &LayoutOptions::default())
                    .expect("import");
            let ms = t.elapsed().as_secs_f64() * 1000.;
            println!(
                "{}",
                json!({"limit": limit, "warmup": rep == 0, "ms": ms, "nodes": s.graph.nodes.len(), "boxes": s.boxes.len(), "routes": s.routes.len()})
            );
        }
        return;
    }
    let t0 = Instant::now();
    let (mut s, steps, seed, mode, kind, state) = if args[0] == "toggle" {
        let depth = if args[2] == "collapsed" { 0 } else { 1 };
        let mode = args[5].clone();
        let mut o = LayoutOptions {
            level_of_detail: Some(LevelOfDetail {
                depth: Some(depth),
                ..LevelOfDetail::default()
            }),
            ..LayoutOptions::default()
        };
        match mode.as_str() {
            "auto" => {}
            "widen" => {
                o.local_toggle = true;
                o.local_toggle_widen = true;
                o.local_toggle_auto = false;
            }
            "control" => o.local_toggle_auto = false,
            m => panic!("mode {m}"),
        }
        let s = arqlet_runtime::import_graph_with(graph.clone(), 10_000, &o).expect("import");
        (
            s,
            args[3].parse::<usize>().unwrap(),
            args[4].parse::<u64>().unwrap(),
            mode,
            "toggle",
            args[2].clone(),
        )
    } else {
        let mode = args[4].clone();
        let o = LayoutOptions {
            local_patch: mode == "localPatch",
            ..LayoutOptions::default()
        };
        let s = arqlet_runtime::import_graph_with(graph.clone(), 10_000, &o).expect("import");
        (
            s,
            args[2].parse::<usize>().unwrap(),
            args[3].parse::<u64>().unwrap(),
            mode,
            "patch",
            "plain".to_string(),
        )
    };
    let import_ms = t0.elapsed().as_secs_f64() * 1000.;
    println!(
        "{}",
        json!({"summary": "import", "kind": kind, "n": n, "state": state, "seed": seed, "mode": mode,
        "importMs": import_ms, "view": dump(&s, view)})
    );
    let mut rng = Rng(seed.wrapping_mul(2654435761).wrapping_add(1));
    let parents_src: BTreeSet<String> = graph
        .nodes
        .iter()
        .filter_map(|x| x.parent_id.clone())
        .collect();
    let mut tag = 0usize;
    let mut done = 0usize;
    while done < steps && tag < steps * 20 {
        tag += 1;
        let (op, arg, r, ms): (&str, String, Result<Snapshot, String>, f64) = if kind == "toggle" {
            // Every fifth step reveals a hidden leaf (its closed ancestors open), the others toggle a visible container.
            if tag % 5 == 0 {
                let hidden: Vec<&str> = graph
                    .nodes
                    .iter()
                    .filter(|x| !parents_src.contains(&x.id) && !s.boxes.contains_key(&x.id))
                    .map(|x| x.id.as_str())
                    .collect();
                if hidden.is_empty() {
                    continue;
                }
                let id = hidden[rng.next(hidden.len())].to_string();
                let t = Instant::now();
                let r = arqlet_runtime::reveal_nodes(
                    &s,
                    s.revision,
                    s.layout_version,
                    &[id.clone()],
                    true,
                );
                ("reveal", id, r, t.elapsed().as_secs_f64() * 1000.)
            } else {
                let vis: Vec<&str> = graph
                    .nodes
                    .iter()
                    .filter(|x| parents_src.contains(&x.id) && s.boxes.contains_key(&x.id))
                    .map(|x| x.id.as_str())
                    .collect();
                if vis.is_empty() {
                    continue;
                }
                let id = vis[rng.next(vis.len())].to_string();
                let t = Instant::now();
                let r = arqlet_runtime::toggle_container(&s, s.revision, s.layout_version, &id);
                ("toggle", id, r, t.elapsed().as_secs_f64() * 1000.)
            }
        } else {
            let Some(patch) = write(&s, &mut rng, tag, "all") else {
                continue;
            };
            let arg = serde_json::to_string(&patch).unwrap_or_default();
            let t = Instant::now();
            let r = arqlet_runtime::patch::patch_snapshot(&s, s.revision, s.layout_version, &patch);
            ("patch", arg, r, t.elapsed().as_secs_f64() * 1000.)
        };
        let Ok(r) = r else { continue };
        done += 1;
        let outcome = if let Some(x) =
            diag(&r, "Local toggle declined").strip_prefix("Local toggle declined: ")
        {
            format!("declined: {}", x.chars().take(80).collect::<String>())
        } else if let Some(x) =
            diag(&r, "Local patch declined").strip_prefix("Local patch declined: ")
        {
            format!("declined: {}", x.chars().take(80).collect::<String>())
        } else if diag(&r, "Local patch").contains("drawing is kept") {
            "kept".to_string()
        } else if !diag(&r, "Local toggle:").is_empty() || !diag(&r, "Local patch").is_empty() {
            "local".to_string()
        } else {
            "full".to_string()
        };
        s = r;
        println!(
            "{}",
            json!({"step": done, "op": op, "arg": arg, "ms": ms, "outcome": outcome, "view": dump(&s, view)})
        );
    }
}

fn synthetic(n: usize) -> Value {
    // package > dir (5) > file (5) > symbol (8): 231 nodes per package; edges: 70 % in a file, 15 % in a package, 15 % across
    // (the generator of `patch_stream.rs`).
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
