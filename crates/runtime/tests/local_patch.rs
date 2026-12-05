//! `localPatch` (provisional, ADR 0040, #431): a `patch` in a view that lifts its edges continues the earlier drawing. Off by
//! default (then nothing changes). Step 1: a patch that changes no geometry keeps the drawing.
use arqlet_model::{Graph, GraphPatch, LayoutOptions, LevelOfDetail, Snapshot};
use arqlet_runtime::patch::{patch_snapshot, LOCAL_PATCH_PROPERTY_ONLY};
use serde_json::{json, Value};

/// Six packages of three files of four functions: calls in a file, between files, a cycle over the packages, a self-loop and
/// parallel edges (the graph of `local_toggle.rs`).
pub(crate) fn graph() -> Graph {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for p in 0..6 {
        nodes.push(json!({"id": format!("p{p}"), "kind": "package", "label": format!("p{p}")}));
        for f in 0..3 {
            let file = format!("p{p}f{f}");
            nodes.push(
                json!({"id": file, "kind": "file", "label": file, "parentId": format!("p{p}")}),
            );
            for s in 0..4 {
                nodes.push(json!({"id": format!("{file}s{s}"), "kind": "fn", "label": format!("s{s}"), "parentId": file}));
                if s > 0 {
                    edges.push(json!({"id": format!("{file}e{s}"), "kind": "calls",
                        "source": format!("{file}s{}", s - 1), "target": format!("{file}s{s}")}));
                }
            }
            if f > 0 {
                edges.push(json!({"id": format!("p{p}g{f}"), "kind": "calls",
                    "source": format!("p{p}f{}s3", f - 1), "target": format!("{file}s0")}));
            }
        }
        let next = (p + 1) % 6;
        edges.push(json!({"id": format!("x{p}"), "kind": "calls",
            "source": format!("p{p}f0s1"), "target": format!("p{next}f2s2")}));
        edges.push(json!({"id": format!("y{p}"), "kind": "calls",
            "source": format!("p{p}f0s1"), "target": format!("p{next}f2s2")}));
        edges.push(json!({"id": format!("z{p}"), "kind": "calls",
            "source": format!("p{p}f1s0"), "target": format!("p{}f1s1", (p + 2) % 6)}));
    }
    edges.push(json!({"id": "loop", "kind": "calls", "source": "p0f0s0", "target": "p0f0s0"}));
    serde_json::from_value(json!({"nodes": nodes, "edges": edges})).unwrap()
}

/// A level-of-detail view (depth 1: the packages open, the files closed; `liftEdgesFrom: 0` so that these small graphs take the
/// local paths).
pub(crate) fn options(local_patch: bool) -> LayoutOptions {
    LayoutOptions {
        level_of_detail: Some(LevelOfDetail {
            depth: Some(1),
            ..LevelOfDetail::default()
        }),
        lift_edges_from: Some(0),
        local_patch,
        ..LayoutOptions::default()
    }
}

pub(crate) fn import(local_patch: bool) -> Snapshot {
    arqlet_runtime::import_graph_with(graph(), 1000, &options(local_patch)).expect("import")
}

pub(crate) fn patch_of(v: Value) -> GraphPatch {
    serde_json::from_value(v).expect("patch")
}

pub(crate) fn apply(s: &Snapshot, p: &GraphPatch) -> Result<Snapshot, String> {
    patch_snapshot(s, s.revision, s.layout_version, p)
}

pub(crate) fn note(s: &Snapshot, start: &str) -> Option<String> {
    s.layout_diagnostics
        .iter()
        .find(|d| d.starts_with(start))
        .cloned()
}

#[test]
fn off_by_default_and_omitted() {
    let s = import(false);
    let json = serde_json::to_value(&s.options).unwrap();
    assert!(json.get("localPatch").is_none());
    let on = serde_json::to_value(&import(true).options).unwrap();
    assert_eq!(on["localPatch"], true);
    // Off, a property patch lays the view out as before.
    let r = apply(
        &s,
        &patch_of(json!({"changeNodes": [{"id": "p0f0s0", "label": "renamed"}]})),
    )
    .unwrap();
    assert!(note(&r, "Local patch").is_none());
}

#[test]
fn property_only_keeps_the_drawing() {
    let s = import(true);
    // A label of a function in a closed file (not in the view), the label and kind of a visible package.
    let p = patch_of(json!({"changeNodes": [
        {"id": "p0f0s0", "label": "renamed"}, {"id": "p1", "label": "package one", "kind": "pkg"}]}));
    let r = apply(&s, &p).unwrap();
    assert_eq!(
        note(&r, "Local patch").as_deref(),
        Some(LOCAL_PATCH_PROPERTY_ONLY)
    );
    // The geometry is the earlier one, byte for byte.
    assert_eq!(r.boxes, s.boxes);
    assert_eq!(
        serde_json::to_string(&r.routes).unwrap(),
        serde_json::to_string(&s.routes).unwrap()
    );
    assert_eq!(r.collapsed_ids, s.collapsed_ids);
    // The properties are new, in the view and in the source graph.
    let view = |s: &Snapshot, id: &str| s.graph.nodes.iter().find(|n| n.id == id).cloned();
    assert_eq!(view(&r, "p1").unwrap().label, "package one");
    assert_eq!(view(&r, "p1").unwrap().kind, "pkg");
    assert!(view(&r, "p0f0s0").is_none());
    let source = r.source_graph.as_deref().unwrap();
    let n = source.nodes.iter().find(|n| n.id == "p0f0s0").unwrap();
    assert_eq!(n.label, "renamed");
    // Both counters advance (every accepted patch), and the earlier revision is the base.
    assert_eq!(r.revision, s.revision + 1);
    assert_eq!(r.base_revision, Some(s.revision));
    assert_eq!(r.layout_version, s.layout_version + 1);
    // The next patch builds on it, and a stale request is still refused.
    assert!(patch_snapshot(&r, s.revision, s.layout_version, &p).is_err());
    let again = apply(
        &r,
        &patch_of(json!({"changeNodes": [{"id": "p1", "label": "again"}]})),
    )
    .unwrap();
    assert_eq!(again.revision, s.revision + 2);
    assert_eq!(
        again
            .layout_diagnostics
            .iter()
            .filter(|d| d.starts_with("Local patch"))
            .count(),
        1
    );
    // What the default path draws for the same change has the same view graph (the labels do not move anything here).
    let whole = apply(&import(false), &p).unwrap();
    assert_eq!(whole.graph.nodes, r.graph.nodes);
}

#[test]
fn what_changes_geometry_takes_the_layout() {
    let s = import(true);
    for p in [
        // A shape, a move, an edge kind: not properties only.
        json!({"changeNodes": [{"id": "p0f0s0", "shape": "circle"}]}),
        json!({"changeNodes": [{"id": "p0f0s0", "parentId": "p1f0"}]}),
        json!({"changeEdges": [{"id": "p0f0e1", "kind": "other"}]}),
        // A kind a view derives its containers from.
        json!({"changeNodes": [{"id": "p0f0s0", "kind": "community"}]}),
        // An id the graph does not have is refused as ever.
        json!({"changeNodes": [{"id": "nope", "label": "x"}]}),
    ] {
        let p = patch_of(p);
        if let Ok(r) = apply(&s, &p) {
            assert_ne!(
                note(&r, "Local patch").as_deref(),
                Some(LOCAL_PATCH_PROPERTY_ONLY)
            );
        }
    }
    // A circle's diameter follows its label: a visible circle is laid out again.
    let circles = arqlet_runtime::import_graph_with(
        serde_json::from_value(json!({"nodes": [{"id": "a", "kind": "k", "label": "a", "shape": "circle"},
            {"id": "b", "kind": "k", "label": "b"}], "edges": [{"id": "e", "kind": "k", "source": "a", "target": "b"}]}))
        .unwrap(),
        100,
        &LayoutOptions {
            local_patch: true,
            ..LayoutOptions::default()
        },
    )
    .unwrap();
    let r = apply(
        &circles,
        &patch_of(
            json!({"changeNodes": [{"id": "a", "label": "a much longer label than before"}]}),
        ),
    )
    .unwrap();
    assert!(note(&r, "Local patch").is_none());
}
