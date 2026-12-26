//! The lookup index: a file of kind 3, or the `LIDX` section of a record.
#![no_main]
use arqlet_fuzz::{both, LIMITS};
use arqlet_model::binary::{self, KIND_INDEX, KIND_SNAPSHOT};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let kind = if data.get(12) == Some(&KIND_SNAPSHOT) {
        KIND_SNAPSHOT
    } else {
        KIND_INDEX
    };
    both(data, kind, |bytes| {
        let Ok(Some(index)) = binary::decode_index(bytes, &LIMITS) else {
            return;
        };
        let _ = index.digest();
        for ordinal in 0..index.len() {
            let e = index.entity(ordinal);
            assert_eq!(index.find_id(e.id), Some(ordinal));
            if ordinal < 64 {
                if let Some(name) = e.name {
                    assert!(index.find_name(name).contains(&(ordinal as u32)));
                }
                if let Some(q) = e.qualified {
                    assert!(index.find_qualified(q).contains(&(ordinal as u32)));
                }
            }
        }
    });
});
