//! #726 (ADR 0055 amendment "organic and pack drawn as containers", provisional): `render: {strategy: "organic" | "pack", as:
//! "scene"}` draws a lens as containers with a scene (routes included), as the layered rendering does. Requests and answers go
//! through `dispatch` and a session. The expected members, groups, references and edges are the independent oracle's
//! (`examples/lens/oracle.py`, `expected.json`) and the same lens drawn layered; the engine takes no part in either. The pack and
//! organic rendering without `as: "scene"` is the overview, unchanged (`lens_renderings`).
use crate::lens_render::{assert_resolved_like_the_oracle, expected, nodes, people};
use arqlet_runtime::dispatch;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

const CASES: [&str; 4] = [
    "byInstitution",
    "byKindThenInstitution",
    "byInstitutionAll",
    "selfRelation",
];
const SCENE: [&str; 2] = ["organic", "pack"];

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn request(name: &str, render: Value) -> Value {
    let mut lens = expected(name)["lens"].clone();
    lens["render"] = render;
    json!({"op": "lens", "graph": people(), "lens": lens})
}

fn scene_render(strategy: &str) -> Value {
    json!({"strategy": strategy, "as": "scene"})
}

fn open(name: &str, render: Value) -> Value {
    let answer = call(request(name, render));
    assert_eq!(answer["ok"], json!(true), "{name}: {answer}");
    answer
}

fn refusal(request: Value) -> String {
    let answer = call(request);
    assert_eq!(answer["ok"], json!(false), "{answer}");
    answer["error"].as_str().unwrap().to_string()
}

type Rect = (f64, f64, f64, f64);

fn rect_of(n: &Value) -> Rect {
    let f = |k: &str| n["bounds"][k].as_f64().unwrap();
    (f("x"), f("y"), f("width"), f("height"))
}

fn inside(r: Rect, outer: Rect) -> bool {
    let e = 1e-6;
    r.0 >= outer.0 - e
        && r.1 >= outer.1 - e
        && r.0 + r.2 <= outer.0 + outer.2 + e
        && r.1 + r.3 <= outer.1 + outer.3 + e
}

fn overlap(a: Rect, b: Rect) -> bool {
    let e = 1e-6;
    a.0 < b.0 + b.2 - e && b.0 < a.0 + a.2 - e && a.1 < b.1 + b.3 - e && b.1 < a.1 + a.3 - e
}

/// Whether the segment crosses the interior of the rectangle (orthogonal or oblique: sampled by clipping).
fn hits(p: (f64, f64), q: (f64, f64), r: Rect) -> bool {
    let (mut t0, mut t1) = (0f64, 1f64);
    let d = (q.0 - p.0, q.1 - p.1);
    let shrink = 1e-3;
    let lo = (r.0 + shrink, r.1 + shrink);
    let hi = (r.0 + r.2 - shrink, r.1 + r.3 - shrink);
    for (p0, dd, l, h) in [(p.0, d.0, lo.0, hi.0), (p.1, d.1, lo.1, hi.1)] {
        if dd.abs() < 1e-12 {
            if p0 <= l || p0 >= h {
                return false;
            }
        } else {
            let (a, b) = ((l - p0) / dd, (h - p0) / dd);
            let (a, b) = if a < b { (a, b) } else { (b, a) };
            t0 = t0.max(a);
            t1 = t1.min(b);
            if t0 >= t1 {
                return false;
            }
        }
    }
    true
}

/// Valid geometry of a scene: children inside their parent, no two boxes that are not nested overlap, no route crosses a leaf that
/// is neither an end of it nor inside an end.
fn assert_valid_geometry(answer: &Value, label: &str) {
    let all = nodes(answer);
    let rect: BTreeMap<&str, Rect> = all
        .iter()
        .map(|n| (n["id"].as_str().unwrap(), rect_of(n)))
        .collect();
    let parent: BTreeMap<&str, Option<&str>> = all
        .iter()
        .map(|n| (n["id"].as_str().unwrap(), n["parentId"].as_str()))
        .collect();
    let ancestors = |id: &str| {
        let mut out = vec![];
        let mut at = parent[id];
        while let Some(p) = at {
            out.push(p);
            at = parent[p];
        }
        out
    };
    for (id, p) in &parent {
        if let Some(p) = p {
            assert!(inside(rect[id], rect[p]), "{label}: {id} lies in {p}");
        }
    }
    let ids: Vec<&str> = rect.keys().copied().collect();
    for (i, a) in ids.iter().enumerate() {
        for b in &ids[i + 1..] {
            let nested = ancestors(a).contains(b) || ancestors(b).contains(a);
            assert!(
                nested || !overlap(rect[a], rect[b]),
                "{label}: {a} and {b} overlap"
            );
        }
    }
    let leaves: Vec<&str> = all
        .iter()
        .filter(|n| n["container"] == json!(false))
        .map(|n| n["id"].as_str().unwrap())
        .collect();
    for route in answer["scene"]["routes"].as_array().unwrap() {
        let (s, t) = (
            route["source"].as_str().unwrap(),
            route["target"].as_str().unwrap(),
        );
        let points: Vec<(f64, f64)> = route["points"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap()))
            .collect();
        assert!(points.len() >= 2, "{label}: route {route} has points");
        for leaf in &leaves {
            let ends_it = [s, t]
                .iter()
                .any(|e| e == leaf || ancestors(leaf).contains(e));
            if ends_it {
                continue;
            }
            for w in points.windows(2) {
                assert!(
                    !hits(w[0], w[1], rect[leaf]),
                    "{label}: route {s} -> {t} crosses {leaf}"
                );
            }
        }
    }
    assert_eq!(
        answer["snapshot"]["geometryIssues"]
            .as_array()
            .map_or(0, Vec::len),
        0,
        "{label}: geometry issues"
    );
}

fn shape(answer: &Value) -> BTreeMap<String, (Option<String>, bool, String)> {
    nodes(answer)
        .iter()
        .map(|n| {
            (
                n["id"].as_str().unwrap().to_string(),
                (
                    n["parentId"].as_str().map(String::from),
                    n["container"].as_bool().unwrap(),
                    n["label"].as_str().unwrap_or("").to_string(),
                ),
            )
        })
        .collect()
}

#[test]
fn organic_and_pack_scenes_draw_the_oracles_members_groups_and_edges_with_valid_geometry() {
    for name in CASES {
        let layered = open(name, json!({"strategy": "layered", "as": "containers"}));
        for strategy in SCENE {
            let label = format!("{name} {strategy}");
            let answer = open(name, scene_render(strategy));
            // The members, groups, references and the edges between boxes (direction and counts) are the oracle's.
            assert_resolved_like_the_oracle(&answer, name);
            // The same boxes as the layered rendering: every member once, in its group's container.
            assert_eq!(shape(&answer), shape(&layered), "{label}");
            assert_eq!(answer["groups"], layered["groups"], "{label}");
            assert_eq!(answer["references"], layered["references"], "{label}");
            assert_eq!(answer["dropped"], layered["dropped"], "{label}");
            assert_eq!(answer["render"]["strategy"], json!(strategy));
            assert_eq!(answer["render"]["as"], json!("scene"));
            assert_eq!(answer["render"]["form"], json!("scene"));
            assert!(answer.get("overview").is_none(), "{label}: a scene");
            assert_valid_geometry(&answer, &label);
            // The strategy's own placement ran: organic sets the method and the strategy of every area, pack the component packing.
            let options = &answer["snapshot"]["options"];
            if strategy == "organic" {
                assert_eq!(options["organicMethod"], json!("constructive"), "{label}");
                assert_eq!(
                    answer["snapshot"]["graph"]["defaultStrategy"],
                    json!("organic")
                );
                assert_ne!(
                    answer["scene"], layered["scene"],
                    "{label}: not the layered drawing"
                );
            } else {
                assert!(options["packComponents"].is_object(), "{label}");
            }
        }
    }
}

#[test]
fn an_edge_of_the_lens_is_drawn_once_in_its_logical_direction_with_loops_and_parallel_edges() {
    // `byInstitutionAll` keeps every node: the oracle has parallel edges (k1, k3) and a pair of opposite ones.
    for strategy in SCENE {
        let answer = open("byInstitutionAll", scene_render(strategy));
        let want = expected("byInstitutionAll");
        let total: u64 = want["open"]["edges"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["weight"].as_u64().unwrap())
            .sum();
        let routes = answer["scene"]["routes"].as_array().unwrap();
        let drawn: u64 = routes
            .iter()
            .map(|r| r["weight"].as_u64().unwrap_or(1) + r["backWeight"].as_u64().unwrap_or(0))
            .sum();
        assert_eq!(drawn, total, "{strategy}: every edge is drawn once");
        assert!(total >= 8, "the lens has edges to check");
    }
}

#[test]
fn the_same_request_twice_and_any_thread_count_give_one_answer() {
    for strategy in SCENE {
        for name in ["byInstitutionAll", "byKindThenInstitution"] {
            let one = open(name, scene_render(strategy));
            assert_eq!(open(name, scene_render(strategy)), one, "{strategy} {name}");
            for threads in [1, 4] {
                let mut r = request(name, scene_render(strategy));
                r["threads"] = json!(threads);
                assert_eq!(call(r), one, "{strategy} {name} with {threads} threads");
            }
        }
    }
}

#[test]
fn what_needs_a_layered_drawing_is_refused_with_the_reason() {
    for strategy in SCENE {
        // Statelessly: a toggle and containers on a scene lens.
        let mut r = request("byInstitution", scene_render(strategy));
        r["toggle"] = json!("i1");
        let e = refusal(r);
        assert!(
            e.contains("toggle") && e.contains(strategy) && e.contains("layered"),
            "{e}"
        );
        let mut r = request("byInstitution", scene_render(strategy));
        r["containers"] = json!("all");
        r["to"] = json!("collapsed");
        assert!(refusal(r).contains(strategy));
        // The snapshot of a scene lens is not toggled either.
        let opened = open("byInstitution", scene_render(strategy));
        let e =
            refusal(json!({"op": "lens", "snapshot": opened["snapshot"].clone(), "toggle": "i1"}));
        assert!(e.contains("toggle") && e.contains("layered"), "{e}");
        // In a session, and the view stays as it was.
        let mut session = EngineSession::new();
        let mut lens = expected("byInstitution")["lens"].clone();
        lens["render"] = scene_render(strategy);
        let first = run(
            &mut session,
            json!({"op": "import", "graph": people(), "limit": 100, "layout": "defer"}),
        );
        assert_eq!(first["ok"], json!(true), "{first}");
        let opened = run(&mut session, json!({"op": "lens", "lens": lens.clone()}));
        assert_eq!(opened["ok"], json!(true), "{opened}");
        let e = run(&mut session, json!({"op": "lens", "toggle": "i1"}));
        assert_eq!(e["ok"], json!(false));
        assert!(e["error"].as_str().unwrap().contains(strategy), "{e}");
        let again = run(&mut session, json!({"op": "lens", "lens": lens.clone()}));
        assert_eq!(again["scene"], opened["scene"]);
        // Places are not carried to or from a scene of another strategy (#749).
        let e = run(
            &mut session,
            json!({"op": "lens", "start": {"carry": true}, "lens": {
                "grouping": lens["grouping"].clone(), "filter": lens["filter"].clone(),
                "render": {"strategy": "layered", "as": "containers"}}}),
        );
        assert_eq!(e["ok"], json!(false), "{e}");
        assert!(e["error"].as_str().unwrap().contains("start.carry"), "{e}");
    }
    // The layered rendering is drawn as containers or lanes, and lanes are its own.
    let e = refusal(request(
        "byInstitution",
        json!({"strategy": "layered", "as": "scene"}),
    ));
    assert!(e.contains("layered") && e.contains("scene"), "{e}");
    let e = refusal(request(
        "byInstitution",
        json!({"strategy": "pack", "as": "lanes"}),
    ));
    assert!(e.contains("pack") && e.contains("lanes"), "{e}");
    // Options of the layered rendering are refused with a scene.
    let e = refusal(request(
        "byInstitution",
        json!({"strategy": "organic", "as": "scene", "busStyle": "bar"}),
    ));
    assert!(e.contains("busStyle") && e.contains("organic"), "{e}");
}

fn run(session: &mut EngineSession, request: Value) -> Value {
    serde_json::from_str(&session.run(&request.to_string())).unwrap()
}

#[test]
fn switching_layered_organic_pack_layered_in_a_session_is_a_fresh_drawing_each_time() {
    let lens = expected("byInstitution")["lens"].clone();
    let with = |render: Value| {
        let mut l = lens.clone();
        l["render"] = render;
        json!({"op": "lens", "lens": l})
    };
    let layered = json!({"strategy": "layered", "as": "containers"});
    let mut session = EngineSession::new();
    let first = run(
        &mut session,
        json!({"op": "import", "graph": people(), "limit": 100, "layout": "defer"}),
    );
    assert_eq!(first["ok"], json!(true), "{first}");
    let a = run(&mut session, with(layered.clone()));
    let organic = run(&mut session, with(scene_render("organic")));
    let pack = run(&mut session, with(scene_render("pack")));
    let again = run(&mut session, with(layered));
    for answer in [&a, &organic, &pack, &again] {
        assert_eq!(answer["ok"], json!(true), "{answer}");
        assert_eq!(answer["groups"], a["groups"]);
        assert_eq!(answer["references"], a["references"]);
        assert_eq!(shape(answer), shape(&a));
    }
    assert_eq!(again["scene"], a["scene"]);
    let versions: Vec<u64> = [&a, &organic, &pack, &again]
        .iter()
        .map(|x| x["lensVersion"].as_u64().unwrap())
        .collect();
    assert!(versions.windows(2).all(|w| w[0] < w[1]), "{versions:?}");
    // Each equals a fresh stateless request.
    assert_eq!(
        organic["scene"],
        open("byInstitution", scene_render("organic"))["scene"]
    );
    assert_eq!(
        pack["scene"],
        open("byInstitution", scene_render("pack"))["scene"]
    );
}

#[test]
fn without_as_scene_pack_and_organic_stay_the_overview() {
    let names: BTreeSet<&str> = ["pack", "organic"].into();
    for strategy in names {
        let answer = open("byInstitution", json!({"strategy": strategy}));
        assert!(answer.get("overview").is_some() && answer.get("scene").is_none());
        assert_eq!(answer["render"]["form"], json!("pack"));
    }
}

fn snapshot_of(answer: &Value) -> Value {
    answer["snapshot"].clone()
}

#[test]
fn a_scene_snapshot_carries_an_explicit_marker_and_the_answer_reports_the_forced_options() {
    for strategy in SCENE {
        let answer = open("byInstitution", scene_render(strategy));
        // The marker is serialized on the snapshot's options; the answer's `render` names what was forced.
        assert_eq!(answer["snapshot"]["options"]["lensScene"], json!(strategy));
        if strategy == "organic" {
            assert_eq!(answer["render"]["method"], json!("constructive"));
            assert_eq!(answer["render"]["defaultStrategy"], json!("organic"));
        } else {
            assert_eq!(answer["render"]["packComponents"], json!({}));
        }
    }
    // Defaults stay byte for byte: no marker on a layered snapshot, nor on an overview answer.
    let layered = open(
        "byInstitution",
        json!({"strategy": "layered", "as": "containers"}),
    );
    assert!(layered["snapshot"]["options"].get("lensScene").is_none());
    assert!(layered["render"].get("packComponents").is_none());
}

#[test]
fn start_carry_from_a_stateless_scene_snapshot_is_refused_and_never_relabels_it_layered() {
    for strategy in SCENE {
        let opened = open("byInstitution", scene_render(strategy));
        let lens = expected("byInstitution")["lens"].clone();
        for render in [
            json!({"strategy": "layered", "as": "containers"}),
            scene_render(strategy),
        ] {
            let mut next = lens.clone();
            next["render"] = render;
            let e = refusal(json!({"op": "lens", "graph": people(), "lens": next,
                "snapshot": snapshot_of(&opened), "start": {"carry": true}}));
            assert!(e.contains("start.carry") && e.contains(strategy), "{e}");
        }
        // Without carry the switch is a fresh drawing of the requested lens.
        let mut next = lens.clone();
        next["render"] = json!({"strategy": "layered", "as": "containers"});
        let fresh = call(json!({"op": "lens", "graph": people(), "lens": next,
            "snapshot": snapshot_of(&opened)}));
        assert_eq!(fresh["ok"], json!(true), "{fresh}");
        assert!(fresh["snapshot"]["options"].get("lensScene").is_none());
    }
}

#[test]
fn the_generic_operations_on_a_scene_snapshot_keep_it_a_scene_or_are_refused() {
    for strategy in SCENE {
        let opened = open("byInstitution", scene_render(strategy));
        let snapshot = snapshot_of(&opened);
        // A generic toggle and configure re-lay the drawing out with the snapshot's own options and graph, which hold the
        // strategy that was forced: the result is still that scene, with the marker, and has no geometry issue.
        for request in [
            json!({"op": "toggle", "snapshot": snapshot.clone(), "nodeId": "i1", "expectedRevision": snapshot["revision"], "expectedLayoutVersion": snapshot["layoutVersion"]}),
            json!({"op": "configure", "snapshot": snapshot.clone(), "options": {"nodeSpacing": 30}, "expectedRevision": snapshot["revision"], "expectedLayoutVersion": snapshot["layoutVersion"]}),
            json!({"op": "refine", "snapshot": snapshot.clone(), "expectedRevision": snapshot["revision"], "expectedLayoutVersion": snapshot["layoutVersion"]}),
            json!({"op": "settle", "snapshot": snapshot.clone(), "expectedRevision": snapshot["revision"], "expectedLayoutVersion": snapshot["layoutVersion"]}),
            json!({"op": "pin", "snapshot": snapshot.clone(), "nodeId": "p1", "expectedRevision": snapshot["revision"], "expectedLayoutVersion": snapshot["layoutVersion"]}),
            json!({"op": "routing", "snapshot": snapshot.clone(), "routing": "orthogonal", "expectedRevision": snapshot["revision"], "expectedLayoutVersion": snapshot["layoutVersion"]}),
        ] {
            let answer = call(request.clone());
            if answer["ok"] == json!(true) {
                let after = answer.get("snapshot").unwrap_or(&answer);
                assert_eq!(after["options"]["lensScene"], json!(strategy), "{request}");
                if strategy == "organic" {
                    assert_eq!(after["graph"]["defaultStrategy"], json!("organic"));
                } else {
                    assert!(after["options"]["packComponents"].is_object());
                }
                assert_eq!(after["geometryIssues"].as_array().map_or(0, Vec::len), 0);
            } else {
                assert!(
                    answer["error"].as_str().unwrap().contains("scene"),
                    "{answer}"
                );
            }
        }
    }
}

#[test]
fn every_edge_keeps_its_logical_direction_with_loops_parallel_and_opposite_edges() {
    // Direction checked on its own: each directed pair of the oracle (with its count) is a route in that direction, and a route
    // of one edge runs from the edge's source box to its target box, never reversed.
    for strategy in SCENE {
        let answer = open("byInstitutionAll", scene_render(strategy));
        let want = expected("byInstitutionAll");
        let mut drawn: BTreeMap<(String, String), u64> = BTreeMap::new();
        for r in answer["scene"]["routes"].as_array().unwrap() {
            let (s, t) = (
                r["source"].as_str().unwrap().to_string(),
                r["target"].as_str().unwrap().to_string(),
            );
            *drawn.entry((s.clone(), t.clone())).or_default() += r["weight"].as_u64().unwrap_or(1);
            if let Some(back) = r["backWeight"].as_u64().filter(|b| *b > 0) {
                *drawn.entry((t, s)).or_default() += back;
            }
        }
        let oracle: BTreeMap<(String, String), u64> = want["open"]["edges"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| {
                (
                    (
                        e["source"].as_str().unwrap().into(),
                        e["target"].as_str().unwrap().into(),
                    ),
                    e["weight"].as_u64().unwrap(),
                )
            })
            .collect();
        assert_eq!(drawn, oracle, "{strategy}: directed pairs and counts");
        // The loops p3 -> p3 and p4 -> p4, the parallel p1 -> p2 (two edges) and its opposite p2 -> p1 are all there.
        for pair in [("p3", "p3"), ("p4", "p4"), ("p1", "p2"), ("p2", "p1")] {
            assert!(
                drawn.contains_key(&(pair.0.into(), pair.1.into())),
                "{strategy}: {pair:?}"
            );
        }
        assert_eq!(drawn[&("p1".into(), "p2".into())], 2);
        // A route that stands for one edge carries that edge's id and ends at that edge's own ends.
        let graph = people();
        // (an edge without a target is unresolved and drawn by no rendering)
        let edges: BTreeMap<&str, (&str, &str)> = graph["edges"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|e| {
                Some((
                    e["id"].as_str()?,
                    (e["source"].as_str()?, e["target"].as_str()?),
                ))
            })
            .collect();
        for r in answer["scene"]["routes"].as_array().unwrap() {
            if let Some(&(s, t)) = edges.get(r["id"].as_str().unwrap()) {
                if r["weight"].as_u64().unwrap_or(1) == 1 && r["backWeight"].is_null() {
                    assert_eq!(
                        (r["source"].as_str().unwrap(), r["target"].as_str().unwrap()),
                        (s, t),
                        "{}",
                        r["id"]
                    );
                }
            }
        }
    }
}

#[test]
fn a_refusal_leaves_the_stored_session_view_as_it_was() {
    for strategy in SCENE {
        let mut session = EngineSession::new();
        let first = run(
            &mut session,
            json!({"op": "import", "graph": people(), "limit": 100, "layout": "defer"}),
        );
        assert_eq!(first["ok"], json!(true), "{first}");
        let mut lens = expected("byInstitution")["lens"].clone();
        lens["render"] = scene_render(strategy);
        let opened = run(&mut session, json!({"op": "lens", "lens": lens.clone()}));
        assert_eq!(opened["ok"], json!(true), "{opened}");
        let memory = run(&mut session, json!({"op": "memory"}));
        let refusals = [
            json!({"op": "lens", "toggle": "i1"}),
            json!({"op": "lens", "containers": "all", "to": "collapsed"}),
            json!({"op": "lens", "start": {"carry": "required"}, "lens": {
                "grouping": lens["grouping"].clone(), "filter": lens["filter"].clone(),
                "render": {"strategy": "layered", "as": "containers"}}}),
            json!({"op": "lens", "lens": {"grouping": lens["grouping"].clone(),
                "render": {"strategy": "layered", "as": "scene"}}}),
        ];
        for request in refusals {
            let e = run(&mut session, request.clone());
            assert_eq!(e["ok"], json!(false), "{request}: {e}");
            // The view, its versions and its drawing are as they were.
            let again = run(&mut session, json!({"op": "lens", "lens": lens.clone()}));
            assert_eq!(again["ok"], json!(true), "{again}");
            assert_eq!(again["scene"], opened["scene"], "{request}");
            assert_eq!(again["lensVersion"], opened["lensVersion"], "{request}");
            assert_eq!(again["layoutVersion"], opened["layoutVersion"], "{request}");
            assert_eq!(again["render"], opened["render"], "{request}");
        }
        assert_eq!(
            run(&mut session, json!({"op": "memory"}))["parts"]["lensViews"],
            memory["parts"]["lensViews"]
        );
    }
}
