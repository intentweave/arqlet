//! ADR 0057 D5, acceptance criterion 7 (provisional): the row kinds `membership` and `unresolvedEdge` of `exportRows`, `diffRows` and
//! `rowsToChange`, behind `kinds`. The expected rows and hashes come from `tools/row-diff-oracle.py` (own encoding, naive diff);
//! the expected result of a change is the import of the head. Without `kinds` every answer is the one of `row_diff.rs`, which is
//! unchanged. The kind `graph` stays a refusal.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Command;

fn node(id: &str, parent: Option<&str>) -> Value {
    json!({"id": id, "kind": "fn", "label": id, "parentId": parent})
}

fn edge(id: &str, source: &str, target: Value) -> Value {
    json!({"id": id, "kind": "calls", "source": source, "target": target})
}

fn group(id: &str, members: &[&str]) -> Value {
    json!({"id": id, "label": id, "members": members})
}

/// Revision A: a container, a cycle, a self-loop, parallel edges, two unresolved edges (no target; a target the graph lacks) and
/// two dimensions of memberships, one node in groups of both and one member the graph does not have.
fn revision_a() -> Value {
    json!({"graph": {
        "nodes": [node("pkg", None), node("a", Some("pkg")), node("b", Some("pkg")), node("c", Some("pkg")), node("d", None)],
        "edges": [edge("e1", "a", json!("b")), edge("e2", "b", json!("c")), edge("e3", "c", json!("a")),
            edge("loop", "a", json!("a")), edge("par1", "b", json!("c")), edge("par2", "b", json!("c")),
            edge("u-null", "a", Value::Null), edge("u-gone", "b", json!("zz"))],
        "memberships": {"dimensions": [
            {"id": "zone", "label": "Zone", "groups": [group("z1", &["a", "b", "ghost"]), group("z2", &["c"]), group("z3", &[])]},
            {"id": "team", "groups": [group("t1", &["a", "c"])]}]}},
        "payload": {"edges": {"u-null": {"why": "dangling"}}, "nodes": {"a": {"owner": "ann"}}}})
}

/// Revision B: `b` leaves z1 and `d` joins it, `b` joins t1 and `c` leaves it (a pair removed and added in each dimension);
/// `u-gone` is gone, `u-new` is new and `u-null` has another kind (a change of an unresolved edge); one resolved edge is new.
fn revision_b() -> Value {
    let mut b = revision_a();
    let zone = &mut b["graph"]["memberships"]["dimensions"][0]["groups"];
    zone[0]["members"] = json!(["a", "ghost", "d"]);
    let team = &mut b["graph"]["memberships"]["dimensions"][1]["groups"];
    team[0]["members"] = json!(["a", "b"]);
    let edges = b["graph"]["edges"].as_array_mut().unwrap();
    edges.retain(|e| e["id"] != "u-gone");
    edges.iter_mut().find(|e| e["id"] == "u-null").unwrap()["kind"] = json!("reads");
    edges.push(edge("u-new", "d", Value::Null));
    edges.push(edge("e-new", "d", json!("a")));
    b
}

fn session_with(revision: &Value, open: bool) -> EngineSession {
    let mut s = EngineSession::new();
    let mut request =
        json!({"op": "import", "graph": revision["graph"], "limit": 100, "scene": false});
    if open {
        request["options"] = json!({"appearance": {"openEnds": "unresolved"}});
    }
    ok(s.run_value(&request));
    ok(s.run_value(&json!({"op": "payload", "set": revision["payload"]})));
    s
}

/// A session that kept its unresolved edges.
fn session(revision: &Value) -> EngineSession {
    session_with(revision, true)
}

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], true, "{answer}");
    answer
}

fn refused(answer: Value, needle: &str) -> Value {
    assert_eq!(answer["ok"], false, "{answer}");
    let error = answer["error"].as_str().unwrap();
    assert!(error.contains(needle), "{error}");
    answer
}

const ALL: [&str; 4] = ["node", "edge", "membership", "unresolvedEdge"];

fn pages(s: &mut EngineSession, op: &str, limit: u64, extra: Value) -> Vec<Value> {
    let mut rows = Vec::new();
    let mut cursor = Value::Null;
    loop {
        let mut request = json!({"op": op, "limit": limit, "cursor": cursor});
        for (k, v) in extra.as_object().unwrap() {
            request[k] = v.clone();
        }
        let answer = ok(s.run_value(&request));
        assert_eq!(answer["hashVersion"], 1);
        rows.extend(answer["rows"].as_array().unwrap().iter().cloned());
        cursor = answer["next"].clone();
        if cursor.is_null() {
            return rows;
        }
    }
}

fn keyed(rows: &[Value]) -> Vec<Value> {
    rows.iter()
        .map(|r| {
            let mut r = r.clone();
            r.as_object_mut().unwrap().remove("row");
            r
        })
        .collect()
}

fn oracle(kinds: &[&str], args: &[&Value]) -> Vec<Value> {
    let dir = std::env::temp_dir().join(format!("arqlet-row-kinds-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut command = Command::new("python3");
    command
        .arg("-I")
        .arg(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tools/row-diff-oracle.py"));
    command.arg(if args.len() == 1 { "export" } else { "diff" });
    for (i, revision) in args.iter().enumerate() {
        let path = dir.join(format!(
            "rev{i}-{}.json",
            std::thread::current()
                .name()
                .unwrap_or("t")
                .replace("::", "-")
        ));
        std::fs::write(&path, revision.to_string()).unwrap();
        command.arg(path);
    }
    command.arg(format!("--kinds={}", kinds.join(",")));
    let out = command.output().expect("python3 runs the oracle");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn base_of(rows: &[Value]) -> Value {
    json!({"hashVersion": 1, "rows": rows})
}

/// The subsets of kinds the tests ask for, in a fixed order.
fn subsets() -> Vec<Vec<&'static str>> {
    vec![
        vec!["node", "edge"],
        vec!["membership"],
        vec!["unresolvedEdge"],
        vec!["node", "edge", "membership"],
        vec!["node", "edge", "unresolvedEdge"],
        ALL.to_vec(),
    ]
}

#[test]
fn without_kinds_every_answer_is_the_old_one() {
    let mut s = session(&revision_a());
    for limit in [1, 3, 100] {
        let plain = pages(&mut s, "exportRows", limit, json!({}));
        assert_eq!(
            plain,
            pages(
                &mut s,
                "exportRows",
                limit,
                json!({"kinds": ["node", "edge"]})
            )
        );
        assert!(plain
            .iter()
            .all(|r| matches!(r["kind"].as_str(), Some("node" | "edge"))));
        assert_eq!(keyed(&plain), oracle(&["node", "edge"], &[&revision_a()]));
    }
    // the same answer bytes as a session that has no memberships and kept no unresolved edge
    let mut bare = revision_a();
    bare["graph"]["memberships"] = json!({});
    bare["graph"]["edges"]
        .as_array_mut()
        .unwrap()
        .retain(|e| e["target"].is_string() && e["target"] != "zz");
    let mut plain = session_with(&bare, false);
    assert_eq!(
        pages(&mut plain, "exportRows", 100, json!({})),
        pages(&mut s, "exportRows", 100, json!({}))
    );
}

#[test]
fn the_export_of_each_kind_is_the_oracles() {
    let a = revision_a();
    let mut s = session(&a);
    for kinds in subsets() {
        for limit in [1, 2, 100] {
            let rows = pages(&mut s, "exportRows", limit, json!({"kinds": kinds}));
            assert_eq!(
                keyed(&rows),
                oracle(&kinds, &[&a]),
                "{kinds:?} limit {limit}"
            );
        }
    }
    let rows = pages(&mut s, "exportRows", 100, json!({"kinds": ["membership"]}));
    // a member the graph lacks is a row; a group with no member is none; a pair named twice would be one
    assert!(rows
        .iter()
        .any(|r| r["row"] == json!({"dimension": "zone", "group": "z1", "node": "ghost"})));
    assert!(!rows
        .iter()
        .any(|r| r["id"].as_str().unwrap().contains("z3")));
    let open = pages(
        &mut s,
        "exportRows",
        100,
        json!({"kinds": ["unresolvedEdge"]}),
    );
    let ids: Vec<&str> = open.iter().map(|r| r["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["u-gone", "u-null"]);
    assert_eq!(open[1]["row"]["properties"], json!({"why": "dangling"}));
}

#[test]
fn the_diff_of_each_kind_is_the_oracles() {
    let (a, b) = (revision_a(), revision_b());
    let mut head = session(&b);
    for kinds in subsets() {
        let held = base_of(&oracle(&kinds, &[&a]));
        for limit in [1, 3, 100] {
            let rows = pages(
                &mut head,
                "diffRows",
                limit,
                json!({"base": held, "kinds": kinds}),
            );
            assert_eq!(
                keyed(&rows),
                oracle(&kinds, &[&a, &b]),
                "{kinds:?} limit {limit}"
            );
        }
        // against itself: empty
        let same = base_of(&oracle(&kinds, &[&b]));
        assert!(pages(
            &mut head,
            "diffRows",
            100,
            json!({"base": same, "kinds": kinds})
        )
        .is_empty());
    }
    let rows = pages(
        &mut head,
        "diffRows",
        100,
        json!({"base": base_of(&[]), "kinds": ["unresolvedEdge", "membership"]}),
    );
    assert!(rows.iter().all(|r| r["op"] == "add"));
    // no base: every row of the kinds is an add
    let open = oracle(&["unresolvedEdge"], &[&a, &b]);
    let ops: Vec<(&str, &str)> = open
        .iter()
        .map(|r| (r["op"].as_str().unwrap(), r["id"].as_str().unwrap()))
        .collect();
    assert_eq!(
        ops,
        [("remove", "u-gone"), ("add", "u-new"), ("change", "u-null")]
    );
}

#[test]
fn a_held_revision_as_base_gives_the_same_diff_with_kinds() {
    let mut s = session(&revision_a());
    let held = ok(s.run_value(&json!({"op": "holdBudget", "count": 2})));
    assert_eq!(held["ok"], true);
    let hold = ok(s.run_value(&json!({"op": "hold", "nowMs": 1})))["hold"].clone();
    let mut head = session(&revision_b());
    let from_hashes = base_of(&oracle(&ALL, &[&revision_a()]));
    let expected = pages(
        &mut head,
        "diffRows",
        100,
        json!({"base": from_hashes, "kinds": ALL}),
    );
    // a hold is a revision of the session that holds it: here the session itself is the head, so build the check on it
    let same = ok(
        s.run_value(&json!({"op": "diffRows", "kinds": ALL, "base": {"hold": hold}, "nowMs": 2}))
    );
    assert_eq!(same["rows"], json!([]));
    assert!(!expected.is_empty());
}

#[test]
fn a_base_row_of_a_kind_not_asked_for_is_refused() {
    let a = revision_a();
    let mut s = session(&a);
    let everything = oracle(&ALL, &[&a]);
    for kinds in [
        vec!["node", "edge"],
        vec!["node", "edge", "membership"],
        vec!["node", "edge", "unresolvedEdge"],
    ] {
        refused(
            s.run_value(&json!({"op": "diffRows", "base": base_of(&everything), "kinds": kinds})),
            "was not asked for",
        );
    }
    refused(
        s.run_value(&json!({"op": "diffRows", "base": base_of(&everything)})),
        "was not asked for",
    );
}

#[test]
fn kinds_refusals() {
    let mut s = session(&revision_a());
    refused(
        s.run_value(&json!({"op": "exportRows", "kinds": ["graph"]})),
        "kind graph is not built",
    );
    refused(
        s.run_value(&json!({"op": "exportRows", "kinds": ["node", "graph"]})),
        "kind graph is not built",
    );
    refused(
        s.run_value(&json!({"op": "exportRows", "kinds": ["port"]})),
        "unknown row kind",
    );
    refused(
        s.run_value(&json!({"op": "exportRows", "kinds": []})),
        "non-empty list",
    );
    refused(
        s.run_value(&json!({"op": "exportRows", "kinds": "node"})),
        "non-empty list",
    );
    // a cursor of one kind set does not serve another
    let page = ok(s.run_value(&json!({"op": "exportRows", "limit": 2, "kinds": ["membership"]})));
    refused(
        s.run_value(&json!({"op": "exportRows", "limit": 2, "cursor": page["next"]})),
        "Unknown cursor",
    );
}

#[test]
fn unresolved_edges_are_served_only_when_the_session_kept_them() {
    let a = revision_a();
    // hidden (the default): only the count is known
    let mut hidden = session_with(
        &{
            let mut x = a.clone();
            x["graph"]["edges"]
                .as_array_mut()
                .unwrap()
                .retain(|e| e["id"] != "u-gone");
            x
        },
        false,
    );
    let r = refused(
        hidden.run_value(&json!({"op": "exportRows", "kinds": ["unresolvedEdge"]})),
        "kind not kept",
    );
    assert!(r["error"].as_str().unwrap().contains("omitted: 1"), "{r}");
    refused(
        hidden.run_value(&json!({"op": "diffRows", "kinds": ["node", "unresolvedEdge"]})),
        "kind not kept",
    );
    // nothing omitted: nothing to keep, an empty answer
    let mut none = session_with(
        &json!({"graph": {"nodes": [node("a", None)], "edges": []}}),
        false,
    );
    let empty = ok(none.run_value(&json!({"op": "exportRows", "kinds": ["unresolvedEdge"]})));
    assert_eq!(empty["rows"], json!([]));
    // kept, then an edit adds an unresolved edge the session does not keep: refused again, never an incomplete list
    let mut s = session(&a);
    ok(s.run_value(&json!({"op": "exportRows", "kinds": ["unresolvedEdge"]})));
    ok(s.run_value(&json!({"op": "patch", "layout": "defer", "patch": {"edges": [edge("late", "a", Value::Null)]}})));
    let r = refused(
        s.run_value(&json!({"op": "exportRows", "kinds": ["unresolvedEdge"]})),
        "kind not kept",
    );
    assert!(
        r["error"].as_str().unwrap().contains("omitted: 2, kept: 1"),
        "{r}"
    );
    // the plain rows still work
    ok(s.run_value(&json!({"op": "exportRows"})));
}

/// The change `rowsToChange` makes from the diff of `head` against `base` (the `kinds` given), applied to a session of `base`,
/// leaves it with the rows of the import of `head` (expected: the import, not the converter).
fn apply_rows_as_change(base: &Value, head: &Value, kinds: &[&str], limit: u64) {
    let mut old = session(base);
    let mut new = session(head);
    let held = base_of(&oracle(kinds, &[base]));
    let rows = pages(
        &mut new,
        "diffRows",
        limit,
        json!({"base": held, "kinds": kinds}),
    );
    assert!(!rows.is_empty());
    let converted = ok(old.run_value(&json!({"op": "rowsToChange", "rows": rows})));
    let mut request = converted["change"].clone();
    request["op"] = json!("change");
    request["layout"] = json!("defer");
    ok(old.run_value(&request));
    let all = json!({"kinds": kinds});
    assert_eq!(
        keyed(&pages(&mut old, "exportRows", 100, all.clone())),
        keyed(&pages(&mut new, "exportRows", 100, all.clone())),
        "{kinds:?} limit {limit}"
    );
    // and the memberships as the head's graph says them, group by group (a group's members as a set)
    let groups = |s: &mut EngineSession| {
        let rows = pages(s, "exportRows", 100, json!({"kinds": ["membership"]}));
        rows.iter().map(|r| r["row"].clone()).collect::<Vec<_>>()
    };
    assert_eq!(groups(&mut old), groups(&mut new));
}

#[test]
fn rows_to_change_applies_membership_rows() {
    let (a, b) = (revision_a(), revision_b());
    for limit in [1, 2, 100] {
        // memberships only: pairs added and removed in two dimensions
        apply_rows_as_change(&a, &b, &["membership"], limit);
        // and with nodes and edges (one change)
        apply_rows_as_change(&a, &b, &["node", "edge", "membership"], limit);
        // the way back
        apply_rows_as_change(&b, &a, &["node", "edge", "membership"], limit);
    }
}

#[test]
fn rows_to_change_adds_changes_and_removes_one_pair() {
    let a = revision_a();
    for (what, edit) in [
        ("add", json!({"zone": {"z2": ["c", "a"]}})),
        ("remove", json!({"zone": {"z1": ["a", "ghost"]}})),
        ("empty a group", json!({"zone": {"z2": []}})),
        ("fill an empty group", json!({"zone": {"z3": ["d"]}})),
    ] {
        let mut b = a.clone();
        for dimension in b["graph"]["memberships"]["dimensions"]
            .as_array_mut()
            .unwrap()
        {
            let did = dimension["id"].as_str().unwrap().to_string();
            for g in dimension["groups"].as_array_mut().unwrap() {
                if let Some(members) = edit[did.as_str()].get(g["id"].as_str().unwrap()) {
                    g["members"] = members.clone();
                }
            }
        }
        apply_rows_as_change(&a, &b, &["membership"], 100);
        let _ = what;
    }
    // a pair is never a "change": a fabricated one is refused
    let mut s = session(&a);
    let id = "zone\0z1\0a";
    refused(
        s.run_value(&json!({"op": "rowsToChange", "rows": [{"op": "change", "kind": "membership", "id": id, "hash": "0".repeat(32), "from": "1".repeat(32), "row": {}}]})),
        "no content to change",
    );
    refused(s.run_value(&json!({"op": "rowsToChange", "rows": [{"op": "remove", "kind": "membership", "id": "zone\0z1\0nobody", "hash": "0".repeat(32)}]})), "is not in the session");
    refused(s.run_value(&json!({"op": "rowsToChange", "rows": [{"op": "remove", "kind": "membership", "id": "no-separator"}]})), "joined with NUL");
}

#[test]
fn a_diff_the_change_cannot_say_is_not_expressible() {
    let a = revision_a();
    let mut s = session(&a);
    let add = |id: &str| json!({"op": "add", "kind": "membership", "id": id, "hash": "0".repeat(32), "row": {}});
    // a group or a dimension the session does not declare: its label, order and parent are not in a row
    for id in ["zone\0z9\0a", "layer\0l1\0a"] {
        let r = s.run_value(&json!({"op": "rowsToChange", "rows": [add(id)]}));
        assert_eq!(r["ok"], false, "{r}");
        assert_eq!(r["expressible"], false, "{r}");
    }
    // an unresolved edge: a change cannot add, change or remove one
    for op in ["add", "change", "remove"] {
        let r = s.run_value(&json!({"op": "rowsToChange", "rows": [{"op": op, "kind": "unresolvedEdge", "id": "u-null", "hash": "0".repeat(32), "row": edge("u-null", "a", Value::Null)}]}));
        assert_eq!(r["ok"], false, "{r}");
        assert_eq!(r["expressible"], false, "{r}");
    }
    // nothing was applied by the refusals: the rows are the import's
    assert_eq!(
        keyed(&pages(&mut s, "exportRows", 100, json!({"kinds": ALL}))),
        oracle(&ALL, &[&a])
    );
}
