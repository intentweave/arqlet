//! Labels of aggregated routes (#714, provisional): `edgeLabels["aggregate:count"]` sizes a count label ("3 edges") on every route
//! that stands for several edges (a collapsed container with `liftEdges`, a lens rendering, a bundle); `lens` takes
//! `render.edgeLabels` for the layered rendering. Requests go through `dispatch`, as a host sends them.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};
use std::collections::BTreeSet;

const PEOPLE: &str = include_str!("../../../examples/lens/people.json");

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn count_box() -> Value {
    json!({"aggregate:count": {"text": "", "width": 56, "height": 16}})
}

fn lens_with(strategy: &str, labels: Option<Value>) -> Value {
    let mut render = json!({"strategy": strategy, "as": "containers"});
    if strategy != "layered" {
        render = json!({"strategy": strategy});
    }
    if let Some(l) = labels {
        render["edgeLabels"] = l;
    }
    let graph: Value = serde_json::from_str(PEOPLE).unwrap();
    call(json!({"op": "lens", "graph": graph, "lens": {"grouping": nested(), "render": render}}))
}

fn nested() -> Value {
    json!([{"by": {"container": "target", "relation": "worksAt"}}, {"by": {"container": "target", "relation": "award"}}])
}

fn rect(v: &Value) -> (f64, f64, f64, f64) {
    let f = |k: &str| v[k].as_f64().unwrap();
    (f("x"), f("y"), f("width"), f("height"))
}

fn overlap(a: (f64, f64, f64, f64), b: (f64, f64, f64, f64)) -> bool {
    a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
}

fn count_of(route: &Value) -> u64 {
    route["weight"].as_u64().unwrap_or(1) + route["backWeight"].as_u64().unwrap_or(0)
}

/// The routes that stand for several edges, by id, with the count.
fn aggregated(scene: &Value) -> Vec<(String, u64)> {
    scene["routes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| count_of(r) > 1)
        .map(|r| (r["id"].as_str().unwrap().to_string(), count_of(r)))
        .collect()
}

fn ends(scene: &Value) -> BTreeSet<(String, String)> {
    scene["routes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["source"].as_str().unwrap().into(),
                r["target"].as_str().unwrap().into(),
            )
        })
        .collect()
}

/// Every aggregated route has its count label or is named as omitted; the labels lie clear of each other and of every box that
/// holds no other box. Returns the number of count labels.
fn check_labels(scene: &Value) -> usize {
    let labels = scene["labels"].as_array().unwrap();
    let omitted: BTreeSet<String> = scene["labelsOmitted"]
        .as_array()
        .map(|a| a.iter().map(|v| v.as_str().unwrap().to_string()).collect())
        .unwrap_or_default();
    for (id, n) in aggregated(scene) {
        match labels.iter().find(|l| l["id"] == id.as_str()) {
            Some(l) => assert_eq!(l["text"], format!("{n} edges"), "{id}"),
            None => assert!(omitted.contains(&id), "{id} has no label and is not named"),
        }
    }
    let nodes = scene["nodes"].as_array().unwrap();
    let parents: BTreeSet<&str> = nodes
        .iter()
        .filter_map(|n| n["parentId"].as_str())
        .collect();
    for (i, a) in labels.iter().enumerate() {
        for b in &labels[i + 1..] {
            assert!(!overlap(rect(&a["bounds"]), rect(&b["bounds"])), "{a} {b}");
        }
        for n in nodes
            .iter()
            .filter(|n| !parents.contains(n["id"].as_str().unwrap()))
        {
            assert!(!overlap(rect(&a["bounds"]), rect(&n["bounds"])), "{a} {n}");
        }
    }
    labels.iter().filter(|l| l["kind"] == "aggregate").count()
}

#[test]
fn a_lens_labels_its_aggregated_routes_with_their_counts() {
    let answer = lens_with("layered", Some(count_box()));
    assert_eq!(answer["ok"], true, "{answer}");
    let scene = &answer["scene"];
    assert!(
        aggregated(scene).len() >= 1,
        "the lens has aggregated routes"
    );
    assert!(check_labels(scene) >= 1);
    // The route between the two awards' groups stands for 2 edges one way and 1 the other: "3 edges".
    let route = scene["routes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["source"] == "i1/a1" && r["target"] == "i1/a2")
        .unwrap();
    let label = scene["labels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["id"] == route["id"])
        .expect("the label of that route");
    assert_eq!(label["text"], "3 edges");
    assert_eq!(label["kind"], "aggregate");
    // The logical direction of every route is that of the lens without labels, which has no labels at all.
    let plain = lens_with("layered", None);
    assert_eq!(ends(scene), ends(&plain["scene"]));
    assert_eq!(plain["scene"]["labels"], json!([]));
    assert!(plain["scene"].get("labelsOmitted").is_none());
}

#[test]
fn a_lens_label_template_and_a_box_that_cannot_be_placed() {
    let template = json!({"aggregate:count": {"text": "x{n}", "width": 40, "height": 14}});
    let answer = lens_with("layered", Some(template));
    let texts: Vec<&str> = answer["scene"]["labels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["text"].as_str().unwrap())
        .collect();
    assert!(
        texts.contains(&"x3"),
        "{texts:?} {} {}",
        answer["scene"]["routes"],
        answer["scene"]["labelsOmitted"]
    );
}

/// A dense bipartite graph whose edges each stand for 3 (`weight`): not every count label finds a place; those that do not are named.
#[test]
fn count_labels_that_find_no_place_are_named() {
    let ids: Vec<String> = (0..7)
        .map(|i| format!("l{i}"))
        .chain((0..7).map(|i| format!("r{i}")))
        .collect();
    let nodes: Vec<Value> = ids
        .iter()
        .map(|id| json!({"id": id, "kind": "k", "label": id}))
        .collect();
    let mut edges = Vec::new();
    for l in 0..7 {
        for r in 0..7 {
            edges.push(
                json!({"id": format!("l{l}-r{r}"), "kind": "calls", "source": format!("l{l}"),
                "target": format!("r{r}"), "weight": 3}),
            );
        }
    }
    let labels = json!({"aggregate:count": {"text": "", "width": 140, "height": 60}});
    let r = call(
        json!({"op": "import", "graph": {"nodes": nodes, "edges": edges}, "limit": 20,
        "options": {"edgeLabels": labels}}),
    );
    assert_eq!(r["ok"], true, "{r}");
    let scene = call(json!({"op": "scene", "snapshot": r["snapshot"]}))["scene"].clone();
    assert_eq!(aggregated(&scene).len(), 49);
    let omitted = scene["labelsOmitted"]
        .as_array()
        .expect("a dense graph omits labels");
    let placed = check_labels(&scene);
    assert!(!omitted.is_empty() && placed > 0);
    assert_eq!(omitted.len() + placed, 49);
}

#[test]
fn a_lens_refuses_edge_labels_for_the_renderings_that_draw_no_routes() {
    for strategy in ["organic", "pack"] {
        let answer = lens_with(strategy, Some(count_box()));
        assert_eq!(answer["ok"], false, "{strategy}");
        let message = answer["error"].as_str().unwrap();
        assert!(
            message.contains("edgeLabels") && message.contains(strategy),
            "{message}"
        );
    }
}

fn container_graph() -> Value {
    let node = |id: &str, parent: Option<&str>| json!({"id": id, "kind": "k", "label": id, "parentId": parent});
    let edge =
        |id: &str, s: &str, t: &str| json!({"id": id, "kind": "calls", "source": s, "target": t});
    json!({"nodes": [node("m", None), node("a", Some("m")), node("b", Some("m")),
        node("x", None), node("y", None)],
        "edges": [edge("e1", "x", "a"), edge("e2", "x", "b"), edge("e3", "x", "a"), edge("e4", "b", "x"),
            edge("e5", "y", "x"), edge("e6", "a", "y")]})
}

fn collapsed_scene(labels: Option<Value>) -> Value {
    let mut options = json!({"liftEdges": true});
    if let Some(l) = labels {
        options["edgeLabels"] = l;
    }
    let r =
        call(json!({"op": "import", "graph": container_graph(), "limit": 100, "options": options}));
    assert_eq!(r["ok"], true, "{r}");
    let t = call(
        json!({"op": "toggle", "snapshot": r["snapshot"], "nodeId": "m",
        "expectedRevision": r["snapshot"]["revision"], "expectedLayoutVersion": r["snapshot"]["layoutVersion"]}),
    );
    assert_eq!(t["ok"], true, "{t}");
    let s = call(json!({"op": "scene", "snapshot": t["snapshot"]}));
    assert_eq!(s["ok"], true, "{s}");
    s["scene"].clone()
}

#[test]
fn a_collapsed_container_labels_its_aggregated_route_and_keeps_the_direction() {
    let scene = collapsed_scene(Some(count_box()));
    assert!(!aggregated(&scene).is_empty(), "{}", scene["routes"]);
    check_labels(&scene);
    // x and the collapsed m: 3 edges one way and 1 back, on one route; its label is on its own route.
    let route = scene["routes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| count_of(r) == 4)
        .expect("a route of 4 edges");
    let label = scene["labels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["id"] == route["id"])
        .expect("its label");
    assert_eq!(label["text"], "4 edges");
    assert_eq!(label["kind"], "aggregate");
    let plain = collapsed_scene(None);
    assert_eq!(plain["labels"], json!([]));
    assert_eq!(ends(&scene), ends(&plain));
}

#[test]
fn a_label_by_the_id_of_an_aggregated_route_gives_way_to_its_count() {
    // The host cannot know which edge names the aggregated route; if it labels that edge, the count still says what the route is.
    let mut labels = count_box();
    labels["e1"] = json!({"text": "calls", "width": 40, "height": 14});
    let scene = collapsed_scene(Some(labels));
    if let Some(l) = scene["labels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["id"] == "e1")
    {
        assert_eq!(l["kind"], "aggregate");
    }
    check_labels(&scene);
}

#[test]
fn without_the_key_edge_labels_work_as_before() {
    // A host label on the representative edge of an aggregated route stays its own (kind edge); no count label appears.
    let labels = json!({"e1": {"text": "calls", "width": 40, "height": 14}});
    let scene = collapsed_scene(Some(labels));
    for l in scene["labels"].as_array().unwrap() {
        assert_eq!(
            (l["kind"].as_str(), l["text"].as_str()),
            (Some("edge"), Some("calls"))
        );
    }
    // The lens likewise.
    let answer = lens_with(
        "layered",
        Some(json!({"k1": {"text": "knows", "width": 40, "height": 14}})),
    );
    let labels = answer["scene"]["labels"].as_array().unwrap();
    assert_eq!(labels.len(), 1, "{labels:?}");
    assert!(labels
        .iter()
        .all(|l| l["kind"] == "edge" && l["text"] == "knows"));
}
