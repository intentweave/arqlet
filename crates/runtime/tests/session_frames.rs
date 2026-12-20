//! #600 (provisional, ADR 0046 section 3.3): the framed messages of `layout-command --framed --sessions` (`SessionStore::handle_framed`).
//! A message without a buffer is answered as the line protocol answers it, byte for byte; a request in a session takes a buffer
//! (`import` and `load` with `bytes: true`) and answers a file (`export` with `format: "binary"`); a stateless request takes the graph
//! file of an import; a buffer beside anything else is refused by name. Reference: the same messages as lines (`handle_line`).
use arqlet_runtime::session_store::SessionStore;
use serde_json::{json, Value};

fn graph() -> Value {
    let mut nodes = vec![json!({"id": "root", "kind": "dir", "label": "root"})];
    let mut edges = Vec::new();
    for i in 0..40 {
        nodes.push(json!({"id": format!("n{i}"), "kind": "fn", "label": format!("n{i}"), "parentId": "root"}));
        edges.push(json!({"id": format!("e{i}"), "kind": "calls", "source": format!("n{i}"), "target": format!("n{}", (i * 7 + 1) % 40)}));
    }
    json!({"nodes": nodes, "edges": edges})
}

fn framed(store: &mut SessionStore, message: Value, bytes: &[u8]) -> (Value, Option<Vec<u8>>) {
    let (text, out) = store.handle_framed(&message.to_string(), bytes);
    (serde_json::from_str(&text).unwrap(), out)
}

fn open(store: &mut SessionStore) -> u64 {
    let (a, _) = framed(store, json!({"session": "open"}), &[]);
    assert_eq!(a["ok"], true);
    a["session"].as_u64().unwrap()
}

#[test]
fn a_message_without_bytes_is_the_line_protocols_answer() {
    let (mut by_line, mut by_frame) = (SessionStore::default(), SessionStore::default());
    let g = graph();
    let messages = [
        json!({"session": "open"}),
        json!({"session": 1, "request": {"op": "import", "graph": g, "limit": 20}}),
        json!({"session": 1, "request": {"op": "find", "query": "n1"}}),
        json!({"session": 1, "request": {"op": "export"}}),
        json!({"session": 9, "request": {"op": "export"}}),
        json!({"sessions": "list"}),
        json!({"request": {"op": "import", "graph": g, "limit": 20}}),
        json!({"session": 1, "close": true}),
        json!({"session": "bogus"}),
    ];
    for message in messages {
        let text = message.to_string();
        let (got, out) = by_frame.handle_framed(&text, &[]);
        assert_eq!(got, by_line.handle_line(&text), "{message}");
        assert!(out.is_none());
    }
    // Not an object, not JSON: the line protocol's words.
    for text in ["[\"open\"]", "not json", "null"] {
        assert_eq!(
            by_frame.handle_framed(text, &[]).0,
            by_line.handle_line(text),
            "{text}"
        );
    }
}

#[test]
fn a_session_exports_and_loads_a_snapshot_file() {
    let mut store = SessionStore::default();
    let (a, b) = (open(&mut store), open(&mut store));
    let g = graph();
    let imported = framed(
        &mut store,
        json!({"session": a, "request": {"op": "import", "graph": g, "limit": 20, "scene": false}}),
        &[],
    )
    .0;
    assert_eq!(imported["ok"], true);
    let (answer, file) = framed(
        &mut store,
        json!({"session": a, "request": {"op": "export", "format": "binary"}}),
        &[],
    );
    assert_eq!(
        (&answer["ok"], &answer["bytes"]),
        (&json!(true), &json!(true))
    );
    let file = file.expect("the file");
    let (loaded, out) = framed(
        &mut store,
        json!({"session": b, "request": {"op": "load", "bytes": true, "scene": false}}),
        &file,
    );
    assert_eq!(loaded["ok"], true, "{loaded}");
    assert!(out.is_none());
    let read = |store: &mut SessionStore, id: u64| {
        framed(
            store,
            json!({"session": id, "request": {"op": "export"}}),
            &[],
        )
        .0
    };
    assert_eq!(read(&mut store, a), read(&mut store, b));
    // A cut file: refused by name, the session as it was.
    let before = read(&mut store, b);
    let (bad, _) = framed(
        &mut store,
        json!({"session": b, "request": {"op": "load", "bytes": true}}),
        &file[..file.len() - 9],
    );
    assert_eq!(
        (bad["ok"].clone(), bad["error"].clone()),
        (json!(false), json!("badBinary")),
        "{bad}"
    );
    assert_eq!(read(&mut store, b), before);
}

#[test]
fn a_graph_file_imports_in_a_session_and_without_one() {
    let mut store = SessionStore::default();
    let a = open(&mut store);
    let g = graph();
    let (_, file) = framed(
        &mut store,
        json!({"session": a, "request": {"op": "export", "format": "binary", "graph": g}}),
        &[],
    );
    let file = file.expect("a graph file");
    let want = framed(
        &mut store,
        json!({"request": {"op": "import", "graph": g, "limit": 20}}),
        &[],
    )
    .0;
    let (got, out) = framed(
        &mut store,
        json!({"request": {"op": "import", "bytes": true, "limit": 20}}),
        &file,
    );
    assert_eq!((got, out), (want, None));
    let b = open(&mut store);
    let want = framed(
        &mut store,
        json!({"session": b, "request": {"op": "import", "graph": g, "limit": 20}}),
        &[],
    )
    .0;
    let c = open(&mut store);
    let got = framed(
        &mut store,
        json!({"session": c, "request": {"op": "import", "bytes": true, "limit": 20}}),
        &file,
    )
    .0;
    assert_eq!(got, want);
}

#[test]
fn a_buffer_beside_anything_else_is_refused_by_name() {
    let mut store = SessionStore::default();
    let a = open(&mut store);
    let bytes = [1u8, 2, 3];
    for message in [
        json!({"session": "open"}),
        json!({"sessions": "list"}),
        json!({"session": a, "close": true}),
        json!({"session": a, "request": {"op": "scene"}}),
        json!({"request": {"op": "scene"}}),
    ] {
        let (answer, out) = framed(&mut store, message.clone(), &bytes);
        assert_eq!(answer["ok"], false, "{message}: {answer}");
        assert_eq!(answer["error"], "unexpectedBytes", "{message}: {answer}");
        assert!(out.is_none());
    }
    // The session survives them.
    assert_eq!(
        framed(
            &mut store,
            json!({"session": a, "request": {"op": "memory"}}),
            &[]
        )
        .0["ok"],
        true
    );
}
