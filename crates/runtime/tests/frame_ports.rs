//! Provisional (#1099), the options `orderFramePorts` and `alignFramePorts`: the frame ports of a container across its parent's
//! flow follow the other ends of their routes, and an edge crosses a container's frame straight. Requests and answers through
//! `dispatch`; the expected crossings and jogs are the shared metrics' (`arqlet_layout::published_metrics`).
use arqlet_model::Snapshot;
use arqlet_runtime::dispatch;
use arqlet_scene::metrics::Metrics;
use serde_json::{json, Value};

fn object() -> Value {
    let path = format!(
        "{}/../../apps/demo/data/arqlet-object.json",
        env!("CARGO_MANIFEST_DIR")
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn import(graph: &Value, options: Value) -> Snapshot {
    let r: Value = serde_json::from_str(&dispatch(
        &json!({"op": "import", "graph": graph, "limit": 100, "options": options}).to_string(),
    ))
    .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    serde_json::from_value(r["snapshot"].clone()).unwrap()
}

fn measure(graph: &Value, options: Value) -> (Snapshot, Metrics) {
    let s = import(graph, options);
    let m = arqlet_layout::published_metrics(&s).unwrap();
    (s, m)
}

fn total(m: &Metrics) -> usize {
    m.crossings + m.shared_endpoint_crossings
}

/// A vertical container `g` in a horizontal root with the leaves `a` and `b` (one rank, both feed `c`); `p` feeds `b` and `q`
/// feeds `a` from outside, and the hint puts `p` after `q`, so `p` stands below `q`: the frame ports in the order of the
/// children cross, and exchanging the children removes the crossing.
fn crossed_frame() -> Value {
    crossed(false)
}

/// The same with the edges leaving the container: `b` feeds `p` and `a` feeds `q`.
fn crossed(leaving: bool) -> Value {
    let node =
        |id: &str, parent: Value| json!({"id": id, "kind": "s", "label": id, "parentId": parent});
    let edge =
        |id: &str, s: &str, t: &str| json!({"id": id, "kind": "k", "source": s, "target": t});
    json!({
        "nodes": [node("g", Value::Null), node("a", json!("g")), node("b", json!("g")), node("c", json!("g")),
                  node("p", Value::Null), node("q", Value::Null)],
        "edges": [if leaving { edge("e1", "b", "p") } else { edge("e1", "p", "b") },
                  if leaving { edge("e2", "a", "q") } else { edge("e2", "q", "a") },
                  edge("i1", "a", "c"), edge("i2", "b", "c")],
        "containerDirections": {"g": "tb"},
        "defaultDirection": "lr"
    })
}

fn pinned(options: Value) -> Value {
    let mut o = options;
    o["orderHints"] = json!({"p": {"after": "q"}});
    o
}

#[test]
fn frame_ports_in_front_of_a_frame_do_not_cross_where_the_children_can_be_exchanged() {
    let g = crossed_frame();
    let (_, off) = measure(&g, pinned(json!({})));
    assert_eq!(total(&off), 1, "the default crosses in front of the frame");
    let (s, on) = measure(&g, pinned(json!({"orderFramePorts": true})));
    assert!(s.options.order_frame_ports);
    assert_eq!(total(&on), 0, "the children took the order of the ends");
    assert!(on.bends <= off.bends, "{} > {}", on.bends, off.bends);
    assert_eq!((on.line_node_hits, s.geometry_issues.len()), (0, 0));
    assert_eq!(s.routes.len(), 4);
}

#[test]
fn leaving_edges_get_no_more_crossings_or_bends() {
    // Measured, not solved: the legs of leaving edges inside the container cross with the order of the ports on the other side
    // of the rank, which the model of the exchange does not follow (one crossing before and after).
    let g = crossed(true);
    let (_, off) = measure(&g, pinned(json!({})));
    let (s, on) = measure(&g, pinned(json!({"orderFramePorts": true})));
    assert!(
        total(&on) <= total(&off),
        "{} > {}",
        total(&on),
        total(&off)
    );
    assert!(on.bends <= off.bends, "{} > {}", on.bends, off.bends);
    assert_eq!((on.line_node_hits, s.geometry_issues.len()), (0, 0));
}

#[test]
fn the_object_does_not_get_more_crossings_or_bends_from_ordering_its_frame_ports() {
    let g = object();
    let (_, off) = measure(&g, json!({}));
    let (_, on) = measure(&g, json!({"orderFramePorts": true}));
    assert!(
        total(&on) <= total(&off),
        "{} > {}",
        total(&on),
        total(&off)
    );
    assert!(on.bends <= off.bends, "{} > {}", on.bends, off.bends);
    assert_eq!(on.line_node_hits, 0);
}

#[test]
fn edges_cross_a_frame_straight_after_alignment() {
    let g = object();
    let (_, off) = measure(&g, json!({}));
    assert!(off.frame_jogs > 0, "the default has jogs at the frame");
    let (s, on) = measure(&g, json!({"alignFramePorts": true}));
    assert!(s.options.align_frame_ports);
    assert!(
        on.frame_jogs < off.frame_jogs,
        "{} -> {}",
        off.frame_jogs,
        on.frame_jogs
    );
    assert!(
        total(&on) <= total(&off),
        "{} > {}",
        total(&on),
        total(&off)
    );
    assert!(on.bends < off.bends, "{} -> {}", off.bends, on.bends);
    assert_eq!((on.line_node_hits, s.geometry_issues.len()), (0, 0));
}

#[test]
fn off_the_options_are_not_written() {
    let off = serde_json::to_value(import(&object(), json!({})).options).unwrap();
    for key in ["orderFramePorts", "alignFramePorts"] {
        assert!(off.get(key).is_none(), "{key}");
    }
    let on = serde_json::to_value(
        import(
            &object(),
            json!({"orderFramePorts": true, "alignFramePorts": true}),
        )
        .options,
    )
    .unwrap();
    assert_eq!(
        (on["orderFramePorts"].clone(), on["alignFramePorts"].clone()),
        (json!(true), json!(true))
    );
}
