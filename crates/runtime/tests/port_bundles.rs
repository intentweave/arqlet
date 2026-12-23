//! Provisional (#1018): partial edge bundling at a shared port or side, up to where the routes part (`trunks: "targetPort"`
//! and `"ports"`; `"sourcePort"` is the source side as before). The acceptance criteria are requests through `dispatch` and the
//! answers a host reads: the scene's `nets` (which edges share which segment) and the per-edge routes that stay whole. The
//! oracle is not the engine's report: the shared lines are measured from the routes themselves, pair by pair.

use arqlet_model::Snapshot;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn run(request: Value) -> Value {
    serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap()
}

/// Imports `graph` with the options and returns the snapshot and the scene.
fn draw(graph: &Value, options: Value) -> (Value, Value) {
    let imported = run(json!({"op": "import", "graph": graph, "limit": 1000, "options": options}));
    assert_eq!(imported["ok"], true, "{imported}");
    let snapshot = imported["snapshot"].clone();
    let scene = run(json!({"op": "scene", "snapshot": snapshot}));
    assert_eq!(scene["ok"], true, "{scene}");
    (snapshot, scene["scene"].clone())
}

fn graph(ids: &[&str], edges: &[(&str, &str)]) -> Value {
    let nodes: Vec<Value> = ids
        .iter()
        .map(|id| json!({"id": id, "kind": "block", "label": id, "parentId": null}))
        .collect();
    let edges: Vec<Value> = edges
        .iter()
        .enumerate()
        .map(|(i, (s, t))| json!({"id": format!("e{i}"), "kind": "signal", "source": s, "target": t}))
        .collect();
    json!({"nodes": nodes, "edges": edges, "defaultDirection": "lr"})
}

type Pt = (f64, f64);

fn points(v: &Value) -> Vec<Pt> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|p| (p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap()))
        .collect()
}

fn length(p: &[Pt]) -> f64 {
    p.windows(2)
        .map(|w| ((w[0].0 - w[1].0).powi(2) + (w[0].1 - w[1].1).powi(2)).sqrt())
        .sum()
}

/// The length two polylines run on one line together (axis-parallel segments, collinear overlap).
fn shared_length(a: &[Pt], b: &[Pt]) -> f64 {
    let mut total = 0.;
    for s in a.windows(2) {
        for t in b.windows(2) {
            let (horizontal_s, horizontal_t) = (
                (s[0].1 - s[1].1).abs() < 1e-6,
                (t[0].1 - t[1].1).abs() < 1e-6,
            );
            if horizontal_s != horizontal_t {
                continue;
            }
            let (line_s, line_t, range_s, range_t) = if horizontal_s {
                (s[0].1, t[0].1, (s[0].0, s[1].0), (t[0].0, t[1].0))
            } else {
                (s[0].0, t[0].0, (s[0].1, s[1].1), (t[0].1, t[1].1))
            };
            if (line_s - line_t).abs() > 1e-6 {
                continue;
            }
            let lo = range_s.0.min(range_s.1).max(range_t.0.min(range_t.1));
            let hi = range_s.0.max(range_s.1).min(range_t.0.max(range_t.1));
            if hi > lo {
                total += hi - lo;
            }
        }
    }
    total
}

struct Boxed {
    id: String,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    container: bool,
}

fn boxes(scene: &Value) -> Vec<Boxed> {
    scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| Boxed {
            id: n["id"].as_str().unwrap().to_string(),
            x: n["bounds"]["x"].as_f64().unwrap(),
            y: n["bounds"]["y"].as_f64().unwrap(),
            w: n["bounds"]["width"].as_f64().unwrap(),
            h: n["bounds"]["height"].as_f64().unwrap(),
            container: n["container"].as_bool().unwrap(),
        })
        .collect()
}

/// Whether an axis-parallel segment runs through the inside of a box.
fn through(a: Pt, b: Pt, r: &Boxed) -> bool {
    let (x0, x1, y0, y1) = (r.x + 0.5, r.x + r.w - 0.5, r.y + 0.5, r.y + r.h - 0.5);
    a.0.max(b.0) > x0 && a.0.min(b.0) < x1 && a.1.max(b.1) > y0 && a.1.min(b.1) < y1
}

/// The routes by edge id, after the gates every drawing must meet: a route per edge in its logical direction, from its source
/// to its target, orthogonal, through no leaf node it does not attach; no geometry issue, no line-node hit and no unintended
/// shared line in the engine's own metrics.
fn gates(snapshot: &Value, scene: &Value) -> BTreeMap<String, Vec<Pt>> {
    assert!(
        snapshot["geometryIssues"].as_array().unwrap().is_empty(),
        "{}",
        snapshot["geometryIssues"]
    );
    let typed: Snapshot = serde_json::from_value(snapshot.clone()).unwrap();
    let metrics = arqlet_layout::published_metrics(&typed).unwrap();
    assert_eq!(metrics.line_node_hits, 0, "line-node hits");
    assert_eq!(
        metrics.shared_line_pairs, 0,
        "shared lines the bundles do not name"
    );
    let rects = boxes(scene);
    let drawn = scene["routes"].as_array().unwrap();
    let mut out = BTreeMap::new();
    for e in snapshot["graph"]["edges"].as_array().unwrap() {
        if e["target"].is_null() {
            continue;
        }
        let id = e["id"].as_str().unwrap();
        let r = drawn
            .iter()
            .find(|r| r["id"] == id)
            .unwrap_or_else(|| panic!("edge {id} has no route"));
        assert_eq!(r["source"], e["source"], "{id}: logical direction");
        assert_eq!(r["target"], e["target"], "{id}: logical direction");
        let p = points(&r["points"]);
        let inside = |node: &Value, q: Pt| {
            let b = rects
                .iter()
                .find(|b| &b.id == node.as_str().unwrap())
                .unwrap();
            q.0 >= b.x - 1. && q.0 <= b.x + b.w + 1. && q.1 >= b.y - 1. && q.1 <= b.y + b.h + 1.
        };
        assert!(inside(&e["source"], p[0]), "{id}: starts at its source");
        assert!(
            inside(&e["target"], p[p.len() - 1]),
            "{id}: ends at its target"
        );
        for w in p.windows(2) {
            assert!(
                (w[0].0 - w[1].0).abs() < 1e-6 || (w[0].1 - w[1].1).abs() < 1e-6,
                "{id}: a diagonal segment"
            );
            for b in rects.iter().filter(|b| !b.container) {
                if Value::from(b.id.as_str()) != e["source"]
                    && Value::from(b.id.as_str()) != e["target"]
                {
                    assert!(!through(w[0], w[1], b), "{id} runs through {}", b.id);
                }
            }
        }
        out.insert(id.to_string(), p);
    }
    out
}

fn nets(scene: &Value) -> Vec<Value> {
    scene["nets"].as_array().cloned().unwrap_or_default()
}

fn members(net: &Value) -> Vec<String> {
    net["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["edge"].as_str().unwrap().to_string())
        .collect()
}

/// The answer's claim, checked against the routes: two edges share a line exactly when one net names them together on its
/// trunk or on a branch, and a branch's line is on the routes of all the edges it names.
fn answer_matches_routes(scene: &Value, routes: &BTreeMap<String, Vec<Pt>>) {
    let mut named: BTreeSet<(String, String)> = BTreeSet::new();
    for net in nets(scene) {
        let all = members(&net);
        let trunk = points(&net["trunk"]);
        if trunk.len() >= 2 {
            for a in &all {
                for b in &all {
                    if a < b {
                        named.insert((a.clone(), b.clone()));
                    }
                }
            }
        }
        for branch in net["branches"].as_array().unwrap() {
            let line = points(&branch["points"]);
            let edges: Vec<String> = branch["edges"]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| e.as_str().unwrap().to_string())
                .collect();
            for id in &edges {
                assert!(
                    shared_length(&line, &routes[id]) >= length(&line) - 1e-3,
                    "{id} does not run along the branch it is named on"
                );
            }
            for a in &edges {
                for b in &edges {
                    if a < b {
                        named.insert((a.clone(), b.clone()));
                    }
                }
            }
        }
    }
    let ids: Vec<&String> = routes.keys().collect();
    for (i, a) in ids.iter().enumerate() {
        for b in &ids[i + 1..] {
            let overlap = shared_length(&routes[*a], &routes[*b]);
            let pair = ((*a).clone(), (*b).clone());
            if overlap > 1e-3 {
                assert!(
                    named.contains(&pair),
                    "{a} and {b} share {overlap} but no net says so"
                );
            } else {
                assert!(
                    !named.contains(&pair),
                    "a net names {a} and {b} though they share no line"
                );
            }
        }
    }
}

/// The columns of nodes (distinct x of the boxes) strictly inside the x range of a line: how many ranks it runs across.
fn ranks_across(scene: &Value, line: &[Pt]) -> usize {
    let (lo, hi) = line
        .iter()
        .fold((f64::MAX, f64::MIN), |(l, h), p| (l.min(p.0), h.max(p.0)));
    let xs: BTreeSet<i64> = boxes(scene)
        .iter()
        .filter(|b| !b.container && b.x > lo && b.x + b.w < hi)
        .map(|b| b.x as i64)
        .collect();
    xs.len()
}

/// A source with edges to the next rank and to targets two, three and four ranks on, along a chain.
fn fan() -> Value {
    graph(
        &["a", "c1", "c2", "c3", "c4", "x", "y"],
        &[
            ("a", "c1"),
            ("c1", "c2"),
            ("c2", "c3"),
            ("c3", "c4"),
            ("a", "c2"),
            ("a", "c3"),
            ("a", "c4"),
            ("a", "x"),
            ("y", "c3"),
            ("y", "c4"),
        ],
    )
}

/// The same drawing with every edge reversed: a fan into one node.
fn reversed(g: &Value) -> Value {
    let mut r = g.clone();
    for e in r["edges"].as_array_mut().unwrap() {
        let (s, t) = (e["source"].clone(), e["target"].clone());
        e["source"] = t;
        e["target"] = s;
    }
    r
}

#[test]
fn a_fan_out_runs_on_one_line_across_ranks_until_its_routes_part() {
    let g = fan();
    let (snapshot, scene) = draw(&g, json!({"trunks": "ports"}));
    let routes = gates(&snapshot, &scene);
    answer_matches_routes(&scene, &routes);
    let net = nets(&scene)
        .into_iter()
        .find(|n| n["id"] == "net:a")
        .unwrap_or_else(|| panic!("{scene}"));
    // A branch that two or more edges run on, across at least two ranks, whose edges part to targets in different ranks.
    let long = net["branches"].as_array().unwrap().iter().find(|b| {
        let edges = b["edges"].as_array().unwrap();
        edges.len() >= 2 && ranks_across(&scene, &points(&b["points"])) >= 2
    });
    let long = long.unwrap_or_else(|| panic!("no shared line across ranks: {net}"));
    let targets: BTreeSet<String> = long["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            let id = e.as_str().unwrap();
            drawn_target(&snapshot, id)
        })
        .collect();
    assert!(
        targets.len() >= 2,
        "the edges part at different targets: {targets:?}"
    );
    // Each edge keeps its own end: the routes differ, and they are not the same line as a whole.
    let distinct: BTreeSet<String> = routes.values().map(|p| format!("{p:?}")).collect();
    assert_eq!(distinct.len(), routes.len());
    // The source side alone (the earlier option) shares the first channel only: less of the line is shared.
    let (before_snapshot, before) = draw(&g, json!({"trunks": "sourcePort"}));
    let before_routes = gates(&before_snapshot, &before);
    let shared = |r: &BTreeMap<String, Vec<Pt>>, s: &Value| -> f64 {
        let mut total = 0.;
        for net in nets(s).iter().filter(|n| n["id"] == "net:a") {
            for b in net["branches"].as_array().unwrap() {
                let n = b["edges"].as_array().unwrap().len();
                if n >= 2 {
                    total += length(&points(&b["points"])) * (n - 1) as f64;
                }
            }
        }
        let _ = r;
        total
    };
    assert!(
        shared(&routes, &scene) > shared(&before_routes, &before),
        "{} against {}",
        shared(&routes, &scene),
        shared(&before_routes, &before)
    );
}

fn drawn_target(snapshot: &Value, edge: &str) -> String {
    snapshot["graph"]["edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == edge)
        .unwrap()["target"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn a_fan_in_runs_on_one_line_across_ranks_from_where_its_routes_meet() {
    let g = reversed(&fan());
    let (snapshot, scene) = draw(&g, json!({"trunks": "targetPort"}));
    let routes = gates(&snapshot, &scene);
    answer_matches_routes(&scene, &routes);
    let net = nets(&scene)
        .into_iter()
        .find(|n| n["id"] == "netin:a")
        .unwrap_or_else(|| panic!("{scene}"));
    assert_eq!(net["fanIn"], true);
    assert!(members(&net).len() >= 3);
    assert!(
        net["branches"].as_array().unwrap().iter().any(|b| {
            b["edges"].as_array().unwrap().len() >= 2
                && ranks_across(&scene, &points(&b["points"])) >= 2
        }),
        "no shared line across ranks: {net}"
    );
    // Seen from the target the trunk and branches are the route read against its direction.
    for edge in net["edges"].as_array().unwrap() {
        let id = edge["edge"].as_str().unwrap();
        let mut walked = points(&net["trunk"]);
        for i in edge["branches"].as_array().unwrap() {
            walked.extend(points(
                &net["branches"][i.as_u64().unwrap() as usize]["points"],
            ));
        }
        let mut route = routes[id].clone();
        route.reverse();
        assert_eq!(walked.first(), route.first(), "{id}");
        assert_eq!(walked.last(), route.last(), "{id}");
        assert!((length(&walked) - length(&route)).abs() < 1e-3, "{id}");
    }
}

#[test]
fn both_ends_at_once_keep_every_edge_complete() {
    // Two hubs, long edges between them and short ones around: edges in a fan-out and a fan-in at the same time.
    let g = graph(
        &["s", "m1", "m2", "m3", "t", "u", "v"],
        &[
            ("s", "m1"),
            ("m1", "m2"),
            ("m2", "m3"),
            ("m3", "t"),
            ("s", "m2"),
            ("s", "m3"),
            ("s", "t"),
            ("s", "u"),
            ("u", "t"),
            ("v", "t"),
            ("m1", "t"),
            ("m2", "t"),
        ],
    );
    let (snapshot, scene) = draw(&g, json!({"trunks": "ports"}));
    let routes = gates(&snapshot, &scene);
    answer_matches_routes(&scene, &routes);
    let ids: Vec<String> = nets(&scene)
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect();
    assert!(ids.iter().any(|i| i == "net:s"), "{ids:?}");
    assert!(ids.iter().any(|i| i == "netin:t"), "{ids:?}");
    // The same view without the option: the same edges, complete.
    let (plain_snapshot, plain) = draw(&g, json!({}));
    assert_eq!(gates(&plain_snapshot, &plain).len(), routes.len());
    assert!(plain.get("nets").is_none());
}

#[test]
fn explicit_ports_bundle_only_with_their_own_port() {
    let mut g = graph(
        &["a", "b", "t0", "t1", "t2", "t3", "t4", "t5", "z"],
        &[
            ("a", "t0"),
            ("a", "t1"),
            ("a", "t2"),
            ("a", "t3"),
            ("a", "t4"),
            ("a", "t5"),
            ("t0", "t1"),
            ("t1", "t2"),
            ("t2", "t3"),
            ("t3", "t4"),
            ("t4", "t5"),
            ("t0", "z"),
            ("t1", "z"),
            ("b", "z"),
        ],
    );
    g["ports"] = json!([
        {"id": "a.p", "nodeId": "a", "side": "right", "offset": 0.25},
        {"id": "a.q", "nodeId": "a", "side": "right", "offset": 0.75},
        {"id": "z.i", "nodeId": "z", "side": "left", "offset": 0.3},
        {"id": "z.j", "nodeId": "z", "side": "left", "offset": 0.7},
    ]);
    let port = |edge: &str, source: Option<&str>, target: Option<&str>| json!({"edgeId": edge, "sourcePort": source, "targetPort": target});
    g["edgePorts"] = json!([
        port("e0", Some("a.p"), None),
        port("e1", Some("a.p"), None),
        port("e2", Some("a.p"), None),
        port("e3", Some("a.q"), None),
        port("e4", Some("a.q"), None),
        port("e5", Some("a.q"), None),
        port("e11", None, Some("z.i")),
        port("e12", None, Some("z.i")),
        port("e13", None, Some("z.j")),
    ]);
    let (snapshot, scene) = draw(&g, json!({"trunks": "ports"}));
    let routes = gates(&snapshot, &scene);
    answer_matches_routes(&scene, &routes);
    // The oracle: of two edges that leave `a`, those at one port may share a line, those at different ports never do.
    let port_of = |id: &str| match id {
        "e0" | "e1" | "e2" => Some("p"),
        "e3" | "e4" | "e5" => Some("q"),
        _ => None,
    };
    let mut same_port_shared = 0.;
    for (x, px) in routes.iter().filter(|(i, _)| port_of(i).is_some()) {
        for (y, py) in routes.iter().filter(|(i, _)| port_of(i).is_some()) {
            if x < y {
                let overlap = shared_length(px, py);
                if port_of(x) != port_of(y) {
                    assert!(
                        overlap < 1e-3,
                        "{x} and {y} are at different ports and share {overlap}"
                    );
                } else {
                    same_port_shared += overlap;
                }
            }
        }
    }
    assert!(same_port_shared > 0., "the edges of one port bundle");
    for net in nets(&scene) {
        let id = net["id"].as_str().unwrap();
        let all = members(&net);
        match id {
            "net:a:a.p" => assert_eq!(all, ["e0", "e1", "e2"]),
            "net:a:a.q" => assert_eq!(all, ["e3", "e4", "e5"]),
            "netin:z:z.i" => assert_eq!(all, ["e11", "e12"]),
            _ => {}
        }
    }
    assert!(
        nets(&scene).iter().any(|n| n["id"] == "net:a:a.p"),
        "{scene}"
    );
    assert!(
        nets(&scene).iter().any(|n| n["id"] == "net:a:a.q"),
        "{scene}"
    );
}

#[test]
fn self_loops_parallel_and_antiparallel_edges_stay_correct() {
    let g = graph(
        &["a", "b", "c", "d", "e"],
        &[
            ("a", "b"),
            ("a", "b"),
            ("b", "a"),
            ("a", "a"),
            ("a", "c"),
            ("a", "d"),
            ("c", "d"),
            ("d", "e"),
            ("a", "e"),
            ("b", "e"),
            ("e", "e"),
            ("c", "e"),
            ("d", "a"),
        ],
    );
    for trunks in ["sourcePort", "targetPort", "ports"] {
        let (snapshot, scene) = draw(&g, json!({"trunks": trunks}));
        let routes = gates(&snapshot, &scene);
        answer_matches_routes(&scene, &routes);
        // A self-loop is in no net.
        for net in nets(&scene) {
            assert!(
                !members(&net).iter().any(|e| e == "e3" || e == "e10"),
                "{trunks}: {net}"
            );
        }
        assert_eq!(
            routes.len(),
            g["edges"].as_array().unwrap().len(),
            "{trunks}"
        );
    }
}

#[test]
fn edges_across_a_container_border_are_drawn_whole() {
    let mut ns: Vec<Value> = ["a", "z"]
        .iter()
        .map(|id| json!({"id": id, "kind": "block", "label": id, "parentId": null}))
        .collect();
    ns.push(json!({"id": "g", "kind": "group", "label": "g", "parentId": null}));
    for id in ["g1", "g2", "g3"] {
        ns.push(json!({"id": id, "kind": "block", "label": id, "parentId": "g"}));
    }
    let edges: Vec<Value> = [
        ("a", "g1"),
        ("a", "g2"),
        ("a", "g3"),
        ("g1", "g2"),
        ("g2", "g3"),
        ("g1", "z"),
        ("g2", "z"),
        ("g3", "z"),
        ("a", "z"),
    ]
    .iter()
    .enumerate()
    .map(|(i, (s, t))| json!({"id": format!("e{i}"), "kind": "signal", "source": s, "target": t}))
    .collect();
    let g = json!({"nodes": ns, "edges": edges, "defaultDirection": "lr"});
    for options in [
        json!({"trunks": "ports"}),
        json!({"trunks": "ports", "levelOfDetail": {"depth": 0}}),
    ] {
        let (snapshot, scene) = draw(&g, options);
        let routes = gates(&snapshot, &scene);
        answer_matches_routes(&scene, &routes);
    }
}

#[test]
fn the_default_and_the_other_options_are_unchanged() {
    let g = fan();
    let (omitted, scene_omitted) = draw(&g, json!({}));
    let (off, scene_off) = draw(&g, json!({"trunks": "off"}));
    assert_eq!(omitted, off);
    assert_eq!(scene_omitted, scene_off);
    assert!(omitted["options"].get("trunks").is_none());
    // The option is written by name.
    let (snapshot, _) = draw(&g, json!({"trunks": "ports"}));
    assert_eq!(snapshot["options"]["trunks"], "ports");
}

#[test]
fn the_drawing_is_the_same_for_any_thread_count() {
    let g = fan();
    let (snapshot, _) = draw(&g, json!({"trunks": "ports"}));
    let mut answers = Vec::new();
    for threads in [1, 4] {
        let refined = run(
            json!({"op": "refine", "threads": threads, "snapshot": snapshot,
            "expectedRevision": snapshot["revision"], "expectedLayoutVersion": snapshot["layoutVersion"]}),
        );
        assert_eq!(refined["ok"], true, "{refined}");
        let scene = run(json!({"op": "scene", "snapshot": refined["snapshot"]}));
        let routes = gates(&refined["snapshot"], &scene["scene"]);
        answer_matches_routes(&scene["scene"], &routes);
        answers.push(scene["scene"].to_string());
    }
    assert_eq!(answers[0], answers[1]);
}

// ---- #1026: no view is drawn worse with the option on (acceptance) ----

/// Bends, crossings (with those at a shared end) and line-node hits of the view `graph` drawn with `trunks`.
/// The options of the drawing before the port and track passes (on by default since 0.21), under the options of the test.
fn before_ports(mut options: Value) -> Value {
    for key in [
        "alignPorts",
        "spreadPorts",
        "separateTracks",
        "keepPortsOffCorners",
    ] {
        options[key] = options.get(key).cloned().unwrap_or(json!(false));
    }
    options
}

fn quality(graph: &Value, limit: u64, trunks: Option<&str>) -> (usize, usize, usize) {
    let options = before_ports(trunks.map_or(json!({}), |t| json!({"trunks": t})));
    let imported = run(json!({"op": "import", "graph": graph, "limit": limit, "options": options}));
    assert_eq!(imported["ok"], true, "{imported}");
    let snapshot: Snapshot = serde_json::from_value(imported["snapshot"].clone()).unwrap();
    let m = arqlet_layout::published_metrics(&snapshot).unwrap();
    (
        m.bends,
        m.crossings + m.shared_endpoint_crossings,
        m.line_node_hits,
    )
}

/// The frozen inputs that import quickly in a debug build (the big ones are measured by `benchmarks/eval/nets.mjs`).
#[test]
fn no_arm_draws_a_frozen_view_with_more_bends_or_crossings_than_off() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../benchmarks/inputs");
    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("manifest.json")).unwrap())
            .unwrap();
    let limits: BTreeMap<String, u64> = manifest["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| {
            (
                i["name"].as_str().unwrap().to_string(),
                i["viewLimit"].as_u64().unwrap(),
            )
        })
        .collect();
    let skipped = ["synthetic-2k", "layerweave-code", "workflow-dag"];
    let mut names: Vec<String> = std::fs::read_dir(&root)
        .unwrap()
        .filter_map(|f| f.unwrap().file_name().into_string().ok())
        .filter_map(|f| f.strip_suffix(".json").map(str::to_string))
        .filter(|n| n != "manifest" && !skipped.contains(&n.as_str()))
        .collect();
    names.sort();
    let mut failures = Vec::new();
    for name in &names {
        let graph: Value = serde_json::from_str(
            &std::fs::read_to_string(root.join(format!("{name}.json"))).unwrap(),
        )
        .unwrap();
        // The limit of the manifest, else the evaluation's default (`benchmarks/eval/nets.mjs`).
        let limit = limits.get(name).copied().unwrap_or(150);
        let off = quality(&graph, limit, None);
        for arm in ["sourcePort", "targetPort", "ports"] {
            let on = quality(&graph, limit, Some(arm));
            if on.0 > off.0 || on.1 > off.1 || on.2 > off.2 {
                failures.push(format!(
                    "{name} {arm}: bends/crossings/hits {on:?} against off {off:?}"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// The reference set (`benchmarks/datasets`, not committed): checked where it is present.
#[test]
fn no_arm_draws_a_reference_view_with_more_bends_or_crossings_than_off() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../benchmarks/datasets");
    let mut failures = Vec::new();
    for name in [
        "petri-net",
        "cloud-architecture",
        "network-vlan",
        "activity-order",
        "arqlet-pipeline",
        "bpmn-pools",
        "uml-class",
    ] {
        let Ok(text) = std::fs::read_to_string(root.join(format!("{name}.json"))) else {
            continue;
        };
        let graph: Value = serde_json::from_str(&text).unwrap();
        let off = quality(&graph, 100, None);
        for arm in ["sourcePort", "targetPort", "ports"] {
            let on = quality(&graph, 100, Some(arm));
            if on.0 > off.0 || on.1 > off.1 || on.2 > off.2 {
                failures.push(format!(
                    "{name} {arm}: bends/crossings/hits {on:?} against off {off:?}"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
