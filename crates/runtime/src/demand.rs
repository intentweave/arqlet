//! Provisional (#278): the demand answer of `details` and `find`, for a session that loads properties on demand (its content
//! has marks of what is loaded, `Content::loaded`). The shape is that of the operation `query` (see `arqlet_query_json`):
//! `{ok: false, error, demand: {columns: [{on, key, kinds | ids}], rows: {nodes, edges}, round}, demandSize}`, or, when it
//! asks for more cells than the request allows (`maxDemand`, default 100 000), `{ok: false, error, demandSize, maxDemand}`.
//! The request's `round` comes back incremented.
use arqlet_model::StableSort;
use serde_json::{json, Value};

/// The most cells a demand may ask for unless the request says `maxDemand`.
pub const DEFAULT_MAX_DEMAND: u64 = 100_000;
/// The most ids a column demand lists before it asks for the kinds instead (`maxDemandIds`).
pub const DEFAULT_MAX_DEMAND_IDS: u64 = 256;

/// The limits a request sets: (maxDemand, maxDemandIds, round).
pub fn limits(v: &Value) -> Result<(u64, usize, u64), String> {
    let number = |key: &str, default: u64| -> Result<u64, String> {
        match v.get(key) {
            None | Some(Value::Null) => Ok(default),
            Some(n) => n
                .as_u64()
                .ok_or_else(|| format!("{key} must be a whole number")),
        }
    };
    Ok((
        number("maxDemand", DEFAULT_MAX_DEMAND)?,
        number("maxDemandIds", DEFAULT_MAX_DEMAND_IDS)?.min(usize::MAX as u64) as usize,
        number("round", 0)?,
    ))
}

/// The answer asking for `columns` (already JSON, `cells` in all) and the rows of some nodes and edges.
pub fn answer(
    op: &str,
    columns: Vec<Value>,
    mut nodes: Vec<String>,
    mut edges: Vec<String>,
    mut cells: u64,
    v: &Value,
) -> Result<Value, String> {
    let (max, _, round) = limits(v)?;
    cells += (nodes.len() + edges.len()) as u64;
    if cells > max {
        return Ok(json!({
            "ok": false,
            "error": format!("{op} demand refused: the properties it needs are {cells} cells (elements times keys), the limit is {max} (maxDemand)"),
            "demandSize": cells,
            "maxDemand": max,
        }));
    }
    nodes.stable_sort();
    edges.stable_sort();
    Ok(json!({
        "ok": false,
        "error": format!("{op} demand: properties not loaded yet"),
        "demand": {"columns": columns, "rows": {"nodes": nodes, "edges": edges}, "round": round + 1},
        "demandSize": cells,
    }))
}
