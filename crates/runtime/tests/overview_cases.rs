// Changing a case invalidates `overview_digests.txt`: regenerate it from a reference build only, never from the build under test.
// Shared by `overview_index.rs` and `overview_digest.rs` (included, not a test of its own): the graphs, lens groups and request sequences of the
// identity tests. Needs `json`, `Value` and the `Value` helpers in scope; depends on nothing of the engine's API but the request texts.

fn graph(tops: usize, mids: usize, leaves: usize) -> Value {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for t in 0..tops {
        nodes.push(json!({"id": format!("t{t}"), "kind": "dir", "label": format!("t{t}")}));
        for m in 0..mids {
            let mid = format!("t{t}/m{m}");
            nodes
                .push(json!({"id": mid, "kind": "dir", "label": mid, "parentId": format!("t{t}")}));
            for l in 0..leaves {
                nodes.push(json!({"id": format!("{mid}/n{l}"), "kind": "fn", "label": "n", "parentId": mid}));
                edges.push(json!({"id": format!("{mid}/e{l}"), "kind": "call",
                    "source": format!("{mid}/n{l}"), "target": format!("{mid}/n{}", (l + 1) % leaves)}));
            }
            if m > 0 {
                edges.push(
                    json!({"id": format!("{mid}/up"), "kind": "call", "source": format!("{mid}/n0"),
                    "target": format!("t{t}/m{}/n1", m - 1)}),
                );
            }
        }
        edges.push(
            json!({"id": format!("t{t}/x"), "kind": "call", "source": format!("t{t}/m0/n0"),
            "target": format!("t{}/m0/n2", (t + 1) % tops)}),
        );
    }
    edges.push(json!({"id": "self", "kind": "call", "source": "t0/m0/n0", "target": "t0/m0/n0"}));
    edges.push(json!({"id": "par1", "kind": "call", "source": "t0/m0/n0", "target": "t1/m0/n0"}));
    edges.push(json!({"id": "par2", "kind": "call", "source": "t0/m0/n0", "target": "t1/m0/n0"}));
    edges.push(json!({"id": "back", "kind": "call", "source": "t1/m0/n0", "target": "t0/m0/n0"}));
    json!({"nodes": nodes, "edges": edges})
}

/// Leaves grouped by their top folder, or by their top and mid folder.
fn groups(by: usize) -> Value {
    let g = graph(3, 3, 6);
    let mut map = serde_json::Map::new();
    for n in g["nodes"].as_array().unwrap() {
        let id = n["id"].as_str().unwrap();
        if id.contains("/n") {
            let mut parts = id.split('/');
            let (t, m) = (parts.next().unwrap(), parts.next().unwrap());
            map.insert(
                id.into(),
                if by == 0 {
                    json!([format!("g-{t}")])
                } else {
                    json!([format!("g-{t}"), format!("{t}-{m}")])
                },
            );
        }
    }
    Value::Object(map)
}

fn request(options: Value, extra: Value) -> Value {
    let mut r = json!({"op": "overview", "options": options});
    for (k, v) in extra.as_object().unwrap() {
        r[k] = v.clone();
    }
    r
}

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], json!(true), "{answer}");
    answer
}

fn text(mut answer: Value) -> String {
    if answer["overview"]["version"]["epoch"].is_number() {
        answer["overview"]["version"]["epoch"] = json!(0);
    }
    answer.to_string()
}

/// The graph of `graph(3, 3, 6)` with a bus given as data (taps and no node of its own): the overview expands it into a bus node with one edge per tap,
/// so this graph's hierarchy is not the graph's own and its index entry is never carried.
fn graph_with_bus() -> Value {
    let mut g = graph(3, 3, 6);
    let taps: Vec<Value> = (0..4)
        .map(|i| json!({"edge": format!("tap{i}"), "node": format!("t{}/m1/n{i}", i % 3), "toBus": true, "kind": "connects"}))
        .collect();
    g["buses"] = json!([{"id": "can", "kind": "bus", "label": "CAN", "taps": taps}]);
    g
}

fn sequence_on(g: Value, options: &Value) -> Vec<Value> {
    let o = || options.clone();
    let mut first = request(o(), json!({}));
    first["graph"] = g;
    vec![
        first,
        request(o(), json!({})),
        request(o(), json!({"focus": "t1/m1/n2"})),
        request(o(), json!({"focus": "t1/m1/n2"})),
        request(o(), json!({"focus": "t1/m1/n2"})),
        request(o(), json!({"focus": "t2/m0/n1"})),
        request(o(), json!({})),
        request(o(), json!({"nodeBudget": 8})),
        request(
            o(),
            json!({"start": {"carry": true}, "nodeBudget": 12, "expand": ["t0"]}),
        ),
        request(o(), json!({})),
        request(o(), json!({"edgeData": true, "containerStats": true})),
        request(o(), json!({"workBudget": 100000})),
        // Places that are not a plain carry: some nodes by id (a container, a leaf in another one, a leaf that moved to a new parent), with a
        // radius of their own; the rest is laid out around them.
        request(
            o(),
            json!({"start": {"nodes": {
                "t0": {"x": 0.0, "y": 0.0, "r": 400.0},
                "t0/m0/n1": {"x": 30.0, "y": -20.0, "r": 12.0},
                "t1/m1/n2": {"x": -80.0, "y": 90.0, "r": 9.0, "parent": "t0"},
                "gone": {"x": 1.0, "y": 1.0, "r": 5.0}
            }}}),
        ),
        request(o(), json!({})),
        request(
            o(),
            json!({"start": {"nodes": {"t2": {"x": 5.0, "y": 5.0, "r": 300.0}}}, "nodeBudget": 10}),
        ),
        request(o(), json!({})),
        request(o(), json!({"focus": "t2/m2/n3"})),
    ]
}

/// Every leaf in two groups (a list of paths), some in three, some in none.
fn multi_groups() -> Value {
    let g = graph(3, 3, 6);
    let mut map = serde_json::Map::new();
    for (k, n) in g["nodes"].as_array().unwrap().iter().enumerate() {
        let id = n["id"].as_str().unwrap();
        if id.contains("/n") && k % 7 != 0 {
            let t = id.split('/').next().unwrap();
            let mut paths = vec![
                json!([format!("g-{t}")]),
                json!(["shared", format!("s{}", k % 3)]),
            ];
            if k % 5 == 0 {
                paths.push(json!(["extra"]));
            }
            map.insert(id.into(), Value::Array(paths));
        }
    }
    Value::Object(map)
}


/// The option sets of the identity tests: no clusters of their own, communities, satellites, hubs, a lens's groups, `compressGroups` alone and with groups,
/// several memberships.
fn option_sets() -> Vec<Value> {
    vec![
        json!({"communities": 0}),
        json!({"communities": 4}),
        json!({"communities": 4, "satellites": 0.3}),
        json!({"communities": 0, "groups": groups(0)}),
        json!({"communities": 0, "groups": groups(1), "compressGroups": true}),
        json!({"communities": 4, "groups": groups(1), "hubs": {"minLinks": 3}}),
        // `compressGroups` on its own (no groups: nothing to compress), and with groups.
        json!({"communities": 0, "compressGroups": true}),
        json!({"communities": 4, "compressGroups": true}),
        json!({"communities": 4, "groups": groups(0), "compressGroups": true}),
        // Several memberships: a list of paths, the first the primary place.
        json!({"communities": 0, "groups": multi_groups()}),
        json!({"communities": 4, "groups": multi_groups(), "compressGroups": true}),
    ]
}

/// Every (label, graph, options) of the identity tests: the graph with and without a bus given as data, under each option set.
#[allow(dead_code)]
fn identity_cases() -> Vec<(String, Value, Value)> {
    let mut out = Vec::new();
    for (k, options) in option_sets().into_iter().enumerate() {
        out.push((format!("plain/{k}"), graph(3, 3, 6), options.clone()));
        out.push((format!("bus/{k}"), graph_with_bus(), options));
    }
    out
}
