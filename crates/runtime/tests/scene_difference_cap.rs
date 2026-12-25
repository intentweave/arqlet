//! Provisional (#1233, points 1 and 3): `sceneDifference` answers the whole scene, and says why, when the difference would be at
//! least as large; and the scene it keeps counts in the byte cap of a session (`crate::cap`): over it, `tooLarge` and nothing changes.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn graph(n: usize) -> Value {
    let mut nodes = vec![json!({"id": "pkg", "kind": "package", "label": "pkg"})];
    let mut edges = vec![
        json!({"id": "loop", "kind": "calls", "source": "n0", "target": "n0"}),
        json!({"id": "back", "kind": "calls", "source": format!("n{}", n - 1), "target": "n0"}),
    ];
    for i in 0..n {
        nodes.push(json!({"id": format!("n{i}"), "kind": "fn", "label": format!("n{i}"), "parentId": "pkg"}));
        if i > 0 {
            edges.push(json!({"id": format!("e{i}"), "kind": "calls", "source": format!("n{}", i - 1), "target": format!("n{i}")}));
        }
    }
    json!({"nodes": nodes, "edges": edges})
}

fn session(n: usize) -> EngineSession {
    let mut s = EngineSession::new();
    let answer =
        s.run_value(&json!({"op": "import", "graph": graph(n), "limit": 1000, "scene": false}));
    assert_eq!(answer["ok"], true, "{answer}");
    s
}

fn ok(s: &mut EngineSession, request: Value) -> Value {
    let answer = s.run_value(&request);
    assert_eq!(answer["ok"], true, "{request}: {answer}");
    answer
}

fn toggle(s: &mut EngineSession) {
    ok(s, json!({"op": "toggle", "nodeId": "pkg", "scene": false}));
}

fn difference(s: &mut EngineSession, from: &Value) -> Value {
    ok(s, json!({"op": "sceneDifference", "from": from}))
}

/// The state a host can see, and what the session holds in the model.
fn state(s: &mut EngineSession) -> (String, u64) {
    (s.run(r#"{"op":"export"}"#), s.model_bytes())
}

fn assert_too_large(answer: &Value, cap: u64, held: u64) {
    assert_eq!(answer["ok"], false, "{answer}");
    assert_eq!(answer["error"], "tooLarge", "{answer}");
    assert_eq!(answer["cap"], cap, "{answer}");
    assert_eq!(answer["held"], held, "{answer}");
    assert!(answer["bytes"].as_u64().unwrap() > cap, "{answer}");
}

#[test]
fn random_edits_answer_the_smaller_of_the_difference_and_the_whole_scene() {
    let mut s = session(14);
    let mut version = ok(&mut s, json!({"op": "sceneDifference"}))["to"].clone();
    // A linear congruential generator: the same edits everywhere.
    let mut seed = 7u64;
    let (mut wholes, mut differences, mut added) = (0, 0, Vec::<usize>::new());
    for step in 0..60 {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        match (seed >> 33) % 4 {
            0 => toggle(&mut s),
            1 => {
                ok(
                    &mut s,
                    json!({"op": "patch", "scene": false, "patch": {
                    "nodes": [{"id": format!("x{step}"), "kind": "fn", "label": "x"}],
                    "edges": [{"id": format!("ex{step}"), "kind": "calls", "source": "n3", "target": format!("x{step}")}]}}),
                );
                added.push(step);
            }
            2 if !added.is_empty() => {
                let gone = added.remove((seed >> 40) as usize % added.len());
                ok(
                    &mut s,
                    json!({"op": "patch", "scene": false, "patch": {
                    "removeNodes": [format!("x{gone}")], "removeEdges": [format!("ex{gone}")]}}),
                );
            }
            _ => {
                let id = format!("n{}", (seed >> 40) % 14);
                ok(
                    &mut s,
                    json!({"op": "patch", "scene": false, "patch": {"changeNodes": [{"id": id, "label": format!("r{step}")}]}}),
                );
            }
        }
        let answer = difference(&mut s, &version);
        let scene = ok(&mut s, json!({"op": "scene"}))["scene"].clone();
        assert_eq!(answer["from"], version, "{answer}");
        if answer.get("scene").is_some() {
            assert_eq!(answer["reason"], "differenceNotSmaller", "{answer}");
            assert_eq!(answer["scene"], scene);
            assert!(answer.get("difference").is_none());
            wholes += 1;
        } else {
            assert!(answer.get("reason").is_none(), "{answer}");
            assert!(answer["difference"].to_string().len() < scene.to_string().len());
            differences += 1;
        }
        // An older version is refused after either form, and names the one held now.
        let older = s.run_value(&json!({"op": "sceneDifference", "from": version}));
        if answer["to"] != version {
            assert_eq!(older["reason"], "otherVersion", "{older}");
            assert_eq!(older["held"], answer["to"]);
        }
        version = answer["to"].clone();
    }
    assert!(wholes > 0 && differences > 0, "{wholes} {differences}");
}

#[test]
fn the_kept_scene_counts_in_the_model_and_release_takes_it() {
    let mut s = session(12);
    let before = s.model_bytes();
    ok(&mut s, json!({"op": "sceneDifference"}));
    let scene = ok(&mut s, json!({"op": "scene"}))["scene"]
        .to_string()
        .len() as u64;
    let kept = s.model_bytes() - before;
    assert!(kept > scene / 2 && kept < 2 * scene, "{kept} {scene}");
    assert_eq!(
        ok(&mut s, json!({"op": "sessionLimit"}))["bytes"],
        s.model_bytes()
    );
    ok(
        &mut s,
        json!({"op": "release", "parts": ["sceneHeld"], "scene": false}),
    );
    assert_eq!(s.model_bytes(), before);
}

#[test]
fn a_scene_that_would_not_fit_is_refused_and_nothing_changes() {
    let mut s = session(12);
    let cap = s.model_bytes() + 10;
    assert!(s.set_max_bytes(Some(cap)).is_none());
    let before = state(&mut s);
    let refused = s.run_value(&json!({"op": "sceneDifference"}));
    assert_too_large(&refused, cap, before.1);
    assert_eq!(state(&mut s), before);
    let gone = s.run_value(&json!({"op": "sceneDifference",
        "from": {"revision": 0, "layoutVersion": 0, "digest": "0"}}));
    assert_eq!(gone["reason"], "otherVersion", "nothing was kept: {gone}");
}

#[test]
fn over_the_cap_the_kept_scene_stays_and_may_shrink() {
    let mut s = session(12);
    toggle(&mut s); // collapsed
    let first = ok(&mut s, json!({"op": "sceneDifference"}))["to"].clone();
    let cap = s.model_bytes();
    assert!(s.set_max_bytes(Some(cap)).is_none());
    toggle(&mut s); // expanded: `toggle` is not held to the cap, the session is over it now
    let before = state(&mut s);
    assert!(before.1 > cap);
    let refused = s.run_value(&json!({"op": "sceneDifference", "from": first}));
    assert_too_large(&refused, cap, before.1);
    assert_eq!(state(&mut s), before);
    // Still the version held: collapsed again, its difference is answered and the session is no larger.
    toggle(&mut s);
    difference(&mut s, &first);

    // A large scene kept, the session over its cap: a smaller and an equal one are answered.
    assert!(s.set_max_bytes(None).is_none());
    toggle(&mut s);
    let large = ok(&mut s, json!({"op": "sceneDifference"}))["to"].clone();
    toggle(&mut s);
    let cap = s.model_bytes();
    assert!(s.set_max_bytes(Some(cap)).is_none());
    toggle(&mut s);
    assert!(s.model_bytes() > cap);
    let same = difference(&mut s, &large);
    toggle(&mut s);
    let held = s.model_bytes();
    difference(&mut s, &same["to"]);
    assert!(s.model_bytes() < held);
}

#[test]
fn a_refusal_keeps_deferred_patches_pending() {
    let mut s = session(12);
    ok(
        &mut s,
        json!({"op": "patch", "layout": "defer", "scene": false, "patch": {
            "nodes": [{"id": "x", "kind": "fn", "label": "x"}]}}),
    );
    let cap = s.model_bytes() + 600;
    assert!(s.set_max_bytes(Some(cap)).is_none());
    let refused = s.run_value(&json!({"op": "sceneDifference"}));
    assert_too_large(&refused, cap, s.model_bytes());
    assert!(refused.get("laidOut").is_none(), "{refused}");
    let pending = ok(
        &mut s,
        json!({"op": "layout", "compute": false, "scene": false}),
    );
    assert_eq!(pending["layoutPending"], true, "{pending}");
    assert_eq!(pending["layoutVersion"], 0, "{pending}");
    // Without the cap the request makes the layout, as `scene` does.
    assert!(s.set_max_bytes(None).is_none());
    assert_eq!(
        ok(&mut s, json!({"op": "sceneDifference"}))["laidOut"],
        true
    );
}

/// The first layout of a deferred import has nothing to undo (#350), so it stays; the scene is not kept.
#[test]
fn after_a_deferred_import_the_refused_request_has_made_the_first_layout() {
    let mut s = EngineSession::new();
    ok(
        &mut s,
        json!({"op": "import", "graph": graph(12), "limit": 1000, "layout": "defer", "scene": false}),
    );
    let cap = s.model_bytes() + 10;
    assert!(s.set_max_bytes(Some(cap)).is_none());
    let refused = s.run_value(&json!({"op": "sceneDifference"}));
    assert_too_large(&refused, cap, s.model_bytes());
    let gone = s.run_value(&json!({"op": "sceneDifference",
        "from": {"revision": 0, "layoutVersion": 0, "digest": "0"}}));
    assert_eq!(gone["reason"], "otherVersion", "nothing was kept: {gone}");
}
