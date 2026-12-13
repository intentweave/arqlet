//! ADR 0049 section 3 (provisional): the display fields of a lens. A request names `fields` per kind for nodes and for edges
//! (`{nodes: {kind: [key]}, edges: {kind: [key]}}`); the scene of the answer carries `fields: {values, missing}` on the nodes and
//! routes of those kinds. A field that is not loaded is listed in `missing` and demanded (`demand`, the payload's shape) until the
//! host loaded it; it is never an empty value. Loading respects the payload budget. Without `fields` nothing changes. The expected
//! values come from the table the host serves from, not from the engine.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn call(request: Value) -> Value {
    serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string())).unwrap()
}

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], true, "{answer}");
    answer
}

fn graph() -> Value {
    let node = |id: &str, kind: &str| json!({"id": id, "kind": kind, "label": id});
    let edge = |id: &str, kind: &str, s: &str, t: &str| json!({"id": id, "kind": kind, "source": s, "target": t});
    json!({
        "nodes": [node("a", "fn"), node("b", "fn"), node("c", "svc"), node("d", "svc"), node("e", "db")],
        "edges": [edge("ab", "calls", "a", "b"), edge("ba", "calls", "b", "a"), edge("bc", "calls", "b", "c"),
                  edge("cd", "uses", "c", "d"), edge("cc", "calls", "c", "c"), edge("de", "uses", "d", "e")],
    })
}

/// What the store holds. `d` has no `owner` (known to be absent once the host says it loaded it).
fn store() -> Value {
    json!({
        "nodes": {"a": {"loc": 10, "owner": "alpha"}, "b": {"loc": 20, "owner": "beta"}, "c": {"loc": 30, "owner": "gamma"},
                  "d": {"loc": 40}, "e": {"owner": "epsilon"}},
        "edges": {"ab": {"since": 2019}, "ba": {"since": 2020}, "bc": {"since": 2021}, "cd": {"since": 2022, "note": "x"},
                  "cc": {"since": 2023}, "de": {"since": 2025}},
    })
}

fn fields() -> Value {
    json!({"nodes": {"fn": ["loc"], "svc": ["loc", "owner"]}, "edges": {"calls": ["since"]}})
}

fn open(budget: Option<u64>, extra: Value) -> (EngineSession, Value) {
    let mut s = EngineSession::default();
    let mut blocks: Vec<Value> = Vec::new();
    for round in 0..20 {
        let mut request = json!({"op": "openScope", "open": true, "revision": 7, "blocks": blocks, "round": round,
            "scope": {"kind": "neighbourhood", "anchors": ["a"], "hops": 5}});
        if let Some(b) = budget {
            request["payloadBudget"] = json!(b);
        }
        for (k, v) in extra.as_object().into_iter().flatten() {
            request[k] = v.clone();
        }
        let answer = s.run_value(&request);
        if answer["error"] == "demand" {
            let loaded = call(
                json!({"op": "referenceBlocks", "graph": graph(), "revision": 7,
                "demands": answer["demand"]["blocks"]}),
            );
            blocks.extend(ok(loaded)["blocks"].as_array().unwrap().iter().cloned());
            continue;
        }
        return (s, answer);
    }
    panic!("the scope never opened");
}

/// What a host does for a demand: loads the asked columns and rows from the store and says what it loaded.
fn serve(s: &mut EngineSession, demand: &Value) {
    let everything = store();
    let mut set = json!({"nodes": {}, "edges": {}});
    let mut loaded = json!({"columns": [], "rows": {"nodes": [], "edges": []}});
    let g = graph();
    for column in demand["columns"].as_array().unwrap() {
        let on = column["on"].as_str().unwrap();
        let key = column["key"].as_str().unwrap();
        for e in g[on].as_array().unwrap() {
            let wanted = match (column.get("ids"), column.get("kinds")) {
                (Some(ids), _) => ids.as_array().unwrap().contains(&e["id"]),
                (None, Some(kinds)) => kinds.as_array().unwrap().contains(&e["kind"]),
                (None, None) => true,
            };
            let id = e["id"].as_str().unwrap();
            if let (true, Some(v)) = (wanted, everything[on][id].get(key)) {
                set[on][id][key] = v.clone();
            }
        }
        loaded["columns"]
            .as_array_mut()
            .unwrap()
            .push(column.clone());
    }
    ok(s.run_value(&json!({"op": "payload", "set": set, "loaded": loaded})));
}

/// Asks for the scene with the fields until nothing is demanded; the answers in order.
fn scene_loop(s: &mut EngineSession, fields: Value) -> Vec<Value> {
    let mut answers = Vec::new();
    let mut request = json!({"op": "scene", "fields": fields});
    for _ in 0..6 {
        let a = ok(s.run_value(&request));
        let demand = a.get("demand").cloned();
        answers.push(a);
        match demand {
            Some(d) => {
                request["round"] = d["round"].clone();
                serve(s, &d);
            }
            None => return answers,
        }
    }
    panic!("still demanding after 6 rounds");
}

/// The expected `fields` of one element from the store: the keys the lens names for its kind, null where the store has none.
fn expected(on: &str, id: &str, keys: &[Value]) -> Value {
    let mut values = serde_json::Map::new();
    for k in keys {
        let k = k.as_str().unwrap();
        values.insert(
            k.to_string(),
            store()[on][id].get(k).cloned().unwrap_or(Value::Null),
        );
    }
    json!({"values": values, "missing": []})
}

fn check_scene(scene: &Value, f: &Value, loaded: bool) {
    let none = json!({});
    for (part, on, names) in [("nodes", "nodes", "nodes"), ("routes", "edges", "edges")] {
        let elements = scene[part].as_array().unwrap();
        assert!(!elements.is_empty());
        for e in elements {
            let kind = e["kind"].as_str().unwrap();
            let id = e["id"].as_str().unwrap();
            match f[names].get(kind) {
                None => assert!(e.get("fields").is_none(), "{e}"),
                Some(keys) if loaded => {
                    assert_eq!(
                        e["fields"],
                        expected(on, id, keys.as_array().unwrap()),
                        "{e}"
                    )
                }
                Some(keys) => {
                    assert_eq!(e["fields"], json!({"values": none, "missing": keys}), "{e}")
                }
            }
        }
    }
}

#[test]
fn unloaded_fields_are_missing_and_demanded_then_loaded() {
    let (mut s, answer) = open(Some(1 << 30), json!({"fields": fields()}));
    let answer = ok(answer);
    check_scene(&answer["scene"], &fields(), false);
    // The answer demands exactly what it marked missing, in the payload's shape.
    let columns = answer["demand"]["columns"].as_array().unwrap();
    let column = |on: &str, k: &str| {
        columns
            .iter()
            .find(|c| c["on"] == on && c["key"] == k)
            .cloned()
    };
    assert_eq!(
        column("nodes", "loc").unwrap()["ids"],
        json!(["a", "b", "c", "d"])
    );
    assert_eq!(column("nodes", "owner").unwrap()["ids"], json!(["c", "d"]));
    assert_eq!(
        column("edges", "since").unwrap()["ids"],
        json!(["ab", "ba", "bc", "cc"])
    );
    assert_eq!(columns.len(), 3);
    // The round comes back incremented, as in every demand.
    let round = answer["demand"]["round"].as_u64().unwrap();
    assert!(round >= 1);
    // Another request before the host loaded anything: still missing, still demanded, never empty.
    let again = ok(s.run_value(&json!({"op": "scene", "fields": fields(), "round": round})));
    check_scene(&again["scene"], &fields(), false);
    assert_eq!(again["demand"]["columns"], answer["demand"]["columns"]);
    assert_eq!(again["demand"]["round"], round + 1);
    // The host loads; the next answer carries the values from the store (absent ones as null) and no demand.
    serve(&mut s, &answer["demand"]);
    let loaded = scene_loop(&mut s, fields());
    let last = loaded.last().unwrap();
    assert!(last.get("demand").is_none(), "{last}");
    check_scene(&last["scene"], &fields(), true);
}

#[test]
fn without_fields_every_answer_is_the_same() {
    let (mut plain, a) = open(Some(1 << 30), json!({}));
    let (mut with, b) = open(Some(1 << 30), json!({"fields": fields()}));
    let strip = |mut v: Value| {
        for part in ["nodes", "routes"] {
            for e in v["scene"][part].as_array_mut().unwrap() {
                e.as_object_mut().unwrap().remove("fields");
            }
        }
        v.as_object_mut().unwrap().remove("demand");
        v.as_object_mut().unwrap().remove("demandSize");
        v
    };
    assert_eq!(ok(a.clone()), strip(ok(b)));
    assert!(a.get("demand").is_none() && a["scene"]["nodes"][0].get("fields").is_none());
    let x = ok(plain.run_value(&json!({"op": "scene"})));
    let y = ok(with.run_value(&json!({"op": "scene"})));
    assert_eq!(x, y);
}

#[test]
fn the_budget_holds_while_fields_load() {
    let (mut s, first) = open(Some(1 << 30), json!({"fields": fields()}));
    serve(&mut s, &first["demand"]);
    let wide = ok(s.run_value(&json!({"op": "memory"})))["payload"]["bytes"]
        .as_u64()
        .unwrap();
    let budget = wide / 3;
    let (mut s, first) = open(Some(budget), json!({"fields": fields()}));
    serve(&mut s, &first["demand"]);
    let answers = scene_loop(&mut s, fields());
    // The answer that reads them all still carries every value, and the payload is within the budget right after it.
    check_scene(&answers.last().unwrap()["scene"], &fields(), true);
    let payload = ok(s.run_value(&json!({"op": "memory"})))["payload"].clone();
    assert!(payload["bytes"].as_u64().unwrap() <= budget, "{payload}");
    let evicted = &payload["evicted"];
    assert!(evicted["nodes"].as_u64().unwrap() + evicted["edges"].as_u64().unwrap() > 0);
    // What was evicted is missing again and demanded again, not empty.
    let next = ok(s.run_value(&json!({"op": "scene", "fields": fields()})));
    assert!(next.get("demand").is_some(), "{next}");
    let missing: usize = ["nodes", "routes"]
        .iter()
        .flat_map(|p| next["scene"][p].as_array().unwrap())
        .map(|e| e["fields"]["missing"].as_array().map_or(0, Vec::len))
        .sum();
    assert!(missing > 0);
}

#[test]
fn too_large_a_demand_is_refused_and_the_fields_stay_missing() {
    let (_s, answer) = open(Some(1 << 30), json!({"fields": fields(), "maxDemand": 3}));
    let answer = ok(answer);
    assert!(answer.get("demand").is_none(), "{answer}");
    assert_eq!(answer["maxDemand"], 3);
    assert!(answer["demandSize"].as_u64().unwrap() > 3);
    check_scene(&answer["scene"], &fields(), false);
}

#[test]
fn a_whole_graph_session_reads_its_content_directly() {
    let mut s = EngineSession::default();
    ok(s.run_value(&json!({"op": "import", "graph": graph(), "limit": 100, "scene": false})));
    ok(s.run_value(&json!({"op": "payload", "set": store()})));
    let a = ok(s.run_value(&json!({"op": "scene", "fields": fields()})));
    assert!(a.get("demand").is_none());
    check_scene(&a["scene"], &fields(), true);
}

#[test]
fn a_malformed_field_list_is_refused_before_anything_changes() {
    let bad = [
        json!({"nodes": ["loc"]}),
        json!({"nodes": {"fn": "loc"}}),
        json!({"nodes": {"fn": [1]}}),
        json!({"nodes": {"fn": []}}),
        json!({"rows": {}}),
        json!("loc"),
    ];
    for fields in bad {
        let mut s = EngineSession::default();
        let a =
            s.run_value(&json!({"op": "import", "graph": graph(), "limit": 100, "fields": fields}));
        assert_eq!(a["ok"], false, "{fields}: {a}");
        assert!(a["error"].as_str().unwrap().contains("fields"), "{a}");
        // Nothing was imported.
        assert_eq!(s.run_value(&json!({"op": "scene"}))["ok"], false);
    }
}

#[test]
fn a_malformed_demand_limit_is_refused_before_anything_changes() {
    for extra in [json!({"maxDemand": "x"}), json!({"round": -1})] {
        let mut s = EngineSession::default();
        let mut request =
            json!({"op": "import", "graph": graph(), "limit": 100, "fields": fields()});
        for (k, v) in extra.as_object().unwrap() {
            request[k] = v.clone();
        }
        let a = s.run_value(&request);
        assert_eq!(a["ok"], false, "{extra}: {a}");
        assert_eq!(
            s.run_value(&json!({"op": "scene"}))["ok"],
            false,
            "nothing was imported"
        );
    }
}
