//! #886: `changesSince` with `marks: true` answers what was added, changed and removed since a revision, by id. The expected
//! answer is an independent diff of the rows (`exportRows`, with content hashes) of the two revisions; the log is not read for it.
use arqlet_runtime::engine_session::EngineSession;
use arqlet_runtime::shared_views::SharedViewStore;
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], true, "{answer}");
    answer
}

fn graph() -> Value {
    let mut nodes = vec![
        json!({"id": "pkg", "kind": "package", "label": "pkg"}),
        json!({"id": "sub", "kind": "package", "label": "sub", "parentId": "pkg"}),
    ];
    let mut edges = Vec::new();
    for i in 0..8 {
        let parent = if i % 2 == 0 { "pkg" } else { "sub" };
        nodes.push(json!({"id": format!("n{i}"), "kind": "fn", "label": format!("n{i}"), "parentId": parent}));
        if i > 0 {
            edges.push(json!({"id": format!("e{i}"), "kind": "calls", "source": format!("n{}", i - 1), "target": format!("n{i}")}));
        }
    }
    json!({"nodes": nodes, "edges": edges})
}

fn unarmed_session() -> EngineSession {
    let mut s = EngineSession::new();
    ok(s.run_value(&json!({"op": "import", "graph": graph(), "limit": 1000, "scene": false})));
    s
}

/// A session whose host has asked for marks once (the baseline): removals record what they take along from here on.
fn session() -> EngineSession {
    let mut s = unarmed_session();
    marks(&mut s, 0);
    s
}

type Rows = BTreeMap<(String, String), String>;

/// The rows of a session by (kind, id) with their hashes.
fn rows(s: &mut EngineSession) -> Rows {
    let a = ok(s.run_value(&json!({"op": "exportRows", "limit": 10000})));
    a["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                (
                    r["kind"].as_str().unwrap().into(),
                    r["id"].as_str().unwrap().into(),
                ),
                r["hash"].as_str().unwrap().into(),
            )
        })
        .collect()
}

/// The marks an independent diff of two row sets gives, in the shape of the answer.
fn oracle(before: &Rows, after: &Rows) -> Value {
    let mut out = json!({"nodes": {"added": [], "changed": [], "removed": []},
        "edges": {"added": [], "changed": [], "removed": []}});
    for ((kind, id), hash) in after {
        let how = match before.get(&(kind.clone(), id.clone())) {
            None => "added",
            Some(h) if h != hash => "changed",
            _ => continue,
        };
        out[format!("{kind}s")][how]
            .as_array_mut()
            .unwrap()
            .push(json!(id));
    }
    for (kind, id) in before.keys() {
        if !after.contains_key(&(kind.clone(), id.clone())) {
            out[format!("{kind}s")]["removed"]
                .as_array_mut()
                .unwrap()
                .push(json!(id));
        }
    }
    out
}

fn marks(s: &mut EngineSession, since: u64) -> Value {
    ok(s.run_value(&json!({"op": "changesSince", "sequence": since, "marks": true})))["marks"]
        .clone()
}

fn head(s: &mut EngineSession) -> u64 {
    ok(s.run_value(&json!({"op": "changesSince", "sequence": 0})))["sequence"]
        .as_u64()
        .unwrap()
}

/// A stream of writes with every kind of effect: add (with an edge), change a node, an edge and a property, remove a leaf, remove a
/// container (its subtree and the edges at it go along), add and remove again, remove and add again with another label.
fn writes() -> Vec<Value> {
    vec![
        json!({"op": "patch", "scene": false, "patch": {"nodes": [{"id": "x1", "kind": "fn", "label": "x1", "parentId": "pkg"}],
            "edges": [{"id": "ex1", "kind": "calls", "source": "x1", "target": "n0"}]}}),
        json!({"op": "patch", "scene": false, "patch": {"changeNodes": [{"id": "n2", "label": "renamed"}], "changeEdges": [{"id": "e3", "kind": "uses"}]}}),
        json!({"op": "payload", "set": {"nodes": {"n4": {"owner": "a"}}}}),
        json!({"op": "patch", "scene": false, "patch": {"removeNodes": ["n7"]}}),
        json!({"op": "patch", "scene": false, "patch": {"nodes": [{"id": "tmp", "kind": "fn", "label": "tmp"}]}}),
        json!({"op": "patch", "scene": false, "patch": {"removeNodes": ["tmp"]}}),
        json!({"op": "change", "scene": false, "patch": {"removeNodes": ["n6"]}}),
        json!({"op": "change", "scene": false, "patch": {"nodes": [{"id": "n6", "kind": "fn", "label": "back", "parentId": "pkg"}]}}),
        json!({"op": "patch", "scene": false, "patch": {"removeNodes": ["sub"]}}),
    ]
}

#[test]
fn marks_equal_the_diff_of_the_rows_of_the_two_revisions() {
    let mut s = session();
    let at = head(&mut s);
    let before = rows(&mut s);
    for (i, w) in writes().iter().enumerate() {
        ok(s.run_value(w));
        // After every write the marks since the start are what the diff of the rows says.
        let want = oracle(&before, &rows(&mut s));
        assert_eq!(marks(&mut s, at), want, "after write {i}: {w}");
    }
    let m = marks(&mut s, at);
    // Sanity: the stream did all three kinds.
    assert_eq!(m["nodes"]["added"], json!(["x1"]));
    assert!(m["nodes"]["removed"].as_array().unwrap().len() >= 4, "{m}");
    assert!(
        m["edges"]["removed"]
            .as_array()
            .unwrap()
            .contains(&json!("e3")),
        "{m}"
    );
    assert!(
        m["edges"]["removed"]
            .as_array()
            .unwrap()
            .contains(&json!("e1")),
        "edges at removed nodes are marked: {m}"
    );
}

#[test]
fn marks_since_a_middle_revision_cover_only_what_came_after() {
    let mut s = session();
    let w = writes();
    for x in &w[..4] {
        ok(s.run_value(x));
    }
    let mid = head(&mut s);
    let before = rows(&mut s);
    for x in &w[4..] {
        ok(s.run_value(x));
    }
    assert_eq!(marks(&mut s, mid), oracle(&before, &rows(&mut s)));
    // At the head: nothing.
    let now = head(&mut s);
    let r = rows(&mut s);
    assert_eq!(marks(&mut s, now), oracle(&r, &r));
}

#[test]
fn a_revision_no_longer_held_is_refused_with_its_number() {
    let mut s = session();
    let at = head(&mut s);
    ok(s.run_value(&json!({"op": "patch", "scene": false, "patch": {"removeNodes": ["n1"]}})));
    // A new graph forgets the log: the revision is gone.
    ok(s.run_value(&json!({"op": "import", "graph": graph(), "limit": 1000, "scene": false})));
    let a = s.run_value(&json!({"op": "changesSince", "sequence": at, "marks": true}));
    assert_eq!(a["ok"], false, "{a}");
    assert_eq!(a["revision"], json!(at));
    assert!(
        a["error"]
            .as_str()
            .unwrap()
            .contains(&format!("Revision {at} is no longer held")),
        "{a}"
    );
    // One that never was.
    let a = s.run_value(&json!({"op": "changesSince", "sequence": 9_999_999u64, "marks": true}));
    assert_eq!(a["ok"], false);
    assert_eq!(a["revision"], json!(9_999_999u64));
}

#[test]
fn without_the_option_the_answer_is_the_groups_as_before() {
    let mut s = session();
    let at = head(&mut s);
    ok(s.run_value(&json!({"op": "patch", "scene": false, "patch": {"removeNodes": ["n1"]}})));
    let a = ok(s.run_value(&json!({"op": "changesSince", "sequence": at})));
    assert!(a.get("marks").is_none());
    assert_eq!(a["changes"].as_array().unwrap().len(), 1);
    assert_eq!(a["changes"][0]["patch"], json!({"removeNodes": ["n1"]}));
    assert!(a["changes"][0].get("cascade").is_none());
    let b = ok(s.run_value(&json!({"op": "changesSince", "sequence": at, "marks": false})));
    assert_eq!(a, b);
}

#[test]
fn a_view_over_a_shared_source_answers_the_marks_of_its_source() {
    let parse = |text: String| -> Value { serde_json::from_str(&text).unwrap() };
    let store = SharedViewStore::default();
    let opened = parse(store.open_source(&json!({"graph": graph()}).to_string()));
    let source = opened["source"].as_u64().unwrap();
    let view = parse(store.open_view(source, &json!({"limit": 1000}).to_string()));
    let view = view["view"].as_u64().unwrap();
    let ask = |sequence: u64| -> Value {
        parse(store.view_run(
            view,
            &json!({"op": "changesSince", "sequence": sequence, "marks": true}).to_string(),
        ))
    };
    let at = parse(store.source_run(
        source,
        &json!({"op": "changesSince", "sequence": 0, "marks": true}).to_string(),
    ))["sequence"]
        .as_u64()
        .unwrap();
    for w in &writes()[..4] {
        let a = parse(store.source_run(source, &w.to_string()));
        assert_eq!(a["ok"], true, "{a}");
    }
    let from_view = ask(at);
    assert_eq!(from_view["ok"], true, "{from_view}");
    let from_source = parse(store.source_run(
        source,
        &json!({"op": "changesSince", "sequence": at, "marks": true}).to_string(),
    ));
    assert_eq!(from_view["marks"], from_source["marks"]);
    assert_eq!(from_view["marks"]["nodes"]["added"], json!(["x1"]));
    assert_eq!(from_view["marks"]["nodes"]["removed"], json!(["n7"]));
    // A revision the log does not hold is refused with its number, in a view too.
    let refused = ask(9_999_999);
    assert_eq!(refused["ok"], false);
    assert_eq!(refused["revision"], json!(9_999_999u64));
}

#[test]
fn a_removal_before_marks_were_asked_for_is_refused_by_name() {
    let mut s = unarmed_session();
    let at = head(&mut s);
    ok(s.run_value(&json!({"op": "patch", "scene": false, "patch": {"nodes": [{"id": "x1", "kind": "fn", "label": "x1"}]}})));
    // Without a removal in the range the marks are exact, even though nothing was armed.
    assert_eq!(marks(&mut s, at)["nodes"]["added"], json!(["x1"]));
    let mut s = unarmed_session();
    let at = head(&mut s);
    ok(s.run_value(&json!({"op": "patch", "scene": false, "patch": {"removeNodes": ["sub"]}})));
    let a = s.run_value(&json!({"op": "changesSince", "sequence": at, "marks": true}));
    assert_eq!(a["ok"], false, "{a}");
    assert!(
        a["error"]
            .as_str()
            .unwrap()
            .contains("before marks were asked for"),
        "{a}"
    );
    // The request armed it: the next removal is recorded and marked.
    let now = head(&mut s);
    ok(s.run_value(&json!({"op": "patch", "scene": false, "patch": {"removeNodes": ["pkg"]}})));
    let m = marks(&mut s, now);
    assert!(
        m["nodes"]["removed"]
            .as_array()
            .unwrap()
            .contains(&json!("n2")),
        "{m}"
    );
}
