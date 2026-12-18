//! Provisional (ADR 0045 I10, #838): the lookup index of a record, the optional section `LIDX` (and the file of kind 3 that holds it
//! alone). Not `REQUIRED` in a snapshot record (an older engine of the same format major ignores it), self-contained (its own string
//! block, so it is read without the record's string table, and the writer and reader of a record treat it as any other section).
use super::*;
use crate::lookup::{LookupIndex, NONE};

/// `LIDX` (count: the number of entities): a header of four `u32` (the number of strings, of entities, of named entities, of
/// entities with a qualified name), the string block laid out as `STRS` is (offsets, text, padding to 8), the entities as four `u32`
/// each (id, kind, name, qualified name as indices into the block, `0xFFFFFFFF` for none) in ascending order of the id's bytes, and
/// the two key lists (entity ordinals, ascending by key and then ordinal), each padded to 8 bytes.
pub(super) fn put_lookup(index: &LookupIndex) -> Vec<u8> {
    let mut out = Vec::with_capacity(index.heap_bytes() + 64);
    for n in [
        index.ends.len(),
        index.entities.len(),
        index.by_name.len(),
        index.by_qualified.len(),
    ] {
        put32(&mut out, n as u32);
    }
    for end in &index.ends {
        put32(&mut out, *end);
    }
    pad8(&mut out);
    out.extend_from_slice(index.text.as_bytes());
    pad8(&mut out);
    for e in &index.entities {
        for s in e {
            put32(&mut out, *s);
        }
    }
    pad8(&mut out);
    for list in [&index.by_name, &index.by_qualified] {
        for o in list.iter() {
            put32(&mut out, *o);
        }
        pad8(&mut out);
    }
    out
}

/// Reads an `LIDX` section. Every count is checked against the bytes that are there before anything is allocated from it, and the
/// order the lookups rely on (ids ascending, each key list ascending and complete) is checked, so a damaged file is refused here.
pub(super) fn get_lookup(section: &Section<'_>) -> Result<LookupIndex, BinaryError> {
    let bad = |why: &str| BinaryError::bad(why.to_string()).at(LIDX);
    let mut c = Columns {
        tag: LIDX,
        data: section.data,
        at: 0,
    };
    let head = c.column(4, 4)?;
    let (strings, entities, named, qualified) = (
        u64::from(rd32(head, 0)),
        u64::from(rd32(head, 4)),
        u64::from(rd32(head, 8)),
        u64::from(rd32(head, 12)),
    );
    if entities != section.count {
        return Err(bad("the count is not the number of entities"));
    }
    let offsets = c.column(strings, 4)?;
    let mut ends = Vec::with_capacity(offsets.len() / 4);
    let mut prev = 0u32;
    for w in offsets.chunks_exact(4) {
        let o = rd32(w, 0);
        if o < prev {
            return Err(bad("the offsets of the strings are not monotone"));
        }
        ends.push(o);
        prev = o;
    }
    let text = std::str::from_utf8(c.column(u64::from(prev), 1)?)
        .map_err(|_| bad("the strings are not UTF-8"))?;
    if !ends.iter().all(|e| text.is_char_boundary(*e as usize)) {
        return Err(bad("an offset splits a character"));
    }
    let table = c.column(entities * 4, 4)?;
    let by_name = c.column(named, 4)?;
    let by_qualified = c.column(qualified, 4)?;
    c.done()?;
    let list = |b: &[u8]| -> Vec<u32> { b.chunks_exact(4).map(|w| rd32(w, 0)).collect() };
    let flat = list(table);
    let index = LookupIndex {
        text: text.to_string(),
        ends,
        entities: flat
            .chunks_exact(4)
            .map(|e| [e[0], e[1], e[2], e[3]])
            .collect(),
        by_name: list(by_name),
        by_qualified: list(by_qualified),
    };
    let count = index.ends.len() as u32;
    let known = |s: u32| s == NONE || s < count;
    if index
        .entities
        .iter()
        .any(|e| e[0] >= count || e[1] >= count || !known(e[2]) || !known(e[3]))
    {
        return Err(bad("a string index is out of range"));
    }
    let id = |o: usize| index.string(index.entities[o][0]).as_bytes();
    if (1..index.entities.len()).any(|o| id(o - 1) >= id(o)) {
        return Err(bad("the ids are not strictly ascending"));
    }
    for (slot, keys) in [(2usize, &index.by_name), (3, &index.by_qualified)] {
        let have = index.entities.iter().filter(|e| e[slot] != NONE).count();
        let key = |o: u32| index.entities.get(o as usize).map(|e| e[slot]);
        if keys.len() != have
            || keys.iter().any(|o| key(*o).is_none_or(|s| s == NONE))
            || keys.windows(2).any(|w| {
                let (a, b) = (
                    index.string(index.entities[w[0] as usize][slot]).as_bytes(),
                    index.string(index.entities[w[1] as usize][slot]).as_bytes(),
                );
                a.cmp(b).then(w[0].cmp(&w[1])) != std::cmp::Ordering::Less
            })
        {
            return Err(bad("a key list is not complete and in order"));
        }
    }
    Ok(index)
}
