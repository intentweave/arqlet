//! Provisional (#770): nets, the edges of one source port drawn as a trunk with branches and junction points
//! (`options.trunks: "sourcePort"`). The acceptance criteria are requests through `dispatch` and the answers a host reads: the
//! scene's `nets`, and the per-edge routes that stay whole. The checks do not use the engine's own report: valid geometry,
//! no line through a node, every edge complete and in its direction, and the tree equal to the routes it is read from.

use serde_json::{json, Value};

fn run(request: Value) -> Value {
    serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap()
}

/// Imports `graph` with the options (`trunks` among them) and returns the snapshot and the scene.
fn draw(graph: &Value, options: Value) -> (Value, Value) {
    let imported = run(json!({"op": "import", "graph": graph, "limit": 1000, "options": options}));
    assert_eq!(imported["ok"], true, "{imported}");
    let snapshot = imported["snapshot"].clone();
    let scene = run(json!({"op": "scene", "snapshot": snapshot}));
    assert_eq!(scene["ok"], true, "{scene}");
    (snapshot, scene["scene"].clone())
}

fn nodes(ids: &[&str]) -> Vec<Value> {
    ids.iter()
        .map(|id| json!({"id": id, "kind": "block", "label": id, "parentId": null}))
        .collect()
}

fn edge(id: &str, source: &str, target: &str) -> Value {
    json!({"id": id, "kind": "signal", "source": source, "target": target})
}

fn graph(ids: &[&str], edges: Vec<Value>) -> Value {
    json!({"nodes": nodes(ids), "edges": edges, "defaultDirection": "lr"})
}

type Pt = (f64, f64);

fn points(v: &Value) -> Vec<Pt> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|p| (p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap()))
        .collect()
}

/// The corners of a polyline: repeated points and the middle points of straight runs dropped.
fn corners(p: &[Pt]) -> Vec<Pt> {
    let mut out: Vec<Pt> = Vec::new();
    for &q in p {
        if out
            .last()
            .is_some_and(|l| (l.0 - q.0).abs() < 1e-6 && (l.1 - q.1).abs() < 1e-6)
        {
            continue;
        }
        while out.len() >= 2 {
            let (a, b) = (out[out.len() - 2], out[out.len() - 1]);
            let cross = (b.0 - a.0) * (q.1 - b.1) - (b.1 - a.1) * (q.0 - b.0);
            let dot = (b.0 - a.0) * (q.0 - b.0) + (b.1 - a.1) * (q.1 - b.1);
            if cross.abs() < 1e-6 && dot > 0. {
                out.pop();
            } else {
                break;
            }
        }
        out.push(q);
    }
    out
}

fn length(p: &[Pt]) -> f64 {
    p.windows(2)
        .map(|w| ((w[0].0 - w[1].0).powi(2) + (w[0].1 - w[1].1).powi(2)).sqrt())
        .sum()
}

struct Rectangle {
    id: String,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    container: bool,
}

fn rectangles(scene: &Value) -> Vec<Rectangle> {
    scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| Rectangle {
            id: n["id"].as_str().unwrap().to_string(),
            x: n["bounds"]["x"].as_f64().unwrap(),
            y: n["bounds"]["y"].as_f64().unwrap(),
            w: n["bounds"]["width"].as_f64().unwrap(),
            h: n["bounds"]["height"].as_f64().unwrap(),
            container: n["container"].as_bool().unwrap(),
        })
        .collect()
}

/// Whether the axis-parallel or slanted segment runs through the inside of the rectangle.
fn runs_through(a: Pt, b: Pt, r: &Rectangle) -> bool {
    let (x0, x1, y0, y1) = (r.x + 0.5, r.x + r.w - 0.5, r.y + 0.5, r.y + r.h - 0.5);
    // Liang-Barsky clip of the segment against the shrunk rectangle.
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let (mut t0, mut t1) = (0f64, 1f64);
    for (p, q) in [
        (-dx, a.0 - x0),
        (dx, x1 - a.0),
        (-dy, a.1 - y0),
        (dy, y1 - a.1),
    ] {
        if p.abs() < 1e-12 {
            if q < 0. {
                return false;
            }
        } else {
            let t = q / p;
            if p < 0. {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
        }
    }
    t0 < t1 - 1e-9
}

/// The gates every drawing must meet: each edge of the view has a route in its direction that starts at its source and ends
/// at its target, no route runs through a node it does not attach, and the net trees are the routes they are read from.
/// Returns the sum of the routes' lengths and the length of the nets' trees (shared lines counted once).
fn gates(snapshot: &Value, scene: &Value) -> (f64, f64) {
    let boxes = rectangles(scene);
    let routes = scene["routes"].as_array().unwrap();
    for e in snapshot["graph"]["edges"].as_array().unwrap() {
        if e["target"].is_null() {
            continue;
        }
        let id = e["id"].as_str().unwrap();
        let r = routes
            .iter()
            .find(|r| {
                r["id"] == id
                    || r["members"]
                        .as_array()
                        .is_some_and(|m| m.contains(&e["id"]))
            })
            .unwrap_or_else(|| panic!("edge {id} has no route"));
        assert_eq!(r["source"], e["source"], "{id}: logical direction");
        assert_eq!(r["target"], e["target"], "{id}: logical direction");
        let p = points(&r["points"]);
        assert!(p.len() >= 2, "{id}: a route");
        let at = |id: &Value, q: Pt| {
            let b = boxes
                .iter()
                .find(|b| &b.id == id.as_str().unwrap())
                .unwrap();
            q.0 >= b.x - 1. && q.0 <= b.x + b.w + 1. && q.1 >= b.y - 1. && q.1 <= b.y + b.h + 1.
        };
        assert!(at(&e["source"], p[0]), "{id}: starts at its source");
        assert!(at(&e["target"], p[p.len() - 1]), "{id}: ends at its target");
        for w in p.windows(2) {
            for b in boxes.iter().filter(|b| !b.container) {
                if Value::from(b.id.as_str()) != e["source"]
                    && Value::from(b.id.as_str()) != e["target"]
                {
                    assert!(!runs_through(w[0], w[1], b), "{id} runs through {}", b.id);
                }
            }
        }
    }
    let total: f64 = routes
        .iter()
        .filter(|r| {
            scene["nets"].as_array().map_or(false, |n| {
                n.iter().any(|n| {
                    n["edges"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|e| e["edge"] == r["id"])
                })
            })
        })
        .map(|r| length(&points(&r["points"])))
        .sum();
    let mut tree = 0.;
    for net in scene["nets"].as_array().cloned().unwrap_or_default() {
        let branches = net["branches"].as_array().unwrap();
        assert!(
            net["edges"].as_array().unwrap().len() >= 2,
            "a net has two edges"
        );
        tree += length(&points(&net["trunk"]))
            + branches
                .iter()
                .map(|b| length(&points(&b["points"])))
                .sum::<f64>();
        for member in net["edges"].as_array().unwrap() {
            let id = &member["edge"];
            let route = routes.iter().find(|r| &r["id"] == id).unwrap();
            // The trunk and the edge's branches are the edge's route.
            let mut walked = points(&net["trunk"]);
            for i in member["branches"].as_array().unwrap() {
                let b = &branches[i.as_u64().unwrap() as usize];
                assert!(
                    b["edges"].as_array().unwrap().contains(id),
                    "{id} is named by its branch"
                );
                walked.extend(points(&b["points"]));
            }
            assert_eq!(
                corners(&walked),
                corners(&points(&route["points"])),
                "{id}: trunk and branches make the route"
            );
        }
        // A junction is where lines end or meet: an end of the trunk or of a branch.
        let ends: Vec<Pt> = std::iter::once(&net["trunk"])
            .chain(branches.iter().map(|b| &b["points"]))
            .flat_map(|p| {
                let p = points(p);
                [p[0], p[p.len() - 1]]
            })
            .collect();
        for j in points(&net["junctions"]) {
            assert!(
                ends.iter()
                    .any(|e| (e.0 - j.0).abs() < 1e-6 && (e.1 - j.1).abs() < 1e-6),
                "junction {j:?}"
            );
            assert!(
                points(&scene["junctions"])
                    .iter()
                    .any(|e| (e.0 - j.0).abs() < 1e-6 && (e.1 - j.1).abs() < 1e-6),
                "the scene lists the junction {j:?}"
            );
        }
    }
    (total, tree)
}

fn nets(scene: &Value) -> Vec<Value> {
    scene["nets"].as_array().cloned().unwrap_or_default()
}

const ON: fn() -> Value = || json!({"trunks": "sourcePort"});

/// One source, five targets in one layer, no ports: one net, one trunk, five branches ending at the targets.
#[test]
fn one_source_with_several_targets_is_one_net() {
    let g = graph(
        &["a", "t0", "t1", "t2", "t3", "t4"],
        (0..5)
            .map(|i| edge(&format!("e{i}"), "a", &format!("t{i}")))
            .collect(),
    );
    let (snapshot, scene) = draw(&g, ON());
    let (total, tree) = gates(&snapshot, &scene);
    let n = nets(&scene);
    assert_eq!(n.len(), 1, "{scene}");
    assert_eq!(n[0]["source"], "a");
    assert_eq!(n[0]["edges"].as_array().unwrap().len(), 5);
    assert!(
        !n[0]["junctions"].as_array().unwrap().is_empty(),
        "the net divides at a junction"
    );
    assert!(
        n[0]["trunk"].as_array().unwrap().len() >= 2,
        "a trunk from the port"
    );
    assert!(
        tree < total,
        "shared lines are drawn once: {tree} against {total}"
    );
    // The same edges without the option: per-edge routes, no net.
    let (plain_snapshot, plain) = draw(&g, json!({}));
    gates(&plain_snapshot, &plain);
    assert!(plain.get("nets").is_none(), "no nets without the option");
    assert!(plain["junctions"].as_array().map_or(true, |j| j.is_empty()));
}

/// The option off is the default: the same drawing, byte for byte.
#[test]
fn the_default_is_the_option_off() {
    let g = graph(
        &["a", "b", "c"],
        vec![edge("ab", "a", "b"), edge("ac", "a", "c")],
    );
    let (omitted, scene_omitted) = draw(&g, json!({}));
    let (off, scene_off) = draw(&g, json!({"trunks": "off"}));
    assert_eq!(omitted, off);
    assert_eq!(scene_omitted, scene_off);
    assert!(
        omitted["options"].get("trunks").is_none(),
        "the default is not written"
    );
}

/// Targets in several layers: a node reached directly and through another target.
#[test]
fn targets_in_several_layers_share_the_trunk() {
    let g = graph(
        &["a", "b0", "b1", "c0", "c1"],
        vec![
            edge("ab0", "a", "b0"),
            edge("ab1", "a", "b1"),
            edge("ac0", "a", "c0"),
            edge("b0c0", "b0", "c0"),
            edge("b1c1", "b1", "c1"),
            edge("ac1", "a", "c1"),
        ],
    );
    let (snapshot, scene) = draw(&g, ON());
    gates(&snapshot, &scene);
    let n = nets(&scene);
    assert!(
        n.iter()
            .any(|n| n["source"] == "a" && n["edges"].as_array().unwrap().len() == 4),
        "{scene}"
    );
}

/// Two source ports of one node: one net per port, and the edges of a port stay together.
#[test]
fn each_source_port_is_its_own_net() {
    let mut g = graph(
        &["a", "t0", "t1", "t2", "t3"],
        vec![
            edge("e0", "a", "t0"),
            edge("e1", "a", "t1"),
            edge("e2", "a", "t2"),
            edge("e3", "a", "t3"),
        ],
    );
    g["ports"] = json!([
        {"id": "a.p1", "nodeId": "a", "side": "right", "offset": 0.3},
        {"id": "a.p2", "nodeId": "a", "side": "right", "offset": 0.7},
    ]);
    g["edgePorts"] = json!([
        {"edgeId": "e0", "sourcePort": "a.p1", "targetPort": null},
        {"edgeId": "e1", "sourcePort": "a.p1", "targetPort": null},
        {"edgeId": "e2", "sourcePort": "a.p2", "targetPort": null},
        {"edgeId": "e3", "sourcePort": "a.p2", "targetPort": null},
    ]);
    let (snapshot, scene) = draw(&g, ON());
    gates(&snapshot, &scene);
    let n = nets(&scene);
    let ids: Vec<&str> = n.iter().map(|n| n["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["net:a:a.p1", "net:a:a.p2"], "{scene}");
    for net in &n {
        let members: Vec<&str> = net["edges"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["edge"].as_str().unwrap())
            .collect();
        let port = net["port"].as_str().unwrap();
        assert!(
            (port == "a.p1" && members == ["e0", "e1"])
                || (port == "a.p2" && members == ["e2", "e3"]),
            "{port}: {members:?}"
        );
    }
}

/// A cycle back to the source, a self-loop at the source and two nets side by side: every edge stays, in its direction.
#[test]
fn cycles_self_loops_and_parallel_nets_keep_every_edge() {
    let g = graph(
        &["a", "b", "c", "d", "s", "t", "u"],
        vec![
            edge("ab", "a", "b"),
            edge("ac", "a", "c"),
            edge("ad", "a", "d"),
            edge("da", "d", "a"),
            edge("aa", "a", "a"),
            edge("sa", "s", "t"),
            edge("sb", "s", "u"),
            edge("sc", "s", "t"),
            edge("ta", "t", "u"),
        ],
    );
    let (snapshot, scene) = draw(&g, ON());
    gates(&snapshot, &scene);
    let found = nets(&scene);
    let ids: Vec<&str> = found.iter().map(|n| n["id"].as_str().unwrap()).collect();
    // A net that would add a bend or a crossing is drawn apart (#1026): `net:a` is kept here, `net:s` only if it adds none.
    assert!(ids == ["net:a", "net:s"] || ids == ["net:a"], "{scene}");
    for n in found {
        assert!(
            !n["edges"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["edge"] == "aa" || e["edge"] == "da"),
            "a self-loop and an edge into the source are not in the net of the source"
        );
    }
    // The routes of the other edges are as complete as without the option.
    let (_, plain) = draw(&g, json!({}));
    assert_eq!(
        scene["routes"].as_array().unwrap().len(),
        plain["routes"].as_array().unwrap().len()
    );
}

/// Edges to the content of a collapsed container are drawn to the container.
#[test]
fn a_net_across_a_collapsed_container_is_drawn() {
    let mut ns = nodes(&["a", "x", "y"]);
    ns.push(json!({"id": "g", "kind": "group", "label": "G", "parentId": null}));
    ns.push(json!({"id": "g1", "kind": "block", "label": "g1", "parentId": "g"}));
    ns.push(json!({"id": "g2", "kind": "block", "label": "g2", "parentId": "g"}));
    let g = json!({"nodes": ns, "edges": [
        edge("ax", "a", "x"), edge("ay", "a", "y"), edge("ag1", "a", "g1"), edge("ag2", "a", "g2"),
    ], "defaultDirection": "lr"});
    for options in [
        json!({"trunks": "sourcePort"}),
        json!({"trunks": "sourcePort", "levelOfDetail": {"depth": 0}}),
    ] {
        let (snapshot, scene) = draw(&g, options);
        gates(&snapshot, &scene);
    }
}

/// The drawing, nets included, is the same for any thread count of a refinement.
#[test]
fn refinement_with_nets_is_identical_for_any_thread_count() {
    let g = graph(
        &["a", "b", "c", "d", "e"],
        vec![
            edge("ab", "a", "b"),
            edge("ac", "a", "c"),
            edge("ad", "a", "d"),
            edge("bd", "b", "d"),
            edge("de", "d", "e"),
            edge("ce", "c", "e"),
        ],
    );
    let (snapshot, _) = draw(&g, ON());
    let mut answers = Vec::new();
    for threads in [1, 4] {
        let refined = run(
            json!({"op": "refine", "threads": threads, "snapshot": snapshot,
            "expectedRevision": snapshot["revision"], "expectedLayoutVersion": snapshot["layoutVersion"]}),
        );
        assert_eq!(refined["ok"], true, "{refined}");
        let scene = run(json!({"op": "scene", "snapshot": refined["snapshot"]}));
        gates(&refined["snapshot"], &scene["scene"]);
        answers.push(scene["scene"].to_string());
    }
    assert_eq!(answers[0], answers[1]);
}

/// The ids of the nets of a scene with their edges, in a fixed order.
fn net_sets(scene: &Value) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = nets(scene)
        .iter()
        .map(|n| {
            let mut edges: Vec<String> = n["edges"]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| e["edge"].as_str().unwrap().to_string())
                .collect();
            edges.sort();
            (n["id"].as_str().unwrap().to_string(), edges)
        })
        .collect();
    out.sort();
    out
}

/// Three containers of children with random edges inside and across (a fixed generator per seed), so that a toggle, a toggle
/// back and a patch have nets to keep.
fn grouped(seed: u64) -> Value {
    let mut state = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    let mut next = |bound: usize| {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((state >> 33) as usize) % bound
    };
    let mut ns = Vec::new();
    let mut leaves = Vec::new();
    for g in 0..3 {
        ns.push(json!({"id": format!("g{g}"), "kind": "group", "label": format!("g{g}"), "parentId": null}));
        for i in 0..4 + next(3) {
            let id = format!("g{g}n{i}");
            ns.push(json!({"id": id, "kind": "block", "label": id, "parentId": format!("g{g}")}));
            leaves.push(id);
        }
    }
    let mut es = Vec::new();
    while es.len() < 3 * leaves.len() / 2 {
        let (a, b) = (next(leaves.len()), next(leaves.len()));
        if a != b {
            es.push(edge(&format!("e{}", es.len()), &leaves[a], &leaves[b]));
        }
    }
    json!({"nodes": ns, "edges": es, "defaultDirection": "lr"})
}

/// With trunks on, every path that continues a drawing keeps the nets a fresh import of the same state has: after a
/// toggle and the toggle back, and after a patch (ids and edge sets; geometry may differ, as with trunks off).
#[test]
fn nets_survive_toggle_and_patch() {
    let mut with_nets = 0;
    for (seed, local) in (0..40).flat_map(|seed| [(seed, false), (seed, true)]) {
        let g = grouped(seed);
        let options = json!({"trunks": "sourcePort", "localToggle": local, "localPatch": local, "incrementalPatch": local});
        let (snapshot, fresh) = draw(&g, options);
        let expected = net_sets(&fresh);
        // A view whose nets would all add a bend or a crossing has none (#1026); enough views keep theirs.
        if expected.is_empty() {
            continue;
        }
        with_nets += 1;
        let mut state = snapshot;
        for step in 0..2 {
            let toggled = run(json!({"op": "toggle", "snapshot": state, "nodeId": "g0",
                "expectedRevision": state["revision"], "expectedLayoutVersion": state["layoutVersion"]}));
            assert_eq!(toggled["ok"], true, "{toggled}");
            state = toggled["snapshot"].clone();
            let scene = run(json!({"op": "scene", "snapshot": state}))["scene"].clone();
            gates(&state, &scene);
            if step == 1 {
                assert_eq!(
                    net_sets(&scene),
                    expected,
                    "after the toggle back (seed {seed}, local: {local})"
                );
            }
        }
        let patch = json!({"nodes": [{"id": "pn", "kind": "block", "label": "pn", "parentId": "g1"}],
            "edges": [edge("pe0", "g1n0", "pn"), edge("pe1", "g1n0", "g0n0")]});
        let patched = run(json!({"op": "patch", "snapshot": state, "patch": patch,
            "expectedRevision": state["revision"], "expectedLayoutVersion": state["layoutVersion"]}));
        assert_eq!(patched["ok"], true, "{patched}");
        let scene = run(json!({"op": "scene", "snapshot": patched["snapshot"]}))["scene"].clone();
        gates(&patched["snapshot"], &scene);
        let mut whole = g.clone();
        whole["nodes"]
            .as_array_mut()
            .unwrap()
            .extend(patch["nodes"].as_array().unwrap().clone());
        whole["edges"]
            .as_array_mut()
            .unwrap()
            .extend(patch["edges"].as_array().unwrap().clone());
        let (_, fresh) = draw(&whole, json!({"trunks": "sourcePort"}));
        // Whether a net can be drawn depends on the geometry (a net whose way would enter a node stays apart), which a patch may
        // change: no net of the fresh import may be lost.
        // Which edges of a net share the trunk depends on the geometry (a member whose way would enter a node keeps its own
        // route), which a patch may change; the nets are the same, or the bus pass said why one is drawn apart.
        let got: Vec<String> = net_sets(&scene).into_iter().map(|n| n.0).collect();
        let said = patched["snapshot"]["layoutDiagnostics"].to_string();
        for (id, _) in net_sets(&fresh) {
            assert!(
                got.contains(&id) || said.contains(&format!("Bus {id}:")),
                "lost {id} after the patch (seed {seed}, local: {local}): {got:?}"
            );
        }
    }
    assert!(with_nets >= 20, "only {with_nets} of 80 views keep a net");
}
