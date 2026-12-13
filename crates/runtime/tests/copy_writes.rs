//! Provisional (#580): a shared session in the default `copy` mode and one in `inPlace` mode give the same answer to the same
//! writes (the copy path derives what it can from the published revision; the in-place one edits it where it stands). Checked
//! with and without communities, for additions, label changes, weight changes and removals, each with `layout: "now"`.
use arqlet_runtime::shared_sessions::{SharedSessionStore, Writes};
use serde_json::{json, Value};

fn graph() -> Value {
    let mut nodes = vec![
        json!({"id": "a", "kind": "dir", "label": "a"}),
        json!({"id": "b", "kind": "dir", "label": "b"}),
    ];
    let mut edges = Vec::new();
    for i in 0..60 {
        let parent = if i % 2 == 0 { "a" } else { "b" };
        nodes.push(json!({"id": format!("n{i}"), "kind": "fn", "label": format!("n{i}"), "parentId": parent}));
        if i > 0 {
            edges.push(json!({"id": format!("e{i}"), "kind": "calls", "source": format!("n{}", i - 1), "target": format!("n{i}")}));
        }
    }
    edges.push(json!({"id": "back", "kind": "calls", "source": "n59", "target": "n0"}));
    edges.push(json!({"id": "loop", "kind": "calls", "source": "n3", "target": "n3"}));
    edges.push(json!({"id": "par", "kind": "calls", "source": "n3", "target": "n4"}));
    json!({"nodes": nodes, "edges": edges})
}

fn patches() -> Vec<Value> {
    vec![
        json!({"nodes": [{"id": "x1", "kind": "fn", "label": "x1", "parentId": "a"}, {"id": "x2", "kind": "fn", "label": "x2", "parentId": "b"}],
               "edges": [{"id": "ex1", "kind": "calls", "source": "x1", "target": "n5"}, {"id": "ex2", "kind": "calls", "source": "n9", "target": "x2"}]}),
        json!({"changeNodes": [{"id": "n7", "label": "renamed"}, {"id": "n8", "kind": "method"}]}),
        json!({"changeEdges": [{"id": "e10", "weight": 5}]}),
        json!({"edges": [{"id": "ex3", "kind": "calls", "source": "x1", "target": "x1"}, {"id": "ex4", "kind": "calls", "source": "n9", "target": "x2"}]}),
        json!({"removeEdges": ["e20", "ex1"]}),
        json!({"nodes": [{"id": "x3", "kind": "fn", "label": "x3"}], "removeNodes": ["n11"]}),
    ]
}

#[test]
fn copy_and_in_place_sessions_answer_alike() {
    for options in [json!({}), json!({"communities": 8})] {
        let store = SharedSessionStore::default();
        let copy = store.open_with(Writes::Copy);
        let in_place = store.open_with(Writes::InPlace);
        let import = json!({"op": "import", "graph": graph(), "limit": 1000, "options": options, "layout": "now"}).to_string();
        let (a, b) = (store.run(copy, &import), store.run(in_place, &import));
        assert_eq!(a, b, "import, options {options}");
        for (k, patch) in patches().into_iter().enumerate() {
            let request = json!({"op": "patch", "patch": patch, "layout": "now"}).to_string();
            let (a, b) = (store.run(copy, &request), store.run(in_place, &request));
            let v: Value = serde_json::from_str(&a).unwrap();
            assert_eq!(v["ok"], true, "patch {k}: {a}");
            assert_eq!(a, b, "patch {k}, options {options}");
        }
        let export = r#"{"op":"export"}"#;
        assert_eq!(store.run(copy, export), store.run(in_place, export));
    }
}
