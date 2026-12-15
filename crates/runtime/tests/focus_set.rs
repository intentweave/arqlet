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
