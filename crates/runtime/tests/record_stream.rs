//! #911 (provisional): the binary record in chunks, in both directions, through the session (`EngineSession::export_stream`,
//! `record_loader`, `run_loaded`; the WASM exports `lw_record_*` and the Node addon's `RecordExport` and `RecordImport` carry them).
//! The chunks are the bytes of the file that `run_framed` answers; a session loaded from chunks answers as one loaded from the whole
//! file; a refusal is the answer of the framed load, and the session stays as it was.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], true, "{answer}");
    answer
}

/// A graph with containers, a cycle, a self-loop, parallel edges, weights and non-ASCII labels, `n` leaves.
fn graph(n: usize) -> Value {
    let mut nodes = vec![json!({"id": "root", "kind": "dir", "label": "Wurzel"})];
    let mut edges = vec![];
    for i in 0..n {
        let parent = if i % 3 == 0 {
            "root".to_string()
        } else {
            format!("n{}", i - i % 3)
        };
        nodes.push(json!({"id": format!("n{i}"), "kind": "fn", "label": format!("Ärger {i} \u{1F600}"), "parentId": parent}));
        edges.push(json!({"id": format!("e{i}"), "kind": "calls", "source": format!("n{i}"), "target": format!("n{}", (i + 1) % n)}));
    }
    edges.push(json!({"id": "loop", "kind": "calls", "source": "n1", "target": "n1", "weight": 3}));
    edges.push(json!({"id": "p1", "kind": "uses", "source": "n0", "target": "n2"}));
    edges.push(json!({"id": "p2", "kind": "uses", "source": "n0", "target": "n2", "weight": 2}));
    json!({"nodes": nodes, "edges": edges})
}

fn session(n: usize) -> EngineSession {
    let mut s = EngineSession::new();
    ok(s.run_value(&json!({"op": "import", "graph": graph(n), "limit": 1000, "scene": false})));
    s
}

fn file(s: &mut EngineSession, extra: Value) -> (Value, Vec<u8>) {
    let mut request = json!({"op": "export", "format": "binary"});
    for (k, v) in extra.as_object().unwrap() {
        request[k] = v.clone();
    }
    let (answer, bytes) = s.run_framed(&request.to_string(), &[]);
    (
        ok(serde_json::from_str(&answer).unwrap()),
        bytes.expect("the file"),
    )
}

fn chunks(s: &mut EngineSession, extra: Value, size: usize) -> (Value, Vec<Vec<u8>>) {
    let mut request = json!({"op": "export", "format": "binary"});
    for (k, v) in extra.as_object().unwrap() {
        request[k] = v.clone();
    }
    let (answer, writer) = s.export_stream(&request.to_string());
    let answer = ok(serde_json::from_str(&answer).unwrap());
    let mut writer = writer.expect("a writer");
    assert_eq!(answer["size"], writer.size());
    let mut out = vec![];
    while let Some(chunk) = writer.next_chunk(size) {
        assert!(chunk.len() <= size);
        out.push(chunk);
    }
    (answer, out)
}

fn load_chunks(s: &mut EngineSession, request: &Value, pieces: &[&[u8]]) -> Result<Value, Value> {
    let mut loader = s.record_loader(&request.to_string());
    for piece in pieces {
        loader
            .feed(piece)
            .map_err(|e| serde_json::from_str::<Value>(&e).unwrap())?;
    }
    let decoded = loader
        .finish()
        .map_err(|e| serde_json::from_str::<Value>(&e).unwrap())?;
    Ok(serde_json::from_str(&s.run_loaded(&request.to_string(), decoded)).unwrap())
}

#[test]
fn the_chunks_of_an_export_are_the_bytes_of_the_file() {
    for extra in [json!({}), json!({"content": true})] {
        let mut s = session(40);
        let (framed_answer, whole) = file(&mut s, extra.clone());
        for size in [1, 100, 4096, whole.len(), whole.len() + 1] {
            let (answer, pieces) = chunks(&mut s, extra.clone(), size);
            assert_eq!(pieces.concat(), whole, "chunk {size}");
            assert_eq!(answer["size"], whole.len());
            let mut same = answer.clone();
            same.as_object_mut().unwrap().remove("size");
            assert_eq!(same, framed_answer);
        }
    }
}

#[test]
fn a_session_loaded_from_chunks_answers_as_one_loaded_from_the_file() {
    let mut original = session(40);
    let (_, whole) = file(&mut original, json!({"content": true}));
    let request = json!({"op": "load", "bytes": true, "scene": false});
    let mut from_file = EngineSession::new();
    let (answer, _) = from_file.run_framed(&request.to_string(), &whole);
    let from_file_answer: Value = serde_json::from_str(&answer).unwrap();
    for size in [1, 7, 1000, whole.len()] {
        let mut s = EngineSession::new();
        let pieces: Vec<&[u8]> = whole.chunks(size).collect();
        let answer = ok(load_chunks(&mut s, &request, &pieces).unwrap());
        assert_eq!(answer, from_file_answer, "chunk {size}");
        for probe in [
            json!({"op": "export"}),
            json!({"op": "content"}),
            json!({"op": "digest"}),
        ] {
            assert_eq!(
                s.run_value(&probe),
                from_file.run_value(&probe),
                "{probe} after chunk {size}"
            );
            assert_eq!(
                s.run_value(&probe),
                original.run_value(&probe),
                "{probe} against the original"
            );
        }
    }
}

#[test]
fn a_record_that_is_refused_leaves_the_session_as_it_was() {
    let mut original = session(40);
    let (_, whole) = file(&mut original, json!({}));
    let mut target = session(5);
    let before = target.run_value(&json!({"op": "export"})).to_string();
    let request = json!({"op": "load", "bytes": true, "scene": false});
    // Cut short: refused at the end, as the framed load refuses it.
    let framed = {
        let mut s = session(5);
        let (answer, _) = s.run_framed(&request.to_string(), &whole[..whole.len() - 9]);
        serde_json::from_str::<Value>(&answer).unwrap()
    };
    let refused = load_chunks(&mut target, &request, &[&whole[..whole.len() - 9]]).unwrap_err();
    assert_eq!(refused["error"], "badBinary", "{refused}");
    assert_eq!(refused["error"], framed["error"]);
    // A flipped byte in a section.
    let mut damaged = whole.clone();
    let at = whole.len() / 2;
    damaged[at] ^= 0x40;
    let refused = load_chunks(&mut target, &request, &[&damaged]).unwrap_err();
    assert_eq!(refused["error"], "badBinary", "{refused}");
    // Another engine version is refused before the rest of the record is fed.
    let mut other = original
        .run_framed(r#"{"op":"export","format":"binary"}"#, &[])
        .1
        .unwrap();
    let engine = other
        .windows(6)
        .position(|w| w == arqlet_model::ENGINE_VERSION.as_bytes())
        .expect("the engine version in the strings");
    other[engine + 5] = b'9';
    let table = u32::from_le_bytes(other[28..32].try_into().unwrap()) as usize;
    for i in 0..table {
        let e = 64 + 40 * i;
        let offset = u64::from_le_bytes(other[e + 8..e + 16].try_into().unwrap()) as usize;
        let length = u64::from_le_bytes(other[e + 16..e + 24].try_into().unwrap()) as usize;
        let crc = arqlet_model::binary::crc32c(&other[offset..offset + length]);
        other[e + 32..e + 36].copy_from_slice(&crc.to_le_bytes());
    }
    let table_crc = arqlet_model::binary::crc32c(&other[64..64 + 40 * table]);
    other[40..44].copy_from_slice(&table_crc.to_le_bytes());
    let end = other.len();
    other[end - 8..end - 4].copy_from_slice(&table_crc.to_le_bytes());
    other[44..48].fill(0);
    let header_crc = arqlet_model::binary::crc32c(&other[..64]);
    other[44..48].copy_from_slice(&header_crc.to_le_bytes());
    let mut loader = target.record_loader(&request.to_string());
    let mut fed = 0;
    let mut refusal = None;
    for piece in other.chunks(50) {
        fed += piece.len();
        if let Err(e) = loader.feed(piece) {
            refusal = Some(serde_json::from_str::<Value>(&e).unwrap());
            break;
        }
    }
    let refusal = refusal.expect("refused");
    assert_eq!(refusal["error"], "engineMismatch", "{refusal}");
    assert!(fed < other.len(), "the whole record was fed");
    // The session is as it was after every refusal.
    assert_eq!(
        target.run_value(&json!({"op": "export"})).to_string(),
        before
    );
}

#[test]
fn the_limits_of_the_request_and_the_byte_cap_refuse_before_the_body() {
    let mut original = session(40);
    let (_, whole) = file(&mut original, json!({}));
    let mut target = session(5);
    let request = json!({"op": "load", "bytes": true, "maxFileBytes": 100});
    let mut loader = target.record_loader(&request.to_string());
    let refusal: Value = serde_json::from_str(&loader.feed(&whole[..64]).unwrap_err()).unwrap();
    assert_eq!(refusal["error"], "tooLarge", "{refusal}");
    // The byte cap: refused once the table is in, with the numbers of the cap.
    let mut capped = EngineSession::new();
    ok(capped.run_value(&json!({"op": "sessionLimit", "maxBytes": 400})));
    let mut loader = capped.record_loader(r#"{"op":"load","bytes":true}"#);
    let table = 64 + 40 * u32::from_le_bytes(whole[28..32].try_into().unwrap()) as usize;
    let refusal: Value = serde_json::from_str(&loader.feed(&whole[..table]).unwrap_err()).unwrap();
    assert_eq!(refusal["error"], "tooLarge", "{refusal}");
    for field in ["bytes", "cap", "held"] {
        assert!(refusal[field].is_u64(), "{refusal}");
    }
    // A request that is not a binary load takes no record.
    let loader = target.record_loader(r#"{"op":"export"}"#);
    assert!(loader.finish().is_err());
    let (answer, writer) = target.export_stream(r#"{"op":"export","format":"binary"}"#);
    assert!(writer.is_some());
    assert_eq!(serde_json::from_str::<Value>(&answer).unwrap()["ok"], true);
}

#[test]
fn a_streamed_export_runs_only_an_export_of_the_binary_file() {
    let mut s = session(5);
    for request in [
        json!({"op": "import", "graph": graph(40), "limit": 1000, "scene": false}),
        json!({"op": "export"}),
        json!({"op": "export", "format": "json"}),
        json!({"op": "query", "query": "MATCH (n) RETURN count(n)"}),
    ] {
        let (answer, writer) = s.export_stream(&request.to_string());
        let answer: Value = serde_json::from_str(&answer).unwrap();
        assert!(writer.is_none(), "{request}");
        assert_eq!(answer["error"], "badRequest", "{request}: {answer}");
    }
    // The refused import changed nothing: the session still holds the 5-leaf graph.
    let (_, after) = file(&mut s, json!({}));
    let (_, same) = file(&mut session(5), json!({}));
    assert_eq!(after, same);
}
