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
