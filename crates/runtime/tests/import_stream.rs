//! #839, #971 (provisional): a structure-only import (`graphForm: "compact"`, `layout: "defer"`, a bound) read from the request text
//! into the compact columns answers byte for byte what the same request answers on the flat path. The reference is the request
//! as a JSON value (`run_value`, the general reading that builds the typed graph); the candidate is the text (`run`), which takes the
//! streaming path where the request is of the plain shape it can prove equal and the flat path otherwise.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

/// `trees` containment trees of `per` nodes each, with calls between nearby nodes, a cycle, a self-loop and parallel edges.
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
    if ids.len() > 6 {
        edges.push(json!({"id": "loop", "kind": "calls", "source": ids[5], "target": ids[5]}));
        edges.push(json!({"id": "dup", "kind": "calls", "source": ids[5], "target": ids[6]}));
        edges.push(json!({"id": "dup2", "kind": "calls", "source": ids[5], "target": ids[6]}));
    }
    json!({"nodes": nodes, "edges": edges})
}

fn request(graph: &Value, limit: usize) -> Value {
    json!({"op": "import", "graph": graph, "limit": limit, "scene": false, "layout": "defer", "graphForm": "compact"})
}

/// The text of a request as a host writes it: `json!` and `to_string` order the keys by name, which puts the edges of a graph before
/// its nodes, where the streaming path is not taken.
fn text_of(request: &Value, edges_first: bool) -> String {
    let mut rest = request.clone();
    let graph = rest.as_object_mut().unwrap().remove("graph").unwrap();
    let mut parts: Vec<String> = Vec::new();
    for (k, v) in graph
        .as_object()
        .unwrap()
        .iter()
        .filter(|(k, _)| *k != "nodes" && *k != "edges")
    {
        parts.push(format!("{}:{v}", json!(k)));
    }
    let lists = if edges_first {
        ["edges", "nodes"]
    } else {
        ["nodes", "edges"]
    };
    for k in lists {
        if let Some(v) = graph.get(k) {
            parts.push(format!("\"{k}\":{v}"));
        }
    }
    let mut text = rest.to_string();
    text.pop();
    format!("{text},\"graph\":{{{}}}}}", parts.join(","))
}

/// Runs `request` as a value and as text, each in a session of its own; asserts that the answers, the `memory` and the reads are the
/// same; returns the answer.
fn same(request: &Value) -> Value {
    same_text(request, &text_of(request, false))
}

fn same_text(request: &Value, input: &str) -> Value {
    let (mut flat, mut text) = (EngineSession::default(), EngineSession::default());
    let reference = flat.run_value(request);
    let answer: Value = serde_json::from_str(&text.run(input)).unwrap();
    assert_eq!(reference, answer, "the import");
    let memory = json!({"op": "memory"});
    assert_eq!(
        flat.run_value(&memory),
        text.run_value(&memory),
        "memory after the import"
    );
    if reference["ok"] != true {
        return answer;
    }
    let m1 = "repo::module:pkg0/member1";
    let reads = [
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
        json!({"op": "diffRows", "base": {}, "limit": 100}),
        json!({"op": "patch", "patch": {"addNodes": [{"id": "new", "kind": "k", "label": ""}]}}),
        json!({"op": "revisionKey"}),
        json!({"op": "layout"}),
    ];
    for read in reads {
        assert_eq!(flat.run_value(&read), text.run_value(&read), "{read}");
        assert_eq!(flat.run(&read.to_string()), text.run(&read.to_string()));
    }
    assert_eq!(
        flat.run_value(&memory),
        text.run_value(&memory),
        "memory after the reads"
    );
    answer
}

#[test]
fn a_streamed_import_answers_as_the_flat_path_does() {
    let g = graph(40, 100);
    for limit in [1, 7, 200, 1000, 3999] {
        let a = same(&request(&g, limit));
        assert_eq!(a["ok"], true, "{a}");
    }
}

#[test]
fn the_head_fields_in_any_order_and_without_optional_ones() {
    let g = graph(12, 50);
    let r = request(&g, 100);
    let mut shuffled = serde_json::Map::new();
    for key in ["graphForm", "graph", "layout", "limit", "scene", "op"] {
        shuffled.insert(key.into(), r[key].clone());
    }
    same(&Value::Object(shuffled));
    // No `scene`: the answer carries none either way.
    let mut r = r;
    r.as_object_mut().unwrap().remove("scene");
    same(&r);
}

#[test]
fn what_the_flat_path_decides_it_still_decides() {
    let g = graph(8, 40);
    let n = g["nodes"].as_array().unwrap().len();
    let with = |f: &dyn Fn(&mut Value)| {
        let mut g = g.clone();
        f(&mut g);
        request(&g, 60)
    };
    let cases = vec![
        // refusals of the validation
        with(&|g| g["nodes"][5]["id"] = g["nodes"][4]["id"].clone()),
        with(&|g| g["nodes"][5]["id"] = json!("")),
        with(&|g| g["nodes"][5]["parentId"] = json!("no such parent")),
        with(&|g| {
            g["nodes"][0]["parentId"] = g["nodes"][3]["id"].clone();
        }),
        with(&|g| g["edges"][2]["target"] = json!("no such node")),
        with(&|g| g["edges"][2]["source"] = json!("no such node")),
        with(&|g| g["edges"][2]["weight"] = json!(0)),
        with(&|g| g["edges"][3]["id"] = g["edges"][2]["id"].clone()),
        // open ends, shapes, other graph fields
        with(&|g| g["edges"][2]["target"] = Value::Null),
        with(&|g| {
            g["nodes"][7]["shape"] = json!("triangle");
        }),
        with(&|g| {
            g["nodes"][7]["shape"] = json!("polygon");
            g["nodes"][7]["points"] = json!([[0, 0], [1, 0], [1, 1]]);
        }),
        with(&|g| g["defaultDirection"] = json!("tb")),
        with(&|g| g["buses"] = json!([])),
        // the bound
        request(&g, n),
        request(&g, n + 5),
        request(&g, 0),
        request(&g, 1_000_000),
        request(&graph(1, 1), 1),
        request(&json!({"nodes": [], "edges": []}), 5),
    ];
    for r in cases {
        same(&r);
    }
    // The edges before the nodes: the same answer, read the flat way.
    let r = request(&g, 60);
    same_text(&r, &text_of(&r, true));
    // fields of the request the flat path reads
    let r = request(&g, 60);
    for (k, v) in [
        ("options", json!({"direction": "tb"})),
        ("options", json!({})),
        ("omitSource", json!(true)),
        ("nextMark", json!(5)),
        ("unknown", json!(1)),
        ("limit", json!(2.5)),
        ("limit", json!("60")),
        ("layout", json!("now")),
    ] {
        let mut r = r.clone();
        r[k] = v;
        same(&r);
    }
    // Text the fast reading takes as it is: whitespace, escapes and a character beyond the basic plane.
    let mut escaped = g.clone();
    escaped["nodes"][9]["label"] = json!("tab\t \"quote\" \u{1F600} \\");
    same(&request(&escaped, 60));
}

/// An import after an import replaces the session as on the flat path.
#[test]
fn a_second_import_replaces_the_first_as_on_the_flat_path() {
    let (g1, g2) = (graph(10, 30), graph(5, 80));
    let (mut flat, mut text) = (EngineSession::default(), EngineSession::default());
    for (g, limit) in [(&g1, 50), (&g2, 70), (&g1, 20)] {
        let r = request(g, limit);
        assert_eq!(
            flat.run_value(&r),
            serde_json::from_str::<Value>(&text.run(&text_of(&r, false))).unwrap()
        );
        let m = json!({"op": "memory"});
        assert_eq!(flat.run_value(&m), text.run_value(&m));
    }
}

/// Ids that front coding treats differently: multi-byte characters, ids past 65,535 bytes, long shared heads and paths, ids that are
/// prefixes of each other, and the heads of edge ids.
#[test]
fn unicode_long_and_shared_prefix_ids_answer_as_the_flat_path_does() {
    let long = "x".repeat(70_000);
    let heads = [
        "repo::module:",
        "repo::type:",
        "ünï::módule:",
        "日本::モジュール:",
    ];
    let mut nodes = Vec::new();
    let mut ids: Vec<String> = Vec::new();
    for t in 0..30usize {
        let root = format!("{}pkg/日本語-{t}", heads[t % heads.len()]);
        ids.push(root.clone());
        nodes.push(json!({"id": root, "kind": "module", "label": "ü"}));
        let mut parent = root;
        for d in 0..40usize {
            let seg = match d % 4 {
                0 => "ä".repeat(3 + d),
                1 => format!("😀{d}"),
                2 => format!("é{}", "e".repeat(d)),
                _ => d.to_string(),
            };
            let id = format!("{parent}/{seg}");
            nodes.push(json!({"id": id, "kind": "fn", "label": "", "parentId": parent}));
            ids.push(id.clone());
            if d % 13 == 5 {
                // An id that extends a sibling's id.
                let sibling = format!("{id}x");
                nodes.push(json!({"id": sibling, "kind": "fn", "label": "", "parentId": parent}));
                ids.push(sibling);
            }
            parent = id;
        }
    }
    let (a, b) = (format!("h::t:{long}a"), format!("h::t:{long}b"));
    for id in [&a, &b] {
        nodes.push(json!({"id": id, "kind": "fn", "label": ""}));
        ids.push(id.clone());
    }
    let edges: Vec<Value> = (0..ids.len() * 2)
        .map(|k| {
            let id = if k % 5 == 0 {
                format!("日本::edge:{k}")
            } else {
                format!("e{k}")
            };
            json!({"id": id, "kind": "calls", "source": ids[k % ids.len()], "target": ids[(k * 7 + 1) % ids.len()]})
        })
        .collect();
    let g = json!({"nodes": nodes, "edges": edges});
    for limit in [5, 40, 300] {
        let a = same(&request(&g, limit));
        assert_eq!(a["ok"], true, "{a}");
    }
}

/// A refused import leaves no half session (#839): the session before it is as it was, and a new session holds nothing.
#[test]
fn a_refused_import_leaves_the_session_as_it_was() {
    let good = request(&graph(8, 40), 60);
    let mut broken = graph(5, 40);
    // The last check of the streamed reading: a repeated edge id, found when both lists are read.
    broken["edges"][7]["id"] = broken["edges"][2]["id"].clone();
    let broken = text_of(&request(&broken, 60), false);
    // `memory` last: a refused import releases the kept query index (a cache), and `find` builds it again before it is counted.
    let reads = [
        r#"{"op":"export"}"#,
        r#"{"op":"find","query":"member1","limit":20}"#,
        r#"{"op":"memory"}"#,
    ];

    let mut session = EngineSession::default();
    let empty: Vec<String> = reads.iter().map(|r| session.run(r)).collect();
    let refused = session.run(&broken);
    assert!(refused.contains("Duplicate edge: repo::u1"), "{refused}");
    let after: Vec<String> = reads.iter().map(|r| session.run(r)).collect();
    assert_eq!(empty, after);

    session.run(&text_of(&good, false));
    // The reads once first: `export` runs the pending first layout and `find` builds what `memory` then counts.
    for r in reads {
        session.run(r);
    }
    let before: Vec<String> = reads.iter().map(|r| session.run(r)).collect();
    assert_eq!(session.run(&broken), refused);
    let after: Vec<String> = reads.iter().map(|r| session.run(r)).collect();
    assert_eq!(before, after);
}
