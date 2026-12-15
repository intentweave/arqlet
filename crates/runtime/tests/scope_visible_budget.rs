//! #698 (provisional): a scope session refuses the older `visibleNodeBudget` and points to `levelOfDetail.nodes`, which
//! it accepts. Requests go through a session, as a host sends them.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::json;

fn open(options: serde_json::Value) -> serde_json::Value {
    let mut s = EngineSession::default();
    s.run_value(
        &json!({"op": "openScope", "open": true, "revision": 7, "layout": "defer",
        "scope": {"kind": "neighbourhood", "anchors": ["a"], "hops": 1}, "options": options}),
    )
}

#[test]
fn open_scope_refuses_visible_node_budget_and_names_the_level_of_detail_budget() {
    let answer = open(json!({"visibleNodeBudget": 500}));
    assert_eq!(answer["ok"], false, "{answer}");
    let error = answer["error"].as_str().unwrap_or_default();
    assert!(error.contains("levelOfDetail.nodes"), "{answer}");
    assert!(error.contains("visibleNodeBudget"), "{answer}");
}

#[test]
fn open_scope_does_not_refuse_level_of_detail_nodes_or_a_zero_budget() {
    // Without blocks the open asks for demand; the point is that it is not refused for the option.
    for options in [
        json!({"levelOfDetail": {"nodes": 500}}),
        json!({"visibleNodeBudget": 0}),
    ] {
        let answer = open(options);
        let text = answer.to_string();
        assert!(!text.contains("visibleNodeBudget"), "{text}");
    }
}

#[test]
fn an_open_scope_session_refuses_visible_node_budget_on_configure_and_other_ops() {
    let node = |id: &str| json!({"id": id, "kind": "k", "label": id});
    let graph = json!({"nodes": [node("a"), node("b")],
        "edges": [{"id": "ab", "kind": "calls", "source": "a", "target": "b"}]});
    let mut s = EngineSession::default();
    let mut opened = json!({});
    let mut blocks: Vec<serde_json::Value> = Vec::new();
    for round in 0..20 {
        opened = s.run_value(&json!({"op": "openScope", "open": true, "revision": 7,
            "scope": {"kind": "neighbourhood", "anchors": ["a"], "hops": 1},
            "blocks": blocks, "round": round}));
        if opened["error"] != "demand" {
            break;
        }
        let loaded: serde_json::Value = serde_json::from_str(&arqlet_runtime::dispatch(
            &json!({"op": "referenceBlocks", "graph": graph, "revision": 7,
                "demands": opened["demand"]["blocks"]})
            .to_string(),
        ))
        .unwrap();
        blocks.extend(loaded["blocks"].as_array().unwrap().iter().cloned());
    }
    assert_eq!(opened["ok"], true, "{opened}");
    for op in ["configure", "expandScope", "refreshScope"] {
        let answer = s.run_value(&json!({"op": op, "options": {"visibleNodeBudget": 5}}));
        assert_eq!(answer["ok"], false, "{op}: {answer}");
        let error = answer["error"].as_str().unwrap_or_default();
        assert!(error.contains("levelOfDetail.nodes"), "{op}: {answer}");
    }
    let fine = s.run_value(&json!({"op": "configure", "options": {"nodeSpacing": 30}}));
    assert_eq!(fine["ok"], true, "{fine}");
}
