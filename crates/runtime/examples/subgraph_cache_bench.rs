use arqlet_runtime::overview::OverviewSession;
use serde_json::{json, Value};
use std::time::Instant;
fn main() {
    let path = std::env::args().nth(1).unwrap();
    let hops: u64 = std::env::args().nth(2).unwrap().parse().unwrap();
    let graph: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let sub = json!({"seeds": {"subtree": "d0"}, "expand": {"hops": hops}});
    let lenses = json!({"a": {"subgraph": sub}, "g": {"subgraph": sub, "groups": {"d0": ["x"]}}});
    let mut s = OverviewSession::default();
    let mut run = |name: &str, r: Value| {
        let t = Instant::now();
        let a = s.run(&r, 1);
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(a["ok"], true, "{a}");
        println!(
            "{name}: {ms:.1} ms, shown {}, members {}",
            a["overview"]["ids"].as_array().unwrap().len(),
            a["overview"]["subgraph"]["members"]
        );
    };
    run(
        "1st (graph given)",
        json!({"graph": graph, "lenses": lenses, "lens": "a", "options": {"communities": 0}}),
    );
    run(
        "2nd (same lens)",
        json!({"lens": "a", "options": {"communities": 0}}),
    );
    run(
        "3rd (same lens)",
        json!({"lens": "a", "options": {"communities": 0}}),
    );
    run(
        "4th (grouping switched)",
        json!({"lens": "g", "options": {"communities": 0}}),
    );
}
