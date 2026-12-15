//! `graphForm: "flat" | "compact"` (#605, ADR 0048 stage 2, PR 5; provisional). The flat form is the oracle: a session that asked for
//! `compact` answers what a flat one answers, holds far fewer bytes (`memory`), and refuses, naming the operation and the form,
//! what the compact base does not serve yet. The scope-session suites run once per form through the environment switch (`cargo
//! test --features graph-form-env`, `ARQLET_GRAPH_FORM=compact`, filter `scope`), see the ADR. The flat controls name `graphForm:
//! "flat"`, so that these tests mean the same under the switch.
use arqlet_runtime::dispatch;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn call(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

/// `trees` containment trees of `per` nodes each (a node's id is its parent's id plus a segment, the shape of Intentweave ids), with
/// calls between nearby nodes, a cycle, a self-loop and parallel edges.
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
            let mut n = json!({"id": id, "kind": if i == 0 { "module" } else if i % 4 == 0 { "type" } else { "fn" }, "label": ""});
            if i > 0 {
                n["parentId"] = json!(ids[t * per + (i - 1) / 3]);
            }
            ids.push(id);
            nodes.push(n);
        }
    }
    let mut edges = Vec::new();
    for (k, id) in ids.iter().enumerate() {
        edges.push(json!({"id": format!("e{k}"), "kind": "calls", "source": id, "target": ids[(k * 7 + 3) % ids.len()]}));
        edges.push(json!({"id": format!("u{k}"), "kind": "uses", "source": id, "target": ids[(k + 1) % ids.len()]}));
    }
    edges.push(json!({"id": "loop", "kind": "calls", "source": ids[5], "target": ids[5]}));
    edges.push(json!({"id": "dup", "kind": "calls", "source": ids[5], "target": ids[6]}));
    edges.push(json!({"id": "dup2", "kind": "calls", "source": ids[5], "target": ids[6]}));
    json!({"nodes": nodes, "edges": edges})
}

fn open(graph: &Value, limit: usize, extra: Value) -> (EngineSession, Value) {
    let mut s = EngineSession::default();
    let mut request =
        json!({"op": "import", "graph": graph, "limit": limit, "scene": false, "layout": "defer"});
    for (k, v) in extra.as_object().unwrap() {
        request[k] = v.clone();
    }
    let answer = s.run_value(&request);
    assert_eq!(answer["ok"], true, "{answer}");
    (s, answer)
}

fn memory(s: &mut EngineSession) -> Value {
    let m = s.run_value(&json!({"op": "memory"}));
    assert_eq!(m["ok"], true, "{m}");
    m
}

#[test]
fn a_compact_session_answers_the_import_as_a_flat_one_and_holds_far_less() {
    let g = graph(40, 100);
    let (mut flat, flat_answer) = open(&g, 200, json!({"graphForm": "flat"}));
    let (mut compact, compact_answer) = open(&g, 200, json!({"graphForm": "compact"}));
    assert_eq!(flat_answer, compact_answer);
    let (mf, mc) = (memory(&mut flat), memory(&mut compact));
    // The default is not named; the compact form is.
    assert!(
        mf.get("graphForm").is_none() && mf.get("graphFormRequested").is_none(),
        "{mf}"
    );
    assert_eq!(mc["graphForm"], "compact");
    assert!(mc.get("graphFormRequested").is_none(), "{mc}");
    assert_eq!(mf["nodes"], mc["nodes"]);
    assert_eq!(mf["nodes"], 4000);
    let parts = mc["parts"].as_object().unwrap();
    assert!(
        parts.contains_key("compactGraph") && !parts.contains_key("fullGraph"),
        "{mc}"
    );
    // The categories still add up to the total.
    let sum: u64 = mc["breakdown"]
        .as_object()
        .unwrap()
        .values()
        .filter_map(Value::as_u64)
        .sum();
    assert_eq!(sum, mc["total"].as_u64().unwrap(), "{mc}");
    let (tf, tc) = (mf["total"].as_u64().unwrap(), mc["total"].as_u64().unwrap());
    assert!(tc * 3 < tf, "compact {tc} B against flat {tf} B");
}

#[test]
fn a_compact_session_refuses_what_it_does_not_serve_and_stays_as_it_is() {
    let g = graph(10, 50);
    let (mut s, _) = open(&g, 100, json!({"graphForm": "compact"}));
    let before = memory(&mut s);
    for request in [
        json!({"op": "scene"}),
        json!({"op": "export"}),
        json!({"op": "details", "id": "repo::module:pkg0"}),
        json!({"op": "find", "text": "pkg"}),
        json!({"op": "neighbourhood", "id": "repo::module:pkg0", "hops": 1}),
        json!({"op": "patch", "patch": {"nodes": {"remove": ["repo::module:pkg0"]}}, "expectedRevision": 0, "expectedLayoutVersion": 0}),
        json!({"op": "expandScope", "moreHops": 1}),
        json!({"op": "nonsense"}),
    ] {
        let op = request["op"].as_str().unwrap().to_string();
        let answer = s.run_value(&request);
        assert_eq!(answer["ok"], false, "{op}: {answer}");
        assert_eq!(answer["error"], "graphForm", "{op}: {answer}");
        assert_eq!(answer["op"], json!(op));
        assert_eq!(answer["graphForm"], "compact");
        assert!(
            answer["message"].as_str().unwrap().contains(&op),
            "{answer}"
        );
        // The same through the text path, which reads before it parses.
        let text: Value = serde_json::from_str(&s.run(&request.to_string())).unwrap();
        assert_eq!(text, answer, "{op}");
    }
    assert_eq!(memory(&mut s), before, "a refusal changes nothing");
    // A shared read is declined too: the host takes the exclusive way, which refuses.
    assert!(s
        .run_shared(&json!({"op": "query", "query": "RETURN 1"}).to_string())
        .is_none());
    // Importing again, flat, gives a session that does everything, as a fresh flat one does.
    let again = s.run_value(&json!({"op": "import", "graph": g, "limit": 100, "layout": "defer", "scene": false, "graphForm": "flat"}));
    assert_eq!(again["ok"], true, "{again}");
    let (mut fresh, _) = open(&g, 100, json!({"graphForm": "flat"}));
    let scene = |s: &mut EngineSession| s.run_value(&json!({"op": "scene"}));
    assert_eq!(scene(&mut s), scene(&mut fresh));
    assert!(memory(&mut s).get("graphForm").is_none());
}

#[test]
fn compact_is_held_only_where_the_session_can_and_says_why_not() {
    let g = graph(4, 30);
    // Unbounded: the view keeps every node, there is no whole graph beside it.
    let (mut s, a) = open(&g, 1000, json!({"graphForm": "compact"}));
    let m = memory(&mut s);
    assert_eq!(
        (
            m["graphFormRequested"].as_str(),
            m["graphFormReason"].as_str()
        ),
        (Some("compact"), Some("unbounded")),
        "{m}"
    );
    assert!(m.get("graphForm").is_none());
    assert_eq!(s.run_value(&json!({"op": "scene"}))["ok"], true);
    let (_, b) = open(&g, 1000, json!({"graphForm": "flat"}));
    assert_eq!(a, b);
    // A layout at once.
    let mut s = EngineSession::default();
    let a = s.run_value(&json!({"op": "import", "graph": g, "limit": 20, "graphForm": "compact"}));
    let m = memory(&mut s);
    assert_eq!(m["graphFormReason"], "layoutNow", "{m}");
    let mut plain = EngineSession::default();
    assert_eq!(
        a,
        plain.run_value(&json!({"op": "import", "graph": g, "limit": 20, "graphForm": "flat"}))
    );
    // More than 256 kinds.
    let mut many = graph(1, 300);
    for (i, n) in many["nodes"].as_array_mut().unwrap().iter_mut().enumerate() {
        n["kind"] = json!(format!("k{i}"));
    }
    let (mut s, _) = open(&many, 100, json!({"graphForm": "compact"}));
    assert_eq!(memory(&mut s)["graphFormReason"], "tooManyKinds");
    assert_eq!(s.run_value(&json!({"op": "scene"}))["ok"], true);
    // A `load` ends the request and the reason.
    let m = memory(&mut s);
    let exported = s.run_value(&json!({"op": "export"}));
    s.run_value(&json!({"op": "load", "snapshot": exported["snapshot"]}));
    let after = memory(&mut s);
    assert!(after.get("graphFormRequested").is_none(), "{m} {after}");
}

#[test]
fn a_form_other_than_the_two_is_refused() {
    let g = graph(1, 8);
    let mut s = EngineSession::default();
    let a = s.run_value(&json!({"op": "import", "graph": g, "limit": 8, "graphForm": "sparse"}));
    assert_eq!(a["ok"], false, "{a}");
    assert!(a["error"].as_str().unwrap().contains("graphForm"), "{a}");
    // A stateless request holds no graph: it is refused, with the form checked first.
    let a = call(json!({"op": "import", "graph": g, "limit": 8, "graphForm": "compact"}));
    assert!(
        a["error"].as_str().unwrap().contains("resident session"),
        "{a}"
    );
    let a = call(json!({"op": "import", "graph": g, "limit": 8, "graphForm": 3}));
    assert!(a["error"].as_str().unwrap().contains("flat"), "{a}");
    assert_eq!(
        call(json!({"op": "import", "graph": g, "limit": 8}))["ok"],
        true
    );
    // `null` is neither absent nor a form: refused the same way in both.
    let a = s.run_value(&json!({"op": "import", "graph": g, "limit": 8, "graphForm": null}));
    assert!(a["error"].as_str().unwrap().contains("graphForm"), "{a}");
    let a = call(json!({"op": "import", "graph": g, "limit": 8, "graphForm": null}));
    assert!(a["error"].as_str().unwrap().contains("flat"), "{a}");
}

#[test]
fn a_refused_import_leaves_what_the_session_reported() {
    let g = graph(4, 30);
    let (mut s, _) = open(&g, 20, json!({"graphForm": "compact"}));
    assert_eq!(memory(&mut s)["graphForm"], "compact");
    // A refused import (a limit that is not a number) changes nothing, the form reported included.
    let refused = s.run_value(&json!({"op": "import", "graph": g, "limit": -1, "layout": "defer", "scene": false, "graphForm": "flat"}));
    assert_eq!(refused["ok"], false, "{refused}");
    let m = memory(&mut s);
    assert_eq!(m["graphForm"], "compact", "{m}");
}

/// The requests of a scope session, answered from the reference adapter: open, expand, details, find, evict, export. `form` is put on
/// the `openScope`.
fn scope_run(form: Option<&str>) -> Vec<Value> {
    let g = graph(2, 20);
    let mut s = EngineSession::default();
    let mut out = Vec::new();
    let serve = |s: &mut EngineSession, mut request: Value| -> Value {
        let mut blocks: Vec<Value> = Vec::new();
        for round in 0..20 {
            request["blocks"] = json!(blocks);
            request["round"] = json!(round);
            let a = s.run_value(&request);
            if a["error"] != "demand" {
                return a;
            }
            let loaded = call(
                json!({"op": "referenceBlocks", "graph": g, "revision": 7, "demands": a["demand"]["blocks"]}),
            );
            blocks.extend(loaded["blocks"].as_array().unwrap().iter().cloned());
        }
        panic!("the demand never ended");
    };
    let mut open = json!({"op": "openScope", "open": true, "revision": 7,
        "scope": {"kind": "neighbourhood", "anchors": ["repo::module:pkg0/member1"], "hops": 1}});
    if let Some(f) = form {
        open["graphForm"] = json!(f);
    }
    out.push(serve(&mut s, open));
    out.push(serve(
        &mut s,
        json!({"op": "expandScope", "moreHops": 1, "revision": 7}),
    ));
    out.push(s.run_value(&json!({"op": "details", "id": "repo::module:pkg0/member1"})));
    out.push(s.run_value(&json!({"op": "find", "text": "member1"})));
    out.push(serve(
        &mut s,
        json!({"op": "evictScope", "drop": ["repo::module:pkg0/member2"], "revision": 7}),
    ));
    out.push(s.run_value(&json!({"op": "export"})));
    out
}

#[test]
fn a_scope_session_answers_alike_in_both_forms() {
    let flat = scope_run(None);
    assert_eq!(flat[0]["ok"], true, "{}", flat[0]);
    assert_eq!(flat[1]["expanded"], true, "{}", flat[1]);
    assert_eq!(scope_run(Some("flat")), flat);
    assert_eq!(scope_run(Some("compact")), flat);
}
