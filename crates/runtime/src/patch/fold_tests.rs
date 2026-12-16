//! ADR 0054, S1 (variant B): a fold keeps the tombstones and every chunk (the same `Arc`, by pointer), also after removals spread
//! over the whole list; a compaction removes the tombstones. Random streams of writes with folds and compactions between them equal
//! the flat twin, which never folds.
use super::bounded_tests::{graph, write, Rng};
use super::chunk_writes_tests::{chunked_run, flat_twin, session, state, tombstones};
use serde_json::{json, Value};
use std::sync::Arc;

/// A fold publishes a revision: the number is the one thing the twin, which never folds, does not share.
fn without_revision(mut v: Value) -> Value {
    fn walk(v: &mut Value) {
        match v {
            Value::Object(m) => {
                m.remove("revision");
                m.remove("baseRevision");
                m.values_mut().for_each(walk);
            }
            Value::Array(a) => a.iter_mut().for_each(walk),
            _ => {}
        }
    }
    walk(&mut v);
    v
}

fn same<T>(x: &[Arc<Vec<T>>], y: &[Arc<Vec<T>>]) -> bool {
    x.len() == y.len() && x.iter().zip(y).all(|(p, q)| Arc::ptr_eq(p, q))
}

#[test]
fn a_fold_keeps_the_chunks_by_pointer_and_streams_with_folds_equal_the_flat_twin() {
    let n = 1200;
    let g = graph(n, 4, n * 2, 5);
    let mut fast = session(&g, json!({}));
    let mut flat = session(&g, json!({}));
    let mut rng = Rng(77);
    let mut folds = 0;
    for step in 0..42 {
        let request = write(&mut rng, step, n);
        let a = chunked_run(&mut fast, &request);
        let b = flat_twin(&mut flat, &request);
        assert_eq!(
            without_revision(a),
            without_revision(b),
            "step {step}: {request}"
        );
        if step % 3 == 2 && fast.chunked_whole().is_some() {
            let before = fast.chunked_whole().unwrap();
            let dead = tombstones(&fast);
            let compact = step % 9 == 8;
            let f = fast.run_value(&json!({"op": "fold", "compact": compact}));
            assert_eq!(f["ok"], true, "{f}");
            let after = fast.chunked_whole().unwrap();
            if f["folded"] == true && !compact {
                assert_eq!(tombstones(&fast), dead, "a fold keeps the tombstones");
                assert!(same(
                    before.nodes().chunk_arcs(),
                    after.nodes().chunk_arcs()
                ));
                assert!(same(
                    before.edges().chunk_arcs(),
                    after.edges().chunk_arcs()
                ));
            }
            if compact && f["folded"] == true {
                assert_eq!(tombstones(&fast), (0, 0), "a compaction removes them");
            }
            folds += 1;
        }
    }
    assert!(folds > 2, "{folds}");
    let (a, b) = (
        without_revision(state(&mut fast)),
        without_revision(state(&mut flat)),
    );
    for key in ["snapshot", "scene", "rows", "content"] {
        assert_eq!(a[key], b[key], "{key}");
    }
}
