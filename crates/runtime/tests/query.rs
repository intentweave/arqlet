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
        assert!(!s.query_index_kept(), "step {}: {}", i + 1, change["op"]);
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
