//! What the targets share (#982): a counting allocator that holds every reader to a memory bound, and the repair of a
//! mutated container, so that the fuzzer gets past the header and table checksums into the sections.

use arqlet_model::binary::{crc32c, DecodeLimits};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn grew(by: usize) {
    PEAK.fetch_max(LIVE.fetch_add(by, Relaxed) + by, Relaxed);
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        grew(layout.size());
        System.alloc(layout)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Relaxed);
        System.dealloc(ptr, layout)
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // Old and new are both there while the bytes move.
        grew(new_size);
        LIVE.fetch_sub(layout.size(), Relaxed);
        System.realloc(ptr, layout, new_size)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The byte cap the targets give the readers. A streamed section reserves what the header claims, up to this.
pub const MAX_BYTES: u64 = 1 << 20;

pub const LIMITS: DecodeLimits = DecodeLimits {
    max_bytes: MAX_BYTES,
    verify_crc: true,
    max_string_bytes: MAX_BYTES,
};

const BASE: usize = 4 << 20;
/// Bytes of memory per byte of input: a JSON value of short elements takes a few tens.
const PER_BYTE: usize = 128;
/// Copies of the decoded strings a target may hold at once: the decoded values, and what the targets write of them (JSON and
/// debug text, with escapes).
const PER_STRINGS: usize = 8;

/// Runs `read` and fails when it held more than the bound at once.
pub fn bounded(bytes: &[u8], read: impl FnOnce()) {
    // The decoded strings are not bounded by the input (the string table holds a string once, the decoded form once per field),
    // but by `LIMITS.max_string_bytes`: a reader refuses more before it copies them (#982). So the allowance for them is that
    // cap, whatever the input names.
    let allowed = BASE
        + PER_BYTE * bytes.len()
        + MAX_BYTES as usize
        + PER_STRINGS * LIMITS.max_string_bytes as usize;
    let before = LIVE.load(Relaxed);
    PEAK.store(before, Relaxed);
    read();
    let used = PEAK.load(Relaxed).saturating_sub(before);
    assert!(
        used <= allowed,
        "a reader held {used} bytes for {} bytes of input (allowed {allowed})",
        bytes.len()
    );
}

fn rd32(b: &[u8], at: usize) -> Option<u64> {
    let s = b.get(at..at.checked_add(4)?)?;
    Some(u64::from(u32::from_le_bytes(s.try_into().ok()?)))
}

fn rd64(b: &[u8], at: usize) -> Option<u64> {
    let s = b.get(at..at.checked_add(8)?)?;
    Some(u64::from_le_bytes(s.try_into().ok()?))
}

/// The input as a container of `kind` whose header, table, checksums and trailer are right: the sections keep their tags,
/// flags, counts, lengths (as far as they fit) and bytes. `None` when it is too short to be one.
pub fn repair(data: &[u8], kind: u8) -> Option<Vec<u8>> {
    let mut out = data[..data.len() / 8 * 8].to_vec();
    if out.len() < 64 + 24 {
        return None;
    }
    let end = out.len() - 24;
    let count = (rd32(&out, 28)? as usize).min(64).min((end - 64) / 40);
    let keyed = kind == 5 && out[16] & 1 != 0;
    out[..8].copy_from_slice(&arqlet_model::binary::MAGIC);
    out[8..12].copy_from_slice(&[1, 0, 0, 0]);
    out[12..16].copy_from_slice(&[kind, 0, 0, 0]);
    out[16..20].copy_from_slice(&(2 + u32::from(keyed)).to_le_bytes());
    let total = out.len() as u64;
    out[20..28].copy_from_slice(&total.to_le_bytes());
    out[28..32].copy_from_slice(&(count as u32).to_le_bytes());
    out[32..40].copy_from_slice(&64u64.to_le_bytes());
    out[40..64].fill(0);
    let mut at = 64 + count * 40;
    for i in 0..count {
        let e = 64 + i * 40;
        let mut flags = rd32(&out, e + 4)? as u32 & 7;
        if flags & 6 == 6 {
            flags &= 1;
        }
        let length = if i + 1 == count {
            end - at
        } else {
            (rd64(&out, e + 16)? / 8 * 8).min((end - at) as u64) as usize
        };
        let crc = crc32c(&out[at..at + length]);
        out[e + 4..e + 8].copy_from_slice(&flags.to_le_bytes());
        out[e + 8..e + 16].copy_from_slice(&(at as u64).to_le_bytes());
        out[e + 16..e + 24].copy_from_slice(&(length as u64).to_le_bytes());
        out[e + 32..e + 36].copy_from_slice(&crc.to_le_bytes());
        out[e + 36..e + 40].fill(0);
        at += length;
    }
    if count == 0 {
        // No section: nothing but the trailer may follow the header.
        out.truncate(64);
        out.resize(64 + 24, 0);
        out[20..28].copy_from_slice(&88u64.to_le_bytes());
    }
    let table_crc = crc32c(&out[64..64 + count * 40]);
    out[40..44].copy_from_slice(&table_crc.to_le_bytes());
    let header_crc = crc32c(&out[..64]);
    out[44..48].copy_from_slice(&header_crc.to_le_bytes());
    let t = out.len() - 24;
    if !keyed {
        out[t..t + 16].fill(0);
    }
    out[t + 16..t + 20].copy_from_slice(&table_crc.to_le_bytes());
    out[t + 20..].fill(0);
    Some(out)
}

/// `read` on the input as it is and, when that differs, on its repaired form, each held to the bound.
pub fn both(data: &[u8], kind: u8, read: impl Fn(&[u8])) {
    bounded(data, || read(data));
    if let Some(fixed) = repair(data, kind).filter(|f| f != data) {
        bounded(&fixed, || read(&fixed));
    }
}
