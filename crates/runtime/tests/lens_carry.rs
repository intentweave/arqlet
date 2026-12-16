//! #749 (ADR 0049 addendum A5, provisional): a lens switch with `start: {carry}` that only adds whole new groups keeps every box
//! of the earlier drawing where it was (tolerance 0), by appending to the drawing (`arqlet_layout::append_in_place`) instead of
//! laying the new lens out again with pins. Requests and answers through `dispatch`, on generated views like those of the
//! measurement (`examples/lens_switch.rs`, `benchmarks/results/lens-carry-20261215.md`).
use arqlet_runtime::dispatch;
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn lcg(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *state >> 33
}

/// The graph of the measurement: persons with one `worksAt` edge (a second for one in five), an award for one in eight, two
/// `knows` edges per person; institutions, and a quarter as many awards.
fn graph(persons: u64, institutions: u64, seed: u64) -> Value {
    let mut s = seed;
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for i in 0..institutions {
        nodes.push(json!({"id": format!("i{i}"), "kind": "institution", "label": format!("Institution {i}")}));
    }
    for i in 0..institutions / 4 {
        nodes.push(json!({"id": format!("a{i}"), "kind": "award", "label": format!("Award {i}")}));
    }
    for p in 0..persons {
        nodes
            .push(json!({"id": format!("p{p}"), "kind": "person", "label": format!("Person {p}")}));
        edges.push(json!({"id": format!("w{p}"), "kind": "worksAt", "source": format!("p{p}"), "target": format!("i{}", lcg(&mut s) % institutions)}));
        if lcg(&mut s) % 5 == 0 {
            edges.push(json!({"id": format!("w{p}b"), "kind": "worksAt", "source": format!("p{p}"), "target": format!("i{}", lcg(&mut s) % institutions)}));
        }
        if lcg(&mut s) % 8 == 0 {
            edges.push(json!({"id": format!("x{p}"), "kind": "award", "source": format!("p{p}"), "target": format!("a{}", lcg(&mut s) % (institutions / 4))}));
        }
        for k in 0..2 {
            let q = lcg(&mut s) % persons;
            if q != p {
                edges.push(json!({"id": format!("k{p}_{k}"), "kind": "knows", "source": format!("p{p}"), "target": format!("p{q}")}));
            }
        }
    }
    json!({"nodes": nodes, "edges": edges})
}

fn lens(filter: Value) -> Value {
    json!({"grouping": [{"by": {"relation": "worksAt", "container": "target"}}], "filter": filter,
           "render": {"strategy": "layered", "as": "containers"}})
}

fn no_awards() -> Value {
    lens(json!({"nodeKinds": ["award"]}))
}

fn switch(graph: &Value, before: &Value, to: Value) -> Value {
    call(
        json!({"op": "lens", "graph": graph, "lens": to, "snapshot": before["snapshot"],
                "revision": before["revision"], "layoutVersion": before["layoutVersion"],
                "start": {"carry": {"tolerance": 0.0}}}),
    )
}

fn open(graph: &Value, lens: Value) -> Value {
    let a = call(json!({"op": "lens", "graph": graph, "lens": lens}));
    assert_eq!(a["ok"], json!(true), "{a}");
    a
}

fn boxes(answer: &Value) -> BTreeMap<String, [f64; 4]> {
    answer["scene"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            let b = &n["bounds"];
            let f = |k: &str| b[k].as_f64().unwrap();
            (
                n["id"].as_str().unwrap().to_string(),
                [f("x"), f("y"), f("width"), f("height")],
            )
        })
        .collect()
}

/// The (source, target) of every route of a scene, sorted: the logical direction of the edges.
fn ends(answer: &Value) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = answer["scene"]["routes"]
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

fn off_border(p: &Value, b: &[f64; 4]) -> f64 {
    let (px, py) = (p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap());
    let (dx, dy) = (
        (b[0] - px).max(px - b[0] - b[2]),
        (b[1] - py).max(py - b[1] - b[3]),
    );
    if dx > 0. || dy > 0. {
        dx.max(0.).hypot(dy.max(0.))
    } else {
        -dx.max(dy)
    }
}

/// Every route ends on the boxes it joins (#720), and no route runs through a leaf box.
fn assert_valid_drawing(answer: &Value) {
    let by = boxes(answer);
    for r in answer["scene"]["routes"].as_array().unwrap() {
        let points = r["points"].as_array().unwrap();
        for (p, n) in [
            (&points[0], &r["source"]),
            (points.last().unwrap(), &r["target"]),
        ] {
            let miss = off_border(p, &by[n.as_str().unwrap()]);
            assert!(miss < 0.5, "a route end is {miss} off its box {n}");
        }
    }
    let snapshot: arqlet_model::Snapshot =
        serde_json::from_value(answer["snapshot"].clone()).unwrap();
    assert_eq!(
        arqlet_layout::leaf_hits(&snapshot),
        0,
        "a route runs through a leaf"
    );
}

#[test]
fn a_filter_that_only_adds_members_keeps_every_shared_box_exactly() {
    // 100 persons, 10 institutions: adding the awards adds a group (`none:0`) with its members and the edges into it.
    let g = graph(100, 10, 1);
    let before = open(&g, no_awards());
    let after = switch(&g, &before, lens(json!({})));
    assert_eq!(after["ok"], json!(true), "{after}");
    assert!(after["declined"].is_null(), "{}", after["declined"]);
    assert_eq!(after["carriedBy"], json!("append"), "{after}");
    let (was, now) = (boxes(&before), boxes(&after));
    // Tolerance 0: every box of the earlier drawing is where it was, in size too.
    assert!(
        after["moved"].as_array().unwrap().is_empty(),
        "{}",
        after["moved"]
    );
    for (id, b) in &was {
        assert_eq!(now.get(id), Some(b), "{id} moved or changed its size");
    }
    assert_eq!(after["keptCount"], json!(was.len()));
    assert!(!after["added"].as_array().unwrap().is_empty());
    // The drawing is the lens's: the boxes and the directed routes of a fresh request, no route through a box, ends on boxes.
    let fresh = open(&g, lens(json!({})));
    assert_eq!(
        now.keys().collect::<Vec<_>>(),
        boxes(&fresh).keys().collect::<Vec<_>>()
    );
    assert_eq!(ends(&after), ends(&fresh));
    assert_valid_drawing(&after);
    // The same request gives the same answer.
    assert_eq!(after, switch(&g, &before, lens(json!({}))));
}

#[test]
fn the_drawing_after_an_append_can_be_toggled_and_switched_on() {
    let g = graph(30, 4, 1);
    let before = open(&g, no_awards());
    let after = switch(&g, &before, lens(json!({})));
    assert_eq!(after["carriedBy"], json!("append"), "{after}");
    // A toggle of a group of the appended drawing, with carry: the engine continues it or says it declined, never fails.
    let toggled = call(json!({"op": "lens", "snapshot": after["snapshot"],
                "revision": after["revision"], "layoutVersion": after["layoutVersion"],
                "toggle": "i0", "start": {"carry": true}}));
    assert_eq!(toggled["ok"], json!(true), "{toggled}");
    assert_eq!(toggled["collapsedIds"], json!(["i0"]));
    assert_valid_drawing(&toggled);
    // And the next switch (the awards go again, a removal) is answered from it.
    let back = switch(&g, &after, no_awards());
    assert_eq!(back["ok"], json!(true), "{back}");
}

#[test]
fn where_the_drawing_cannot_be_appended_to_the_answer_says_why_and_holds_the_places_by_pins() {
    // A removal together with an addition is neither: the awards come and the `knows` edges go.
    let g = graph(30, 4, 1);
    let before = open(&g, no_awards());
    let after = switch(&g, &before, lens(json!({"edgeKinds": ["knows"]})));
    assert_eq!(after["ok"], json!(true), "{after}");
    assert_eq!(after["carriedBy"], json!("pins"));
    assert!(
        after["appendDeclined"]
            .as_str()
            .unwrap()
            .contains("removed"),
        "{}",
        after["appendDeclined"]
    );
    assert_valid_drawing(&after);
}

#[test]
fn a_request_without_start_is_a_fresh_layout_as_before() {
    let g = graph(30, 4, 1);
    let before = open(&g, no_awards());
    let plain = call(
        json!({"op": "lens", "graph": g, "lens": lens(json!({})), "snapshot": before["snapshot"],
                "revision": before["revision"], "layoutVersion": before["layoutVersion"]}),
    );
    assert_eq!(plain["ok"], json!(true), "{plain}");
    assert!(plain["carriedBy"].is_null() && plain["kept"].is_null());
    assert_eq!(plain["scene"], open(&g, lens(json!({})))["scene"]);
}

// ---- Removals (#749 criterion 2): a filter that drops members or an edge kind continues the drawing without them.

fn no_knows() -> Value {
    lens(json!({"edgeKinds": ["knows"]}))
}

fn neither() -> Value {
    lens(json!({"nodeKinds": ["award"], "edgeKinds": ["knows"]}))
}

fn items(answer: &Value) -> std::collections::BTreeSet<String> {
    let snapshot: arqlet_model::Snapshot =
        serde_json::from_value(answer["snapshot"].clone()).unwrap();
    arqlet_layout::quality_items(&snapshot)
}

/// One removal switch from the full lens, tolerance 0: every shared box keeps its place, the answer counts them, edges are
/// complete in their logical direction, and no item (a hit, an overlap, an issue: by identity, not by count) is in the drawing
/// that the target lens laid out fresh does not have.
fn assert_removal(persons: u64, institutions: u64, to: Value, name: &str) {
    let g = graph(persons, institutions, 1);
    let before = open(&g, lens(json!({})));
    let after = switch(&g, &before, to.clone());
    assert_eq!(after["ok"], json!(true), "{name}: {after}");
    assert_eq!(after["carriedBy"], json!("removal"), "{name}: {after}");
    assert!(after["declined"].is_null(), "{name}");
    let (was, now) = (boxes(&before), boxes(&after));
    let shared: Vec<&String> = was.keys().filter(|k| now.contains_key(*k)).collect();
    assert!(!shared.is_empty(), "{name}");
    assert!(
        after["moved"].as_array().unwrap().is_empty(),
        "{name}: {}",
        after["moved"]
    );
    for id in &shared {
        assert_eq!(now.get(*id), was.get(*id), "{name}: {id} moved or resized");
    }
    assert_eq!(after["keptCount"], json!(shared.len()), "{name}");
    let fresh = open(&g, to.clone());
    assert_eq!(
        now.keys().collect::<Vec<_>>(),
        boxes(&fresh).keys().collect::<Vec<_>>(),
        "{name}"
    );
    assert_eq!(ends(&after), ends(&fresh), "{name}");
    assert_valid_drawing(&after);
    let (mine, theirs) = (items(&after), items(&fresh));
    let new: Vec<&String> = mine.difference(&theirs).collect();
    assert!(
        new.is_empty(),
        "{name}: not in a fresh layout of the lens: {new:?}"
    );
    // The same request gives the same answer.
    assert_eq!(after, switch(&g, &before, to));
}

#[test]
fn a_filter_that_removes_members_keeps_every_shared_box_exactly() {
    for (p, i) in [(30, 4), (100, 10), (300, 20)] {
        assert_removal(p, i, no_awards(), &format!("{p} persons, awards removed"));
    }
}

#[test]
fn a_filter_that_removes_an_edge_kind_keeps_every_shared_box_exactly() {
    for (p, i) in [(30, 4), (100, 10), (300, 20)] {
        assert_removal(p, i, no_knows(), &format!("{p} persons, knows removed"));
    }
}

#[test]
fn a_filter_that_removes_members_and_an_edge_kind_keeps_every_shared_box_exactly() {
    assert_removal(100, 10, neither(), "100 persons, awards and knows removed");
}

#[test]
fn a_removal_that_also_changes_the_import_options_of_the_lens_is_not_continued() {
    // The same removal as above, but the target lens draws edge labels: the drawing continued would not be the lens's.
    let g = graph(30, 4, 1);
    let before = open(&g, lens(json!({})));
    let mut to = no_awards();
    to["render"]["edgeLabels"] =
        json!({"aggregate:count": {"text": "", "width": 56, "height": 16}});
    let after = switch(&g, &before, to);
    assert_eq!(after["ok"], json!(true), "{}", after["error"]);
    assert_eq!(after["carriedBy"], json!("pins"));
    assert!(after["appendDeclined"]
        .as_str()
        .unwrap()
        .contains("options of the lens differ"));
}

#[test]
fn required_carry_is_met_by_a_removal_and_refuses_by_name_where_the_places_cannot_be_kept() {
    let g = graph(30, 4, 1);
    let before = open(&g, lens(json!({})));
    let ask = |to: Value, carry: Value| {
        call(
            json!({"op": "lens", "graph": g, "lens": to, "snapshot": before["snapshot"],
                   "revision": before["revision"], "layoutVersion": before["layoutVersion"],
                   "start": {"carry": carry}}),
        )
    };
    let kept = ask(no_awards(), json!("required"));
    assert_eq!(kept["ok"], json!(true), "{kept}");
    assert_eq!(kept["carriedBy"], json!("removal"));
    // Another grouping regroups members: not a removal, not an append.
    let regroup = json!({"grouping": [{"by": {"relation": "knows", "container": "target"}}],
                         "render": {"strategy": "layered", "as": "containers"}});
    let refused = ask(regroup.clone(), json!("required"));
    assert_eq!(refused["ok"], json!(false), "{}", refused["error"]);
    let why = refused["error"].as_str().unwrap();
    assert!(
        why.contains("carry was required") && why.contains("removal"),
        "{why}"
    );
    // Without "required" the switch is carried by pins, and every box that moved has a cause.
    let pinned = ask(regroup, json!(true));
    assert_eq!(pinned["ok"], json!(true), "{pinned}");
    for m in pinned["moved"].as_array().unwrap() {
        assert!(m["cause"].as_str().is_some_and(|c| !c.is_empty()), "{m}");
    }
}
