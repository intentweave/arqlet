//! Provisional (#1185, form 1): `format: "mermaid"` draws the graph part of a query's rows as a bounded Mermaid flowchart.
//!
//! Every node, relationship and path in the rows (also inside lists and maps) is drawn, a relationship together with its two
//! end nodes, from its stored source to its stored target; other values are not drawn. Rows that hold values only are refused.
//! Mermaid ids are `n1`, `n2`, ... in the order of first appearance; a box shows the node's label and, on a second line, its
//! id (only the id when both are equal). Labels and ids are untrusted: characters with a meaning to Mermaid, HTML or markdown
//! are written as Mermaid's entity codes `#<code point>;`; a zero-width space (`#8203;`) breaks `$$`, `\n` and `fa:fa-`, which
//! Mermaid reads after decoding them.
//!
//! Bounds: `maxNodes`, `maxChars` (Unicode characters of the text) and [`MAX_EDGES`] relationships. Items are taken in the
//! order of first appearance; one that does not fit is left out, with every relationship that would lose an end. A cut adds the
//! box `cut`, which says shown of total and by what.
use arqlet_query::{EdgeId, GraphStore, NodeId, Value as Cell};
use arqlet_query_model::ModelStore;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// The boxes drawn unless the request says `maxNodes`.
pub const DEFAULT_MAX_NODES: u64 = 50;
/// The largest `maxNodes` a request may ask for.
pub const MAX_NODES: u64 = 500;
/// The characters of the text unless the request says `maxChars`.
pub const DEFAULT_MAX_CHARS: u64 = 8_000;
/// The smallest `maxChars`: room for the header and the box that states a cut.
pub const MIN_CHARS: u64 = 200;
/// The largest `maxChars`: Mermaid's default `maxTextSize`.
pub const MAX_CHARS: u64 = 50_000;
/// The most relationships drawn: Mermaid's default `maxEdges`.
pub const MAX_EDGES: usize = 500;

const HEADER: &str = "flowchart LR\n";

#[derive(Clone, Copy)]
pub(crate) struct Options {
    max_nodes: usize,
    max_chars: usize,
}

/// `format`, `maxNodes` and `maxChars` of a request; `None` without `format` (the other two are then not read).
pub(crate) fn options(v: &Value) -> Result<Option<Options>, String> {
    match v.get("format") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(s)) if s == "mermaid" => {}
        Some(_) => return Err("query format must be \"mermaid\"".into()),
    }
    let bound = |key: &str, default: u64, min: u64, max: u64| -> Result<usize, String> {
        let n = match v.get(key) {
            None | Some(Value::Null) => Some(default),
            Some(n) => n.as_u64().filter(|n| (min..=max).contains(n)),
        };
        n.map(|n| n as usize)
            .ok_or_else(|| format!("query {key} must be a whole number from {min} to {max}"))
    };
    Ok(Some(Options {
        max_nodes: bound("maxNodes", DEFAULT_MAX_NODES, 1, MAX_NODES)?,
        max_chars: bound("maxChars", DEFAULT_MAX_CHARS, MIN_CHARS, MAX_CHARS)?,
    }))
}

enum Item {
    Node(NodeId),
    Edge(EdgeId, NodeId, NodeId),
}

/// The graph part of the rows, each element once, in the order of first appearance (a relationship after its ends).
#[derive(Default)]
struct Found {
    items: Vec<Item>,
    nodes: BTreeSet<u32>,
    edges: BTreeSet<u32>,
    /// A value that is no element, list, map or null was seen.
    scalar: bool,
}

impl Found {
    fn node(&mut self, n: NodeId) {
        if self.nodes.insert(n.0) {
            self.items.push(Item::Node(n));
        }
    }

    fn edge(&mut self, store: &impl GraphStore, e: EdgeId) {
        if let Some((from, to)) = store.edge_ends(e) {
            self.node(from);
            self.node(to);
            if self.edges.insert(e.0) {
                self.items.push(Item::Edge(e, from, to));
            }
        }
    }

    fn value(&mut self, store: &impl GraphStore, v: &Cell) {
        match v {
            Cell::Null => {}
            Cell::Node(n) => self.node(*n),
            Cell::Edge(e) => self.edge(store, *e),
            // Node and relationship by turns, so that a cut keeps a connected start of the path.
            Cell::Path(p) => {
                for (i, n) in p.nodes.iter().enumerate() {
                    self.node(*n);
                    if let Some(e) = i.checked_sub(1).and_then(|i| p.edges.get(i)) {
                        self.edge(store, *e);
                    }
                }
            }
            Cell::List(items) => items.iter().for_each(|i| self.value(store, i)),
            Cell::Map(entries) => entries.values().for_each(|i| self.value(store, i)),
            Cell::Bool(_) | Cell::Int(_) | Cell::Float(_) | Cell::String(_) => self.scalar = true,
        }
    }
}

/// `text` for the inside of a quoted Mermaid label: entity codes for what could end the label or mean something to Mermaid,
/// HTML, markdown or KaTeX, for invisible characters and for spaces at the ends (a reader trims them).
fn escape(text: &str) -> String {
    // Mermaid rewrites `style...:...#...;` and `classDef...` lines, and reads `fa:fa-x` as an icon.
    let colon = ["style", "classDef", ":fa-"]
        .iter()
        .any(|w| text.contains(w));
    let start = text.len() - text.trim_start_matches(' ').len();
    let end = text.trim_end_matches(' ').len();
    let mut out = String::with_capacity(text.len());
    for (i, c) in text.char_indices() {
        let special = matches!(
            c,
            '"' | '#' | '%' | '&' | '<' | '>' | '`' | '$' | '\\' | '{' | '}' | '|'
        ) || (c == ':' && colon)
            || (c == ' ' && (i < start || i >= end))
            || (c != ' ' && c.is_whitespace())
            || c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}');
        if special {
            out.push_str(&format!("#{};", u32::from(c)));
        } else {
            out.push(c);
        }
        // Mermaid decodes the entity codes before it looks for math (`$$`), a line break (`\n`) and an icon (`fa:fa-x`): a
        // zero-width space breaks them.
        let rest = &text[i + c.len_utf8()..];
        if (c == '$' && rest.starts_with('$'))
            || (c == '\\' && rest.starts_with('n'))
            || (c == ':' && rest.starts_with("fa-"))
        {
            out.push_str("#8203;");
        }
    }
    out
}

struct Drawing {
    nodes: String,
    edges: String,
    ids: BTreeMap<String, String>,
    edge_ids: Vec<String>,
    reasons: BTreeSet<&'static str>,
}

/// Takes the items that fit, leaving `reserve` characters for the box of a cut.
fn draw(
    store: &ModelStore<'_, impl arqlet_model::read::GraphRead>,
    items: &[Item],
    options: Options,
    reserve: usize,
) -> Drawing {
    let mut d = Drawing {
        nodes: String::new(),
        edges: String::new(),
        ids: BTreeMap::new(),
        edge_ids: Vec::new(),
        reasons: BTreeSet::new(),
    };
    let mut room = options.max_chars - HEADER.len() - reserve;
    let mut shown: BTreeMap<u32, usize> = BTreeMap::new();
    for item in items {
        match item {
            Item::Node(n) => {
                if shown.len() == options.max_nodes {
                    d.reasons.insert("maxNodes");
                    continue;
                }
                let id = store.node_id(*n);
                let mut label = match store.node_property(*n, "label") {
                    Cell::String(l) if !l.is_empty() && l != id => escape(&l),
                    _ => String::new(),
                };
                if !id.is_empty() {
                    if !label.is_empty() {
                        label.push_str("<br/>");
                    }
                    label.push_str(&escape(&id));
                } else if label.is_empty() {
                    // A box needs a text.
                    label.push_str("#32;");
                }
                let mermaid = shown.len() + 1;
                let line = format!("  n{mermaid}[\"{label}\"]\n");
                let length = line.chars().count();
                if length > room {
                    d.reasons.insert("maxChars");
                    continue;
                }
                room -= length;
                d.nodes.push_str(&line);
                shown.insert(n.0, mermaid);
                d.ids.insert(format!("n{mermaid}"), id.into_owned());
            }
            Item::Edge(e, from, to) => {
                // A relationship of a box that is left out is left out; the box says why.
                let (Some(from), Some(to)) = (shown.get(&from.0), shown.get(&to.0)) else {
                    continue;
                };
                if d.edge_ids.len() == MAX_EDGES {
                    d.reasons.insert("maxEdges");
                    continue;
                }
                let kind = store.edge_type(*e);
                let text = if kind.is_empty() {
                    String::new()
                } else {
                    format!("|\"{}\"|", escape(&kind))
                };
                let line = format!("  n{from} -->{text} n{to}\n");
                let length = line.chars().count();
                if length > room {
                    d.reasons.insert("maxChars");
                    continue;
                }
                room -= length;
                d.edges.push_str(&line);
                d.edge_ids.push(store.edge_id(*e).into_owned());
            }
        }
    }
    d
}

/// The box that states a cut and incomplete rows; empty when neither.
fn note(d: &Drawing, total: (usize, usize), incomplete: bool) -> String {
    let mut parts = Vec::new();
    if !d.reasons.is_empty() {
        let why: Vec<&str> = d.reasons.iter().copied().collect();
        parts.push(format!(
            "Cut ({}): shown {} of {} nodes, {} of {} relationships",
            why.join(", "),
            d.ids.len(),
            total.0,
            d.edge_ids.len(),
            total.1
        ));
    }
    if incomplete {
        parts.push("The rows are incomplete".into());
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("  cut[\"{}\"]\n", parts.join(". "))
    }
}

/// The `mermaid` object of an answer: `{text, nodes, edges, shown, total, cut?}`. `incomplete` says that the rows are not all
/// the query would give (the work budget, or a partial graph).
pub(crate) fn render(
    store: &ModelStore<'_, impl arqlet_model::read::GraphRead>,
    rows: &[Vec<Cell>],
    options: Options,
    incomplete: bool,
) -> Result<Value, String> {
    let mut found = Found::default();
    for row in rows {
        row.iter().for_each(|v| found.value(store, v));
    }
    if found.items.is_empty() && found.scalar {
        return Err(
            "query unsupported: format \"mermaid\" needs a node, relationship or path in the result, and this one holds values only (a table): ask without `format`".into(),
        );
    }
    let total = (found.nodes.len(), found.edges.len());
    let mut d = draw(store, &found.items, options, 0);
    let mut stated = note(&d, total, incomplete);
    if !stated.is_empty() {
        // Again with room for the box: its longest form, so that it always fits.
        let longest = Drawing {
            nodes: String::new(),
            edges: String::new(),
            ids: (0..options.max_nodes)
                .map(|i| (i.to_string(), String::new()))
                .collect(),
            edge_ids: vec![String::new(); MAX_EDGES],
            reasons: BTreeSet::from(["maxChars", "maxEdges", "maxNodes"]),
        };
        let reserve = note(&longest, total, incomplete).len();
        d = draw(store, &found.items, options, reserve);
        stated = note(&d, total, incomplete);
    }
    let mut answer = json!({
        "text": format!("{HEADER}{}{}{stated}", d.nodes, d.edges),
        "shown": {"nodes": d.ids.len(), "edges": d.edge_ids.len()},
        "total": {"nodes": total.0, "edges": total.1},
        "nodes": d.ids,
        "edges": d.edge_ids,
    });
    if !d.reasons.is_empty() {
        answer["cut"] = json!(d.reasons);
    }
    Ok(answer)
}
