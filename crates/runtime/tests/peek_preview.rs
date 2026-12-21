//! #968 (provisional): `appearance.containerPreview`, a preview of the contents of every collapsed container inside its box in
//! the scene answer. Requests and answers through `dispatch` and a session; the expected contents are the `peek` answer of the
//! same snapshot (the preview is that look, scaled), and the box is the scene's own.
use arqlet_runtime::dispatch;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

/// A package with a, b and a container c (c1, c2); x outside. a calls b and c2; x calls a.
fn graph() -> Value {
    let node = |id: &str, parent: Option<&str>| {
        let mut n = json!({"id": id, "kind": "k", "label": id});
        if let Some(p) = parent {
            n["parentId"] = json!(p);
        }
        n
    };
    let edge =
        |id: &str, s: &str, t: &str| json!({"id": id, "kind": "calls", "source": s, "target": t});
    json!({
        "nodes": [node("pkg", None), node("a", Some("pkg")), node("b", Some("pkg")), node("c", Some("pkg")),
            node("c1", Some("c")), node("c2", Some("c")), node("x", None)],
        "edges": [edge("ab", "a", "b"), edge("ac2", "a", "c2"), edge("xa", "x", "a")],
    })
}

fn import(preview: Option<u64>) -> Value {
    let mut options = json!({"levelOfDetail": {"depth": 0}});
    if let Some(n) = preview {
        options["appearance"] = json!({"containerPreview": n});
    }
    call(json!({"op": "import", "graph": graph(), "limit": 100, "options": options}))
}

/// The full scene of an import's snapshot (the import answers its scene in columns).
fn scene_of(answer: &Value) -> Value {
    call(json!({"op": "scene", "snapshot": answer["snapshot"]}))["scene"].clone()
}

fn ids(v: &Value) -> Vec<String> {
    let mut ids: Vec<String> = v
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().into())
        .collect();
    ids.sort();
    ids
}

fn inside(p: (f64, f64), b: &Value) -> bool {
    let f = |k: &str| b[k].as_f64().unwrap();
    p.0 >= f("x") - 1e-9
        && p.0 <= f("x") + f("width") + 1e-9
        && p.1 >= f("y") - 1e-9
        && p.1 <= f("y") + f("height") + 1e-9
}

fn assert_fitted(scene: &Value, preview: &Value) {
    let node = scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == preview["nodeId"])
        .unwrap();
    let area = &preview["bounds"];
    assert!(inside(
        (area["x"].as_f64().unwrap(), area["y"].as_f64().unwrap()),
        &node["bounds"]
    ));
    assert!(inside(
        (
            area["x"].as_f64().unwrap() + area["width"].as_f64().unwrap(),
            area["y"].as_f64().unwrap() + area["height"].as_f64().unwrap()
        ),
        &node["bounds"]
    ));
    for n in preview["nodes"].as_array().unwrap() {
        let b = &n["bounds"];
        for (dx, dy) in [(0., 0.), (1., 1.)] {
            let p = (
                b["x"].as_f64().unwrap() + dx * b["width"].as_f64().unwrap(),
                b["y"].as_f64().unwrap() + dy * b["height"].as_f64().unwrap(),
            );
            assert!(
                inside(p, &node["bounds"]),
                "node {} outside the box: {preview}",
                n["id"]
            );
        }
    }
    for r in preview["routes"].as_array().unwrap() {
        for p in r["points"].as_array().unwrap() {
            assert!(
                inside(
                    (p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap()),
                    &node["bounds"]
                ),
                "route {} outside the box",
                r["id"]
            );
        }
    }
}

#[test]
fn a_collapsed_container_carries_its_contents_fitted_into_its_box() {
    let answer = import(Some(50));
    assert_eq!(answer["ok"], true, "{answer}");
    let scene = &scene_of(&answer);
    let previews = scene["previews"].as_array().expect("previews");
    assert_eq!(
        previews.len(),
        1,
        "only pkg is a collapsed container with contents"
    );
    let preview = &previews[0];
    assert_eq!(preview["nodeId"], "pkg");
    assert_eq!(preview["revision"], scene["revision"]);
    assert_fitted(scene, preview);
    // The contents are those of `peek`: the same children and routes, the inner container collapsed.
    let look =
        call(json!({"op": "peek", "snapshot": answer["snapshot"], "nodeId": "pkg", "limit": 50}));
    assert_eq!(ids(&preview["nodes"]), ids(&look["scene"]["nodes"]));
    assert_eq!(ids(&preview["routes"]), ids(&look["scene"]["routes"]));
    assert_eq!(preview["children"], look["children"]);
    assert_eq!(preview["omitted"], look["omitted"]);
    assert!(preview["scale"].as_f64().unwrap() <= 1.0);
    // The limit is peek's: two of three children, one omitted.
    let two = import(Some(2));
    let two_scene = scene_of(&two);
    assert_eq!(two_scene["previews"][0]["shown"], 2);
    assert_eq!(two_scene["previews"][0]["omitted"], 1);
    assert_fitted(&two_scene, &two_scene["previews"][0]);
}

#[test]
fn without_the_option_the_answer_is_what_it_was() {
    let plain = import(None);
    assert!(
        plain["scene"].get("previews").is_none() && plain["scene"].get("previewsOmitted").is_none()
    );
    assert!(plain["snapshot"]["options"]["appearance"]
        .get("containerPreview")
        .is_none());
    // The option changes the preview and nothing else of the scene.
    let with = import(Some(50));
    let mut scene = scene_of(&with);
    scene.as_object_mut().unwrap().remove("previews");
    assert_eq!(scene, scene_of(&plain));
    // Nothing collapsed: no preview, no key.
    let open = call(
        json!({"op": "import", "graph": graph(), "limit": 100, "options": {"appearance": {"containerPreview": 5}}}),
    );
    assert!(scene_of(&open).get("previews").is_none());
    // A peek of a snapshot with the option has no previews inside its look.
    let look = call(json!({"op": "peek", "snapshot": with["snapshot"], "nodeId": "pkg"}));
    assert!(look["scene"].get("previews").is_none());
    // The option is a whole number.
    let bad = call(
        json!({"op": "import", "graph": graph(), "limit": 100, "options": {"appearance": {"containerPreview": "all"}}}),
    );
    assert_eq!(bad["ok"], false);
}

#[test]
fn a_write_inside_the_container_is_followed_and_a_stale_preview_is_never_served() {
    let mut session = EngineSession::new();
    let first = session.run_value(&json!({"op": "import", "graph": graph(), "limit": 100,
        "options": {"levelOfDetail": {"depth": 0}, "appearance": {"containerPreview": 50}}}));
    let before = &first["scene"]["previews"][0];
    assert!(!ids(&before["nodes"]).contains(&"d".to_string()));
    let patched = session.run_value(&json!({"op": "patch", "patch": {
        "nodes": [{"id": "d", "kind": "k", "label": "d", "parentId": "pkg"}],
        "edges": [{"id": "bd", "kind": "calls", "source": "b", "target": "d"}]}}));
    assert_eq!(patched["ok"], true, "{patched}");
    let scene = session.run_value(&json!({"op": "scene"}));
    let after = &scene["scene"]["previews"][0];
    assert!(ids(&after["nodes"]).contains(&"d".to_string()), "{after}");
    assert!(ids(&after["routes"]).contains(&"bd".to_string()));
    assert_eq!(after["revision"], scene["scene"]["revision"]);
    assert_ne!(after["revision"], before["revision"]);
    assert_fitted(&scene["scene"], after);
    // Opening the container ends its preview.
    let opened = session.run_value(&json!({"op": "toggle", "nodeId": "pkg"}));
    assert_eq!(opened["ok"], true, "{opened}");
    let scene = session.run_value(&json!({"op": "scene"}));
    assert!(
        scene["scene"].get("previews").is_none_or(|p| p
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["nodeId"] != "pkg")),
        "{}",
        scene["scene"]["previews"]
    );
}

#[test]
fn the_answer_is_the_same_for_any_thread_count() {
    let one = import(Some(50));
    for threads in [2, 4] {
        let r = call(
            json!({"op": "import", "graph": graph(), "limit": 100, "threads": threads,
            "options": {"levelOfDetail": {"depth": 0}, "appearance": {"containerPreview": 50}}}),
        );
        assert_eq!(r["scene"], one["scene"], "threads {threads}");
    }
}
