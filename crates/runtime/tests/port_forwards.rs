//! Provisional (#781): a declared port of a container can name the member ports it forwards (`forwards: [{node, port}]`).
//! The link wins over the feed edges of #769, which stay the fallback for a port without it. Nodes and ports that do not
//! exist, or lie outside the container, are refused at import, at `restore` and at `patch`.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn port(id: &str, node: &str, side: &str) -> Value {
    json!({"id": id, "nodeId": node, "side": side, "offset": 0.5})
}

fn bind(edge: &str, source: Option<&str>, target: Option<&str>) -> Value {
    json!({"edgeId": edge, "sourcePort": source, "targetPort": target})
}

fn node(id: &str, parent: Option<&str>) -> Value {
    let mut n = json!({"id": id, "kind": "block", "label": id});
    if let Some(p) = parent {
        n["parentId"] = json!(p);
    }
    n
}

fn edge(id: &str, s: &str, t: &str) -> Value {
    json!({"id": id, "kind": "wire", "source": s, "target": t})
}

/// Module `m` with members `a`, `b`, `c`. `fin` is a feed edge from `m.in` to `a.in`, `fout` one from `b.out` to `m.out`.
/// `l1` enters `a.in`, `l2` leaves `b.out`, `back` enters `c.p`. `m.ctl` declares no feed edge.
fn graph(forwards: Value) -> Value {
    let mut ctl = port("m.ctl", "m", "top");
    if !forwards.is_null() {
        ctl["forwards"] = forwards;
    }
    json!({
        "nodes": [node("ext", None), node("ext2", None), node("m", None),
            node("a", Some("m")), node("b", Some("m")), node("c", Some("m"))],
        "edges": [edge("fin", "m", "a"), edge("fout", "b", "m"), edge("l1", "ext", "a"),
            edge("l2", "b", "ext2"), edge("back", "ext2", "c")],
        "ports": [port("m.in", "m", "left"), port("m.out", "m", "right"), ctl,
            port("a.in", "a", "left"), port("b.out", "b", "right"), port("c.p", "c", "top")],
        "edgePorts": [bind("fin", Some("m.in"), Some("a.in")), bind("fout", Some("b.out"), Some("m.out")),
            bind("l1", None, Some("a.in")), bind("l2", Some("b.out"), None), bind("back", None, Some("c.p"))],
    })
}

fn import_result(g: &Value) -> Value {
    call(json!({"op": "import", "graph": g, "limit": 100}))
}

fn import(g: &Value) -> Value {
    let r = import_result(g);
    assert_eq!(r["ok"], true, "{r}");
    r["snapshot"].clone()
}

fn edit(op: &str, s: &Value, rest: Value) -> Value {
    let mut r = json!({"op": op, "snapshot": s,
        "expectedRevision": s["revision"], "expectedLayoutVersion": s["layoutVersion"]});
    for (k, v) in rest.as_object().unwrap() {
        r[k] = v.clone();
    }
    call(r)
}

fn toggled(s: &Value, id: &str) -> Value {
    let r = edit("toggle", s, json!({"nodeId": id}));
    assert_eq!(r["ok"], true, "{r}");
    r["snapshot"].clone()
}

fn scene_ports(s: &Value) -> Vec<Value> {
    let r = call(json!({"op": "scene", "snapshot": s}));
    assert_eq!(r["ok"], true, "{r}");
    r["scene"]["ports"].as_array().unwrap().clone()
}

fn end(ports: &[Value], edge: &str, endpoint: &str) -> Value {
    ports
        .iter()
        .find(|p| p["edgeId"] == edge && p["endpoint"] == endpoint)
        .unwrap_or_else(|| panic!("no {endpoint} port of {edge}"))
        .clone()
}

/// (port id, explicit, standsFor) of an end of the collapsed module.
fn collapsed_end(g: &Value, edge_id: &str, endpoint: &str) -> (String, bool, Value) {
    let p = end(&scene_ports(&toggled(&import(g), "m")), edge_id, endpoint);
    (
        p["id"].as_str().unwrap().to_string(),
        p["explicit"].as_bool().unwrap(),
        p.get("standsFor").cloned().unwrap_or(json!([])),
    )
}

#[test]
fn an_explicit_link_wins_over_the_feed_edge() {
    // Without `forwards` the feed edge joins `m.in` to `a.in` (#769).
    let (id, explicit, stands) = collapsed_end(&graph(Value::Null), "l1", "target");
    assert_eq!(
        (id.as_str(), explicit, stands),
        ("m.in", true, json!(["a.in"]))
    );
    // `m.ctl` forwards `a.in`: it matches, and the feed edge does not.
    let g = graph(json!([{"node": "a", "port": "a.in"}]));
    let (id, explicit, stands) = collapsed_end(&g, "l1", "target");
    assert_eq!(
        (id.as_str(), explicit, stands),
        ("m.ctl", true, json!(["a.in"]))
    );
    // The other ports are as before.
    let (id, _, stands) = collapsed_end(&g, "l2", "source");
    assert_eq!((id.as_str(), stands), ("m.out", json!(["b.out"])));
}

#[test]
fn a_port_with_a_link_matches_exactly_the_ports_it_names() {
    // No feed edge reaches `c.p`; the link does.
    let g = graph(json!([{"node": "c", "port": "c.p"}]));
    let (id, explicit, stands) = collapsed_end(&g, "back", "target");
    assert_eq!(
        (id.as_str(), explicit, stands),
        ("m.ctl", true, json!(["c.p"]))
    );
    // `a.in` is not named, so `m.ctl` does not take it, and `m.in` still does by its feed edge.
    assert_eq!(collapsed_end(&g, "l1", "target").0, "m.in");
    // Several entries.
    let g = graph(json!([{"node": "a", "port": "a.in"}, {"node": "c", "port": "c.p"}]));
    assert_eq!(collapsed_end(&g, "l1", "target").0, "m.ctl");
    assert_eq!(collapsed_end(&g, "back", "target").0, "m.ctl");
    // A port with a link is never matched by a feed edge: `m.in` forwards `c.p` only, so `l1` gets an automatic port.
    let mut g = graph(Value::Null);
    g["ports"][0]["forwards"] = json!([{"node": "c", "port": "c.p"}]);
    let (id, explicit, stands) = collapsed_end(&g, "l1", "target");
    assert_eq!(
        (id.as_str(), explicit, stands),
        ("auto:l1:target", false, json!(["a.in"]))
    );
    assert_eq!(collapsed_end(&g, "back", "target").0, "m.in");
}

/// `o` holds `m`, which holds `a`; `l1` enters `a.in`. `m.ctl` feeds `a.in` by an edge.
fn nested(forwards: Value) -> Value {
    let mut q = port("o.q", "o", "left");
    q["forwards"] = forwards;
    json!({
        "nodes": [node("ext", None), node("o", None), node("m", Some("o")), node("a", Some("m"))],
        "edges": [edge("feed", "m", "a"), edge("l1", "ext", "a")],
        "ports": [q, port("m.ctl", "m", "left"), port("a.in", "a", "left")],
        "edgePorts": [bind("feed", Some("m.ctl"), Some("a.in")), bind("l1", None, Some("a.in"))],
    })
}

#[test]
fn the_link_is_followed_through_nested_containers() {
    let ends = |g: &Value| {
        let p = end(&scene_ports(&toggled(&import(g), "o")), "l1", "target");
        (
            p["id"].as_str().unwrap().to_string(),
            p["standsFor"].clone(),
        )
    };
    // Named directly, from a node two levels down.
    assert_eq!(
        ends(&nested(json!([{"node": "a", "port": "a.in"}]))),
        ("o.q".to_string(), json!(["a.in"]))
    );
    // Named through the middle container's port, which the feed edge joins to `a.in`.
    assert_eq!(
        ends(&nested(json!([{"node": "m", "port": "m.ctl"}]))),
        ("o.q".to_string(), json!(["a.in"]))
    );
    // The middle container's port forwards `a.in`, and `o.q` forwards that port.
    let mut g = nested(json!([{"node": "m", "port": "m.ctl"}]));
    g["ports"][1]["forwards"] = json!([{"node": "a", "port": "a.in"}]);
    assert_eq!(ends(&g), ("o.q".to_string(), json!(["a.in"])));
}

#[test]
fn bad_links_are_refused_at_import() {
    for (what, forwards) in [
        ("an unknown node", json!([{"node": "nope", "port": "a.in"}])),
        (
            "a node outside the container",
            json!([{"node": "ext", "port": "e.p"}]),
        ),
        (
            "the container itself",
            json!([{"node": "m", "port": "m.in"}]),
        ),
        (
            "an undeclared port",
            json!([{"node": "a", "port": "a.nope"}]),
        ),
        (
            "a port of another node",
            json!([{"node": "a", "port": "c.p"}]),
        ),
        (
            "an unknown key",
            json!([{"node": "a", "port": "a.in", "side": "left"}]),
        ),
    ] {
        let mut g = graph(forwards);
        g["ports"]
            .as_array_mut()
            .unwrap()
            .push(port("e.p", "ext", "left"));
        let r = import_result(&g);
        assert_eq!(r["ok"], false, "{what}: {r}");
        assert!(r.get("snapshot").is_none(), "{what}");
    }
    // The error names the port and the entry.
    let r = import_result(&graph(json!([{"node": "nope", "port": "a.in"}])));
    let text = r["error"].to_string();
    assert!(text.contains("m.ctl") && text.contains("nope"), "{text}");
}

#[test]
fn bad_links_are_refused_at_restore_and_patch_with_nothing_applied() {
    let g = graph(json!([{"node": "c", "port": "c.p"}]));
    let s = import(&g);
    // A restore that carries a port whose link names an unknown node.
    let mut intent = call(json!({"op": "intent", "snapshot": s}))["intent"].clone();
    intent["ports"][2]["forwards"] = json!([{"node": "nope", "port": "c.p"}]);
    let r = edit("restore", &s, json!({"intent": intent}));
    assert_eq!(r["ok"], false, "{r}");
    // An intent without the links does not take them away (a bookmark does not carry them).
    let mut bare = call(json!({"op": "intent", "snapshot": s}))["intent"].clone();
    bare["ports"][2].as_object_mut().unwrap().remove("forwards");
    bare["collapsedIds"] = json!(["m"]);
    let r = edit("restore", &s, json!({"intent": bare}));
    assert_eq!(r["ok"], true, "{r}");
    let p = end(&scene_ports(&r["snapshot"]), "back", "target");
    assert_eq!(p["id"], "m.ctl");
    // A patch that removes the forwarded node, or moves it out of the container, is refused.
    for patch in [
        json!({"removeNodes": ["c"]}),
        json!({"changeNodes": [{"id": "c", "parentId": null}]}),
        json!({"changeNodes": [{"id": "c", "parentId": "ext"}]}),
    ] {
        let r = edit("patch", &s, json!({"patch": patch}));
        assert_eq!(r["ok"], false, "{patch}: {r}");
        assert!(r.get("snapshot").is_none());
    }
    // A patch that leaves the link alone applies.
    let r = edit("patch", &s, json!({"patch": {"removeNodes": ["b"]}}));
    assert_eq!(r["ok"], true, "{r}");
}

#[test]
fn a_patch_gives_what_a_fresh_import_gives() {
    let g = graph(json!([{"node": "a", "port": "a.in"}, {"node": "c", "port": "c.p"}]));
    let patch = json!({"nodes": [node("d", Some("m"))],
        "edges": [edge("l3", "ext", "d"), edge("l4", "d", "ext2")]});
    let patched = edit("patch", &import(&g), json!({"patch": patch}));
    assert_eq!(patched["ok"], true, "{patched}");
    let mut after = g.clone();
    after["nodes"]
        .as_array_mut()
        .unwrap()
        .push(node("d", Some("m")));
    after["edges"]
        .as_array_mut()
        .unwrap()
        .push(edge("l3", "ext", "d"));
    after["edges"]
        .as_array_mut()
        .unwrap()
        .push(edge("l4", "d", "ext2"));
    let fresh = import(&after);
    let left = scene_ports(&toggled(&patched["snapshot"], "m"));
    assert_eq!(left, scene_ports(&toggled(&fresh, "m")));
    assert_eq!(end(&left, "l1", "target")["id"], "m.ctl");
    // The links survive in the source graph of the patched snapshot.
    assert_eq!(
        patched["snapshot"]["sourceGraph"]["ports"][2]["forwards"],
        g["ports"][2]["forwards"]
    );
}

#[test]
fn without_links_nothing_new_is_written_and_the_answer_is_the_same_for_any_thread_count() {
    let g = graph(Value::Null);
    assert!(!import(&g).to_string().contains("forwards"));
    let run = |threads: u64| {
        let g = graph(json!([{"node": "a", "port": "a.in"}]));
        let r = call(json!({"op": "import", "graph": g, "limit": 100, "threads": threads}));
        scene_ports(&toggled(&r["snapshot"], "m"))
    };
    assert_eq!(run(1), run(4));
}

#[test]
fn the_columnar_scene_names_the_forwarded_ports() {
    let g = graph(json!([{"node": "a", "port": "a.in"}]));
    let collapsed = toggled(&import(&g), "m");
    let json_ports = scene_ports(&collapsed);
    let built = arqlet_scene::build_scene(&serde_json::from_value(collapsed).unwrap()).unwrap();
    let columns = arqlet_runtime::columns::SceneColumns::from_scene(&built).describe();
    let by_port = columns["portStandsFor"].as_array().unwrap();
    for (i, p) in json_ports.iter().enumerate() {
        assert_eq!(
            by_port[i],
            p.get("standsFor").cloned().unwrap_or(json!([])),
            "{p}"
        );
    }
    let l1 = json_ports
        .iter()
        .position(|p| p["edgeId"] == "l1" && p["endpoint"] == "target")
        .unwrap();
    assert_eq!(by_port[l1], json!(["a.in"]));
}
