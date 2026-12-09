//! ADR 0041, step a: what publishing a revision costs per write, against the deep copy the first version of the pointer made.
//! Provisional measurement aid.
//!
//! `cargo run --profile fast -p arqlet-runtime --example publish_cost -- NODES`
//!
//! Imports a generated graph (roots of 10 nodes, `limit` min(NODES, 10000)) into a `SharedSessionStore` session, and times 20 times
//! `SharedSessionStore::publish_cost`: building a revision (shared snapshot) and copying the snapshot and the content deeply.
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
    let (mut shared, mut deep): (Vec<f64>, Vec<f64>) = (0..20)
        .map(|_| {
            let (a, b) = store.publish_cost(id).unwrap();
            (a.as_secs_f64() * 1e3, b.as_secs_f64() * 1e3)
        })
        .unzip();
    shared.sort_by(|a, b| a.partial_cmp(b).unwrap());
    deep.sort_by(|a, b| a.partial_cmp(b).unwrap());
    println!(
        "{{\"nodes\":{count},\"viewLimit\":{},\"publishMs\":{{\"p50\":{:.4},\"max\":{:.4}}},\"deepCopyMs\":{{\"p50\":{:.4},\"max\":{:.4}}}}}",
        count.min(10_000),
        shared[10],
        shared[19],
        deep[10],
        deep[19]
    );
}
