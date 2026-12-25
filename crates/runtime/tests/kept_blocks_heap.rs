//! Provisional (#1219): a linked list keeps the blocks it was made from (`SharedVec`, ADR 0053 amendment "changed entries"):
//! `memory` and `maxBytes` count them.
//!
//! A binary of its own: it installs a counting global allocator (the core has none), so no other test shares it.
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

const NODES: usize = 3000;
const EDGES: usize = 6000;

fn graph(kind: impl Fn(usize) -> &'static str) -> Value {
    let nodes: Vec<Value> = (0..NODES)
        .map(|i| {
            // The first hundred are containers, so the drawing shows only them.
            let parent = (i >= 100).then(|| format!("n{}", i % 100));
            json!({"id": format!("n{i}"), "kind": "fn", "label": format!("Node {i}"), "parentId": parent})
        })
        .collect();
    let edges: Vec<Value> = (0..EDGES)
        .map(|i| {
            json!({"id": format!("e{i}"), "kind": kind(i), "source": format!("n{}", i % NODES),
                "target": format!("n{}", (i * 7 + 1) % NODES)})
        })
        .collect();
    json!({"nodes": nodes, "edges": edges})
}

fn run(s: &mut EngineSession, request: Value) -> Value {
    let a: Value = serde_json::from_str(&s.run(&request.to_string())).unwrap();
    assert_eq!(a["ok"], true, "{a}");
    a
}

fn import(graph: Value) -> EngineSession {
    let mut s = EngineSession::default();
    run(
        &mut s,
        json!({"op": "import", "graph": graph, "limit": 10000,
            "options": {"levelOfDetail": {"depth": 0}}}),
    );
    s
}

/// Changes the kind of one edge: the lists are held by the revision before, so the edge list is linked to it.
fn change(s: &mut EngineSession) {
    let revision = run(s, json!({"op": "memory"}))["revision"].clone();
    run(
        s,
        json!({"op": "patch", "baseRevision": revision,
            "patch": {"changeEdges": [{"id": "e1", "kind": "uses"}]}}),
    );
}

fn part(memory: &Value, name: &str) -> u64 {
    memory["parts"][name].as_u64().unwrap_or(0)
}

#[test]
fn memory_and_max_bytes_count_the_blocks_a_changed_list_keeps() {
    let mut s = import(graph(|_| "call"));
    let before = run(&mut s, json!({"op": "memory"}));
    let model_before = run(&mut s, json!({"op": "sessionLimit", "maxBytes": null}))["bytes"]
        .as_u64()
        .unwrap();
    assert_eq!(part(&before, "keptBlocks"), 0);
    let live_before = LIVE.load(Relaxed);
    change(&mut s);
    let live = (LIVE.load(Relaxed) - live_before) as u64;
    let after = run(&mut s, json!({"op": "memory"}));
    let model = run(&mut s, json!({"op": "sessionLimit", "maxBytes": null}))["bytes"]
        .as_u64()
        .unwrap();
    // The old array of edge headers stays.
    let headers = (EDGES * std::mem::size_of::<arqlet_model::Edge>()) as u64;
    let kept = part(&after, "keptBlocks");
    assert!(live >= headers, "live {live}, headers {headers}");
    assert!(kept >= headers, "kept {kept}, headers {headers}: {after}");
    assert!(kept <= live + live / 4, "kept {kept}, live {live}");
    // The portable model: a fixed size per kept header (96 per edge).
    assert!(
        model >= model_before + 96 * EDGES as u64,
        "{model_before} {model}"
    );
    // The categories still add up.
    let total = after["total"].as_u64().unwrap();
    let parts: u64 = after["parts"]
        .as_object()
        .unwrap()
        .values()
        .map(|v| v.as_u64().unwrap())
        .sum();
    assert_eq!(total, parts, "{after}");

    // A limit that the lists without their kept blocks would hold: the same write is refused, and nothing changed.
    let mut capped = import(graph(|_| "call"));
    run(
        &mut capped,
        json!({"op": "sessionLimit", "maxBytes": model_before + 48 * EDGES as u64}),
    );
    let held = run(&mut capped, json!({"op": "memory"}));
    let refused: Value = serde_json::from_str(
        &capped.run(
            &json!({"op": "patch", "baseRevision": held["revision"],
                "patch": {"changeEdges": [{"id": "e1", "kind": "uses"}]}})
            .to_string(),
        ),
    )
    .unwrap();
    assert_eq!(refused["error"], "tooLarge", "{refused}");
    assert_eq!(
        run(&mut capped, json!({"op": "memory"}))["revision"],
        held["revision"]
    );
}
