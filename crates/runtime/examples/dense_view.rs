//! Measurement driver for the layout of dense abstracting views (provisional; measures only, no engine change).
//!
//!   dense_view export SRC GRAPH_OUT OPTIONS_JSON [LIMIT]
//!       imports SRC (a graph file or `synthetic:N`) with OPTIONS_JSON (a patch over the defaults, e.g.
//!       `{"levelOfDetail":{"depth":1}}`), writes the view's graph (`snapshot.graph`, what the layout reads) to GRAPH_OUT and
//!       prints one JSON line (the import's time and phases).
//!   dense_view lay GRAPH.json|synthetic:N OPTIONS_JSON SAMPLES LABEL [KEEP_EDGES]
//!       imports the graph alone (`op: import`, `timings: true`, no source behind it) SAMPLES times and prints one JSON line:
//!       the median time, the phases of the median run, boxes, routes, crossings, bends, area. KEEP_EDGES keeps that many
//!       edges, the strongest by weight first (ties by a hash of the id); 0 or absent keeps all.
//!
//! The synthetic source is the generator of `patch_stream.rs` (package > dir > file > fn; 70 % of the edges inside a file).
use arqlet_model::Snapshot;
use serde_json::{json, Value};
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

fn now_ms() -> f64 {
    use std::sync::OnceLock;
    static T0: OnceLock<Instant> = OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.
}

fn load(source: &str) -> Value {
    match source.strip_prefix("synthetic:") {
        Some(n) => synthetic(n.parse().unwrap()),
        None => serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap(),
    }
}

fn run(graph: &Value, limit: u64, options: &Value) -> (Value, f64) {
    let mut req = json!({"op": "import", "graph": graph, "limit": limit, "timings": true});
    if !options.is_null() {
        req["options"] = options.clone();
    }
    let text = req.to_string();
    let (t, c) = (Instant::now(), cpu_ms());
    let answer = arqlet_runtime::dispatch(&text);
    let (wall, cpu) = (t.elapsed().as_secs_f64() * 1000., cpu_ms() - c);
    let mut ans: Value = serde_json::from_str(&answer).expect("answer");
    // The machine is shared and loaded: the process's CPU time (user + system) beside the wall time.
    ans["_cpuMs"] = json!((cpu * 10.).round() / 10.);
    (ans, wall)
}

/// CPU time of this process (user + system) in ms, `getrusage(RUSAGE_SELF)`. Unix only; 0 elsewhere (the CPU column is then empty).
#[cfg(not(unix))]
fn cpu_ms() -> f64 {
    0.0
}

/// CPU time of this process (user + system) in ms, `getrusage(RUSAGE_SELF)`.
#[cfg(unix)]
fn cpu_ms() -> f64 {
    extern "C" {
        fn getrusage(who: i32, usage: *mut [i64; 18]) -> i32;
    }
    let mut u = [0i64; 18];
    // SAFETY: `u` is larger than `struct rusage` (144 bytes) on macOS and Linux, and `getrusage` only writes into it.
    unsafe { getrusage(0, &mut u) };
    // Both `timeval`s: seconds (i64) and microseconds (i32 on macOS, i64 on Linux; below 10^6 either way, little endian).
    let tv = |i: usize| u[i] as f64 * 1000. + (u[i + 1] & 0xffff_ffff) as f64 / 1000.;
    tv(0) + tv(2)
}

fn hash(s: &str) -> u64 {
    let mut h = 1469598103934665603u64;
    for b in s.bytes() {
        h = (h ^ b as u64).wrapping_mul(1099511628211);
    }
    h
}

fn keep_edges(g: &mut Value, keep: usize) {
    let edges = g["edges"].as_array_mut().unwrap();
    if keep == 0 || keep >= edges.len() {
        return;
    }
    edges.sort_by(|a, b| {
        let w = |e: &Value| e["weight"].as_u64().unwrap_or(1);
        w(b).cmp(&w(a))
            .then(hash(a["id"].as_str().unwrap()).cmp(&hash(b["id"].as_str().unwrap())))
    });
    edges.truncate(keep);
}

fn main() {
    arqlet_model::clock::install(now_ms);
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a.first().map(String::as_str) {
        Some("export") => {
            let graph = load(&a[1]);
            let options: Value = serde_json::from_str(&a[3]).unwrap();
            let limit = a.get(4).map_or(10_000, |s| s.parse().unwrap());
            let (ans, wall) = run(&graph, limit, &options);
            assert!(ans.get("snapshot").is_some(), "{:.300}", ans.to_string());
            let snap = &ans["snapshot"];
            std::fs::write(&a[2], snap["graph"].to_string()).unwrap();
            println!(
                "{}",
                json!({"op": "export", "source": a[1], "options": options, "wallMs": wall, "timings": ans["timings"],
                       "boxes": snap["boxes"].as_object().map(|m| m.len()), "edges": snap["graph"]["edges"].as_array().map(|e| e.len()),
                       "routes": snap["routes"].as_array().map(|e| e.len()), "kept": ans["kept"], "dropped": ans["dropped"]})
            );
        }
        Some("synview") => {
            // The view `open1` shows of `synthetic:N`, built without a layout: packages open, directories collapsed; an edge
            // between packages lifts to the two packages, one inside a package to its two directories, one inside a
            // directory is not drawn; one edge for each pair of ends (the first one's id).
            let graph = load(&a[1]);
            let parent: std::collections::HashMap<&str, &str> = graph["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|n| Some((n["id"].as_str()?, n["parentId"].as_str()?)))
                .collect();
            fn climb<'a>(
                parent: &std::collections::HashMap<&'a str, &'a str>,
                mut id: &'a str,
                steps: usize,
            ) -> &'a str {
                for _ in 0..steps {
                    id = parent[id];
                }
                id
            }
            let up = |id, steps| climb(&parent, id, steps);
            let mut seen = std::collections::HashSet::new();
            let mut edges = vec![];
            for e in graph["edges"].as_array().unwrap() {
                // leaf -> file -> dir -> package
                let (s, t) = (e["source"].as_str().unwrap(), e["target"].as_str().unwrap());
                let (ps, pt) = (up(s, 3), up(t, 3));
                let (x, y) = if ps != pt {
                    (ps, pt)
                } else {
                    (up(s, 2), up(t, 2))
                };
                // One edge for the pair of ends, whichever way its edges point (the first one's direction stays).
                let key = if x < y { (x, y) } else { (y, x) };
                if x != y && seen.insert((key.0.to_string(), key.1.to_string())) {
                    edges.push(json!({"id": e["id"], "kind": "calls", "source": x, "target": y}));
                }
            }
            let nodes: Vec<Value> = graph["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|n| matches!(n["kind"].as_str(), Some("package" | "dir")))
                .cloned()
                .collect();
            println!(
                "{}",
                json!({"op": "synview", "source": a[1], "nodes": nodes.len(), "edges": edges.len()})
            );
            std::fs::write(&a[2], json!({"nodes": nodes, "edges": edges}).to_string()).unwrap();
        }
        Some("lay") => {
            // GRAPH is a file or `synthetic:N` (a source: its import is then a bounded view of it, limit 10 000).
            let mut graph: Value = load(&a[1]);
            let options: Value = serde_json::from_str(&a[2]).unwrap();
            let samples: usize = a[3].parse().unwrap();
            let label = &a[4];
            let keep = a.get(5).map_or(0, |s| s.parse().unwrap_or(0));
            keep_edges(&mut graph, keep);
            let nodes = graph["nodes"].as_array().unwrap().len();
            let nedges = graph["edges"].as_array().unwrap().len();
            let mut runs: Vec<(f64, Value)> = vec![];
            for _ in 0..samples {
                let (ans, wall) = run(&graph, 10_000, &options);
                if ans.get("snapshot").is_none() {
                    println!("{}", json!({"label": label, "error": ans["error"]}));
                    return;
                }
                runs.push((wall, ans));
            }
            runs.sort_by(|x, y| {
                x.1["_cpuMs"]
                    .as_f64()
                    .partial_cmp(&y.1["_cpuMs"].as_f64())
                    .unwrap()
            });
            let cpus: Vec<f64> = runs
                .iter()
                .map(|r| r.1["_cpuMs"].as_f64().unwrap())
                .collect();
            let walls: Vec<f64> = runs.iter().map(|r| (r.0 * 10.).round() / 10.).collect();
            let (wall, ans) = &runs[runs.len() / 2];
            let snap: Snapshot = serde_json::from_value(ans["snapshot"].clone()).expect("snapshot");
            let m = arqlet_layout::published_metrics(&snap).expect("metrics");
            let abs = arqlet_layout::absolute_all(&snap.graph, &snap.boxes);
            let (mut w, mut h) = (0f64, 0f64);
            for r in abs.values() {
                w = w.max(r.x + r.width);
                h = h.max(r.y + r.height);
            }
            let bundled = snap.routes.iter().filter(|r| r.bundle_of.is_some()).count();
            let weight: usize = snap.graph.edges.iter().map(|e| e.count()).sum();
            println!(
                "{}",
                json!({"label": label, "options": options, "samples": samples, "walls": walls, "wallMs": (wall * 10.).round() / 10., "cpuMs": ans["_cpuMs"], "cpus": cpus,
                       "timings": ans["timings"], "nodes": nodes, "edgesIn": nedges, "boxes": snap.boxes.len(),
                       "edges": snap.graph.edges.len(), "edgeWeight": weight, "routes": snap.routes.len(), "bundledRoutes": bundled,
                       "crossings": m.crossings, "bends": m.bends, "lineNodeHits": m.line_node_hits,
                       "sharedLinePairs": m.shared_line_pairs, "width": w.round(), "height": h.round(),
                       "area": (w * h).round(), "diagnostics": snap.layout_diagnostics.len(),
                       "snapshotHash": format!("{:016x}", hash(&ans["snapshot"].to_string())),
                       "detail": ans["snapshot"]["detail"]})
            );
        }
        _ => {
            eprintln!("usage: dense_view export SRC OUT OPTIONS [LIMIT] | lay GRAPH OPTIONS SAMPLES LABEL [KEEP]");
            std::process::exit(2);
        }
    }
}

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
