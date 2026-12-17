//! Provisional (#884): `layoutWorkBudget` stops a layout that uses it up and refuses it, naming the phase and the work.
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
    let r = import(&advisor(), json!({"layoutWorkBudget": 1000}));
    assert_eq!(r["ok"], false, "{r}");
    // The repair stops at its next check after the budget: the scans may pass it by a few.
    let e = r["error"].as_str().unwrap();
    let scans: u64 = e
        .strip_prefix("layoutWorkBudget: reached in repair: ")
        .and_then(|t| t.strip_suffix(" scans of 1000"))
        .unwrap_or_else(|| panic!("{e}"))
        .parse()
        .unwrap();
    assert!((1000..1500).contains(&scans), "{e}");
    assert!(r.get("snapshot").is_none());
}

#[test]
fn a_budget_the_router_cannot_meet_is_refused_and_says_where() {
    let r = import(&advisor(), json!({"layoutWorkBudget": 1}));
    assert_eq!(r["ok"], false, "{r}");
    let e = r["error"].as_str().unwrap();
    assert!(e.starts_with("layoutWorkBudget: reached in "), "{e}");
    // The same budget gives the same answer again (deterministic work units).
    assert_eq!(import(&advisor(), json!({"layoutWorkBudget": 1})), r);
}

#[test]
fn a_budget_the_layout_meets_gives_the_answer_without_one() {
    let graph = advisor();
    let plain = import(&graph, json!({}));
    assert_eq!(plain["ok"], true);
    assert!(plain["snapshot"]["options"]
        .get("layoutWorkBudget")
        .is_none());
    for budget in [10_000_000u64, 300_000] {
        let mut with = import(&graph, json!({"layoutWorkBudget": budget}));
        assert_eq!(with["ok"], true, "{budget}: {with}");
        assert_eq!(
            with["snapshot"]["options"]["layoutWorkBudget"],
            json!(budget),
            "the options carry the budget"
        );
        with["snapshot"]["options"]
            .as_object_mut()
            .unwrap()
            .remove("layoutWorkBudget");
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
            snapshot["options"]["layoutWorkBudget"] = json!(b);
        }
        json!({"op": "patch", "patch": patch, "scene": false, "snapshot": snapshot,
        "expectedRevision": s["revision"], "expectedLayoutVersion": s["layoutVersion"]})
    };
    let refused = run(request(Some(1)));
    assert_eq!(refused["ok"], false, "{refused}");
    assert!(refused["error"]
        .as_str()
        .unwrap()
        .starts_with("layoutWorkBudget: reached in "));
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
            o["layoutWorkBudget"] = json!(b);
        }
        o
    };
    let refused = import(&graph, opts(Some(100_000)));
    assert_eq!(refused["ok"], false, "{refused}");
    let e = refused["error"].as_str().unwrap();
    assert!(
        e.starts_with("layoutWorkBudget: reached in placement: ")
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
        .remove("layoutWorkBudget");
    assert_eq!(with, plain);
}

/// A refusal for the budget: `code`, `phase`, `work` and `budget` beside the text of `error`.
fn assert_refused(r: &Value, budget: u64) -> String {
    assert_eq!(r["ok"], false, "{r}");
    assert_eq!(r["code"], "workBudget", "{r}");
    assert_eq!(r["budget"], budget, "{r}");
    assert!(r["work"].as_u64().is_some(), "{r}");
    let phase = r["phase"].as_str().unwrap().to_string();
    assert!(["repair", "placement", "routing"].contains(&phase.as_str()));
    assert!(
        r["error"]
            .as_str()
            .unwrap()
            .contains(&format!("layoutWorkBudget: reached in {phase}: ")),
        "{r}"
    );
    phase
}

#[test]
fn a_refusal_has_a_code_and_other_errors_have_none() {
    let r = import(&advisor(), json!({"layoutWorkBudget": 1000}));
    assert_eq!(assert_refused(&r, 1000), "repair");
    let other = run(json!({"op": "toggle", "nodeId": "nope"}));
    assert_eq!(other["ok"], false);
    assert!(other.get("code").is_none(), "{other}");
}

/// The advisor input inside a container `box` of an organic view, with a node `side` outside it.
fn boxed() -> Value {
    let g = advisor();
    let mut nodes = vec![
        json!({"id": "box", "kind": "group", "label": "Box"}),
        json!({"id": "side", "kind": "node", "label": "Side"}),
    ];
    for n in g["nodes"].as_array().unwrap() {
        let mut n = n.clone();
        n["parentId"] = json!("box");
        nodes.push(n);
    }
    let mut edges = g["edges"].as_array().unwrap().clone();
    edges.push(json!({"id": "x0", "kind": "link", "source": "side", "target": "box"}));
    json!({"nodes": nodes, "edges": edges, "defaultStrategy": "organic"})
}

/// A snapshot of `graph` (no budget), and the same snapshot with the budget in its options (the operations that continue a
/// drawing lay out with the options of their snapshot).
fn snapshots(graph: &Value, limit: usize, budget: u64) -> (Value, Value) {
    let first = run(json!({"op": "import", "graph": graph, "limit": limit, "scene": false}));
    assert_eq!(first["ok"], true, "{first}");
    let free = first["snapshot"].clone();
    let mut tight = free.clone();
    tight["options"]["layoutWorkBudget"] = json!(budget);
    (free, tight)
}

fn on(snapshot: &Value, mut request: Value) -> Value {
    request["snapshot"] = snapshot.clone();
    request["expectedRevision"] = snapshot["revision"].clone();
    request["expectedLayoutVersion"] = snapshot["layoutVersion"].clone();
    request["scene"] = json!(false);
    run(request)
}

#[test]
fn a_toggle_and_a_reveal_over_the_budget_are_refused_and_the_snapshot_still_works() {
    let graph = boxed();
    // Open at the start; collapsed by one toggle (no budget), so that the next toggle and a reveal lay the box out again.
    let (open, _) = snapshots(&graph, 300, 1);
    let collapsed = on(&open, json!({"op": "toggle", "nodeId": "box"}));
    assert_eq!(collapsed["ok"], true, "{collapsed}");
    let free = collapsed["snapshot"].clone();
    let mut tight = free.clone();
    tight["options"]["layoutWorkBudget"] = json!(1);
    let toggled = on(&tight, json!({"op": "toggle", "nodeId": "box"}));
    assert_refused(&toggled, 1);
    let reveal = json!({"op": "reveal", "more": {"container": "box", "count": 3}});
    let revealed = on(&tight, reveal.clone());
    assert_refused(&revealed, 1);
    // The snapshot the host still holds takes the same requests without the budget (nothing of it changed).
    assert_eq!(
        on(&free, json!({"op": "toggle", "nodeId": "box"}))["ok"],
        true
    );
    assert_eq!(on(&free, reveal)["ok"], true);
}

#[test]
fn a_session_is_as_it_was_after_a_refused_configure() {
    use arqlet_runtime::engine_session::EngineSession;
    let start = |s: &mut EngineSession| {
        let first =
            s.run_value(&json!({"op": "import", "graph": advisor(), "limit": 200, "scene": false}));
        assert_eq!(first["ok"], true, "{first}");
    };
    let spacing = json!({"op": "configure", "options": {"nodeSpacing": 60}, "scene": false});
    let mut refused_first = EngineSession::new();
    start(&mut refused_first);
    let refused = refused_first.run_value(
        &json!({"op": "configure", "options": {"layoutWorkBudget": 1000}, "scene": false}),
    );
    assert_refused(&refused, 1000);
    // The same next request gives the answer of a session that was never refused: the revision, the options and the drawing
    // are as they were.
    let mut untouched = EngineSession::new();
    start(&mut untouched);
    let (after, plain) = (
        refused_first.run_value(&spacing),
        untouched.run_value(&spacing),
    );
    assert_eq!(after["ok"], true, "{after}");
    assert_eq!(after, plain);
}

#[test]
fn the_overview_names_the_option_as_not_its_own() {
    // The overview has its own `workBudget` (units of its clustering); the layout budget is no option of it.
    let r = run(json!({"op": "overview", "graph": advisor(), "options": {"layoutWorkBudget": 1}}));
    assert_eq!(r["ok"], false, "{r}");
    assert!(
        r["error"]
            .as_str()
            .unwrap()
            .contains("Unknown overview option: layoutWorkBudget"),
        "{r}"
    );
}

/// `count` containers of a layered view, each holding a seeded pseudo-random graph of 40 nodes and 70 edges (ids prefixed),
/// laid out on their own (`separateContainers`).
fn containers(count: usize) -> Value {
    let mut x: u64 = 11;
    let mut next = |m: usize| {
        x = x
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((x >> 33) as usize) % m
    };
    let (mut nodes, mut edges) = (Vec::new(), Vec::new());
    for c in 0..count {
        nodes.push(json!({"id": format!("g{c}"), "kind": "group", "label": format!("G{c}")}));
        for i in 0..40 {
            nodes.push(
                json!({"id": format!("g{c}n{i}"), "kind": "node", "label": format!("N{i}"),
                "parentId": format!("g{c}")}),
            );
        }
        for i in 0..70 {
            let (a, b) = (next(40), next(40));
            if a != b {
                edges.push(json!({"id": format!("g{c}e{i}"), "kind": "link",
                    "source": format!("g{c}n{a}"), "target": format!("g{c}n{b}")}));
            }
        }
    }
    json!({"nodes": nodes, "edges": edges})
}

#[test]
fn separate_containers_answer_alike_for_any_thread_count_with_a_budget() {
    // The containers of `separateContainers` are layered, whose work the budget does not count (only the repair of organic
    // areas, the router's and constructor's steps and the octilinear refinement are), and the strategies it counts are not
    // laid out apart. So the sum over the containers of a level cannot refuse here yet; this holds the thread-independence.
    let graph = containers(3);
    let at = |threads: u64| {
        run(
            json!({"op": "import", "graph": graph, "limit": 1000, "scene": false, "threads": threads,
            "options": {"separateContainers": true, "layoutWorkBudget": 1_000_000}}),
        )
    };
    let (one, four) = (at(1), at(4));
    assert_eq!(one["ok"], true, "{one}");
    assert_eq!(one, four);
}
