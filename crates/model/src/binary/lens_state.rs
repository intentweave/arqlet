//! Provisional (#910): the lens state of a snapshot record, the optional sections `LENS` (the lens definitions, one JSON text) and
//! `OVWP` (the places of each lens's overview, binary columns). Both are written after the sections of the snapshot and are not
//! `REQUIRED` (an older engine of the same format major ignores them); `OVWP` has a string block of its own, so the section can be
//! made and read whole, without the string table of the record (the streaming writer and reader treat it as any other section).
use super::*;
use crate::StableSort;

/// The optional sections of the lens state. A file without them is the file of `encode_snapshot`, byte for byte.
#[derive(Clone, Debug, Default)]
pub struct LensSections {
    /// `LENS`: `{name: definition}`, as the host gave it.
    pub lenses: Option<Vec<u8>>,
    /// `OVWP`: the places of each lens's overview.
    pub overviews: OverviewSet,
    /// Provisional (#838): `LIDX`, the lookup index (not lens state; it travels with these optional sections).
    pub lookup: Option<std::sync::Arc<LookupIndex>>,
}

/// The places of one lens's overview as a host has them: the columns of an `overview` answer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OverviewPlaces {
    pub lens: String,
    pub ids: Vec<String>,
    pub x: Vec<f64>,
    pub y: Vec<f64>,
    pub r: Vec<f64>,
    /// Index into `ids` of the parent, -1 for none; empty when the overview has no parent column.
    pub parent: Vec<i32>,
}

impl OverviewPlaces {
    /// The columns are of one length, the numbers finite, the parents indices into `ids` that lead to no cycle (and none to itself).
    pub fn check(&self) -> Result<(), String> {
        let n = self.ids.len();
        if self.x.len() != n || self.y.len() != n || self.r.len() != n {
            return Err(format!("overviews.{}: {SHAPE}", self.lens));
        }
        columns_ok(&self.lens, n, [&self.x, &self.y, &self.r], &self.parent)
    }
}

const SHAPE: &str =
    "ids, x, y, r (and parent) must be columns of one length, parents indices of ids";

/// The checks of the columns that do not depend on how the ids are held.
fn columns_ok(lens: &str, n: usize, numbers: [&[f64]; 3], parent: &[i32]) -> Result<(), String> {
    if numbers.iter().any(|c| c.len() != n)
        || (!parent.is_empty()
            && (parent.len() != n || parent.iter().any(|p| *p < -1 || i64::from(*p) >= n as i64)))
    {
        return Err(format!("overviews.{lens}: {SHAPE}"));
    }
    if !numbers.iter().all(|c| c.iter().all(|v| v.is_finite())) {
        return Err(format!("overviews.{lens}: a place is not a finite number"));
    }
    // No place is its own ancestor. Each chain of parents is followed once (0 new, 1 on the chain being followed, 2 done).
    let mut state = vec![0u8; parent.len()];
    let mut chain: Vec<usize> = Vec::new();
    for start in 0..parent.len() {
        let mut at = start;
        loop {
            match state[at] {
                1 => {
                    return Err(format!(
                        "overviews.{lens}: the parents of place {at} lead back to it (a place is its own ancestor)"
                    ))
                }
                2 => break,
                _ => {}
            }
            state[at] = 1;
            chain.push(at);
            if parent[at] < 0 {
                break;
            }
            at = parent[at] as usize;
        }
        for done in chain.drain(..) {
            state[done] = 2;
        }
    }
    Ok(())
}

/// The places of the overviews of a record as the file holds them: the ids are indices into one block of strings, so that
/// 500,000 places of three lenses are 28 bytes each, and not 28 and an allocation each.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OverviewSet {
    text: String,
    ends: Vec<u32>,
    overviews: Vec<Overview>,
}

#[derive(Clone, Debug, PartialEq)]
struct Overview {
    lens: u32,
    ids: Vec<u32>,
    x: Vec<f64>,
    y: Vec<f64>,
    r: Vec<f64>,
    parent: Vec<i32>,
}

/// One overview of an `OverviewSet`.
#[derive(Clone, Copy)]
pub struct OverviewRef<'a> {
    set: &'a OverviewSet,
    o: &'a Overview,
}

impl<'a> OverviewRef<'a> {
    pub fn lens(&self) -> &'a str {
        self.set.string(self.o.lens)
    }
    pub fn len(&self) -> usize {
        self.o.ids.len()
    }
    pub fn is_empty(&self) -> bool {
        self.o.ids.is_empty()
    }
    pub fn id(&self, k: usize) -> &'a str {
        self.set.string(self.o.ids[k])
    }
    pub fn x(&self) -> &'a [f64] {
        &self.o.x
    }
    pub fn y(&self) -> &'a [f64] {
        &self.o.y
    }
    pub fn r(&self) -> &'a [f64] {
        &self.o.r
    }
    /// The index of the parent of place `k`, if it has one.
    pub fn parent(&self, k: usize) -> Option<usize> {
        self.o.parent.get(k).and_then(|p| usize::try_from(*p).ok())
    }
}

impl OverviewSet {
    /// The set of these places (checked), in the order of the lens names, which must be different.
    pub fn from_places(places: &[OverviewPlaces]) -> Result<OverviewSet, String> {
        let mut order: Vec<&OverviewPlaces> = places.iter().collect();
        order.stable_sort_by(|a, b| a.lens.cmp(&b.lens));
        let mut set = OverviewSet::default();
        let mut index: HashMap<&str, u32> = HashMap::new();
        for (i, o) in order.iter().enumerate() {
            if i > 0 && order[i - 1].lens == o.lens {
                return Err(format!("overviews: lens {} twice", o.lens));
            }
            o.check()?;
            let lens = set.intern(&mut index, &o.lens)?;
            let ids = o
                .ids
                .iter()
                .map(|id| set.intern(&mut index, id))
                .collect::<Result<Vec<u32>, String>>()?;
            set.overviews.push(Overview {
                lens,
                ids,
                x: o.x.clone(),
                y: o.y.clone(),
                r: o.r.clone(),
                parent: o.parent.clone(),
            });
        }
        Ok(set)
    }

    fn intern<'a>(&mut self, index: &mut HashMap<&'a str, u32>, s: &'a str) -> Result<u32, String> {
        if let Some(i) = index.get(s) {
            return Ok(*i);
        }
        let i = u32::try_from(self.ends.len())
            .ok()
            .filter(|i| *i != NONE)
            .ok_or("overviews: too many strings")?;
        self.text.push_str(s);
        let end =
            u32::try_from(self.text.len()).map_err(|_| "overviews: the strings pass 4 GiB")?;
        self.ends.push(end);
        index.insert(s, i);
        Ok(i)
    }

    fn string(&self, i: u32) -> &str {
        let at = |k: usize| if k == 0 { 0 } else { self.ends[k - 1] as usize };
        &self.text[at(i as usize)..at(i as usize + 1)]
    }

    pub fn is_empty(&self) -> bool {
        self.overviews.is_empty()
    }

    pub fn len(&self) -> usize {
        self.overviews.len()
    }

    /// The overviews, in the order of the lens names.
    pub fn iter(&self) -> impl Iterator<Item = OverviewRef<'_>> {
        self.overviews
            .iter()
            .map(move |o| OverviewRef { set: self, o })
    }

    pub fn get(&self, lens: &str) -> Option<OverviewRef<'_>> {
        self.iter().find(|o| o.lens() == lens)
    }

    /// What the set takes in memory, in bytes.
    pub fn heap_bytes(&self) -> usize {
        self.text.len()
            + 4 * self.ends.len()
            + self
                .overviews
                .iter()
                .map(|o| {
                    4 * (o.ids.len() + o.parent.len()) + 8 * (o.x.len() + o.y.len() + o.r.len())
                })
                .sum::<usize>()
    }
}

/// `OVWP` (count: the number of overviews): a header of two `u32` (the number of strings, zero), the string block laid out as
/// `STRS` is (offsets, text, padding to 8), then per overview, in ascending order of the lens names: a header of four `u32` (the
/// name's index in the block, the number of places `n`, flags with bit 0 = a parent column, zero) and the columns, each padded to 8
/// bytes: `ids` (`u32`, indices into the block), `x`, `y`, `r` (`f64`, little-endian, raw) and `parent` (`i32`, -1 for none) when
/// flagged. The file's own `STRS` is not used, so that the section is the same whichever way the record is written.
pub(super) fn put_overviews(set: &OverviewSet) -> Vec<u8> {
    let mut out = Vec::new();
    put32(&mut out, set.ends.len() as u32);
    put32(&mut out, 0);
    for end in &set.ends {
        put32(&mut out, *end);
    }
    pad8(&mut out);
    out.extend_from_slice(set.text.as_bytes());
    pad8(&mut out);
    for o in &set.overviews {
        put32(&mut out, o.lens);
        put32(&mut out, o.ids.len() as u32);
        put32(&mut out, u32::from(!o.parent.is_empty()));
        put32(&mut out, 0);
        for id in &o.ids {
            put32(&mut out, *id);
        }
        pad8(&mut out);
        for column in [&o.x, &o.y, &o.r] {
            for v in column.iter() {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        for p in &o.parent {
            out.extend_from_slice(&p.to_le_bytes());
        }
        pad8(&mut out);
    }
    out
}

/// Reads an `OVWP` section. Every count is checked against the bytes that are there before anything is allocated from it.
pub(super) fn get_overviews(section: &Section<'_>) -> Result<OverviewSet, BinaryError> {
    let bad = |why: &str| BinaryError::bad(why.to_string()).at(OVWP);
    let mut c = Columns {
        tag: OVWP,
        data: section.data,
        at: 0,
    };
    let head = c.column(2, 4)?;
    if rd32(head, 4) != 0 {
        return Err(bad("the header has bits that are not defined"));
    }
    let strings = u64::from(rd32(head, 0));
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
    let mut set = OverviewSet {
        text: text.to_string(),
        ends,
        overviews: Vec::new(),
    };
    for _ in 0..section.count {
        let h = c.column(4, 4)?;
        let (lens, n, flags, zero) = (rd32(h, 0), rd32(h, 4), rd32(h, 8), rd32(h, 12));
        if flags > 1 || zero != 0 {
            return Err(bad("an overview header has bits that are not defined"));
        }
        let n = u64::from(n);
        let ids = c.column(n, 4)?;
        let floats = |b: &[u8]| -> Vec<f64> {
            b.chunks_exact(8)
                .map(|w| f64::from_le_bytes(w.try_into().expect("8 bytes")))
                .collect()
        };
        let (x, y, r) = (
            floats(c.column(n, 8)?),
            floats(c.column(n, 8)?),
            floats(c.column(n, 8)?),
        );
        let parent: Vec<i32> = if flags == 1 {
            c.column(n, 4)?
                .chunks_exact(4)
                .map(|w| i32::from_le_bytes(w.try_into().expect("4 bytes")))
                .collect()
        } else {
            Vec::new()
        };
        let ids: Vec<u32> = ids.chunks_exact(4).map(|w| rd32(w, 0)).collect();
        let count = set.ends.len() as u32;
        if lens >= count || ids.iter().any(|i| *i >= count) {
            return Err(bad("a string index is out of range"));
        }
        let name = set.string(lens).to_string();
        if let Some(last) = set.overviews.last() {
            if set.string(last.lens) >= name.as_str() {
                return Err(bad("the lens names are not strictly ascending"));
            }
        }
        columns_ok(&name, ids.len(), [&x, &y, &r], &parent).map_err(|why| bad(&why))?;
        set.overviews.push(Overview {
            lens,
            ids,
            x,
            y,
            r,
            parent,
        });
    }
    c.done()?;
    Ok(set)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(parent: Vec<i32>) -> OverviewPlaces {
        let n = parent.len();
        OverviewPlaces {
            lens: "l".into(),
            ids: (0..n).map(|i| format!("n{i}")).collect(),
            x: vec![0.0; n],
            y: vec![0.0; n],
            r: vec![1.0; n],
            parent,
        }
    }

    fn read(data: &[u8], count: u64) -> Result<OverviewSet, BinaryError> {
        get_overviews(&Section {
            tag: OVWP,
            sflags: 0,
            count,
            data,
        })
    }

    #[test]
    fn a_place_that_is_its_own_ancestor_is_refused_by_the_writer_and_by_the_reader() {
        for parent in [vec![0], vec![1, 0], vec![-1, 2, 3, 1], vec![-1, 0, 1, 2]] {
            let cyclic = parent != vec![-1, 0, 1, 2];
            let p = places(parent.clone());
            assert_eq!(p.check().is_err(), cyclic, "{parent:?}");
            assert_eq!(OverviewSet::from_places(&[p]).is_err(), cyclic);
        }
        // The reader does not trust a file: a set made without the check (as a damaged file would be) is refused as badBinary.
        let mut set = OverviewSet::from_places(&[places(vec![-1, 0])]).unwrap();
        set.overviews[0].parent = vec![1, 0];
        let refused = read(&put_overviews(&set), 1)
            .err()
            .expect("a cycle is refused");
        assert_eq!(refused.kind.name(), "badBinary");
        assert!(refused.reason.contains("its own ancestor"), "{refused}");
        set.overviews[0].parent = vec![0, -1];
        assert!(read(&put_overviews(&set), 1).is_err(), "its own parent");
    }

    #[test]
    fn counts_are_checked_against_the_bytes_before_anything_is_allocated() {
        let data = put_overviews(&OverviewSet::from_places(&[places(vec![-1, 0])]).unwrap());
        assert!(read(&data, 1).is_ok());
        assert!(read(&data, u64::MAX).is_err());
        // The number of strings, then the number of places, claimed larger than the section.
        // (header 8 bytes, 3 offsets padded to 16, 5 bytes of text padded to 8: the overview's header starts at 32, `n` at 36)
        for at in [0usize, 36] {
            let mut bad = data.clone();
            bad[at..at + 4].copy_from_slice(&(u32::MAX - 1).to_le_bytes());
            assert!(read(&bad, 1).is_err(), "{at}");
        }
    }
}
