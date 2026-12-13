//! (ADR 0048, stage 2, PR 2) The index of the query layer is generic over `GraphRead`; built over a `CompactGraph` it must be the
//! one built over the flat lists, and answer every read alike. The flat form is the oracle. `ModelStore` (the `GraphStore`) over a
//! compact graph runs the oracle cases in `fixtures.rs` (PR 3).
use arqlet_model::compact::CompactGraph;
use arqlet_model::{Graph, GraphPatch};
use arqlet_query_model::{ModelIndex, Payload};
use serde_json::{json, Value};

/// Unresolved ends, dangling parents, self-loops, parallel edges, duplicate node and edge ids, `Some(0)` weights, a parent cycle,
/// an empty id, several kinds.
fn awkward() -> Value {
    json!({"nodes": [
        {"id": "s::m:aaaaaaaaaaaaaaaa", "kind": "mod", "label": "a"},
        {"id": "s::f:aaaaaaaaaaaaaaaa/b", "kind": "fn", "label": "b", "parentId": "s::m:aaaaaaaaaaaaaaaa"},
        {"id": "c", "kind": "fn", "label": "c", "parentId": "ghost"},
        {"id": "d", "kind": "type", "label": "d", "parentId": "d"},
        {"id": "s::m:aaaaaaaaaaaaaaaa", "kind": "const", "label": "second a", "parentId": "s::f:aaaaaaaaaaaaaaaa/b"},
        {"id": "x", "kind": "fn", "label": "x", "parentId": "y"},
        {"id": "y", "kind": "fn", "label": "y", "parentId": "x"},
        {"id": "", "kind": "mod", "label": "empty id"}],
     "edges": [
        {"id": "s::e:0", "kind": "calls", "source": "s::m:aaaaaaaaaaaaaaaa", "target": "s::f:aaaaaaaaaaaaaaaa/b"},
        {"id": "s::e:1", "kind": "calls", "source": "c", "target": "c", "weight": 0},
        {"id": "s::e:2", "kind": "uses", "source": "c", "target": "d", "weight": 3},
        {"id": "s::e:2", "kind": "uses", "source": "c", "target": "d"},
        {"id": "e4", "kind": "calls", "source": "ghost", "target": "c"},
        {"id": "e5", "kind": "calls", "source": "c"},
        {"id": "e6", "kind": "calls", "source": "c", "target": "ghost2"},
        {"id": "e7", "kind": "calls", "source": "ghost", "target": "ghost"},
        {"id": "e8", "kind": "uses", "source": "", "target": ""},
        {"id": "e9", "kind": "uses", "source": "x", "target": "y"},
        {"id": "e10", "kind": "uses", "source": "y", "target": "x"}]})
}

fn compact(g: &Graph) -> CompactGraph {
    CompactGraph::build(&g.nodes, &g.edges).unwrap()
}

fn payload() -> Payload {
    Payload::from_json(&json!({
        "nodes": {"c": {"rank": 1}, "nope": {"rank": 2}},
        "edges": {"e9": {"w": 1}, "e5": {"w": 2}, "zz": {}}}))
    .unwrap()
}

#[test]
fn the_index_over_a_compact_graph_is_the_one_over_the_flat_graph() {
    let flat: Graph = serde_json::from_value(awkward()).unwrap();
    let c = compact(&flat);
    let (a, b) = (ModelIndex::new(&flat), ModelIndex::new(&c));
    assert!(a.has_repeated_node_id() && b.has_repeated_node_id());
    assert!(a.fits(&flat) && b.fits(&c) && !b.fits(&flat));
    // The structure (edges, unresolved, labels, rows, lookups) is the same, checked from both sides.
    a.equivalent(&b, &flat).unwrap();
    b.equivalent(&a, &c).unwrap();
    assert!(!a.unresolved_edges().is_empty());
    assert_eq!(a.unresolved_edges(), b.unresolved_edges());
    for label in ["mod", "fn", "type", "const", "none"] {
        assert_eq!(a.nodes_labelled(label), b.nodes_labelled(label), "{label}");
    }
    let mut ids: Vec<String> = flat.nodes.iter().map(|n| n.id.clone()).collect();
    ids.extend(flat.edges.iter().map(|e| e.id.clone()));
    ids.push("no such id".into());
    for id in &ids {
        assert_eq!(a.node_position(&flat, id), b.node_position(&c, id), "{id}");
        assert_eq!(a.has_edge(&flat, id), b.has_edge(&c, id), "{id}");
        assert_eq!(a.resolved_edge(&flat, id), b.resolved_edge(&c, id), "{id}");
    }
    for n in 0..flat.nodes.len() as u32 {
        assert_eq!(
            a.edges_out(n).collect::<Vec<_>>(),
            b.edges_out(n).collect::<Vec<_>>()
        );
        assert_eq!(
            a.edges_in(n).collect::<Vec<_>>(),
            b.edges_in(n).collect::<Vec<_>>()
        );
    }
    let p = payload();
    let ignored = a.ignored_payload(&flat, &p);
    assert!(
        ignored > 0,
        "the fixture has payload entries that name nothing"
    );
    assert_eq!(ignored, b.ignored_payload(&c, &p));
}

// ---- (ADR 0048, stage 2, PR 3 part b) the index of an `indexed()` graph reads the columns -------------------------------------

mod common;
use common::Counting;

fn tidy() -> Value {
    json!({"nodes": [
        {"id": "a", "kind": "mod", "label": "a"},
        {"id": "b", "kind": "fn", "label": "b", "parentId": "a"},
        {"id": "c", "kind": "fn", "label": "c", "parentId": "a"},
        {"id": "d", "kind": "type", "label": "d"},
        {"id": "e", "kind": "fn", "label": "e"},
        {"id": "f", "kind": "fn", "label": "f"}],
     "edges": [
        {"id": "e0", "kind": "calls", "source": "a", "target": "b"},
        {"id": "e1", "kind": "calls", "source": "b", "target": "c"},
        {"id": "e2", "kind": "uses", "source": "c", "target": "d"},
        {"id": "e3", "kind": "uses", "source": "d", "target": "e"},
        {"id": "e4", "kind": "calls", "source": "e", "target": "f"},
        {"id": "e5", "kind": "calls", "source": "ghost", "target": "a"},
        {"id": "e6", "kind": "calls", "source": "b", "target": "f"},
        {"id": "e7", "kind": "calls", "source": "c", "target": "c"},
        {"id": "e8", "kind": "calls", "source": "c"}]})
}

#[test]
fn an_indexed_graph_builds_its_index_without_decoding_a_node_or_an_edge() {
    let flat: Graph = serde_json::from_value(tidy()).unwrap();
    let c = compact(&flat);
    let columns = Counting::new(&c, true);
    let by_columns = ModelIndex::new(&columns);
    assert_eq!(columns.decodes.get(), 0, "the columns were not enough");
    // The control: the same data, `indexed()` false, goes through `node` and `edge`.
    let tables = Counting::new(&c, false);
    let by_tables = ModelIndex::new(&tables);
    assert!(tables.decodes.get() > 0);
    let want = ModelIndex::new(&flat);
    want.equivalent(&by_columns, &flat).unwrap();
    by_columns.equivalent(&want, &c).unwrap();
    by_tables.equivalent(&by_columns, &c).unwrap();
    assert_eq!(by_columns.unresolved_edges(), &[5, 8]);
    // A repeated node id: the column gives the first node, the index the last, so it reads through the edge, and still agrees.
    let dup: Graph = serde_json::from_value(awkward()).unwrap();
    let dc = compact(&dup);
    ModelIndex::new(&dup)
        .equivalent(&ModelIndex::new(&Counting::new(&dc, true)), &dup)
        .unwrap();
}

#[test]
fn an_indexed_graph_carries_its_index_over_every_kind_of_patch_without_decoding() {
    let patch: GraphPatch = serde_json::from_value(json!({
        "changeNodes": [{"id": "c", "kind": "type"}],
        "changeEdges": [{"id": "e1", "target": "d"}],
        "removeNodes": ["f"],
        "removeEdges": ["e4", "e6"],
        "nodes": [{"id": "g", "kind": "fn", "label": "g", "parentId": "a"}],
        "edges": [
            {"id": "e9", "kind": "calls", "source": "g", "target": "a"},
            {"id": "e10", "kind": "calls", "source": "g", "target": "ghost"}]}))
    .unwrap();
    // What the patch makes, written out.
    let mut value = tidy();
    value["nodes"].as_array_mut().unwrap().remove(5);
    value["nodes"][2]["kind"] = json!("type");
    value["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "g", "kind": "fn", "label": "g", "parentId": "a"}));
    value["edges"]
        .as_array_mut()
        .unwrap()
        .retain(|e| e["id"] != "e4" && e["id"] != "e6");
    value["edges"][1]["target"] = json!("d");
    value["edges"].as_array_mut().unwrap().extend([
        json!({"id": "e9", "kind": "calls", "source": "g", "target": "a"}),
        json!({"id": "e10", "kind": "calls", "source": "g", "target": "ghost"}),
    ]);
    let old: Graph = serde_json::from_value(tidy()).unwrap();
    let new: Graph = serde_json::from_value(value).unwrap();
    let (old_c, new_c) = (compact(&old), compact(&new));

    let (old_x, new_x) = (Counting::new(&old_c, true), Counting::new(&new_c, true));
    let mut index = ModelIndex::new(&old_x);
    let mut flat = ModelIndex::new(&old);
    let (a, b) = (
        index.apply_patch(&old_x, &new_x, &patch),
        flat.apply_patch(&old, &new, &patch),
    );
    assert!(a.is_ok(), "{a:?}");
    assert_eq!(a, b);
    assert_eq!(old_x.decodes.get() + new_x.decodes.get(), 0);
    ModelIndex::new(&new).equivalent(&index, &new).unwrap();
    flat.equivalent(&index, &new).unwrap();
    index.equivalent(&ModelIndex::new(&new_c), &new_c).unwrap();

    // Only what is added (`apply_appended`), and the control of the table path.
    let added: GraphPatch = serde_json::from_value(json!({
        "nodes": [{"id": "g", "kind": "fn", "label": "g"}],
        "edges": [{"id": "e9", "kind": "calls", "source": "g", "target": "a"}]}))
    .unwrap();
    let mut grown = tidy();
    grown["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "g", "kind": "fn", "label": "g"}));
    grown["edges"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "e9", "kind": "calls", "source": "g", "target": "a"}));
    let grown: Graph = serde_json::from_value(grown).unwrap();
    let grown_c = compact(&grown);
    let g_x = Counting::new(&grown_c, true);
    let mut index = ModelIndex::new(&Counting::new(&old_c, true));
    index.apply_appended(&g_x, &added).unwrap();
    assert_eq!(g_x.decodes.get(), 0);
    ModelIndex::new(&grown).equivalent(&index, &grown).unwrap();
    let g_t = Counting::new(&grown_c, false);
    let mut by_tables = ModelIndex::new(&Counting::new(&old_c, false));
    by_tables.apply_appended(&g_t, &added).unwrap();
    assert!(g_t.decodes.get() > 0);
    by_tables.equivalent(&index, &grown).unwrap();
}

/// A patch that only adds (a node, a resolved and an unresolved edge), carried over the index of the flat graph and over that of
/// the compact one. `apply_*` refuse a repeated node id, so the fixture loses its duplicate here.
#[test]
fn an_appended_patch_gives_the_same_index_for_both_forms() {
    let mut value = awkward();
    value["nodes"].as_array_mut().unwrap().remove(4);
    let patch = json!({
        "nodes": [{"id": "new", "kind": "fn", "label": "new", "parentId": "c"}],
        "edges": [
            {"id": "n0", "kind": "calls", "source": "new", "target": "c"},
            {"id": "n1", "kind": "calls", "source": "new", "target": "ghost"}]});
    let old: Graph = serde_json::from_value(value.clone()).unwrap();
    for key in ["nodes", "edges"] {
        let added = patch[key].as_array().unwrap().clone();
        value[key].as_array_mut().unwrap().extend(added);
    }
    let new: Graph = serde_json::from_value(value).unwrap();
    let patch: GraphPatch = serde_json::from_value(patch).unwrap();
    let (old_c, new_c) = (compact(&old), compact(&new));

    let (mut a, mut b) = (ModelIndex::new(&old), ModelIndex::new(&old_c));
    let (ra, rb) = (
        a.apply_appended(&new, &patch),
        b.apply_appended(&new_c, &patch),
    );
    assert!(ra.is_ok(), "{ra:?}");
    assert_eq!(ra, rb);
    a.equivalent(&b, &new).unwrap();
    b.equivalent(&a, &new_c).unwrap();
    // And against an index built fresh over the compact result.
    ModelIndex::new(&new_c).equivalent(&b, &new_c).unwrap();

    // `apply_patch`, which also reads the old graph.
    let (mut a, mut b) = (ModelIndex::new(&old), ModelIndex::new(&old_c));
    assert_eq!(
        a.apply_patch(&old, &new, &patch),
        b.apply_patch(&old_c, &new_c, &patch)
    );
    a.equivalent(&b, &new).unwrap();
}
