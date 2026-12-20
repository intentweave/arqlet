//! #600 (provisional, ADR 0046 section 3.3): the stateless `dispatch` with a buffer (`dispatch_with`). `import` with `bytes: true`
//! takes the graph file beside the request and answers byte for byte what `dispatch` answers for the same request with the graph as
//! JSON; a buffer beside any other request, and `bytes: true` without one, are refused by name; a cut or flipped file is refused as
//! a session's import refuses it. Reference: `dispatch` on the JSON request.
use arqlet_model::binary::encode_graph;
use arqlet_model::Graph;
use arqlet_runtime::engine_session::EngineSession;
use arqlet_runtime::{dispatch, dispatch_with};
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
            let mut n = json!({"id": id, "kind": if i == 0 { "module" } else if i % 4 == 0 { "type" } else { "fn" },
                "label": if i % 5 == 0 { format!("label \u{e4}\u{1F600} {i}") } else { String::new() }});
            if i > 0 {
                n["parentId"] = json!(ids[t * per + (i - 1) / 3]);
            }
            ids.push(id);
            nodes.push(n);
        }
    }
    let mut edges = Vec::new();
    for (k, id) in ids.iter().enumerate() {
        edges.push(json!({"id": format!("e{k}"), "kind": "calls", "source": id, "target": ids[(k * 7 + 3) % ids.len()]}));
        if k % 3 != 0 {
            edges.push(json!({"id": format!("u{k}"), "kind": "uses", "source": id, "target": ids[(k + 1) % ids.len()], "weight": 1 + k % 4}));
        }
    }
    edges.push(json!({"id": "loop", "kind": "calls", "source": ids[5], "target": ids[5]}));
    edges.push(json!({"id": "dup", "kind": "calls", "source": ids[5], "target": ids[6]}));
    edges.push(json!({"id": "dup2", "kind": "calls", "source": ids[5], "target": ids[6]}));
    json!({"nodes": nodes, "edges": edges})
}

fn file_of(graph: &Value) -> Vec<u8> {
    let parsed: Graph = serde_json::from_value(graph.clone()).unwrap();
    encode_graph(&parsed).unwrap()
}

fn answer(request: &Value, bytes: &[u8]) -> (Value, Option<Vec<u8>>) {
    let (text, out) = dispatch_with(&request.to_string(), bytes);
    (serde_json::from_str(&text).unwrap(), out)
}

#[test]
fn an_import_from_a_file_answers_as_the_json_import_does() {
    let g = graph(6, 30);
    let file = file_of(&g);
    for limit in [1u64, 7, 40, 1000] {
        for extra in [
            json!({}),
            json!({"options": {"direction": "tb"}}),
            json!({"timings": false}),
        ] {
            let mut json_request = json!({"op": "import", "graph": g, "limit": limit});
            let mut file_request = json!({"op": "import", "bytes": true, "limit": limit});
            for (k, v) in extra.as_object().unwrap() {
                json_request[k] = v.clone();
                file_request[k] = v.clone();
            }
            let want = dispatch(&json_request.to_string());
            let (got, out) = dispatch_with(&file_request.to_string(), &file);
            assert_eq!(got, want, "limit {limit} {extra}");
            assert!(out.is_none());
            assert_eq!(serde_json::from_str::<Value>(&got).unwrap()["ok"], true);
        }
    }
    // The limits of the file's own reading.
    let want = dispatch(&json!({"op": "import", "graph": g, "limit": 40}).to_string());
    let request = json!({"op": "import", "bytes": true, "limit": 40, "verifyCrc": false, "maxFileBytes": 1u64 << 30});
    assert_eq!(dispatch_with(&request.to_string(), &file).0, want);
}

#[test]
fn a_request_without_a_buffer_is_dispatch() {
    let g = graph(2, 10);
    let request = json!({"op": "import", "graph": g, "limit": 100}).to_string();
    assert_eq!(dispatch_with(&request, &[]), (dispatch(&request), None));
    let garbage = "not json";
    assert_eq!(dispatch_with(garbage, &[]).0, dispatch(garbage));
}

#[test]
fn a_buffer_is_taken_by_nothing_else() {
    let g = graph(2, 10);
    let file = file_of(&g);
    let bytes = [1u8, 2, 3];
    for request in [
        json!({"op": "import", "graph": g, "limit": 100}),
        json!({"op": "scene"}),
        json!({"op": "load", "snapshot": {}}),
        json!({"op": "export", "format": "binary"}),
    ] {
        let (a, out) = answer(&request, &file);
        assert_eq!(
            (a["ok"].clone(), a["error"].clone()),
            (json!(false), json!("unexpectedBytes")),
            "{request}"
        );
        assert!(out.is_none());
    }
    // `bytes: true` without a buffer, or on an operation that needs a session.
    let (a, _) = answer(&json!({"op": "import", "bytes": true, "limit": 5}), &[]);
    assert_eq!(a["error"], "badBinary", "{a}");
    for op in ["load", "export", "scene"] {
        let (a, _) = answer(&json!({"op": op, "bytes": true}), &[]);
        assert_eq!(a["ok"], false, "{op}: {a}");
        assert_eq!(a["error"], "badRequest", "{op}: {a}");
    }
    // Both a graph and a file.
    let (a, _) = answer(
        &json!({"op": "import", "bytes": true, "graph": g, "limit": 5}),
        &file,
    );
    assert_eq!(a["error"], "badRequest");
    let (a, _) = answer(
        &json!({"op": "import", "bytes": true, "limit": 5, "maxFileBytes": "x"}),
        &bytes,
    );
    assert_eq!(a["ok"], false, "{a}");
}

/// What a session's import of the same bytes refuses, the stateless call refuses in the same words.
fn same_refusal(bytes: &[u8], what: &str) {
    let request = json!({"op": "import", "bytes": true, "limit": 5});
    let (got, out) = answer(&request, bytes);
    assert!(out.is_none());
    let mut session = EngineSession::new();
    let (reference, _) = session.run_framed(&request.to_string(), bytes);
    let reference: Value = serde_json::from_str(&reference).unwrap();
    assert_eq!(got["ok"], reference["ok"], "{what}: {got} / {reference}");
    if got["ok"] == false {
        assert_eq!(got["error"], reference["error"], "{what}");
        assert_eq!(got["reason"], reference["reason"], "{what}");
    }
}

#[test]
fn a_cut_or_flipped_file_is_refused_as_a_sessions_import_refuses_it() {
    let file = file_of(&graph(3, 12));
    for cut in 0..file.len() {
        same_refusal(&file[..cut], &format!("cut {cut}"));
    }
    for at in 0..file.len() {
        let mut bad = file.clone();
        bad[at] ^= 1 << (at % 8);
        same_refusal(&bad, &format!("flip {at}"));
    }
}
