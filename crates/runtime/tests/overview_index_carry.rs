//! Provisional (#531, ADR 0034 section 12): the hierarchy index of a source is carried across the structural patches it can derive exactly (nodes
//! and edges added, nodes changed in kind, label or shape) and built again for every other kind. Either way the answers after a patch are, byte
//! for byte, those of a source opened on the patched graph (a fresh build). The model of the patches below is the test's own, not the engine's.
use arqlet_runtime::shared_views::SharedViewStore;
use serde_json::{json, Value};

include!("overview_cases.rs");

/// The shared cases have more than this file uses.
#[allow(dead_code)]
fn unused_cases() {
    let _ = (text, sequence_on);
}

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

const LENSES: [&str; 2] = ["plain", "comm"];

fn lenses() -> Value {
    json!({"plain": {"options": {"communities": 0}}, "comm": {"options": {"communities": 4}}})
}

fn open(store: &SharedViewStore, graph: &Value) -> (u64, Vec<u64>) {
    let opened =
        parse(&store.open_source(&json!({"graph": graph, "lenses": lenses()}).to_string()));
    let source = opened["source"]
        .as_u64()
        .unwrap_or_else(|| panic!("{opened}"));
    let views = LENSES
        .iter()
        .map(|l| {
            parse(&store.open_view(source, &json!({"lens": l}).to_string()))["view"]
                .as_u64()
                .unwrap()
        })
        .collect();
    (source, views)
}

fn ask(store: &SharedViewStore, view: u64, extra: Value) -> String {
    let mut r = json!({"op": "overview"});
    for (k, v) in extra.as_object().unwrap() {
        r[k] = v.clone();
    }
    let mut answer = ok(parse(&store.view_run(view, &r.to_string())));
    answer["overview"]["version"] = Value::Null;
    answer["overview"].to_string()
}

fn index_bytes(store: &SharedViewStore, view: u64) -> u64 {
    let m = parse(&store.view_run(view, r#"{"op":"memory"}"#));
    m["sharedDerived"]["hierarchyIndex"].as_u64().unwrap()
}

/// The questions both sides answer: the whole picture, a focus on `focus`, a budgeted carry, the edges.
fn answers(store: &SharedViewStore, views: &[u64], focus: &str) -> Vec<String> {
    let mut out = Vec::new();
    for &v in views {
        out.push(ask(store, v, json!({})));
        out.push(ask(store, v, json!({"focus": focus})));
        out.push(ask(
            store,
            v,
            json!({"edgeData": true, "containerStats": true}),
        ));
        out.push(ask(store, v, json!({"nodeBudget": 8})));
        out.push(ask(
            store,
            v,
            json!({"start": {"carry": true}, "nodeBudget": 12, "expand": ["t0"]}),
        ));
    }
    out
}

/// A graph as lists, to apply patches to (the model of the patch semantics: additions append, a removal takes the subtree and the edges at it).
struct Model {
    nodes: Vec<Value>,
    edges: Vec<Value>,
}

impl Model {
    fn of(graph: &Value) -> Model {
        Model {
            nodes: graph["nodes"].as_array().unwrap().clone(),
            edges: graph["edges"].as_array().unwrap().clone(),
        }
    }

    fn graph(&self) -> Value {
        json!({"nodes": self.nodes, "edges": self.edges})
    }

    fn apply(&mut self, patch: &Value) {
        for c in patch["changeNodes"].as_array().into_iter().flatten() {
            let n = self.nodes.iter_mut().find(|n| n["id"] == c["id"]).unwrap();
            for (k, v) in c.as_object().unwrap() {
                if k == "parentId" && v.is_null() {
                    n.as_object_mut().unwrap().remove("parentId");
                } else if k != "id" {
                    n[k] = v.clone();
                }
            }
        }
        for c in patch["changeEdges"].as_array().into_iter().flatten() {
            let e = self.edges.iter_mut().find(|e| e["id"] == c["id"]).unwrap();
            for (k, v) in c.as_object().unwrap() {
                if k != "id" {
                    e[k] = v.clone();
                }
            }
        }
        let named: Vec<&str> = patch["removeNodes"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|v| v.as_str().unwrap())
            .collect();
        let mut gone: Vec<String> = Vec::new();
        for n in &self.nodes {
            let mut at = Some(n["id"].as_str().unwrap().to_string());
            while let Some(x) = at {
                if named.contains(&x.as_str()) {
                    gone.push(n["id"].as_str().unwrap().into());
                    break;
                }
                at = self
                    .nodes
                    .iter()
                    .find(|m| m["id"] == x.as_str())
                    .and_then(|m| m["parentId"].as_str().map(String::from));
            }
        }
        let removed_edges: Vec<&str> = patch["removeEdges"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|v| v.as_str().unwrap())
            .collect();
        self.nodes
            .retain(|n| !gone.contains(&n["id"].as_str().unwrap().to_string()));
        self.edges.retain(|e| {
            !removed_edges.contains(&e["id"].as_str().unwrap())
                && !gone.contains(&e["source"].as_str().unwrap().to_string())
                && !gone.contains(&e["target"].as_str().unwrap().to_string())
        });
        self.nodes
            .extend(patch["nodes"].as_array().into_iter().flatten().cloned());
        self.edges
            .extend(patch["edges"].as_array().into_iter().flatten().cloned());
    }
}

/// Applies `patch` to a source that has answered before (so that it has an index) and to the model; the answers after it are those of a fresh
/// source on the model's graph. Returns whether the index was carried (an index that exists before the next request).
fn check(patch: Value, focus: &str, carried: Option<bool>) {
    let base = graph(3, 3, 6);
    let mut model = Model::of(&base);
    let store = SharedViewStore::default();
    let (source, views) = open(&store, &base);
    answers(&store, &views, "t1/m1/n2");
    assert!(index_bytes(&store, views[0]) > 0);
    let written =
        parse(&store.source_run(source, &json!({"op": "patch", "patch": patch}).to_string()));
    assert_eq!(written["ok"], json!(true), "{written}");
    model.apply(&patch);
    let was_carried = index_bytes(&store, views[0]) > 0;
    if let Some(expected) = carried {
        assert_eq!(was_carried, expected, "carried: {patch}");
    }
    let got = answers(&store, &views, focus);
    let fresh = SharedViewStore::default();
    let (_, fresh_views) = open(&fresh, &model.graph());
    let want = answers(&fresh, &fresh_views, focus);
    for (i, (g, w)) in got.iter().zip(&want).enumerate() {
        assert_eq!(g, w, "answer {i} after {patch}");
    }
}

#[test]
fn add_nodes_and_edges_are_carried() {
    check(
        json!({"nodes": [{"id": "late", "kind": "fn", "label": "late", "parentId": "t1/m1"}]}),
        "late",
        Some(true),
    );
    // Top level, a container, and an edge to and from the new nodes, in one patch (a parent added later in the same patch).
    check(
        json!({"nodes": [
            {"id": "child", "kind": "fn", "label": "c", "parentId": "box"},
            {"id": "box", "kind": "dir", "label": "box"},
            {"id": "solo", "kind": "fn", "label": "s"}],
            "edges": [
            {"id": "x1", "kind": "call", "source": "child", "target": "t0/m0/n1"},
            {"id": "x2", "kind": "call", "source": "t2/m1/n3", "target": "solo"},
            {"id": "x3", "kind": "call", "source": "solo", "target": "solo"}]}),
        "box",
        Some(true),
    );
}

#[test]
fn edges_appended_are_carried() {
    check(
        json!({"edges": [
            {"id": "n1", "kind": "call", "source": "t0/m0/n0", "target": "t2/m2/n5", "weight": 3},
            {"id": "n2", "kind": "call", "source": "t0/m0/n0", "target": "t2/m2/n5"},
            {"id": "n3", "kind": "call", "source": "t0", "target": "t0/m1/n1"},
            {"id": "n4", "kind": "call", "source": "t1/m0/n3", "target": "t1/m0/n3"}]}),
        "t2/m2/n5",
        Some(true),
    );
}

#[test]
fn nodes_changed_in_kind_label_and_shape_are_carried() {
    check(
        json!({"changeNodes": [{"id": "t1/m1/n2", "label": "renamed", "kind": "other"}, {"id": "t0", "shape": "circle"}]}),
        "t1/m1/n2",
        Some(true),
    );
}

#[test]
fn removals_are_built_again() {
    check(
        json!({"removeNodes": ["t1/m1/n2"]}),
        "t1/m1/n3",
        Some(false),
    );
    check(json!({"removeNodes": ["t2/m1"]}), "t2", Some(false));
    check(
        json!({"removeEdges": ["t0/m0/e1", "par1"]}),
        "t0/m0/n0",
        Some(false),
    );
}

#[test]
fn moves_and_edge_changes_are_built_again() {
    check(
        json!({"changeNodes": [{"id": "t1/m1/n2", "parentId": "t2/m0"}]}),
        "t2/m0",
        Some(false),
    );
    check(
        json!({"changeNodes": [{"id": "t1/m1", "parentId": null}]}),
        "t1/m1",
        Some(false),
    );
    check(
        json!({"changeEdges": [{"id": "par1", "weight": 5}, {"id": "back", "target": "t0/m1/n1"}]}),
        "t0/m0/n0",
        Some(false),
    );
}

/// A lens with groups is a different base (its groups are not the graph's): built again after any patch, answers still those of a fresh build.
#[test]
fn a_lens_with_groups_is_built_again() {
    let base = graph(3, 3, 6);
    let lenses = json!({"g": {"groups": groups(1), "options": {"communities": 0}}});
    let store = SharedViewStore::default();
    let opened = parse(&store.open_source(&json!({"graph": base, "lenses": lenses}).to_string()));
    let source = opened["source"].as_u64().unwrap();
    let view = parse(&store.open_view(source, &json!({"lens": "g"}).to_string()))["view"]
        .as_u64()
        .unwrap();
    ask(&store, view, json!({}));
    let patch = json!({"nodes": [{"id": "late", "kind": "fn", "label": "late", "parentId": "t1"}]});
    ok(parse(&store.source_run(
        source,
        &json!({"op": "patch", "patch": patch}).to_string(),
    )));
    assert_eq!(index_bytes(&store, view), 0);
    ask(&store, view, json!({}));
    let got = ask(&store, view, json!({"focus": "late"}));
    let mut model = Model::of(&base);
    model.apply(&patch);
    let fresh = SharedViewStore::default();
    let opened =
        parse(&fresh.open_source(&json!({"graph": model.graph(), "lenses": lenses}).to_string()));
    let fsource = opened["source"].as_u64().unwrap();
    let fview = parse(&fresh.open_view(fsource, &json!({"lens": "g"}).to_string()))["view"]
        .as_u64()
        .unwrap();
    ask(&fresh, fview, json!({}));
    assert_eq!(got, ask(&fresh, fview, json!({"focus": "late"})));
}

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

/// Mixed patches in sequence on one source (several writes between two questions, too), against a fresh source after every step.
#[test]
fn random_mixed_patches_answer_as_a_fresh_build() {
    for seed in [1u64, 2, 3, 7, 11, 42] {
        let mut rng = Rng(seed);
        let base = graph(3, 3, 6);
        let mut model = Model::of(&base);
        let store = SharedViewStore::default();
        let (source, views) = open(&store, &base);
        let mut counter = 0;
        let mut carried_steps = 0;
        for step in 0..14 {
            let writes = 1 + rng.next(2);
            for _ in 0..writes {
                counter += 1;
                let ids: Vec<String> = model
                    .nodes
                    .iter()
                    .map(|n| n["id"].as_str().unwrap().to_string())
                    .collect();
                let pick = |rng: &mut Rng| ids[rng.next(ids.len())].clone();
                let leaves: Vec<&String> = ids.iter().filter(|i| i.contains("/n")).collect();
                let patch = match rng.next(8) {
                    0 | 1 => {
                        let parent = pick(&mut rng);
                        json!({"nodes": [{"id": format!("a{counter}"), "kind": "fn", "label": "a", "parentId": parent}],
                            "edges": [{"id": format!("ae{counter}"), "kind": "call", "source": format!("a{counter}"), "target": pick(&mut rng)}]})
                    }
                    2 => {
                        json!({"nodes": [{"id": format!("a{counter}"), "kind": "fn", "label": "a"}]})
                    }
                    3 => {
                        json!({"edges": [{"id": format!("e{counter}"), "kind": "call", "source": pick(&mut rng), "target": pick(&mut rng), "weight": 1 + rng.next(3)}]})
                    }
                    4 => {
                        json!({"changeNodes": [{"id": pick(&mut rng), "label": format!("l{counter}")}]})
                    }
                    5 if !model.edges.is_empty() => {
                        let e = model.edges[rng.next(model.edges.len())]["id"].clone();
                        json!({"removeEdges": [e]})
                    }
                    6 if leaves.len() > 20 => {
                        json!({"removeNodes": [leaves[rng.next(leaves.len())].clone()]})
                    }
                    _ => {
                        let node = leaves[rng.next(leaves.len())].clone();
                        let parent = format!("t{}/m{}", rng.next(3), rng.next(3));
                        json!({"changeNodes": [{"id": node, "parentId": parent}]})
                    }
                };
                let written = parse(
                    &store.source_run(source, &json!({"op": "patch", "patch": patch}).to_string()),
                );
                assert_eq!(
                    written["ok"],
                    json!(true),
                    "seed {seed} step {step}: {patch}: {written}"
                );
                model.apply(&patch);
            }
            if index_bytes(&store, views[0]) > 0 {
                carried_steps += 1;
            }
            let focus = model.nodes[rng.next(model.nodes.len())]["id"]
                .as_str()
                .unwrap()
                .to_string();
            let got = answers(&store, &views, &focus);
            let fresh = SharedViewStore::default();
            let (_, fresh_views) = open(&fresh, &model.graph());
            let want = answers(&fresh, &fresh_views, &focus);
            for (i, (g, w)) in got.iter().zip(&want).enumerate() {
                assert_eq!(g, w, "seed {seed} step {step} answer {i}");
            }
        }
        assert!(
            carried_steps > 0,
            "seed {seed}: the index was never carried"
        );
    }
}
