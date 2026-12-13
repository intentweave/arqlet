//! Provisional (#493, ADR 0041 section 6, MVP): the batch writer of a session (`crate::batch`). The net change, commit against
//! the same writes one by one, abort, one revision per batch, stale refusal, the bulk property patch.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], true, "{answer}");
    answer
}

fn refused(answer: Value) -> String {
    assert_eq!(answer["ok"], false, "{answer}");
    answer["error"].as_str().unwrap().to_string()
}

fn graph() -> Value {
    let mut nodes = vec![
        json!({"id": "pkg", "kind": "package", "label": "pkg"}),
        json!({"id": "pkg2", "kind": "package", "label": "pkg2"}),
    ];
    let mut edges = Vec::new();
    for i in 0..8 {
        let parent = if i < 5 { "pkg" } else { "pkg2" };
        nodes.push(json!({"id": format!("n{i}"), "kind": "fn", "label": format!("n{i}"), "parentId": parent}));
        if i > 0 {
            edges.push(json!({"id": format!("e{i}"), "kind": "calls", "source": format!("n{}", i - 1), "target": format!("n{i}")}));
        }
    }
    json!({"nodes": nodes, "edges": edges})
}

fn session() -> EngineSession {
    let mut s = EngineSession::new();
    ok(s.run_value(&json!({"op": "import", "graph": graph(), "limit": 100, "scene": false})));
    ok(s.run_value(&json!({"op": "payload", "set": {"nodes": {
        "n0": {"owner": "a", "tags": [1, 2, 3], "meta": {"x": 1, "y": 2}},
        "n1": {"owner": "b"}}}})));
    s
}

fn begin(s: &mut EngineSession) -> Value {
    ok(s.run_value(&json!({"op": "batch", "action": "begin"})))
}

fn write(s: &mut EngineSession, w: Value) -> Value {
    let mut w = w;
    w["op"] = json!("batch");
    w["action"] = json!("write");
    s.run_value(&w)
}

fn commit(s: &mut EngineSession) -> Value {
    s.run_value(&json!({"op": "batch", "action": "commit", "scene": false}))
}

fn revision(s: &mut EngineSession) -> u64 {
    ok(s.run_value(&json!({"op": "export"})))["snapshot"]["revision"]
        .as_u64()
        .unwrap()
}

/// The canonical graph and the content: what two routes to the same writes must agree on.
fn state(s: &mut EngineSession) -> Value {
    let snapshot = ok(s.run_value(&json!({"op": "export"})))["snapshot"].clone();
    let mut content = ok(s.run_value(&json!({"op": "content"})));
    content.as_object_mut().unwrap().remove("contentRevision");
    let source = snapshot
        .get("sourceGraph")
        .cloned()
        .unwrap_or_else(|| snapshot["graph"].clone());
    json!({"source": source, "content": content})
}

fn exported(s: &mut EngineSession) -> String {
    ok(s.run_value(&json!({"op": "export"}))).to_string()
}

/// The properties of every node of the graph, by id.
fn properties(s: &mut EngineSession, st: &Value) -> Vec<(String, Value)> {
    let ids: Vec<String> = st["source"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect();
    ids.into_iter()
        .map(|id| {
            let d = ok(s.run_value(&json!({"op": "details", "nodeId": id, "scene": false})));
            (id, d["properties"].clone())
        })
        .collect()
}

#[test]
fn net_change_drops_create_then_delete_and_coalesces_sets() {
    let mut s = session();
    begin(&mut s);
    // x is created and removed again, with an edge and a payload: nothing of it is in the net change.
    ok(write(
        &mut s,
        json!({
        "patch": {"nodes": [{"id": "x", "kind": "fn", "label": "x", "parentId": "pkg"}],
                  "edges": [{"id": "ex", "kind": "calls", "source": "x", "target": "n1"}]},
        "payload": {"nodes": {"x": {"a": 1}}, "edges": {"ex": {"w": 2}}}}),
    ));
    ok(write(&mut s, json!({"patch": {"removeNodes": ["x"]}})));
    // y stays, with a payload set twice (one merge patch, the last value).
    ok(write(
        &mut s,
        json!({
        "patch": {"nodes": [{"id": "y", "kind": "fn", "label": "y"}]},
        "payload": {"nodes": {"y": {"a": 1, "b": {"c": 1}}}}}),
    ));
    ok(write(
        &mut s,
        json!({"payload": {"nodes": {"y": {"a": 2, "b": {"d": 2}}}}}),
    ));
    // n1: a value set and set back is no change; n0: null removes, an array is replaced whole, an object merges.
    ok(write(
        &mut s,
        json!({"payload": {"nodes": {"n1": {"owner": "z", "extra": 1}}}}),
    ));
    ok(write(
        &mut s,
        json!({"payload": {"nodes": {"n1": {"owner": "b", "extra": null}}}}),
    ));
    ok(write(
        &mut s,
        json!({"payload": {"nodes": {"n0": {"owner": null, "tags": [9], "meta": {"y": null, "z": 3}}}}}),
    ));
    // A base edge removed, a base node relabelled and moved.
    ok(write(
        &mut s,
        json!({"patch": {"removeEdges": ["e3"],
        "changeNodes": [{"id": "n2", "label": "two", "parentId": "pkg2"}]}}),
    ));
    let answer = ok(commit(&mut s));
    let net = &answer["batch"]["net"];
    assert_eq!(net["patch"]["nodes"].as_array().unwrap().len(), 1, "{net}");
    assert_eq!(net["patch"]["nodes"][0]["id"], "y");
    assert!(net["patch"].get("edges").is_none(), "{net}");
    assert!(net["patch"].get("removeNodes").is_none(), "{net}");
    assert_eq!(net["patch"]["removeEdges"], json!(["e3"]));
    assert_eq!(
        net["patch"]["changeNodes"],
        json!([{"id": "n2", "label": "two", "parentId": "pkg2"}])
    );
    // y was created: its payload is the full one. n1 is not there (set back). n0: a merge patch, null removal, whole array.
    assert_eq!(
        net["payload"]["nodes"]["y"],
        json!({"a": 2, "b": {"c": 1, "d": 2}})
    );
    assert!(net["payload"]["nodes"].get("n1").is_none(), "{net}");
    assert_eq!(
        net["payload"]["nodes"]["n0"],
        json!({"owner": null, "tags": [9], "meta": {"y": null, "z": 3}})
    );
    assert!(net["payload"].get("edges").is_none(), "{net}");
    assert_eq!(net["counts"]["nodesCreated"], 1);
    assert!(net["counts"]["bytes"].as_u64().unwrap() > 0);
    // The content holds what the merge patches say.
    let d = ok(s.run_value(&json!({"op": "details", "nodeId": "n0", "scene": false})));
    let text = d.to_string();
    assert!(
        text.contains("\"tags\":[9]") && text.contains("\"z\":3") && !text.contains("\"owner\""),
        "{text}"
    );
}

#[test]
fn one_revision_and_one_log_group_per_batch() {
    let mut s = session();
    let before = revision(&mut s);
    let seq0 = ok(s.run_value(&json!({"op": "changesSince", "sequence": 0})))["sequence"]
        .as_u64()
        .unwrap();
    begin(&mut s);
    for i in 0..5 {
        ok(write(
            &mut s,
            json!({"patch": {"nodes": [{"id": format!("a{i}"), "kind": "fn", "label": "a", "parentId": "pkg"}],
            "edges": [{"id": format!("ea{i}"), "kind": "calls", "source": format!("a{i}"), "target": "n0"}]},
            "payload": {"nodes": {format!("a{i}"): {"i": i}}}}),
        ));
    }
    // Nothing happened to the session yet.
    assert_eq!(revision(&mut s), before);
    let answer = ok(commit(&mut s));
    assert_eq!(revision(&mut s), before + 1);
    assert_eq!(answer["batch"]["revision"], before + 1);
    assert_eq!(answer["batch"]["writes"], 5);
    let seq1 = ok(s.run_value(&json!({"op": "changesSince", "sequence": 0})))["sequence"]
        .as_u64()
        .unwrap();
    assert_eq!(seq1, seq0 + 1);
    // An empty batch makes no revision.
    begin(&mut s);
    ok(write(
        &mut s,
        json!({"payload": {"nodes": {"n1": {"owner": "b"}}}}),
    ));
    let answer = ok(commit(&mut s));
    assert_eq!(answer["batch"]["empty"], true);
    assert_eq!(revision(&mut s), before + 1);
}

fn run_batch(s: &mut EngineSession, writes: &[Value]) {
    begin(s);
    for w in writes {
        ok(write(s, w.clone()));
    }
    ok(commit(s));
}

/// The writes one by one through `patch` and `payload` (merge patches of scalars: `null` is an unset).
fn run_one_by_one(s: &mut EngineSession, writes: &[Value]) {
    for w in writes {
        if let Some(p) = w.get("patch") {
            ok(s.run_value(&json!({"op": "patch", "patch": p, "scene": false})));
        }
        if let Some(p) = w.get("payload") {
            let mut set = json!({});
            let mut unset = json!({});
            for part in ["nodes", "edges"] {
                for (id, patch) in p.get(part).and_then(Value::as_object).into_iter().flatten() {
                    for (k, v) in patch.as_object().unwrap() {
                        if v.is_null() {
                            if unset[part][id].is_null() {
                                unset[part][id] = json!([]);
                            }
                            unset[part][id].as_array_mut().unwrap().push(json!(k));
                        } else {
                            set[part][id][k] = v.clone();
                        }
                    }
                }
            }
            ok(s.run_value(&json!({"op": "payload", "set": set, "unset": unset})));
        }
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// A stream of writes that both routes accept: nodes and edges are added, removed (an added node, a base edge, a node with
/// what was added below it), changed and moved; properties are set and removed.
fn workload(seed: u64, steps: usize) -> Vec<Value> {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(1));
    let mut writes = Vec::new();
    let mut nodes: Vec<(String, Option<String>)> =
        vec![("pkg".into(), None), ("pkg2".into(), None)];
    for i in 0..8 {
        nodes.push((
            format!("n{i}"),
            Some(if i < 5 { "pkg" } else { "pkg2" }.into()),
        ));
    }
    let mut edges: Vec<(String, String, String)> = (1..8)
        .map(|i| (format!("e{i}"), format!("n{}", i - 1), format!("n{i}")))
        .collect();
    let below = |nodes: &Vec<(String, Option<String>)>, id: &str, root: &str| {
        let mut at = Some(id.to_string());
        while let Some(x) = at {
            if x == root {
                return true;
            }
            at = nodes.iter().find(|n| n.0 == x).and_then(|n| n.1.clone());
        }
        false
    };
    for step in 0..steps {
        if nodes.len() < 3 {
            break;
        }
        let w = match rng.below(9) {
            0 | 1 => {
                let id = format!("x{step}");
                let parent = nodes[rng.below(nodes.len() as u64) as usize].0.clone();
                let other = nodes[rng.below(nodes.len() as u64) as usize].0.clone();
                nodes.push((id.clone(), Some(parent.clone())));
                edges.push((format!("ex{step}"), id.clone(), other.clone()));
                json!({"patch": {"nodes": [{"id": id, "kind": "fn", "label": id, "parentId": parent}],
                    "edges": [{"id": format!("ex{step}"), "kind": "calls", "source": id, "target": other}]},
                    "payload": {"nodes": {id.clone(): {"step": step, "o": "q"}}}})
            }
            2 if nodes.len() > 3 => {
                let i = rng.below(nodes.len() as u64) as usize;
                let id = nodes[i].0.clone();
                // Everything below it and its edges go with it.
                let gone: Vec<String> = nodes
                    .iter()
                    .filter(|n| below(&nodes, &n.0, &id))
                    .map(|n| n.0.clone())
                    .collect();
                nodes.retain(|n| !gone.contains(&n.0));
                edges.retain(|e| !gone.contains(&e.1) && !gone.contains(&e.2));
                json!({"patch": {"removeNodes": [id]}})
            }
            3 if !edges.is_empty() => {
                let i = rng.below(edges.len() as u64) as usize;
                let (id, ..) = edges.remove(i);
                json!({"patch": {"removeEdges": [id]}})
            }
            4 => {
                let i = rng.below(nodes.len() as u64) as usize;
                json!({"patch": {"changeNodes": [{"id": nodes[i].0, "label": format!("l{step}")}]}})
            }
            5 if nodes.len() > 4 => {
                let i = rng.below(nodes.len() as u64) as usize;
                let id = nodes[i].0.clone();
                let j = rng.below(nodes.len() as u64) as usize;
                let parent = nodes[j].0.clone();
                if below(&nodes, &parent, &id) {
                    continue;
                }
                nodes[i].1 = Some(parent.clone());
                json!({"patch": {"changeNodes": [{"id": id, "parentId": parent}]}})
            }
            6 => {
                let i = rng.below(nodes.len() as u64) as usize;
                json!({"payload": {"nodes": {nodes[i].0.clone(): {"k": rng.below(4), "gone": null}}}})
            }
            7 if !edges.is_empty() => {
                let i = rng.below(edges.len() as u64) as usize;
                json!({"payload": {"edges": {edges[i].0.clone(): {"w": rng.below(3)}}}})
            }
            _ => {
                let i = rng.below(nodes.len() as u64) as usize;
                json!({"payload": {"nodes": {nodes[i].0.clone(): {"owner": null, "k2": step}}}})
            }
        };
        writes.push(w);
    }
    writes
}

#[test]
fn commit_equals_the_same_writes_one_by_one() {
    for seed in 1..=12u64 {
        let writes = workload(seed, 40);
        let mut one = session();
        let mut batched = session();
        run_one_by_one(&mut one, &writes);
        run_batch(&mut batched, &writes);
        let (a, b) = (state(&mut one), state(&mut batched));
        assert_eq!(a["source"], b["source"], "seed {seed}: the canonical graph");
        // The properties per node (a payload on an entity that was created and removed in the batch leaves no content row,
        // which one by one leaves as an id the graph lacks: the counts of those are not compared).
        let (pa, pb) = (properties(&mut one, &a), properties(&mut batched, &b));
        assert_eq!(pa, pb, "seed {seed}: the properties of the nodes");
        assert_eq!(
            content_rows(&a, "nodes"),
            content_rows(&b, "nodes"),
            "seed {seed}: content rows of the nodes"
        );
        assert_eq!(
            content_rows(&a, "edges"),
            content_rows(&b, "edges"),
            "seed {seed}: content rows of the edges"
        );
        for edge in a["source"]["edges"].as_array().unwrap() {
            let id = edge["id"].as_str().unwrap();
            let (ca, cb) = (one_edge(&mut one, id), one_edge(&mut batched, id));
            assert_eq!(ca, cb, "seed {seed}: edge {id}");
        }
    }
}

fn one_edge(s: &mut EngineSession, id: &str) -> Value {
    let d = ok(s.run_value(&json!({"op": "details", "edgeId": id, "scene": false})));
    d["properties"].clone()
}

#[test]
fn abort_leaves_the_session_byte_identical() {
    let mut s = session();
    let before = exported(&mut s);
    let content = state(&mut s);
    begin(&mut s);
    for w in workload(3, 30) {
        ok(write(&mut s, w));
    }
    let a = ok(s.run_value(&json!({"op": "batch", "action": "abort"})));
    assert_eq!(a["batch"]["aborted"], true);
    assert_eq!(exported(&mut s), before);
    assert_eq!(state(&mut s), content);
    // No batch is open any more.
    assert!(refused(commit(&mut s)).contains("No batch"));
    // And a write is accepted again outside.
    ok(s.run_value(
        &json!({"op": "patch", "patch": {"changeNodes": [{"id": "n1", "label": "z"}]}, "scene": false}),
    ));
}

#[test]
fn a_refused_write_changes_nothing_and_the_batch_goes_on() {
    let mut s = session();
    begin(&mut s);
    ok(write(
        &mut s,
        json!({"patch": {"nodes": [{"id": "a", "kind": "fn", "label": "a"}]}}),
    ));
    // Second part refused: the node `b` and the edge to a node nobody has.
    let e = refused(write(
        &mut s,
        json!({"patch": {"nodes": [{"id": "b", "kind": "fn", "label": "b"}],
        "edges": [{"id": "eb", "kind": "calls", "source": "b", "target": "nobody"}]}}),
    ));
    assert!(e.contains("nobody"), "{e}");
    refused(write(
        &mut s,
        json!({"patch": {"nodes": [{"id": "a", "kind": "fn", "label": "again"}]}}),
    ));
    refused(write(
        &mut s,
        json!({"payload": {"nodes": {"n0": {"label": "reserved"}}}}),
    ));
    refused(write(
        &mut s,
        json!({"patch": {"changeNodes": [{"id": "pkg", "parentId": "n0"}]}}),
    ));
    refused(write(&mut s, json!({"patch": {"removeNodes": ["nope"]}})));
    refused(write(
        &mut s,
        json!({"patch": {"changeEdges": [{"id": "e1", "kind": "x"}]}}),
    ));
    let answer = ok(commit(&mut s));
    let net = &answer["batch"]["net"]["patch"];
    assert_eq!(net["nodes"].as_array().unwrap().len(), 1, "{net}");
    assert_eq!(net["nodes"][0]["id"], "a");
    assert_eq!(answer["batch"]["writes"], 1);
}

#[test]
fn begin_with_another_revision_is_refused() {
    let mut s = session();
    let e = refused(s.run_value(&json!({"op": "batch", "action": "begin", "expectedRevision": 7})));
    assert!(e.contains("Stale"), "{e}");
    ok(s.run_value(&json!({"op": "batch", "action": "begin", "expectedRevision": 0})));
}

#[test]
fn writes_that_would_pass_an_open_batch_are_refused() {
    let mut s = session();
    begin(&mut s);
    refused(s.run_value(&json!({"op": "batch", "action": "begin"})));
    for request in [
        json!({"op": "patch", "patch": {"changeNodes": [{"id": "n1", "label": "z"}]}}),
        json!({"op": "payload", "set": {"nodes": {"n1": {"a": 1}}}}),
        json!({"op": "change", "payload": {"set": {"nodes": {"n1": {"a": 1}}}}}),
        json!({"op": "import", "graph": graph(), "limit": 100}),
        json!({"op": "toggle", "nodeId": "pkg"}),
        json!({"op": "keep"}),
        json!({"op": "recall", "mark": 1}),
        json!({"op": "direction", "direction": "tb"}),
        json!({"op": "layout"}),
        json!({"op": "unknownOperation"}),
    ] {
        assert!(refused(s.run_value(&request)).contains("A batch is open"));
    }
    // Reads see the last committed state.
    ok(write(
        &mut s,
        json!({"patch": {"nodes": [{"id": "a", "kind": "fn", "label": "a"}]}}),
    ));
    let q = s.run_value(&json!({"op": "details", "nodeId": "a", "scene": false}));
    assert_eq!(q["ok"], false);
    ok(s.run_value(&json!({"op": "batch", "action": "abort"})));
    // Without a session the stateless dispatch refuses the operation.
    let answer = arqlet_runtime::dispatch(&json!({"op": "batch", "action": "begin"}).to_string());
    assert!(answer.contains("needs a resident session"), "{answer}");
}

#[test]
fn removal_takes_what_the_batch_added_below_it_and_replace_works() {
    let writes = vec![
        json!({"patch": {"nodes": [{"id": "c", "kind": "fn", "label": "c", "parentId": "pkg"}],
            "edges": [{"id": "ec", "kind": "calls", "source": "c", "target": "n6"}]}}),
        // An edge from a node of pkg2 to a node added under pkg, then pkg goes (n0..n4 and c with it).
        json!({"patch": {"edges": [{"id": "ec2", "kind": "calls", "source": "n6", "target": "c"}]}}),
        json!({"patch": {"removeNodes": ["pkg"]}}),
        // n6 is removed and added again with another label, and a node is added under it.
        json!({"patch": {"removeNodes": ["n6"]}}),
        json!({"patch": {"nodes": [{"id": "n6", "kind": "fn", "label": "again", "parentId": "pkg2"}]}}),
        json!({"patch": {"nodes": [{"id": "d", "kind": "fn", "label": "d", "parentId": "n6"}]}}),
    ];
    let mut one = session();
    let mut batched = session();
    run_one_by_one(&mut one, &writes);
    run_batch(&mut batched, &writes);
    assert_eq!(state(&mut one)["source"], state(&mut batched)["source"]);
}

#[test]
fn the_bulk_property_patch_is_one_content_revision_and_no_layout() {
    let mut s = session();
    let before = revision(&mut s);
    let layout_before =
        ok(s.run_value(&json!({"op": "export"})))["snapshot"]["layoutVersion"].clone();
    let c0 = ok(s.run_value(&json!({"op": "content"})))["contentRevision"]
        .as_u64()
        .unwrap();
    let a = ok(s.run_value(&json!({"op": "batch", "action": "properties", "merge": {
        "nodes": {"n0": {"owner": null, "tags": [7], "meta": {"y": null}}, "n2": {"h": "abc"}, "n3": {"h": "def"}},
        "edges": {"e1": {"w": 1}}}})));
    assert_eq!(a["contentRevision"], c0 + 1);
    assert_eq!(a["entities"], 4);
    assert_eq!(revision(&mut s), before);
    assert_eq!(
        ok(s.run_value(&json!({"op": "export"})))["snapshot"]["layoutVersion"],
        layout_before
    );
    let d = ok(s.run_value(&json!({"op": "details", "nodeId": "n0", "scene": false}))).to_string();
    assert!(
        d.contains("\"tags\":[7]") && d.contains("\"meta\":{\"x\":1}") && !d.contains("owner"),
        "{d}"
    );
    // Nothing to change: no revision.
    let a = ok(s.run_value(
        &json!({"op": "batch", "action": "properties", "merge": {"nodes": {"n2": {"h": "abc"}}}}),
    ));
    assert_eq!(a["changed"], false);
    assert_eq!(a["contentRevision"], c0 + 1);
    // It is one group in the change log.
    let log = ok(s.run_value(&json!({"op": "changesSince", "sequence": 0})));
    assert!(log.to_string().contains("abc"));
}

/// The content rows of the nodes (or edges) the graph has (a row of an id the graph lacks is kept by the writes one by one and
/// not by a batch, when the entity was created and removed inside it).
fn content_rows(st: &Value, part: &str) -> Value {
    let ids: std::collections::BTreeSet<&str> = st["source"][part]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap())
        .collect();
    let rows = st["content"][part].clone();
    let rows = rows.as_object().cloned().unwrap_or_default();
    Value::Object(
        rows.into_iter()
            .filter(|(k, _)| ids.contains(k.as_str()))
            .collect(),
    )
}

/// Runs a write on both routes and says the two agree on whether it is accepted.
fn both(one: &mut EngineSession, batch: &mut EngineSession, w: Value) -> bool {
    let a = if let Some(p) = w.get("patch") {
        one.run_value(&json!({"op": "patch", "patch": p, "scene": false}))["ok"] == true
    } else {
        true
    };
    let b = write(batch, w.clone())["ok"] == true;
    assert_eq!(a, b, "one by one and the batch disagree on {w}");
    a
}

fn pair() -> (EngineSession, EngineSession) {
    let (one, mut batched) = (session(), session());
    begin(&mut batched);
    (one, batched)
}

fn same_end(mut one: EngineSession, mut batched: EngineSession) {
    ok(commit(&mut batched));
    let (a, b) = (state(&mut one), state(&mut batched));
    assert_eq!(a["source"], b["source"]);
    assert_eq!(content_rows(&a, "nodes"), content_rows(&b, "nodes"));
    assert_eq!(content_rows(&a, "edges"), content_rows(&b, "edges"));
}

#[test]
fn what_a_removal_cascades_over_is_gone_for_later_writes() {
    let (mut one, mut b) = pair();
    assert!(both(
        &mut one,
        &mut b,
        json!({"patch": {"removeNodes": ["pkg"]}})
    ));
    // (B) moving a cascaded child, (A) an edge to it, a removal of it, a change of it: all refused on both routes.
    assert!(!both(
        &mut one,
        &mut b,
        json!({"patch": {"changeNodes": [{"id": "n1", "parentId": "pkg2"}]}})
    ));
    assert!(!both(
        &mut one,
        &mut b,
        json!({"patch": {"edges": [{"id": "ex", "kind": "calls", "source": "n1", "target": "n6"}]}})
    ));
    assert!(!both(
        &mut one,
        &mut b,
        json!({"patch": {"removeNodes": ["n1"]}})
    ));
    assert!(!both(
        &mut one,
        &mut b,
        json!({"patch": {"changeNodes": [{"id": "n2", "label": "x"}]}})
    ));
    assert!(!both(
        &mut one,
        &mut b,
        json!({"patch": {"removeEdges": ["e2"]}})
    ));
    // (C) the id of a cascaded edge is free again; so is the id of a cascaded node.
    assert!(both(
        &mut one,
        &mut b,
        json!({"patch": {"edges": [{"id": "e2", "kind": "calls", "source": "n5", "target": "n6"}]}})
    ));
    assert!(both(
        &mut one,
        &mut b,
        json!({"patch": {"nodes": [{"id": "n1", "kind": "fn", "label": "again", "parentId": "pkg2"}]}})
    ));
    same_end(one, b);
}

#[test]
fn a_node_removed_and_added_again_takes_payload_and_children() {
    // (b) payload on a re-added id; (c) a child created under a replaced parent.
    let writes = vec![
        json!({"patch": {"removeNodes": ["pkg2"]}}),
        json!({"patch": {"nodes": [{"id": "pkg2", "kind": "package", "label": "new"}]}}),
        json!({"payload": {"nodes": {"pkg2": {"a": 1}}}}),
        json!({"patch": {"nodes": [{"id": "child", "kind": "fn", "label": "c", "parentId": "pkg2"}]}}),
        json!({"payload": {"nodes": {"child": {"b": 2}}}}),
    ];
    let (mut one, mut b) = (session(), session());
    run_one_by_one(&mut one, &writes);
    run_batch(&mut b, &writes);
    let (x, y) = (state(&mut one), state(&mut b));
    assert_eq!(x["source"], y["source"]);
    assert_eq!(properties(&mut one, &x), properties(&mut b, &y));
}

#[test]
fn an_edge_removed_added_and_removed_again() {
    // (d)
    let writes = vec![
        json!({"patch": {"removeEdges": ["e3"]}}),
        json!({"patch": {"edges": [{"id": "e3", "kind": "uses", "source": "n0", "target": "n7"}]}}),
        json!({"patch": {"removeEdges": ["e3"]}}),
        json!({"patch": {"edges": [{"id": "e3", "kind": "calls", "source": "n3", "target": "n4"}]}}),
        json!({"patch": {"removeEdges": ["e3"]}}),
    ];
    let (mut one, mut b) = (session(), session());
    run_one_by_one(&mut one, &writes);
    run_batch(&mut b, &writes);
    assert_eq!(state(&mut one)["source"], state(&mut b)["source"]);
}

#[test]
fn merge_patch_edge_cases_in_the_net_change() {
    let mut s = session();
    begin(&mut s);
    // (e) a null on a nested key that is absent, and on an object that is absent.
    ok(write(
        &mut s,
        json!({"payload": {"nodes": {"n0": {"meta": {"nope": null}}, "n2": {"o": {"a": null, "b": 1}}}}}),
    ));
    let a = ok(commit(&mut s));
    let p = &a["batch"]["net"]["payload"]["nodes"];
    assert!(p.get("n0").is_none(), "{p}");
    assert_eq!(p["n2"], json!({"o": {"b": 1}}));
    // (f) an array replaced whole and set back to its start: nothing, an empty net.
    begin(&mut s);
    ok(write(
        &mut s,
        json!({"payload": {"nodes": {"n0": {"tags": [9]}}}}),
    ));
    ok(write(
        &mut s,
        json!({"payload": {"nodes": {"n0": {"tags": [1, 2, 3]}}}}),
    ));
    let a = ok(commit(&mut s));
    assert_eq!(a["batch"]["empty"], true, "{a}");
}

#[test]
fn payload_on_a_cascade_removed_entity_is_kept_and_not_in_the_net() {
    // (g) one by one the content row stays (an id the graph lacks); the net change does not carry it.
    let (mut one, mut b) = (session(), session());
    ok(one.run_value(&json!({"op": "patch", "patch": {"removeNodes": ["pkg"]}, "scene": false})));
    ok(one.run_value(&json!({"op": "payload", "set": {"nodes": {"n1": {"k": 1}}}})));
    begin(&mut b);
    ok(write(&mut b, json!({"patch": {"removeNodes": ["pkg"]}})));
    ok(write(
        &mut b,
        json!({"payload": {"nodes": {"n1": {"k": 1}}}}),
    ));
    let a = ok(commit(&mut b));
    assert!(a["batch"]["net"]["payload"].get("nodes").is_none(), "{a}");
    let (x, y) = (state(&mut one), state(&mut b));
    assert_eq!(x["source"], y["source"]);
    assert_eq!(x["content"]["nodes"], y["content"]["nodes"]);
}

#[test]
fn containment_cycles_are_refused_at_the_write() {
    let mut s = session();
    begin(&mut s);
    // (h) a move through a created node: c under n0, then n0 under c.
    ok(write(
        &mut s,
        json!({"patch": {"nodes": [{"id": "c", "kind": "fn", "label": "c", "parentId": "n0"}]}}),
    ));
    let e = refused(write(
        &mut s,
        json!({"patch": {"changeNodes": [{"id": "n0", "parentId": "c"}]}}),
    ));
    assert!(e.contains("Containment cycle"), "{e}");
    // Two added nodes that are each other's parents, in one write.
    let e = refused(write(
        &mut s,
        json!({"patch": {"nodes": [
        {"id": "a", "kind": "fn", "label": "a", "parentId": "b"},
        {"id": "b", "kind": "fn", "label": "b", "parentId": "a"}]}}),
    ));
    assert!(e.contains("Containment cycle"), "{e}");
    ok(commit(&mut s));
}

/// #497: with `journal: true` the commit answers the `change` it applied. Running that one change on a second session at the
/// same start gives the same state and revision (a host journals one entry per commit, not one per write).
#[test]
fn commit_replay_is_one_change_with_the_same_result() {
    let mut a = session();
    let mut b = session();
    begin(&mut a);
    ok(write(
        &mut a,
        json!({"patch": {"nodes": [{"id": "y", "kind": "fn", "label": "y", "parentId": "pkg"}]},
               "payload": {"nodes": {"y": {"a": 1}}}}),
    ));
    ok(write(
        &mut a,
        json!({"payload": {"nodes": {"n0": {"owner": null, "z": 3}}}}),
    ));
    let answer = ok(
        a.run_value(&json!({"op": "batch", "action": "commit", "scene": false, "journal": true}))
    );
    let replay = answer["batch"]["replay"].clone();
    assert_eq!(replay["op"], "change", "{replay}");
    ok(b.run_value(&replay));
    assert_eq!(state(&mut a), state(&mut b));
    assert_eq!(revision(&mut a), revision(&mut b));
    // Without the flag the answer has no replay.
    begin(&mut a);
    ok(write(
        &mut a,
        json!({"payload": {"nodes": {"n1": {"q": 1}}}}),
    ));
    let plain = ok(commit(&mut a));
    assert!(plain["batch"].get("replay").is_none(), "{plain}");
}

// ---- #509: the open batch counts in the session's weight; an optional limit per batch ----

fn node_write(name: &str) -> Value {
    json!({"patch": {"nodes": [{"id": name, "kind": "fn", "label": name, "parentId": "pkg"}],
        "edges": [{"id": format!("e-{name}"), "kind": "calls", "source": "n1", "target": name}]},
        "payload": {"nodes": {name: {"note": "x".repeat(200)}}}})
}

fn batch_part(s: &mut EngineSession) -> Option<u64> {
    ok(s.run_value(&json!({"op": "memory"})))["parts"]["batch"].as_u64()
}

#[test]
fn an_open_batch_is_part_of_the_weight_and_leaves_with_commit_and_abort() {
    let mut s = session();
    let none = s.heap_estimate();
    assert_eq!(batch_part(&mut s), None);
    begin(&mut s);
    let begun = s.heap_estimate();
    assert_eq!(batch_part(&mut s), Some(0));
    let mut last = begun;
    for i in 0..5 {
        ok(write(&mut s, node_write(&format!("w{i}"))));
        let now = s.heap_estimate();
        assert!(now > last + 200, "write {i}: {now} after {last}");
        assert_eq!(now, s.heap_estimate_fresh());
        last = now;
    }
    assert_eq!(batch_part(&mut s), Some((last - begun) as u64));
    // Writing the same entity again replaces its entry: it does not count twice.
    ok(write(
        &mut s,
        json!({"payload": {"nodes": {"w0": {"note": "y".repeat(200)}}}}),
    ));
    assert!(
        s.heap_estimate() < last + 64,
        "{} after {last}",
        s.heap_estimate()
    );
    // A refused write changes nothing.
    let held = s.heap_estimate();
    refused(write(&mut s, json!({"patch": {"removeNodes": ["nope"]}})));
    assert_eq!(s.heap_estimate(), held);
    // Abort drops back to what `begin` left.
    ok(s.run_value(&json!({"op": "batch", "action": "abort"})));
    assert_eq!(s.heap_estimate(), begun);
    assert_eq!(batch_part(&mut s), None);
    // Commit drops it too: the part is gone, the session holds the entities instead.
    begin(&mut s);
    ok(write(&mut s, node_write("c0")));
    assert!(batch_part(&mut s).unwrap() > 200);
    ok(commit(&mut s));
    assert_eq!(batch_part(&mut s), None);
    assert!(s.heap_estimate() > none);
    assert_eq!(s.heap_estimate(), s.heap_estimate_fresh());
}

#[test]
fn a_batch_limit_refuses_and_leaves_the_batch_as_it_was() {
    let mut s = session();
    // Absent: no field in the answer, no limit.
    let plain = begin(&mut s);
    assert!(plain["batch"].get("maxWrites").is_none() && plain["batch"].get("maxBytes").is_none());
    ok(s.run_value(&json!({"op": "batch", "action": "abort"})));

    let begun = ok(s.run_value(&json!({"op": "batch", "action": "begin", "maxWrites": 2})));
    assert_eq!(begun["batch"]["maxWrites"], 2);
    ok(write(&mut s, node_write("a")));
    ok(write(&mut s, node_write("b")));
    let (heap, before) = (s.heap_estimate(), exported(&mut s));
    let answer = write(&mut s, node_write("c"));
    assert_eq!(answer["ok"], false, "{answer}");
    assert_eq!(answer["error"], "batchTooLarge");
    assert_eq!(answer["limit"], "maxWrites");
    assert_eq!(
        (answer["max"].clone(), answer["writes"].clone()),
        (json!(2), json!(2))
    );
    assert_eq!(s.heap_estimate(), heap);
    assert_eq!(exported(&mut s), before);
    // The batch is still open, and its net change is that of the two writes.
    let done = ok(commit(&mut s));
    assert_eq!(done["batch"]["writes"], 2);
    assert_eq!(done["batch"]["net"]["counts"]["nodesCreated"], 2);

    // Bytes: a first write fits, a large one does not, a small one fits afterwards.
    ok(s.run_value(&json!({"op": "batch", "action": "begin", "maxBytes": 3000})));
    ok(write(&mut s, node_write("d")));
    let heap = s.heap_estimate();
    let answer = write(
        &mut s,
        json!({"payload": {"nodes": {"n3": {"blob": "z".repeat(5000)}}}}),
    );
    assert_eq!(
        (
            answer["ok"].clone(),
            answer["error"].clone(),
            answer["limit"].clone()
        ),
        (json!(false), json!("batchTooLarge"), json!("maxBytes"))
    );
    assert_eq!(answer["max"], 3000);
    assert!(answer["wanted"].as_u64().unwrap() > 3000);
    assert_eq!(s.heap_estimate(), heap);
    ok(write(
        &mut s,
        json!({"payload": {"nodes": {"n3": {"k": 1}}}}),
    ));
    let done = ok(commit(&mut s));
    assert_eq!(done["batch"]["net"]["counts"]["payloadNodes"], 2);

    // Not a number: refused, and no batch is opened.
    let e = refused(s.run_value(&json!({"op": "batch", "action": "begin", "maxBytes": "big"})));
    assert!(e.contains("maxBytes"), "{e}");
    begin(&mut s);
}
