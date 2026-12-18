//! #971 (provisional): the seal of a chunked build with `graphForm: "compact"` reads the buffer straight into the compact columns
//! (no flat graph) and answers what the flat seal answers. The reference is the same build sealed with `"options": {}`, which the
//! streamed reading does not take (it takes the flat way, then compacts), and `import` of the graph sorted by id.
use arqlet_runtime::engine_session::EngineSession;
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
    for (seq, (n, e)) in nodes.chunks(size).zip(edges.chunks(size)).enumerate() {
        let a = s.run_value(&json!({"op": "build", "action": "append", "buildId": id, "seq": seq, "nodes": n, "edges": e}));
        assert_eq!(a["ok"], true, "{a}");
    }
    let (done, rest) = (nodes.chunks(size).len(), edges.chunks(size).len());
    for seq in done..rest {
        s.run_value(&json!({"op": "build", "action": "append", "buildId": id, "seq": seq, "edges": edges[seq * size..((seq + 1) * size).min(edges.len())]}));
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
        let a = streamed.run_value(&seal(limit, json!({})));
        let b = flat.run_value(&seal(limit, json!({"options": {}})));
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
    let mut answer = streamed.run_value(&seal(100, json!({})));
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
        for limit in [10, n, n + 5] {
            let (mut streamed, mut flat) = (build(&g, 30), build(&g, 30));
            let a = streamed.run_value(&seal(limit, json!({})));
            let b = flat.run_value(&seal(limit, json!({"options": {}})));
            assert_eq!(a, b, "limit {limit}");
            // A refused seal leaves the buffer open: the same seal asked again gives the same answer.
            if a["ok"] != true {
                assert_eq!(a, streamed.run_value(&seal(limit, json!({}))));
            }
        }
    }
    // A bound of 0 and a payload.
    let mut s = build(&g, 30);
    let mut f = build(&g, 30);
    assert_eq!(
        s.run_value(&seal(0, json!({}))),
        f.run_value(&seal(0, json!({"options": {}})))
    );
}
