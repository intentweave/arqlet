//! #600, ADR 0046 stage 3 (provisional): the page of `exportRows` and `diffRows` as a binary file (`kind` 5, `format: "binary"` in a
//! framed call), with the content key (`contentKey: true`), and the pages of a diff as the rows of `rowsToChange` (`bytes: true`).
//! Acceptance, through the session's framed call. The JSON answers (`row_diff.rs`, `row_kinds.rs`, checked there against the
//! independent oracle `tools/row-diff-oracle.py`) are the reference: a binary page, read back, is the JSON page.
use arqlet_model::binary::{crc32c, decode_graph, decode_page, DecodeLimits, Page, PageRow};
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn node(id: &str, parent: Option<&str>) -> Value {
    json!({"id": id, "kind": "fn", "label": id, "parentId": parent})
}

fn edge(id: &str, source: &str, target: Value) -> Value {
    json!({"id": id, "kind": "calls", "source": source, "target": target})
}

fn group(id: &str, members: &[&str]) -> Value {
    json!({"id": id, "label": id, "members": members})
}

/// Revision A: a container, a cycle, a self-loop, parallel edges, a weight, two unresolved edges, memberships of two dimensions,
/// ids that sort differently as bytes and as characters, and properties.
fn revision_a() -> Value {
    let mut weighted = edge("e-w", "a", json!("b"));
    weighted["weight"] = json!(7);
    json!({"graph": {
        "nodes": [node("pkg", None), node("a", Some("pkg")), node("b", Some("pkg")), node("c", Some("pkg")), node("d", None),
            node("\u{e9}", None), node("Z", None)],
        "edges": [edge("e1", "a", json!("b")), edge("e2", "b", json!("c")), edge("e3", "c", json!("a")),
            edge("loop", "a", json!("a")), edge("par1", "b", json!("c")), edge("par2", "b", json!("c")), weighted,
            edge("u-null", "a", Value::Null), edge("u-gone", "b", json!("zz"))],
        "memberships": {"dimensions": [
            {"id": "zone", "label": "Zone", "groups": [group("z1", &["a", "b", "ghost"]), group("z2", &["c"]), group("z3", &[])]},
            {"id": "team", "groups": [group("t1", &["a", "c"])]}]}},
        "payload": {"edges": {"u-null": {"why": "dangling"}, "e1": {"n": 3}},
            "nodes": {"a": {"owner": "ann", "loc": 12, "ratio": 0.5, "tags": ["x", "y"]}, "\u{e9}": {"name": "caf\u{e9}"}}}})
}

/// Revision B: relabelled, retargeted, added and removed entities, a property removed and one changed, memberships moved.
fn revision_b() -> Value {
    let mut b = revision_a();
    let zone = &mut b["graph"]["memberships"]["dimensions"][0]["groups"];
    zone[0]["members"] = json!(["a", "ghost", "d"]);
    let nodes = b["graph"]["nodes"].as_array_mut().unwrap();
    nodes.retain(|n| n["id"] != "Z");
    nodes.iter_mut().find(|n| n["id"] == "a").unwrap()["label"] = json!("a renamed");
    nodes.push(node("new", Some("pkg")));
    let edges = b["graph"]["edges"].as_array_mut().unwrap();
    edges.retain(|e| e["id"] != "e3" && e["id"] != "u-gone");
    edges.iter_mut().find(|e| e["id"] == "e2").unwrap()["target"] = json!("a");
    edges.iter_mut().find(|e| e["id"] == "u-null").unwrap()["kind"] = json!("reads");
    edges.push(edge("e-new", "new", json!("a")));
    edges.push(edge("u-new", "d", Value::Null));
    b["payload"]["nodes"]["a"] = json!({"owner": "cy"});
    b["payload"]["edges"]["e1"] = json!({"n": 3.5});
    b
}

fn session(revision: &Value) -> EngineSession {
    let mut s = EngineSession::new();
    ok(s.run_value(
        &json!({"op": "import", "graph": revision["graph"], "limit": 100, "scene": false,
        "options": {"appearance": {"openEnds": "unresolved"}}}),
    ));
    ok(s.run_value(&json!({"op": "payload", "set": revision["payload"]})));
    s
}

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], true, "{answer}");
    answer
}

const ALL: [&str; 4] = ["node", "edge", "membership", "unresolvedEdge"];

fn framed(s: &mut EngineSession, request: &Value, bytes: &[u8]) -> (Value, Option<Vec<u8>>) {
    let (answer, out) = s.run_framed(&request.to_string(), bytes);
    (serde_json::from_str(&answer).unwrap(), out)
}

fn limits() -> DecodeLimits {
    DecodeLimits::default()
}

/// The JSON pages of `op` joined.
fn json_rows(s: &mut EngineSession, op: &str, limit: u64, extra: &Value) -> Vec<Value> {
    let (mut rows, mut cursor) = (Vec::new(), Value::Null);
    loop {
        let mut request = json!({"op": op, "limit": limit, "cursor": cursor, "kinds": ALL});
        for (k, v) in extra.as_object().unwrap() {
            request[k] = v.clone();
        }
        let answer = ok(s.run_value(&request));
        rows.extend(answer["rows"].as_array().unwrap().iter().cloned());
        cursor = answer["next"].clone();
        if cursor.is_null() {
            return rows;
        }
    }
}

/// The binary pages of `op`, each as its file, with the cursor of each.
fn binary_pages(
    s: &mut EngineSession,
    op: &str,
    limit: u64,
    extra: &Value,
    key: bool,
) -> Vec<Vec<u8>> {
    let (mut files, mut cursor) = (Vec::new(), Value::Null);
    loop {
        let mut request = json!({"op": op, "limit": limit, "cursor": cursor, "kinds": ALL, "format": "binary", "contentKey": key});
        for (k, v) in extra.as_object().unwrap() {
            request[k] = v.clone();
        }
        let (answer, out) = framed(s, &request, &[]);
        ok(answer.clone());
        assert_eq!(answer["bytes"], true);
        assert!(answer.get("rows").is_none(), "{answer}");
        let file = out.expect("the page is the buffer beside the answer");
        let page = decode_page(&file, &limits()).unwrap();
        assert_eq!(page.rows.len() as u64, answer["rowCount"].as_u64().unwrap());
        assert_eq!(page.next.as_deref(), answer["next"].as_str());
        cursor = answer["next"].clone();
        files.push(file);
        if cursor.is_null() {
            return files;
        }
    }
}

fn rows_of(files: &[Vec<u8>]) -> Vec<PageRow> {
    files
        .iter()
        .flat_map(|f| decode_page(f, &limits()).unwrap().rows)
        .collect()
}

fn json_of(rows: &[PageRow]) -> Vec<Value> {
    rows.iter().map(PageRow::to_json).collect()
}

/// The hash list a store keeps of an export of `s`: the base of a diff.
fn base_of(s: &mut EngineSession, kinds: &[&str]) -> Value {
    let rows = json_rows(s, "exportRows", 100, &json!({"kinds": kinds}));
    let list: Vec<Value> = rows
        .iter()
        .map(|r| json!({"kind": r["kind"], "id": r["id"], "hash": r["hash"]}))
        .collect();
    json!({"hashVersion": 1, "rows": list})
}

#[test]
fn a_binary_export_page_is_the_json_page_and_the_pages_joined_are_the_whole() {
    let mut s = session(&revision_a());
    for key in [false, true] {
        let whole = rows_of(&binary_pages(&mut s, "exportRows", 10_000, &json!({}), key));
        assert!(whole.len() > 20, "{}", whole.len());
        // The JSON round trip of the file is the JSON export, for every page size.
        for limit in [1, 3, 7, 10_000] {
            let files = binary_pages(&mut s, "exportRows", limit, &json!({}), key);
            let rows = rows_of(&files);
            assert_eq!(rows, whole, "limit {limit}, key {key}");
            assert_eq!(
                json_of(&rows),
                json_rows(&mut s, "exportRows", limit, &json!({})),
                "limit {limit}, key {key}"
            );
        }
    }
    // The node and edge rows are the graph the binary graph file holds.
    let (answer, out) = framed(
        &mut s,
        &json!({"op": "export", "format": "binary", "graph": true}),
        &[],
    );
    ok(answer);
    let graph = decode_graph(&out.unwrap(), &limits()).unwrap();
    let whole = rows_of(&binary_pages(&mut s, "exportRows", 4, &json!({}), true));
    let nodes: Vec<_> = whole
        .iter()
        .filter_map(|r| match &r.body {
            arqlet_model::binary::PageBody::Node(n) => Some(n.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(nodes.len(), graph.nodes.len());
    for n in &nodes {
        assert!(graph.nodes.iter().any(|g| g == n), "{n:?}");
    }
    let edges = whole
        .iter()
        .filter(|r| matches!(r.body, arqlet_model::binary::PageBody::Edge(_)))
        .count();
    assert_eq!(edges, graph.edges.len());
}

#[test]
fn a_binary_delta_page_is_the_json_row_diff() {
    let (mut a, mut b) = (session(&revision_a()), session(&revision_b()));
    let base = base_of(&mut a, &ALL);
    let extra = json!({"base": base});
    let expected = json_rows(&mut b, "diffRows", 1000, &extra);
    assert!(expected.iter().any(|r| r["op"] == "add"));
    assert!(expected.iter().any(|r| r["op"] == "change"));
    assert!(expected.iter().any(|r| r["op"] == "remove"));
    for limit in [1, 2, 5, 1000] {
        for key in [false, true] {
            let files = binary_pages(&mut b, "diffRows", limit, &extra, key);
            let pages: Vec<Page> = files
                .iter()
                .map(|f| decode_page(f, &limits()).unwrap())
                .collect();
            assert!(pages.iter().all(|p| p.diff));
            assert_eq!(
                json_of(&rows_of(&files)),
                expected,
                "limit {limit}, key {key}"
            );
        }
    }
}

#[test]
fn binary_pages_ingest_to_the_session_the_json_rows_give() {
    let (mut b, mut json_side, mut binary_side) = (
        session(&revision_b()),
        session(&revision_a()),
        session(&revision_a()),
    );
    // A change cannot say a membership or an unresolved edge (`row_kinds.rs`): the rows of nodes and edges.
    let base = base_of(&mut json_side, &["node", "edge"]);
    let extra = json!({"base": base, "kinds": ["node", "edge"]});
    let json_diff = json_rows(&mut b, "diffRows", 3, &extra);
    let converted = ok(json_side.run_value(&json!({"op": "rowsToChange", "rows": json_diff})));
    // Several pages in one buffer, one after the other.
    let files = binary_pages(&mut b, "diffRows", 3, &extra, true);
    assert!(files.len() > 2);
    let buffer = files.concat();
    let (answer, _) = framed(
        &mut binary_side,
        &json!({"op": "rowsToChange", "bytes": true}),
        &buffer,
    );
    assert_eq!(
        answer, converted,
        "the change is the one the JSON rows make"
    );
    for s in [&mut json_side, &mut binary_side] {
        let mut request = converted["change"].clone();
        request["op"] = json!("change");
        request["layout"] = json!("defer");
        ok(s.run_value(&request));
    }
    let all = |s: &mut EngineSession| json_rows(s, "exportRows", 100, &json!({}));
    let (head, from_json, from_binary) = (all(&mut b), all(&mut json_side), all(&mut binary_side));
    // The memberships and unresolved edges are not rows of a change (their own tests are in `row_kinds.rs`): compare the rest.
    let plain = |rows: &[Value]| {
        rows.iter()
            .filter(|r| r["kind"] == "node" || r["kind"] == "edge")
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(from_binary, from_json);
    assert_eq!(plain(&from_binary), plain(&head));
}

#[test]
fn a_stale_cursor_is_refused_in_binary_as_in_json() {
    let mut s = session(&revision_a());
    let request = json!({"op": "exportRows", "limit": 3, "kinds": ALL, "format": "binary"});
    let (answer, _) = framed(&mut s, &request, &[]);
    let cursor = ok(answer)["next"].clone();
    assert!(cursor.is_string());
    // The session moves on: a change makes a new revision.
    ok(s.run_value(&json!({"op": "change", "layout": "defer",
        "patch": {"nodes": [node("later", None)]}})));
    let mut again = request.clone();
    again["cursor"] = cursor.clone();
    let (answer, out) = framed(&mut s, &again, &[]);
    assert_eq!(answer["ok"], false, "{answer}");
    assert!(
        answer["error"].as_str().unwrap().contains("Stale cursor"),
        "{answer}"
    );
    assert!(out.is_none());
    let mut as_json = json!({"op": "exportRows", "limit": 3, "kinds": ALL});
    as_json["cursor"] = cursor;
    let refused = s.run_value(&as_json);
    assert_eq!(refused["error"], answer["error"]);
}

/// A page file with the section table's entry for `tag` changed by `f` and every checksum made again (a page that is damaged on
/// purpose and still has valid checksums).
fn repaired(mut file: Vec<u8>, tag: &[u8; 4], f: impl Fn(&mut [u8])) -> Vec<u8> {
    let count = u32::from_le_bytes(file[28..32].try_into().unwrap()) as usize;
    for i in 0..count {
        let e = 64 + i * 40;
        if &file[e..e + 4] == tag {
            f(&mut file[e..e + 40]);
        }
    }
    let table = crc32c(&file[64..64 + count * 40]);
    file[40..44].copy_from_slice(&table.to_le_bytes());
    file[44..48].fill(0);
    let header = crc32c(&file[..64]);
    file[44..48].copy_from_slice(&header.to_le_bytes());
    let at = file.len() - 8;
    file[at..at + 4].copy_from_slice(&table.to_le_bytes());
    file
}

#[test]
fn a_damaged_page_is_refused_by_name_and_the_session_is_left_alone() {
    let (mut a, mut b) = (session(&revision_a()), session(&revision_b()));
    let base = base_of(&mut a, &["node", "edge"]);
    let files = binary_pages(
        &mut b,
        "diffRows",
        1000,
        &json!({"base": base, "kinds": ["node", "edge"]}),
        true,
    );
    let good = files[0].clone();
    let before = json_rows(&mut a, "exportRows", 100, &json!({}));
    let ingest = |s: &mut EngineSession, bytes: &[u8], extra: Value| {
        let mut request = json!({"op": "rowsToChange", "bytes": true});
        for (k, v) in extra.as_object().unwrap() {
            request[k] = v.clone();
        }
        framed(s, &request, bytes).0
    };
    assert_eq!(ingest(&mut a, &good, json!({}))["ok"], true);

    // A flipped bit in a section: the checksum of the section.
    let mut flipped = good.clone();
    let at = flipped.len() / 2;
    flipped[at] ^= 1;
    let answer = ingest(&mut a, &flipped, json!({}));
    assert_eq!(answer["error"], "badBinary", "{answer}");

    // Cut short, extended, empty, a header only.
    for bytes in [&good[..good.len() - 8], &good[..64], &good[..40], &[][..]] {
        let answer = ingest(&mut a, bytes, json!({}));
        assert_eq!(answer["ok"], false, "{answer}");
        assert_eq!(answer["error"], "badBinary", "{answer}");
    }
    let mut longer = good.clone();
    longer.extend_from_slice(&[0; 8]);
    assert_eq!(ingest(&mut a, &longer, json!({}))["error"], "badBinary");

    // A content key that is not the rows' key, with every checksum valid: the trailer's first byte changed.
    let mut wrong_key = good.clone();
    let at = wrong_key.len() - 24;
    wrong_key[at] ^= 0xFF;
    let answer = ingest(&mut a, &wrong_key, json!({}));
    assert_eq!(answer["error"], "badBinary", "{answer}");
    assert!(
        answer["reason"].as_str().unwrap().contains("content key"),
        "{answer}"
    );

    // A page whose bytes are a graph file, and one that is an export page where a diff is needed.
    let (answer, out) = framed(
        &mut a,
        &json!({"op": "export", "format": "binary", "graph": true}),
        &[],
    );
    ok(answer);
    assert_eq!(
        ingest(&mut a, &out.unwrap(), json!({}))["error"],
        "badBinary"
    );
    let export = binary_pages(&mut a, "exportRows", 1000, &json!({}), false);
    let answer = ingest(&mut a, &export[0], json!({}));
    assert!(
        answer["reason"].as_str().unwrap().contains("exportRows"),
        "{answer}"
    );

    // Bytes with a request that does not take them, and a request that needs them without.
    let (answer, _) = framed(&mut a, &json!({"op": "exportRows"}), &good);
    assert_eq!(answer["error"], "unexpectedBytes");
    let (answer, _) = framed(&mut a, &json!({"op": "rowsToChange", "bytes": true}), &[]);
    assert_eq!(answer["error"], "badBinary");

    assert_eq!(json_rows(&mut a, "exportRows", 100, &json!({})), before);
}

#[test]
fn a_changed_row_with_a_valid_key_of_its_own_is_refused_by_its_hash() {
    // A forged page: the row of a node says another label than its hash was made of, and the key is made again from the rows
    // as they are, so only the check of the row's hash finds it.
    let mut s = session(&revision_a());
    let mut page = decode_page(
        &binary_pages(&mut s, "exportRows", 1000, &json!({}), true)[0],
        &limits(),
    )
    .unwrap();
    let forged = page
        .rows
        .iter_mut()
        .find_map(|r| match &mut r.body {
            arqlet_model::binary::PageBody::Node(n) => Some(n),
            _ => None,
        })
        .unwrap();
    forged.label = "forged".into();
    let file = arqlet_model::binary::encode_page(&page, true).unwrap();
    let error = decode_page(&file, &limits()).unwrap_err();
    assert!(error.reason.contains("hash of row"), "{error}");
    // Without the key the page is read as it is (the hash is the store's to check).
    let file = arqlet_model::binary::encode_page(&page, false).unwrap();
    assert!(decode_page(&file, &limits()).is_ok());
}

#[test]
fn oversized_counts_are_too_large_before_anything_is_allocated() {
    let mut s = session(&revision_a());
    let file = binary_pages(&mut s, "exportRows", 1000, &json!({}), true).remove(0);
    // ROWS claims more rows than a page may have, and every checksum is valid.
    let huge = repaired(file.clone(), b"ROWS", |e| {
        e[24..32].copy_from_slice(&(1u64 << 40).to_le_bytes())
    });
    let error = decode_page(&huge, &limits()).unwrap_err();
    assert_eq!(error.kind.name(), "tooLarge", "{error}");
    let (answer, _) = framed(&mut s, &json!({"op": "rowsToChange", "bytes": true}), &huge);
    assert_eq!(answer["error"], "tooLarge", "{answer}");
    // A count that is allowed but larger than the bytes of the section is refused as it is read, with nothing allocated by it.
    let lying = repaired(file.clone(), b"ROWS", |e| {
        e[24..32].copy_from_slice(&((1u64 << 20) - 1).to_le_bytes())
    });
    assert_eq!(
        decode_page(&lying, &limits()).unwrap_err().kind.name(),
        "badBinary"
    );
    // The request's own limit on a file.
    let (answer, _) = framed(
        &mut s,
        &json!({"op": "rowsToChange", "bytes": true, "maxFileBytes": 100}),
        &file,
    );
    assert_eq!(answer["error"], "tooLarge", "{answer}");
}

#[test]
fn a_page_is_the_same_bytes_every_time_and_a_binary_request_outside_a_frame_is_refused() {
    let mut s = session(&revision_a());
    let one = binary_pages(&mut s, "exportRows", 5, &json!({}), true);
    let two = binary_pages(&mut s, "exportRows", 5, &json!({}), true);
    assert_eq!(one, two);
    // Another session of the same content: the same bytes (the cursor has the session's sequence, so compare the rows' columns).
    let mut other = session(&revision_a());
    assert_eq!(
        json_of(&rows_of(&one)),
        json_of(&rows_of(&binary_pages(
            &mut other,
            "exportRows",
            5,
            &json!({}),
            true
        )))
    );
    let answer = s.run_value(&json!({"op": "exportRows", "format": "binary"}));
    assert_eq!(answer["ok"], false);
    assert!(
        answer["error"].as_str().unwrap().contains("framed"),
        "{answer}"
    );
    // The JSON request of before is unchanged: no `format`, no `bytes`.
    let plain = ok(s.run_value(&json!({"op": "exportRows", "limit": 2})));
    assert!(plain["rows"].is_array());
    assert!(plain.get("bytes").is_none());
}
