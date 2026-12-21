//! #600 step 5 (provisional, ADR 0046 "Decided for step 5"): `query` with `bytes: true` over a graph file, read in place through
//! `GraphView` and the id index `LKUP` (no graph is built), and the export option `lookup: true`. Acceptance: through framed
//! `dispatch_with`, the answers equal those of the same query in a session that imported the graph, on cycles, self-loops, parallel
//! and unresolved edges; a missing id answers the same; a file with `LKUP` and one without answer alike; a damaged file, a wrong
//! `LKUP` order and an out-of-range number are refused by name. Only with the cargo feature `query`.
#![cfg(feature = "query")]
use arqlet_model::binary::{add_lookup, encode_graph, DecodeLimits};
use arqlet_model::Graph;
use arqlet_runtime::dispatch_with;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn graph() -> Value {
    let mut nodes = vec![json!({"id": "pkg", "kind": "package", "label": "pkg"})];
    for i in 0..40usize {
        let mut n = json!({"id": format!("n{i:02}"), "kind": if i % 3 == 0 { "type" } else { "fn" },
            "label": format!("label \u{e4}\u{1F600} {}", i % 7), "parentId": "pkg"});
        if i % 5 == 0 && i > 0 {
            n["parentId"] = json!(format!("n{:02}", i / 5 - 1));
        }
        nodes.push(n);
    }
    let mut edges = Vec::new();
    for i in 0..40usize {
        edges.push(json!({"id": format!("e{i}"), "kind": "calls", "source": format!("n{i:02}"), "target": format!("n{:02}", (i * 7 + 3) % 40)}));
        if i % 3 != 0 {
            edges.push(
                json!({"id": format!("u{i}"), "kind": "uses", "weight": 1 + i % 4,
                "source": format!("n{i:02}"), "target": format!("n{:02}", (i + 1) % 40)}),
            );
        }
    }
    // A cycle, a self-loop, parallel edges and an unresolved edge.
    edges.push(json!({"id": "c1", "kind": "calls", "source": "n01", "target": "n02"}));
    edges.push(json!({"id": "c2", "kind": "calls", "source": "n02", "target": "n01"}));
    edges.push(json!({"id": "loop", "kind": "calls", "source": "n05", "target": "n05"}));
    edges.push(json!({"id": "dup", "kind": "calls", "source": "n05", "target": "n06"}));
    edges.push(json!({"id": "dup2", "kind": "calls", "source": "n05", "target": "n06"}));
    edges.push(json!({"id": "lost", "kind": "calls", "source": "n07", "target": null}));
    json!({"nodes": nodes, "edges": edges})
}

fn fixture() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/fixtures/small.json"
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn file_of(graph: &Value, lookup: bool) -> Vec<u8> {
    let parsed: Graph = serde_json::from_value(graph.clone()).unwrap();
    let bytes = encode_graph(&parsed).unwrap();
    if lookup {
        add_lookup(&bytes, &DecodeLimits::default()).unwrap()
    } else {
        bytes
    }
}

fn framed(request: &Value, bytes: &[u8]) -> Value {
    let (text, out) = dispatch_with(&request.to_string(), bytes);
    assert!(out.is_none());
    serde_json::from_str(&text).unwrap()
}

/// The reference: a session that imported the graph and runs the same query.
fn reference(graph: &Value, request: &Value) -> Value {
    let mut s = EngineSession::new();
    let imported =
        s.run_value(&json!({"op": "import", "graph": graph, "limit": 10000, "scene": false}));
    assert_eq!(imported["ok"], true, "{imported}");
    s.run_value(request)
}

const QUERIES: [&str; 9] = [
    "MATCH (n) RETURN n.id, n.kind, n.label, n.parentId ORDER BY n.id",
    "MATCH (a)-[r]->(b) RETURN a.id, type(r), r.id, r.weight, b.id ORDER BY r.id",
    "MATCH (a)-[r:calls]->(a) RETURN a.id, r.id",
    "MATCH (a)-[r]->(b) WITH a, b, count(r) AS k WHERE k > 1 RETURN a.id, b.id, k",
    "MATCH (a)-[:calls]->(b)-[:calls]->(a) WHERE a.id < b.id RETURN a.id, b.id ORDER BY a.id",
    "MATCH (n) WHERE n.id = 'nope' RETURN n.id",
    "MATCH (n {id: 'n07'})-[r]->(m) RETURN r.id, m.id ORDER BY r.id",
    "MATCH (n)-[*1..2]->(m {id: 'n06'}) RETURN DISTINCT n.id ORDER BY n.id",
    "MATCH (m) WHERE m.parentId = 'pkg' RETURN count(m)",
];

#[test]
fn a_query_over_a_file_answers_as_over_the_imported_graph() {
    for (name, g) in [("generated", graph()), ("small fixture", fixture())] {
        let with = file_of(&g, true);
        let without = file_of(&g, false);
        assert_ne!(with, without);
        for query in QUERIES {
            let want = reference(&g, &json!({"op": "query", "query": query}));
            assert_eq!(want["ok"], true, "{name}: {query}: {want}");
            let request = json!({"op": "query", "bytes": true, "query": query});
            for (which, file) in [("with LKUP", &with), ("without LKUP", &without)] {
                let got = framed(&request, file);
                assert_eq!(got, want, "{name} {which}: {query}");
                if query == QUERIES[0] || query == QUERIES[2] {
                    assert!(got["rowCount"].as_u64().unwrap() > 0, "{name}: {query}");
                }
            }
        }
        // Parameters and limits travel as in a stateless query.
        let request = json!({"op": "query", "query": "MATCH (n) WHERE n.id = $id RETURN n.label", "params": {"id": "n03"}, "maxRows": 5});
        let want = reference(&g, &request);
        let mut framed_request = request.clone();
        framed_request["bytes"] = json!(true);
        assert_eq!(framed(&framed_request, &with), want, "{name}");
    }
}

#[test]
fn a_missing_id_answers_the_same_with_and_without_the_index() {
    let g = graph();
    let query = json!({"op": "query", "query": "MATCH (n {id: 'zzz'}) RETURN n.id"});
    let want = reference(&g, &query);
    let mut request = query.clone();
    request["bytes"] = json!(true);
    for lookup in [true, false] {
        let got = framed(&request, &file_of(&g, lookup));
        assert_eq!(got, want);
        assert_eq!(got["rowCount"], 0);
    }
}

#[test]
fn export_writes_the_index_on_request_and_the_same_bytes_as_the_model() {
    let g = graph();
    let mut s = EngineSession::new();
    let (answer, _) = s.run_framed(
        &json!({"op": "import", "graph": g, "limit": 10000, "scene": false}).to_string(),
        &[],
    );
    assert!(answer.contains("\"ok\":true"), "{answer}");
    for graph_option in [json!(true), g.clone()] {
        let (plain, plain_bytes) = s.run_framed(
            &json!({"op": "export", "format": "binary", "graph": graph_option}).to_string(),
            &[],
        );
        let (indexed, indexed_bytes) = s.run_framed(
            &json!({"op": "export", "format": "binary", "graph": graph_option, "lookup": true})
                .to_string(),
            &[],
        );
        assert!(
            plain.contains("\"ok\":true") && indexed.contains("\"ok\":true"),
            "{plain} {indexed}"
        );
        let (plain_bytes, indexed_bytes) = (plain_bytes.unwrap(), indexed_bytes.unwrap());
        assert_eq!(
            indexed_bytes,
            add_lookup(&plain_bytes, &DecodeLimits::default()).unwrap()
        );
        assert!(indexed_bytes.len() > plain_bytes.len());
        // Both files import and answer alike.
        let request = json!({"op": "query", "bytes": true, "query": QUERIES[1]});
        assert_eq!(
            framed(&request, &plain_bytes),
            framed(&request, &indexed_bytes)
        );
    }
    // `lookup` is a flag of a graph file only.
    let (refused, _) = s.run_framed(
        &json!({"op": "export", "format": "binary", "lookup": true}).to_string(),
        &[],
    );
    assert!(
        refused.contains("\"ok\":false") && refused.contains("lookup"),
        "{refused}"
    );
    let (refused, _) = s.run_framed(
        &json!({"op": "export", "format": "binary", "graph": true, "lookup": "yes"}).to_string(),
        &[],
    );
    assert!(refused.contains("\"ok\":false"), "{refused}");
}

fn refusal(request: &Value, bytes: &[u8]) -> (String, Value) {
    let a = framed(request, bytes);
    assert_eq!(a["ok"], false, "{a}");
    (a["error"].as_str().unwrap().to_string(), a)
}

#[test]
fn a_damaged_file_is_refused_by_name() {
    let g = graph();
    let file = file_of(&g, true);
    let request = json!({"op": "query", "bytes": true, "query": "MATCH (n) RETURN count(n)"});
    // The import of the same bytes is refused in the same words.
    let import = |bytes: &[u8]| {
        framed(
            &json!({"op": "import", "bytes": true, "limit": 100, "scene": false}),
            bytes,
        )
    };
    for cut in [file.len() - 9, file.len() / 2, 20, 1] {
        let (name, got) = refusal(&request, &file[..cut]);
        assert_eq!(name, "badBinary", "{got}");
        assert_eq!(got, import(&file[..cut]), "cut {cut}");
    }
    let mut flipped = file.clone();
    let at = flipped.len() / 2;
    flipped[at] ^= 0xFF;
    assert_eq!(refusal(&request, &flipped).0, "badBinary");
    // No file, a file that is not a graph, a file too large for the limit, a snapshot beside it.
    assert_eq!(refusal(&request, &[]).0, "badBinary");
    assert_eq!(refusal(&request, &[0u8; 100]).0, "badBinary");
    let mut small = request.clone();
    small["maxFileBytes"] = json!(100);
    assert_eq!(refusal(&small, &file).0, "tooLarge");
    let mut both = request.clone();
    both["snapshot"] = json!({});
    assert_eq!(refusal(&both, &file).0, "badRequest");
    // What a file cannot give: content and a view.
    for extra in [json!({"view": true}), json!({"content": {"nodes": {}}})] {
        let mut r = request.clone();
        for (k, v) in extra.as_object().unwrap() {
            r[k] = v.clone();
        }
        let a = framed(&r, &file);
        assert_eq!(a["ok"], false, "{a}");
    }
    // A buffer beside `query` without `bytes: true` is still refused.
    let a = framed(
        &json!({"op": "query", "query": "MATCH (n) RETURN n"}),
        &file,
    );
    assert_eq!(a["error"], "unexpectedBytes");
}

#[test]
fn a_wrong_lookup_order_and_an_out_of_range_number_are_refused_by_name() {
    let g = graph();
    let parsed: Graph = serde_json::from_value(g.clone()).unwrap();
    let file = file_of(&g, true);
    // The node numbers of the index, as the file holds them: sorted by the id's bytes.
    let mut order: Vec<u32> = (0..parsed.nodes.len() as u32).collect();
    order.sort_by(|a, b| {
        parsed.nodes[*a as usize]
            .id
            .cmp(&parsed.nodes[*b as usize].id)
    });
    let words: Vec<u8> = order.iter().flat_map(|n| n.to_le_bytes()).collect();
    let at = file
        .windows(words.len())
        .position(|w| w == words)
        .expect("the index in the file");
    assert!(file[at + words.len()..]
        .windows(words.len())
        .all(|w| w != words));
    let request = json!({"op": "query", "bytes": true, "query": "MATCH (n) RETURN count(n)", "verifyCrc": false});
    let put = |k: usize, v: u32| {
        let mut bad = file.clone();
        bad[at + k * 4..at + k * 4 + 4].copy_from_slice(&v.to_le_bytes());
        bad
    };
    // Swapped neighbours, a repeat, a number past the end.
    let mut swapped = file.clone();
    let (a, b) = (order[0].to_le_bytes(), order[1].to_le_bytes());
    swapped[at..at + 4].copy_from_slice(&b);
    swapped[at + 4..at + 8].copy_from_slice(&a);
    for (bad, why) in [
        (swapped, "the ids are not strictly ascending"),
        (put(1, order[0]), "the ids are not strictly ascending"),
        (put(1, 9999), "a number is out of range"),
    ] {
        let (name, got) = refusal(&request, &bad);
        assert_eq!(
            (
                name.as_str(),
                got["section"].as_str(),
                got["reason"].as_str()
            ),
            ("badBinary", Some("LKUP"), Some(why))
        );
        // With the checksums on, the section's CRC names it first.
        let mut checked = request.clone();
        checked["verifyCrc"] = json!(true);
        assert_eq!(refusal(&checked, &bad).0, "badBinary");
    }
}
