//! Provisional (#913): the binary frame of a column batch, the body of a framed `build` `append` (`bytes: true`). It carries the
//! columns of `arqlet_model::GraphColumns` as one string table and little-endian `u32` columns, so that a host writes and the engine
//! reads a batch with no JSON per node.
//!
//! Layout (all `u32` little-endian, the first four parts 4-aligned by construction):
//!
//! 1. header, 8 words: `version` (1), `strings` (the count), `bytes` (of the text), `nodes`, `edges`, `flags` (bit 0: the weight
//!    column is there), two reserved words (0);
//! 2. `offsets`: `strings + 1` words, the start of each string in the text (the first is 0, the last is `bytes`, never decreasing);
//! 3. the node columns, `nodes` words each: `nodeIds`, `nodeKinds`, `nodeLabels`, `nodeParents`;
//! 4. the edge columns, `edges` words each: `edgeIds`, `edgeKinds`, `edgeSources`, `edgeTargets`, and `edgeWeights` when bit 0 of
//!    `flags` is set;
//! 5. the text: the strings, UTF-8, one after the other.
//!
//! A string column holds an index into the table; `0xFFFF_FFFF` in `nodeParents` and `edgeTargets` is none (top level, unresolved),
//! in `edgeWeights` no weight (so a weight is below 2^32 - 1). A frame is refused, by name, when its length is not what the header
//! says, an offset or an index is out of range, or the text is not UTF-8 at the string boundaries. Counts and sizes are checked in
//! `u64` before anything is allocated from them.
use arqlet_model::{Graph, GraphColumns};

/// The word that says none in a column.
pub const NONE: u32 = u32::MAX;
const VERSION: u32 = 1;
const HEADER: u64 = 32;

fn word(bytes: &[u8], i: u64) -> u32 {
    let at = (i * 4) as usize;
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

/// The counts a frame's header says: nodes, edges and the bytes of text (a lower bound of the strings' length), `None` when it is
/// shorter than a header. Read before the frame is decoded, to check what a decode would waste.
pub fn counts(bytes: &[u8]) -> Option<(u64, u64, u64)> {
    (bytes.len() as u64 >= HEADER).then(|| {
        (
            u64::from(word(bytes, 3)),
            u64::from(word(bytes, 4)),
            u64::from(word(bytes, 2)),
        )
    })
}

/// The graph of the batch a frame holds (its nodes and edges; no ports). `Err` names what is wrong with the frame.
pub fn decode(bytes: &[u8]) -> Result<Graph, String> {
    let bad = |why: String| format!("Bad column frame: {why}");
    if (bytes.len() as u64) < HEADER {
        return Err(bad(format!(
            "{} bytes are less than the header ({HEADER})",
            bytes.len()
        )));
    }
    let [version, strings, text, nodes, edges, flags, r0, r1] =
        std::array::from_fn(|i| word(bytes, i as u64));
    if version != VERSION {
        return Err(bad(format!("version {version} is not {VERSION}")));
    }
    if flags & !1 != 0 || r0 != 0 || r1 != 0 {
        return Err(bad("flags or reserved words are not zero".into()));
    }
    let weights = flags & 1 == 1;
    let words =
        u64::from(strings) + 1 + 4 * u64::from(nodes) + (4 + u64::from(weights)) * u64::from(edges);
    let expected = HEADER + words * 4 + u64::from(text);
    if expected != bytes.len() as u64 {
        return Err(bad(format!(
            "the header says {expected} bytes, the frame has {}",
            bytes.len()
        )));
    }
    let mut at = HEADER / 4;
    let offsets = at;
    at += u64::from(strings) + 1;
    let text_start = (HEADER + words * 4) as usize;
    let text_bytes = &bytes[text_start..];
    let text_str =
        std::str::from_utf8(text_bytes).map_err(|e| bad(format!("the text is not UTF-8: {e}")))?;
    if word(bytes, offsets) != 0 || word(bytes, offsets + u64::from(strings)) != text {
        return Err(bad(
            "the offsets do not start at 0 and end at the text length".into(),
        ));
    }
    let mut table: Vec<&str> = Vec::with_capacity(strings as usize);
    for i in 0..u64::from(strings) {
        let (a, b) = (word(bytes, offsets + i), word(bytes, offsets + i + 1));
        let s = text_str
            .get(a as usize..b as usize)
            .filter(|_| a <= b)
            .ok_or_else(|| {
                bad(format!(
                    "offsets {a}..{b} of string {i} are no string of the text"
                ))
            })?;
        table.push(s);
    }
    let mut column = |name: &str, len: u32, nullable: bool| -> Result<Vec<Option<&str>>, String> {
        let from = at;
        at += u64::from(len);
        (0..u64::from(len))
            .map(|i| match word(bytes, from + i) {
                NONE if nullable => Ok(None),
                k if (k as usize) < table.len() && k != NONE => Ok(Some(table[k as usize])),
                k => Err(bad(format!(
                    "column {name} entry {i} is {k}, outside the {strings} strings"
                ))),
            })
            .collect()
    };
    fn plain(v: Vec<Option<&str>>) -> Vec<&str> {
        v.into_iter().flatten().collect()
    }
    let node_ids = plain(column("nodeIds", nodes, false)?);
    let node_kinds = plain(column("nodeKinds", nodes, false)?);
    let node_labels = plain(column("nodeLabels", nodes, false)?);
    let node_parents = column("nodeParents", nodes, true)?;
    let edge_ids = plain(column("edgeIds", edges, false)?);
    let edge_kinds = plain(column("edgeKinds", edges, false)?);
    let edge_sources = plain(column("edgeSources", edges, false)?);
    let edge_targets = column("edgeTargets", edges, true)?;
    let edge_weights: Vec<Option<u32>> = if weights {
        (0..u64::from(edges))
            .map(|i| Some(word(bytes, at + i)).filter(|w| *w != NONE))
            .collect()
    } else {
        Vec::new()
    };
    Graph::from_columns(
        GraphColumns {
            node_ids: &node_ids,
            node_kinds: &node_kinds,
            node_labels: &node_labels,
            node_parents: &node_parents,
            edge_ids: &edge_ids,
            edge_kinds: &edge_kinds,
            edge_sources: &edge_sources,
            edge_targets: &edge_targets,
            edge_weights: &edge_weights,
        },
        Vec::new(),
        Vec::new(),
    )
}

fn intern<'c>(
    index: &mut std::collections::HashMap<&'c str, u32>,
    table: &mut Vec<&'c str>,
    s: &'c str,
) -> Result<u32, String> {
    if let Some(i) = index.get(s) {
        return Ok(*i);
    }
    let i = u32::try_from(table.len()).map_err(|_| "more strings than a frame counts")?;
    index.insert(s, i);
    table.push(s);
    Ok(i)
}

/// The frame of `columns` (the writer of the other side, for Rust hosts and tests). Refused when a column's length is not the
/// number of ids, or when a weight is `u32::MAX`, or when there are more strings or bytes than a `u32` counts.
pub fn encode<S: AsRef<str>>(columns: &GraphColumns<'_, S>) -> Result<Vec<u8>, String> {
    let (n, m) = (columns.node_ids.len(), columns.edge_ids.len());
    let weights = !columns.edge_weights.is_empty();
    for (name, len, expected) in [
        ("node_kinds", columns.node_kinds.len(), n),
        ("node_labels", columns.node_labels.len(), n),
        ("node_parents", columns.node_parents.len(), n),
        ("edge_kinds", columns.edge_kinds.len(), m),
        ("edge_sources", columns.edge_sources.len(), m),
        ("edge_targets", columns.edge_targets.len(), m),
    ] {
        if len != expected {
            return Err(format!(
                "column {name} has {len} entries, the ids have {expected}"
            ));
        }
    }
    if weights && columns.edge_weights.len() != m {
        return Err(format!(
            "column edge_weights has {} entries, the ids have {m}",
            columns.edge_weights.len()
        ));
    }
    // The table holds each distinct string once, in order of first use.
    let mut index: std::collections::HashMap<&str, u32> = std::collections::HashMap::new();
    let mut table: Vec<&str> = Vec::new();
    let mut cols: Vec<u32> = Vec::with_capacity(4 * n + 5 * m);
    for list in [columns.node_ids, columns.node_kinds, columns.node_labels] {
        for s in list {
            cols.push(intern(&mut index, &mut table, s.as_ref())?);
        }
    }
    for p in columns.node_parents {
        cols.push(
            p.as_ref()
                .map_or(Ok(NONE), |s| intern(&mut index, &mut table, s.as_ref()))?,
        );
    }
    for list in [columns.edge_ids, columns.edge_kinds, columns.edge_sources] {
        for s in list {
            cols.push(intern(&mut index, &mut table, s.as_ref())?);
        }
    }
    for t in columns.edge_targets {
        cols.push(
            t.as_ref()
                .map_or(Ok(NONE), |s| intern(&mut index, &mut table, s.as_ref()))?,
        );
    }
    for w in columns.edge_weights {
        match w {
            Some(NONE) => {
                return Err("a weight of 4294967295 cannot be in a frame (it says none)".into())
            }
            w => cols.push(w.unwrap_or(NONE)),
        }
    }
    let text: u64 = table.iter().map(|s| s.len() as u64).sum();
    let text = u32::try_from(text).map_err(|_| "more text than a frame counts")?;
    let mut out =
        Vec::with_capacity(HEADER as usize + 4 * (table.len() + 1 + cols.len()) + text as usize);
    for w in [
        VERSION,
        table.len() as u32,
        text,
        u32::try_from(n).map_err(|_| "more nodes than a frame counts")?,
        u32::try_from(m).map_err(|_| "more edges than a frame counts")?,
        u32::from(weights),
        0,
        0,
    ] {
        out.extend_from_slice(&w.to_le_bytes());
    }
    let mut start = 0u32;
    out.extend_from_slice(&start.to_le_bytes());
    for s in &table {
        start += s.len() as u32;
        out.extend_from_slice(&start.to_le_bytes());
    }
    for w in cols {
        out.extend_from_slice(&w.to_le_bytes());
    }
    for s in &table {
        out.extend_from_slice(s.as_bytes());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cols<'a>() -> GraphColumns<'a> {
        GraphColumns {
            node_ids: &["a", "b", "\u{e9}"],
            node_kinds: &["k", "k", "k"],
            node_labels: &["", "A\u{1f600}", "k"],
            node_parents: &[None, Some("a"), Some("a")],
            edge_ids: &["e1", "e2"],
            edge_kinds: &["calls", "calls"],
            edge_sources: &["a", "b"],
            edge_targets: &[Some("b"), None],
            edge_weights: &[Some(3), None],
        }
    }

    #[test]
    fn a_frame_reads_back_as_the_graph_of_its_columns() {
        let frame = encode(&cols()).unwrap();
        let graph = decode(&frame).unwrap();
        let direct = Graph::from_columns(cols(), Vec::new(), Vec::new()).unwrap();
        assert_eq!(
            serde_json::to_string(&graph).unwrap(),
            serde_json::to_string(&direct).unwrap()
        );
    }

    #[test]
    fn a_damaged_frame_is_refused_by_name() {
        let frame = encode(&cols()).unwrap();
        assert!(decode(&frame[..frame.len() - 1])
            .unwrap_err()
            .contains("header says"));
        assert!(decode(&frame[..10])
            .unwrap_err()
            .contains("less than the header"));
        let mut other = frame.clone();
        other[0] = 2;
        assert!(decode(&other).unwrap_err().contains("version"));
        // An index outside the table (the first word of `nodeIds`).
        let mut other = frame.clone();
        let first = 32 + 4 * (u32::from_le_bytes(frame[4..8].try_into().unwrap()) as usize + 1);
        other[first..first + 4].copy_from_slice(&99u32.to_le_bytes());
        assert!(decode(&other)
            .unwrap_err()
            .contains("column nodeIds entry 0"));
    }
}
