//! `localToggle` (provisional, ADR 0037): a toggle in a view that lifts its edges continues the earlier drawing. Off by
//! default, and then nothing changes; a toggle it cannot continue is laid out as before.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

/// Six packages of three files of four functions: calls in a file, between files, a cycle over the packages, a self-loop and
/// parallel edges.
fn graph() -> Value {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for p in 0..6 {
        nodes.push(json!({"id": format!("p{p}"), "kind": "package", "label": format!("p{p}")}));
        for f in 0..3 {
            let file = format!("p{p}f{f}");
            nodes.push(
                json!({"id": file, "kind": "file", "label": file, "parentId": format!("p{p}")}),
            );
            for s in 0..4 {
                nodes.push(json!({"id": format!("{file}s{s}"), "kind": "fn", "label": format!("s{s}"), "parentId": file}));
                if s > 0 {
                    edges.push(json!({"id": format!("{file}e{s}"), "kind": "calls",
                        "source": format!("{file}s{}", s - 1), "target": format!("{file}s{s}")}));
                }
            }
            if f > 0 {
                edges.push(json!({"id": format!("p{p}g{f}"), "kind": "calls",
                    "source": format!("p{p}f{}s3", f - 1), "target": format!("{file}s0")}));
            }
        }
        let next = (p + 1) % 6;
        edges.push(json!({"id": format!("x{p}"), "kind": "calls",
            "source": format!("p{p}f0s1"), "target": format!("p{next}f2s2")}));
        edges.push(json!({"id": format!("y{p}"), "kind": "calls",
            "source": format!("p{p}f0s1"), "target": format!("p{next}f2s2")}));
        edges.push(json!({"id": format!("z{p}"), "kind": "calls",
            "source": format!("p{p}f1s0"), "target": format!("p{}f1s1", (p + 2) % 6)}));
    }
    edges.push(json!({"id": "loop", "kind": "calls", "source": "p0f0s0", "target": "p0f0s0"}));
    json!({"nodes": nodes, "edges": edges})
}

fn import(options: Value) -> Value {
    // `liftEdgesFrom: 0`: these small graphs take the local path (below the lifting threshold a toggle is a full layout).
    let mut opts = json!({"levelOfDetail": {"depth": 0}, "liftEdgesFrom": 0});
    for (k, v) in options.as_object().unwrap() {
        opts[k] = v.clone();
    }
    let r = call(json!({"op": "import", "graph": graph(), "limit": 100, "options": opts}));
    assert_eq!(r["ok"], true, "{r}");
    r["snapshot"].clone()
}

fn toggled(s: &Value, id: &str) -> Value {
    let r = call(json!({"op": "toggle", "snapshot": s, "nodeId": id,
        "expectedRevision": s["revision"], "expectedLayoutVersion": s["layoutVersion"]}));
    assert_eq!(r["ok"], true, "{r}");
    r["snapshot"].clone()
}

fn diagnostic(s: &Value, start: &str) -> Option<String> {
    s["layoutDiagnostics"]
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .find(|d| d.starts_with(start))
        .map(String::from)
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap()
}

/// The drawing is valid: no geometry issue, every route orthogonal and joining the ports of its edge, and a route for each
/// resolved edge.
fn assert_valid(s: &Value) {
    assert_eq!(
        s["geometryIssues"].as_array().map_or(0, Vec::len),
        0,
        "{}",
        s["geometryIssues"]
    );
    let routes = s["routes"].as_array().unwrap();
    let edges = s["graph"]["edges"].as_array().unwrap();
    assert_eq!(
        routes.len(),
        edges.iter().filter(|e| !e["target"].is_null()).count()
    );
    for r in routes {
        let p = r["points"].as_array().unwrap();
        for w in p.windows(2) {
            let d = |k: &str| (num(&w[0][k]) - num(&w[1][k])).abs();
            assert!(d("x") < 1e-6 || d("y") < 1e-6, "slanted {r}");
        }
    }
    let ports = s["resolvedPorts"].as_array().unwrap();
    for e in edges.iter().filter(|e| !e["target"].is_null()) {
        let route = routes.iter().find(|r| r["id"] == e["id"]).expect("a route");
        let pts = route["points"].as_array().unwrap();
        for (end, at) in [("source", &pts[0]), ("target", &pts[pts.len() - 1])] {
            let port = ports
                .iter()
                .find(|p| p["edgeId"] == e["id"] && p["endpoint"] == end)
                .unwrap();
            assert!((num(&at["x"]) - num(&port["position"]["x"])).abs() < 1e-6);
            assert!((num(&at["y"]) - num(&port["position"]["y"])).abs() < 1e-6);
        }
    }
}

#[test]
fn off_by_default_and_omitted() {
    let s = import(json!({}));
    assert!(s["options"].get("localToggle").is_none());
    let on = import(json!({"localToggle": true}));
    assert_eq!(on["options"]["localToggle"], true);
    assert!(on["options"].get("localToggleStrict").is_none());
    let strict = import(json!({"localToggle": true, "localToggleStrict": true}));
    assert_eq!(strict["options"]["localToggleStrict"], true);
    // Strict, a toggle is local or declined, and valid either way.
    let t = toggled(&strict, "p0");
    assert!(
        diagnostic(&t, "Local toggle").is_some(),
        "{:?}",
        t["layoutDiagnostics"]
    );
    assert_valid(&t);
    // Off, a toggle is the layout it always was: no local diagnostic.
    let t = toggled(&s, "p0");
    assert!(diagnostic(&t, "Local toggle").is_none());
    assert_valid(&t);
}

#[test]
fn expand_and_collapse_continue_the_drawing() {
    let s = import(json!({"localToggle": true}));
    let a = toggled(&s, "p0");
    let note = diagnostic(&a, "Local toggle:").expect("continued locally");
    assert!(note.contains("carried along"), "{note}");
    assert_valid(&a);
    assert!(num(&a["boxes"]["p0"]["width"]) >= num(&s["boxes"]["p0"]["width"]));
    // Revision rules: the revision stays, the layout version goes up.
    assert_eq!(a["revision"], s["revision"]);
    assert_eq!(
        a["layoutVersion"].as_u64().unwrap(),
        s["layoutVersion"].as_u64().unwrap() + 1
    );
    // A deep container with its ancestors open; the self-loop keeps its route.
    let b = toggled(&a, "p0f0");
    assert!(diagnostic(&b, "Local toggle:").is_some());
    assert_valid(&b);
    assert!(b["routes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["id"] == "loop"));
    // Close it again: the other boxes close up to where they were before it opened.
    let c = toggled(&b, "p0f0");
    assert_valid(&c);
    for id in ["p1", "p2", "p3"] {
        assert_eq!(c["boxes"][id], a["boxes"][id], "{id} closes up");
    }
}

/// The steps of "Local toggle: ... N of M steps".
fn steps_of(note: &str) -> (u64, u64) {
    let tail = note.rsplit(", ").next().unwrap();
    let mut it = tail.split_whitespace();
    let used = it.next().unwrap().parse().unwrap();
    let total = it.nth(1).unwrap().parse().unwrap();
    (used, total)
}

/// The work budget (ADR 0037): a total of 0 or 1 steps declines with "work budget" and the toggle is laid out in full; the
/// default budget continues the drawing, and the steps taken are the same in every run.
#[test]
fn a_toggle_over_its_work_budget_declines_and_the_steps_are_deterministic() {
    let s = import(json!({"localToggle": true}));
    // "p1" takes a few thousand steps in its construction (a toggle that takes none cannot pass a total of 0).
    let first = toggled(&s, "p1");
    let second = toggled(&s, "p1");
    let note = diagnostic(&first, "Local toggle:").expect("continued within the default budget");
    assert_eq!(Some(note.clone()), diagnostic(&second, "Local toggle:"));
    let (used, total) = steps_of(&note);
    assert!(used > 1 && used <= total, "{note}");
    for limit in [0u64, 1, used - 1] {
        arqlet_layout::set_local_toggle_budget_total(Some(limit));
        let a = toggled(&s, "p1");
        arqlet_layout::set_local_toggle_budget_total(None);
        let note = diagnostic(&a, "Local toggle declined: ")
            .unwrap_or_else(|| panic!("declined: {}", a["layoutDiagnostics"]));
        assert!(
            note.starts_with("Local toggle declined: work budget"),
            "{note}"
        );
        assert!(diagnostic(&a, "Local toggle:").is_none());
        assert_valid(&a);
    }
    // The budget of exactly the steps taken is enough.
    arqlet_layout::set_local_toggle_budget_total(Some(used));
    let exact = toggled(&s, "p1");
    arqlet_layout::set_local_toggle_budget_total(None);
    assert!(diagnostic(&exact, "Local toggle:").is_some());
}

#[test]
fn deterministic_and_stale_requests_refused() {
    let s = import(json!({"localToggle": true}));
    let a = toggled(&s, "p1");
    let b = toggled(&s, "p1");
    assert_eq!(a, b);
    let stale = call(json!({"op": "toggle", "snapshot": a, "nodeId": "p1",
        "expectedRevision": 99, "expectedLayoutVersion": a["layoutVersion"]}));
    assert_eq!(stale["ok"], false);
}

#[test]
fn a_toggle_it_cannot_continue_is_laid_out_as_before() {
    // `fixedBlocks` needs the global pass: declined, and the result is the full layout of the toggled view.
    let pins = json!({"stableOrder": true, "fixedBlocks": true});
    let mut with = pins.clone();
    with["localToggle"] = json!(true);
    let s = import(with);
    let a = toggled(&s, "p0");
    assert!(
        diagnostic(&a, "Local toggle declined").is_some(),
        "{}",
        a["layoutDiagnostics"]
    );
    assert_valid(&a);
    let plain = import(pins);
    let b = toggled(&plain, "p0");
    assert_eq!(a["boxes"], b["boxes"]);
    assert_eq!(a["routes"], b["routes"]);
}

/// No two boxes of one area overlap.
fn assert_no_overlap(s: &Value) {
    let nodes = s["graph"]["nodes"].as_array().unwrap();
    let parent = |id: &str| {
        nodes
            .iter()
            .find(|n| n["id"] == id)
            .and_then(|n| n["parentId"].as_str().map(String::from))
    };
    let boxes = s["boxes"].as_object().unwrap();
    for (a, ra) in boxes {
        for (b, rb) in boxes {
            if a >= b || parent(a) != parent(b) {
                continue;
            }
            let apart = num(&ra["x"]) + num(&ra["width"]) <= num(&rb["x"]) + 1e-9
                || num(&rb["x"]) + num(&rb["width"]) <= num(&ra["x"]) + 1e-9
                || num(&ra["y"]) + num(&ra["height"]) <= num(&rb["y"]) + 1e-9
                || num(&rb["y"]) + num(&rb["height"]) <= num(&ra["y"]) + 1e-9;
            assert!(apart, "{a} and {b} overlap");
        }
    }
}

#[test]
fn collapse_closes_up_and_cycles_do_not_drift() {
    let start = import(json!({"localToggle": true}));
    let mut current = start.clone();
    for _ in 0..4 {
        for id in ["p0", "p0f0", "p0f0", "p0"] {
            current = toggled(&current, id);
            assert_valid(&current);
            assert_no_overlap(&current);
            assert!(diagnostic(&current, "Local toggle:").is_some());
        }
        // The same boxes as before the cycle: the neighbours closed up as far as they had been pushed.
        assert_eq!(current["boxes"], start["boxes"]);
    }
    // Opening two containers, then closing the first, overlaps nothing and is deterministic.
    let a = toggled(&toggled(&start, "p1"), "p2");
    let b = toggled(&a, "p1");
    assert_no_overlap(&b);
    assert_valid(&b);
    assert_eq!(b, toggled(&toggled(&toggled(&start, "p1"), "p2"), "p1"));
}

/// Absolute boxes (x, y, width, height) of the snapshot's nodes.
fn absolute(s: &Value) -> std::collections::BTreeMap<String, (f64, f64, f64, f64)> {
    let nodes = s["graph"]["nodes"].as_array().unwrap();
    let boxes = s["boxes"].as_object().unwrap();
    let parent = |id: &str| {
        nodes
            .iter()
            .find(|n| n["id"] == id)
            .and_then(|n| n["parentId"].as_str().map(String::from))
    };
    let mut out = std::collections::BTreeMap::new();
    for (id, b) in boxes {
        let (mut x, mut y) = (num(&b["x"]), num(&b["y"]));
        let mut at = parent(id);
        while let Some(p) = at {
            x += num(&boxes[&p]["x"]);
            y += num(&boxes[&p]["y"]);
            at = parent(&p);
        }
        out.insert(id.clone(), (x, y, num(&b["width"]), num(&b["height"])));
    }
    out
}

/// Every route end lies on the border of its box and leaves it on the side of its port; no route runs through the inside of a
/// box that is not an end of the edge or a container of one (the corners of the crossing are the router's business).
fn assert_geometry(s: &Value, what: &str) {
    assert_geometry_with(s, what, false);
}

/// With `along_border`, an end run may also lie along the border of its box (the gate of the layout allows it: a route that the
/// router drew around a box leaves its port that way).
fn assert_geometry_with(s: &Value, what: &str, along_border: bool) {
    let a = absolute(s);
    let nodes = s["graph"]["nodes"].as_array().unwrap();
    let parent = |id: &str| {
        nodes
            .iter()
            .find(|n| n["id"] == id)
            .and_then(|n| n["parentId"].as_str().map(String::from))
    };
    let ancestors = |id: &str| {
        let mut set = vec![id.to_string()];
        let mut at = parent(id);
        while let Some(p) = at {
            set.push(p.clone());
            at = parent(&p);
        }
        set
    };
    let edges = s["graph"]["edges"].as_array().unwrap();
    for e in edges.iter().filter(|e| !e["target"].is_null()) {
        let route = s["routes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == e["id"])
            .unwrap();
        let pts: Vec<(f64, f64)> = route["points"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (num(&p["x"]), num(&p["y"])))
            .collect();
        for (end, at, next) in [
            ("source", pts[0], pts[1]),
            ("target", pts[pts.len() - 1], pts[pts.len() - 2]),
        ] {
            let node = e[end].as_str().unwrap();
            let port = s["resolvedPorts"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["edgeId"] == e["id"] && p["endpoint"] == end)
                .unwrap();
            let (x, y, w, h) = a[node];
            let eps = 1e-3;
            let (in_x, in_y) = (
                at.0 >= x - eps && at.0 <= x + w + eps,
                at.1 >= y - eps && at.1 <= y + h + eps,
            );
            let (dx, dy) = (next.0 - at.0, next.1 - at.1);
            let ok = match port["side"].as_str().unwrap() {
                "left" => {
                    (at.0 - x).abs() < eps && in_y && (dx < -eps || along_border && dx.abs() < eps)
                }
                "right" => {
                    (at.0 - x - w).abs() < eps
                        && in_y
                        && (dx > eps || along_border && dx.abs() < eps)
                }
                "top" => {
                    (at.1 - y).abs() < eps && in_x && (dy < -eps || along_border && dy.abs() < eps)
                }
                _ => {
                    (at.1 - y - h).abs() < eps
                        && in_x
                        && (dy > eps || along_border && dy.abs() < eps)
                }
            };
            assert!(
                ok,
                "{what}: {end} of {} is off the border of {node}: {at:?} box {:?}",
                e["id"], a[node]
            );
        }
        let own: Vec<String> = ancestors(e["source"].as_str().unwrap())
            .into_iter()
            .chain(ancestors(e["target"].as_str().unwrap()))
            .collect();
        for w in pts.windows(2) {
            let (x0, x1) = (w[0].0.min(w[1].0), w[0].0.max(w[1].0));
            let (y0, y1) = (w[0].1.min(w[1].1), w[0].1.max(w[1].1));
            for (id, (x, y, bw, bh)) in &a {
                if own.contains(id) {
                    continue;
                }
                let inside =
                    x1 > x + 1e-3 && x0 < x + bw - 1e-3 && y1 > y + 1e-3 && y0 < y + bh - 1e-3;
                assert!(!inside, "{what}: route of {} runs through {id}", e["id"]);
            }
        }
    }
}

#[test]
fn ports_stay_on_the_border_seed_128() {
    // Found by fuzzing PR 421: a lane of a container's border node, pushed beyond the container, put a port far outside its box.
    let graph: Value = serde_json::from_str(include_str!("local_toggle_seed128.json")).unwrap();
    let r = call(json!({"op": "import", "graph": graph, "limit": 100,
        "options": {"levelOfDetail": {"depth": 0}, "liftEdgesFrom": 0, "localToggle": true}}));
    assert_eq!(r["ok"], true, "{r}");
    let mut s = r["snapshot"].clone();
    for id in ["p0", "p0f2", "p1", "p0f2", "p0f3", "p0f1"] {
        s = toggled(&s, id);
        // Continued locally, not declined into a full layout (which would hide a wrong port).
        // (A decline for two new routes that stay on one line, ADR 0037, is a full layout too, and checked the same.)
        assert!(
            diagnostic(&s, "Local toggle:").is_some()
                || diagnostic(&s, "Local toggle declined")
                    .is_some_and(|d| d.contains("share a line")),
            "{id}: {:?}",
            diagnostic(&s, "Local toggle declined")
        );
        assert_geometry(&s, id);
        assert_no_overlap(&s);
    }
}

/// A small deterministic generator (an LCG) of graphs of three levels, and a fixed walk of toggles over each.
fn fuzz_graph(seed: u64) -> (Value, Vec<String>, u64) {
    let mut state = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    let mut next = move |bound: u64| {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 33) % bound.max(1)
    };
    let (mut nodes, mut edges, mut leaves, mut containers) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for p in 0..3 + next(3) {
        let pid = format!("p{p}");
        nodes.push(json!({"id": pid, "kind": "package", "label": pid}));
        containers.push(pid.clone());
        for f in 0..1 + next(4) {
            let fid = format!("{pid}f{f}");
            nodes.push(json!({"id": fid, "kind": "file", "label": fid, "parentId": pid}));
            containers.push(fid.clone());
            for s in 0..1 + next(5) {
                let sid = format!("{fid}s{s}");
                nodes.push(json!({"id": sid, "kind": "fn", "label": sid, "parentId": fid}));
                leaves.push(sid);
            }
        }
    }
    for i in 0..leaves.len() as u64 + next(leaves.len() as u64) {
        let (a, b) = (
            next(leaves.len() as u64) as usize,
            next(leaves.len() as u64) as usize,
        );
        edges.push(json!({"id": format!("e{i}"), "kind": "calls", "source": leaves[a], "target": leaves[b]}));
    }
    let walk = next(1 << 40);
    (json!({"nodes": nodes, "edges": edges}), containers, walk)
}

#[test]
fn deterministic_fuzz_keeps_ports_on_borders_and_overlaps_out() {
    let mut local = 0;
    let mut total = 0;
    for seed in 0..150u64 {
        let (graph, containers, walk) = fuzz_graph(seed);
        let r = call(json!({"op": "import", "graph": graph, "limit": 100,
            "options": {"levelOfDetail": {"depth": 0}, "liftEdgesFrom": 0, "localToggle": true}}));
        assert_eq!(r["ok"], true, "{r}");
        let mut s = r["snapshot"].clone();
        let mut w = walk;
        for step in 0..16 {
            w = w
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let id = &containers[((w >> 33) % containers.len() as u64) as usize];
            let visible = s["graph"]["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n["id"] == id.as_str());
            if !visible {
                continue;
            }
            s = toggled(&s, id);
            total += 1;
            if diagnostic(&s, "Local toggle:").is_some() {
                local += 1;
            }
            let what = format!("seed {seed} step {step} {id}");
            assert_geometry(&s, &what);
            assert_no_overlap(&s);
        }
    }
    assert!(total >= 60, "{total} toggles");
    // Measured: 1250 of 1250 local before the check against new shared lines (ADR 0037), 1214 of 1250 (97.1 %) with it: the
    // rest declines because two new routes whose port slots moved stay on one line ("could not separate").
    assert!(local * 100 >= total * 95, "{local} of {total} local");
}

/// The route pairs of a snapshot that share a line segment (the shared metric of the published drawing).
fn shared_line_pairs(s: &Value) -> usize {
    let snapshot: arqlet_model::Snapshot = serde_json::from_value(s.clone()).expect("a snapshot");
    arqlet_layout::published_metrics(&snapshot)
        .expect("metrics")
        .shared_line_pairs
}

#[test]
fn a_local_toggle_adds_no_shared_line_the_full_layout_lacks() {
    // ADR 0037, gate G4: carried and new routes were not given tracks together, so a new route could run over a carried one
    // (2 to 3 route pairs on a line of 340 to 950 units in 232 of 664 local toggles of the small views, 261 of 498 of the
    // medium ones). The same toggles are laid out in full beside the local ones; where a toggle was local it has no more
    // route pairs on one line than the full layout of the same view state.
    let (mut local, mut total) = (0, 0);
    for seed in 0..150u64 {
        let (graph, containers, walk) = fuzz_graph(seed);
        let start = |extra: Value| {
            let mut options = json!({"levelOfDetail": {"depth": 0}, "liftEdgesFrom": 0});
            for (k, v) in extra.as_object().unwrap() {
                options[k] = v.clone();
            }
            let r = call(json!({"op": "import", "graph": graph, "limit": 100, "options": options}));
            assert_eq!(r["ok"], true, "{r}");
            r["snapshot"].clone()
        };
        let mut on = start(json!({"localToggle": true}));
        let mut off = start(json!({"liftEdges": true}));
        let mut w = walk;
        for step in 0..16 {
            w = w
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let id = &containers[((w >> 33) % containers.len() as u64) as usize];
            let visible = on["graph"]["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n["id"] == id.as_str());
            if !visible {
                continue;
            }
            on = toggled(&on, id);
            off = toggled(&off, id);
            total += 1;
            if diagnostic(&on, "Local toggle:").is_some() {
                local += 1;
                let (a, b) = (shared_line_pairs(&on), shared_line_pairs(&off));
                assert!(
                    a <= b,
                    "seed {seed} step {step} {id}: {a} shared pairs against {b}"
                );
            }
        }
    }
    assert!(
        total >= 60 && local * 10 >= total * 9,
        "{local} of {total} local"
    );
}

#[test]
fn below_the_lifting_threshold_a_toggle_is_a_full_layout() {
    // ADR 0037: a view with fewer edges between non-siblings than `liftEdgesFrom` does not take the local path (a full layout
    // there costs a few milliseconds and keeps the bends).
    let options = json!({"levelOfDetail": {"depth": 0}, "localToggle": true});
    let r = call(json!({"op": "import", "graph": graph(), "limit": 100, "options": options}));
    assert_eq!(r["ok"], true, "{r}");
    let t = toggled(&r["snapshot"], "p0");
    assert!(diagnostic(&t, "Local toggle").is_none());
    assert_valid(&t);
    let plain = call(json!({"op": "import", "graph": graph(), "limit": 100,
        "options": {"levelOfDetail": {"depth": 0}, "liftEdges": true}}));
    assert_eq!(plain["ok"], true, "{plain}");
    let full = toggled(&plain["snapshot"], "p0");
    assert_eq!(t["boxes"], full["boxes"]);
    assert_eq!(t["routes"], full["routes"]);
}

/// `localToggleWiden` (provisional, ADR 0037): the walks of the fuzz graphs with tight spacings, where a new route can find no
/// way around the boxes of its area. Such a toggle is built again and, when that does not help, the channels are widened and
/// the toggle is tried again ("Local toggle widened"). Returns those toggles with the shared line pairs of the full layout of
/// the same view state, and the number of local toggles.
fn widen_walk(threads: u64) -> (Vec<(u64, usize, String, Value, usize, usize)>, usize) {
    let tight = json!({"levelOfDetail": {"depth": 0}, "liftEdgesFrom": 0, "nodeSpacing": 8, "layerSpacing": 8});
    let (mut widened, mut local) = (Vec::new(), 0);
    for seed in 0..150u64 {
        let (graph, containers, walk) = fuzz_graph(seed);
        let start = |extra: Value| {
            let mut options = tight.clone();
            for (k, v) in extra.as_object().unwrap() {
                options[k] = v.clone();
            }
            let r = call(
                json!({"op": "import", "graph": graph, "limit": 100, "threads": threads,
                "options": options}),
            );
            assert_eq!(r["ok"], true, "{r}");
            r["snapshot"].clone()
        };
        let step_toggle = |s: &Value, id: &str| {
            let r = call(
                json!({"op": "toggle", "snapshot": s, "nodeId": id, "threads": threads,
                "expectedRevision": s["revision"], "expectedLayoutVersion": s["layoutVersion"]}),
            );
            assert_eq!(r["ok"], true, "{r}");
            r["snapshot"].clone()
        };
        let mut on = start(json!({"localToggle": true, "localToggleWiden": true}));
        let mut off = start(json!({"liftEdges": true}));
        let mut w = walk;
        for step in 0..16 {
            w = w
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let id = &containers[((w >> 33) % containers.len() as u64) as usize];
            if !on["graph"]["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n["id"] == id.as_str())
            {
                continue;
            }
            on = step_toggle(&on, id);
            off = step_toggle(&off, id);
            if diagnostic(&on, "Local toggle:").is_some() {
                local += 1;
            }
            if diagnostic(&on, "Local toggle widened").is_some() {
                widened.push((
                    seed,
                    step,
                    id.clone(),
                    on.clone(),
                    shared_line_pairs(&off),
                    off["geometryIssues"].as_array().map_or(0, Vec::len),
                ));
            }
        }
    }
    (widened, local)
}

#[test]
fn a_widened_local_toggle_passes_the_gates_and_is_the_same_for_any_thread_count() {
    let (one, local) = widen_walk(1);
    let (four, _) = widen_walk(4);
    assert!(local > 0);
    assert!(
        !one.is_empty(),
        "no toggle of the walks reached the widening"
    );
    assert_eq!(one.len(), four.len());
    let mut clean = 0;
    for ((seed, step, id, s, full_shared, full_issues), (_, _, _, s4, _, _)) in
        one.iter().zip(&four)
    {
        let what = format!("seed {seed} step {step} {id}");
        assert_eq!(s, s4, "{what}: threads 1 against 4");
        // The gates of a local toggle: no more geometry issues than the full layout of the same view state (these tight views
        // have some of their own: a toggle that adds one declines), every edge complete, no more route pairs on a line than
        // that full layout.
        let issues = s["geometryIssues"].as_array().map_or(0, Vec::len);
        assert!(
            issues <= *full_issues,
            "{what}: {issues} issues against {full_issues}"
        );
        let shared = shared_line_pairs(s);
        assert!(
            shared <= *full_shared,
            "{what}: {shared} shared pairs against {full_shared}"
        );
        let resolved = s["graph"]["edges"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| !e["target"].is_null())
            .count();
        assert_eq!(s["routes"].as_array().unwrap().len(), resolved, "{what}");
        // Where the drawing has no issue at all: valid geometry, ends at the ports of their edges in logical direction, no
        // line through a box, no overlap.
        if issues == 0 {
            clean += 1;
            assert_valid(s);
            assert_geometry_with(s, &what, true);
            assert_no_overlap(s);
        }
    }
    assert!(clean > 0, "no widened toggle without a geometry issue");
}

#[test]
fn local_toggle_widen_is_omitted_when_off() {
    let s = import(json!({"localToggle": true}));
    assert!(s["options"].get("localToggleWiden").is_none());
    let on = import(json!({"localToggle": true, "localToggleWiden": true}));
    assert_eq!(on["options"]["localToggleWiden"], true);
    let off = import(json!({"localToggle": true, "localToggleWiden": false}));
    assert!(off["options"].get("localToggleWiden").is_none());
}

// `localToggleAuto` (provisional, ADR 0037, #440): the rule of `arqlet_model::detail::local_toggle_rule` decides per toggle.

/// 60 packages of two files of three functions, with calls across the packages: collapsed to the packages it draws about 1 770 lifted
/// routes (a route a pair) between 60 boxes (estimated full layout about 0.8 s: inside the window of the rule).
fn wide_graph() -> Value {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for p in 0..60 {
        nodes.push(json!({"id": format!("p{p}"), "kind": "package", "label": format!("p{p}")}));
        for f in 0..2 {
            let file = format!("p{p}f{f}");
            nodes.push(
                json!({"id": file, "kind": "file", "label": file, "parentId": format!("p{p}")}),
            );
            for s in 0..3 {
                nodes.push(json!({"id": format!("{file}s{s}"), "kind": "fn", "label": format!("s{s}"), "parentId": file}));
            }
        }
    }
    for p in 0..60usize {
        for k in 1..60usize {
            let q = (p + k) % 60;
            edges.push(json!({"id": format!("c{p}_{k}"), "kind": "calls",
                "source": format!("p{p}f{}s{}", k % 2, k % 3), "target": format!("p{q}f{}s{}", (k + 1) % 2, (k + 2) % 3)}));
        }
    }
    json!({"nodes": nodes, "edges": edges})
}

/// `uncrossTracks` is off here: these tests compare the local path with the full layout under the same options and do not
/// look at track order, while the pass costs about 8 times the rest of the module on these dense views (#1125). The default
/// output with the pass is checked by `uncross_tracks.rs` and the fingerprints.
fn start(graph: &Value, threads: u64, options: Value) -> Value {
    let mut opts = json!({"levelOfDetail": {"depth": 0}, "uncrossTracks": false});
    for (k, v) in options.as_object().unwrap() {
        opts[k] = v.clone();
    }
    let r = call(
        json!({"op": "import", "graph": graph, "limit": 100, "threads": threads, "options": opts}),
    );
    assert_eq!(r["ok"], true, "{r}");
    r["snapshot"].clone()
}

/// The snapshot without the options it was asked with, to compare layouts made under different options.
fn without_options(s: &Value) -> Value {
    let mut s = s.clone();
    s.as_object_mut().unwrap().remove("options");
    s
}

fn toggled_with(s: &Value, id: &str, threads: u64) -> Value {
    let r = call(
        json!({"op": "toggle", "snapshot": s, "nodeId": id, "threads": threads,
        "expectedRevision": s["revision"], "expectedLayoutVersion": s["layoutVersion"]}),
    );
    assert_eq!(r["ok"], true, "{r}");
    r["snapshot"].clone()
}

#[test]
fn local_toggle_auto_is_omitted_when_on_and_kept_when_off() {
    let s = import(json!({"localToggle": true}));
    // On by default (ADR 0037, accepted): the default is omitted, an explicit `false` (the opt-out) is kept.
    assert!(s["options"].get("localToggleAuto").is_none());
    let off = import(json!({"localToggleAuto": false}));
    assert_eq!(off["options"]["localToggleAuto"], false);
    let on = import(json!({"localToggleAuto": true}));
    assert!(on["options"].get("localToggleAuto").is_none());
}

#[test]
fn auto_tries_the_local_path_inside_the_window_and_gives_the_output_of_local_toggle() {
    let graph = wide_graph();
    let auto = start(&graph, 1, json!({"localToggleAuto": true}));
    let fixed = start(
        &graph,
        1,
        json!({"localToggle": true, "localToggleWiden": true}),
    );
    // The import is the one of today (the option acts on `toggle` only).
    let plain = start(&graph, 1, json!({"localToggleAuto": false}));
    assert!(rule_of(&plain), "the view must lie inside the window");
    assert!(
        (1000..2000).contains(&plain["routes"].as_array().unwrap().len()),
        "the estimate must lie in the window"
    );
    assert_eq!(without_options(&auto), without_options(&plain));
    let (mut a, mut f) = (auto, fixed);
    let mut tried = 0;
    for id in ["p0", "p5", "p0"] {
        a = toggled_with(&a, id, 1);
        f = toggled_with(&f, id, 1);
        assert_eq!(without_options(&a), without_options(&f), "toggle {id}");
        tried += usize::from(diagnostic(&a, "Local toggle").is_some());
        // The snapshot keeps the options it was asked with, not those the rule tried it with.
        assert!(a["options"].get("localToggleAuto").is_none());
        assert!(a["options"].get("localToggle").is_none());
        assert!(a["options"].get("localToggleWiden").is_none());
    }
    assert!(tried > 0, "{:?}", a["layoutDiagnostics"]);
}

#[test]
fn auto_outside_the_window_is_the_default_layout() {
    // Small view: the estimated full layout is a few milliseconds.
    let (mut a, mut p) = (import(json!({})), import(json!({"localToggleAuto": false})));
    for id in ["p0", "p1", "p0"] {
        a = toggled(&a, id);
        p = toggled(&p, id);
        assert_eq!(without_options(&a), without_options(&p), "toggle {id}");
        assert!(diagnostic(&a, "Local toggle").is_none());
    }
    // Dense view: everything open puts the estimate above the window.
    let graph = wide_graph();
    let a = start(&graph, 1, json!({"levelOfDetail": {"depth": 99}}));
    let p = start(
        &graph,
        1,
        json!({"localToggleAuto": false, "levelOfDetail": {"depth": 99}}),
    );
    let a = toggled_with(&a, "p3", 1);
    let p = toggled_with(&p, "p3", 1);
    assert!(!rule_of(&a), "the opened view must lie above the window");
    assert_eq!(without_options(&a), without_options(&p));
    assert!(diagnostic(&a, "Local toggle").is_none());
}

#[test]
fn auto_is_the_same_for_one_and_four_threads() {
    let graph = wide_graph();
    let walk = |threads: u64| {
        let mut s = start(&graph, threads, json!({"localToggleAuto": true}));
        let mut seen = Vec::new();
        for id in ["p2", "p9", "p2"] {
            s = toggled_with(&s, id, threads);
            seen.push(without_options(&s));
        }
        seen
    };
    assert_eq!(walk(1), walk(4));
}

// Review of #470: more paths of `localToggleAuto`.

/// The rule's own verdict for the view a snapshot shows (the drawn routes and the boxes without containers).
fn rule_of(s: &Value) -> bool {
    let nodes = s["graph"]["nodes"].as_array().unwrap();
    let parents: std::collections::BTreeSet<&str> = nodes
        .iter()
        .filter_map(|n| n["parentId"].as_str())
        .collect();
    let boxes = nodes
        .iter()
        .filter(|n| !parents.contains(n["id"].as_str().unwrap()))
        .count() as u64;
    let routes = s["graph"]["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| !e["target"].is_null())
        .count() as u64;
    arqlet_model::detail::local_toggle_rule(boxes, routes).attempt
}

#[test]
fn the_wide_view_is_inside_the_window() {
    let s = start(&wide_graph(), 1, json!({"localToggleAuto": true}));
    assert!(rule_of(&s), "{}", s["routes"].as_array().unwrap().len());
}

#[test]
fn an_attempt_that_declines_falls_back_to_the_default_layout_and_keeps_the_options() {
    let graph = wide_graph();
    let asked = start(&graph, 1, json!({"localToggleAuto": true}));
    let plain = start(&graph, 1, json!({"localToggleAuto": false}));
    let mut declined = None;
    for id in ["p0", "p5", "p17", "p30"] {
        arqlet_layout::set_local_toggle_budget_total(Some(0));
        let a = toggled_with(&asked, id, 1);
        arqlet_layout::set_local_toggle_budget_total(None);
        if diagnostic(&a, "Local toggle declined: ").is_some() {
            declined = Some((id, a));
            break;
        }
    }
    let (id, a) = declined.expect("a toggle over a budget of 0 declines");
    let p = toggled_with(&plain, id, 1);
    // The fallback is the full layout of today (its diagnostics carry the decline note).
    for key in ["boxes", "routes", "graph", "collapsedIds"] {
        assert_eq!(a[key], p[key], "{key}");
    }
    assert_valid(&a);
    // The options are those asked, not those the rule tried it with.
    assert_eq!(a["options"], asked["options"]);
}

#[test]
fn local_toggle_with_auto_always_tries() {
    let graph = wide_graph();
    let both = start(
        &graph,
        1,
        json!({"localToggle": true, "localToggleAuto": true}),
    );
    let fixed = start(&graph, 1, json!({"localToggle": true}));
    let (a, f) = (toggled_with(&both, "p0", 1), toggled_with(&fixed, "p0", 1));
    assert_eq!(without_options(&a), without_options(&f));
    assert!(diagnostic(&a, "Local toggle").is_some());
    assert_eq!(a["options"], both["options"]);
}

/// (`bundling: complete` is skipped by the same condition; its full layout of this view takes tens of minutes in a debug build, so it has no test.)
/// Inside the window, with `extra` the local path does not apply (or is declined anyway): the toggle is the default's.
fn auto_skips_with(extra: Value) {
    let graph = wide_graph();
    let mut off = extra.clone();
    off["localToggleAuto"] = json!(false);
    let a = start(&graph, 1, extra.clone());
    let p = start(&graph, 1, off);
    let (a, p) = (toggled_with(&a, "p0", 1), toggled_with(&p, "p0", 1));
    assert_eq!(without_options(&a), without_options(&p), "{extra}");
    assert!(diagnostic(&a, "Local toggle").is_none(), "{extra}");
}

#[test]
fn auto_skips_when_edges_are_not_lifted() {
    auto_skips_with(json!({"liftEdges": false}));
}

#[test]
fn auto_skips_below_lift_edges_from() {
    auto_skips_with(json!({"liftEdgesFrom": 100000}));
}

#[test]
fn auto_skips_with_hub_refs() {
    auto_skips_with(json!({"hubRefs": 3}));
}

#[test]
fn auto_skips_with_pins() {
    auto_skips_with(json!({"pins": {"p0": {"x": 10.0, "y": 10.0}}}));
}

#[test]
fn auto_with_separate_containers_is_the_default_layout() {
    let graph = wide_graph();
    let extra = json!({"separateContainers": true, "crossingEdges": "individual"});
    let mut off = extra.clone();
    off["localToggleAuto"] = json!(false);
    let (a, p) = (start(&graph, 1, extra), start(&graph, 1, off));
    let (a, p) = (toggled_with(&a, "p0", 1), toggled_with(&p, "p0", 1));
    assert_eq!(without_options(&a), without_options(&p));
    assert!(diagnostic(&a, "Local toggle").is_none());
}

#[test]
fn reveal_under_auto_is_the_output_of_the_fixed_options_and_a_snapshot_round_trip_keeps_it() {
    let graph = wide_graph();
    let auto = start(&graph, 1, json!({"localToggleAuto": true}));
    let fixed = start(
        &graph,
        1,
        json!({"localToggle": true, "localToggleWiden": true}),
    );
    let reveal = |s: &Value| {
        let r = call(
            json!({"op": "reveal", "snapshot": s, "nodeIds": ["p3f0s1"], "partial": false,
            "expectedRevision": s["revision"], "expectedLayoutVersion": s["layoutVersion"]}),
        );
        assert_eq!(r["ok"], true, "{r}");
        r["snapshot"].clone()
    };
    let (a, f) = (reveal(&auto), reveal(&fixed));
    assert_eq!(without_options(&a), without_options(&f));
    assert_eq!(a["options"], auto["options"]);
    // The snapshot as JSON text and back (what a host stores), then a toggle: the same answer as without the trip.
    let again: Value = serde_json::from_str(&a.to_string()).unwrap();
    let (x, y) = (toggled_with(&a, "p9", 1), toggled_with(&again, "p9", 1));
    assert_eq!(x, y);
    assert_eq!(x["options"], auto["options"]);
}

/// `n` packages of two files with one call between every pair of packages (collapsed `n(n-1)/2` routes), and package `p0` with 40
/// files that call each other pairwise (opening it adds 780 routes).
fn pairs_graph(n: usize) -> Value {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for p in 0..n {
        nodes.push(json!({"id": format!("p{p}"), "kind": "package", "label": format!("p{p}")}));
        let files = if p == 0 { 40 } else { 2 };
        for f in 0..files {
            let file = format!("p{p}f{f}");
            nodes.push(
                json!({"id": file, "kind": "file", "label": file, "parentId": format!("p{p}")}),
            );
            nodes.push(
                json!({"id": format!("{file}s0"), "kind": "fn", "label": "s0", "parentId": file}),
            );
        }
    }
    for p in 0..n {
        for q in p + 1..n {
            edges.push(json!({"id": format!("c{p}_{q}"), "kind": "calls",
                "source": format!("p{p}f0s0"), "target": format!("p{q}f0s0")}));
        }
    }
    for a in 0..40 {
        for b in a + 1..40 {
            edges.push(json!({"id": format!("in{a}_{b}"), "kind": "calls",
                "source": format!("p0f{a}s0"), "target": format!("p0f{b}s0")}));
        }
    }
    json!({"nodes": nodes, "edges": edges})
}

#[test]
fn a_chain_crossing_the_edge_of_the_window_follows_the_rule_per_toggle() {
    // 70 packages: collapsed 2 415 routes (estimated 1.4 s, inside); opening p0 adds 780 routes (above 2.2 s).
    let graph = pairs_graph(70);
    let auto = start(&graph, 1, json!({}));
    let plain = start(&graph, 1, json!({"localToggleAuto": false}));
    assert!(rule_of(&auto));
    // Expand: the new view is above the window, the toggle is the default's.
    let (a, p) = (toggled_with(&auto, "p0", 1), toggled_with(&plain, "p0", 1));
    assert!(
        !rule_of(&a),
        "the opened view must lie above the window: {} routes, {} nodes",
        a["routes"].as_array().unwrap().len(),
        a["graph"]["nodes"].as_array().unwrap().len()
    );
    assert_eq!(without_options(&a), without_options(&p));
    assert!(diagnostic(&a, "Local toggle").is_none());
    // Collapse: back inside the window, the toggle tries the local path.
    let (a2, p2) = (toggled_with(&a, "p0", 1), toggled_with(&p, "p0", 1));
    assert!(rule_of(&a2));
    assert!(diagnostic(&a2, "Local toggle").is_some());
    assert_valid(&a2);
    assert_eq!(
        a2["routes"].as_array().unwrap().len(),
        p2["routes"].as_array().unwrap().len()
    );
}
