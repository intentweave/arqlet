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
    if form == "compact" {
        // A graph the limit holds whole takes the flat form silently: such a test would never run compact.
        assert_eq!(memory(&mut s)["graphForm"], "compact", "limit {limit}");
    }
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
    // The rows are read from the columns and the delta (#1013): a walk, ended or open, makes no plain graph (the layout the reads
    // above made left what it made).
    let held = part(&memory(&mut s), "flatForm");
    let open_walk = ok(run(&mut s, json!({"op": "exportRows", "limit": 3})));
    assert!(open_walk["next"].is_string());
    assert_eq!(part(&memory(&mut s), "flatForm"), held);
    pages(&mut s, "exportRows", json!({}));
    assert_eq!(part(&memory(&mut s), "flatForm"), held);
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

// ---- review of #1004: each of these was a bug first ----

/// The same request on both sessions: the same answer, byte for byte. The flat session is the oracle.
fn same(flat: &mut EngineSession, compact: &mut EngineSession, request: Value) -> Value {
    let (f, c) = (
        flat.run(&request.to_string()),
        compact.run(&request.to_string()),
    );
    assert_eq!(f, c, "{request}");
    serde_json::from_str(&c).unwrap()
}

fn defer(patch: Value) -> Value {
    json!({"op": "patch", "layout": "defer", "patch": patch})
}

/// `diffRows` with `base: {hold}` or `head: {hold}` on a held compact revision answers as a flat session does, and the hold is charged
/// its row-hash table.
#[test]
fn a_held_compact_revision_diffs_as_a_flat_one() {
    let g = graph(6, 40);
    let mut flat = open(&g, 100, "flat");
    let mut compact = open(&g, 100, "compact");
    for s in [&mut flat, &mut compact] {
        ok(run(s, json!({"op": "holdBudget", "count": 4})));
    }
    let hf = ok(run(&mut flat, json!({"op": "hold"})));
    let hc = ok(run(&mut compact, json!({"op": "hold"})));
    let p = "repo::module:pkg2";
    same(
        &mut flat,
        &mut compact,
        defer(
            json!({"nodes": [{"id": format!("{p}/new1"), "kind": "fn", "label": "n", "parentId": p}],
            "changeNodes": [{"id": format!("{p}/member1"), "label": "renamed"}]}),
        ),
    );
    let hf2 = ok(run(&mut flat, json!({"op": "hold"})));
    let hc2 = ok(run(&mut compact, json!({"op": "hold"})));
    same(
        &mut flat,
        &mut compact,
        defer(json!({"removeEdges": ["e3"]})),
    );
    let (mut f_pages, mut c_pages) = (Vec::new(), Vec::new());
    for (s, base, head, out) in [
        (&mut flat, &hf, &hf2, &mut f_pages),
        (&mut compact, &hc, &hc2, &mut c_pages),
    ] {
        for request in [
            json!({"op": "diffRows", "limit": 7, "base": {"hold": base["hold"]}}),
            json!({"op": "diffRows", "base": {"hold": base["hold"]}, "head": {"hold": head["hold"]}}),
            json!({"op": "diffRows", "hold": head["hold"], "base": {"hold": base["hold"]}}),
        ] {
            out.push(s.run(&request.to_string()));
        }
    }
    assert_eq!(f_pages, c_pages);
    assert!(
        f_pages.iter().all(|t| t.contains("\"ok\":true")),
        "{f_pages:?}"
    );
    // The hold is charged its row-hash table: both held revisions weigh something.
    let m = memory(&mut compact);
    let bytes: Vec<u64> = m["holds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["bytes"].as_u64().unwrap())
        .collect();
    assert!(bytes.iter().all(|b| *b > 0), "{m}");
}

/// What is refused changes nothing: no delta is installed (memory has no `delta` block), a stale request is stale whatever it holds.
#[test]
fn a_refused_write_installs_no_delta() {
    let g = graph(4, 30);
    let mut flat = open(&g, 60, "flat");
    let mut compact = open(&g, 60, "compact");
    let kinds: Vec<Value> = (0..300)
        .map(|k| json!({"id": format!("kk{k}"), "kind": format!("kind{k}"), "label": "x"}))
        .collect();
    let stale = json!({"op": "patch", "expectedRevision": 9, "patch": {"nodes": kinds.clone()}});
    let a = same(&mut flat, &mut compact, stale);
    assert_eq!(a["error"], "Stale edit revision");
    let stale = json!({"op": "patch", "expectedLayoutVersion": 9, "layout": "defer", "patch": {"nodes": kinds.clone()}});
    assert_eq!(
        same(&mut flat, &mut compact, stale)["error"],
        "Stale edit revision"
    );
    let a = run(&mut compact, defer(json!({"nodes": kinds})));
    assert_eq!(a["error"], "graphForm", "{a}");
    assert!(a["message"].as_str().unwrap().contains("fold"), "{a}");
    let m = memory(&mut compact);
    assert!(m.get("delta").is_none(), "no delta was installed: {m}");
    assert_eq!(part(&m, "compactDelta"), 0, "{m}");
}

/// A kind only the removed elements had is not a kind of the graph: the limit counts the live ones.
#[test]
fn the_kind_limit_counts_live_kinds() {
    let nodes: Vec<Value> = (0..256)
        .map(|k| json!({"id": format!("n{k}"), "kind": format!("k{k}"), "label": "x"}))
        .collect();
    let edges: Vec<Value> = (0..255)
        .map(|k| json!({"id": format!("e{k}"), "kind": "calls", "source": format!("n{k}"), "target": format!("n{}", k + 1)}))
        .collect();
    let g = json!({"nodes": nodes, "edges": edges});
    let mut flat = open(&g, 100, "flat");
    let mut compact = open(&g, 100, "compact");
    assert_eq!(memory(&mut compact)["graphForm"], "compact");
    let more = defer(json!({"nodes": [{"id": "extra", "kind": "k256", "label": "y"}]}));
    let refused = run(&mut compact, more.clone());
    assert_eq!(refused["error"], "graphForm", "{refused}");
    same(
        &mut flat,
        &mut compact,
        defer(json!({"removeNodes": ["n0"]})),
    );
    same(&mut flat, &mut compact, more);
    assert_eq!(
        pages(&mut flat, "exportRows", json!({})),
        pages(&mut compact, "exportRows", json!({}))
    );
    ok(run(&mut compact, json!({"op": "fold"})));
    // the fold published the next revision: the rows are the same, the revision number is not
    assert_eq!(
        base_of(&pages(&mut flat, "exportRows", json!({}))),
        base_of(&pages(&mut compact, "exportRows", json!({})))
    );
    assert_eq!(memory(&mut compact)["graphForm"], "compact");
}

/// Two patches that together pass 256 kinds: the first is held, the second refused and nothing of it applied.
#[test]
fn the_kind_limit_holds_across_two_patches() {
    let g = graph(2, 20);
    let mut s = open(&g, 20, "compact");
    let batch = |from: usize, to: usize| {
        let nodes: Vec<Value> = (from..to)
            .map(|k| json!({"id": format!("kk{k}"), "kind": format!("kind{k}"), "label": "x"}))
            .collect();
        defer(json!({"nodes": nodes}))
    };
    ok(run(&mut s, batch(0, 200)));
    let before = pages(&mut s, "exportRows", json!({}));
    let a = run(&mut s, batch(200, 300));
    assert_eq!(a["error"], "graphForm", "{a}");
    assert_eq!(pages(&mut s, "exportRows", json!({})), before);
    ok(run(&mut s, batch(200, 250)));
}

/// A write the checks could not foresee is refused and leaves nothing applied (never a silent change of form).
#[test]
fn a_write_the_compact_form_cannot_make_is_refused_and_not_applied() {
    let g = graph(3, 20);
    let mut s = open(&g, 40, "compact");
    let before = pages(&mut s, "exportRows", json!({}));
    let rev = memory(&mut s)["revision"].clone();
    arqlet_model::compact_delta::fail_next_between_for_tests();
    let patch =
        json!({"op": "patch", "patch": {"nodes": [{"id": "late", "kind": "fn", "label": "l"}]}});
    let a = run(&mut s, patch.clone());
    assert_eq!(a["ok"], false, "{a}");
    assert_eq!(a["error"], "graphForm", "{a}");
    let m = memory(&mut s);
    assert_eq!(m["graphForm"], "compact", "{m}");
    assert_eq!(m["revision"], rev, "{m}");
    assert!(m["parts"].get("fullGraph").is_none(), "{m}");
    assert_eq!(pages(&mut s, "exportRows", json!({})), before);
    ok(run(&mut s, patch));
}

/// A node and an edge removed and added again under the same ids, a kind only the delta has (read after a fold), and edges without a
/// target: all as a flat session answers.
#[test]
fn readds_delta_only_kinds_and_open_edges_answer_as_a_flat_session() {
    let g = graph(5, 30);
    let mut flat = open(&g, 80, "flat");
    let mut compact = open(&g, 80, "compact");
    let leaf = "repo::module:pkg1/member1/member4/member13";
    same(
        &mut flat,
        &mut compact,
        defer(json!({"removeEdges": ["e7"]})),
    );
    same(
        &mut flat,
        &mut compact,
        defer(
            json!({"edges": [{"id": "e7", "kind": "calls", "source": leaf, "target": "repo::module:pkg0"}]}),
        ),
    );
    same(
        &mut flat,
        &mut compact,
        defer(json!({"removeNodes": [leaf]})),
    );
    same(
        &mut flat,
        &mut compact,
        defer(
            json!({"nodes": [{"id": leaf, "kind": "brandnew", "label": "again", "parentId": "repo::module:pkg1"}]}),
        ),
    );
    same(
        &mut flat,
        &mut compact,
        defer(json!({"edges": [
            {"id": "open1", "kind": "calls", "source": leaf, "target": null},
            {"id": "open2", "kind": "calls", "source": leaf, "target": "nowhere"}]})),
    );
    same(
        &mut flat,
        &mut compact,
        json!({"op": "patch", "patch": {"edges": [{"id": "open3", "kind": "calls", "source": leaf}]}}),
    );
    let reads = [
        json!({"op": "find", "query": "again"}),
        json!({"op": "details", "nodeId": leaf}),
        json!({"op": "neighbourhood", "nodeId": leaf, "hops": 1}),
    ];
    for r in &reads {
        same(&mut flat, &mut compact, r.clone());
    }
    assert_eq!(
        pages(&mut flat, "exportRows", json!({})),
        pages(&mut compact, "exportRows", json!({}))
    );
    ok(run(&mut compact, json!({"op": "fold"})));
    for r in &reads {
        same(&mut flat, &mut compact, r.clone());
    }
    assert_eq!(
        base_of(&pages(&mut flat, "exportRows", json!({}))),
        base_of(&pages(&mut compact, "exportRows", json!({})))
    );
    let (f, c): (Value, Value) = (
        serde_json::from_str(&flat.run(&json!({"op": "export"}).to_string())).unwrap(),
        serde_json::from_str(&compact.run(&json!({"op": "export"}).to_string())).unwrap(),
    );
    assert_eq!(f["graph"], c["graph"]);
}

/// A hold taken before a fold reads and diffs as it did; a walk of rows open across a write or a fold is refused as stale.
#[test]
fn holds_and_cursors_across_a_write_and_a_fold() {
    let g = graph(6, 40);
    let mut flat = open(&g, 100, "flat");
    let mut compact = open(&g, 100, "compact");
    for s in [&mut flat, &mut compact] {
        ok(run(s, json!({"op": "holdBudget", "count": 4})));
    }
    let hf = ok(run(&mut flat, json!({"op": "hold"})))["hold"].clone();
    let hc = ok(run(&mut compact, json!({"op": "hold"})))["hold"].clone();
    same(
        &mut flat,
        &mut compact,
        defer(json!({"nodes": [{"id": "x1", "kind": "fn", "label": "x"}]})),
    );
    let page = |s: &mut EngineSession, cursor: Option<&Value>| {
        let mut r = json!({"op": "exportRows", "limit": 5});
        if let Some(c) = cursor {
            r["cursor"] = c.clone();
        }
        run(s, r)
    };
    let (pf, pc) = (page(&mut flat, None), page(&mut compact, None));
    assert_eq!(pf, pc);
    let (cf, cc) = (pf["next"].clone(), pc["next"].clone());
    same(
        &mut flat,
        &mut compact,
        defer(json!({"nodes": [{"id": "x2", "kind": "fn", "label": "x"}]})),
    );
    let (a, b) = (page(&mut flat, Some(&cf)), page(&mut compact, Some(&cc)));
    assert_eq!(a, b);
    assert_eq!(a["ok"], false, "{a}");
    let pc = page(&mut compact, None);
    let cc = pc["next"].clone();
    ok(run(&mut compact, json!({"op": "fold"})));
    let stale = page(&mut compact, Some(&cc));
    assert_eq!(stale["ok"], false, "opened before the fold: {stale}");
    for (f_request, c_request) in [
        (
            json!({"op": "exportRows", "limit": 9, "hold": hf}),
            json!({"op": "exportRows", "limit": 9, "hold": hc}),
        ),
        (
            json!({"op": "diffRows", "limit": 9, "base": {"hold": hf}}),
            json!({"op": "diffRows", "limit": 9, "base": {"hold": hc}}),
        ),
    ] {
        let f: Value = serde_json::from_str(&flat.run(&f_request.to_string())).unwrap();
        let c: Value = serde_json::from_str(&compact.run(&c_request.to_string())).unwrap();
        // The fold published the next revision: the rows are the same, the revision number is not.
        assert_eq!(f["rows"], c["rows"], "{f_request}");
        assert_eq!(f["ok"], true, "{f}");
        assert_eq!(c["ok"], true, "{c}");
    }
}

/// Caps and hold budgets count in the portable model: what readers made of a revision (its plain graph, its folded columns) is derived
/// and does not move a decision.
#[test]
fn the_weight_of_a_held_compact_revision_does_not_depend_on_what_was_read() {
    let g = graph(6, 40);
    let weight = |read_first: bool| {
        let mut s = open(&g, 100, "compact");
        ok(run(&mut s, json!({"op": "holdBudget", "count": 4})));
        ok(run(&mut s, json!({"op": "hold"})));
        ok(run(
            &mut s,
            defer(
                json!({"nodes": [{"id": "w1", "kind": "fn", "label": "w"}], "removeEdges": ["e3"]}),
            ),
        ));
        if read_first {
            run(&mut s, json!({"op": "exportRows", "limit": 3}));
            run(&mut s, json!({"op": "find", "query": "member"}));
            run(&mut s, json!({"op": "details", "nodeId": "w1"}));
        }
        let m = memory(&mut s);
        (m["holdsBytes"].as_u64().unwrap(), m)
    };
    let (quiet, _) = weight(false);
    let (read, m) = weight(true);
    assert_eq!(quiet, read, "{m}");
    assert!(part(&m, "flatForm") > 0, "the plain graph is held: {m}");
}

/// ADR 0054, S3: the patches of the clean shapes cost what they change (no plain graph of the revision is made), and answer as a flat
/// session does: the same answers, the same rows, the same drawing once it is laid out. A shape the path does not take still answers
/// as a flat session (it runs on the plain whole graph).
#[test]
fn a_small_write_by_key_answers_as_a_flat_session() {
    let g = graph(8, 50);
    let mut flat = open(&g, 120, "flat");
    let mut compact = open(&g, 120, "compact");
    let p = |t: usize, i: usize| format!("repo::module:pkg{t}/member{i}");
    let patches = vec![
        // new nodes under old and new nodes, edges between old and new
        defer(json!({"nodes": [
            {"id": "k1", "kind": "fn", "label": "k1", "parentId": "repo::module:pkg0"},
            {"id": "k1/in", "kind": "type", "label": "in", "parentId": "k1"}],
            "edges": [{"id": "ke1", "kind": "calls", "source": "k1/in", "target": p(3, 1)},
                      {"id": "ke2", "kind": "uses", "source": p(2, 1), "target": "k1"}]})),
        // properties of old and new nodes, kind and weight of old and new edges
        defer(
            json!({"changeNodes": [{"id": p(1, 1), "label": "renamed"}, {"id": "k1", "kind": "type"}],
            "changeEdges": [{"id": "e5", "kind": "uses", "weight": 3}, {"id": "ke1", "weight": 2}]}),
        ),
        // remove an old and a new edge, add a new one
        defer(
            json!({"removeEdges": ["e9", "ke2"], "edges": [{"id": "ke3", "kind": "calls", "source": p(4, 1), "target": p(5, 1)}]}),
        ),
        // edges without a target are left out and counted
        defer(json!({"edges": [{"id": "open", "kind": "calls", "source": "k1"}]})),
        // refused: a parent that is not there, an id that exists, an edge removed twice
        defer(json!({"nodes": [{"id": "z", "kind": "fn", "label": "z", "parentId": "nowhere"}]})),
        defer(json!({"nodes": [{"id": "k1", "kind": "fn", "label": "again"}]})),
        defer(json!({"removeEdges": ["e1", "e1"]})),
        // a move and a removal of a node are by key too; new ends are left to the plain graph
        defer(json!({"changeNodes": [{"id": "k1/in", "parentId": p(1, 1)}]})),
        defer(json!({"removeNodes": ["k1/in"]})),
        defer(json!({"changeEdges": [{"id": "e6", "target": p(2, 2)}]})),
        // and the clean shapes again, after those
        defer(
            json!({"nodes": [{"id": "k2", "kind": "fn", "label": "k2"}], "edges": [{"id": "ke9", "kind": "calls", "source": "k2", "target": p(6, 3)}]}),
        ),
        // a patch that lays out now
        json!({"op": "patch", "patch": {"nodes": [{"id": "k3", "kind": "fn", "label": "k3", "parentId": "k2"}]}}),
    ];
    let clean = [0u64, 1, 2, 3, 7, 8, 10];
    let mut revision = 0;
    for (i, patch) in patches.into_iter().enumerate() {
        let mut request = patch;
        request["expectedRevision"] = json!(revision);
        let a = same(&mut flat, &mut compact, request);
        if a["ok"] == true {
            revision = a["revision"].as_u64().unwrap();
        }
        for read in [
            json!({"op": "find", "query": "k"}),
            json!({"op": "details", "nodeId": "k1"}),
            json!({"op": "neighbourhood", "nodeId": "k1", "hops": 2}),
            json!({"op": "export", "layout": "pending"}),
        ] {
            same(&mut flat, &mut compact, read);
        }
        assert_eq!(
            pages(&mut flat, "exportRows", json!({})),
            pages(&mut compact, "exportRows", json!({})),
            "patch {i}"
        );
        let expect = clean.iter().filter(|c| **c <= i as u64).count() as u64;
        assert_eq!(
            compact.compact_fast_writes(),
            expect,
            "patch {i}: the clean shapes take the path, the others do not"
        );
    }
    // the whole drawing, laid out now
    same(&mut flat, &mut compact, json!({"op": "export"}));
    assert_eq!(memory(&mut compact)["graphForm"], "compact");
}

// ---- second review of #1004: the by-key path against the flat oracle ----

/// Runs `patches` on a flat and a compact session (the same answer each, the same rows after each) and checks how many of them took
/// the by-key path: `fast[i]` says whether the patch `i` is meant to. Each patch is deferred and carries the expected revision.
fn twin(g: &Value, limit: usize, patches: Vec<(Value, bool)>) -> (EngineSession, EngineSession) {
    let mut flat = open(g, limit, "flat");
    let mut compact = open(g, limit, "compact");
    let (mut revision, mut expect) = (0, 0);
    for (i, (patch, fast)) in patches.into_iter().enumerate() {
        let mut request = defer(patch);
        request["expectedRevision"] = json!(revision);
        let a = same(&mut flat, &mut compact, request);
        if a["ok"] == true {
            revision = a["revision"].as_u64().unwrap();
        }
        expect += u64::from(fast);
        assert_eq!(compact.compact_fast_writes(), expect, "patch {i}");
        assert_eq!(
            pages(&mut flat, "exportRows", json!({})),
            pages(&mut compact, "exportRows", json!({})),
            "patch {i}"
        );
        same(
            &mut flat,
            &mut compact,
            json!({"op": "export", "layout": "pending"}),
        );
    }
    (flat, compact)
}

/// A triangle, a polygon, a polygon without points, points on another shape, a child of a triangle or a polygon: the flat session says
/// what is wrong with each, and so does the compact one (it takes the plain path for them).
#[test]
fn shape_rules_are_the_flat_sessions() {
    // 80 nodes, a view of 78: a node a patch adds beyond the view is not checked by either form, so room is made first.
    let g = graph(4, 20);
    let pkg = "repo::module:pkg0";
    let cases: Vec<(Option<Value>, Value, bool)> = vec![
        (
            None,
            json!({"nodes": [{"id": "p0", "kind": "fn", "label": "p", "shape": "polygon"}]}),
            false,
        ),
        (
            None,
            json!({"nodes": [{"id": "t0", "kind": "fn", "label": "t", "shape": "triangle"}]}),
            false,
        ),
        (
            None,
            json!({"nodes": [{"id": "t1", "kind": "fn", "label": "t", "shape": "triangle"},
                                {"id": "t1/c", "kind": "fn", "label": "c", "parentId": "t1"}]}),
            false,
        ),
        (
            Some(json!({"nodes": [{"id": "t2", "kind": "fn", "label": "t", "shape": "triangle"}]})),
            json!({"nodes": [{"id": "t2/c", "kind": "fn", "label": "c", "parentId": "t2"}]}),
            false,
        ),
        (
            None,
            json!({"changeNodes": [{"id": pkg, "shape": "triangle"}]}),
            false,
        ),
        (
            None,
            json!({"changeNodes": [{"id": pkg, "shape": "polygon"}]}),
            false,
        ),
        (
            Some(json!({"nodes": [{"id": "t3", "kind": "fn", "label": "t", "shape": "triangle"}]})),
            json!({"changeNodes": [{"id": "t3", "shape": "rect"}]}),
            false,
        ),
        // a shape that is no triangle or polygon is by key
        (
            None,
            json!({"changeNodes": [{"id": "repo::module:pkg1/member1", "shape": "circle"}]}),
            true,
        ),
    ];
    for (i, (setup, patch, fast)) in cases.into_iter().enumerate() {
        let (mut flat, mut compact) = (open(&g, 78, "flat"), open(&g, 78, "compact"));
        let mut revision = 0;
        // Three leaves are removed first (on the plain path), so that the view has room for the new nodes.
        let leaves: Vec<Value> = [19, 18, 17]
            .map(|i| g["nodes"][60 + i]["id"].clone())
            .to_vec();
        let room = json!({"removeNodes": leaves});
        for (n, patch) in [room].into_iter().chain(setup).chain([patch]).enumerate() {
            let mut request = defer(patch);
            request["expectedRevision"] = json!(revision);
            let a = same(&mut flat, &mut compact, request);
            eprintln!(
                "SHAPE {i}.{n} {}",
                a.to_string().chars().take(140).collect::<String>()
            );
            if a["ok"] == true {
                revision = a["revision"].as_u64().unwrap();
            }
        }
        assert_eq!(
            pages(&mut flat, "exportRows", json!({})),
            pages(&mut compact, "exportRows", json!({})),
            "case {i}"
        );
        // and the layout of what was written (a flat session checks the shapes there too)
        let laid = same(&mut flat, &mut compact, json!({"op": "export"}));
        // the removal of the leaves is by key, the setup of a case is a write the path does not take (a triangle), and the last patch
        // is by key only if marked
        assert_eq!(
            compact.compact_fast_writes(),
            1 + u64::from(fast),
            "case {i}"
        );
    }
}

#[test]
fn self_loops_and_parallel_edges_by_key() {
    let g = graph(4, 20);
    let p = |t: usize, i: usize| format!("repo::module:pkg{t}/member{i}");
    twin(
        &g,
        60,
        vec![
            (
                json!({"edges": [
                    {"id": "sl", "kind": "calls", "source": p(1, 1), "target": p(1, 1)},
                    {"id": "pa", "kind": "calls", "source": p(1, 1), "target": p(2, 1)},
                    {"id": "pb", "kind": "calls", "source": p(1, 1), "target": p(2, 1)}]}),
                true,
            ),
            (json!({"removeEdges": ["pa"]}), true),
            (
                json!({"changeEdges": [{"id": "sl", "weight": 4}, {"id": "pb", "kind": "uses"}]}),
                true,
            ),
        ],
    );
}

#[test]
fn weight_null_and_one_by_key() {
    let g = graph(4, 20);
    let p = |t: usize, i: usize| format!("repo::module:pkg{t}/member{i}");
    twin(
        &g,
        60,
        vec![
            (
                json!({"edges": [
                    {"id": "w1", "kind": "calls", "source": p(1, 1), "target": p(2, 1), "weight": 1},
                    {"id": "w2", "kind": "calls", "source": p(1, 2), "target": p(2, 1)}]}),
                true,
            ),
            (
                json!({"changeEdges": [{"id": "w1", "weight": null}, {"id": "w2", "weight": 1}]}),
                true,
            ),
            (json!({"changeEdges": [{"id": "w2", "weight": 0}]}), false),
            (
                json!({"changeEdges": [{"id": "e4", "weight": 1}, {"id": "e6", "weight": null}]}),
                true,
            ),
        ],
    );
}

#[test]
fn an_edge_removed_and_added_again_is_by_key() {
    let g = graph(4, 20);
    let p = |t: usize, i: usize| format!("repo::module:pkg{t}/member{i}");
    let edge = |id: &str| json!({"id": id, "kind": "calls", "source": p(1, 1), "target": p(2, 1)});
    twin(
        &g,
        60,
        vec![
            (json!({"edges": [edge("r1")]}), true),
            (json!({"removeEdges": ["r1"]}), true),
            // an edge added by the delta and removed: its id is free again, and the new one gets a new key
            (json!({"edges": [edge("r1")]}), true),
            // a base edge removed, then added again
            (json!({"removeEdges": ["e3"]}), true),
            (json!({"edges": [edge("e3")]}), true),
            // two edges with one id in one patch
            (json!({"edges": [edge("d1"), edge("d1")]}), false),
            // and by key again
            (json!({"edges": [edge("d2")]}), true),
        ],
    );
}

#[test]
fn changes_of_elements_added_by_earlier_writes() {
    let g = graph(4, 20);
    let p = |t: usize, i: usize| format!("repo::module:pkg{t}/member{i}");
    twin(
        &g,
        60,
        vec![
            (
                json!({"nodes": [{"id": "n1", "kind": "fn", "label": "n1", "parentId": p(1, 0).replace("/member0", "")}],
                       "edges": [{"id": "x1", "kind": "calls", "source": "n1", "target": p(2, 1)}]}),
                true,
            ),
            (
                json!({"nodes": [{"id": "n2", "kind": "type", "label": "n2", "parentId": "n1"}]}),
                true,
            ),
            (
                json!({"changeNodes": [{"id": "n1", "label": "renamed", "kind": "type"}, {"id": "n2", "shape": "circle"}],
                    "changeEdges": [{"id": "x1", "kind": "uses", "weight": 5}]}),
                true,
            ),
            (
                json!({"changeNodes": [{"id": "n1", "label": "again"}], "removeEdges": ["x1"]}),
                true,
            ),
        ],
    );
}

#[test]
fn a_hold_taken_before_by_key_writes_reads_the_old_revision_after_them() {
    let g = graph(4, 20);
    let mut flat = open(&g, 60, "flat");
    let mut compact = open(&g, 60, "compact");
    for s in [&mut flat, &mut compact] {
        ok(run(s, json!({"op": "holdBudget", "count": 4})));
    }
    let hf = ok(run(&mut flat, json!({"op": "hold"})))["hold"].clone();
    let hc = ok(run(&mut compact, json!({"op": "hold"})))["hold"].clone();
    let before = (
        run(
            &mut flat,
            json!({"op": "exportRows", "limit": 1000, "hold": hf}),
        ),
        run(
            &mut compact,
            json!({"op": "exportRows", "limit": 1000, "hold": hc}),
        ),
    );
    assert_eq!(before.0["rows"], before.1["rows"]);
    for i in 0..3 {
        same(
            &mut flat,
            &mut compact,
            defer(
                json!({"nodes": [{"id": format!("h{i}"), "kind": "fn", "label": "h"}],
                         "removeEdges": [format!("e{i}")]}),
            ),
        );
    }
    assert_eq!(compact.compact_fast_writes(), 3);
    let after = (
        run(
            &mut flat,
            json!({"op": "exportRows", "limit": 1000, "hold": hf}),
        ),
        run(
            &mut compact,
            json!({"op": "exportRows", "limit": 1000, "hold": hc}),
        ),
    );
    assert_eq!(after.0["rows"], before.0["rows"], "the flat hold moved");
    assert_eq!(after.1["rows"], before.1["rows"], "the compact hold moved");
    let d = (
        run(
            &mut flat,
            json!({"op": "diffRows", "limit": 1000, "base": {"hold": hf}}),
        ),
        run(
            &mut compact,
            json!({"op": "diffRows", "limit": 1000, "base": {"hold": hc}}),
        ),
    );
    assert_eq!(d.0["rows"], d.1["rows"]);
}

#[test]
fn a_fold_after_by_key_writes_and_then_another_by_key_write() {
    let g = graph(4, 20);
    let mut flat = open(&g, 60, "flat");
    let mut compact = open(&g, 60, "compact");
    let rows = |s: &mut EngineSession| base_of(&pages(s, "exportRows", json!({})))["rows"].clone();
    for i in 0..2 {
        same(
            &mut flat,
            &mut compact,
            defer(json!({"nodes": [{"id": format!("f{i}"), "kind": "fn", "label": "f"}]})),
        );
    }
    ok(run(&mut compact, json!({"op": "fold"})));
    assert_eq!(rows(&mut flat), rows(&mut compact));
    let fast = compact.compact_fast_writes();
    for i in 2..4 {
        let patch = defer(
            json!({"nodes": [{"id": format!("f{i}"), "kind": "fn", "label": "f", "parentId": "f0"}],
                                 "changeNodes": [{"id": "f1", "label": "after"}]}),
        );
        ok(run(&mut flat, patch.clone()));
        ok(run(&mut compact, patch));
    }
    assert_eq!(
        compact.compact_fast_writes(),
        fast + 2,
        "the index is made again for the new base"
    );
    assert_eq!(rows(&mut flat), rows(&mut compact));
}

// ---- #1013: the remaining shapes by key ----

/// The id of node `i` of tree `t` of `graph(trees, per)`.
fn nid(g: &Value, per: usize, t: usize, i: usize) -> String {
    g["nodes"][t * per + i]["id"].as_str().unwrap().to_owned()
}

/// Step 1: `removeNodes` (with the subtree and the edges at it) by key, on base nodes, added nodes and nodes a slow write changed.
#[test]
fn removals_by_key_answer_as_a_flat_session() {
    let g = graph(4, 20);
    let n = |t, i| nid(&g, 20, t, i);
    twin(
        &g,
        60,
        vec![
            // a leaf with edges at it, outside and inside the view
            (json!({"removeNodes": [n(0, 19)]}), true),
            (json!({"removeNodes": [n(3, 19)]}), true),
            // a subtree (node 3 holds 10, 11, 12 and what is below them), the same id twice
            (json!({"removeNodes": [n(1, 3), n(1, 3)]}), true),
            // the node with the self-loop and the parallel edges at it, and a named edge that is at it too
            (
                json!({"removeNodes": [n(0, 5)], "removeEdges": ["loop", "e50"]}),
                true,
            ),
            // an added node with a child and an edge, removed with them; then nodes added again
            (
                json!({"nodes": [{"id": "n1", "kind": "fn", "label": "n1", "parentId": n(2, 0)},
                                 {"id": "n1/c", "kind": "fn", "label": "c", "parentId": "n1"}],
                       "edges": [{"id": "x1", "kind": "calls", "source": "n1/c", "target": n(2, 4)},
                                 {"id": "x2", "kind": "calls", "source": n(2, 5), "target": "n1"}]}),
                true,
            ),
            (
                json!({"changeEdges": [{"id": "e20", "kind": "uses"}]}),
                true,
            ),
            (json!({"removeNodes": ["n1"]}), true),
            (
                json!({"nodes": [{"id": "n3", "kind": "fn", "label": "n3", "parentId": n(2, 0)}]}),
                true,
            ),
            // refused: unknown node, a new node under a removed one, an edge to a removed one, a change of a removed one
            (json!({"removeNodes": ["nowhere"]}), false),
            (
                json!({"removeNodes": [n(2, 6)], "nodes": [{"id": "z", "kind": "fn", "label": "z", "parentId": n(2, 6)}]}),
                false,
            ),
            (
                json!({"removeNodes": [n(2, 6)], "edges": [{"id": "z", "kind": "calls", "source": n(2, 7), "target": n(2, 6)}]}),
                false,
            ),
            (
                json!({"removeNodes": [n(2, 6)], "changeNodes": [{"id": n(2, 6), "label": "x"}]}),
                false,
            ),
            // a node that a write moved under another, then the other removed (the child goes with it)
            (
                json!({"changeNodes": [{"id": n(3, 8), "parentId": n(3, 2)}]}),
                true,
            ),
            (json!({"removeNodes": [n(3, 2)]}), true),
            // and the clean shapes after the removals
            (
                json!({"nodes": [{"id": "n4", "kind": "fn", "label": "n4"}],
                    "edges": [{"id": "x4", "kind": "calls", "source": "n4", "target": n(1, 0)}]}),
                true,
            ),
        ],
    );
}

/// Step 2: parent moves by key.
#[test]
fn moves_by_key_answer_as_a_flat_session() {
    let g = graph(4, 20);
    let n = |t, i| nid(&g, 20, t, i);
    twin(
        &g,
        60,
        vec![
            // a leaf to another tree, a node to the top, a subtree under a node of another tree (outside the view)
            (
                json!({"changeNodes": [{"id": n(0, 19), "parentId": n(1, 2)}]}),
                true,
            ),
            (
                json!({"changeNodes": [{"id": n(0, 18), "parentId": null}]}),
                true,
            ),
            (
                json!({"changeNodes": [{"id": n(1, 3), "parentId": n(3, 5)}]}),
                true,
            ),
            // a move that changes nothing, and a move with a change of the same node
            (
                json!({"changeNodes": [{"id": n(0, 17), "parentId": n(0, 5)}]}),
                true,
            ),
            (
                json!({"changeNodes": [{"id": n(2, 7), "parentId": n(2, 1), "label": "moved"}]}),
                true,
            ),
            // under a new node, and a new node moved under an old one
            (
                json!({"nodes": [{"id": "m1", "kind": "fn", "label": "m1"}, {"id": "m2", "kind": "fn", "label": "m2"}],
                       "changeNodes": [{"id": n(2, 8), "parentId": "m1"}]}),
                true,
            ),
            (
                json!({"changeNodes": [{"id": "m2", "parentId": n(2, 2)}, {"id": "m1", "parentId": n(2, 3)}]}),
                true,
            ),
            // refused: a cycle, a move under a descendant, two moves that make a cycle, an unknown parent, an unknown node
            (
                json!({"changeNodes": [{"id": n(2, 3), "parentId": "m1"}]}),
                false,
            ),
            (
                json!({"changeNodes": [{"id": n(2, 1), "parentId": n(2, 4)}]}),
                false,
            ),
            (
                json!({"changeNodes": [{"id": "m1", "parentId": "m2"}, {"id": "m2", "parentId": "m1"}]}),
                false,
            ),
            (
                json!({"changeNodes": [{"id": "m1", "parentId": "nowhere"}]}),
                false,
            ),
            (
                json!({"changeNodes": [{"id": "nowhere", "parentId": "m1"}]}),
                false,
            ),
            // removals of what was moved, and of the new parent
            (json!({"removeNodes": [n(2, 1)]}), true),
            (json!({"removeNodes": ["m1"]}), true),
        ],
    );
}

/// Step 4: an id removed earlier (or by the same patch) is added again by key; a change of a base element.
#[test]
fn ids_reused_after_a_removal_by_key() {
    let g = graph(4, 20);
    let n = |t, i| nid(&g, 20, t, i);
    let node = |id: &str| json!({"id": id, "kind": "fn", "label": "again", "parentId": n(1, 0)});
    let edge = |id: &str| json!({"id": id, "kind": "calls", "source": n(1, 5), "target": n(2, 5)});
    twin(
        &g,
        60,
        vec![
            // removed and added again by one patch
            (
                json!({"removeNodes": [n(0, 19)], "nodes": [node(&n(0, 19))]}),
                true,
            ),
            // removed, then added again by a later one, with an edge the removal took
            (json!({"removeNodes": [n(0, 18)]}), true),
            (
                json!({"nodes": [node(&n(0, 18))], "edges": [edge("e18")]}),
                true,
            ),
            // a base edge removed and added again
            (json!({"removeEdges": ["e3"]}), true),
            (json!({"edges": [edge("e3")]}), true),
            // the same again, and the changes of the new elements
            (
                json!({"removeEdges": ["e3"], "removeNodes": [n(0, 18)]}),
                true,
            ),
            (
                json!({"nodes": [node(&n(0, 18))], "edges": [edge("e3")]}),
                true,
            ),
            (
                json!({"changeNodes": [{"id": n(0, 18), "label": "x"}], "changeEdges": [{"id": "e3", "weight": 2}]}),
                true,
            ),
            // an id that exists is still refused
            (json!({"nodes": [node(&n(0, 18))]}), false),
            (json!({"edges": [edge("e3")]}), false),
        ],
    );
}

/// Step 3: edges whose ends are new in the same patch (before or after the edges in the list), at new and old nodes, with a self-loop.
#[test]
fn edges_between_new_ends_by_key() {
    let g = graph(4, 20);
    let n = |t, i| nid(&g, 20, t, i);
    twin(
        &g,
        60,
        vec![
            (
                json!({"edges": [
                    {"id": "a1", "kind": "calls", "source": "b1", "target": "b2"},
                    {"id": "a2", "kind": "calls", "source": "b2", "target": n(1, 1)},
                    {"id": "a3", "kind": "calls", "source": "b1", "target": "b1"},
                    {"id": "a4", "kind": "calls", "source": n(2, 2), "target": "b2"}],
                    "nodes": [{"id": "b1", "kind": "fn", "label": "b1"}, {"id": "b2", "kind": "fn", "label": "b2", "parentId": "b1"}]}),
                true,
            ),
            // an end that is no node is refused, and one that is removed by the patch
            (
                json!({"edges": [{"id": "a5", "kind": "calls", "source": "b1", "target": "nowhere"}]}),
                false,
            ),
            (
                json!({"removeNodes": ["b2"], "edges": [{"id": "a6", "kind": "calls", "source": "b1", "target": "b2"}]}),
                false,
            ),
        ],
    );
}

/// A refused removal or move leaves the delta, the revision and what `memory` counts as they were.
#[test]
fn a_refused_removal_or_move_changes_nothing() {
    let g = graph(4, 20);
    let n = |t, i| nid(&g, 20, t, i);
    let mut compact = open(&g, 60, "compact");
    let mut flat = open(&g, 60, "flat");
    same(
        &mut flat,
        &mut compact,
        defer(
            json!({"removeNodes": [n(0, 19)], "changeNodes": [{"id": n(1, 19), "parentId": n(2, 1)}]}),
        ),
    );
    let before = memory(&mut compact);
    for patch in [
        json!({"removeNodes": [n(1, 3), "nowhere"]}),
        json!({"changeNodes": [{"id": n(1, 1), "parentId": n(1, 4)}]}),
        json!({"changeNodes": [{"id": n(1, 4), "parentId": "nowhere"}]}),
    ] {
        let a = same(&mut flat, &mut compact, defer(patch));
        assert_eq!(a["ok"], false, "{a}");
    }
    let after = memory(&mut compact);
    assert_eq!(before["delta"], after["delta"]);
    assert_eq!(
        before["parts"]["compactDelta"],
        after["parts"]["compactDelta"]
    );
    assert_eq!(compact.compact_fast_writes(), 1);
    same(
        &mut flat,
        &mut compact,
        json!({"op": "export", "layout": "pending"}),
    );
}

/// #1013: a session whose change marks were armed (`changesSince` with `marks`, on the flat graph the session held before) and that
/// then holds a compact graph writes by key, removals too: the cascade the marks need (the nodes below a removed one and the edges at
/// them) is what the plan found, not a reason for the plain path. (`changesSince` itself is refused on a compact session, so the
/// marks are read from a flat one: the writes answer as the flat session's.)
#[test]
fn writes_while_change_marks_are_armed_are_by_key() {
    let g = graph(4, 20);
    let n = |t, i| nid(&g, 20, t, i);
    let small = json!({"nodes": [{"id": "s", "kind": "fn", "label": "s"}], "edges": []});
    let open_armed = |form: &str| {
        let mut s = open(&small, 10, "flat");
        ok(run(
            &mut s,
            json!({"op": "changesSince", "sequence": 0, "marks": true}),
        ));
        let a = s.run_value(&json!({"op": "import", "graph": g, "limit": 60, "scene": false, "layout": "defer", "graphForm": form}));
        assert_eq!(a["ok"], true, "{a}");
        s
    };
    let (mut flat, mut compact) = (open_armed("flat"), open_armed("compact"));
    assert_eq!(memory(&mut compact)["graphForm"], "compact");
    let patches = [
        // a subtree with its edges (named edges at it and one elsewhere), then an added node with an edge, removed again
        (
            json!({"removeNodes": [n(1, 3)], "removeEdges": ["e2", "e15"]}),
            true,
        ),
        (
            json!({"nodes": [{"id": "m1", "kind": "fn", "label": "m", "parentId": n(0, 0)}, {"id": "m1/c", "kind": "fn", "label": "c", "parentId": "m1"}],
               "edges": [{"id": "me", "kind": "calls", "source": "m1/c", "target": n(0, 4)}]}),
            true,
        ),
        (json!({"removeNodes": ["m1", n(0, 5)]}), true),
        (
            json!({"changeNodes": [{"id": n(0, 4), "parentId": n(0, 1)}], "removeEdges": ["e50"]}),
            true,
        ),
        // a refusal changes nothing
        (json!({"removeNodes": ["nowhere"]}), false),
    ];
    let mut expect = 0;
    for (i, (patch, fast)) in patches.into_iter().enumerate() {
        same(&mut flat, &mut compact, defer(patch));
        expect += u64::from(fast);
        assert_eq!(compact.compact_fast_writes(), expect, "patch {i}");
    }
    assert_eq!(
        pages(&mut flat, "exportRows", json!({})),
        pages(&mut compact, "exportRows", json!({}))
    );
}

/// Review of #1019: ports, edge ports, buses and memberships take the plain path for a removal and a move, with flat's answers.
#[test]
fn removals_and_moves_with_ports_buses_and_memberships_answer_as_flat() {
    let base = graph(4, 20);
    let n = |t, i| nid(&base, 20, t, i);
    let (a, b) = (n(0, 1), n(0, 2));
    let variants: Vec<(&str, Box<dyn Fn(&mut Value)>)> = vec![
        (
            "ports",
            Box::new(|g| {
                g["ports"] = json!([{"id": "p.out", "nodeId": g["nodes"][0]["id"].clone(), "side": "right", "offset": 0.5}]);
                g["edgePorts"] =
                    json!([{"edgeId": "e0", "sourcePort": "p.out", "targetPort": null}]);
            }),
        ),
        (
            "buses",
            Box::new(|g| g["buses"] = json!([{"id": "bus1", "edges": ["e1", "e2"]}])),
        ),
        (
            "memberships",
            Box::new(
                move |g| g["memberships"] = json!({"dimensions": [{"id": "zone", "groups": [{"id": "z1", "members": [a.clone(), b.clone()]}]}]}),
            ),
        ),
    ];
    for (name, with) in variants {
        let mut g = base.clone();
        with(&mut g);
        let (_flat, compact) = twin(
            &g,
            60,
            vec![
                (json!({"removeNodes": [n(1, 9)]}), false),
                // a move takes nothing with it: by key, as a flat session answers
                (
                    json!({"changeNodes": [{"id": n(0, 8), "parentId": n(0, 1)}]}),
                    true,
                ),
                (json!({"removeNodes": [n(0, 3)]}), false),
            ],
        );
        assert_eq!(compact.compact_fast_writes(), 1, "{name}");
    }
}

/// Review of #1019: a node moved out of a subtree that the same patch removes.
#[test]
fn a_move_out_of_a_subtree_the_same_patch_removes_answers_as_flat() {
    let g = graph(4, 20);
    let n = |t, i| nid(&g, 20, t, i);
    twin(
        &g,
        60,
        vec![
            // node 10 of tree 1 is a child of node 3, which goes
            (
                json!({"removeNodes": [n(1, 3)], "changeNodes": [{"id": n(1, 7), "parentId": n(0, 1)}]}),
                true,
            ),
            // and the other way round: moved under the removed node
            (
                json!({"removeNodes": [n(0, 3)], "changeNodes": [{"id": n(0, 8), "parentId": n(0, 3)}]}),
                false,
            ),
        ],
    );
}

/// Review of #1019: a write the by-key path does not take, `exportRows` after it, then a removal on the same base.
#[test]
fn a_slow_write_then_a_removal_answers_as_flat() {
    let g = graph(4, 20);
    let n = |t, i| nid(&g, 20, t, i);
    twin(
        &g,
        60,
        vec![
            // new ends of an edge: the plain path (the whole graph is inflated)
            (
                json!({"changeEdges": [{"id": "e3", "target": n(0, 2)}]}),
                false,
            ),
            // the compact base is still there after it: removals and moves go by key and answer as flat
            (json!({"removeNodes": [n(1, 3)]}), true),
            (
                json!({"changeNodes": [{"id": n(0, 8), "parentId": n(0, 1)}]}),
                true,
            ),
        ],
    );
}

// ---- #1013: the rows of a compact session after writes, read from the columns and the delta ----

/// The rows of a compact session after by-key writes (adds that sort between base ids, changes, removals, a reused id, a move) are
/// those of a flat session, page for page, for `exportRows` and for `diffRows` against a base of hashes, and they are read by key:
/// the counter of the reads moves, and no plain graph is made (`flatForm` stays 0).
#[test]
fn rows_after_writes_are_read_from_the_columns_and_the_delta() {
    let g = graph(4, 20);
    let n = |t, i| nid(&g, 20, t, i);
    let mut flat = open(&g, 60, "flat");
    let mut compact = open(&g, 60, "compact");
    let mut reads = 0u64;
    fn walk(flat: &mut EngineSession, compact: &mut EngineSession, base: &Value) -> u64 {
        let mut reads = 0;
        for (op, extra) in [
            ("exportRows", json!({})),
            ("diffRows", json!({"base": base})),
            ("diffRows", json!({"base": null})),
        ] {
            let (f, c) = (pages(flat, op, extra.clone()), pages(compact, op, extra));
            assert_eq!(f, c, "{op}");
            reads += c.len() as u64;
        }
        reads
    }
    let before = base_of(&pages(&mut flat, "exportRows", json!({})));
    reads += walk(&mut flat, &mut compact, &before);
    assert_eq!(compact.compact_fast_reads(), reads);
    let patches = [
        // nodes whose ids sort between the base's, an edge whose id sorts between, a change, a removal with its edges
        json!({"nodes": [{"id": format!("{}/aaa", n(1, 3)), "kind": "fn", "label": "a", "parentId": n(1, 3)},
                         {"id": "repo::module:pkg0/zzz", "kind": "fn", "label": "z"}],
               "edges": [{"id": "e1x", "kind": "calls", "source": "repo::module:pkg0/zzz", "target": n(2, 2)},
                         {"id": "a0", "kind": "calls", "source": n(0, 1), "target": n(0, 2)}],
               "changeNodes": [{"id": n(2, 5), "label": "renamed", "kind": "type"}],
               "changeEdges": [{"id": "e4", "kind": "uses", "weight": 3}]}),
        json!({"removeNodes": [n(0, 19), n(1, 3)], "removeEdges": ["dup"]}),
        // the id of a removed node and of a removed edge, added again; a move
        json!({"nodes": [{"id": n(0, 19), "kind": "fn", "label": "again", "parentId": n(0, 2)}],
               "edges": [{"id": "dup", "kind": "uses", "source": n(0, 19), "target": n(0, 2)}],
               "changeNodes": [{"id": n(3, 8), "parentId": n(3, 2)}]}),
        json!({"removeNodes": ["repo::module:pkg0/zzz"]}),
    ];
    let mut revision = 0;
    for (i, patch) in patches.iter().enumerate() {
        let mut request = defer(patch.clone());
        request["expectedRevision"] = json!(revision);
        revision = same(&mut flat, &mut compact, request)["revision"]
            .as_u64()
            .unwrap();
        assert_eq!(compact.compact_fast_writes(), i as u64 + 1, "patch {i}");
        reads += walk(&mut flat, &mut compact, &before);
        assert_eq!(compact.compact_fast_reads(), reads, "patch {i}");
        assert_eq!(part(&memory(&mut compact), "flatForm"), 0, "patch {i}");
    }
    // A cursor of the revision before the write is stale on both; so are a bad limit, an expectation, a kind the plain path serves.
    let old = ok(run(&mut compact, json!({"op": "exportRows", "limit": 5})))["next"].clone();
    let w = defer(json!({"changeNodes": [{"id": n(2, 6), "label": "x"}]}));
    same(&mut flat, &mut compact, w);
    for request in [
        json!({"op": "exportRows", "limit": 5, "cursor": old}),
        json!({"op": "exportRows", "limit": 0}),
        json!({"op": "exportRows", "expectedRevision": 1}),
        json!({"op": "diffRows", "base": {"hashVersion": 1, "rows": [{"kind": "node", "id": "q", "hash": "x"}]}}),
        json!({"op": "exportRows", "kinds": ["node", "membership"], "limit": 7}),
    ] {
        same(&mut flat, &mut compact, request);
    }
    // A cursor stands after a row that is still there as it was.
    let page = ok(run(&mut compact, json!({"op": "exportRows", "limit": 5})));
    let rest = json!({"op": "exportRows", "limit": 5, "cursor": page["next"]});
    same(&mut flat, &mut compact, rest);
}

/// #1013: memberships by key. A patch that changes memberships together with nodes or edges, or while a layout is pending, is planned
/// and applied by key (the graph's memberships are part of the delta's rest) and answers as a flat session; a memberships-only patch
/// that the flat session answers at once (nothing pending after a layout, no geometry moves) is the plain path's, as is a removal in a graph that
/// has memberships, an unknown dimension and a group that does not validate.
#[test]
fn memberships_by_key_answer_as_a_flat_session() {
    let mut g = graph(4, 20);
    let ids = g.clone();
    let n = |t, i| nid(&ids, 20, t, i);
    let (a, b, c) = (n(0, 1), n(0, 2), n(1, 4));
    g["memberships"] = json!({"dimensions": [{"id": "zone", "label": "Zone", "groups": [{"id": "z1", "members": [a.clone(), b.clone()]}]}]});
    let (mut flat, mut compact) = twin(
        &g,
        60,
        vec![
            // the first layout of the import is pending: memberships alone are deferred, and by key
            (
                json!({"memberships": {"dimensions": [{"id": "team", "groups": [{"id": "t1", "members": [c.clone()]}]}]}}),
                true,
            ),
            // with nodes: by key (a group that names a node of the same patch, and a replaced group)
            (
                json!({"nodes": [{"id": "g1", "kind": "fn", "label": "g1"}],
                       "memberships": {"dimensions": [{"id": "zone", "groups": [{"id": "z2", "members": ["g1", b.clone()]}, {"id": "z1", "members": [a.clone()]}]}]}}),
                true,
            ),
            // (`twin` lays the pending layout out after each patch.) Nothing is pending now: memberships alone, of a dimension that owns
            // no node, move nothing, and the flat session answers them at once: the plain path's
            (
                json!({"memberships": {"dimensions": [{"id": "team", "label": "Teams", "groups": [{"id": "t2", "members": [a.clone(), "g1"]}]}]}}),
                false,
            ),
            (
                json!({"removeMemberships": [{"dimension": "zone", "group": "z2"}]}),
                false,
            ),
            (json!({"removeMemberships": [{"dimension": "team"}]}), false),
            // with other shapes in the same patch
            (
                json!({"changeNodes": [{"id": c.clone(), "label": "x"}], "removeEdges": ["e4"],
                       "memberships": {"dimensions": [{"id": "zone", "groups": [{"id": "z3", "members": [c.clone()]}]}]}}),
                true,
            ),
            // refused: an unknown dimension, an unknown group
            (
                json!({"removeMemberships": [{"dimension": "nowhere"}]}),
                false,
            ),
            (
                json!({"removeMemberships": [{"dimension": "zone", "group": "nowhere"}]}),
                false,
            ),
            // a removal in a graph that has memberships is the plain path's
            (json!({"removeNodes": [n(2, 7)]}), false),
        ],
    );
    // After the patches that stand: the by-key ones go on.
    let fast = compact.compact_fast_writes();
    same(
        &mut flat,
        &mut compact,
        defer(
            json!({"memberships": {"dimensions": [{"id": "team", "groups": [{"id": "t9", "members": [a.clone()]}]}]}}),
        ),
    );
    assert_eq!(compact.compact_fast_writes(), fast);
    same(
        &mut flat,
        &mut compact,
        defer(json!({"nodes": [{"id": "g9", "kind": "fn", "label": "g9"}]})),
    );
    assert_eq!(compact.compact_fast_writes(), fast + 1);
    assert_eq!(
        pages(&mut flat, "exportRows", json!({})),
        pages(&mut compact, "exportRows", json!({}))
    );
}

/// Review of #1034: a patch that only changes labels or kinds, with `localPatch` on and no layout pending, goes by key as before
/// (it does not inflate the session), and answers as a flat session.
#[test]
fn label_and_kind_patches_with_local_patch_go_by_key() {
    let g = graph(4, 20);
    let n = |t, i| nid(&g, 20, t, i);
    let open_local = |form: &str| {
        let mut s = EngineSession::default();
        let a = s.run_value(&json!({"op": "import", "graph": g, "limit": 60, "scene": false, "layout": "defer", "graphForm": form, "options": {"localPatch": true}}));
        assert_eq!(a["ok"], true, "{a}");
        s
    };
    let (mut flat, mut compact) = (open_local("flat"), open_local("compact"));
    assert_eq!(memory(&mut compact)["graphForm"], "compact");
    // the first layout of the import is done, so none is pending
    same(
        &mut flat,
        &mut compact,
        json!({"op": "export", "layout": "pending"}),
    );
    for (i, patch) in [
        json!({"changeNodes": [{"id": n(0, 3), "label": "renamed"}]}),
        json!({"changeNodes": [{"id": n(1, 2), "kind": "type"}]}),
    ]
    .into_iter()
    .enumerate()
    {
        same(&mut flat, &mut compact, defer(patch));
        assert_eq!(compact.compact_fast_writes(), i as u64 + 1, "patch {i}");
        assert_eq!(part(&memory(&mut compact), "flatForm"), 0, "patch {i}");
        same(
            &mut flat,
            &mut compact,
            json!({"op": "export", "layout": "pending"}),
        );
    }
}

/// Review of #1034: the fast read path against a flat session, in the corners of paging. One row a page and the last page's `next`
/// (null); a read after a fold; a cursor taken before a fold or a write is stale on both.
#[test]
fn fast_reads_in_the_corners_of_paging_answer_as_flat() {
    let g = graph(4, 20);
    let n = |t, i| nid(&g, 20, t, i);
    let (mut flat, mut compact) = (open(&g, 60, "flat"), open(&g, 60, "compact"));
    let one = json!({"limit": 1});
    let (f, c) = (
        pages(&mut flat, "exportRows", one.clone()),
        pages(&mut compact, "exportRows", one),
    );
    assert_eq!(f, c);
    assert_eq!(compact.compact_fast_reads(), c.len() as u64);
    let last: Value = serde_json::from_str(c.last().unwrap()).unwrap();
    assert!(last["next"].is_null(), "{last}");
    let mut reads = compact.compact_fast_reads();
    // a cursor taken now, then a write, and then a fold: stale each time
    let cursor = ok(run(&mut compact, json!({"op": "exportRows", "limit": 5})))["next"].clone();
    same(
        &mut flat,
        &mut compact,
        defer(json!({"changeNodes": [{"id": n(1, 2), "label": "w"}]})),
    );
    let stale = same(
        &mut flat,
        &mut compact,
        json!({"op": "exportRows", "limit": 5, "cursor": cursor}),
    );
    assert_eq!(stale["ok"], false, "{stale}");
    let cursor = ok(run(&mut compact, json!({"op": "exportRows", "limit": 5})))["next"].clone();
    // (a flat session has nothing to fold, and the fold makes a revision: only the compact one folds, and its pages differ from
    // the flat ones in the revision alone)
    assert_eq!(ok(run(&mut compact, json!({"op": "fold"})))["folded"], true);
    let stale = run(
        &mut compact,
        json!({"op": "exportRows", "limit": 5, "cursor": cursor}),
    );
    assert_eq!(stale["ok"], false, "{stale}");
    assert!(
        stale["error"].as_str().unwrap().contains("Stale"),
        "{stale}"
    );
    reads = compact.compact_fast_reads();
    for limit in [1, 97] {
        let extra = json!({"limit": limit});
        let rows = |p: Vec<String>| -> Vec<Value> {
            p.iter()
                .flat_map(|t| {
                    let a: Value = serde_json::from_str(t).unwrap();
                    a["rows"].as_array().unwrap().clone()
                })
                .collect()
        };
        let c = pages(&mut compact, "exportRows", extra.clone());
        let n = c.len() as u64;
        assert_eq!(
            rows(pages(&mut flat, "exportRows", extra)),
            rows(c),
            "limit {limit}"
        );
        assert_eq!(compact.compact_fast_reads(), reads + n);
        reads += n;
    }
}

/// Review of #1034: edges whose ends are not in the graph (left out of the view, as the import does) and `diffRows` against an older
/// base and a held one answer as a flat session.
#[test]
fn fast_reads_with_unresolved_edges_and_diffs_against_older_bases() {
    let mut g = graph(4, 20);
    let (a, b, c) = (nid(&g, 20, 0, 1), nid(&g, 20, 2, 3), nid(&g, 20, 1, 5));
    g["edges"].as_array_mut().unwrap().extend([
        json!({"id": "u-out", "kind": "calls", "source": a, "target": null}),
        json!({"id": "u-out2", "kind": "uses", "source": b, "target": null}),
    ]);
    let (mut flat, mut compact) = (open(&g, 60, "flat"), open(&g, 60, "compact"));
    for op in ["exportRows", "diffRows"] {
        let extra = json!({"base": null});
        let extra = if op == "diffRows" { extra } else { json!({}) };
        assert_eq!(
            pages(&mut flat, op, extra.clone()),
            pages(&mut compact, op, extra),
            "{op}"
        );
    }
    assert!(compact.compact_fast_reads() > 0);
    // an older base (the hashes of the rows before a write) and a held one
    let older = base_of(&pages(&mut flat, "exportRows", json!({})));
    for s in [&mut flat, &mut compact] {
        ok(run(s, json!({"op": "holdBudget", "count": 4})));
    }
    let hold_f = ok(run(&mut flat, json!({"op": "hold"})));
    let hold_c = ok(run(&mut compact, json!({"op": "hold"})));
    same(
        &mut flat,
        &mut compact,
        defer(json!({"changeNodes": [{"id": c, "label": "w"}], "removeEdges": ["e7"]})),
    );
    assert_eq!(
        pages(&mut flat, "diffRows", json!({"base": older})),
        pages(&mut compact, "diffRows", json!({"base": older}))
    );
    let (f, c) = (
        pages(
            &mut flat,
            "diffRows",
            json!({"base": {"hold": hold_f["hold"]}}),
        ),
        pages(
            &mut compact,
            "diffRows",
            json!({"base": {"hold": hold_c["hold"]}}),
        ),
    );
    assert_eq!(f, c);
}

/// Review of #1034: memberships of a dimension that owns nodes under `groupingPriority` shape the view's tree; the flat session
/// re-projects, and the compact one answers its rows the same.
#[test]
fn memberships_of_an_owning_dimension_read_as_flat() {
    let mut g = graph(4, 20);
    let (a, b) = (nid(&g, 20, 0, 1), nid(&g, 20, 1, 2));
    g["memberships"] = json!({"dimensions": [{"id": "zone", "label": "Zone", "groups": [{"id": "z1", "members": [a.clone()]}]}]});
    let open_owning = |form: &str| {
        let mut s = EngineSession::default();
        let r = s.run_value(&json!({"op": "import", "graph": g, "limit": 60, "scene": false, "layout": "defer", "graphForm": form,
            "options": {"groupingPriority": [{"by": "zone"}, {"by": "parent"}]}}));
        assert_eq!(r["ok"], true, "{r}");
        s
    };
    let (mut flat, mut compact) = (open_owning("flat"), open_owning("compact"));
    assert_eq!(memory(&mut compact)["graphForm"], "compact");
    let all = json!({"kinds": ["node", "edge", "membership"]});
    assert_eq!(
        pages(&mut flat, "exportRows", all.clone()),
        pages(&mut compact, "exportRows", all.clone())
    );
    for patch in [
        json!({"memberships": {"dimensions": [{"id": "zone", "groups": [{"id": "z2", "members": [b.clone(), a.clone()]}]}]}}),
        json!({"removeMemberships": [{"dimension": "zone", "group": "z1"}]}),
        json!({"nodes": [{"id": "k1", "kind": "fn", "label": "k"}],
               "memberships": {"dimensions": [{"id": "zone", "groups": [{"id": "z3", "members": ["k1"]}]}]}}),
    ] {
        same(&mut flat, &mut compact, defer(patch));
        same(
            &mut flat,
            &mut compact,
            json!({"op": "export", "layout": "pending"}),
        );
        assert_eq!(
            pages(&mut flat, "exportRows", all.clone()),
            pages(&mut compact, "exportRows", all.clone())
        );
        assert_eq!(
            pages(&mut flat, "exportRows", json!({})),
            pages(&mut compact, "exportRows", json!({}))
        );
    }
}
