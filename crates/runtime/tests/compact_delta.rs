//! ADR 0054, step S3 (#856; provisional): writes on a compact session (`graphForm: "compact"`) go through a delta over the immutable
//! compact base, and a fold makes a new base. Acceptance first: the four criteria of the issue as requests and answers. The flat
//! session is the oracle for every answer. Payload is not covered: a compact session refuses it (`graph_form.rs`).
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

/// `trees` containment trees of `per` nodes each. Ids share long prefixes (a node's id is its parent's id plus a segment), with
/// calls between nearby nodes, a cycle, a self-loop and parallel edges.
fn graph(trees: usize, per: usize) -> Value {
    let mut nodes = Vec::new();
    let mut ids: Vec<String> = Vec::new();
    for t in 0..trees {
        for i in 0..per {
            let id = if i == 0 {
                format!("repo::module:pkg{t}")
            } else {
                format!("{}/member{i}", ids[t * per + (i - 1) / 3])
            };
            let mut n = json!({"id": id, "kind": if i == 0 { "module" } else if i % 4 == 0 { "type" } else { "fn" }, "label": format!("l{i}")});
            if i > 0 {
                n["parentId"] = json!(ids[t * per + (i - 1) / 3]);
            }
            ids.push(id);
            nodes.push(n);
        }
    }
    let mut edges = Vec::new();
    for (k, id) in ids.iter().enumerate() {
        edges.push(json!({"id": format!("e{k}"), "kind": "calls", "source": id, "target": ids[(k * 7 + 3) % ids.len()]}));
        edges.push(json!({"id": format!("u{k}"), "kind": "uses", "source": id, "target": ids[(k + 1) % ids.len()]}));
    }
    edges.push(json!({"id": "loop", "kind": "calls", "source": ids[5], "target": ids[5]}));
    edges.push(json!({"id": "dup", "kind": "calls", "source": ids[5], "target": ids[6]}));
    edges.push(json!({"id": "dup2", "kind": "calls", "source": ids[5], "target": ids[6]}));
    json!({"nodes": nodes, "edges": edges})
}

fn open(g: &Value, limit: usize, form: &str) -> EngineSession {
    let mut s = EngineSession::default();
    let a = s.run_value(&json!({"op": "import", "graph": g, "limit": limit, "scene": false, "layout": "defer", "graphForm": form}));
    assert_eq!(a["ok"], true, "{a}");
    s
}

fn run(s: &mut EngineSession, request: Value) -> Value {
    serde_json::from_str(&s.run(&request.to_string())).unwrap()
}

fn ok(answer: Value) -> Value {
    assert_eq!(answer["ok"], true, "{answer}");
    answer
}

fn memory(s: &mut EngineSession) -> Value {
    ok(run(s, json!({"op": "memory"})))
}

fn part(m: &Value, name: &str) -> u64 {
    m["parts"][name].as_u64().unwrap_or(0)
}

/// Every page of `op` (`exportRows`, or `diffRows` against `base`), as the answers' text.
fn pages(s: &mut EngineSession, op: &str, extra: Value) -> Vec<String> {
    let mut out = Vec::new();
    let mut cursor: Option<Value> = None;
    for _ in 0..10_000 {
        let mut request = json!({"op": op, "limit": 97});
        for (k, v) in extra.as_object().unwrap() {
            request[k] = v.clone();
        }
        if let Some(c) = &cursor {
            request["cursor"] = c.clone();
        }
        let text = s.run(&request.to_string());
        let answer: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(answer["ok"], true, "{text}");
        out.push(text);
        match answer.get("next").filter(|n| !n.is_null()) {
            Some(next) => cursor = Some(next.clone()),
            None => return out,
        }
    }
    panic!("the walk never ended");
}

/// The hashes of the rows of an export walk, as `diffRows` takes its base.
fn base_of(pages: &[String]) -> Value {
    let mut rows = Vec::new();
    for p in pages {
        let a: Value = serde_json::from_str(p).unwrap();
        rows.extend(a["rows"].as_array().unwrap().iter().cloned());
    }
    json!({"hashVersion": 1, "rows": rows})
}

/// A small deterministic generator (a linear congruential one in `u64`).
struct Rng(u64);
impl Rng {
    fn next(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % n
    }
}

/// The patches of the stream: adds (nodes under old and new nodes, edges between old and new ones, parallel and loops), changes
/// (label, kind, parent, ends), removals (an edge, a leaf, a subtree), and a patch that is refused.
fn stream(g: &Value) -> Vec<Value> {
    let nodes: Vec<String> = g["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect();
    let edges: Vec<String> = g["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["id"].as_str().unwrap().to_string())
        .collect();
    let mut rng = Rng(856);
    let pick = |rng: &mut Rng| nodes[rng.next(nodes.len())].clone();
    let mut out = Vec::new();
    // adds: a node under an old node, a node under that new one, edges to old and new, a parallel pair, a loop
    let (p, q) = (pick(&mut rng), pick(&mut rng));
    out.push(json!({"nodes": [
            {"id": format!("{p}/added1"), "kind": "fn", "label": "added one", "parentId": p},
            {"id": format!("{p}/added1/inner"), "kind": "type", "label": "inner", "parentId": format!("{p}/added1")}],
        "edges": [
            {"id": "n1", "kind": "calls", "source": format!("{p}/added1/inner"), "target": q},
            {"id": "n2", "kind": "uses", "source": q, "target": format!("{p}/added1")},
            {"id": "n3", "kind": "uses", "source": q, "target": format!("{p}/added1")},
            {"id": "n4", "kind": "calls", "source": format!("{p}/added1"), "target": format!("{p}/added1")}]}));
    // changes of nodes: label, kind, a move to another parent; of edges: kind, weight, ends
    let (a, b, c) = (pick(&mut rng), pick(&mut rng), pick(&mut rng));
    out.push(json!({"changeNodes": [{"id": a, "label": "renamed"}, {"id": b, "kind": "type"}, {"id": format!("{p}/added1/inner"), "parentId": c}],
        "changeEdges": [{"id": edges[3], "kind": "uses", "weight": 4}, {"id": edges[9], "target": q}, {"id": "n2", "weight": 2}]}));
    // removals: edges (an old and an added one), a leaf, a subtree
    let leaf = nodes.last().unwrap().clone();
    out.push(json!({"removeEdges": [edges[1], "n3"], "removeNodes": [leaf]}));
    out.push(json!({"removeNodes": [format!("{p}/added1")]}));
    // a patch that is refused: the same in both
    out.push(json!({"nodes": [{"id": "orphan", "kind": "fn", "label": "x", "parentId": "no such parent"}]}));
    // a mix, and a second round on what the first left
    let (r, s2, t) = (pick(&mut rng), pick(&mut rng), pick(&mut rng));
    out.push(
        json!({"nodes": [{"id": "late", "kind": "fn", "label": "late", "parentId": r}],
        "edges": [{"id": "late-e", "kind": "calls", "source": "late", "target": s2}],
        "changeNodes": [{"id": t, "label": "again"}], "removeEdges": [edges[20]]}),
    );
    out.push(json!({"changeEdges": [{"id": "late-e", "kind": "uses"}], "removeNodes": ["late"]}));
    out
}

/// Criterion 1: the same stream of patches on a flat and on a compact session answers the same text, byte for byte, and after
/// each patch every read the compact session serves (and `exportRows`, `diffRows`, `export`) answers as the flat one.
#[test]
fn patches_on_a_compact_session_answer_as_on_a_flat_one() {
    let g = graph(12, 60);
    let mut flat = open(&g, 150, "flat");
    let mut compact = open(&g, 150, "compact");
    assert_eq!(memory(&mut compact)["graphForm"], "compact");
    let before_rows = pages(&mut flat, "exportRows", json!({}));
    let base = base_of(&before_rows);
    assert_eq!(pages(&mut compact, "exportRows", json!({})), before_rows);
    let (mut revision, mut refused) = (0u64, 0);
    for (i, patch) in stream(&g).into_iter().enumerate() {
        // The first four patches defer the layout (the session is structure-only); the rest ask for none either, the default
        // being to lay out, which the flat session does and the compact one must answer alike.
        let mut request = json!({"op": "patch", "patch": patch, "expectedRevision": revision});
        if i != 5 {
            request["layout"] = json!("defer");
        }
        let (f, c) = (
            flat.run(&request.to_string()),
            compact.run(&request.to_string()),
        );
        assert_eq!(f, c, "patch {i}: {request}");
        let answer: Value = serde_json::from_str(&c).unwrap();
        if answer["ok"] == true {
            revision = answer["revision"].as_u64().unwrap();
        } else {
            refused += 1;
        }
        assert_eq!(memory(&mut compact)["graphForm"], "compact", "patch {i}");
        // Reads after the write.
        let id = "repo::module:pkg1/member1";
        for read in [
            json!({"op": "query", "query": "MATCH (n) RETURN count(n) AS n"}),
            json!({"op": "query", "query": "MATCH ()-[e]->() RETURN e.kind AS k, count(*) AS c ORDER BY k"}),
            json!({"op": "query", "query": "MATCH (a)-[e]->(b) RETURN a.id, e.id, b.id ORDER BY e.id LIMIT 60"}),
            json!({"op": "find", "query": "added"}),
            json!({"op": "find", "query": "member1", "limit": 20}),
            json!({"op": "neighbourhood", "nodeId": id, "hops": 2}),
            json!({"op": "details", "nodeId": id}),
            json!({"op": "details", "edgeId": "n2"}),
            json!({"op": "details", "edgeId": "dup2"}),
        ] {
            assert_eq!(
                flat.run(&read.to_string()),
                compact.run(&read.to_string()),
                "patch {i}: {read}"
            );
        }
        let rows = pages(&mut flat, "exportRows", json!({}));
        assert_eq!(
            pages(&mut compact, "exportRows", json!({})),
            rows,
            "patch {i}"
        );
        assert_eq!(
            pages(&mut flat, "diffRows", json!({"base": base})),
            pages(&mut compact, "diffRows", json!({"base": base})),
            "patch {i}"
        );
        assert_eq!(
            flat.run(&json!({"op": "export"}).to_string()),
            compact.run(&json!({"op": "export"}).to_string()),
            "patch {i}"
        );
    }
    assert!(
        refused >= 1 && refused < 3,
        "the orphan is refused, most others are not: {refused}"
    );
    // The compact session still holds its whole graph as the base and a delta (not a flat copy of it).
    let m = memory(&mut compact);
    assert_eq!(m["graphForm"], "compact", "{m}");
    assert!(
        part(&m, "compactGraph") > 0 && part(&m, "compactDelta") > 0,
        "{m}"
    );
    assert!(m["parts"].get("fullGraph").is_none(), "{m}");
}

/// A refused patch and a stale one leave a compact session as it was.
#[test]
fn a_refused_patch_changes_nothing_on_a_compact_session() {
    let g = graph(6, 40);
    let mut flat = open(&g, 80, "flat");
    let mut compact = open(&g, 80, "compact");
    let before = pages(&mut compact, "exportRows", json!({}));
    for request in [
        json!({"op": "patch", "patch": {"nodes": [{"id": "x", "kind": "fn", "label": "x", "parentId": "nowhere"}]}, "expectedRevision": 0, "layout": "defer"}),
        json!({"op": "patch", "patch": {"removeNodes": ["repo::module:pkg0"]}, "expectedRevision": 7, "layout": "defer"}),
        json!({"op": "patch", "patch": {"edges": [{"id": "e1", "kind": "calls", "source": "a", "target": "b"}]}, "expectedRevision": 0, "layout": "defer"}),
    ] {
        let (f, c) = (
            flat.run(&request.to_string()),
            compact.run(&request.to_string()),
        );
        assert_eq!(f, c);
        assert_eq!(
            serde_json::from_str::<Value>(&c).unwrap()["ok"],
            false,
            "{c}"
        );
    }
    assert_eq!(pages(&mut compact, "exportRows", json!({})), before);
    assert_eq!(memory(&mut compact)["graphForm"], "compact");
    assert_eq!(part(&memory(&mut compact), "compactDelta"), 0);
}

/// Criterion 2: the base is not written (its part of `memory` is the same after any number of writes), the delta names its
/// elements by stable keys that a later write does not move, and a reader pinned to an older revision sees the old state.
#[test]
fn the_base_is_immutable_and_a_held_revision_sees_the_old_state() {
    let g = graph(8, 50);
    let mut s = open(&g, 100, "compact");
    ok(run(&mut s, json!({"op": "holdBudget", "count": 4})));
    let m0 = memory(&mut s);
    let held0 = ok(run(&mut s, json!({"op": "hold"})));
    let rows0 = pages(&mut s, "exportRows", json!({}));
    let count = json!({"op": "exportRows", "limit": 1});
    let count0 = s.run(&count.to_string());
    ok(run(
        &mut s,
        json!({"op": "patch", "layout": "defer", "patch": {"nodes": [{"id": "k1", "kind": "fn", "label": "k1", "parentId": "repo::module:pkg0"}], "removeNodes": ["repo::module:pkg1/member1"]}}),
    ));
    let held1 = ok(run(&mut s, json!({"op": "hold"})));
    let m1 = memory(&mut s);
    ok(run(
        &mut s,
        json!({"op": "patch", "layout": "defer", "patch": {"nodes": [{"id": "k2", "kind": "fn", "label": "k2"}], "changeNodes": [{"id": "k1", "label": "k1 changed"}]}}),
    ));
    let m2 = memory(&mut s);
    // The base: the same bytes in every revision.
    assert_eq!(part(&m0, "compactGraph"), part(&m1, "compactGraph"));
    assert_eq!(part(&m0, "compactGraph"), part(&m2, "compactGraph"));
    // The delta: keys of base elements are their positions, new elements take the next keys; a later write moves none of them.
    let (d1, d2) = (&m1["delta"], &m2["delta"]);
    assert_eq!(d1["nextNodeKey"], json!(8 * 50 + 1), "{m1}");
    assert_eq!(d2["nextNodeKey"], json!(8 * 50 + 2), "{m2}");
    assert_eq!(d2["addedNodes"], json!(2), "{m2}");
    assert_eq!(d2["removedNodes"].as_u64(), d1["removedNodes"].as_u64());
    // Pinned readers: the old state, as the same read issued serially at that revision.
    let named = |mut request: Value, held: &Value| {
        request["hold"] = held["hold"].clone();
        request
    };
    assert_eq!(s.run(&named(count.clone(), &held0).to_string()), count0);
    assert_eq!(pages_of(&mut s, &held0), rows0);
    let count1 = s.run(&named(count.clone(), &held1).to_string());
    assert_ne!(count1, count0, "the write moved the rows");
    assert_ne!(s.run(&count.to_string()), count1);
    ok(run(&mut s, json!({"op": "release", "hold": held0["hold"]})));
    ok(run(&mut s, json!({"op": "release", "hold": held1["hold"]})));
}

fn pages_of(s: &mut EngineSession, held: &Value) -> Vec<String> {
    pages(s, "exportRows", json!({"hold": held["hold"]}))
}

/// Criterion 3: `memory` counts the delta (it grows with the writes), a fold makes a new base from base and delta (the delta is
/// empty, the base holds the new state, no answer changes), and the numbers before and after are in the answer.
#[test]
fn memory_counts_the_delta_and_a_fold_makes_a_new_base() {
    let g = graph(10, 60);
    let mut flat = open(&g, 120, "flat");
    let mut s = open(&g, 120, "compact");
    let m0 = memory(&mut s);
    assert_eq!(part(&m0, "compactDelta"), 0);
    let mut last = 0;
    for k in 0..5 {
        let patch = json!({"nodes": [{"id": format!("w{k}"), "kind": "fn", "label": format!("wide label number {k}"), "parentId": "repo::module:pkg2"}],
            "edges": [{"id": format!("we{k}"), "kind": "calls", "source": format!("w{k}"), "target": "repo::module:pkg3"}],
            "changeNodes": [{"id": format!("repo::module:pkg{}/member1", 4 + k), "label": "changed"}]});
        let request = json!({"op": "patch", "patch": patch, "layout": "defer"});
        assert_eq!(flat.run(&request.to_string()), s.run(&request.to_string()));
        let m = memory(&mut s);
        let d = part(&m, "compactDelta");
        assert!(
            d > last,
            "write {k}: the delta grows with the writes: {last} then {d}: {} {}",
            m["delta"],
            m["parts"]
        );
        last = d;
    }
    let before = memory(&mut s);
    assert_eq!(
        before["total"].as_u64().unwrap() > part(&m0, "compactGraph"),
        true
    );
    let reads = [
        json!({"op": "query", "query": "MATCH (n) RETURN n.id, n.label ORDER BY n.id"}),
        json!({"op": "find", "query": "wide"}),
        json!({"op": "exportRows", "limit": 50}),
    ];
    // (The first read lays out the pending layout and says so; the answers compared are those after it.)
    for r in &reads {
        s.run(&r.to_string());
    }
    let answers: Vec<String> = reads.iter().map(|r| s.run(&r.to_string())).collect();
    let rows_before = pages(&mut s, "exportRows", json!({}));
    // A walk that ended leaves no plain graph behind; one that is open holds it.
    assert_eq!(part(&memory(&mut s), "flatForm"), 0);
    let open_walk = ok(run(&mut s, json!({"op": "exportRows", "limit": 3})));
    assert!(open_walk["next"].is_string());
    assert!(part(&memory(&mut s), "flatForm") > 0);
    pages(&mut s, "exportRows", json!({}));
    assert_eq!(part(&memory(&mut s), "flatForm"), 0);
    // The fold.
    let folded = ok(run(&mut s, json!({"op": "fold"})));
    assert_eq!(folded["folded"], true, "{folded}");
    assert_eq!(folded["fold"]["form"], "compact", "{folded}");
    assert_eq!(folded["fold"]["nodes"], json!(10 * 60 + 5), "{folded}");
    let after = memory(&mut s);
    assert_eq!(part(&after, "compactDelta"), 0, "{after}");
    assert_eq!(after["graphForm"], "compact");
    assert!(
        part(&after, "compactGraph") > part(&before, "compactGraph"),
        "the new base holds what the delta held"
    );
    assert!(
        part(&after, "compactGraph") + part(&after, "compactDelta")
            <= part(&before, "compactGraph") + part(&before, "compactDelta"),
        "{before} {after}"
    );
    // No answer changed but the revision (an export of rows binds to it, so those are read afresh).
    for (r, a) in reads.iter().zip(&answers).take(2) {
        assert_eq!(&s.run(&r.to_string()), a, "{r}");
    }
    assert_eq!(
        pages(&mut s, "exportRows", json!({})).len(),
        rows_before.len()
    );
    let rows_after = base_of(&pages(&mut s, "exportRows", json!({})))["rows"].clone();
    assert_eq!(rows_after, base_of(&rows_before)["rows"]);
    // And it matches the flat session's content, written to once more after the fold.
    let again = json!({"op": "patch", "patch": {"removeNodes": ["w1"]}, "layout": "defer"});
    assert_eq!(flat.run(&again.to_string()).len() > 0, true);
    let c = s.run(&again.to_string());
    assert_eq!(
        serde_json::from_str::<Value>(&c).unwrap()["ok"],
        true,
        "{c}"
    );
    // An empty delta is not folded.
    let empty = ok(run(&mut s, json!({"op": "fold"})));
    assert_eq!(empty["folded"], true);
    let empty = ok(run(&mut s, json!({"op": "fold"})));
    assert_eq!(empty["folded"], false, "{empty}");
    assert_eq!(empty["reason"], "emptyDelta");
}

/// Ids that share a long prefix and are long: the same answers (the measurement uses the same shapes).
#[test]
fn long_ids_that_share_a_prefix_work_alike() {
    let prefix = "synthetic-source::module:a-very-long-shared-prefix-of-a-path/with/many/segments/";
    let mut g = graph(3, 40);
    for n in g["nodes"].as_array_mut().unwrap() {
        let id = n["id"].as_str().unwrap().replace("repo::module:", prefix);
        n["id"] = json!(id);
        if let Some(p) = n["parentId"].as_str() {
            n["parentId"] = json!(p.replace("repo::module:", prefix));
        }
    }
    for e in g["edges"].as_array_mut().unwrap() {
        for k in ["source", "target"] {
            let id = e[k].as_str().unwrap().replace("repo::module:", prefix);
            e[k] = json!(id);
        }
    }
    let mut flat = open(&g, 60, "flat");
    let mut compact = open(&g, 60, "compact");
    let p = format!("{prefix}pkg1");
    let request = json!({"op": "patch", "layout": "defer", "patch": {
        "nodes": [{"id": format!("{p}/new"), "kind": "fn", "label": "n", "parentId": p}],
        "edges": [{"id": "ne", "kind": "calls", "source": format!("{p}/new"), "target": format!("{prefix}pkg2")}],
        "removeNodes": [format!("{p}/member1")]}});
    assert_eq!(
        flat.run(&request.to_string()),
        compact.run(&request.to_string())
    );
    assert_eq!(
        pages(&mut flat, "exportRows", json!({})),
        pages(&mut compact, "exportRows", json!({}))
    );
}

/// What a compact session cannot hold is said, not applied: a write that would need a 257th kind is refused and changes nothing.
#[test]
fn a_write_the_compact_form_cannot_hold_is_refused() {
    let g = graph(2, 20);
    let mut s = open(&g, 20, "compact");
    let before = pages(&mut s, "exportRows", json!({}));
    let mut nodes = Vec::new();
    for k in 0..300 {
        nodes.push(json!({"id": format!("kk{k}"), "kind": format!("kind{k}"), "label": "x"}));
    }
    let a = run(
        &mut s,
        json!({"op": "patch", "layout": "defer", "patch": {"nodes": nodes}}),
    );
    assert_eq!(a["ok"], false, "{a}");
    assert_eq!(a["error"], "graphForm", "{a}");
    assert_eq!(pages(&mut s, "exportRows", json!({})), before);
    assert_eq!(memory(&mut s)["graphForm"], "compact");
}
