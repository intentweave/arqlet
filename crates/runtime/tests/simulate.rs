//! Acceptance of the operation `simulate` (ADR 0060, #888; provisional): the force simulation of a flat view, stepped by the
//! host. The requests go through the session (`EngineSession::run_value`), the answers are frames (positions only), and the
//! refusals name what is wrong. Written before the code.

use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

const N: usize = 30;

/// A connected organic view of 30 nodes: a ring, chords, a cycle back, a self-loop and two parallel edges.
fn graph() -> Value {
    let nodes: Vec<Value> = (0..N)
        .map(|i| json!({"id": format!("n{i:02}"), "kind": "fn", "label": format!("n{i:02}")}))
        .collect();
    let mut pairs: Vec<(usize, usize)> = (0..N).map(|i| (i, (i + 1) % N)).collect();
    pairs.extend([(0, 15), (3, 20), (7, 7), (1, 2), (1, 2), (9, 4)]);
    let edges: Vec<Value> = pairs
        .iter()
        .enumerate()
        .map(|(k, (a, b))| {
            json!({"id": format!("e{k}"), "kind": "calls", "source": format!("n{a:02}"), "target": format!("n{b:02}")})
        })
        .collect();
    json!({"nodes": nodes, "edges": edges, "defaultStrategy": "organic"})
}

fn session() -> EngineSession {
    let mut s = EngineSession::new();
    let answer =
        s.run_value(&json!({"op": "import", "graph": graph(), "limit": 100, "scene": false}));
    assert_eq!(answer["ok"], true, "{answer}");
    s
}

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], true, "{answer}");
    answer
}

fn refused(answer: Value, error: &str) -> Value {
    assert_eq!(answer["ok"], false, "{answer}");
    assert_eq!(answer["error"], error, "{answer}");
    answer
}

fn start(s: &mut EngineSession) -> Value {
    ok(s.run_value(&json!({"op": "simulate", "action": "start"})))
}

fn step(s: &mut EngineSession, id: &Value, steps: u64) -> Value {
    s.run_value(&json!({"op": "simulate", "action": "step", "id": id, "steps": steps}))
}

fn column(frame: &Value, key: &str) -> Vec<f64> {
    frame[key]
        .as_array()
        .unwrap_or_else(|| panic!("no column {key}: {frame}"))
        .iter()
        .map(|c| c.as_f64().unwrap())
        .collect()
}

fn export(s: &mut EngineSession) -> Value {
    ok(s.run_value(&json!({"op": "export"})))["snapshot"].clone()
}

#[test]
fn start_answers_the_first_frame_and_step_answers_the_next() {
    let mut s = session();
    let snapshot = export(&mut s);
    let frame = start(&mut s);
    assert_eq!(frame["op"], "simulate");
    assert_eq!(
        (frame["step"].as_u64(), frame["alpha"].as_f64()),
        (Some(0), Some(1.))
    );
    assert_eq!(frame["state"], "running");
    assert_eq!(frame["revision"], snapshot["revision"]);
    assert_eq!(frame["layoutVersion"], snapshot["layoutVersion"]);
    assert_eq!(frame["ids"].as_array().unwrap().len(), N);
    let boxes: Vec<&String> = snapshot["boxes"].as_object().unwrap().keys().collect();
    let ids: Vec<&str> = frame["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i.as_str().unwrap())
        .collect();
    assert_eq!(ids, boxes, "the frame's order is the snapshot's box order");
    assert_eq!(
        (column(&frame, "x").len(), column(&frame, "y").len()),
        (N, N)
    );
    assert!(frame.get("z").is_none());
    let id = frame["id"].clone();
    let next = ok(step(&mut s, &id, 5));
    assert_eq!(next["step"], 5);
    assert!(next["alpha"].as_f64().unwrap() <= 1.);
    assert_eq!(next["state"], "running");
    assert!(
        next.get("ids").is_none(),
        "ids are sent in the first frame only"
    );
    assert_eq!(column(&next, "x").len(), N);
}

#[test]
fn stepping_cools_to_rest_without_alpha_rising() {
    let mut s = session();
    let first = start(&mut s);
    let id = first["id"].clone();
    let mut alpha = 1.;
    let (mut previous, mut last) = (column(&first, "x"), column(&first, "x"));
    let mut calls = 0;
    loop {
        let frame = ok(step(&mut s, &id, 1));
        let a = frame["alpha"].as_f64().unwrap();
        assert!(a <= alpha, "alpha rose: {alpha} then {a}");
        alpha = a;
        previous = last;
        last = column(&frame, "x");
        calls += 1;
        if frame["state"] == "cooled" {
            break;
        }
        assert!(calls < 2000, "does not cool");
    }
    let moved = previous
        .iter()
        .zip(&last)
        .map(|(a, b)| (a - b).abs())
        .fold(0., f64::max);
    assert!(moved < 0.5, "the last two frames differ by {moved}");
    // A call on the cooled simulation changes nothing.
    let again = ok(step(&mut s, &id, 3));
    assert_eq!(
        (again["state"].as_str(), column(&again, "x")),
        (Some("cooled"), last)
    );
}

#[test]
fn a_pin_and_a_reheat_input_hold_the_node_and_set_alpha_and_a_release_lets_it_go() {
    let mut s = session();
    let first = start(&mut s);
    let id = first["id"].clone();
    for _ in 0..4 {
        ok(step(&mut s, &id, 100));
    }
    let cooled = ok(step(&mut s, &id, 1));
    assert_eq!(cooled["state"], "cooled");
    let at = cooled["step"].as_u64().unwrap();
    let pinned = ok(s.run_value(&json!({"op": "simulate", "action": "step", "id": id, "steps": 1,
        "inputs": [{"atStep": at, "pin": {"node": "n05", "x": 1000.5, "y": -250.25}}, {"atStep": at, "reheat": 0.3}]})));
    let ids: Vec<&str> = first["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i.as_str().unwrap())
        .collect();
    let k = ids.iter().position(|i| *i == "n05").unwrap();
    assert_eq!(
        (column(&pinned, "x")[k], column(&pinned, "y")[k]),
        (1000.5, -250.25)
    );
    assert!(pinned["alpha"].as_f64().unwrap() > 0.25, "{pinned}");
    assert_eq!(pinned["state"], "running");
    let held = ok(step(&mut s, &id, 10));
    assert_eq!(
        (column(&held, "x")[k], column(&held, "y")[k]),
        (1000.5, -250.25)
    );
    let released = ok(s.run_value(
        &json!({"op": "simulate", "action": "step", "id": id, "steps": 10,
        "inputs": [{"release": "n05"}]}),
    ));
    assert_ne!(column(&released, "x")[k], 1000.5);
    for _ in 0..10 {
        ok(step(&mut s, &id, 60));
    }
    assert_eq!(ok(step(&mut s, &id, 1))["state"], "cooled");
}

#[test]
fn a_node_pinned_before_start_never_moves_and_the_simulation_leaves_the_snapshot_alone() {
    let mut s = session();
    ok(s.run_value(
        &json!({"op": "pin", "nodeId": "n05", "position": {"x": 40.5, "y": 12.25}, "scene": false}),
    ));
    let before = export(&mut s);
    let first = start(&mut s);
    let id = first["id"].clone();
    let ids: Vec<&str> = first["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i.as_str().unwrap())
        .collect();
    let k = ids.iter().position(|i| *i == "n05").unwrap();
    let home = (column(&first, "x")[k], column(&first, "y")[k]);
    for _ in 0..8 {
        let frame = ok(step(&mut s, &id, 25));
        assert_eq!((column(&frame, "x")[k], column(&frame, "y")[k]), home);
    }
    let moved = ok(step(&mut s, &id, 1));
    assert_ne!(column(&moved, "x"), column(&first, "x"));
    // The canonical graph, the view and the options are untouched: the same snapshot, byte for byte.
    assert_eq!(export(&mut s).to_string(), before.to_string());
}

#[test]
fn simulation_is_identical_for_any_thread_count() {
    let inputs = json!([{"atStep": 10, "pin": {"node": "n02", "x": 300.0, "y": 100.0}}, {"atStep": 10, "reheat": 0.9},
        {"atStep": 40, "release": "n02"}]);
    let run = |threads: u64, per_call: u64| {
        let mut s = session();
        let first =
            ok(s.run_value(&json!({"op": "simulate", "action": "start", "threads": threads})));
        let id = first["id"].clone();
        let mut at = 0;
        let mut frames = Vec::new();
        while at < 70 {
            let to = (at + per_call).min(70);
            // An input goes in the call whose steps reach its step (applied there, at the boundary).
            let due: Vec<Value> = inputs
                .as_array()
                .unwrap()
                .iter()
                .filter(|i| {
                    i["atStep"].as_u64().unwrap() >= at && i["atStep"].as_u64().unwrap() < to
                })
                .cloned()
                .collect();
            let frame = ok(s.run_value(
                &json!({"op": "simulate", "action": "step", "id": id, "steps": to - at,
                "threads": threads, "inputs": due}),
            ));
            frames.push((to, frame));
            at = to;
        }
        frames
    };
    let one_at_a_time = run(1, 1);
    let fours = run(4, 1);
    let sevens = run(1, 7);
    assert_eq!(one_at_a_time.len(), 70);
    for (a, b) in one_at_a_time.iter().zip(&fours) {
        assert_eq!(a.1, b.1, "threads 1 and 4 differ at step {}", a.0);
    }
    for (to, frame) in &sevens {
        let same = &one_at_a_time[*to as usize - 1].1;
        assert_eq!(
            (frame["x"].clone(), frame["y"].clone()),
            (same["x"].clone(), same["y"].clone()),
            "step {to}"
        );
        assert_eq!(frame["alpha"], same["alpha"]);
    }
}

#[test]
fn a_stale_expected_revision_or_layout_version_is_refused_naming_both() {
    let mut s = session();
    let first = start(&mut s);
    let id = first["id"].clone();
    let revision = first["revision"].as_u64().unwrap();
    let layout = first["layoutVersion"].as_u64().unwrap();
    for (r, l) in [(revision + 1, layout), (revision, layout + 1)] {
        let answer = refused(
            s.run_value(
                &json!({"op": "simulate", "action": "step", "id": id, "steps": 1,
                "expectedRevision": r, "expectedLayoutVersion": l}),
            ),
            "stale",
        );
        assert_eq!(
            (&answer["revision"], &answer["layoutVersion"]),
            (&json!(revision), &json!(layout))
        );
        assert_eq!(
            (
                &answer["expectedRevision"],
                &answer["expectedLayoutVersion"]
            ),
            (&json!(r), &json!(l))
        );
    }
    let current = ok(s.run_value(
        &json!({"op": "simulate", "action": "step", "id": id, "steps": 1,
        "expectedRevision": revision, "expectedLayoutVersion": layout}),
    ));
    assert_eq!(current["step"], 1, "a refused call applied nothing");
    // The same checks guard a start.
    refused(
        s.run_value(&json!({"op": "simulate", "action": "start", "replace": true, "expectedRevision": revision + 1})),
        "stale",
    );
}

#[test]
fn a_step_after_a_patch_is_refused_stale_and_a_new_start_continues() {
    let mut s = session();
    let first = start(&mut s);
    let id = first["id"].clone();
    ok(step(&mut s, &id, 3));
    let patched = s.run_value(&json!({"op": "patch", "scene": false, "patch": {
        "nodes": [{"id": "extra", "kind": "fn", "label": "extra"}],
        "edges": [{"id": "ex", "kind": "calls", "source": "n00", "target": "extra"}]}}));
    assert_eq!(patched["ok"], true, "{patched}");
    let answer = refused(step(&mut s, &id, 1), "stale");
    assert!(
        answer["revision"].as_u64() > first["revision"].as_u64()
            || answer["layoutVersion"].as_u64() > first["layoutVersion"].as_u64(),
        "{answer}"
    );
    let again = start(&mut s);
    assert_eq!(again["ids"].as_array().unwrap().len(), N + 1);
    assert_ne!(again["id"], id);
}

#[test]
fn unknown_finished_and_running_simulations_are_refused() {
    let mut s = session();
    refused(step(&mut s, &json!(7), 1), "unknownSimulation");
    let first = start(&mut s);
    let id = first["id"].clone();
    refused(step(&mut s, &json!(99), 1), "unknownSimulation");
    let running = refused(
        s.run_value(&json!({"op": "simulate", "action": "start"})),
        "running",
    );
    assert_eq!(running["id"], id);
    let replaced = ok(s.run_value(&json!({"op": "simulate", "action": "start", "replace": true})));
    assert_ne!(replaced["id"], id);
    refused(step(&mut s, &id, 1), "unknownSimulation");
    let stopped =
        ok(s.run_value(&json!({"op": "simulate", "action": "stop", "id": replaced["id"]})));
    assert_eq!(stopped["step"], 0);
    refused(step(&mut s, &replaced["id"], 1), "unknownSimulation");
    ok(s.run_value(&json!({"op": "simulate", "action": "start"})));
}

#[test]
fn a_view_above_the_bound_with_containers_or_too_many_steps_is_refused() {
    let mut s = session();
    let large = refused(
        s.run_value(&json!({"op": "simulate", "action": "start", "maxNodes": 10})),
        "tooLarge",
    );
    assert_eq!(
        (&large["nodes"], &large["maxNodes"]),
        (&json!(N), &json!(10))
    );
    refused(
        s.run_value(&json!({"op": "simulate", "action": "start", "maxNodes": 100000})),
        "badRequest",
    );
    let first = start(&mut s);
    let capped = refused(step(&mut s, &first["id"], 1_000_000), "tooManySteps");
    let cap = capped["maxStepsPerCall"].as_u64().unwrap();
    assert!(cap >= 1 && cap < 1_000_000);
    refused(step(&mut s, &first["id"], 0), "badRequest");
    ok(step(&mut s, &first["id"], cap));
    // A view with a container is not flat.
    let mut nested = EngineSession::new();
    let g = json!({"nodes": [
        {"id": "box", "kind": "package", "label": "box"},
        {"id": "a", "kind": "fn", "label": "a", "parentId": "box"},
        {"id": "b", "kind": "fn", "label": "b", "parentId": "box"},
        {"id": "c", "kind": "fn", "label": "c"}],
        "edges": [{"id": "e1", "kind": "calls", "source": "a", "target": "b"},
                  {"id": "e2", "kind": "calls", "source": "b", "target": "c"}]});
    ok(nested.run_value(&json!({"op": "import", "graph": g, "limit": 100, "scene": false})));
    refused(
        nested.run_value(&json!({"op": "simulate", "action": "start"})),
        "notFlat",
    );
}

#[test]
fn invalid_options_and_dimensions_are_refused_naming_them() {
    let mut s = session();
    let named = |s: &mut EngineSession, options: Value, error: &str, field: &str| {
        let answer = refused(
            s.run_value(&json!({"op": "simulate", "action": "start", "options": options})),
            error,
        );
        assert_eq!(answer["option"], field, "{answer}");
    };
    named(&mut s, json!({"charge": 30.0}), "badOptions", "charge");
    named(
        &mut s,
        json!({"linkDistance": 0}),
        "badOptions",
        "linkDistance",
    );
    named(
        &mut s,
        json!({"linkDistance": -4}),
        "badOptions",
        "linkDistance",
    );
    named(
        &mut s,
        json!({"alphaDecay": "fast"}),
        "badOptions",
        "alphaDecay",
    );
    named(
        &mut s,
        json!({"noSuchOption": 1}),
        "badOptions",
        "noSuchOption",
    );
    named(&mut s, json!({"dims": 3}), "unsupportedDims", "dims");
    named(&mut s, json!({"dims": 4}), "badOptions", "dims");
    named(&mut s, json!({"dims": 0}), "badOptions", "dims");
    named(&mut s, json!({"zStrength": 0.1}), "badOptions", "zStrength");
    // Nothing was started by the refusals; dims 2 explicit is the default.
    let first =
        ok(s.run_value(&json!({"op": "simulate", "action": "start", "options": {"dims": 2}})));
    assert!(first.get("z").is_none());
    assert_eq!(first["dims"], 2);
    let id = first["id"].clone();
    let pin_z = s.run_value(
        &json!({"op": "simulate", "action": "step", "id": id, "steps": 1,
        "inputs": [{"pin": {"node": "n01", "x": 1.0, "y": 2.0, "z": 3.0}}]}),
    );
    assert_eq!(refused(pin_z, "badInput")["field"], "dims");
    let unknown_node = s.run_value(
        &json!({"op": "simulate", "action": "step", "id": id, "steps": 1,
        "inputs": [{"pin": {"node": "nope", "x": 1.0, "y": 2.0}}]}),
    );
    refused(unknown_node, "unknownNode");
    let past = s.run_value(
        &json!({"op": "simulate", "action": "step", "id": id, "steps": 2,
        "inputs": [{"atStep": 99, "release": "n01"}]}),
    );
    refused(past, "badInput");
    let bad_option = s.run_value(
        &json!({"op": "simulate", "action": "step", "id": id, "steps": 1,
        "inputs": [{"options": {"charge": 1.0}}]}),
    );
    assert_eq!(refused(bad_option, "badOptions")["option"], "charge");
    assert_eq!(
        ok(step(&mut s, &id, 1))["step"],
        1,
        "refused calls applied nothing"
    );
    // A malformed request is refused by name.
    refused(
        s.run_value(&json!({"op": "simulate", "action": "dance"})),
        "badRequest",
    );
    refused(s.run_value(&json!({"op": "simulate"})), "badRequest");
}

#[test]
fn rest_is_not_built_yet_and_a_stateless_dispatch_needs_a_session() {
    let mut s = session();
    let first = start(&mut s);
    let rest = refused(
        s.run_value(&json!({"op": "simulate", "action": "rest", "id": first["id"]})),
        "notYet",
    );
    assert!(rest["message"].as_str().unwrap().contains("rest"));
    let stateless =
        arqlet_runtime::dispatch(&json!({"op": "simulate", "action": "start"}).to_string());
    let answer: Value = serde_json::from_str(&stateless).unwrap();
    assert_eq!(answer["ok"], false, "{answer}");
    assert!(
        answer["error"]
            .as_str()
            .unwrap()
            .contains("resident session"),
        "{answer}"
    );
}

#[test]
fn a_disconnected_view_is_held_by_the_pull_and_loops_and_parallel_edges_work() {
    let mut s = EngineSession::new();
    let g = json!({"nodes": (0..9).map(|i| json!({"id": format!("m{i}"), "kind": "fn", "label": format!("m{i}")})).collect::<Vec<_>>(),
        "edges": [
            {"id": "a", "kind": "calls", "source": "m0", "target": "m1"}, {"id": "b", "kind": "calls", "source": "m1", "target": "m2"},
            {"id": "c", "kind": "calls", "source": "m2", "target": "m0"}, {"id": "d", "kind": "calls", "source": "m3", "target": "m4"},
            {"id": "e", "kind": "calls", "source": "m3", "target": "m4"}, {"id": "f", "kind": "calls", "source": "m5", "target": "m5"}],
        "defaultStrategy": "organic"});
    ok(s.run_value(&json!({"op": "import", "graph": g, "limit": 100, "scene": false})));
    let first = start(&mut s);
    let extent = |frame: &Value| {
        let (x, y) = (column(frame, "x"), column(frame, "y"));
        let spread = |c: &[f64]| {
            c.iter().cloned().fold(f64::MIN, f64::max) - c.iter().cloned().fold(f64::MAX, f64::min)
        };
        spread(&x).max(spread(&y))
    };
    let start_extent = extent(&first);
    let mut frame = first.clone();
    for _ in 0..6 {
        frame = ok(step(&mut s, &first["id"], 100));
    }
    assert!(column(&frame, "x")
        .iter()
        .chain(&column(&frame, "y"))
        .all(|c| c.is_finite()));
    assert!(
        extent(&frame) < start_extent * 3. + 500.,
        "{} from {start_extent}",
        extent(&frame)
    );
}
