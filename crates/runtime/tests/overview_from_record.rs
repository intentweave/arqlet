//! #905 (provisional): an overview on a session loaded from a binary record, without the graph sent again. Acceptance through the
//! session's framed call: the answer equals the one of a session that was sent the graph; a record without its source is refused
//! by name.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn graph() -> Value {
    let mut nodes = vec![json!({"id": "root", "kind": "k", "label": "root"})];
    let mut edges = vec![];
    for i in 0..40 {
        nodes.push(json!({"id": format!("n{i}"), "kind": "k", "label": format!("N{i}"), "parentId": "root"}));
        edges.push(json!({"id": format!("e{i}"), "kind": "calls", "source": format!("n{i}"), "target": format!("n{}", (i * 7 + 1) % 40)}));
    }
    edges.push(json!({"id": "loop", "kind": "calls", "source": "n3", "target": "n3"}));
    json!({"nodes": nodes, "edges": edges})
}

fn framed(s: &mut EngineSession, request: Value, bytes: &[u8]) -> (Value, Option<Vec<u8>>) {
    let (answer, out) = s.run_framed(&request.to_string(), bytes);
    (serde_json::from_str(&answer).unwrap(), out)
}

/// A binary record of an import of `graph()` (`extra`: more export fields), and a new session loaded from it.
fn loaded(extra: Value) -> EngineSession {
    let mut a = EngineSession::new();
    let r = a.run_value(&json!({"op": "import", "graph": graph(), "limit": 1000, "scene": false}));
    assert_eq!(r["ok"], true, "{r}");
    let mut request = json!({"op": "export", "format": "binary"});
    for (k, v) in extra.as_object().unwrap() {
        request[k] = v.clone();
    }
    let (answer, bytes) = framed(&mut a, request, &[]);
    assert_eq!(answer["ok"], true, "{answer}");
    let mut b = EngineSession::new();
    let (answer, _) = framed(
        &mut b,
        json!({"op": "load", "bytes": true, "scene": false}),
        &bytes.unwrap(),
    );
    assert_eq!(answer["ok"], true, "{answer}");
    b
}

fn from_graph(request: Value) -> String {
    let mut s = EngineSession::new();
    let mut request = request;
    request["graph"] = graph();
    s.run_value(&request).to_string()
}

#[test]
fn overviews_on_a_loaded_record_equal_those_on_the_graph() {
    let lens = json!({"lenses": {"flat": {"options": {"communities": 0}}}, "lens": "flat"});
    let mut requests = vec![
        json!({"op": "overview"}),
        json!({"op": "overview", "options": {"communities": 0}}),
        json!({"op": "overview", "start": {"nodes": {"n1": {"x": 3.0, "y": 4.0, "r": 5.0}}}}),
    ];
    let mut with_lens = json!({"op": "overview"});
    for (k, v) in lens.as_object().unwrap() {
        with_lens[k] = v.clone();
    }
    requests.push(with_lens);
    for request in requests {
        let expected = from_graph(request.clone());
        assert!(expected.contains("\"ok\":true"), "{expected}");
        let mut s = loaded(json!({}));
        assert_eq!(s.run_value(&request).to_string(), expected, "{request}");
        // The session keeps the graph it took: a second request needs none either.
        let again = s.run_value(&request).to_string();
        assert!(again.contains("\"ok\":true"), "{again}");
    }
}

#[test]
fn a_record_without_its_source_is_refused_by_name_and_loads_with_it() {
    let mut a = EngineSession::new();
    a.run_value(&json!({"op": "import", "graph": graph(), "limit": 1000, "scene": false}));
    let (answer, bytes) = framed(
        &mut a,
        json!({"op": "export", "format": "binary", "omitSource": true}),
        &[],
    );
    assert_eq!(answer["ok"], true, "{answer}");
    let bytes = bytes.unwrap();
    let mut s = EngineSession::new();
    let (refused, _) = framed(&mut s, json!({"op": "load", "bytes": true}), &bytes);
    assert_eq!(refused["ok"], false, "{refused}");
    assert!(
        refused["error"].as_str().unwrap().contains("sourceDigest"),
        "{refused}"
    );
    // The session has nothing, so an overview without a graph is refused by name too.
    let none = s.run_value(&json!({"op": "overview"}));
    assert!(
        none["error"].as_str().unwrap().contains("no overview yet"),
        "{none}"
    );
    // With the source beside the load, the overview needs no graph.
    let (loaded, _) = framed(
        &mut s,
        json!({"op": "load", "bytes": true, "scene": false, "source": graph()}),
        &bytes,
    );
    assert_eq!(loaded["ok"], true, "{loaded}");
    let request = json!({"op": "overview"});
    assert_eq!(s.run_value(&request).to_string(), from_graph(request));
}

#[test]
fn memory_is_reported_after_the_overview() {
    let mut s = loaded(json!({}));
    s.run_value(&json!({"op": "overview"}));
    let m = s.run_value(&json!({"op": "memory"}));
    assert_eq!(m["ok"], true, "{m}");
}

/// #914: a patch on a loaded record, then an overview: the answer is that of the patched graph sent whole.
#[test]
fn an_overview_after_a_patch_on_a_loaded_record_equals_that_of_the_patched_graph() {
    let patch = json!({
        "nodes": [{"id": "x1", "kind": "k", "label": "X1", "parentId": "root"}],
        "edges": [{"id": "xe1", "kind": "calls", "source": "x1", "target": "n5"}],
        "removeEdges": ["e2"],
    });
    let mut whole = graph();
    whole["nodes"]
        .as_array_mut()
        .unwrap()
        .push(patch["nodes"][0].clone());
    let edges = whole["edges"].as_array_mut().unwrap();
    edges.retain(|e| e["id"] != "e2");
    edges.push(patch["edges"][0].clone());
    let mut a = EngineSession::new();
    let r = a.run_value(&json!({"op": "import", "graph": whole, "limit": 1000, "scene": false}));
    assert_eq!(r["ok"], true, "{r}");
    let expected = a.run_value(&json!({"op": "overview"})).to_string();
    assert!(expected.contains("\"ok\":true"), "{expected}");

    let mut s = loaded(json!({}));
    let r = s.run_value(&json!({"op": "patch", "patch": patch, "scene": false}));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(
        s.run_value(&json!({"op": "overview"})).to_string(),
        expected
    );
}
