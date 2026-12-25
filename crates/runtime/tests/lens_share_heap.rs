//! #1132: the live heap that lens views of one session add, over the same members, for k = 1, 2 and 4 views.
//!
//! A binary of its own: it installs a counting global allocator, so no other test shares the process.
//! The measurement: `LENS_SHARE_SIZES=1000,4000 cargo test --profile fast -p arqlet-runtime --test lens_share_heap -- --ignored --nocapture`.
use arqlet_runtime::engine_session::EngineSession;
use serde_json::{json, Value};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

static LIVE: AtomicUsize = AtomicUsize::new(0);

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = System.alloc(layout);
        if !p.is_null() {
            LIVE.fetch_add(layout.size(), Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        System.dealloc(p, layout);
        LIVE.fetch_sub(layout.size(), Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let q = System.realloc(p, layout, size);
        if !q.is_null() {
            LIVE.fetch_add(size, Relaxed);
            LIVE.fetch_sub(layout.size(), Relaxed);
        }
        q
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn run(s: &mut EngineSession, r: Value) -> Value {
    let a: Value = serde_json::from_str(&s.run(&r.to_string())).unwrap();
    assert_eq!(a["ok"], true, "{a}");
    a
}

/// `m` members of four kinds in one block, a chain and as many cross links. Seed-free and fixed.
fn graph(m: usize) -> Value {
    let mut nodes = vec![json!({"id": "block", "kind": "block", "label": "block"})];
    let mut edges = vec![];
    for i in 0..m {
        let kind = ["service", "module", "function", "datatype"][i % 4];
        nodes.push(json!({"id": format!("member-{i:06}"), "kind": kind, "label": format!("Member number {i}"), "parentId": "block"}));
        if i > 0 {
            edges.push(json!({"id": format!("chain-{i:06}"), "kind": "calls", "source": format!("member-{:06}", i - 1), "target": format!("member-{i:06}")}));
        }
        if i % 2 == 0 {
            edges.push(json!({"id": format!("cross-{i:06}"), "kind": "reads", "source": format!("member-{i:06}"), "target": format!("member-{:06}", (i * 7 + 3) % m)}));
        }
    }
    json!({"nodes": nodes, "edges": edges})
}

/// The `n`th of the lenses of a set over the same members, all grouped by kind: `same` is one definition k times; `filters`
/// has two views that leave out an edge kind each. `whole` is `same` without `subgraph`, so the derived edges keep the source's
/// order and are the source's own list (a `subgraph` orders them by id).
fn lens(set: &str, n: usize, strategy: &str) -> Value {
    let mut lens = json!({"grouping": [{"by": "kind"}],
        "render": {"strategy": strategy, "as": "containers"},
        "subgraph": {"seeds": {"subtree": "block"}, "expand": {"hops": 0}}});
    match (set, n) {
        ("filters", 1) => lens["filter"] = json!({"edgeKinds": ["reads"]}),
        ("filters", 2) => lens["filter"] = json!({"edgeKinds": ["calls"]}),
        ("whole", _) => {
            lens.as_object_mut().unwrap().remove("subgraph");
        }
        _ => {}
    }
    lens
}

/// Live bytes after the import, and after each of the `k` views.
fn measure(m: usize, k: usize, set: &str, strategy: &str) -> Vec<(usize, Value)> {
    let mut s = EngineSession::new();
    run(
        &mut s,
        json!({"op": "import", "graph": graph(m), "limit": 100, "layout": "defer", "scene": false}),
    );
    // What the first view of a kind makes once in the process is made before the baseline.
    run(
        &mut s,
        json!({"op": "lens", "view": "warm", "lens": lens(set, 0, strategy)}),
    );
    run(&mut s, json!({"op": "lens", "close": "warm"}));
    let base = LIVE.load(Relaxed);
    (0..k)
        .map(|n| {
            run(
                &mut s,
                json!({"op": "lens", "view": format!("v{n}"), "lens": lens(set, n, strategy)}),
            );
            let live = LIVE.load(Relaxed) - base;
            let memory = run(&mut s, json!({"op": "memory"}));
            (live, memory["parts"]["lensViews"].clone())
        })
        .collect()
}

#[test]
#[ignore = "a measurement, not a check"]
fn measure_the_views_of_one_session() {
    let sizes: Vec<usize> = std::env::var("LENS_SHARE_SIZES")
        .unwrap_or_else(|_| "1000,4000".into())
        .split(',')
        .map(|s| s.parse().unwrap())
        .collect();
    println!("| views | strategy | members | k | live bytes added by the views | memory parts.lensViews |");
    println!("|---|---|---|---|---|---|");
    for (set, strategy) in [
        ("same", "layered"),
        ("filters", "layered"),
        ("whole", "layered"),
        ("same", "pack"),
    ] {
        for &m in &sizes {
            let rows = measure(m, 4, set, strategy);
            for k in [1, 2, 4] {
                println!(
                    "| {set} | {strategy} | {m} | {k} | {} | {} |",
                    rows[k - 1].0,
                    rows[k - 1].1
                );
            }
        }
    }
}

/// #1132 acceptance 1: further views of one lens over the same members add their own structures (boxes, routes, plans), not
/// copies of the members. Before the sharing every view added what the first did (four views: three times the first more); here
/// three further views add less than one and a half of it.
#[test]
fn further_views_over_the_same_members_add_their_own_structures_only() {
    for set in ["same", "whole"] {
        let rows = measure(300, 4, set, "layered");
        let (first, four) = (rows[0].0, rows[3].0);
        assert!(
            four - first < first * 3 / 2,
            "{set}: one view {first} B, four {four} B"
        );
    }
}
