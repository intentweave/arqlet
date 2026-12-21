//! ADR 0054, step S3 (#1035; provisional): the path a request takes on a session is part of the contract. A request with
//! `"reportPath": true` is answered with `pathTaken`: `{"path": "byKey"}` (the compact columns and the delta, no plain whole graph),
//! `{"path": "plain", "why": ...}` (the plain whole graph is made: O(N)) or `{"path": "flat"}` (a session that is not compact).
//! Both compact paths give the same answers, so a comparison with a flat session cannot see a silent fallback; this one can.
//! Acceptance first: the shape matrix is one table, a row a request, with the path it must take and, for the plain path, the reason.
//! Reverting the guard of #1034 (a label-only patch sent back to the plain path while `localPatch` is on) fails the rows `label only, localPatch` and `kind only, localPatch`, naming the reason.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

const PER: usize = 20;
const TREES: usize = 4;
const LIMIT: usize = 60;

fn graph() -> Value {
    let mut nodes = Vec::new();
    let mut ids: Vec<String> = Vec::new();
    for t in 0..TREES {
        for i in 0..PER {
            let id = if i == 0 {
                format!("repo::module:pkg{t}")
            } else {
                format!("{}/member{i}", ids[t * PER + (i - 1) / 3])
            };
            let mut n = json!({"id": id, "kind": if i == 0 { "module" } else { "fn" }, "label": format!("l{i}")});
            if i > 0 {
                n["parentId"] = json!(ids[t * PER + (i - 1) / 3]);
            }
            ids.push(id);
            nodes.push(n);
        }
    }
    let mut edges = Vec::new();
    for (k, id) in ids.iter().enumerate() {
        edges.push(json!({"id": format!("e{k}"), "kind": "calls", "source": id, "target": ids[(k * 7 + 3) % ids.len()]}));
    }
    json!({"nodes": nodes, "edges": edges})
}

fn nid(t: usize, i: usize) -> String {
    graph()["nodes"][t * PER + i]["id"]
        .as_str()
        .unwrap()
        .to_string()
}

fn run(s: &mut EngineSession, request: Value) -> Value {
    serde_json::from_str(&s.run(&request.to_string())).unwrap()
}

/// A session imported in `form`. A compact test on a session that did not import compact (a graph the limit holds whole takes the
/// flat form silently) is refused here, whatever the test then asserts.
fn open(g: &Value, form: &str, options: Value) -> EngineSession {
    let mut s = EngineSession::default();
    let a = run(
        &mut s,
        json!({"op": "import", "graph": g, "limit": LIMIT, "scene": false, "layout": "defer", "graphForm": form, "options": options}),
    );
    assert_eq!(a["ok"], true, "{a}");
    // A flat session reports no `graphForm`; a compact one says so.
    let held = run(&mut s, json!({"op": "memory"}))["graphForm"].clone();
    let compact = held == json!("compact");
    assert_eq!(
        compact,
        form == "compact",
        "this test asked for a {form} session but the import made one that holds {held} (the graph is too small for the limit {LIMIT}?): it would not exercise the {form} path"
    );
    s
}

/// The graph with a membership group, for the shapes a removal sends to the plain path.
fn with_memberships() -> Value {
    let mut g = graph();
    g["memberships"] = json!({"dimensions": [{"id": "zone", "groups": [{"id": "z1", "members": [nid(0, 1), nid(0, 2)]}]}]});
    g
}

fn defer(patch: Value) -> Value {
    json!({"op": "patch", "layout": "defer", "patch": patch})
}

enum Graph {
    Plain,
    Memberships,
    /// `localPatch` on: a patch that only changes labels or kinds needs no layout (#1034 sent it to the plain path).
    LocalPatch,
}

impl Graph {
    fn graph(&self) -> Value {
        match self {
            Graph::Memberships => with_memberships(),
            _ => graph(),
        }
    }

    /// A session of this graph in `form`. With `localPatch` a first patch is written and laid out (`export` with `layout: "pending"`
    /// makes the layout of what is pending), so none is pending when the request comes: while one is, the guard of #1034 is not reached.
    fn session(&self, form: &str) -> EngineSession {
        let mut s = open(&self.graph(), form, self.options());
        if matches!(self, Graph::LocalPatch) {
            let warm = defer(json!({"changeNodes": [{"id": nid(3, 5), "label": "warm"}]}));
            for request in [warm, json!({"op": "export", "layout": "pending"})] {
                let a = run(&mut s, request);
                assert_eq!(a["ok"], true, "{a}");
            }
        }
        s
    }

    fn options(&self) -> Value {
        match self {
            Graph::LocalPatch => json!({"localPatch": true}),
            _ => json!({}),
        }
    }
}

struct Row {
    shape: &'static str,
    graph: Graph,
    request: Value,
    /// `byKey`, or `plain` with a part of the reason.
    path: &'static str,
    why: Option<&'static str>,
}

fn row(
    shape: &'static str,
    graph: Graph,
    request: Value,
    path: &'static str,
    why: Option<&'static str>,
) -> Row {
    Row {
        shape,
        graph,
        request,
        path,
        why,
    }
}

fn matrix() -> Vec<Row> {
    use Graph::{LocalPatch, Memberships, Plain};
    let (a, b) = (nid(0, 3), nid(1, 4));
    vec![
        // by key
        row(
            "new node and edge",
            Plain,
            defer(
                json!({"nodes": [{"id": "new1", "kind": "fn", "label": "n", "parentId": a}], "edges": [{"id": "ne1", "kind": "calls", "source": "new1", "target": b}]}),
            ),
            "byKey",
            None,
        ),
        row(
            "label only, localPatch",
            LocalPatch,
            defer(json!({"changeNodes": [{"id": a, "label": "renamed"}]})),
            "byKey",
            None,
        ),
        row(
            "kind only, localPatch",
            LocalPatch,
            defer(json!({"changeNodes": [{"id": a, "kind": "type"}]})),
            "byKey",
            None,
        ),
        row(
            "label only",
            Plain,
            defer(json!({"changeNodes": [{"id": a, "label": "renamed"}]})),
            "byKey",
            None,
        ),
        row(
            "kind only",
            Plain,
            defer(json!({"changeNodes": [{"id": a, "kind": "type"}]})),
            "byKey",
            None,
        ),
        row(
            "move",
            Plain,
            defer(json!({"changeNodes": [{"id": nid(2, 5), "parentId": a}]})),
            "byKey",
            None,
        ),
        row(
            "edge kind and weight",
            Plain,
            defer(json!({"changeEdges": [{"id": "e5", "kind": "uses", "weight": 3}]})),
            "byKey",
            None,
        ),
        row(
            "remove an edge",
            Plain,
            defer(json!({"removeEdges": ["e6"]})),
            "byKey",
            None,
        ),
        row(
            "remove a leaf",
            Plain,
            defer(json!({"removeNodes": [nid(3, 19)]})),
            "byKey",
            None,
        ),
        row(
            "rows page",
            Plain,
            json!({"op": "exportRows", "limit": 10}),
            "byKey",
            None,
        ),
        row(
            "rows diff",
            Plain,
            json!({"op": "diffRows", "base": null, "limit": 10}),
            "byKey",
            None,
        ),
        // the plain path, each with its reason
        row(
            "not deferred",
            Plain,
            json!({"op": "patch", "layout": "now", "patch": {"changeNodes": [{"id": a, "label": "x"}]}}),
            "plain",
            Some("not deferred"),
        ),
        row(
            "an id that exists",
            Plain,
            defer(json!({"nodes": [{"id": a, "kind": "fn", "label": "x"}]})),
            "plain",
            Some("new node"),
        ),
        row(
            "an edge id that exists",
            Plain,
            defer(
                json!({"nodes": [{"id": "n2", "kind": "fn", "label": "x"}], "edges": [{"id": "e1", "kind": "calls", "source": "n2", "target": a}]}),
            ),
            "plain",
            Some("new edge"),
        ),
        row(
            "move into its own subtree",
            Plain,
            defer(json!({"changeNodes": [{"id": a, "parentId": nid(0, 10)}]})),
            "plain",
            Some("subtree"),
        ),
        row(
            "unknown node removed",
            Plain,
            defer(json!({"removeNodes": ["nobody"]})),
            "plain",
            Some("removeNodes"),
        ),
        row(
            "removal with memberships",
            Memberships,
            defer(json!({"removeNodes": [nid(3, 19)]})),
            "plain",
            Some("memberships"),
        ),
        row(
            "rows with display fields",
            Plain,
            json!({"op": "exportRows", "limit": 10, "fields": ["label"]}),
            "plain",
            Some("fields"),
        ),
        row(
            "rows of kinds",
            Plain,
            json!({"op": "exportRows", "limit": 10, "kinds": ["node"]}),
            "plain",
            Some("kinds"),
        ),
        row(
            "export",
            Plain,
            json!({"op": "export"}),
            "plain",
            Some("export"),
        ),
    ]
}

fn path_of(answer: &Value) -> (String, Option<String>) {
    let p = &answer["pathTaken"];
    (
        p["path"].as_str().unwrap_or("none").to_string(),
        p["why"].as_str().map(str::to_string),
    )
}

/// Every row on a fresh compact session: the path and the reason are those of the table, whatever `threads` says; the answer is
/// the one without the report, and (the oracle) the flat session's.
#[test]
fn every_shape_takes_its_path() {
    let mut failures = Vec::new();
    for r in matrix() {
        let mut answers = Vec::new();
        for threads in [1, 4] {
            let mut s = r.graph.session("compact");
            let mut request = r.request.clone();
            request["reportPath"] = json!(true);
            request["threads"] = json!(threads);
            let answer = run(&mut s, request);
            let (path, why) = path_of(&answer);
            let right = path == r.path
                && match r.why {
                    None => why.is_none(),
                    Some(part) => why.as_deref().is_some_and(|w| w.contains(part)),
                };
            if !right {
                failures.push(format!(
                    "shape `{}`: expected path {} {:?}, the session took {} {:?} (threads {threads}); answer: {answer}",
                    r.shape, r.path, r.why, path, why
                ));
            }
            answers.push(answer);
        }
        assert_eq!(
            answers[0], answers[1],
            "`{}`: threads change the answer",
            r.shape
        );
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

/// The report is opt in: a request without `reportPath` is answered as before, and with it the answer is the same plus `pathTaken`.
#[test]
fn the_report_is_opt_in_and_changes_nothing_else() {
    for r in matrix() {
        let (mut quiet, mut loud, mut flat) = (
            r.graph.session("compact"),
            r.graph.session("compact"),
            r.graph.session("flat"),
        );
        let plain = run(&mut quiet, r.request.clone());
        assert!(plain.get("pathTaken").is_none(), "`{}`: {plain}", r.shape);
        let mut asked = r.request.clone();
        asked["reportPath"] = json!(true);
        let mut reported = run(&mut loud, asked.clone());
        assert!(
            reported.get("pathTaken").is_some(),
            "`{}`: {reported}",
            r.shape
        );
        reported.as_object_mut().unwrap().remove("pathTaken");
        assert_eq!(plain, reported, "`{}`", r.shape);
        // A flat session reports `flat`, whatever the request.
        let answer = run(&mut flat, asked);
        assert_eq!(
            path_of(&answer),
            ("flat".to_string(), None),
            "`{}`: {answer}",
            r.shape
        );
    }
}

/// The helper refuses a compact test on a graph that imports flat (the limit holds all of it).
#[test]
#[should_panic(expected = "would not exercise the compact path")]
fn a_compact_test_on_a_graph_that_imports_flat_is_refused() {
    let small = json!({"nodes": [{"id": "a", "kind": "fn", "label": "a"}], "edges": []});
    let _ = open(&small, "compact", json!({}));
}
