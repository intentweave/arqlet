//! #930 (provisional): typed requests on a resident session. `EngineSession::handle(Request) -> Response` and
//! `handle_framed` answer what `run` answers for the same request as JSON text, byte for byte, and the typed call writes and
//! parses no JSON text.
use arqlet_model::{Graph, GraphPatch};
use arqlet_runtime::engine_session::EngineSession;
use arqlet_runtime::protocol::{Edit, Request, Response};
use serde_json::{json, Map, Value};

fn graph() -> Graph {
    serde_json::from_value(json!({
        "nodes": [
            {"id": "g", "kind": "group", "label": "G"},
            {"id": "a", "kind": "fn", "label": "A", "parentId": "g"},
            {"id": "b", "kind": "fn", "label": "B", "parentId": "g"},
            {"id": "c", "kind": "fn", "label": "C"}],
        "edges": [
            {"id": "ab", "kind": "calls", "source": "a", "target": "b"},
            {"id": "bc", "kind": "calls", "source": "b", "target": "c"},
            {"id": "ca", "kind": "calls", "source": "c", "target": "a"},
            {"id": "cc", "kind": "calls", "source": "c", "target": "c"}]
    }))
    .unwrap()
}

fn body(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

fn import() -> Request {
    Request::Import {
        graph: Box::new(graph()),
        limit: 100,
        options: None,
    }
}

/// Both sessions answer each step: the JSON one through `run`, the typed one through `handle`.
fn same(
    json_side: &mut EngineSession,
    typed_side: &mut EngineSession,
    request: Request,
    as_json: Value,
) -> Value {
    let expected = json_side.run(&as_json.to_string());
    let response = typed_side.handle(request);
    assert_eq!(response.to_json(), expected, "{as_json}");
    serde_json::from_str(&expected).unwrap()
}

#[test]
fn run_and_handle_agree() {
    let (mut a, mut b) = (EngineSession::new(), EngineSession::new());
    let imported = same(
        &mut a,
        &mut b,
        import(),
        json!({"op": "import", "graph": graph(), "limit": 100}),
    );
    assert_eq!(imported["ok"], true);
    let (rev, version) = (
        imported["revision"].as_u64().unwrap(),
        imported["layoutVersion"].as_u64().unwrap(),
    );

    let new = json!({
        "nodes": [{"id": "d", "kind": "fn", "label": "D", "parentId": "g"}],
        "edges": [{"id": "ad", "kind": "calls", "source": "a", "target": "d"}]
    });
    let patched = same(
        &mut a,
        &mut b,
        Request::Patch {
            on: Edit::resident(rev, version),
            patch: serde_json::from_value::<GraphPatch>(new.clone()).unwrap(),
        },
        json!({"op": "patch", "patch": new}),
    );
    assert_eq!(patched["ok"], true, "{patched}");
    let (rev, version) = (
        patched["revision"].as_u64().unwrap(),
        patched["layoutVersion"].as_u64().unwrap(),
    );

    let toggled = same(
        &mut a,
        &mut b,
        Request::Toggle {
            on: Edit::resident(rev, version),
            node_id: "g".into(),
        },
        json!({"op": "toggle", "nodeId": "g"}),
    );
    assert_eq!(toggled["collapsedIds"], json!(["g"]));

    same(
        &mut a,
        &mut b,
        Request::Memory {
            body: body(json!({})),
        },
        json!({"op": "memory"}),
    );
    same(
        &mut a,
        &mut b,
        Request::Export {
            body: body(json!({})),
        },
        json!({"op": "export"}),
    );
    // A stale request is refused the same way.
    let stale = same(
        &mut a,
        &mut b,
        Request::Toggle {
            on: Edit::resident(1, 1),
            node_id: "g".into(),
        },
        json!({"op": "toggle", "nodeId": "g", "expectedRevision": 1, "expectedLayoutVersion": 1}),
    );
    assert_eq!(stale["ok"], false);
}

#[cfg(feature = "query")]
#[test]
fn run_and_handle_agree_on_a_query() {
    let (mut a, mut b) = (EngineSession::new(), EngineSession::new());
    same(
        &mut a,
        &mut b,
        import(),
        json!({"op": "import", "graph": graph(), "limit": 100}),
    );
    let text = "MATCH (n) RETURN count(n) AS c";
    let answer = same(
        &mut a,
        &mut b,
        Request::Query {
            body: body(json!({"query": text})),
        },
        json!({"op": "query", "query": text}),
    );
    assert_eq!(answer["ok"], true, "{answer}");
}

#[test]
fn framed_export_binary_equals_run_framed() {
    let (mut a, mut b) = (EngineSession::new(), EngineSession::new());
    a.run(&json!({"op": "import", "graph": graph(), "limit": 100}).to_string());
    b.handle(import());
    let (text, bytes) = a.run_framed(
        &json!({"op": "export", "format": "binary"}).to_string(),
        &[],
    );
    let (response, typed_bytes) = b.handle_framed(
        Request::Export {
            body: body(json!({"format": "binary"})),
        },
        &[],
    );
    assert_eq!(response.to_json(), text);
    assert!(bytes.is_some());
    assert_eq!(typed_bytes, bytes);
    // A buffer a request does not use is refused, as `run_framed` refuses it.
    let (refused, none) = b.handle_framed(
        Request::Memory {
            body: body(json!({})),
        },
        &[1],
    );
    assert!(none.is_none());
    assert_eq!(
        refused.to_json(),
        a.run_framed(&json!({"op": "memory"}).to_string(), &[1]).0
    );
    assert!(matches!(refused, Response::Answer(_)));
}

// ---- The routes of `run` and `handle` share their checks (#938 review). ----

fn both_run(a: &mut EngineSession, b: &mut EngineSession, request: Value) {
    let (x, y) = (a.run(&request.to_string()), b.run(&request.to_string()));
    assert_eq!(x, y);
}

fn refused_alike(a: &mut EngineSession, b: &mut EngineSession) {
    same(
        a,
        b,
        Request::Toggle {
            on: Edit::resident(1, 1),
            node_id: "g".into(),
        },
        json!({"op": "toggle", "nodeId": "g", "expectedRevision": 1, "expectedLayoutVersion": 1}),
    );
    same(
        a,
        b,
        Request::Memory {
            body: body(json!({})),
        },
        json!({"op": "memory"}),
    );
    same(
        a,
        b,
        Request::Export {
            body: body(json!({})),
        },
        json!({"op": "export"}),
    );
}

#[test]
fn a_byte_cap_refuses_the_import_on_both_routes() {
    let (mut a, mut b) = (EngineSession::new(), EngineSession::new());
    both_run(
        &mut a,
        &mut b,
        json!({"op": "sessionLimit", "maxBytes": 1000}),
    );
    let refused = same(
        &mut a,
        &mut b,
        import(),
        json!({"op": "import", "graph": graph(), "limit": 100}),
    );
    assert_eq!(refused["ok"], false, "{refused}");
}

#[test]
fn timings_answer_alike_on_both_routes() {
    let (mut a, mut b) = (EngineSession::new(), EngineSession::new());
    both_run(
        &mut a,
        &mut b,
        json!({"op": "import", "graph": graph(), "limit": 100}),
    );
    let mut from_run: Value =
        serde_json::from_str(&a.run(&json!({"op": "memory", "timings": true}).to_string()))
            .unwrap();
    let mut from_handle: Value = serde_json::from_str(
        &b.handle(Request::Memory {
            body: body(json!({"timings": true})),
        })
        .to_json(),
    )
    .unwrap();
    // The phase times exist only in a build with the clock (`benchmark-timings`); both routes then add them, and their numbers
    // differ from run to run: compared without them.
    assert_eq!(
        from_run.get("timings").is_some(),
        from_handle.get("timings").is_some()
    );
    from_run.as_object_mut().unwrap().remove("timings");
    from_handle.as_object_mut().unwrap().remove("timings");
    assert_eq!(from_run, from_handle);
}

#[test]
fn a_compact_session_answers_alike() {
    let (mut a, mut b) = (EngineSession::new(), EngineSession::new());
    let import = json!({"op": "import", "graph": graph(), "limit": 2, "layout": "defer", "graphForm": "compact", "scene": false});
    both_run(&mut a, &mut b, import);
    refused_alike(&mut a, &mut b);
}

#[test]
fn a_bounded_session_answers_alike() {
    let (mut a, mut b) = (EngineSession::new(), EngineSession::new());
    both_run(
        &mut a,
        &mut b,
        json!({"op": "import", "graph": graph(), "limit": 2}),
    );
    refused_alike(&mut a, &mut b);
    let patch = json!({"nodes": [{"id": "z", "kind": "fn", "label": "Z"}], "edges": []});
    same(
        &mut a,
        &mut b,
        Request::Patch {
            on: Edit::resident(0, 0),
            patch: serde_json::from_value(patch.clone()).unwrap(),
        },
        json!({"op": "patch", "patch": patch, "expectedRevision": 0, "expectedLayoutVersion": 0}),
    );
}

#[test]
fn an_open_build_refuses_alike() {
    let (mut a, mut b) = (EngineSession::new(), EngineSession::new());
    both_run(&mut a, &mut b, json!({"op": "build", "action": "begin"}));
    refused_alike(&mut a, &mut b);
    same(
        &mut a,
        &mut b,
        import(),
        json!({"op": "import", "graph": graph(), "limit": 100}),
    );
}

#[test]
fn a_pending_layout_answers_alike() {
    let (mut a, mut b) = (EngineSession::new(), EngineSession::new());
    both_run(
        &mut a,
        &mut b,
        json!({"op": "import", "graph": graph(), "limit": 100, "layout": "defer"}),
    );
    refused_alike(&mut a, &mut b);
}

// ---- Refusals by name (#938 review). ----

#[test]
fn handle_framed_refuses_an_import_by_name() {
    let mut s = EngineSession::new();
    for bytes in [&[][..], &[1, 2, 3][..]] {
        let (response, out) = s.handle_framed(import(), bytes);
        let answer: Value = serde_json::from_str(&response.to_json()).unwrap();
        assert_eq!(answer["ok"], false, "{answer}");
        assert_eq!(answer["error"], "badRequest", "{answer}");
        assert!(
            answer["reason"].as_str().unwrap().contains("handle_framed"),
            "{answer}"
        );
        assert!(out.is_none());
    }
    // The session took nothing: it has no view.
    let memory = s
        .handle(Request::Export {
            body: body(json!({})),
        })
        .to_json();
    assert!(memory.contains(r#""ok":false"#), "{memory}");
}

#[test]
fn a_snapshot_in_a_typed_edit_is_refused_by_name() {
    let mut s = EngineSession::new();
    s.handle(import());
    let exported: Value = serde_json::from_str(
        &s.handle(Request::Export {
            body: body(json!({})),
        })
        .to_json(),
    )
    .unwrap();
    let snapshot: arqlet_model::Snapshot =
        serde_json::from_value(exported["snapshot"].clone()).unwrap();
    let mut on = Edit::resident(snapshot.revision, snapshot.layout_version);
    on.snapshot = Box::new(snapshot);
    let answer: Value = serde_json::from_str(
        &s.handle(Request::Toggle {
            on,
            node_id: "g".into(),
        })
        .to_json(),
    )
    .unwrap();
    assert_eq!(answer["ok"], false, "{answer}");
    assert_eq!(answer["error"], "badRequest", "{answer}");
    assert!(
        answer["reason"]
            .as_str()
            .unwrap()
            .contains("Edit::resident"),
        "{answer}"
    );
}
