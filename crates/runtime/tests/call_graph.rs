//! Call graphs (#1003, provisional): `options.markBackEdges` marks the routes that run against the flow (the back edges of a
//! cycle, a recursion, a self-call) with `back: true`, and only reads the finished drawing. Acceptance through `dispatch`.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

/// A synthetic static call graph: a parser with mutual recursion (`expr -> term -> factor -> expr`), a self-call, calls that
/// repeat (parallel edges, with call counts as weights) and a call that reaches back to the entry (`report -> main`).
fn static_calls(direction: &str) -> Value {
    let names = [
        "main", "parse", "lex", "expr", "term", "factor", "eval", "lookup", "report", "fmt",
    ];
    let nodes: Vec<Value> = names
        .iter()
        .map(|n| json!({"id": n, "kind": "function", "label": n}))
        .collect();
    let calls: [(&str, &str, u32); 16] = [
        ("main", "parse", 1),
        ("main", "eval", 1),
        ("main", "report", 1),
        ("parse", "lex", 40),
        ("parse", "expr", 12),
        ("parse", "parse", 3),
        ("expr", "term", 30),
        ("term", "factor", 55),
        ("factor", "expr", 9),
        ("eval", "lookup", 70),
        ("eval", "lookup", 5),
        ("eval", "eval", 8),
        ("eval", "fmt", 2),
        ("report", "fmt", 14),
        ("lex", "fmt", 1),
        ("report", "main", 1),
    ];
    let edges: Vec<Value> = calls
        .iter()
        .enumerate()
        .map(|(i, (s, t, w))| json!({"id": format!("c{i}"), "kind": "calls", "source": s, "target": t, "weight": w}))
        .collect();
    json!({"nodes": nodes, "edges": edges, "defaultDirection": direction})
}

fn scene_of(graph: &Value, mark: bool) -> (Value, Value) {
    let mut options = json!({});
    if mark {
        options["markBackEdges"] = json!(true);
    }
    let imported = call(json!({"op": "import", "graph": graph, "limit": 100, "options": options}));
    assert_eq!(imported["ok"], true, "{imported}");
    let snapshot = imported["snapshot"].clone();
    let scene = call(json!({"op": "scene", "snapshot": snapshot}));
    assert_eq!(scene["ok"], true, "{scene}");
    (snapshot, scene["scene"].clone())
}

fn centre(scene: &Value, id: &str) -> (f64, f64) {
    let n = scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id)
        .unwrap();
    let b = &n["bounds"];
    (
        b["x"].as_f64().unwrap() + b["width"].as_f64().unwrap() / 2.,
        b["y"].as_f64().unwrap() + b["height"].as_f64().unwrap() / 2.,
    )
}

/// The independent oracle: a graph without the marked edges has no cycle (the marked ones are a feedback set).
fn acyclic_without(edges: &[(String, String)]) -> bool {
    let mut out: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut indegree: BTreeMap<&str, usize> = BTreeMap::new();
    for (s, t) in edges {
        out.entry(s).or_default().push(t);
        *indegree.entry(t).or_default() += 1;
        indegree.entry(s).or_default();
    }
    let mut ready: Vec<&str> = indegree
        .iter()
        .filter(|(_, d)| **d == 0)
        .map(|(n, _)| *n)
        .collect();
    let mut seen = 0;
    while let Some(n) = ready.pop() {
        seen += 1;
        for t in out.get(n).into_iter().flatten() {
            let d = indegree.get_mut(t).unwrap();
            *d -= 1;
            if *d == 0 {
                ready.push(t);
            }
        }
    }
    seen == indegree.len()
}

fn check(direction: &str) {
    let graph = static_calls(direction);
    let (snapshot, scene) = scene_of(&graph, true);
    let s: arqlet_model::Snapshot = serde_json::from_value(snapshot.clone()).unwrap();
    let m = arqlet_layout::published_metrics(&s).unwrap();
    assert_eq!(m.line_node_hits, 0);
    eprintln!(
        "MEASURE {direction}: crossings {} bends {} area {:?}",
        m.crossings, m.bends, scene["bounds"]
    );
    let routes = scene["routes"].as_array().unwrap();
    // Complete and in logical direction: every edge is a route from its source to its target (bundled members are listed).
    let mut drawn: BTreeSet<String> = BTreeSet::new();
    for r in routes {
        drawn.insert(r["id"].as_str().unwrap().into());
        for m in r["members"].as_array().into_iter().flatten() {
            drawn.insert(m.as_str().unwrap().into());
        }
    }
    for e in graph["edges"].as_array().unwrap() {
        assert!(drawn.contains(e["id"].as_str().unwrap()), "{e}");
    }
    let mut kept: Vec<(String, String)> = Vec::new();
    let mut marked: BTreeSet<(String, String)> = BTreeSet::new();
    for r in routes {
        let (s, t) = (r["source"].as_str().unwrap(), r["target"].as_str().unwrap());
        let edge = graph["edges"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["id"] == r["id"])
            .unwrap();
        assert_eq!(
            (
                edge["source"].as_str().unwrap(),
                edge["target"].as_str().unwrap()
            ),
            (s, t)
        );
        let (cs, ct) = (centre(&scene, s), centre(&scene, t));
        let ahead = if direction == "lr" {
            ct.0 > cs.0
        } else {
            ct.1 > cs.1
        };
        if r["back"] == true {
            marked.insert((s.into(), t.into()));
            assert!(s == t || !ahead, "{r}");
        } else {
            assert!(ahead, "an unmarked call {s} -> {t} points against the flow");
            kept.push((s.into(), t.into()));
        }
    }
    // Self-calls are marked, and so is whatever closes a cycle: the rest has none.
    assert!(marked.contains(&("parse".into(), "parse".into())));
    assert!(marked.contains(&("eval".into(), "eval".into())));
    assert!(acyclic_without(&kept), "{kept:?}");
    // Each cycle has an edge marked: mutual recursion and the call back to the entry.
    assert!(
        marked.iter().any(|(s, t)| s != t
            && ["expr", "term", "factor"].contains(&s.as_str())
            && ["expr", "term", "factor"].contains(&t.as_str())),
        "{marked:?}"
    );
    assert!(
        marked.contains(&("report".into(), "main".into())),
        "{marked:?}"
    );
    // Parallel calls both drawn (as one bundle or two routes).
    assert!(drawn.contains("c9") && drawn.contains("c10"));
}

#[test]
fn a_static_call_graph_points_with_the_flow_and_marks_what_closes_a_cycle() {
    check("lr");
    check("tb");
}

#[test]
fn marking_only_reads_the_drawing() {
    let graph = static_calls("lr");
    let (plain, plain_scene) = scene_of(&graph, false);
    let (marked, marked_scene) = scene_of(&graph, true);
    // Without the option no route carries the mark, and the option is omitted from the options.
    assert!(plain_scene["routes"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r.get("back").is_none()));
    assert!(plain["options"].get("markBackEdges").is_none());
    assert_eq!(marked["options"]["markBackEdges"], true);
    // Boxes and routes are the same drawing.
    assert_eq!(plain["boxes"], marked["boxes"]);
    assert_eq!(plain["routes"], marked["routes"]);
    let strip = |scene: &Value| -> Value {
        let mut s = scene.clone();
        for r in s["routes"].as_array_mut().unwrap() {
            r.as_object_mut().unwrap().remove("back");
        }
        s
    };
    assert_eq!(strip(&plain_scene), strip(&marked_scene));
}

#[test]
fn an_acyclic_graph_has_no_back_edge_but_a_self_call() {
    let graph = json!({"nodes": [{"id": "a", "kind": "function", "label": "a"}, {"id": "b", "kind": "function", "label": "b"}, {"id": "c", "kind": "function", "label": "c"}],
        "edges": [{"id": "1", "kind": "calls", "source": "a", "target": "b"}, {"id": "2", "kind": "calls", "source": "b", "target": "c"},
        {"id": "3", "kind": "calls", "source": "a", "target": "c"}, {"id": "4", "kind": "calls", "source": "c", "target": "c"}]});
    let (_, scene) = scene_of(&graph, true);
    let back: Vec<&str> = scene["routes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["back"] == true)
        .map(|r| r["id"].as_str().unwrap())
        .collect();
    assert_eq!(back, ["4"]);
}

/// #1003: the drawing and its marks are the same for any thread count, on import and on a refinement.
#[test]
fn the_marked_scene_is_identical_for_one_and_four_threads() {
    for direction in ["lr", "tb"] {
        let graph = static_calls(direction);
        let run = |threads: u32| -> (Value, Value) {
            let imported = call(
                json!({"op": "import", "graph": graph, "limit": 100, "threads": threads,
                "options": {"markBackEdges": true}}),
            );
            assert_eq!(imported["ok"], true, "{imported}");
            let snapshot = imported["snapshot"].clone();
            let refined = call(
                json!({"op": "refine", "snapshot": snapshot, "threads": threads,
                "expectedRevision": snapshot["revision"], "expectedLayoutVersion": snapshot["layoutVersion"]}),
            );
            assert_eq!(refined["ok"], true, "{refined}");
            let scene = |s: &Value| call(json!({"op": "scene", "snapshot": s}))["scene"].clone();
            (scene(&snapshot), scene(&refined["snapshot"]))
        };
        let (one, four) = (run(1), run(4));
        assert!(one.0["routes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["back"] == true));
        assert_eq!(one.0, four.0, "import, {direction}");
        assert_eq!(one.1, four.1, "refine, {direction}");
    }
}
