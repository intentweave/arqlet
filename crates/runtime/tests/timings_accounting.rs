//! Provisional (#880): `timings` accounts for the time of an import. With a real clock, on generated bus networks (bus lines as
//! nodes, and explicit buses drawn as metro lines) in each strategy, what no phase names (`other`) is at most 5 % of `total`,
//! and `buses` is not 0. A binary of its own: the clock is installed once for the process and the times are collected in one
//! place, so other tests at the same time would mix them. The size is chosen so that `total` is long against the clock's step.
use serde_json::{json, Value};
use std::sync::OnceLock;

fn graph(buses: usize, lines: bool, strategy: Option<&str>) -> Value {
    let (mut nodes, mut edges, mut explicit) = (vec![], vec![], vec![]);
    let mut previous: Vec<String> = vec![];
    let mut count = 0;
    for k in 0..buses {
        let mut mine = vec![];
        if lines {
            let mut stops: Vec<String> = previous.iter().take(2).cloned().collect();
            for _ in 0..(6 + k % 3) {
                let id = format!("st-{count}");
                count += 1;
                nodes.push(json!({"id": id, "kind": "ecu", "label": id, "parentId": null}));
                stops.push(id);
            }
            let first = edges.len();
            for pair in stops.windows(2) {
                edges.push(
                    json!({"id": format!("e{}", edges.len()), "kind": format!("bus-{k}"),
                    "source": pair[0], "target": pair[1]}),
                );
            }
            let ids: Vec<Value> = edges[first..].iter().map(|e| e["id"].clone()).collect();
            explicit
                .push(json!({"id": format!("bus-{k}"), "label": format!("Bus {k}"), "edges": ids}));
            mine = stops.into_iter().filter(|s| s.starts_with("st-")).collect();
        } else {
            let bus = format!("bus-{k}");
            nodes.push(json!({"id": bus, "kind": "bus", "label": bus, "parentId": null, "shape": "busLine"}));
            for _ in 0..(6 + k % 3) {
                let id = format!("ecu-{count}");
                count += 1;
                nodes.push(json!({"id": id, "kind": "ecu", "label": id, "parentId": null}));
                edges.push(json!({"id": format!("e{}", edges.len()), "kind": "connects", "source": id, "target": bus}));
                mine.push(id);
            }
            // Two ECUs of the previous bus also sit on this one, spread along it (one connected network).
            let spread: Vec<&String> = [k % 5, 3 + k % 3]
                .iter()
                .filter_map(|&i| previous.get(i))
                .collect();
            for id in spread {
                edges.push(json!({"id": format!("e{}", edges.len()), "kind": "connects", "source": id, "target": bus}));
            }
        }
        previous = mine;
    }
    let mut g = json!({"defaultDirection": if strategy == Some("octilinear") || lines {"auto"} else {"tb"},
        "containerDirections": {}, "nodes": nodes, "edges": edges});
    if lines {
        g["buses"] = json!(explicit);
        g["defaultRouting"] = json!("straight");
    }
    if let Some(s) = strategy {
        g["defaultStrategy"] = json!(s);
    }
    g
}

// In an optimized build only (the profiles `fast` and `release`): in a debug build the networks take minutes, and the shares
// are measured on the builds that hosts run.
#[test]
#[cfg_attr(debug_assertions, ignore = "measured on optimized builds")]
fn phases_account_for_the_import_of_bus_networks() {
    static ORIGIN: OnceLock<std::time::Instant> = OnceLock::new();
    ORIGIN.get_or_init(std::time::Instant::now);
    arqlet_runtime::clock::install(|| {
        ORIGIN
            .get()
            .map_or(0., |o| o.elapsed().as_secs_f64() * 1000.)
    });
    for lines in [false, true] {
        for strategy in [None, Some("octilinear"), Some("organic")] {
            // The run with the least unaccounted share of five: another process on the machine may stall one run between two
            // clock readings, and that time is in no phase. An optimised build lays 100 buses out in a few milliseconds, too
            // short to measure: the network doubles until a run takes more than 20 ms.
            let share = |t: &Value| t["other"].as_f64().unwrap() / t["total"].as_f64().unwrap();
            let mut buses = 100;
            let best = loop {
                let g = graph(buses, lines, strategy);
                let limit = g["nodes"].as_array().unwrap().len();
                let request = json!({"op": "import", "graph": g, "scene": false, "limit": limit, "timings": true});
                let best = (0..5)
                    .map(|_| {
                        let a: Value =
                            serde_json::from_str(&arqlet_runtime::dispatch(&request.to_string()))
                                .unwrap();
                        assert_eq!(a["ok"], true, "{a}");
                        a["timings"].clone()
                    })
                    .min_by(|a, b| share(a).partial_cmp(&share(b)).unwrap())
                    .unwrap();
                if best["total"].as_f64().unwrap() > 20. || buses >= 800 {
                    break best;
                }
                buses *= 2;
            };
            let name = format!("lines={lines} strategy={strategy:?}: {best}");
            let (total, other) = (
                best["total"].as_f64().unwrap(),
                best["other"].as_f64().unwrap(),
            );
            assert!(total > 20., "too short to measure: {name}");
            assert!(
                other <= 0.05 * total,
                "unaccounted {other} of {total} ms: {name}"
            );
            assert!(best["buses"].as_f64().unwrap() > 0., "{name}");
        }
    }
}
