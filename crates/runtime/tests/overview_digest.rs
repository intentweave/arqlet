#![allow(dead_code)]
//! Provisional (#513): the answers of the overview with the hierarchy index equal those of the engine before it, not only those of the same
//! code with the index cleared (`overview_index.rs`). `overview_digests.txt` holds one digest per (case, request) of the sequences in
//! `overview_cases.rs`, written once by a build of origin/main d275083 (#519, before the index) with
//! `ARQLET_DUMP_DIGESTS=1 cargo test -p arqlet-runtime --test all overview_digest -- --nocapture`; this test compares a build to that file.
//! Regenerate it only from a build that is the reference for the answers (an accepted change of them), never from the code under test.
use arqlet_runtime::overview::OverviewSession;
use serde_json::{json, Value};

include!("overview_cases.rs");

/// FNV-1a over the bytes, 64 bits (a stable digest; the answers are not secret).
fn fnv(text: &str) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for b in text.bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn digests() -> Vec<String> {
    let mut lines = Vec::new();
    for (label, graph, options) in identity_cases() {
        let mut session = OverviewSession::default();
        for (i, r) in sequence_on(graph, &options).iter().enumerate() {
            let answer = session.run(r, 1);
            lines.push(format!("{label} {i} {:016x}", fnv(&text(answer))));
        }
    }
    lines
}

#[test]
fn answers_equal_the_stored_digests_of_the_engine_before_the_index() {
    let got = digests();
    if std::env::var_os("ARQLET_DUMP_DIGESTS").is_some() {
        for line in &got {
            println!("DIGEST {line}");
        }
        return;
    }
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/overview_digests.txt");
    let stored = std::fs::read_to_string(path).expect("overview_digests.txt");
    let want: Vec<&str> = stored.lines().collect();
    assert_eq!(got.len(), want.len(), "the number of answers");
    for (g, w) in got.iter().zip(&want) {
        assert_eq!(g, w);
    }
}
