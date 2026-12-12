//! Provisional (#554): the live heap after lens views open, are laid out and close returns to what it was before they opened.
//!
//! A binary of its own: it installs a counting global allocator (the core has none), so no other test counts in it. The requests go
//! through `SharedViewStore`, the layer the Node adapter's `openSource`, `openView`, `view.overview` and `closeView` call. This
//! counts live bytes (what the engine still holds), not the resident set: freed pages the system allocator keeps are for the host's
//! `trimMemory` (`benchmarks/results/lens-view-close-20261212.md`).
use arqlet_runtime::shared_views::SharedViewStore;
use serde_json::{json, Map, Value};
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

const NODES: usize = 4000;

/// A graph with two container levels and three lenses (by containment, by node kind, both).
fn request() -> String {
    let kinds = ["service", "module", "function", "type"];
    let mut nodes: Vec<Value> = Vec::new();
    let mut paths: Vec<(String, String, [String; 2])> = Vec::new();
    for i in 0..4 {
        nodes.push(json!({"id": format!("t{i}"), "kind": "folder", "label": format!("Top {i}"), "parentId": null}));
    }
    for i in 0..40 {
        nodes.push(json!({"id": format!("m{i}"), "kind": "folder", "label": format!("Mid {i}"), "parentId": format!("t{}", i % 4)}));
    }
    for i in 0..NODES {
        let kind = kinds[i % kinds.len()];
        let p = [format!("t{}", (i % 40) % 4), format!("m{}", i % 40)];
        nodes.push(json!({"id": format!("n{i}"), "kind": kind, "label": format!("Node {i}"), "parentId": p[1]}));
        paths.push((format!("n{i}"), kind.to_string(), p));
    }
    let mut seed: u64 = 7;
    let mut next = || {
        seed = (seed * 1103515245 + 12345) % 2147483648;
        (seed as f64 / 2147483648.0 * NODES as f64) as usize
    };
    let edges: Vec<Value> = (0..NODES * 3 / 2)
        .map(|i| json!({"id": format!("e{i}"), "kind": "calls", "source": format!("n{}", next()), "target": format!("n{}", next())}))
        .collect();
    let lens = |name: &str| {
        let mut groups = Map::new();
        for (id, kind, p) in &paths {
            let path = match name {
                "tree" => json!(p),
                "kind" => json!([format!("k:{kind}")]),
                _ => json!([format!("k:{kind}"), p[0], p[1]]),
            };
            groups.insert(id.clone(), path);
        }
        json!({"groups": groups})
    };
    json!({"graph": {"nodes": nodes, "edges": edges},
        "lenses": {"tree": lens("tree"), "kind": lens("kind"), "both": lens("both")}})
    .to_string()
}

fn parse(text: &str) -> Value {
    let v: Value = serde_json::from_str(text).unwrap();
    assert_eq!(v["ok"], true, "{v}");
    v
}

fn live() -> usize {
    LIVE.load(Relaxed)
}

/// One round: open the three lens views, lay each out, close them in reverse order. Answers the live heap open and closed.
fn round(store: &SharedViewStore, source: u64) -> (usize, usize) {
    let mut views = Vec::new();
    for lens in ["tree", "kind", "both"] {
        let opened = parse(&store.open_view(source, &json!({"lens": lens}).to_string()));
        let view = opened["view"].as_u64().unwrap();
        parse(&store.view_run(
            view,
            &json!({"op": "overview", "options": {"communities": 0}}).to_string(),
        ));
        views.push(view);
    }
    let open = live();
    for view in views.into_iter().rev() {
        assert!(store.close_view(view));
    }
    (open, live())
}

/// The only `#[test]` of this binary: the counter is process-wide, so a second test running beside it would add to it and break
/// every bound below.
#[test]
fn live_heap_returns_to_the_source_after_lens_views_close() {
    let text = request();
    // Warm-up: a first source opens, draws and closes, so what the process keeps for good (lazily built tables, the allocator's
    // own bookkeeping) is in the baseline and is not counted against the second.
    {
        let warm = SharedViewStore::with_limit(None);
        let id = parse(&warm.open_source(&text))["source"].as_u64().unwrap();
        round(&warm, id);
        assert!(warm.close_source(id));
    }
    // The request's text is held until the source is open. `capacity` is what the allocator counted for it (a `String` may hold
    // more than its length), so subtracting it leaves what the process held without the text; `text` is one allocation, so the
    // subtraction cannot underflow.
    let before_open = live() - text.capacity();
    let store = SharedViewStore::with_limit(None);
    let source = parse(&store.open_source(&text))["source"].as_u64().unwrap();
    drop(text);
    let source_alone = live();
    assert!(source_alone > before_open);

    let (open, closed) = round(&store, source);
    eprintln!("before {before_open} source {source_alone} open {open} closed {closed}");
    assert!(
        open > source_alone,
        "the views hold nothing: {open} B <= {source_alone} B"
    );
    let own = open - source_alone;
    assert!(
        own > source_alone / 20,
        "three laid out lens views hold something ({own} B over {source_alone} B)"
    );
    // What is left after the close is within 2 % of the source's own weight, not a share of what the views held (before #554 the
    // source's derived data stayed: about a third of the open total).
    let bound = source_alone / 50;
    assert!(
        closed.abs_diff(source_alone) <= bound,
        "closed {closed} B, source alone {source_alone} B, bound {bound} B (open {open} B)"
    );
    // Repeating does not accumulate: each round ends where the one before ended (measured drift: 1.4 KB).
    let mut previous = closed;
    for _ in 0..2 {
        let (_, again) = round(&store, source);
        assert!(
            again.abs_diff(previous) <= 4 * 1024,
            "round ends at {again} B, the one before at {previous} B"
        );
        previous = again;
    }
    assert!(store.close_source(source));
    let after = live();
    eprintln!("after closeSource {after}");
    assert!(
        after <= before_open + 8 * 1024,
        "closing the source leaves {after} B against {before_open} B before opening"
    );
}
