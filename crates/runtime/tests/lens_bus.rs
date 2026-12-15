//! #829, provisional: a lens that groups by a relation draws each group as a bus line (`render.as: "bus"`), with the members as taps
//! along it, with the layered and the organic strategy. Requests and answers go through `dispatch` and a session. The expected
//! buses (their taps: edge, box, direction), the boxes and the edges between members are those of the independent oracle
//! (`examples/lens/oracle.py` computes `examples/lens/expected.json`; the engine takes no part in it).
//!
//! Taps through boxes are #220 (an open issue of the engine's bus lines): the tests count them and report the number; they do not
//! fail on them. The lines the bus lens itself adds (the bars) never touch a box.
use arqlet_model::{Point, Rect, Snapshot};
use arqlet_runtime::dispatch;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

const PEOPLE: &str = include_str!("../../../examples/lens/people.json");
const EXPECTED: &str = include_str!("../../../examples/lens/expected.json");

const CASES: [&str; 3] = [
    "busByInstitution",
    "busByInstitutionPerGroup",
    "busByEmployee",
];

fn expected(name: &str) -> Value {
    let all: Value = serde_json::from_str(EXPECTED).unwrap();
    assert!(all.get(name).is_some(), "the oracle has no case {name}");
    all[name].clone()
}

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn request(name: &str) -> Value {
    json!({"op": "lens", "graph": serde_json::from_str::<Value>(PEOPLE).unwrap(), "lens": expected(name)["lens"].clone()})
}

fn open(name: &str) -> Value {
    let answer = call(request(name));
    assert_eq!(answer["ok"], json!(true), "{name}: {answer}");
    answer
}

fn strings(v: &Value) -> BTreeSet<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap().to_string())
        .collect()
}

/// The taps of each bus as (edge, box, toBus), by bus id, from what the oracle states.
fn want_taps(want: &Value) -> BTreeMap<String, BTreeSet<(String, String, bool)>> {
    want["groupBuses"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(bus, b)| {
            let taps = b["taps"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| {
                    (
                        t["edge"].as_str().unwrap().to_string(),
                        t["node"].as_str().unwrap().to_string(),
                        t["toBus"].as_bool().unwrap(),
                    )
                })
                .collect();
            (bus.clone(), taps)
        })
        .collect()
}

/// The taps of each bus of a layered answer, from its snapshot's graph (the lens view's buses).
fn drawn_taps(snapshot: &Snapshot) -> BTreeMap<String, BTreeSet<(String, String, bool)>> {
    snapshot
        .whole_graph()
        .buses
        .iter()
        .map(|b| {
            (
                b.id.clone(),
                b.taps
                    .iter()
                    .map(|t| (t.edge.clone(), t.node.clone(), t.to_bus))
                    .collect(),
            )
        })
        .collect()
}

fn snapshot_of(answer: &Value) -> Snapshot {
    serde_json::from_value(answer["snapshot"].clone()).unwrap()
}

fn overlaps(a: &Rect, b: &Rect) -> bool {
    a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
}

/// Whether the segment (orthogonal or not, sampled) enters the inside of the rectangle (shrunk by one unit).
fn enters(p: &Point, q: &Point, r: &Rect) -> bool {
    let inner = Rect {
        x: r.x + 1.,
        y: r.y + 1.,
        width: r.width - 2.,
        height: r.height - 2.,
    };
    (0..=40).any(|i| {
        let t = f64::from(i) / 40.;
        let (x, y) = (p.x + (q.x - p.x) * t, p.y + (q.y - p.y) * t);
        x > inner.x && x < inner.x + inner.width && y > inner.y && y < inner.y + inner.height
    })
}

/// Counts of a layered bus lens drawing: (bars over a box, taps through a box that is not the tap's own: #220).
fn hits(snapshot: &Snapshot) -> (usize, usize) {
    let rects = arqlet_layout::absolute_all(&snapshot.graph, &snapshot.boxes);
    let mut bars = 0;
    let mut through = 0;
    for (id, line) in &snapshot.bus_lines {
        bars += rects.values().filter(|r| overlaps(&line.bar, r)).count();
        let bus = snapshot
            .graph
            .buses
            .iter()
            .find(|b| &b.id == id)
            .expect("a bus line of a bus");
        for tap in &bus.taps {
            let points = &line.taps[&tap.edge];
            for w in points.windows(2) {
                through += rects
                    .iter()
                    .filter(|(n, r)| **n != tap.node && enters(&w[0], &w[1], r))
                    .count();
            }
        }
    }
    (bars, through)
}

#[test]
fn a_relation_lens_as_bus_answers_one_bus_line_per_group_with_every_member_tapped() {
    // Criterion 1 and 2 (layered): the buses and taps of the oracle, the boxes (no group boxes: the groups are the buses), the
    // edges between members with their logical direction, valid geometry, and the taps ending on their boxes.
    let mut through_total = 0;
    for name in CASES {
        let want = expected(name);
        let answer = open(name);
        assert_eq!(answer["render"]["as"], json!("bus"), "{name}");
        assert_eq!(answer["render"]["strategy"], json!("layered"), "{name}");
        let snapshot = snapshot_of(&answer);
        assert_eq!(drawn_taps(&snapshot), want_taps(&want), "{name}: taps");
        // One bus line per group, in the scene.
        let lines: BTreeSet<String> = answer["scene"]["busLines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l["id"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(
            lines,
            want["groupBuses"]
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect(),
            "{name}: bus lines"
        );
        // The groups are the buses (not boxes), and a member without a group is drawn alone.
        let boxes: BTreeSet<String> = answer["scene"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["id"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(boxes, strings(&want["boxes"]), "{name}: boxes");
        let groups: BTreeSet<String> = answer["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| g["id"].as_str().unwrap().to_string())
            .collect();
        let want_groups: BTreeSet<String> = want["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| g["id"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(groups, want_groups, "{name}: groups");
        // Edges between members: the oracle's, each from its source to its target (cycles, parallel edges, self-loops included).
        let routes: BTreeSet<(String, String, String)> = snapshot
            .graph
            .edges
            .iter()
            .map(|e| {
                (
                    e.id.clone(),
                    e.source.clone(),
                    e.target.clone().unwrap_or_default(),
                )
            })
            .collect();
        let drawn: BTreeSet<(String, String, String)> = want["edges"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| {
                (
                    e["id"].as_str().unwrap().into(),
                    e["source"].as_str().unwrap().into(),
                    e["target"].as_str().unwrap().into(),
                )
            })
            .collect();
        // A member's own edges of the grouping relation are the taps: the view's edges are the oracle's.
        assert_eq!(routes, drawn, "{name}: edges between members");
        assert!(snapshot.geometry_issues.is_empty(), "{name}");
        // Taps end on their boxes (to a point on the box's edge), and start at the bar; the bars touch no box.
        let rects = arqlet_layout::absolute_all(&snapshot.graph, &snapshot.boxes);
        for (bus, line) in &snapshot.bus_lines {
            for tap in &snapshot
                .graph
                .buses
                .iter()
                .find(|b| &b.id == bus)
                .unwrap()
                .taps
            {
                let points = &line.taps[&tap.edge];
                let end = if tap.to_bus {
                    points.first().unwrap()
                } else {
                    points.last().unwrap()
                };
                let r = &rects[&tap.node];
                assert!(
                    end.x >= r.x - 1.
                        && end.x <= r.x + r.width + 1.
                        && end.y >= r.y - 1.
                        && end.y <= r.y + r.height + 1.,
                    "{name}: the tap {} does not end on {}",
                    tap.edge,
                    tap.node
                );
            }
        }
        let (bars, through) = hits(&snapshot);
        assert_eq!(bars, 0, "{name}: a bar over a box");
        through_total += through;
        eprintln!("{name}: taps through a box (#220): {through}");
    }
    eprintln!("taps through boxes in all cases: {through_total}");
}

#[test]
fn a_member_of_several_groups_is_one_box_with_a_tap_per_bus_or_a_box_per_group() {
    // p1 works at i1 and i2 (and p5 at i1 and the odd institute): by default one box and two taps; `perGroup` a reference box on
    // each further bus.
    let once = open("busByInstitution");
    let taps: Vec<(String, String)> = drawn_taps(&snapshot_of(&once))
        .into_iter()
        .flat_map(|(bus, t)| t.into_iter().map(move |(e, n, _)| (bus.clone(), n + &e)))
        .filter(|(_, n)| n.starts_with("p1"))
        .collect();
    assert_eq!(taps.len(), 2, "{taps:?}");
    assert!(once["references"].as_array().unwrap().is_empty());
    let per = open("busByInstitutionPerGroup");
    let refs: BTreeSet<String> = per["references"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        refs,
        strings(&expected("busByInstitutionPerGroup")["boxes"])
            .into_iter()
            .filter(|b| b.starts_with("ref:"))
            .collect()
    );
    let bad = {
        let mut r = request("busByInstitution");
        r["lens"]["render"]["members"] = json!("sometimes");
        call(r)
    };
    assert_eq!(bad["ok"], json!(false));
    assert!(bad["error"].as_str().unwrap().contains("once or perGroup"));
}

#[test]
fn the_organic_strategy_draws_the_groups_as_bus_lines_too() {
    // Criterion 3: the organic rendering answers the overview, with one bus line per group and the same members.
    let want = expected("organicBusByInstitution");
    let answer = open("organicBusByInstitution");
    assert_eq!(answer["render"]["strategy"], json!("organic"));
    assert_eq!(answer["render"]["as"], json!("bus"));
    let overview = &answer["overview"];
    let ids: Vec<String> = overview["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap().to_string())
        .collect();
    // One line per group (the line's node is the bus), and the boxes it taps are the oracle's.
    let drawn: BTreeMap<String, BTreeSet<String>> = overview["busLines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            let at = |i: &Value| ids[i.as_u64().unwrap() as usize].clone();
            (
                at(&l["node"]),
                l["taps"].as_array().unwrap().iter().map(at).collect(),
            )
        })
        .collect();
    let wanted: BTreeMap<String, BTreeSet<String>> = want_taps(&want)
        .into_iter()
        .map(|(bus, taps)| (bus, taps.into_iter().map(|(_, node, _)| node).collect()))
        .collect();
    assert_eq!(drawn, wanted);
    for member in strings(&want["boxes"]) {
        assert!(ids.contains(&member), "{member}");
    }
}

#[test]
fn a_bus_lens_refuses_what_it_cannot_draw_naming_why() {
    let mut r = request("busByInstitution");
    r["lens"]["grouping"] = json!([{"by": "kind"}]);
    let e = call(r);
    assert!(e["error"].as_str().unwrap().contains("by relation"), "{e}");
    let mut r = request("busByInstitution");
    r["lens"]["render"]["strategy"] = json!("pack");
    let e = call(r);
    assert!(
        e["error"]
            .as_str()
            .unwrap()
            .contains("layered and the organic"),
        "{e}"
    );
    // A group is not a container: nothing to toggle.
    let mut r = request("busByInstitution");
    let opened = call(r.clone());
    r = json!({"op": "lens", "snapshot": opened["snapshot"], "toggle": "i1"});
    assert_eq!(call(r)["ok"], json!(false));
}

#[test]
fn a_session_serves_a_bus_lens_and_switches_to_and_from_containers() {
    let mut session = EngineSession::new();
    let mut run =
        |v: Value| -> Value { serde_json::from_str(&session.run(&v.to_string())).unwrap() };
    let imported = run(
        json!({"op": "import", "graph": serde_json::from_str::<Value>(PEOPLE).unwrap(), "limit": 100, "layout": "defer"}),
    );
    assert_eq!(imported["ok"], json!(true), "{imported}");
    let bus = run(json!({"op": "lens", "lens": expected("busByInstitution")["lens"].clone()}));
    assert_eq!(bus["ok"], json!(true), "{bus}");
    assert_eq!(bus["render"]["as"], json!("bus"));
    let containers = run(json!({"op": "lens", "lens": expected("byInstitution")["lens"].clone()}));
    assert_eq!(containers["render"]["as"], json!("containers"));
    assert!(containers["lensVersion"].as_u64() > bus["lensVersion"].as_u64());
    let again = run(json!({"op": "lens", "lens": expected("busByInstitution")["lens"].clone()}));
    assert_eq!(again["scene"]["busLines"], bus["scene"]["busLines"]);
}

/// #829 part 2: the overview's `busRelation` makes the buses of a relation its top level. Same oracle cases as the lens, drawn by the
/// overview operation: one bus line per bus (its node is the bus), the boxes it taps, edges between members as links, and no bar
/// over a box.
fn bus_overview(name: &str) -> (Value, Value) {
    let want = expected(name);
    let step = &want["lens"]["grouping"][0]["by"];
    let mut bus = json!({"relation": step["relation"], "container": step["container"]});
    if let Some(m) = want["lens"]["render"].get("members") {
        bus["members"] = m.clone();
    }
    let answer = call(
        json!({"op": "overview", "graph": serde_json::from_str::<Value>(PEOPLE).unwrap(), "busRelation": bus}),
    );
    assert_eq!(answer["ok"], json!(true), "{name}: {answer}");
    (want, answer["overview"].clone())
}

#[test]
fn the_overview_draws_a_bus_relation_as_its_top_level() {
    for name in [
        "overviewBusByInstitution",
        "overviewBusPerGroup",
        "overviewBusByEmployee",
    ] {
        let (want, overview) = bus_overview(name);
        let ids: Vec<String> = overview["ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s.as_str().unwrap().to_string())
            .collect();
        let at = |i: &Value| ids[i.as_u64().unwrap() as usize].clone();
        let lines = overview["busLines"].as_array().unwrap();
        let drawn: BTreeMap<String, BTreeSet<String>> = lines
            .iter()
            .map(|l| {
                (
                    at(&l["node"]),
                    l["taps"].as_array().unwrap().iter().map(at).collect(),
                )
            })
            .collect();
        let wanted: BTreeMap<String, BTreeSet<String>> = want_taps(&want)
            .into_iter()
            .map(|(bus, taps)| (bus, taps.into_iter().map(|(_, node, _)| node).collect()))
            .collect();
        assert_eq!(drawn, wanted, "{name}: buses and taps");
        // The top level is the buses and the members: no clusters.
        let all: BTreeSet<String> = ids.iter().cloned().collect();
        let mut should = strings(&want["boxes"]);
        should.extend(wanted.keys().cloned());
        assert_eq!(all, should, "{name}: boxes");
        assert!(
            overview["parent"]
                .as_array()
                .unwrap()
                .iter()
                .all(|p| p.as_i64().unwrap() < 0),
            "{name}: no containers"
        );
        // Edges between members: a link for each pair the oracle's edges join (any direction); self-loops join nothing.
        let index = |id: &str| ids.iter().position(|i| i == id).unwrap();
        let links: BTreeSet<(usize, usize)> = overview["links"]
            .as_array()
            .unwrap()
            .chunks(3)
            .map(|t| {
                let (a, b) = (
                    t[0].as_f64().unwrap() as usize,
                    t[1].as_f64().unwrap() as usize,
                );
                (a.min(b), a.max(b))
            })
            .collect();
        for e in want["edges"].as_array().unwrap() {
            let (s, t) = (
                index(e["source"].as_str().unwrap()),
                index(e["target"].as_str().unwrap()),
            );
            if s != t {
                assert!(links.contains(&(s.min(t), s.max(t))), "{name}: edge {e}");
            }
        }
        // A bar touches no box: every box that is not on the bus is farther from the bar than its radius.
        let (x, y) = (&overview["x"], &overview["y"]);
        let num = |a: &Value, i: usize| a[i].as_f64().unwrap();
        for l in lines {
            let (x1, y1, x2, y2) = (
                l["x1"].as_f64().unwrap(),
                l["y1"].as_f64().unwrap(),
                l["x2"].as_f64().unwrap(),
                l["y2"].as_f64().unwrap(),
            );
            let on_bus: BTreeSet<usize> = l["taps"]
                .as_array()
                .unwrap()
                .iter()
                .chain([&l["node"]])
                .map(|i| i.as_u64().unwrap() as usize)
                .collect();
            // The box of a leaf is 40 by 24 (the overview's default `leafShape: box`), centred on the node.
            for i in (0..ids.len()).filter(|i| !on_bus.contains(i)) {
                let inside = (0..=200).any(|k| {
                    let t = f64::from(k) / 200.;
                    let (px, py) = (x1 + t * (x2 - x1), y1 + t * (y2 - y1));
                    (px - num(x, i)).abs() < 20. && (py - num(y, i)).abs() < 12.
                });
                assert!(
                    !inside,
                    "{name}: the bar of {} runs through the box {}",
                    ids[l["node"].as_u64().unwrap() as usize],
                    ids[i]
                );
            }
        }
    }
}

#[test]
fn the_overview_without_busrelation_is_as_it_was_and_bad_ones_are_refused() {
    let graph: Value = serde_json::from_str(PEOPLE).unwrap();
    let plain = call(json!({"op": "overview", "graph": graph}));
    let null = call(json!({"op": "overview", "graph": graph, "busRelation": null}));
    assert_eq!(plain, null);
    for (bus, why) in [
        (
            json!({"relation": "worksAt", "members": "twice"}),
            "once or perGroup",
        ),
        (json!({"relation": "nope"}), "no edge of the relation kind"),
        (json!({"relation": "worksAt", "x": 1}), "has the key x"),
    ] {
        let e = call(json!({"op": "overview", "graph": graph, "busRelation": bus}));
        assert_eq!(e["ok"], json!(false), "{e}");
        assert!(e["error"].as_str().unwrap().contains(why), "{e}");
    }
    let e = call(
        json!({"op": "overview", "graph": graph, "busRelation": {"relation": "worksAt"}, "options": {"groups": {"p1": [[{"id": "g", "label": "g"}]]}}}),
    );
    assert!(e["error"].as_str().unwrap().contains("groups"), "{e}");
}
