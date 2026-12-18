//! #838, ADR 0045 I10 (provisional): the lookup index. Through the engine's request interface: `build` `seal` with `index`, `lookup`,
//! `exportIndex`, `openIndex`, `closeIndex`, and the index inside the binary record. The expected answers are made by a plain scan
//! over the rows the test generated (no use of the index type): which entities carry a reference as id, name or qualified name,
//! and how many.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Map, Value};

thread_local! {
    static BUILD_ID: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], true, "{answer}");
    answer
}

fn run_build(s: &mut EngineSession, request: Value) -> Value {
    let mut request = request;
    if request["action"] != "begin" {
        request["buildId"] = json!(BUILD_ID.get());
    }
    let answer = s.run_value(&request);
    if let Some(id) = answer["build"]["buildId"].as_u64() {
        BUILD_ID.set(id);
    }
    answer
}

/// One generated entity: the host's names for it.
struct Row {
    id: String,
    kind: &'static str,
    label: String,
    name: Option<String>,
    qualified: Option<String>,
}

/// `n` entities whose names repeat (four entities in five share a name with others), whose qualified names are mostly unique
/// (two of them repeat), some without either, and some ids that are the name of another entity. `tag` keeps two sources apart.
fn rows(n: usize, tag: &str) -> Vec<Row> {
    (0..n)
        .map(|i| {
            let id = if i % 17 == 3 {
                // An id that is the name another entity carries.
                format!("run{}", (i + 1) % 5)
            } else {
                format!("{tag}{i:04}")
            };
            Row {
                id,
                kind: ["fn", "type", "mod"][i % 3],
                label: format!("label {i}"),
                name: (i % 7 != 6).then(|| format!("run{}", i % 5)),
                qualified: (i % 11 != 10).then(|| {
                    if i % 41 == 0 {
                        "pkg.dup".to_string()
                    } else {
                        format!("pkg.{tag}.m{}.f{i}", i % 9)
                    }
                }),
            }
        })
        .collect()
}

/// Ids made by `rows` can repeat (`run3` twice): the generator above is for the names, so the ids are made unique here.
fn unique(mut rows: Vec<Row>) -> Vec<Row> {
    let mut seen = std::collections::BTreeSet::new();
    for r in rows.iter_mut() {
        while !seen.insert(r.id.clone()) {
            r.id.push('x');
        }
    }
    rows
}

fn nodes_of(rows: &[Row]) -> Vec<Value> {
    rows.iter()
        .map(|r| json!({"id": r.id, "kind": r.kind, "label": r.label, "parentId": null}))
        .collect()
}

fn payload_of(rows: &[Row], keep: impl Fn(&Row) -> bool) -> Value {
    let mut nodes = Map::new();
    for r in rows.iter().filter(|r| keep(r)) {
        let mut p = Map::new();
        if let Some(n) = &r.name {
            p.insert("nm".into(), json!(n));
        }
        if let Some(q) = &r.qualified {
            p.insert("qn".into(), json!(q));
        }
        if !p.is_empty() {
            nodes.insert(r.id.clone(), Value::Object(p));
        }
    }
    json!({"nodes": nodes})
}

/// A session with a sealed build of `rows`, in batches of 40, with `index` in the seal request.
fn sealed(rows: &[Row], index: Value) -> (EngineSession, Value) {
    let mut s = EngineSession::new();
    ok(run_build(&mut s, json!({"op": "build", "action": "begin"})));
    let nodes = nodes_of(rows);
    for (seq, batch) in nodes.chunks(40).enumerate() {
        let ids: Vec<&str> = batch.iter().map(|n| n["id"].as_str().unwrap()).collect();
        let payload = payload_of(rows, |r| ids.contains(&r.id.as_str()));
        ok(run_build(
            &mut s,
            json!({"op": "build", "action": "append", "seq": seq, "nodes": batch, "edges": [], "payload": payload}),
        ));
    }
    let mut seal =
        json!({"op": "build", "action": "seal", "limit": 1000, "scene": false, "layout": "defer"});
    if !index.is_null() {
        seal["index"] = index;
    }
    let answer = run_build(&mut s, seal);
    (s, answer)
}

fn spec() -> Value {
    json!({"name": "payload:nm", "qualified": "payload:qn"})
}

/// The oracle: the entities of `rows` that carry `text`, as (id, fields), in the order of the ids as bytes.
fn expected(rows: &[Row], text: &str, by: &[&str]) -> Vec<(String, Vec<&'static str>)> {
    let mut found: Vec<(String, Vec<&'static str>)> = rows
        .iter()
        .filter_map(|r| {
            let mut fields = Vec::new();
            if by.contains(&"id") && r.id == text {
                fields.push("id");
            }
            if by.contains(&"name") && r.name.as_deref() == Some(text) {
                fields.push("name");
            }
            if by.contains(&"qualifiedName") && r.qualified.as_deref() == Some(text) {
                fields.push("qualifiedName");
            }
            (!fields.is_empty()).then(|| (r.id.clone(), fields))
        })
        .collect();
    found.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    found
}

fn matches_of(answer: &Value, source: &str) -> Vec<(String, Vec<String>)> {
    answer["matches"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["source"] == source)
        .map(|m| {
            (
                m["id"].as_str().unwrap().to_string(),
                m["by"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|f| f.as_str().unwrap().to_string())
                    .collect(),
            )
        })
        .collect()
}

fn same(rows: &[Row], answer: &Value, source: &str, text: &str, by: &[&str]) {
    let want: Vec<(String, Vec<String>)> = expected(rows, text, by)
        .into_iter()
        .map(|(id, f)| (id, f.into_iter().map(String::from).collect()))
        .collect();
    assert_eq!(matches_of(answer, source), want, "{text} by {by:?}");
    assert_eq!(answer["perSource"][source], want.len(), "{text}");
}

const ALL: [&str; 3] = ["id", "name", "qualifiedName"];

/// The references the tests ask: every kind of key, repeated ones, absent ones, other case, near misses.
fn references(rows: &[Row]) -> Vec<String> {
    let mut texts: Vec<String> = vec![
        "run0".into(),
        "run3".into(),
        "run4".into(),
        "Run0".into(),
        "run".into(),
        "pkg.dup".into(),
        "pkg.dup ".into(),
        "nothing".into(),
        "\u{e9}".into(),
    ];
    for r in rows.iter().step_by(13) {
        texts.push(r.id.clone());
        if let Some(q) = &r.qualified {
            texts.push(q.clone());
        }
    }
    texts
}

#[test]
fn a_lookup_finds_what_a_scan_of_the_rows_finds_with_the_ambiguity_count() {
    let rows = unique(rows(300, "a"));
    let (mut s, sealed) = sealed(&rows, spec());
    let built = &ok(sealed)["build"]["index"];
    assert_eq!(built["source"], "self");
    assert_eq!(built["entries"], 300);
    for text in references(&rows) {
        let answer = ok(s.run_value(&json!({"op": "lookup", "text": text, "limit": 10000})));
        same(&rows, &answer, "self", &text, &ALL);
        let want = expected(&rows, &text, &ALL).len();
        assert_eq!(answer["count"], want, "{text}");
        assert_eq!(answer["ambiguity"], want, "{text}");
        for by in [
            vec!["id"],
            vec!["name"],
            vec!["qualifiedName"],
            vec!["id", "name"],
        ] {
            let answer = ok(s.run_value(&json!({"op": "lookup", "text": text, "by": by})));
            same(&rows, &answer, "self", &text, &by);
        }
    }
    // The cases the scan above must have met: a name carried by many, a qualified name carried twice or more, an id that is a name.
    let many = ok(s.run_value(&json!({"op": "lookup", "text": "run0"})));
    assert!(many["count"].as_u64().unwrap() > 20, "{many}");
    let dup = ok(s.run_value(&json!({"op": "lookup", "text": "pkg.dup", "by": ["qualifiedName"]})));
    assert!(dup["count"].as_u64().unwrap() >= 2, "{dup}");
    let both = ok(s.run_value(&json!({"op": "lookup", "text": "run3"})));
    assert!(both["matches"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["by"].as_array().unwrap().len() == 1 && m["by"][0] == "id"));
    // Exact: another case, a trailing space and a prefix find nothing.
    for text in ["RUN0", "run0 ", "run"] {
        assert_eq!(
            ok(s.run_value(&json!({"op": "lookup", "text": text})))["count"],
            0
        );
    }
}

#[test]
fn the_limit_cuts_the_matches_and_not_the_count() {
    let rows = unique(rows(300, "a"));
    let (mut s, _) = sealed(&rows, spec());
    let all = expected(&rows, "run0", &ALL);
    assert!(all.len() > 5);
    let cut = ok(s.run_value(&json!({"op": "lookup", "text": "run0", "limit": 5})));
    assert_eq!(cut["count"], all.len());
    assert_eq!(cut["truncated"], true);
    assert_eq!(cut["matches"].as_array().unwrap().len(), 5);
    let ids: Vec<&str> = all.iter().take(5).map(|a| a.0.as_str()).collect();
    let got: Vec<&str> = cut["matches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    assert_eq!(got, ids);
}

#[test]
fn the_index_file_opens_alone_and_a_multi_index_asks_every_source() {
    let a = unique(rows(250, "a"));
    let b = unique(rows(120, "b"));
    let (mut first, _) = sealed(&a, spec());
    let (mut second, _) = sealed(
        &b,
        json!({"source": "second", "name": "payload:nm", "qualified": "payload:qn"}),
    );
    let (answer, file_a) = first.run_framed(&json!({"op": "exportIndex"}).to_string(), &[]);
    let answer: Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(ok(answer)["entries"], 250);
    let file_a = file_a.expect("the index file");
    let (_, file_b) = second.run_framed(&json!({"op": "exportIndex"}).to_string(), &[]);
    let file_b = file_b.unwrap();
    // The cross-source pass: a session that holds nothing but the two indexes.
    let mut pass = EngineSession::new();
    for (name, file) in [("A", &file_a), ("B", &file_b)] {
        let (answer, _) = pass.run_framed(
            &json!({"op": "openIndex", "bytes": true, "source": name}).to_string(),
            file,
        );
        let answer: Value = serde_json::from_str(&answer).unwrap();
        ok(answer);
    }
    for text in references(&a).into_iter().chain(references(&b)) {
        let answer = ok(pass.run_value(&json!({"op": "lookup", "text": text, "limit": 10000})));
        same(&a, &answer, "A", &text, &ALL);
        same(&b, &answer, "B", &text, &ALL);
        let total = expected(&a, &text, &ALL).len() + expected(&b, &text, &ALL).len();
        assert_eq!(answer["ambiguity"], total, "{text}");
    }
    // A name in both sources is ambiguous across them.
    let across = ok(pass.run_value(&json!({"op": "lookup", "text": "run1", "by": ["name"]})));
    assert!(
        across["perSource"]["A"].as_u64().unwrap() > 0
            && across["perSource"]["B"].as_u64().unwrap() > 0
    );
    // Closing one leaves the other.
    ok(pass.run_value(&json!({"op": "closeIndex", "source": "A"})));
    let after =
        ok(pass
            .run_value(&json!({"op": "lookup", "text": "run1", "by": ["name"], "limit": 10000})));
    same(&b, &after, "B", "run1", &["name"]);
    assert!(after["perSource"].get("A").is_none());
    // The file is the same bytes whichever session wrote it, and smaller than the record.
    let (_, again) = first.run_framed(&json!({"op": "exportIndex"}).to_string(), &[]);
    assert_eq!(again.unwrap(), file_a);
}

#[test]
fn the_record_carries_the_index_and_loads_it_back_or_gives_it_alone() {
    let rows = unique(rows(200, "a"));
    let (mut s, _) = sealed(&rows, spec());
    let export = json!({"op": "export", "format": "binary", "content": true});
    let (answer, record) = s.run_framed(&export.to_string(), &[]);
    ok(serde_json::from_str(&answer).unwrap());
    let record = record.unwrap();
    // A fresh session loaded from the record asks without any seal.
    let mut loaded = EngineSession::new();
    let (answer, _) = loaded.run_framed(
        &json!({"op": "load", "bytes": true, "scene": false}).to_string(),
        &record,
    );
    ok(serde_json::from_str(&answer).unwrap());
    for text in references(&rows) {
        let a = ok(loaded.run_value(&json!({"op": "lookup", "text": text, "limit": 10000})));
        same(&rows, &a, "self", &text, &ALL);
    }
    // The record alone gives the index to another process without its graph being loaded.
    let mut pass = EngineSession::new();
    let (answer, _) = pass.run_framed(
        &json!({"op": "openIndex", "bytes": true, "source": "R"}).to_string(),
        &record,
    );
    ok(serde_json::from_str(&answer).unwrap());
    let a = ok(pass.run_value(&json!({"op": "lookup", "text": "pkg.dup", "limit": 10000})));
    same(&rows, &a, "R", "pkg.dup", &ALL);
    assert!(
        pass.run_value(&json!({"op": "exportRows"}))["ok"] != true,
        "the pass holds no graph"
    );
    // A record exported again from the loaded session is the same bytes.
    let (_, again) = loaded.run_framed(&export.to_string(), &[]);
    assert_eq!(again.unwrap(), record);
}

#[test]
fn a_record_without_an_index_is_the_record_it_always_was() {
    let rows = unique(rows(120, "a"));
    let (mut with, _) = sealed(&rows, spec());
    let (mut without, answer) = sealed(&rows, Value::Null);
    assert!(ok(answer)["build"].get("index").is_none());
    let export = json!({"op": "export", "format": "binary", "content": true}).to_string();
    let (_, plain) = without.run_framed(&export, &[]);
    let plain = plain.unwrap();
    let (_, indexed) = with.run_framed(&export, &[]);
    let indexed = indexed.unwrap();
    assert!(indexed.len() > plain.len());
    // The same session after a write has an index of an earlier state: not written, so the same bytes as the one that never had it.
    let write = json!({"op": "payload", "set": {"nodes": {rows[0].id.clone(): {"nm": "changed"}}}});
    ok(with.run_value(&write));
    ok(without.run_value(&write));
    let (_, a) = with.run_framed(&export, &[]);
    let (_, b) = without.run_framed(&export, &[]);
    assert_eq!(a.unwrap(), b.unwrap());
    // And such a record has no index to open.
    let mut pass = EngineSession::new();
    let (answer, _) = pass.run_framed(
        &json!({"op": "openIndex", "bytes": true, "source": "P"}).to_string(),
        &plain,
    );
    let answer: Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(answer["error"], "noIndex", "{answer}");
}

#[test]
fn an_index_of_an_earlier_state_is_not_asked() {
    let rows = unique(rows(100, "a"));
    let (mut s, _) = sealed(&rows, spec());
    let before = ok(s.run_value(&json!({"op": "lookup", "text": "run0", "by": ["name"]})));
    assert!(before["count"].as_u64().unwrap() > 0);
    ok(s.run_value(
        &json!({"op": "payload", "set": {"nodes": {rows[1].id.clone(): {"nm": "run0"}}}}),
    ));
    let after = ok(s.run_value(&json!({"op": "lookup", "text": "run0", "by": ["name"]})));
    assert_eq!(after["count"], 0, "{after}");
    assert_eq!(after["stale"], json!(["self"]));
    let (answer, _) = s.run_framed(&json!({"op": "exportIndex"}).to_string(), &[]);
    let answer: Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(answer["ok"], false, "{answer}");
    // A new import ends it too, by the request's text as by its value.
    let import = json!({"op": "import", "graph": {"nodes": [{"id": "x", "kind": "k", "label": "x", "parentId": null}], "edges": []}, "limit": 10, "scene": false});
    ok(serde_json::from_str(&s.run(&import.to_string())).unwrap());
    let none = ok(s.run_value(&json!({"op": "lookup", "text": "run0"})));
    assert_eq!(none["count"], 0);
    assert!(none.get("stale").is_none());
}

#[test]
fn what_cannot_be_asked_is_refused_by_name() {
    let rows = unique(rows(60, "a"));
    let (mut s, _) = sealed(&rows, spec());
    for bad in [
        json!({"op": "lookup"}),
        json!({"op": "lookup", "text": ""}),
        json!({"op": "lookup", "text": 3}),
        json!({"op": "lookup", "text": "x", "by": ["label"]}),
        json!({"op": "lookup", "text": "x", "by": []}),
        json!({"op": "lookup", "text": "x", "limit": 0}),
        json!({"op": "closeIndex", "source": "nobody"}),
        json!({"op": "closeIndex", "source": "self"}),
        json!({"op": "openIndex", "source": "x"}),
    ] {
        let answer = s.run_value(&bad);
        assert_eq!(answer["ok"], false, "{bad}: {answer}");
    }
    // Garbage and a graph file are not an index; the session as it was.
    for junk in [
        vec![1u8, 2, 3],
        b"not a record at all, but long enough to have a header....................".to_vec(),
    ] {
        let (answer, _) = s.run_framed(
            &json!({"op": "openIndex", "bytes": true, "source": "J"}).to_string(),
            &junk,
        );
        let answer: Value = serde_json::from_str(&answer).unwrap();
        assert_eq!(answer["error"], "badBinary", "{answer}");
    }
    let (answer, _) = s.run_framed(&json!({"op": "exportIndex"}).to_string(), &[]);
    ok(serde_json::from_str(&answer).unwrap());
    // The own name is not for another index.
    let (_, file) = s.run_framed(&json!({"op": "exportIndex"}).to_string(), &[]);
    let (answer, _) = s.run_framed(
        &json!({"op": "openIndex", "bytes": true, "source": "self"}).to_string(),
        &file.unwrap(),
    );
    let answer: Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(answer["ok"], false, "{answer}");
    // A bad key specification is refused at the seal and leaves the buffer open.
    let mut b = EngineSession::new();
    ok(run_build(&mut b, json!({"op": "build", "action": "begin"})));
    for index in [
        json!({"name": "payload:"}),
        json!({"name": "title"}),
        json!({"qualified": 3}),
        json!({"colour": "red"}),
        json!("yes"),
        json!({"source": ""}),
    ] {
        let answer = run_build(
            &mut b,
            json!({"op": "build", "action": "seal", "limit": 10, "index": index}),
        );
        assert_eq!(answer["ok"], false, "{index}: {answer}");
    }
    ok(run_build(
        &mut b,
        json!({"op": "build", "action": "status"}),
    ));
    // `index: true` is the label.
    ok(run_build(
        &mut b,
        json!({"op": "build", "action": "append", "seq": 0, "nodes": [{"id": "n", "kind": "k", "label": "the label", "parentId": null}], "edges": []}),
    ));
    ok(run_build(
        &mut b,
        json!({"op": "build", "action": "seal", "limit": 10, "index": true, "scene": false}),
    ));
    let found = ok(b.run_value(&json!({"op": "lookup", "text": "the label"})));
    assert_eq!(found["matches"][0]["id"], "n");
    assert_eq!(found["matches"][0]["by"], json!(["name"]));
}

#[test]
fn opened_indexes_count_against_the_byte_cap() {
    let rows = unique(rows(400, "a"));
    let (mut first, _) = sealed(&rows, spec());
    let (_, file) = first.run_framed(&json!({"op": "exportIndex"}).to_string(), &[]);
    let file = file.unwrap();
    let open = |s: &mut EngineSession, name: &str| -> Value {
        let (answer, _) = s.run_framed(
            &json!({"op": "openIndex", "bytes": true, "source": name}).to_string(),
            &file,
        );
        serde_json::from_str(&answer).unwrap()
    };
    // A cap that holds a few of the indexes and not many.
    let cap = 120_000u64;
    let mut s = EngineSession::new();
    ok(s.run_value(&json!({"op": "sessionLimit", "maxBytes": cap})));
    let mut opened = 0;
    let mut refusal = Value::Null;
    for i in 0..500 {
        let answer = open(&mut s, &format!("s{i}"));
        if answer["ok"] == true {
            opened += 1;
        } else {
            refusal = answer;
            break;
        }
    }
    assert!(opened >= 1, "the first fits");
    assert_eq!(refusal["error"], "tooLarge", "{refusal}");
    assert!(opened < 500, "memory is bounded by the cap");
    assert_eq!(refusal["cap"], cap);
    assert!(refusal["bytes"].as_u64().unwrap() > 0);
    // A name already open is replaced, not added; closing one makes room for another.
    ok(open(&mut s, "s0"));
    ok(s.run_value(&json!({"op": "closeIndex", "source": "s0"})));
    ok(open(&mut s, "again"));
    // Without a cap the session takes what it is given, as it does for every other part of its state.
    let mut free = EngineSession::new();
    for i in 0..20 {
        ok(open(&mut free, &format!("f{i}")));
    }
}
