//! #838, ADR 0045 I4 and I7 (provisional): a checkpoint of an open build is a file (`build` `checkpoint`, a framed call), and a
//! resume is a `build` `resume` that reads it (`bytes: true`) and goes on with `append`. The expected answer comes from outside the
//! implementation: the straight build of the same batches (and the `import` of the whole graph) is the reference; a build checkpointed
//! and resumed after any batch must give the same answer, export, rows, content and snapshot file, whatever the batch order (I11).
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

/// A session and the build id its last `begin` or `resume` answered.
struct Host {
    s: EngineSession,
    id: u64,
    next: u64,
}

impl Host {
    fn new() -> Host {
        Host {
            s: EngineSession::new(),
            id: 0,
            next: 0,
        }
    }

    fn take_id(&mut self, request: &Value, answer: &Value) {
        if request["action"] == "begin" || request["action"] == "resume" {
            if let Some(id) = answer["build"]["buildId"].as_u64() {
                self.id = id;
                self.next = 0;
            }
        }
    }

    fn call(&mut self, mut request: Value, bytes: &[u8]) -> (Value, Option<Vec<u8>>) {
        if request.get("buildId").is_none()
            && request["action"] != "begin"
            && request["action"] != "resume"
        {
            request["buildId"] = json!(self.id);
        }
        let (answer, out) = self.s.run_framed(&request.to_string(), bytes);
        let answer: Value = serde_json::from_str(&answer).unwrap();
        self.take_id(&request, &answer);
        (answer, out)
    }

    fn begin(&mut self) {
        ok(self.call(json!({"op": "build", "action": "begin"}), &[]).0);
    }

    fn append(&mut self, nodes: &[Value], edges: &[Value], payload: Value) -> Value {
        let seq = self.next;
        self.next += 1;
        self.call(
            json!({"op": "build", "action": "append", "seq": seq, "nodes": nodes, "edges": edges, "payload": payload}),
            &[],
        )
        .0
    }

    fn checkpoint(&mut self, meta: Option<&str>) -> Vec<u8> {
        let mut request = json!({"op": "build", "action": "checkpoint"});
        if let Some(meta) = meta {
            request["meta"] = json!(meta);
        }
        let (answer, bytes) = self.call(request, &[]);
        let answer = ok(answer);
        assert_eq!(answer["bytes"], true);
        let bytes = bytes.expect("the file");
        assert_eq!(answer["size"], bytes.len());
        bytes
    }

    fn resume(&mut self, file: &[u8], extra: Value) -> Value {
        let mut request = json!({"op": "build", "action": "resume", "bytes": true});
        for (k, v) in extra.as_object().unwrap() {
            request[k] = v.clone();
        }
        self.call(request, file).0
    }

    fn seal(&mut self) -> Value {
        self.call(
            json!({"op": "build", "action": "seal", "limit": 100, "scene": false}),
            &[],
        )
        .0
    }

    fn run(&mut self, request: Value) -> Value {
        self.s.run_value(&request)
    }
}

fn node(id: &str, label: &str, parent: Option<&str>) -> Value {
    json!({"id": id, "kind": "fn", "label": label, "parentId": parent})
}

fn edge(id: &str, source: &str, target: &str) -> Value {
    json!({"id": id, "kind": "calls", "source": source, "target": target})
}

/// A container, a cycle, a self-loop, parallel edges, a weight, a shape, ids that sort differently as bytes and as characters,
/// an unresolved edge and properties.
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

/// The payload in two parts, the second one overriding a key of the first and adding another (a later batch wins).
fn payloads() -> (Value, Value) {
    (
        json!({"nodes": {"a": {"owner": "ann", "loc": 12, "tags": ["x", "y"]}, "c": {"owner": "bob"}}, "edges": {"e1": {"n": 3}}}),
        json!({"nodes": {"a": {"owner": "cy", "extra": true}, "b": {"owner": "di"}}, "edges": {"e2": {"n": 4}}}),
    )
}

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], true, "{answer}");
    answer
}

fn refused(answer: &Value, needle: &str) {
    assert_eq!(answer["ok"], false, "{answer}");
    let text = answer.to_string();
    assert!(text.contains(needle), "{text}");
}

fn rows(h: &mut Host) -> Vec<Value> {
    let mut all = Vec::new();
    let mut cursor = Value::Null;
    loop {
        let a = ok(h.run(json!({"op": "exportRows", "limit": 5, "cursor": cursor})));
        all.extend(a["rows"].as_array().unwrap().iter().cloned());
        cursor = a["next"].clone();
        if cursor.is_null() {
            return all;
        }
    }
}

/// Everything a sealed session says: the answer without its build counters, the JSON snapshot, the rows, the content and the
/// binary snapshot file with the content (the stand-in for a content key: there is none yet, ADR 0046 question 5).
fn fingerprint(h: &mut Host, sealed: &Value) -> (Value, Value, Vec<Value>, Value, Vec<u8>) {
    let mut answer = sealed.clone();
    assert_eq!(answer["build"]["sealed"], true, "{answer}");
    answer.as_object_mut().unwrap().remove("build");
    let export = h.run(json!({"op": "export"}));
    let rows = rows(h);
    let content = h.run(json!({"op": "content"}));
    let (file_answer, file) = h.s.run_framed(
        &json!({"op": "export", "format": "binary", "content": true}).to_string(),
        &[],
    );
    ok(serde_json::from_str(&file_answer).unwrap());
    (
        answer,
        export,
        rows,
        content,
        file.expect("the snapshot file"),
    )
}

/// The reference: one build of all the batches, sealed.
fn straight(batches: &[(Vec<Value>, Vec<Value>, Value)]) -> (Host, Value) {
    let mut h = Host::new();
    h.begin();
    for (n, e, p) in batches {
        ok(h.append(n, e, p.clone()));
    }
    let sealed = ok(h.seal());
    (h, sealed)
}

fn batches() -> Vec<(Vec<Value>, Vec<Value>, Value)> {
    let (n, e) = (nodes(), edges());
    let (p1, p2) = payloads();
    vec![
        (n[..3].to_vec(), e[..2].to_vec(), p1),
        (n[3..6].to_vec(), e[2..5].to_vec(), Value::Null),
        (n[6..].to_vec(), e[5..].to_vec(), p2),
    ]
}

#[test]
fn a_build_in_two_halves_equals_the_straight_build_at_every_split() {
    let all = batches();
    let (mut reference, sealed) = straight(&all);
    let reference = fingerprint(&mut reference, &sealed);
    // The reference itself is the import of the whole graph (an oracle from outside the build code).
    let mut whole = Host::new();
    let mut sorted_nodes = nodes();
    let mut sorted_edges = edges();
    sorted_nodes.sort_by(|a, b| {
        a["id"]
            .as_str()
            .unwrap()
            .as_bytes()
            .cmp(b["id"].as_str().unwrap().as_bytes())
    });
    sorted_edges.sort_by(|a, b| {
        a["id"]
            .as_str()
            .unwrap()
            .as_bytes()
            .cmp(b["id"].as_str().unwrap().as_bytes())
    });
    ok(whole.run(json!({"op": "import", "graph": {"nodes": sorted_nodes, "edges": sorted_edges}, "limit": 100, "scene": false})));
    let (p1, p2) = payloads();
    ok(whole.run(json!({"op": "payload", "set": p1})));
    ok(whole.run(json!({"op": "payload", "set": p2})));
    let mut content = whole.run(json!({"op": "content"}));
    let mut expected = reference.3.clone();
    for v in [&mut content, &mut expected] {
        // The revision counters count the writes (two payload sets here, one at the build's seal): they are not the content.
        v.as_object_mut().unwrap().remove("contentRevision");
        v.as_object_mut().unwrap().remove("sequence");
    }
    assert_eq!(content, expected);
    assert_eq!(rows(&mut whole), reference.2);

    for split in 0..=all.len() {
        let mut first = Host::new();
        first.begin();
        for (n, e, p) in &all[..split] {
            ok(first.append(n, e, p.clone()));
        }
        let file = first.checkpoint(Some("input position 42"));
        // The first process is gone: the second one has nothing but the file.
        drop(first);
        let mut second = Host::new();
        let resumed = ok(second.resume(&file, json!({})));
        assert_eq!(resumed["build"]["resumed"], true);
        assert_eq!(resumed["build"]["meta"], "input position 42");
        assert_eq!(resumed["build"]["next"], 0);
        for (n, e, p) in &all[split..] {
            ok(second.append(n, e, p.clone()));
        }
        let sealed = ok(second.seal());
        assert_eq!(
            fingerprint(&mut second, &sealed),
            reference,
            "split {split}"
        );
    }
}

#[test]
fn a_checkpoint_is_the_same_file_for_any_batch_order_and_size_and_leaves_the_build_open() {
    let (n, e) = (nodes(), edges());
    let (p1, p2) = payloads();
    let mut straight_file = Host::new();
    straight_file.begin();
    ok(straight_file.append(&n, &e, p1.clone()));
    ok(straight_file.append(&[], &[], p2.clone()));
    let reference = straight_file.checkpoint(None);

    // One entity per batch, in reverse; the payload in the other order of batches (the keys do not clash, so the content is the same
    // only where the later batch wins: the second part is sent last in both).
    let mut small = Host::new();
    small.begin();
    ok(small.append(&[], &[], p1));
    for x in n.iter().rev() {
        ok(small.append(std::slice::from_ref(x), &[], Value::Null));
    }
    for x in e.iter().rev() {
        ok(small.append(&[], std::slice::from_ref(x), Value::Null));
    }
    ok(small.append(&[], &[], p2));
    let before = ok(small
        .call(json!({"op": "build", "action": "status"}), &[])
        .0);
    assert_eq!(small.checkpoint(None), reference);
    // A checkpoint changes nothing: the counters are as they were, and it can be taken again.
    assert_eq!(
        ok(small
            .call(json!({"op": "build", "action": "status"}), &[])
            .0),
        before
    );
    assert_eq!(small.checkpoint(None), reference);
    // A checkpoint of a resumed build with nothing added is the file it was resumed from (one encoding).
    let mut again = Host::new();
    ok(again.resume(&reference, json!({})));
    assert_eq!(again.checkpoint(None), reference);
    // The host's text is in the file and nothing else of it changes the entities.
    let with_meta = again.checkpoint(Some("x"));
    assert_ne!(with_meta, reference);
    let mut third = Host::new();
    assert_eq!(
        ok(third.resume(&with_meta, json!({})))["build"]["meta"],
        "x"
    );
}

#[test]
fn a_checkpoint_of_an_empty_build_resumes_to_an_empty_build() {
    let mut h = Host::new();
    h.begin();
    let file = h.checkpoint(None);
    let mut other = Host::new();
    let answer = ok(other.resume(&file, json!({})));
    assert_eq!(
        (
            answer["build"]["nodes"].clone(),
            answer["build"]["edges"].clone(),
            answer["build"]["bytes"].clone()
        ),
        (json!(0), json!(0), json!(0))
    );
}

#[test]
fn a_resumed_build_keeps_the_rules_of_a_build() {
    let all = batches();
    let mut first = Host::new();
    first.begin();
    for (n, e, p) in &all[..2] {
        ok(first.append(n, e, p.clone()));
    }
    let file = first.checkpoint(None);
    let bytes_held = ok(first
        .call(json!({"op": "build", "action": "status"}), &[])
        .0)["build"]["bytes"]
        .clone();

    // The checkpointed build and a resume of it count the same bytes (the portable model of the entities and the payload text).
    let mut h = Host::new();
    let resumed = ok(h.resume(&file, json!({})));
    assert_eq!(resumed["build"]["bytes"], bytes_held);

    // A resume is a begin: refused while a build is open, in a session whose graph is not open, and with the budget of its own.
    refused(&h.resume(&file, json!({})), "A build is already open");
    let mut small = Host::new();
    let answer = small.resume(&file, json!({"budget": {"bytes": 100}}));
    refused(&answer, "tooLarge");
    assert_eq!(answer["scope"], "build");
    assert_eq!(small.run(json!({"op": "export"}))["ok"], false); // the session has no graph: nothing was opened
                                                                 // A request of the resumed build carries its id; seq starts from 0, a gap is refused.
    refused(
        &h.call(
            json!({"op": "build", "action": "append", "seq": 1, "nodes": []}),
            &[],
        )
        .0,
        "sequenceGap",
    );
    // A retry is taken once, a re-sent entity is refused at the seal (a duplicate id), the buffer stays open.
    ok(h.append(&all[2].0, &all[2].1, all[2].2.clone()));
    ok(h.append(&all[0].0[..1], &[], Value::Null));
    refused(&h.seal(), "uplicate");
    refused(&h.run(json!({"op": "export"})), "A build is open");
}

#[test]
fn a_checkpoint_is_refused_where_it_is_not_a_framed_call_or_there_is_no_build() {
    let mut h = Host::new();
    // No build, no file.
    let (answer, bytes) = h.call(
        json!({"op": "build", "action": "checkpoint", "buildId": 1}),
        &[],
    );
    refused(&answer, "No build is open");
    assert!(bytes.is_none());
    h.begin();
    // A plain call cannot carry the file.
    refused(
        &h.run(json!({"op": "build", "action": "checkpoint", "buildId": h.id})),
        "framed call",
    );
    // Stale id, meta that is no text or too long.
    refused(
        &h.call(
            json!({"op": "build", "action": "checkpoint", "buildId": 99}),
            &[],
        )
        .0,
        "Stale build id",
    );
    refused(
        &h.call(
            json!({"op": "build", "action": "checkpoint", "meta": 5}),
            &[],
        )
        .0,
        "meta",
    );
    let long = "x".repeat(4097);
    refused(
        &h.call(
            json!({"op": "build", "action": "checkpoint", "meta": long}),
            &[],
        )
        .0,
        "meta",
    );
    ok(h.call(
        json!({"op": "build", "action": "checkpoint", "meta": "x".repeat(4096)}),
        &[],
    )
    .0);
    // A resume with no file, a file with another request, and a stray buffer.
    refused(
        &h.call(
            json!({"op": "build", "action": "resume", "bytes": true}),
            &[],
        )
        .0,
        "checkpoint file",
    );
    let (answer, _) = h.call(json!({"op": "build", "action": "begin"}), &[1, 2, 3]);
    refused(&answer, "unexpectedBytes");
}

#[test]
fn a_damaged_or_foreign_file_is_refused_and_opens_no_build() {
    let all = batches();
    let mut first = Host::new();
    first.begin();
    ok(first.append(&all[0].0, &all[0].1, all[0].2.clone()));
    let file = first.checkpoint(Some("m"));

    // Every single flipped byte is refused by name (a section checksum, the table, the header or a check of the content), never a panic.
    for at in (0..file.len()).step_by(7) {
        let mut damaged = file.clone();
        damaged[at] ^= 0x55;
        let mut h = Host::new();
        let answer = h.resume(&damaged, json!({}));
        assert_eq!(answer["ok"], false, "byte {at}: {answer}");
        assert!(
            ["badBinary", "unsupportedFormat", "engineMismatch"]
                .contains(&answer["error"].as_str().unwrap()),
            "{answer}"
        );
        // Nothing was opened: a build can begin.
        h.begin();
    }
    // A truncated file.
    let mut h = Host::new();
    refused(&h.resume(&file[..file.len() - 1], json!({})), "badBinary");
    // A snapshot file is not a checkpoint, and a checkpoint is not a snapshot or a graph.
    let mut session = Host::new();
    ok(session.run(json!({"op": "import", "graph": {"nodes": nodes(), "edges": []}, "limit": 100, "scene": false})));
    let (answer, snapshot) = session.s.run_framed(
        &json!({"op": "export", "format": "binary"}).to_string(),
        &[],
    );
    ok(serde_json::from_str(&answer).unwrap());
    let mut h = Host::new();
    refused(&h.resume(&snapshot.unwrap(), json!({})), "badBinary");
    let (answer, _) =
        h.s.run_framed(&json!({"op": "load", "bytes": true}).to_string(), &file);
    refused(&serde_json::from_str(&answer).unwrap(), "badBinary");
    let (answer, _) = h.s.run_framed(
        &json!({"op": "import", "bytes": true, "limit": 10}).to_string(),
        &file,
    );
    refused(&serde_json::from_str(&answer).unwrap(), "badBinary");
    // The file size limit of the request applies.
    refused(&h.resume(&file, json!({"maxFileBytes": 10})), "tooLarge");
}

#[test]
fn a_cancelled_checkpoint_changes_nothing_and_a_resume_counts_what_the_build_held() {
    use arqlet_runtime::guard::{self, CancelFlag};
    use std::sync::atomic::Ordering;
    let all = batches();
    let mut first = Host::new();
    first.begin();
    for (n, e, p) in &all {
        ok(first.append(n, e, p.clone()));
    }
    let before = ok(first
        .call(json!({"op": "build", "action": "status"}), &[])
        .0);
    // A cancelled checkpoint answers cancelled, no file, the build as it was.
    let flag: CancelFlag = Default::default();
    flag.store(true, Ordering::Relaxed);
    let (answer, bytes) = guard::scope(Some(flag), || {
        first.call(json!({"op": "build", "action": "checkpoint"}), &[])
    });
    assert_eq!(answer["error"], "cancelled", "{answer}");
    assert!(bytes.is_none());
    assert_eq!(
        ok(first
            .call(json!({"op": "build", "action": "status"}), &[])
            .0),
        before
    );
    let file = first.checkpoint(None);
    drop(first);

    // (The process-wide cap on a resume is in `build_process_cap.rs`: it is a static and needs a binary of its own.)
    let mut h = Host::new();
    ok(h.resume(&file, json!({})));
    // The payload is counted once as merged (the open build counted each batch's text, an upper bound), so never more.
    let resumed = ok(h.call(json!({"op": "build", "action": "status"}), &[]).0)["build"]["bytes"]
        .as_u64()
        .unwrap();
    assert!(resumed <= before["build"]["bytes"].as_u64().unwrap() && resumed > 0);
}

/// A build with ports and edge ports, in the batch rows: `ports` and `edgePorts` go through a checkpoint and a resume and seal to the
/// straight build's `export` (which carries them), the file being the same for the straight and the resumed build.
#[test]
fn ports_and_edge_ports_cross_a_resume() {
    let n = nodes();
    let e = edges();
    let ports = json!([
        {"id": "a.out", "nodeId": "a", "side": "right", "offset": 0.25},
        {"id": "b.in", "nodeId": "b", "side": "left", "offset": 0.75}
    ]);
    let bound = json!([{"edgeId": "e1", "sourcePort": "a.out", "targetPort": "b.in"}]);
    let with_ports = |h: &mut Host, nodes: &[Value], edges: &[Value], extra: bool| {
        let seq = h.next;
        h.next += 1;
        let mut request =
            json!({"op": "build", "action": "append", "seq": seq, "nodes": nodes, "edges": edges});
        if extra {
            request["ports"] = ports.clone();
            request["edgePorts"] = bound.clone();
        }
        ok(h.call(request, &[]).0);
    };
    let mut straight = Host::new();
    straight.begin();
    with_ports(&mut straight, &n, &e[..2], true);
    with_ports(&mut straight, &[], &e[2..], false);
    let sealed = ok(straight.seal());
    let reference = fingerprint(&mut straight, &sealed);
    assert!(
        reference.1.to_string().contains("a.out"),
        "the export carries the ports"
    );

    let mut first = Host::new();
    first.begin();
    with_ports(&mut first, &n, &e[..2], true);
    let file = first.checkpoint(None);
    let mut second = Host::new();
    ok(second.resume(&file, json!({})));
    assert_eq!(second.checkpoint(None), file);
    with_ports(&mut second, &[], &e[2..], false);
    let sealed = ok(second.seal());
    assert_eq!(fingerprint(&mut second, &sealed), reference);
}

/// A node with `apex` or `points` has no columns in the binary form yet: the checkpoint says so by name, writes no file, and the
/// build stays open and can be sealed.
#[test]
fn a_node_with_an_apex_is_refused_by_name_at_the_checkpoint() {
    let mut h = Host::new();
    h.begin();
    let mut triangle = node("t", "tri", None);
    triangle["shape"] = json!("triangle");
    triangle["apex"] = json!("left");
    ok(h.append(&[triangle], &[], Value::Null));
    let (answer, bytes) = h.call(json!({"op": "build", "action": "checkpoint"}), &[]);
    refused(&answer, "apex");
    refused(&answer, "node t");
    assert!(bytes.is_none());
    assert_eq!(
        ok(h.call(json!({"op": "build", "action": "status"}), &[]).0)["build"]["nodes"],
        1
    );
    ok(h.seal());
}

/// The claim of the file is held to the build's budget and the process cap before anything is decoded: refused `tooLarge` from the
/// header's counts alone (a file whose body is damaged is still refused for its size first).
#[test]
fn a_resume_is_held_to_the_budget_by_the_claim_before_the_body_is_decoded() {
    let all = batches();
    let mut first = Host::new();
    first.begin();
    for (n, e, p) in &all {
        ok(first.append(n, e, p.clone()));
    }
    let file = first.checkpoint(None);
    let mut h = Host::new();
    let answer = h.resume(&file, json!({"budget": {"bytes": 200}}));
    assert_eq!(
        (answer["error"].clone(), answer["scope"].clone()),
        (json!("tooLarge"), json!("build")),
        "{answer}"
    );
    // The same refusal for a body that would not decode: the claim comes first (the section checksums are not read either way
    // here, the table is), so the size is what is answered.
    let mut damaged = file.clone();
    let at = damaged.len() / 2;
    damaged[at] ^= 0x55;
    let answer = h.resume(
        &damaged,
        json!({"budget": {"bytes": 200}, "verifyCrc": false}),
    );
    assert_eq!(answer["error"], "tooLarge", "{answer}");
    // A budget that fits takes it.
    ok(h.resume(&file, json!({"budget": {"bytes": 1_000_000}})));
}
