//! #249: the in-place path against the other one, on random streams of writes, and the undo log.
use super::fast::{detachable, Detached, Done, TAKEN};
use super::incremental::tests::{assert_node_lookups, assert_structure_is_whole};
use super::incremental::DERIVED;
use super::project_delta::{MADE, SHARED};
use super::{patch_snapshot_in_place, patch_snapshot_whole};
use crate::{import_graph_with, structured};
use arqlet_model::{GraphPatch, Hidden, LayoutOptions, Snapshot};
use serde_json::{json, Value};

struct Rng(u64);
impl Rng {
    fn next(&mut self, bound: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % bound.max(1)
    }
}

/// 40 packages of 2 directories of 2 files of 6 symbols: with `communities` 20 only the top level is divided; edges mostly in a
/// file, some across.
fn graph() -> Value {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    let mut rng = Rng(99);
    let mut leaves = Vec::new();
    for p in 0..40 {
        nodes.push(json!({"id": format!("p{p}"), "kind": "package", "label": format!("p{p}")}));
        for d in 0..2 {
            let did = format!("p{p}d{d}");
            nodes
                .push(json!({"id": did, "kind": "dir", "label": did, "parentId": format!("p{p}")}));
            for f in 0..2 {
                let fid = format!("{did}f{f}");
                nodes.push(json!({"id": fid, "kind": "file", "label": fid, "parentId": did}));
                for s in 0..6 {
                    let sid = format!("{fid}s{s}");
                    nodes.push(json!({"id": sid, "kind": "fn", "label": sid, "parentId": fid}));
                    leaves.push(sid);
                }
            }
        }
    }
    for i in 0..leaves.len() * 3 / 2 {
        let a = rng.next(leaves.len());
        let b = if rng.next(100) < 80 {
            a / 6 * 6 + rng.next(6)
        } else {
            rng.next(leaves.len())
        };
        edges.push(json!({"id": format!("e{i}"), "kind": "calls", "source": leaves[a], "target": leaves[b]}));
    }
    json!({"nodes": nodes, "edges": edges})
}

fn options(communities: usize, lift: bool) -> LayoutOptions {
    serde_json::from_value(
        json!({"communities": communities, "levelOfDetail": {"depth": 1}, "liftEdges": lift}),
    )
    .unwrap()
}

fn start(communities: usize) -> Snapshot {
    start_with(communities, true)
}

fn start_with(communities: usize, lift: bool) -> Snapshot {
    import_graph_with(
        serde_json::from_value(graph()).unwrap(),
        10_000,
        &options(communities, lift),
    )
    .unwrap()
}

fn patch_of(v: Value) -> GraphPatch {
    serde_json::from_value(v).unwrap()
}

/// A random write against the nodes the stream has so far (`ids`: the source's, new ones are added to it).
fn write(rng: &mut Rng, ids: &mut Vec<String>, step: usize) -> Value {
    let mut nodes: Vec<Value> = Vec::new();
    let mut edges: Vec<Value> = Vec::new();
    let mut change: Vec<Value> = Vec::new();
    let mut new_ids: Vec<String> = Vec::new();
    let pick = |rng: &mut Rng, ids: &[String], new_ids: &[String]| -> String {
        let k = rng.next(ids.len() + new_ids.len());
        if k < ids.len() {
            ids[k].clone()
        } else {
            new_ids[k - ids.len()].clone()
        }
    };
    for k in 0..rng.next(4) {
        let id = format!("n{step}_{k}");
        // Under a file, a directory or a package of the source, or under an earlier new node.
        let parent = if !new_ids.is_empty() && rng.next(4) == 0 {
            new_ids[rng.next(new_ids.len())].clone()
        } else {
            let p = rng.next(40);
            let (d, f) = (rng.next(2), rng.next(2));
            match rng.next(3) {
                0 => format!("p{p}d{d}f{f}"),
                1 => format!("p{p}d{d}"),
                _ => format!("p{p}"),
            }
        };
        nodes.push(json!({"id": id, "kind": "fn", "label": id, "parentId": parent}));
        new_ids.push(id);
    }
    for k in 0..rng.next(4) {
        let a = pick(rng, ids, &new_ids);
        // Mostly inside a file (a symbol of the source and one of its neighbours), else anywhere.
        let b = if rng.next(4) > 0 && a.starts_with('p') && a.contains('s') && !a.starts_with("n") {
            let at = a.rfind('s').unwrap();
            format!("{}s{}", &a[..at], rng.next(6))
        } else {
            pick(rng, ids, &new_ids)
        };
        let mut e =
            json!({"id": format!("x{step}_{k}"), "kind": "calls", "source": a, "target": b});
        if rng.next(5) == 0 {
            e["weight"] = json!(1 + rng.next(4));
        }
        edges.push(e);
    }
    if rng.next(3) == 0 {
        let id = pick(rng, ids, &[]);
        change.push(json!({"id": id, "label": format!("renamed{step}")}));
    }
    // A change of kind (what a community's best node may be), a self-loop, a reverse edge, an edge that ends nowhere, a weight
    // of nothing.
    if rng.next(4) == 0 {
        let id = pick(rng, ids, &[]);
        if !change.iter().any(|c| c["id"] == json!(id)) {
            change.push(json!({"id": id, "kind": format!("k{step}")}));
        }
    }
    match rng.next(10) {
        0 => {
            let a = pick(rng, ids, &new_ids);
            edges.push(
                json!({"id": format!("loop{step}"), "kind": "calls", "source": a, "target": a}),
            );
        }
        1 if !edges.is_empty() => {
            let (a, b) = (edges[0]["source"].clone(), edges[0]["target"].clone());
            edges.push(
                json!({"id": format!("rev{step}"), "kind": "calls", "source": b, "target": a}),
            );
        }
        2 => {
            let a = pick(rng, ids, &new_ids);
            edges.push(
                json!({"id": format!("lost{step}"), "kind": "calls", "source": a, "target": null}),
            );
        }
        3 => {
            let a = pick(rng, ids, &new_ids);
            let b = pick(rng, ids, &new_ids);
            edges.push(json!({"id": format!("zero{step}"), "kind": "calls", "source": a, "target": b, "weight": 0}));
        }
        _ => {}
    }
    // Now and then something the in-place path leaves to the other: a repeated id, a missing parent, an id that exists.
    match rng.next(12) {
        0 if !nodes.is_empty() => nodes.push(nodes[0].clone()),
        1 => nodes.push(json!({"id": format!("orphan{step}"), "kind": "fn", "label": "o", "parentId": "nowhere"})),
        2 => edges.push(json!({"id": "e0", "kind": "calls", "source": ids[0], "target": ids[1]})),
        _ => {}
    }
    ids.extend(new_ids);
    json!({"nodes": nodes, "edges": edges, "changeNodes": change})
}

fn same_structure(a: &Snapshot, b: &Snapshot) {
    let (ka, kb) = (a.structure.as_ref().unwrap(), b.structure.as_ref().unwrap());
    assert_eq!(
        serde_json::to_string(&**a.source_graph.as_ref().unwrap()).unwrap(),
        serde_json::to_string(&**b.source_graph.as_ref().unwrap()).unwrap()
    );
    assert_eq!(
        serde_json::to_string(&*ka.view).unwrap(),
        serde_json::to_string(&*kb.view).unwrap()
    );
    assert_node_lookups(&ka.index.node, &kb.index.node, &ka.view);
    assert_eq!(ka.index.parent, kb.index.parent);
    assert_eq!(ka.index.container, kb.index.container);
    assert_eq!(ka.index.ends, kb.index.ends);
}

/// A stream of random writes through `patch_snapshot_in_place` gives the answer and the structure of the other path at every
/// step, and a refused write leaves the snapshot as it was.
fn stream(communities: usize, seed: u64, steps: usize) {
    stream_with(communities, seed, steps, true);
}

fn stream_with(communities: usize, seed: u64, steps: usize, lift: bool) {
    let mut cur = start_with(communities, lift);
    let mut reference = start_with(communities, lift);
    assert_eq!(cur.options.communities, communities);
    let mut ids: Vec<String> = cur
        .source_graph
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .map(|n| n.id.clone())
        .collect();
    let mut rng = Rng(seed);
    let (mut fast, mut refused) = (0, 0);
    let made = MADE.with(|m| m.get());
    let shared = SHARED.with(|m| m.get());
    for step in 0..steps {
        let patch = patch_of(write(&mut rng, &mut ids, step));
        let (r, l) = (cur.revision, cur.layout_version);
        let before = TAKEN.with(|t| t.get());
        let answer = patch_snapshot_in_place(&mut cur, r, l, &patch);
        let was_fast = TAKEN.with(|t| t.get()) > before;
        let expected = patch_snapshot_whole(&reference, r, l, &patch);
        match (answer, expected) {
            (Ok(a), Ok(b)) => {
                assert_eq!(
                    serde_json::to_string(&a).unwrap(),
                    serde_json::to_string(&b).unwrap(),
                    "step {step}: the answers differ"
                );
                fast += usize::from(was_fast);
                cur = a;
                reference = b;
            }
            (Err(a), Err(b)) => {
                assert_eq!(a, b, "step {step}");
                refused += 1;
                // The refused write left the snapshot as it was.
                if cur.structure.is_some() {
                    assert_structure_is_whole(&cur);
                    same_structure(&cur, &reference);
                }
            }
            (a, b) => panic!("step {step}: one path refuses, the other does not: {a:?} {b:?}"),
        }
        if step % 10 == 0 {
            assert_structure_is_whole(&cur);
        }
    }
    assert_structure_is_whole(&cur);
    same_structure(&cur, &reference);
    assert!(
        fast * 5 > steps,
        "the in-place path ran {fast} of {steps} times"
    );
    assert!(refused > 0, "a refusal was tested");
    if communities > 0 {
        assert!(
            MADE.with(|m| m.get()) > made + 5,
            "projections were made from the last one"
        );
        assert!(
            SHARED.with(|m| m.get()) > shared + 5,
            "the collapsed set of the last projection was shared"
        );
    }
}

#[test]
fn in_place_patches_give_the_answers_of_the_other_path() {
    stream(20, 5, 100);
}

#[test]
fn in_place_patches_without_lifted_edges() {
    stream_with(20, 31, 80, false);
}

#[test]
fn in_place_patches_without_communities() {
    stream(0, 11, 50);
}

#[test]
fn a_container_that_would_be_divided_is_left_to_the_other_path() {
    let mut s = start(20);
    let reference = start(20);
    // A new top-level node: the top level has 40 children, over the threshold.
    let patch = patch_of(json!({"nodes": [{"id": "top", "kind": "fn", "label": "top"}]}));
    let (r, l) = (s.revision, s.layout_version);
    let before = TAKEN.with(|t| t.get());
    let a = patch_snapshot_in_place(&mut s, r, l, &patch).unwrap();
    assert_eq!(TAKEN.with(|t| t.get()), before);
    let b = patch_snapshot_whole(&reference, r, l, &patch).unwrap();
    assert_eq!(
        serde_json::to_string(&a).unwrap(),
        serde_json::to_string(&b).unwrap()
    );
}

#[test]
fn a_patch_taken_back_leaves_the_structure_as_it_was() {
    let mut s = start(20);
    let reference = start(20);
    let patch = patch_of(json!({
        "nodes": [{"id": "z1", "kind": "fn", "label": "z1", "parentId": "p3d0f1"},
                  {"id": "z2", "kind": "fn", "label": "z2", "parentId": "z1"}],
        "edges": [{"id": "ze", "kind": "calls", "source": "z2", "target": "p3d0f1s2", "weight": 3}],
        "changeNodes": [{"id": "p3d0f1s2", "label": "other", "kind": "x"}]
    }));
    assert!(detachable(&s, &patch));
    let omitted = s.omitted_unresolved_edges;
    let source_before = std::sync::Arc::as_ptr(s.source_graph.as_ref().unwrap());
    let done = Detached::take(&mut s)
        .expect("held alone")
        .apply(&patch, 20, omitted)
        .ok()
        .expect("applied");
    let Done {
        source,
        structure,
        mut undo,
        ..
    } = done;
    let mut back = Detached::recover(structure, source, &mut undo);
    back.undo(undo);
    back.attach(&mut s);
    // The very allocation the snapshot held comes back.
    assert_eq!(
        std::sync::Arc::as_ptr(s.source_graph.as_ref().unwrap()),
        source_before
    );
    assert_structure_is_whole(&s);
    same_structure(&s, &reference);
    // And it can be patched again, the same way.
    let (r, l) = (s.revision, s.layout_version);
    let a = patch_snapshot_in_place(&mut s, r, l, &patch).unwrap();
    let b = patch_snapshot_whole(&reference, r, l, &patch).unwrap();
    assert_eq!(
        serde_json::to_string(&a).unwrap(),
        serde_json::to_string(&b).unwrap()
    );
    let view = structured(a.source_graph.as_ref().unwrap(), &a.options).unwrap();
    assert!(view.nodes.iter().any(|n| n.id == "z2"));
}

// ---- The hardening of the review (#474): the gate, the refusals, the cache, the sessions. ----

use super::fast::REFUSE_AFTER_EDIT;
use crate::engine_session::EngineSession;
use arqlet_model::PatchCache;
use std::sync::Arc;

/// What the counts of a structure are when made again from the structure alone (the structure of the other path has none, so
/// this reads one the way `ensure_cache` does).
fn fresh_cache(snapshot: &Snapshot) -> PatchCache {
    let source = (**snapshot.source_graph.as_ref().unwrap()).clone();
    let mut again = import_graph_with(source, 10_000, &snapshot.options).unwrap();
    super::fast::cache_of(&mut again).expect("a structure that can be taken")
}

fn same_cache(a: &PatchCache, b: &PatchCache) {
    assert_eq!(a.children, b.children, "children");
    assert_eq!(a.root_children, b.root_children, "root children");
    assert_eq!(a.degree, b.degree, "degree");
    assert_eq!(a.below, b.below, "below");
    assert_eq!(a.best, b.best, "best");
}

fn json_of(s: &Snapshot) -> String {
    serde_json::to_string(s).unwrap()
}

fn a_write() -> GraphPatch {
    patch_of(json!({
        "nodes": [{"id": "z1", "kind": "fn", "label": "z1", "parentId": "p3d0f1"}],
        "edges": [{"id": "ze", "kind": "calls", "source": "z1", "target": "p3d0f1s2", "weight": 3}],
        "changeNodes": [{"id": "p3d0f1s2", "label": "other", "kind": "x"}]
    }))
}

#[test]
fn a_patch_refused_after_the_edit_leaves_everything_as_it_was() {
    let mut s = start(20);
    let mut reference = start(20);
    let source = Arc::as_ptr(s.source_graph.as_ref().unwrap());
    let structure = Arc::as_ptr(s.structure.as_ref().unwrap());
    let (r, l) = (s.revision, s.layout_version);
    let before = TAKEN.with(|t| t.get());
    REFUSE_AFTER_EDIT.with(|f| f.set(true));
    let refused = patch_snapshot_in_place(&mut s, r, l, &a_write());
    assert!(refused.is_err());
    assert_eq!(TAKEN.with(|t| t.get()), before + 1, "the path was taken");
    // The very allocation of the source is back, with the content it had.
    assert_eq!(Arc::as_ptr(s.source_graph.as_ref().unwrap()), source);
    assert_ne!(Arc::as_ptr(s.structure.as_ref().unwrap()), std::ptr::null());
    let _ = structure;
    assert_structure_is_whole(&s);
    same_structure(&s, &reference);
    // The cache the refused patch made is the counts of the structure as it is.
    let kept = s
        .structure
        .as_ref()
        .unwrap()
        .cache
        .clone()
        .expect("a cache");
    same_cache(&kept, &fresh_cache(&reference));
    // A weak reference taken now still reaches the graph (what a revision key compares), and the patch goes through next time.
    let weak = Arc::downgrade(s.source_graph.as_ref().unwrap());
    assert!(weak.upgrade().is_some());
    drop(weak);
    let a = patch_snapshot_in_place(&mut s, r, l, &a_write()).unwrap();
    let b = patch_snapshot_whole(&reference, r, l, &a_write()).unwrap();
    assert_eq!(json_of(&a), json_of(&b));
}

#[test]
fn the_cache_of_a_stream_and_of_an_undo_is_the_counts_made_again() {
    let mut cur = start(20);
    let mut reference = start(20);
    let mut ids: Vec<String> = cur
        .source_graph
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .map(|n| n.id.clone())
        .collect();
    let mut rng = Rng(7);
    for step in 0..60 {
        let patch = patch_of(write(&mut rng, &mut ids, step));
        let (r, l) = (cur.revision, cur.layout_version);
        let a = patch_snapshot_in_place(&mut cur, r, l, &patch);
        let b = patch_snapshot_whole(&reference, r, l, &patch);
        if let (Ok(a), Ok(b)) = (a, b) {
            cur = a;
            reference = b;
        }
    }
    // One more write that takes the in-place path, so that the last result has a cache.
    let last = patch_of(json!({
        "nodes": [{"id": "zfinal", "kind": "fn", "label": "zfinal", "parentId": "p5d0f0"}],
        "edges": [{"id": "zfinal_e", "kind": "calls", "source": "zfinal", "target": "p5d0f0s1"}]
    }));
    let (r, l) = (cur.revision, cur.layout_version);
    let a = patch_snapshot_in_place(&mut cur, r, l, &last).unwrap();
    let b = patch_snapshot_whole(&reference, r, l, &last).unwrap();
    cur = a;
    reference = b;
    let kept = cur.structure.as_ref().unwrap().cache.clone();
    let kept = kept.expect("the in-place path left a cache");
    same_cache(&kept, &fresh_cache(&reference));
    // After an undo the counts are the ones of the structure before.
    let before_cache = fresh_cache(&reference);
    let patch = a_write();
    let (r, l) = (cur.revision, cur.layout_version);
    let _ = (r, l);
    let omitted = cur.omitted_unresolved_edges;
    if detachable(&cur, &patch) {
        let done = Detached::take(&mut cur)
            .expect("alone")
            .apply(&patch, 20, omitted);
        if let Ok(Done {
            source,
            structure,
            mut undo,
            ..
        }) = done
        {
            let mut back = Detached::recover(structure, source, &mut undo);
            back.undo(undo);
            back.attach(&mut cur);
            same_cache(
                cur.structure.as_ref().unwrap().cache.as_ref().unwrap(),
                &before_cache,
            );
        }
    }
}

#[test]
fn what_other_holders_keep_decides_the_path_and_never_the_answer() {
    let patch = a_write();
    // A plain snapshot takes it.
    let s = start(20);
    assert!(detachable(&s, &patch));
    for hold in ["clone", "weak", "source", "structure"] {
        let mut s = start(20);
        let reference = start(20);
        let (mut copy, mut _weak, mut _arc, mut _structure) = (None, None, None, None);
        match hold {
            "clone" => copy = Some(s.clone()),
            "weak" => _weak = Some(Arc::downgrade(s.source_graph.as_ref().unwrap())),
            "source" => _arc = s.source_graph.clone(),
            _ => _structure = s.structure.clone(),
        }
        let (r, l) = (s.revision, s.layout_version);
        let before = TAKEN.with(|t| t.get());
        let a = patch_snapshot_in_place(&mut s, r, l, &patch).unwrap();
        assert_eq!(
            TAKEN.with(|t| t.get()),
            before,
            "{hold}: left to the other path"
        );
        let b = patch_snapshot_whole(&reference, r, l, &patch).unwrap();
        assert_eq!(json_of(&a), json_of(&b), "{hold}");
        // What the others hold is untouched.
        if let Some(copy) = &copy {
            assert_eq!(json_of(copy), json_of(&reference), "{hold}: the copy");
        }
        assert_eq!(json_of(&s), json_of(&reference), "{hold}: the snapshot");
    }
}

fn session() -> EngineSession {
    let mut s = EngineSession::new();
    let v = s.run_value(&json!({
        "op": "import", "graph": graph(), "limit": 10_000, "scene": false,
        "options": {"communities": 20, "levelOfDetail": {"depth": 1}, "liftEdges": true}
    }));
    assert_eq!(v["ok"], true, "{v}");
    s
}

/// The answer of a session's operation without what only measures (timings).
fn strip(mut v: Value) -> Value {
    fn walk(v: &mut Value) {
        match v {
            Value::Object(map) => {
                map.remove("timings");
                map.remove("phases");
                map.values_mut().for_each(walk);
            }
            Value::Array(list) => list.iter_mut().for_each(walk),
            _ => {}
        }
    }
    walk(&mut v);
    v
}

/// A session that takes the in-place path and a twin that holds a mark before every operation (so the graph is shared and the
/// other path runs) answer alike, whatever the writes: additions, removals, moves, changed edges, toggles, option changes, and
/// (with the query feature) queries between them.
#[test]
fn a_session_answers_like_one_whose_graph_is_shared() {
    let (mut plain, mut marked) = (session(), session());
    let mut ids: Vec<String> = (0..40).map(|p| format!("p{p}")).collect();
    for p in 0..40 {
        for d in 0..2 {
            for f in 0..2 {
                for s in 0..6 {
                    ids.push(format!("p{p}d{d}f{f}s{s}"));
                }
            }
        }
    }
    let mut rng = Rng(23);
    let (mut taken_plain, mut taken_marked) = (0, 0);
    for step in 0..60 {
        let request = match rng.next(12) {
            0 => json!({"op": "patch", "patch": {"removeEdges": [format!("e{}", rng.next(100))]}}),
            1 => {
                let (p, q) = (rng.next(40), rng.next(40));
                json!({"op": "patch", "patch": {"changeNodes": [{"id": format!("p{p}d0f0s1"), "parentId": format!("p{q}d1f1")}]}})
            }
            2 => {
                json!({"op": "patch", "patch": {"changeEdges": [{"id": format!("e{}", rng.next(100)), "target": ids[rng.next(ids.len())].clone()}]}})
            }
            3 => json!({"op": "toggle", "nodeId": format!("p{}", rng.next(40))}),
            4 => json!({"op": "configure", "options": {"liftEdges": step % 2 == 0}}),
            _ => {
                let write = write(&mut rng, &mut ids, step);
                json!({"op": "patch", "patch": write})
            }
        };
        let mut request = request;
        request["scene"] = json!(false);
        let t = TAKEN.with(|t| t.get());
        let a = plain.run_value(&request);
        taken_plain += TAKEN.with(|t| t.get()) - t;
        let m = marked.run_value(&json!({"op": "keep"}));
        assert_eq!(m["ok"], true, "{m}");
        let t = TAKEN.with(|t| t.get());
        let b = marked.run_value(&request);
        taken_marked += TAKEN.with(|t| t.get()) - t;
        assert_eq!(strip(a), strip(b), "step {step}: {request}");
        #[cfg(feature = "query")]
        {
            let ask = json!({"op": "query", "query":
                "MATCH (n:fn)-[r]->(m) RETURN n.id, r.id, m.id ORDER BY r.id LIMIT 50"});
            let (a, b) = (plain.run_value(&ask), marked.run_value(&ask));
            assert_eq!(a["rows"], b["rows"], "step {step}: the query");
            plain.verify_query_index().unwrap();
        }
    }
    assert_eq!(taken_marked, 0, "a shared graph is never edited in place");
    assert!(
        taken_plain > 5,
        "the plain session took the path {taken_plain} times"
    );
    let (a, b) = (
        plain.run_value(&json!({"op": "export"})),
        marked.run_value(&json!({"op": "export"})),
    );
    assert_eq!(strip(a), strip(b));
}

/// After a query the path is still taken, the index is carried (not built again), and its answers are those of a fresh one.
#[cfg(feature = "query")]
#[test]
fn a_session_that_queried_still_patches_in_place_and_carries_its_index() {
    let mut s = session();
    let ask = json!({"op": "query", "query":
        "MATCH (n:fn)-[r]->(m) RETURN n.id, r.id, m.id ORDER BY r.id"});
    assert_eq!(s.run_value(&ask)["ok"], true);
    let built = s.query_index_stats().builds;
    let mut ids: Vec<String> = Vec::new();
    for p in 0..40 {
        ids.push(format!("p{p}d0f0s1"));
    }
    let mut rng = Rng(5);
    let mut taken = 0;
    for step in 0..20 {
        let write = write(&mut rng, &mut ids, step);
        let t = TAKEN.with(|t| t.get());
        let _ = s.run_value(&json!({"op": "patch", "patch": write, "scene": false}));
        taken += TAKEN.with(|t| t.get()) - t;
        let carried = s.run_value(&ask);
        s.verify_query_index().unwrap();
        // A session that imports the graph as it is now answers the same.
        let exported = s.run_value(&json!({"op": "export"}));
        let mut graph = exported["snapshot"]["sourceGraph"].clone();
        if graph.is_null() {
            graph = exported["snapshot"]["graph"].clone();
        }
        let mut twin = EngineSession::new();
        let imported = twin.run_value(
            &json!({"op": "import", "graph": {"nodes": graph["nodes"], "edges": graph["edges"]},
            "limit": 10_000, "scene": false,
            "options": {"communities": 20, "levelOfDetail": {"depth": 1}, "liftEdges": true}}),
        );
        assert_eq!(imported["ok"], true, "{imported}");
        let fresh = twin.run_value(&ask);
        assert_eq!(fresh["rows"], carried["rows"], "step {step}: {fresh}");
    }
    assert!(taken > 5, "the path was taken {taken} times after a query");
    let stats = s.query_index_stats();
    assert_eq!(stats.builds, built, "the index was built once");
    assert!(stats.carried >= taken, "{stats:?}");
}

/// #344 item 7: a session configured with `index` that has queried still patches in place (the query store holds no extra
/// strong reference to the source graph), answers as its unconfigured twin, and keeps its property index across the patches.
#[cfg(feature = "query")]
#[test]
fn a_configured_index_does_not_stop_the_in_place_patch() {
    let (mut conf, mut lazy) = (session(), session());
    let loc: serde_json::Map<String, serde_json::Value> = (0..40)
        .map(|p| (format!("p{p}d0f0s1"), json!({"loc": p % 7})))
        .collect();
    for s in [&mut conf, &mut lazy] {
        assert_eq!(
            s.run_value(&json!({"op": "payload", "set": {"nodes": loc}}))["ok"],
            true
        );
    }
    let built = conf.run_value(&json!({"op": "index", "keys": ["loc"]}));
    assert_eq!(built["built"], json!(["loc"]), "{built}");
    let ask = json!({"op": "query", "plan": true, "query":
        "MATCH (n) WHERE n.loc >= 3 RETURN n.id, n.loc ORDER BY n.loc DESC, n.id LIMIT 20"});
    assert_eq!(conf.run_value(&ask), lazy.run_value(&ask));
    let builds = conf.query_index_stats().builds;
    let mut ids: Vec<String> = (0..40).map(|p| format!("p{p}d0f0s1")).collect();
    let mut rng = Rng(11);
    let (mut taken_conf, mut taken_lazy) = (0, 0);
    for step in 0..20 {
        let write = write(&mut rng, &mut ids, step);
        let request = json!({"op": "patch", "patch": write, "scene": false});
        let t = TAKEN.with(|t| t.get());
        let a = conf.run_value(&request);
        taken_conf += TAKEN.with(|t| t.get()) - t;
        let t = TAKEN.with(|t| t.get());
        let b = lazy.run_value(&request);
        taken_lazy += TAKEN.with(|t| t.get()) - t;
        assert_eq!(strip(a), strip(b), "step {step}");
        assert_eq!(conf.run_value(&ask), lazy.run_value(&ask), "step {step}");
        conf.verify_query_index().unwrap();
    }
    assert!(
        taken_conf >= 3,
        "the configured session took the path {taken_conf} times"
    );
    assert_eq!(taken_conf, taken_lazy, "as often as the unconfigured twin");
    assert_eq!(
        conf.query_index_stats().builds,
        builds,
        "the store was carried, not built again"
    );
}

/// A refused patch leaves the session's query index, and the key the host recorded for its graph, as they were.
#[test]
fn a_refused_patch_keeps_the_query_index_and_the_revision_key() {
    let mut s = session();
    let key = s.run_value(&json!({"op": "revisionKey", "set": "k1"}));
    assert_eq!(key["revisionKey"], "k1");
    #[cfg(feature = "query")]
    {
        let ask = json!({"op": "query", "query": "MATCH (n) RETURN count(*)"});
        assert_eq!(s.run_value(&ask)["ok"], true);
    }
    // A write the graph refuses (a node under a parent that is not there), once alone and once after another that passes.
    let refused = json!({"op": "patch", "scene": false, "patch": {"nodes": [
        {"id": "ghost", "kind": "fn", "label": "g", "parentId": "nowhere"}]}});
    let before = s.run_value(&json!({"op": "export"}));
    let r = s.run_value(&refused);
    let after = s.run_value(&json!({"op": "export"}));
    if r["ok"] == false {
        assert_eq!(strip(before), strip(after));
    }
    let held = s.run_value(&json!({"op": "revisionKey"}));
    assert_eq!(
        held["revisionKey"], "k1",
        "the key is held for the same graph"
    );
    // A diff by the key still works.
    let d = s.run_value(&json!({"op": "diff", "revisionKey": "k1", "scene": false}));
    assert_eq!(d["ok"], true, "{d}");
    // A write that passes changes the graph: the key no longer names it.
    let ok = s.run_value(&json!({"op": "patch", "scene": false, "patch": {"nodes": [
        {"id": "fresh1", "kind": "fn", "label": "f", "parentId": "p1d0f0"}]}}));
    assert_eq!(ok["ok"], true, "{ok}");
    assert!(s.run_value(&json!({"op": "revisionKey"}))["revisionKey"].is_null());
    #[cfg(feature = "query")]
    s.verify_query_index().unwrap();
}

/// A refusal after the edit, in a session that holds a revision key and has a warm query index: the key, the index and the
/// graph are as they were, and the next write goes through in place.
#[test]
fn a_session_refusal_after_the_edit_keeps_the_key_and_the_warm_index() {
    let mut s = session();
    assert_eq!(
        s.run_value(&json!({"op": "revisionKey", "set": "k1"}))["revisionKey"],
        "k1"
    );
    #[cfg(feature = "query")]
    let ask = json!({"op": "query", "query": "MATCH (n:fn) RETURN count(*)"});
    #[cfg(feature = "query")]
    {
        assert_eq!(s.run_value(&ask)["ok"], true);
    }
    let before = strip(s.run_value(&json!({"op": "export"})));
    let write = json!({"op": "patch", "scene": false, "patch": {
        "nodes": [{"id": "r1", "kind": "fn", "label": "r1", "parentId": "p3d0f1"}],
        "edges": [{"id": "re", "kind": "calls", "source": "r1", "target": "p3d0f1s2"}]}});
    let taken = TAKEN.with(|t| t.get());
    REFUSE_AFTER_EDIT.with(|f| f.set(true));
    let refused = s.run_value(&write);
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(TAKEN.with(|t| t.get()), taken + 1, "refused after the edit");
    assert_eq!(strip(s.run_value(&json!({"op": "export"}))), before);
    // (Checked first: the `revisionKey` operation is no read, and drops the query store.)
    #[cfg(feature = "query")]
    assert!(s.query_index_kept(), "the warm index survived the refusal");
    assert_eq!(
        s.run_value(&json!({"op": "revisionKey"}))["revisionKey"],
        "k1"
    );
    #[cfg(feature = "query")]
    {
        assert_eq!(s.run_value(&ask)["ok"], true);
        let builds = s.query_index_stats().builds;
        // The same write goes through now, the index follows it.
        let ok = s.run_value(&write);
        assert_eq!(ok["ok"], true, "{ok}");
        assert_eq!(s.run_value(&ask)["ok"], true);
        assert_eq!(s.query_index_stats().builds, builds);
        s.verify_query_index().unwrap();
    }
}

/// A write that only changes nodes (the same counts) leaves the graph the key was recorded for: the key is dropped.
#[test]
fn a_key_is_dropped_after_an_in_place_write_that_keeps_the_counts() {
    let mut s = session();
    assert_eq!(
        s.run_value(&json!({"op": "revisionKey", "set": "k1"}))["revisionKey"],
        "k1"
    );
    let r = s.run_value(&json!({"op": "patch", "scene": false,
        "patch": {"changeNodes": [{"id": "p1d0f0s1", "kind": "other", "label": "changed"}]}}));
    assert_eq!(r["ok"], true, "{r}");
    assert!(
        s.run_value(&json!({"op": "revisionKey"}))["revisionKey"].is_null(),
        "the graph is another one now"
    );
}

/// A change of the communities or of the depth between two in-place writes gives the answers of the other path.
#[test]
fn a_changed_configuration_between_in_place_writes_gives_the_old_answer() {
    let (mut plain, mut marked) = (session(), session());
    let mut ids: Vec<String> = Vec::new();
    for p in 0..40 {
        ids.push(format!("p{p}d0f0s1"));
        ids.push(format!("p{p}d1f1s4"));
    }
    let mut rng = Rng(77);
    let steps = [
        None,
        Some(json!({"communities": 10})),
        None,
        Some(json!({"levelOfDetail": {"depth": 2}})),
        None,
        Some(json!({"communities": 20, "levelOfDetail": {"depth": 1}})),
        None,
    ];
    let mut taken = 0;
    for (i, change) in steps.iter().enumerate() {
        if let Some(options) = change {
            let request = json!({"op": "configure", "options": options, "scene": false});
            let a = plain.run_value(&request);
            marked.run_value(&json!({"op": "keep"}));
            let b = marked.run_value(&request);
            assert_eq!(strip(a), strip(b), "configure {i}");
        }
        for k in 0..2 {
            let write = write(&mut rng, &mut ids, i * 10 + k);
            let request = json!({"op": "patch", "scene": false, "patch": write});
            let t = TAKEN.with(|t| t.get());
            let a = plain.run_value(&request);
            taken += TAKEN.with(|t| t.get()) - t;
            marked.run_value(&json!({"op": "keep"}));
            let b = marked.run_value(&request);
            assert_eq!(strip(a), strip(b), "step {i}.{k}");
        }
    }
    assert!(taken > 0, "the in-place path ran");
    assert_eq!(
        strip(plain.run_value(&json!({"op": "export"}))),
        strip(marked.run_value(&json!({"op": "export"})))
    );
}

/// #580: the degrees a copy patch keeps with its structure are the edges at each source node by weight, as one pass over every
/// edge counts them (a self-loop once).
fn assert_derived_degrees(s: &Snapshot, step: usize) {
    let source = s.source_graph.as_ref().unwrap();
    let kept = s.structure.as_ref().expect("a structure");
    // The whole path (a patch the incremental one declines) keeps none.
    let Some(cache) = kept.cache.as_ref().filter(|c| !c.degree.is_empty()) else {
        return;
    };
    let mut degree = vec![0u64; source.nodes.len()];
    for (e, &(a, b)) in kept.index.ends.iter().enumerate() {
        let (Some(a), Some(b)) = (a, b) else { continue };
        let w = source.edges[e].count() as u64;
        degree[a] += w;
        if b != a {
            degree[b] += w;
        }
    }
    assert_eq!(cache.degree, degree, "step {step}: the degrees");
}

/// #580: consecutive patches beside the published revision (the `copy` path) derive each projection from the one the last
/// kept, and answer as the whole-graph path does, for any kind of write (removals, moves and refusals fall back).
fn copy_stream(communities: usize, seed: u64, steps: usize) {
    let mut cur = start_with(communities, true);
    let mut reference = start_with(communities, true);
    let mut ids: Vec<String> = cur
        .source_graph
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .map(|n| n.id.clone())
        .collect();
    let mut rng = Rng(seed);
    let made = MADE.with(|m| m.get());
    let derived = DERIVED.with(|d| d.get());
    for step in 0..steps {
        let patch = patch_of(write(&mut rng, &mut ids, step));
        let (r, l) = (cur.revision, cur.layout_version);
        match (
            super::patch_snapshot(&cur, r, l, &patch),
            patch_snapshot_whole(&reference, r, l, &patch),
        ) {
            (Ok(a), Ok(b)) => {
                assert_eq!(
                    serde_json::to_string(&a).unwrap(),
                    serde_json::to_string(&b).unwrap(),
                    "step {step}: the answers differ"
                );
                if communities > 0 {
                    assert_derived_degrees(&a, step);
                }
                cur = a;
                reference = b;
            }
            (Err(a), Err(b)) => assert_eq!(a, b, "step {step}"),
            (a, b) => panic!("step {step}: one path refuses, the other does not: {a:?} {b:?}"),
        }
    }
    if communities > 0 {
        assert!(
            DERIVED.with(|d| d.get()) > derived + 5,
            "copy patches derived the degrees from the base's"
        );
    }
    // With communities the view is rebuilt (not the plain case): equal answers are all that is checked.
    if communities == 0 {
        assert!(
            MADE.with(|m| m.get()) > made + 5,
            "copy patches derived projections from the last one"
        );
    }
}

#[test]
fn copy_patches_give_the_answers_of_the_whole_path() {
    copy_stream(0, 7, 100);
    copy_stream(0, 8, 100);
    copy_stream(20, 11, 60);
}

type Between = fn(&Snapshot) -> Result<Snapshot, String>;

fn to_json(s: &Snapshot) -> String {
    serde_json::to_string(s).unwrap()
}

/// #580: a view operation between copy patches (it gives a new layout version, or other collapsed ids, or other options)
/// does not let a later patch continue a projection that is not its own: the answers stay those of the whole path.
fn copy_stream_between(between: Between, seed: u64) {
    let mut cur = start_with(20, true);
    let mut reference = start_with(20, true);
    let mut ids: Vec<String> = cur
        .source_graph
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .map(|n| n.id.clone())
        .collect();
    let mut rng = Rng(seed);
    let mut applied = 0;
    for step in 0..60 {
        if step % 15 == 7 {
            let (a, b) = (between(&cur), between(&reference));
            assert_eq!(a.is_ok(), b.is_ok(), "step {step}: the view operation");
            if let (Ok(a), Ok(b)) = (a, b) {
                assert_eq!(to_json(&a), to_json(&b), "step {step}: the view operation");
                (cur, reference) = (a, b);
                applied += 1;
            }
        }
        let patch = patch_of(write(&mut rng, &mut ids, step));
        let (r, l) = (cur.revision, cur.layout_version);
        match (
            super::patch_snapshot(&cur, r, l, &patch),
            patch_snapshot_whole(&reference, r, l, &patch),
        ) {
            (Ok(a), Ok(b)) => {
                assert_eq!(to_json(&a), to_json(&b), "step {step}: the answers differ");
                (cur, reference) = (a, b);
            }
            (Err(a), Err(b)) => assert_eq!(a, b, "step {step}"),
            (a, b) => panic!("step {step}: one path refuses, the other does not: {a:?} {b:?}"),
        }
    }
    assert!(applied >= 3, "the view operation ran {applied} times");
}

fn toggle(s: &Snapshot) -> Result<Snapshot, String> {
    crate::toggle_container(s, s.revision, s.layout_version, "p3")
}

fn filter(s: &Snapshot) -> Result<Snapshot, String> {
    let hide = Hidden {
        node_kinds: vec!["dir".into()],
        ..Default::default()
    };
    crate::filter::filter_view(s, s.revision, s.layout_version, hide)
}

fn configure(s: &Snapshot) -> Result<Snapshot, String> {
    let lift = s.revision % 2 == 0;
    crate::configure_snapshot(s, s.revision, s.layout_version, &json!({"liftEdges": lift}))
}

#[test]
fn copy_patches_after_a_toggle_a_filter_or_a_configure() {
    copy_stream_between(toggle, 21);
    copy_stream_between(filter, 22);
    copy_stream_between(configure, 23);
}

/// #580: two different patches from one snapshot (the stored projection is read by both and written by neither), then one more
/// patch from each result, answer as the whole path does.
#[test]
fn copy_patches_branching_from_one_snapshot() {
    for communities in [0, 20] {
        let mut cur = start_with(communities, true);
        let mut ids: Vec<String> = cur
            .source_graph
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .map(|n| n.id.clone())
            .collect();
        let mut rng = Rng(40 + communities as u64);
        let mut step = 0;
        for round in 0..12 {
            let reference = cur.clone();
            let mut branches = Vec::new();
            for _ in 0..2 {
                let mut own = ids.clone();
                let first = patch_of(write(&mut rng, &mut own, step));
                step += 1;
                let (r, l) = (cur.revision, cur.layout_version);
                let (a, b) = (
                    super::patch_snapshot(&cur, r, l, &first),
                    patch_snapshot_whole(&reference, r, l, &first),
                );
                match (a, b) {
                    (Ok(a), Ok(b)) => {
                        assert_eq!(to_json(&a), to_json(&b), "round {round}: first patch");
                        let second = patch_of(write(&mut rng, &mut own, step));
                        step += 1;
                        let (r, l) = (a.revision, a.layout_version);
                        match (
                            super::patch_snapshot(&a, r, l, &second),
                            patch_snapshot_whole(&b, r, l, &second),
                        ) {
                            (Ok(c), Ok(d)) => {
                                assert_eq!(to_json(&c), to_json(&d), "round {round}: second patch");
                            }
                            (Err(x), Err(y)) => assert_eq!(x, y, "round {round}"),
                            (x, y) => panic!("round {round}: {x:?} {y:?}"),
                        }
                        branches.push((a, own));
                    }
                    (Err(x), Err(y)) => assert_eq!(x, y, "round {round}"),
                    (x, y) => panic!("round {round}: {x:?} {y:?}"),
                }
            }
            // Go on from the first branch.
            if let Some((next, own)) = branches.into_iter().next() {
                cur = next;
                ids = own;
            }
        }
    }
}

// ---- Removals in place (#1046): order-preserving, the places renumbered where the lists stand. ----

/// The ids of the source's nodes and edges now.
fn ids_now(s: &Snapshot) -> (Vec<String>, Vec<String>) {
    let g = s.source_graph.as_ref().unwrap();
    (
        g.nodes.iter().map(|n| n.id.clone()).collect(),
        g.edges.iter().map(|e| e.id.clone()).collect(),
    )
}

/// What the structure and the cache of `s` must be: the structure of its source made anew, the counts made again, and the id
/// lookups of the nodes and edges finding every id at its place (and no id that went).
fn assert_whole_and_counted(s: &Snapshot, gone_nodes: &[String], gone_edges: &[String]) {
    assert_structure_is_whole(s);
    let kept = s
        .structure
        .as_ref()
        .unwrap()
        .cache
        .clone()
        .expect("a cache");
    same_cache(&kept, &fresh_cache(s));
    let g = s.source_graph.as_ref().unwrap();
    let table = kept.edge_table.as_ref().expect("an edge table");
    for (p, e) in g.edges.iter().enumerate() {
        assert_eq!(table.get(&e.id, |q| g.edges[q].id.as_str()), Some(p));
    }
    for id in gone_edges {
        assert_eq!(table.get(id, |q| g.edges[q].id.as_str()), None, "{id}");
    }
    let index = &s.structure.as_ref().unwrap().index;
    for id in gone_nodes {
        assert_eq!(index.node.get(id), None, "{id}");
    }
}

/// A stream of removals and writes through `stage_in_place`: after each one the source graph is the one the copying path makes,
/// the structure and the counts are those of a source made anew, and the removals that were taken in place are many.
fn removal_stream(communities: usize, seed: u64, steps: usize, expect_taken: bool) {
    let mut cur = start(communities);
    let mut reference = start(communities);
    let mut rng = Rng(seed);
    let before = TAKEN.with(|t| t.get());
    let mut taken_removals = 0;
    let mut left_communal = 0;
    let mut added = 0;
    for step in 0..steps {
        let (nodes, edges) = ids_now(&cur);
        let pick = |rng: &mut Rng, list: &[String]| list[rng.next(list.len())].clone();
        let patch = match rng.next(8) {
            0 | 1 => {
                // A write: new leaves and edges (some of the ids it names may be gone: refused, then it is skipped).
                let mut ids = nodes.clone();
                let mut w = write(&mut rng, &mut ids, step);
                w["changeNodes"] = json!([]);
                added += 1;
                patch_of(w)
            }
            2 | 3 => {
                patch_of(json!({"removeEdges": [pick(&mut rng, &edges), pick(&mut rng, &edges)]}))
            }
            4 | 5 => {
                // Leaves (symbols) and edges together.
                let leaf = nodes
                    .iter()
                    .filter(|n| n.contains('s') && n.starts_with('p'))
                    .cloned()
                    .collect::<Vec<_>>();
                if leaf.is_empty() {
                    continue;
                }
                patch_of(
                    json!({"removeNodes": [pick(&mut rng, &leaf), pick(&mut rng, &leaf)],
                    "removeEdges": [pick(&mut rng, &edges)]}),
                )
            }
            6 => {
                // A subtree: a file, a directory, or a package; and one of its symbols as well.
                let tops = nodes
                    .iter()
                    .filter(|n| !n.contains('s') || !n.starts_with('p'))
                    .cloned()
                    .collect::<Vec<_>>();
                if tops.is_empty() {
                    continue;
                }
                patch_of(json!({"removeNodes": [pick(&mut rng, &tops)]}))
            }
            _ => {
                // Ids that are not there: refused (the copying path says why), nothing changes.
                patch_of(json!({"removeNodes": ["nobody"]}))
            }
        };
        let removing = !patch.remove_nodes.is_empty() || !patch.remove_edges.is_empty();
        let (r, l) = (reference.revision, reference.layout_version);
        let theirs = patch_snapshot_whole(&reference, r, l, &patch);
        let taken_before = TAKEN.with(|t| t.get());
        // Communities in the view (they are made again by a removal that touches them: the copying path's).
        let communal = cur.structure.as_ref().is_some_and(|k| {
            k.view.nodes.len() > cur.source_graph.as_ref().map_or(0, |g| g.nodes.len())
        });
        let staged = super::stage_in_place(&mut cur, &patch);
        let did = TAKEN.with(|t| t.get()) > taken_before;
        assert_eq!(staged.is_some(), did);
        if communal && removing {
            assert!(!did, "step {step}: a view with communities: {patch:?}");
            left_communal += 1;
        }
        match (staged, theirs) {
            (Some((staged, gone)), Ok(theirs)) => {
                // The same graph, the same ids named in the answer.
                assert_eq!(
                    serde_json::to_string(&**cur.source_graph.as_ref().unwrap()).unwrap(),
                    serde_json::to_string(&**theirs.source_graph.as_ref().unwrap()).unwrap(),
                    "step {step}: {patch:?}"
                );
                assert_eq!(staged.removed.len(), gone.nodes.len());
                assert_eq!(staged.edges_dropped.len(), gone.edges.len());
                assert!(gone.nodes.windows(2).all(|w| w[0] < w[1]));
                assert!(gone.edges.windows(2).all(|w| w[0] < w[1]));
                let removed: Vec<String> = staged.removed.iter().cloned().collect();
                assert_whole_and_counted(&cur, &removed, &staged.edges_dropped);
                reference = theirs;
                if removing {
                    taken_removals += 1;
                }
            }
            (None, Ok(theirs)) => {
                // Left to the copying path: both continue from its result (a patch the in-place path does not take).
                assert!(
                    !removing || !expect_taken || patch.remove_nodes.is_empty(),
                    "step {step}: a removal that the structure allows was not taken: {patch:?}"
                );
                reference = theirs;
                // The session's snapshot follows the copying path: made anew for the next step.
                let source = (**reference.source_graph.as_ref().unwrap()).clone();
                cur = import_graph_with(source, 10_000, &reference.options).unwrap();
            }
            (None, Err(_)) => {}
            (Some(_), Err(e)) => {
                panic!("step {step}: in place took what the copying path refuses: {e}")
            }
        }
    }
    let taken = TAKEN.with(|t| t.get()) - before;
    assert!(added > 0);
    if expect_taken {
        assert!(
            taken_removals >= steps / 5,
            "removals in place: {taken_removals} of {steps}"
        );
    } else {
        assert!(
            left_communal >= 3,
            "removals left to the copying path: {left_communal}"
        );
    }
    assert!(taken >= taken_removals);
}

#[test]
fn removals_in_place_leave_the_structure_of_a_new_one_flat() {
    for seed in 1..=6 {
        removal_stream(0, seed, 60, true);
    }
}

#[test]
fn removals_in_place_leave_the_structure_of_a_new_one_where_no_container_is_divided() {
    // 40 packages at the top: within 40, so no community is made and the view is the source.
    for seed in 1..=4 {
        removal_stream(40, seed, 60, true);
    }
}

#[test]
fn removals_are_left_to_the_copying_path_where_communities_are_made() {
    // 40 packages over a threshold of 20: the top level is divided, so the view has communities.
    for seed in 1..=2 {
        removal_stream(20, seed, 30, false);
    }
}
