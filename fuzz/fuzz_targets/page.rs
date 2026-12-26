//! A row page (kind 5), alone and several in a row.
#![no_main]
use arqlet_fuzz::{both, LIMITS};
use arqlet_model::binary::{self, KIND_PAGE};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    both(data, KIND_PAGE, |bytes| {
        let _ = binary::split_pages(bytes);
        if let Ok(page) = binary::decode_page(bytes, &LIMITS) {
            let _ = page.check_hashes();
            for row in &page.rows {
                let _ = row.to_json();
            }
        }
    });
});
