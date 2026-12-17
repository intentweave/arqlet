//! Provisional (#932): a Rust host that installs the clock, the byte cap and the cancel flag through `arqlet::runtime::host`
//! gets the answers the cases in `examples/fixtures/host-parity.json` expect. `packages/node/host-parity.test.mjs` runs the same
//! file against `@arqlet/node`, so the two hosts answer alike.
use arqlet::runtime::host;
use arqlet::runtime::shared_sessions::{SharedSessionStore, Writes};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[test]
fn a_rust_host_answers_the_parity_cases_as_the_node_adapter_does() {
    let file = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/fixtures/host-parity.json"
    );
    let fixture: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    host::install_clock();
    let store = SharedSessionStore::with_limit(None);
    for case in fixture["cases"].as_array().unwrap() {
        let name = &case["name"];
        let cap = case["session"]["maxBytes"].as_u64();
        let id = store.open_with_cap(Writes::Copy, cap);
        for step in case["steps"].as_array().unwrap() {
            let flag = Arc::new(AtomicBool::new(false));
            if step["cancel"] == true {
                flag.store(true, Ordering::Relaxed);
            }
            let text = host::run_session(&store, id, &step["request"].to_string(), Some(flag));
            let answer: Value = serde_json::from_str(&text).unwrap();
            for (key, want) in step["expect"].as_object().unwrap() {
                assert_eq!(&answer[key], want, "{name}: {key} in {text}");
            }
            for key in step["has"].as_array().into_iter().flatten() {
                assert!(
                    answer.get(key.as_str().unwrap()).is_some(),
                    "{name}: {text}"
                );
            }
            for key in step["lacks"].as_array().into_iter().flatten() {
                assert!(
                    answer.get(key.as_str().unwrap()).is_none(),
                    "{name}: {text}"
                );
            }
        }
        store.close(id);
    }
}
