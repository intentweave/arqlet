//! Provisional (#460): the search over the candidate divisions of a level prepares fewer candidates and chooses what the
//! linear search chose. The linear search (every candidate prepared, compared after preparing) is kept as the reference
//! (`arqlet_runtime::set_linear_search`); the answers of an import (snapshot, options, the report of the detail tier) are
//! compared byte for byte, over seeded random graphs like those of `edges_budget` and `detail_tiers` and some dense cases.
use arqlet_runtime::{dispatch, set_linear_search, take_prepared_candidates};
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

fn flat(packages: usize, degree: usize, seed: u64) -> Value {
    let mut rng = Rng(seed);
    let nodes: Vec<Value> = (0..packages)
        .map(|p| json!({"id": format!("p{p:03}"), "kind": "package", "label": format!("p{p}")}))
        .collect();
    let mut edges = Vec::new();
    for p in 0..packages {
        for k in 0..degree {
            let q = if rng.next(100) < 80 {
                p / 8 * 8 + rng.next(8)
            } else {
                rng.next(packages)
            } % packages;
            edges.push(json!({"id": format!("e{p}-{k}"), "kind": "calls", "source": format!("p{p:03}"), "target": format!("p{q:03}")}));
        }
    }
    edges.push(json!({"id": "loop", "kind": "calls", "source": "p000", "target": "p000"}));
    edges.push(json!({"id": "twin", "kind": "calls", "source": "p001", "target": "p002"}));
    edges.push(json!({"id": "twin2", "kind": "calls", "source": "p001", "target": "p002"}));
    edges.push(json!({"id": "loose", "kind": "calls", "source": "p003", "target": null}));
    json!({"nodes": nodes, "edges": edges})
}

/// Packages of unequal width (3 to 40 files each) with edges inside and across: containers of many sizes, so that many
/// thresholds divide differently.
fn uneven(packages: usize, seed: u64) -> Value {
    let mut rng = Rng(seed);
    let mut nodes = Vec::new();
    let mut files: Vec<String> = Vec::new();
    for p in 0..packages {
        let pid = format!("p{p:03}");
        nodes.push(json!({"id": pid, "kind": "package", "label": pid}));
        for f in 0..3 + rng.next(38) {
            let id = format!("{pid}f{f:02}");
            nodes.push(json!({"id": id, "kind": "file", "label": id, "parentId": pid}));
            files.push(id);
        }
    }
    let mut edges = Vec::new();
    for i in 0..files.len() * 3 {
        let a = rng.next(files.len());
        let b = if rng.next(100) < 70 {
            (a / 8 * 8 + rng.next(8)) % files.len()
        } else {
            rng.next(files.len())
        };
        edges.push(
            json!({"id": format!("e{i}"), "kind": "calls", "source": files[a], "target": files[b]}),
        );
    }
    edges.push(json!({"id": "loop", "kind": "calls", "source": files[0], "target": files[0]}));
    json!({"nodes": nodes, "edges": edges})
}

fn answer(graph: &Value, limit: usize, options: &Value) -> String {
    dispatch(
        &json!({"op": "import", "graph": graph, "limit": limit, "options": options}).to_string(),
    )
}

/// The import with the linear search and with the search of the engine: the same answer; returns the candidates each prepared.
fn both(graph: &Value, limit: usize, options: &Value) -> (usize, usize) {
    take_prepared_candidates();
    set_linear_search(true);
    let linear = answer(graph, limit, options);
    set_linear_search(false);
    let linear_prepared = take_prepared_candidates();
    let fast = answer(graph, limit, options);
    let fast_prepared = take_prepared_candidates();
    assert!(linear.contains("\"ok\":true"), "{:.300}", linear);
    assert!(linear == fast, "the answers differ for {options}");
    assert!(fast_prepared <= linear_prepared);
    (fast_prepared, linear_prepared)
}

fn bind(edges: usize) -> Value {
    json!({"levelOfDetail": {"edges": edges, "edgesBindCommunities": true}, "liftEdges": true})
}

fn auto(target_ms: u64) -> Value {
    json!({"levelOfDetail": {"detail": "auto", "detailTargetMs": target_ms}, "liftEdges": true})
}

#[test]
fn the_search_chooses_what_the_linear_search_chose_and_prepares_fewer_candidates() {
    let mut rng = Rng(7);
    let (mut fast, mut linear) = (0, 0);
    for case in 0..4 {
        let flat_graph = flat(24 + rng.next(60), 2 + rng.next(6), 3000 + case);
        let uneven_graph = uneven(20 + rng.next(30), 4000 + case);
        for graph in [&flat_graph, &uneven_graph] {
            let nodes = graph["nodes"].as_array().unwrap().len();
            // The whole graph, and a limit that drops nodes (the selection differs between thresholds then).
            for limit in [10_000, nodes * 2 / 3] {
                for options in [bind(15 + rng.next(80)), auto(1), auto(30), auto(250)] {
                    let (f, l) = both(graph, limit, &options);
                    fast += f;
                    linear += l;
                }
            }
        }
    }
    assert!(fast < linear, "{fast} prepared against {linear}");
}

#[test]
fn a_dense_view_is_prepared_once_for_every_division_it_has() {
    // 200 packages in one flat level: thresholds 199, 99, 49, ... divide the same single container.
    let graph = flat(200, 8, 5);
    let (fast, linear) = both(&graph, 10_000, &auto(1));
    assert!(fast < linear, "{fast} against {linear}");
    // Options with their own `communities`, a limit below the node count and groups: the answer of the linear search.
    let own = json!({"communities": 20, "levelOfDetail": {"detail": "auto", "detailTargetMs": 1}});
    both(&graph, 10_000, &own);
    let nodes = graph["nodes"].as_array().unwrap().len();
    both(&graph, nodes / 2, &bind(40));
    let mut grouped = bind(40);
    grouped["groups"] = json!({"p000": ["G"], "p001": ["G"], "p002": ["G"]});
    both(&graph, 10_000, &grouped);
}

/// Where the guard turns the skip off the search is the linear search itself: the same answer and as many candidates.
fn guarded(graph: &Value, limit: usize, options: &Value) {
    let (fast, linear) = both(graph, limit, options);
    assert_eq!(fast, linear, "a skip where the guard forbids it: {options}");
}

/// Three levels (package, directory, file), the directories of unequal width.
fn three_levels(packages: usize, seed: u64) -> Value {
    let mut rng = Rng(seed);
    let (mut nodes, mut files) = (Vec::new(), Vec::new());
    for p in 0..packages {
        let pid = format!("p{p:03}");
        nodes.push(json!({"id": pid, "kind": "package", "label": pid}));
        for d in 0..2 + rng.next(10) {
            let did = format!("{pid}d{d}");
            nodes.push(json!({"id": did, "kind": "dir", "label": did, "parentId": pid}));
            for f in 0..2 + rng.next(30) {
                let id = format!("{did}f{f:02}");
                nodes.push(json!({"id": id, "kind": "file", "label": id, "parentId": did}));
                files.push(id);
            }
        }
    }
    let mut edges = Vec::new();
    for i in 0..files.len() * 3 {
        let (a, b) = (rng.next(files.len()), rng.next(files.len()));
        edges.push(
            json!({"id": format!("e{i}"), "kind": "calls", "source": files[a], "target": files[b]}),
        );
    }
    json!({"nodes": nodes, "edges": edges})
}

#[test]
fn the_guard_turns_the_skip_off_for_groups_partial_priority_and_a_bounded_selection() {
    let mut graph = flat(120, 6, 21);
    graph["memberships"] = json!({"dimensions": [{"id": "team", "groups": [
        {"id": "a", "members": ["p000", "p001", "p002", "p003"]}, {"id": "b", "members": ["p004", "p005"]}]}]});
    for base in [auto(1), bind(30)] {
        let with = |key: &str, value: Value| {
            let mut o = base.clone();
            o[key] = value;
            o
        };
        guarded(
            &graph,
            10_000,
            &with("groups", json!({"p000": ["G"], "p001": ["G"]})),
        );
        guarded(&graph, 10_000, &with("partial", json!({"p000": ["p001"]})));
        guarded(
            &graph,
            10_000,
            &with(
                "groupingPriority",
                json!([{"by": "team"}, {"by": "parent"}]),
            ),
        );
        // A limit under the boxes of every candidate's view: the selection drops nodes in each (limit 3); a limit that drops
        // them in some only (20) gives the linear search's answer, so a candidate is never skipped on counts alone.
        guarded(&graph, 3, &base);
        both(&graph, 20, &base);
    }
}

#[test]
fn compaction_hubs_algorithm_levels_and_threads_give_the_linear_searchs_answer() {
    let uneven_graph = uneven(30, 77);
    let deep = three_levels(12, 78);
    for graph in [&uneven_graph, &deep] {
        for base in [auto(1), bind(40)] {
            let with = |key: &str, value: Value| {
                let mut o = base.clone();
                o[key] = value;
                o
            };
            both(graph, 10_000, &base);
            both(
                graph,
                10_000,
                &with("hidden", json!({"nodeKinds": ["file"], "compact": true})),
            );
            both(graph, 10_000, &with("communityHubs", json!({"top": 0.1})));
            both(graph, 10_000, &with("communityAlgorithm", json!("leiden")));
        }
    }
    // The chosen view refines identically for one and four threads (target 20 ms: with the estimate of 2026-12-06 the 30 ms view is over the refinement size limit).
    let snapshot: Value = serde_json::from_str(&answer(&deep, 10_000, &auto(20))).unwrap();
    let snapshot = snapshot["snapshot"].clone();
    let refine = |threads: u32| -> Value {
        serde_json::from_str(&dispatch(
            &json!({"op": "refine", "snapshot": snapshot, "threads": threads,
                "expectedRevision": snapshot["revision"],
                "expectedLayoutVersion": snapshot["layoutVersion"].as_u64().unwrap_or(0)})
            .to_string(),
        ))
        .unwrap()
    };
    let (one, four) = (refine(1), refine(4));
    assert_eq!(one["ok"], json!(true), "{}", one["error"]);
    assert_eq!(one["snapshot"], four["snapshot"]);
}

/// Packages with uniformly random links (no blocks): Louvain's clusters are few and dense, so the clusters are divided again
/// (#469, `communityLinks`) and the nested structure is the same for every threshold of the search.
fn uniform(packages: usize, degree: usize, seed: u64) -> Value {
    let mut rng = Rng(seed);
    let nodes: Vec<Value> = (0..packages)
        .map(|p| json!({"id": format!("p{p:03}"), "kind": "package", "label": format!("p{p}")}))
        .collect();
    let mut edges = Vec::new();
    for p in 0..packages {
        for k in 0..degree {
            let q = (p + 1 + rng.next(packages - 1)) % packages;
            edges.push(json!({"id": format!("e{p}-{k}"), "kind": "calls", "source": format!("p{p:03}"), "target": format!("p{q:03}")}));
        }
    }
    json!({"nodes": nodes, "edges": edges})
}

#[test]
fn dense_clusters_divided_again_keep_the_skip_exact() {
    let graph = uniform(400, 12, 31);
    let nodes = graph["nodes"].as_array().unwrap().len();
    for limit in [10_000, nodes * 2 / 3] {
        for options in [bind(40), bind(150), auto(1), auto(30)] {
            both(&graph, limit, &options);
        }
    }
    // The choice records the budget the clusters were divided by.
    let snapshot: Value = serde_json::from_str(&answer(&graph, 10_000, &bind(150))).unwrap();
    assert_eq!(
        snapshot["snapshot"]["options"]["communityLinks"],
        json!(150)
    );
}
