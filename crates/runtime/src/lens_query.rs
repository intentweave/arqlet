//! Provisional (#753, ADR 0049 addendum): the rows of a lens grouping step `{by: "query", query}`.
//!
//! The query runs on the query layer (ADR 0021) over the graph the lens keeps (after its filter), with the layer's limits. It reads
//! the model fields of the nodes (`id`, `kind`, `label`, `weight`, `parentId`) and, as the operation `query` does, the properties
//! of the content (a session's, or the request's `content: {nodes, edges}`). Each row puts the
//! node of the column `member` into the group of the column `group` (a string, or a node, whose id is then the group's). The rows
//! come in the order of the result: the host controls it with `ORDER BY`, and without one it is the query layer's own order, which
//! is deterministic.
use arqlet_model::Graph;

/// The group a row names.
#[cfg_attr(not(feature = "query"), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Group {
    /// A string: the group `query:<text>`, labelled with the text.
    Text(String),
    /// A node: the group is that node (id and label), as for a grouping by relation.
    Node(String),
}

/// The rows of `query` over `graph` as (member id, group), in result order. `graph` is the graph the lens keeps. Errors name the
/// column or carry the query layer's message.
#[cfg(feature = "query")]
pub(crate) fn rows(
    graph: &Graph,
    content: Option<&crate::content::Content>,
    query: &str,
) -> Result<Vec<(String, Group)>, String> {
    use serde_json::{json, Value};
    let outcome = arqlet_query_json::run_stoppable(
        graph,
        &Properties(content),
        &json!({"query": query}),
        Some(crate::guard::stopped),
    )?;
    let answer = outcome.answer;
    // Content that loads on demand (`loaded`): what is not loaded is a demand of the query layer, and a lens does not read it as null.
    if answer["ok"] == json!(false) {
        return Err(format!(
            "the query reads properties that are not loaded (content.loaded names what is): {}",
            answer["demand"]
        ));
    }
    let columns: Vec<&str> = answer["columns"]
        .as_array()
        .map(|c| c.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let column = |name: &str| {
        columns.iter().position(|c| *c == name).ok_or_else(|| {
            format!(
                "the query must return the columns member and group; it has no column {name} (its columns: {})",
                columns.join(", ")
            )
        })
    };
    let (member, group) = (column("member")?, column("group")?);
    let mut out = Vec::new();
    for (n, row) in answer["rows"].as_array().into_iter().flatten().enumerate() {
        let node = |v: &Value| v.get("node").and_then(Value::as_str).map(String::from);
        let m = node(&row[member]).ok_or_else(|| {
            format!(
                "the column member must be a node, and row {n} has {}",
                row[member]
            )
        })?;
        let g = match (&row[group], node(&row[group])) {
            (_, Some(id)) => Group::Node(id),
            (Value::String(s), _) if !s.is_empty() => Group::Text(s.clone()),
            (other, _) => {
                return Err(format!(
                    "the column group must be a non-empty string or a node, and row {n} has {other}"
                ))
            }
        };
        out.push((m, g));
    }
    Ok(out)
}

/// The properties of the content, read by id (a value the query layer has no type for reads as null).
#[cfg(feature = "query")]
struct Properties<'a>(Option<&'a crate::content::Content>);

#[cfg(feature = "query")]
impl Properties<'_> {
    fn read(&self, nodes: bool, id: &str, key: &str) -> arqlet_query::Value {
        use crate::content::Cell as Stored;
        use arqlet_query::Value as Cell;
        let Some(side) = self.0.map(|c| c.side(nodes)) else {
            return Cell::Null;
        };
        let cell = side
            .row_of(id)
            .and_then(|row| side.column(key).and_then(|c| c.cell(row)));
        match cell {
            None => Cell::Null,
            Some(Stored::Bool(b)) => Cell::Bool(b),
            Some(Stored::Int(i)) => Cell::Int(i),
            Some(Stored::Float(f)) => Cell::Float(f),
            Some(Stored::Str(s)) => Cell::String(s.to_string()),
            Some(Stored::Json(json)) => arqlet_query_model::value_of(json).unwrap_or(Cell::Null),
        }
    }
}

#[cfg(feature = "query")]
impl arqlet_query_model::PayloadSource for Properties<'_> {
    fn on_demand(&self) -> bool {
        self.0.is_some_and(|c| c.loaded.is_some())
    }
    fn column_loaded(
        &self,
        nodes: bool,
        key: &str,
        kinds: Option<&std::collections::BTreeSet<String>>,
    ) -> bool {
        self.0
            .and_then(|c| c.loaded.as_ref())
            .is_some_and(|l| l.column_covers(nodes, key, kinds))
    }
    fn node_known(&self, id: &str, kind: &str, key: &str) -> bool {
        self.0.is_none_or(|c| c.known(true, id, kind, key))
    }
    fn edge_known(&self, id: &str, kind: &str, key: &str) -> bool {
        self.0.is_none_or(|c| c.known(false, id, kind, key))
    }
    fn node_property(&self, id: &str, key: &str) -> arqlet_query::Value {
        self.read(true, id, key)
    }
    fn edge_property(&self, id: &str, key: &str) -> arqlet_query::Value {
        self.read(false, id, key)
    }
    fn unknown(
        &self,
        known_node: &dyn Fn(&str) -> bool,
        known_edge: &dyn Fn(&str) -> bool,
    ) -> usize {
        self.0.map_or(0, |c| {
            c.side(true).ids().filter(|id| !known_node(id)).count()
                + c.side(false).ids().filter(|id| !known_edge(id)).count()
        })
    }
}

/// The refusal of a build without the cargo feature `query`.
pub(crate) const NEEDS_FEATURE: &str = "it needs the cargo feature `query` of arqlet-runtime (the query layer, ADR 0021); this engine is built without it";

#[cfg(not(feature = "query"))]
pub(crate) fn rows(
    _: &Graph,
    _: Option<&crate::content::Content>,
    _: &str,
) -> Result<Vec<(String, Group)>, String> {
    Err(NEEDS_FEATURE.into())
}
