//! ADR 0041, decision 5 (readers never wait by default): what a write costs beside the published revision (copy on write)
//! against the in-place take-out. Provisional measurement aid.
//!
//! `cargo run --profile fast -p arqlet-runtime --example write_beside -- NODES`
//!
//! Imports the generated graph of `publish_cost` (`limit` min(NODES, 10000)) into two sessions of one `SharedSessionStore`, and times
//! 20 `change` writes (one node and one edge, `scene: false`) on each: the default (beside the revision) and `set_in_place_from(0)`
//! (taken out when nobody holds the revision). One JSON line.
use arqlet_runtime::shared_sessions::SharedSessionStore;
use std::fmt::Write as _;

fn main() {
    let nodes: usize = std::env::args()
        .nth(1)
        .and_then(|n| n.parse().ok())
        .expect("NODES");
    let roots = nodes / 10;
    let mut text = String::from("{\"nodes\":[");
    let mut edges = String::new();
    let mut count = 0;
    for r in 0..roots {
        if r > 0 {
            text.push(',');
            edges.push(',');
        }
        write!(
            text,
            "{{\"id\":\"r{r}\",\"kind\":\"pkg\",\"label\":\"r{r}\"}}"
        )
        .unwrap();
        count += 1;
        for f in 0..9 {
            write!(text, ",{{\"id\":\"r{r}n{f}\",\"kind\":\"fn\",\"label\":\"r{r}n{f}\",\"parentId\":\"r{r}\"}}").unwrap();
            count += 1;
        }
        write!(
            edges,
            "{{\"id\":\"e{r}\",\"kind\":\"calls\",\"source\":\"r{r}n0\",\"target\":\"r{}n1\"}}",
            (r + 1) % roots
        )
        .unwrap();
    }
    write!(text, "],\"edges\":[{edges}]}}").unwrap();
    let store = SharedSessionStore::default();
    let id = store.open();
    let answer = store.run(
        id,
        &format!(
            "{{\"op\":\"import\",\"graph\":{text},\"limit\":{},\"scene\":false}}",
            count.min(10_000)
        ),
    );
    assert!(
        answer.contains("\"ok\":true"),
        "{}",
        &answer[..answer.len().min(300)]
    );
    let run_writes = |in_place: bool| {
        let store = SharedSessionStore::default();
        if in_place {
            store.set_in_place_from(0);
        }
        let id = store.open();
        let answer = store.run(
            id,
            &format!(
                "{{\"op\":\"import\",\"graph\":{text},\"limit\":{},\"scene\":false}}",
                count.min(10_000)
            ),
        );
        assert!(
            answer.contains("\"ok\":true"),
            "{}",
            &answer[..answer.len().min(300)]
        );
        let mut times: Vec<f64> = (0..20)
            .map(|i| {
                let request = format!(
                    "{{\"op\":\"change\",\"scene\":false,\"patch\":{{\"nodes\":[{{\"id\":\"w{i}\",\"kind\":\"fn\",\"label\":\"w\"}}],\"edges\":[{{\"id\":\"we{i}\",\"kind\":\"calls\",\"source\":\"r0n0\",\"target\":\"w{i}\"}}]}}}}"
                );
                let t = std::time::Instant::now();
                let answer = store.run(id, &request);
                let ms = t.elapsed().as_secs_f64() * 1e3;
                assert!(answer.contains("\"ok\":true"), "{}", &answer[..answer.len().min(300)]);
                ms
            })
            .collect();
        times.sort_by(|a, b| a.partial_cmp(b).unwrap());
        (times[10], times[19], store.publish_stats(id).unwrap().1)
    };
    let beside = run_writes(false);
    let in_place = run_writes(true);
    println!(
        "{{\"nodes\":{count},\"viewLimit\":{},\"besideMs\":{{\"p50\":{:.3},\"max\":{:.3}}},\"inPlaceMs\":{{\"p50\":{:.3},\"max\":{:.3},\"taken\":{}}}}}",
        count.min(10_000),
        beside.0, beside.1, in_place.0, in_place.1, in_place.2
    );
}
