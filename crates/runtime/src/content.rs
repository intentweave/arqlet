//! Provisional (ADR 0023, step R1): the content of a graph, its properties per node and per edge, kept by a session beside
//! the structure. Layout never reads it, and the snapshot does not carry it, so a serialized snapshot is unchanged with or
//! without content. `details` answers the properties, `find` can search a named key, and the query layer of ADR 0021 reads
//! them later. Content has its own revision: every change that changes something advances it.
//!
//! Ids the structure does not have are **kept and counted**, never refused or dropped (ADR 0023 §1): they take effect when
//! a later change adds the node or edge. A key named like a property the model already has (`id`, `kind`, `label`,
//! `parentId`, `weight`) is refused, not silently overridden (ADR 0021, M0 item 1).
use arqlet_model::Graph;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// The keys a query sees from the model itself; content may not use them.
pub const VIRTUAL_KEYS: [&str; 5] = ["id", "kind", "label", "parentId", "weight"];

/// The refusal of a payload key that is one of `VIRTUAL_KEYS`: it names the key, the node or edge, and the whole list.
pub(crate) fn reserved_key_error(key: &str, id: &str) -> String {
    format!(
        "payload key {key} is a property of the model itself (on {id}); use another name (reserved keys: {})",
        VIRTUAL_KEYS.join(", ")
    )
}

/// Properties by id: id → key → value. Values are JSON (null, boolean, integer, float, string, list, map); an integer stays
/// an integer.
pub type Properties = BTreeMap<String, BTreeMap<String, Value>>;

/// The content of a session: properties of nodes and of edges, and the revision of the last change.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Content {
    pub revision: u64,
    pub nodes: Properties,
    pub edges: Properties,
    /// Provisional (#278): which properties are loaded, when the host loads them on demand. `None` (the default and the state
    /// after an import): the content is complete, and a key an element lacks reads as null. `Some`: a key an element lacks
    /// is *not loaded* unless a mark says it is, and an operation that needs it answers a demand instead.
    pub loaded: Option<Loaded>,
}

/// One side (nodes or edges) of [`Loaded`].
#[derive(Clone, Debug, Default, PartialEq)]
struct Marks {
    /// Key to the elements it is loaded for: every element, the elements of some kinds, or listed ids.
    columns: BTreeMap<String, Column>,
    /// Elements all of whose properties are loaded.
    rows: BTreeSet<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Column {
    all: bool,
    kinds: BTreeSet<String>,
    ids: BTreeSet<String>,
    /// Elements the `all` and `kinds` marks no longer vouch for: added or changed by a patch since (they are unknown until
    /// loaded by id, or by a new mark of their kind). Keeps a column mark valid for the elements that were there.
    except: BTreeSet<String>,
}

/// Provisional (#278): what a session knows to be loaded, per content revision. Marking is by what the host loaded
/// (`payload` with `loaded`); a value present in the content is known whatever the marks say. Serialized only when used.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Loaded {
    nodes: Marks,
    edges: Marks,
}

impl Loaded {
    fn side(&self, nodes: bool) -> &Marks {
        if nodes {
            &self.nodes
        } else {
            &self.edges
        }
    }

    fn side_mut(&mut self, nodes: bool) -> &mut Marks {
        if nodes {
            &mut self.nodes
        } else {
            &mut self.edges
        }
    }

    /// Whether `key` of the element `id` (kind `kind`) is loaded, as absent or present.
    pub fn is_loaded(&self, nodes: bool, id: &str, kind: &str, key: &str) -> bool {
        let side = self.side(nodes);
        side.rows.contains(id)
            || side.columns.get(key).is_some_and(|c| {
                c.ids.contains(id) || ((c.all || c.kinds.contains(kind)) && !c.except.contains(id))
            })
    }

    /// Whether `key` has a whole-column or kind mark that covers `kinds` (`None`: every element), the exceptions a patch made
    /// aside (a hint for callers that need not look at the elements one by one: the exceptions are what a run reads and finds
    /// unknown). False when unsure.
    pub fn column_covers(&self, nodes: bool, key: &str, kinds: Option<&BTreeSet<String>>) -> bool {
        self.side(nodes)
            .columns
            .get(key)
            .is_some_and(|c| c.all || kinds.is_some_and(|k| !k.is_empty() && k.is_subset(&c.kinds)))
    }

    /// Whether every property of `id` is loaded.
    pub fn row_loaded(&self, nodes: bool, id: &str) -> bool {
        self.side(nodes).rows.contains(id)
    }

    /// Reads a `loaded` description: `{columns: [{on, key, kinds | ids}], rows: {nodes: [id], edges: [id]}}`, marks it, and
    /// reports whether it said `complete: true`.
    pub fn mark(&mut self, v: &Value, graph: Option<&Graph>) -> Result<(), String> {
        let strings = |x: &Value, what: &str| -> Result<Vec<String>, String> {
            x.as_array()
                .ok_or_else(|| format!("loaded {what} must be a list of strings"))?
                .iter()
                .map(|s| {
                    s.as_str()
                        .map(String::from)
                        .ok_or_else(|| format!("loaded {what} must be a list of strings"))
                })
                .collect()
        };
        if let Some(columns) = v.get("columns").filter(|c| !c.is_null()) {
            for c in columns.as_array().ok_or("loaded columns must be a list")? {
                let nodes = match c["on"].as_str() {
                    Some("nodes") => true,
                    Some("edges") => false,
                    _ => return Err("a loaded column needs on: \"nodes\" or \"edges\"".into()),
                };
                let key = c["key"].as_str().ok_or("a loaded column needs a key")?;
                let column = self
                    .side_mut(nodes)
                    .columns
                    .entry(key.to_string())
                    .or_default();
                let kinds = c.get("kinds").filter(|k| !k.is_null());
                let ids = c.get("ids").filter(|k| !k.is_null());
                match (kinds, ids) {
                    (None, None) => {
                        column.all = true;
                        column.except.clear();
                    }
                    (kinds, ids) => {
                        if let Some(kinds) = kinds {
                            let kinds = strings(kinds, "kinds")?;
                            // The elements of these kinds are covered again, patched or not.
                            if !column.except.is_empty() {
                                match graph {
                                    Some(g) => {
                                        let of_kind: BTreeSet<&str> = if nodes {
                                            g.nodes
                                                .iter()
                                                .filter(|n| kinds.contains(&n.kind))
                                                .map(|n| n.id.as_str())
                                                .collect()
                                        } else {
                                            g.edges
                                                .iter()
                                                .filter(|e| kinds.contains(&e.kind))
                                                .map(|e| e.id.as_str())
                                                .collect()
                                        };
                                        column.except.retain(|id| !of_kind.contains(id.as_str()));
                                    }
                                    None => column.except.clear(),
                                }
                            }
                            column.kinds.extend(kinds);
                        }
                        if let Some(ids) = ids {
                            column.ids.extend(strings(ids, "ids")?);
                        }
                    }
                }
                if let Some(except) = c.get("except").filter(|k| !k.is_null()) {
                    column.except.extend(strings(except, "except")?);
                }
            }
        }
        if let Some(rows) = v.get("rows").filter(|r| !r.is_null()) {
            for (nodes, part) in [(true, "nodes"), (false, "edges")] {
                if let Some(ids) = rows.get(part).filter(|r| !r.is_null()) {
                    self.side_mut(nodes).rows.extend(strings(ids, "rows")?);
                }
            }
        }
        Ok(())
    }

    /// Forgets what was loaded for `keys` (rows go too: they no longer vouch for the other keys, which stay as values).
    pub fn drop_keys(&mut self, keys: &[&str]) {
        for side in [&mut self.nodes, &mut self.edges] {
            for key in keys {
                side.columns.remove(*key);
            }
            if !keys.is_empty() {
                side.rows.clear();
            }
        }
    }

    /// The structure changed: the nodes and edges a patch added or changed (`nodes`, `edges`) are unknown to every
    /// whole-column and kind mark (loaded ids and rows, and the elements that were there, stay); those it removed
    /// (`gone_nodes`, `gone_edges`) are forgotten everywhere.
    pub fn structure_changed(
        &mut self,
        nodes: &[String],
        edges: &[String],
        gone_nodes: &[String],
        gone_edges: &[String],
    ) {
        for (side, ids, gone) in [
            (&mut self.nodes, nodes, gone_nodes),
            (&mut self.edges, edges, gone_edges),
        ] {
            let changed: BTreeSet<&String> = ids.iter().collect();
            let gone: BTreeSet<&String> = gone.iter().collect();
            side.rows
                .retain(|id| !changed.contains(id) && !gone.contains(id));
            for column in side.columns.values_mut() {
                column.ids.retain(|id| !gone.contains(id));
                column.except.retain(|id| !gone.contains(id));
                if column.all || !column.kinds.is_empty() {
                    column.except.extend(ids.iter().cloned());
                }
            }
        }
    }

    /// The marks as `mark` reads them, for a replica that takes over the session; empty parts are left out.
    pub fn to_json(&self) -> Value {
        let mut columns = Vec::new();
        for (nodes, on) in [(true, "nodes"), (false, "edges")] {
            for (key, c) in &self.side(nodes).columns {
                let with_except = |mut entry: Value| {
                    if !c.except.is_empty() {
                        entry["except"] = json!(c.except);
                    }
                    entry
                };
                if c.all {
                    columns.push(with_except(json!({"on": on, "key": key})));
                }
                if !c.kinds.is_empty() {
                    columns.push(with_except(json!({"on": on, "key": key, "kinds": c.kinds})));
                }
                if !c.ids.is_empty() {
                    columns.push(json!({"on": on, "key": key, "ids": c.ids}));
                }
            }
        }
        let mut out = json!({});
        if !columns.is_empty() {
            out["columns"] = Value::Array(columns);
        }
        if !self.nodes.rows.is_empty() || !self.edges.rows.is_empty() {
            out["rows"] = json!({"nodes": self.nodes.rows, "edges": self.edges.rows});
        }
        out
    }
}

impl Content {
    /// The content as a `content` request answers it (`contentRevision`, `nodes`, `edges`), for a recycled engine.
    pub fn from_answer(v: &Value) -> Result<Content, String> {
        let table = |part: &str| -> Result<Properties, String> {
            match v.get(part) {
                None | Some(Value::Null) => Ok(Properties::new()),
                Some(t) => serde_json::from_value(t.clone())
                    .map_err(|e| format!("load content.{part}: {e}")),
            }
        };
        Ok(Content {
            revision: v
                .get("contentRevision")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            nodes: table("nodes")?,
            edges: table("edges")?,
            loaded: match v.get("loaded").filter(|l| !l.is_null()) {
                Some(l) => {
                    let mut loaded = Loaded::default();
                    loaded.mark(l, None)?;
                    Some(loaded)
                }
                None => None,
            },
        })
    }

    /// Whether the property `key` of the element `id` (kind `kind`) is known: present, or the content is complete, or it
    /// was loaded as absent.
    pub fn known(&self, nodes: bool, id: &str, kind: &str, key: &str) -> bool {
        match &self.loaded {
            None => true,
            Some(loaded) => {
                let table = if nodes { &self.nodes } else { &self.edges };
                table.get(id).is_some_and(|p| p.contains_key(key))
                    || loaded.is_loaded(nodes, id, kind, key)
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.edges.is_empty()
    }

    /// The properties of a node, if it has any.
    pub fn node(&self, id: &str) -> Option<&BTreeMap<String, Value>> {
        self.nodes.get(id)
    }

    /// The properties of an edge, if it has any.
    pub fn edge(&self, id: &str) -> Option<&BTreeMap<String, Value>> {
        self.edges.get(id)
    }

    /// Applies a `payload` request (`set`, `unset`, `clear`, optional `expectedContentRevision`) as one change: all of it
    /// or, on an error, nothing. Answers the new revision and the counts against `graph` (the session's source graph).
    pub fn apply(&mut self, v: &Value, graph: Option<&Graph>) -> Result<Value, String> {
        if let Some(expected) = v.get("expectedContentRevision").and_then(Value::as_u64) {
            if expected != self.revision {
                return Err(format!(
                    "Stale content: expected revision {expected}, the content is at {}",
                    self.revision
                ));
            }
        }
        let mut next = self.clone();
        let mut changed = false;
        if v.get("clear").and_then(Value::as_bool) == Some(true) {
            changed |= !next.is_empty();
            next.nodes.clear();
            next.edges.clear();
            // What was loaded went with it (#278); a session that tracks keeps tracking, with nothing loaded.
            if next.loaded.is_some() {
                next.loaded = Some(Loaded::default());
            }
        }
        // Keys forgotten on every node and edge (ADR 0023 R7, `release` of content by key).
        if let Some(keys) = v.get("dropKeys") {
            let keys = keys
                .as_array()
                .ok_or("payload dropKeys must be a list of keys")?
                .iter()
                .map(|k| k.as_str().ok_or("payload keys are strings"))
                .collect::<Result<Vec<&str>, _>>()?;
            if let Some(loaded) = next.loaded.as_mut() {
                loaded.drop_keys(&keys);
            }
            for table in [&mut next.nodes, &mut next.edges] {
                for properties in table.values_mut() {
                    for key in &keys {
                        changed |= properties.remove(*key).is_some();
                    }
                }
                table.retain(|_, properties| !properties.is_empty());
            }
        }
        for (part, table) in [("nodes", &mut next.nodes), ("edges", &mut next.edges)] {
            if let Some(set) = v.get("set").and_then(|s| s.get(part)) {
                let set = set
                    .as_object()
                    .ok_or_else(|| format!("payload set.{part} must map ids to properties"))?;
                for (id, properties) in set {
                    let properties = properties.as_object().ok_or_else(|| {
                        format!("payload set.{part}.{id} must map keys to values")
                    })?;
                    for (key, value) in properties {
                        if VIRTUAL_KEYS.contains(&key.as_str()) {
                            return Err(reserved_key_error(key, id));
                        }
                        let entry = table.entry(id.clone()).or_default();
                        if entry.get(key) != Some(value) {
                            entry.insert(key.clone(), value.clone());
                            changed = true;
                        }
                    }
                }
            }
            if let Some(unset) = v.get("unset").and_then(|s| s.get(part)) {
                let unset = unset
                    .as_object()
                    .ok_or_else(|| format!("payload unset.{part} must map ids to lists of keys"))?;
                for (id, keys) in unset {
                    let keys = keys.as_array().ok_or_else(|| {
                        format!("payload unset.{part}.{id} must be a list of keys")
                    })?;
                    if let Some(entry) = table.get_mut(id) {
                        for key in keys {
                            let key = key.as_str().ok_or("payload keys are strings")?;
                            changed |= entry.remove(key).is_some();
                        }
                        if entry.is_empty() {
                            table.remove(id);
                        }
                    }
                }
            }
        }
        // Provisional (#278): what the host loaded with this change. `complete: true` says the content is complete from here
        // on (tracking ends); any other description starts tracking, if it has not, and marks.
        if let Some(loaded) = v.get("loaded").filter(|l| !l.is_null()) {
            if loaded.get("complete").and_then(Value::as_bool) == Some(true) {
                next.loaded = None;
            } else {
                next.loaded
                    .get_or_insert_with(Loaded::default)
                    .mark(loaded, graph)?;
            }
        }
        if changed {
            next.revision = self
                .revision
                .checked_add(1)
                .ok_or("Content revision overflow")?;
            *self = next;
        } else {
            // Marks of what was loaded are no change of the content: the revision stays.
            self.loaded = next.loaded;
        }
        Ok(self.summary(graph))
    }

    /// The revision and the counts: ids with properties, keys, and ids the structure does not have (kept, counted).
    pub fn summary(&self, graph: Option<&Graph>) -> Value {
        let node_ids: Option<BTreeSet<&str>> =
            graph.map(|g| g.nodes.iter().map(|n| n.id.as_str()).collect());
        let edge_ids: Option<BTreeSet<&str>> =
            graph.map(|g| g.edges.iter().map(|e| e.id.as_str()).collect());
        let unknown = |table: &Properties, ids: &Option<BTreeSet<&str>>| {
            ids.as_ref().map_or(0, |ids| {
                table.keys().filter(|id| !ids.contains(id.as_str())).count()
            })
        };
        let keys: BTreeSet<&str> = self
            .nodes
            .values()
            .chain(self.edges.values())
            .flat_map(|p| p.keys().map(String::as_str))
            .collect();
        let mut answer = json!({
            "ok": true,
            "contentRevision": self.revision,
            "nodes": self.nodes.len(),
            "edges": self.edges.len(),
            "keys": keys.into_iter().collect::<Vec<_>>(),
            "unknownNodes": unknown(&self.nodes, &node_ids),
            "unknownEdges": unknown(&self.edges, &edge_ids),
        });
        if self.loaded.is_some() {
            answer["onDemand"] = json!(true);
        }
        answer
    }

    /// The properties of `id` as a JSON map, for an answer (empty map when it has none).
    pub fn as_map(properties: Option<&BTreeMap<String, Value>>) -> Map<String, Value> {
        properties
            .map(|p| p.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default()
    }
}
