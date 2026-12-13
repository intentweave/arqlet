//! Provisional (#513): where the time of an overview's first picture goes, and what the result cache gives on a repeated request.
//!
//! ```sh
//! cargo run --profile fast -p arqlet-runtime --example overview_floor -- MODE NODES BUDGET [FOCUS_REPEATS]
//! ```
//!
//! `MODE` is `containment` or `communities` (#530: an engine session given the graph, as `asis`, with the containment lens or with the default communities), `set` (a source and its lens set as a snapshot, with and without the derived data: the measurement of #513 step 4), `lens` (a source with one lens and a lens view, as `benchmarks/first-overview.mjs --case lens`) or `asis` (an engine
//! session given the graph, the as-is overview of its containment). `NODES` counts the graph's nodes (a synthetic tree of three container
//! levels with leaves and 1.5 edges per node, seed fixed, the graph of `lens_memory.rs`; `benchmarks/generate.py`'s
//! `synthetic` has no lens groups and no 1M size, so it is not used). `BUDGET` is the `nodeBudget` (0: none, the whole overview).
//!
//! One JSON line per request, in this order: the first request (a miss), the identical request again (a hit), then the same
//! `focus` (the first shown node) `FOCUS_REPEATS` times (default 3; each continues from the places the one before left, so it
//! is a hit only when that did not move them). Each line has the request's wall time and the marks of its phases
//! (`arqlet_model::clock::mark`: `parse` the graph text into its type, `graphCheck` size and validity, `hierarchy`, `hints`,
//! `arrangement`, `assemble`, `arrays` the answer's per-node arrays and the cut, `layOut` all of the layout phase, `cacheKey`,
//! `cacheGet`, `cacheStore`, `answerValue` the answer as a JSON value, `serialize` that value as text). A header line has the
//! options; the machine, load and revision are recorded by the caller. Measures only, no engine change. Synthetic data only.
use arqlet_runtime::engine_session::EngineSession;
use arqlet_runtime::shared_views::SharedViewStore;
use serde_json::{json, Map, Value};
use std::time::Instant;

fn now_ms() -> f64 {
    use std::sync::OnceLock;
    static T0: OnceLock<Instant> = OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.
}

fn graph(nodes: usize) -> (Value, Map<String, Value>) {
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
    // Provisional (#530): `OVERSIZED=a,b` puts the first `a` leaves directly under `c0-0` and the next `b` under `c0-1`: two
    // wide containers, one above a node budget of 2000 and one between the default `communities` (120) and it.
    let oversized: Vec<usize> = std::env::var("OVERSIZED")
        .ok()
        .map(|v| v.split(',').filter_map(|x| x.parse().ok()).collect())
        .unwrap_or_default();
    let (wide, mid) = (
        oversized.first().copied().unwrap_or(0),
        oversized.get(1).copied().unwrap_or(0),
    );
    let mut groups = Map::new();
    for i in 0..leaves {
        let low = i % lows;
        let parent = if i < wide {
            "c0-0".to_string()
        } else if i < wide + mid {
            "c0-1".to_string()
        } else {
            format!("c2-{low}")
        };
        list.push(json!({"id": format!("n{i}"), "kind": kinds[i % kinds.len()], "label": format!("Node {i}"), "parentId": parent}));
        groups.insert(
            format!("n{i}"),
            json!([
                format!("c0-{}", (low % mids) % tops),
                format!("c1-{}", low % mids),
                format!("c2-{low}")
            ]),
        );
    }
    let mut seed: u64 = 7;
    let mut next = || {
        seed = (seed * 1103515245 + 12345) % 2147483648;
        (seed as f64 / 2147483648.0 * leaves as f64) as usize
    };
    let edges: Vec<Value> = (0..nodes * 3 / 2)
        .map(|i| json!({"id": format!("e{i}"), "kind": "calls", "source": format!("n{}", next()), "target": format!("n{}", next())}))
        .collect();
    (json!({"nodes": list, "edges": edges}), groups)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mode = args.get(1).map_or("lens", String::as_str).to_string();
    let nodes: usize = args.get(2).and_then(|n| n.parse().ok()).unwrap_or(40000);
    let budget: u64 = args.get(3).and_then(|n| n.parse().ok()).unwrap_or(0);
    let repeats: usize = args.get(4).and_then(|n| n.parse().ok()).unwrap_or(3);
    arqlet_model::clock::install(now_ms);
    arqlet_model::clock::collect_marks(true);
    let (graph, groups) = graph(nodes);
    println!(
        "{}",
        json!({"header": true, "issue": 513, "oversized": std::env::var("OVERSIZED").ok(), "mode": mode, "nodes": nodes, "budget": budget, "focusRepeats": repeats,
            "edges": graph["edges"].as_array().map_or(0, Vec::len), "build": "fast (target/fast)", "threads": 1})
    );
    // `containment` (#530): the containment lens, communities only in a container above `split` (the budget); `communities`: the default
    // communities (120 children) on the same graph, for comparison; the other modes: containment as it is, no communities.
    let options = match mode.as_str() {
        "containment" if budget > 0 => json!({"containment": {"split": budget}}),
        "containment" => json!({"containment": true}),
        "communities" => json!({}),
        _ => json!({"communities": 0}),
    };
    let mut request = json!({"op": "overview", "options": options});
    // `THREADS=n` (#565): the request's `threads`.
    if let Some(t) = std::env::var("THREADS")
        .ok()
        .and_then(|t| t.parse::<u64>().ok())
    {
        request["threads"] = json!(t);
    }
    if budget > 0 {
        request["nodeBudget"] = json!(budget);
    }
    // One request: its answer text and its time; the marks since the last one.
    let mut step = 0;
    let mut report = |what: &str, ms: f64, text: &str, cache: Value| -> Value {
        let marks: Map<String, Value> = arqlet_model::clock::take_marks()
            .into_iter()
            .map(|(k, v)| (k.to_string(), json!((v * 10.).round() / 10.)))
            .collect();
        let answer: Value = serde_json::from_str(text).unwrap();
        assert_eq!(
            answer["ok"],
            json!(true),
            "{}",
            &text[..text.len().min(300)]
        );
        println!(
            "{}",
            json!({"step": step, "what": what, "ms": (ms * 10.).round() / 10., "answerBytes": text.len(),
                "shown": answer["overview"]["ids"].as_array().map_or(0, Vec::len), "marks": marks, "cache": cache})
        );
        step += 1;
        answer
    };
    let focus_of = |a: &Value| a["overview"]["ids"][0].as_str().unwrap_or("").to_string();
    let focus_request = |id: &str| {
        let mut r = request.clone();
        r["focus"] = json!(id);
        r
    };
    match mode.as_str() {
        "lens" => {
            let store = SharedViewStore::with_limit(None);
            let text = json!({"graph": graph, "lenses": {"tree": {"groups": groups}}}).to_string();
            drop((graph, groups));
            let t = now_ms();
            let opened: Value = serde_json::from_str(&store.open_source(&text)).unwrap();
            drop(text);
            println!(
                "{}",
                json!({"what": "openSource", "ms": (now_ms() - t).round(), "ok": opened["ok"]})
            );
            let source = opened["source"].as_u64().unwrap();
            let view = serde_json::from_str::<Value>(
                &store.open_view(source, &json!({"lens": "tree"}).to_string()),
            )
            .unwrap()["view"]
                .as_u64()
                .unwrap();
            let cache = || {
                let m: Value =
                    serde_json::from_str(&store.view_run(view, r#"{"op":"memory"}"#)).unwrap();
                let _ = arqlet_model::clock::take_marks();
                let mut c = m["overviewCache"].clone();
                c["estimatedBytes"] = m["sharedDerived"]["resultCache"].clone();
                c["indexBytes"] = m["sharedDerived"]["hierarchyIndex"].clone();
                c
            };
            let mut ask = |what: &str, r: &Value| -> Value {
                let t = now_ms();
                let text = store.view_run(view, &r.to_string());
                let ms = now_ms() - t;
                let at = report(what, ms, &text, Value::Null);
                // `report` took the marks; the cache counters come after, off the clock.
                let c = cache();
                println!("{}", json!({"cacheAfter": c}));
                at
            };
            let first = ask("miss (first request)", &request);
            ask("identical request again", &request);
            let focus = focus_of(&first);
            for i in 0..repeats {
                ask(&format!("focus {focus} #{}", i + 1), &focus_request(&focus));
            }
        }
        "edit" => {
            // Provisional (#531): a source with a lens without groups, a focus (the index is built), a one-node edit (a node and an edge to it),
            // then the same focus again: what the next request costs after a structural patch. `EDIT_KIND=remove` removes a leaf instead
            // (not derived: built again); `EDIT_KIND=none` writes content only (the control: the same requests, no hierarchy to rebuild).
            let store = SharedViewStore::with_limit(None);
            let text = json!({"graph": graph, "lenses": {"tree": {}}}).to_string();
            drop((graph, groups));
            let opened: Value = serde_json::from_str(&store.open_source(&text)).unwrap();
            drop(text);
            let source = opened["source"].as_u64().unwrap();
            let view = serde_json::from_str::<Value>(
                &store.open_view(source, &json!({"lens": "tree"}).to_string()),
            )
            .unwrap()["view"]
                .as_u64()
                .unwrap();
            let mut ask = |what: &str, r: &Value| -> Value {
                let t = now_ms();
                let text = store.view_run(view, &r.to_string());
                let ms = now_ms() - t;
                report(what, ms, &text, Value::Null)
            };
            let first = ask("miss (first request)", &request);
            let focus = focus_of(&first);
            ask(
                &format!("focus {focus} before the edit"),
                &focus_request(&focus),
            );
            let patch = if std::env::var("EDIT_KIND").as_deref() == Ok("remove") {
                json!({"removeNodes": ["n7"]})
            } else if std::env::var("EDIT_KIND").as_deref() == Ok("none") {
                // No structural change (a payload write): the control of an instruction count, the same requests without the rebuild.
                json!({"op": "payload"})
            } else {
                json!({"nodes": [{"id": "edit-node", "kind": "function", "label": "Edit", "parentId": "c2-1"}],
                    "edges": [{"id": "edit-edge", "kind": "calls", "source": "edit-node", "target": "n3"}]})
            };
            let t = now_ms();
            let write = if patch.get("op").is_some() {
                json!({"op": "payload", "set": {"nodes": {"c0-0": {"x": 1}}}})
            } else {
                json!({"op": "patch", "patch": patch})
            };
            let written = store.source_run(source, &write.to_string());
            println!(
                "{}",
                json!({"what": "patch", "ms": ((now_ms() - t) * 10.).round() / 10., "ok": serde_json::from_str::<Value>(&written).unwrap()["ok"]})
            );
            let _ = arqlet_model::clock::take_marks();
            for i in 0..repeats {
                ask(
                    &format!("focus {focus} after the edit #{}", i + 1),
                    &focus_request(&focus),
                );
            }
        }
        "set" => {
            // Provisional (#513, ADR 0034 section 12): the lens set as a snapshot, with and without the derived data (index, small picture).
            // Each phase prints its wall time and marks; `ask` is a request on a view of the store given.
            let phase = |what: &str, ms: f64, extra: Value| {
                let marks: Map<String, Value> = arqlet_model::clock::take_marks()
                    .into_iter()
                    .map(|(k, v)| (k.to_string(), json!((v * 10.).round() / 10.)))
                    .collect();
                println!(
                    "{}",
                    json!({"phase": what, "ms": (ms * 10.).round() / 10., "marks": marks, "extra": extra})
                );
            };
            let request_of = |focus: Option<&str>| {
                let mut r = request.clone();
                if let Some(f) = focus {
                    r["focus"] = json!(f);
                }
                r.to_string()
            };
            let store = SharedViewStore::with_limit(None);
            let text = json!({"graph": graph, "lenses": {"tree": {"groups": groups}}}).to_string();
            drop((graph, groups));
            let t = now_ms();
            let opened: Value = serde_json::from_str(&store.open_source(&text)).unwrap();
            phase(
                "A openSource (parse and build, no index)",
                now_ms() - t,
                json!({"ok": opened["ok"]}),
            );
            drop(text);
            let source = opened["source"].as_u64().unwrap();
            let view = serde_json::from_str::<Value>(
                &store.open_view(source, &json!({"lens": "tree"}).to_string()),
            )
            .unwrap()["view"]
                .as_u64()
                .unwrap();
            let t = now_ms();
            let first_text = store.view_run(view, &request_of(None));
            phase(
                "A first picture (cold: builds the index)",
                now_ms() - t,
                json!({"bytes": first_text.len()}),
            );
            let first: Value = serde_json::from_str(&first_text).unwrap();
            let focus = focus_of(&first);
            for i in 0..2 {
                let t = now_ms();
                let a = store.view_run(view, &request_of(Some(&focus)));
                phase(
                    &format!("A focus #{} (index warm)", i + 1),
                    now_ms() - t,
                    json!({"bytes": a.len()}),
                );
            }
            // A second view of the same lens: its first picture shares the index and the result of the first view.
            let second = serde_json::from_str::<Value>(
                &store.open_view(source, &json!({"lens": "tree"}).to_string()),
            )
            .unwrap()["view"]
                .as_u64()
                .unwrap();
            let t = now_ms();
            let again = store.view_run(second, &request_of(None));
            phase(
                "A second view, first picture (shared)",
                now_ms() - t,
                json!({"bytes": again.len()}),
            );
            let memory: Value =
                serde_json::from_str(&store.view_run(second, r#"{"op":"memory"}"#)).unwrap();
            let _ = arqlet_model::clock::take_marks();
            println!(
                "{}",
                json!({"memory": {"sharedDerived": memory["sharedDerived"], "sharedSourceTotal": memory["sharedSourceTotal"], "viewTotal": memory["total"]}})
            );
            let t = now_ms();
            let plain = store.source_run(source, r#"{"op":"exportLenses","full":true}"#);
            phase(
                "A export set, no derived",
                now_ms() - t,
                json!({"bytes": plain.len()}),
            );
            let t = now_ms();
            let with = store.source_run(
                source,
                r#"{"op":"exportLenses","full":true,"derived":true}"#,
            );
            let report: Value = with
                .find("\"derivedExport\":")
                .and_then(|at| {
                    let rest = &with[at + 16..];
                    serde_json::from_str(&rest[..rest.find(",\"snapshot\"")?]).ok()
                })
                .unwrap_or(Value::Null);
            phase(
                "A export set, with derived (index and picture)",
                now_ms() - t,
                json!({"bytes": with.len(), "report": report}),
            );
            store.close_source(source);
            drop(store);
            for (name, text) in [("B plain set", plain), ("C set with derived", with)] {
                let store = SharedViewStore::with_limit(None);
                let body = {
                    let snapshot: Value = serde_json::from_str(&text).unwrap();
                    json!({"lensSet": snapshot["snapshot"]}).to_string()
                };
                drop(text);
                let t = now_ms();
                let opened: Value = serde_json::from_str(&store.open_source(&body)).unwrap();
                phase(
                    &format!("{name}: openSource (parse and build)"),
                    now_ms() - t,
                    json!({"ok": opened["ok"], "derived": opened["derived"]}),
                );
                drop(body);
                let source = opened["source"].as_u64().unwrap();
                let view = serde_json::from_str::<Value>(
                    &store.open_view(source, &json!({"lens": "tree"}).to_string()),
                )
                .unwrap()["view"]
                    .as_u64()
                    .unwrap();
                let t = now_ms();
                let a = store.view_run(view, &request_of(None));
                phase(
                    &format!("{name}: first picture"),
                    now_ms() - t,
                    json!({"bytes": a.len()}),
                );
                let t = now_ms();
                let a = store.view_run(view, &request_of(Some(&focus)));
                phase(
                    &format!("{name}: focus #1"),
                    now_ms() - t,
                    json!({"bytes": a.len()}),
                );
                let t = now_ms();
                let a = store.view_run(view, &request_of(Some(&focus)));
                phase(
                    &format!("{name}: focus #2"),
                    now_ms() - t,
                    json!({"bytes": a.len()}),
                );
            }
        }
        _ => {
            let mut session = EngineSession::new();
            let mut first_request = request.clone();
            first_request["graph"] = graph;
            drop(groups);
            let text = first_request.to_string();
            drop(first_request);
            let mut ask = |what: &str, text: &str| -> Value {
                let t = now_ms();
                let out = session.run(text);
                let ms = now_ms() - t;
                report(what, ms, &out, Value::Null)
            };
            let first = ask("miss (first request)", &text);
            drop(text);
            let again = request.to_string();
            ask("identical request again", &again);
            let focus = focus_of(&first);
            let focus_text = focus_request(&focus).to_string();
            for i in 0..repeats {
                ask(&format!("focus {focus} #{}", i + 1), &focus_text);
            }
            let (entries, hits, misses) = session.overview_cache_stats();
            println!(
                "{}",
                json!({"cacheAfter": {"entries": entries, "hits": hits, "misses": misses,
                    "estimatedBytes": session.run_value(&json!({"op": "memory"}))["parts"]["overview"]}})
            );
        }
    }
}
