//! Provisional (ADR 0045 I10, #838): the compact read-only lookup index. Given a reference as text (an id, a name, a qualified name),
//! find the entities that carry it, using id, kind, name and qualified name only.
//!
//! One `LookupIndex` is one source: its entities sorted by id (bytes), the three strings of each as indices into one pool, and two
//! key lists (entity ordinals sorted by name, by qualified name) that lookups binary-search. A `MultiIndex` holds several sources by
//! name and asks each in turn. Matching is exact: the bytes of the key are the bytes of the reference (no case folding, no trimming,
//! no separator rules; the qualified name is the host's model). Names repeat, so a lookup returns every entity that carries the
//! text and the caller sees how many. The codec (`LIDX`, ADR 0046) is in `binary`; this type has no I/O.
use crate::StableSort;
use std::collections::HashMap;
use std::sync::Arc;

/// A string index that is not there.
pub(crate) const NONE: u32 = u32::MAX;

/// The fields a reference can be matched against.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Field {
    Id,
    Name,
    Qualified,
}

impl Field {
    pub const ALL: [Field; 3] = [Field::Id, Field::Name, Field::Qualified];

    pub fn name(self) -> &'static str {
        match self {
            Field::Id => "id",
            Field::Name => "name",
            Field::Qualified => "qualifiedName",
        }
    }
}

/// One entity as the builder takes it.
#[derive(Clone, Copy, Debug)]
pub struct Entry<'a> {
    pub id: &'a str,
    pub kind: &'a str,
    pub name: Option<&'a str>,
    pub qualified: Option<&'a str>,
}

/// One source's index. See the module's text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LookupIndex {
    pub(crate) text: String,
    /// The end of each pooled string in `text`.
    pub(crate) ends: Vec<u32>,
    /// Per entity, in order of id: the indices of its id, kind, name and qualified name (`NONE` for a missing one).
    pub(crate) entities: Vec<[u32; 4]>,
    /// Entity ordinals that have a name, ordered by (name, ordinal); likewise for qualified names.
    pub(crate) by_name: Vec<u32>,
    pub(crate) by_qualified: Vec<u32>,
}

/// One entity of an index, as read.
#[derive(Clone, Copy, Debug)]
pub struct EntityRef<'a> {
    pub id: &'a str,
    pub kind: &'a str,
    pub name: Option<&'a str>,
    pub qualified: Option<&'a str>,
}

impl LookupIndex {
    /// The index of these entries (any order). A duplicate id is refused.
    pub fn build<'a>(entries: impl IntoIterator<Item = Entry<'a>>) -> Result<LookupIndex, String> {
        let mut entries: Vec<Entry<'a>> = entries.into_iter().collect();
        if u32::try_from(entries.len()).map_or(true, |n| n == NONE) {
            return Err("the index has too many entities".into());
        }
        entries.stable_sort_by(|a, b| a.id.as_bytes().cmp(b.id.as_bytes()));
        if let Some(pair) = entries.windows(2).find(|w| w[0].id == w[1].id) {
            return Err(format!("the id {} is twice in the index", pair[0].id));
        }
        let mut index = LookupIndex::default();
        let mut pooled: HashMap<&'a str, u32> = HashMap::new();
        let mut intern = |index: &mut LookupIndex, s: &'a str| -> Result<u32, String> {
            if let Some(i) = pooled.get(s) {
                return Ok(*i);
            }
            let i = u32::try_from(index.ends.len())
                .ok()
                .filter(|i| *i != NONE)
                .ok_or("the index has too many strings")?;
            index.text.push_str(s);
            let end = u32::try_from(index.text.len())
                .map_err(|_| "the strings of the index pass 4 GiB")?;
            index.ends.push(end);
            pooled.insert(s, i);
            Ok(i)
        };
        for e in &entries {
            let id = intern(&mut index, e.id)?;
            let kind = intern(&mut index, e.kind)?;
            let name = match e.name {
                Some(s) => intern(&mut index, s)?,
                None => NONE,
            };
            let qualified = match e.qualified {
                Some(s) => intern(&mut index, s)?,
                None => NONE,
            };
            index.entities.push([id, kind, name, qualified]);
        }
        index.sort_keys();
        Ok(index)
    }

    fn sort_keys(&mut self) {
        for (slot, list) in [(2usize, true), (3, false)] {
            let mut keys: Vec<u32> = (0..self.entities.len() as u32)
                .filter(|o| self.entities[*o as usize][slot] != NONE)
                .collect();
            keys.stable_sort_by(|a, b| {
                let (x, y) = (
                    self.string(self.entities[*a as usize][slot]),
                    self.string(self.entities[*b as usize][slot]),
                );
                x.as_bytes().cmp(y.as_bytes()).then(a.cmp(b))
            });
            if list {
                self.by_name = keys;
            } else {
                self.by_qualified = keys;
            }
        }
    }

    pub(crate) fn string(&self, i: u32) -> &str {
        let at = |k: usize| if k == 0 { 0 } else { self.ends[k - 1] as usize };
        &self.text[at(i as usize)..at(i as usize + 1)]
    }

    fn opt(&self, i: u32) -> Option<&str> {
        (i != NONE).then(|| self.string(i))
    }

    pub fn len(&self) -> usize {
        self.entities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    /// The entity with this ordinal (ordinals are the order of the ids as bytes).
    pub fn entity(&self, ordinal: usize) -> EntityRef<'_> {
        let [id, kind, name, qualified] = self.entities[ordinal];
        EntityRef {
            id: self.string(id),
            kind: self.string(kind),
            name: self.opt(name),
            qualified: self.opt(qualified),
        }
    }

    /// The ordinal of the entity with this id.
    pub fn find_id(&self, id: &str) -> Option<usize> {
        self.entities
            .binary_search_by(|e| self.string(e[0]).as_bytes().cmp(id.as_bytes()))
            .ok()
    }

    fn range<'a>(&self, list: &'a [u32], slot: usize, key: &str) -> &'a [u32] {
        let at = |o: u32| self.string(self.entities[o as usize][slot]).as_bytes();
        let lo = list.partition_point(|o| at(*o) < key.as_bytes());
        let hi = lo + list[lo..].partition_point(|o| at(*o) == key.as_bytes());
        &list[lo..hi]
    }

    /// The ordinals of the entities whose name is exactly `name`, in ordinal order.
    pub fn find_name(&self, name: &str) -> &[u32] {
        self.range(&self.by_name, 2, name)
    }

    /// The ordinals of the entities whose qualified name is exactly `qualified`, in ordinal order.
    pub fn find_qualified(&self, qualified: &str) -> &[u32] {
        self.range(&self.by_qualified, 3, qualified)
    }

    /// Provisional (#845): a 64-bit FNV-1a key of the index's content (strings, string ends and entities), the same on every platform
    /// (`u64` arithmetic, fixed byte order). Two indexes of equal content have the same key; a host compares keys to see that an
    /// answer was made from the index it holds. Not a security measure.
    pub fn digest(&self) -> u64 {
        const PRIME: u64 = 0x0000_0100_0000_01b3;
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut eat = |bytes: &[u8]| {
            for b in bytes {
                h = (h ^ u64::from(*b)).wrapping_mul(PRIME);
            }
        };
        eat(&(self.text.len() as u64).to_le_bytes());
        eat(self.text.as_bytes());
        for e in &self.ends {
            eat(&e.to_le_bytes());
        }
        for entity in &self.entities {
            for s in entity {
                eat(&s.to_le_bytes());
            }
        }
        h
    }

    /// What the index takes in memory, in bytes.
    pub fn heap_bytes(&self) -> usize {
        self.text.len()
            + 4 * self.ends.len()
            + 16 * self.entities.len()
            + 4 * (self.by_name.len() + self.by_qualified.len())
    }
}

/// One match of a reference in a `MultiIndex`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    /// The position of the source in the order they were added.
    pub source: usize,
    pub ordinal: usize,
    /// The fields the reference equals, in the order id, name, qualified name.
    pub by: Vec<Field>,
}

/// Several named sources, asked in turn.
#[derive(Clone, Debug, Default)]
pub struct MultiIndex {
    sources: Vec<(String, Arc<LookupIndex>)>,
}

impl MultiIndex {
    /// Adds a source, or replaces the one of this name (it keeps its place).
    pub fn insert(&mut self, name: &str, index: Arc<LookupIndex>) {
        match self.sources.iter_mut().find(|(n, _)| n == name) {
            Some(slot) => slot.1 = index,
            None => self.sources.push((name.to_string(), index)),
        }
    }

    pub fn remove(&mut self, name: &str) -> bool {
        let before = self.sources.len();
        self.sources.retain(|(n, _)| n != name);
        self.sources.len() != before
    }

    pub fn is_empty(&self) -> bool {
        self.sources.is_empty()
    }

    pub fn sources(&self) -> impl Iterator<Item = (&str, &LookupIndex)> {
        self.sources.iter().map(|(n, i)| (n.as_str(), i.as_ref()))
    }

    pub fn source(&self, position: usize) -> (&str, &LookupIndex) {
        let (n, i) = &self.sources[position];
        (n, i)
    }

    /// Provisional (#845): an upper bound of what `resolve` would count for `text`: the postings of the key in the sources `ask`
    /// accepts, by field (an entity found by two fields is counted twice). Two binary searches per source and field; nothing is
    /// collected or sorted, so it is cheap however many entities carry the key.
    pub fn bound(&self, text: &str, fields: &[Field], ask: impl Fn(&str) -> bool) -> usize {
        self.sources
            .iter()
            .filter(|(name, _)| ask(name))
            .map(|(_, index)| {
                fields
                    .iter()
                    .map(|f| match f {
                        Field::Id => usize::from(index.find_id(text).is_some()),
                        Field::Name => index.find_name(text).len(),
                        Field::Qualified => index.find_qualified(text).len(),
                    })
                    .sum::<usize>()
            })
            .sum()
    }

    /// The entities of the sources `ask` accepts that `text` equals in one of `fields`, each once, in source order and then ordinal order.
    /// All are counted (`total`, and `per_source`, aligned with `sources()`); only the first `limit` are materialised.
    pub fn resolve(
        &self,
        text: &str,
        fields: &[Field],
        limit: usize,
        ask: impl Fn(&str) -> bool,
    ) -> Resolved {
        let mut out = Resolved {
            total: 0,
            per_source: vec![0; self.sources.len()],
            matches: Vec::new(),
        };
        for (source, (name, index)) in self.sources.iter().enumerate() {
            if !ask(name) {
                continue;
            }
            let mut hits: Vec<(usize, Field)> = Vec::new();
            for field in fields {
                match field {
                    Field::Id => hits.extend(index.find_id(text).map(|o| (o, Field::Id))),
                    Field::Name => hits.extend(
                        index
                            .find_name(text)
                            .iter()
                            .map(|o| (*o as usize, Field::Name)),
                    ),
                    Field::Qualified => hits.extend(
                        index
                            .find_qualified(text)
                            .iter()
                            .map(|o| (*o as usize, Field::Qualified)),
                    ),
                }
            }
            hits.stable_sort();
            let mut last: Option<usize> = None;
            for (ordinal, field) in hits {
                if last == Some(ordinal) {
                    if let Some(m) = out.matches.last_mut().filter(|m| m.source == source) {
                        if m.ordinal == ordinal {
                            m.by.push(field);
                        }
                    }
                    continue;
                }
                last = Some(ordinal);
                out.total += 1;
                out.per_source[source] += 1;
                if out.matches.len() < limit {
                    out.matches.push(Match {
                        source,
                        ordinal,
                        by: vec![field],
                    });
                }
            }
        }
        out
    }
}

/// The answer of [`MultiIndex::resolve`]: the whole count and the first matches.
pub struct Resolved {
    pub total: usize,
    pub per_source: Vec<usize>,
    pub matches: Vec<Match>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry<'a>(id: &'a str, name: Option<&'a str>, qualified: Option<&'a str>) -> Entry<'a> {
        Entry {
            id,
            kind: "fn",
            name,
            qualified,
        }
    }

    #[test]
    fn names_repeat_and_every_carrier_is_found() {
        let index = LookupIndex::build([
            entry("b", Some("run"), Some("a.run")),
            entry("a", Some("run"), Some("b.run")),
            entry("c", None, None),
            entry("d", Some("Run"), None),
        ])
        .unwrap();
        assert_eq!(index.len(), 4);
        assert_eq!(index.find_name("run"), &[0, 1]);
        assert_eq!(index.find_name("Run"), &[3]);
        assert!(index.find_name("ru").is_empty());
        assert_eq!(index.find_qualified("a.run"), &[1]);
        assert_eq!(index.find_id("c"), Some(2));
        assert_eq!(index.find_id("zz"), None);
        assert!(LookupIndex::build([entry("a", None, None), entry("a", None, None)]).is_err());
    }

    #[test]
    fn a_limit_cuts_the_rows_and_not_the_count() {
        let ids: Vec<String> = (0..50).map(|i| format!("n{i:02}")).collect();
        let index = LookupIndex::build(ids.iter().map(|id| Entry {
            id,
            kind: "fn",
            name: Some("run"),
            qualified: Some("run"),
        }))
        .unwrap();
        let mut multi = MultiIndex::default();
        multi.insert("a", Arc::new(index));
        let all = multi.resolve("run", &Field::ALL, 1000, |_| true);
        let few = multi.resolve("run", &Field::ALL, 3, |_| true);
        assert_eq!((all.total, few.total), (50, 50));
        assert_eq!(few.per_source, vec![50]);
        assert_eq!(few.matches.len(), 3);
        for (a, b) in few.matches.iter().zip(&all.matches) {
            assert_eq!((a.ordinal, &a.by), (b.ordinal, &b.by));
            assert_eq!(a.by, vec![Field::Name, Field::Qualified]);
        }
        assert_eq!(multi.resolve("run", &Field::ALL, 3, |_| false).total, 0);
    }

    #[test]
    fn an_entity_matched_by_two_fields_is_one_match() {
        let index = LookupIndex::build([
            entry("x", Some("x"), Some("x")),
            entry("y", Some("x"), None),
        ])
        .unwrap();
        let mut multi = MultiIndex::default();
        multi.insert("s", Arc::new(index));
        let found = multi.resolve("x", &Field::ALL, 100, |_| true).matches;
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].by, vec![Field::Id, Field::Name, Field::Qualified]);
        assert_eq!(found[1].by, vec![Field::Name]);
        assert_eq!(multi.resolve("x", &[Field::Id], 100, |_| true).total, 1);
    }

    /// The measurement of the results file `benchmarks/results/lookup-index-838-20261217.md` (not run with the suite):
    /// `cargo test --release -p arqlet-model --lib lookup::tests::measure -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn measure_the_index_per_entity() {
        use std::time::Instant;
        for n in [100_000usize, 1_000_000] {
            // Ids like `pkg/mod123/f4567`, a name shared by about eight entities, a qualified name that is unique.
            let ids: Vec<String> = (0..n).map(|i| format!("pkg/mod{}/f{i}", i % 997)).collect();
            let names: Vec<String> = (0..n).map(|i| format!("fn_{}", i % (n / 8))).collect();
            let qualified: Vec<String> = (0..n)
                .map(|i| format!("pkg.mod{}.fn_{}.f{i}", i % 997, i % (n / 8)))
                .collect();
            let started = Instant::now();
            let index = LookupIndex::build((0..n).map(|i| Entry {
                id: &ids[i],
                kind: ["fn", "type", "mod"][i % 3],
                name: Some(&names[i]),
                qualified: Some(&qualified[i]),
            }))
            .unwrap();
            let built = started.elapsed();
            let pooled = index.text.len() as f64 / n as f64;
            let started = Instant::now();
            let mut found = 0usize;
            for k in 0..20_000usize {
                let i = k * (n / 20_000);
                found += usize::from(index.find_id(&ids[i]).is_some())
                    + index.find_name(&names[i]).len()
                    + index.find_qualified(&qualified[i]).len();
            }
            let asked = started.elapsed();
            let bytes = crate::binary::encode_index(&index).unwrap().len();
            println!(
                "n {n}: heap {} B = {:.1} B per entity, of which about {:.1} are the pooled text and {:.1} the tables; build {:?}; 20000 asks of the three keys {:?} ({} found); the index file {:.1} B per entity",
                index.heap_bytes(),
                index.heap_bytes() as f64 / n as f64,
                pooled,
                index.heap_bytes() as f64 / n as f64 - pooled,
                built,
                asked,
                found,
                bytes as f64 / n as f64,
            );
        }
    }
}
