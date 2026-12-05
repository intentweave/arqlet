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
fn synthetic(n: usize, dependencies: usize) -> Value {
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
    // Round 3: with `dependencies` > 0 the edges across packages go to one of that many fixed other packages of the source's
    // package (a package depends on a few others, with many edges along each dependency, the way a code base does); with 0
    // they go to a random leaf anywhere (the form of rounds 1 and 2).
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

/// Debug: the bends of the edges that cross containers (not siblings), as a histogram, and the points of a few of them.
fn debug_bends(snapshot: &Snapshot) {
    let parent: BTreeMap<&str, Option<&str>> = snapshot
        .graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let mut hist: BTreeMap<usize, usize> = BTreeMap::new();
    let mut shown = 0;
    let routes: BTreeMap<&str, &arqlet_model::Route> =
        snapshot.routes.iter().map(|r| (r.id.as_str(), r)).collect();
    for e in snapshot.graph.edges.iter() {
        let t = e.target.as_deref().unwrap();
        if parent[e.source.as_str()] == parent[t] {
            continue;
        }
        let r = routes[e.id.as_str()];
        let mut bends = 0;
        for w in r.points.windows(3) {
            let (a, b, c) = (&w[0], &w[1], &w[2]);
            let cross = (b.x - a.x) * (c.y - b.y) - (b.y - a.y) * (c.x - b.x);
            if cross.abs() > 1e-6 {
                bends += 1;
            }
        }
        *hist.entry(bends).or_default() += 1;
        if bends >= 8 && shown < 3 {
            shown += 1;
            eprintln!(
                "EDGE {} bends {} {:?}",
                e.id,
                bends,
                r.points
                    .iter()
                    .map(|p| (p.x.round(), p.y.round()))
                    .collect::<Vec<_>>()
            );
        }
    }
    eprintln!("BENDS histogram of crossing edges: {hist:?}");
    // Short jogs: two bends joined by a segment of at most `limit` units, over all edges (bends in such pairs, by the length).
    let mut short: BTreeMap<u32, usize> = BTreeMap::new();
    let mut total = 0usize;
    for r in routes.values() {
        let pts = &r.points;
        let mut at: Vec<usize> = vec![];
        for i in 1..pts.len().saturating_sub(1) {
            let (a, b, c) = (&pts[i - 1], &pts[i], &pts[i + 1]);
            let cross = (b.x - a.x) * (c.y - b.y) - (b.y - a.y) * (c.x - b.x);
            if cross.abs() > 1e-6 {
                at.push(i);
            }
        }
        total += at.len();
        for w in at.windows(2) {
            let (a, b) = (&pts[w[0]], &pts[w[1]]);
            let len = (a.x - b.x).abs() + (a.y - b.y).abs();
            let bucket = if len <= 12. {
                12
            } else if len <= 30. {
                30
            } else if len <= 60. {
                60
            } else if len <= 120. {
                120
            } else {
                0
            };
            if bucket > 0 {
                *short.entry(bucket).or_default() += 1;
            }
        }
    }
    eprintln!("BENDS total {total}; segments between two bends, by length bucket (<=): {short:?}");
}

/// Debug: the crossings of the routes by the deepest container that holds the point, and by the kind of the two edges
/// (S: between siblings, X: across containers).
fn debug_crossings(snapshot: &Snapshot) {
    let rects = absolute(snapshot);
    let parent: BTreeMap<&str, Option<&str>> = snapshot
        .graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let depth = |id: &str| {
        let mut d = 0;
        let mut at = parent.get(id).copied().flatten();
        while let Some(p) = at {
            d += 1;
            at = parent.get(p).copied().flatten();
        }
        d
    };
    let containers: Vec<(usize, Rect)> = snapshot
        .graph
        .nodes
        .iter()
        .filter(|n| {
            snapshot
                .graph
                .nodes
                .iter()
                .any(|m| m.parent_id.as_deref() == Some(n.id.as_str()))
        })
        .filter_map(|n| rects.get(&n.id).map(|r| (depth(&n.id) + 1, r.clone())))
        .collect();
    let kind: BTreeMap<&str, bool> = snapshot
        .graph
        .edges
        .iter()
        .map(|e| {
            let t = e.target.as_deref().unwrap_or("");
            (
                e.id.as_str(),
                parent.get(e.source.as_str()) != parent.get(t),
            )
        })
        .collect();
    let mut hs = vec![];
    let mut vs = vec![];
    for (i, r) in snapshot.routes.iter().enumerate() {
        for w in r.points.windows(2) {
            if (w[0].y - w[1].y).abs() < 1e-9 && (w[0].x - w[1].x).abs() > 1e-9 {
                hs.push((i, w[0].y, w[0].x.min(w[1].x), w[0].x.max(w[1].x)));
            } else if (w[0].x - w[1].x).abs() < 1e-9 && (w[0].y - w[1].y).abs() > 1e-9 {
                vs.push((i, w[0].x, w[0].y.min(w[1].y), w[0].y.max(w[1].y)));
            }
        }
    }
    hs.sort_by(|a, b| a.2.total_cmp(&b.2));
    let mut by: BTreeMap<(usize, &str), usize> = BTreeMap::new();
    for &(vi, x, y0, y1) in &vs {
        for &(hi, y, x0, x1) in &hs {
            if x0 > x {
                break;
            }
            if hi == vi || !(x > x0 + 1e-6 && x < x1 - 1e-6 && y > y0 + 1e-6 && y < y1 - 1e-6) {
                continue;
            }
            let d = containers
                .iter()
                .filter(|(_, r)| x > r.x && x < r.x + r.width && y > r.y && y < r.y + r.height)
                .map(|(d, _)| *d)
                .max()
                .unwrap_or(0);
            let (a, b) = (
                kind.get(snapshot.routes[vi].id.as_str())
                    .copied()
                    .unwrap_or(false),
                kind.get(snapshot.routes[hi].id.as_str())
                    .copied()
                    .unwrap_or(false),
            );
            let k = match (a, b) {
                (false, false) => "SS",
                (true, true) => "XX",
                _ => "SX",
            };
            *by.entry((d, k)).or_default() += 1;
        }
    }
    eprintln!("CROSSINGS by (container depth, kind): {by:?}");
}

/// Debug: the pairs of routes that run along a common stretch of a line (the metric's shared line pairs), with the stretch,
/// the edges' ends and the deepest container that holds the stretch.
fn debug_shared(snapshot: &Snapshot) {
    let rects = absolute(snapshot);
    let parents: BTreeMap<&str, Option<&str>> = snapshot
        .graph
        .nodes
        .iter()
        .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
        .collect();
    let edge: BTreeMap<&str, &arqlet_model::Edge> = snapshot
        .graph
        .edges
        .iter()
        .map(|e| (e.id.as_str(), e))
        .collect();
    let mut lines: BTreeMap<(bool, i64), Vec<(usize, f64, f64)>> = BTreeMap::new();
    for (i, r) in snapshot.routes.iter().enumerate() {
        for w in r.points.windows(2) {
            if (w[0].y - w[1].y).abs() < 1e-9 && (w[0].x - w[1].x).abs() > 1e-9 {
                lines
                    .entry((true, (w[0].y * 1000.).round() as i64))
                    .or_default()
                    .push((i, w[0].x.min(w[1].x), w[0].x.max(w[1].x)));
            } else if (w[0].x - w[1].x).abs() < 1e-9 && (w[0].y - w[1].y).abs() > 1e-9 {
                lines
                    .entry((false, (w[0].x * 1000.).round() as i64))
                    .or_default()
                    .push((i, w[0].y.min(w[1].y), w[0].y.max(w[1].y)));
            }
        }
    }
    let mut pairs: BTreeMap<(usize, usize), (bool, f64, f64, f64)> = BTreeMap::new();
    for ((horizontal, at), segs) in &lines {
        for a in 0..segs.len() {
            for b in a + 1..segs.len() {
                let (p, q) = (&segs[a], &segs[b]);
                if p.0 == q.0 {
                    continue;
                }
                let (lo, hi) = (p.1.max(q.1), p.2.min(q.2));
                if hi - lo > 1e-6 {
                    let key = (p.0.min(q.0), p.0.max(q.0));
                    pairs
                        .entry(key)
                        .or_insert((*horizontal, *at as f64 / 1000., lo, hi));
                }
            }
        }
    }
    let name = |i: usize| {
        let r = &snapshot.routes[i];
        let e = edge[r.id.as_str()];
        let t = e.target.as_deref().unwrap_or("");
        let chain = |id: &str| {
            let mut v = vec![id.to_string()];
            let mut at = parents.get(id).copied().flatten();
            while let Some(p) = at {
                v.push(p.to_string());
                at = parents.get(p).copied().flatten();
            }
            v.reverse();
            v.join("/")
        };
        format!("{} {} -> {}", e.id, chain(&e.source), chain(t))
    };
    for ((i, j), (horizontal, at, lo, hi)) in &pairs {
        let (x, y) = if *horizontal {
            ((lo + hi) / 2., *at)
        } else {
            (*at, (lo + hi) / 2.)
        };
        let holder = snapshot
            .graph
            .nodes
            .iter()
            .filter(|n| {
                rects.get(&n.id).is_some_and(|r| {
                    snapshot
                        .graph
                        .nodes
                        .iter()
                        .any(|m| m.parent_id.as_deref() == Some(n.id.as_str()))
                        && x > r.x
                        && x < r.x + r.width
                        && y > r.y
                        && y < r.y + r.height
                })
            })
            .map(|n| n.id.as_str())
            .max_by_key(|id| id.len())
            .unwrap_or("<root>");
        eprintln!(
            "SHARED in {holder}: {} {:.0}..{:.0} at {:.1}\n   A {}\n   B {}",
            if *horizontal { "h" } else { "v" },
            lo,
            hi,
            at,
            name(*i),
            name(*j)
        );
    }
}

fn quality(snapshot: &Snapshot) -> Value {
    if std::env::var("SEPARATE_SHARED").is_ok() {
        debug_shared(snapshot);
    }
    if std::env::var("SEPARATE_CROSSLEVEL").is_ok() {
        debug_crossings(snapshot);
    }
    if let Ok(path) = std::env::var("SEPARATE_ROUTES") {
        let routes: Vec<Value> = snapshot
            .routes
            .iter()
            .map(|r| json!({"id": r.id, "points": r.points.iter().map(|p| json!([p.x, p.y])).collect::<Vec<_>>()}))
            .collect();
        std::fs::write(path, Value::Array(routes).to_string()).unwrap();
    }
    if std::env::var("SEPARATE_BENDS").is_ok() {
        debug_bends(snapshot);
    }
    if std::env::var("SEPARATE_HITS").is_ok() {
        debug_hits(snapshot);
    }
    let (wrong, missing) = endpoint_errors(snapshot);
    match arqlet_layout::published_metrics(snapshot) {
        Ok(m) => json!({
            "bends": m.bends, "crossings": m.crossings, "sharedLinePairs": m.shared_line_pairs, "area": m.area.round(), "width": m.width.round(),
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

/// Round 3, step 2: how many edges cross containers, and how many distinct pairs of containers they make at the level where
/// their ends part (the children of the lowest common container), by depth of that level.
fn pair_counts(graph: &Graph) -> Value {
    let mut parent: BTreeMap<&str, Option<&str>> = BTreeMap::new();
    for n in &graph.nodes {
        parent.insert(n.id.as_str(), n.parent_id.as_deref());
    }
    let up = |id: &str| -> Vec<&str> {
        let mut chain = vec![];
        let mut at = parent.get(id).copied().flatten();
        while let Some(p) = at {
            chain.push(p);
            at = parent.get(p).copied().flatten();
        }
        chain
    };
    // Per level (the lca, "" for the top): directed pairs of lifted ends with the number of edges.
    let mut pairs: BTreeMap<(String, String, String), usize> = BTreeMap::new();
    let (mut crossing, mut siblings) = (0usize, 0usize);
    for e in graph.edges.iter() {
        let Some(t) = e.target.as_deref() else {
            continue;
        };
        let (us, ut) = (up(&e.source), up(t));
        // The lowest common container: the first of the source's ancestors that is also the target's.
        let lca = us.iter().position(|c| ut.contains(c));
        let (lca_name, sa, ta) = match lca {
            Some(i) => {
                let c = us[i];
                let j = ut.iter().position(|x| *x == c).unwrap();
                (
                    c,
                    if i == 0 { e.source.as_str() } else { us[i - 1] },
                    if j == 0 { t } else { ut[j - 1] },
                )
            }
            None => (
                "",
                us.last().copied().unwrap_or(e.source.as_str()),
                ut.last().copied().unwrap_or(t),
            ),
        };
        if sa == e.source && ta == t {
            siblings += 1;
            continue;
        }
        crossing += 1;
        *pairs
            .entry((lca_name.to_string(), sa.to_string(), ta.to_string()))
            .or_default() += 1;
    }
    let depth = |c: &str| if c.is_empty() { 0 } else { up(c).len() + 1 };
    let mut undirected: BTreeMap<(String, String, String), usize> = BTreeMap::new();
    for ((l, a, b), n) in &pairs {
        let key = if a <= b {
            (l.clone(), a.clone(), b.clone())
        } else {
            (l.clone(), b.clone(), a.clone())
        };
        *undirected.entry(key).or_default() += n;
    }
    let summary = |m: &BTreeMap<(String, String, String), usize>, from: usize| -> (usize, usize) {
        let v: Vec<usize> = m.values().copied().filter(|n| *n >= from).collect();
        (v.len(), v.iter().sum())
    };
    let mut by_depth: BTreeMap<usize, (usize, usize, usize)> = BTreeMap::new();
    for ((l, _, _), n) in &pairs {
        let d = by_depth.entry(depth(l)).or_default();
        d.0 += 1;
        d.1 += n;
    }
    for ((l, _, _), _) in &undirected {
        by_depth.entry(depth(l)).or_default().2 += 1;
    }
    let thresholds = [1usize, 2, 4, 8, 16];
    json!({
        "nodes": graph.nodes.len(), "edges": graph.edges.len(), "edgesBetweenSiblings": siblings, "crossingEdges": crossing,
        "directedPairs": pairs.len(), "undirectedPairs": undirected.len(),
        "pairsFrom": thresholds.iter().map(|&t| {
            let (p, e) = summary(&pairs, t);
            json!({"from": t, "directedPairs": p, "edgesInThem": e})
        }).collect::<Vec<_>>(),
        "byLevelDepth": by_depth.iter().map(|(d, (p, e, u))| json!({"depth": d, "directedPairs": p, "crossingEdges": e, "undirectedPairs": u})).collect::<Vec<_>>(),
    })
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
        Some(form @ ("synthetic" | "synthetic-dep")) => {
            let n: usize = args[1].parse().unwrap();
            let doc = synthetic(n, if form == "synthetic-dep" { 4 } else { 0 });
            if let Ok(path) = std::env::var("SEPARATE_DUMP") {
                std::fs::write(path, doc.to_string()).unwrap();
            }
            let count = doc["nodes"].as_array().unwrap().len();
            (
                doc,
                if form == "synthetic-dep" {
                    format!("synthetic-dep-{n}")
                } else {
                    format!("synthetic-{n}")
                },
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
        _ => panic!("synthetic[-dep] N RUNS THREADS | file PATH LIMIT RUNS THREADS [skip-default]"),
    };
    let graph: Graph = serde_json::from_value(graph_value).unwrap();
    if std::env::var("SEPARATE_PAIRS").is_ok() {
        // The view an import lays out (a file goes through the selection of `limit` nodes; a synthetic graph is laid out as is).
        let view = if name.starts_with("synthetic") {
            graph.clone()
        } else {
            arqlet_runtime::import_view_graph(graph.clone(), limit, &LayoutOptions::default())
                .expect("view")
        };
        println!("{}", json!({"form": name, "pairs": pair_counts(&view)}));
        return;
    }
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
        // Round 3: how the edges across containers are drawn (`individual`, `bundled`, `auto`, `lifted`; unset: as before), the
        // size of a pair from which `auto` bundles, and the plan of the ports' order (`global` or `proxy`).
        let crossing = std::env::var("SEPARATE_EDGES").ok().map(|v| {
            serde_json::from_value::<arqlet_model::CrossingEdges>(json!(v)).expect("crossing edges")
        });
        let options = LayoutOptions {
            separate_containers: separate,
            crossing_edges: crossing,
            bundle_from: std::env::var("SEPARATE_BUNDLE_FROM")
                .ok()
                .and_then(|v| v.parse().ok()),
            ..Default::default()
        };
        arqlet_runtime::set_import_plan(match std::env::var("SEPARATE_PLAN").as_deref() {
            Ok("global") => Some(true),
            Ok("proxy") => Some(false),
            _ => None,
        });
        arqlet_runtime::set_import_threads(t);
        arqlet_runtime::set_import_hybrid(std::env::var("SEPARATE_HYBRID").ok().and_then(|v| {
            let (a, b) = v.split_once(',')?;
            Some((a.parse().ok()?, b.parse().ok()?))
        }));
        arqlet_runtime::set_import_round4_off(
            std::env::var("SEPARATE_PLAIN_BORDERS").is_ok(),
            std::env::var("SEPARATE_KEEP_JOGS").is_ok(),
            std::env::var("SEPARATE_PLAIN_ORDER").is_ok(),
        );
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
                "bundles": st.bundles, "bundledEdges": st.bundled_edges, "bundlePairs": st.bundle_pairs,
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
                "tag": std::env::var("SEPARATE_TAG").ok(), "hybrid": std::env::var("SEPARATE_HYBRID").ok(), "crossingEdges": crossing, "bundleFrom": options.bundle_from, "plan": std::env::var("SEPARATE_PLAN").ok(),
                "identicalAcrossThreads": if mode.starts_with("separate-t") && t > 1 { json!(identical) } else { Value::Null },
            })
        );
    }
}
