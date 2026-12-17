//! #588, ADR 0045 I1 and I3 (provisional, first slice): the build buffer of a session, `build` with `begin`, `append`, `seal` and
//! `abort`. The expected answer is the same request on the whole graph: `import` of the graph sorted by id (the order a seal
//! gives), then `payload`.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

thread_local! {
    static BUILD_ID: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// `run_value` of a `build` request that carries the `buildId` the last `begin` answered (unless the request names one).
trait RunBuild {
    fn run_build(&mut self, request: &Value) -> Value;
}

impl RunBuild for EngineSession {
    fn run_build(&mut self, request: &Value) -> Value {
        let mut request = request.clone();
        if request.get("buildId").is_none() && request["action"] != "begin" {
            request["buildId"] = json!(BUILD_ID.get());
        }
        let answer = self.run_value(&request);
        if let Some(id) = answer["build"]["buildId"].as_u64() {
            BUILD_ID.set(id);
        }
        answer
    }
}

fn node(id: &str, label: &str, parent: Option<&str>) -> Value {
    json!({"id": id, "kind": "fn", "label": label, "parentId": parent})
}

fn edge(id: &str, source: &str, target: &str) -> Value {
    json!({"id": id, "kind": "calls", "source": source, "target": target})
}

/// A container, a cycle, a self-loop, parallel edges, a weight, a shape, ids that sort differently as bytes and as characters,
/// an edge with no target (unresolved) and properties.
fn nodes() -> Vec<Value> {
    let mut square = node("s", "square", Some("pkg"));
    square["shape"] = json!("square");
    vec![
        node("pkg", "pkg", None),
        node("a", "a", Some("pkg")),
        node("b", "b", Some("pkg")),
        node("c", "c \"quoted\"\n", Some("pkg")),
        square,
        node("\u{e9}", "accent", None),
        node("Z", "upper", None),
        node("\u{1f600}", "astral", None),
    ]
}

fn edges() -> Vec<Value> {
    let mut weighted = edge("e-w", "a", "b");
    weighted["weight"] = json!(7);
    vec![
        edge("e1", "a", "b"),
        edge("e2", "b", "c"),
        edge("e3", "c", "a"),
        edge("loop", "a", "a"),
        edge("par1", "b", "c"),
        edge("par2", "b", "c"),
        weighted,
        json!({"id": "dangling", "kind": "calls", "source": "a", "target": null}),
    ]
}

fn payload() -> Value {
    json!({"nodes": {"a": {"owner": "ann", "loc": 12, "tags": ["x", "y"]}, "c": {"owner": "bob"}},
        "edges": {"e1": {"n": 3}}})
}

fn sorted(mut rows: Vec<Value>) -> Vec<Value> {
    rows.sort_by(|a, b| {
        a["id"]
            .as_str()
            .unwrap()
            .as_bytes()
            .cmp(b["id"].as_str().unwrap().as_bytes())
    });
    rows
}

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], true, "{answer}");
    answer
}

fn refused(answer: &Value, needle: &str) {
    assert_eq!(answer["ok"], false, "{answer}");
    let error = answer["error"].as_str().unwrap();
    assert!(error.contains(needle), "{error}");
}

/// The oracle: the whole graph, sorted by id, imported, with its payload.
fn imported(nodes: Vec<Value>, edges: Vec<Value>, payload: &Value) -> (EngineSession, Value) {
    let mut s = EngineSession::new();
    let answer = ok(s.run_value(
        &json!({"op": "import", "graph": {"nodes": sorted(nodes), "edges": sorted(edges)}, "limit": 100, "scene": false}),
    ));
    ok(s.run_value(&json!({"op": "payload", "set": payload})));
    (s, answer)
}

fn append(
    s: &mut EngineSession,
    seq: u64,
    nodes: &[Value],
    edges: &[Value],
    payload: Value,
) -> Value {
    s.run_build(&json!({"op": "build", "action": "append", "seq": seq, "nodes": nodes, "edges": edges, "payload": payload}))
}

fn seal(s: &mut EngineSession) -> Value {
    s.run_build(&json!({"op": "build", "action": "seal", "limit": 100, "scene": false}))
}

fn begin(s: &mut EngineSession) {
    ok(s.run_build(&json!({"op": "build", "action": "begin"})));
}

/// Every row of `exportRows` (small pages, so the cursor is part of the comparison).
fn rows(s: &mut EngineSession) -> Vec<Value> {
    let mut all = Vec::new();
    let mut cursor = Value::Null;
    loop {
        let a = ok(s.run_value(&json!({"op": "exportRows", "limit": 5, "cursor": cursor})));
        all.extend(a["rows"].as_array().unwrap().iter().cloned());
        cursor = a["next"].clone();
        if cursor.is_null() {
            return all;
        }
    }
}

fn same_as_import(
    built: &mut EngineSession,
    built_answer: &Value,
    whole: &mut (EngineSession, Value),
) {
    let mut answer = built_answer.clone();
    assert_eq!(answer["build"]["sealed"], true, "{answer}");
    answer.as_object_mut().unwrap().remove("build");
    assert_eq!(answer, whole.1);
    assert_eq!(
        built.run_value(&json!({"op": "export"})),
        whole.0.run_value(&json!({"op": "export"}))
    );
    assert_eq!(rows(built), rows(&mut whole.0));
    assert_eq!(
        built.run_value(&json!({"op": "content"})),
        whole.0.run_value(&json!({"op": "content"}))
    );
}

#[test]
fn a_sealed_build_equals_the_import_of_the_same_graph() {
    let mut whole = imported(nodes(), edges(), &payload());
    let mut s = EngineSession::new();
    begin(&mut s);
    let (n, e) = (nodes(), edges());
    ok(append(
        &mut s,
        0,
        &n[..3],
        &e[..2],
        json!({"nodes": {"a": payload()["nodes"]["a"]}}),
    ));
    ok(append(
        &mut s,
        1,
        &n[3..],
        &e[2..],
        json!({"nodes": {"c": payload()["nodes"]["c"]}, "edges": payload()["edges"]}),
    ));
    let answer = ok(seal(&mut s));
    assert_eq!(answer["build"]["nodes"], 8);
    same_as_import(&mut s, &answer, &mut whole);
    // The buffer is gone: the session is an ordinary one.
    refused(
        &s.run_build(&json!({"op": "build", "action": "append", "seq": 2})),
        "No build is open",
    );
}

#[test]
fn batches_in_any_order_and_size_give_the_same_result() {
    let mut whole = imported(nodes(), edges(), &payload());
    let (n, e) = (nodes(), edges());
    // Children before their parent, edges before their ends, one entity per batch, in reverse and in a rotated order.
    let mut cases: Vec<Vec<(Vec<Value>, Vec<Value>)>> = Vec::new();
    cases.push(
        n.iter()
            .rev()
            .map(|x| (vec![x.clone()], vec![]))
            .chain(e.iter().rev().map(|x| (vec![], vec![x.clone()])))
            .collect(),
    );
    cases.push(vec![(vec![], e.clone()), (n.clone(), vec![])]);
    cases.push({
        let mut rotated = n.clone();
        rotated.rotate_left(3);
        vec![
            (rotated[..5].to_vec(), e[4..].to_vec()),
            (rotated[5..].to_vec(), e[..4].to_vec()),
        ]
    });
    for batches in cases {
        let mut s = EngineSession::new();
        begin(&mut s);
        for (seq, (nodes, edges)) in batches.iter().enumerate() {
            let p = if seq == 0 { payload() } else { Value::Null };
            ok(append(&mut s, seq as u64, nodes, edges, p));
        }
        let answer = ok(seal(&mut s));
        same_as_import(&mut s, &answer, &mut whole);
    }
}

#[test]
fn a_retried_batch_is_taken_once_and_a_gap_is_refused() {
    let (n, e) = (nodes(), edges());
    let mut s = EngineSession::new();
    begin(&mut s);
    let first = ok(append(&mut s, 0, &n[..4], &[], Value::Null));
    assert_eq!(first["build"]["nodes"], 4);
    assert!(first["build"].get("duplicate").is_none());
    // The same batch again (the answer was lost): accepted, nothing added.
    let again = ok(append(&mut s, 0, &n[..4], &[], Value::Null));
    assert_eq!(again["build"]["duplicate"], true);
    assert_eq!(again["build"]["nodes"], 4);
    assert_eq!(again["build"]["next"], 1);
    // Another batch under a taken number is refused.
    refused(
        &append(&mut s, 0, &n[..3], &[], Value::Null),
        "other contents",
    );
    // A number ahead of the next one is a gap, and nothing is taken.
    let gap = append(&mut s, 2, &n[4..], &e, Value::Null);
    assert_eq!(
        (gap["ok"].clone(), gap["error"].clone()),
        (json!(false), json!("sequenceGap"))
    );
    assert_eq!(
        (gap["expected"].clone(), gap["got"].clone()),
        (json!(1), json!(2))
    );
    // No number at all is refused.
    refused(
        &s.run_build(&json!({"op": "build", "action": "append", "nodes": []})),
        "seq",
    );
    ok(append(&mut s, 1, &n[4..], &e, Value::Null));
    let mut whole = imported(nodes(), edges(), &json!({}));
    let answer = ok(seal(&mut s));
    assert_eq!(answer["build"]["batches"], 2);
    let mut whole_content = whole.0.run_value(&json!({"op": "export"}));
    assert_eq!(s.run_value(&json!({"op": "export"})), whole_content.take());
}

#[test]
fn a_batch_over_the_budget_is_refused_and_nothing_is_applied() {
    let n = nodes();
    let mut probe = EngineSession::new();
    ok(probe.run_build(&json!({"op": "build", "action": "begin", "budget": {"bytes": 1_000_000}})));
    let one = ok(append(&mut probe, 0, &n[..2], &[], Value::Null))["build"]["bytes"]
        .as_u64()
        .unwrap();
    let mut s = EngineSession::new();
    let begun =
        ok(s.run_build(&json!({"op": "build", "action": "begin", "budget": {"bytes": one + 10}})));
    assert_eq!(begun["build"]["cap"], one + 10);
    ok(append(&mut s, 0, &n[..2], &[], Value::Null));
    let big = append(&mut s, 1, &n[2..], &edges(), Value::Null);
    assert_eq!(big["error"], "tooLarge", "{big}");
    assert_eq!(
        (
            big["scope"].clone(),
            big["cap"].clone(),
            big["held"].clone()
        ),
        (json!("build"), json!(one + 10), json!(one))
    );
    assert!(big["bytes"].as_u64().unwrap() > one + 10);
    // The buffer is as it was: the same number is taken next, with a batch that fits.
    let state = ok(append(&mut s, 0, &n[..2], &[], Value::Null));
    assert_eq!(
        (
            state["build"]["next"].clone(),
            state["build"]["nodes"].clone()
        ),
        (json!(1), json!(2))
    );
    ok(append(&mut s, 1, &[], &[], Value::Null));
    let answer = ok(seal(&mut s));
    assert_eq!(answer["build"]["nodes"], 2);
    // A budget that is not a number of bytes is refused.
    refused(
        &s.run_build(&json!({"op": "build", "action": "begin", "budget": {"bytes": 0}})),
        "budget",
    );
}

#[test]
fn nothing_but_build_runs_on_an_unsealed_buffer() {
    let (n, e) = (nodes(), edges());
    let mut s = EngineSession::new();
    // A session with a revision: its answers are refused as well while a build is open, and are the same after an abort.
    let (mut earlier, _) = imported(n.clone(), e.clone(), &payload());
    let before = earlier.run_value(&json!({"op": "export"}));
    begin(&mut earlier);
    ok(append(&mut earlier, 0, &n, &e, Value::Null));
    for request in [
        json!({"op": "layout"}),
        json!({"op": "scene"}),
        json!({"op": "query", "query": "MATCH (n) RETURN n"}),
        json!({"op": "exportRows"}),
        json!({"op": "find", "text": "a"}),
        json!({"op": "import", "graph": {"nodes": [], "edges": []}, "limit": 1}),
        json!({"op": "patch", "patch": {}}),
        json!({"op": "batch", "action": "begin"}),
        json!({"op": "build", "action": "begin"}),
    ] {
        let by_value = earlier.run_value(&request);
        assert_eq!(by_value["ok"], false, "{request}: {by_value}");
        if request["op"] != "build" {
            assert!(
                by_value["error"]
                    .as_str()
                    .unwrap()
                    .contains("build is open"),
                "{by_value}"
            );
            // The text path says the same.
            let by_text: Value = serde_json::from_str(&earlier.run(&request.to_string())).unwrap();
            assert_eq!(by_text, by_value);
        }
    }
    ok(earlier.run_build(&json!({"op": "build", "action": "abort"})));
    assert_eq!(earlier.run_value(&json!({"op": "export"})), before);
    // A fresh session answers a read with the refusal of a session with no layout, not with a result.
    begin(&mut s);
    assert_eq!(s.run_value(&json!({"op": "scene"}))["ok"], false);
}

#[test]
fn a_seal_follows_the_rules_of_import() {
    let (n, e) = (nodes(), edges());
    let mut s = EngineSession::new();
    begin(&mut s);
    // An edge to an entity no batch brought, a duplicate id and a parent that does not exist are refused at seal, and the buffer
    // stays open: a batch that mends it can follow, and the same seal succeeds.
    let mut dangling = e.clone();
    dangling.push(edge("far", "a", "nowhere"));
    ok(append(&mut s, 0, &n, &dangling, Value::Null));
    let refusal = seal(&mut s);
    refused(&refusal, "far");
    let mut whole = EngineSession::new();
    let direct = whole.run_value(&json!({"op": "import", "graph": {"nodes": sorted(n.clone()), "edges": sorted(dangling.clone())}, "limit": 100, "scene": false}));
    assert_eq!(refusal, direct, "the same refusal as import");
    ok(append(
        &mut s,
        1,
        &[node("nowhere", "late", None)],
        &[],
        Value::Null,
    ));
    let answer = ok(seal(&mut s));
    assert_eq!(answer["build"]["edges"], 9);
    let mut whole = imported(
        [n.clone(), vec![node("nowhere", "late", None)]].concat(),
        dangling.clone(),
        &json!({}),
    );
    let mut plain = answer.clone();
    plain.as_object_mut().unwrap().remove("build");
    assert_eq!(plain, whole.1);
    assert_eq!(
        s.run_value(&json!({"op": "export"})),
        whole.0.run_value(&json!({"op": "export"}))
    );

    let mut dup = EngineSession::new();
    begin(&mut dup);
    ok(append(&mut dup, 0, &n, &[], Value::Null));
    ok(append(&mut dup, 1, &n[..1], &[], Value::Null));
    refused(&seal(&mut dup), "duplicate");
    ok(dup.run_build(&json!({"op": "build", "action": "abort"})));

    let mut orphan = EngineSession::new();
    begin(&mut orphan);
    ok(append(
        &mut orphan,
        0,
        &[node("x", "x", Some("missing"))],
        &[],
        Value::Null,
    ));
    refused(&seal(&mut orphan), "missing");
}

#[test]
fn a_seal_over_the_session_cap_is_refused_and_the_buffer_stays() {
    let (n, e) = (nodes(), edges());
    let mut s = EngineSession::new();
    ok(s.run_value(&json!({"op": "sessionLimit", "maxBytes": 500})));
    begin(&mut s);
    ok(append(&mut s, 0, &n, &e, Value::Null));
    let refusal = seal(&mut s);
    assert_eq!(refusal["error"], "tooLarge", "{refusal}");
    assert!(
        refusal.get("scope").is_none(),
        "the session's cap, not the build's"
    );
    // The buffer is open still: the next batch is taken.
    let next = ok(append(&mut s, 1, &[], &[], Value::Null));
    assert_eq!(
        (
            next["build"]["next"].clone(),
            next["build"]["nodes"].clone()
        ),
        (json!(2), json!(8))
    );
    ok(s.run_build(&json!({"op": "build", "action": "abort"})));
    ok(s.run_value(&json!({"op": "sessionLimit", "maxBytes": null})));
}

#[test]
fn an_empty_or_unknown_action_is_refused() {
    let mut s = EngineSession::new();
    refused(&s.run_build(&json!({"op": "build"})), "action");
    refused(
        &s.run_build(&json!({"op": "build", "action": "seal", "limit": 10})),
        "No build is open",
    );
    refused(
        &s.run_build(&json!({"op": "build", "action": "abort"})),
        "No build is open",
    );
    begin(&mut s);
    refused(
        &s.run_build(&json!({"op": "build", "action": "seal"})),
        "limit",
    );
    refused(
        &s.run_build(&json!({"op": "build", "action": "append", "seq": 0, "nodes": [{"id": ""}]})),
        "nodes",
    );
    refused(
        &s.run_build(
            &json!({"op": "build", "action": "append", "seq": 0, "payload": {"nodes": {"a": 1}}}),
        ),
        "properties",
    );
    // An empty buffer seals to an empty graph, as an import of one does.
    let sealed = ok(seal(&mut s));
    assert_eq!(sealed["build"]["nodes"], 0);
}

#[test]
fn a_refused_seal_for_its_request_leaves_the_buffer_open() {
    let (n, e) = (nodes(), edges());
    let mut s = EngineSession::new();
    begin(&mut s);
    ok(append(&mut s, 0, &n, &e, payload()));
    for bad in [
        json!({"limit": 0}),
        json!({"limit": 1_000_000_000_000u64}),
        json!({"limit": 100, "options": "zzz"}),
        json!({"limit": 100, "options": 5}),
        json!({"limit": 100, "layout": "sideways"}),
        json!({"limit": "ten"}),
    ] {
        let mut request = json!({"op": "build", "action": "seal", "scene": false});
        for (k, v) in bad.as_object().unwrap() {
            request[k] = v.clone();
        }
        let answer = s.run_build(&request);
        assert_eq!(answer["ok"], false, "{bad}: {answer}");
        // The buffer is open: the batch is known (a retry), and a valid seal gives the import of the graph.
        let state = ok(append(&mut s, 0, &n, &e, payload()));
        assert_eq!(state["build"]["duplicate"], true, "{bad}: {state}");
    }
    let mut whole = imported(n.clone(), e.clone(), &payload());
    let answer = ok(seal(&mut s));
    same_as_import(&mut s, &answer, &mut whole);
}

#[test]
fn a_retry_with_other_contents_is_refused_and_a_late_request_of_an_aborted_build_too() {
    let n = nodes();
    let mut s = EngineSession::new();
    begin(&mut s);
    ok(append(&mut s, 0, &n[..2], &[], Value::Null));
    // The same number and counts, other nodes: refused, naming the sequence number.
    let other = [node("x", "x", None), node("y", "y", None)];
    refused(&append(&mut s, 0, &other, &[], Value::Null), "Batch 0");
    // The same retry is taken once.
    assert_eq!(
        ok(append(&mut s, 0, &n[..2], &[], Value::Null))["build"]["duplicate"],
        true
    );
    // A batch of properties only: the same rule.
    ok(append(
        &mut s,
        1,
        &[],
        &[],
        json!({"nodes": {"a": {"k": 1}}}),
    ));
    refused(
        &append(&mut s, 1, &[], &[], json!({"nodes": {"a": {"k": 2}}})),
        "Batch 1",
    );
    assert_eq!(
        ok(append(
            &mut s,
            1,
            &[],
            &[],
            json!({"nodes": {"a": {"k": 1}}})
        ))["build"]["duplicate"],
        true
    );
    // A late request of an aborted build does not reach the next one.
    let first = BUILD_ID.get();
    ok(s.run_build(&json!({"op": "build", "action": "abort"})));
    ok(s.run_build(&json!({"op": "build", "action": "begin"})));
    assert_eq!(BUILD_ID.get(), first + 1);
    let late = s.run_build(
        &json!({"op": "build", "action": "append", "seq": 0, "nodes": [], "buildId": first}),
    );
    refused(&late, "Stale build id");
    refused(
        &s.run_build(&json!({"op": "build", "action": "seal", "limit": 10, "buildId": first})),
        "Stale build id",
    );
    refused(
        &s.run_build(&json!({"op": "build", "action": "abort", "buildId": first})),
        "Stale build id",
    );
    let missing = s.run_value(&json!({"op": "build", "action": "append", "seq": 0}));
    refused(&missing, "buildId");
    ok(s.run_build(&json!({"op": "build", "action": "abort"})));
}

#[test]
fn an_open_buffer_is_in_the_session_weight() {
    let mut s = EngineSession::new();
    let before = s.heap_estimate_fresh();
    begin(&mut s);
    ok(append(&mut s, 0, &nodes(), &edges(), Value::Null));
    assert!(s.heap_estimate_fresh() > before);
}

/// A flag that is set before the call: the test's stand-in for a host cancelling (`guard::scope`, as the Node adapter does).
fn cancelled<R>(work: impl FnOnce() -> R) -> R {
    use arqlet_runtime::guard::{self, CancelFlag};
    use std::sync::atomic::Ordering;
    let flag: CancelFlag = Default::default();
    flag.store(true, Ordering::Relaxed);
    guard::scope(Some(flag), work)
}

fn status(s: &mut EngineSession) -> Value {
    ok(s.run_build(&json!({"op": "build", "action": "status"})))
}

#[test]
fn a_cancelled_append_answers_cancelled_and_leaves_the_buffer_as_it_was() {
    let n = nodes();
    let mut s = EngineSession::new();
    begin(&mut s);
    ok(append(&mut s, 0, &n[..3], &[], Value::Null));
    let before = status(&mut s);
    let answer = cancelled(|| append(&mut s, 1, &n[3..], &edges(), payload()));
    assert_eq!(
        answer,
        json!({"ok": false, "error": "cancelled", "cancelled": true})
    );
    assert_eq!(status(&mut s), before);
    // The same batch goes again, and the build seals to what the uncancelled one gives.
    ok(append(&mut s, 1, &n[3..], &edges(), payload()));
    let sealed = ok(seal(&mut s));
    let mut whole = imported(n, edges(), &payload());
    same_as_import(&mut s, &sealed, &mut whole);
}

#[test]
fn a_cancelled_seal_answers_cancelled_and_the_build_stays_open() {
    let mut s = EngineSession::new();
    begin(&mut s);
    ok(append(&mut s, 0, &nodes(), &edges(), payload()));
    let answer = cancelled(|| seal(&mut s));
    assert_eq!(answer["error"], "cancelled", "{answer}");
    assert_eq!(answer["cancelled"], true);
    // Still open (nothing but build runs, the counters are kept), and the seal asked again works.
    refused(&s.run_value(&json!({"op": "export"})), "A build is open");
    assert_eq!(status(&mut s)["build"]["nodes"], nodes().len());
    let sealed = ok(seal(&mut s));
    let mut whole = imported(nodes(), edges(), &payload());
    same_as_import(&mut s, &sealed, &mut whole);
}

#[test]
fn progress_is_the_counters_of_the_open_build_and_the_same_every_time() {
    let n = nodes();
    let mut s = EngineSession::new();
    refused(
        &s.run_build(&json!({"op": "build", "action": "status", "buildId": 1})),
        "No build is open",
    );
    ok(s.run_build(&json!({"op": "build", "action": "begin", "budget": {"bytes": 1_000_000}})));
    let first = status(&mut s);
    assert_eq!(
        first["build"],
        json!({"open": true, "buildId": 1, "next": 0, "nodes": 0, "edges": 0, "bytes": 0, "cap": 1_000_000})
    );
    let appended = ok(append(&mut s, 0, &n[..4], &edges()[..3], Value::Null));
    let second = status(&mut s);
    assert_eq!(second, appended);
    assert_eq!(second, status(&mut s));
    assert_eq!(
        (
            second["build"]["next"].clone(),
            second["build"]["nodes"].clone(),
            second["build"]["edges"].clone()
        ),
        (json!(1), json!(4), json!(3))
    );
    assert!(second["build"]["bytes"].as_u64().unwrap() > 0);
    refused(
        &s.run_build(&json!({"op": "build", "action": "status", "buildId": 99})),
        "Stale build id",
    );
}
