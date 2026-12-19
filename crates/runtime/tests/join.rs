//! #845, ADR 0058 (first slice, provisional): the keyed join of one session's references against the lookup indexes of other sources.
//! Through the engine's request interface: `join`, `openIndex`, `sessionLimit`, `payload`. The expected answers are made by a plain
//! nested scan over the rows the test generated (no use of the index type or of the join's order): which rows of the other sources
//! carry each reference as id, name or qualified name, sorted by source name and id; what resolves to nothing; what is over the bound.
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

/// One generated node: what the host knows of it.
#[derive(Clone)]
struct Row {
    id: String,
    kind: &'static str,
    label: String,
    name: Option<String>,
    qualified: Option<String>,
    /// The `uses` property: references as a text or a list.
    uses: Option<Value>,
}

/// A deterministic mix: `x` steps a small generator.
fn next(x: &mut u64) -> u64 {
    *x = x
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *x >> 33
}

/// The nodes of a target source: names repeat (`svc0` to `svc5`), `hub` is carried by 20 nodes, qualified names are unique.
fn targets(n: usize, tag: &str) -> Vec<Row> {
    (0..n)
        .map(|i| Row {
            id: format!("{tag}-{i:03}"),
            kind: ["table", "column"][i % 2],
            label: format!("label {tag} {i}"),
            name: Some(if i < 20 {
                "hub".to_string()
            } else {
                format!("svc{}", i % 6)
            }),
            qualified: Some(format!("pkg.{tag}.m{}", i)),
            uses: None,
        })
        .collect()
}

/// The referencing source: every kind of reference.
fn referrers(targets: &[Row], seed: u64) -> Vec<Row> {
    let mut x = seed;
    (0..80)
        .map(|i| {
            let pick = |x: &mut u64| &targets[(next(x) as usize) % targets.len()];
            let uses = match i % 8 {
                // A target's id, a name (ambiguous), a qualified name, one that is nowhere, the hub, and a repeat.
                0 => Some(json!([
                    pick(&mut x).id.clone(),
                    format!("svc{}", next(&mut x) % 6),
                    pick(&mut x).qualified.clone().unwrap(),
                    "nothing",
                    "hub",
                    "hub",
                ])),
                1 => Some(json!(pick(&mut x).id.clone())),
                2 => Some(json!(format!("svc{}", next(&mut x) % 6))),
                3 => Some(json!(["pkg.nobody.m1", 7, null, "", {"a": 1}])),
                4 => Some(json!(pick(&mut x).qualified.clone().unwrap())),
                // Case and spaces matter: no match.
                5 => Some(json!([" svc1", "SVC1", "Hub"])),
                6 => Some(json!(7)),
                _ => None,
            };
            Row {
                id: format!("r-{i:03}"),
                kind: if i % 3 == 0 { "doc" } else { "svc" },
                label: if i % 10 == 0 {
                    format!("svc{}", i % 6)
                } else {
                    format!("label r {i}")
                },
                name: None,
                qualified: None,
                uses,
            }
        })
        .collect()
}

/// A session with a sealed build of `rows`, with an own index (name `payload:nm`, qualified `payload:qn`).
fn sealed(rows: &[Row], source: &str) -> EngineSession {
    let mut s = EngineSession::new();
    ok(run_build(&mut s, json!({"op": "build", "action": "begin"})));
    let nodes: Vec<Value> = rows
        .iter()
        .map(|r| json!({"id": r.id, "kind": r.kind, "label": r.label, "parentId": null}))
        .collect();
    let mut payload = Map::new();
    for r in rows {
        let mut p = Map::new();
        if let Some(n) = &r.name {
            p.insert("nm".into(), json!(n));
        }
        if let Some(q) = &r.qualified {
            p.insert("qn".into(), json!(q));
        }
        if let Some(u) = &r.uses {
            p.insert("uses".into(), u.clone());
        }
        if !p.is_empty() {
            payload.insert(r.id.clone(), Value::Object(p));
        }
    }
    ok(run_build(
        &mut s,
        json!({"op": "build", "action": "append", "seq": 0, "nodes": nodes, "edges": [], "payload": {"nodes": payload}}),
    ));
    ok(run_build(
        &mut s,
        json!({"op": "build", "action": "seal", "limit": 1000, "scene": false, "layout": "defer",
            "index": {"source": source, "name": "payload:nm", "qualified": "payload:qn"}}),
    ));
    s
}

fn index_file(s: &mut EngineSession) -> Vec<u8> {
    let (answer, file) = s.run_framed(&json!({"op": "exportIndex"}).to_string(), &[]);
    ok(serde_json::from_str(&answer).unwrap());
    file.unwrap()
}

fn open(s: &mut EngineSession, name: &str, file: &[u8]) {
    let (answer, _) = s.run_framed(
        &json!({"op": "openIndex", "bytes": true, "source": name}).to_string(),
        file,
    );
    ok(serde_json::from_str(&answer).unwrap());
}

/// The referencing session with the indexes of `others` opened in the order given.
fn host(rows: &[Row], others: &[(&str, &[u8])]) -> EngineSession {
    let mut s = sealed(rows, "self");
    for (name, file) in others {
        open(&mut s, name, file);
    }
    s
}

/// The references of a value, as the join reads them: texts, each once, in order; nothing else.
fn refs_of(value: &Value) -> Vec<String> {
    let items: Vec<&Value> = match value {
        Value::Array(a) => a.iter().collect(),
        v => vec![v],
    };
    let mut out: Vec<String> = Vec::new();
    for item in items {
        if let Some(s) = item.as_str().filter(|s| !s.is_empty()) {
            if !out.iter().any(|o| o == s) {
                out.push(s.to_string());
            }
        }
    }
    out
}

struct Want {
    edges: Vec<Value>,
    unresolved: Vec<Value>,
    references: u64,
    ambiguous: u64,
    dropped_keys: u64,
    dropped_pairs: u64,
}

/// The oracle: a nested scan. `sources` are (name, rows) of what is asked; `by` the fields compared.
fn oracle(
    referrers: &[Row],
    kinds: Option<&[&str]>,
    reference: &str,
    sources: &[(&str, &[Row])],
    by: &[&str],
    bound: usize,
) -> Want {
    let mut order: Vec<&Row> = referrers
        .iter()
        .filter(|r| kinds.map_or(true, |k| k.contains(&r.kind)))
        .collect();
    order.sort_by(|a, b| a.id.as_bytes().cmp(b.id.as_bytes()));
    let mut want = Want {
        edges: vec![],
        unresolved: vec![],
        references: 0,
        ambiguous: 0,
        dropped_keys: 0,
        dropped_pairs: 0,
    };
    let mut dropped: Vec<String> = vec![];
    for r in order {
        let refs: Vec<String> = if reference == "label" {
            if r.label.is_empty() {
                vec![]
            } else {
                vec![r.label.clone()]
            }
        } else {
            r.uses.as_ref().map(refs_of).unwrap_or_default()
        };
        for text in refs {
            want.references += 1;
            let mut found: Vec<(&str, &Row, Vec<&str>)> = vec![];
            for (source, rows) in sources {
                for t in rows.iter() {
                    let mut fields = vec![];
                    if by.contains(&"id") && t.id == text {
                        fields.push("id");
                    }
                    if by.contains(&"name") && t.name.as_deref() == Some(text.as_str()) {
                        fields.push("name");
                    }
                    if by.contains(&"qualifiedName")
                        && t.qualified.as_deref() == Some(text.as_str())
                    {
                        fields.push("qualifiedName");
                    }
                    if !fields.is_empty() {
                        found.push((source, t, fields));
                    }
                }
            }
            found.sort_by(|a, b| {
                a.0.as_bytes()
                    .cmp(b.0.as_bytes())
                    .then(a.1.id.as_bytes().cmp(b.1.id.as_bytes()))
            });
            if found.len() > bound {
                want.dropped_pairs += found.len() as u64;
                if !dropped.contains(&text) {
                    dropped.push(text.clone());
                }
                continue;
            }
            if found.is_empty() {
                want.unresolved.push(json!({"from": r.id, "ref": text}));
                continue;
            }
            if found.len() > 1 {
                want.ambiguous += 1;
            }
            let n = found.len();
            for (source, t, fields) in found {
                want.edges.push(json!({"from": r.id, "ref": text,
                    "to": {"source": source, "id": t.id, "kind": t.kind}, "by": fields, "ambiguity": n}));
            }
        }
    }
    want.dropped_keys = dropped.len() as u64;
    want
}

fn same(answer: &Value, want: &Want) {
    ok(answer.clone());
    assert_eq!(answer["edges"], Value::Array(want.edges.clone()));
    assert_eq!(answer["unresolved"], Value::Array(want.unresolved.clone()));
    assert_eq!(answer["references"], want.references);
    assert_eq!(answer["ambiguousReferences"], want.ambiguous);
    assert_eq!(answer["droppedKeys"], want.dropped_keys);
    assert_eq!(answer["droppedPairs"], want.dropped_pairs);
}

struct World {
    a: Vec<Row>,
    b: Vec<Row>,
    c: Vec<Row>,
    refs: Vec<Row>,
    file_b: Vec<u8>,
    file_c: Vec<u8>,
}

fn world() -> World {
    let a = targets(70, "a");
    let b = targets(50, "b");
    // `c` shares names with `b` and ids of its own.
    let c = targets(40, "c");
    let all: Vec<Row> = a.iter().chain(&b).chain(&c).cloned().collect();
    let refs = referrers(&all, 7);
    let file_b = index_file(&mut sealed(&b, "b"));
    let file_c = index_file(&mut sealed(&c, "c"));
    World {
        a,
        b,
        c,
        refs,
        file_b,
        file_c,
    }
}

#[test]
fn the_join_gives_the_edges_ambiguities_and_unresolved_references_of_a_scan() {
    let w = world();
    let mut s = host(&w.refs, &[("b", &w.file_b), ("c", &w.file_c)]);
    let both: [(&str, &[Row]); 2] = [("b", &w.b), ("c", &w.c)];
    for (bound, by) in [
        (16usize, vec!["id", "name", "qualifiedName"]),
        (3, vec!["id", "name", "qualifiedName"]),
        (100, vec!["name"]),
        (16, vec!["id"]),
        (1, vec!["qualifiedName", "id"]),
    ] {
        let answer = s.run_value(&json!({"op": "join", "reference": "payload:uses", "by": by,
            "maxCandidatesPerKey": bound}));
        let want = oracle(&w.refs, None, "payload:uses", &both, &by, bound);
        same(&answer, &want);
        assert_eq!(answer["sources"], json!(["b", "c"]));
    }
    // The defaults: the answer has every kind of row (an ambiguous name, the hub over the bound, a reference to nothing).
    let answer = ok(s.run_value(&json!({"op": "join", "reference": "payload:uses"})));
    assert!(answer["ambiguousReferences"].as_u64().unwrap() > 0);
    assert!(answer["droppedKeys"].as_u64().unwrap() >= 1);
    assert!(!answer["unresolved"].as_array().unwrap().is_empty());
    // Kinds restrict the referencing nodes.
    let answer = s.run_value(&json!({"op": "join", "reference": "payload:uses", "kinds": ["doc"]}));
    same(
        &answer,
        &oracle(
            &w.refs,
            Some(&["doc"]),
            "payload:uses",
            &both,
            &["id", "name", "qualifiedName"],
            16,
        ),
    );
    // The label is a reference too.
    let answer = s.run_value(&json!({"op": "join", "reference": "label", "by": ["name"]}));
    same(
        &answer,
        &oracle(&w.refs, None, "label", &both, &["name"], 16),
    );
    assert!(!answer["edges"].as_array().unwrap().is_empty());
}

#[test]
fn the_order_of_the_answer_does_not_depend_on_the_order_the_sources_were_opened_in() {
    let w = world();
    let mut first = host(&w.refs, &[("b", &w.file_b), ("c", &w.file_c)]);
    let mut second = host(&w.refs, &[("c", &w.file_c), ("b", &w.file_b)]);
    for request in [
        json!({"op": "join", "reference": "payload:uses"}),
        json!({"op": "join", "reference": "payload:uses", "by": ["name"], "maxCandidatesPerKey": 200}),
        json!({"op": "join", "reference": "label"}),
    ] {
        assert_eq!(
            first.run_value(&request).to_string(),
            second.run_value(&request).to_string(),
            "{request}"
        );
    }
    // The same rows in another order are the same session for the join.
    let mut shuffled = w.refs.clone();
    shuffled.reverse();
    let mut third = host(&shuffled, &[("c", &w.file_c), ("b", &w.file_b)]);
    let request = json!({"op": "join", "reference": "payload:uses"});
    assert_eq!(
        first.run_value(&request).to_string(),
        third.run_value(&request).to_string()
    );
}

#[test]
fn the_own_index_is_left_out_unless_asked_and_a_stale_one_is_named() {
    let w = world();
    let mut s = host(&w.refs, &[("b", &w.file_b)]);
    // Make the host's own index answer names too: its nodes carry no names, so give the referencing rows some.
    let own: Vec<Row> = w
        .refs
        .iter()
        .enumerate()
        .map(|(i, r)| Row {
            name: Some(format!("svc{}", i % 3)),
            ..r.clone()
        })
        .collect();
    let mut s2 = host(&own, &[("b", &w.file_b)]);
    let only = s2.run_value(&json!({"op": "join", "reference": "payload:uses"}));
    assert!(only["edges"]
        .as_array()
        .unwrap()
        .iter()
        .all(|e| e["to"]["source"] == "b"));
    let with = s2.run_value(
        &json!({"op": "join", "reference": "payload:uses", "crossSessionOnly": false, "by": ["id", "name"], "maxCandidatesPerKey": 200}),
    );
    ok(with.clone());
    assert_eq!(with["sources"], json!(["b", "self"]));
    let want = oracle(
        &own,
        None,
        "payload:uses",
        &[("b", &w.b), ("self", &own)],
        &["id", "name"],
        200,
    );
    same(&with, &want);
    assert!(with["edges"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["to"]["source"] == "self"));
    // A write moves the session on: its own index is not asked, and says so.
    ok(s2.run_value(&json!({"op": "payload", "set": {"nodes": {"r-001": {"nm": "changed"}}}})));
    let stale = ok(s2
        .run_value(&json!({"op": "join", "reference": "payload:uses", "crossSessionOnly": false})));
    assert_eq!(stale["stale"], json!(["self"]));
    assert_eq!(stale["sources"], json!(["b"]));
    // Read only: the session is as it was after the join.
    let before = s.run_value(&json!({"op": "exportRows"})).to_string();
    ok(s.run_value(&json!({"op": "join", "reference": "payload:uses"})));
    assert_eq!(
        before,
        s.run_value(&json!({"op": "exportRows"})).to_string()
    );
}

#[test]
fn a_join_over_the_limits_is_refused_with_the_limit_and_nothing_partial() {
    let w = world();
    let mut s = host(&w.refs, &[("b", &w.file_b), ("c", &w.file_c)]);
    let full = ok(s.run_value(&json!({"op": "join", "reference": "payload:uses"})));
    let rows =
        full["edges"].as_array().unwrap().len() + full["unresolved"].as_array().unwrap().len();
    assert!(rows > 10);
    // One row under the answer: refused, naming the limit; at the answer, answered.
    let refused =
        s.run_value(&json!({"op": "join", "reference": "payload:uses", "maxRows": rows - 1}));
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(refused["error"], "overBudget");
    assert_eq!(refused["limit"], "maxRows");
    assert_eq!(refused["maxRows"], rows - 1);
    assert!(refused.get("edges").is_none());
    ok(s.run_value(&json!({"op": "join", "reference": "payload:uses", "maxRows": rows})));
    // Bad requests are refused by name.
    let mut bare = host(&w.refs, &[]);
    for bad in [
        json!({"op": "join"}),
        json!({"op": "join", "reference": "title"}),
        json!({"op": "join", "reference": "payload:"}),
        json!({"op": "join", "reference": "label", "by": ["label"]}),
        json!({"op": "join", "reference": "label", "maxRows": 0}),
        json!({"op": "join", "reference": "label", "maxCandidatesPerKey": 1001}),
        json!({"op": "join", "reference": "label", "kinds": "doc"}),
        json!({"op": "join", "reference": "label", "colour": "red"}),
        // No index is open: nothing to resolve against.
        json!({"op": "join", "reference": "label"}),
    ] {
        let answer = bare.run_value(&bad);
        assert_eq!(answer["ok"], false, "{bad}: {answer}");
    }
}

#[test]
fn a_session_with_a_cap_refuses_an_answer_that_would_pass_it() {
    let w = world();
    let mut s = host(&w.refs, &[("b", &w.file_b), ("c", &w.file_c)]);
    let held = ok(s.run_value(&json!({"op": "sessionLimit"})))["bytes"]
        .as_u64()
        .unwrap();
    // Room for a few rows and not for the answer (the model counts 96 bytes and the texts of a row): refused, session unchanged.
    let cap = held + 1_000;
    ok(s.run_value(&json!({"op": "sessionLimit", "maxBytes": cap})));
    let refused = s.run_value(&json!({"op": "join", "reference": "payload:uses"}));
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(refused["error"], "tooLarge");
    assert_eq!(refused["cap"], cap);
    assert_eq!(refused["held"], held);
    assert!(refused["bytes"].as_u64().unwrap() > 1_000);
    assert!(refused.get("edges").is_none());
    // A smaller answer fits the same cap, and a cap with room answers in full.
    ok(s.run_value(&json!({"op": "join", "reference": "payload:uses", "kinds": ["nothing"]})));
    ok(s.run_value(&json!({"op": "sessionLimit", "maxBytes": held + 10_000_000})));
    let answer = ok(s.run_value(&json!({"op": "join", "reference": "payload:uses"})));
    assert!(!answer["edges"].as_array().unwrap().is_empty());
}

/// The standard base64 of bytes (the test's own encoder, independent of the engine's decoder).
fn base64(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for k in 0..4 {
            if k <= chunk.len() {
                out.push(A[(n >> (18 - 6 * k) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[test]
fn an_answer_names_the_indexes_it_read_and_a_changed_one_is_refused_stale() {
    let w = world();
    let mut s = host(&w.refs, &[("b", &w.file_b), ("c", &w.file_c)]);
    let first = ok(s.run_value(&json!({"op": "join", "reference": "payload:uses"})));
    let indexes = first["indexes"].as_object().unwrap().clone();
    assert_eq!(indexes.len(), 2);
    assert_eq!(indexes["b"]["entries"], 50);
    assert_eq!(indexes["c"]["entries"], 40);
    assert_ne!(indexes["b"]["key"], indexes["c"]["key"]);
    assert!(first["asOf"]["sequence"].is_u64() && first["asOf"]["contentRevision"].is_u64());
    let expected: Value = json!({"b": indexes["b"]["key"], "c": indexes["c"]["key"]});
    // The keys of an answer, handed back: answered, with the same bytes as without.
    let again = ok(s.run_value(
        &json!({"op": "join", "reference": "payload:uses", "expectedIndexes": expected}),
    ));
    assert_eq!(again, first);
    // The same content under the same name is the same key (a fresh session, another open order).
    let mut other = host(&w.refs, &[("c", &w.file_c), ("b", &w.file_b)]);
    let same_keys = ok(other.run_value(&json!({"op": "join", "reference": "payload:uses"})));
    assert_eq!(same_keys["indexes"], first["indexes"]);
    // `b` replaced by another index: refused, naming the source, the key expected and the key now held.
    let changed = index_file(&mut sealed(&targets(30, "b"), "b"));
    open(&mut s, "b", &changed);
    let stale = s.run_value(
        &json!({"op": "join", "reference": "payload:uses", "expectedIndexes": expected}),
    );
    assert_eq!(stale["ok"], false, "{stale}");
    assert_eq!(stale["error"], "stale");
    assert_eq!(stale["sources"].as_array().unwrap().len(), 1);
    assert_eq!(stale["sources"][0]["source"], "b");
    assert_eq!(stale["sources"][0]["expected"], expected["b"]);
    assert_ne!(stale["sources"][0]["current"], expected["b"]);
    assert!(stale.get("edges").is_none());
    // A source that is gone, and a new one the earlier answer did not know, are stale too.
    let now = stale["sources"][0]["current"].clone();
    ok(s.run_value(&json!({"op": "closeIndex", "source": "c"})));
    let gone = s.run_value(
        &json!({"op": "join", "reference": "payload:uses", "expectedIndexes": {"b": now, "c": expected["c"]}}),
    );
    assert_eq!(gone["sources"][0]["source"], "c");
    assert_eq!(gone["sources"][0]["current"], Value::Null);
    ok(s.run_value(
        &json!({"op": "join", "reference": "payload:uses", "expectedIndexes": {"b": now}}),
    ));
    open(&mut s, "d", &w.file_c);
    let new = s.run_value(
        &json!({"op": "join", "reference": "payload:uses", "expectedIndexes": {"b": now}}),
    );
    assert_eq!(new["error"], "stale");
    assert_eq!(new["sources"][0]["source"], "d");
    assert_eq!(new["sources"][0]["expected"], Value::Null);
    assert_eq!(
        s.run_value(&json!({"op": "join", "reference": "label", "expectedIndexes": 3}))["ok"],
        false
    );
}

#[test]
fn an_index_opens_from_base64_json_with_the_same_limits_as_the_bytes() {
    let w = world();
    let mut by_bytes = host(&w.refs, &[("b", &w.file_b)]);
    let mut by_data = host(&w.refs, &[]);
    let opened =
        by_data.run_value(&json!({"op": "openIndex", "source": "b", "data": base64(&w.file_b)}));
    ok(opened.clone());
    assert_eq!(opened["entries"], 50);
    let request = json!({"op": "join", "reference": "payload:uses"});
    assert_eq!(
        by_bytes.run_value(&request).to_string(),
        by_data.run_value(&request).to_string()
    );
    // Refused by name: not base64, a file over `maxFileBytes`, junk, nothing at all; the session as it was.
    for (bad, why) in [
        (
            json!({"op": "openIndex", "source": "x", "data": "abc"}),
            "length",
        ),
        (
            json!({"op": "openIndex", "source": "x", "data": "ab!d"}),
            "alphabet",
        ),
        (
            json!({"op": "openIndex", "source": "x", "data": base64(&w.file_b), "maxFileBytes": 100}),
            "bytes",
        ),
        (
            json!({"op": "openIndex", "source": "x", "data": base64(&[1, 2, 3, 4, 5, 6])}),
            "junk",
        ),
        (json!({"op": "openIndex", "source": "x"}), "none"),
        (json!({"op": "openIndex", "source": "x", "data": 7}), "type"),
    ] {
        let answer = by_data.run_value(&bad);
        assert_eq!(answer["ok"], false, "{why}: {answer}");
    }
    assert_eq!(
        by_data.run_value(&json!({"op": "lookup", "text": "b-001"}))["perSource"]["b"],
        1
    );
    // The byte cap counts it as it counts the framed one.
    let mut capped = EngineSession::new();
    ok(capped.run_value(&json!({"op": "sessionLimit", "maxBytes": 1_000u64})));
    let refused =
        capped.run_value(&json!({"op": "openIndex", "source": "b", "data": base64(&w.file_b)}));
    assert_eq!(refused["error"], "tooLarge", "{refused}");
}

/// The hub key: as many nodes labelled `x` as entries named `x`. Collecting, sorting and counting the postings once per reference
/// is n squared work (about 2.5e9 sorted entries here); the join must answer from the bound of the posting range, once per text.
#[test]
fn a_hub_key_is_dropped_from_the_bound_and_each_distinct_text_is_resolved_once() {
    let n = 50_000;
    let row = |i: usize, tag: &str, x: bool| Row {
        id: format!("{tag}-{i:06}"),
        kind: "svc",
        label: if x { "x".into() } else { format!("l{i}") },
        name: (!x).then(|| "x".to_string()),
        qualified: None,
        uses: None,
    };
    let refs: Vec<Row> = (0..n).map(|i| row(i, "r", true)).collect();
    let hub: Vec<Row> = (0..n).map(|i| row(i, "t", false)).collect();
    let file = index_file(&mut sealed(&hub, "t"));
    let mut s = host(&refs, &[("t", &file)]);
    let started = std::time::Instant::now();
    let answer = ok(s.run_value(&json!({"op": "join", "reference": "label", "by": ["name"]})));
    assert!(started.elapsed().as_secs() < 30, "{:?}", started.elapsed());
    assert_eq!(answer["references"], n);
    assert_eq!(answer["droppedKeys"], 1);
    assert_eq!(answer["droppedPairs"], n as u64 * n as u64);
    assert!(answer["edges"].as_array().unwrap().is_empty());
    // The work budget refuses a join that would read more references than it allows, naming the limit.
    let refused =
        s.run_value(&json!({"op": "join", "reference": "label", "by": ["name"], "maxWork": 1000}));
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(
        (&refused["error"], &refused["limit"], &refused["maxWork"]),
        (&json!("overBudget"), &json!("maxWork"), &json!(1000))
    );
}

// ---- D2 (ADR 0058): payload columns per kind in a session that holds structure only ----

/// A session with the structure of `rows` and no payload at all, and no index of its own.
fn plain(rows: &[Row]) -> EngineSession {
    let mut s = EngineSession::new();
    ok(run_build(&mut s, json!({"op": "build", "action": "begin"})));
    let nodes: Vec<Value> = rows
        .iter()
        .map(|r| json!({"id": r.id, "kind": r.kind, "label": r.label, "parentId": null}))
        .collect();
    ok(run_build(
        &mut s,
        json!({"op": "build", "action": "append", "seq": 0, "nodes": nodes, "edges": [], "payload": {"nodes": {}}}),
    ));
    ok(run_build(
        &mut s,
        json!({"op": "build", "action": "seal", "limit": 1000, "scene": false, "layout": "defer"}),
    ));
    s
}

/// The `columns` request that loads `uses` for the rows of `kinds` that have it (a row without it is loaded as absent).
fn load_uses(rows: &[Row], kinds: &[&str]) -> Value {
    let of_kind: Vec<&Row> = rows
        .iter()
        .filter(|r| kinds.contains(&r.kind) && r.uses.is_some())
        .collect();
    json!({"op": "payloadColumns", "load": [{"kinds": kinds,
        "ids": of_kind.iter().map(|r| r.id.clone()).collect::<Vec<_>>(),
        "columns": {"uses": of_kind.iter().map(|r| r.uses.clone().unwrap()).collect::<Vec<_>>()}}]})
}

fn content_bytes(s: &mut EngineSession) -> u64 {
    s.run_value(&json!({"op": "memory"}))["parts"]["content"]
        .as_u64()
        .unwrap()
}

#[test]
fn columns_per_kind_make_a_structure_only_session_joinable_and_a_missing_one_is_named() {
    let w = world();
    let both: [(&str, &[Row]); 2] = [("b", &w.b), ("c", &w.c)];
    let by = ["id", "name", "qualifiedName"];
    let mut s = plain(&w.refs);
    open(&mut s, "b", &w.file_b);
    open(&mut s, "c", &w.file_c);
    let empty = content_bytes(&mut s);

    // One kind loaded: a join over it is the scan's; a join that reaches the other kind says which column of which kinds is missing.
    let loaded = ok(s.run_value(&load_uses(&w.refs, &["svc"])));
    let svc = loaded["columns"].as_array().unwrap();
    assert_eq!(svc.len(), 1, "{loaded}");
    assert_eq!(
        (&svc[0]["key"], &svc[0]["kinds"]),
        (&json!("uses"), &json!(["svc"]))
    );
    let svc_with_uses = w
        .refs
        .iter()
        .filter(|r| r.kind == "svc" && r.uses.is_some())
        .count();
    assert_eq!(svc[0]["rows"], svc_with_uses);
    let svc_bytes = svc[0]["bytes"].as_u64().unwrap();
    assert!(svc_bytes > 0);
    same(
        &s.run_value(&json!({"op": "join", "reference": "payload:uses", "kinds": ["svc"]})),
        &oracle(&w.refs, Some(&["svc"]), "payload:uses", &both, &by, 16),
    );
    let doc_nodes = w.refs.iter().filter(|r| r.kind == "doc").count();
    for request in [
        json!({"op": "join", "reference": "payload:uses", "kinds": ["doc"]}),
        json!({"op": "join", "reference": "payload:uses"}),
    ] {
        let refused = s.run_value(&request);
        assert_eq!(refused["ok"], false, "{refused}");
        assert_eq!(refused["error"], "missingColumn", "{refused}");
        assert_eq!(
            (&refused["key"], &refused["kinds"], &refused["nodes"]),
            (&json!("uses"), &json!(["doc"]), &json!(doc_nodes))
        );
    }

    // The second kind: the whole join is the scan's, and the memory of a column grows with the rows of its kinds only.
    let loaded = ok(s.run_value(&load_uses(&w.refs, &["doc"])));
    let uses = &loaded["columns"].as_array().unwrap()[0];
    assert_eq!(uses["kinds"], json!(["doc", "svc"]));
    assert!(uses["bytes"].as_u64().unwrap() > svc_bytes);
    assert_eq!(loaded["memoryBytes"], content_bytes(&mut s));
    same(
        &s.run_value(&json!({"op": "join", "reference": "payload:uses"})),
        &oracle(&w.refs, None, "payload:uses", &both, &by, 16),
    );

    // Dropped: the column is gone, the join says so again, and the memory it held is given back.
    let full = content_bytes(&mut s);
    assert!(full > empty);
    let dropped = ok(s.run_value(&json!({"op": "payloadColumns", "drop": ["uses"]})));
    assert_eq!(dropped["columns"], json!([]));
    assert!(content_bytes(&mut s) < full);
    let refused = s.run_value(&json!({"op": "join", "reference": "payload:uses"}));
    assert_eq!(refused["error"], "missingColumn", "{refused}");
    // The report alone changes nothing.
    assert_eq!(
        ok(s.run_value(&json!({"op": "payloadColumns"})))["columns"],
        json!([])
    );
}

#[test]
fn a_column_load_is_a_write_and_is_refused_whole_where_it_names_what_the_session_lacks() {
    let w = world();
    let mut s = plain(&w.refs);
    let before = s.run_value(&json!({"op": "content"}));
    let load = |kinds: Value, ids: Value, values: Value| json!({"op": "payloadColumns", "load": [{"kinds": kinds, "ids": ids, "columns": {"uses": values}}]});
    let refused = s.run_value(&load(json!(["nope"]), json!([]), json!([])));
    assert_eq!(
        (&refused["ok"], &refused["error"], &refused["kind"]),
        (&json!(false), &json!("unknownKind"), &json!("nope"))
    );
    let refused = s.run_value(&load(
        json!(["svc"]),
        json!(["r-001", "ghost"]),
        json!(["a", "b"]),
    ));
    assert_eq!(
        (&refused["error"], &refused["id"]),
        (&json!("unknownId"), &json!("ghost"))
    );
    // `r-000` is a `doc`.
    let refused = s.run_value(&load(
        json!(["svc"]),
        json!(["r-001", "r-000"]),
        json!(["a", "b"]),
    ));
    assert_eq!(
        (&refused["error"], &refused["id"], &refused["kinds"]),
        (&json!("kindMismatch"), &json!("r-000"), &json!(["svc"]))
    );
    // Shapes: a list of values as long as the ids, a list of entries, no field the request does not know.
    for request in [
        load(json!(["svc"]), json!(["r-001"]), json!(["a", "b"])),
        load(json!([]), json!(["r-001"]), json!(["a"])),
        json!({"op": "payloadColumns", "load": {"kinds": ["svc"]}}),
        json!({"op": "payloadColumns", "load": [{"kinds": ["svc"], "ids": ["r-001"], "columns": {"id": ["x"]}}]}),
        json!({"op": "payloadColumns", "drop": "uses"}),
        json!({"op": "payloadColumns", "keys": ["uses"]}),
    ] {
        let refused = s.run_value(&request);
        assert_eq!(refused["ok"], false, "{request}: {refused}");
    }
    // Nothing of the refused requests is applied.
    assert_eq!(s.run_value(&json!({"op": "content"})), before);
    // A load is a write: it moves the content revision.
    let loaded = ok(s.run_value(&load(json!(["svc"]), json!(["r-001"]), json!(["a"]))));
    assert_ne!(
        loaded["contentRevision"], before["contentRevision"],
        "{loaded}"
    );
    assert_eq!(
        s.run_value(&json!({"op": "content"}))["nodes"]["r-001"]["uses"],
        "a"
    );
}

#[test]
fn several_entries_are_one_write_and_a_reload_clears_the_nodes_it_does_not_list() {
    let w = world();
    let mut s = plain(&w.refs);
    let entry = |kinds: Value, ids: Value, values: Value| json!({"kinds": kinds, "ids": ids, "columns": {"uses": values}});
    // Two entries are one write: one change-log group, one content revision.
    let before = ok(s.run_value(&json!({"op": "payloadColumns"})));
    let loaded = ok(s.run_value(&json!({"op": "payloadColumns", "load": [
        entry(json!(["svc"]), json!(["r-001", "r-002"]), json!(["a", "b"])),
        entry(json!(["doc"]), json!(["r-000"]), json!(["c"]))]})));
    assert_eq!(
        loaded["contentRevision"].as_u64().unwrap(),
        before["contentRevision"].as_u64().unwrap() + 1,
        "{loaded}"
    );
    let log = ok(s.run_value(&json!({"op": "changesSince", "sequence": 0})));
    assert_eq!(log["changes"].as_array().unwrap().len(), 1, "{log}");
    // A reload that lists one node of the kind leaves the others absent, as the load says.
    ok(s.run_value(&json!({"op": "payloadColumns", "load": [entry(json!(["svc"]), json!(["r-001"]), json!(["a2"]))]})));
    let content = s.run_value(&json!({"op": "content"}));
    assert_eq!(content["nodes"]["r-001"]["uses"], "a2");
    assert!(content["nodes"]["r-002"].get("uses").is_none(), "{content}");
    assert_eq!(content["nodes"]["r-000"]["uses"], "c");
}

#[test]
fn a_drop_on_a_complete_session_leaves_other_columns_known() {
    let w = world();
    let mut s = host(&w.refs, &[("b", &w.file_b), ("c", &w.file_c)]);
    let want = oracle(
        &w.refs,
        None,
        "payload:uses",
        &[("b", &w.b), ("c", &w.c)],
        &["id", "name", "qualifiedName"],
        16,
    );
    ok(s.run_value(&json!({"op": "payloadColumns", "drop": ["never"]})));
    same(
        &s.run_value(&json!({"op": "join", "reference": "payload:uses"})),
        &want,
    );
}
