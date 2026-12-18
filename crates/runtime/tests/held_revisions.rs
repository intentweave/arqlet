//! ADR 0057, section 3 (provisional), slice 1: `hold` and `release` (D1), and `diffRows` with a held base or head (D4). Requests and
//! answers through `dispatch`, a session of its own or a store's. The expected answers come from outside the implementation: the
//! serial read taken at the revision (the same request, before the writes that follow), the rows exported at that revision as a
//! list base, and the import of the head.
use arqlet_runtime::engine_session::EngineSession;
use arqlet_runtime::shared_sessions::{RevisionBudget, SharedSessionStore};
use serde_json::{json, Value};

fn graph() -> Value {
    let nodes: Vec<Value> = (0..8)
        .map(|i| json!({"id": format!("n{i}"), "kind": "fn", "label": format!("n{i}"), "parentId": null}))
        .collect();
    let edges: Vec<Value> = (0..7)
        .map(|i| json!({"id": format!("e{i}"), "kind": "calls", "source": format!("n{i}"), "target": format!("n{}", i + 1)}))
        .collect();
    json!({"nodes": nodes, "edges": edges})
}

fn import() -> String {
    json!({"op": "import", "graph": graph(), "limit": 100, "scene": false}).to_string()
}

/// A write that adds a node `x<k>` with an edge from `n1`, and sets a property on `n2`.
fn write(k: u32) -> String {
    json!({"op": "patch", "scene": false, "patch": {"nodes": [{"id": format!("x{k}"), "kind": "fn", "label": format!("x{k}"), "parentId": null}],
        "edges": [{"id": format!("ex{k}"), "kind": "calls", "source": "n1", "target": format!("x{k}")}]}})
    .to_string()
}

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn opened() -> EngineSession {
    let mut s = EngineSession::new();
    assert_eq!(parse(&s.run(&import()))["ok"], true);
    s
}

fn run(s: &mut EngineSession, request: Value) -> Value {
    parse(&s.run(&request.to_string()))
}

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], true, "{answer}");
    answer
}

const EXPORT: &str = r#"{"op":"exportRows","limit":5}"#;
const QUERY: &str = r#"{"op":"neighbourhood","nodeId":"n1","hops":1,"direction":"both"}"#;

/// 1. Hold: a read that names the hold equals the serial read taken at that revision, however many writes follow; after `release`
/// the same read answers `gone` (`released`); `memory` lists the hold, and no longer after the release.
#[test]
fn a_hold_answers_as_serially_at_its_revision_until_it_is_released() {
    let mut s = opened();
    ok(run(&mut s, json!({"op": "holdBudget", "count": 2})));
    assert_eq!(parse(&s.run(&write(1)))["ok"], true);
    let (export, query) = (s.run(EXPORT), s.run(QUERY));
    let first_page = parse(&export);
    let held = ok(run(&mut s, json!({"op": "hold"})));
    let key = held["hold"].as_str().unwrap().to_string();
    assert_eq!(held["revision"], first_page["revision"]);
    assert!(
        key.starts_with(&format!("h1.{}.", held["revision"])),
        "{key}"
    );
    for k in 2..4 {
        assert_eq!(parse(&s.run(&write(k)))["ok"], true);
    }
    assert_ne!(s.run(EXPORT), export, "the writes moved the session on");
    let named = |request: &str| {
        let mut v = parse(request);
        v["hold"] = json!(key);
        v.to_string()
    };
    assert_eq!(s.run(&named(EXPORT)), export);
    assert_eq!(s.run(&named(QUERY)), query);
    // A walk of pages inside the hold: the cursor made in it is good while it lasts.
    let next = first_page["next"].as_str().unwrap();
    let continued = json!({"op": "exportRows", "limit": 5, "cursor": next}).to_string();
    let serial_second = {
        let mut at = opened();
        at.run(&write(1));
        at.run(&continued)
    };
    assert_eq!(s.run(&named(&continued)), serial_second);
    // memory lists it, with bytes and when it expires
    let memory = run(&mut s, json!({"op": "memory"}));
    let holds = memory["holds"].as_array().unwrap();
    assert_eq!(holds.len(), 1, "{memory}");
    assert_eq!(holds[0]["hold"], json!(key));
    assert!(holds[0]["bytes"].is_u64() && holds[0].get("expiresMs").is_some());
    assert_eq!(
        run(&mut s, json!({"op": "release", "hold": key})),
        json!({"ok": true, "released": true})
    );
    let gone = parse(&s.run(&named(EXPORT)));
    assert_eq!(gone["ok"], false);
    assert_eq!(gone["error"], "gone");
    assert_eq!(gone["reason"], "released");
    assert_eq!(gone["hold"], json!(key));
    assert!(run(&mut s, json!({"op": "memory"})).get("holds").is_none());
    // releasing it again: gone, with the reason
    assert_eq!(
        run(&mut s, json!({"op": "release", "hold": key}))["reason"],
        "released"
    );
}

/// Without a hold nothing changes and nothing is charged: `memory` has no `holds`, a hold is refused under the default budget.
#[test]
fn without_holds_no_answer_changes() {
    let mut s = opened();
    assert!(run(&mut s, json!({"op": "memory"})).get("holds").is_none());
    let refused = run(&mut s, json!({"op": "hold"}));
    assert_eq!(refused["error"], "overBudget", "{refused}");
    assert_eq!(refused["budgetCount"], 0);
    assert!(refused["budgetBytes"].is_null());
    assert!(run(&mut s, json!({"op": "memory"})).get("holds").is_none());
}

/// 2. Over budget: a budget of one revision refuses a second hold, the first still answers.
#[test]
fn a_second_hold_over_the_budget_is_refused_and_the_first_still_answers() {
    let mut s = opened();
    ok(run(&mut s, json!({"op": "holdBudget", "count": 1})));
    let first = ok(run(&mut s, json!({"op": "hold"})));
    s.run(&write(1));
    let refused = run(&mut s, json!({"op": "hold"}));
    assert_eq!(refused["ok"], false);
    assert_eq!(refused["error"], "overBudget");
    assert_eq!(refused["budgetCount"], 1);
    assert_eq!(refused["needCount"], 2);
    assert!(refused["needBytes"].is_u64());
    let still = run(&mut s, json!({"op": "exportRows", "hold": first["hold"]}));
    assert_eq!(still["ok"], true);
    // a byte budget of zero refuses too (a hold weighs its row-hash table from the start)
    ok(run(&mut s, json!({"op": "release", "hold": first["hold"]})));
    ok(run(
        &mut s,
        json!({"op": "holdBudget", "count": 4, "bytes": 0}),
    ));
    let refused = run(&mut s, json!({"op": "hold"}));
    assert_eq!(refused["error"], "overBudget", "{refused}");
    assert_eq!(refused["budgetBytes"], 0);
    // room for one table: the first is admitted, the second is not
    ok(run(
        &mut s,
        json!({"op": "holdBudget", "count": 4, "bytes": 25 * ROW_MODEL}),
    ));
    ok(run(&mut s, json!({"op": "hold"})));
    s.run(&write(2));
    let refused = run(&mut s, json!({"op": "hold"}));
    assert_eq!(refused["error"], "overBudget", "{refused}");
    assert_eq!(refused["budgetBytes"], 25 * ROW_MODEL);
}

/// 3. Gone is never a newer answer: after `load` or a new `import` the old hold answers `gone` (`restarted`); a key made up, or one
/// of another session, as well; past its time it answers `expired`, and a read that names it renews it.
#[test]
fn a_gone_hold_is_refused_never_answered_from_a_newer_revision() {
    let mut s = opened();
    ok(run(&mut s, json!({"op": "holdBudget", "count": 4})));
    let key = ok(run(&mut s, json!({"op": "hold"})))["hold"].clone();
    // an import of the same graph: the same revision number again, another session
    assert_eq!(parse(&s.run(&import()))["ok"], true);
    let read = run(&mut s, json!({"op": "exportRows", "hold": key}));
    assert_eq!(
        (read["error"].as_str(), read["reason"].as_str()),
        (Some("gone"), Some("restarted")),
        "{read}"
    );
    // the snapshot of a session loaded into it
    let key = ok(run(&mut s, json!({"op": "hold"})))["hold"].clone();
    let exported = run(&mut s, json!({"op": "export"}));
    ok(run(
        &mut s,
        json!({"op": "load", "snapshot": exported["snapshot"]}),
    ));
    let read = run(&mut s, json!({"op": "exportRows", "hold": key}));
    assert_eq!(read["reason"], "restarted", "{read}");
    // the key of a session that never was
    let mut other = opened();
    ok(run(&mut other, json!({"op": "holdBudget", "count": 1})));
    let foreign = ok(run(&mut other, json!({"op": "hold"})))["hold"].clone();
    let read = run(&mut s, json!({"op": "exportRows", "hold": foreign}));
    assert_eq!(
        (read["error"].as_str(), read["reason"].as_str()),
        (Some("gone"), Some("restarted")),
        "{read}"
    );
    // time: the host's clock is `nowMs`
    let held = ok(run(&mut s, json!({"op": "hold", "nowMs": 1000})));
    assert_eq!(held["expiresMs"], 61_000);
    let key = held["hold"].clone();
    let renewed = run(
        &mut s,
        json!({"op": "exportRows", "hold": key, "nowMs": 50_000}),
    );
    assert_eq!(renewed["ok"], true);
    assert_eq!(
        run(
            &mut s,
            json!({"op": "exportRows", "hold": key, "nowMs": 100_000})
        )["ok"],
        true
    );
    let expired = run(
        &mut s,
        json!({"op": "exportRows", "hold": key, "nowMs": 161_000}),
    );
    assert_eq!(
        (expired["error"].as_str(), expired["reason"].as_str()),
        (Some("gone"), Some("expired")),
        "{expired}"
    );
    // an expired hold gives its room back
    ok(run(&mut s, json!({"op": "holdBudget", "count": 1})));
    ok(run(&mut s, json!({"op": "hold", "nowMs": 161_000})));
    assert_eq!(
        run(&mut s, json!({"op": "hold", "nowMs": 161_001}))["error"],
        "overBudget"
    );
    assert_eq!(
        run(&mut s, json!({"op": "hold", "nowMs": 300_000}))["ok"],
        true
    );
}

fn rows(s: &mut EngineSession, request: Value) -> Vec<Value> {
    let mut all = Vec::new();
    let mut cursor = Value::Null;
    loop {
        let mut r = request.clone();
        r["cursor"] = cursor;
        let answer = ok(run(s, r));
        all.extend(answer["rows"].as_array().unwrap().iter().cloned());
        cursor = answer["next"].clone();
        if cursor.is_null() {
            return all;
        }
    }
}

fn base_list(rows: &[Value]) -> Value {
    let list: Vec<Value> = rows
        .iter()
        .map(|r| json!({"kind": r["kind"], "id": r["id"], "hash": r["hash"]}))
        .collect();
    json!({"hashVersion": 1, "rows": list})
}

/// 6. A held base: `diffRows {base: {hold}}` equals `diffRows` against the rows exported at that revision, page by page; the change
/// that `rowsToChange` makes of its rows, applied to a session at the held revision, gives the head; against an unchanged head the
/// diff is empty; `head: {hold}` diffs two holds.
#[test]
fn a_held_base_diffs_as_the_exported_rows_of_that_revision_do() {
    let mut s = opened();
    ok(run(&mut s, json!({"op": "holdBudget", "count": 4})));
    ok(run(
        &mut s,
        json!({"op": "payload", "set": {"nodes": {"n2": {"owner": "ann"}}}}),
    ));
    let exported = rows(&mut s, json!({"op": "exportRows", "limit": 4}));
    let base = ok(run(&mut s, json!({"op": "hold"})))["hold"].clone();
    // against an unchanged head: empty
    let empty = ok(run(
        &mut s,
        json!({"op": "diffRows", "base": {"hold": base}}),
    ));
    assert_eq!(empty["rows"], json!([]));
    // writes: add, change, remove, a property
    s.run(&write(1));
    s.run(&write(2));
    run(
        &mut s,
        json!({"op": "patch", "scene": false, "patch": {"changeNodes": [{"id": "n3", "label": "renamed"}], "removeNodes": ["n7"], "removeEdges": ["e6"]}}),
    );
    ok(run(
        &mut s,
        json!({"op": "payload", "set": {"nodes": {"n2": {"owner": "bob"}}}}),
    ));
    for limit in [2u64, 5, 1000] {
        let by_list = rows(
            &mut s,
            json!({"op": "diffRows", "limit": limit, "base": base_list(&exported)}),
        );
        let by_hold = rows(
            &mut s,
            json!({"op": "diffRows", "limit": limit, "base": {"hold": base}}),
        );
        assert!(by_list.len() >= 5, "{by_list:?}");
        assert_eq!(by_hold, by_list, "limit {limit}");
    }
    // the first page, whole answer, byte for byte
    let a = s.run(&json!({"op": "diffRows", "limit": 3, "base": {"hold": base}}).to_string());
    let b = s.run(&json!({"op": "diffRows", "limit": 3, "base": base_list(&exported)}).to_string());
    assert_eq!(a, b);
    // apply-gives-head: a session at the held revision takes the change and stands where the head stands
    let diff = rows(&mut s, json!({"op": "diffRows", "base": {"hold": base}}));
    let mut old = opened();
    ok(run(
        &mut old,
        json!({"op": "payload", "set": {"nodes": {"n2": {"owner": "ann"}}}}),
    ));
    let converted = ok(run(&mut old, json!({"op": "rowsToChange", "rows": diff})));
    let mut change = converted["change"].clone();
    change["op"] = json!("change");
    change["scene"] = json!(false);
    change["layout"] = json!("defer");
    ok(run(&mut old, change));
    assert_eq!(
        rows(&mut old, json!({"op": "exportRows"})),
        rows(&mut s, json!({"op": "exportRows"}))
    );
    for part in ["nodes", "edges"] {
        assert_eq!(
            run(&mut old, json!({"op": "content"}))[part],
            run(&mut s, json!({"op": "content"}))[part]
        );
    }
    // two holds: base against head
    let head = ok(run(&mut s, json!({"op": "hold"})))["hold"].clone();
    s.run(&write(3));
    let held_pair = rows(
        &mut s,
        json!({"op": "diffRows", "base": {"hold": base}, "head": {"hold": head}}),
    );
    assert_eq!(held_pair, diff);
    let from_list = rows(
        &mut s,
        json!({"op": "diffRows", "base": base_list(&exported), "head": {"hold": head}}),
    );
    assert_eq!(from_list, diff);
    // a gone base is refused, with its key
    ok(run(&mut s, json!({"op": "release", "hold": base})));
    let refused = run(&mut s, json!({"op": "diffRows", "base": {"hold": base}}));
    assert_eq!(
        (refused["error"].as_str(), refused["reason"].as_str()),
        (Some("gone"), Some("released")),
        "{refused}"
    );
}

// ---- the native store ----------------------------------------------------------------------------------------------------------

fn store(count: usize) -> (SharedSessionStore, u64) {
    let store = SharedSessionStore::default();
    store.set_revision_budget(RevisionBudget {
        count,
        bytes: usize::MAX,
    });
    let id = store.open();
    assert_eq!(parse(&store.run(id, &import()))["ok"], true);
    (store, id)
}

/// 1 and 2 in the store, which keeps replaced revisions under one budget with the holds: a write does not evict a hold, its
/// `evictedRevisions` names unheld revisions only; a second hold over the budget is refused.
#[test]
fn the_store_counts_kept_and_held_revisions_in_one_budget() {
    let (store, id) = store(2);
    store.run(id, &write(1));
    let export = store.run(id, EXPORT);
    let held = parse(&store.run(id, r#"{"op":"hold"}"#));
    assert_eq!(held["ok"], true, "{held}");
    let key = held["hold"].clone();
    let mut evicted = Vec::new();
    for k in 2..8 {
        let answer = parse(&store.run(id, &write(k)));
        assert_eq!(answer["ok"], true);
        if let Some(n) = answer.get("evictedRevisions") {
            evicted.extend(n.as_array().unwrap().iter().cloned());
        }
    }
    assert!(
        !evicted.contains(&held["revision"]),
        "a hold is not evicted: {evicted:?}"
    );
    let read = json!({"op": "exportRows", "limit": 5, "hold": key}).to_string();
    assert_eq!(store.run(id, &read), export);
    // one kept revision and one hold fill the budget of two: a second hold is refused
    let refused = parse(&store.run(id, r#"{"op":"hold"}"#));
    assert_eq!(refused["error"], "overBudget", "{refused}");
    assert_eq!(store.run(id, &read), export, "the first still answers");
    let memory = parse(&store.run(id, r#"{"op":"memory"}"#));
    assert_eq!(memory["holds"].as_array().unwrap().len(), 1);
    assert_eq!(
        parse(&store.run(id, &json!({"op": "release", "hold": key}).to_string()))["released"],
        true
    );
    assert_eq!(parse(&store.run(id, &read))["reason"], "released");
}

/// 4. Writes beside reads, native: a read that names a hold pins it without waiting; a write and a `release` after it do not change
/// its answer, and a read sent after the write sees the write.
#[test]
fn a_read_pinned_to_a_hold_answers_as_serially_whatever_follows() {
    let (store, id) = store(2);
    store.run(id, &write(1));
    let key = parse(&store.run(id, r#"{"op":"hold"}"#))["hold"].clone();
    let serial = store.run(id, QUERY);
    let read =
        json!({"op": "neighbourhood", "nodeId": "n1", "hops": 1, "direction": "both", "hold": key})
            .to_string();
    let pinned = store.pin_read(id, &read).expect("a read of a hold pins");
    store.run(id, &write(2));
    assert_eq!(
        parse(&store.run(id, &json!({"op": "release", "hold": key}).to_string()))["ok"],
        true
    );
    assert_eq!(store.run_at(id, &pinned, &read), serial);
    drop(pinned);
    assert_eq!(parse(&store.run(id, &read))["error"], "gone");
    assert_ne!(
        store.run(id, QUERY),
        serial,
        "a read after the write sees it"
    );
    // a key that is gone is not pinned: `run` refuses it
    assert!(store.pin_read(id, &read).is_none());
}

/// 3 in the store: a restart (or any session that is not there) answers `gone`, not "Unknown session".
#[test]
fn a_session_that_is_not_there_answers_gone_to_a_read_of_a_hold() {
    let (store, id) = store(1);
    let key = parse(&store.run(id, r#"{"op":"hold"}"#))["hold"].clone();
    let read = json!({"op": "exportRows", "hold": key}).to_string();
    store.close(id);
    let gone = parse(&store.run(id, &read));
    assert_eq!(
        (gone["error"].as_str(), gone["reason"].as_str()),
        (Some("gone"), Some("restarted")),
        "{gone}"
    );
    assert!(store.run(id, EXPORT).contains("Unknown session"));
}

/// The held revision has the revision number of the moment, and a hold of a session that has taken a write answers it in `revision`.
#[test]
fn a_hold_answers_its_revision_and_the_triple_of_its_key() {
    let mut s = opened();
    ok(run(&mut s, json!({"op": "holdBudget", "count": 1})));
    let exported = ok(run(&mut s, json!({"op": "exportRows"})));
    let held = ok(run(&mut s, json!({"op": "hold"})));
    assert_eq!(held["revision"], exported["revision"]);
    assert_eq!(held["contentRevision"], exported["contentRevision"]);
    let parts: Vec<&str> = held["hold"].as_str().unwrap().split('.').collect();
    assert_eq!(parts.len(), 6);
    assert_eq!(parts[0], "h1");
    assert_eq!(parts[1], held["revision"].to_string());
    assert_eq!(parts[2], held["contentRevision"].to_string());
    assert_eq!(parts[3], held["sequence"].to_string());
}

// ---- review findings of #972 ----------------------------------------------------------------------------------------------------

fn holds_in(s: &mut EngineSession) -> usize {
    run(s, json!({"op": "memory"}))["holds"]
        .as_array()
        .map_or(0, Vec::len)
}

/// Two holds at the same state are two holds: each has a key of its own, a release ends only its own, and the count is two.
#[test]
fn two_holds_at_one_state_have_keys_of_their_own() {
    let mut s = opened();
    ok(run(&mut s, json!({"op": "holdBudget", "count": 2})));
    let a = ok(run(&mut s, json!({"op": "hold"})));
    let b = ok(run(&mut s, json!({"op": "hold"})));
    assert_ne!(a["hold"], b["hold"]);
    assert_eq!(a["layoutVersion"], b["layoutVersion"]);
    assert_eq!(holds_in(&mut s), 2);
    assert_eq!(run(&mut s, json!({"op": "hold"}))["error"], "overBudget");
    s.run(&write(1));
    ok(run(&mut s, json!({"op": "release", "hold": a["hold"]})));
    assert_eq!(
        run(&mut s, json!({"op": "exportRows", "hold": a["hold"]}))["reason"],
        "released"
    );
    let still = ok(run(&mut s, json!({"op": "exportRows", "hold": b["hold"]})));
    assert_eq!(still["revision"], b["revision"]);
    assert_eq!(holds_in(&mut s), 1);
    // the room of the released one is free again
    ok(run(&mut s, json!({"op": "hold"})));
}

/// A budget over 4 GiB is a budget in `u64` (the same in WASM, where `usize` has 32 bits).
#[test]
fn a_byte_budget_over_four_gib_is_not_unlimited() {
    let mut s = opened();
    let five_gib = 5u64 << 30;
    ok(run(
        &mut s,
        json!({"op": "holdBudget", "count": 1, "bytes": five_gib}),
    ));
    ok(run(&mut s, json!({"op": "hold"})));
    let refused = run(&mut s, json!({"op": "hold"}));
    assert_eq!(refused["error"], "overBudget");
    assert_eq!(refused["budgetBytes"], five_gib);
    // a count above 4 Gi holds as many as asked
    ok(run(
        &mut s,
        json!({"op": "holdBudget", "count": 6u64 << 30, "bytes": 1u64 << 40}),
    ));
    ok(run(&mut s, json!({"op": "hold"})));
}

/// A hold made without a clock has no expiry until the host's clock is first seen, and then lasts the idle time from it; a `nowMs`
/// that is not a whole number is refused, not ignored.
#[test]
fn a_hold_without_a_clock_lives_from_the_first_clock_and_a_bad_clock_is_refused() {
    let mut s = opened();
    ok(run(&mut s, json!({"op": "holdBudget", "count": 2})));
    let held = ok(run(&mut s, json!({"op": "hold"})));
    assert!(held["expiresMs"].is_null(), "{held}");
    let epoch = 1_766_000_000_000u64;
    let read = |t: u64| json!({"op": "exportRows", "limit": 3, "hold": held["hold"], "nowMs": t});
    let first = ok(run(&mut s, read(epoch)));
    assert_eq!(first["revision"], held["revision"]);
    assert_eq!(
        run(&mut s, json!({"op": "memory", "nowMs": epoch}))["holds"][0]["expiresMs"],
        epoch + 60_000
    );
    ok(run(&mut s, read(epoch + 50_000)));
    ok(run(&mut s, read(epoch + 100_000)));
    assert_eq!(
        run(&mut s, read(epoch + 200_000))["reason"],
        "expired",
        "the idle time from the last read"
    );
    for bad in [json!("1000"), json!(1.5), json!(-1)] {
        let a = run(&mut s, json!({"op": "hold", "nowMs": bad}));
        assert_eq!(a["ok"], false, "{a}");
        assert!(a["error"].as_str().unwrap().contains("nowMs"), "{a}");
        let b = run(
            &mut s,
            json!({"op": "exportRows", "hold": held["hold"], "nowMs": bad}),
        );
        assert!(b["error"].as_str().unwrap().contains("nowMs"), "{b}");
    }
}

/// A hold that grows as the writer moves on: kept revisions go first (all of them when the holds alone are over), the hold is
/// never evicted and still answers, a new hold is refused, and the write says what is held (`overBudget`); a release brings the
/// session back within the budget.
#[test]
fn a_hold_that_outgrows_the_budget_is_reported_and_not_evicted() {
    let store = SharedSessionStore::default();
    store.set_revision_budget(RevisionBudget {
        count: 4,
        bytes: 1700,
    });
    let id = store.open();
    assert_eq!(parse(&store.run(id, &import()))["ok"], true);
    let export = store.run(id, EXPORT);
    let held = parse(&store.run(id, r#"{"op":"hold"}"#));
    assert_eq!(held["ok"], true, "{held}");
    let mut over = None;
    for k in 1..6 {
        let a = parse(&store.run(id, &write(k)));
        assert_eq!(a["ok"], true);
        over = a.get("overBudget").cloned().or(over);
    }
    let over = over.expect("the writes say that the hold is over the budget");
    assert!(over["bytes"].as_u64().unwrap() > 1700, "{over}");
    let read = json!({"op": "exportRows", "limit": 5, "hold": held["hold"]}).to_string();
    assert_eq!(store.run(id, &read), export);
    let memory = parse(&store.run(id, r#"{"op":"memory"}"#));
    assert_eq!(
        memory["revisionsHeld"].as_u64().unwrap_or(0),
        0,
        "no kept revision is left: {memory}"
    );
    assert_eq!(
        parse(&store.run(id, r#"{"op":"hold"}"#))["error"],
        "overBudget"
    );
    store.run(
        id,
        &json!({"op": "release", "hold": held["hold"]}).to_string(),
    );
    let a = parse(&store.run(id, &write(9)));
    assert!(a.get("overBudget").is_none(), "{a}");
}

// ---- ADR 0057, D3: caches per held revision (acceptance criterion 5) ---------------------------------------------------------------

/// The one hold of the session, as `memory` lists it.
fn the_hold(s: &mut EngineSession) -> Value {
    run(s, json!({"op": "memory"}))["holds"][0].clone()
}

/// 15 rows (8 nodes and 7 edges); a row weighs 48 bytes in the model, its id and its hash text.
const ROWS: u64 = 15;
/// What a cached row weighs in the model (`rows::CACHED_ROW`): 48 + 32 + 24.
const ROW_MODEL: u64 = 104;

/// 5. `memory` counts `flat`, `dense` and `hashes` of a held revision (the sum is its `bytes`); cold and warm `exportRows` and
/// `diffRows` are byte-identical; a second `diffRows` against the same hold computes no row hash; a write after the hold does not
/// change what the cache holds; `release` frees it (the memory answer drops).
#[test]
fn the_row_hashes_of_a_held_revision_are_made_once_counted_and_freed_by_the_release() {
    let mut s = opened();
    ok(run(&mut s, json!({"op": "holdBudget", "count": 2})));
    let list_base = base_list(&rows(&mut s, json!({"op": "exportRows", "limit": 100})));
    let held = ok(run(&mut s, json!({"op": "hold"})));
    let key = held["hold"].as_str().unwrap().to_string();
    let part = |h: &Value, k: &str| h[k].as_u64().unwrap();
    let parts =
        |h: &Value| part(h, "base") + part(h, "flat") + part(h, "dense") + part(h, "hashes");
    let before = the_hold(&mut s);
    assert_eq!(
        part(&before, "hashes"),
        ROWS * ROW_MODEL,
        "the table is charged whole at the hold, before a read makes it"
    );
    assert_eq!(parts(&before), part(&before, "bytes"));
    assert_eq!(s.held_row_hashes_computed(&key), Some(0));

    // cold, then warm: the same bytes, and the second computes no hash
    let export = json!({"op": "exportRows", "limit": 100, "hold": key});
    let cold = s.run(&export.to_string());
    assert_eq!(parse(&cold)["rows"].as_array().unwrap().len() as u64, ROWS);
    assert_eq!(s.held_row_hashes_computed(&key), Some(ROWS));
    assert_eq!(s.run(&export.to_string()), cold);
    assert_eq!(s.held_row_hashes_computed(&key), Some(ROWS));
    // and the same bytes as the serial read taken at that revision, before any hold
    let serial = parse(&cold);
    assert_eq!(
        serial["rows"],
        parse(&s.run(r#"{"op":"exportRows","limit":100}"#))["rows"]
    );

    // the model of a row: 48 bytes of entry and headers, its 32 hex digits and an id taken as 24 bytes (the hash text is 32 long)
    assert_eq!(serial["rows"][0]["hash"].as_str().unwrap().len(), 32);
    let warm = the_hold(&mut s);
    assert_eq!(
        part(&warm, "hashes"),
        ROWS * ROW_MODEL,
        "building it adds nothing"
    );
    assert_eq!(part(&warm, "hashes"), part(&before, "hashes"));
    assert_eq!(parts(&warm), part(&warm, "bytes"));

    // a write after the hold does not change the held revision's hashes
    s.run(&write(1));
    s.run(&write(2));
    let diff = json!({"op": "diffRows", "limit": 100, "base": {"hold": key}});
    let first = s.run(&diff.to_string());
    let second = s.run(&diff.to_string());
    assert_eq!(first, second, "cold and warm diffRows are the same bytes");
    assert_eq!(
        s.held_row_hashes_computed(&key),
        Some(ROWS),
        "no hash again"
    );
    let after_writes = the_hold(&mut s);
    assert_eq!(part(&after_writes, "hashes"), part(&warm, "hashes"));
    // the answer is the diff against the rows of that revision as a list
    let by_list = s.run(&json!({"op": "diffRows", "limit": 100, "base": list_base}).to_string());
    assert_eq!(
        parse(&first)["rows"],
        parse(&by_list)["rows"],
        "held base and list base give the same rows"
    );
    assert_eq!(
        s.run(&export.to_string()),
        cold,
        "the held rows did not move"
    );

    // release frees the cache
    let held_bytes = run(&mut s, json!({"op": "memory"}))["holdsBytes"]
        .as_u64()
        .unwrap();
    assert!(held_bytes >= part(&warm, "hashes"));
    ok(run(&mut s, json!({"op": "release", "hold": key})));
    let memory = run(&mut s, json!({"op": "memory"}));
    assert!(memory.get("holds").is_none(), "{memory}");
    assert!(
        memory.get("holdsBytes").is_none(),
        "the memory answer drops the hold and its cache: {memory}"
    );
}

/// The table counts against the hold budget (the portable model, `u64`) from the hold on, built or not: a read that makes it changes
/// nothing, so it cannot take the budget over.
#[test]
fn the_row_hash_table_is_charged_at_the_hold_and_a_read_adds_nothing() {
    let mut s = opened();
    ok(run(
        &mut s,
        json!({"op": "holdBudget", "count": 3, "bytes": 2 * ROWS * ROW_MODEL + 100}),
    ));
    let a = ok(run(&mut s, json!({"op": "hold"})));
    let b = ok(run(&mut s, json!({"op": "hold"})));
    let refused = run(&mut s, json!({"op": "hold"}));
    assert_eq!(refused["error"], "overBudget", "{refused}");
    assert_eq!(refused["needBytes"], 3 * ROWS * ROW_MODEL);
    let before = run(&mut s, json!({"op": "memory"}))["holdsBytes"].clone();
    ok(run(
        &mut s,
        json!({"op": "exportRows", "limit": 3, "hold": a["hold"]}),
    ));
    assert_eq!(run(&mut s, json!({"op": "memory"}))["holdsBytes"], before);
    ok(run(&mut s, json!({"op": "release", "hold": b["hold"]})));
    ok(run(&mut s, json!({"op": "hold"})));
}

/// Native, concurrent: several reads of one held revision at once, and a release in the middle of them: the book counts the table
/// once while the hold stands (reads change nothing), and nothing after the release; every answer is the serial one or `gone`.
#[test]
fn concurrent_reads_of_one_hold_and_a_release_in_the_middle_leave_the_book_exact() {
    let (store, id) = store(2);
    let held = parse(&store.run(id, r#"{"op":"hold"}"#));
    let read = json!({"op": "exportRows", "limit": 100, "hold": held["hold"]}).to_string();
    let serial = store.run(id, &read);
    let counted = store.hold_load_counted(id).unwrap();
    assert_eq!(counted.0, 1);
    assert!(counted.1 >= ROWS * ROW_MODEL, "{counted:?}");
    let release = json!({"op": "release", "hold": held["hold"]}).to_string();
    let answers: Vec<String> = std::thread::scope(|scope| {
        let readers: Vec<_> = (0..6)
            .map(|_| {
                scope.spawn(|| {
                    (0..20)
                        .map(|_| match store.pin_read(id, &read) {
                            Some(pinned) => store.run_at(id, &pinned, &read),
                            None => store.run(id, &read),
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        store.run(id, &r#"{"op":"memory"}"#.to_string());
        assert_eq!(store.hold_load_counted(id).unwrap().1, counted.1);
        let ended = parse(&store.run(id, &release));
        assert_eq!(ended["released"], true);
        readers
            .into_iter()
            .flat_map(|r| r.join().unwrap())
            .collect()
    });
    for a in &answers {
        assert!(
            *a == serial || parse(a)["error"] == "gone",
            "a read answered neither the serial rows nor gone: {a}"
        );
    }
    assert_eq!(store.hold_load_counted(id).unwrap(), (0, 0));
}

/// In the store, a read pinned to a hold makes the table; `memory` lists it, and the release frees it.
#[test]
fn in_the_store_the_table_is_listed_and_freed_by_the_release() {
    let (store, id) = store(3);
    let a = parse(&store.run(id, r#"{"op":"hold"}"#));
    assert_eq!(a["ok"], true, "{a}");
    let read = json!({"op": "exportRows", "limit": 100, "hold": a["hold"]}).to_string();
    let cold = store.run(id, &read);
    assert_eq!(store.run(id, &read), cold);
    let memory = parse(&store.run(id, r#"{"op":"memory"}"#));
    assert!(
        memory["holds"][0]["hashes"].as_u64().unwrap() > 0,
        "{memory}"
    );
    store.run(id, &json!({"op": "release", "hold": a["hold"]}).to_string());
    assert!(parse(&store.run(id, r#"{"op":"memory"}"#))
        .get("holds")
        .is_none());
}

/// A read pinned in the store that finds a hold expired recounts the book's hold load at once, without a write (#972 review).
#[test]
fn a_shared_read_that_finds_a_hold_expired_recounts_the_hold_load() {
    let (store, id) = store(2);
    let held = parse(&store.run(id, r#"{"op":"hold","nowMs":1000}"#));
    assert_eq!(held["ok"], true, "{held}");
    assert_eq!(store.hold_load_counted(id).unwrap().0, 1);
    let read = json!({"op": "exportRows", "limit": 3, "hold": held["hold"], "nowMs": 1_000_000})
        .to_string();
    // pinned like a host does, then answered: the hold is past its time, so the read is refused and the book no longer counts it
    assert!(store.pin_read(id, &read).is_none());
    assert_eq!(store.hold_load_counted(id).unwrap().0, 0);
    assert_eq!(parse(&store.run(id, &read))["reason"], "expired");
}
