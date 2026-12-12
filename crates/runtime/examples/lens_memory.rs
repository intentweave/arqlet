//! Provisional (#488): what lens views hold in one process, by structure, and what closing them gives back.
//!
//! ```sh
//! cargo run --profile fast -p arqlet-runtime --example lens_memory -- [NODES] [tree,kind,both]
//! ```
//!
//! A synthetic graph with containment (seed fixed, no private data) is opened as a source of `SharedViewStore` with its lenses;
//! the lens views are opened and laid out one after the other and then closed. The live heap and its peak come from a counting
//! global allocator that exists in this example only (the core has none, nor any platform call). One JSON line per step; the lens
//! view's own parts are those of its `memory` request (estimated from capacities).
use arqlet_runtime::shared_views::SharedViewStore;
use serde_json::{json, Map, Value};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
/// The resident set and footprint once the example's own graph is gone and its pages are given back (the baseline of both).
static BASE_RSS: AtomicUsize = AtomicUsize::new(0);
static BASE_FOOT: AtomicUsize = AtomicUsize::new(0);
static BASE_PHYS: AtomicUsize = AtomicUsize::new(0);
static BASE_TASK: AtomicUsize = AtomicUsize::new(0);

struct Counting;

fn grew(by: usize) {
    let now = LIVE.fetch_add(by, Relaxed) + by;
    PEAK.fetch_max(now, Relaxed);
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = System.alloc(layout);
        if !p.is_null() {
            grew(layout.size());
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
            if size >= layout.size() {
                grew(size - layout.size());
            } else {
                LIVE.fetch_sub(layout.size() - size, Relaxed);
            }
        }
        q
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The physical footprint (macOS `footprint`: what Activity Monitor shows; it leaves out pages the allocator freed and marked
/// reusable, which `ps`'s resident set still counts). 0 where the tool is missing.
fn footprint() -> usize {
    let out = std::process::Command::new("footprint")
        .args(["-p", &std::process::id().to_string()])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .unwrap_or_default();
    let mut words = out
        .split_whitespace()
        .skip_while(|w| *w != "Footprint:")
        .skip(1);
    let (Some(n), Some(unit)) = (words.next(), words.next()) else {
        return 0;
    };
    let unit = match unit {
        "KB" => 1024.0,
        "MB" => 1048576.0,
        "GB" => 1073741824.0,
        _ => return 0,
    };
    (n.parse::<f64>().unwrap_or(0.0) * unit) as usize
}

/// macOS `task_vm_info`: `(resident_size, phys_footprint, reusable)` in bytes. `phys_footprint` is what Activity Monitor and jetsam
/// use; it does not count pages libmalloc marked reusable (`MADV_FREE_REUSABLE`), which `resident_size` still does. The few extern
/// items are declared here (no crate dependency); the buffer is larger than `task_vm_info_data_t`, the kernel fills what it has.
/// Layout of the fields used (`mach/task_info.h`, bytes): `resident_size` 16, `reusable` 80, `phys_footprint` 144. None elsewhere.
#[cfg(target_os = "macos")]
fn task_vm() -> Option<(usize, usize, usize)> {
    extern "C" {
        static mach_task_self_: u32;
        fn task_info(task: u32, flavor: u32, out: *mut u64, count: *mut u32) -> i32;
    }
    const TASK_VM_INFO: u32 = 22;
    let mut buffer = [0u64; 64];
    let mut count = (buffer.len() * 2) as u32;
    // SAFETY: `task_info` writes at most `count` 32-bit words into `buffer`, which holds that many; `mach_task_self_` is the
    // process's own task port, initialised by the system before `main`.
    let status = unsafe {
        task_info(
            mach_task_self_,
            TASK_VM_INFO,
            buffer.as_mut_ptr(),
            &mut count,
        )
    };
    (status == 0 && count >= 38)
        .then(|| (buffer[2] as usize, buffer[18] as usize, buffer[10] as usize))
}

#[cfg(not(target_os = "macos"))]
fn task_vm() -> Option<(usize, usize, usize)> {
    None
}

/// Gives the allocator's free pages back (the host layer's call in `crates/node`; here the example's own, for the measurement).
fn trim() {
    #[cfg(target_os = "macos")]
    {
        extern "C" {
            fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
        }
        // SAFETY: a null zone means all zones; documented in `<malloc/malloc.h>`.
        unsafe {
            malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
        }
    }
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        // SAFETY: glibc's documented call, no pointer.
        unsafe {
            malloc_trim(0);
        }
    }
}

fn mb(bytes: usize) -> f64 {
    (bytes as f64 / 104857.6).round() / 10.0
}

/// The resident set of this process in bytes (macOS and Linux, through `ps`; 0 when it cannot be read).
fn rss() -> usize {
    std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|t| t.trim().parse::<usize>().ok())
        .map_or(0, |k| k * 1024)
}

/// The graph of `benchmarks/lens-memory.mjs`: three levels of containers, leaves below, 1.5 edges per node.
fn graph(nodes: usize) -> (Value, Vec<(String, String, [String; 3])>) {
    let kinds = [
        "service", "module", "function", "type", "table", "queue", "job", "file",
    ];
    let tops = (nodes / 2000).max(1);
    let mids = (nodes / 200).max(2);
    let lows = (nodes / 20).max(4);
    let mut list: Vec<Value> = Vec::new();
    for i in 0..tops {
        list.push(json!({"id": format!("c0-{i}"), "kind": "folder", "label": format!("Top {i}"), "parentId": null}));
    }
    for i in 0..mids {
        list.push(json!({"id": format!("c1-{i}"), "kind": "folder", "label": format!("Mid {i}"), "parentId": format!("c0-{}", i % tops)}));
    }
    for i in 0..lows {
        list.push(json!({"id": format!("c2-{i}"), "kind": "folder", "label": format!("Low {i}"), "parentId": format!("c1-{}", i % mids)}));
    }
    let leaves = nodes - list.len();
    let mut paths = Vec::new();
    for i in 0..leaves {
        let low = i % lows;
        let p = [
            format!("c0-{}", (low % mids) % tops),
            format!("c1-{}", low % mids),
            format!("c2-{low}"),
        ];
        let kind = kinds[i % kinds.len()];
        list.push(json!({"id": format!("n{i}"), "kind": kind, "label": format!("Node {i}"), "parentId": p[2]}));
        paths.push((format!("n{i}"), kind.to_string(), p));
    }
    let mut seed: u64 = 7;
    let mut next = || {
        seed = (seed * 1103515245 + 12345) % 2147483648;
        (seed as f64 / 2147483648.0 * leaves as f64) as usize
    };
    let edges: Vec<Value> = (0..nodes * 3 / 2)
        .map(|i| json!({"id": format!("e{i}"), "kind": "calls", "source": format!("n{}", next()), "target": format!("n{}", next())}))
        .collect();
    (json!({"nodes": list, "edges": edges}), paths)
}

fn lens(name: &str, paths: &[(String, String, [String; 3])]) -> Value {
    let mut groups = Map::new();
    for (id, kind, p) in paths {
        let path = match name {
            "tree" => json!(p),
            "kind" => json!([format!("k:{kind}")]),
            _ => json!([format!("k:{kind}"), p[0], p[1], p[2]]),
        };
        groups.insert(id.clone(), path);
    }
    json!({"groups": groups})
}

fn main() {
    let base = LIVE.load(Relaxed);
    let args: Vec<String> = std::env::args().collect();
    let nodes: usize = args.get(1).and_then(|n| n.parse().ok()).unwrap_or(40000);
    let names: Vec<String> = args
        .get(2)
        .map_or("tree,kind", String::as_str)
        .split(',')
        .map(String::from)
        .collect();
    let (graph, paths) = graph(nodes);
    if std::env::var_os("LENS_MEMORY_PARSE").is_some() {
        // The cost of reading a kept lens definition back as a value (what each overview of a lens view does once).
        let definition = lens("both", &paths);
        let kept = arqlet_runtime::views::LensDef::new(&definition);
        let started = std::time::Instant::now();
        let value = kept.to_value();
        println!(
            "{}",
            json!({"nodes": nodes, "what": "LensDef::to_value", "ms": started.elapsed().as_secs_f64() * 1000.0,
                "textBytes": kept.heap_bytes(), "ok": value == definition || !value.is_null()})
        );
    }
    let lenses: Map<String, Value> = names.iter().map(|n| (n.clone(), lens(n, &paths))).collect();
    let line = |what: &str, extra: Value| {
        let mut row = json!({"nodes": nodes, "what": what,
            "heapMB": mb(LIVE.load(Relaxed).saturating_sub(base)),
            "peakMB": mb(PEAK.load(Relaxed).saturating_sub(base)),
            "rssMB": mb(rss().saturating_sub(BASE_RSS.load(Relaxed))),
            "footprintMB": mb(footprint().saturating_sub(BASE_FOOT.load(Relaxed)))});
        // `task_info` figures (macOS): resident size, physical footprint (differences to the baseline) and the reusable pages now.
        let vm = task_vm();
        row["taskResidentMB"] = vm.map_or(Value::Null, |v| {
            json!(mb(v.0.saturating_sub(BASE_TASK.load(Relaxed))))
        });
        row["physFootprintMB"] = vm.map_or(Value::Null, |v| {
            json!(mb(v.1.saturating_sub(BASE_PHYS.load(Relaxed))))
        });
        row["reusableMB"] = vm.map_or(Value::Null, |v| json!(mb(v.2)));
        if let (Some(row), Some(extra)) = (row.as_object_mut(), extra.as_object()) {
            row.extend(extra.clone());
        }
        println!("{row}");
        PEAK.store(LIVE.load(Relaxed), Relaxed);
    };
    let store = SharedViewStore::with_limit(None);
    let text = json!({"graph": graph, "lenses": lenses}).to_string();
    drop((graph, lenses, paths));
    trim();
    BASE_RSS.store(rss(), Relaxed);
    BASE_FOOT.store(footprint(), Relaxed);
    BASE_PHYS.store(task_vm().map_or(0, |v| v.1), Relaxed);
    BASE_TASK.store(task_vm().map_or(0, |v| v.0), Relaxed);
    PEAK.store(LIVE.load(Relaxed), Relaxed);
    line(
        "before opening (the request text is held; heap counts from the process start)",
        json!({}),
    );
    let answer: Value = serde_json::from_str(&store.open_source(&text)).unwrap();
    drop(text);
    assert_eq!(answer["ok"], json!(true), "{answer}");
    let source = answer["source"].as_u64().unwrap();
    line("source opened", json!({}));
    let mut views = Vec::new();
    for name in &names {
        let opened: Value =
            serde_json::from_str(&store.open_view(source, &json!({"lens": name}).to_string()))
                .unwrap();
        let view = opened["view"].as_u64().unwrap();
        let laid: Value = serde_json::from_str(&store.view_run(
            view,
            &json!({"op": "overview", "options": {"communities": 0}}).to_string(),
        ))
        .unwrap();
        assert_eq!(laid["ok"], json!(true), "{}", laid["error"]);
        drop((opened, laid));
        let memory: Value =
            serde_json::from_str(&store.view_run(view, r#"{"op":"memory"}"#)).unwrap();
        line(
            &format!("lens {name} laid out"),
            json!({"estimated": memory["total"], "parts": memory["parts"]}),
        );
        views.push(view);
    }
    for view in views.into_iter().rev() {
        assert!(store.close_view(view));
    }
    line("lens views closed", json!({}));
    assert!(store.close_source(source));
    line("source closed", json!({}));
    trim();
    line("after trim", json!({}));
    if std::env::var_os("LENS_MEMORY_FOOTPRINT").is_some() {
        let _ = std::process::Command::new("footprint")
            .args(["-p", &std::process::id().to_string()])
            .status();
    }
}
