//! #717: a metro (`octilinear`) drawing of several components is packed in rows, not one wide row; each component's
//! drawing is only translated.
use serde_json::{json, Value};

type Boxes = Vec<(String, [f64; 4])>;

/// `n` components, each a star of a hub and `leaves` leaves.
fn graph(n: usize, leaves: usize) -> Value {
    let mut nodes = vec![];
    let mut edges = vec![];
    for c in 0..n {
        nodes.push(json!({"id": format!("h{c}"), "kind": "k", "label": "hub"}));
        for l in 0..leaves {
            nodes.push(json!({"id": format!("n{c}_{l}"), "kind": "k", "label": "leaf"}));
            edges.push(json!({"id": format!("e{c}_{l}"), "kind": "line", "source": format!("h{c}"), "target": format!("n{c}_{l}")}));
        }
    }
    json!({"nodes": nodes, "edges": edges, "defaultDirection": "auto", "defaultStrategy": "octilinear"})
}

fn answer(g: &Value, threads: usize) -> String {
    arqlet_runtime::dispatch(
        &json!({"op": "import", "graph": g, "limit": 1000, "threads": threads}).to_string(),
    )
}

fn boxes(g: &Value) -> Boxes {
    let r: Value = serde_json::from_str(&answer(g, 1)).unwrap();
    assert_eq!(r["ok"], true, "{r}");
    let mut v: Boxes = r["snapshot"]["boxes"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, b)| {
            let f = |n: &str| b[n].as_f64().unwrap();
            (k.clone(), [f("x"), f("y"), f("width"), f("height")])
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

fn extent(b: &Boxes, filter: impl Fn(&str) -> bool) -> (f64, f64, f64, f64) {
    b.iter().filter(|(k, _)| filter(k)).fold(
        (f64::MAX, f64::MAX, f64::MIN, f64::MIN),
        |m, (_, r)| {
            (
                m.0.min(r[0]),
                m.1.min(r[1]),
                m.2.max(r[0] + r[2]),
                m.3.max(r[1] + r[3]),
            )
        },
    )
}

#[test]
fn several_components_make_a_compact_map() {
    let b = boxes(&graph(12, 4));
    let (x0, y0, x1, y1) = extent(&b, |_| true);
    let aspect = (x1 - x0) / (y1 - y0);
    assert!(aspect <= 3., "aspect {aspect}");
    for (i, (a, ra)) in b.iter().enumerate() {
        for (c, rc) in &b[i + 1..] {
            let apart = ra[0] + ra[2] <= rc[0]
                || rc[0] + rc[2] <= ra[0]
                || ra[1] + ra[3] <= rc[1]
                || rc[1] + rc[3] <= ra[1];
            assert!(apart, "{a} overlaps {c}");
        }
    }
}

#[test]
fn a_component_is_only_translated_by_the_packing() {
    let all = boxes(&graph(12, 4));
    let one = boxes(&graph(1, 4));
    let inside = |c: usize, k: &str| k == format!("h{c}") || k.starts_with(&format!("n{c}_"));
    let (u0, v0, ..) = extent(&one, |_| true);
    for c in 0..12 {
        let (x0, y0, ..) = extent(&all, |k| inside(c, k));
        for (k, r) in all.iter().filter(|(k, _)| inside(c, k)) {
            let base = k.replacen(&c.to_string(), "0", 1);
            let o = &one.iter().find(|(n, _)| *n == base).unwrap().1;
            assert!(
                (r[0] - x0 - (o[0] - u0)).abs() < 1e-6 && (r[1] - y0 - (o[1] - v0)).abs() < 1e-6,
                "{k}"
            );
        }
    }
}

#[test]
fn the_packing_is_the_same_for_any_thread_count() {
    let g = graph(7, 3);
    assert_eq!(answer(&g, 1), answer(&g, 4));
}

fn aspect_of(g: &Value, options: Value) -> (f64, Boxes) {
    let r: Value = serde_json::from_str(&arqlet_runtime::dispatch(
        &json!({"op": "import", "graph": g, "limit": 1000, "options": options}).to_string(),
    ))
    .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    let mut v: Boxes = r["snapshot"]["boxes"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, b)| {
            let f = |n: &str| b[n].as_f64().unwrap();
            (k.clone(), [f("x"), f("y"), f("width"), f("height")])
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    let (x0, y0, x1, y1) = extent(&v, |_| true);
    ((x1 - x0) / (y1 - y0), v)
}

#[test]
fn the_aspect_option_steers_the_shelves_and_the_default_is_unchanged() {
    let g = graph(12, 4);
    let (default, boxes_default) = aspect_of(&g, json!({}));
    let (zero, boxes_zero) = aspect_of(&g, json!({"octilinearAspect": 0}));
    assert_eq!(boxes_default, boxes_zero);
    assert_eq!(default, zero);
    let (wide, _) = aspect_of(&g, json!({"octilinearAspect": 4.}));
    let (tall, boxes_tall) = aspect_of(&g, json!({"octilinearAspect": 0.5}));
    assert!(tall < default && default < wide, "{tall} {default} {wide}");
    assert!(tall < 1.2, "{tall}");
    // Each component is still only translated, and nothing overlaps.
    let one = boxes(&graph(1, 4));
    let (u0, v0, ..) = extent(&one, |_| true);
    for c in 0..12 {
        let inside = |k: &str| k == format!("h{c}") || k.starts_with(&format!("n{c}_"));
        let (x0, y0, ..) = extent(&boxes_tall, |k| inside(k));
        for (k, r) in boxes_tall.iter().filter(|(k, _)| inside(k)) {
            let base = k.replacen(&c.to_string(), "0", 1);
            let o = &one.iter().find(|(n, _)| *n == base).unwrap().1;
            assert!(
                (r[0] - x0 - (o[0] - u0)).abs() < 1e-6 && (r[1] - y0 - (o[1] - v0)).abs() < 1e-6,
                "{k}"
            );
        }
    }
}

#[test]
fn the_aspect_option_is_a_bound_the_request_sets() {
    // #717 criterion 1: with the option set, the drawing's width to height is the nearest to it that whole shelves allow.
    // 12 equal components give the aspects 0.78 (4 rows of 3), 1.43, 1.80 and 3.40 (measured), so 0.75, 4:3, 16:9 and 3.4
    // land within 10 percent, and 1.0 takes the nearer, 0.78. Every component is still only translated (tested above).
    let g = graph(12, 4);
    for target in [0.75, 4. / 3., 16. / 9., 3.4] {
        let (aspect, b) = aspect_of(&g, json!({"octilinearAspect": target}));
        assert!(
            (aspect / target - 1.).abs() <= 0.1,
            "target {target}: aspect {aspect}"
        );
        assert_eq!(b.len(), 12 * 5);
    }
    let (aspect, _) = aspect_of(&g, json!({"octilinearAspect": 1.}));
    assert!((aspect - 0.78).abs() < 0.02, "{aspect}");
}

#[test]
fn a_strategy_switch_keeps_the_members_and_the_option() {
    // #717 criterion 4: the root `strategy` operation switches a layered snapshot to `octilinear`: a new layout version,
    // the same nodes, and the drawing of a fresh import with the same options (so the aspect option is read).
    let run = |r: Value| -> Value {
        serde_json::from_str(&arqlet_runtime::dispatch(&r.to_string())).unwrap()
    };
    let options = json!({"octilinearAspect": 16. / 9.});
    let mut layered = graph(12, 4);
    layered["defaultStrategy"] = json!("none");
    let start = run(json!({"op": "import", "graph": layered, "limit": 1000, "options": options}));
    assert_eq!(start["ok"], true, "{start}");
    let s = &start["snapshot"];
    let switched = run(
        json!({"op": "strategy", "snapshot": s, "expectedRevision": s["revision"],
        "expectedLayoutVersion": s["layoutVersion"], "strategy": "octilinear"}),
    );
    assert_eq!(switched["ok"], true, "{switched}");
    let fresh =
        run(json!({"op": "import", "graph": graph(12, 4), "limit": 1000, "options": options}));
    assert_eq!(switched["snapshot"]["boxes"], fresh["snapshot"]["boxes"]);
    let keys = |a: &Value| a["snapshot"]["boxes"].as_object().unwrap().len();
    assert_eq!(keys(&start), keys(&switched));
    // A switch against a stale snapshot is refused.
    let stale = run(
        json!({"op": "strategy", "snapshot": s, "expectedRevision": 999,
        "expectedLayoutVersion": s["layoutVersion"], "strategy": "octilinear"}),
    );
    assert_eq!(stale["ok"], false, "{stale}");
}
