//! Provisional (ADR 0049 section 3): the display fields of a lens. A request may carry `fields`:
//! `{nodes?: {kind: [key]}, edges?: {kind: [key]}}`, the properties to show for the nodes and the edges of those kinds. The scene of
//! the answer then has `fields: {values, missing}` on each such node and route: a loaded field in `values` (null where the store has
//! no value), a field not loaded yet in `missing` and in the answer's `demand`, which has the shape of the payload's demand. The
//! list belongs to the request, not to the session: no state, and without it nothing changes.
//!
//! Provisional (#725): with `fields.text: true` the loaded values of the nodes also become the text of their boxes
//! (`LayoutOptions::node_text`): one line `key: value` per field (a null value has no line), and the box grows to hold the lines.
use crate::content::Content;
use arqlet_model::StableSort;
use arqlet_scene::SceneFields;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// The keys to show per kind, for nodes and for edges (sorted, without duplicates).
#[derive(Default)]
pub(crate) struct FieldList {
    nodes: BTreeMap<String, Vec<String>>,
    edges: BTreeMap<String, Vec<String>>,
    /// `fields.text`: also size the boxes of the nodes by their values (#725).
    pub(crate) text: bool,
}

/// Provisional (#725): the engine reads no font, so a line is taken as `TEXT_CHAR_WIDTH` per character (the viewer's default
/// when it has no metric, #713) and `TEXT_LINE_HEIGHT` per line (`LINE_HEIGHT` of `@arqlet/viewer/measure.js`), plus `TEXT_PAD`
/// on each side as `LABEL_PAD_X` and `LABEL_PAD_Y` there. A host that measured its text sends it through `measure` instead.
pub const TEXT_CHAR_WIDTH: f64 = 7.;
pub const TEXT_LINE_HEIGHT: f64 = 15.;
pub const TEXT_PAD: f64 = 4.;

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
            if on == "text" {
                list.text = kinds.as_bool().ok_or("fields.text must be true or false")?;
                continue;
            }
            let side = match on.as_str() {
                "nodes" => &mut list.nodes,
                "edges" => &mut list.edges,
                other => {
                    return Err(format!(
                        "fields: unknown key {other:?} (nodes, edges, text)"
                    ))
                }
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

    /// The text of the boxes (`fields.text`): for each node of the filled `scene` that carries values, its lines `key: value` and the
    /// size they need. A node without a line gets none.
    pub(crate) fn texts(&self, scene: &Value) -> BTreeMap<String, arqlet_model::LabelSpec> {
        let mut out = BTreeMap::new();
        for n in scene["nodes"].as_array().into_iter().flatten() {
            let Some(values) = n["fields"]["values"].as_object() else {
                continue;
            };
            // A box that holds nodes has no text block (`node_text` is for leaves).
            if n["container"] == true {
                continue;
            }
            let lines: Vec<String> = values
                .iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, v)| match v.as_str() {
                    Some(s) => format!("{k}: {s}"),
                    None => format!("{k}: {v}"),
                })
                .collect();
            let (Some(id), false) = (n["id"].as_str(), lines.is_empty()) else {
                continue;
            };
            let letters = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0);
            out.insert(
                id.to_string(),
                arqlet_model::LabelSpec {
                    text: lines.join("\n"),
                    width: letters as f64 * TEXT_CHAR_WIDTH + 2. * TEXT_PAD,
                    height: lines.len() as f64 * TEXT_LINE_HEIGHT + 2. * TEXT_PAD,
                    anchor: false,
                },
            );
        }
        out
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
                ids.stable_sort();
                ids.dedup();
                cells += ids.len() as u64;
                serde_json::json!({"on": if *nodes { "nodes" } else { "edges" }, "key": key, "ids": ids})
            })
            .collect();
        (columns, cells)
    }
}
