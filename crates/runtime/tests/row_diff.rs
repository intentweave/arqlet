//! #592, ADR 0045 I2 (provisional): `exportRows` and `diffRows`, the rows of the source graph with content hashes, paged, for a
//! store that writes only the delta. The expected hashes and the expected diff come from `tools/row-diff-oracle.py`, which
//! shares no code with the engine (hashlib SHA-256, its own canonical encoding, a naive dictionary comparison).
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;

fn node(id: &str, kind: &str, label: &str, parent: Option<&str>) -> Value {
    json!({"id": id, "kind": kind, "label": label, "parentId": parent})
}

fn edge(id: &str, source: &str, target: &str) -> Value {
    json!({"id": id, "kind": "calls", "source": source, "target": target})
}

/// Revision A: a container, a cycle, a self-loop, parallel edges, a weight, a shape, ids that sort differently as bytes and
/// as characters, an unresolved edge (no target; an import leaves it out), and properties of several JSON types.
fn revision_a() -> Value {
    let mut square = node("s", "fn", "square", Some("pkg"));
    square["shape"] = json!("square");
    let mut weighted = edge("e-w", "a", "b");
    weighted["weight"] = json!(7);
    json!({"graph": {
        "nodes": [node("pkg", "package", "pkg", None), node("a", "fn", "a", Some("pkg")), node("b", "fn", "b", Some("pkg")),
            node("c", "fn", "c \"quoted\"\n", Some("pkg")), square, node("\u{e9}", "fn", "accent", None),
            node("Z", "fn", "upper", None), node("\u{1f600}", "fn", "astral", None)],
        "edges": [edge("e1", "a", "b"), edge("e2", "b", "c"), edge("e3", "c", "a"), edge("loop", "a", "a"),
            edge("par1", "b", "c"), edge("par2", "b", "c"), weighted, json!({"id": "dangling", "kind": "calls", "source": "a", "target": null})]},
        "payload": {"nodes": {"a": {"owner": "ann", "loc": 12, "ratio": 0.5, "big": 1e21, "tiny": 1e-7, "edge": 1.5e300, "whole": 1000.0, "tags": ["x", "y"], "meta": {"z": null, "b": true}},
            "c": {"owner": "bob"}, "\u{e9}": {"name": "caf\u{e9}"}}, "edges": {"e1": {"n": 3}, "par2": {"note": "second"}}}})
}

/// Revision B: `a` relabelled, `c` loses a property, `b` gains one, `e2` retargeted, a node and an edge added, `Z` and `e3`
/// removed, a property value changed from integer to float.
fn revision_b() -> Value {
    let mut b = revision_a();
    let nodes = b["graph"]["nodes"].as_array_mut().unwrap();
    nodes.retain(|n| n["id"] != "Z");
    nodes.iter_mut().find(|n| n["id"] == "a").unwrap()["label"] = json!("a renamed");
    nodes.push(node("new", "fn", "new", Some("pkg")));
    let edges = b["graph"]["edges"].as_array_mut().unwrap();
    edges.retain(|e| e["id"] != "e3");
    edges.iter_mut().find(|e| e["id"] == "e2").unwrap()["target"] = json!("a");
    edges.push(edge("e-new", "new", "a"));
    b["payload"]["nodes"]["c"] = json!({});
    b["payload"]["nodes"]["b"] = json!({"owner": "cy"});
    b["payload"]["edges"]["e1"] = json!({"n": 3.5});
    b
}

fn session(revision: &Value) -> EngineSession {
    let mut s = EngineSession::new();
    ok(s.run_value(
        &json!({"op": "import", "graph": revision["graph"], "limit": 100, "scene": false}),
    ));
    ok(s.run_value(&json!({"op": "payload", "set": revision["payload"]})));
    s
}

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], true, "{answer}");
    answer
}

fn refused(answer: Value, needle: &str) {
    assert_eq!(answer["ok"], false, "{answer}");
    let error = answer["error"].as_str().unwrap();
    assert!(error.contains(needle), "{error}");
}

/// Every page of `op` joined, with `extra` fields in each request.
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
        let page = answer["rows"].as_array().unwrap();
        assert!(page.len() as u64 <= limit);
        rows.extend(page.iter().cloned());
        cursor = answer["next"].clone();
        if cursor.is_null() {
            return rows;
        }
        assert_eq!(page.len() as u64, limit, "only the last page is short");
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

/// The oracle's answer for the revision files written under the temp directory.
fn oracle(args: &[&Value]) -> Vec<Value> {
    let dir = std::env::temp_dir().join(format!("arqlet-row-diff-{}", std::process::id()));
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

#[test]
fn the_export_has_the_oracles_hashes_in_id_order() {
    let a = revision_a();
    let expected = oracle(&[&a]);
    // the dangling edge is left out, nodes come before edges, ids are ordered by their bytes ("Z" < "a" < "\u{e9}" < astral)
    assert_eq!(expected.len(), 8 + 7);
    let mut s = session(&a);
    for limit in [1, 2, 4, 15, 100] {
        let rows = pages(&mut s, "exportRows", limit, json!({}));
        assert_eq!(keyed(&rows), expected, "limit {limit}");
    }
    // a row carries what a store writes: the fields and the properties
    let rows = pages(&mut s, "exportRows", 100, json!({}));
    let a_row = rows
        .iter()
        .find(|r| r["id"] == "a" && r["kind"] == "node")
        .unwrap();
    assert_eq!(a_row["row"]["label"], "a");
    assert_eq!(a_row["row"]["properties"]["loc"], 12);
    assert!(rows.iter().find(|r| r["id"] == "b").unwrap()["row"]
        .get("properties")
        .is_none());
}

#[test]
fn the_diff_is_the_oracles_diff_and_applying_it_gives_the_new_revision() {
    let (a, b) = (revision_a(), revision_b());
    let base = oracle(&[&a]);
    let expected = oracle(&[&a, &b]);
    assert_eq!(
        expected
            .iter()
            .map(|r| r["op"].as_str().unwrap())
            .filter(|o| *o == "add")
            .count(),
        2
    );
    let mut s = session(&b);
    for limit in [1, 2, 3, 100] {
        let rows = pages(&mut s, "diffRows", limit, json!({"base": base_of(&base)}));
        assert_eq!(keyed(&rows), expected, "limit {limit}");
        // adds and changes carry the new row, removes do not
        for r in &rows {
            assert_eq!(r.get("row").is_some(), r["op"] != "remove", "{r}");
        }
        // applying the rows to the base gives the new revision's export
        let mut held: BTreeMap<(String, String), String> = base
            .iter()
            .map(|r| {
                (
                    (r["kind"].to_string(), r["id"].to_string()),
                    r["hash"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        for r in &rows {
            let key = (r["kind"].to_string(), r["id"].to_string());
            match r["op"].as_str().unwrap() {
                "remove" => assert!(held.remove(&key).is_some()),
                "change" => assert_eq!(
                    held.insert(key, r["hash"].as_str().unwrap().into())
                        .unwrap(),
                    r["from"]
                ),
                _ => assert!(held
                    .insert(key, r["hash"].as_str().unwrap().into())
                    .is_none()),
            }
        }
        let new: BTreeMap<_, _> = oracle(&[&b])
            .iter()
            .map(|r| {
                (
                    (r["kind"].to_string(), r["id"].to_string()),
                    r["hash"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        assert_eq!(held, new, "limit {limit}");
    }
}

#[test]
fn the_same_input_gives_an_empty_diff_and_no_base_gives_every_row_as_an_add() {
    let a = revision_a();
    let mut s = session(&a);
    let base = oracle(&[&a]);
    let same = ok(s.run_value(&json!({"op": "diffRows", "base": base_of(&base)})));
    assert_eq!(same["rows"], json!([]));
    assert_eq!(same["next"], Value::Null);
    let all = pages(&mut s, "diffRows", 4, json!({"base": null}));
    assert!(all.iter().all(|r| r["op"] == "add"));
    assert_eq!(all.len(), base.len());
    // the same rows as the export
    let export = pages(&mut s, "exportRows", 4, json!({}));
    for (x, y) in all.iter().zip(&export) {
        assert_eq!(
            (&x["id"], &x["hash"], &x["row"]),
            (&y["id"], &y["hash"], &y["row"])
        );
    }
}

#[test]
fn a_host_may_send_only_the_rest_of_the_base_after_the_cursor() {
    let (a, b) = (revision_a(), revision_b());
    let base = oracle(&[&a]);
    let mut s = session(&b);
    let first = ok(s.run_value(&json!({"op": "diffRows", "limit": 2, "base": base_of(&base)})));
    let cursor = first["next"].as_str().unwrap();
    // the key of the cursor's row is the last of the first page
    let last = first["rows"][1].clone();
    let after: Vec<Value> = base
        .iter()
        .filter(|r| {
            let rank = |kind: &Value| (kind != "node") as u8;
            (rank(&r["kind"]), r["id"].as_str().unwrap().as_bytes())
                > (rank(&last["kind"]), last["id"].as_str().unwrap().as_bytes())
        })
        .cloned()
        .collect();
    let second = ok(s.run_value(
        &json!({"op": "diffRows", "limit": 100, "cursor": cursor, "base": base_of(&after)}),
    ));
    let whole = pages(&mut s, "diffRows", 100, json!({"base": base_of(&base)}));
    let joined: Vec<Value> = first["rows"]
        .as_array()
        .unwrap()
        .iter()
        .chain(second["rows"].as_array().unwrap())
        .cloned()
        .collect();
    assert_eq!(joined, whole);
}

#[test]
fn refusals() {
    let (a, b) = (revision_a(), revision_b());
    let base = oracle(&[&a]);
    // no session content yet
    refused(
        EngineSession::new().run_value(&json!({"op": "exportRows"})),
        "no view yet",
    );
    let mut s = session(&b);
    let revision = ok(s.run_value(&json!({"op": "exportRows"})))["revision"].clone();
    // a stale revision, and a stale content revision
    refused(
        s.run_value(&json!({"op": "exportRows", "expectedRevision": 9999})),
        "Stale",
    );
    refused(
        s.run_value(&json!({"op": "diffRows", "expectedContentRevision": 9999, "base": null})),
        "Stale",
    );
    ok(s.run_value(&json!({"op": "exportRows", "expectedRevision": revision})));
    // a cursor made before a write
    let page = ok(s.run_value(&json!({"op": "exportRows", "limit": 2})));
    let cursor = page["next"].clone();
    ok(s.run_value(&json!({"op": "payload", "set": {"nodes": {"b": {"owner": "dee"}}}})));
    refused(
        s.run_value(&json!({"op": "exportRows", "cursor": cursor})),
        "Stale cursor",
    );
    ok(s.run_value(&json!({"op": "patch", "patch": {"nodes": [node("late", "fn", "late", None)]}, "scene": false})));
    let fresh = ok(s.run_value(&json!({"op": "exportRows", "limit": 2})))["next"].clone();
    ok(s.run_value(&json!({"op": "patch", "patch": {"nodes": [node("later", "fn", "later", None)]}, "scene": false})));
    refused(
        s.run_value(&json!({"op": "diffRows", "cursor": fresh, "base": null})),
        "Stale cursor",
    );
    refused(
        s.run_value(&json!({"op": "exportRows", "cursor": "nonsense"})),
        "Unknown cursor",
    );
    refused(
        s.run_value(&json!({"op": "exportRows", "cursor": 5})),
        "cursor must be a string",
    );
    // the page budget: a limit of zero, one above the maximum, one that is no number
    for limit in [json!(0), json!(10_001), json!("many"), json!(1.5)] {
        refused(
            s.run_value(&json!({"op": "exportRows", "limit": limit})),
            "limit must be",
        );
    }
    ok(s.run_value(&json!({"op": "exportRows", "limit": 10_000})));
    // a base the engine cannot read
    refused(
        s.run_value(&json!({"op": "diffRows", "base": {"hashVersion": 2, "rows": []}})),
        "hashVersion",
    );
    refused(
        s.run_value(&json!({"op": "diffRows", "base": {"hashVersion": 1}})),
        "base must be",
    );
    // hashVersion is required, whatever the rows are
    refused(
        s.run_value(&json!({"op": "diffRows", "base": {"rows": []}})),
        "(missing)",
    );
    refused(
        s.run_value(&json!({"op": "diffRows", "base": [1]})),
        "hashVersion",
    );
    refused(s.run_value(&json!({"op": "diffRows", "base": {"hashVersion": 1, "rows": [{"kind": "tree", "id": "a", "hash": "0".repeat(32)}]}})), "kind");
    // a hash is exactly 32 lowercase hex digits
    for bad in [
        "x",
        "",
        &"A".repeat(32),
        &"0".repeat(31),
        &"0".repeat(33),
        &"g".repeat(32),
    ] {
        refused(
            s.run_value(&json!({"op": "diffRows", "base": {"hashVersion": 1, "rows": [{"kind": "node", "id": "a", "hash": bad}]}})),
            "32 lowercase hex",
        );
    }
    let mut twice = base.clone();
    twice.push(base[0].clone());
    refused(
        s.run_value(&json!({"op": "diffRows", "base": base_of(&twice)})),
        "duplicate base row",
    );
    // a refused request leaves the session as it was
    let before = ok(s.run_value(&json!({"op": "export"})))["snapshot"].to_string();
    refused(
        s.run_value(&json!({"op": "diffRows", "limit": 0})),
        "limit must be",
    );
    assert_eq!(
        before,
        ok(s.run_value(&json!({"op": "export"})))["snapshot"].to_string()
    );
}

#[test]
fn rows_follow_the_session_through_changes() {
    let a = revision_a();
    let mut s = session(&a);
    let base = pages(&mut s, "exportRows", 100, json!({}));
    ok(s.run_value(&json!({"op": "change", "scene": false,
        "patch": {"nodes": [node("k", "fn", "k", Some("pkg"))], "edges": [edge("ek", "k", "a")], "removeNodes": ["Z"]},
        "payload": {"set": {"nodes": {"k": {"v": 1}}}}})));
    let diff = pages(
        &mut s,
        "diffRows",
        3,
        json!({"base": base_of(&keyed(&base))}),
    );
    let summary: Vec<(String, String, String)> = diff
        .iter()
        .map(|r| {
            (
                r["op"].as_str().unwrap().into(),
                r["kind"].as_str().unwrap().into(),
                r["id"].as_str().unwrap().into(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            ("remove", "node", "Z"),
            ("add", "node", "k"),
            ("add", "edge", "ek")
        ]
        .map(|(o, k, i)| (o.to_string(), k.to_string(), i.to_string()))
    );
}

/// A cursor is bound to the graph it was made on: an import or a load starts the revision numbers again, and another session
/// can be at the same numbers.
#[test]
fn a_cursor_does_not_outlive_its_graph() {
    let rev = |ids: &[&str]| json!({"graph": {"nodes": ids.iter().map(|i| node(i, "k", i, None)).collect::<Vec<_>>(), "edges": []}});
    let mut s = session(&rev(&["a", "b", "c", "d"]));
    let cursor = ok(s.run_value(&json!({"op": "exportRows", "limit": 2})))["next"].clone();
    // the same session, importing another graph in which the cursor's row is unchanged
    ok(s.run_value(&json!({"op": "import", "graph": rev(&["a", "b", "bb", "c", "x"])["graph"], "limit": 100, "scene": false})));
    refused(
        s.run_value(&json!({"op": "exportRows", "cursor": cursor})),
        "Stale cursor",
    );
    refused(
        s.run_value(&json!({"op": "diffRows", "cursor": cursor, "base": null})),
        "Stale cursor",
    );
    // the same, again and again (the sequence goes on at every import)
    let cursor = ok(s.run_value(&json!({"op": "exportRows", "limit": 2})))["next"].clone();
    ok(s.run_value(&json!({"op": "import", "graph": rev(&["a", "b", "bb", "c", "x"])["graph"], "limit": 100, "scene": false})));
    refused(
        s.run_value(&json!({"op": "exportRows", "cursor": cursor})),
        "Stale cursor",
    );
    // a load of a snapshot (of the same graph, at the same numbers)
    let cursor = ok(s.run_value(&json!({"op": "exportRows", "limit": 2})))["next"].clone();
    let snapshot = ok(s.run_value(&json!({"op": "export"})))["snapshot"].clone();
    ok(s.run_value(&json!({"op": "load", "snapshot": snapshot})));
    refused(
        s.run_value(&json!({"op": "exportRows", "cursor": cursor})),
        "Stale cursor",
    );
    // another session at the same counters, with another graph
    let cursor = ok(s.run_value(&json!({"op": "exportRows", "limit": 2})))["next"].clone();
    let mut other = session(&rev(&["a", "b", "c", "d", "e"]));
    refused(
        other.run_value(&json!({"op": "exportRows", "cursor": cursor})),
        "Stale cursor",
    );
    // a cursor still works on its own session after nothing changed
    let page = ok(s.run_value(&json!({"op": "exportRows", "limit": 2})));
    ok(s.run_value(&json!({"op": "exportRows", "cursor": page["next"]})));
}

/// Revision C: the container `pkg` goes with everything below it and its edges, except `c`, which moves to the top; `\u{e9}`
/// changes kind and gets a property, `a`'s properties go with it, and one edge is left.
fn revision_c() -> Value {
    let mut c = revision_a();
    let nodes = c["graph"]["nodes"].as_array_mut().unwrap();
    nodes.retain(|n| !matches!(n["id"].as_str().unwrap(), "pkg" | "a" | "b" | "s"));
    nodes.iter_mut().find(|n| n["id"] == "c").unwrap()["parentId"] = json!(null);
    nodes.iter_mut().find(|n| n["id"] == "\u{e9}").unwrap()["kind"] = json!("class");
    c["graph"]["edges"] = json!([edge("par2", "c", "c")]);
    c["payload"] = json!({"nodes": {"\u{e9}": {"name": "caf\u{e9}", "extra": [1, 2]}, "c": {"owner": "bob"}},
        "edges": {"par2": {"note": "second"}}});
    c
}

/// The change `rowsToChange` makes from the diff of `head` against `base`, applied to a session of `base`, must leave the session
/// the import of `head` gives: the expected answer is the import (`exportRows`, `content`), not the converter.
fn apply_rows_as_change(base: &Value, head: &Value, limit: u64) {
    let mut old = session(base);
    let mut new = session(head);
    let held = base_of(&oracle(&[base]));
    let rows = pages(&mut new, "diffRows", limit, json!({"base": held}));
    let converted = ok(old.run_value(&json!({"op": "rowsToChange", "rows": rows})));
    assert_eq!(converted["hashVersion"], 1);
    let mut request = converted["change"].clone();
    request["op"] = json!("change");
    request["layout"] = json!("defer");
    ok(old.run_value(&request));
    let all = json!({"limit": 10000});
    assert_eq!(
        keyed(&pages(&mut old, "exportRows", 100, all.clone())),
        keyed(&pages(&mut new, "exportRows", 100, all.clone()))
    );
    for part in ["nodes", "edges"] {
        assert_eq!(
            old.run_value(&json!({"op": "content"}))[part],
            new.run_value(&json!({"op": "content"}))[part],
            "{part}, limit {limit}"
        );
    }
    // the rows now agree with the new revision's: the diff against them is empty
    let after = pages(&mut old, "exportRows", 100, json!({}));
    let rest = pages(
        &mut new,
        "diffRows",
        100,
        json!({"base": base_of(&keyed(&after))}),
    );
    assert!(rest.is_empty(), "{rest:?}");
}

#[test]
fn rows_to_change_takes_the_base_session_to_the_head() {
    let (a, b, c) = (revision_a(), revision_b(), revision_c());
    for limit in [1, 4, 100] {
        apply_rows_as_change(&a, &b, limit);
        apply_rows_as_change(&a, &c, limit);
        apply_rows_as_change(&c, &a, limit);
    }
}

#[test]
fn rows_to_change_refusals() {
    let mut s = session(&revision_a());
    let row = |op: &str, kind: &str, id: &str, extra: Value| {
        let mut r = json!({"op": op, "kind": kind, "id": id});
        for (k, v) in extra.as_object().unwrap() {
            r[k] = v.clone();
        }
        r
    };
    refused(s.run_value(&json!({"op": "rowsToChange"})), "needs `rows`");
    for (rows, needle) in [
        (json!([{"op": "add", "kind": "node"}]), "op, kind and id"),
        (json!([row("drop", "node", "x", json!({}))]), "unknown row"),
        (json!([row("add", "node", "x", json!({}))]), "has no row"),
        (
            json!([
                row("remove", "node", "x", json!({})),
                row("remove", "node", "x", json!({}))
            ]),
            "duplicate row",
        ),
        (
            json!([row(
                "change",
                "node",
                "a",
                json!({"row": {"id": "a", "kind": "fn", "label": "a", "apex": "left"}})
            )]),
            "apex and points",
        ),
    ] {
        refused(
            s.run_value(&json!({"op": "rowsToChange", "rows": rows})),
            needle,
        );
    }
    // an empty diff is an empty change
    let empty = ok(s.run_value(&json!({"op": "rowsToChange", "rows": []})));
    assert_eq!(empty["change"], json!({}));
}
