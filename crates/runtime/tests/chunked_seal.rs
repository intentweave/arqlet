//! #971 (provisional): the seal of a chunked build with `graphForm: "compact"` reads the buffer straight into the compact columns
//! (no flat graph) and answers what the flat seal answers. The reference is the same build sealed with `"options": {}`, which the
//! streamed reading does not take (it takes the flat way, then compacts), and `import` of the graph sorted by id.
use arqlet_runtime::engine_session::EngineSession;
use arqlet_runtime::take_streamed_seals;
use serde_json::{json, Value};

fn graph(trees: usize, per: usize) -> Value {
    let mut nodes = Vec::new();
    let mut ids: Vec<String> = Vec::new();
    for t in 0..trees {
        for i in 0..per {
            let id = if i == 0 {
                format!("repo::module:pkg{t}")
            } else {
                format!("{}/member{i}", ids[t * per + (i - 1) / 3])
            };
            let mut n = json!({"id": id, "kind": if i == 0 { "module" } else if i % 4 == 0 { "type" } else { "fn" }, "label": if i % 5 == 0 { format!("label {i}") } else { String::new() }});
            if i > 0 {
                n["parentId"] = json!(ids[t * per + (i - 1) / 3]);
            }
            if i % 11 == 3 {
                n["shape"] = json!("circle");
            }
            ids.push(id);
            nodes.push(n);
        }
    }
    let mut edges = Vec::new();
    for (k, id) in ids.iter().enumerate() {
        edges.push(json!({"id": format!("e{k}"), "kind": "calls", "source": id, "target": ids[(k * 7 + 3) % ids.len()]}));
        if k % 3 != 0 {
            edges.push(json!({"id": format!("repo::u{k}"), "kind": "uses", "source": id, "target": ids[(k + 1) % ids.len()], "weight": 1 + k % 4}));
        }
    }
    edges.push(json!({"id": "loop", "kind": "calls", "source": ids[5], "target": ids[5]}));
    edges.push(json!({"id": "dup", "kind": "calls", "source": ids[5], "target": ids[6]}));
    edges.push(json!({"id": "dup2", "kind": "calls", "source": ids[5], "target": ids[6]}));
    json!({"nodes": nodes, "edges": edges})
}

/// The number of batches `build` sends.
fn batches(g: &Value, size: usize) -> usize {
    let len = |k: &str| g[k].as_array().unwrap().len();
    len("nodes").max(len("edges")).div_ceil(size)
}

/// A build of `graph` in batches of `size` entities, taken in a scrambled order (the seal sorts), not yet sealed.
fn build(g: &Value, size: usize) -> EngineSession {
    let mut s = EngineSession::default();
    let begin = s.run_value(&json!({"op": "build", "action": "begin"}));
    let id = begin["build"]["buildId"].as_u64().unwrap();
    let rows = |k: &str| -> Vec<Value> {
        let mut v = g[k].as_array().unwrap().clone();
        v.reverse();
        let half = v.len() / 2;
        v.rotate_left(half);
        v
    };
    let (nodes, edges) = (rows("nodes"), rows("edges"));
    let part = |v: &[Value], seq: usize| {
        v[(seq * size).min(v.len())..((seq + 1) * size).min(v.len())].to_vec()
    };
    for seq in 0..batches(g, size) {
        let a = s.run_value(&json!({"op": "build", "action": "append", "buildId": id, "seq": seq, "nodes": part(&nodes, seq), "edges": part(&edges, seq)}));
        assert_eq!(a["ok"], true, "{a}");
    }
    s
}

fn seal(limit: usize, extra: Value) -> Value {
    let mut r = json!({"op": "build", "action": "seal", "buildId": 1, "limit": limit, "layout": "defer", "scene": false, "graphForm": "compact"});
    for (k, v) in extra.as_object().unwrap() {
        r[k] = v.clone();
    }
    r
}

fn reads_of(m1: &str) -> Vec<Value> {
    vec![
        json!({"op": "memory"}),
        json!({"op": "find", "query": "member1"}),
        json!({"op": "find", "query": "pkg", "limit": 5}),
        json!({"op": "neighbourhood", "nodeId": m1, "hops": 2}),
        json!({"op": "neighbourhood", "nodeIds": [m1, "repo::module:pkg2"], "hops": 2, "direction": "in"}),
        json!({"op": "details", "nodeId": m1}),
        json!({"op": "details", "nodeId": "repo::module:pkg0"}),
        json!({"op": "details", "edgeId": "e5"}),
        json!({"op": "details", "edgeId": "loop"}),
        json!({"op": "details", "edgeId": "repo::u7"}),
        json!({"op": "details", "nodeId": "no such node"}),
        json!({"op": "scene"}),
        json!({"op": "export"}),
        json!({"op": "exportBinary"}),
        json!({"op": "exportRows"}),
        json!({"op": "revisionKey"}),
        json!({"op": "layout"}),
    ]
}

fn assert_same_reads(a: &mut EngineSession, b: &mut EngineSession) {
    for read in reads_of("repo::module:pkg0/member1") {
        assert_eq!(a.run_value(&read), b.run_value(&read), "{read}");
        assert_eq!(a.run(&read.to_string()), b.run(&read.to_string()));
    }
}

#[test]
fn a_streamed_seal_answers_as_the_flat_seal_does() {
    let g = graph(40, 100);
    for (limit, size) in [(1, 700), (7, 97), (200, 4000), (1000, 1), (3999, 501)] {
        let (mut streamed, mut flat) = (build(&g, size), build(&g, size));
        take_streamed_seals();
        let a = streamed.run_value(&seal(limit, json!({})));
        assert_eq!(
            take_streamed_seals(),
            1,
            "the seal ran streamed, limit {limit}"
        );
        let b = flat.run_value(&seal(limit, json!({"options": {}})));
        assert_eq!(take_streamed_seals(), 0, "`options` takes the flat way");
        assert_eq!(a["ok"], true, "{a}");
        assert_eq!(a, b, "the seal, limit {limit}");
        assert_same_reads(&mut streamed, &mut flat);
    }
}

#[test]
fn a_streamed_seal_is_the_import_of_the_graph_sorted_by_id() {
    let g = graph(12, 50);
    let mut sorted = g.clone();
    for k in ["nodes", "edges"] {
        sorted[k]
            .as_array_mut()
            .unwrap()
            .sort_by(|a, b| a["id"].as_str().unwrap().cmp(b["id"].as_str().unwrap()));
    }
    let mut streamed = build(&g, 64);
    take_streamed_seals();
    let mut answer = streamed.run_value(&seal(100, json!({})));
    assert_eq!(take_streamed_seals(), 1);
    answer.as_object_mut().unwrap().remove("build");
    let mut imported = EngineSession::default();
    let reference = imported.run_value(&json!({"op": "import", "graph": sorted, "limit": 100, "scene": false, "layout": "defer", "graphForm": "compact"}));
    assert_eq!(answer, reference);
    assert_same_reads(&mut streamed, &mut imported);
}

#[test]
fn what_the_flat_seal_decides_it_still_decides() {
    let g = graph(8, 40);
    let n = g["nodes"].as_array().unwrap().len();
    let with = |f: &dyn Fn(&mut Value)| {
        let mut g = g.clone();
        f(&mut g);
        g
    };
    let cases = vec![
        with(&|g| g["nodes"][5]["id"] = g["nodes"][4]["id"].clone()),
        with(&|g| g["nodes"][5]["parentId"] = json!("no such parent")),
        with(&|g| g["nodes"][0]["parentId"] = g["nodes"][3]["id"].clone()),
        with(&|g| g["edges"][3]["target"] = json!("no such node")),
        with(&|g| g["edges"][3]["target"] = Value::Null),
        with(&|g| g["edges"][3]["weight"] = json!(0)),
        with(&|g| g["edges"][4]["id"] = g["edges"][3]["id"].clone()),
        with(&|g| g["nodes"][6]["shape"] = json!("triangle")),
    ];
    for g in cases {
        for limit in [10, n / 2, n - 1, n, n + 5] {
            let (mut streamed, mut flat) = (build(&g, 30), build(&g, 30));
            let a = streamed.run_value(&seal(limit, json!({})));
            assert_eq!(
                take_streamed_seals(),
                0,
                "a fault is the flat path's, limit {limit}"
            );
            let b = flat.run_value(&seal(limit, json!({"options": {}})));
            assert_eq!(a, b, "limit {limit}");
            // A refused seal leaves the buffer open: the same seal asked again gives the same answer.
            if a["ok"] != true {
                assert_eq!(a, streamed.run_value(&seal(limit, json!({}))));
            }
        }
    }
    // A bound of 0.
    let mut s = build(&g, 30);
    let mut f = build(&g, 30);
    assert_eq!(
        s.run_value(&seal(0, json!({}))),
        f.run_value(&seal(0, json!({"options": {}})))
    );
}

/// Streams `request` on one session and the same with `options: {}` (the flat way) on another, asserts which way each ran and that
/// the answers and the reads are the same.
fn same_both_ways(
    a: &mut EngineSession,
    b: &mut EngineSession,
    request: Value,
    streamed: usize,
    why: &str,
) -> Value {
    take_streamed_seals();
    let x = a.run_value(&request);
    assert_eq!(take_streamed_seals(), streamed, "{why}");
    let mut flat = request;
    flat["options"] = json!({});
    let y = b.run_value(&flat);
    assert_eq!(take_streamed_seals(), 0, "{why}");
    assert_eq!(x, y, "{why}");
    x
}

/// A build with a payload is sealed in the flat form (a compact session refuses `payload`): the streamed reading does not take it,
/// and the payload is applied as the flat seal applies it.
#[test]
fn a_build_with_a_payload_is_sealed_flat() {
    let g = graph(6, 40);
    let payload = json!({"nodes": {"repo::module:pkg1": {"owner": "team", "n": 3}}, "edges": {"e5": {"note": "x"}, "loop": {"note": "self"}}});
    let make = || {
        let mut s = build(&g, 50);
        let r = s.run_value(&json!({"op": "build", "action": "append", "buildId": 1, "seq": batches(&g, 50), "payload": payload}));
        assert_eq!(r["ok"], true, "{r}");
        s
    };
    let (mut a, mut b) = (make(), make());
    let sealed = same_both_ways(&mut a, &mut b, seal(30, json!({})), 0, "payload");
    assert_eq!(sealed["ok"], true, "{sealed}");
    assert_same_reads(&mut a, &mut b);
    let d = a.run_value(&json!({"op": "details", "nodeId": "repo::module:pkg1"}));
    assert!(d.to_string().contains("team"), "the payload is held: {d}");
}

/// Ports and edge ports (rows of a batch) are the flat path's, with the same answer.
#[test]
fn ports_and_edge_ports_take_the_flat_way() {
    let g = graph(4, 30);
    let ports = json!([{"id": "p.out", "nodeId": "repo::module:pkg0", "side": "right", "offset": 0.25}, {"id": "p.in", "nodeId": "repo::module:pkg0/member3", "side": "left", "offset": 0.75}]);
    let bound = json!([{"edgeId": "e0", "sourcePort": "p.out", "targetPort": "p.in"}]);
    let make = || {
        let mut s = build(&g, 40);
        let r = s.run_value(&json!({"op": "build", "action": "append", "buildId": 1, "seq": batches(&g, 40), "ports": ports, "edgePorts": bound}));
        assert_eq!(r["ok"], true, "{r}");
        s
    };
    let (mut a, mut b) = (make(), make());
    let sealed = same_both_ways(&mut a, &mut b, seal(20, json!({})), 0, "ports");
    assert_eq!(sealed["ok"], true, "{sealed}");
    assert_same_reads(&mut a, &mut b);
}

/// A seal the reading gives up on after it has let the buffer go (the selection and the ancestors fill the graph, an unresolved end)
/// makes the buffer again: the flat seal then answers as it does for a buffer it never touched, and the reads agree.
#[test]
fn the_flat_seal_after_a_restore_answers_as_ever() {
    // A chain of parents with the one edge at its deepest node: the selection of 1 node has every other node as an ancestor.
    let chain = |open: bool| {
        let mut nodes = Vec::new();
        for i in 0..6 {
            let mut n = json!({"id": format!("c{i}"), "kind": "fn", "label": ""});
            if i > 0 {
                n["parentId"] = json!(format!("c{}", i - 1));
            }
            nodes.push(n);
        }
        let edges = vec![
            json!({"id": "e0", "kind": "calls", "source": "c5", "target": if open { "gone" } else { "c5" }}),
        ];
        json!({"nodes": nodes, "edges": edges})
    };
    for open in [false, true] {
        let g = chain(open);
        let (mut a, mut b) = (build(&g, 3), build(&g, 3));
        let x = same_both_ways(&mut a, &mut b, seal(1, json!({})), 0, "the flat way");
        // The flat seal refuses an end that is no node, and leaves the buffer open: asked again, the same answer.
        assert_eq!(x["ok"], !open, "{x}");
        if open {
            assert_eq!(x, a.run_value(&seal(1, json!({}))));
            assert_eq!(take_streamed_seals(), 0);
        } else {
            assert_same_reads(&mut a, &mut b);
        }
    }
    // Unresolved ends among many nodes: found before the node chunks go, the answer is the flat seal's refusal.
    let mut g = graph(10, 40);
    g["edges"][4]["target"] = json!("no such node");
    g["edges"][9]["source"] = json!("nor this");
    let (mut a, mut b) = (build(&g, 60), build(&g, 60));
    let x = same_both_ways(&mut a, &mut b, seal(50, json!({})), 0, "unresolved ends");
    assert_eq!(x["ok"], false, "{x}");
}

/// `layout: "now"`, `graphForm: "flat"`, `scene: true`, and a `graphForm` that is null or unknown (refused, the buffer open).
#[test]
fn the_other_forms_of_the_seal() {
    let g = graph(10, 40);
    for (extra, streamed, why) in [
        (json!({"layout": "now"}), 0, "layout now"),
        (json!({"graphForm": "flat"}), 0, "graphForm flat"),
        (json!({"scene": true}), 1, "scene true"),
    ] {
        let (mut a, mut b) = (build(&g, 60), build(&g, 60));
        let x = same_both_ways(&mut a, &mut b, seal(50, extra), streamed, why);
        assert_eq!(x["ok"], true, "{why}: {x}");
        assert_same_reads(&mut a, &mut b);
    }
    for bad in [Value::Null, json!("sparse"), json!(3)] {
        let mut s = build(&g, 60);
        let refused = s.run_value(&seal(50, json!({"graphForm": bad})));
        assert_eq!(refused["ok"], false, "{refused}");
        assert!(
            refused["error"].as_str().unwrap().contains("graphForm"),
            "{refused}"
        );
        assert_eq!(take_streamed_seals(), 0);
        // The buffer is open: the same seal with a good form goes through.
        let ok = s.run_value(&seal(50, json!({})));
        assert_eq!(ok["ok"], true, "{ok}");
        assert_eq!(take_streamed_seals(), 1);
    }
}
