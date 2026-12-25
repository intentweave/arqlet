//! A checkpoint of an open build (kind 4).
#![no_main]
use arqlet_fuzz::{both, LIMITS};
use arqlet_model::binary::{self, KIND_CHECKPOINT};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    both(data, KIND_CHECKPOINT, |bytes| {
        let _ = binary::claimed_checkpoint(bytes, &LIMITS);
        let _ = binary::decode_checkpoint(bytes, &LIMITS);
    });
});
