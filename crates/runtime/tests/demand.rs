//! #278: the demand protocol. A session that loads properties on demand (`payload` with `loaded`) answers `{ok: false,
//! demand}` where a query, `details` or `find` needs a property that is not loaded, and the same answers as with every
//! property loaded up front once it is. Only with the cargo feature `query`.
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
        ],
    })
}

/// All the properties the tests load, by node and edge.
fn all() -> Value {
    json!({
        "nodes": {
            "pkg": {"owner": "core"},
            "a": {"loc": 120, "owner": "p", "k": "loc"},
            "b": {"loc": 7, "owner": "q", "k": "owner"},
            "x": {"loc": 40, "k": "loc"},
        },
        "edges": {"xa": {"since": 2024}, "ab": {"since": 2020}},
    })
}

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], true, "{answer}");
    answer
}

fn import() -> EngineSession {
    let mut s = EngineSession::new();
    ok(s.run_value(&json!({"op": "import", "graph": graph(), "limit": 100, "scene": false})));
    s
}

/// A session that loads on demand: nothing loaded yet.
fn on_demand() -> EngineSession {
    let mut s = import();
    ok(s.run_value(&json!({"op": "payload", "loaded": {}})));
    s
}

/// A session with every property loaded up front, the way it always was.
fn complete() -> EngineSession {
    let mut s = import();
    ok(s.run_value(&json!({"op": "payload", "set": all()})));
    s
}

/// What a host does for a demand: loads the asked columns and rows from `all()` and says what it loaded.
fn serve(s: &mut EngineSession, demand: &Value) {
    let everything = all();
    let mut set = json!({"nodes": {}, "edges": {}});
    let mut loaded = json!({"columns": [], "rows": {"nodes": [], "edges": []}});
    for column in demand["columns"].as_array().unwrap() {
        let on = column["on"].as_str().unwrap();
        let key = column["key"].as_str().unwrap();
        let graph = graph();
        let elements = graph[on].as_array().unwrap();
        for e in elements {
            let wanted = match (column.get("ids"), column.get("kinds")) {
                (Some(ids), _) => ids.as_array().unwrap().contains(&e["id"]),
                (None, Some(kinds)) => kinds.as_array().unwrap().contains(&e["kind"]),
                (None, None) => true,
            };
            let id = e["id"].as_str().unwrap();
            if wanted {
                if let Some(v) = everything[on][id].get(key) {
                    set[on][id][key] = v.clone();
                }
            }
        }
        loaded["columns"]
            .as_array_mut()
            .unwrap()
            .push(column.clone());
    }
    for on in ["nodes", "edges"] {
        for id in demand["rows"][on].as_array().unwrap() {
            let id = id.as_str().unwrap();
            if let Some(p) = everything[on].get(id) {
                set[on][id] = p.clone();
            }
            loaded["rows"][on].as_array_mut().unwrap().push(json!(id));
        }
    }
    ok(s.run_value(&json!({"op": "payload", "set": set, "loaded": loaded})));
}

/// Runs the query, serving every demand, and returns the answer and the demands met on the way.
fn answer(s: &mut EngineSession, request: Value) -> (Value, Vec<Value>) {
    let mut demands = Vec::new();
    let mut request = request;
    request["op"] = json!("query");
    for _ in 0..8 {
        let a = s.run_value(&request);
        match a.get("demand") {
            Some(d) => {
                assert_eq!(a["ok"], false);
                request["round"] = d["round"].clone();
                demands.push(d.clone());
                serve(s, d);
            }
            None => return (a, demands),
        }
    }
    panic!("no answer after 8 rounds");
}

const Q: &str = "MATCH (f:fn) WHERE f.loc > 10 RETURN f.label, f.owner ORDER BY f.label";

#[test]
fn a_property_that_is_not_loaded_is_demanded_with_its_kinds_never_read_as_null() {
    let mut s = on_demand();
    let a = s.run_value(&json!({"op": "query", "query": Q}));
    assert_eq!(a["ok"], false, "{a}");
    assert!(a.get("rows").is_none(), "no rows from unloaded values: {a}");
    // Few elements: listed by id. `f.label` is the model's own key and is never asked for.
    assert_eq!(
        a["demand"],
        json!({"columns": [
            {"on": "nodes", "key": "loc", "ids": ["a", "b", "x"]},
            {"on": "nodes", "key": "owner", "ids": ["a", "b", "x"]},
        ], "rows": {"nodes": [], "edges": []}, "round": 1})
    );
    assert_eq!(a["demandSize"], 6);
    // Beyond `maxDemandIds` the kinds are named instead (the host loads the column for them).
    let a = s.run_value(&json!({"op": "query", "query": Q, "maxDemandIds": 2}));
    assert_eq!(
        a["demand"]["columns"][0],
        json!({"on": "nodes", "key": "loc", "kinds": ["fn"]})
    );
    // An edge's key: its type.
    let a = s.run_value(
        &json!({"op": "query", "query": "MATCH ()-[r:calls]->() RETURN r.since", "maxDemandIds": 1}),
    );
    assert_eq!(
        a["demand"]["columns"],
        json!([{"on": "edges", "key": "since", "kinds": ["calls"]}])
    );
}

#[test]
fn properties_arriving_in_steps_give_the_same_answers_as_all_loaded_up_front() {
    let queries = [
        json!({"query": Q}),
        json!({"query": "MATCH (x)-[r:calls]->(f:fn) WHERE r.since > 2021 RETURN x.label, f.label, r.since"}),
        json!({"query": "MATCH (n) RETURN n.owner, count(*) AS c ORDER BY n.owner"}),
        json!({"query": "MATCH (f:fn {owner: 'q'}) RETURN f.label"}),
        json!({"query": "MATCH (f:fn) RETURN f[$k] AS v ORDER BY f.label", "params": {"k": "loc"}}),
        // A computed key: the keys are not known up front.
        json!({"query": "MATCH (f:fn) WHERE f.k IS NOT NULL RETURN f.label, f[f.k] AS v ORDER BY f.label"}),
    ];
    for request in queries {
        let mut up_front = complete();
        let mut stepped = on_demand();
        let mut want = request.clone();
        want["op"] = json!("query");
        let want = ok(up_front.run_value(&want));
        let (got, demands) = answer(&mut stepped, request.clone());
        assert!(!demands.is_empty(), "{request} demanded nothing");
        // The same answer, byte for byte, but for the revision of the content: it counts the loads.
        let strip = |mut a: Value| {
            a.as_object_mut().unwrap().remove("contentRevision");
            a.as_object_mut().unwrap().remove("ignoredContent");
            a
        };
        assert_eq!(strip(got), strip(want), "{request}");
    }
}

#[test]
fn a_computed_key_demands_rows_after_the_keys_it_depends_on_in_a_second_round() {
    let mut s = on_demand();
    let request = json!({"query": "MATCH (f:fn) WHERE f.k IS NOT NULL RETURN f.label, f[f.k] AS v ORDER BY f.label"});
    let (got, demands) = answer(&mut s, request);
    assert_eq!(demands.len(), 2, "{demands:?}");
    // Round 1: the key `k` the query names. Round 2: every property of the elements the computed key was read on.
    assert_eq!(demands[0]["round"], 1);
    assert_eq!(demands[0]["columns"][0]["key"], "k");
    assert!(demands[0]["rows"]["nodes"].as_array().unwrap().is_empty());
    assert_eq!(demands[1]["round"], 2);
    assert_eq!(demands[1]["columns"], json!([]));
    assert_eq!(demands[1]["rows"]["nodes"], json!(["a", "b", "x"]));
    assert_eq!(
        got["rows"],
        json!([["main", 40], ["parse", 120], ["render", "q"]])
    );
}

#[test]
fn a_demand_larger_than_the_limit_is_refused_with_its_size() {
    let mut s = on_demand();
    let a = s.run_value(&json!({"op": "query", "query": Q, "maxDemand": 5}));
    assert_eq!(a["ok"], false);
    assert!(a.get("demand").is_none(), "{a}");
    assert_eq!(a["demandSize"], 6);
    assert_eq!(a["maxDemand"], 5);
    assert!(a["error"].as_str().unwrap().contains("6 cells"), "{a}");
    // The host may raise it per request.
    let a = s.run_value(&json!({"op": "query", "query": Q, "maxDemand": 6}));
    assert!(a.get("demand").is_some(), "{a}");
}

#[test]
fn a_key_loaded_as_absent_reads_null_and_a_released_key_is_demanded_again() {
    let mut s = on_demand();
    let q = "MATCH (n) RETURN n.id, n.loc ORDER BY n.id";
    let (first, demands) = answer(&mut s, json!({"query": q}));
    assert_eq!(demands.len(), 1);
    // `pkg` has no `loc`: loaded as absent, read as null.
    assert_eq!(
        first["rows"],
        json!([["a", 120], ["b", 7], ["pkg", null], ["x", 40]])
    );
    // No further demand while it is loaded.
    let again = s.run_value(&json!({"op": "query", "query": q}));
    assert_eq!(again["ok"], true);
    // Released by key: demanded again, and the other keys are untouched.
    ok(s.run_value(&json!({"op": "release", "parts": ["content"], "keys": ["loc"]})));
    let a = s.run_value(&json!({"op": "query", "query": q}));
    assert_eq!(a["ok"], false, "{a}");
    assert_eq!(a["demand"]["columns"][0]["key"], "loc");
    // Released whole: tracking stays, nothing is loaded.
    let (_, _) = answer(&mut s, json!({"query": q}));
    ok(s.run_value(&json!({"op": "release", "parts": ["content"]})));
    let a = s.run_value(&json!({"op": "query", "query": q}));
    assert_eq!(a["ok"], false, "{a}");
    assert_eq!(a["demand"]["round"], 1);
}

#[test]
fn a_new_element_is_demanded_after_a_patch_and_an_import_ends_the_tracking() {
    let mut s = on_demand();
    let q = "MATCH (f:fn) RETURN f.id, f.loc ORDER BY f.id";
    let (_, demands) = answer(&mut s, json!({"query": q, "maxDemandIds": 1}));
    assert_eq!(demands[0]["columns"][0]["kinds"], json!(["fn"]));
    ok(s.run_value(&json!({"op": "query", "query": q})));
    // A node of the kind the whole-kind load covered is new: only it is missing.
    ok(s.run_value(&json!({"op": "patch", "patch": {
        "nodes": [{"id": "n", "kind": "fn", "label": "new"}]}, "scene": false})));
    let a = s.run_value(&json!({"op": "query", "query": q}));
    assert_eq!(a["demand"]["columns"][0]["ids"], json!(["n"]), "{a}");
    // A new import is a new graph: the content and its marks start over, as before (complete and empty).
    ok(s.run_value(&json!({"op": "import", "graph": graph(), "limit": 100, "scene": false})));
    let a = ok(s.run_value(&json!({"op": "query", "query": q})));
    assert_eq!(a["rows"][0], json!(["a", null]));
}

#[test]
fn without_marks_the_answers_are_those_of_today_and_complete_ends_the_tracking() {
    // A session that never said `loaded` never demands: a key an element lacks reads null.
    let mut s = complete();
    let a = ok(s.run_value(
        &json!({"op": "query", "query": "MATCH (n) RETURN n.id, n.nothing ORDER BY n.id"}),
    ));
    assert_eq!(a["rows"][0], json!(["a", null]));
    assert!(a.get("demand").is_none());
    // `complete: true` hands a session back to that state.
    let mut s = on_demand();
    assert_eq!(
        s.run_value(&json!({"op": "query", "query": Q}))["ok"],
        false
    );
    ok(s.run_value(&json!({"op": "payload", "loaded": {"complete": true}})));
    ok(s.run_value(&json!({"op": "query", "query": Q})));
}

#[test]
fn the_content_answer_carries_the_marks_only_for_a_tracking_session() {
    let mut s = complete();
    assert!(s
        .run_value(&json!({"op": "content"}))
        .get("loaded")
        .is_none());
    let mut s = on_demand();
    let (_, _) = answer(&mut s, json!({"query": Q, "maxDemandIds": 1}));
    let content = ok(s.run_value(&json!({"op": "content"})));
    assert!(content["loaded"]["columns"].as_array().unwrap().len() >= 2);
    // A recycled engine takes the content over with its marks and demands nothing more.
    let snapshot = ok(s.run_value(&json!({"op": "export"})))["snapshot"].clone();
    let mut t = EngineSession::new();
    ok(t.run_value(
        &json!({"op": "load", "snapshot": snapshot, "content": content, "scene": false}),
    ));
    ok(t.run_value(&json!({"op": "query", "query": Q})));
}

#[test]
fn details_and_find_by_key_demand_in_the_same_shape() {
    let mut s = on_demand();
    let a = s.run_value(&json!({"op": "details", "nodeId": "a"}));
    assert_eq!(a["ok"], false);
    assert_eq!(
        a["demand"],
        json!({"columns": [], "rows": {"nodes": ["a"], "edges": []}, "round": 1})
    );
    let a = s.run_value(&json!({"op": "details", "edgeId": "xa", "round": 3}));
    assert_eq!(a["demand"]["rows"], json!({"nodes": [], "edges": ["xa"]}));
    assert_eq!(a["demand"]["round"], 4);
    serve(
        &mut s,
        &json!({"columns": [], "rows": {"nodes": ["a"], "edges": []}}),
    );
    let a = ok(s.run_value(&json!({"op": "details", "nodeId": "a"})));
    assert_eq!(a["node"]["properties"]["loc"], 120);

    let a = s.run_value(&json!({"op": "find", "query": "p", "key": "owner", "nodeKinds": ["fn"]}));
    assert_eq!(a["ok"], false);
    // `a` is row loaded, so its `owner` is known; `b` and `x` are missing.
    assert_eq!(
        a["demand"]["columns"],
        json!([{"on": "nodes", "key": "owner", "ids": ["b", "x"]}])
    );
    let a = s.run_value(&json!({"op": "find", "query": "p", "key": "owner", "maxDemandIds": 1}));
    assert_eq!(
        a["demand"]["columns"][0],
        json!({"on": "nodes", "key": "owner"})
    );
    let a = s.run_value(&json!({"op": "find", "query": "p", "key": "owner", "maxDemand": 1}));
    assert_eq!(a["demandSize"], 3);
    assert!(a.get("demand").is_none());
}
