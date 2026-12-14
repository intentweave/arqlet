//! Provisional (#769): the declared ports of a collapsed container keep their host ids. A route end of an edge bound to
//! a port of the container, or lifted from a member port that the container's port feeds, ends at that port; a lifted
//! end without a matching container port has an automatic port, and `standsFor` names the member ports it stands for.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn port(id: &str, node: &str, side: &str, offset: f64) -> Value {
    json!({"id": id, "nodeId": node, "side": side, "offset": offset})
}

fn bind(edge: &str, source: Option<&str>, target: Option<&str>) -> Value {
    json!({"edgeId": edge, "sourcePort": source, "targetPort": target})
}

/// Module `m` with ports on three sides, members `a`, `b`, `c` with their own ports. The feed edges `fin` and `fout`
/// join a container port to a member port. Edges cross the border in both directions; `back` runs from the outside
/// into `c`, a cycle runs through the outside, `l1` and `l1b` are parallel, `loop` is a self-loop outside.
fn graph() -> Value {
    let node = |id: &str, parent: Option<&str>| {
        let mut n = json!({"id": id, "kind": "block", "label": id});
        if let Some(p) = parent {
            n["parentId"] = json!(p);
        }
        n
    };
    let edge =
        |id: &str, s: &str, t: &str| json!({"id": id, "kind": "wire", "source": s, "target": t});
    json!({
        "nodes": [node("ext", None), node("ext2", None), node("m", None),
            node("a", Some("m")), node("b", Some("m")), node("c", Some("m"))],
        "edges": [
            edge("direct", "ext", "m"), edge("fin", "m", "a"), edge("ab", "a", "b"), edge("fout", "b", "m"),
            edge("direct_out", "m", "ext2"),
            edge("l1", "ext", "a"), edge("l1b", "ext", "a"), edge("l2", "b", "ext2"),
            edge("back", "ext2", "c"), edge("cyc", "ext2", "ext"), edge("loop", "ext", "ext"),
            edge("inner_loop", "a", "a"),
        ],
        "ports": [
            port("m.in", "m", "left", 0.4), port("m.out", "m", "right", 0.6), port("m.ctl", "m", "top", 0.5),
            port("a.in", "a", "left", 0.5), port("b.out", "b", "right", 0.5), port("c.p", "c", "top", 0.5),
            port("a.o", "a", "right", 0.5), port("b.i", "b", "left", 0.5),
        ],
        "edgePorts": [
            bind("direct", None, Some("m.in")), bind("fin", Some("m.in"), Some("a.in")),
            bind("ab", Some("a.o"), Some("b.i")), bind("fout", Some("b.out"), Some("m.out")),
            bind("direct_out", Some("m.out"), None),
            bind("l1", None, Some("a.in")), bind("l1b", None, Some("a.in")), bind("l2", Some("b.out"), None),
            bind("back", None, Some("c.p")),
        ],
    })
}

fn import(g: &Value) -> Value {
    let r = call(json!({"op": "import", "graph": g, "limit": 100}));
    assert_eq!(r["ok"], true, "{r}");
    r["snapshot"].clone()
}

fn toggled(s: &Value, id: &str) -> Value {
    let r = call(json!({"op": "toggle", "snapshot": s, "nodeId": id,
        "expectedRevision": s["revision"], "expectedLayoutVersion": s["layoutVersion"]}));
    assert_eq!(r["ok"], true, "{r}");
    r["snapshot"].clone()
}

fn scene(s: &Value) -> Value {
    let r = call(json!({"op": "scene", "snapshot": s}));
    assert_eq!(r["ok"], true, "{r}");
    r["scene"].clone()
}

fn scene_ports(s: &Value) -> Vec<Value> {
    scene(s)["ports"].as_array().unwrap().clone()
}

fn end<'a>(ports: &'a [Value], edge: &str, endpoint: &str) -> &'a Value {
    ports
        .iter()
        .find(|p| p["edgeId"] == edge && p["endpoint"] == endpoint)
        .unwrap_or_else(|| panic!("no {endpoint} port of {edge}"))
}

#[test]
fn collapsed_ends_keep_the_declared_ports() {
    let open = import(&graph());
    let collapsed = toggled(&open, "m");
    assert!(collapsed["collapsedIds"]
        .as_array()
        .unwrap()
        .contains(&json!("m")));
    let ports = scene_ports(&collapsed);
    // Bound to the container's own port: unchanged by the collapse.
    assert_eq!(end(&ports, "direct", "target")["id"], "m.in");
    assert_eq!(end(&ports, "direct_out", "source")["id"], "m.out");
    // Lifted from a member port that a container port feeds: ends at the container port, on its declared side.
    for (edge, endpoint, id, side, member) in [
        ("l1", "target", "m.in", "left", "a.in"),
        ("l1b", "target", "m.in", "left", "a.in"),
        ("l2", "source", "m.out", "right", "b.out"),
    ] {
        let p = end(&ports, edge, endpoint);
        assert_eq!(
            (p["id"].as_str(), p["side"].as_str(), p["nodeId"].as_str()),
            (Some(id), Some(side), Some("m")),
            "{edge}"
        );
        assert_eq!(p["explicit"], true);
        assert_eq!(p["standsFor"], json!([member]), "{edge}");
    }
    // No container port feeds `c.p`: an automatic port that names the member port.
    let p = end(&ports, "back", "target");
    assert_eq!(p["id"], "auto:back:target");
    assert_eq!(p["explicit"], false);
    assert_eq!(p["nodeId"], "m");
    assert_eq!(p["standsFor"], json!(["c.p"]));
    // An end that did not move names nothing.
    assert!(end(&ports, "direct", "target").get("standsFor").is_none());
    assert!(end(&ports, "cyc", "source").get("standsFor").is_none());
    // Logical direction: `back` runs from `ext2` to the module; the cycle and the loop are drawn.
    let drawn = scene(&collapsed);
    let routes = drawn["routes"].as_array().unwrap();
    for (id, s, t) in [
        ("back", "ext2", "m"),
        ("cyc", "ext2", "ext"),
        ("l2", "m", "ext2"),
        ("loop", "ext", "ext"),
    ] {
        let r = routes
            .iter()
            .find(|r| r["id"] == id)
            .unwrap_or_else(|| panic!("{id}"));
        assert_eq!(
            (r["source"].as_str(), r["target"].as_str()),
            (Some(s), Some(t)),
            "{id}"
        );
    }
    // Hidden inside the collapsed module.
    assert!(!ports
        .iter()
        .any(|p| p["edgeId"] == "inner_loop" || p["edgeId"] == "ab"));
}

#[test]
fn expanding_restores_the_member_ports() {
    let open = import(&graph());
    let again = toggled(&toggled(&open, "m"), "m");
    let ports = scene_ports(&again);
    assert_eq!(end(&ports, "l1", "target")["id"], "a.in");
    assert_eq!(end(&ports, "l2", "source")["id"], "b.out");
    assert_eq!(end(&ports, "back", "target")["id"], "c.p");
    assert!(ports.iter().all(|p| p.get("standsFor").is_none()));
    assert_eq!(ports, scene_ports(&open));
}

#[test]
fn the_same_answer_for_any_thread_count() {
    let one = call(json!({"op": "import", "graph": graph(), "limit": 100, "threads": 1}));
    let four = call(json!({"op": "import", "graph": graph(), "limit": 100, "threads": 4}));
    let c = |r: &Value| scene_ports(&toggled(&r["snapshot"], "m"));
    assert_eq!(c(&one), c(&four));
}

#[test]
fn without_declared_container_ports_nothing_is_named_by_a_container_port() {
    let mut g = graph();
    g["ports"] = json!([port("a.in", "a", "left", 0.5), port("c.p", "c", "top", 0.5)]);
    g["edgePorts"] = json!([
        bind("l1", None, Some("a.in")),
        bind("back", None, Some("c.p"))
    ]);
    let ports = scene_ports(&toggled(&import(&g), "m"));
    let p = end(&ports, "l1", "target");
    assert_eq!(
        (p["id"].as_str(), p["explicit"].as_bool()),
        (Some("auto:l1:target"), Some(false))
    );
}

#[test]
fn a_graph_without_any_port_has_no_stands_for_anywhere() {
    let mut g = graph();
    g["ports"] = json!([]);
    g["edgePorts"] = json!([]);
    let collapsed = toggled(&import(&g), "m");
    let text = scene(&collapsed).to_string();
    assert!(!text.contains("standsFor"), "{text}");
    assert!(!collapsed.to_string().contains("StandsFor"));
    let built = arqlet_scene::build_scene(&serde_json::from_value(collapsed).unwrap()).unwrap();
    let columns = arqlet_runtime::columns::SceneColumns::from_scene(&built).describe();
    assert!(columns.get("portStandsFor").is_none());
}

#[test]
fn the_columnar_scene_agrees_with_the_json_scene() {
    let collapsed = toggled(&import(&graph()), "m");
    let json_ports = scene_ports(&collapsed);
    let built = arqlet_scene::build_scene(&serde_json::from_value(collapsed).unwrap()).unwrap();
    let columns = arqlet_runtime::columns::SceneColumns::from_scene(&built).describe();
    let by_port = columns["portStandsFor"].as_array().unwrap();
    assert_eq!(by_port.len(), json_ports.len());
    for (i, p) in json_ports.iter().enumerate() {
        assert_eq!(columns["portIds"][i], p["id"]);
        assert_eq!(
            by_port[i],
            p.get("standsFor").cloned().unwrap_or(json!([])),
            "{p}"
        );
    }
    assert!(by_port
        .iter()
        .any(|s| s.as_array().is_some_and(|s| !s.is_empty())));
}
