//! #600 (provisional): a snapshot file with its first layout pending, loaded with `graphForm: "compact"`, holds its whole graph as the
//! compact columns, read from the file's string table without the typed lists. The answer, `memory` and every read are byte for byte
//! those of the JSON `load` of the same snapshot with the same request; a file or request that the compact reading cannot prove equal
//! is read by the typed path, and a refused file is refused with the words the typed path gives. Reference: the request with a field
//! the compact reading does not take (`keep: false`, which changes nothing); candidate: the plain request.
use arqlet_model::binary::crc32c;
use arqlet_runtime::engine_session::EngineSession;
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

fn framed(s: &mut EngineSession, request: &Value, bytes: &[u8]) -> (Value, Option<Vec<u8>>) {
    let (answer, out) = s.run_framed(&request.to_string(), bytes);
    (serde_json::from_str(&answer).unwrap(), out)
}

/// The session of a deferred import and what it exports: the snapshot as JSON and as a file (`pending` leaves the layout pending).
fn exported(g: &Value, limit: u64, pending: bool, extra: Value) -> (Value, Vec<u8>) {
    let mut s = EngineSession::new();
    assert_eq!(
        s.run_value(&json!({"op": "layoutMode", "mode": "onDemand"}))["ok"],
        true
    );
    let a = s.run_value(&json!({"op": "import", "graph": g, "limit": limit, "scene": false}));
    assert_eq!(a["ok"], true, "{a}");
    let mut request = json!({"op": "export"});
    if pending {
        request["layout"] = json!("pending");
    }
    if let Some(map) = extra.as_object() {
        request.as_object_mut().unwrap().extend(map.clone());
    }
    let snapshot = s.run_value(&request);
    assert_eq!(snapshot["ok"], true, "{snapshot}");
    request["format"] = json!("binary");
    let (answer, file) = framed(&mut s, &request, &[]);
    assert_eq!(answer["ok"], true, "{answer}");
    (snapshot["snapshot"].clone(), file.expect("the file"))
}

fn plain() -> Value {
    json!({"op": "load", "bytes": true, "scene": false, "graphForm": "compact"})
}

/// The same request as `plain`, with a field that sends it the typed way.
fn typed() -> Value {
    let mut r = plain();
    r["keep"] = json!(false);
    r
}

const READS: [&str; 0] = [];

fn reads(g: &Value) -> Vec<Value> {
    let first = g["nodes"][1]["id"].as_str().unwrap().to_string();
    let _ = READS;
    vec![
        json!({"op": "memory"}),
        json!({"op": "find", "query": "member1"}),
        json!({"op": "find", "query": "pkg", "limit": 5}),
        json!({"op": "neighbourhood", "nodeId": first, "hops": 2}),
        json!({"op": "details", "nodeId": first}),
        json!({"op": "details", "edgeId": "e5"}),
        json!({"op": "details", "edgeId": "loop"}),
        json!({"op": "details", "nodeId": "no such node"}),
        json!({"op": "query", "query": "MATCH (n) RETURN count(n) AS c"}),
        json!({"op": "export", "format": "binary", "graph": true}),
        json!({"op": "scene"}),
        json!({"op": "export"}),
        json!({"op": "layout"}),
        json!({"op": "memory"}),
    ]
}

/// Candidate (the plain request, the file) against reference (the JSON snapshot, then the file the typed way).
fn same(g: &Value, limit: u64, pending: bool, extra: Value, expect_streamed: bool) -> Value {
    let (snapshot, file) = exported(g, limit, pending, extra);
    let mut by_json = EngineSession::new();
    let mut json_request =
        json!({"op": "load", "snapshot": snapshot, "scene": false, "graphForm": "compact"});
    json_request["keep"] = json!(false);
    let reference = by_json.run_value(&json_request);
    let mut by_typed = EngineSession::new();
    let _ = arqlet_runtime::take_streamed_loads();
    let (typed_answer, _) = framed(&mut by_typed, &typed(), &file);
    assert_eq!(
        arqlet_runtime::take_streamed_loads(),
        0,
        "the typed way reads no columns"
    );
    assert_eq!(
        reference, typed_answer,
        "the file read the typed way is the JSON load"
    );
    let mut candidate = EngineSession::new();
    let (answer, _) = framed(&mut candidate, &plain(), &file);
    assert_eq!(
        arqlet_runtime::take_streamed_loads(),
        usize::from(expect_streamed),
        "the compact reading ran or not: {answer}"
    );
    assert_eq!(reference, answer, "the load");
    for read in reads(g) {
        let want = by_typed.run_value(&read);
        assert_eq!(want, candidate.run_value(&read), "{read}");
        // A laid-out snapshot's drawing is estimated a little differently from its JSON and from its file (not this change's).
        if pending {
            assert_eq!(want, by_json.run_value(&read), "{read}");
        }
    }
    answer
}

#[test]
fn a_pending_snapshot_loads_into_the_compact_columns_as_the_json_load_does() {
    for (trees, per, limit) in [(40, 100, 7), (12, 50, 200), (3, 12, 5), (30, 30, 899)] {
        let g = graph(trees, per);
        let a = same(&g, limit, true, json!({}), true);
        assert_eq!(a["ok"], true, "{a}");
    }
}

#[test]
fn what_the_typed_path_decides_it_still_decides() {
    let g = graph(8, 40);
    let n = g["nodes"].as_array().unwrap().len() as u64;
    // A snapshot that is not pending (its layout is made), a view that holds the whole graph, a limit the graph does not exceed.
    same(&g, 60, false, json!({}), false);
    same(&g, n, true, json!({}), false);
    same(&g, n + 5, true, json!({}), false);
    // Fields of the request that the typed path reads.
    let (snapshot, file) = exported(&g, 60, true, json!({}));
    for (k, v) in [
        ("keep", json!(true)),
        ("sequence", json!(7)),
        ("nextMark", json!(3)),
        ("graphForm", json!("flat")),
        ("graphForm", json!("other")),
        ("content", Value::Null),
    ] {
        let (mut a, mut b) = (plain(), plain());
        a[k] = v.clone();
        b[k] = v.clone();
        let (mut by_file, mut by_json) = (EngineSession::new(), EngineSession::new());
        let _ = arqlet_runtime::take_streamed_loads();
        let (got, _) = framed(&mut by_file, &a, &file);
        assert_eq!(arqlet_runtime::take_streamed_loads(), 0, "{k}");
        let mut j =
            json!({"op": "load", "snapshot": snapshot, "scene": false, "graphForm": "compact"});
        j[k] = v;
        assert_eq!(got, by_json.run_value(&j), "{k}");
        let m = json!({"op": "memory"});
        assert_eq!(by_file.run_value(&m), by_json.run_value(&m), "{k}");
    }
    // Without the form the load is the flat one it always was.
    let mut flat = plain();
    flat.as_object_mut().unwrap().remove("graphForm");
    let mut by_file = EngineSession::new();
    let _ = arqlet_runtime::take_streamed_loads();
    let (got, _) = framed(&mut by_file, &flat, &file);
    assert_eq!(arqlet_runtime::take_streamed_loads(), 0);
    assert_eq!(got["ok"], true);
    assert!(by_file.run_value(&json!({"op": "memory"}))["graphForm"].is_null());
}

/// What the compact columns do not carry is the typed path's: more kinds than 255, a triangle.
#[test]
fn a_graph_the_columns_do_not_carry_falls_back() {
    let mut g = graph(4, 100);
    for i in 0..300 {
        g["nodes"][i]["kind"] = json!(format!("kind{i}"));
    }
    same(&g, 50, true, json!({}), false);
    let mut g = graph(8, 40);
    let last = g["nodes"].as_array().unwrap().len() - 1;
    g["nodes"][last]["shape"] = json!("triangle");
    same(&g, 50, true, json!({}), false);
}

// ---- Corrupt files: the refusal is the typed path's, and the session stays as it was. ----

fn target() -> (EngineSession, Vec<u8>) {
    let (_, file) = exported(&graph(3, 12), 10, true, json!({}));
    let other = json!({"nodes": [{"id": "only", "kind": "k", "label": "only"}], "edges": []});
    let mut s = EngineSession::new();
    let a = s.run_value(&json!({"op": "import", "graph": other, "limit": 100, "scene": false}));
    assert_eq!(a["ok"], true);
    (s, file)
}

fn refused(s: &mut EngineSession, bytes: &[u8], what: &str) {
    let before = s.run_value(&json!({"op": "export"})).to_string();
    let (answer, _) = framed(s, &plain(), bytes);
    let (reference, _) = framed(&mut EngineSession::new(), &typed(), bytes);
    assert_eq!(
        answer["ok"], reference["ok"],
        "{what}: {answer} / {reference}"
    );
    if answer["ok"] == false {
        assert_eq!(answer["error"], reference["error"], "{what}");
        assert_eq!(answer["reason"], reference["reason"], "{what}");
        assert_eq!(
            s.run_value(&json!({"op": "export"})).to_string(),
            before,
            "{what}: a refused file changes nothing"
        );
    } else {
        // A byte the format ignores: the same session as the typed path makes.
        let (mut t, _) = target();
        let (again, _) = framed(&mut t, &typed(), bytes);
        assert_eq!(answer, again, "{what}");
        *s = target().0;
    }
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap())
}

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
    let end = (64 + 40 * count.min(64)).min(b.len() - 24);
    let table_crc = crc32c(&b[64..end]);
    b[40..44].copy_from_slice(&table_crc.to_le_bytes());
    let n = b.len();
    b[n - 8..n - 4].copy_from_slice(&table_crc.to_le_bytes());
    b[44..48].fill(0);
    let header_crc = crc32c(&b[..64]);
    b[44..48].copy_from_slice(&header_crc.to_le_bytes());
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
fn seeded_mutations_with_right_checksums_never_panic() {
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
        refused(&mut s, &bad, "mutation");
    }
}
