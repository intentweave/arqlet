//! Measurement driver for chains of local patches (ADR 0040 step 4, issues #431 and #257; provisional, measures only).
//!
//! A chain of WRITES random writes in a plain layered view with `localPatch` on, each applied to the drawing the one before
//! left. After every EVERY writes (and at the end) the drift is measured: crossings, bends, area (the bounding box of the top
//! level boxes), hard violations and line-node hits of the chain's drawing against a fresh layout of the same graph (no earlier
//! drawing). One JSON line per measurement, one per write with `PER_WRITE=1`, and a summary line: the local share (patches that
//! were local, kept the drawing, or declined to the default path) and the decline reasons.
//!
//!   cargo run --profile fast -p arqlet-runtime --example patch_chain -- NAME GRAPH.json|synthetic:N WRITES EVERY SEED [MIX]
//!
//! MIX: `all` (default: edges across containers and inside them, removed edges and nodes, weights, labels, and node adds that
//! the plain path declines), `edges` (no node adds), `across` (edges across containers only).
//! The import limit is 10 000 nodes (a source above that is a bounded import).
use arqlet_model::{Graph, GraphPatch, LayoutOptions, Snapshot};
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

struct Quality {
    crossings: usize,
    bends: usize,
    hits: usize,
    hard: usize,
    area: f64,
}

fn quality(s: &Snapshot) -> Quality {
    let m = arqlet_layout::published_metrics(s).expect("metrics");
    let abs = arqlet_layout::absolute_all(&s.graph, &s.boxes);
    let (mut w, mut h) = (0f64, 0f64);
    for n in s.graph.nodes.iter().filter(|n| n.parent_id.is_none()) {
        if let Some(r) = abs.get(&n.id) {
            w = w.max(r.x + r.width);
            h = h.max(r.y + r.height);
        }
    }
    Quality {
        crossings: m.crossings,
        bends: m.bends,
        hits: m.line_node_hits,
        hard: arqlet_layout::hard_violations(&m, s.options.required_clearance.is_some()),
        area: w * h,
    }
}

fn ratio(a: f64, b: f64) -> f64 {
    if b.abs() < 1e-9 {
        if a.abs() < 1e-9 {
            1.
        } else {
            f64::INFINITY
        }
    } else {
        ((a / b) * 1000.).round() / 1000.
    }
}

fn round(x: f64) -> f64 {
    (x * 100.).round() / 100.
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

fn main() {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now);
    arqlet_model::clock::install(|| START.get().unwrap().elapsed().as_secs_f64() * 1000.);
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 5 {
        eprintln!("usage: patch_chain NAME GRAPH.json|synthetic:N WRITES EVERY SEED [MIX]");
        std::process::exit(2);
    }
    let (name, source) = (&args[0], &args[1]);
    let (writes, every, seed): (usize, usize, u64) = (
        args[2].parse().unwrap(),
        args[3].parse().unwrap(),
        args[4].parse().unwrap(),
    );
    let mix = args.get(5).map_or("all", String::as_str);
    let per_write = std::env::var_os("PER_WRITE").is_some();
    let doc: Value = match source.strip_prefix("synthetic:") {
        Some(n) => synthetic(n.parse().unwrap()),
        None => serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap(),
    };
    let graph: Graph = serde_json::from_value(doc).expect("graph");
    // `LOCAL=0`: the default path (the control: the drift of a chain of warm full layouts).
    let options = LayoutOptions {
        local_patch: std::env::var("LOCAL").map_or(true, |v| v != "0"),
        ..LayoutOptions::default()
    };
    let t = Instant::now();
    let mut s = arqlet_runtime::import_graph_with(graph, 10_000, &options).expect("import");
    println!(
        "{}",
        json!({"view": name, "summary": "import", "boxes": s.boxes.len(), "routes": s.routes.len(),
               "importMs": round(t.elapsed().as_secs_f64() * 1000.)})
    );
    let mut rng = Rng(seed.wrapping_mul(2654435761).wrapping_add(1));
    let (mut local, mut kept, mut declined, mut applied) = (0usize, 0usize, 0usize, 0usize);
    let mut reasons: BTreeMap<String, usize> = BTreeMap::new();
    let mut times: Vec<(String, f64)> = Vec::new();
    // Writes since the drawing was last laid out by the default path (a decline lays it out again, warm).
    let mut since_full = 0usize;
    let mut tag = 0usize;
    while applied < writes {
        tag += 1;
        if tag > writes * 20 {
            break;
        }
        let Some(patch) = write(&s, &mut rng, tag, mix) else {
            continue;
        };
        let t = Instant::now();
        let r = arqlet_runtime::patch::patch_snapshot(&s, s.revision, s.layout_version, &patch);
        let ms = t.elapsed().as_secs_f64() * 1000.;
        let Ok(r) = r else { continue };
        applied += 1;
        let note = r
            .layout_diagnostics
            .iter()
            .find(|d| d.starts_with("Local patch"))
            .cloned()
            .unwrap_or_default();
        let outcome = if let Some(reason) = note.strip_prefix("Local patch declined: ") {
            declined += 1;
            since_full = 0;
            let key: String = reason.chars().take_while(|c| !c.is_ascii_digit()).collect();
            *reasons.entry(key.chars().take(90).collect()).or_default() += 1;
            "declined"
        } else if note.contains("drawing is kept") {
            kept += 1;
            since_full += 1;
            "kept"
        } else if note.starts_with("Local patch") {
            local += 1;
            since_full += 1;
            "local"
        } else {
            since_full = 0;
            "default"
        };
        times.push((outcome.to_string(), ms));
        if per_write {
            let hard_now = quality(&r).hard;
            let m = if std::env::var_os("HARD").is_some() && hard_now > 0 {
                format!("{:?}", arqlet_layout::published_metrics(&r).unwrap())
            } else {
                String::new()
            };
            println!(
                "{}",
                json!({"view": name, "write": applied, "outcome": outcome, "ms": round(ms), "note": note, "hard": hard_now, "metrics": m})
            );
        }
        s = r;
        if applied % every == 0 || applied == writes {
            let t = Instant::now();
            let fresh = arqlet_layout::compute(&s.graph, None, &BTreeSet::new(), &s.options)
                .expect("fresh layout");
            let fresh_ms = t.elapsed().as_secs_f64() * 1000.;
            let (a, b) = (quality(&s), quality(&fresh));
            println!(
                "{}",
                json!({"view": name, "writes": applied, "sinceFullLayout": since_full,
                       "crossings": a.crossings, "freshCrossings": b.crossings, "crossingsRatio": ratio(a.crossings as f64, b.crossings as f64),
                       "bends": a.bends, "freshBends": b.bends, "bendsRatio": ratio(a.bends as f64, b.bends as f64),
                       "area": a.area.round(), "freshArea": b.area.round(), "areaRatio": ratio(a.area, b.area),
                       "hits": a.hits, "freshHits": b.hits, "hard": a.hard, "freshHard": b.hard,
                       "freshMs": round(fresh_ms), "local": local, "kept": kept, "declined": declined})
            );
        }
    }
    let median = |kind: &str| -> f64 {
        let mut v: Vec<f64> = times
            .iter()
            .filter(|(k, _)| k == kind)
            .map(|(_, t)| *t)
            .collect();
        v.sort_by(|a, b| a.total_cmp(b));
        v.get(v.len() / 2).copied().unwrap_or(0.)
    };
    println!(
        "{}",
        json!({"view": name, "summary": "chain", "mix": mix, "seed": seed, "writes": applied, "local": local, "kept": kept,
               "declined": declined,
               "localShare": round((local + kept) as f64 * 100. / applied.max(1) as f64),
               "medianMsLocal": round(median("local")), "medianMsKept": round(median("kept")),
               "medianMsDeclined": round(median("declined")), "reasons": reasons})
    );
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
