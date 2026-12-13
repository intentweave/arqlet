//! ADR 0046 stage 2 (provisional): the graph as a binary file (`kind` 1). Acceptance, through the session's framed call
//! (`EngineSession::run_framed`, which `lw_session_run_framed` and `sessionRunFramed` carry): `export` with `format: "binary"`
//! and `graph: true` answers the canonical graph as a file beside the JSON, `import` with `bytes: true` reads one instead of
//! `graph`. Everything after such an import must equal what the JSON import gives, byte for byte; a refused file names its error
//! and leaves the session as it was.
use arqlet_model::binary::{crc32c, decode_graph, encode_graph, DecodeLimits};
use arqlet_model::Graph;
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

fn json_of(s: &mut EngineSession, request: Value) -> String {
    s.run_value(&request).to_string()
}

fn node(id: &str, parent: Option<&str>, label: &str) -> Value {
    let mut n = json!({"id": id, "kind": "k", "label": label});
    if let Some(p) = parent {
        n["parentId"] = json!(p);
    }
    n
}

/// A graph with a container, a cycle, a self-loop, parallel edges, weights, an unresolved edge (no target), ports with their
/// bindings, direction constraints and a bus; an empty and a non-ASCII label.
fn graph() -> Value {
    json!({
        "defaultDirection": "tb",
        "containerDirections": {"pkg": "lr"},
        "nodes": [node("pkg", None, "Paket"), node("a", Some("pkg"), "Ärger \u{1F600}"), node("b", Some("pkg"), ""),
                  node("c", None, "c"), node("d", None, "d")],
        "edges": [
            {"id": "ab", "kind": "calls", "source": "a", "target": "b"},
            {"id": "ba", "kind": "calls", "source": "b", "target": "a", "weight": 1},
            {"id": "bb", "kind": "calls", "source": "b", "target": "b", "weight": 3},
            {"id": "bc1", "kind": "calls", "source": "b", "target": "c", "weight": 2},
            {"id": "bc2", "kind": "owns", "source": "b", "target": "c"},
            {"id": "cd", "kind": "calls", "source": "c", "target": "d", "weight": 7},
            {"id": "dc", "kind": "calls", "source": "d", "target": "c"},
            {"id": "open", "kind": "calls", "source": "a", "target": null},
        ],
        "ports": [{"id": "a.out", "nodeId": "a", "side": "right", "offset": 0.5}],
        "edgePorts": [{"edgeId": "ab", "sourcePort": "a.out", "targetPort": null}],
        "buses": [{"id": "bus1", "edges": ["bc1", "bc2"]}],
    })
}

/// A session from a JSON import.
fn session(graph: &Value, limit: u64) -> EngineSession {
    let mut s = EngineSession::new();
    ok(s.run_value(&json!({"op": "import", "graph": graph, "limit": limit, "scene": false})));
    s
}

/// The file of a graph as it is given (`graph` as an object: the session is not read), unresolved edges included.
fn convert(graph: &Value) -> Vec<u8> {
    let (answer, bytes) = framed(
        &mut EngineSession::new(),
        json!({"op": "export", "format": "binary", "graph": graph}),
        &[],
    );
    ok(answer);
    bytes.expect("the file")
}

/// The graph file of a session: its source graph.
fn file(s: &mut EngineSession) -> Vec<u8> {
    let (answer, bytes) = framed(
        s,
        json!({"op": "export", "format": "binary", "graph": true}),
        &[],
    );
    assert_eq!(ok(answer)["bytes"], true);
    bytes.expect("the file")
}

fn import(s: &mut EngineSession, bytes: &[u8], extra: Value) -> Value {
    let mut request = json!({"op": "import", "bytes": true, "limit": 1000, "scene": false});
    for (k, v) in extra.as_object().unwrap() {
        request[k] = v.clone();
    }
    framed(s, request, bytes).0
}

/// The same requests answered the same by a session of the JSON import and a session of the file, from the first answer on.
fn assert_same_as_json_import(graph: &Value, limit: u64, extra: Value) {
    let bytes = convert(graph);
    let mut request = json!({"op": "import", "graph": graph, "limit": limit, "scene": false});
    let mut file_request = json!({"op": "import", "bytes": true, "limit": limit, "scene": false});
    for (k, v) in extra.as_object().unwrap() {
        request[k] = v.clone();
        file_request[k] = v.clone();
    }
    let mut from_json = EngineSession::new();
    let mut from_file = EngineSession::new();
    let a = from_json.run_value(&request).to_string();
    let (b, _) = from_file.run_framed(&file_request.to_string(), &bytes);
    assert_eq!(a, b, "the answer of the import");
    ok(serde_json::from_str(&b).unwrap());

    for request in [
        json!({"op": "export"}),
        json!({"op": "scene"}),
        json!({"op": "neighbourhood", "nodeId": "b", "hops": 2}),
        json!({"op": "find", "text": "c"}),
        json!({"op": "patch", "patch": {"nodes": [{"id": "z", "kind": "k", "label": "Z"}],
            "edges": [{"id": "dz", "kind": "calls", "source": "d", "target": "z"}], "removeEdges": ["cd"]}}),
        json!({"op": "scene"}),
        json!({"op": "export"}),
    ] {
        assert_eq!(
            json_of(&mut from_json, request.clone()),
            json_of(&mut from_file, request.clone()),
            "{request}"
        );
    }
    // One encoding: the file of the codec is the file of the conversion.
    let parsed: Graph = serde_json::from_value(graph.clone()).unwrap();
    assert_eq!(encode_graph(&parsed).unwrap(), bytes);
}

#[test]
fn an_imported_file_answers_as_the_json_import_does() {
    assert_same_as_json_import(&graph(), 1000, json!({}));
    // With options, and without the first layout (`layout: "defer"`).
    assert_same_as_json_import(&graph(), 1000, json!({"options": {"direction": "tb"}}));
    assert_same_as_json_import(&graph(), 1000, json!({"layout": "defer"}));
}

#[test]
fn the_fixtures_import_as_the_json_import_does() {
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
        assert_same_as_json_import(&graph, 1000, json!({}));
    }
}

#[test]
fn a_bounded_import_writes_the_whole_graph() {
    // A view of 8 nodes of a graph of more: the file is the whole import (the chunked graph), not the view.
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
    let mut s = session(&big, 8);
    let bytes = file(&mut s);
    let back = decode_graph(&bytes, &DecodeLimits::default()).unwrap();
    assert_eq!(back.nodes.len(), 48);
    assert_eq!(back.edges.len(), 36);
    assert_same_as_json_import(&big, 8, json!({}));
}

#[test]
fn the_round_trip_to_json_is_identical() {
    let json_graph = graph();
    let original: Graph = serde_json::from_value(json_graph.clone()).unwrap();
    let bytes = encode_graph(&original).unwrap();
    let back = decode_graph(&bytes, &DecodeLimits::default()).unwrap();
    assert_eq!(
        serde_json::to_string(&original).unwrap(),
        serde_json::to_string(&back).unwrap()
    );
    // Unresolved edges and the graph-level data are kept.
    assert_eq!(back.edges.len(), 8);
    assert_eq!(back.ports.len(), 1);
    assert_eq!(back.buses.len(), 1);
    // One encoding, and the same file from the conversion.
    assert_eq!(bytes, encode_graph(&back).unwrap());
    assert_eq!(bytes, convert(&json_graph));
    // The file of a session is the source graph it holds: the JSON export's `sourceGraph`, which has left out the unresolved
    // edges (`omittedUnresolvedEdges` counts them). Imported from that file, the session omits none.
    let mut s = session(&json_graph, 1000);
    let exported = ok(s.run_value(&json!({"op": "export"})));
    let held = decode_graph(&file(&mut s), &DecodeLimits::default()).unwrap();
    assert_eq!(
        serde_json::to_value(&held).unwrap(),
        exported["snapshot"]["sourceGraph"]
    );
    assert_eq!(
        held.edges.len() as u64
            + exported["snapshot"]["omittedUnresolvedEdges"]
                .as_u64()
                .unwrap(),
        8
    );
    let mut again = EngineSession::new();
    ok(import(&mut again, &file(&mut s), json!({})));
}

#[test]
fn an_empty_graph_round_trips() {
    let empty: Graph = serde_json::from_value(json!({"nodes": [], "edges": []})).unwrap();
    let bytes = encode_graph(&empty).unwrap();
    let back = decode_graph(&bytes, &DecodeLimits::default()).unwrap();
    assert!(back.nodes.is_empty() && back.edges.is_empty());
}

#[test]
fn the_rules_of_import_hold_for_a_file_too() {
    // A duplicate id is the import's refusal, in the same words as for the JSON import (the codec does not read ids as unique).
    let dup = json!({"nodes": [node("a", None, "a"), node("a", None, "again")], "edges": []});
    let as_json =
        EngineSession::new().run_value(&json!({"op": "import", "graph": dup, "limit": 10}));
    assert_eq!(as_json["ok"], false);
    let g: Graph = serde_json::from_value(dup).unwrap();
    let bytes = encode_graph(&g).unwrap();
    let mut s = session(&graph(), 1000);
    let before = json_of(&mut s, json!({"op": "export"}));
    let answer = import(&mut s, &bytes, json!({"limit": 10}));
    assert_eq!(answer, as_json);
    assert_eq!(json_of(&mut s, json!({"op": "export"})), before);
}

// ---- Refusals (ADR 0046 section 5). Each leaves the session exactly as it was. ----

fn target() -> (EngineSession, Vec<u8>) {
    let bytes = convert(&graph());
    // A session with a view of its own, to see that it stays.
    let other = json!({"nodes": [node("only", None, "only")], "edges": []});
    (session(&other, 100), bytes)
}

fn refused(s: &mut EngineSession, bytes: &[u8], extra: Value) -> Value {
    let before = json_of(s, json!({"op": "export"}));
    let answer = import(s, bytes, extra);
    assert_eq!(answer["ok"], false, "{answer}");
    assert_eq!(
        json_of(s, json!({"op": "export"})),
        before,
        "a refused file changes nothing"
    );
    answer
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap())
}

fn entry(bytes: &[u8], tag: &str) -> usize {
    let count = u32::from_le_bytes(bytes[28..32].try_into().unwrap()) as usize;
    (0..count)
        .map(|i| 64 + 40 * i)
        .find(|at| &bytes[*at..*at + 4] == tag.as_bytes())
        .unwrap()
}

/// Recomputes the checksums of the table, the header and the trailer after a change to the table or the header.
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

#[test]
fn a_cut_file_is_refused_at_every_length() {
    let (mut s, bytes) = target();
    for cut in (0..bytes.len())
        .step_by(5)
        .chain([bytes.len() - 1, bytes.len() - 8])
    {
        let answer = refused(&mut s, &bytes[..cut], json!({}));
        assert_eq!(answer["error"], "badBinary", "{cut}: {answer}");
    }
    let (answer, _) = framed(
        &mut s,
        json!({"op": "import", "bytes": true, "limit": 5}),
        &[],
    );
    assert_eq!(answer["error"], "badBinary");
}

#[test]
fn every_bit_flip_is_refused() {
    let (mut s, bytes) = target();
    for at in 0..bytes.len() {
        let mut bad = bytes.clone();
        bad[at] ^= 1 << (at % 8);
        let (answer, _) = framed(
            &mut s,
            json!({"op": "import", "bytes": true, "limit": 5}),
            &bad,
        );
        assert_eq!(answer["ok"], false, "bit flip at byte {at}");
    }
}

#[test]
fn a_file_of_the_other_kind_is_refused_and_named() {
    let (mut s, graph_file) = target();
    // A snapshot file given as a graph: refused, the kind named.
    let (answer, snapshot_file) = framed(&mut s, json!({"op": "export", "format": "binary"}), &[]);
    ok(answer);
    let answer = refused(&mut s, &snapshot_file.clone().unwrap(), json!({}));
    assert_eq!(answer["error"], "badBinary");
    let reason = answer["reason"].as_str().unwrap();
    assert!(
        reason.contains("kind 2 is a snapshot") && reason.contains("a graph was expected"),
        "{reason}"
    );
    // And the other way: a graph file given to `load`.
    let before = json_of(&mut s, json!({"op": "export"}));
    let (answer, _) = framed(&mut s, json!({"op": "load", "bytes": true}), &graph_file);
    assert_eq!(answer["error"], "badBinary");
    let reason = answer["reason"].as_str().unwrap();
    assert!(
        reason.contains("kind 1 is a graph") && reason.contains("a snapshot was expected"),
        "{reason}"
    );
    assert_eq!(json_of(&mut s, json!({"op": "export"})), before);
    // An unknown kind byte, and a snapshot's sections under the graph's kind.
    let mut bad = graph_file.clone();
    bad[12] = 9;
    reseal(&mut bad);
    assert_eq!(refused(&mut s, &bad, json!({}))["error"], "badBinary");
    let mut bad = snapshot_file.unwrap();
    bad[12] = 1;
    reseal(&mut bad);
    assert_eq!(refused(&mut s, &bad, json!({}))["error"], "badBinary");
}

#[test]
fn wrong_magic_version_and_flags() {
    let (mut s, bytes) = target();
    let mut bad = bytes.clone();
    bad[1] = b'X';
    assert_eq!(refused(&mut s, &bad, json!({}))["error"], "badBinary");
    let mut bad = bytes.clone();
    bad[8] = 2; // formatMajor 2
    assert_eq!(
        refused(&mut s, &bad, json!({}))["error"],
        "unsupportedFormat"
    );
    let mut bad = bytes.clone();
    bad[16] |= 4; // a compressed body is not defined
    reseal(&mut bad);
    assert_eq!(
        refused(&mut s, &bad, json!({}))["error"],
        "unsupportedFormat"
    );
    // A schema version that is not 1 (META is the first section).
    let meta = u64_at(&bytes, entry(&bytes, "META") + 8) as usize;
    let mut bad = bytes.clone();
    bad[meta] = 2;
    let at = entry(&bad, "META");
    let crc = crc32c(&bad[meta..meta + u64_at(&bytes, at + 16) as usize]);
    bad[at + 32..at + 36].copy_from_slice(&crc.to_le_bytes());
    reseal(&mut bad);
    assert_eq!(
        refused(&mut s, &bad, json!({}))["error"],
        "unsupportedFormat"
    );
}

#[test]
fn counts_beyond_the_length_cost_nothing_and_are_refused() {
    let (mut s, bytes) = target();
    for count in [
        41_000_000u64,
        1u64 << 30,
        u64::MAX,
        u64::MAX / 4 + 1,
        (1 << 32) + 5,
    ] {
        for tag in ["NODE", "EDGE", "STRS"] {
            let mut bad = bytes.clone();
            let e = entry(&bad, tag);
            bad[e + 24..e + 32].copy_from_slice(&count.to_le_bytes());
            reseal(&mut bad);
            assert_eq!(
                refused(&mut s, &bad, json!({}))["error"],
                "badBinary",
                "{tag} {count}"
            );
        }
    }
    // A section count that overflows a product, and a total length beyond 4 GiB.
    let mut bad = bytes.clone();
    bad[28..32].copy_from_slice(&u32::MAX.to_le_bytes());
    reseal(&mut bad);
    assert_eq!(refused(&mut s, &bad, json!({}))["error"], "badBinary");
    let mut bad = bytes.clone();
    bad[20..28].copy_from_slice(&(1u64 << 33).to_le_bytes());
    reseal(&mut bad);
    assert_eq!(refused(&mut s, &bad, json!({}))["error"], "tooLarge");
}

#[test]
fn the_byte_limits_refuse_before_anything_is_decoded() {
    let (mut s, bytes) = target();
    // The host's request limit.
    let answer = refused(&mut s, &bytes, json!({"maxFileBytes": bytes.len() - 1}));
    assert_eq!(answer["error"], "tooLarge");
    ok(import(&mut s, &bytes, json!({"maxFileBytes": bytes.len()})));
    // The session's cap, from the file's counts.
    let (mut capped, bytes) = target();
    ok(capped.run_value(&json!({"op": "sessionLimit", "maxBytes": 400})));
    let answer = refused(&mut capped, &bytes, json!({}));
    assert_eq!(answer["error"], "tooLarge", "{answer}");
}

#[test]
fn a_buffer_is_for_import_and_load_only_and_the_graph_comes_from_one_place() {
    let (mut s, bytes) = target();
    let (answer, _) = framed(&mut s, json!({"op": "scene"}), &bytes);
    assert_eq!(answer["error"], "unexpectedBytes");
    let (answer, _) = framed(
        &mut s,
        json!({"op": "import", "bytes": true, "limit": 5, "graph": graph()}),
        &bytes,
    );
    assert_eq!(answer["ok"], false);
    // A buffer without `bytes: true`.
    let (answer, _) = framed(
        &mut s,
        json!({"op": "import", "graph": graph(), "limit": 5}),
        &bytes,
    );
    assert_eq!(answer["error"], "unexpectedBytes");
    // Without a framed call there is no buffer: the request is refused with a message.
    let answer = s.run_value(&json!({"op": "import", "bytes": true, "limit": 5}));
    assert_eq!(answer["ok"], false);
    assert!(
        answer["error"].as_str().unwrap().contains("framed"),
        "{answer}"
    );
    // `export` of the graph file needs the binary format.
    let answer = s.run_value(&json!({"op": "export", "graph": true}));
    assert_eq!(answer["ok"], false);
    // The JSON export is unchanged by all of it.
    assert_eq!(
        ok(s.run_value(&json!({"op": "export"})))["snapshot"]["graph"]["nodes"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

// ---- Review follow-ups ----

#[test]
fn graph_of_another_form_and_options_of_the_wrong_type_are_refused() {
    let (mut s, bytes) = target();
    for bad in [json!(false), json!("x"), json!(1), json!(null)] {
        let (answer, out) = framed(
            &mut s,
            json!({"op": "export", "format": "binary", "graph": bad}),
            &[],
        );
        assert_eq!(answer["ok"], false, "{bad}");
        assert!(out.is_none(), "{bad}");
        assert!(
            answer["error"].as_str().unwrap().contains("graph"),
            "{answer}"
        );
    }
    // `graph: null` beside `bytes: true` is refused with an error code.
    let (answer, _) = framed(
        &mut s,
        json!({"op": "import", "bytes": true, "limit": 5, "graph": null}),
        &bytes,
    );
    assert_eq!(answer["error"], "badRequest", "{answer}");
    // Options of the wrong type are refused, for `import` and for `load`.
    for extra in [
        json!({"maxFileBytes": "x"}),
        json!({"maxFileBytes": -1}),
        json!({"verifyCrc": "no"}),
        json!({"verifyCrc": 0}),
    ] {
        assert_eq!(
            refused(&mut s, &bytes, extra.clone())["error"],
            "badRequest"
        );
        let mut request = json!({"op": "load", "bytes": true});
        for (k, v) in extra.as_object().unwrap() {
            request[k] = v.clone();
        }
        let (answer, _) = framed(&mut s, request, &bytes);
        assert_eq!(answer["error"], "badRequest", "{answer}");
    }
}

#[test]
fn a_partial_session_does_not_write_a_subset_as_its_graph() {
    let g = json!({
        "nodes": [node("a", None, "a"), node("b", None, "b"), node("c", None, "c"), node("d", None, "d")],
        "edges": [{"id": "ab", "kind": "k", "source": "a", "target": "b"}, {"id": "bc", "kind": "k", "source": "b", "target": "c"},
                  {"id": "cd", "kind": "k", "source": "c", "target": "d"}]
    });
    let scope = json!({"kind": "neighbourhood", "anchors": ["a"], "hops": 1});
    let mut s = EngineSession::default();
    let mut blocks: Vec<Value> = Vec::new();
    for round in 0..20 {
        let answer = s.run_value(
            &json!({"op": "openScope", "open": true, "scope": scope, "revision": 7,
            "blocks": blocks, "round": round}),
        );
        if answer["error"] != "demand" {
            ok(answer);
            break;
        }
        let loaded: Value = serde_json::from_str(&arqlet_runtime::dispatch(
            &json!({"op": "referenceBlocks", "graph": g, "revision": 7, "demands": answer["demand"]["blocks"]}).to_string(),
        ))
        .unwrap();
        blocks.extend(loaded["blocks"].as_array().unwrap().iter().cloned());
    }
    let (answer, out) = framed(
        &mut s,
        json!({"op": "export", "format": "binary", "graph": true}),
        &[],
    );
    assert_eq!(answer["ok"], false, "{answer}");
    assert_eq!(answer["error"], "partialSession");
    assert!(out.is_none());
}

/// Seeded mutations of a valid file with every checksum put right again (so the structure checks and the typed parse are what
/// refuse it), and every truncation: no panic, and a refused file changes nothing.
#[test]
fn seeded_mutations_never_panic() {
    let (mut s, bytes) = target();
    let before = json_of(&mut s, json!({"op": "export"}));
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let reseal_all = |b: &mut Vec<u8>| {
        // Section CRCs as far as the table can be trusted, then the table, header and trailer.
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
    };
    for _ in 0..2000 {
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
        let (answer, _) = framed(
            &mut s,
            json!({"op": "import", "bytes": true, "limit": 5, "scene": false}),
            &bad,
        );
        if answer["ok"] == false {
            assert_eq!(json_of(&mut s, json!({"op": "export"})), before);
        } else {
            s = target().0;
        }
    }
    for cut in 0..bytes.len() {
        let (answer, _) = framed(
            &mut s,
            json!({"op": "import", "bytes": true, "limit": 5}),
            &bytes[..cut],
        );
        assert_eq!(answer["ok"], false, "cut {cut}");
    }
}
