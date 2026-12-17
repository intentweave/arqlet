//! #913 (provisional): a full reload as a bulk import, `build` of column batches. Acceptance: open (`begin`), append batches as
//! columns (JSON), as binary frames (a framed call) or through the Rust call, seal: the session is the one `import` of the same
//! graph (nodes and edges in id order) makes, byte for byte (the answer, the export), for batches of 1, 1000 and everything, and
//! every form gives the same as the rows' JSON batches. Refusals are by name and leave the buffer as it was.
use arqlet_model::{EdgePorts, GraphColumns, Port, PortSide};
use arqlet_runtime::build_frame;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], true, "{answer}");
    answer
}

fn refused(answer: &Value, needle: &str) {
    assert_eq!(answer["ok"], false, "{answer}");
    let error = answer["error"].as_str().unwrap();
    assert!(error.contains(needle), "{error}");
}

/// The graph as rows of strings: containers, a cycle, a self-loop, parallel edges, weights, unresolved edges, a non-ASCII id and
/// label, an empty label.
struct Rows {
    node_ids: Vec<String>,
    node_kinds: Vec<String>,
    node_labels: Vec<String>,
    node_parents: Vec<Option<String>>,
    edge_ids: Vec<String>,
    edge_kinds: Vec<String>,
    edge_sources: Vec<String>,
    edge_targets: Vec<Option<String>>,
    edge_weights: Vec<Option<u32>>,
}

fn rows(nodes: usize, edges: usize) -> Rows {
    let mut r = Rows {
        node_ids: vec![],
        node_kinds: vec![],
        node_labels: vec![],
        node_parents: vec![],
        edge_ids: vec![],
        edge_kinds: vec![],
        edge_sources: vec![],
        edge_targets: vec![],
        edge_weights: vec![],
    };
    for g in 0..5 {
        r.node_ids.push(format!("g{g}"));
        r.node_kinds.push("group".into());
        r.node_labels.push(format!("Gruppe {g}"));
        r.node_parents.push(None);
    }
    for i in 0..nodes {
        r.node_ids.push(format!("n{i:05}"));
        r.node_kinds.push("fn".into());
        r.node_labels.push(match i % 7 {
            0 => String::new(),
            1 => format!("\u{c4}rger \u{1f600} {i}"),
            _ => format!("node {i}"),
        });
        r.node_parents
            .push((i % 3 == 0).then(|| format!("g{}", i % 5)));
    }
    r.node_ids.push("\u{e9}".into());
    r.node_kinds.push("fn".into());
    r.node_labels.push("accent".into());
    r.node_parents.push(None);
    for j in 0..edges {
        r.edge_ids.push(format!("e{j:05}"));
        r.edge_kinds
            .push(if j % 4 == 0 { "owns" } else { "calls" }.into());
        r.edge_sources.push(format!("n{:05}", j % nodes));
        r.edge_targets.push(match j {
            _ if j % 97 == 0 => None,
            _ if j % 50 == 0 => Some(format!("n{:05}", j % nodes)),
            _ => Some(format!("n{:05}", (j * 7 + 1) % nodes)),
        });
        r.edge_weights
            .push((j % 5 == 0).then_some((j % 9 + 1) as u32));
    }
    r
}

fn node_json(r: &Rows, i: usize) -> Value {
    json!({"id": r.node_ids[i], "kind": r.node_kinds[i], "label": r.node_labels[i], "parentId": r.node_parents[i]})
}

fn edge_json(r: &Rows, j: usize) -> Value {
    let mut e = json!({"id": r.edge_ids[j], "kind": r.edge_kinds[j], "source": r.edge_sources[j], "target": r.edge_targets[j]});
    if let Some(w) = r.edge_weights[j] {
        e["weight"] = json!(w);
    }
    e
}

fn ports() -> (Vec<Port>, Vec<EdgePorts>) {
    let port = |id: &str, node: &str, side, offset| Port {
        id: id.into(),
        node_id: node.into(),
        side,
        offset,
        row: None,
        forwards: Vec::new(),
    };
    (
        vec![
            port("p2", "n00008", PortSide::Left, 0.25),
            port("p1", "n00001", PortSide::Right, 0.5),
        ],
        vec![EdgePorts {
            edge_id: "e00001".into(),
            source_port: Some("p1".into()),
            target_port: Some("p2".into()),
            source_stands_for: Vec::new(),
            target_stands_for: Vec::new(),
        }],
    )
}

fn sorted_by_id(mut rows: Vec<Value>) -> Vec<Value> {
    rows.sort_by(|a, b| {
        a["id"]
            .as_str()
            .unwrap()
            .as_bytes()
            .cmp(b["id"].as_str().unwrap().as_bytes())
    });
    rows
}

/// The oracle: `import` of the whole graph, sorted by id, with its ports.
fn imported(r: &Rows) -> (EngineSession, Value) {
    let (p, ep) = ports();
    let mut ports = serde_json::to_value(&p).unwrap();
    ports
        .as_array_mut()
        .unwrap()
        .sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    let nodes = sorted_by_id((0..r.node_ids.len()).map(|i| node_json(r, i)).collect());
    let edges = sorted_by_id((0..r.edge_ids.len()).map(|j| edge_json(r, j)).collect());
    let mut s = EngineSession::new();
    let answer = ok(s.run_value(&json!({"op": "import", "graph": {"nodes": nodes, "edges": edges,
        "ports": ports, "edgePorts": serde_json::to_value(&ep).unwrap()}, "limit": 100, "scene": false})));
    (s, answer)
}

#[derive(Clone, Copy, Debug)]
enum Form {
    JsonRows,
    JsonColumns,
    Frame,
    RustColumns,
}

fn slice<T: Clone>(v: &[T], from: usize, size: usize) -> Vec<T> {
    v.iter().skip(from).take(size).cloned().collect()
}

/// The batches of `size` entries: the nodes and edges `[k * size ..]`; the ports come with the first batch.
fn build(r: &Rows, size: usize, form: Form) -> (EngineSession, Value) {
    let mut s = EngineSession::new();
    let id = ok(s.run_value(&json!({"op": "build", "action": "begin"})))["build"]["buildId"]
        .as_u64()
        .unwrap();
    let batches = r.node_ids.len().max(r.edge_ids.len()).div_ceil(size);
    for k in 0..batches {
        let at = k * size;
        let (p, ep) = if k == 0 { ports() } else { (vec![], vec![]) };
        let c = |v: &Vec<String>| slice(v, at, size);
        let cn = |v: &Vec<Option<String>>| slice(v, at, size);
        let answer = match form {
            Form::JsonRows => {
                let nodes: Vec<Value> = (at..(at + size).min(r.node_ids.len()))
                    .map(|i| node_json(r, i))
                    .collect();
                let edges: Vec<Value> = (at..(at + size).min(r.edge_ids.len()))
                    .map(|j| edge_json(r, j))
                    .collect();
                let mut req = json!({"op": "build", "action": "append", "buildId": id, "seq": k, "nodes": nodes, "edges": edges});
                if k == 0 {
                    req["ports"] = serde_json::to_value(&p).unwrap();
                    req["edgePorts"] = serde_json::to_value(&ep).unwrap();
                }
                s.run_value(&req)
            }
            Form::JsonColumns => {
                let mut req = json!({"op": "build", "action": "append", "buildId": id, "seq": k, "columns": {
                    "nodeIds": c(&r.node_ids), "nodeKinds": c(&r.node_kinds), "nodeLabels": c(&r.node_labels),
                    "nodeParents": cn(&r.node_parents),
                    "edgeIds": c(&r.edge_ids), "edgeKinds": c(&r.edge_kinds), "edgeSources": c(&r.edge_sources),
                    "edgeTargets": cn(&r.edge_targets), "edgeWeights": slice(&r.edge_weights, at, size)}});
                if k == 0 {
                    req["ports"] = serde_json::to_value(&p).unwrap();
                    req["edgePorts"] = serde_json::to_value(&ep).unwrap();
                }
                s.run_value(&req)
            }
            Form::Frame => {
                let weights = slice(&r.edge_weights, at, size);
                let frame = build_frame::encode(&GraphColumns {
                    node_ids: &c(&r.node_ids),
                    node_kinds: &c(&r.node_kinds),
                    node_labels: &c(&r.node_labels),
                    node_parents: &cn(&r.node_parents),
                    edge_ids: &c(&r.edge_ids),
                    edge_kinds: &c(&r.edge_kinds),
                    edge_sources: &c(&r.edge_sources),
                    edge_targets: &cn(&r.edge_targets),
                    edge_weights: &weights,
                })
                .unwrap();
                let mut req = json!({"op": "build", "action": "append", "buildId": id, "seq": k, "bytes": true});
                if k == 0 {
                    req["ports"] = serde_json::to_value(&p).unwrap();
                    req["edgePorts"] = serde_json::to_value(&ep).unwrap();
                }
                let (answer, out) = s.run_framed(&req.to_string(), &frame);
                assert!(out.is_none());
                serde_json::from_str(&answer).unwrap()
            }
            Form::RustColumns => {
                let weights = slice(&r.edge_weights, at, size);
                s.build_append_columns(
                    id,
                    k as u64,
                    GraphColumns {
                        node_ids: &c(&r.node_ids),
                        node_kinds: &c(&r.node_kinds),
                        node_labels: &c(&r.node_labels),
                        node_parents: &cn(&r.node_parents),
                        edge_ids: &c(&r.edge_ids),
                        edge_kinds: &c(&r.edge_kinds),
                        edge_sources: &c(&r.edge_sources),
                        edge_targets: &cn(&r.edge_targets),
                        edge_weights: &weights,
                    },
                    p,
                    ep,
                )
            }
        };
        ok(answer);
    }
    let answer = ok(s.run_value(
        &json!({"op": "build", "action": "seal", "buildId": id, "limit": 100, "scene": false}),
    ));
    (s, answer)
}

fn same_as_import(
    built: &mut (EngineSession, Value),
    whole: &mut (EngineSession, Value),
    what: &str,
) {
    let mut answer = built.1.clone();
    assert_eq!(answer["build"]["sealed"], true, "{what}: {answer}");
    answer.as_object_mut().unwrap().remove("build");
    assert_eq!(answer, whole.1, "{what}");
    let (a, b) = (
        built.0.run_value(&json!({"op": "export"})),
        whole.0.run_value(&json!({"op": "export"})),
    );
    assert!(a.to_string() == b.to_string(), "{what}: the export differs");
}

#[test]
fn every_form_and_batch_size_equals_the_import_of_the_whole_graph() {
    let r = rows(600, 1500);
    let mut whole = imported(&r);
    for form in [
        Form::JsonRows,
        Form::JsonColumns,
        Form::Frame,
        Form::RustColumns,
    ] {
        for size in [1, 1000, usize::MAX / 2] {
            let mut built = build(&r, size, form);
            same_as_import(
                &mut built,
                &mut whole,
                &format!("{form:?}, batches of {size}"),
            );
        }
    }
}

fn open(s: &mut EngineSession) -> u64 {
    ok(s.run_value(&json!({"op": "build", "action": "begin"})))["build"]["buildId"]
        .as_u64()
        .unwrap()
}

fn col_batch(id: u64, seq: u64, columns: Value) -> Value {
    json!({"op": "build", "action": "append", "buildId": id, "seq": seq, "columns": columns})
}

fn small() -> Value {
    json!({"nodeIds": ["a", "b"], "nodeKinds": ["k", "k"], "nodeLabels": ["A", "B"], "nodeParents": [null, "a"],
        "edgeIds": ["ab"], "edgeKinds": ["calls"], "edgeSources": ["a"], "edgeTargets": ["b"]})
}

#[test]
fn a_column_of_the_wrong_length_is_refused_by_name_and_the_buffer_stays() {
    let mut s = EngineSession::new();
    let id = open(&mut s);
    for (column, value) in [
        ("nodeKinds", json!(["k"])),
        ("nodeLabels", json!([])),
        ("nodeParents", json!([null])),
        ("edgeKinds", json!([])),
        ("edgeSources", json!(["a", "a"])),
        ("edgeTargets", json!([])),
        ("edgeWeights", json!([1, 2])),
    ] {
        let mut columns = small();
        columns[column] = value;
        let answer = s.run_value(&col_batch(id, 0, columns));
        refused(&answer, "Column length mismatch");
        refused(&answer, &format!("column {column} "));
    }
    let mut columns = small();
    columns["nodeFoo"] = json!([]);
    refused(
        &s.run_value(&col_batch(id, 0, columns)),
        "no column \"nodeFoo\"",
    );
    let mut columns = small();
    columns["nodeIds"] = json!(["a", 7]);
    refused(
        &s.run_value(&col_batch(id, 0, columns)),
        "column nodeIds entry 1",
    );
    // Nothing was taken: batch 0 is still the next one.
    assert_eq!(
        ok(s.run_value(&col_batch(id, 0, small())))["build"]["next"],
        1
    );
    // The Rust call refuses a column of the wrong length too.
    let answer = s.build_append_columns(
        id,
        1,
        GraphColumns::<&str> {
            node_ids: &["x"],
            ..Default::default()
        },
        vec![],
        vec![],
    );
    refused(&answer, "Column length mismatch");
    refused(&answer, "node_kinds");
}

#[test]
fn a_damaged_frame_or_an_unexpected_buffer_is_refused_and_nothing_is_taken() {
    let mut s = EngineSession::new();
    let id = open(&mut s);
    let frame = build_frame::encode(&GraphColumns::<&str> {
        node_ids: &["a"],
        node_kinds: &["k"],
        node_labels: &["A"],
        node_parents: &[None],
        ..Default::default()
    })
    .unwrap();
    let request =
        json!({"op": "build", "action": "append", "buildId": id, "seq": 0, "bytes": true})
            .to_string();
    let (answer, _) = s.run_framed(&request, &frame[..frame.len() - 1]);
    let answer: Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(answer["error"], "badBinary", "{answer}");
    let (answer, _) = s.run_framed(&request, &[]);
    assert_eq!(
        serde_json::from_str::<Value>(&answer).unwrap()["error"],
        "badBinary"
    );
    // A buffer beside any other append is not expected.
    let plain = json!({"op": "build", "action": "append", "buildId": id, "seq": 0}).to_string();
    let (answer, _) = s.run_framed(&plain, &frame);
    assert_eq!(
        serde_json::from_str::<Value>(&answer).unwrap()["error"],
        "unexpectedBytes"
    );
    // The good one is still batch 0.
    let (answer, _) = s.run_framed(&request, &frame);
    assert_eq!(
        serde_json::from_str::<Value>(&answer).unwrap()["build"]["next"],
        1
    );
}

#[test]
fn duplicate_ids_across_batches_and_unknown_ends_are_refused_at_the_seal_as_import_does() {
    let seal = |s: &mut EngineSession, id| {
        s.run_value(
            &json!({"op": "build", "action": "seal", "buildId": id, "limit": 100, "scene": false}),
        )
    };
    // The same node in two batches.
    let mut s = EngineSession::new();
    let id = open(&mut s);
    ok(s.run_value(&col_batch(id, 0, small())));
    ok(s.run_value(&col_batch(id, 1, json!({"nodeIds": ["a"], "nodeKinds": ["k"], "nodeLabels": ["again"], "nodeParents": [null]}))));
    let answer = seal(&mut s, id);
    refused(&answer, "duplicate");
    let mut import = EngineSession::new();
    let imported = import.run_value(&json!({"op": "import", "limit": 100, "scene": false, "graph": {
        "nodes": [{"id": "a", "kind": "k", "label": "A", "parentId": null}, {"id": "a", "kind": "k", "label": "x", "parentId": null}], "edges": []}}));
    assert_eq!(answer["error"], imported["error"]);
    // The buffer is open still: abort clears it.
    assert_eq!(
        ok(s.run_value(&json!({"op": "build", "action": "abort", "buildId": id})))["build"]
            ["aborted"],
        true
    );
    // An edge to an unknown node is refused as import refuses it; an edge with no target is left out, not refused.
    let mut s = EngineSession::new();
    let id = open(&mut s);
    let mut columns = small();
    columns["edgeTargets"] = json!(["zz"]);
    ok(s.run_value(&col_batch(id, 0, columns)));
    let answer = seal(&mut s, id);
    let imported = EngineSession::new().run_value(
        &json!({"op": "import", "limit": 100, "scene": false, "graph": {
        "nodes": [{"id": "a", "kind": "k", "label": "A", "parentId": null}],
        "edges": [{"id": "ab", "kind": "calls", "source": "a", "target": "zz"}]}}),
    );
    assert_eq!(answer["ok"], imported["ok"], "{answer} {imported}");
    let mut s = EngineSession::new();
    let id = open(&mut s);
    let mut columns = small();
    columns["edgeTargets"] = json!([null]);
    ok(s.run_value(&col_batch(id, 0, columns)));
    ok(seal(&mut s, id));
}

#[test]
fn a_retried_column_batch_is_taken_once_and_the_budget_counts_the_columns() {
    let mut s = EngineSession::new();
    let id = open(&mut s);
    ok(s.run_value(&col_batch(id, 0, small())));
    let again = ok(s.run_value(&col_batch(id, 0, small())));
    assert_eq!(again["build"]["duplicate"], true);
    let mut other = small();
    other["nodeLabels"] = json!(["A", "changed"]);
    refused(&s.run_value(&col_batch(id, 0, other)), "other contents");
    // The same batch as rows costs the same in the budget.
    let rows = json!({"op": "build", "action": "begin"});
    let mut a = EngineSession::new();
    let mut b = EngineSession::new();
    let (ia, ib) = (
        ok(a.run_value(&rows))["build"]["buildId"].as_u64().unwrap(),
        ok(b.run_value(&rows))["build"]["buildId"].as_u64().unwrap(),
    );
    let by_columns = ok(a.run_value(&col_batch(ia, 0, small())))["build"]["bytes"].clone();
    let by_rows = ok(b.run_value(&json!({"op": "build", "action": "append", "buildId": ib, "seq": 0,
        "nodes": [{"id": "a", "kind": "k", "label": "A", "parentId": null}, {"id": "b", "kind": "k", "label": "B", "parentId": "a"}],
        "edges": [{"id": "ab", "kind": "calls", "source": "a", "target": "b"}]})))["build"]["bytes"].clone();
    assert_eq!(by_columns, by_rows);
    let mut c = EngineSession::new();
    let answer = c.run_value(&json!({"op": "build", "action": "begin", "budget": {"bytes": 10}}));
    let ic = answer["build"]["buildId"].as_u64().unwrap();
    let answer = c.run_value(&col_batch(ic, 0, small()));
    assert_eq!(answer["error"], "tooLarge", "{answer}");
}

fn weighted(weight: u32) -> (Value, Vec<u8>) {
    let weights = [Some(weight)];
    let frame = build_frame::encode(&GraphColumns::<&str> {
        node_ids: &["a", "b"],
        node_kinds: &["k", "k"],
        node_labels: &["A", "B"],
        node_parents: &[None, None],
        edge_ids: &["ab"],
        edge_kinds: &["calls"],
        edge_sources: &["a"],
        edge_targets: &[Some("b")],
        edge_weights: &weights,
    })
    .unwrap();
    let mut columns = small();
    columns["edgeWeights"] = json!([weight]);
    columns["nodeParents"] = json!([null, null]);
    (columns, frame)
}

#[test]
fn a_weight_of_two_to_the_32_minus_1_is_refused_in_every_form_and_the_one_below_is_taken_in_all() {
    // 4294967295 is none in a frame: JSON columns, the Rust call and the frame writer all refuse it.
    let (columns, _) = weighted(u32::MAX - 1);
    let mut s = EngineSession::new();
    let id = open(&mut s);
    let mut bad = columns.clone();
    bad["edgeWeights"] = json!([u32::MAX]);
    refused(&s.run_value(&col_batch(id, 0, bad)), "below 2^32 - 1");
    let w = [Some(u32::MAX)];
    let cols = GraphColumns::<&str> {
        node_ids: &["a"],
        node_kinds: &["k"],
        node_labels: &["A"],
        node_parents: &[None],
        edge_ids: &["e"],
        edge_kinds: &["k"],
        edge_sources: &["a"],
        edge_targets: &[Some("a")],
        edge_weights: &w,
    };
    refused(
        &s.build_append_columns(id, 0, cols, vec![], vec![]),
        "below 2^32 - 1",
    );
    assert!(build_frame::encode(&cols).is_err());
    // The largest weight there is: the same answer in all forms.
    let run = |form: u8| {
        let (columns, frame) = weighted(u32::MAX - 1);
        let mut s = EngineSession::new();
        let id = open(&mut s);
        match form {
            0 => ok(s.run_value(&col_batch(id, 0, columns))),
            1 => {
                let h = json!({"op": "build", "action": "append", "buildId": id, "seq": 0, "bytes": true});
                ok(serde_json::from_str(&s.run_framed(&h.to_string(), &frame).0).unwrap())
            }
            _ => ok(s.run_value(&json!({"op": "build", "action": "append", "buildId": id, "seq": 0,
                "nodes": [{"id": "a", "kind": "k", "label": "A", "parentId": null}, {"id": "b", "kind": "k", "label": "B", "parentId": null}],
                "edges": [{"id": "ab", "kind": "calls", "source": "a", "target": "b", "weight": u32::MAX - 1}]}))),
        };
        let sealed = ok(s.run_value(
            &json!({"op": "build", "action": "seal", "buildId": id, "limit": 100, "scene": false}),
        ));
        (sealed, s.run_value(&json!({"op": "export"})).to_string())
    };
    let (a, b, c) = (run(0), run(1), run(2));
    assert_eq!(a, b);
    assert_eq!(a, c);
}

#[test]
fn a_frame_is_checked_for_the_build_the_id_and_the_budget_before_it_is_decoded() {
    let (_, mut frame) = weighted(1);
    // A body that would not decode (an index outside the table in the first column); the header is intact.
    let strings = u32::from_le_bytes(frame[4..8].try_into().unwrap()) as usize;
    let first = 32 + 4 * (strings + 1);
    frame[first..first + 4].copy_from_slice(&99u32.to_le_bytes());
    let call = |s: &mut EngineSession, id: Value| {
        let head =
            json!({"op": "build", "action": "append", "buildId": id, "seq": 0, "bytes": true});
        serde_json::from_str::<Value>(&s.run_framed(&head.to_string(), &frame).0).unwrap()
    };
    let mut s = EngineSession::new();
    refused(&call(&mut s, json!(1)), "No build is open");
    let id = open(&mut s);
    refused(&call(&mut s, json!(id + 5)), "Stale build id");
    // Decoded, the body is refused as damaged ...
    assert_eq!(call(&mut s, json!(id))["error"], "badBinary");
    // ... but over the budget it is `tooLarge` first, and the buffer stays as it was.
    let mut b = EngineSession::new();
    let answer = b.run_value(&json!({"op": "build", "action": "begin", "budget": {"bytes": 10}}));
    let bid = answer["build"]["buildId"].as_u64().unwrap();
    let answer = call(&mut b, json!(bid));
    assert_eq!(answer["error"], "tooLarge", "{answer}");
    assert_eq!(answer["scope"], "build");
}
