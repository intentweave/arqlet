//! #796: the strategy values the import takes in `defaultStrategy` and `containerStrategies` are the ones the generated
//! `Graph` type names (`LayoutStrategy` without `shortest`, which is an optimization criterion), and the import refuses
//! the others.
use serde_json::{json, Value};

fn import(strategy: &Value, container: bool) -> Value {
    let mut graph = json!({"nodes": [{"id": "a", "kind": "k", "label": "n"}, {"id": "b", "kind": "k", "label": "n", "parentId": "g"},
        {"id": "g", "kind": "k", "label": "n"}], "edges": [], "defaultDirection": "auto"});
    if container {
        graph["containerStrategies"] = json!({"g": strategy});
    } else {
        graph["defaultStrategy"] = strategy.clone();
    }
    serde_json::from_str(&arqlet_runtime::dispatch(
        &json!({"op": "import", "graph": graph, "limit": 10}).to_string(),
    ))
    .unwrap()
}

#[test]
fn the_import_takes_the_typed_strategies_and_refuses_the_others() {
    for container in [false, true] {
        for name in ["none", "tree", "radial", "organic", "octilinear"] {
            let answer = import(&json!(name), container);
            assert_eq!(answer["ok"], true, "{name} {container}: {answer}");
        }
        let answer = import(&json!(["tree", "organic"]), container);
        assert_eq!(answer["ok"], true, "{answer}");
        for bad in [
            json!("shortest"),
            json!("bogus"),
            json!(["tree", "shortest"]),
        ] {
            let answer = import(&bad, container);
            assert_eq!(answer["ok"], false, "{bad} {container}: {answer}");
        }
    }
}
