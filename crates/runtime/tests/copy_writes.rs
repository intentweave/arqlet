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

/// Provisional (#580, ADR 0053 amendment "now writes on chunks"): random streams of writes, `copy` against `inPlace`. A write that
/// only appends nodes or edges does not copy the lists the published revision holds (`SharedVec::append`: the two revisions share
/// one storage); the answers, the exports and the layouts must be the bytes the in-place session gives, with cycles, self-loops,
/// parallel edges, removals, label changes and moves to another parent, immediate and deferred layouts.
#[test]
fn random_write_streams_copy_equals_in_place() {
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self, bound: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((self.0 >> 33) as usize) % bound.max(1)
        }
    }
    fn pick(rng: &mut Lcg, l: &[String]) -> String {
        l[rng.next(l.len())].clone()
    }
    for options in [json!({}), json!({"communities": 8})] {
        for seed in 0..6u64 {
            let mut rng = Lcg(seed + 1);
            let store = SharedSessionStore::default();
            let copy = store.open_with(Writes::Copy);
            let in_place = store.open_with(Writes::InPlace);
            let import = json!({"op": "import", "graph": graph(), "limit": 1000, "options": options, "layout": "now"}).to_string();
            assert_eq!(store.run(copy, &import), store.run(in_place, &import));
            let mut fresh = 0usize;
            let mut accepted = 0;
            for step in 0..24 {
                let exported: Value =
                    serde_json::from_str(&store.run(copy, r#"{"op":"export"}"#)).unwrap();
                let snapshot = &exported["snapshot"];
                let graph = if snapshot["sourceGraph"].is_null() {
                    &snapshot["graph"]
                } else {
                    &snapshot["sourceGraph"]
                };
                let ids = |key: &str| -> Vec<String> {
                    graph[key]
                        .as_array()
                        .map(|l| {
                            l.iter()
                                .filter(|n| n["kind"] != "community")
                                .filter_map(|n| n["id"].as_str().map(String::from))
                                .collect()
                        })
                        .unwrap_or_default()
                };
                let (nodes, edges) = (ids("nodes"), ids("edges"));
                assert!(!nodes.is_empty(), "seed {seed} step {step}: {exported}");
                let patch = match rng.next(6) {
                    // New nodes under existing ones (and under each other), with edges between old and new ends, a self-loop and
                    // a parallel edge among them.
                    0 | 1 => {
                        let mut added: Vec<String> = Vec::new();
                        let mut new_nodes = Vec::new();
                        for _ in 0..1 + rng.next(4) {
                            fresh += 1;
                            let id = format!("r{fresh}");
                            let parent = match rng.next(3) {
                                0 => None,
                                1 if !added.is_empty() => Some(pick(&mut rng, &added)),
                                _ => Some(pick(&mut rng, &nodes)),
                            };
                            new_nodes.push(
                                json!({"id": id, "kind": "fn", "label": id, "parentId": parent}),
                            );
                            added.push(id);
                        }
                        let all: Vec<String> = nodes.iter().chain(&added).cloned().collect();
                        let mut new_edges = Vec::new();
                        for _ in 0..rng.next(4) {
                            fresh += 1;
                            let a = pick(&mut rng, &all);
                            let b = if rng.next(4) == 0 {
                                a.clone()
                            } else {
                                pick(&mut rng, &all)
                            };
                            new_edges.push(json!({"id": format!("re{fresh}"), "kind": "calls", "source": a, "target": b}));
                            if rng.next(3) == 0 {
                                fresh += 1;
                                new_edges.push(json!({"id": format!("re{fresh}"), "kind": "calls", "source": a, "target": b}));
                            }
                        }
                        json!({"nodes": new_nodes, "edges": new_edges})
                    }
                    2 => {
                        let mut new_edges = Vec::new();
                        for _ in 0..1 + rng.next(3) {
                            fresh += 1;
                            let (a, b) = (pick(&mut rng, &nodes), pick(&mut rng, &nodes));
                            new_edges.push(json!({"id": format!("re{fresh}"), "kind": "uses", "source": a, "target": b}));
                        }
                        json!({"edges": new_edges})
                    }
                    3 => {
                        json!({"changeNodes": [{"id": pick(&mut rng, &nodes), "label": format!("l{step}")}]})
                    }
                    // A move under an earlier node of the list (so that no containment cycle is made).
                    4 => {
                        let i = 1 + rng.next(nodes.len().saturating_sub(1));
                        let to = nodes[rng.next(i)].clone();
                        json!({"changeNodes": [{"id": nodes[i], "parentId": to}]})
                    }
                    _ if rng.next(2) == 0 && !edges.is_empty() => {
                        json!({"removeEdges": [pick(&mut rng, &edges)]})
                    }
                    _ => json!({"removeNodes": [pick(&mut rng, &nodes)]}),
                };
                let layout = if rng.next(3) == 0 { "defer" } else { "now" };
                let request = json!({"op": "patch", "patch": patch, "layout": layout}).to_string();
                let (a, b) = (store.run(copy, &request), store.run(in_place, &request));
                assert_eq!(
                    a, b,
                    "seed {seed} step {step}, options {options}, patch {patch}"
                );
                accepted += usize::from(a.contains("\"ok\":true"));
                if step % 5 == 4 {
                    let layout = r#"{"op":"layout"}"#;
                    assert_eq!(
                        store.run(copy, layout),
                        store.run(in_place, layout),
                        "layout, seed {seed} step {step}"
                    );
                }
                let export = r#"{"op":"export"}"#;
                assert_eq!(
                    store.run(copy, export),
                    store.run(in_place, export),
                    "export, seed {seed} step {step}"
                );
            }
            assert!(
                accepted >= 14,
                "seed {seed}: only {accepted} of 24 writes were accepted"
            );
        }
    }
}

/// Provisional (#580, ADR 0053 amendment "changed entries"): changes by index and removals on the `copy` path, and the same writes
/// after deferred ones (the flat form made from the chunks), share the strings of the other entries with the revisions before. A
/// pinned revision reads the same however many such writes follow, the answers are those of the `inPlace` session (which edits
/// lists of its own), and the thread count changes nothing.
#[test]
fn held_revisions_stay_while_changes_and_removals_share_their_entries() {
    let patch = |k: usize| -> Value {
        match k % 6 {
            0 => {
                json!({"changeNodes": [{"id": format!("n{}", 1 + k % 40), "label": format!("l{k}")}, {"id": "n2", "kind": "method"}]})
            }
            1 => {
                json!({"changeEdges": [{"id": format!("e{}", 1 + k % 40), "kind": format!("k{k}"), "weight": 2}]})
            }
            2 => json!({"removeEdges": [format!("e{}", 59 - k / 6)]}),
            3 => {
                json!({"nodes": [{"id": format!("h{k}"), "kind": "fn", "label": "h", "parentId": "a"}],
                        "edges": [{"id": format!("he{k}"), "kind": "calls", "source": format!("h{k}"), "target": "n3"},
                                  {"id": format!("hl{k}"), "kind": "calls", "source": format!("h{k}"), "target": format!("h{k}")}]})
            }
            4 => json!({"removeNodes": [format!("h{}", k - 1)]}),
            _ => json!({"changeEdges": [{"id": "par", "source": "n5", "target": "n6"}]}),
        }
    };
    let reads = [
        r#"{"op":"exportRows","limit":100000}"#,
        r#"{"op":"content"}"#,
    ];
    let mut by_threads = Vec::new();
    for threads in [1, 4] {
        let store = SharedSessionStore::default();
        let copy = store.open_with(Writes::Copy);
        let in_place = store.open_with(Writes::InPlace);
        let import = json!({"op": "import", "graph": graph(), "limit": 1000, "options": {"threads": threads}, "layout": "now"})
            .to_string();
        assert_eq!(store.run(copy, &import), store.run(in_place, &import));
        let mut held = Vec::new();
        let mut answers = Vec::new();
        for k in 0..36 {
            // Stretches of deferred writes long enough to take the chunks, then `now` writes on the lists made from them.
            let layout = if k % 12 < 7 { "defer" } else { "now" };
            let request = json!({"op": "patch", "patch": patch(k), "layout": layout}).to_string();
            let (a, b) = (store.run(copy, &request), store.run(in_place, &request));
            assert_eq!(a, b, "write {k}, threads {threads}");
            assert!(a.contains("\"ok\":true"), "write {k}: {a}");
            answers.push(a);
            if k % 12 >= 7 || k % 12 == 0 {
                for read in reads {
                    let answer = store.run(copy, read);
                    assert_eq!(answer, store.run(in_place, read), "read after {k}");
                    if let Some(pinned) = store.pin_read(copy, read) {
                        held.push((read, pinned, answer));
                    }
                }
            }
        }
        assert!(held.len() > 10, "{} held", held.len());
        for (read, pinned, answer) in &held {
            assert_eq!(
                &store.run_at(copy, pinned, read),
                answer,
                "a held revision changed, threads {threads}"
            );
        }
        by_threads.push(answers);
    }
    assert_eq!(by_threads[0], by_threads[1]);
}
