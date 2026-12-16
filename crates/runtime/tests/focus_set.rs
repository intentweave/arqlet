//! #843 (provisional): a focus set. `options.focusSet` lays a host-given set of nodes out close together and marks every other
//! node `faded` in the scene; adding nodes to the set keeps the places of those already in it (`configure` with `start: {carry}`
//! answers `kept` and `moved`). Requests and answers through `dispatch`; the expected sizes come from the same nodes laid out alone.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

/// 40 nodes in a ring of chains with chords, a self-loop, a back edge (cycle) and a parallel pair.
fn graph() -> Value {
    let n = 40;
    let nodes: Vec<Value> = (0..n)
        .map(|i| json!({"id": format!("n{i}"), "kind": "unit", "label": format!("Unit {i}")}))
        .collect();
    let mut edges = Vec::new();
    let mut add = |s: usize, t: usize| {
        let id = format!("e{}", edges.len());
        edges.push(
            json!({"id": id, "kind": "uses", "source": format!("n{s}"), "target": format!("n{t}")}),
        );
    };
    for i in 0..n - 1 {
        add(i, i + 1);
    }
    for i in (0..n).step_by(3) {
        add(i, (i * 7 + 5) % n);
    }
    add(5, 5);
    add(9, 8);
    add(3, 4);
    add(3, 4);
    json!({"nodes": nodes, "edges": edges})
}

const SET: [&str; 6] = ["n3", "n4", "n12", "n13", "n21", "n30"];

fn import(graph: &Value, options: Value) -> Value {
    call(json!({"op": "import", "graph": graph, "limit": 100, "options": options}))
}

fn snapshot(answer: &Value) -> Value {
    answer.get("snapshot").unwrap_or(answer).clone()
}

fn scene(snapshot: &Value) -> Value {
    let s: arqlet_model::Snapshot = serde_json::from_value(snapshot.clone()).unwrap();
    serde_json::to_value(arqlet_runtime::filter::scene_of(&s).unwrap()).unwrap()
}

fn boxes(scene: &Value) -> BTreeMap<String, [f64; 4]> {
    scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            let b = &n["bounds"];
            let f = |k: &str| b[k].as_f64().unwrap();
            (
                n["id"].as_str().unwrap().into(),
                [f("x"), f("y"), f("width"), f("height")],
            )
        })
        .collect()
}

fn extent(b: &BTreeMap<String, [f64; 4]>, ids: &[&str]) -> (f64, f64) {
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for id in ids {
        let [x, y, w, h] = b[*id];
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + w), y1.max(y + h));
    }
    (x1 - x0, y1 - y0)
}

fn ends(scene: &Value) -> Vec<(String, String)> {
    let mut v: Vec<_> = scene["routes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["source"].as_str().unwrap().to_string(),
                r["target"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    v.sort();
    v
}

fn hits(snapshot: &Value) -> usize {
    let s: arqlet_model::Snapshot = serde_json::from_value(snapshot.clone()).unwrap();
    arqlet_layout::published_metrics(&s).unwrap().line_node_hits
}

#[test]
fn the_set_stands_together_and_the_rest_is_faded() {
    let g = graph();
    let focused = snapshot(&import(&g, json!({"focusSet": SET})));
    let plain = snapshot(&import(&g, json!({})));
    let (sf, sp) = (scene(&focused), scene(&plain));
    let b = boxes(&sf);
    // The same nodes laid out alone (the edges between them only).
    let ids: Vec<&str> = SET.to_vec();
    let alone_graph = json!({
        "nodes": g["nodes"].as_array().unwrap().iter().filter(|n| ids.contains(&n["id"].as_str().unwrap())).collect::<Vec<_>>(),
        "edges": g["edges"].as_array().unwrap().iter().filter(|e| ids.contains(&e["source"].as_str().unwrap()) && ids.contains(&e["target"].as_str().unwrap())).collect::<Vec<_>>(),
    });
    let alone = boxes(&scene(&snapshot(&import(&alone_graph, json!({})))));
    let (aw, ah) = extent(&alone, &ids);
    let (fw, fh) = extent(&b, &ids);
    let spacing = 100.;
    assert!(
        fw <= aw + spacing && fh <= ah + spacing,
        "set {fw}x{fh} against alone {aw}x{ah}"
    );
    // Against the same view without a set, the set is no wider.
    let (pw, ph) = extent(&boxes(&sp), &ids);
    assert!(fw * fh <= pw * ph, "set {fw}x{fh} against plain {pw}x{ph}");
    // Faded: every node outside the set, and none in it (the key is omitted for false).
    for n in sf["nodes"].as_array().unwrap() {
        let id = n["id"].as_str().unwrap();
        assert_eq!(n["faded"] == json!(true), !SET.contains(&id), "{id}");
    }
    assert!(sp["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .all(|n| n.get("faded").is_none()));
}

#[test]
fn edges_keep_direction_and_no_line_hits_a_node() {
    let g = graph();
    let focused = snapshot(&import(&g, json!({"focusSet": SET})));
    let plain = snapshot(&import(&g, json!({})));
    assert_eq!(ends(&scene(&focused)), ends(&scene(&plain)));
    assert!(hits(&focused) <= hits(&plain));
    assert_eq!(hits(&focused), 0);
    assert!(focused["geometryIssues"].as_array().unwrap().is_empty());
}

#[test]
fn adding_nodes_keeps_the_places_of_the_set() {
    let g = graph();
    let first = import(&g, json!({"focusSet": SET}));
    let snap = snapshot(&first);
    let before = boxes(&scene(&snap));
    let mut bigger: Vec<&str> = SET.to_vec();
    bigger.extend(["n14", "n22", "n31"]);
    let grown = call(json!({"op": "configure", "snapshot": snap,
        "expectedRevision": snap["revision"], "expectedLayoutVersion": snap["layoutVersion"],
        "options": {"focusSet": bigger}, "start": {"carry": {"tolerance": 0.0}}}));
    assert_eq!(grown["ok"], json!(true), "{grown}");
    let after = boxes(&scene(&grown["snapshot"]));
    for id in SET {
        assert_eq!(before[id], after[id], "{id} moved");
        assert!(grown["kept"].as_array().unwrap().contains(&json!(id)));
        assert!(!grown["moved"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"] == json!(id)));
    }
    let faded: Vec<&str> = grown["snapshot"]["options"]["focusSet"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i.as_str().unwrap())
        .collect();
    assert_eq!(faded.len(), 9);
    assert_eq!(hits(&grown["snapshot"]), 0);
    assert_eq!(
        ends(&scene(&grown["snapshot"])),
        ends(&scene(&snapshot(&import(&g, json!({})))))
    );
}

#[test]
fn unknown_ids_and_an_empty_set_is_no_focus() {
    let g = graph();
    let unknown = import(&g, json!({"focusSet": ["n1", "nope"]}));
    assert_eq!(unknown["ok"], json!(false), "{unknown}");
    assert!(unknown["error"].as_str().unwrap().contains("nope"));
    let empty = import(&g, json!({"focusSet": []}));
    assert_eq!(empty["ok"], json!(true), "{empty}");
    assert!(scene(&snapshot(&empty))["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .all(|n| n.get("faded").is_none()));
}

fn edit(snap: &Value, op: Value) -> Value {
    let mut r = op;
    r["snapshot"] = snap.clone();
    r["expectedRevision"] = snap["revision"].clone();
    r["expectedLayoutVersion"] = snap["layoutVersion"].clone();
    call(r)
}

fn configure(snap: &Value, options: Value) -> Value {
    let a = edit(snap, json!({"op": "configure", "options": options}));
    assert_eq!(a["ok"], json!(true), "{a}");
    a
}

fn pins(snap: &Value) -> Value {
    snap["options"].get("pins").cloned().unwrap_or(json!({}))
}

#[test]
fn clearing_and_shrinking_the_set_leave_the_host_pins_alone() {
    let g = graph();
    let first = snapshot(&import(&g, json!({"focusSet": SET})));
    // The set's places are not written into the host's pins.
    assert_eq!(pins(&first), json!({}));
    assert_eq!(
        first["options"]["focusPlaces"].as_object().unwrap().len(),
        6
    );
    // Shrink: the members that stay keep their places; the others are faded.
    let small = configure(&first, json!({"focusSet": ["n3", "n4"]}))["snapshot"].clone();
    let (b0, b1) = (boxes(&scene(&first)), boxes(&scene(&small)));
    assert_eq!(b0["n3"], b1["n3"]);
    assert_eq!(
        small["options"]["focusPlaces"].as_object().unwrap().len(),
        2
    );
    let sc = scene(&small);
    assert!(sc["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n["id"] == "n12" && n["faded"] == json!(true)));
    // Clear with [] and with null: no places, no fade, no pins.
    for clear in [json!([]), Value::Null] {
        let none = configure(&first, json!({"focusSet": clear}))["snapshot"].clone();
        assert!(none["options"].get("focusSet").is_none());
        assert!(none["options"].get("focusPlaces").is_none());
        assert_eq!(pins(&none), json!({}));
        assert!(scene(&none)["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|n| n.get("faded").is_none()));
    }
}

#[test]
fn a_member_the_host_pinned_keeps_the_hosts_place_and_an_unpin_leaves_no_pin() {
    let g = graph();
    let first = snapshot(&import(&g, json!({"focusSet": SET})));
    let at = json!({"x": 900.0, "y": 40.0});
    let pinned = configure(&first, json!({"pins": {"n12": at}}))["snapshot"].clone();
    let b = boxes(&scene(&pinned));
    assert_eq!((b["n12"][0], b["n12"][1]), (900.0, 40.0));
    assert_eq!(pins(&pinned), json!({"n12": at}));
    // The set grows: the host's pin stays the member's place, the others stay where they are.
    let more: Vec<&str> = [SET.to_vec(), vec!["n14"]].concat();
    let grown = configure(&pinned, json!({"focusSet": more}))["snapshot"].clone();
    let gb = boxes(&scene(&grown));
    assert_eq!((gb["n12"][0], gb["n12"][1]), (900.0, 40.0));
    for id in ["n3", "n4", "n13", "n21", "n30"] {
        assert_eq!(b[id], gb[id], "{id}");
    }
    assert_eq!(pins(&grown), json!({"n12": at}));
    // The host unpins: its pin is gone and the focus place stays a place of the set, not a pin.
    let free = configure(&grown, json!({"pins": {}}))["snapshot"].clone();
    assert_eq!(pins(&free), json!({}));
    assert!(free["options"]["focusPlaces"].get("n12").is_some());
}

#[test]
fn growing_after_a_direction_change_and_a_drag_lays_new_members_out_beside_the_kept_ones() {
    let g = graph();
    let first = snapshot(&import(&g, json!({"focusSet": SET})));
    let turned = edit(&first, json!({"op": "direction", "direction": "tb"}));
    assert_eq!(turned["ok"], json!(true), "{turned}");
    let dragged = edit(
        &turned["snapshot"],
        json!({"op": "pin", "nodeId": "n3", "position": {"x": 300.0, "y": 300.0}}),
    );
    assert_eq!(dragged["ok"], json!(true), "{dragged}");
    let before = boxes(&scene(&dragged["snapshot"]));
    let more: Vec<&str> = [SET.to_vec(), vec!["n14", "n22"]].concat();
    let grown = configure(&dragged["snapshot"], json!({"focusSet": more}));
    let after = boxes(&scene(&grown["snapshot"]));
    for id in SET {
        assert_eq!(before[id], after[id], "{id} moved");
    }
    // No box of the view overlaps another.
    let all: Vec<_> = after.iter().collect();
    for (i, (a, ra)) in all.iter().enumerate() {
        for (b, rb) in &all[i + 1..] {
            let apart = ra[0] + ra[2] <= rb[0] + 1e-6
                || rb[0] + rb[2] <= ra[0] + 1e-6
                || ra[1] + ra[3] <= rb[1] + 1e-6
                || rb[1] + rb[3] <= ra[1] + 1e-6;
            assert!(apart, "{a} overlaps {b}");
        }
    }
}

#[test]
fn a_change_of_the_layout_options_lays_the_set_out_again() {
    let g = graph();
    let first = snapshot(&import(&g, json!({"focusSet": SET})));
    let wide = configure(&first, json!({"nodeSpacing": 120}))["snapshot"].clone();
    assert_ne!(
        first["options"]["focusPlaces"],
        wide["options"]["focusPlaces"]
    );
    assert_eq!(hits(&wide), 0);
}

fn ring(n: usize, stride: usize) -> Value {
    let nodes: Vec<Value> = (0..n)
        .map(|i| json!({"id": format!("m{i}"), "kind": "unit", "label": format!("M {i}")}))
        .collect();
    let mut edges = Vec::new();
    for i in 0..n {
        edges.push(json!({"id": format!("r{i}"), "kind": "uses", "source": format!("m{i}"), "target": format!("m{}", (i + stride) % n)}));
        if i % 4 == 0 {
            edges.push(json!({"id": format!("c{i}"), "kind": "uses", "source": format!("m{i}"), "target": format!("m{}", (i * 3 + 1) % n)}));
        }
    }
    json!({"nodes": nodes, "edges": edges})
}

#[test]
fn on_several_views_no_other_node_overlaps_a_member() {
    // The focused layout runs the legacy pin pipeline (pins written over the layout, the siblings moved off them).
    let cases = [
        (
            graph(),
            SET.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        ),
        (
            ring(30, 1),
            vec!["m2".into(), "m3".into(), "m9".into(), "m17".into()],
        ),
        (
            ring(50, 7),
            vec![
                "m1".into(),
                "m8".into(),
                "m15".into(),
                "m22".into(),
                "m40".into(),
            ],
        ),
    ];
    for (g, set) in cases {
        let focused = snapshot(&import(&g, json!({"focusSet": set})));
        let plain = snapshot(&import(&g, json!({})));
        assert!(
            focused["geometryIssues"].as_array().unwrap().len()
                <= plain["geometryIssues"].as_array().unwrap().len()
        );
        let b = boxes(&scene(&focused));
        let ids: Vec<&str> = set.iter().map(String::as_str).collect();
        // Not by construction (pins written over the layout): no other node overlaps a member's box, but one may stand between
        // members, inside the bounding area of the set.
        for id in &ids {
            let [mx, my, mw, mh] = b[*id];
            for (other, [x, y, w, h]) in &b {
                if other == id || ids.contains(&other.as_str()) {
                    continue;
                }
                let overlap = *x < mx + mw && x + w > mx && *y < my + mh && y + h > my;
                assert!(!overlap, "{other} overlaps the member {id}");
            }
        }
        assert_eq!(hits(&focused), 0);
    }
}

#[test]
fn a_member_selected_out_is_known_and_a_collapsed_container_stands_for_its_member() {
    let g = graph();
    // Limit 20: n30 is not in the view, but exists.
    let a = call(
        json!({"op": "import", "graph": g, "limit": 20, "options": {"focusSet": ["n3", "n4", "n30"]}}),
    );
    assert_eq!(a["ok"], json!(true), "{a}");
    // A container holding a member, collapsed: the container is not faded, the other nodes are.
    let nodes = json!([
        {"id": "g", "kind": "group", "label": "G"},
        {"id": "a", "kind": "unit", "label": "A", "parentId": "g"},
        {"id": "b", "kind": "unit", "label": "B", "parentId": "g"},
        {"id": "t1", "kind": "unit", "label": "T1"},
        {"id": "t2", "kind": "unit", "label": "T2"}]);
    let edges = json!([
        {"id": "e1", "kind": "uses", "source": "a", "target": "t1"},
        {"id": "e2", "kind": "uses", "source": "t1", "target": "t2"}]);
    let c = call(
        json!({"op": "import", "graph": {"nodes": nodes, "edges": edges}, "limit": 100,
        "options": {"levelOfDetail": {"depth": 0}, "focusSet": ["a", "t1"]}}),
    );
    assert_eq!(c["ok"], json!(true), "{c}");
    let sc = scene(&snapshot(&c));
    let faded = |id: &str| {
        sc["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == id)
            .map(|n| n["faded"] == json!(true))
    };
    assert_eq!(faded("g"), Some(false));
    assert_eq!(faded("t1"), Some(false));
    assert_eq!(faded("t2"), Some(true));
    let unknown = import(&g, json!({"focusSet": ["zzz"]}));
    assert_eq!(unknown["ok"], json!(false));
}

#[test]
fn a_direction_change_places_the_set_afresh() {
    let g = graph();
    let first = snapshot(&import(&g, json!({"focusSet": SET})));
    let turned = edit(&first, json!({"op": "direction", "direction": "tb"}));
    assert_eq!(turned["ok"], json!(true), "{turned}");
    let t = turned["snapshot"].clone();
    assert_ne!(first["options"]["focusPlaces"], t["options"]["focusPlaces"]);
    assert_eq!(pins(&t), json!({}));
    assert_eq!(hits(&t), 0);
}

fn bus_graph() -> Value {
    let mut nodes = vec![
        json!({"id": "can", "kind": "bus", "label": "CAN", "shape": "busLine"}),
        json!({"id": "display", "kind": "ecu", "label": "Display"}),
    ];
    let mut edges =
        vec![json!({"id": "out", "kind": "connects", "source": "can", "target": "display"})];
    for i in 0..8 {
        nodes.push(json!({"id": format!("ecu{i}"), "kind": "ecu", "label": format!("ECU {i}")}));
        edges.push(json!({"id": format!("in{i}"), "kind": "connects", "source": format!("ecu{i}"), "target": "can"}));
        if i > 0 {
            edges.push(json!({"id": format!("l{i}"), "kind": "links", "source": format!("ecu{}", i - 1), "target": format!("ecu{i}")}));
        }
    }
    json!({"defaultDirection": "tb", "nodes": nodes, "edges": edges})
}

type BusSummary = Vec<(String, Vec<(String, String, bool)>, usize)>;

/// The bus lines of a snapshot: id, the taps as (edge, node, toBus), and how many tap polylines are drawn.
fn bus_summary(s: &Value) -> BusSummary {
    let mut out = Vec::new();
    for bus in s["graph"]["buses"].as_array().unwrap_or(&vec![]) {
        let mut taps: Vec<_> = bus["taps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| {
                (
                    t["edge"].as_str().unwrap().to_string(),
                    t["node"].as_str().unwrap().to_string(),
                    t["toBus"] == json!(true),
                )
            })
            .collect();
        taps.sort();
        let id = bus["id"].as_str().unwrap().to_string();
        let drawn = s["busLines"][&id]["taps"]
            .as_object()
            .map_or(0, |m| m.len());
        out.push((id, taps, drawn));
    }
    out
}

#[test]
fn buses_with_a_focus_set_are_refused_by_name() {
    let g = bus_graph();
    for options in [
        json!({}),
        json!({"busStyle": "trunk"}),
        json!({"trunks": "sourcePort"}),
    ] {
        let mut with = options.clone();
        with["focusSet"] = json!(["ecu1", "ecu2"]);
        let a = import(&g, with);
        assert_eq!(a["ok"], json!(false), "{options} {a}");
        assert!(a["error"].as_str().unwrap().contains("bus lines"), "{a}");
        // The same graph without a set is as before.
        assert_eq!(import(&g, options)["ok"], json!(true));
    }
}

/// The drawn taps of the bus lines of a snapshot and how many (tap, leaf node) pairs have a segment through the node's box
/// shrunk by half a unit (#220: the tolerance the tap drawing allows).
fn tap_hits(snapshot: &Value) -> (usize, usize) {
    let sc = scene(snapshot);
    let leaves: Vec<[f64; 4]> = sc["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["container"] != json!(true) && n["node"]["shape"] != json!("busLine"))
        .map(|n| {
            let b = &n["bounds"];
            let f = |k: &str| b[k].as_f64().unwrap();
            [
                f("x") + 0.5,
                f("y") + 0.5,
                f("width") - 1.,
                f("height") - 1.,
            ]
        })
        .collect();
    let through = |a: (f64, f64), b: (f64, f64), r: &[f64; 4]| -> bool {
        // Liang-Barsky: the segment's parameter range inside the open rectangle.
        let (mut t0, mut t1) = (0., 1.);
        let d = (b.0 - a.0, b.1 - a.1);
        for (p, q) in [
            (-d.0, a.0 - r[0]),
            (d.0, r[0] + r[2] - a.0),
            (-d.1, a.1 - r[1]),
            (d.1, r[1] + r[3] - a.1),
        ] {
            if p == 0. {
                if q <= 0. {
                    return false;
                }
            } else {
                let t = q / p;
                if p < 0. {
                    t0 = f64::max(t0, t);
                } else {
                    t1 = f64::min(t1, t);
                }
            }
        }
        t1 - t0 > 1e-9
    };
    let (mut taps, mut hits) = (0, 0);
    for line in snapshot["busLines"]
        .as_object()
        .map(|m| m.values().collect::<Vec<_>>())
        .unwrap_or_default()
    {
        for points in line["taps"].as_object().unwrap().values() {
            taps += 1;
            let p: Vec<(f64, f64)> = points
                .as_array()
                .unwrap()
                .iter()
                .map(|p| (p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap()))
                .collect();
            for r in &leaves {
                if p.windows(2).any(|w| through(w[0], w[1], r)) {
                    hits += 1;
                }
            }
        }
    }
    (taps, hits)
}

/// Boxes of non-members that overlap the bounding rectangle of the members.
fn inside_area(b: &BTreeMap<String, [f64; 4]>, ids: &[&str]) -> Vec<String> {
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for id in ids {
        let [x, y, w, h] = b[*id];
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + w), y1.max(y + h));
    }
    b.iter()
        .filter(|(id, [x, y, w, h])| {
            !ids.contains(&id.as_str())
                && id.as_str() != "focus:block"
                && *x < x1
                && x + w > x0
                && *y < y1
                && y + h > y0
        })
        .map(|(id, _)| id.clone())
        .collect()
}

/// The focus block (#855): the members are the children of one container of the root area, `focus:block`.
const BLOCK: &str = "focus:block";

/// What a block must hold on a view: the container holds every member and no other node overlaps it (reserved by
/// construction, so none can be inside the set's area), the view stays on single pass, no line hits a node, the edges
/// are the unfocused view's in the same direction, and the geometry issues are not above it.
fn assert_block(g: &Value, options: Value, set: &[&str]) -> Value {
    let mut with = options.clone();
    with["focusSet"] = json!(set);
    with["focusBlock"] = json!(true);
    let a = import(g, with);
    assert_eq!(a["ok"], json!(true), "{options} {set:?} {a}");
    let s = snapshot(&a);
    let plain = snapshot(&import(g, options.clone()));
    let sc = scene(&s);
    let b = boxes(&sc);
    let [cx, cy, cw, ch] = b[BLOCK];
    for id in set {
        let [x, y, w, h] = b[*id];
        assert!(
            x >= cx && y >= cy && x + w <= cx + cw && y + h <= cy + ch,
            "{id} outside the block"
        );
    }
    for (id, [x, y, w, h]) in &b {
        if id == BLOCK || set.contains(&id.as_str()) {
            continue;
        }
        let overlap = *x < cx + cw && x + w > cx && *y < cy + ch && y + h > cy;
        assert!(!overlap, "{id} stands inside the area of the set");
    }
    assert!(
        inside_area(&b, set).is_empty(),
        "a node inside the set's area"
    );
    assert_ne!(s["options"]["singlePass"], json!(false), "left single pass");
    assert_eq!(hits(&s), 0, "{options} {set:?}");
    // The bus taps: as many as without a set, and none through a node more than there (#220 stays open for the view itself).
    let (taps, tap_through) = tap_hits(&s);
    let (plain_taps, plain_through) = tap_hits(&plain);
    assert_eq!(taps, plain_taps, "{options} {set:?}");
    assert!(
        tap_through <= plain_through,
        "{options} {set:?}: {tap_through} taps through nodes, {plain_through} without a set"
    );
    assert_eq!(ends(&sc), ends(&scene(&plain)), "edges differ");
    assert!(
        s["geometryIssues"].as_array().unwrap().len()
            <= plain["geometryIssues"].as_array().unwrap().len()
    );
    // `ends` holds (source, target) pairs, so equal ends are equal directions.
    for n in sc["nodes"].as_array().unwrap() {
        let id = n["id"].as_str().unwrap();
        assert_eq!(
            n["faded"] == json!(true),
            id != BLOCK && !set.contains(&id),
            "{id}"
        );
    }
    s
}

#[test]
fn the_block_reserves_the_area_of_the_set_on_several_views() {
    assert_block(&graph(), json!({}), &SET);
    assert_block(&ring(30, 1), json!({}), &["m2", "m3", "m9", "m17"]);
    assert_block(&ring(50, 7), json!({}), &["m1", "m8", "m15", "m22", "m40"]);
    assert_block(
        &ring(50, 7),
        json!({"defaultDirection": "tb"}),
        &["m1", "m8", "m40"],
    );
}

#[test]
fn the_block_takes_graphs_with_bus_lines() {
    let g = bus_graph();
    for options in [
        json!({}),
        json!({"busStyle": "trunk"}),
        json!({"trunks": "sourcePort"}),
    ] {
        for set in [vec!["ecu1", "ecu2"], vec!["display", "ecu3", "ecu6"]] {
            let s = assert_block(&g, options.clone(), &set);
            // The bus lines and their taps are those of the view without a set.
            let plain = snapshot(&import(&g, options.clone()));
            assert_eq!(bus_summary(&s), bus_summary(&plain), "{options} {set:?}");
        }
    }
}

#[test]
fn growing_the_block_keeps_the_places_of_its_members() {
    for g in [graph(), bus_graph()] {
        let first_set: Vec<&str> = if g["nodes"][0]["id"] == json!("can") {
            vec!["ecu1", "ecu2", "ecu3"]
        } else {
            SET.to_vec()
        };
        let more: Vec<&str> = if g["nodes"][0]["id"] == json!("can") {
            vec!["ecu5", "display"]
        } else {
            vec!["n14", "n22", "n31"]
        };
        let snap = assert_block(&g, json!({}), &first_set);
        let before = boxes(&scene(&snap));
        let mut bigger = first_set.clone();
        bigger.extend(&more);
        let grown = call(json!({"op": "configure", "snapshot": snap,
            "expectedRevision": snap["revision"], "expectedLayoutVersion": snap["layoutVersion"],
            "options": {"focusSet": bigger}, "start": {"carry": {"tolerance": 0.0}}}));
        assert_eq!(grown["ok"], json!(true), "{grown}");
        let after = boxes(&scene(&grown["snapshot"]));
        // Members keep their places across the flow exactly (the pins hold them there). Along the flow the single-pass
        // arrangement sets the ranks' bands (a channel grows with the new edges, a rank with a wider member), so members can
        // stand further on: not held, and `moved` says which (the limit of the first step, #855).
        let (across, along) = if g["defaultDirection"] == json!("tb") {
            (0, 1)
        } else {
            (1, 0)
        };
        let delta = |id: &str| {
            let (a, b) = (before[id], after[id]);
            (a[along] - b[along], a[across] - b[across])
        };
        for id in &first_set {
            assert_eq!(delta(id).1, 0., "{id} moved across the flow");
            assert_eq!(before[*id][2..], after[*id][2..], "{id} resized");
            let reported = grown["moved"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["id"] == json!(id));
            assert_eq!(reported, delta(id).0 != 0., "{id}");
        }
        assert_eq!(hits(&grown["snapshot"]), 0);
        let b = &after;
        assert!(inside_area(b, &bigger).is_empty());
        assert!(bigger.iter().all(|id| b.contains_key(*id)));
    }
}

/// The top-level nodes of a view that are not bus lines, best connected first (degree lifted to the top level; the taps of a
/// bus line given as data count as links; ties by id).
fn ranked_by_degree(plain: &Value) -> Vec<String> {
    let view = &plain["graph"];
    let parent: BTreeMap<&str, Option<&str>> = view["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| (n["id"].as_str().unwrap(), n["parentId"].as_str()))
        .collect();
    let root = |id: &str| -> String {
        let mut at = id;
        while let Some(Some(p)) = parent.get(at) {
            at = p;
        }
        at.to_string()
    };
    let bus: BTreeMap<&str, bool> = view["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| (n["id"].as_str().unwrap(), n["shape"] == json!("busLine")))
        .collect();
    let mut degree: BTreeMap<String, usize> = BTreeMap::new();
    for e in view["edges"].as_array().unwrap() {
        let (Some(s), Some(t)) = (e["source"].as_str(), e["target"].as_str()) else {
            continue;
        };
        let (rs, rt) = (root(s), root(t));
        if rs != rt {
            *degree.entry(rs).or_default() += 1;
            *degree.entry(rt).or_default() += 1;
        }
    }
    // A bus line given as data is not a node of the view: its taps count as links of their nodes.
    for bus in view["buses"].as_array().unwrap_or(&vec![]) {
        for tap in bus["taps"].as_array().unwrap_or(&vec![]) {
            if let Some(n) = tap["node"].as_str() {
                *degree.entry(root(n)).or_default() += 1;
            }
        }
    }
    // The five best-connected top-level nodes (lifted degree) that are not bus lines.
    let mut ranked: Vec<(&String, &usize)> = degree
        .iter()
        .filter(|(id, _)| bus.get(id.as_str()) == Some(&false))
        .collect();
    ranked.sort_by_key(|(id, n)| (std::cmp::Reverse(**n), (*id).clone()));
    ranked.into_iter().map(|(id, _)| id.clone()).collect()
}

/// The starts along the flow of the ranks of a drawing's root area (the first real member's start, by the ids of the rank):
/// one entry per rank that holds a node of the view.
fn rank_starts(snapshot: &Value) -> Vec<(Vec<String>, f64)> {
    let Some(plan) = snapshot["layeredPlans"]["<root>"].as_object() else {
        return Vec::new();
    };
    let vertical = plan["vertical"] == json!(true);
    let b = &snapshot["boxes"];
    plan["ranks"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|rank| {
            let ids: Vec<String> = rank
                .as_array()?
                .iter()
                .filter_map(|i| i.as_str())
                .filter(|i| b.get(*i).is_some())
                .map(String::from)
                .collect();
            let at = ids
                .iter()
                .map(|i| b[i][if vertical { "y" } else { "x" }].as_f64().unwrap())
                .fold(f64::INFINITY, f64::min);
            at.is_finite().then_some((ids, at))
        })
        .collect()
}

/// Growth of the block with and without `focusHoldLayers` (#855 step 2, option B), one JSON line per dataset and variant on
/// stderr: `cargo test --profile fast -p arqlet-runtime --test all focus_set::hold_layers_gates -- --ignored --nocapture 2>&1 | grep '^HOLD'`
/// (reads `benchmarks/datasets`). The set is the five best-connected top-level nodes (as in `gates`), the growth the next ones
/// in that order by 1, 2 and 5 members, `configure` with `start: {carry: {tolerance: 0}}`.
#[test]
#[ignore]
fn hold_layers_gates() {
    let names = std::env::var("GATE_DATASETS").unwrap_or_else(|_| {
        "org-chart,workflow-dag,petri-net,state-tcp,er-diagram,uml-class,cloud-architecture,bpmn-pools,network-vlan,activity-order,state-order,arqlet-pipeline,deployment-cluster,can-bus,vehicle-buses,vehicle-trunk,vehicle-zonal,organic-100,synthetic-2k".into()
    });
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../benchmarks/datasets/");
    let seconds = |t: std::time::Instant| (t.elapsed().as_secs_f64() * 1000.).round() / 1000.;
    for name in names.split(',') {
        let text = std::fs::read_to_string(format!("{dir}{name}.json")).unwrap();
        let g: Value = serde_json::from_str(&text).unwrap();
        let run = |options: Value| {
            call(json!({"op": "import", "graph": g, "limit": 100, "options": options}))
        };
        let plain = run(json!({}));
        if plain["ok"] == json!(false) {
            continue;
        }
        let plain = snapshot(&plain);
        let ranked = ranked_by_degree(&plain);
        if ranked.len() < 3 {
            continue;
        }
        let first: Vec<&str> = ranked.iter().take(5).map(String::as_str).collect();
        let measure = |s: &Value| -> Value {
            let snap: arqlet_model::Snapshot = serde_json::from_value(s.clone()).unwrap();
            let m = serde_json::to_value(arqlet_layout::published_metrics(&snap).unwrap()).unwrap();
            json!({
                "hits": m["lineNodeHits"], "crossings": m["crossings"], "bends": m["bends"],
                "area": m["area"], "overlaps": m["siblingOverlaps"],
                "issues": s["geometryIssues"].as_array().unwrap().len(),
                "ends": ends(&scene(s)).len(),
                "singlePass": s["options"]["singlePass"] != json!(false),
            })
        };
        let unfocused = measure(&plain);
        let plain_ends = ends(&scene(&plain));
        for hold in [false, true] {
            let options = |set: &[&str]| {
                let mut o = json!({"focusSet": set, "focusBlock": true});
                if hold {
                    o["focusHoldLayers"] = json!(true);
                }
                o
            };
            let a = run(options(&first));
            if a["ok"] == json!(false) {
                eprintln!(
                    "HOLDL {}",
                    json!({"dataset": name, "hold": hold, "error": a["error"]})
                );
                continue;
            }
            let snap = snapshot(&a);
            let before = boxes(&scene(&snap));
            let starts = rank_starts(&snap);
            let mut line = json!({"dataset": name, "hold": hold, "set": first,
                "unfocused": unfocused, "initial": measure(&snap),
                "edgesLikeUnfocused": ends(&scene(&snap)) == plain_ends});
            for g_by in [1usize, 2, 5] {
                let bigger: Vec<&str> = ranked.iter().take(5 + g_by).map(String::as_str).collect();
                if bigger.len() < 5 + g_by {
                    continue;
                }
                let t = std::time::Instant::now();
                let grown = call(json!({"op": "configure", "snapshot": snap,
                    "expectedRevision": snap["revision"], "expectedLayoutVersion": snap["layoutVersion"],
                    "options": options(&bigger), "start": {"carry": {"tolerance": 0.0}}}));
                let growth = seconds(t);
                if grown["ok"] == json!(false) {
                    line[format!("grow{g_by}")] = json!({"error": grown["error"]});
                    continue;
                }
                let gs = &grown["snapshot"];
                let after = boxes(&scene(gs));
                // The members of the first set and the block: the largest shift on each axis, and how many moved.
                let (mut moved, mut dx, mut dy) = (0, 0f64, 0f64);
                for id in first.iter().copied().chain([BLOCK]) {
                    let (a, b) = (before[id], after[id]);
                    let (x, y) = ((a[0] - b[0]).abs(), (a[1] - b[1]).abs());
                    moved += usize::from(x != 0. || y != 0.);
                    (dx, dy) = (dx.max(x), dy.max(y));
                }
                if std::env::var("HOLD_DEBUG").is_ok() {
                    for (id, b) in &before {
                        if let Some(a) = after.get(id).filter(|a| *a != b) {
                            eprintln!("MOVE {name} hold={hold} g{g_by} {id} {b:?} -> {a:?}");
                        }
                    }
                    eprintln!("DIAG {:?}", gs["layoutDiagnostics"]);
                }
                let others = before
                    .iter()
                    .filter(|(id, _)| !first.contains(&id.as_str()) && *id != BLOCK)
                    .filter(|(id, b)| after.get(*id).is_some_and(|a| a != *b))
                    .count();
                // The ranks of the root area that stand later than before (matched by a shared node), and how far.
                let now = rank_starts(gs);
                let (mut grew, mut grew_by) = (0, 0f64);
                for (ids, at) in &now {
                    let was = starts
                        .iter()
                        .filter(|(old, _)| old.iter().any(|i| ids.contains(i)))
                        .map(|(_, a)| *a)
                        .fold(f64::NEG_INFINITY, f64::max);
                    if was.is_finite() && (at - was).abs() > 0.5 {
                        grew += 1;
                        grew_by = grew_by.max((at - was).abs());
                    }
                }
                let reported = gs["layoutDiagnostics"].as_array().map_or(0, |d| {
                    d.iter()
                        .filter(|l| l.as_str().is_some_and(|l| l.starts_with("focusHoldLayers")))
                        .count()
                });
                let t = std::time::Instant::now();
                let f = run(options(&bigger));
                let fresh_seconds = seconds(t);
                line[format!("grow{g_by}")] = json!({
                    "movedOfSetAndBlock": moved, "maxDx": dx, "maxDy": dy, "othersMoved": others,
                    "ranksMoved": grew, "ranksMovedBy": grew_by, "reportedBands": reported,
                    "metrics": measure(gs), "edgesLikeUnfocused": ends(&scene(gs)) == plain_ends,
                    "seconds": growth, "freshSeconds": fresh_seconds,
                    "freshArea": f.get("snapshot").map(|s| measure(s)["area"].clone()),
                });
            }
            eprintln!("HOLDL {line}");
        }
    }
}

/// The quality gates of `focusBlock` (#855), one JSON line per dataset on stderr: `cargo test --profile fast -p arqlet-runtime
/// --test all focus_set::gates -- --ignored --nocapture 2>&1 | grep '^GATE'` (reads `benchmarks/datasets`, which is local).
/// The set is the best-connected top-level node and up to four of its top-level neighbours. Three drawings of each view: the
/// unfocused one, the focus path of #843 (pins written over the layout) and the block.
#[test]
#[ignore]
fn gates() {
    let names = std::env::var("GATE_DATASETS").unwrap_or_else(|_| {
        "org-chart,workflow-dag,petri-net,state-tcp,er-diagram,uml-class,cloud-architecture,bpmn-pools,network-vlan,activity-order,state-order,arqlet-pipeline,deployment-cluster,can-bus,vehicle-buses,vehicle-trunk,vehicle-zonal,organic-100,synthetic-2k".into()
    });
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../benchmarks/datasets/");
    for name in names.split(',') {
        let text = std::fs::read_to_string(format!("{dir}{name}.json")).unwrap();
        let g: Value = serde_json::from_str(&text).unwrap();
        let limit = 100;
        let run = |options: Value| {
            call(json!({"op": "import", "graph": g, "limit": limit, "options": options}))
        };
        let plain = run(json!({}));
        if plain["ok"] == json!(false) {
            eprintln!(
                "GATE {}",
                json!({"dataset": name, "skipped": plain["error"]})
            );
            continue;
        }
        let plain = snapshot(&plain);
        let view = &plain["graph"];
        let parent: BTreeMap<&str, Option<&str>> = view["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| (n["id"].as_str().unwrap(), n["parentId"].as_str()))
            .collect();
        let root = |id: &str| -> String {
            let mut at = id;
            while let Some(Some(p)) = parent.get(at) {
                at = p;
            }
            at.to_string()
        };
        let bus: BTreeMap<&str, bool> = view["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| (n["id"].as_str().unwrap(), n["shape"] == json!("busLine")))
            .collect();
        let mut degree: BTreeMap<String, usize> = BTreeMap::new();
        for e in view["edges"].as_array().unwrap() {
            let (Some(s), Some(t)) = (e["source"].as_str(), e["target"].as_str()) else {
                continue;
            };
            let (rs, rt) = (root(s), root(t));
            if rs != rt {
                *degree.entry(rs).or_default() += 1;
                *degree.entry(rt).or_default() += 1;
            }
        }
        // A bus line given as data is not a node of the view: its taps count as links of their nodes.
        for bus in view["buses"].as_array().unwrap_or(&vec![]) {
            for tap in bus["taps"].as_array().unwrap_or(&vec![]) {
                if let Some(n) = tap["node"].as_str() {
                    *degree.entry(root(n)).or_default() += 1;
                }
            }
        }
        // The five best-connected top-level nodes (lifted degree) that are not bus lines.
        let mut ranked: Vec<(&String, &usize)> = degree
            .iter()
            .filter(|(id, _)| bus.get(id.as_str()) == Some(&false))
            .collect();
        ranked.sort_by_key(|(id, n)| (std::cmp::Reverse(**n), (*id).clone()));
        let set_owned: Vec<String> = ranked.iter().take(5).map(|(id, _)| (*id).clone()).collect();
        if set_owned.len() < 3 {
            eprintln!(
                "GATE {}",
                json!({"dataset": name, "skipped": "fewer than three connected top-level nodes"})
            );
            continue;
        }
        let set: Vec<&str> = set_owned.iter().map(String::as_str).collect();
        let measure = |s: &Value| -> Value {
            let snap: arqlet_model::Snapshot = serde_json::from_value(s.clone()).unwrap();
            let m = serde_json::to_value(arqlet_layout::published_metrics(&snap).unwrap()).unwrap();
            let b = boxes(&scene(s));
            // The area of the set: the block's box, or the members' bounding rectangle. Inside it: the nodes that are neither
            // members nor below one (a member container's children stand inside it by right).
            let parent: BTreeMap<&str, Option<&str>> = s["graph"]["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|n| (n["id"].as_str().unwrap(), n["parentId"].as_str()))
                .collect();
            let held = |id: &str| {
                let mut at = Some(id);
                while let Some(i) = at {
                    if i == BLOCK || set.contains(&i) {
                        return true;
                    }
                    at = parent.get(i).copied().flatten();
                }
                false
            };
            let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
            for id in &set {
                if let Some([x, y, w, h]) = b.get(*id) {
                    (x0, y0, x1, y1) = (x0.min(*x), y0.min(*y), x1.max(x + w), y1.max(y + h));
                }
            }
            let inside = b
                .iter()
                .filter(|(id, [x, y, w, h])| {
                    !held(id) && *x < x1 && x + w > x0 && *y < y1 && y + h > y0
                })
                .count();
            json!({
                "singlePass": s["options"]["singlePass"] != json!(false),
                "hits": m["lineNodeHits"], "crossings": m["crossings"], "bends": m["bends"],
                "area": m["area"], "overlaps": m["siblingOverlaps"],
                "issues": s["geometryIssues"].as_array().unwrap().len(),
                "inside": inside, "members": set.iter().filter(|id| b.contains_key(**id)).count(),
                "ends": ends(&scene(s)).len(),
                "taps": tap_hits(s).0, "tapHits": tap_hits(s).1,
            })
        };
        let mut line = json!({"dataset": name, "set": set, "unfocused": measure(&plain)});
        // GATE_SKIP=focusPath leaves out the earlier path (it can run very long on nested views).
        let skip = std::env::var("GATE_SKIP").unwrap_or_default();
        for (key, block) in [("focusPath", false), ("block", true)] {
            if skip == key {
                continue;
            }
            let a = run(json!({"focusSet": set, "focusBlock": block}));
            line[key] = if a["ok"] == json!(false) {
                json!({"error": a["error"]})
            } else {
                measure(&snapshot(&a))
            };
        }
        eprintln!("GATE {line}");
    }
}

#[test]
fn a_member_the_host_pinned_is_refused_with_a_block() {
    let a = import(
        &graph(),
        json!({"focusSet": SET, "focusBlock": true, "pins": {"n3": {"x": 0, "y": 0}}}),
    );
    assert_eq!(a["ok"], json!(false), "{a}");
    assert!(a["error"].as_str().unwrap().contains("n3"), "{a}");
}

fn nested_graph() -> Value {
    let mut nodes = vec![json!({"id": "c", "kind": "group", "label": "C"})];
    for i in 0..3 {
        nodes.push(json!({"id": format!("in{i}"), "kind": "unit", "label": format!("In {i}"), "parentId": "c"}));
    }
    for i in 0..6 {
        nodes.push(json!({"id": format!("t{i}"), "kind": "unit", "label": format!("T {i}")}));
    }
    let mut edges = Vec::new();
    for i in 0..5 {
        edges.push(json!({"id": format!("e{i}"), "kind": "uses", "source": format!("t{i}"), "target": format!("t{}", i + 1)}));
    }
    edges.push(json!({"id": "x0", "kind": "uses", "source": "in0", "target": "t2"}));
    edges.push(json!({"id": "x1", "kind": "uses", "source": "in1", "target": "in2"}));
    json!({"nodes": nodes, "edges": edges})
}

fn refused(a: &Value, names: &[&str]) {
    assert_eq!(a["ok"], json!(false), "{a}");
    let e = a["error"].as_str().unwrap();
    for n in names {
        assert!(e.contains(n), "{e} lacks {n}");
    }
}

#[test]
fn the_block_never_falls_back_to_the_earlier_path_but_refuses_by_name() {
    let with = |g: &Value, set: Value, extra: Value| {
        let mut o = json!({"focusSet": set, "focusBlock": true});
        for (k, v) in extra.as_object().unwrap() {
            o[k] = v.clone();
        }
        import(g, o)
    };
    // One member gathers nothing; on a graph with bus lines too.
    refused(
        &with(&graph(), json!(["n3"]), json!({})),
        &["not held", "n3"],
    );
    refused(
        &with(&bus_graph(), json!(["ecu1"]), json!({})),
        &["not held", "ecu1"],
    );
    // A real node with the block's id.
    let mut g = graph();
    g["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "focus:block", "kind": "unit", "label": "x"}));
    refused(&with(&g, json!(["n3", "n4"]), json!({})), &["focus:block"]);
    // Nested in a container.
    refused(
        &with(&nested_graph(), json!(["t1", "t2", "in0"]), json!({})),
        &["in0"],
    );
    // In a given group.
    refused(
        &with(
            &graph(),
            json!(["n3", "n4", "n5"]),
            json!({"groups": {"n4": ["G"]}}),
        ),
        &["n4"],
    );
    // Unknown ids keep their own refusal.
    refused(&with(&graph(), json!(["n3", "nope"]), json!({})), &["nope"]);
}

#[test]
fn a_member_selected_out_of_the_view_is_refused_by_name_with_a_block() {
    // A view of 10 nodes of the ring does not hold all of these.
    let a = call(json!({"op": "import", "graph": ring(50, 7), "limit": 10,
        "options": {"focusSet": ["m1", "m2", "m40", "m45"], "focusBlock": true}}));
    assert_eq!(a["ok"], json!(false), "{a}");
    assert!(a["error"].as_str().unwrap().contains("not held"), "{a}");
}

#[test]
fn shrinking_to_one_member_is_refused_and_clearing_leaves_no_block() {
    let g = graph();
    let first = snapshot(&import(
        &g,
        json!({"focusSet": ["n3", "n4", "n12"], "focusBlock": true}),
    ));
    let shrink = edit(
        &first,
        json!({"op": "configure", "options": {"focusSet": ["n3"]}}),
    );
    refused(&shrink, &["n3"]);
    // Down to two is a block still.
    let two = configure(&first, json!({"focusSet": ["n3", "n4"]}));
    assert!(boxes(&scene(&two["snapshot"])).contains_key(BLOCK));
    // Cleared with `focusBlock` still on: no block, no places, no pins, the edges of a plain import.
    let cleared = configure(&first, json!({"focusSet": []}));
    let s = &cleared["snapshot"];
    assert_eq!(s["options"]["focusBlock"], json!(true));
    assert!(s["options"].get("focusPlaces").is_none() && s["options"].get("pins").is_none());
    assert!(!s["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n["id"] == BLOCK));
    assert!(!boxes(&scene(s)).contains_key(BLOCK));
    assert_eq!(
        ends(&scene(s)),
        ends(&scene(&snapshot(&import(&g, json!({})))))
    );
    // Set again after the clear: a block from scratch.
    let again = configure(s, json!({"focusSet": ["n3", "n4"]}));
    assert!(boxes(&scene(&again["snapshot"])).contains_key(BLOCK));
}

#[test]
fn the_block_cannot_be_pinned_and_no_pin_moves_a_member() {
    let g = graph();
    let first = snapshot(&import(
        &g,
        json!({"focusSet": ["n3", "n4"], "focusBlock": true}),
    ));
    let pin = |id: &str| json!({"op": "configure", "options": {"pins": {id: {"x": 0, "y": 0}}}});
    refused(&edit(&first, pin("focus:block")), &["focus:block"]);
    refused(&edit(&first, pin("n3")), &["n3"]);
    let at = json!({"x": 0, "y": 0});
    refused(
        &import(
            &g,
            json!({"focusSet": ["n3", "n4"], "focusBlock": true, "pins": {"focus:block": at}}),
        ),
        &["focus:block"],
    );
}

#[test]
fn communities_neither_split_nor_absorb_the_block() {
    let g = ring(60, 1);
    let set = ["m2", "m3", "m9", "m17"];
    for communities in [10, 30, 100] {
        let a = import(
            &g,
            json!({"focusSet": set, "focusBlock": true, "communities": communities}),
        );
        if a["ok"] == json!(false) {
            refused(&a, &["not held"]);
            eprintln!("communities {communities}: refused by name");
            continue;
        }
        let s = snapshot(&a);
        let nodes = s["graph"]["nodes"].as_array().unwrap();
        let parent = |id: &str| {
            nodes
                .iter()
                .find(|n| n["id"] == id)
                .map(|n| n["parentId"].clone())
        };
        for m in set {
            assert_eq!(
                parent(m),
                Some(json!(BLOCK)),
                "{m} with communities {communities}"
            );
        }
        // Whatever holds the block, no node but the members stands inside the block's box.
        let b = boxes(&scene(&s));
        let [cx, cy, cw, ch] = b[BLOCK];
        let holder = parent(BLOCK);
        let boxed = |id: &str| {
            let mut at = Some(id.to_string());
            while let Some(i) = at {
                if i == BLOCK {
                    return true;
                }
                at = parent(&i).and_then(|p| p.as_str().map(String::from));
            }
            false
        };
        for (id, [x, y, w, h]) in &b {
            let overlap = *x < cx + cw && x + w > cx && *y < cy + ch && y + h > cy;
            let holds_it = holder.as_ref().is_some_and(|h| h == &json!(id));
            let ancestor_of_holder = {
                let mut at = holder.clone();
                let mut found = false;
                while let Some(p) = at.as_ref().and_then(|p| p.as_str().map(String::from)) {
                    found |= &p == id;
                    at = parent(&p);
                }
                found
            };
            assert!(
                !overlap || boxed(id) || holds_it || ancestor_of_holder,
                "{id} stands inside the block with communities {communities}"
            );
        }
        eprintln!("communities {communities}: block held by {holder:?}");
    }
}

#[test]
fn the_block_is_only_in_the_view_not_in_the_source_digest_find_or_rows() {
    let g = graph();
    let set = json!(["n3", "n4", "n12"]);
    let block = snapshot(&import(&g, json!({"focusSet": set, "focusBlock": true})));
    let plain = snapshot(&import(&g, json!({})));
    let source = block.get("sourceGraph").unwrap_or(&block["graph"]);
    assert!(!source["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n["id"] == BLOCK));
    assert_eq!(
        source["nodes"].as_array().unwrap().len(),
        g["nodes"].as_array().unwrap().len()
    );
    let digest = |s: &Value| call(json!({"op": "digest", "snapshot": s}));
    assert_eq!(digest(&block)["ok"], json!(true), "{}", digest(&block));
    assert_eq!(digest(&block), digest(&plain));
    let found = call(json!({"op": "find", "snapshot": block, "query": "focus"}));
    assert!(!found.to_string().contains(BLOCK), "{found}");
    let rows = |options: Value| {
        let mut s = arqlet_runtime::engine_session::EngineSession::new();
        let a = s.run_value(&json!({"op": "import", "graph": g, "limit": 100, "options": options}));
        assert_eq!(a["ok"], json!(true), "{a}");
        s.run_value(&json!({"op": "exportRows"}))
    };
    let (with, without) = (
        rows(json!({"focusSet": set, "focusBlock": true})),
        rows(json!({})),
    );
    assert!(!with.to_string().contains(BLOCK), "{with}");
    assert_eq!(with["rows"], without["rows"]);
}

#[test]
fn the_bus_relation_lens_takes_no_focus_set() {
    let people: Value =
        serde_json::from_str(include_str!("../../../examples/lens/people.json")).unwrap();
    let expected: Value =
        serde_json::from_str(include_str!("../../../examples/lens/expected.json")).unwrap();
    let lens = expected["busByInstitution"]["lens"].clone();
    let a = call(
        json!({"op": "lens", "graph": people, "lens": lens, "options": {"focusSet": ["nobody"]}}),
    );
    eprintln!(
        "LENS {}",
        a.to_string().chars().take(300).collect::<String>()
    );
    let faded = a["scene"]["nodes"]
        .as_array()
        .map_or(0, |n| n.iter().filter(|n| n.get("faded").is_some()).count());
    assert_eq!(faded, 0);
}
