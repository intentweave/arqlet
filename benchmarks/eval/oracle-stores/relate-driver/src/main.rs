//! Evaluation driver for the store baseline (#452 step 3): Relate (Neo4j Labs, embedded in-memory Cypher engine) behind a JSON-lines
//! pipe, so the shared Node harness can measure it like the other stores. Requests on stdin, one answer per line on stdout.
//!
//!   {"cmd":"load","nodes":"nodes.json","edges":"edges.json"}  -> {"ok":true,"ms":..}
//!   {"cmd":"query","text":"MATCH ..."}                        -> {"ok":true,"rows":[[..]],"ms":..}
//!   {"cmd":"ping"}                                            -> {"ok":true}
//!
//! `ms` is the time spent inside the engine call; the harness also measures the round trip. Not part of the Arqlet engine.
use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::time::Instant;

use relate::{Database, Value};
use serde_json::{json, Value as Json};

fn to_json(v: &Value) -> Json {
    match v {
        Value::Null => Json::Null,
        Value::Bool(b) => json!(b),
        Value::Int(i) => json!(i),
        Value::Float(f) => json!(f),
        Value::String(s) => json!(s.as_ref()),
        Value::List(l) => Json::Array(l.iter().map(to_json).collect()),
        other => json!(format!("{other:?}")),
    }
}

fn from_json(v: &Json) -> Value {
    match v {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => n.as_i64().map(Value::Int).unwrap_or_else(|| Value::Float(n.as_f64().unwrap_or(0.0))),
        Json::String(s) => Value::String(s.as_str().into()),
        Json::Array(a) => Value::List(std::sync::Arc::new(a.iter().map(from_json).collect())),
        Json::Object(_) => Value::Null,
    }
}

/// One column of a JSON array of objects as a list parameter.
fn column(rows: &[Json], key: &str) -> Value {
    Value::List(std::sync::Arc::new(rows.iter().map(|r| Value::String(r[key].as_str().unwrap_or_default().into())).collect()))
}

fn main() {
    let db = Database::open(":memory:").expect("open");
    let mut conn = db.connect().expect("connect");
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line.expect("read");
        let req: Json = serde_json::from_str(&line).expect("json");
        let answer = match req["cmd"].as_str().unwrap_or("") {
            "ping" => json!({"ok": true}),
            "version" => json!({"ok": true, "version": env!("CARGO_PKG_VERSION"), "engine": "relate 1.6.0"}),
            "load" => {
                let t = Instant::now();
                let mut load = || -> Result<(), String> {
                    let nodes: Vec<Json> = serde_json::from_str(&std::fs::read_to_string(req["nodes"].as_str().unwrap()).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
                    let edges: Vec<Json> = serde_json::from_str(&std::fs::read_to_string(req["edges"].as_str().unwrap()).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
                    conn.query("CREATE INDEX n_id FOR (n:N) ON (n.id)").map_err(|e| e.to_string())?;
                    for chunk in nodes.chunks(10_000) {
                        let params = BTreeMap::from([("id".to_string(), column(chunk, "id")), ("kind".to_string(), column(chunk, "kind")), ("label".to_string(), column(chunk, "label"))]);
                        conn.query_with_params("UNWIND range(0, size($id) - 1) AS i CREATE (:N {id: $id[i], kind: $kind[i], label: $label[i]})", params).map_err(|e| e.to_string())?;
                    }
                    for chunk in edges.chunks(10_000) {
                        let params = BTreeMap::from([("id".to_string(), column(chunk, "id")), ("kind".to_string(), column(chunk, "kind")), ("src".to_string(), column(chunk, "source")), ("dst".to_string(), column(chunk, "target"))]);
                        conn.query_with_params("UNWIND range(0, size($id) - 1) AS i MATCH (a:N {id: $src[i]}), (b:N {id: $dst[i]}) CREATE (a)-[:E {id: $id[i], kind: $kind[i]}]->(b)", params).map_err(|e| e.to_string())?;
                    }
                    Ok(())
                };
                match load() {
                    Ok(()) => json!({"ok": true, "ms": t.elapsed().as_secs_f64() * 1000.0}),
                    Err(e) => json!({"ok": false, "error": e}),
                }
            }
            "query" => {
                let t = Instant::now();
                // Optional `params` (an object of strings, integers, floats, booleans and lists of those): used by shortest-semantics.mjs.
                let params: BTreeMap<String, Value> = req["params"].as_object().map(|o| o.iter().map(|(k, v)| (k.clone(), from_json(v))).collect()).unwrap_or_default();
                let result = if params.is_empty() { conn.query(req["text"].as_str().unwrap_or("")) } else { conn.query_with_params(req["text"].as_str().unwrap_or(""), params) };
                match result {
                    Ok(r) => {
                        let ms = t.elapsed().as_secs_f64() * 1000.0;
                        let rows: Vec<Json> = r.rows.iter().map(|row| Json::Array(row.iter().map(to_json).collect())).collect();
                        json!({"ok": true, "rows": rows, "ms": ms})
                    }
                    Err(e) => json!({"ok": false, "error": e.to_string()}),
                }
            }
            other => json!({"ok": false, "error": format!("unknown command {other}")}),
        };
        writeln!(out, "{answer}").expect("write");
        out.flush().expect("flush");
    }
}
