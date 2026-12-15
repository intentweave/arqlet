//! Details inside a box (#725, provisional): the display fields of a node (ADR 0049 section 3) as lines of text in its box, and
//! `measure` with `nodeText`. Requests go through `dispatch` and a session; the expected answers are geometric facts on the scene
//! (the lines inside the box, the routes on the box), with the line height the engine documents (15, plus 4 above and below).
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

const LINE_HEIGHT: f64 = 15.;
const PAD: f64 = 4.;

fn call(request: Value) -> Value {
    serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap()
}

fn graph() -> Value {
    let person = |id: &str| json!({"id": id, "kind": "person", "label": id});
    json!({
        "nodes": [person("ada"), person("alan"), {"id": "lab", "kind": "place", "label": "lab"}],
        "edges": [
            {"id": "e1", "kind": "knows", "source": "ada", "target": "alan"},
            {"id": "e2", "kind": "works", "source": "ada", "target": "lab"},
            {"id": "e3", "kind": "works", "source": "alan", "target": "lab"},
        ],
    })
}

fn session() -> EngineSession {
    let mut s = EngineSession::default();
    let a = s.run_value(&json!({"op": "import", "graph": graph(), "limit": 40, "scene": false}));
    assert_eq!(a["ok"], true, "{a}");
    // The host's store: what the payload holds, and the columns it says it loaded.
    let a = s.run_value(&json!({"op": "payload",
        "set": {"nodes": {"ada": {"years": "1815-1852", "field": "mathematics"},
                          "alan": {"years": "1912-1954", "field": "computing, logic and a very long second part of the field"}},
                "edges": {}},
        "loaded": {"columns": [{"on": "nodes", "key": "years", "kinds": ["person"]},
                               {"on": "nodes", "key": "field", "kinds": ["person"]}],
                   "rows": {"nodes": [], "edges": []}}}));
    assert_eq!(a["ok"], true, "{a}");
    s
}

fn fields() -> Value {
    json!({"nodes": {"person": ["years", "field"]}, "text": true})
}

fn rect(v: &Value) -> [f64; 4] {
    ["x", "y", "width", "height"].map(|k| v[k].as_f64().unwrap())
}

fn inside(i: [f64; 4], o: [f64; 4]) -> bool {
    i[0] >= o[0] - 1e-6
        && i[1] >= o[1] - 1e-6
        && i[0] + i[2] <= o[0] + o[2] + 1e-6
        && i[1] + i[3] <= o[1] + o[3] + 1e-6
}

fn node<'a>(scene: &'a Value, id: &str) -> &'a Value {
    scene["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id)
        .unwrap()
}

fn text_of<'a>(scene: &'a Value, id: &str) -> Option<&'a Value> {
    scene["labels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["id"] == id && l["kind"] == "node")
}

/// The distance of a point to a box (0 inside).
fn to_box(p: (f64, f64), b: [f64; 4]) -> f64 {
    let dx = (b[0] - p.0).max(p.0 - (b[0] + b[2])).max(0.);
    let dy = (b[1] - p.1).max(p.1 - (b[1] + b[3])).max(0.);
    dx.hypot(dy)
}

#[test]
fn display_fields_become_lines_in_a_box_high_enough_for_them() {
    let mut s = session();
    let a = s.run_value(&json!({"op": "scene", "fields": fields()}));
    assert_eq!(a["ok"], true, "{a}");
    let scene = &a["scene"];
    for id in ["ada", "alan"] {
        let label = text_of(scene, id).unwrap_or_else(|| panic!("no text for {id}: {scene}"));
        let text = label["text"].as_str().unwrap();
        assert_eq!(text.lines().count(), 2, "{text}");
        assert!(
            text.contains("years: ") && text.contains("field: "),
            "{text}"
        );
        // The block holds its lines at the engine's line height, and lies inside the box.
        let b = rect(&label["bounds"]);
        assert!(b[3] >= 2. * LINE_HEIGHT + 2. * PAD - 1e-9, "{b:?}");
        assert!(inside(b, rect(&node(scene, id)["bounds"])), "{id}: {b:?}");
    }
    // The text is the store's: the long value is whole, not cut.
    assert!(text_of(scene, "alan").unwrap()["text"]
        .as_str()
        .unwrap()
        .contains("computing, logic and a very long second part of the field"));
    // A node of another kind has no text. The routes end on the (taller) boxes.
    assert!(text_of(scene, "lab").is_none());
    for r in scene["routes"].as_array().unwrap() {
        let pts = r["points"].as_array().unwrap();
        for (end, id) in [(pts.first(), &r["source"]), (pts.last(), &r["target"])] {
            let p = end.unwrap();
            let p = (p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap());
            let id = id.as_str().unwrap();
            assert!(
                to_box(p, rect(&node(scene, id)["bounds"])) < 1.5,
                "{} does not end on {id}: {r}",
                r["id"]
            );
        }
    }
    assert!(
        scene["conflicts"].as_array().map_or(true, |c| c.is_empty()),
        "{}",
        scene["conflicts"]
    );
    // A second request changes nothing: the same drawing, the same version.
    let again = s.run_value(&json!({"op": "scene", "fields": fields()}));
    assert_eq!(again["layoutVersion"], a["layoutVersion"]);
    assert_eq!(again["scene"], a["scene"]);
}

#[test]
fn without_text_fields_stay_data_and_boxes_do_not_change() {
    let mut s = session();
    let plain = s.run_value(&json!({"op": "scene"}));
    let with = s.run_value(&json!({"op": "scene", "fields": {"nodes": {"person": ["years"]}}}));
    assert_eq!(with["ok"], true, "{with}");
    assert_eq!(
        node(&plain["scene"], "ada")["bounds"],
        node(&with["scene"], "ada")["bounds"]
    );
    assert!(text_of(&with["scene"], "ada").is_none());
}

#[test]
fn a_stateless_scene_has_no_content_and_refuses_the_text() {
    let imported = call(json!({"op": "import", "graph": graph(), "limit": 40}));
    let a = call(json!({"op": "scene", "snapshot": imported["snapshot"], "fields": fields()}));
    assert_eq!(a["ok"], false, "{a}");
    assert!(a["error"].as_str().unwrap().contains("fields.text"), "{a}");
}

#[test]
fn measure_sizes_a_box_by_several_lines() {
    let imported = call(json!({"op": "import", "graph": graph(), "limit": 40}));
    let text = "born: 1815\ndied: 1852\nfield: mathematics\nnote: first programmer";
    let on = |extra: Value| {
        let mut r = json!({"op": "measure", "snapshot": imported["snapshot"],
            "expectedRevision": imported["snapshot"]["revision"], "expectedLayoutVersion": imported["snapshot"]["layoutVersion"]});
        r["nodeText"] = extra;
        call(r)
    };
    let a = on(json!({"ada": {"text": text, "width": 200, "height": 68}}));
    assert_eq!(a["ok"], true, "{a}");
    let scene = call(json!({"op": "scene", "snapshot": a["snapshot"]}))["scene"].clone();
    let b = rect(&node(&scene, "ada")["bounds"]);
    let label = text_of(&scene, "ada").unwrap();
    assert_eq!(label["text"], text);
    assert!(inside(rect(&label["bounds"]), b), "{b:?}");
    assert!(b[2] >= 200. && b[3] >= 68., "{b:?}");
    // A node the graph lacks, and a size that is no size, are refused.
    for bad in [
        json!({"nobody": {"text": "x", "width": 10, "height": 10}}),
        json!({"ada": {"text": "x", "width": 0, "height": 10}}),
    ] {
        let r = on(bad);
        assert_eq!(r["ok"], false, "{r}");
    }
}
