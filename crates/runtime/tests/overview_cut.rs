//! The node budget of the `overview` operation (#490): a cut answer shows at most `nodeBudget` nodes by a fixed rule, says what it
//! left out, opens containers by `expand`, and is the same for any thread count; a session refines a picture by its layout version
//! and refuses a refinement of one it has left.
use arqlet_runtime::dispatch;
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};

/// `tops` top-level folders with `mids` sub-folders each and `leaves` leaves in each of those; ring edges inside every
/// sub-folder, edges between neighbouring sub-folders, and a self-loop, a parallel pair and a cycle between folders.
fn graph(tops: usize, mids: usize, leaves: usize) -> Value {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for t in 0..tops {
        nodes.push(json!({"id": format!("t{t}"), "kind": "dir", "label": format!("t{t}")}));
        for m in 0..mids {
            let mid = format!("t{t}/m{m}");
            nodes
                .push(json!({"id": mid, "kind": "dir", "label": mid, "parentId": format!("t{t}")}));
            for l in 0..leaves {
                nodes.push(json!({"id": format!("{mid}/n{l}"), "kind": "fn", "label": "n", "parentId": mid}));
                edges.push(json!({"id": format!("{mid}/e{l}"), "kind": "call",
                    "source": format!("{mid}/n{l}"), "target": format!("{mid}/n{}", (l + 1) % leaves)}));
            }
            if m > 0 {
                edges.push(
                    json!({"id": format!("{mid}/up"), "kind": "call", "source": format!("{mid}/n0"),
                    "target": format!("t{t}/m{}/n1", m - 1)}),
                );
            }
        }
        edges.push(
            json!({"id": format!("t{t}/x"), "kind": "call", "source": format!("t{t}/m0/n0"),
            "target": format!("t{}/m0/n2", (t + 1) % tops)}),
        );
    }
    edges.push(json!({"id": "self", "kind": "call", "source": "t0/m0/n0", "target": "t0/m0/n0"}));
    edges.push(json!({"id": "par1", "kind": "call", "source": "t0/m0/n0", "target": "t1/m0/n0"}));
    edges.push(json!({"id": "par2", "kind": "call", "source": "t0/m0/n0", "target": "t1/m0/n0"}));
    edges.push(json!({"id": "back", "kind": "call", "source": "t1/m0/n0", "target": "t0/m0/n0"}));
    json!({"nodes": nodes, "edges": edges})
}

fn run(request: &Value) -> Value {
    serde_json::from_str(&dispatch(&request.to_string())).unwrap()
}

fn answer(request: &Value) -> Value {
    let response = run(request);
    assert_eq!(response["ok"], true, "{response}");
    response["overview"].clone()
}

fn ids(o: &Value) -> Vec<String> {
    o["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i.as_str().unwrap().to_string())
        .collect()
}

fn index(o: &Value, id: &str) -> usize {
    ids(o)
        .iter()
        .position(|i| i == id)
        .unwrap_or_else(|| panic!("{id} is not shown"))
}

/// Every parent is shown, no siblings overlap, every child lies inside its parent.
fn assert_valid(o: &Value) {
    let n = o["ids"].as_array().unwrap().len();
    let f = |k: &str, i: usize| o[k][i].as_f64().unwrap();
    let distance = |i: usize, j: usize| (f("x", i) - f("x", j)).hypot(f("y", i) - f("y", j));
    assert_eq!(o["stats"]["overlaps"], 0);
    let mut children: std::collections::BTreeMap<i64, Vec<usize>> = Default::default();
    for i in 0..n {
        let p = o["parent"][i].as_i64().unwrap();
        assert!(p < n as i64, "a parent beyond the shown nodes");
        children.entry(p).or_default().push(i);
        if p >= 0 {
            assert!(
                distance(i, p as usize) + f("r", i) <= f("r", p as usize) + 0.05,
                "{} leaves its container",
                o["ids"][i]
            );
        }
    }
    for list in children.values() {
        for (a, &i) in list.iter().enumerate() {
            for &j in &list[a + 1..] {
                assert!(
                    distance(i, j) >= f("r", i) + f("r", j) - 0.05,
                    "{} and {} overlap",
                    o["ids"][i],
                    o["ids"][j]
                );
            }
        }
    }
    // Every array has one entry per shown node; the edges name shown nodes.
    for k in ["labels", "parent", "x", "y", "r", "kind"] {
        assert_eq!(o[k].as_array().unwrap().len(), n, "{k}");
    }
    assert!(o["edges"]
        .as_array()
        .unwrap()
        .iter()
        .all(|e| e.as_u64().unwrap() < n as u64));
    assert!(o["links"]
        .as_array()
        .unwrap()
        .chunks(3)
        .all(|t| t[0].as_f64().unwrap() < n as f64 && t[1].as_f64().unwrap() < n as f64));
}

const OPTIONS: &str = r#"{"communities": 0}"#;

fn request(g: &Value, extra: Value) -> Value {
    let mut r = json!({"op": "overview", "graph": g, "options": serde_json::from_str::<Value>(OPTIONS).unwrap()});
    for (k, v) in extra.as_object().unwrap() {
        r[k] = v.clone();
    }
    r
}

#[test]
fn without_a_budget_nothing_changes() {
    let g = graph(3, 3, 6);
    let plain = answer(&request(&g, json!({})));
    assert!(plain.get("cut").is_none() && plain.get("version").is_none());
    // A budget that fits everything shows the same nodes and edges.
    let big = answer(&request(&g, json!({"nodeBudget": 100000})));
    assert_eq!(big["cut"]["collapsed"], json!([]));
    assert_eq!(big["cut"]["shown"], big["cut"]["total"]);
    assert_eq!(big["ids"], plain["ids"]);
    assert_eq!(big["edges"], plain["edges"]);
    assert_eq!(big["links"], plain["links"]);
}

#[test]
fn a_budget_shows_at_most_that_many_nodes_and_says_what_it_cut() {
    let g = graph(4, 3, 8);
    let full = answer(&request(&g, json!({})));
    let total = full["ids"].as_array().unwrap().len();
    // 4 roots; opening one costs 3 more, a sub-folder 8 more.
    let o = answer(&request(&g, json!({"nodeBudget": 10})));
    assert_valid(&o);
    assert_eq!(o["ids"].as_array().unwrap().len(), 10, "{}", o["ids"]);
    let cut = &o["cut"];
    assert_eq!(cut["budget"], 10);
    assert_eq!(cut["shown"], 10);
    assert_eq!(cut["total"], total as u64);
    // Every collapsed container is a container of the full answer, and the counts below it are its descendants.
    let collapsed = cut["collapsed"].as_array().unwrap();
    assert_eq!(collapsed.len(), cut["hidden"].as_array().unwrap().len());
    assert!(!collapsed.is_empty());
    for (c, below) in collapsed.iter().zip(cut["hidden"].as_array().unwrap()) {
        let id = o["ids"][c.as_u64().unwrap() as usize].as_str().unwrap();
        let at = full["ids"]
            .as_array()
            .unwrap()
            .iter()
            .position(|i| i == id)
            .unwrap();
        let descendants = (0..total)
            .filter(|&i| {
                let mut p = full["parent"][i].as_i64().unwrap();
                while p >= 0 {
                    if p as usize == at {
                        return true;
                    }
                    p = full["parent"][p as usize].as_i64().unwrap();
                }
                false
            })
            .count();
        assert_eq!(below.as_u64().unwrap() as usize, descendants, "{id}");
    }
    // A collapsed container has a disc for its content: larger than a leaf.
    let leaf = o["r"][index(&o, "t0")].as_f64().unwrap();
    assert!(leaf > 5., "{leaf}");
    // The same budget cuts the same way, for any thread count and in a session.
    let again = answer(&request(&g, json!({"nodeBudget": 10, "threads": 4})));
    assert_eq!(again, o);
    let mut session = EngineSession::new();
    let first = session.run_value(&request(&g, json!({"nodeBudget": 10})));
    assert_eq!(first["overview"]["ids"], o["ids"]);
    assert_eq!(first["overview"]["x"], o["x"]);
}

#[test]
fn edges_keep_their_direction_cycles_and_self_loops_when_lifted() {
    let g = graph(2, 2, 4);
    // Two roots, t0 and t1: budget 2 shows them collapsed.
    let o = answer(&request(&g, json!({"nodeBudget": 2, "edgeData": true})));
    assert_valid(&o);
    let (t0, t1) = (index(&o, "t0") as u64, index(&o, "t1") as u64);
    let edges: Vec<(u64, u64)> = o["edges"]
        .as_array()
        .unwrap()
        .chunks(2)
        .map(|p| (p[0].as_u64().unwrap(), p[1].as_u64().unwrap()))
        .collect();
    // t0 to t1 holds par1, par2 and t0/x? (t0/x goes t0 -> t1): all of them, in one edge with its weight; and the way back.
    let forward = edges.iter().position(|&e| e == (t0, t1)).expect("t0 -> t1");
    let backward = edges
        .iter()
        .position(|&e| e == (t1, t0))
        .expect("t1 -> t0 stays a separate edge");
    let weight = |k: usize| o["edgeWeight"][k].as_u64().unwrap();
    assert_eq!(weight(forward), 3, "t0/x, par1 and par2");
    assert_eq!(weight(backward), 2, "back and t1/x");
    assert_eq!(edges.iter().filter(|&&e| e == (t0, t1)).count(), 1);
    // The edges inside one container are counted, not drawn.
    assert!(o["cut"]["edgesInside"].as_u64().unwrap() > 0);
    // A budget that shows the folder with the self-loop and its parallel edges keeps them.
    let open = answer(&request(
        &g,
        json!({"nodeBudget": 100000, "edgeData": true}),
    ));
    let full = answer(&request(&g, json!({"edgeData": true})));
    assert_eq!(open["edges"], full["edges"]);
    assert_eq!(open["edgeKind"], full["edgeKind"]);
}

#[test]
fn expand_opens_what_the_budget_cut_and_unknown_ids_are_reported() {
    let g = graph(3, 3, 5);
    let o = answer(&request(&g, json!({"nodeBudget": 3})));
    assert_eq!(o["ids"].as_array().unwrap().len(), 3);
    assert!(o["cut"]["collapsed"].as_array().unwrap().len() == 3);
    let e = answer(&request(
        &g,
        json!({"nodeBudget": 3, "expand": ["t1/m2", "t1/m0/n0", "nope"]}),
    ));
    assert_valid(&e);
    // t1/m2 opens with its ancestor t1: t1's folders and m2's leaves are shown, the other folders stay collapsed.
    let shown = ids(&e);
    for id in ["t1", "t1/m0", "t1/m1", "t1/m2", "t1/m2/n0", "t1/m2/n4"] {
        assert!(shown.iter().any(|s| s == id), "{id} in {shown:?}");
    }
    assert!(
        !shown.iter().any(|s| s == "t1/m1/n0"),
        "a sibling stays collapsed"
    );
    // A leaf and an unknown id are reported, not refused.
    assert_eq!(e["cut"]["expandIgnored"], json!(["t1/m0/n0", "nope"]));
    // `expand` needs a budget.
    let no = run(&request(&g, json!({"expand": ["t1"]})));
    assert_eq!(no["ok"], false);
}

#[test]
fn more_roots_than_the_budget_are_gathered_in_a_container_that_expand_opens() {
    let nodes: Vec<Value> = (0..40)
        .map(|i| json!({"id": format!("r{i}"), "kind": "k", "label": format!("r{i}")}))
        .collect();
    let mut nodes = nodes;
    // r0 and r1 are folders with children, so they rank first.
    for p in ["r0", "r1"] {
        for c in 0..3 {
            nodes
                .push(json!({"id": format!("{p}/c{c}"), "kind": "k", "label": "c", "parentId": p}));
        }
    }
    let edges: Vec<Value> = (0..39)
        .map(|i| json!({"id": format!("e{i}"), "kind": "e", "source": format!("r{i}"), "target": format!("r{}", i + 1)}))
        .collect();
    let g = json!({"nodes": nodes, "edges": edges});
    let o = answer(&request(&g, json!({"nodeBudget": 5, "edgeData": true})));
    assert_valid(&o);
    assert_eq!(o["ids"].as_array().unwrap().len(), 5);
    let rest = o["cut"]["rest"].as_u64().unwrap() as usize;
    assert_eq!(o["ids"][rest], "cut:rest");
    assert_eq!(o["labels"][rest], "+36 more");
    assert_eq!(
        o["kinds"][o["kind"][rest].as_u64().unwrap() as usize],
        "aggregate"
    );
    assert_eq!(o["cut"]["total"].as_u64().unwrap(), 46);
    // Its content is hidden below it.
    let at = o["cut"]["collapsed"]
        .as_array()
        .unwrap()
        .iter()
        .position(|c| c.as_u64().unwrap() as usize == rest)
        .unwrap();
    assert_eq!(o["cut"]["hidden"][at], 36);
    // `expand: ["cut:rest"]` shows every root.
    let e = answer(&request(
        &g,
        json!({"nodeBudget": 5, "expand": ["cut:rest"]}),
    ));
    assert!(e["cut"].get("rest").is_none());
    assert!(
        e["cut"].get("expandIgnored").is_none(),
        "cut:rest is honoured, not ignored: {}",
        e["cut"]
    );
    assert_eq!(e["ids"].as_array().unwrap().len(), 40);
    assert_eq!(
        answer(&request(
            &g,
            json!({"nodeBudget": 5, "threads": 4, "edgeData": true})
        )),
        {
            let mut again = o.clone();
            again["cut"] = again["cut"].clone();
            again
        }
    );
}

#[test]
fn combinations_the_cut_cannot_keep_are_refused() {
    let g = graph(2, 2, 3);
    for extra in [
        json!({"workBudget": 1000}),
        json!({"containerStats": true}),
        json!({"edgeIds": true}),
        json!({"shownBy": true}),
        json!({"start": {"fill": ["t0"]}}),
        json!({"nodeBudget": 0}),
    ] {
        let mut extra = extra;
        if extra.get("nodeBudget").is_none() {
            extra["nodeBudget"] = json!(5);
        }
        let r = run(&request(&g, extra.clone()));
        assert_eq!(r["ok"], false, "{extra}");
    }
    // `refines` needs a session.
    let r = run(&request(
        &g,
        json!({"nodeBudget": 5, "refines": {"epoch": 1, "n": 1}}),
    ));
    assert_eq!(r["ok"], false);
}

#[test]
fn a_session_refines_a_picture_by_its_version_and_refuses_a_stale_refinement() {
    let g = graph(4, 3, 8);
    let mut session = EngineSession::new();
    let first = session.run_value(&request(&g, json!({"nodeBudget": 10})));
    assert_eq!(first["ok"], true, "{first}");
    let v1 = first["overview"]["version"].clone();
    // The refinement continues from the picture by id: the nodes it shows again stay near their places.
    let second = session.run_value(
        &json!({"op": "overview", "options": serde_json::from_str::<Value>(OPTIONS).unwrap(),
        "nodeBudget": 60, "refines": v1, "start": {"carry": true}}),
    );
    assert_eq!(second["ok"], true, "{second}");
    let v2 = second["overview"]["version"].clone();
    assert_eq!(v2["epoch"], v1["epoch"]);
    assert!(v2["n"].as_u64() > v1["n"].as_u64());
    assert_valid(&second["overview"]);
    let shown = second["overview"]["ids"].as_array().unwrap().len();
    assert!((11..=60).contains(&shown), "{shown}");
    // A refinement of the first picture is stale now: refused, nothing applied, the session stays at v2.
    let stale = session.run_value(
        &json!({"op": "overview", "options": serde_json::from_str::<Value>(OPTIONS).unwrap(),
        "refines": v1, "start": {"carry": true}}),
    );
    assert_eq!(stale["ok"], false);
    assert_eq!(stale["stale"], true, "{stale}");
    // The last refinement: no budget, the whole picture, continued by id from the cut one.
    let full = session.run_value(
        &json!({"op": "overview", "options": serde_json::from_str::<Value>(OPTIONS).unwrap(),
        "refines": v2, "start": {"carry": true}, "positionsOnly": true}),
    );
    assert_eq!(full["ok"], true, "{full}");
    let whole = answer(&request(&g, json!({})));
    assert_eq!(
        full["overview"]["ids"], whole["ids"],
        "a whole overview, not positions only"
    );
    assert!(full["overview"].get("cut").is_none());
    assert!(full["overview"]["version"]["n"].as_u64() > v2["n"].as_u64());
    assert_valid(&full["overview"]);
    // A by-index continuation of a cut overview is refused (its arrays are not those of the hierarchy).
    let mut other = EngineSession::new();
    other.run_value(&request(&g, json!({"nodeBudget": 10})));
    let by_index = other.run_value(&json!({"op": "overview", "options": serde_json::from_str::<Value>(OPTIONS).unwrap(), "start": {}}));
    assert_eq!(by_index["ok"], false, "{by_index}");
}

#[test]
fn a_version_of_another_session_life_is_stale_even_with_the_same_count() {
    let g = graph(4, 3, 8);
    let opts = serde_json::from_str::<Value>(OPTIONS).unwrap();
    let mut a = EngineSession::new();
    let first = a.run_value(&request(&g, json!({"nodeBudget": 10})));
    let old = first["overview"]["version"].clone();
    // Another session reaches the same count; its epoch differs, so the old version names nothing there.
    let mut b = EngineSession::new();
    let other = b.run_value(&request(&g, json!({"nodeBudget": 10})));
    assert_eq!(other["overview"]["version"]["n"], old["n"]);
    assert_ne!(other["overview"]["version"]["epoch"], old["epoch"]);
    let stale = b.run_value(&json!({"op": "overview", "options": opts, "nodeBudget": 40, "refines": old, "start": {"carry": true}}));
    assert_eq!(stale["stale"], true, "{stale}");
    // The same session given a graph again starts a new life: the version of the one before is refused.
    let again = a.run_value(&request(&g, json!({"nodeBudget": 10})));
    assert_ne!(again["overview"]["version"]["epoch"], old["epoch"]);
    let stale = a.run_value(&json!({"op": "overview", "options": opts, "nodeBudget": 40, "refines": old, "start": {"carry": true}}));
    assert_eq!(stale["stale"], true, "{stale}");
    // A malformed version is an error, not a stale answer.
    let bad =
        a.run_value(&json!({"op": "overview", "options": opts, "nodeBudget": 40, "refines": 3}));
    assert_eq!(bad["ok"], false);
    assert!(bad.get("stale").is_none());
}

#[test]
fn a_node_named_like_the_gathering_container_is_refused_with_a_budget() {
    let mut g = graph(3, 2, 3);
    g["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "cut:rest", "kind": "fn", "label": "x"}));
    let r = run(&request(&g, json!({"nodeBudget": 2})));
    assert_eq!(r["ok"], false);
    assert!(r["error"].as_str().unwrap().contains("cut:rest"), "{r}");
    // Without a budget it is an ordinary node.
    assert_eq!(run(&request(&g, json!({})))["ok"], true);
}

/// Provisional (#555): a large overview without a budget says that a budget would help; the answer is otherwise the same, a budget
/// (or a small graph) carries no hint.
#[test]
fn a_large_overview_without_a_budget_carries_a_hint() {
    let small = answer(&request(&graph(3, 3, 6), json!({})));
    assert!(small.get("hint").is_none(), "{}", small["hint"]);
    let g = graph(20, 20, 50);
    let whole = answer(&request(&g, json!({})));
    let n = whole["ids"].as_array().unwrap().len();
    assert!(n >= 20_000, "{n}");
    assert_eq!(
        whole["hint"],
        json!({"nodes": n, "suggestedNodeBudget": 2000})
    );
    // With a budget, the hint is gone, and the cut answer is the one of a budget.
    let cut = answer(&request(&g, json!({"nodeBudget": 2000})));
    assert!(cut.get("hint").is_none() && cut["cut"]["total"] == n as u64);
    // The answer without the hint is the whole one: a budget holding everything shows the same nodes.
    let all = answer(&request(&g, json!({"nodeBudget": 1000000})));
    assert_eq!(all["ids"], whole["ids"]);
    assert_eq!(all["x"], whole["x"]);
}

/// Provisional (#555): the last step of a progressive sequence has no budget and continues the cut one (`refines`, `start.carry`); the
/// host followed the advice already, so the whole answer carries no hint.
#[test]
fn the_unbudgeted_last_step_of_a_progressive_sequence_carries_no_hint() {
    let g = graph(20, 20, 50);
    let opts = serde_json::from_str::<Value>(OPTIONS).unwrap();
    let mut session = EngineSession::new();
    let first = session.run_value(&request(&g, json!({"nodeBudget": 2000})));
    assert_eq!(first["ok"], true, "{first}");
    let v1 = first["overview"]["version"].clone();
    assert!(first["overview"].get("hint").is_none());
    let full = session.run_value(
        &json!({"op": "overview", "options": opts, "refines": v1, "start": {"carry": true}}),
    );
    assert_eq!(full["ok"], true, "{full}");
    assert!(full["overview"]["ids"].as_array().unwrap().len() >= 20_000);
    assert!(full["overview"].get("cut").is_none());
    assert!(
        full["overview"].get("hint").is_none(),
        "{}",
        full["overview"]["hint"]
    );
}
