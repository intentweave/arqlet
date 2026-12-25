//! ADR 0021, stage M5b: the operation `query` in a resident session and through the stateless `dispatch`, over the source
//! graph and the content of ADR 0023 R1. Only with the cargo feature `query`.
#![cfg(feature = "query")]
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn graph() -> Value {
    json!({
        "nodes": [
            {"id": "pkg", "kind": "package", "label": "pkg"},
            {"id": "a", "kind": "fn", "label": "parse", "parentId": "pkg"},
            {"id": "b", "kind": "fn", "label": "render", "parentId": "pkg"},
            {"id": "x", "kind": "fn", "label": "main"},
        ],
        "edges": [
            {"id": "xa", "kind": "calls", "source": "x", "target": "a"},
            {"id": "ab", "kind": "calls", "source": "a", "target": "b"},
            {"id": "lost", "kind": "calls", "source": "x", "target": null},
        ],
    })
}

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], true, "{answer}");
    answer
}

fn session() -> EngineSession {
    let mut s = EngineSession::new();
    ok(s.run_value(&json!({"op": "import", "graph": graph(), "limit": 100, "scene": false})));
    s
}

#[test]
fn a_query_reads_structure_and_the_sessions_content() {
    let mut s = session();
    ok(s.run_value(&json!({"op": "payload", "set": {
        "nodes": {"a": {"loc": 120}, "b": {"loc": 7}, "ghost": {"loc": 1}},
        "edges": {"xa": {"since": 2024}}}})));
    let a = ok(s.run_value(&json!({
        "op": "query",
        "query": "MATCH (x)-[r:calls]->(f:fn) WHERE f.loc > $min RETURN x.label, f.label, r.since ORDER BY f.label",
        "params": {"min": 10},
    })));
    assert_eq!(a["columns"], json!(["x.label", "f.label", "r.since"]));
    assert_eq!(a["rows"], json!([["main", "parse", 2024]]));
    assert_eq!(a["rowCount"], 1);
    // The content's revision and the ids that matched nothing are reported, never silently dropped.
    assert_eq!(a["contentRevision"], 1);
    assert_eq!(a["ignoredContent"], 1);
}

/// The session's content and the payload of the standalone adapter refuse the same keys (ADR 0021, M0 item 1).
#[test]
fn content_and_the_adapters_payload_refuse_the_same_keys() {
    assert_eq!(
        arqlet_runtime::content::VIRTUAL_KEYS,
        arqlet_query_model::VIRTUAL_KEYS
    );
}

#[test]
fn stateless_content_may_not_use_the_models_own_keys() {
    let mut s = session();
    let snapshot = ok(s.run_value(&json!({"op": "export"})))["snapshot"].clone();
    for content in [
        json!({"nodes": {"a": {"label": "other"}}}),
        json!({"edges": {"xa": {"weight": 9}}}),
    ] {
        let answer: Value = serde_json::from_str(&arqlet_runtime::dispatch(
            &json!({"op": "query", "query": "MATCH (n) RETURN n", "snapshot": snapshot, "content": content})
                .to_string(),
        ))
        .unwrap();
        assert_eq!(answer["ok"], false, "{answer}");
        assert!(
            answer["error"]
                .as_str()
                .unwrap()
                .contains("property of the model itself"),
            "{answer}"
        );
    }
}

#[test]
fn unresolved_edges_are_excluded_and_nodes_and_edges_come_back_as_ids() {
    let mut s = session();
    let a = ok(s.run_value(&json!({
        "op": "query", "query": "MATCH (x)-[r]->(y) RETURN x, r, y ORDER BY r.id",
    })));
    // Two edges resolve; `lost` has no target and is not seen.
    assert_eq!(
        a["rows"],
        json!([
            [{"node": "a"}, {"edge": "ab"}, {"node": "b"}],
            [{"node": "x"}, {"edge": "xa"}, {"node": "a"}],
        ])
    );
    assert_eq!(a["nodes"], json!(["a", "b", "x"]));
    assert_eq!(a["edges"], json!(["ab", "xa"]));
}

#[test]
fn the_view_is_built_only_when_asked_and_names_the_box_that_shows_a_match() {
    let mut s = session();
    let plain = ok(s.run_value(&json!({"op": "query", "query": "MATCH (n:fn) RETURN n"})));
    assert!(plain.get("shown").is_none());
    // Collapse the package: its members are shown by it.
    ok(s.run_value(&json!({"op": "toggle", "nodeId": "pkg", "scene": false})));
    let shown = ok(s.run_value(&json!({
        "op": "query", "query": "MATCH (a)-[r]->(b) RETURN r", "view": true,
    })));
    assert_eq!(
        shown["shown"]["edges"].as_object().unwrap().len(),
        2,
        "{shown}"
    );
    let q =
        ok(s.run_value(&json!({"op": "query", "query": "MATCH (n:fn) RETURN n", "view": true})));
    assert_eq!(q["shown"]["nodes"]["a"], json!("pkg"), "{q}");
    assert_eq!(q["shown"]["nodes"]["x"], json!("x"), "{q}");
}

#[test]
fn a_query_does_not_change_the_session() {
    let mut s = session();
    let before = ok(s.run_value(&json!({"op": "export"})))["snapshot"].to_string();
    ok(s.run_value(&json!({"op": "query", "query": "MATCH (n) RETURN count(*)", "view": true})));
    assert_eq!(
        ok(s.run_value(&json!({"op": "export"})))["snapshot"].to_string(),
        before
    );
}

#[test]
fn errors_name_their_class_and_a_limit_stops_the_query() {
    let mut s = session();
    let syntax = s.run_value(&json!({"op": "query", "query": "MATCH (n RETURN n"}));
    assert_eq!(syntax["ok"], false);
    assert!(
        syntax["error"]
            .as_str()
            .unwrap()
            .starts_with("query syntax:"),
        "{syntax}"
    );
    let write = s.run_value(&json!({"op": "query", "query": "CREATE (n)"}));
    assert!(
        write["error"]
            .as_str()
            .unwrap()
            .starts_with("query unsupported:"),
        "{write}"
    );
    let limit = s.run_value(&json!({
        "op": "query", "query": "MATCH (a), (b), (c) RETURN count(*)", "maxSteps": 10,
    }));
    assert!(
        limit["error"].as_str().unwrap().starts_with("query limit:"),
        "{limit}"
    );
    // Opt in (#351): at the step limit a variable-length step answers with what it found, marked; the default is the
    // error above, and an answer that did not opt in has no `truncated`.
    let chain = "MATCH (a)-[*1..6]-(b) RETURN DISTINCT id(b) AS i ORDER BY i";
    let partial = s.run_value(&json!({
        "op": "query", "query": chain, "maxSteps": 12, "overBudget": "answer",
    }));
    assert_eq!(partial["ok"], true, "{partial}");
    assert_eq!(partial["truncated"], true, "{partial}");
    assert_eq!(
        partial,
        s.run_value(&json!({
            "op": "query", "query": chain, "maxSteps": 12, "overBudget": "answer",
        }))
    );
    let whole = s.run_value(&json!({"op": "query", "query": chain, "overBudget": "answer"}));
    assert_eq!(whole["truncated"], false, "{whole}");
    let plain = s.run_value(&json!({"op": "query", "query": chain}));
    assert!(plain.get("truncated").is_none(), "{plain}");
    assert_eq!(plain["rows"], whole["rows"]);
    let strict = s.run_value(&json!({"op": "query", "query": chain, "maxSteps": 12}));
    assert!(
        strict["error"]
            .as_str()
            .unwrap()
            .starts_with("query limit:"),
        "{strict}"
    );
    let bad = s.run_value(&json!({"op": "query", "query": chain, "overBudget": 1}));
    assert_eq!(bad["ok"], false);
    // No query text, a bad parameter: refused with a reason.
    assert_eq!(s.run_value(&json!({"op": "query"}))["ok"], false);
    let bad = s.run_value(&json!({"op": "query", "query": "RETURN $p", "params": {"p": u64::MAX}}));
    assert!(bad["error"].as_str().unwrap().contains("$p"), "{bad}");
}

#[test]
fn a_map_valued_property_and_a_map_parameter_are_maps() {
    let mut s = session();
    ok(s.run_value(
        &json!({"op": "payload", "set": {"nodes": {"a": {"meta": {"node": "x", "k": [1]}}}}}),
    ));
    let a = ok(s.run_value(&json!({
        "op": "query",
        "query": "MATCH (a) WHERE a.id = 'a' AND a.meta.k[0] = $p.one RETURN a.meta, a",
        "params": {"p": {"one": 1}},
    })));
    // A map is tagged, so its key `node` is not taken for a node; the ids of the answer name nodes only.
    assert_eq!(
        a["rows"],
        json!([[{"map": {"k": [1], "node": "x"}}, {"node": "a"}]])
    );
    assert_eq!(a["nodes"], json!(["a"]));
    assert!(a.get("skippedValues").is_none(), "{a}");
}

#[test]
fn a_property_the_query_layer_has_no_type_for_reads_as_null_and_is_counted() {
    let mut s = session();
    ok(s.run_value(&json!({"op": "payload", "set": {"nodes": {"a": {"big": u64::MAX, "n": 3}}}})));
    let a = ok(s.run_value(&json!({
        "op": "query", "query": "MATCH (a) WHERE a.id = 'a' RETURN a.big, a.n",
    })));
    assert_eq!(a["rows"], json!([[null, 3]]));
    assert_eq!(a["skippedValues"], 1);
}

#[test]
fn stateless_dispatch_answers_the_same_as_the_session() {
    let mut s = session();
    let content = json!({"nodes": {"a": {"loc": 120}}});
    ok(s.run_value(&json!({"op": "payload", "set": content.clone()})));
    let question = "MATCH (n:fn) WHERE n.loc IS NOT NULL RETURN n.label, n.loc";
    let in_session = ok(s.run_value(&json!({"op": "query", "query": question})));
    let snapshot = ok(s.run_value(&json!({"op": "export"})))["snapshot"].clone();
    let stateless: Value = serde_json::from_str(&arqlet_runtime::dispatch(
        &json!({"op": "query", "query": question, "snapshot": snapshot, "content": content})
            .to_string(),
    ))
    .unwrap();
    assert_eq!(
        ok(stateless.clone())["rows"],
        in_session["rows"],
        "{stateless}"
    );
    assert_eq!(in_session["rows"], json!([["parse", 120]]));
}

/// #318: a session keeps the query store between queries and drops it with every change; its answers are those of a store
/// built for each query (the stateless `dispatch` on the exported snapshot and content).
#[test]
fn a_kept_query_store_answers_like_a_fresh_one_after_every_change() {
    let queries = [
        "MATCH (n) RETURN count(*)",
        "MATCH (x)-[r:calls]->(f) RETURN x.id, f.id, r.since ORDER BY x.id, f.id",
        "MATCH (n:fn) WHERE n.loc > 0 RETURN n.id, n.loc ORDER BY n.id",
    ];
    let changes = [
        json!({"op": "payload", "set": {"nodes": {"a": {"loc": 5}, "ghost": {"loc": 1}}, "edges": {"xa": {"since": 3}}}}),
        json!({"op": "patch", "patch": {"nodes": [{"id": "c", "kind": "fn", "label": "new", "parentId": "pkg"}],
            "edges": [{"id": "bc", "kind": "calls", "source": "b", "target": "c"}]}}),
        json!({"op": "payload", "set": {"nodes": {"c": {"loc": 9}}}}),
        // A node that the payload named before becomes known: it is no longer ignored.
        json!({"op": "patch", "patch": {"nodes": [{"id": "ghost", "kind": "fn", "label": "g"}]}}),
        json!({"op": "toggle", "nodeId": "pkg"}),
        json!({"op": "patch", "patch": {"removeNodes": ["b"]}}),
        json!({"op": "import", "graph": graph(), "limit": 100, "scene": false}),
    ];
    let mut s = session();
    let check = |s: &mut EngineSession, step: usize| {
        let snapshot = ok(s.run_value(&json!({"op": "export"})))["snapshot"].clone();
        let content = ok(s.run_value(&json!({"op": "content"})));
        for q in queries {
            let kept = s.run_value(&json!({"op": "query", "query": q}));
            let again = s.run_value(&json!({"op": "query", "query": q}));
            assert!(s.query_index_kept());
            let fresh = arqlet_runtime::dispatch(
                &json!({"op": "query", "query": q, "snapshot": snapshot,
                    "content": {"nodes": content["nodes"], "edges": content["edges"]}})
                .to_string(),
            );
            let fresh: Value = serde_json::from_str(&fresh).unwrap();
            let mut kept_cmp = kept.clone();
            let mut fresh_cmp = fresh.clone();
            // The stateless request has no content revision.
            kept_cmp.as_object_mut().unwrap().remove("contentRevision");
            fresh_cmp.as_object_mut().unwrap().remove("contentRevision");
            assert_eq!(kept_cmp, fresh_cmp, "step {step}, {q}");
            assert_eq!(kept, again, "step {step}, {q}");
        }
    };
    check(&mut s, 0);
    for (i, change) in changes.iter().enumerate() {
        let answer = s.run_value(change);
        assert_eq!(answer["ok"], true, "{answer}");
        // A patch and a payload keep the index (#314); everything else drops it.
        let followed = matches!(change["op"].as_str(), Some("patch" | "payload"));
        assert_eq!(
            s.query_index_kept(),
            followed,
            "step {}: {}",
            i + 1,
            change["op"]
        );
        check(&mut s, i + 1);
    }
    // Reads keep the store.
    ok(s.run_value(&json!({"op": "details", "nodeId": "a"})));
    assert!(s.query_index_kept());
}

/// A session whose query store is dropped before every query (an unknown operation drops it) is the oracle for a twin that
/// keeps it: both get the same requests and must answer the same, byte for byte, to every query, whatever came before.
struct Twins {
    kept: EngineSession,
    fresh: EngineSession,
    steps: usize,
}

impl Twins {
    fn new(request: Value) -> Twins {
        let mut t = Twins {
            kept: EngineSession::new(),
            fresh: EngineSession::new(),
            steps: 0,
        };
        t.both(&request);
        t
    }
    /// The same request to both; their answers must be equal.
    fn both(&mut self, request: &Value) -> Value {
        self.steps += 1;
        let a = self.kept.run_value(request);
        let b = self.fresh.run_value(request);
        assert_eq!(a, b, "step {}: {request}", self.steps);
        a
    }
    fn query(&mut self, request: Value) -> Value {
        let mut request = request;
        request["op"] = json!("query");
        let _ = self.fresh.run_value(&json!({"op": "dropQueryStore"}));
        let fresh = self.fresh.run_value(&request);
        let kept = self.kept.run_value(&request);
        let again = self.kept.run_value(&request);
        assert_eq!(kept, fresh, "step {}: {request}", self.steps);
        assert_eq!(kept, again, "step {}: {request}", self.steps);
        kept
    }
    fn queries(&mut self) {
        for q in [
            "MATCH (n) RETURN count(*)",
            "MATCH (x)-[r]->(f) RETURN x.id, f.id, r.since ORDER BY x.id, f.id",
            "MATCH (n:fn) WHERE n.loc > 0 RETURN n.id, n.loc ORDER BY n.id",
        ] {
            self.query(json!({"query": q}));
        }
    }
}

#[test]
fn a_kept_query_store_survives_diff_change_load_keep_recall_and_deferred_layouts() {
    let mut t = Twins::new(json!({"op": "import", "graph": graph(), "limit": 100, "scene": false}));
    ok(t.both(&json!({"op": "payload", "set": {"nodes": {"a": {"loc": 4}, "x": {"loc": 2}, "gone": {"loc": 1}}}})));
    t.queries();
    // diff: a whole new revision of the graph.
    let mut next = graph();
    next["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "y", "kind": "fn", "label": "y", "parentId": "pkg"}));
    next["edges"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "yb", "kind": "calls", "source": "y", "target": "b"}));
    ok(t.both(&json!({"op": "diff", "graph": next, "apply": true, "scene": false})));
    t.queries();
    // change: patch (changeNodes, changeEdges) and payload as one group.
    ok(t.both(&json!({"op": "change", "scene": false,
        "patch": {"changeNodes": [{"id": "y", "parentId": null}], "changeEdges": [{"id": "yb", "target": "a"}]},
        "payload": {"set": {"nodes": {"y": {"loc": 8}}}}})));
    t.queries();
    // keep, a change, recall.
    let mark = ok(t.both(&json!({"op": "keep", "scene": false})))["mark"].clone();
    ok(t.both(&json!({"op": "patch", "patch": {"removeNodes": ["y"]}, "scene": false})));
    t.queries();
    let recalled = t.both(&json!({"op": "recall", "mark": mark, "scene": false}));
    let _ = recalled;
    t.queries();
    // export and load into the same sessions (a restore), with and without the content.
    let snapshot = ok(t.kept.run_value(&json!({"op": "export"})))["snapshot"].clone();
    let content = ok(t.kept.run_value(&json!({"op": "content"})));
    ok(t.both(&json!({"op": "load", "snapshot": snapshot, "content": content, "scene": false})));
    t.queries();
    // A deferred layout (on demand) with pending patches, read by scene and details, then queried.
    ok(t.both(&json!({"op": "layoutMode", "mode": "onDemand"})));
    t.both(
        &json!({"op": "patch", "patch": {"nodes": [{"id": "z", "kind": "fn", "label": "z"}],
        "edges": [{"id": "zx", "kind": "calls", "source": "z", "target": "x"}]}, "scene": false}),
    );
    t.queries();
    t.both(&json!({"op": "scene"}));
    ok(t.both(&json!({"op": "details", "nodeId": "z"})));
    t.queries();
    ok(t.both(&json!({"op": "payload", "set": {"nodes": {"z": {"loc": 3}}}})));
    t.queries();
}

#[test]
fn a_kept_query_store_answers_demands_like_a_fresh_one() {
    let mut t = Twins::new(json!({"op": "import", "graph": graph(), "limit": 100, "scene": false}));
    ok(t.both(&json!({"op": "payload", "loaded": {}})));
    let q = "MATCH (x)-[r:calls]->(f:fn) WHERE f.loc > 10 RETURN x.id, f.id, r.since ORDER BY f.id";
    // Nothing loaded: a demand; the same one from both.
    let d = t.query(json!({"query": q}));
    assert_eq!(d["ok"], false, "{d}");
    t.both(
        &json!({"op": "payload", "set": {"nodes": {"a": {"loc": 120}, "b": {"loc": 7}},
        "edges": {"xa": {"since": 2024}, "ab": {"since": 2020}}},
        "loaded": {"columns": [{"on": "nodes", "key": "loc", "kinds": ["fn"]},
            {"on": "edges", "key": "since"}]}}),
    );
    let a = t.query(json!({"query": q}));
    assert_eq!(a["ok"], true, "{a}");
    // A patch adds a node and an edge: they are exceptions to the column marks, so they are demanded again.
    t.both(
        &json!({"op": "patch", "patch": {"nodes": [{"id": "y", "kind": "fn", "label": "y"}],
        "edges": [{"id": "yb", "kind": "calls", "source": "y", "target": "b"}]}, "scene": false}),
    );
    let d = t.query(json!({"query": q}));
    ok(t.both(&json!({"op": "payload", "set": {"nodes": {"y": {"loc": 50}}, "edges": {"yb": {"since": 1999}}},
        "loaded": {"rows": {"nodes": ["y"], "edges": ["yb"]}}})));
    let a = t.query(json!({"query": q}));
    assert_eq!(a["ok"], true, "{a} after {d}");
    t.query(json!({"query": "MATCH (n) RETURN count(*)"}));
}

#[test]
fn exists_and_pattern_predicates_run_through_the_operation() {
    let mut s = session();
    ok(s.run_value(
        &json!({"op": "payload", "set": {"nodes": {"b": {"loc": 7}, "a": {"loc": 120}}}}),
    ));
    // Functions nobody calls (`x`), functions that call something, an existence test over a property of the far node.
    let mut q = |text: &str| {
        let a = ok(s.run_value(&json!({"op": "query", "query": text})));
        a["rows"].clone()
    };
    assert_eq!(
        q("MATCH (n:fn) WHERE NOT (n)<-[:calls]-() RETURN n.label"),
        json!([["main"]])
    );
    assert_eq!(
        q("MATCH (n:fn) WHERE EXISTS { MATCH (n)-[:calls]->(m) WHERE m.loc < 10 } RETURN n.label"),
        json!([["parse"]])
    );
    // The unresolved edge `lost` is not there for a test either.
    assert_eq!(
        q("MATCH (n:fn) WHERE (n)-[:calls]->() RETURN n.label ORDER BY n.label"),
        json!([["main"], ["parse"]])
    );
}

/// #322: the seek, the label postings and the top-k sort of a kept store answer like a store built anew, after changes that
/// move ids, kinds and counts (the postings are part of the kept index and must not outlive a change).
#[test]
fn seeks_label_counts_and_top_k_of_a_kept_store_follow_every_change() {
    let mut t = Twins::new(json!({"op": "import", "graph": graph(), "limit": 100, "scene": false}));
    ok(t.both(&json!({"op": "payload", "set": {"nodes": {"a": {"loc": 4, "t": 1}, "b": {"loc": 4}, "x": {"loc": 9}}}})));
    let ask = |t: &mut Twins| {
        for id in ["a", "b", "x", "y", "pkg", "nope"] {
            for q in [
                "MATCH (n {id: $x}) RETURN n.id, n.kind, n.loc",
                "MATCH (n:fn {id: $x}) RETURN n.label",
                "MATCH (n:fn) WHERE n.id = $x RETURN n.label",
                "MATCH (n) WHERE $x = n.id AND n.loc > 3 RETURN n.id",
                "MATCH (n {id: $x})-[r]-(m) RETURN m.id, r.id ORDER BY m.id",
            ] {
                let a = t.query(json!({"query": q, "params": {"x": id}}));
                assert_eq!(a["ok"], true, "{a}");
            }
        }
        for q in [
            "MATCH (n) RETURN labels(n) AS l, count(*) AS c",
            "MATCH (n) RETURN n.kind AS k, count(n) AS c",
            "MATCH (n:fn) RETURN count(*)",
            "MATCH (n:ghost) RETURN count(*)",
            "MATCH (n) RETURN n.id ORDER BY n.loc, n.id DESC SKIP 1 LIMIT 2",
            "MATCH (n) RETURN n.id ORDER BY n.loc LIMIT 2",
            "MATCH (n) RETURN n.id ORDER BY n.loc DESC LIMIT 0",
        ] {
            let a = t.query(json!({"query": q}));
            assert_eq!(a["ok"], true, "{a}");
        }
    };
    ask(&mut t);
    // A node that repeats an id (the seek stands down and the scan finds both), a new kind, a changed kind, a removal.
    ok(t.both(&json!({"op": "patch", "scene": false, "patch": {"nodes": [{"id": "y", "kind": "fn", "label": "y"}]}})));
    ask(&mut t);
    ok(t.both(&json!({"op": "patch", "scene": false, "patch": {"changeNodes": [{"id": "y", "kind": "module"}]}})));
    ask(&mut t);
    ok(t.both(&json!({"op": "patch", "scene": false, "patch": {"removeNodes": ["a"]}})));
    ask(&mut t);
    ok(t.both(&json!({"op": "import", "graph": graph(), "limit": 100, "scene": false})));
    ask(&mut t);
}

#[test]
fn a_node_pattern_on_a_null_variable_drops_the_row() {
    let mut s = session();
    let mut q =
        |text: &str| ok(s.run_value(&json!({"op": "query", "query": text})))["rows"].clone();
    // `x` calls `a` only; `a` and `b` have no caller of their own, so `m` is null for the other rows.
    let head = "MATCH (n:fn) OPTIONAL MATCH (n)-[:calls]->(m) WITH n, m ";
    assert_eq!(q(&format!("{head}MATCH (m) RETURN count(*)")), json!([[2]]));
    assert_eq!(
        q(&format!("{head}MATCH (m) WHERE true RETURN count(*)")),
        json!([[2]])
    );
    assert_eq!(
        q(&format!("{head}MATCH (m), (k:package) RETURN count(*)")),
        json!([[2]])
    );
}

/// #416: the property seeks (equality, range, STARTS WITH, IN) and the ordered index page of a session charge what they read: the
/// steps of the run (`plan: true`) are a small multiple of the candidates, far below the node count, with the plain answer.
#[test]
fn the_seeks_and_the_ordered_page_of_a_session_charge_what_they_read() {
    let n = 600usize;
    let nodes: Vec<Value> = (0..n)
        .map(|i| json!({"id": format!("n{i}"), "kind": "fn", "label": format!("l{i}")}))
        .collect();
    let mut s = EngineSession::new();
    ok(s.run_value(&json!({"op": "import", "graph": {"nodes": nodes, "edges": []}, "limit": 1000, "scene": false})));
    let content: serde_json::Map<String, Value> = (0..n)
        .map(|i| {
            (
                format!("n{i}"),
                json!({"loc": i % 100, "tag": format!("t{}", i % 50)}),
            )
        })
        .collect();
    ok(s.run_value(&json!({"op": "payload", "set": {"nodes": content}})));
    let mut run = |q: &str| {
        let a = ok(s.run_value(&json!({"op": "query", "query": q, "plan": true})));
        (
            a["steps"].as_u64().unwrap(),
            a["rowCount"].as_u64().unwrap(),
        )
    };
    for (q, rows) in [
        ("MATCH (m {loc: 7}) RETURN m.id", 6),
        ("MATCH (m) WHERE m.loc = 7 RETURN m.id", 6),
        ("MATCH (m) WHERE m.loc >= 98 RETURN m.id", 12),
        ("MATCH (m) WHERE m.tag STARTS WITH 't4' RETURN m.id", 132),
        ("MATCH (m) WHERE m.loc IN [1, 2] RETURN m.id", 12),
        ("MATCH (m) RETURN m.id ORDER BY m.loc DESC LIMIT 3", 3),
        ("MATCH (m:fn) RETURN count(*)", 1),
        // #417: the store's edge count, not a scan of 600 nodes.
        ("MATCH ()-[r]->() RETURN count(*)", 1),
    ] {
        let (steps, count) = run(q);
        assert_eq!(count, rows, "{q}");
        // lookup + candidates + the operations after the seek (filter, projection), never the scan's 600 and more.
        assert!(steps <= 1 + 3 * rows + 4, "{q}: {steps} steps");
        if rows < 100 {
            assert!(steps < n as u64 / 4, "{q}: {steps} steps");
        }
    }
}

fn splitmix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// #314: random sequences of `patch` (additions, removals, `changeNodes`, `changeEdges`), `change`, applied `diff` and
/// `payload`, with deferred layouts and reads in between: a session that carries its query index over every patch answers
/// every query as its twin that builds the index afresh, byte for byte (the answers include the count of ignored content).
#[test]
fn a_carried_query_index_answers_like_a_fresh_one_after_random_changes() {
    const KINDS: [&str; 3] = ["fn", "type", "mod"];
    let queries = [
        "MATCH (n) RETURN n.kind AS k, count(*) AS c ORDER BY k",
        "MATCH (x)-[r]->(y) RETURN x.id, r.id, y.id ORDER BY r.id",
        "MATCH (x)-[r]-(y) RETURN x.id, y.id ORDER BY x.id, y.id, r.id LIMIT 200",
        "MATCH (n:fn) WHERE n.loc > 3 RETURN n.id, n.loc ORDER BY n.id",
        "MATCH (a {id: 'n3'})-[*1..3]->(b) RETURN count(DISTINCT b)",
    ];
    let mut carried_steps = 0;
    let mut steps = 0;
    for seed in 0..12u64 {
        let mut rng = 4000 + seed;
        let mut serial = 0usize;
        let nodes: Vec<Value> = (0..30)
            .map(|i| {
                let mut n = json!({"id": format!("n{i}"), "kind": KINDS[splitmix(&mut rng) as usize % 3], "label": format!("l{i}")});
                if i > 4 && i % 3 == 0 {
                    n["parentId"] = json!(format!("n{}", i % 5));
                }
                n
            })
            .collect();
        let edges: Vec<Value> = (0..60)
            .map(|e| {
                let a = splitmix(&mut rng) % 30;
                let b = splitmix(&mut rng) % 30;
                json!({"id": format!("e{e}"), "kind": if e % 2 == 0 {"calls"} else {"uses"}, "source": format!("n{a}"), "target": format!("n{b}")})
            })
            .collect();
        let mut t = Twins::new(
            json!({"op": "import", "graph": {"nodes": nodes, "edges": edges},
            "limit": 1000, "options": {"levelOfDetail": {"depth": 0}}, "scene": false}),
        );
        for step in 0..30 {
            let snapshot = ok(t.both(&json!({"op": "export"})))["snapshot"].clone();
            let source = &snapshot["sourceGraph"];
            let source = if source.is_null() {
                &snapshot["graph"]
            } else {
                source
            };
            let ids = |part: &str| -> Vec<String> {
                source[part]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|n| n["id"].as_str().unwrap().to_string())
                    .collect()
            };
            let (nids, eids) = (ids("nodes"), ids("edges"));
            serial += 1;
            let new_node = format!("x{serial}");
            let state = std::cell::Cell::new(rng);
            let roll = || {
                let mut s = state.get();
                let v = splitmix(&mut s);
                state.set(s);
                v
            };
            let pick = |v: &Vec<String>| v[roll() as usize % v.len()].clone();

            let request = match roll() % 9 {
                0 => {
                    json!({"op": "patch", "patch": {"nodes": [{"id": new_node, "kind": KINDS[serial % 3], "label": "x"}],
                    "edges": [{"id": format!("y{serial}"), "kind": "calls", "source": new_node, "target": pick(&nids)}]}})
                }
                1 if nids.len() > 6 => {
                    json!({"op": "patch", "patch": {"removeNodes": [pick(&nids)]}})
                }
                2 if eids.len() > 6 => {
                    json!({"op": "patch", "patch": {"removeEdges": [pick(&eids), pick(&eids)]}})
                }
                3 => {
                    json!({"op": "patch", "patch": {"changeNodes": [{"id": pick(&nids), "kind": KINDS[serial % 3]}]}})
                }
                4 if !eids.is_empty() => {
                    json!({"op": "patch", "patch": {"changeEdges": [{"id": pick(&eids), "target": pick(&nids)}]}})
                }
                5 => {
                    json!({"op": "change", "patch": {"nodes": [{"id": new_node, "kind": "fn", "label": "x"}]},
                    "payload": {"set": {"nodes": {new_node.clone(): {"loc": 9}, pick(&nids): {"loc": 5}}}}})
                }
                6 => {
                    let mut next = source.clone();
                    next["nodes"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"id": new_node, "kind": "type", "label": "x"}));
                    next["edges"].as_array_mut().unwrap().push(json!({"id": format!("d{serial}"), "kind": "uses", "source": new_node, "target": pick(&nids)}));
                    json!({"op": "diff", "graph": next, "apply": true})
                }
                7 => {
                    json!({"op": "payload", "set": {"nodes": {pick(&nids): {"loc": (roll() % 8) as i64},
                    format!("x{}", serial + 1): {"loc": 4}}, "edges": {pick(&eids): {"w": 1}}}})
                }
                _ => {
                    json!({"op": "layoutMode", "mode": if serial % 2 == 0 { "onDemand" } else { "immediate" }})
                }
            };
            rng = state.get();
            let mut request = request;
            request["scene"] = json!(false);
            t.both(&request);
            steps += 1;
            if t.kept.query_index_kept() {
                carried_steps += 1;
            }
            if step % 3 == 0 {
                t.both(&json!({"op": "scene"}));
            }
            for q in queries {
                t.query(json!({"query": q}));
            }
        }
        // The twin that keeps its index built it once and carried it over the patches; the other built it for every query.
        let stats = t.kept.query_index_stats();
        assert!(
            stats.carried > 5 && stats.builds * 3 < stats.carried + stats.builds,
            "{stats:?}"
        );
        assert_eq!(stats.dropped, 0, "{stats:?}");
    }
    assert!(steps > 300);
    // Most changes are carried (the first query of a session builds the index; some patches are refused).
    println!("index kept after {carried_steps} of {steps} steps");
    assert!(carried_steps * 10 > steps * 8, "{carried_steps} of {steps}");
}

/// #314: a `change` whose patch is applied and then undone because its payload is refused leaves the kept index describing
/// the graph that was put back (or rebuilt), never the patched one: queries after it and after a later patch equal a fresh one.
#[test]
fn a_change_whose_payload_is_refused_rolls_back_the_kept_index() {
    for mode in ["immediate", "onDemand"] {
        let mut t =
            Twins::new(json!({"op": "import", "graph": graph(), "limit": 100, "scene": false}));
        ok(t.both(&json!({"op": "layoutMode", "mode": mode})));
        ok(t.both(
            &json!({"op": "payload", "set": {"nodes": {"a": {"loc": 4}, "n1": {"loc": 2}}}}),
        ));
        t.queries();
        let refused = t.both(&json!({"op": "change", "scene": false,
            "patch": {"nodes": [{"id": "n1", "kind": "fn", "label": "n"}],
                      "edges": [{"id": "n1a", "kind": "calls", "source": "n1", "target": "a"}],
                      "removeNodes": ["b"]},
            "payload": {"set": {"nodes": {"a": {"label": "not allowed"}}}}}));
        assert_eq!(refused["ok"], false, "{refused}");
        t.queries();
        // Another patch that adds ids of the refused one, then a payload naming them, and the queries again.
        ok(t.both(&json!({"op": "patch", "scene": false,
            "patch": {"nodes": [{"id": "n1", "kind": "type", "label": "other"}], "removeEdges": ["xa"]}})));
        t.queries();
        ok(t.both(&json!({"op": "payload", "set": {"nodes": {"n1": {"loc": 8}}}})));
        t.queries();
    }
}

/// #353: a query asks the cancel flag every 1024 steps of the executor; a cancelled call answers `cancelled` and the session is
/// as it was.
#[test]
fn a_cancelled_query_stops_between_steps_and_changes_nothing() {
    use arqlet_runtime::guard::{self, CancelFlag};
    use std::sync::atomic::Ordering;
    let nodes: Vec<Value> = (0..400)
        .map(|i| json!({"id": format!("r{i}"), "kind": "n", "label": format!("r{i}")}))
        .collect();
    let edges: Vec<Value> = (0..400)
        .map(|i| json!({"id": format!("re{i}"), "kind": "calls", "source": format!("r{i}"), "target": format!("r{}", (i + 1) % 400)}))
        .collect();
    let mut s = EngineSession::new();
    ok(s.run_value(&json!({"op": "import", "graph": {"nodes": nodes, "edges": edges}, "limit": 1000, "scene": false})));
    let ask = json!({"op": "query", "query": "MATCH (a)-[*1..3]-(b) RETURN count(b) AS n"});
    let before = ok(s.run_value(&ask));
    let flag: CancelFlag = Default::default();
    flag.store(true, Ordering::Relaxed);
    let direct = guard::scope(Some(flag.clone()), || s.run_value(&ask));
    assert_eq!(direct["ok"], false, "{direct}");
    assert!(
        direct["error"].as_str().unwrap().ends_with("cancelled"),
        "{direct}"
    );
    let wrapped = guard::run_cancellable(Some(flag), || s.run(&ask.to_string()));
    assert_eq!(wrapped, guard::cancelled_answer().to_string());
    assert_eq!(s.run_value(&ask), before);
    // The same through a flag nobody set: the answer is the plain one.
    let quiet: CancelFlag = Default::default();
    assert_eq!(
        guard::run_cancellable(Some(quiet), || s.run(&ask.to_string())),
        before.to_string()
    );
}

/// #411: the plan as text, through the operation. `plan: true` adds it to a run, `EXPLAIN` (or `explain: true`) answers with
/// it and nothing else, and without either the answer has no `plan` and is as before.
#[test]
fn the_plan_is_asked_for_by_explain_or_plan_and_changes_nothing_else() {
    let mut s = session();
    ok(s.run_value(&json!({"op": "payload", "set": {"nodes": {
        "pkg": {"loc": 1, "tag": "t0"}, "a": {"loc": 2, "tag": "t1"},
        "b": {"loc": 3, "tag": "t1"}, "x": {"loc": 4, "tag": "u"}}}})));
    let ask = |s: &mut EngineSession, extra: Value| {
        let mut v = json!({"op": "query"});
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        s.run_value(&v)
    };
    let q = "MATCH (n) WHERE n.loc >= 3 RETURN n.id";
    let plain = ok(ask(&mut s, json!({"query": q})));
    assert!(
        plain.get("plan").is_none() && plain.get("explain").is_none(),
        "{plain}"
    );
    // `plan: true` runs the query and adds the text; the rest of the answer is the plain one.
    let with = ok(ask(&mut s, json!({"query": q, "plan": true})));
    let mut rest = with.clone();
    let text = rest.as_object_mut().unwrap().remove("plan").unwrap();
    // With the plan comes the count of steps of the run (deterministic): the same for the same query.
    let steps = rest.as_object_mut().unwrap().remove("steps").unwrap();
    assert!(steps.as_u64().unwrap() > 0, "{with}");
    assert_eq!(
        ok(ask(&mut s, json!({"query": q, "plan": true})))["steps"],
        steps
    );
    assert_eq!(rest, plain);
    assert!(
        text.as_str()
            .unwrap()
            .contains("range seek (loc >=, from WHERE)"),
        "{text}"
    );
    // `EXPLAIN` and `explain: true`: no rows, the same text.
    let explained = ok(ask(&mut s, json!({"query": format!("explain {q}")})));
    assert_eq!(explained["explain"], true);
    assert_eq!(explained["rowCount"], 0);
    assert_eq!(explained["rows"], json!([]));
    assert_eq!(explained["columns"], json!(["n.id"]));
    assert_eq!(explained["plan"], text);
    let flagged = ok(ask(&mut s, json!({"query": q, "explain": true})));
    assert_eq!(flagged["plan"], text);
    // The seeks and the ordered page that need the content's indexes.
    let plan = |s: &mut EngineSession, q: &str| {
        ok(ask(s, json!({"query": q, "explain": true})))["plan"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let cases = [
        (
            "MATCH (n {loc: 2}) RETURN n.id",
            "property-index seek (loc =)",
        ),
        (
            "MATCH (n) WHERE n.tag STARTS WITH 't' RETURN n.id",
            "STARTS WITH seek (tag, from WHERE)",
        ),
        (
            "MATCH (n) WHERE n.loc IN [1, 2] RETURN n.id",
            "property-index seek (loc IN, from WHERE)",
        ),
        (
            "MATCH (n) RETURN n.id ORDER BY n.loc DESC LIMIT 2",
            "OrderedIndexPage (loc DESC, skip 0, limit 2)",
        ),
        (
            "MATCH (n) RETURN n.id ORDER BY n.loc LIMIT 9",
            "when skip + limit is below the rows",
        ),
        (
            "MATCH (n) RETURN n.id ORDER BY n.loc, n.tag LIMIT 2",
            "top-k heap",
        ),
        ("MATCH (n:fn) RETURN count(*)", "LabelCounts (total)"),
        (
            "MATCH ()-[r]->() RETURN count(r)",
            "EdgeCount -> the store's number of edges",
        ),
        ("MATCH (n) RETURN n.id LIMIT 2", "first-k"),
        ("MATCH (n) RETURN n.id SKIP 1 LIMIT 2", "first-k"),
        (
            "MATCH (a {id: 'x'})-[*1..3]->(b) RETURN b.id LIMIT 2",
            "first-k",
        ),
        (
            "MATCH (n {id: 'a'})-[*1..4]->(m) RETURN count(DISTINCT m)",
            "breadth-first reach",
        ),
        (
            "MATCH (n {id: 'a'})-[r*1..4]->(m) RETURN r",
            "path walk (edge-unique DFS)",
        ),
    ];
    for (query, expected) in cases {
        let text = plan(&mut s, query);
        assert!(text.contains(expected), "{query}\n{text}");
    }
    // A wrong flag is a request error; a query that does not lower fails as ever; PROFILE is still not supported.
    for bad in [
        json!({"query": "MATCH (n) RETURN n", "plan": "yes"}),
        json!({"query": "EXPLAIN MATCH (n) CREATE (m)"}),
        json!({"query": "PROFILE MATCH (n) RETURN n"}),
    ] {
        let answer = ask(&mut s, bad.clone());
        assert_eq!(answer["ok"], false, "{bad}: {answer}");
    }
    // The stateless dispatch gives the same text.
    let snapshot = ok(s.run_value(&json!({"op": "export"})))["snapshot"].clone();
    let stateless: Value = serde_json::from_str(&arqlet_runtime::dispatch(
        &json!({"op": "query", "query": q, "explain": true, "snapshot": snapshot}).to_string(),
    ))
    .unwrap();
    assert_eq!(ok(stateless)["explain"], true);
}

/// shortestPath, allShortestPaths and path variables (#427) through the operation: a path is `{path: {nodes, relationships}}`,
/// the ids it names come back in `nodes` and `edges`, EXPLAIN names the operator, and a budget that is too small is a limit
/// error, not a cut list.
#[test]
fn paths_come_back_as_values_with_their_ids() {
    let mut s = session();
    let a = ok(s.run_value(&json!({
        "op": "query",
        "query": "MATCH p = shortestPath((x {id: 'x'})-[:calls*]->(b {id: 'b'})) RETURN p, length(p) AS l",
    })));
    assert_eq!(
        a["rows"],
        json!([[
            {"path": {
                "nodes": [{"node": "x"}, {"node": "a"}, {"node": "b"}],
                "relationships": [{"edge": "xa"}, {"edge": "ab"}],
            }},
            2
        ]])
    );
    assert_eq!(a["nodes"], json!(["x", "a", "b"]));
    assert_eq!(a["edges"], json!(["xa", "ab"]));
    // All shortest paths against the direction, with the functions.
    let all = ok(s.run_value(&json!({
        "op": "query",
        "query": "MATCH p = allShortestPaths((b {id: 'b'})<-[*]-(x {id: 'x'})) RETURN [n IN nodes(p) | n.id] AS ns, [r IN relationships(p) | r.id] AS rs",
    })));
    assert_eq!(all["rows"], json!([[["b", "a", "x"], ["ab", "xa"]]]));
}

#[test]
fn explain_and_the_budget_cover_the_path_operator() {
    let mut s = session();
    let q = "MATCH p = allShortestPaths((x {id: 'x'})-[*]->(b {id: 'b'})) RETURN p";
    let e = ok(s.run_value(&json!({"op": "query", "query": q, "explain": true})));
    assert!(
        e["plan"]
            .as_str()
            .unwrap()
            .contains("shortest path (breadth-first, parents"),
        "{e}"
    );
    let ran = ok(s.run_value(&json!({"op": "query", "query": q, "plan": true})));
    let steps = ran["steps"].as_u64().unwrap();
    assert!(steps > 0);
    let again = ok(s.run_value(&json!({"op": "query", "query": q, "plan": true})));
    assert_eq!(again["steps"], ran["steps"], "the steps are deterministic");
    let tiny = s.run_value(&json!({"op": "query", "query": q, "maxSteps": 2}));
    assert_eq!(tiny["ok"], false, "{tiny}");
    assert!(tiny["error"].as_str().unwrap().contains("limit"), "{tiny}");
    // The same budget the run needed gives the answer unchanged.
    let exact = ok(s.run_value(&json!({"op": "query", "query": q, "maxSteps": steps})));
    assert_eq!(exact["rows"], ran["rows"]);
}

/// #539: a pattern of one relationship that starts from nodes nobody anchors starts from the edges that the session's property
/// index on the relationship's key names: the plan says so, the steps are a small multiple of the candidates, and the rows (and
/// their order) are those of the scan (the same query with a condition no index serves).
#[test]
fn an_edge_pattern_of_a_session_starts_from_the_edge_seek() {
    let n = 600usize;
    let nodes: Vec<Value> = (0..n)
        .map(|i| json!({"id": format!("n{i}"), "kind": "fn", "label": format!("l{i}")}))
        .collect();
    let edges: Vec<Value> = (0..n)
        .map(|i| {
            json!({"id": format!("e{i}"), "kind": if i % 3 == 0 { "calls" } else { "uses" },
                "source": format!("n{i}"), "target": format!("n{}", (i * 7 + 1) % n)})
        })
        .collect();
    let mut s = EngineSession::new();
    ok(s.run_value(&json!({"op": "import", "graph": {"nodes": nodes, "edges": edges}, "limit": 1000, "scene": false})));
    let content: serde_json::Map<String, Value> = (0..n)
        .map(|i| {
            (
                format!("e{i}"),
                json!({"since": i % 100, "tag": format!("t{}", i % 50)}),
            )
        })
        .collect();
    ok(s.run_value(&json!({"op": "payload", "set": {"edges": content}})));
    let mut run = |q: &str| {
        let a = ok(s.run_value(&json!({"op": "query", "query": q, "plan": true})));
        (
            a["steps"].as_u64().unwrap(),
            a["rows"].clone(),
            a["plan"].as_str().unwrap().to_string(),
        )
    };
    // (seek query, the same rows by a condition that no index serves)
    for (seek, scan, rows) in [
        (
            "MATCH (a)-[r {since: 7}]->(b) RETURN a.id, r.id, b.id",
            "MATCH (a)-[r]->(b) WHERE r.since + 0 = 7 RETURN a.id, r.id, b.id",
            6,
        ),
        (
            "MATCH (a)<-[r:calls {since: 9}]-(b) RETURN a.id, r.id, b.id",
            "MATCH (a)<-[r:calls]-(b) WHERE r.since + 0 = 9 RETURN a.id, r.id, b.id",
            2,
        ),
        (
            "MATCH (a)-[r]-(b) WHERE r.since >= 98 RETURN a.id, r.id, b.id",
            "MATCH (a)-[r]-(b) WHERE r.since + 0 >= 98 RETURN a.id, r.id, b.id",
            24,
        ),
        (
            "MATCH (a)-[r]->(b) WHERE r.tag STARTS WITH 't4' RETURN a.id, r.id, b.id",
            "MATCH (a)-[r]->(b) WHERE left(r.tag, 2) = 't4' RETURN a.id, r.id, b.id",
            132,
        ),
        (
            "MATCH (a)-[r]->(b) WHERE r.since IN [1, 2] RETURN a.id, r.id, b.id",
            "MATCH (a)-[r]->(b) WHERE r.since + 0 IN [1, 2] RETURN a.id, r.id, b.id",
            12,
        ),
    ] {
        let (seek_steps, seek_rows, plan) = run(seek);
        let (scan_steps, scan_rows, scan_plan) = run(scan);
        assert_eq!(seek_rows, scan_rows, "{seek}");
        assert_eq!(seek_rows.as_array().unwrap().len(), rows, "{seek}");
        assert!(plan.contains("edge seek on"), "{seek}: {plan}");
        assert!(!scan_plan.contains("edge seek"), "{scan}: {scan_plan}");
        assert!(
            seek_steps * 3 < scan_steps,
            "{seek}: {seek_steps} steps against {scan_steps}"
        );
    }
}

/// #539: the property index of an edge key follows every change like the others: a kept store answers as a store built anew
/// after edges are added, removed, moved and given other values.
#[test]
fn edge_seeks_of_a_kept_store_follow_every_change() {
    let mut t = Twins::new(json!({"op": "import", "graph": graph(), "limit": 100, "scene": false}));
    ok(t.both(&json!({"op": "payload", "set": {"edges": {"xa": {"since": 2024, "w": 1}, "ab": {"since": 2020, "w": 1}, "ghost": {"since": 1}}}})));
    let ask = |t: &mut Twins| {
        for q in [
            "MATCH (a)-[r {since: 2024}]->(b) RETURN a.id, r.id, b.id",
            "MATCH (a)-[r {since: 2020}]-(b) RETURN a.id, r.id, b.id",
            "MATCH (a)-[r]->(b) WHERE r.since >= 2020 RETURN a.id, r.id, b.id",
            "MATCH (a)-[r]->(b) WHERE r.since < 2021 RETURN a.id, r.id, b.id",
            "MATCH (a)-[r {w: 1}]->(b) RETURN a.id, r.id, b.id",
            "MATCH (a)-[r {since: 'x'}]->(b) RETURN r.id",
            "MATCH (a)-[r {since: 1.5}]->(b) RETURN r.id",
        ] {
            let a = t.query(json!({"query": q}));
            assert_eq!(a["ok"], true, "{a}");
        }
    };
    ask(&mut t);
    ok(t.both(&json!({"op": "patch", "scene": false, "patch": {"edges": [{"id": "bx", "kind": "calls", "source": "b", "target": "x"}]}})));
    ok(t.both(&json!({"op": "payload", "set": {"edges": {"bx": {"since": 2024, "w": 2}}}})));
    ask(&mut t);
    ok(t.both(&json!({"op": "patch", "scene": false, "patch": {"removeEdges": ["xa"]}})));
    ask(&mut t);
    ok(t.both(&json!({"op": "payload", "set": {"edges": {"ab": {"since": 2025}}}})));
    ask(&mut t);
    // A value of another type in the column: no index, the scan answers.
    ok(t.both(&json!({"op": "payload", "set": {"edges": {"bx": {"since": "late"}}}})));
    ask(&mut t);
    ok(t.both(&json!({"op": "import", "graph": graph(), "limit": 100, "scene": false})));
    ask(&mut t);
}

/// #1185, form 1: `format: "mermaid"` adds a bounded flowchart of the graph part to the answer.
#[test]
fn format_mermaid_adds_a_flowchart_of_the_graph_part() {
    let mut s = session();
    let q = "MATCH (x)-[r:calls]->(f {id: 'a'}) RETURN x, r, f";
    let plain = ok(s.run_value(&json!({"op": "query", "query": q})));
    let mut with = ok(s.run_value(&json!({"op": "query", "query": q, "format": "mermaid"})));
    let mermaid = with.as_object_mut().unwrap().remove("mermaid").unwrap();
    assert_eq!(with, plain, "the rest of the answer is the default one");
    assert_eq!(
        mermaid,
        json!({
            "text": "flowchart LR\n  n1[\"main<br/>x\"]\n  n2[\"parse<br/>a\"]\n  n1 -->|\"calls\"| n2\n",
            "nodes": {"n1": "x", "n2": "a"},
            "edges": ["xa"],
            "shown": {"nodes": 2, "edges": 1},
            "total": {"nodes": 2, "edges": 1},
        })
    );
    // The stateless `dispatch` gives the same text.
    let snapshot = ok(s.run_value(&json!({"op": "export"})))["snapshot"].clone();
    let request = json!({"op": "query", "query": q, "format": "mermaid", "snapshot": snapshot});
    let stateless: Value =
        serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap();
    assert_eq!(stateless["mermaid"], mermaid, "{stateless}");
}

#[test]
fn format_mermaid_states_its_cut_and_refuses_a_table() {
    let mut s = session();
    let cut = ok(s.run_value(
        &json!({"op": "query", "query": "MATCH (a)-[r]->(b) RETURN r",
        "format": "mermaid", "maxNodes": 2}),
    ));
    assert_eq!(cut["mermaid"]["shown"], json!({"nodes": 2, "edges": 1}));
    assert_eq!(cut["mermaid"]["total"], json!({"nodes": 3, "edges": 2}));
    assert_eq!(cut["mermaid"]["cut"], json!(["maxNodes"]));
    let text = cut["mermaid"]["text"].as_str().unwrap();
    assert!(
        text.ends_with("  cut[\"Cut (maxNodes): shown 2 of 3 nodes, 1 of 2 relationships\"]\n"),
        "{text}"
    );
    for (request, error) in [
        (
            json!({"query": "MATCH (n) RETURN n.id", "format": "mermaid"}),
            "needs a node, relationship or path",
        ),
        (
            json!({"query": "MATCH (n) RETURN n", "format": "dot"}),
            "format must be \"mermaid\"",
        ),
        (
            json!({"query": "MATCH (n) RETURN n", "format": "mermaid", "maxNodes": 501}),
            "maxNodes must be a whole number from 1 to 500",
        ),
        (
            json!({"query": "MATCH (n) RETURN n", "format": "mermaid", "maxChars": 199}),
            "maxChars must be a whole number from 200 to 50000",
        ),
        (
            json!({"query": "EXPLAIN MATCH (n) RETURN n", "format": "mermaid"}),
            "EXPLAIN",
        ),
    ] {
        let mut request = request;
        request["op"] = json!("query");
        let answer = s.run_value(&request);
        assert_eq!(answer["ok"], false, "{request}: {answer}");
        assert!(
            answer["error"].as_str().unwrap().contains(error),
            "{answer}"
        );
    }
    // No rows: an empty diagram, not a refusal.
    let empty = ok(s.run_value(&json!({"op": "query", "format": "mermaid",
        "query": "MATCH (n {id: 'none'}) RETURN n.id"})));
    assert_eq!(empty["mermaid"]["text"], "flowchart LR\n");
}
