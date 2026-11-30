//! Provisional (ADR 0021, stage M5b): the operation `query`, an openCypher query over the session's source graph and its
//! content (ADR 0023, R1).
//!
//! The query reads what the export contains (no synthetic bus nodes, unresolved edges left out) and the session's content
//! as its properties, in place: nothing is copied for it. The answer names ids and values. It maps them onto the current
//! view only on request (`"view": true`), because `ViewMap` is built over the whole source graph (ADR 0021, item 10): then
//! `shown` tells for each node id in the answer the box that shows it, and for each edge id the drawn line that carries it.
//!
//! With a session that loads properties on demand (`payload` with `loaded`, #278) a query that reads a property that is not
//! loaded answers `{ok: false, demand: {…}}` instead of reading null; see `arqlet_query_json` for the shape and the limits.
//!
//! A query sees the session's source graph. For an `import` with a `limit` that is the selection the engine kept (at most
//! 10 000 nodes and their ancestors), not the whole export; the answer says how large it was (`graph`).
//!
//! The operation exists only with the cargo feature `query`; without it every request is refused with that reason.
//!
//! Request: `query` (text), optional `params` (object of `$name` values), optional `maxSteps`, `maxRows`, `maxHops`
//! (the execution limits of ADR 0021 item 11), optional `view`. A stateless `dispatch` request also carries the `snapshot`
//! and may carry `content` (`{"nodes": {id: {key: value}}, "edges": {…}}`); a session uses its own.
use crate::content::{Content, VIRTUAL_KEYS};
use arqlet_model::Snapshot;
use serde_json::{json, Value};

/// A request that carries its snapshot (and, optionally, content with `loaded`, #278): the answer or an error.
pub fn query_response(v: &Value) -> Value {
    let result = serde_json::from_value::<Snapshot>(v["snapshot"].clone())
        .map_err(|e| e.to_string())
        .and_then(|snapshot| {
            let content = match v.get("content") {
                None | Some(Value::Null) => None,
                Some(c) => Some(content_of(c)?),
            };
            query_on(&snapshot, content.as_ref(), v)
        });
    result.unwrap_or_else(|error| json!({"ok": false, "error": error}))
}

/// The content a stateless request brings; it may not use the model's own keys, as a session's content may not.
fn content_of(v: &Value) -> Result<Content, String> {
    let table = |part: &str| -> Result<crate::content::Properties, String> {
        match v.get(part) {
            None | Some(Value::Null) => Ok(Default::default()),
            Some(t) => serde_json::from_value(t.clone())
                .map_err(|e| format!("content.{part} must map ids to properties: {e}"))
                .and_then(|table: crate::content::Properties| {
                    for (id, properties) in &table {
                        if let Some(key) = VIRTUAL_KEYS
                            .iter()
                            .find(|key| properties.contains_key(**key))
                        {
                            return Err(format!(
                                "content key {key} is a property of the model itself (on {id}); use another name"
                            ));
                        }
                    }
                    Ok(table)
                }),
        }
    };
    Ok(Content {
        revision: 0,
        nodes: table("nodes")?,
        edges: table("edges")?,
        // Provisional (#278): a stateless request may say what its `content` holds of the properties: `loaded` as `payload`
        // reads it; then what is not loaded is a demand.
        loaded: match v.get("loaded").filter(|l| !l.is_null()) {
            Some(l) => {
                let mut loaded = crate::content::Loaded::default();
                loaded.mark(l, None)?;
                Some(loaded)
            }
            None => None,
        },
    })
}

/// Provisional (#318, #314): what a session keeps of the query store between queries, so that a query does not index the
/// whole graph again: the structural index of the source graph and the count of content entries that name ids it does not
/// have. A request that may change the source graph or its content in a way the index cannot follow drops it, and the next
/// query builds it again lazily. A `patch` carries it over ([`QueryCache::carry`]) instead of dropping it: the index is
/// changed by what the patch touches. It is used only while it describes the very source graph the session holds (the same
/// `Arc`, which the cache keeps alive, so that its address cannot be taken by another graph) at the same snapshot revision,
/// and the content revision it was counted for is checked on every use: any doubt builds it again.
#[cfg(not(feature = "query"))]
#[derive(Default)]
pub struct QueryCache {
    stats: CacheStats,
}

/// How often the index was built from scratch and how patches went (tests and measurements).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub builds: usize,
    pub carried: usize,
    pub dropped: usize,
}

#[cfg(feature = "query")]
#[derive(Default)]
pub struct QueryCache {
    kept: Option<Kept>,
    stats: CacheStats,
}

#[cfg(feature = "query")]
struct Kept {
    index: arqlet_query_model::ModelIndex,
    ignored: usize,
    /// Whether `ignored` must be counted again before use (a patch removed ids).
    recount: bool,
    content_revision: u64,
    snapshot_revision: u64,
    /// The source graph the index describes, when the snapshot holds one in an `Arc`.
    source: Option<std::sync::Arc<arqlet_model::Graph>>,
}

/// What a `patch` is about to change in the query store: the graph and snapshot revision the index describes, when it
/// describes the session's current ones ([`QueryCache::hold`]).
#[derive(Default)]
pub struct Held {
    #[cfg(feature = "query")]
    old: Option<(std::sync::Arc<arqlet_model::Graph>, u64)>,
}

/// What became of the kept index at a patch, for measurements and tests (`QueryCache::last_carry`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Carried {
    /// No index was kept (or it did not describe the session's graph): nothing to carry.
    #[default]
    Nothing,
    /// Carried over in place; touched rows are in the overlay.
    Overlay,
    /// Carried over in place; the CSR was folded.
    Compacted,
    /// The index could not say it describes the new graph; it was dropped (the next query builds it).
    Dropped,
}

impl QueryCache {
    /// Forgets the index (the source graph or the content may have changed).
    pub fn clear(&mut self) {
        let stats = self.stats;
        *self = QueryCache::default();
        self.stats = stats;
    }

    /// Builds, carried patches and dropped indexes so far.
    pub fn stats(&self) -> CacheStats {
        self.stats
    }

    /// Whether an index is kept (tests and the memory report).
    pub fn is_built(&self) -> bool {
        #[cfg(feature = "query")]
        return self.kept.is_some();
        #[cfg(not(feature = "query"))]
        false
    }

    /// Approximate heap bytes of the kept index.
    pub fn heap_bytes(&self) -> usize {
        #[cfg(feature = "query")]
        return self.kept.as_ref().map_or(0, |k| k.index.heap_bytes());
        #[cfg(not(feature = "query"))]
        0
    }

    /// Before a patch: remembers the graph and revision the kept index describes, when they are the snapshot's own.
    pub fn hold(&self, snapshot: Option<&Snapshot>) -> Held {
        #[cfg(feature = "query")]
        {
            let old = self
                .kept
                .as_ref()
                .zip(snapshot)
                .and_then(|(kept, snapshot)| {
                    let source = kept.source.as_ref()?;
                    let current = snapshot.source_graph.as_ref()?;
                    (std::sync::Arc::ptr_eq(source, current)
                        && kept.snapshot_revision == snapshot.revision
                        && kept.index.fits(source))
                    .then(|| (source.clone(), snapshot.revision))
                });
            Held { old }
        }
        #[cfg(not(feature = "query"))]
        {
            let _ = (self, snapshot);
            Held::default()
        }
    }

    /// After a patch that was applied: carries the kept index over it, or drops it when that cannot be done exactly.
    pub fn carry(
        &mut self,
        held: Held,
        snapshot: Option<&Snapshot>,
        patch: &arqlet_model::GraphPatch,
        content: &Content,
    ) -> Carried {
        #[cfg(feature = "query")]
        {
            let outcome = self.carry_over(held, snapshot, patch, content);
            match outcome {
                Carried::Overlay | Carried::Compacted => self.stats.carried += 1,
                Carried::Dropped => self.stats.dropped += 1,
                Carried::Nothing => {}
            }
            if matches!(outcome, Carried::Dropped)
                || (outcome == Carried::Nothing && self.kept.is_some())
            {
                self.clear();
            }
            outcome
        }
        #[cfg(not(feature = "query"))]
        {
            let _ = (held, snapshot, patch, content);
            self.clear();
            Carried::Nothing
        }
    }

    #[cfg(feature = "query")]
    fn carry_over(
        &mut self,
        held: Held,
        snapshot: Option<&Snapshot>,
        patch: &arqlet_model::GraphPatch,
        content: &Content,
    ) -> Carried {
        use arqlet_query_model::Applied;
        let (Some((old, _)), Some(snapshot), Some(kept)) = (held.old, snapshot, self.kept.as_mut())
        else {
            return Carried::Nothing;
        };
        let Some(new) = snapshot.source_graph.as_ref() else {
            return Carried::Dropped;
        };
        if std::sync::Arc::ptr_eq(&old, new) {
            // Nothing of the graph changed (a patch that moves no geometry and no structure): only the revision moved.
            kept.snapshot_revision = snapshot.revision;
            return Carried::Overlay;
        }
        let outcome = match kept.index.apply_patch(&old, new, patch) {
            Ok(Applied::Overlay) => Carried::Overlay,
            Ok(Applied::Compacted) => Carried::Compacted,
            Err(_) => return Carried::Dropped,
        };
        // The content entries that name an id: what the patch adds stops being ignored (a patch that removes ids recounts).
        if !patch.remove_nodes.is_empty() || !patch.remove_edges.is_empty() {
            kept.recount = true;
        } else if !kept.recount {
            let mut known = 0usize;
            for node in &patch.nodes {
                known += usize::from(content.node(&node.id).is_some());
            }
            for edge in patch.edges.iter().filter(|e| e.target.is_some()) {
                if content.edge(&edge.id).is_some() && kept.index.has_edge(new, &edge.id) {
                    known += 1;
                }
            }
            match kept.ignored.checked_sub(known) {
                Some(rest) => kept.ignored = rest,
                None => kept.recount = true,
            }
        }
        kept.source = Some(new.clone());
        kept.snapshot_revision = snapshot.revision;
        outcome
    }
}

#[cfg(not(feature = "query"))]
pub fn query_on(_: &Snapshot, _: Option<&Content>, _: &Value) -> Result<Value, String> {
    Err("query is not built into this engine (cargo feature `query` of arqlet-runtime)".into())
}

#[cfg(not(feature = "query"))]
pub fn query_cached(
    _: &Snapshot,
    _: Option<&Content>,
    _: &mut QueryCache,
    _: &Value,
) -> Result<Value, String> {
    Err("query is not built into this engine (cargo feature `query` of arqlet-runtime)".into())
}

/// The answer to a `query` request on a snapshot the caller holds, with its content; the store is built for this request.
#[cfg(feature = "query")]
pub fn query_on(
    snapshot: &Snapshot,
    content: Option<&Content>,
    v: &Value,
) -> Result<Value, String> {
    answer_on(snapshot, content, None, v)
}

/// `query_on` for a session: the store's index is kept in `cache` and reused while the session does not clear it (#318).
#[cfg(feature = "query")]
pub fn query_cached(
    snapshot: &Snapshot,
    content: Option<&Content>,
    cache: &mut QueryCache,
    v: &Value,
) -> Result<Value, String> {
    answer_on(snapshot, content, Some(cache), v)
}

#[cfg(feature = "query")]
fn answer_on(
    snapshot: &Snapshot,
    content: Option<&Content>,
    cache: Option<&mut QueryCache>,
    v: &Value,
) -> Result<Value, String> {
    use arqlet_model::Graph;
    use arqlet_query::Value as Cell;
    use arqlet_query_model::{value_of, PayloadSource};
    use std::cell::Cell as Counter;
    use std::collections::BTreeMap;

    /// The session's JSON content as a payload; a value the query layer has no type for (an integer beyond `i64`) reads
    /// as null and is counted, so the answer says that something was left out instead of changing it silently.
    struct ContentSource<'a> {
        content: Option<&'a Content>,
        skipped: Counter<usize>,
    }
    impl ContentSource<'_> {
        fn read(&self, properties: Option<&BTreeMap<String, Value>>, key: &str) -> Cell {
            match properties.and_then(|p| p.get(key)) {
                None => Cell::Null,
                Some(json) => value_of(json).unwrap_or_else(|_| {
                    self.skipped.set(self.skipped.get() + 1);
                    Cell::Null
                }),
            }
        }
    }
    impl PayloadSource for ContentSource<'_> {
        fn on_demand(&self) -> bool {
            self.content.is_some_and(|c| c.loaded.is_some())
        }
        fn column_loaded(
            &self,
            nodes: bool,
            key: &str,
            kinds: Option<&std::collections::BTreeSet<String>>,
        ) -> bool {
            self.content
                .and_then(|c| c.loaded.as_ref())
                .is_some_and(|l| l.column_covers(nodes, key, kinds))
        }
        fn node_known(&self, id: &str, kind: &str, key: &str) -> bool {
            self.content.is_none_or(|c| c.known(true, id, kind, key))
        }
        fn edge_known(&self, id: &str, kind: &str, key: &str) -> bool {
            self.content.is_none_or(|c| c.known(false, id, kind, key))
        }
        fn node_property(&self, id: &str, key: &str) -> Cell {
            self.read(self.content.and_then(|c| c.node(id)), key)
        }
        fn edge_property(&self, id: &str, key: &str) -> Cell {
            self.read(self.content.and_then(|c| c.edge(id)), key)
        }
        fn unknown(
            &self,
            known_node: &dyn Fn(&str) -> bool,
            known_edge: &dyn Fn(&str) -> bool,
        ) -> usize {
            self.content.map_or(0, |c| {
                c.nodes.keys().filter(|id| !known_node(id)).count()
                    + c.edges.keys().filter(|id| !known_edge(id)).count()
            })
        }
    }

    // The source graph as the export has it, the same one `payload` counts against.
    let graph: &Graph = snapshot.source_graph.as_deref().unwrap_or(&snapshot.graph);
    let source = ContentSource {
        content,
        skipped: Counter::new(0),
    };
    let outcome = match cache {
        None => arqlet_query_json::run(graph, &source, v)?,
        Some(cache) => {
            let revision = content.map_or(0, |c| c.revision);
            let stale = cache.kept.as_ref().is_none_or(|k| {
                !k.index.fits(graph)
                    || k.snapshot_revision != snapshot.revision
                    || match (&k.source, snapshot.source_graph.as_ref()) {
                        (Some(kept), Some(now)) => !std::sync::Arc::ptr_eq(kept, now),
                        (None, None) => false,
                        _ => true,
                    }
            });
            if stale {
                cache.stats.builds += 1;
                let index = arqlet_query_model::ModelIndex::new(graph);
                let ignored = index.ignored_payload(graph, &source);
                cache.kept = Some(Kept {
                    index,
                    ignored,
                    recount: false,
                    content_revision: revision,
                    snapshot_revision: snapshot.revision,
                    source: snapshot.source_graph.clone(),
                });
            }
            let kept = cache.kept.as_mut().expect("just built");
            if kept.content_revision != revision || kept.recount {
                kept.ignored = kept.index.ignored_payload(graph, &source);
                kept.content_revision = revision;
                kept.recount = false;
            }
            arqlet_query_json::run_indexed(graph, &kept.index, kept.ignored, &source, v)?
        }
    };
    let mut answer = outcome.answer;
    // Provisional (#278): a demand (or its refusal) is the whole answer.
    if answer["ok"] == json!(false) {
        return Ok(answer);
    }
    if let Some(c) = content.filter(|c| !c.is_empty()) {
        answer["contentRevision"] = json!(c.revision);
    }
    if source.skipped.get() > 0 {
        answer["skippedValues"] = json!(source.skipped.get());
    }
    if v.get("view").and_then(Value::as_bool) == Some(true) {
        let navigable = crate::trace::navigable(snapshot);
        let map = crate::trace::ViewMap::new(snapshot, navigable.as_ref())?;
        let shown_nodes: BTreeMap<&String, Option<String>> =
            outcome.nodes.iter().map(|id| (id, map.owner(id))).collect();
        let shown_edges: BTreeMap<&String, Option<String>> = outcome
            .edges
            .iter()
            .map(|id| (id, map.route_of(id, &None)))
            .collect();
        answer["shown"] = json!({ "nodes": shown_nodes, "edges": shown_edges });
    }
    Ok(answer)
}
