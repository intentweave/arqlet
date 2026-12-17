//! Provisional (#884): `workBudget` stops a layout that uses it up and refuses it, naming the phase and the work.
use arqlet_runtime::dispatch;
use serde_json::{json, Value};

fn advisor() -> Value {
    serde_json::from_str(include_str!(
        "../../../examples/fixtures/organic-advisor-200.json"
    ))
    .unwrap()
}

fn run(request: Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn import(graph: &Value, options: Value) -> Value {
    let limit = graph["nodes"].as_array().unwrap().len();
    run(json!({"op": "import", "graph": graph, "limit": limit, "scene": false, "options": options}))
}

#[test]
fn a_budget_the_repair_cannot_meet_is_refused_and_says_where() {
    let r = import(&advisor(), json!({"workBudget": 1000}));
    assert_eq!(r["ok"], false, "{r}");
    // The repair stops at its next check after the budget: the scans may pass it by a few.
    let e = r["error"].as_str().unwrap();
    let scans: u64 = e
        .strip_prefix("workBudget: reached in repair: ")
        .and_then(|t| t.strip_suffix(" scans of 1000"))
        .unwrap_or_else(|| panic!("{e}"))
        .parse()
        .unwrap();
    assert!((1000..1500).contains(&scans), "{e}");
    assert!(r.get("snapshot").is_none());
}

#[test]
fn a_budget_the_router_cannot_meet_is_refused_and_says_where() {
    let r = import(&advisor(), json!({"workBudget": 1}));
    assert_eq!(r["ok"], false, "{r}");
    let e = r["error"].as_str().unwrap();
    assert!(e.starts_with("workBudget: reached in "), "{e}");
    // The same budget gives the same answer again (deterministic work units).
    assert_eq!(import(&advisor(), json!({"workBudget": 1})), r);
}

#[test]
fn a_budget_the_layout_meets_gives_the_answer_without_one() {
    let graph = advisor();
    let plain = import(&graph, json!({}));
    assert_eq!(plain["ok"], true);
    assert!(plain["snapshot"]["options"].get("workBudget").is_none());
    for budget in [10_000_000u64, 200_000] {
        let mut with = import(&graph, json!({"workBudget": budget}));
        assert_eq!(with["ok"], true, "{budget}: {with}");
        assert_eq!(
            with["snapshot"]["options"]["workBudget"],
            json!(budget),
            "the options carry the budget"
        );
        with["snapshot"]["options"]
            .as_object_mut()
            .unwrap()
            .remove("workBudget");
        assert_eq!(with, plain, "{budget}");
    }
}

#[test]
fn a_refused_patch_leaves_the_request_snapshot_usable() {
    let graph = advisor();
    let first = import(&graph, json!({}));
    let s = first["snapshot"].clone();
    let patch = json!({"nodes": [{"id": "zz", "kind": "node", "label": "Z"}], "edges": []});
    // A patch lays out with the options of its snapshot, which carry the budget.
    let request = |budget: Option<u64>| {
        let mut snapshot = s.clone();
        if let Some(b) = budget {
            snapshot["options"]["workBudget"] = json!(b);
        }
        json!({"op": "patch", "patch": patch, "scene": false, "snapshot": snapshot,
        "expectedRevision": s["revision"], "expectedLayoutVersion": s["layoutVersion"]})
    };
    let refused = run(request(Some(1)));
    assert_eq!(refused["ok"], false, "{refused}");
    assert!(refused["error"]
        .as_str()
        .unwrap()
        .starts_with("workBudget: reached in "));
    // The same snapshot still takes the same patch without a budget.
    assert_eq!(run(request(None))["ok"], true);
}

/// A sparse octilinear view of 120 nodes (a seeded pseudo-random graph): the refinement of its placement is where the work
/// goes.
fn octilinear() -> Value {
    let n = 120usize;
    let mut x: u64 = 7;
    let mut next = |m: usize| {
        x = x
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((x >> 33) as usize) % m
    };
    let nodes: Vec<Value> = (0..n)
        .map(|i| json!({"id": format!("n{i}"), "kind": "node", "label": format!("N{i}")}))
        .collect();
    let mut edges: Vec<Value> = (1..n)
        .map(|i| {
            json!({"id": format!("e{i}"), "kind": "link", "source": format!("n{i}"), "target": format!("n{}", next(i))})
        })
        .collect();
    for i in 0..40 {
        let (a, b) = (next(n), next(n));
        if a != b {
            edges.push(json!({"id": format!("x{i}"), "kind": "link", "source": format!("n{a}"), "target": format!("n{b}")}));
        }
    }
    json!({"nodes": nodes, "edges": edges, "defaultStrategy": "octilinear", "defaultDirection": "auto"})
}

#[test]
fn an_octilinear_refinement_over_the_budget_is_refused_in_placement() {
    let graph = octilinear();
    let opts = |b: Option<u64>| {
        let mut o = json!({"octilinearRefine": true});
        if let Some(b) = b {
            o["workBudget"] = json!(b);
        }
        o
    };
    let refused = import(&graph, opts(Some(100_000)));
    assert_eq!(refused["ok"], false, "{refused}");
    let e = refused["error"].as_str().unwrap();
    assert!(
        e.starts_with("workBudget: reached in placement: ")
            && e.ends_with(" refinement units of 100000"),
        "{e}"
    );
    // Above the built-in bound of the refinement the budget changes nothing.
    let plain = import(&graph, opts(None));
    assert_eq!(plain["ok"], true, "{plain}");
    let mut with = import(&graph, opts(Some(1_000_000_000)));
    assert_eq!(with["ok"], true, "{with}");
    with["snapshot"]["options"]
        .as_object_mut()
        .unwrap()
        .remove("workBudget");
    assert_eq!(with, plain);
}
