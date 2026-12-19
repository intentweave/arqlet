//! #600 (import half), ADR 0059 (provisional): a graph file read straight into the compact columns (`import` with `bytes: true`,
//! `graphForm: "compact"`, `layout: "defer"`, a bound) answers byte for byte what the JSON import of the same graph answers, and
//! every file that is refused is refused with the words the typed path gives. Reference: the request as JSON (`run_value`);
//! candidate: the file through the framed call (`run_framed`).
use arqlet_model::binary::{crc32c, encode_graph};
use arqlet_model::Graph;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

/// `trees` containment trees of `per` nodes each, with calls between nearby nodes, a cycle, a self-loop, parallel edges, weights,
/// a non-ASCII label and edge ids with heads.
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
        edges.push(json!({"id": "back", "kind": "calls", "source": ids[6], "target": ids[5]}));
    }
    json!({"nodes": nodes, "edges": edges})
}

fn json_request(graph: &Value, limit: u64) -> Value {
    json!({"op": "import", "graph": graph, "limit": limit, "scene": false, "layout": "defer", "graphForm": "compact"})
}

fn file_request(limit: u64) -> Value {
    json!({"op": "import", "bytes": true, "limit": limit, "scene": false, "layout": "defer", "graphForm": "compact"})
}

fn file_of(graph: &Value) -> Vec<u8> {
    let parsed: Graph = serde_json::from_value(graph.clone()).unwrap();
    encode_graph(&parsed).unwrap()
}

fn framed(s: &mut EngineSession, request: &Value, bytes: &[u8]) -> Value {
    serde_json::from_str(&s.run_framed(&request.to_string(), bytes).0).unwrap()
}

/// The JSON import and the file import in a session each: the answers, the `memory` and the reads are the same; returns the answer.
fn same(graph: &Value, limit: u64) -> Value {
    same_request(graph, &json_request(graph, limit), &file_request(limit))
}

fn same_request(graph: &Value, json_req: &Value, file_req: &Value) -> Value {
    let (mut flat, mut file) = (EngineSession::default(), EngineSession::default());
    let reference = flat.run_value(json_req);
    let answer = framed(&mut file, file_req, &file_of(graph));
    assert_eq!(reference, answer, "the import");
    let memory = json!({"op": "memory"});
    assert_eq!(
        flat.run_value(&memory),
        file.run_value(&memory),
        "memory after the import"
    );
    if reference["ok"] != true {
        return answer;
    }
    let first = graph["nodes"][1]["id"].as_str().unwrap_or("x").to_string();
    let reads = [
        json!({"op": "find", "query": "member1"}),
        json!({"op": "find", "query": "pkg", "limit": 5}),
        json!({"op": "neighbourhood", "nodeId": first, "hops": 2}),
        json!({"op": "details", "nodeId": first}),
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
        assert_eq!(flat.run_value(&read), file.run_value(&read), "{read}");
    }
    assert_eq!(
        flat.run_value(&memory),
        file.run_value(&memory),
        "memory after the reads"
    );
    answer
}

#[test]
fn a_file_import_answers_as_the_json_import_does() {
    let g = graph(40, 100);
    for limit in [1, 7, 200, 1000, 3999] {
        let a = same(&g, limit);
        assert_eq!(a["ok"], true, "{a}");
    }
}

#[test]
fn the_optional_fields_of_the_request_in_any_order() {
    let g = graph(12, 50);
    let mut r = file_request(100);
    r.as_object_mut().unwrap().remove("scene");
    let mut j = json_request(&g, 100);
    j.as_object_mut().unwrap().remove("scene");
    same_request(&g, &j, &r);
    r["scene"] = json!(true);
    j["scene"] = json!(true);
    same_request(&g, &j, &r);
    r["verifyCrc"] = json!(false);
    r["maxFileBytes"] = json!(1u64 << 30);
    same_request(&g, &j, &r);
}

/// What the flat path decides, as a file: the same answer or refusal as the JSON import.
#[test]
fn what_the_flat_path_decides_it_still_decides() {
    let g = graph(8, 40);
    let n = g["nodes"].as_array().unwrap().len() as u64;
    let with = |f: &dyn Fn(&mut Value)| {
        let mut g = g.clone();
        f(&mut g);
        g
    };
    let cases = vec![
        with(&|g| g["nodes"][5]["id"] = g["nodes"][4]["id"].clone()),
        with(&|g| g["nodes"][5]["id"] = json!("")),
        with(&|g| g["nodes"][5]["parentId"] = json!("no such parent")),
        with(&|g| g["nodes"][0]["parentId"] = g["nodes"][3]["id"].clone()),
        with(&|g| g["edges"][2]["target"] = json!("no such node")),
        with(&|g| g["edges"][2]["source"] = json!("no such node")),
        with(&|g| g["edges"][2]["weight"] = json!(0)),
        with(&|g| g["edges"][3]["id"] = g["edges"][2]["id"].clone()),
        // open ends, shapes, other graph fields
        with(&|g| g["edges"][2]["target"] = Value::Null),
        with(&|g| g["nodes"][7]["shape"] = json!("triangle")),
        with(&|g| g["defaultDirection"] = json!("tb")),
        with(&|g| g["buses"] = json!([])),
        with(&|g| g["containerDirections"] = json!({"repo::module:pkg0": "lr"})),
        json!({"nodes": [], "edges": []}),
        graph(1, 1),
    ];
    for g in cases {
        for limit in [60, n, n + 5, 1] {
            same(&g, limit);
        }
    }
    same(&g, 0);
    same(&g, 1_000_000);
    // Fields of the request the typed path reads: it reads them.
    for (k, v) in [
        ("options", json!({"direction": "tb"})),
        ("options", json!({})),
        ("layout", json!("now")),
        ("graphForm", json!("flat")),
        ("limit", json!("60")),
    ] {
        let (mut j, mut f) = (json_request(&g, 60), file_request(60));
        j[k] = v.clone();
        f[k] = v;
        same_request(&g, &j, &f);
    }
}

/// More than 255 kinds are not compact: the typed path answers.
#[test]
fn more_kinds_than_the_compact_form_holds_fall_back() {
    let mut g = graph(4, 100);
    for i in 0..300 {
        g["nodes"][i]["kind"] = json!(format!("kind{i}"));
    }
    same(&g, 50);
}

/// An import after an import replaces the session as on the typed path.
#[test]
fn a_second_import_replaces_the_first() {
    let (g1, g2) = (graph(10, 30), graph(5, 80));
    let (mut flat, mut file) = (EngineSession::default(), EngineSession::default());
    for (g, limit) in [(&g1, 50), (&g2, 70), (&g1, 20)] {
        assert_eq!(
            flat.run_value(&json_request(g, limit)),
            framed(&mut file, &file_request(limit), &file_of(g))
        );
        let m = json!({"op": "memory"});
        assert_eq!(flat.run_value(&m), file.run_value(&m));
    }
}

/// Ids that front coding treats differently: multi-byte characters, long ids, shared heads, ids that extend each other.
#[test]
fn unicode_and_long_ids_answer_as_the_json_import_does() {
    let long = "x".repeat(70_000);
    let heads = [
        "repo::module:",
        "\u{fc}n\u{ef}::m\u{f3}dule:",
        "\u{65e5}\u{672c}::m:",
    ];
    let mut nodes = Vec::new();
    let mut ids: Vec<String> = Vec::new();
    for t in 0..30usize {
        let root = format!("{}pkg/\u{65e5}\u{672c}-{t}", heads[t % heads.len()]);
        ids.push(root.clone());
        nodes.push(json!({"id": root, "kind": "module", "label": "\u{fc}"}));
        let mut parent = root;
        for d in 0..40usize {
            let id = format!("{parent}/\u{e4}{d}");
            nodes.push(json!({"id": id, "kind": "fn", "label": "", "parentId": parent}));
            ids.push(id.clone());
            if d % 13 == 5 {
                let sibling = format!("{id}x");
                nodes.push(json!({"id": sibling, "kind": "fn", "label": "", "parentId": parent}));
                ids.push(sibling);
            }
            parent = id;
        }
    }
    for suffix in ["a", "b"] {
        let id = format!("h::t:{long}{suffix}");
        nodes.push(json!({"id": id, "kind": "fn", "label": ""}));
        ids.push(id);
    }
    let edges: Vec<Value> = (0..ids.len() * 2)
        .map(|k| {
            let id = if k % 5 == 0 { format!("\u{65e5}::edge:{k}") } else { format!("e{k}") };
            json!({"id": id, "kind": "calls", "source": ids[k % ids.len()], "target": ids[(k * 7 + 1) % ids.len()]})
        })
        .collect();
    let g = json!({"nodes": nodes, "edges": edges});
    for limit in [5, 40, 300] {
        let a = same(&g, limit);
        assert_eq!(a["ok"], true, "{a}");
    }
}

// ---- Corrupt files: the refusal is the typed path's, word for word, and the session stays as it was. ----

/// The request that cannot take the compact reading (an unknown field makes it the general one): the reference for refusals.
fn typed_request(limit: u64) -> Value {
    let mut r = file_request(limit);
    r["layout"] = json!("now");
    r.as_object_mut().unwrap().remove("graphForm");
    r
}

fn target() -> (EngineSession, Vec<u8>) {
    let bytes = file_of(&graph(3, 12));
    let other = json!({"nodes": [{"id": "only", "kind": "k", "label": "only"}], "edges": []});
    let mut s = EngineSession::new();
    let a = s.run_value(&json!({"op": "import", "graph": other, "limit": 100, "scene": false}));
    assert_eq!(a["ok"], true);
    (s, bytes)
}

/// A file the typed path may accept (a changed byte that the format ignores): both answer alike; a refusal leaves the session as it was.
fn alike(bytes: &[u8], what: &str) {
    let answer = framed(&mut EngineSession::new(), &file_request(10), bytes);
    let typed = framed(&mut EngineSession::new(), &typed_request(10), bytes);
    assert_eq!(answer["ok"], typed["ok"], "{what}: {answer} / {typed}");
    if answer["ok"] == false {
        assert_eq!(answer["error"], typed["error"], "{what}");
        assert_eq!(answer["reason"], typed["reason"], "{what}");
    }
}

fn refused(s: &mut EngineSession, bytes: &[u8], what: &str) {
    let before = s.run_value(&json!({"op": "export"})).to_string();
    let answer = framed(s, &file_request(10), bytes);
    assert_eq!(answer["ok"], false, "{what}: {answer}");
    // The typed path on the same bytes gives the same refusal.
    let typed = framed(&mut EngineSession::new(), &typed_request(10), bytes);
    assert_eq!(typed["ok"], false, "{what}: {typed}");
    assert_eq!(answer["error"], typed["error"], "{what}");
    assert_eq!(answer["reason"], typed["reason"], "{what}");
    assert_eq!(
        s.run_value(&json!({"op": "export"})).to_string(),
        before,
        "{what}: a refused file changes nothing"
    );
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap())
}

fn reseal(bytes: &mut [u8]) {
    let count = u32::from_le_bytes(bytes[28..32].try_into().unwrap()) as usize;
    let end = (64 + 40 * count.min(64)).min(bytes.len() - 24);
    let table_crc = crc32c(&bytes[64..end]);
    bytes[40..44].copy_from_slice(&table_crc.to_le_bytes());
    let n = bytes.len();
    bytes[n - 8..n - 4].copy_from_slice(&table_crc.to_le_bytes());
    bytes[44..48].fill(0);
    let header_crc = crc32c(&bytes[..64]);
    bytes[44..48].copy_from_slice(&header_crc.to_le_bytes());
}

/// The section CRCs as far as the table can be trusted, then the table, header and trailer.
fn reseal_all(b: &mut [u8]) {
    let count = u32::from_le_bytes(b[28..32].try_into().unwrap()) as usize;
    for i in 0..count.min(64) {
        let e = 64 + 40 * i;
        if e + 40 > b.len() {
            break;
        }
        let (o, l) = (u64_at(b, e + 8) as usize, u64_at(b, e + 16) as usize);
        if let Some(data) = o.checked_add(l).and_then(|end| b.get(o..end)) {
            let crc = crc32c(data);
            b[e + 32..e + 36].copy_from_slice(&crc.to_le_bytes());
        }
    }
    reseal(b);
}

#[test]
fn a_cut_file_is_refused_at_every_length() {
    let (mut s, bytes) = target();
    for cut in 0..bytes.len() {
        refused(&mut s, &bytes[..cut], &format!("cut {cut}"));
    }
}

#[test]
fn every_bit_flip_is_refused_or_answered_as_the_typed_path_does() {
    let (mut s, bytes) = target();
    for at in 0..bytes.len() {
        let mut bad = bytes.clone();
        bad[at] ^= 1 << (at % 8);
        refused(&mut s, &bad, &format!("flip at {at}"));
    }
}

#[test]
fn bad_magic_version_counts_and_indices_are_named_refusals() {
    let (mut s, bytes) = target();
    let mut bad = bytes.clone();
    bad[0] ^= 0xff;
    refused(&mut s, &bad, "magic");
    // The version and the flags of the header, then the counts and the offsets of the table entries.
    for at in [8usize, 9, 10, 11, 12, 16, 20, 24, 28] {
        let mut bad = bytes.clone();
        bad[at] ^= 0x7f;
        reseal(&mut bad);
        alike(&bad, &format!("header byte {at}"));
    }
    // Every section's count and length, made huge, with the checksums made right again.
    let count = u32::from_le_bytes(bytes[28..32].try_into().unwrap()) as usize;
    for i in 0..count {
        for field in [16usize, 24] {
            let mut bad = bytes.clone();
            let at = 64 + 40 * i + field;
            bad[at..at + 8].copy_from_slice(&(u64::MAX / 3).to_le_bytes());
            reseal_all(&mut bad);
            refused(&mut s, &bad, &format!("section {i} field {field}"));
        }
    }
    // An index past the table in the node and the edge columns: every 4-byte word of the sections set to a large index.
    for i in 0..count {
        let e = 64 + 40 * i;
        let (o, l) = (
            u64_at(&bytes, e + 8) as usize,
            u64_at(&bytes, e + 16) as usize,
        );
        for w in (0..l.min(256)).step_by(4) {
            let mut bad = bytes.clone();
            bad[o + w..o + w + 4].copy_from_slice(&0x7fff_fff0u32.to_le_bytes());
            reseal_all(&mut bad);
            refused(&mut s, &bad, &format!("section {i} word {w}"));
        }
    }
}

#[test]
fn seeded_mutations_never_panic_and_refuse_as_the_typed_path_does() {
    let (mut s, bytes) = target();
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..1500 {
        let mut bad = bytes.clone();
        for _ in 0..(1 + next() % 4) {
            let at = (next() % bad.len() as u64) as usize;
            match next() % 3 {
                0 => bad[at] = next() as u8,
                1 => bad[at] ^= 1 << (next() % 8),
                _ => {
                    let run = (next() % 16) as usize;
                    let byte = next() as u8;
                    for x in bad.iter_mut().skip(at).take(run) {
                        *x = byte;
                    }
                }
            }
        }
        reseal_all(&mut bad);
        let answer = framed(&mut s, &file_request(10), &bad);
        let typed = framed(&mut EngineSession::new(), &typed_request(10), &bad);
        assert_eq!(answer["ok"], typed["ok"]);
        if answer["ok"] == false {
            assert_eq!(answer["error"], typed["error"]);
            assert_eq!(answer["reason"], typed["reason"]);
        } else {
            s = target().0;
        }
    }
}

/// The head of a request as the typed path reads it (a value: the last of a repeated key counts, escapes are decoded) and as the text
/// reading of `import` reads it (the derived head: a repeated field is refused, `"import"` is looked for in the text) can differ: the
/// file is then read the typed way, and the answer is the typed path's, never a refusal for a file that is fine.
#[test]
fn a_head_the_text_reading_does_not_take_is_answered_as_the_typed_path_answers() {
    let g = graph(8, 40);
    let bytes = file_of(&g);
    let texts = [
        // a repeated key (the value reading takes the last)
        r#"{"op":"import","bytes":true,"limit":60,"scene":false,"layout":"now","layout":"defer","graphForm":"compact"}"#,
        r#"{"op":"import","op":"import","bytes":true,"limit":60,"scene":false,"layout":"defer","graphForm":"compact"}"#,
        r#"{"op":"import","bytes":true,"bytes":true,"limit":60,"scene":false,"layout":"defer","graphForm":"compact"}"#,
        // an escaped name of the operation
        r#"{"op":"import","bytes":true,"limit":60,"scene":false,"layout":"defer","graphForm":"compact"}"#,
        // an escaped key
        r#"{"op":"import","bytes":true,"limit":60,"scene":false,"layout":"defer","graphForm":"compact"}"#,
        // the same head, plain
        r#"{"op":"import","bytes":true,"limit":60,"scene":false,"layout":"defer","graphForm":"compact"}"#,
    ];
    for text in texts {
        let value: Value = serde_json::from_str(text).unwrap();
        let (mut typed, mut file) = (EngineSession::default(), EngineSession::default());
        // The typed path's answer on the same value and the same bytes (no compact reader: a request it cannot take).
        let mut reference = value.clone();
        reference["unknownField"] = json!(1);
        let want = framed(&mut typed, &reference, &bytes);
        let got: Value = serde_json::from_str(&file.run_framed(text, &bytes).0).unwrap();
        assert_eq!(got["ok"], true, "{text}: {got}");
        assert_eq!(got, want, "{text}");
        let memory = json!({"op": "memory"});
        assert_eq!(typed.run_value(&memory), file.run_value(&memory), "{text}");
    }
}

// ---- The export half (#600, provisional): the graph file of a compact session, written from the columns. ----

/// The graph file a session writes for `export` with `format: "binary"` and `graph: true`, or its refusal.
fn exported(s: &mut EngineSession) -> (Value, Option<Vec<u8>>) {
    let (answer, bytes) = s.run_framed(
        &json!({"op": "export", "format": "binary", "graph": true}).to_string(),
        &[],
    );
    (serde_json::from_str(&answer).unwrap(), bytes)
}

/// A compact session and a flat session of the same graph write the same file; the file is the graph's own file; importing it again
/// answers as the JSON import does, and it reads back to the JSON of the graph it was made from.
#[test]
fn a_compact_session_writes_the_file_a_flat_session_writes() {
    for (trees, per, limit) in [(40, 100, 7), (12, 50, 200), (3, 5, 2), (4, 4, 3)] {
        let g = graph(trees, per);
        let (mut compact, mut flat) = (EngineSession::new(), EngineSession::new());
        assert_eq!(compact.run_value(&json_request(&g, limit))["ok"], true);
        let mut open = json_request(&g, limit);
        open.as_object_mut().unwrap().remove("graphForm");
        assert_eq!(flat.run_value(&open)["ok"], true);
        // The first `memory` may make what it reports on (a kept structure); the second is the session's steady state.
        compact.run_value(&json!({"op": "memory"}));
        let before = compact.run_value(&json!({"op": "memory"}))["total"].clone();
        let (answer, from_columns) = exported(&mut compact);
        assert_eq!(
            (&answer["ok"], &answer["bytes"]),
            (&json!(true), &json!(true))
        );
        let from_columns = from_columns.expect("the file");
        let (_, from_flat) = exported(&mut flat);
        assert_eq!(Some(&from_columns), from_flat.as_ref(), "{trees} {per}");
        assert_eq!(from_columns, file_of(&g), "the graph's own file");
        // The session is as it was.
        let after = compact.run_value(&json!({"op": "memory"}));
        assert_eq!(after["total"], before, "{trees} {per}: {after} {answer}");
        // Binary to JSON: the file reads back to the graph.
        let read = arqlet_model::binary::decode_graph(&from_columns, &Default::default()).unwrap();
        let parsed: Graph = serde_json::from_value(g.clone()).unwrap();
        assert_eq!(
            serde_json::to_value(&read).unwrap(),
            serde_json::to_value(&parsed).unwrap()
        );
        // And the file imports as the JSON import does.
        let mut again = EngineSession::new();
        let a = framed(&mut again, &file_request(limit), &from_columns);
        let mut json_session = EngineSession::new();
        assert_eq!(a, json_session.run_value(&json_request(&g, limit)));
    }
}

/// The rest of `export` on a compact session (ADR 0054, S3) is answered on the plain whole graph, as the flat session answers it (the
/// oracle); only the graph file of the columns (`format: "binary"`, `graph: true`) is written from them. After a write the file is the
/// flat session's too (the columns of the base alone would be the old graph).
#[test]
fn the_rest_of_export_is_the_flat_sessions_answer_on_a_compact_session() {
    let g = graph(8, 40);
    let mut s = EngineSession::new();
    assert_eq!(s.run_value(&json_request(&g, 10))["ok"], true);
    let mut flat = EngineSession::new();
    let mut open = json_request(&g, 10);
    open.as_object_mut().unwrap().remove("graphForm");
    assert_eq!(flat.run_value(&open)["ok"], true);
    for request in [
        json!({"op": "export"}),
        json!({"op": "export", "graph": true}),
        json!({"op": "export", "format": "binary"}),
        json!({"op": "export", "format": "binary", "graph": false}),
        json!({"op": "export", "format": "binary", "graph": {"nodes": [], "edges": []}}),
        json!({"op": "export", "format": "binary", "graph": true}),
    ] {
        let want = flat.run_framed(&request.to_string(), &[]);
        let got = s.run_framed(&request.to_string(), &[]);
        assert_eq!(got.0, want.0, "{request}");
        assert_eq!(got.1, want.1, "{request}");
        assert_eq!(s.run_value(&request), flat.run_value(&request), "{request}");
    }
    // A request with bytes beside it is refused as on any export.
    let request = json!({"op": "export", "format": "binary", "graph": true});
    let (answer, _) = s.run_framed(&request.to_string(), &[1, 2, 3]);
    assert!(answer.contains("unexpectedBytes"), "{answer}");
    // After a write the graph file is the flat session's, not the base's.
    let patch =
        json!({"op": "patch", "patch": {"addNodes": [{"id": "new", "kind": "k", "label": ""}]}});
    assert_eq!(s.run_value(&patch), flat.run_value(&patch));
    let (a, b) = (
        s.run_framed(&request.to_string(), &[]),
        flat.run_framed(&request.to_string(), &[]),
    );
    assert_eq!(a, b);
    assert_ne!(a.1, None);
}

/// A file written from the columns, cut or flipped, is refused with a named error, never a panic, and the session that reads it is
/// as it was.
#[test]
fn a_damaged_file_from_the_columns_is_refused() {
    let g = graph(3, 12);
    let mut s = EngineSession::new();
    assert_eq!(s.run_value(&json_request(&g, 6))["ok"], true);
    let bytes = exported(&mut s).1.unwrap();
    let (mut reader, _) = target();
    for cut in (0..bytes.len()).step_by(7) {
        refused(&mut reader, &bytes[..cut], &format!("cut {cut}"));
    }
    for at in (0..bytes.len()).step_by(5) {
        let mut bad = bytes.clone();
        bad[at] ^= 1 << (at % 8);
        refused(&mut reader, &bad, &format!("flip at {at}"));
    }
}

/// What the graph file is for graphs the compact base may or may not carry: a compact request and a flat session write the same
/// file, and it is `encode_graph` of the graph as the import keeps it (without its unresolved edges); where the import is refused
/// both refuse alike.
#[test]
fn the_file_of_a_compact_request_is_the_flat_sessions_file_for_every_shape() {
    let base = graph(6, 20);
    let with = |f: &dyn Fn(&mut Value)| {
        let mut g = base.clone();
        f(&mut g);
        g
    };
    let prefix = "m\u{e4}\u{1F600}/\u{4e2d}\u{6587}/";
    let multibyte = json!({
        "nodes": (0..60).map(|i| {
            let mut n = json!({"id": format!("{prefix}{i}"), "kind": "k", "label": format!("\u{4e2d} {i}")});
            if i > 0 { n["parentId"] = json!(format!("{prefix}{}", i / 3)); }
            n
        }).collect::<Vec<_>>(),
        "edges": (0..60).map(|i| json!({"id": format!("{prefix}e{i}"), "kind": "c",
            "source": format!("{prefix}{i}"), "target": format!("{prefix}{}", (i * 7 + 1) % 60)})).collect::<Vec<_>>(),
    });
    let cases: Vec<(&str, Value)> = vec![
        ("plain", base.clone()),
        ("multibyte prefixes", multibyte),
        ("weight 1", with(&|g| g["edges"][2]["weight"] = json!(1))),
        ("weight 0", with(&|g| g["edges"][2]["weight"] = json!(0))),
        (
            "dangling parent",
            with(&|g| g["nodes"][5]["parentId"] = json!("no such parent")),
        ),
        (
            "unresolved edge",
            with(&|g| g["edges"][2]["target"] = Value::Null),
        ),
        (
            "ports, bindings, buses, memberships",
            with(&|g| {
                let (a, b) = (g["nodes"][1]["id"].clone(), g["nodes"][2]["id"].clone());
                g["ports"] = json!([{"id": "p.out", "nodeId": a, "side": "right", "offset": 0.5}]);
                g["edgePorts"] =
                    json!([{"edgeId": "e0", "sourcePort": "p.out", "targetPort": null}]);
                g["buses"] = json!([{"id": "bus1", "edges": ["e1", "e2"]}]);
                g["memberships"] = json!({"dimensions": [{"id": "zone", "groups": [{"id": "z1", "members": [a, b]}]}]});
            }),
        ),
    ];
    for (name, g) in cases {
        let (mut compact, mut flat) = (EngineSession::new(), EngineSession::new());
        let c = compact.run_value(&json_request(&g, 7));
        let mut open = json_request(&g, 7);
        open.as_object_mut().unwrap().remove("graphForm");
        let f = flat.run_value(&open);
        assert_eq!(f["ok"], c["ok"], "{name}");
        if f["ok"] != true {
            assert_eq!(f["error"], c["error"], "{name}");
            continue;
        }
        let (_, from_compact) = exported(&mut compact);
        let (_, from_flat) = exported(&mut flat);
        assert_eq!(from_compact, from_flat, "{name}");
        // The graph as the import keeps it: the edges without a target are left out (`omittedUnresolvedEdges`).
        let mut kept = g.clone();
        kept["edges"]
            .as_array_mut()
            .unwrap()
            .retain(|e| !e["target"].is_null());
        assert_eq!(from_compact.unwrap(), file_of(&kept), "{name}");
    }
}

/// The guards of the other requests hold for the file too: an `expectedRevision` or `expectedLayoutVersion` that is not the
/// session's is stale, as on a flat session, and nothing is written; the right one is served.
#[test]
fn a_stale_expectation_is_refused_for_the_file_of_a_compact_session() {
    let g = graph(6, 20);
    let (mut compact, mut flat) = (EngineSession::new(), EngineSession::new());
    assert_eq!(compact.run_value(&json_request(&g, 7))["ok"], true);
    let mut open = json_request(&g, 7);
    open.as_object_mut().unwrap().remove("graphForm");
    assert_eq!(flat.run_value(&open)["ok"], true);
    for key in ["expectedRevision", "expectedLayoutVersion"] {
        let request = json!({"op": "export", "format": "binary", "graph": true, key: 99});
        for (s, form) in [(&mut compact, "compact"), (&mut flat, "flat")] {
            let (answer, bytes) = s.run_framed(&request.to_string(), &[]);
            assert!(
                answer.contains("Stale edit revision"),
                "{form} {key}: {answer}"
            );
            assert!(bytes.is_none(), "{form} {key}");
        }
    }
    let request = json!({"op": "export", "format": "binary", "graph": true, "expectedRevision": 0, "expectedLayoutVersion": 0});
    let (answer, bytes) = compact.run_framed(&request.to_string(), &[]);
    assert!(bytes.is_some(), "{answer}");
}
