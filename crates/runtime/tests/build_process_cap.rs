//! #838, ADR 0045 I5 and S4 (provisional): the cap on the open builds of the process together. A binary of its own: the cap and
//! what the builds hold are process-wide, so builds of other tests beside these would count against it.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

fn run(s: &mut EngineSession, request: Value) -> Value {
    s.run_value(&request)
}

fn nodes(from: usize, to: usize) -> Vec<Value> {
    (from..to)
        .map(|i| json!({"id": format!("n{i:04}"), "kind": "fn", "label": format!("node {i}"), "parentId": null}))
        .collect()
}

fn begin(s: &mut EngineSession, id: u64) {
    assert_eq!(
        run(s, json!({"op": "build", "action": "begin"}))["build"]["buildId"],
        id
    );
}

fn append(s: &mut EngineSession, id: u64, seq: u64, nodes: &[Value]) -> Value {
    run(
        s,
        json!({"op": "build", "action": "append", "buildId": id, "seq": seq, "nodes": nodes}),
    )
}

fn held(s: &mut EngineSession) -> u64 {
    run(s, json!({"op": "build", "action": "limit"}))["build"]["held"]
        .as_u64()
        .unwrap()
}

#[test]
fn builds_together_stay_under_the_process_cap_and_give_their_bytes_back() {
    let (mut a, mut b) = (EngineSession::new(), EngineSession::new());
    begin(&mut a, 1);
    begin(&mut b, 1);
    // The size of 20 nodes, from a probe without a cap.
    let one = append(&mut a, 1, 0, &nodes(0, 20))["build"]["bytes"]
        .as_u64()
        .unwrap();
    assert_eq!(held(&mut a), one);
    run(
        &mut a,
        json!({"op": "build", "action": "abort", "buildId": 1}),
    );
    assert_eq!(held(&mut a), 0);
    begin(&mut a, 2);
    let none = run(&mut a, json!({"op": "build", "action": "limit"}));
    assert_eq!(none["build"], json!({"processBytes": null, "held": 0}));

    let cap = one * 3 / 2;
    let set = run(
        &mut a,
        json!({"op": "build", "action": "limit", "processBytes": cap}),
    );
    assert_eq!(set["build"], json!({"processBytes": cap, "held": 0}));
    assert_eq!(append(&mut a, 2, 0, &nodes(0, 20))["ok"], true);
    // The second build's batch does not fit beside the first: refused, naming the cap and the use, nothing changed.
    let refused = append(&mut b, 1, 0, &nodes(100, 120));
    assert_eq!(refused["error"], "tooLarge", "{refused}");
    assert_eq!(refused["scope"], "process");
    assert_eq!(
        (refused["cap"].as_u64(), refused["held"].as_u64()),
        (Some(cap), Some(one))
    );
    // Its labels are a character longer than the probe's, so it wants a little more than `one`.
    let wanted = refused["wanted"].as_u64().unwrap();
    assert!(
        wanted >= one && wanted < one + 100 && one + wanted > cap,
        "{refused}"
    );
    assert_eq!(refused["bytes"].as_u64(), Some(one + wanted));
    let state = run(
        &mut b,
        json!({"op": "build", "action": "status", "buildId": 1}),
    );
    assert_eq!(
        (
            state["build"]["nodes"].clone(),
            state["build"]["next"].clone()
        ),
        (json!(0), json!(0))
    );
    // A smaller batch fits; the use is the sum.
    assert_eq!(append(&mut b, 1, 0, &nodes(100, 105))["ok"], true);
    let used = held(&mut b);
    assert!(used > one && used < cap, "{used}");
    // An abort gives a build's bytes back, so the refused batch now fits; a seal gives them back too.
    run(
        &mut a,
        json!({"op": "build", "action": "abort", "buildId": 2}),
    );
    assert_eq!(held(&mut b), used - one);
    assert_eq!(append(&mut b, 1, 1, &nodes(105, 120))["ok"], true);
    let sealed = run(
        &mut b,
        json!({"op": "build", "action": "seal", "buildId": 1, "limit": 100, "scene": false}),
    );
    assert_eq!(sealed["ok"], true, "{sealed}");
    assert_eq!(held(&mut b), 0);
    // A session dropped with its build open gives them back as well.
    begin(&mut a, 3);
    assert_eq!(append(&mut a, 3, 0, &nodes(0, 5))["ok"], true);
    assert!(held(&mut b) > 0);
    drop(a);
    assert_eq!(held(&mut b), 0);
    // A cap that is no number is refused; null removes it.
    let bad = run(
        &mut b,
        json!({"op": "build", "action": "limit", "processBytes": 0}),
    );
    assert_eq!(bad["ok"], false);
    let off = run(
        &mut b,
        json!({"op": "build", "action": "limit", "processBytes": null}),
    );
    assert_eq!(off["build"]["processBytes"], Value::Null);

    // A resume from a checkpoint file (#838) is held to the same cap, counted by what the file holds.
    let mut c = EngineSession::new();
    begin(&mut c, 1);
    let one = append(&mut c, 1, 0, &nodes(0, 20))["build"]["bytes"]
        .as_u64()
        .unwrap();
    let (answer, file) = c.run_framed(
        &json!({"op": "build", "action": "checkpoint", "buildId": 1}).to_string(),
        &[],
    );
    assert!(answer.contains("\"ok\":true"), "{answer}");
    let file = file.expect("the file");
    drop(c);
    assert_eq!(held(&mut b), 0);
    let resume = |s: &mut EngineSession| -> Value {
        let (answer, _) = s.run_framed(
            &json!({"op": "build", "action": "resume", "bytes": true}).to_string(),
            &file,
        );
        serde_json::from_str(&answer).unwrap()
    };
    run(
        &mut b,
        json!({"op": "build", "action": "limit", "processBytes": one - 1}),
    );
    let over = resume(&mut b);
    assert_eq!(
        (
            over["error"].clone(),
            over["scope"].clone(),
            over["wanted"].clone()
        ),
        (json!("tooLarge"), json!("process"), json!(one)),
        "{over}"
    );
    assert_eq!(held(&mut b), 0);
    run(
        &mut b,
        json!({"op": "build", "action": "limit", "processBytes": one}),
    );
    let fits = resume(&mut b);
    assert_eq!(fits["ok"], true, "{fits}");
    assert_eq!(held(&mut b), one);
    // A second resume would pass the cap: it is refused, and the first build is not touched.
    let mut d = EngineSession::new();
    assert_eq!(resume(&mut d)["scope"], "process");
    assert_eq!(held(&mut b), one);
    run(
        &mut b,
        json!({"op": "build", "action": "limit", "processBytes": null}),
    );
}
