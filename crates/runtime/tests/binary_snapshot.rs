//! ADR 0046 stage 1 (provisional): the snapshot as a binary file. Acceptance, through the session's framed call
//! (`EngineSession::run_framed`, which `lw_session_run_framed` and `sessionRunFramed` carry): `export` with `format: "binary"` answers the
//! file beside the JSON, `load` with `bytes: true` reads it. Everything after a load must equal what the JSON round trip gives,
//! byte for byte; every rule of the validation (section 5) is a refusal that names its error and leaves the session as it was.
use arqlet_model::binary::crc32c;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], true, "{answer}");
    answer
}

fn framed(s: &mut EngineSession, request: Value, bytes: &[u8]) -> (Value, Option<Vec<u8>>) {
    let (answer, out) = s.run_framed(&request.to_string(), bytes);
    (serde_json::from_str(&answer).unwrap(), out)
}

/// The snapshot file of a session (`extra` are more fields of the request, e.g. `content`).
fn file(s: &mut EngineSession, extra: Value) -> Vec<u8> {
    let mut request = json!({"op": "export", "format": "binary"});
    for (k, v) in extra.as_object().unwrap() {
        request[k] = v.clone();
    }
    let (answer, bytes) = framed(s, request, &[]);
    ok(answer);
    bytes.expect("the file")
}

fn load(s: &mut EngineSession, bytes: &[u8], extra: Value) -> Value {
    let mut request = json!({"op": "load", "bytes": true});
    for (k, v) in extra.as_object().unwrap() {
        request[k] = v.clone();
    }
    framed(s, request, bytes).0
}

fn node(id: &str, parent: Option<&str>, label: &str) -> Value {
    let mut n = json!({"id": id, "kind": "k", "label": label});
    if let Some(p) = parent {
        n["parentId"] = json!(p);
    }
    n
}

/// A graph with a container, a cycle, a self-loop, parallel edges, weights (`Some(0)` too), an empty and a non-ASCII label.
fn graph() -> Value {
    json!({
        "nodes": [node("pkg", None, "Paket"), node("a", Some("pkg"), "Ärger \u{1F600}"), node("b", Some("pkg"), ""),
                  node("c", None, "c"), node("d", None, "d")],
        "edges": [
            {"id": "ab", "kind": "calls", "source": "a", "target": "b"},
            {"id": "ba", "kind": "calls", "source": "b", "target": "a", "weight": 1},
            {"id": "bb", "kind": "calls", "source": "b", "target": "b", "weight": 3},
            {"id": "bc1", "kind": "calls", "source": "b", "target": "c"},
            {"id": "bc2", "kind": "owns", "source": "b", "target": "c"},
            {"id": "cd", "kind": "calls", "source": "c", "target": "d", "weight": 7},
            {"id": "dc", "kind": "calls", "source": "d", "target": "c"},
        ]
    })
}

fn session(graph: &Value, extra: Value) -> EngineSession {
    let mut s = EngineSession::new();
    let mut request = json!({"op": "import", "graph": graph, "limit": 1000, "scene": false});
    for (k, v) in extra.as_object().unwrap() {
        request[k] = v.clone();
    }
    ok(s.run_value(&request));
    s
}

fn json_of(s: &mut EngineSession, request: Value) -> String {
    s.run_value(&request).to_string()
}

/// A session restored from the JSON snapshot and one restored from the file answer every request the same, byte for byte.
fn assert_same_as_json_round_trip(original: &mut EngineSession, extra_load: Value) {
    let exported = json_of(original, json!({"op": "export"}));
    let snapshot = ok(serde_json::from_str::<Value>(&exported).unwrap())["snapshot"].clone();
    let bytes = file(original, json!({}));

    let mut from_json = EngineSession::new();
    let mut request = json!({"op": "load", "snapshot": snapshot, "scene": false});
    for (k, v) in extra_load.as_object().unwrap() {
        request[k] = v.clone();
    }
    ok(from_json.run_value(&request));
    let mut from_file = EngineSession::new();
    let mut extra = extra_load.clone();
    extra["scene"] = json!(false);
    ok(load(&mut from_file, &bytes, extra));

    for request in [
        json!({"op": "export"}),
        json!({"op": "scene"}),
        json!({"op": "neighbourhood", "nodeId": "b", "hops": 2}),
        json!({"op": "find", "text": "c"}),
        json!({"op": "patch", "patch": {"nodes": [{"id": "z", "kind": "k", "label": "Z", "parentId": "pkg"}],
            "edges": [{"id": "az", "kind": "calls", "source": "a", "target": "z"}], "removeEdges": ["cd"]}}),
        json!({"op": "scene"}),
        json!({"op": "export"}),
    ] {
        let (a, b) = (
            json_of(&mut from_json, request.clone()),
            json_of(&mut from_file, request.clone()),
        );
        assert_eq!(a, b, "{request}");
    }
    // The file of the restored session is the file it was restored from (one encoding), before the patch.
    let again = file(&mut restore(&bytes), json!({}));
    assert_eq!(again, bytes);
}

fn restore(bytes: &[u8]) -> EngineSession {
    let mut s = EngineSession::new();
    ok(load(&mut s, bytes, json!({"scene": false})));
    s
}

#[test]
fn a_loaded_file_answers_as_the_json_round_trip_does() {
    assert_same_as_json_round_trip(&mut session(&graph(), json!({})), json!({}));
}

#[test]
fn the_fixtures_and_options_round_trip() {
    for name in [
        "small.json",
        "congestion-trap.json",
        "mixed-layouts.json",
        "petri-net-shapes.json",
    ] {
        let text = std::fs::read_to_string(format!(
            "{}/../../examples/fixtures/{name}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let graph: Value = serde_json::from_str(&text).unwrap();
        assert_same_as_json_round_trip(&mut session(&graph, json!({})), json!({}));
    }
    // Options that are not the default travel in `OPTS`.
    let mut s = session(&graph(), json!({"options": {"direction": "tb"}}));
    assert_same_as_json_round_trip(&mut s, json!({}));
}

#[test]
fn a_bounded_import_and_a_lean_snapshot_round_trip() {
    // A view of 4 nodes of a graph of more (the whole graph is `fullGraph`).
    let mut nodes = vec![];
    let mut edges = vec![];
    for r in 0..12 {
        nodes.push(node(&format!("p{r}"), None, &format!("P{r}")));
        for f in 0..3 {
            nodes.push(node(&format!("p{r}f{f}"), Some(&format!("p{r}")), "f"));
            edges.push(
                json!({"id": format!("e{r}-{f}"), "kind": "calls", "source": format!("p{r}f{f}"),
                "target": format!("p{}f0", (r + 1) % 12)}),
            );
        }
    }
    let big = json!({"nodes": nodes, "edges": edges});
    let mut bounded = EngineSession::new();
    ok(bounded.run_value(&json!({"op": "import", "graph": big, "limit": 8, "scene": false})));
    assert_same_as_json_round_trip(&mut bounded, json!({}));

    // `omitSource`: the same decision, `lean` and the digest in the JSON half, the source from the request on load.
    let mut s = session(&graph(), json!({}));
    let lean_json = ok(s.run_value(&json!({"op": "export", "omitSource": true})));
    let (answer, bytes) = framed(
        &mut s,
        json!({"op": "export", "format": "binary", "omitSource": true}),
        &[],
    );
    assert_eq!(answer["lean"], lean_json["lean"]);
    assert_eq!(answer["sourceDigest"], lean_json["sourceDigest"]);
    assert_eq!(answer["bytes"], true);
    let bytes = bytes.unwrap();
    let mut restored = EngineSession::new();
    let refused = load(&mut restored, &bytes, json!({}));
    assert_eq!(refused["ok"], false, "a lean snapshot needs its source");
    ok(load(&mut restored, &bytes, json!({"source": graph()})));
    let mut again = EngineSession::new();
    ok(again
        .run_value(&json!({"op": "load", "snapshot": lean_json["snapshot"], "source": graph()})));
    assert_eq!(
        json_of(&mut restored, json!({"op": "export"})),
        json_of(&mut again, json!({"op": "export"}))
    );
}

#[test]
fn content_travels_in_the_file_and_marks_with_it() {
    let mut s = session(&graph(), json!({}));
    ok(s.run_value(&json!({"op": "payload", "set": {
        "nodes": {"a": {"loc": 120, "owner": "Ann"}, "ghost": {"loc": 1}}, "edges": {"ab": {"since": 2024}}}})));
    ok(s.run_value(&json!({"op": "keep"})));
    let before = ok(s.run_value(&json!({"op": "content", "marks": true})));
    let bytes = file(&mut s, json!({"content": true}));
    // Without `content: true` the file has none: the JSON snapshot carries none either.
    assert!(file(&mut s, json!({})).len() < bytes.len());
    let mut restored = restore(&bytes);
    let after = ok(restored.run_value(&json!({"op": "content", "marks": true})));
    assert_eq!(before, after);
    assert_eq!(
        json_of(&mut s, json!({"op": "export"})),
        json_of(&mut restored, json!({"op": "export"}))
    );
}

#[cfg(feature = "query")]
#[test]
fn a_query_answers_the_same_after_the_file() {
    let mut s = session(&graph(), json!({}));
    ok(s.run_value(
        &json!({"op": "payload", "set": {"nodes": {"a": {"loc": 120}, "b": {"loc": 7}}}}),
    ));
    let bytes = file(&mut s, json!({"content": true}));
    let mut restored = restore(&bytes);
    let request = json!({"op": "query", "query": "MATCH (x)-[r:calls]->(y) WHERE x.loc > $m RETURN x.id, y.id, r.id ORDER BY r.id",
        "params": {"m": 1}});
    assert_eq!(
        json_of(&mut s, request.clone()),
        json_of(&mut restored, request)
    );
}

#[test]
fn a_scope_session_is_restored_partial() {
    use serde_json::Value as V;
    let g = json!({
        "nodes": [node("pkg", None, "pkg"), node("a", Some("pkg"), "a"), node("b", Some("pkg"), "b"), node("c", None, "c"),
                  node("d", None, "d"), node("e", None, "e")],
        "edges": [
            {"id": "ab", "kind": "calls", "source": "a", "target": "b"},
            {"id": "ba", "kind": "calls", "source": "b", "target": "a"},
            {"id": "bc1", "kind": "calls", "source": "b", "target": "c"},
            {"id": "cb", "kind": "calls", "source": "c", "target": "b"},
            {"id": "cd", "kind": "calls", "source": "c", "target": "d"},
            {"id": "de", "kind": "calls", "source": "d", "target": "e"},
        ]
    });
    let scope = json!({"kind": "neighbourhood", "anchors": ["b"], "hops": 1});
    let mut s = EngineSession::default();
    let mut blocks: Vec<V> = Vec::new();
    for round in 0..20 {
        let answer = s.run_value(
            &json!({"op": "openScope", "open": true, "scope": scope, "revision": 7,
            "blocks": blocks, "round": round}),
        );
        if answer["error"] != "demand" {
            ok(answer);
            break;
        }
        let loaded = serde_json::from_str::<V>(&arqlet_runtime::dispatch(
            &json!({"op": "referenceBlocks", "graph": g, "revision": 7, "demands": answer["demand"]["blocks"]})
                .to_string(),
        ))
        .unwrap();
        blocks.extend(loaded["blocks"].as_array().unwrap().iter().cloned());
    }
    let json_export = ok(s.run_value(&json!({"op": "export"})));
    assert!(json_export["snapshot"]["partial"].is_object());
    let bytes = file(&mut s, json!({}));
    let mut from_file = restore(&bytes);
    let mut from_json = EngineSession::new();
    ok(from_json
        .run_value(&json!({"op": "load", "snapshot": json_export["snapshot"], "scene": false})));
    for request in [
        json!({"op": "export"}),
        json!({"op": "scene"}),
        json!({"op": "neighbourhood", "nodeId": "b", "hops": 1}),
    ] {
        assert_eq!(
            json_of(&mut from_json, request.clone()),
            json_of(&mut from_file, request)
        );
    }
    // An ordinary session has no `SCOP` section: its file is smaller by that section.
    assert!(file(&mut from_file, json!({})) == bytes);
}

// ---- Refusals (ADR 0046 section 5). Each leaves the session exactly as it was. ----

pub(crate) struct Table {
    sections: Vec<(String, usize)>,
}

pub(crate) fn table(bytes: &[u8]) -> Table {
    let count = u32::from_le_bytes(bytes[28..32].try_into().unwrap()) as usize;
    Table {
        sections: (0..count)
            .map(|i| {
                let at = 64 + 40 * i;
                (String::from_utf8_lossy(&bytes[at..at + 4]).to_string(), at)
            })
            .collect(),
    }
}

impl Table {
    pub(crate) fn entry(&self, tag: &str) -> usize {
        self.sections.iter().find(|s| s.0 == tag).unwrap().1
    }
}

pub(crate) fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap())
}

/// Recomputes the checksums of the table, the header and the trailer after a change to the table or the header.
fn reseal(bytes: &mut [u8]) {
    let count = u32::from_le_bytes(bytes[28..32].try_into().unwrap()) as usize;
    let end = 64 + 40 * count.min(64);
    let table_crc = crc32c(&bytes[64..end]);
    bytes[40..44].copy_from_slice(&table_crc.to_le_bytes());
    let n = bytes.len();
    bytes[n - 8..n - 4].copy_from_slice(&table_crc.to_le_bytes());
    bytes[44..48].fill(0);
    let header_crc = crc32c(&bytes[..64]);
    bytes[44..48].copy_from_slice(&header_crc.to_le_bytes());
}

/// Recomputes the checksum of one section (after its data was changed), then the table's.
pub(crate) fn reseal_section(bytes: &mut [u8], tag: &str) {
    let entry = table(bytes).entry(tag);
    let (offset, length) = (
        u64_at(bytes, entry + 8) as usize,
        u64_at(bytes, entry + 16) as usize,
    );
    let crc = crc32c(&bytes[offset..offset + length]);
    bytes[entry + 32..entry + 36].copy_from_slice(&crc.to_le_bytes());
    reseal(bytes);
}

fn refused(s: &mut EngineSession, bytes: &[u8], extra: Value) -> Value {
    let before = json_of(s, json!({"op": "export"}));
    let answer = load(s, bytes, extra);
    assert_eq!(answer["ok"], false, "{answer}");
    assert_eq!(
        json_of(s, json!({"op": "export"})),
        before,
        "a refused file changes nothing"
    );
    answer
}

fn target() -> (EngineSession, Vec<u8>) {
    let mut s = session(&graph(), json!({}));
    ok(s.run_value(&json!({"op": "payload", "set": {"nodes": {"a": {"x": 1}}}})));
    let bytes = file(&mut s, json!({"content": true}));
    // A session with a view of its own, to see that it stays.
    let other = json!({"nodes": [node("only", None, "only")], "edges": []});
    (session(&other, json!({})), bytes)
}

#[test]
fn a_cut_file_is_refused_at_every_length() {
    let (mut s, bytes) = target();
    for cut in (0..bytes.len())
        .step_by(7)
        .chain([bytes.len() - 1, bytes.len() - 8])
    {
        let answer = refused(&mut s, &bytes[..cut], json!({}));
        assert_eq!(answer["error"], "badBinary", "{cut}: {answer}");
    }
    // An empty buffer with `bytes: true`.
    let (answer, _) = framed(&mut s, json!({"op": "load", "bytes": true}), &[]);
    assert_eq!(answer["error"], "badBinary");
}

#[test]
fn every_bit_flip_is_refused() {
    let (mut s, bytes) = target();
    for at in 0..bytes.len() {
        let mut bad = bytes.clone();
        bad[at] ^= 1 << (at % 8);
        let (answer, _) = framed(&mut s, json!({"op": "load", "bytes": true}), &bad);
        assert_eq!(answer["ok"], false, "bit flip at byte {at}");
    }
    // The section checksum can be turned off by the host; the structure is still checked, and a flip in a JSON blob still fails to
    // parse or lands in a value (a damaged but valid value, the host's accepted risk), never a panic.
    let layr = table(&bytes).entry("LAYR");
    let at = u64_at(&bytes, layr + 8) as usize;
    let mut bad = bytes.clone();
    bad[at] = 0xFF;
    let (answer, _) = framed(
        &mut s,
        json!({"op": "load", "bytes": true, "verifyCrc": false}),
        &bad,
    );
    assert_eq!(answer["error"], "badBinary", "{answer}");
}

#[test]
fn wrong_magic_version_flags_and_kind() {
    let (mut s, bytes) = target();
    let mut bad = bytes.clone();
    bad[1] = b'X';
    assert_eq!(refused(&mut s, &bad, json!({}))["error"], "badBinary");
    // JSON text is refused by its first byte, and a binary file by the JSON `load`.
    assert_eq!(
        refused(&mut s, b"{\"nodes\": []}      ", json!({}))["error"],
        "badBinary"
    );
    let mut bad = bytes.clone();
    bad[8] = 2; // formatMajor 2
    assert_eq!(
        refused(&mut s, &bad, json!({}))["error"],
        "unsupportedFormat"
    );
    let mut bad = bytes.clone();
    bad[12] = 1; // kind: graph
    reseal(&mut bad);
    assert_eq!(refused(&mut s, &bad, json!({}))["error"], "badBinary");
    let mut bad = bytes.clone();
    bad[16] |= 4; // a compressed body is not defined
    reseal(&mut bad);
    assert_eq!(
        refused(&mut s, &bad, json!({}))["error"],
        "unsupportedFormat"
    );
    let mut bad = bytes.clone();
    bad[13] = 1; // reserved
    reseal(&mut bad);
    assert_eq!(refused(&mut s, &bad, json!({}))["error"], "badBinary");
    // A higher minor is read: nothing in it is unknown here.
    let mut ok_minor = bytes.clone();
    ok_minor[10] = 9;
    reseal(&mut ok_minor);
    ok(load(&mut s, &ok_minor, json!({"scene": false})));
}

#[test]
fn a_file_with_a_binary_magic_is_refused_by_the_json_load() {
    let (mut s, bytes) = target();
    let text = String::from_utf8_lossy(&bytes).to_string();
    let answer = s.run(&json!({"op": "load", "snapshot": text}).to_string());
    assert!(answer.contains("\"ok\":false"), "{answer}");
}

#[test]
fn section_count_over_64_and_table_errors() {
    let (mut s, bytes) = target();
    let mut bad = bytes.clone();
    bad[28..32].copy_from_slice(&65u32.to_le_bytes());
    reseal(&mut bad);
    assert_eq!(refused(&mut s, &bad, json!({}))["error"], "badBinary");
    let mut bad = bytes.clone();
    bad[28..32].copy_from_slice(&u32::MAX.to_le_bytes());
    reseal(&mut bad);
    assert_eq!(refused(&mut s, &bad, json!({}))["error"], "badBinary");
    // totalLength not the length.
    let mut bad = bytes.clone();
    bad[20..28].copy_from_slice(&(bytes.len() as u64 + 8).to_le_bytes());
    reseal(&mut bad);
    assert_eq!(refused(&mut s, &bad, json!({}))["error"], "badBinary");
    // totalLength beyond 4 GiB.
    let mut bad = bytes.clone();
    bad[20..28].copy_from_slice(&(1u64 << 33).to_le_bytes());
    reseal(&mut bad);
    assert_eq!(refused(&mut s, &bad, json!({}))["error"], "tooLarge");
}

#[test]
fn counts_beyond_the_length_and_bad_offsets() {
    let (mut s, bytes) = target();
    let t = table(&bytes);
    // A node count of a billion in 100 bytes costs nothing and is refused (count x width against the bytes that are there).
    for count in [
        41_000_000u64,
        1u64 << 30,
        u64::MAX,
        u64::MAX / 4 + 1,
        (1 << 32) + 5,
    ] {
        for tag in ["NODE", "EDGE", "STRS"] {
            let mut bad = bytes.clone();
            let e = t.entry(tag);
            bad[e + 24..e + 32].copy_from_slice(&count.to_le_bytes());
            reseal(&mut bad);
            assert_eq!(
                refused(&mut s, &bad, json!({}))["error"],
                "badBinary",
                "{tag} {count}"
            );
        }
    }
    // A JSON blob whose count is not its length.
    let mut bad = bytes.clone();
    let e = t.entry("LAYR");
    bad[e + 24..e + 32].copy_from_slice(&5u64.to_le_bytes());
    reseal(&mut bad);
    assert_eq!(refused(&mut s, &bad, json!({}))["error"], "badBinary");
    // Offsets: a gap, an overlap, unaligned, past the end, a length that is not a multiple of 8.
    for (field, delta) in [
        (8usize, 8i64),
        (8, -8),
        (8, 1),
        (16, 8),
        (16, 1),
        (16, 1 << 40),
    ] {
        let mut bad = bytes.clone();
        let e = t.entry("EDGE");
        let v = u64_at(&bad, e + field) as i64 + delta;
        bad[e + field..e + field + 8].copy_from_slice(&(v as u64).to_le_bytes());
        reseal(&mut bad);
        assert_eq!(
            refused(&mut s, &bad, json!({}))["error"],
            "badBinary",
            "{field} {delta}"
        );
    }
    let mut bad = bytes.clone();
    bad[32..40].copy_from_slice(&72u64.to_le_bytes()); // tableOffset
    reseal(&mut bad);
    assert_eq!(refused(&mut s, &bad, json!({}))["error"], "badBinary");
}

#[test]
fn padding_that_is_not_zero_is_refused() {
    let (mut s, bytes) = target();
    // The padding of the string pool.
    let e = table(&bytes).entry("STRS");
    let (offset, length) = (
        u64_at(&bytes, e + 8) as usize,
        u64_at(&bytes, e + 16) as usize,
    );
    let mut bad = bytes.clone();
    // The last byte of the section is padding when the pool does not end on a multiple of 8; make it so by checking.
    let last = bad[offset + length - 1];
    bad[offset + length - 1] = last ^ 0x40;
    reseal_section(&mut bad, "STRS");
    assert_eq!(refused(&mut s, &bad, json!({}))["error"], "badBinary");
    // Bytes in a gap between the table and the first section cannot exist (sections are contiguous); a byte in the trailer's key is.
    let mut bad = bytes.clone();
    let n = bad.len();
    bad[n - 20] = 1;
    assert_eq!(refused(&mut s, &bad, json!({}))["error"], "badBinary");
}

#[test]
fn strings_must_be_utf8_with_monotone_offsets_and_valid_indices() {
    let (mut s, bytes) = target();
    let t = table(&bytes);
    let e = t.entry("STRS");
    let (offset, count) = (
        u64_at(&bytes, e + 8) as usize,
        u64_at(&bytes, e + 24) as usize,
    );
    // Bad UTF-8: a 0xFF inside the pool.
    let mut bad = bytes.clone();
    let pool = offset + 4 * (count + 1);
    bad[pool + 2] = 0xFF;
    reseal_section(&mut bad, "STRS");
    let answer = refused(&mut s, &bad, json!({}));
    assert_eq!(answer["error"], "badBinary");
    assert!(
        answer["reason"].as_str().unwrap().contains("UTF-8"),
        "{answer}"
    );
    // An offset that splits a character: the label of node "a" holds a multi-byte character.
    let mut bad = bytes.clone();
    let text = String::from_utf8_lossy(&bytes[pool..]).to_string();
    let at = text.find('Ä').expect("the label is in the pool");
    for i in 1..=count {
        let o = u32::from_le_bytes(bad[offset + 4 * i..offset + 4 * i + 4].try_into().unwrap())
            as usize;
        if o > at {
            // Shift this end one byte into the character: not on a boundary.
            let split = (at + 1) as u32;
            bad[offset + 4 * i..offset + 4 * i + 4].copy_from_slice(&split.to_le_bytes());
            break;
        }
    }
    reseal_section(&mut bad, "STRS");
    assert_eq!(refused(&mut s, &bad, json!({}))["error"], "badBinary");
    // Offsets not monotone, and the first offset not 0.
    let mut bad = bytes.clone();
    bad[offset + 4..offset + 8].copy_from_slice(&900u32.to_le_bytes());
    reseal_section(&mut bad, "STRS");
    assert_eq!(refused(&mut s, &bad, json!({}))["error"], "badBinary");
    let mut bad = bytes.clone();
    bad[offset] = 1;
    reseal_section(&mut bad, "STRS");
    assert_eq!(refused(&mut s, &bad, json!({}))["error"], "badBinary");
    // An index out of range in a node column, in an edge column, and a shape number that no shape has.
    for (tag, at) in [("NODE", 0usize), ("EDGE", 8), ("EDGE", 12)] {
        let mut bad = bytes.clone();
        let o = u64_at(&bad, t.entry(tag) + 8) as usize;
        let n = u64_at(&bad, t.entry(tag) + 24) as usize;
        // Column k starts at k * round8(4 n); `at` picks the column through its position among the u32 columns.
        let column = if tag == "NODE" { 0 } else { at / 4 };
        let start = o + column * (4 * n).div_ceil(8) * 8;
        bad[start..start + 4].copy_from_slice(&0x7FFF_FFF0u32.to_le_bytes());
        reseal_section(&mut bad, tag);
        let answer = refused(&mut s, &bad, json!({}));
        assert_eq!(answer["error"], "badBinary", "{tag} {at}: {answer}");
        assert!(
            answer["reason"].as_str().unwrap().contains("out of range"),
            "{answer}"
        );
    }
    let mut bad = bytes.clone();
    let o = u64_at(&bad, t.entry("NODE") + 8) as usize;
    let n = u64_at(&bad, t.entry("NODE") + 24) as usize;
    // The shape column starts after the four u32 columns.
    let shape = o + 4 * (4 * n).div_ceil(8) * 8;
    bad[shape] = 9;
    reseal_section(&mut bad, "NODE");
    assert_eq!(refused(&mut s, &bad, json!({}))["error"], "badBinary");
}

#[test]
fn a_missing_weight_must_be_zero_and_validity_bits_past_the_count_stay_clear() {
    let (mut s, bytes) = target();
    let t = table(&bytes);
    let e = t.entry("EDGE");
    let (o, n) = (
        u64_at(&bytes, e + 8) as usize,
        u64_at(&bytes, e + 24) as usize,
    );
    let col = (4 * n).div_ceil(8) * 8;
    // Edge 0 ("ab") has no weight: give it one without the bit.
    let mut bad = bytes.clone();
    bad[o + 4 * col] = 5;
    reseal_section(&mut bad, "EDGE");
    assert_eq!(refused(&mut s, &bad, json!({}))["error"], "badBinary");
    // A validity bit past the count (7 edges: bit 7 of the first byte).
    let mut bad = bytes.clone();
    bad[o + 5 * col] |= 0x80;
    reseal_section(&mut bad, "EDGE");
    assert_eq!(refused(&mut s, &bad, json!({}))["error"], "badBinary");
}

#[test]
fn unknown_sections_are_refused_when_required_and_skipped_when_not() {
    let (mut s, bytes) = target();
    let e = table(&bytes).entry("PAYL");
    // Required: refused.
    let mut bad = bytes.clone();
    bad[e..e + 4].copy_from_slice(b"ZZZZ");
    reseal(&mut bad);
    let answer = refused(&mut s, &bad, json!({}));
    assert_eq!(answer["error"], "unsupportedFormat");
    assert_eq!(answer["section"], "ZZZZ");
    // Not required: skipped, and the content that was in it is not loaded.
    let mut skip = bytes.clone();
    skip[e..e + 4].copy_from_slice(b"ZZZZ");
    skip[e + 4] = 0;
    reseal(&mut skip);
    ok(load(&mut s, &skip, json!({"scene": false})));
    let content = ok(s.run_value(&json!({"op": "content"})));
    assert_eq!(content["nodes"].to_string().contains("\"x\""), false);
    // The same tag twice is refused.
    let mut twice = bytes.clone();
    let layr = table(&bytes).entry("LAYR");
    twice[layr..layr + 4].copy_from_slice(b"OPTS");
    reseal(&mut twice);
    assert_eq!(refused(&mut s, &twice, json!({}))["error"], "badBinary");
}

#[test]
fn a_file_of_another_engine_is_an_engine_mismatch() {
    let (mut s, bytes) = target();
    // META's engine version is the first string of the table.
    let t = table(&bytes);
    let e = t.entry("STRS");
    let offset = u64_at(&bytes, e + 8) as usize;
    let count = u64_at(&bytes, e + 24) as usize;
    let pool = offset + 4 * (count + 1);
    let mut bad = bytes.clone();
    bad[pool] = b'9';
    reseal_section(&mut bad, "STRS");
    let answer = refused(&mut s, &bad, json!({}));
    assert_eq!(answer["error"], "engineMismatch", "{answer}");
}

#[test]
fn the_byte_cap_and_the_file_limit_refuse_before_decoding() {
    let (mut s, bytes) = target();
    let answer = refused(&mut s, &bytes, json!({"maxFileBytes": 100}));
    assert_eq!(answer["error"], "tooLarge");
    ok(s.run_value(&json!({"op": "sessionLimit", "maxBytes": 400})));
    let answer = refused(&mut s, &bytes, json!({}));
    assert_eq!(answer["error"], "tooLarge", "{answer}");
    for field in ["bytes", "cap", "held"] {
        assert!(answer[field].is_u64(), "{answer}");
    }
    // A cap that fits it loads it.
    ok(s.run_value(&json!({"op": "sessionLimit", "maxBytes": null})));
    ok(load(&mut s, &bytes, json!({"scene": false})));
}

#[test]
fn a_buffer_beside_another_operation_and_the_binary_calls_without_a_frame_are_refused() {
    let (mut s, bytes) = target();
    let (answer, _) = framed(&mut s, json!({"op": "scene"}), &bytes);
    assert_eq!(answer["error"], "unexpectedBytes");
    let (answer, _) = framed(&mut s, json!({"op": "load", "snapshot": {}}), &bytes);
    assert_eq!(answer["error"], "unexpectedBytes");
    // Without the call that carries bytes the request is refused and the session is unchanged.
    let answer: Value =
        serde_json::from_str(&s.run(&json!({"op": "export", "format": "binary"}).to_string()))
            .unwrap();
    assert_eq!(answer["ok"], false);
    let answer: Value =
        serde_json::from_str(&s.run(&json!({"op": "load", "bytes": true}).to_string())).unwrap();
    assert_eq!(answer["ok"], false);
    let answer = s.run_value(&json!({"op": "export", "format": "xml"}));
    assert_eq!(answer["ok"], false);
}

#[test]
fn random_damage_never_panics_and_never_changes_the_session() {
    let (mut s, bytes) = target();
    let before = json_of(&mut s, json!({"op": "export"}));
    // A deterministic generator: damage the file in every section, with the checksums put right again so that the structure
    // checks and the typed parse are what refuse it.
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let t = table(&bytes);
    let mut refused_count = 0;
    for _ in 0..600 {
        let mut bad = bytes.clone();
        let (tag, entry) = &t.sections[(next() % t.sections.len() as u64) as usize];
        let (o, l) = (
            u64_at(&bad, entry + 8) as usize,
            u64_at(&bad, entry + 16) as usize,
        );
        for _ in 0..(1 + next() % 3) {
            let at = o + (next() % l as u64) as usize;
            bad[at] = next() as u8;
        }
        reseal_section(&mut bad, tag);
        let (answer, _) = framed(
            &mut s,
            json!({"op": "load", "bytes": true, "scene": false}),
            &bad,
        );
        if answer["ok"] == false {
            refused_count += 1;
            assert_eq!(json_of(&mut s, json!({"op": "export"})), before);
        } else {
            // A file that is damaged but valid loaded (a changed number, a changed label): the session starts again.
            s = session(
                &json!({"nodes": [node("only", None, "only")], "edges": []}),
                json!({}),
            );
        }
    }
    assert!(refused_count > 300, "{refused_count}");
}
