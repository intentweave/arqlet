//! Measurement driver for the local patch path (ADR 0040, issues #431 and #257; provisional, measures only, no engine change).
//!
//! A stream of small read-through changes inside the visible view of a layered drawing: for each kind of change a number of
//! independent samples is applied to the same base drawing with `patch`, once per configuration, and one JSON line per
//! measured patch is printed: time, whether the incremental path declined and why (the `layoutDiagnostics` lines), crossings,
//! bends, line-node hits and hard violations against a fresh layout of the same patched view, and the displacement of the boxes
//! the change did not name.
//!
//!   cargo run --release -p arqlet-runtime --example patch_stream -- NAME GRAPH.json|synthetic:N VARIANT SAMPLES [CONFIGS] [KINDS]
//!
//! VARIANT: `plain` (default options, every container open, edges individual: the layered view of a bounded import),
//! `collapsed`, `open1`, `open-all` (`levelOfDetail` depth 0, 1, 99: the abstracting views whose edges are lifted).
//! CONFIGS (comma list, default `default,opts`): `default` (nothing set: the patch lays the view out again from the earlier
//! places), `opts` (`incrementalPatch`, `stableOrder` and `fixedBlocks`: every patch path that exists today), `local` (`opts`
//! plus `localToggle`, which a patch does not read today; a control), `lp` (`localPatch`, ADR 0040, nothing else).
//! KINDS (comma list, default all): add_node, remove_node, add_edge, add_edge_across, remove_edge, property, reparent, and for
//! a bounded import outside_node, outside_edge (a write the view does not project).
//!
//! The import limit is 10 000 nodes (the largest view), so a source above that is a bounded import (`fullGraph` kept).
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

fn metrics(s: &Snapshot) -> (usize, usize, usize) {
    let m = arqlet_layout::published_metrics(s).expect("metrics");
    (m.crossings, m.bends, m.line_node_hits)
}

fn hard(s: &Snapshot) -> usize {
    let m = arqlet_layout::published_metrics(s).expect("metrics");
    arqlet_layout::hard_violations(&m, s.options.required_clearance.is_some())
}

fn shared(s: &Snapshot) -> usize {
    arqlet_layout::published_metrics(s)
        .expect("metrics")
        .shared_line_pairs
}

/// (edges without a route, routes whose ends are not at the boxes of the edge's source and target).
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

/// How many of the boxes that exist before and after, and are not in `touched` (the nodes the change names and their
/// containers), moved or changed size by more than half a unit, and the largest and mean move of those that did (units).
fn displacement(
    before: &Snapshot,
    after: &Snapshot,
    touched: &BTreeSet<String>,
) -> (usize, usize, f64, f64) {
    let a = arqlet_layout::absolute_all(&before.graph, &before.boxes);
    let b = arqlet_layout::absolute_all(&after.graph, &after.boxes);
    let (mut common, mut moved, mut max, mut sum) = (0usize, 0usize, 0f64, 0f64);
    for (id, x) in &a {
        if touched.contains(id) {
            continue;
        }
        let Some(y) = b.get(id) else { continue };
        common += 1;
        let d = (x.x - y.x)
            .abs()
            .max((x.y - y.y).abs())
            .max((x.width - y.width).abs())
            .max((x.height - y.height).abs());
        if d > 0.5 {
            moved += 1;
            max = max.max(d);
            sum += d;
        }
    }
    (
        common,
        moved,
        max,
        if moved > 0 { sum / moved as f64 } else { 0. },
    )
}

fn options_of(variant: &str, config: &str) -> LayoutOptions {
    let depth = match variant {
        "collapsed" => Some(0),
        "open1" => Some(1),
        "open-all" => Some(99),
        _ => None,
    };
    let mut o = LayoutOptions {
        level_of_detail: depth.map(|d| LevelOfDetail {
            depth: Some(d),
            ..LevelOfDetail::default()
        }),
        ..LayoutOptions::default()
    };
    // `auto`: the detail tier decides the division (target 250 ms of the reference host); `comm`: `communities: 200` with the
    // containers closed below the top (#431 step 1).
    match variant {
        "auto" => {
            o.level_of_detail = Some(LevelOfDetail {
                detail: Some(arqlet_model::detail::DetailTier::Auto),
                ..LevelOfDetail::default()
            });
        }
        // `bind`: the first view within `nodes: 1000, edges: 3000`, the flat level divided where the edges bind (#460).
        "bind" => {
            o.level_of_detail = Some(LevelOfDetail {
                nodes: Some(1000),
                edges: Some(3000),
                edges_bind_communities: true,
                ..LevelOfDetail::default()
            });
        }
        "comm" => {
            o.level_of_detail = Some(LevelOfDetail {
                depth: Some(1),
                ..LevelOfDetail::default()
            });
            o.communities = 200;
        }
        _ => {}
    }
    match config {
        // `localPatch` alone (ADR 0040): the patch continues the earlier drawing where it can.
        "lp" => {
            o.local_patch = true;
        }
        "opts" | "local" => {
            o.incremental_patch = true;
            o.stable_order = true;
            o.fixed_blocks = true;
            o.local_toggle = config == "local";
        }
        _ => {}
    }
    o
}

/// What the view shows: the nodes of the view, which of them are leaves of the source (no child there), and the open
/// containers (view nodes with a child in the view).
struct Visible {
    leaves: Vec<String>,
    open: Vec<String>,
    parent: BTreeMap<String, Option<String>>,
    /// Real edges of the source whose two ends are visible leaves.
    edges: Vec<String>,
    /// Source nodes the view does not show.
    hidden_containers: Vec<String>,
    hidden_leaves: Vec<String>,
}

fn visible(s: &Snapshot, source_level: bool) -> Visible {
    let source: &Graph = s
        .full_graph
        .as_deref()
        .or(s.source_graph.as_deref())
        .unwrap_or(&s.graph);
    let has_child: BTreeSet<&str> = source
        .nodes
        .iter()
        .filter_map(|n| n.parent_id.as_deref())
        .collect();
    // An abstracting view shows collapsed containers: its writes are named in the source (its leaves and containers).
    let shown: &Graph = if source_level { source } else { &s.graph };
    let in_view: BTreeSet<&str> = shown.nodes.iter().map(|n| n.id.as_str()).collect();
    let view_parents: BTreeSet<&str> = shown
        .nodes
        .iter()
        .filter_map(|n| n.parent_id.as_deref())
        .collect();
    let mut v = Visible {
        leaves: vec![],
        open: vec![],
        parent: BTreeMap::new(),
        edges: vec![],
        hidden_containers: vec![],
        hidden_leaves: vec![],
    };
    for n in &shown.nodes {
        v.parent.insert(n.id.clone(), n.parent_id.clone());
        if !has_child.contains(n.id.as_str()) {
            v.leaves.push(n.id.clone());
        }
        if view_parents.contains(n.id.as_str()) {
            v.open.push(n.id.clone());
        }
    }
    let leaf_set: BTreeSet<&str> = v.leaves.iter().map(String::as_str).collect();
    for e in source.edges.iter() {
        if let Some(t) = e.target.as_deref() {
            if leaf_set.contains(e.source.as_str()) && leaf_set.contains(t) {
                v.edges.push(e.id.clone());
            }
        }
    }
    for n in &source.nodes {
        if !in_view.contains(n.id.as_str()) {
            if has_child.contains(n.id.as_str()) {
                v.hidden_containers.push(n.id.clone());
            } else {
                v.hidden_leaves.push(n.id.clone());
            }
        }
    }
    v
}

/// One change of `kind`: the patch and the nodes it names (with their containers: untouched boxes exclude them).
fn change(
    kind: &str,
    s: &Snapshot,
    v: &Visible,
    rng: &mut Rng,
    tag: usize,
) -> Option<(GraphPatch, BTreeSet<String>)> {
    let pick = |list: &[String], rng: &mut Rng| -> Option<String> {
        if list.is_empty() {
            None
        } else {
            Some(list[rng.next(list.len())].clone())
        }
    };
    let source: &Graph = s
        .full_graph
        .as_deref()
        .or(s.source_graph.as_deref())
        .unwrap_or(&s.graph);
    let mut named: Vec<String> = vec![];
    let value: Value = match kind {
        "add_node" => {
            let parent = pick(&v.open, rng)?;
            let siblings: Vec<String> = v
                .leaves
                .iter()
                .filter(|l| v.parent.get(*l).and_then(|p| p.as_deref()) == Some(parent.as_str()))
                .cloned()
                .collect();
            let id = format!("pn{tag}");
            let mut edges = vec![];
            for k in 0..2 {
                if let Some(o) = pick(&siblings, rng) {
                    named.push(o.clone());
                    edges.push(json!({"id": format!("pn{tag}e{k}"), "kind": "calls", "source": id, "target": o}));
                }
            }
            named.push(parent.clone());
            named.push(id.clone());
            json!({"nodes": [{"id": id, "kind": "fn", "label": id, "parentId": parent}], "edges": edges})
        }
        "remove_node" => {
            let id = pick(&v.leaves, rng)?;
            named.push(id.clone());
            json!({"removeNodes": [id]})
        }
        "add_edge" | "add_edge_across" => {
            let a = pick(&v.leaves, rng)?;
            let same = kind == "add_edge";
            let candidates: Vec<String> = v
                .leaves
                .iter()
                .filter(|l| **l != a && (v.parent.get(*l) == v.parent.get(&a)) == same)
                .cloned()
                .collect();
            let b = pick(&candidates, rng)?;
            named.push(a.clone());
            named.push(b.clone());
            json!({"edges": [{"id": format!("pe{tag}"), "kind": "calls", "source": a, "target": b}]})
        }
        "remove_edge" => {
            let id = pick(&v.edges, rng)?;
            let e = source.edges.iter().find(|e| e.id == id)?;
            named.push(e.source.clone());
            named.push(e.target.clone()?);
            json!({"removeEdges": [id]})
        }
        "property" => {
            let id = pick(&v.leaves, rng)?;
            named.push(id.clone());
            json!({"changeNodes": [{"id": id, "label": format!("changed {tag}"), "kind": "fn2"}]})
        }
        "reparent" => {
            let id = pick(&v.leaves, rng)?;
            let from = v.parent.get(&id).cloned().flatten();
            let others: Vec<String> = v
                .open
                .iter()
                .filter(|o| Some(o.as_str()) != from.as_deref())
                .cloned()
                .collect();
            let to = pick(&others, rng)?;
            named.push(id.clone());
            named.push(to.clone());
            json!({"changeNodes": [{"id": id, "parentId": to}]})
        }
        "outside_node" => {
            // A node under a container the view does not show (a bounded import has some).
            let parent = pick(&v.hidden_containers, rng)?;
            let id = format!("po{tag}");
            json!({"nodes": [{"id": id, "kind": "fn", "label": id, "parentId": parent}]})
        }
        "outside_edge" => {
            let a = pick(&v.hidden_leaves, rng)?;
            let b = pick(&v.hidden_leaves, rng)?;
            if a == b {
                return None;
            }
            json!({"edges": [{"id": format!("pq{tag}"), "kind": "calls", "source": a, "target": b}]})
        }
        _ => return None,
    };
    let patch: GraphPatch = serde_json::from_value(value).ok()?;
    let mut touched: BTreeSet<String> = named.into_iter().collect();
    // The containers above the named nodes.
    let mut up: Vec<String> = touched.iter().cloned().collect();
    while let Some(id) = up.pop() {
        if let Some(Some(p)) = v.parent.get(&id) {
            if touched.insert(p.clone()) {
                up.push(p.clone());
            }
        }
    }
    Some((patch, touched))
}

fn notes(s: &Snapshot) -> (String, String) {
    if let Some(d) = s
        .layout_diagnostics
        .iter()
        .find(|d| d.starts_with("Local patch"))
    {
        return (d.clone(), String::new());
    }
    let pick = |prefix: &str| {
        s.layout_diagnostics
            .iter()
            .find(|d| d.starts_with(prefix))
            .cloned()
            .unwrap_or_default()
    };
    (pick("incrementalPatch"), pick("Fixed blocks"))
}

fn round(x: f64) -> f64 {
    (x * 100.).round() / 100.
}

fn main() {
    // A real clock: the patch records its phases (`patch::phases`) only with one installed.
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now);
    arqlet_model::clock::install(|| START.get().unwrap().elapsed().as_secs_f64() * 1000.);
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 4 {
        eprintln!(
            "usage: patch_stream NAME GRAPH.json|synthetic:N VARIANT SAMPLES [CONFIGS] [KINDS]"
        );
        std::process::exit(2);
    }
    let (name, source, variant) = (&args[0], &args[1], &args[2]);
    let samples: usize = args[3].parse().unwrap();
    let configs: Vec<String> = args
        .get(4)
        .map_or("default,opts", String::as_str)
        .split(',')
        .map(String::from)
        .collect();
    let all_kinds = "add_node,remove_node,add_edge,add_edge_across,remove_edge,property,reparent,outside_node,outside_edge";
    let kinds: Vec<String> = args
        .get(5)
        .map_or(all_kinds, String::as_str)
        .split(',')
        .map(String::from)
        .collect();
    let doc: Value = match source.strip_prefix("synthetic:") {
        Some(n) => synthetic(n.parse().unwrap()),
        None => serde_json::from_str(&std::fs::read_to_string(source).unwrap()).unwrap(),
    };
    let graph: Graph = serde_json::from_value(doc).expect("graph");
    // One base drawing per configuration (its options travel in the snapshot).
    let mut bases: Vec<(String, Snapshot)> = vec![];
    for c in &configs {
        let t = Instant::now();
        let s = arqlet_runtime::import_graph_with(graph.clone(), 10_000, &options_of(variant, c))
            .expect("import");
        let ms = t.elapsed().as_secs_f64() * 1000.;
        let phases_only = std::env::var_os("PHASES_ONLY").is_some();
        let m = if phases_only { (0, 0, 0) } else { metrics(&s) };
        println!(
            "{}",
            json!({"view": name, "variant": variant, "config": c, "summary": true, "sourceNodes": graph.nodes.len(),
                   "sourceEdges": graph.edges.len(), "visible": s.boxes.len(), "viewEdges": s.graph.edges.len(),
                   "bounded": s.full_graph.is_some(), "importMs": round(ms), "crossings": m.0, "bends": m.1, "hits": m.2,
                   "hard": if phases_only { 0 } else { hard(&s) }})
        );
        bases.push((c.clone(), s));
    }
    let mut sessions: BTreeMap<usize, arqlet_runtime::engine_session::EngineSession> =
        BTreeMap::new();
    let source_level = variant != "plain";
    let vis = visible(&bases[0].1, source_level);
    for kind in &kinds {
        let mut rng = Rng(7);
        for sample in 0..samples {
            let Some((patch, touched)) = change(kind, &bases[0].1, &vis, &mut rng, sample) else {
                println!(
                    "{}",
                    json!({"view": name, "variant": variant, "kind": kind, "sample": sample, "skipped": "no candidate in the view"})
                );
                break;
            };
            let mut fresh_of: Option<(Snapshot, f64)> = None;
            let query_mode = std::env::var_os("QUERY").is_some();
            let mut rows: Vec<Value> = vec![];
            let mut pending: Vec<(usize, Snapshot)> = vec![];
            for (ci, (config, base)) in bases.iter_mut().enumerate() {
                let _ = arqlet_runtime::patch::phases::take();
                // `QUERY=1` (#249): the writes go through a session that has answered a query, as a host's do: the session's
                // query index follows each write (`patchMs`), and a query after it answers from the carried index (`queryMs`).
                if query_mode {
                    let ask = json!({"op": "query", "query": "MATCH (n {id: 'p0'}) RETURN n.id"});
                    let session = sessions.entry(ci).or_insert_with(|| {
                        let mut s = arqlet_runtime::engine_session::EngineSession::new();
                        s.load(base.clone());
                        // The session owns the graph alone from here.
                        base.source_graph = None;
                        base.structure = None;
                        let t = Instant::now();
                        let a = s.run_value(&ask);
                        println!(
                            "{}",
                            json!({"kind": "query_build", "ms": round(t.elapsed().as_secs_f64() * 1000.), "ok": a["ok"]})
                        );
                        s
                    });
                    let _ = arqlet_runtime::patch::phases::take();
                    let request = json!({"op": "patch", "patch": serde_json::to_value(&patch).unwrap(), "scene": false});
                    let t = Instant::now();
                    let answer = session.run_value(&request);
                    let ms = t.elapsed().as_secs_f64() * 1000.;
                    let phases = arqlet_runtime::patch::phases::take();
                    let t = Instant::now();
                    let q = session.run_value(&ask);
                    let query_ms = t.elapsed().as_secs_f64() * 1000.;
                    let stats = session.query_index_stats();
                    println!(
                        "{}",
                        json!({"kind": kind, "sample": sample, "config": config, "session": true, "ok": answer["ok"], "ms": round(ms),
                               "queryMs": round(query_ms), "queryOk": q["ok"], "builds": stats.builds, "carried": stats.carried,
                               "phases": phases.iter().map(|(n, t)| json!([n, round(*t)])).collect::<Vec<_>>()})
                    );
                    continue;
                }
                let t = Instant::now();
                // `STREAM=1` (#249): the writes are applied one after the other to the snapshot the host owns, as a session does
                // (`patch_snapshot_in_place`), and the snapshot a write replaces is dropped (its time is `dropMs`).
                let stream = std::env::var_os("STREAM").is_some();
                let r = if stream {
                    let (rev, lv) = (base.revision, base.layout_version);
                    arqlet_runtime::patch::patch_snapshot_in_place(base, rev, lv, &patch)
                } else {
                    arqlet_runtime::patch::patch_snapshot(
                        base,
                        base.revision,
                        base.layout_version,
                        &patch,
                    )
                };
                let ms = t.elapsed().as_secs_f64() * 1000.;
                let base: &Snapshot = base;
                let phases = arqlet_runtime::patch::phases::take();
                let r = match r {
                    Ok(r) => r,
                    Err(e) => {
                        rows.push(json!({"config": config, "error": e}));
                        continue;
                    }
                };
                if std::env::var_os("PHASES_ONLY").is_some() {
                    // #456: the phase breakdown only (no fresh layout, no quality metrics: at 100k they cost minutes).
                    rows.push(json!({"view": name, "variant": variant, "kind": kind, "sample": sample, "config": config,
                        "ms": round(ms), "phases": phases.iter().map(|(n, t)| json!([n, round(*t)])).collect::<Vec<_>>(),
                        "incremental": notes(&r).0, "boxesAfter": r.boxes.len(), "viewEdges": r.graph.edges.len()}));
                    if stream {
                        pending.push((ci, r));
                    }
                    continue;
                }
                // The fresh layout of the same patched view (the first configuration's graph and options, no earlier drawing).
                if fresh_of.is_none() {
                    let mut o = r.options.clone();
                    o.incremental_patch = false;
                    o.stable_order = false;
                    o.fixed_blocks = false;
                    o.local_toggle = false;
                    o.continue_patch = false;
                    let t = Instant::now();
                    let f = arqlet_layout::compute(&r.graph, None, &BTreeSet::new(), &o)
                        .expect("fresh layout");
                    fresh_of = Some((f, t.elapsed().as_secs_f64() * 1000.));
                }
                let (fresh, fresh_ms) = fresh_of.as_ref().unwrap();
                let (qa, qf) = (metrics(&r), metrics(fresh));
                let (inc, blocks) = notes(&r);
                let (common, moved, max, mean) = displacement(base, &r, &touched);
                let (_, moved_fresh, max_fresh, _) = displacement(base, fresh, &touched);
                let (missing, wrong) = completeness(&r);
                rows.push(json!({
                    "view": name, "variant": variant, "kind": kind, "sample": sample, "config": config,
                    "ms": round(ms), "phases": phases.iter().map(|(n, t)| json!([n, round(*t)])).collect::<Vec<_>>(), "freshMs": round(*fresh_ms),
                    "incremental": inc, "blocks": blocks,
                    "crossings": qa.0, "bends": qa.1, "hits": qa.2, "hard": hard(&r), "shared": shared(&r),
                    "geometryIssues": r.geometry_issues.len(), "missing": missing, "wrongDirection": wrong,
                    "freshCrossings": qf.0, "freshBends": qf.1, "freshHits": qf.2, "freshHard": hard(fresh),
                    "freshShared": shared(fresh), "freshGeometryIssues": fresh.geometry_issues.len(),
                    "untouched": common, "moved": moved, "maxMove": round(max), "meanMove": round(mean),
                    "movedFresh": moved_fresh, "maxMoveFresh": round(max_fresh),
                    "boxesBefore": base.boxes.len(), "boxesAfter": r.boxes.len(),
                    "geometryChanged": r.boxes != base.boxes
                        || serde_json::to_string(&r.routes).ok() != serde_json::to_string(&base.routes).ok(),
                }));
            }
            for r in rows {
                println!("{r}");
            }
            for (ci, next) in pending {
                let old = std::mem::replace(&mut bases[ci].1, next);
                let td = Instant::now();
                drop(old);
                println!(
                    "{}",
                    json!({"kind": kind, "sample": sample, "dropMs": round(td.elapsed().as_secs_f64() * 1000.)})
                );
            }
        }
    }
}

fn synthetic(n: usize) -> Value {
    // package > dir (5) > file (5) > symbol (8): 231 nodes per package; edges: 70 % in a file, 15 % in a package, 15 % across
    // (the generator of `toggle_default.rs`).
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
