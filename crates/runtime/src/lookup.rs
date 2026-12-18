//! Provisional (ADR 0045 I10, #838): the lookup index of a session. The type and the codec are in `arqlet_model` (`lookup`,
//! `binary`); this module builds the index of a sealed build, holds the sources a session knows, and answers `lookup`.
//!
//! A session holds its own index (made by `build` `seal` with `index`, or read from the record it was loaded from) and any number of
//! opened ones (`openIndex`, from an index file or a record: only the index is read), all in one `MultiIndex`. The own index says
//! which state of the session it describes (the change log's sequence and the content's revision); a write moves both, and an index
//! of an earlier state is not asked and not written to a record (`stale` in the answer). Matching is exact (bytes), see
//! `arqlet_model::lookup`.
use arqlet_model::lookup::{Entry, Field, LookupIndex, MultiIndex};
use arqlet_model::Snapshot;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

/// The name of a session's own source unless `index.source` says another.
pub(crate) const OWN: &str = "self";
const DEFAULT_LIMIT: usize = 100;
const MAX_LIMIT: usize = 10_000;
const BAD_KEY: &str = "must be \"label\" or \"payload:<key>\"";

/// Where a key comes from: the node's label, or a string property of its content.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Key {
    Label,
    Payload(String),
}

/// The key specification of `build` `seal`'s `index` (ADR 0045 I10): the engine has no notion of a qualified name, the host says
/// where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Spec {
    source: String,
    name: Key,
    qualified: Option<Key>,
}

impl Spec {
    /// `index` of a seal request: `true` (name = label, source `self`) or `{source?, name?, qualified?}` with `name` and
    /// `qualified` one of `"label"` and `"payload:<key>"`. `None` when the request has none.
    pub(crate) fn parse(v: &Value) -> Result<Option<Spec>, String> {
        let Some(index) = v
            .get("index")
            .filter(|i| !i.is_null() && **i != json!(false))
        else {
            return Ok(None);
        };
        let map = match index {
            Value::Bool(true) => Map::new(),
            Value::Object(map) => map.clone(),
            _ => return Err("index must be true or {source, name, qualified}".into()),
        };
        if let Some(unknown) = map
            .keys()
            .find(|k| !matches!(k.as_str(), "source" | "name" | "qualified"))
        {
            return Err(format!(
                "index has no `{unknown}`: the fields are source, name and qualified"
            ));
        }
        let source = match map.get("source") {
            None => OWN.to_string(),
            Some(Value::String(s)) if !s.is_empty() => s.clone(),
            Some(_) => return Err("index.source must be a non-empty text".into()),
        };
        let key = |field: &str| -> Result<Option<Key>, String> {
            match map.get(field) {
                None => Ok(None),
                Some(Value::String(s)) if s == "label" => Ok(Some(Key::Label)),
                Some(Value::String(s)) => match s.strip_prefix("payload:") {
                    Some(k) if !k.is_empty() => Ok(Some(Key::Payload(k.to_string()))),
                    _ => Err(format!("index.{field} {BAD_KEY}")),
                },
                Some(_) => Err(format!("index.{field} {BAD_KEY}")),
            }
        };
        Ok(Some(Spec {
            source,
            name: key("name")?.unwrap_or(Key::Label),
            qualified: key("qualified")?,
        }))
    }

    pub(crate) fn source(&self) -> &str {
        &self.source
    }

    /// The index of the nodes of the session's whole source graph. Edges are not indexed. A property that is not a text gives the
    /// node no key.
    pub(crate) fn build(
        &self,
        snapshot: &Snapshot,
        content: &crate::content::Content,
        partial: bool,
    ) -> Result<LookupIndex, String> {
        crate::rows::readable(snapshot, content, partial)?;
        if snapshot.compact_whole.is_some() {
            return Err("the session holds a compact graph form: no lookup index of it".into());
        }
        let graph = snapshot.whole_graph();
        let property = |key: &Key, id: &str| -> Option<String> {
            match key {
                Key::Label => None,
                Key::Payload(k) => match content.node(id)?.get(k)? {
                    Value::String(s) => Some(s.clone()),
                    _ => None,
                },
            }
        };
        // The text of the payload keys, per node (a label is borrowed from the node).
        let owned: Vec<[Option<String>; 2]> = graph
            .nodes
            .iter()
            .map(|n| {
                [
                    property(&self.name, &n.id),
                    self.qualified.as_ref().and_then(|k| property(k, &n.id)),
                ]
            })
            .collect();
        let entries = graph.nodes.iter().zip(&owned).map(|(n, own)| {
            let pick = |key: &Key, at: usize| match key {
                Key::Label => Some(n.label.as_str()),
                Key::Payload(_) => own[at].as_deref(),
            };
            Entry {
                id: &n.id,
                kind: &n.kind,
                name: pick(&self.name, 0),
                qualified: self.qualified.as_ref().and_then(|k| pick(k, 1)),
            }
        });
        LookupIndex::build(entries)
    }
}

/// What a session knows: the sources, and which of them is its own, as of which state.
#[derive(Clone, Default)]
pub(crate) struct Lookups {
    sources: MultiIndex,
    own: Option<Own>,
    /// Provisional (#845): the content key of each index by name (`LookupIndex::digest`), made once when the index is taken.
    digests: BTreeMap<String, u64>,
}

#[derive(Clone)]
struct Own {
    name: String,
    stamp: (u64, u64),
    index: Arc<LookupIndex>,
}

impl Lookups {
    /// Forgets the session's own index (an import, a load, a seal without `index`); opened ones stay.
    pub(crate) fn drop_own(&mut self) {
        if let Some(own) = self.own.take() {
            self.sources.remove(&own.name);
            self.digests.remove(&own.name);
        }
    }

    pub(crate) fn set_own(&mut self, name: &str, index: LookupIndex, stamp: (u64, u64)) {
        self.drop_own();
        let index = Arc::new(index);
        self.digests.insert(name.to_string(), index.digest());
        self.sources.insert(name, index.clone());
        self.own = Some(Own {
            name: name.to_string(),
            stamp,
            index,
        });
    }

    /// The session's own index, when it describes the state `stamp`.
    pub(crate) fn fresh_own(&self, stamp: (u64, u64)) -> Option<(&str, &Arc<LookupIndex>)> {
        let own = self.own.as_ref().filter(|o| o.stamp == stamp)?;
        Some((own.name.as_str(), &own.index))
    }

    fn is_own(&self, name: &str) -> bool {
        self.own.as_ref().is_some_and(|o| o.name == name)
    }

    /// The heap of the opened indexes (not the session's own, which the snapshot's accounts already stand beside).
    pub(crate) fn opened_bytes(&self) -> u64 {
        self.sources
            .sources()
            .filter(|(n, _)| !self.is_own(n))
            .map(|(_, i)| i.heap_bytes() as u64)
            .sum()
    }

    /// What the opened indexes would hold after opening `index` as `name` (a name already open is replaced).
    pub(crate) fn opened_after(&self, name: &str, index: &LookupIndex) -> u64 {
        let replaced = self
            .sources
            .sources()
            .find(|(n, _)| *n == name)
            .map_or(0, |(_, i)| i.heap_bytes() as u64);
        self.opened_bytes() - replaced + index.heap_bytes() as u64
    }

    pub(crate) fn is_own_name(&self, name: &str) -> bool {
        self.is_own(name)
    }

    pub(crate) fn open(&mut self, name: &str, index: LookupIndex) -> Result<Value, String> {
        if self.is_own(name) {
            return Err(format!(
                "{name} is the session's own index: open another under a name of its own"
            ));
        }
        let entries = index.len();
        self.digests.insert(name.to_string(), index.digest());
        self.sources.insert(name, Arc::new(index));
        Ok(json!({"ok": true, "source": name, "entries": entries, "sources": self.names()}))
    }

    pub(crate) fn close(&mut self, name: &str) -> Result<Value, String> {
        if self.is_own(name) {
            return Err(format!(
                "{name} is the session's own index, not an opened one"
            ));
        }
        if !self.sources.remove(name) {
            return Err(format!("no index is open as {name}"));
        }
        self.digests.remove(name);
        Ok(json!({"ok": true, "source": name, "sources": self.names()}))
    }

    /// The content key of the index open as `name`.
    pub(crate) fn digest(&self, name: &str) -> Option<u64> {
        self.digests.get(name).copied()
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        self.sources.sources().map(|(_, i)| i.heap_bytes()).sum()
    }

    fn names(&self) -> Vec<&str> {
        self.sources.sources().map(|(n, _)| n).collect()
    }

    /// `lookup`: `{text, by?, limit?}`. `count` (and `ambiguity`, the same number: 0 none, 1 one, more is ambiguous) is the number of
    /// entities that carry the text in the sources asked, whatever `limit` cuts from `matches`.
    pub(crate) fn lookup(&self, v: &Value, stamp: (u64, u64)) -> Result<Value, String> {
        let text = match v.get("text") {
            Some(Value::String(t)) if !t.is_empty() => t.as_str(),
            _ => return Err("lookup needs `text`: the reference, a non-empty text".into()),
        };
        let by_error = "lookup `by` is a list of id, name and qualifiedName";
        let by: Vec<Field> = match v.get("by") {
            None | Some(Value::Null) => Field::ALL.to_vec(),
            Some(Value::Array(list)) if !list.is_empty() => {
                let mut fields = Vec::new();
                for item in list {
                    let field = Field::ALL
                        .into_iter()
                        .find(|f| item.as_str() == Some(f.name()))
                        .ok_or(by_error)?;
                    if !fields.contains(&field) {
                        fields.push(field);
                    }
                }
                fields
            }
            Some(_) => return Err(by_error.into()),
        };
        let limit = match v.get("limit") {
            None | Some(Value::Null) => DEFAULT_LIMIT,
            Some(l) => match l.as_u64() {
                Some(n) if (1..=MAX_LIMIT as u64).contains(&n) => n as usize,
                _ => {
                    return Err(format!(
                        "limit must be a whole number from 1 to {MAX_LIMIT}"
                    ))
                }
            },
        };
        // An own index of another state is not asked.
        let stale = self
            .own
            .as_ref()
            .filter(|o| o.stamp != stamp)
            .map(|o| o.name.as_str());
        let found = self.sources.resolve(text, &by, limit, |n| Some(n) != stale);
        let per_source: BTreeMap<&str, usize> = self
            .sources
            .sources()
            .enumerate()
            .filter(|(_, (n, _))| Some(*n) != stale)
            .map(|(i, (n, _))| (n, found.per_source[i]))
            .collect();
        let matches: Vec<Value> = found
            .matches
            .iter()
            .map(|m| {
                let (source, index) = self.sources.source(m.source);
                let e = index.entity(m.ordinal);
                let mut row = json!({"source": source, "id": e.id, "kind": e.kind,
                    "by": m.by.iter().map(|f| f.name()).collect::<Vec<_>>()});
                if let Some(name) = e.name {
                    row["name"] = json!(name);
                }
                if let Some(q) = e.qualified {
                    row["qualifiedName"] = json!(q);
                }
                row
            })
            .collect();
        let mut answer = json!({"ok": true, "text": text, "count": found.total,
            "ambiguity": found.total, "perSource": per_source, "matches": matches});
        if found.total > limit {
            answer["truncated"] = json!(true);
        }
        if let Some(stale) = stale {
            answer["stale"] = json!([stale]);
        }
        Ok(answer)
    }

    /// `join` (ADR 0058, first slice): the sources, the name left out (the session's own index when `cross_only`, or when it
    /// describes an earlier state), and the own index named `stale` when it is asked about and describes an earlier state.
    pub(crate) fn join_sources(
        &self,
        stamp: (u64, u64),
        cross_only: bool,
    ) -> (&MultiIndex, Option<&str>, Option<&str>) {
        let own = self.own.as_ref();
        let stale = own.filter(|o| o.stamp != stamp).map(|o| o.name.as_str());
        let skipped = own
            .filter(|o| cross_only || o.stamp != stamp)
            .map(|o| o.name.as_str());
        (&self.sources, skipped, stale.filter(|_| !cross_only))
    }
}

/// Provisional (#845): the standard base64 (RFC 4648, `=` padding) of `text`, refused above `max` decoded bytes before anything is
/// allocated for them. Used where a host cannot make a framed call.
pub(crate) fn base64_decode(text: &str, max: u64) -> Result<Vec<u8>, String> {
    let raw = text.as_bytes();
    if raw.len() % 4 != 0 {
        return Err("data is not base64: its length is not a multiple of 4".into());
    }
    let too_big =
        || format!("data holds more than the {max} bytes the request allows (maxFileBytes)");
    if (raw.len() as u64 / 4) * 3 > max.saturating_add(2) {
        return Err(too_big());
    }
    let value = |c: u8| -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some(u32::from(c - b'A')),
            b'a'..=b'z' => Some(u32::from(c - b'a') + 26),
            b'0'..=b'9' => Some(u32::from(c - b'0') + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity(raw.len() / 4 * 3);
    let quads = raw.len() / 4;
    for (at, quad) in raw.chunks(4).enumerate() {
        let pad = if at + 1 == quads {
            quad.iter().rev().take_while(|c| **c == b'=').count()
        } else {
            0
        };
        if pad > 2 {
            return Err("data is not base64: too much padding".into());
        }
        let mut n = 0u32;
        for (i, c) in quad.iter().enumerate() {
            let v = if i >= 4 - pad {
                0
            } else {
                value(*c).ok_or("data is not base64: a character is outside the alphabet")?
            };
            n = n << 6 | v;
        }
        out.extend_from_slice(&n.to_be_bytes()[1..4 - pad]);
    }
    if out.len() as u64 > max {
        return Err(too_big());
    }
    Ok(out)
}
