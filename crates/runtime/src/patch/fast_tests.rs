//! #249: the in-place path against the other one, on random streams of writes, and the undo log.
use super::fast::{detachable, Detached, Done, TAKEN};
use super::incremental::tests::{assert_node_lookups, assert_structure_is_whole};
use super::project_delta::MADE;
use super::{patch_snapshot_in_place, patch_snapshot_whole};
use crate::{import_graph_with, structured};
use arqlet_model::{GraphPatch, LayoutOptions, Snapshot};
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

fn options(communities: usize) -> LayoutOptions {
    serde_json::from_value(
        json!({"communities": communities, "levelOfDetail": {"depth": 1}, "liftEdges": true}),
    )
    .unwrap()
}

fn start(communities: usize) -> Snapshot {
    import_graph_with(
        serde_json::from_value(graph()).unwrap(),
        10_000,
        &options(communities),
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
    let mut cur = start(communities);
    let mut reference = start(communities);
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
        fast * 3 > steps,
        "the in-place path ran {fast} of {steps} times"
    );
    assert!(refused > 0, "a refusal was tested");
    if communities > 0 {
        assert!(
            MADE.with(|m| m.get()) > made + 5,
            "projections were made from the last one"
        );
    }
}

#[test]
fn in_place_patches_give_the_answers_of_the_other_path() {
    stream(20, 5, 100);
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
