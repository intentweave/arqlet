//! Provisional (ADR 0049 section 3): the display fields of a lens. A request may carry `fields`:
//! `{nodes?: {kind: [key]}, edges?: {kind: [key]}}`, the properties to show for the nodes and the edges of those kinds. The scene of
//! the answer then has `fields: {values, missing}` on each such node and route: a loaded field in `values` (null where the store has
//! no value), a field not loaded yet in `missing` and in the answer's `demand`, which has the shape of the payload's demand. The
//! list belongs to the request, not to the session: no state, and without it nothing changes.
use crate::content::Content;
use arqlet_scene::SceneFields;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// The keys to show per kind, for nodes and for edges (sorted, without duplicates).
#[derive(Default)]
pub(crate) struct FieldList {
    nodes: BTreeMap<String, Vec<String>>,
    edges: BTreeMap<String, Vec<String>>,
}

/// What filling a scene read and lacks: the ids whose values the answer carries, and the ids missing per `(on, key)`.
#[derive(Default)]
pub(crate) struct Filled {
    pub read_nodes: Vec<String>,
    pub read_edges: Vec<String>,
    pub missing: BTreeMap<(bool, String), Vec<String>>,
}

impl FieldList {
    /// Reads the `fields` of a request; `None` when it has none.
    pub(crate) fn parse(v: &Value) -> Result<Option<FieldList>, String> {
        let Some(f) = v.get("fields").filter(|f| !f.is_null()) else {
            return Ok(None);
        };
        let f = f.as_object().ok_or("fields must be an object")?;
        let mut list = FieldList::default();
        for (on, kinds) in f {
            let side = match on.as_str() {
                "nodes" => &mut list.nodes,
                "edges" => &mut list.edges,
                other => return Err(format!("fields: unknown key {other:?} (nodes, edges)")),
            };
            let kinds = kinds
                .as_object()
                .ok_or_else(|| format!("fields.{on} must map each kind to a list of keys"))?;
            for (kind, keys) in kinds {
                let keys = keys.as_array().filter(|k| !k.is_empty()).ok_or_else(|| {
                    format!("fields.{on}.{kind} must be a non-empty list of keys")
                })?;
                let mut set = BTreeSet::new();
                for key in keys {
                    set.insert(
                        key.as_str().ok_or_else(|| {
                            format!("fields.{on}.{kind} must be a list of strings")
                        })?,
                    );
                }
                side.insert(kind.clone(), set.into_iter().map(String::from).collect());
            }
        }
        Ok(Some(list))
    }

    /// Puts `fields` on the nodes and routes of the serialized `scene` whose kind the list names, from `content`.
    pub(crate) fn fill(&self, scene: &mut Value, content: &Content) -> Filled {
        let mut filled = Filled::default();
        for (part, nodes, kinds) in [("nodes", true, &self.nodes), ("routes", false, &self.edges)] {
            let Some(elements) = scene.get_mut(part).and_then(Value::as_array_mut) else {
                continue;
            };
            for e in elements {
                let (Some(id), Some(kind)) = (e["id"].as_str(), e["kind"].as_str()) else {
                    continue;
                };
                // A box that stands for others (a community, a collapsed group) is not an element of the store.
                let Some(keys) = kinds.get(kind).filter(|_| e["aggregate"] != true) else {
                    continue;
                };
                let fields = read(nodes, id, kind, keys, content, &mut filled);
                if let Ok(fields) = serde_json::to_value(fields) {
                    e["fields"] = fields;
                }
            }
        }
        filled
    }
}

fn read(
    nodes: bool,
    id: &str,
    kind: &str,
    keys: &[String],
    content: &Content,
    filled: &mut Filled,
) -> SceneFields {
    let mut out = SceneFields::default();
    for key in keys {
        if content.known(nodes, id, kind, key) {
            let value = content.side(nodes).value(id, key).unwrap_or(Value::Null);
            out.values.insert(key.clone(), value);
        } else {
            out.missing.push(key.clone());
            filled
                .missing
                .entry((nodes, key.clone()))
                .or_default()
                .push(id.to_string());
        }
    }
    let read = if nodes {
        &mut filled.read_nodes
    } else {
        &mut filled.read_edges
    };
    read.push(id.to_string());
    out
}

impl Filled {
    /// The demand of what is missing, in the payload's columns (`{on, key, ids}`), and the number of cells.
    pub(crate) fn columns(&self) -> (Vec<Value>, u64) {
        let mut cells = 0;
        let columns = self
            .missing
            .iter()
            .map(|((nodes, key), ids)| {
                let mut ids = ids.clone();
                ids.sort();
                ids.dedup();
                cells += ids.len() as u64;
                serde_json::json!({"on": if *nodes { "nodes" } else { "edges" }, "key": key, "ids": ids})
            })
            .collect();
        (columns, cells)
    }
}
