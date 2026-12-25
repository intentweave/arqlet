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
fn where_the_drawing_cannot_be_appended_to_the_answer_says_why_and_lays_it_out_from_the_order() {
    // A removal together with an addition is neither (the awards come and the `knows` edges go): it is laid out from the order of
    // the old drawing, and says why the append did not apply.
    let g = graph(100, 10, 1);
    let before = open(&g, no_awards());
    let after = switch(&g, &before, lens(json!({"edgeKinds": ["knows"]})));
    assert_eq!(after["ok"], json!(true), "{after}");
    assert_eq!(after["carriedBy"], json!("order"));
    assert!(
        after["appendDeclined"]
            .as_str()
            .unwrap()
            .contains("removed"),
        "{}",
        after["appendDeclined"]
    );
    assert_valid_drawing(&after);
    // A small view is held by pins as before: they keep every place.
    let g = graph(30, 4, 1);
    let before = open(&g, no_awards());
    let small = switch(&g, &before, lens(json!({"edgeKinds": ["knows"]})));
    assert_eq!(small["carriedBy"], json!("pins"), "{small}");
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

#[test]
fn an_appended_drawing_keeps_the_edge_labels_of_the_lens() {
    // The append drew with the import options of a lens without labels, so `render.edgeLabels` was lost.
    let g = graph(100, 10, 1);
    let labelled = |mut l: Value| {
        l["render"]["edgeLabels"] =
            json!({"aggregate:count": {"text": "", "width": 56, "height": 16}});
        l
    };
    let before = open(&g, labelled(no_awards()));
    let after = switch(&g, &before, labelled(lens(json!({}))));
    assert_eq!(after["carriedBy"], json!("append"), "{after}");
    assert_eq!(
        after["snapshot"]["options"],
        open(&g, labelled(lens(json!({}))))["snapshot"]["options"]
    );
    // Labels that change with the switch are not appended to.
    let changed = switch(&g, &before, lens(json!({})));
    assert_eq!(changed["ok"], json!(true), "{changed}");
    assert_ne!(changed["carriedBy"], json!("append"), "{changed}");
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

// ---- Order (#749 criteria 2 and 3): a switch that adds, or adds and removes, or regroups lays the lens out whole from the ranks
// and the order of the old drawing. Boxes keep their rank and order and move by what the new drawing needs in room.

/// The (area, rank, place in rank) of every box of `ids` in the stored plans of an answer's snapshot: the plan's ranks with only
/// the boxes of `ids` (in the same parent) counted, ranks without one skipped. Read independently of the engine's own count.
fn rank_places(
    answer: &Value,
    ids: &std::collections::BTreeSet<String>,
) -> BTreeMap<String, (String, usize, usize)> {
    let mut out = BTreeMap::new();
    let plans = answer["snapshot"]["layeredPlans"].as_object().unwrap();
    for (area, plan) in plans {
        let mut rank = 0;
        for r in plan["ranks"].as_array().unwrap() {
            let here: Vec<&str> = r
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .filter(|id| ids.contains(*id))
                .filter(|id| {
                    answer["snapshot"]["graph"]["nodes"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|n| n["id"] == json!(id))
                        .is_some_and(|n| n["parentId"].as_str().unwrap_or("<root>") == area)
                })
                .collect();
            if here.is_empty() {
                continue;
            }
            for (at, id) in here.into_iter().enumerate() {
                out.insert(id.to_string(), (area.clone(), rank, at));
            }
            rank += 1;
        }
    }
    out
}

/// The parent of every node of an answer's snapshot.
fn parents(answer: &Value) -> BTreeMap<String, Option<String>> {
    answer["snapshot"]["graph"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            (
                n["id"].as_str().unwrap().to_string(),
                n["parentId"].as_str().map(String::from),
            )
        })
        .collect()
}

/// One switch, from `from` to `to`: the carried answer, and the boxes that must keep rank and order. Those are the boxes that
/// have the same rank and order in the old drawing and in a fresh layout of the target lens (computed apart from the carry).
///
/// `max_lost`: how many of that set the carried drawing may change (an explicit bound, not a share):
/// - add the awards at 300 persons: 1 (measured: one institution swaps with a neighbour, the order sweep of the continued layout
///   wins more than the 2 % margin of `stableOrder`);
/// - awards in and knows out: 0 (#1025: the ranks that merge when the `knows` edges go are read in their old order, rank by rank);
/// - a regrouping: 0, and the set is empty: the groups differ, so no box has the same parent and rank in the old and the fresh
///   drawing and there is nothing to keep (the assertion records that, it does not test a carry).
fn assert_order(
    persons: u64,
    institutions: u64,
    from: Value,
    to: Value,
    name: &str,
    max_lost: usize,
) -> Value {
    let g = graph(persons, institutions, 1);
    let before = open(&g, from);
    let fresh = open(&g, to.clone());
    let after = switch(&g, &before, to.clone());
    assert_eq!(after["ok"], json!(true), "{name}: {}", after["error"]);
    assert!(after["declined"].is_null(), "{name}: {}", after["declined"]);
    let (was, now, laid) = (boxes(&before), boxes(&after), boxes(&fresh));
    let shared: std::collections::BTreeSet<String> = was
        .keys()
        .filter(|k| now.contains_key(*k) && laid.contains_key(*k))
        .cloned()
        .collect();
    // The expected set: the same rank and order in the old drawing and in the fresh one.
    let (old_places, fresh_places) = (rank_places(&before, &shared), rank_places(&fresh, &shared));
    let expected: Vec<&String> = shared
        .iter()
        .filter(|id| old_places.get(*id).is_some() && old_places.get(*id) == fresh_places.get(*id))
        .collect();
    // Criterion 2: the carried drawing keeps rank and order of the expected set, but for `max_lost`.
    let carried_places = rank_places(&after, &shared);
    let lost: Vec<&&String> = expected
        .iter()
        .filter(|id| carried_places.get(**id) != old_places.get(**id))
        .collect();
    assert!(
        lost.len() <= max_lost,
        "{name}: {} of {} boxes that a fresh layout leaves in rank and order changed them (at most {max_lost}): {lost:?}",
        lost.len(),
        expected.len()
    );
    // The answer counts the boxes that keep rank and order: by the plans, and those that did not move, in the same parent.
    let (was_parent, now_parent) = (parents(&before), parents(&after));
    let counted: std::collections::BTreeSet<&String> = shared
        .iter()
        .filter(|id| {
            carried_places.get(*id) == old_places.get(*id)
                || (was.get(*id) == now.get(*id) && was_parent.get(*id) == now_parent.get(*id))
        })
        .collect();
    assert_eq!(
        after["keptInOrder"],
        json!(counted.len()),
        "{name}: {after}"
    );
    // The drawing is the lens's, complete and in the logical direction.
    assert_eq!(
        now.keys().collect::<Vec<_>>(),
        laid.keys().collect::<Vec<_>>(),
        "{name}"
    );
    assert_eq!(ends(&after), ends(&fresh), "{name}");
    assert_valid_drawing(&after);
    assert_eq!(after, switch(&g, &before, to), "{name}: not deterministic");
    after
}

#[test]
fn an_addition_beyond_the_append_keeps_the_ranks_and_order_of_the_boxes_a_fresh_layout_would_keep()
{
    // 300 persons: the append declines (new routes times old routes over the limit).
    let after = assert_order(
        300,
        20,
        no_awards(),
        lens(json!({})),
        "300 persons, awards added",
        1,
    );
    assert_eq!(after["carriedBy"], json!("order"), "{after}");
    // Nearly every shared box keeps rank and order (not only those a fresh layout would).
    let shared = after["keptInOrder"].as_u64().unwrap();
    assert!(shared >= 300, "{after}");
}

#[test]
fn an_addition_with_a_removal_keeps_the_ranks_and_order_of_the_boxes_a_fresh_layout_would_keep() {
    // The awards come and the `knows` edges go.
    let after = assert_order(
        100,
        10,
        no_awards(),
        lens(json!({"edgeKinds": ["knows"]})),
        "100 persons, awards in, knows out",
        0,
    );
    assert_eq!(after["carriedBy"], json!("order"), "{after}");
    // #1025: the ranks that merge are read in their old order, so the boxes of each old first rank keep their places
    // (40 of 127 before, with the old ranks interleaved by their relative places).
    assert!(after["keptInOrder"].as_u64().unwrap() >= 90, "{after}");
}

#[test]
fn a_mixed_switch_at_300_persons_keeps_the_ranks_and_order_of_the_boxes_a_fresh_layout_would_keep()
{
    let after = assert_order(
        300,
        20,
        no_awards(),
        lens(json!({"edgeKinds": ["knows"]})),
        "300 persons, awards in, knows out",
        0,
    );
    assert_eq!(after["carriedBy"], json!("order"), "{after}");
    // 173 of 376 before (#1025).
    assert!(after["keptInOrder"].as_u64().unwrap() >= 300, "{after}");
}

#[test]
fn a_regrouping_keeps_the_ranks_and_order_of_the_boxes_a_fresh_layout_would_keep() {
    let kind = json!({"grouping": [{"by": "kind"}], "render": {"strategy": "layered", "as": "containers"}});
    assert_order(
        100,
        10,
        lens(json!({})),
        kind,
        "100 persons, workplace to kind",
        0,
    );
}

#[test]
fn a_regrouping_that_leaves_no_box_in_its_group_is_drawn_as_a_fresh_request_draws_it() {
    // #1025: from kind to workplace every box changes its group, so there is no rank or order to keep: the order path cost
    // half a layout more than a fresh request at 300 persons and drew 8 % more crossings and a shared line.
    for (persons, institutions) in [(100, 10), (300, 20)] {
        let g = graph(persons, institutions, 1);
        let before = open(&g, by_kind());
        let after = switch(&g, &before, lens(json!({})));
        assert_eq!(after["ok"], json!(true), "{after}");
        assert_eq!(after["carriedBy"], json!("pins"), "{persons}");
        assert!(
            after["appendDeclined"]
                .as_str()
                .unwrap()
                .contains("no box stays in its group"),
            "{}",
            after["appendDeclined"]
        );
        assert_eq!(after["keptInOrder"], json!(0), "{persons}");
        assert_eq!(
            after["scene"],
            open(&g, lens(json!({})))["scene"],
            "{persons}"
        );
    }
}

#[test]
fn required_carry_is_refused_on_the_order_path_naming_why() {
    let g = graph(100, 10, 1);
    let before = open(&g, no_awards());
    let ask = |carry: Value| {
        call(
            json!({"op": "lens", "graph": g, "lens": lens(json!({"edgeKinds": ["knows"]})),
                   "snapshot": before["snapshot"], "revision": before["revision"],
                   "layoutVersion": before["layoutVersion"], "start": {"carry": carry}}),
        )
    };
    assert_eq!(ask(json!(true))["carriedBy"], json!("order"));
    let refused = ask(json!("required"));
    assert_eq!(refused["ok"], json!(false), "{refused}");
    let why = refused["error"].as_str().unwrap();
    assert!(
        why.contains("carry was required") && why.contains("removal"),
        "{why}"
    );
}

#[test]
fn the_order_path_leaves_no_stable_order_in_the_options_of_the_snapshot() {
    let g = graph(100, 10, 1);
    let before = open(&g, no_awards());
    let after = switch(&g, &before, lens(json!({"edgeKinds": ["knows"]})));
    assert_eq!(after["carriedBy"], json!("order"), "{after}");
    assert!(after["snapshot"]["options"].get("stableOrder").is_none());
    assert_eq!(
        after["snapshot"]["options"],
        open(&g, lens(json!({"edgeKinds": ["knows"]})))["snapshot"]["options"]
    );
}

#[test]
fn the_order_path_answers_the_same_for_any_thread_count() {
    let g = graph(100, 10, 1);
    let before = open(&g, no_awards());
    let with = |threads: u64| {
        call(
            json!({"op": "lens", "graph": g, "lens": lens(json!({"edgeKinds": ["knows"]})),
                   "snapshot": before["snapshot"], "revision": before["revision"],
                   "layoutVersion": before["layoutVersion"], "threads": threads,
                   "start": {"carry": {"tolerance": 0.0}}}),
        )
    };
    let (one, four) = (with(1), with(4));
    assert_eq!(one["carriedBy"], json!("order"), "{one}");
    assert_eq!(one, four);
}

#[test]
fn a_carry_from_an_empty_snapshot_is_refused_not_taken_for_a_layered_drawing() {
    let g = graph(30, 4, 1);
    let empty = call(json!({"op": "lens", "graph": {"nodes": [], "edges": []}, "lens": by_kind()}));
    assert_eq!(empty["ok"], json!(true), "{empty}");
    let refused = switch(&g, &empty, lens(json!({})));
    assert_eq!(refused["ok"], json!(false), "{refused}");
    assert!(
        refused["error"].as_str().unwrap().contains("start.carry"),
        "{refused}"
    );
}

fn by_kind() -> Value {
    json!({"grouping": [{"by": "kind"}], "render": {"strategy": "layered", "as": "containers"}})
}
