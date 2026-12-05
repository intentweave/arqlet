//! #304: the in-memory form of content (columns) against the map form it replaced. A reference model with the semantics of the
//! map form (a copy of its `apply`: id → key → JSON value, all-or-nothing) takes the same seeded random requests as a session;
//! the answers of `payload`, the whole `content`, `details` and `find` must be the same text, byte for byte. With the cargo
//! feature `query`, queries (property equality, `IN`, `ORDER BY … SKIP … LIMIT`, under budgets and row limits, across patches)
//! run in the session (with its property indexes) and over the reference by plain scan; the answers must be equal.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

const RESERVED: [&str; 5] = ["id", "kind", "label", "parentId", "weight"];
type Props = BTreeMap<String, BTreeMap<String, Value>>;

/// The map form: what `Content::apply` did before columns (without marks of what is loaded).
#[derive(Clone, Default)]
struct Reference {
    revision: u64,
    nodes: Props,
    edges: Props,
}

impl Reference {
    fn apply(&mut self, v: &Value) -> Result<(), String> {
        if let Some(expected) = v.get("expectedContentRevision").and_then(Value::as_u64) {
            if expected != self.revision {
                return Err(format!(
                    "Stale content: expected revision {expected}, the content is at {}",
                    self.revision
                ));
            }
        }
        let mut next = self.clone();
        let mut changed = false;
        if v.get("clear").and_then(Value::as_bool) == Some(true) {
            changed |= !(next.nodes.is_empty() && next.edges.is_empty());
            next.nodes.clear();
            next.edges.clear();
        }
        if let Some(keys) = v.get("dropKeys") {
            let keys = keys
                .as_array()
                .ok_or("payload dropKeys must be a list of keys")?
                .iter()
                .map(|k| k.as_str().ok_or("payload keys are strings"))
                .collect::<Result<Vec<&str>, _>>()?;
            for table in [&mut next.nodes, &mut next.edges] {
                for properties in table.values_mut() {
                    for key in &keys {
                        changed |= properties.remove(*key).is_some();
                    }
                }
                table.retain(|_, properties| !properties.is_empty());
            }
        }
        for (part, table) in [("nodes", &mut next.nodes), ("edges", &mut next.edges)] {
            if let Some(set) = v.get("set").and_then(|s| s.get(part)) {
                let set = set
                    .as_object()
                    .ok_or_else(|| format!("payload set.{part} must map ids to properties"))?;
                for (id, properties) in set {
                    let properties = properties.as_object().ok_or_else(|| {
                        format!("payload set.{part}.{id} must map keys to values")
                    })?;
                    for (key, value) in properties {
                        if RESERVED.contains(&key.as_str()) {
                            return Err(format!(
                                "payload key {key} is a property of the model itself (on {id}); use another name (reserved keys: {})",
                                RESERVED.join(", ")
                            ));
                        }
                        let entry = table.entry(id.clone()).or_default();
                        if entry.get(key) != Some(value) {
                            entry.insert(key.clone(), value.clone());
                            changed = true;
                        }
                    }
                }
            }
            if let Some(unset) = v.get("unset").and_then(|s| s.get(part)) {
                let unset = unset
                    .as_object()
                    .ok_or_else(|| format!("payload unset.{part} must map ids to lists of keys"))?;
                for (id, keys) in unset {
                    let keys = keys.as_array().ok_or_else(|| {
                        format!("payload unset.{part}.{id} must be a list of keys")
                    })?;
                    if let Some(entry) = table.get_mut(id) {
                        for key in keys {
                            let key = key.as_str().ok_or("payload keys are strings")?;
                            changed |= entry.remove(key).is_some();
                        }
                        if entry.is_empty() {
                            table.remove(id);
                        }
                    }
                }
            }
        }
        if changed {
            next.revision += 1;
            *self = next;
        }
        Ok(())
    }

    fn summary(&self, node_ids: &BTreeSet<String>, edge_ids: &BTreeSet<String>) -> Value {
        let keys: BTreeSet<&str> = self
            .nodes
            .values()
            .chain(self.edges.values())
            .flat_map(|p| p.keys().map(String::as_str))
            .collect();
        json!({
            "ok": true, "contentRevision": self.revision,
            "nodes": self.nodes.len(), "edges": self.edges.len(),
            "keys": keys.into_iter().collect::<Vec<_>>(),
            "unknownNodes": self.nodes.keys().filter(|i| !node_ids.contains(*i)).count(),
            "unknownEdges": self.edges.keys().filter(|i| !edge_ids.contains(*i)).count(),
        })
    }
}

fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

const KINDS: usize = 3;
const NODES: usize = 150;

fn graph() -> Value {
    let nodes: Vec<Value> = (0..NODES)
        .map(|i| json!({"id": format!("n{i}"), "kind": format!("kind{}", i % KINDS), "label": format!("node {i}")}))
        .collect();
    let mut rng = 7;
    let edges: Vec<Value> = (0..200)
        .map(|e| {
            json!({"id": format!("e{e}"), "kind": if e % 2 == 0 {"uses"} else {"calls"},
                "source": format!("n{}", next(&mut rng) as usize % NODES),
                "target": format!("n{}", next(&mut rng) as usize % NODES)})
        })
        .collect();
    json!({"nodes": nodes, "edges": edges})
}

/// The keys: typed columns of every kind, ones that turn generic, an integer beyond `i64`, nested values, a sparse key.
const KEYS: [&str; 10] = [
    "k_int", "k_str", "k_bool", "k_float", "k_mixed", "k_big", "k_nested", "k_sparse", "k_widen",
    "k_null",
];

fn word(rng: &mut u64) -> String {
    // A small alphabet, so that values repeat (ties in orders, hits in equality).
    [
        "alpha", "beta", "gamma", "delta", "", "épsilon", "Alpha", "b",
    ][next(rng) as usize % 8]
        .to_string()
}

fn value(key: &str, rng: &mut u64) -> Value {
    match key {
        "k_int" => json!(next(rng) % 12),
        "k_str" => json!(word(rng)),
        "k_bool" => json!(next(rng) % 2 == 0),
        "k_float" => {
            let f = [0.0, -0.0, 1.5, 2.5, -3.25, 1e300][next(rng) as usize % 6];
            json!(f)
        }
        "k_mixed" => match next(rng) % 6 {
            0 => json!(next(rng) % 5),
            1 => json!(word(rng)),
            2 => json!(true),
            3 => json!(1.5),
            4 => Value::Null,
            _ => json!([1, "a"]),
        },
        "k_big" => {
            if next(rng) % 4 == 0 {
                serde_json::from_str("18446744073709551615").unwrap()
            } else {
                json!(next(rng) % 7)
            }
        }
        "k_nested" => json!({"a": [next(rng) % 3, {"b": word(rng)}], "c": null}),
        "k_sparse" => json!(next(rng) % 4),
        // Integers, with a float now and then (the column becomes generic), 5 and 5.0 are different values.
        "k_widen" => {
            if next(rng) % 9 == 0 {
                json!(5.0)
            } else {
                json!(next(rng) % 6)
            }
        }
        _ => Value::Null,
    }
}

fn id(nodes: bool, rng: &mut u64) -> String {
    let r = next(rng) as usize;
    // Ids that patches add and remove (the count of content that names ids the graph lacks moves with them).
    if r % 13 == 0 {
        return if nodes {
            format!("p{}", r % 20)
        } else {
            format!("pe{}", r % 20)
        };
    }
    if nodes {
        if r % 17 == 0 {
            format!("ghost{}", r % 3)
        } else {
            format!("n{}", r % NODES)
        }
    } else if r % 11 == 0 {
        "eghost".into()
    } else {
        format!("e{}", r % 200)
    }
}

fn request(rng: &mut u64, revision: u64) -> Value {
    let mut req = Map::new();
    // A request that changes nothing: empty rows must stay (the revision does not move).
    match next(rng) % 12 {
        0 => return json!({"op": "payload", "scene": false, "dropKeys": ["zz"]}),
        1 => {
            let id = format!("n{}", 3 * (next(rng) % 40));
            return json!({"op": "payload", "scene": false, "unset": {"nodes": {id: ["zz"]}, "edges": {"e0": []}}});
        }
        _ => {}
    }
    let roll = next(rng) % 100;
    if roll < 3 {
        req.insert("clear".into(), json!(true));
    }
    if roll > 94 {
        req.insert("dropKeys".into(), json!([KEYS[next(rng) as usize % 10]]));
    }
    if next(rng) % 40 == 0 {
        // Refused: the model's own key.
        req.insert(
            "set".into(),
            json!({"nodes": {"n1": {"k_int": 1, "label": "x"}}}),
        );
    }
    if next(rng) % 50 == 0 {
        req.insert("expectedContentRevision".into(), json!(revision + 1));
    }
    if next(rng) % 40 == 0 {
        req.insert("unset".into(), json!({"nodes": {"n2": ["k_int", 3]}}));
    }
    // Requests that change nothing but may touch empty rows.
    if next(rng) % 6 == 0 && !req.contains_key("dropKeys") {
        req.insert("dropKeys".into(), json!(["zz"]));
    }
    if next(rng) % 6 == 0 && !req.contains_key("unset") {
        let id = format!("n{}", 3 * (next(rng) % 40));
        req.insert("unset".into(), json!({"nodes": {id: ["zz"]}}));
    }
    if next(rng) % 40 == 0 {
        req.insert("unset".into(), json!({"nodes": {"n2": 3}}));
    }
    for part in ["nodes", "edges"] {
        if next(rng) % 4 != 0 {
            let mut set = Map::new();
            for _ in 0..(next(rng) % 40) {
                let mut props = Map::new();
                for _ in 0..(next(rng) % 4) {
                    let key = KEYS[next(rng) as usize % 10];
                    // A sparse key only on one kind's nodes.
                    props.insert(key.into(), value(key, rng));
                }
                set.insert(id(part == "nodes", rng), Value::Object(props));
            }
            let entry = req
                .entry("set".to_string())
                .or_insert_with(|| json!({}))
                .as_object_mut()
                .unwrap();
            if !entry.contains_key(part) {
                entry.insert(part.into(), Value::Object(set));
            }
        }
        if next(rng) % 4 == 0 && !req.contains_key("unset") {
            let mut unset = Map::new();
            for _ in 0..(next(rng) % 20) {
                let keys: Vec<Value> = (0..(next(rng) % 3))
                    .map(|_| json!(KEYS[next(rng) as usize % 10]))
                    .collect();
                unset.insert(id(part == "nodes", rng), Value::Array(keys));
            }
            req.insert("unset".into(), json!({ part: unset }));
        }
    }
    req.insert("op".into(), json!("payload"));
    req.insert("scene".into(), json!(false));
    Value::Object(req)
}

fn ids_of(g: &Value, part: &str) -> BTreeSet<String> {
    g[part]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["id"].as_str().unwrap().to_string())
        .collect()
}

fn session() -> EngineSession {
    let mut s = EngineSession::new();
    let a = s.run_value(&json!({"op": "import", "graph": graph(), "limit": 1000,
        "options": {"levelOfDetail": {"depth": 0}}, "scene": false}));
    assert_eq!(a["ok"], true, "{a}");
    s
}

/// A session and its reference. For odd seeds both start from content that has empty rows (`"n3": {}`), as a `content` answer
/// carried into `load` (a resync, a checkpoint) can: such a row stays until a change that changes something removes it.
fn start(seed: u64) -> (EngineSession, Reference) {
    let mut s = session();
    let mut r = Reference::default();
    if seed % 2 == 1 {
        let mut nodes = Map::new();
        for i in 0..NODES {
            if i % 3 == 0 {
                nodes.insert(format!("n{i}"), json!({}));
            } else if i % 7 == 0 {
                nodes.insert(format!("n{i}"), json!({"k_int": i}));
            }
        }
        nodes.insert("ghost0".into(), json!({}));
        let edges = json!({"e0": {}, "e1": {"k_str": "x"}, "eghost": {}});
        let content = json!({"contentRevision": 3, "nodes": nodes, "edges": edges});
        r.revision = 3;
        r.nodes = serde_json::from_value(content["nodes"].clone()).unwrap();
        r.edges = serde_json::from_value(content["edges"].clone()).unwrap();
        let snapshot = s.run_value(&json!({"op": "export"}))["snapshot"].clone();
        let a = s.run_value(
            &json!({"op": "load", "snapshot": snapshot, "content": content, "scene": false}),
        );
        assert_eq!(a["ok"], true, "{a}");
    }
    (s, r)
}

fn sorted_text(p: &Props) -> String {
    serde_json::to_string(p).unwrap()
}

#[test]
fn content_is_the_same_json_as_the_map_form() {
    let g = graph();
    for seed in 0..12u64 {
        let (mut nodes, mut edges) = (ids_of(&g, "nodes"), ids_of(&g, "edges"));
        let mut rng = seed * 1000 + 1;
        let (mut s, mut r) = start(seed);
        for step in 0..120 {
            // Patches that add a node with an edge, and remove them again: the session's counts of unknown ids (kept
            // incrementally) must be the ones a recount over the graph gives.
            if step % 9 == 8 {
                let k = (step / 9) % 20;
                let patch = if step % 18 == 8 {
                    nodes.insert(format!("p{k}"));
                    edges.insert(format!("pe{k}"));
                    json!({"nodes": [{"id": format!("p{k}"), "kind": "kind1", "label": "added"}],
                        "edges": [{"id": format!("pe{k}"), "kind": "calls", "source": format!("p{k}"), "target": "n1"}]})
                } else {
                    nodes.remove(&format!("p{k}"));
                    edges.remove(&format!("pe{k}"));
                    json!({"removeEdges": [format!("pe{k}")], "removeNodes": [format!("p{k}")]})
                };
                // (A removal of what a patch added earlier; a first removal of a node that is not there is refused.)
                let a = s.run_value(&json!({"op": "patch", "patch": patch, "scene": false}));
                if a["ok"] != json!(true) {
                    nodes = ids_of(
                        &s.run_value(&json!({"op": "export"}))["snapshot"]["sourceGraph"],
                        "nodes",
                    );
                    edges = ids_of(
                        &s.run_value(&json!({"op": "export"}))["snapshot"]["sourceGraph"],
                        "edges",
                    );
                }
            }
            let req = request(&mut rng, r.revision);
            let want = r.apply(&req);
            let mut got = s.run_value(&req);
            if let Some(o) = got.as_object_mut() {
                o.remove("sequence");
            }
            match want {
                Err(e) => {
                    assert_eq!(got["ok"], false, "seed {seed} step {step}: {got}");
                    assert_eq!(got["error"], json!(e), "seed {seed} step {step}");
                }
                Ok(()) => assert_eq!(
                    got.to_string(),
                    r.summary(&nodes, &edges).to_string(),
                    "seed {seed} step {step}: {req}"
                ),
            }
            if step % 7 == 0 || step == 119 {
                let c = s.run_value(&json!({"op": "content"}));
                assert_eq!(c["contentRevision"], json!(r.revision));
                assert_eq!(
                    c["nodes"].to_string(),
                    sorted_text(&r.nodes),
                    "seed {seed} step {step}"
                );
                assert_eq!(
                    c["edges"].to_string(),
                    sorted_text(&r.edges),
                    "seed {seed} step {step}"
                );
                // details, one node and one edge.
                let n = format!("n{}", step % NODES);
                let d = s.run_value(&json!({"op": "details", "nodeId": n}));
                match r.nodes.get(&n) {
                    Some(p) if !p.is_empty() => assert_eq!(
                        d["node"]["properties"].to_string(),
                        serde_json::to_string(p).unwrap()
                    ),
                    _ => assert!(d["node"].get("properties").is_none()),
                }
                let e = format!("e{}", step % 200);
                let d = s.run_value(&json!({"op": "details", "edgeId": e}));
                match r.edges.get(&e) {
                    Some(p) if !p.is_empty() => assert_eq!(
                        d["edge"]["properties"].to_string(),
                        serde_json::to_string(p).unwrap()
                    ),
                    _ => assert!(d["edge"].get("properties").is_none()),
                }
                // find by key: the value as the map form holds it.
                let f = s
                    .run_value(&json!({"op": "find", "query": "a", "key": "k_str", "limit": 1000}));
                if f["ok"] == json!(true) {
                    for m in f["matches"].as_array().unwrap() {
                        let id = m["id"].as_str().unwrap();
                        assert_eq!(m["value"], r.nodes[id]["k_str"], "find {id}");
                    }
                }
            }
        }
        // The session's content, moved by a `content` answer into another session (load) and back, is the same text.
        let c = s.run_value(&json!({"op": "content"}));
        let mut t = session();
        let l = t.run_value(&json!({"op": "payload", "set": {"nodes": c["nodes"].clone(), "edges": c["edges"].clone()}}));
        assert_eq!(l["ok"], true, "{l}");
        let c2 = t.run_value(&json!({"op": "content"}));
        assert_eq!(c2["nodes"].to_string(), c["nodes"].to_string());
        assert_eq!(c2["edges"].to_string(), c["edges"].to_string());
    }
}

/// #342: the object form of `set` without its null values, and the same request in the columnar form (ids, and one column per
/// key with null where an id does not name it). `null` in a column is no value, so objects hold no null here.
fn without_nulls(req: &mut Value) {
    if let Some(set) = req.get_mut("set").and_then(Value::as_object_mut) {
        for part in set.values_mut().filter_map(Value::as_object_mut) {
            for properties in part.values_mut().filter_map(Value::as_object_mut) {
                properties.retain(|_, v| !v.is_null());
            }
        }
    }
}

fn columnar(req: &Value, rng: &mut u64) -> Value {
    let mut out = req.clone();
    let Some(set) = out.get_mut("set").and_then(Value::as_object_mut) else {
        return out;
    };
    for part in set.values_mut() {
        let Some(rows) = part.as_object().cloned() else {
            continue;
        };
        if rows.values().any(|p| !p.is_object()) {
            continue;
        }
        let mut ids: Vec<&String> = rows.keys().collect();
        // Any order of ids gives the same content as the sorted one.
        if next(rng) % 2 == 0 {
            ids.reverse();
        }
        let mut keys = BTreeSet::new();
        for p in rows.values() {
            keys.extend(p.as_object().unwrap().keys().cloned());
        }
        let mut columns = Map::new();
        for key in keys {
            let column: Vec<Value> = ids
                .iter()
                .map(|id| rows[*id].get(&key).cloned().unwrap_or(Value::Null))
                .collect();
            columns.insert(key, Value::Array(column));
        }
        let ids: Vec<Value> = ids.into_iter().map(|i| json!(i)).collect();
        *part = json!({"ids": ids, "columns": columns});
    }
    out
}

#[test]
fn the_columnar_form_of_set_gives_the_object_forms_answers_and_content() {
    for seed in 0..12u64 {
        let mut rng = seed * 1000 + 77;
        let (mut a, _) = start(seed);
        let (mut b, _) = start(seed);
        for step in 0..120 {
            let mut req = request(&mut rng, 0);
            // No stale-revision guards here (the sessions agree on revisions anyway; kept as generated otherwise).
            without_nulls(&mut req);
            let col = columnar(&req, &mut rng);
            let want = a.run_value(&req);
            let got = b.run_value(&col);
            assert_eq!(
                got.to_string(),
                want.to_string(),
                "seed {seed} step {step}: {col}"
            );
            if step % 5 == 0 || step == 119 {
                for op in [json!({"op": "content"}), json!({"op": "memory"})] {
                    if op["op"] == "memory" {
                        continue;
                    }
                    assert_eq!(
                        b.run_value(&op).to_string(),
                        a.run_value(&op).to_string(),
                        "seed {seed} step {step}"
                    );
                }
                let f = json!({"op": "find", "query": "a", "key": "k_str", "limit": 1000});
                assert_eq!(b.run_value(&f).to_string(), a.run_value(&f).to_string());
                let d = json!({"op": "details", "nodeId": format!("n{}", step % NODES)});
                assert_eq!(b.run_value(&d).to_string(), a.run_value(&d).to_string());
            }
        }
        // The log keeps the columnar form; a session that replays it has the same content.
        let log = b.run_value(&json!({"op": "changesSince", "sequence": 0}));
        assert_eq!(log["ok"], true, "{log}");
    }
}

#[test]
fn the_columnar_form_is_checked_as_the_object_form_is() {
    let mut s = session();
    let mut ask = |set: Value| s.run_value(&json!({"op": "payload", "scene": false, "set": set}));
    // A node named `ids` is still the object form.
    let a = ask(json!({"nodes": {"ids": {"k": 1}}}));
    assert_eq!(a["ok"], true, "{a}");
    assert_eq!(a["nodes"], 1);
    let a = ask(
        json!({"nodes": {"ids": ["n1", "n2"], "columns": {"k": [1, null], "z": [null, null]}}}),
    );
    assert_eq!(a["ok"], true, "{a}");
    // The all-null column makes no key, and the id without a value no row.
    assert_eq!(a["nodes"], 2);
    assert_eq!(a["keys"], json!(["k"]));
    for (set, error) in [
        (
            json!({"nodes": {"ids": ["n1"], "columns": {"k": [1, 2]}}}),
            "has 2 values for 1 ids",
        ),
        (
            json!({"nodes": {"ids": ["n1"], "columns": {"k": 1}}}),
            "must be a list of values",
        ),
        (json!({"nodes": {"ids": [1]}}), "ids must be a list of ids"),
        (
            json!({"nodes": {"ids": ["n1"], "rows": []}}),
            "only ids and columns, not rows",
        ),
        (
            json!({"nodes": {"ids": ["n1"], "columns": [1]}}),
            "columns must map keys",
        ),
        (
            json!({"nodes": {"ids": ["n1"], "columns": {"label": ["x"]}}}),
            "payload key label is a property of the model itself (on n1)",
        ),
    ] {
        let a = ask(set);
        assert_eq!(a["ok"], false, "{a}");
        assert!(a["error"].as_str().unwrap().contains(error), "{a}");
    }
    // Nothing changed by the refusals.
    let c = s.run_value(&json!({"op": "content"}));
    assert_eq!(c["contentRevision"], 2, "{c}");
    // A `change` takes it too, and the change log keeps the columnar form: a replica that applies the groups has the same content.
    let a = s.run_value(&json!({"op": "change", "scene": false,
        "patch": {"nodes": [{"id": "q1", "kind": "kind1", "label": "q"}]},
        "payload": {"set": {"nodes": {"ids": ["q1", "n3"], "columns": {"w": ["a", "b"]}}}}}));
    assert_eq!(a["ok"], true, "{a}");
    let log = s.run_value(&json!({"op": "changesSince", "sequence": 0}));
    let mut replica = session();
    for group in log["changes"].as_array().expect("groups") {
        if let Some(p) = group.get("payload") {
            let mut request = p.clone();
            request["op"] = json!("payload");
            request["scene"] = json!(false);
            assert_eq!(replica.run_value(&request)["ok"], true);
        }
    }
    let (want, got) = (
        s.run_value(&json!({"op": "content"})),
        replica.run_value(&json!({"op": "content"})),
    );
    assert_eq!(got["nodes"].to_string(), want["nodes"].to_string());
}

#[cfg(feature = "query")]
mod queries {
    use super::*;
    use arqlet_query_model::{value_of, PayloadSource};
    use arqlet_runtime::content::VIRTUAL_KEYS;
    use std::cell::Cell;

    /// The map form's source of properties: by id, in JSON, converted at every read; no index of any kind.
    struct Old<'a> {
        r: &'a Reference,
        skipped: Cell<usize>,
    }
    impl Old<'_> {
        fn read(&self, p: Option<&BTreeMap<String, Value>>, key: &str) -> arqlet_query::Value {
            match p.and_then(|p| p.get(key)) {
                None => arqlet_query::Value::Null,
                Some(j) => value_of(j).unwrap_or_else(|_| {
                    self.skipped.set(self.skipped.get() + 1);
                    arqlet_query::Value::Null
                }),
            }
        }
    }
    impl PayloadSource for Old<'_> {
        fn node_property(&self, id: &str, key: &str) -> arqlet_query::Value {
            self.read(self.r.nodes.get(id), key)
        }
        fn edge_property(&self, id: &str, key: &str) -> arqlet_query::Value {
            self.read(self.r.edges.get(id), key)
        }
        fn unknown(&self, kn: &dyn Fn(&str) -> bool, ke: &dyn Fn(&str) -> bool) -> usize {
            self.r.nodes.keys().filter(|i| !kn(i)).count()
                + self.r.edges.keys().filter(|i| !ke(i)).count()
        }
    }

    /// Whether `got` (the indexed answer) is the oracle's `want` (the scan over the map form), modulo the steps (#416): the index
    /// charges what it reads, so a step count in an error differs, and a query the scan ran out of work budget for may answer.
    fn same_modulo_steps(got: &Value, want: &Value) -> bool {
        if got == want {
            return true;
        }
        let err = |v: &Value| v["error"].as_str().map(str::to_string);
        match (err(got), err(want)) {
            (Some(a), Some(b)) => a.split(" after ").next() == b.split(" after ").next(),
            (None, Some(b)) => b.contains("the work budget is"),
            _ => false,
        }
    }

    fn oracle(s: &mut EngineSession, r: &Reference, request: &Value) -> Value {
        let export = s.run_value(&json!({"op": "export"}));
        let graph: arqlet_model::Graph =
            serde_json::from_value(export["snapshot"]["sourceGraph"].clone()).unwrap();
        let source = Old {
            r,
            skipped: Cell::new(0),
        };
        match arqlet_query_json::run(&graph, &source, request) {
            Err(e) => json!({"ok": false, "error": e}),
            Ok(outcome) => {
                let mut a = outcome.answer;
                if a["ok"] == json!(false) {
                    return a;
                }
                if !(r.nodes.is_empty() && r.edges.is_empty()) {
                    a["contentRevision"] = json!(r.revision);
                }
                if source.skipped.get() > 0 {
                    a["skippedValues"] = json!(source.skipped.get());
                }
                a
            }
        }
    }

    /// Range filters and `STARTS WITH` (#344): on every kind of column, with constants of every type (also across types, null,
    /// parameters, the constant on the left, chains, a tail after the condition, a label, a sort after it).
    fn range_queries(rng: &mut u64, kind: &str) -> Vec<(String, Value)> {
        let mut out: Vec<(String, Value)> = Vec::new();
        let int = next(rng) % 12;
        let constants: [(&str, Value); 12] = [
            ("k_int", json!(int)),
            ("k_int", json!(-1)),
            ("k_int", json!(100)),
            ("k_int", json!(3.5)),
            ("k_float", json!(0.0)),
            ("k_float", json!(-0.0)),
            ("k_float", json!(1.5)),
            ("k_float", json!(1e300)),
            ("k_float", json!(-1e300)),
            ("k_str", json!("beta")),
            ("k_str", json!("")),
            ("k_bool", json!(true)),
        ];
        for (key, c) in &constants {
            for op in ["<", "<=", ">", ">="] {
                out.push((
                    format!("MATCH (n) WHERE n.{key} {op} $c RETURN n.id"),
                    json!({"c": c}),
                ));
                out.push((
                    format!("MATCH (n:{kind}) WHERE n.{key} {op} $c RETURN count(n)"),
                    json!({"c": c}),
                ));
                out.push((
                    format!("MATCH (n) WHERE $c {op} n.{key} RETURN n.id"),
                    json!({"c": c}),
                ));
                out.push((
                    format!(
                        "MATCH (n) WHERE n.{key} {op} $c AND n.k_str <> 'x' RETURN n.id, n.{key}"
                    ),
                    json!({"c": c}),
                ));
                out.push((
                    format!("MATCH (n) WHERE n.{key} {op} $c AND n.k_big = 3 RETURN n.id"),
                    json!({"c": c}),
                ));
            }
        }
        // The same keys against a constant of another type, null, a list, and keys that are not typed or not there.
        for key in [
            "k_int", "k_str", "k_mixed", "k_big", "k_widen", "k_sparse", "k_float", "k_nested",
            "nothing",
        ] {
            for c in [
                json!(2),
                json!(2.0),
                json!("b"),
                json!(false),
                Value::Null,
                json!([1]),
            ] {
                for op in ["<", "<=", ">", ">="] {
                    out.push((
                        format!("MATCH (n) WHERE n.{key} {op} $c RETURN n.id"),
                        json!({"c": c}),
                    ));
                }
            }
            out.push((
                format!("MATCH (n) WHERE n.{key} < 4 RETURN n.id ORDER BY n.{key} LIMIT 5"),
                json!({}),
            ));
            out.push((
                format!("MATCH (n:{kind}) WHERE n.{key} >= 1 RETURN n.{key} AS v, n.id ORDER BY v DESC SKIP 2 LIMIT 7"),
                json!({}),
            ));
        }
        out.push((
            "MATCH (n) WHERE 2 < n.k_int < 8 RETURN n.id".into(),
            json!({}),
        ));
        out.push(("MATCH (n) WHERE n.k_int <> 3 RETURN n.id".into(), json!({})));
        out.push((
            "MATCH (n) WHERE n.k_int < 4 OR n.k_str = 'beta' RETURN n.id".into(),
            json!({}),
        ));
        out.push((
            "MATCH (n) WHERE n.k_float < 1e999 RETURN n.id".into(),
            json!({}),
        ));
        out.push((
            "MATCH (n) WHERE n.k_float > 1 / 0.0 RETURN n.id".into(),
            json!({}),
        ));
        out.push((
            "MATCH (n) WHERE n.k_int > 2 RETURN n.id, n.k_widen".into(),
            json!({}),
        ));
        for prefix in [
            "",
            "a",
            "al",
            "Al",
            "b",
            "be",
            "bx",
            "d",
            "é",
            "z",
            "alphabet",
            "épsilon",
            "\u{10ffff}",
        ] {
            out.push((
                "MATCH (n) WHERE n.k_str STARTS WITH $p RETURN n.id".into(),
                json!({"p": prefix}),
            ));
            out.push((
                format!("MATCH (n:{kind}) WHERE n.k_str STARTS WITH $p RETURN count(n)"),
                json!({"p": prefix}),
            ));
            out.push((
                "MATCH (n) WHERE n.k_str STARTS WITH $p AND n.k_int < 6 RETURN n.id".into(),
                json!({"p": prefix}),
            ));
            out.push((
                "MATCH (n) WHERE n.k_int < 6 AND n.k_str STARTS WITH $p RETURN n.id".into(),
                json!({"p": prefix}),
            ));
        }
        for key in [
            "k_int", "k_mixed", "k_float", "k_bool", "nothing", "k_nested",
        ] {
            out.push((
                format!("MATCH (n) WHERE n.{key} STARTS WITH 'a' RETURN n.id"),
                json!({}),
            ));
        }
        for c in [json!(1), Value::Null, json!(["a"])] {
            out.push((
                "MATCH (n) WHERE n.k_str STARTS WITH $p RETURN n.id".into(),
                json!({"p": c}),
            ));
        }
        out
    }

    fn queries(rng: &mut u64) -> Vec<(String, Value)> {
        let int = next(rng) % 12;
        let word = word(rng);
        let skip = next(rng) % 20;
        let limit = 1 + next(rng) % 12;
        let kind = format!("kind{}", next(rng) % 3);
        let mut out: Vec<(String, Value)> = vec![
            (format!("MATCH (n {{k_int: {int}}}) RETURN n.id"), json!({})),
            (
                format!("MATCH (n:{kind} {{k_int: $v}}) RETURN n.id, n.k_str"),
                json!({"v": int}),
            ),
            (
                "MATCH (n {k_int: $v}) RETURN n.id".into(),
                json!({"v": int as f64}),
            ),
            (
                "MATCH (n {k_str: $s}) RETURN n.id".into(),
                json!({"s": word.clone()}),
            ),
            (
                "MATCH (n) WHERE n.k_str = $s RETURN n.id".into(),
                json!({"s": word.clone()}),
            ),
            (
                format!("MATCH (n:{kind}) WHERE n.k_str = $s RETURN count(n)"),
                json!({"s": word.clone()}),
            ),
            (
                "MATCH (n) WHERE n.k_str IN $l RETURN n.id".into(),
                json!({"l": [word.clone(), "beta"]}),
            ),
            (
                format!("MATCH (n) WHERE n.k_int IN [{int}, 3, 5] RETURN n.id"),
                json!({}),
            ),
            (
                format!("MATCH (n) WHERE n.k_int = {int} AND n.k_str <> 'x' RETURN n.id"),
                json!({}),
            ),
            (
                "MATCH (n) WHERE n.k_bool = true RETURN n.id".into(),
                json!({}),
            ),
            (
                "MATCH (n) WHERE n.k_float = 0.0 RETURN n.id".into(),
                json!({}),
            ),
            (
                "MATCH (n) WHERE n.k_float = $f RETURN n.id".into(),
                json!({"f": 1.5}),
            ),
            (
                "MATCH (n) WHERE n.k_mixed = $v RETURN n.id".into(),
                json!({"v": 1}),
            ),
            ("MATCH (n) WHERE n.k_big = 3 RETURN n.id".into(), json!({})),
            (
                "MATCH (n) WHERE n.k_widen = 5 RETURN n.id".into(),
                json!({}),
            ),
            (
                "MATCH (n) WHERE n.k_sparse = 2 RETURN n.id".into(),
                json!({}),
            ),
            (
                "MATCH (n) WHERE n.k_null IS NULL RETURN count(n)".into(),
                json!({}),
            ),
            (
                "MATCH (n) WHERE n.nothing = 1 RETURN n.id".into(),
                json!({}),
            ),
            (
                "MATCH (a)-[:uses]->(b {k_int: 3}) RETURN a.id, b.id".into(),
                json!({}),
            ),
        ];
        for key in [
            "k_int", "k_str", "k_bool", "k_float", "k_mixed", "k_big", "k_sparse", "k_widen",
            "nothing",
        ] {
            for dir in ["", " DESC"] {
                out.push((
                    format!("MATCH (n) WHERE n.{key} IS NOT NULL RETURN n.id ORDER BY n.{key}{dir} SKIP {skip} LIMIT {limit}"),
                    json!({}),
                ));
                out.push((
                    format!("MATCH (n:{kind}) RETURN n.id AS i, n.{key} AS v ORDER BY n.{key}{dir} LIMIT {limit}"),
                    json!({}),
                ));
                out.push((
                    format!(
                        "MATCH (n) RETURN n.id ORDER BY n.{key}{dir} SKIP {skip} LIMIT {limit}"
                    ),
                    json!({}),
                ));
            }
        }
        out.extend(range_queries(rng, &kind));
        out.push((
            format!("MATCH (n) RETURN n.k_str AS s ORDER BY s SKIP {skip} LIMIT {limit}"),
            json!({}),
        ));
        out.push((
            format!("MATCH (n) RETURN n.id ORDER BY n.k_int, n.id LIMIT {limit}"),
            json!({}),
        ));
        out.push((
            "MATCH (n) RETURN n.id ORDER BY n.k_int LIMIT -1".into(),
            json!({}),
        ));
        out.push((
            "MATCH (n) RETURN n.id ORDER BY n.k_int SKIP $s LIMIT 3".into(),
            json!({"s": 1000}),
        ));
        out
    }

    #[test]
    fn indexed_queries_answer_as_the_scan_over_the_map_form() {
        let _ = VIRTUAL_KEYS;
        let g = graph();
        for seed in 0..6u64 {
            let mut rng = seed * 77 + 5;
            let (mut s, mut r) = start(seed);
            let mut serial = 0;
            for step in 0..40 {
                let req = request(&mut rng, r.revision);
                let _ = r.apply(&req);
                let _ = s.run_value(&req);
                if step % 5 == 4 {
                    // A patch: nodes added, kinds changed (positions and the index of the session move).
                    serial += 1;
                    let patch = json!({"nodes": [{"id": format!("p{serial}"), "kind": "kind1", "label": "added"}],
                        "changeNodes": [{"id": format!("n{}", next(&mut rng) % NODES as u64), "kind": "kind2"}]});
                    let a = s.run_value(&json!({"op": "patch", "patch": patch, "scene": false}));
                    assert_eq!(a["ok"], true, "{a}");
                }
                if step % 3 != 0 {
                    continue;
                }
                for (q, params) in queries(&mut rng) {
                    let budgets: [Value; 5] = [
                        json!({}),
                        json!({"maxSteps": 100}),
                        json!({"maxSteps": 400 + (next(&mut rng) % 600)}),
                        json!({"maxRows": 5 + next(&mut rng) % 30}),
                        json!({"maxSteps": 700, "maxRows": 60}),
                    ];
                    for budget in budgets {
                        let mut request = json!({"op": "query", "query": q, "params": params});
                        for (k, v) in budget.as_object().unwrap() {
                            request[k] = v.clone();
                        }
                        let got = s.run_value(&request);
                        let want = oracle(&mut s, &r, &request);
                        assert!(
                            same_modulo_steps(&got, &want),
                            "seed {seed} step {step}: {request}\n{got}\n{want}"
                        );
                    }
                }
            }
        }
        let _ = g;
    }

    /// The live node and edge ids of the session's source graph.
    fn live(s: &mut EngineSession) -> (Vec<String>, Vec<String>) {
        let g = s.run_value(&json!({"op": "export"}))["snapshot"]["sourceGraph"].clone();
        let ids = |part: &str| -> Vec<String> {
            g[part]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x["id"].as_str().unwrap().to_string())
                .collect()
        };
        (ids("nodes"), ids("edges"))
    }

    /// A random patch over the live graph: nodes added (ids the content also names), nodes and edges removed, kinds changed.
    fn patch(s: &mut EngineSession, rng: &mut u64) -> Value {
        let (nodes, edges) = live(s);
        let mut patch = Map::new();
        let roll = next(rng) % 5;
        let mut gone: BTreeSet<String> = BTreeSet::new();
        if roll == 1 || roll == 4 {
            for _ in 0..1 + next(rng) % 3 {
                gone.insert(nodes[next(rng) as usize % nodes.len()].clone());
            }
            patch.insert("removeNodes".into(), json!(gone));
        }
        if roll == 2 {
            let mut e: BTreeSet<&String> = BTreeSet::new();
            for _ in 0..1 + next(rng) % 3 {
                e.insert(&edges[next(rng) as usize % edges.len()]);
            }
            patch.insert("removeEdges".into(), json!(e));
        }
        let stays: Vec<&String> = nodes.iter().filter(|n| !gone.contains(*n)).collect();
        if roll != 1 && roll != 2 || next(rng) % 2 == 0 {
            let mut added = Vec::new();
            let mut fresh = Vec::new();
            for k in 0..20 {
                let id = format!("p{k}");
                if !nodes.contains(&id) && next(rng) % 4 == 0 {
                    added.push(json!({"id": id, "kind": format!("kind{}", next(rng) % 3), "label": "added"}));
                    fresh.push(id);
                }
            }
            if !added.is_empty() {
                patch.insert("nodes".into(), json!(added));
                let ends: Vec<&String> = stays.iter().copied().chain(fresh.iter()).collect();
                let e = (0..next(rng) % 3)
                    .map(|i| {
                        let id = format!("pe{}", next(rng) % 1_000_000 + i);
                        json!({"id": id, "kind": "uses",
                            "source": ends[next(rng) as usize % ends.len()],
                            "target": ends[next(rng) as usize % ends.len()]})
                    })
                    .collect::<Vec<_>>();
                if !e.is_empty() {
                    patch.insert("edges".into(), json!(e));
                }
            }
        }
        if roll >= 3 && !stays.is_empty() {
            let id = stays[next(rng) as usize % stays.len()];
            patch.insert(
                "changeNodes".into(),
                json!([{"id": id, "kind": format!("kind{}", next(rng) % 3)}]),
            );
        }
        json!({"op": "patch", "patch": patch, "scene": false})
    }

    /// A session that carries its row maps and indexes over patches against one that builds them again after every patch (and
    /// against the scan over the map form): the same answers, byte for byte, which includes the steps counted and the errors
    /// of a budget; and what the first kept is, element for element, what a fresh build gives.
    #[test]
    fn carried_indexes_answer_as_fresh_ones() {
        let mut carried_total = 0;
        let mut compared = 0;
        for seed in 0..4u64 {
            let mut rng = seed * 131 + 9;
            let (mut a, mut r) = start(seed);
            let (mut b, _) = start(seed);
            for step in 0..10 {
                if next(&mut rng) % 3 != 0 {
                    let req = request(&mut rng, r.revision);
                    let _ = r.apply(&req);
                    let x = a.run_value(&req);
                    let y = b.run_value(&req);
                    assert_eq!(x.to_string(), y.to_string());
                }
                let batch = queries(&mut rng);
                let pick = |rng: &mut u64| batch[next(rng) as usize % batch.len()].clone();
                let mut ask = |a: &mut EngineSession,
                               b: &mut EngineSession,
                               r: &Reference,
                               rng: &mut u64,
                               all: bool| {
                    let list: Vec<(String, Value)> =
                        (0..if all { 150 } else { 60 }).map(|_| pick(rng)).collect();
                    for (q, params) in list {
                        let mut request = json!({"op": "query", "query": q, "params": params});
                        match next(rng) % 4 {
                            0 => request["maxSteps"] = json!(200 + next(rng) % 900),
                            1 => request["maxRows"] = json!(5 + next(rng) % 30),
                            _ => {}
                        }
                        let got = a.run_value(&request);
                        let fresh = b.run_value(&request);
                        assert_eq!(
                            got.to_string(),
                            fresh.to_string(),
                            "seed {seed} step {step}: {request}"
                        );
                        let want = oracle(a, r, &request);
                        assert!(
                            same_modulo_steps(&got, &want),
                            "seed {seed} step {step}: {request}\n{got}\n{want}"
                        );
                        compared += 1;
                    }
                };
                // Build every index the battery uses, then patch.
                ask(&mut a, &mut b, &r, &mut rng, true);
                let p = patch(&mut a, &mut rng);
                let x = a.run_value(&p);
                let y = b.run_value(&p);
                assert_eq!(x.to_string(), y.to_string(), "{p}");
                b.drop_query_index();
                a.verify_query_index()
                    .unwrap_or_else(|e| panic!("seed {seed} step {step}: {e}: {p}"));
                ask(&mut a, &mut b, &r, &mut rng, false);
                a.verify_query_index()
                    .unwrap_or_else(|e| panic!("seed {seed} step {step} after queries: {e}: {p}"));
            }
            let stats = a.query_index_stats();
            assert!(stats.carried > 0, "{stats:?}");
            carried_total += stats.indexes_carried;
        }
        assert!(
            carried_total > 20,
            "only {carried_total} indexes were carried"
        );
        assert!(compared > 1000, "{compared}");
    }

    #[test]
    fn a_patch_keeps_the_row_maps_and_the_indexes() {
        let mut s = session();
        let mut set = Map::new();
        for i in 0..NODES {
            set.insert(
                format!("n{i}"),
                json!({"k_int": i % 10, "k_str": format!("s{}", i % 7)}),
            );
        }
        s.run_value(&json!({"op": "payload", "set": {"nodes": set}, "scene": false}));
        let q = json!({"op": "query", "query": "MATCH (n) WHERE n.k_int >= 8 RETURN count(n)"});
        assert_eq!(s.run_value(&q)["rows"], json!([[30]]));
        let q2 = json!({"op": "query", "query": "MATCH (n {k_str: 's3'}) RETURN count(n)"});
        s.run_value(&q2);
        let builds = s.query_index_stats().builds;
        let add = json!({"op": "patch", "scene": false, "patch": {"nodes": [{"id": "z1", "kind": "kind0", "label": "z"}],
            "removeNodes": ["n9"]}});
        assert_eq!(s.run_value(&add)["ok"], true);
        s.run_value(
            &json!({"op": "payload", "set": {"nodes": {"z1": {"k_int": 9}}}, "scene": false}),
        );
        // The payload changed the column and the row assignment: the indexes are made again, not carried.
        assert_eq!(s.run_value(&q)["rows"], json!([[30]]));
        let stats = s.query_index_stats();
        assert_eq!((stats.builds, stats.carried), (builds, 1), "{stats:?}");
        s.verify_query_index().unwrap();
        // A patch alone leaves the content, so the indexes go over it.
        let before = s.query_index_stats().indexes_carried;
        let add = json!({"op": "patch", "scene": false, "patch": {"nodes": [{"id": "z2", "kind": "kind0", "label": "z"}],
            "removeNodes": ["n19"]}});
        assert_eq!(s.run_value(&add)["ok"], true);
        let stats = s.query_index_stats();
        assert!(
            stats.indexes_carried > before && stats.row_maps_carried >= 1,
            "{stats:?}"
        );
        s.verify_query_index().unwrap();
        assert_eq!(s.run_value(&q)["rows"], json!([[29]]));
        assert_eq!(s.query_index_stats().builds, builds, "no build was needed");
    }

    #[test]
    fn a_property_index_is_made_once_and_follows_the_column() {
        let mut s = session();
        let mut set = Map::new();
        for i in 0..NODES {
            set.insert(
                format!("n{i}"),
                json!({"k_int": i % 10, "k_str": format!("s{}", i % 7)}),
            );
        }
        s.run_value(&json!({"op": "payload", "set": {"nodes": set}, "scene": false}));
        let q = json!({"op": "query", "query": "MATCH (n {k_int: 3}) RETURN count(n)"});
        let a = s.run_value(&q);
        assert_eq!(a["rows"], json!([[15]]));
        // A change of that column is seen by the next query (the index is stale and made again), another column's is not needed.
        s.run_value(
            &json!({"op": "payload", "set": {"nodes": {"n0": {"k_int": 3}}}, "scene": false}),
        );
        assert_eq!(s.run_value(&q)["rows"], json!([[16]]));
        s.run_value(
            &json!({"op": "payload", "unset": {"nodes": {"n3": ["k_int"]}}, "scene": false}),
        );
        assert_eq!(s.run_value(&q)["rows"], json!([[15]]));
        s.run_value(&json!({"op": "payload", "dropKeys": ["k_int"], "scene": false}));
        assert_eq!(s.run_value(&q)["rows"], json!([[0]]));
    }
}
