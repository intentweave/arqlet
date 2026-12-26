//! The decoded size of a binary file against the session's byte cap and the 4 GiB of a host without one (#982): every operation
//! that takes a file refuses `tooLarge` for what the columns name, not for what the string table holds once.
use arqlet_model::binary::{self, encode_checkpoint, encode_graph, encode_page, encode_snapshot};
use arqlet_model::{rowhash, Graph, Node, Snapshot, ENGINE_VERSION};
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

const NODES: usize = 200;
const LABEL: usize = 10_000;

fn graph(nodes: usize, label: &str) -> Graph {
    let mut g: Graph = serde_json::from_str(r#"{"nodes":[],"edges":[]}"#).unwrap();
    g.nodes = (0..nodes)
        .map(|i| Node {
            id: format!("n{i:05}"),
            kind: "k".into(),
            label: label.into(),
            parent_id: None,
            shape: Default::default(),
            apex: Default::default(),
            points: None,
        })
        .collect::<Vec<_>>()
        .into();
    g
}

fn record(g: Graph) -> Vec<u8> {
    let mut s: Snapshot = serde_json::from_value(json!({
        "schemaVersion": 1, "engineVersion": ENGINE_VERSION, "revision": 1,
        "graph": {"nodes": [], "edges": []}, "boxes": {}, "routes": [], "recomputedContainers": [],
        "omittedUnresolvedEdges": 0
    }))
    .unwrap();
    s.graph = g;
    encode_snapshot(&s, None).unwrap()
}

fn checkpoint(g: &Graph) -> Vec<u8> {
    encode_checkpoint(g, g.nodes.iter(), g.edges.iter(), None, None).unwrap()
}

/// A diff page that adds the nodes of `g`.
fn page(g: &Graph) -> Vec<u8> {
    let rows = g
        .nodes
        .iter()
        .map(|n| binary::PageRow {
            op: binary::PageOp::Add,
            rank: 0,
            id: n.id.clone(),
            hash: rowhash::hex_to_hash(&rowhash::node_hash(n, None)).unwrap(),
            from: None,
            body: binary::PageBody::Node(n.clone()),
            properties: None,
        })
        .collect();
    let page = binary::Page {
        diff: true,
        revision: 1,
        content_revision: 1,
        next: None,
        rows,
    };
    encode_page(&page, false).unwrap()
}

fn run(s: &mut EngineSession, request: Value, bytes: &[u8]) -> Value {
    serde_json::from_str(&s.run_framed(&request.to_string(), bytes).0).unwrap()
}

/// The files of one graph, each with the request that takes it.
fn files(g: &Graph) -> Vec<(&'static str, Value, Vec<u8>)> {
    let import = json!({"op": "import", "bytes": true, "limit": 10, "scene": false});
    let mut deferred = import.clone();
    deferred["layout"] = json!("defer");
    deferred["graphForm"] = json!("compact");
    vec![
        ("import", import, encode_graph(g).unwrap()),
        ("deferred import", deferred, encode_graph(g).unwrap()),
        (
            "load",
            json!({"op": "load", "bytes": true, "scene": false}),
            record(g.clone()),
        ),
        (
            "resume",
            json!({"op": "build", "action": "resume", "bytes": true}),
            checkpoint(g),
        ),
        (
            "rowsToChange",
            json!({"op": "rowsToChange", "bytes": true}),
            page(g),
        ),
    ]
}

fn opened(cap: Option<u64>) -> EngineSession {
    let mut s = EngineSession::new();
    let small = json!({"op": "import", "graph": graph(1, "a"), "limit": 10});
    assert_eq!(s.run_value(&small)["ok"], true);
    if let Some(cap) = cap {
        let limit = json!({"op": "sessionLimit", "maxBytes": cap});
        assert_eq!(s.run_value(&limit)["ok"], true);
    }
    s
}

fn streamed(s: &mut EngineSession, file: &[u8]) -> Value {
    let request = json!({"op": "load", "bytes": true, "scene": false}).to_string();
    let mut loader = s.record_loader(&request);
    let fed = file.chunks(4096).try_for_each(|p| loader.feed(p));
    let answer = match fed.and_then(|()| loader.finish()) {
        Ok(decoded) => s.run_loaded(&request, decoded),
        Err(refusal) => refusal,
    };
    serde_json::from_str(&answer).unwrap()
}

fn assert_refused_by_cap(name: &str, answer: &Value, cap: u64) {
    assert_eq!(answer["ok"], false, "{name}: {answer}");
    assert_eq!(answer["error"], "tooLarge", "{name}: {answer}");
    assert_eq!(answer["cap"], cap, "{name}: {answer}");
    assert!(
        answer["bytes"].as_u64().unwrap() > (NODES * LABEL) as u64,
        "{name}: {answer}"
    );
}

#[test]
fn a_cap_refuses_a_small_file_whose_columns_name_more() {
    const CAP: u64 = 1 << 20;
    let g = graph(NODES, &"x".repeat(LABEL));
    for (name, request, bytes) in files(&g) {
        assert!((bytes.len() as u64) < CAP / 4, "{name}");
        let mut s = opened(Some(CAP));
        let before = s.run_value(&json!({"op": "export"}));
        assert_refused_by_cap(name, &run(&mut s, request, &bytes), CAP);
        assert_eq!(s.run_value(&json!({"op": "export"})), before, "{name}");
    }
    let mut s = opened(Some(CAP));
    assert_refused_by_cap("streamed load", &streamed(&mut s, &record(g)), CAP);
}

#[test]
fn a_file_under_the_cap_is_taken() {
    // 2 MB of labels: the cap counts the session with its drawing, so it has room for that too.
    let g = graph(NODES, &"x".repeat(LABEL));
    for (name, request, bytes) in files(&g) {
        let answer = run(&mut opened(Some(8 << 20)), request, &bytes);
        assert_eq!(answer["ok"], true, "{name}: {answer}");
    }
    let answer = streamed(&mut opened(Some(8 << 20)), &record(g));
    assert_eq!(answer["ok"], true, "{answer}");
}

/// The pages of one `rowsToChange` are summed: each is under the cap, both are not.
#[test]
fn the_pages_of_rows_to_change_are_summed_under_a_cap() {
    let g = graph(60, &"x".repeat(LABEL));
    let one = page(&g);
    let two = [one.clone(), one.clone()].concat();
    let request = json!({"op": "rowsToChange", "bytes": true});
    let answer = run(&mut opened(Some(1 << 20)), request.clone(), &one);
    assert_eq!(answer["ok"], true, "{answer}");
    let answer = run(&mut opened(Some(1 << 20)), request, &two);
    assert_eq!(answer["error"], "tooLarge", "{answer}");
    assert_eq!(answer["cap"], 1 << 20, "{answer}");
}

/// Every node's label is made the one label of 1 MiB (the label column of `NODE`), as in `arqlet-model`'s test.
fn patched(mut bytes: Vec<u8>) -> Vec<u8> {
    let u64_at =
        |b: &[u8], at: usize| u64::from_le_bytes(b[at..at + 8].try_into().unwrap()) as usize;
    let count = u32::from_le_bytes(bytes[28..32].try_into().unwrap()) as usize;
    for i in 0..count {
        let e = 64 + 40 * i;
        let (offset, rows) = (u64_at(&bytes, e + 8), u64_at(&bytes, e + 24));
        if &bytes[e..e + 4] != b"NODE" {
            continue;
        }
        let labels = offset + 2 * (rows * 4).div_ceil(8) * 8;
        let big = bytes[labels..labels + 4].to_vec();
        for row in 1..rows {
            bytes[labels + 4 * row..labels + 4 * row + 4].copy_from_slice(&big);
        }
    }
    bytes
}

#[test]
fn without_a_cap_more_than_4_gib_of_strings_is_refused() {
    let mut g = graph(4_200, "");
    let mut nodes: Vec<Node> = g.nodes.iter().cloned().collect();
    nodes[0].label = "x".repeat(1 << 20);
    g.nodes = nodes.into();
    let too_large = |name: &str, answer: &Value| {
        assert_eq!(answer["ok"], false, "{name}: {answer}");
        assert_eq!(answer["error"], "tooLarge", "{name}: {answer}");
    };
    for (name, mut request, bytes) in files(&g) {
        let bytes = patched(bytes);
        request["verifyCrc"] = json!(false);
        too_large(name, &run(&mut opened(None), request.clone(), &bytes));
        if name == "import" {
            let (answer, _) = arqlet_runtime::dispatch_with(&request.to_string(), &bytes);
            too_large("dispatch_with", &serde_json::from_str(&answer).unwrap());
        }
    }
    // The loader takes `verifyCrc` from its request.
    let request = json!({"op": "load", "bytes": true, "verifyCrc": false}).to_string();
    let mut loader = opened(None).record_loader(&request);
    let file = patched(record(g));
    let refusal = file
        .chunks(1 << 16)
        .try_for_each(|p| loader.feed(p))
        .expect_err("refused while it is fed");
    too_large("streamed load", &serde_json::from_str(&refusal).unwrap());
}
