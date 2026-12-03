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
    let mut opts = json!({"levelOfDetail": {"depth": 0}});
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
