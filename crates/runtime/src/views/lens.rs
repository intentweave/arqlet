//! Provisional (ADR 0034 addendum, #430): lenses as views over a source.
//!
//! A source holds the named lenses of its data set (`openSource({lenses})`, the source operation `lenses`). `openView({lens: name})`
//! opens a **lens view**: a view whose drawing is the overview of that lens (ADR 0034) on the source's whole graph. It shares the
//! graph with the source and with every other view (the overview session holds the source's `Arc`, not a copy); it holds only what
//! the lens makes of it: the cluster hierarchy, the places of the last overview, and the last answer. Opening another lens costs
//! that lens's overview and nothing of the others; there is nothing to switch, the views are all open and each answers from its own
//! state (`viewRun`).
//!
//! A lens view answers `overview` (the request of a session that has the lens: `lens` and `lenses` are the view's, `graph` is the
//! source's, everything else as given), `overviewTrace` and `overviewNeighbourhood` (on the source's graph), `descriptor`, `memory`,
//! and `exportLens`. It has no layered drawing, so the operations on one (`scene`, `toggle`, `query` of a view, ...) are refused with
//! that reason; a `query` of the whole graph goes to the source (`sourceRead`). Its `overview` answers are, byte for byte, those of a
//! session given the same graph, `lenses` and `lens` and the same requests (test `lens_views::`), plus `sourceRevision`.
//!
//! **Snapshot.** `exportLens` answers the view's state as a lean snapshot: the descriptor (with the lens's name and key), the lens
//! definition, the overview's state (places, clusters, options key) and the drawing (the last full `overview` answer), and it names
//! the source: id, origin (the digest of the graph the source was opened with, its lineage), digest (of the graph the view was drawn
//! on) and revision, instead of copying the graph. `full: true` adds the whole graph, for a host that has no shared source (split
//! deployment: the backend precomputes, the browser opens a source from it). `openView({snapshot})` restores the view. The
//! snapshot carries the drawing itself, so what is restored is what was exported, not a drawing made again from the descriptor.
//!
//! **Which source takes a snapshot.** Always the same data set, never silently another: the ids must be equal (both absent counts),
//! the origins equal; a snapshot of the source's own revision needs the digest to be equal too (the same graph); a snapshot of an
//! older revision restores the view as it was, behind the source, and it catches up like any view (below); a snapshot ahead of the
//! source is refused. A lens the source has under the snapshot's name with another key is refused; one it lacks stays unregistered (the
//! view holds its own copy of the definition; opening a view needs the source only shared).
//!
//! **Catch-up.** A source write leaves a lens view behind. When it answers its next request it takes the new revision; when the
//! graph changed, the next `overview` request carries the new graph, as a session given a new graph does: without `start` the lens
//! is laid out afresh, with `start: {carry: true}` (or `focus`) from the places it had. With `layoutOn: "write"` the view lays out
//! right after the write, from its last request: `catchUp: "patch"` continues from its places (carry), the default `"redraw"` lays
//! out afresh. A view that is behind and has a drawing can give it with `ifBehind: "answer"` (named as behind). A lens view
//! that is behind never answers an `overview`, `overviewTrace`, `overviewNeighbourhood` or `exportLens` from the old graph silently.
//! A view restored in a newer source is in this state.
//!
//! What the lens registry holds is copied into a view at its opening, so registering a lens again under a name (another
//! definition) leaves the views open with the old one as they are, until an `overview` with `followLens` (#1134); a descriptor names the lens by key and is refused for another.
use super::*;
use crate::lens_rows::LensRows;
use serde::Deserialize;

/// The version of the snapshot's form.
pub const SNAPSHOT_VERSION: u64 = 1;

/// Provisional (#488): a lens definition as the source's registry and its views keep it: the canonical text of the definition and
/// its key, not a JSON value (a value of a lens's groups costs about five times its text; the text is parsed when a request needs
/// the value, and the parse is dropped with the request).
#[derive(Debug)]
pub struct LensDef {
    /// The canonical text of the definition without its `parents` (all of it for a definition without).
    text: Box<str>,
    /// Provisional (#908, #1134): the parent rows of the definition, sorted by id in shared chunks (not as JSON: a `parentsDelta`
    /// rebuilds the chunks it touches, and no value of all of them is made).
    rows: Option<Box<LensRows>>,
    key: String,
}

impl LensDef {
    /// The definition in its canonical form.
    pub fn new(definition: &Value) -> Self {
        // Parent rows (#908) are kept apart as typed rows, sorted by id, so one hierarchy has one text and one key (a refusal is
        // `check_lens`'s; a definition whose rows are not rows is kept whole).
        let rows = definition
            .get("parents")
            .filter(|p| !p.is_null())
            .and_then(|p| serde_json::from_value::<arqlet_model::LensParents>(p.clone()).ok())
            .and_then(crate::lens_parents::normalized);
        match rows {
            Some(rows) => {
                let rest: serde_json::Map<String, Value> = definition
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(k, _)| k.as_str() != "parents")
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                Self::with_rows(
                    canonical(&Value::Object(rest)).to_string().into(),
                    LensRows::new(rows),
                )
            }
            None => {
                let text = canonical(definition).to_string();
                let key = format!("{:016x}", arqlet_model::ids::hash_id(&text));
                LensDef {
                    text: text.into_boxed_str(),
                    rows: None,
                    key,
                }
            }
        }
    }

    /// A definition of `text` (without `parents`) and these rows.
    ///
    /// Provisional (#1134): the key of a definition with parent rows is `rows-` and a hash of the text, the number of rows and a sum
    /// of the rows' hashes, so that a delta keys its result by the rows it changed. It depends on the hierarchy only, not on the
    /// order or the way it was built.
    fn with_rows(text: Box<str>, rows: LensRows) -> Self {
        let key = format!(
            "rows-{:016x}",
            arqlet_model::ids::hash_id(&format!("{text}\u{1}{}", rows.key_text()))
        );
        LensDef {
            text,
            rows: Some(Box::new(rows)),
            key,
        }
    }

    /// The key of the definition (`Source::lens_key` of its value).
    pub fn key(&self) -> &str {
        &self.key
    }

    /// The definition as a value (a parse of the kept text, and the rows as a value).
    pub fn to_value(&self) -> Value {
        let mut parsed = self.rest_value();
        if let (Some(rows), Value::Object(map)) = (&self.rows, &mut parsed) {
            map.insert(
                "parents".into(),
                serde_json::to_value(rows).unwrap_or(Value::Null),
            );
        }
        parsed
    }

    /// The definition without its parent rows as a value.
    pub(crate) fn rest_value(&self) -> Value {
        let parsed = serde_json::from_str(&self.text);
        debug_assert!(parsed.is_ok(), "a lens definition's own text must parse");
        parsed.unwrap_or(Value::Null)
    }

    /// The parent rows, when the definition has them.
    pub(crate) fn rows(&self) -> Option<&LensRows> {
        self.rows.as_deref()
    }

    /// Provisional (#909): this definition with its parent rows changed by `delta`; the chunks of rows it does not touch are shared
    /// with this one. The rest of the definition is as it was. Not checked (the caller checks the result, `check_delta`).
    pub(crate) fn with_parents_delta(
        &self,
        name: &str,
        delta: &arqlet_model::LensParentsDelta,
    ) -> Result<LensDef, String> {
        let old = self.rows().ok_or_else(|| {
            format!("The lens {name} has no parents: a parentsDelta changes a lens defined by parent rows")
        })?;
        Ok(Self::with_rows(self.text.clone(), old.changed(delta)?))
    }

    /// The heap the definition holds (chunks shared with another definition are counted in both).
    pub fn heap_bytes(&self) -> usize {
        self.text.len() + self.key.capacity() + self.rows.as_ref().map_or(0, |r| r.heap_bytes())
    }
}

/// What a lens view holds besides its state: provisional.
#[derive(Default)]
pub(crate) struct LensDrawing {
    /// The text of the last full `overview` answer (what a host drew), kept for the snapshot; `None` before the first overview and
    /// after an answer that was not whole (`columns`, `positionsOnly`).
    pub drawing: Option<String>,
    /// The source's `graph_version` of the graph the overview session holds (0: none).
    pub graph_sent: u64,
    /// The graph changed since the last overview: the next one carries the new graph.
    pub needs_graph: bool,
}

/// The keys of a lens view's opening request.
const OPEN_KEYS: [&str; 8] = [
    "lens",
    "lensDef",
    "overview",
    "catchUp",
    "layoutOn",
    "selection",
    "scene",
    "op",
];

/// What the request of an overview holds of the view's state: not the graph, the lens, the threads or the places (the places are the
/// drawing's), nor what only concerns one answer.
const NOT_STATE: [&str; 15] = [
    "op",
    "followLens",
    "focus",
    "depth",
    "graph",
    "lens",
    "lenses",
    "threads",
    "timings",
    "start",
    "ifBehind",
    "expectedRevision",
    "expectedLayoutVersion",
    "columns",
    "positionsOnly",
];

fn failed(error: impl Into<String>) -> Value {
    json!({"ok": false, "error": error.into()})
}

impl Source {
    /// The whole graph, shared (for the lens set's export).
    pub(crate) fn graph_shared(&self) -> Arc<Graph> {
        self.graph()
    }

    /// Provisional (#513, ADR 0034 section 12): the derived data of the source's current graph as the text of a snapshot's `derived` object.
    pub(crate) fn derived_export(
        &self,
        what: &crate::overview::DerivedExport,
    ) -> Result<(String, crate::overview::ExportReport), String> {
        let graph = self.graph();
        self.derived().export_text(
            &graph,
            arqlet_model::ENGINE_VERSION,
            &self.digest(),
            self.revision,
            what,
        )
    }

    /// Provisional (#513): reads a snapshot's `derived` object into the derived data of the source's current graph, checked against the engine version
    /// and the source's digest; the reason is the error, and nothing is applied then.
    pub(crate) fn derived_import(
        &self,
        text: &str,
    ) -> Result<crate::overview::ExportReport, String> {
        let graph = self.graph();
        self.derived()
            .import_text(&graph, arqlet_model::ENGINE_VERSION, &self.digest(), text)
    }

    /// Provisional (#1134): the positions of the graph's node ids, made by the first `parentsDelta` that gives containers and kept
    /// until the graph changes, so that the next one looks its containers up without a pass over the nodes.
    fn node_ids(&mut self, graph: &arqlet_model::Graph) -> arqlet_model::ids::Table {
        match &self.node_ids {
            Some((version, table)) if *version == self.graph_version => table.clone(),
            _ => {
                let (table, _) = arqlet_model::ids::Table::first(graph.nodes.len(), |i| {
                    graph.nodes[i].id.as_str()
                });
                self.node_ids = Some((self.graph_version, table.clone()));
                table
            }
        }
    }

    /// The registered lenses, name to definition.
    pub fn lenses(&self) -> &std::collections::BTreeMap<String, Arc<LensDef>> {
        &self.lenses
    }

    /// The key of a lens definition: the content address of its canonical form.
    pub fn lens_key(definition: &Value) -> String {
        if definition.get("parents").is_some_and(|p| !p.is_null()) {
            return LensDef::new(definition).key().to_string();
        }
        view_key(definition)
    }

    /// The digest of the source's whole graph as it is now (kept per graph).
    pub fn digest(&self) -> String {
        let mut kept = self
            .digest
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match kept.as_ref() {
            Some((version, digest)) if *version == self.graph_version => digest.clone(),
            _ => {
                let digest = arqlet_model::source_digest(&self.graph());
                *kept = Some((self.graph_version, digest.clone()));
                digest
            }
        }
    }

    /// The digest of the graph the source was opened with: what makes two sources one data set at different revisions.
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// Registers lenses: `{name: definition | null}`; a `null` removes the name. Each is checked (it must be a lens ADR 0034 reads);
    /// one refused changes nothing. Answers `{ok, lenses: {name: key}, sourceRevision}`.
    pub(crate) fn set_lenses(&mut self, given: &Value) -> Result<Value, String> {
        let map = given
            .as_object()
            .ok_or("`lenses` must map a name to a lens")?;
        // Provisional (#909): an entry `{parentsDelta}` is the registered lens with its parent rows changed.
        let whole = self.graph();
        let mut ready: Vec<(&String, Option<Arc<LensDef>>)> = Vec::new();
        for (name, definition) in map {
            if definition.is_null() {
                ready.push((name, None));
                continue;
            }
            if let (Some(delta), true) = (
                definition.get("parentsDelta"),
                definition.as_object().is_some_and(|m| m.len() == 1),
            ) {
                let delta: arqlet_model::LensParentsDelta = serde_json::from_value(delta.clone()).map_err(|e| {
                    format!("The parentsDelta of lens {name} must be {{nodes?, removeNodes?, containers?, removeContainers?}}: {e}")
                })?;
                let old = self.lenses.get(name).ok_or_else(|| {
                    format!("The lens {name} is not registered: a parentsDelta changes a registered lens")
                })?;
                let changed = old.with_parents_delta(name, &delta)?;
                let ids = (!delta.containers.is_empty()).then(|| self.node_ids(&whole));
                crate::lens_parents::check_delta(name, &changed, &delta, &whole, |id| {
                    ids.as_ref()?.get(id, |p| whole.nodes[p].id.as_str())
                })?;
                ready.push((name, Some(Arc::new(changed))));
                continue;
            }
            crate::overview::check_lens(name, definition)?;
            let kept = LensDef::new(definition);
            if let Some(rows) = kept.rows() {
                crate::lens_parents::clash(
                    name,
                    rows.containers.iter().map(|c| c.0.as_str()),
                    &whole,
                )?;
            }
            ready.push((name, Some(Arc::new(kept))));
        }
        for (name, kept) in ready {
            match kept {
                Some(kept) => {
                    self.lenses.insert(name.clone(), kept);
                }
                None => {
                    self.lenses.remove(name);
                }
            }
        }
        Ok(self.lens_keys())
    }

    /// `set_lenses` for the lenses as text (`openSource`): one definition is parsed at a time and kept as its text, so the source
    /// never holds the request's lenses as a value (#488). The same checks and the same answer; one refused changes nothing.
    pub(crate) fn set_lenses_text(
        &mut self,
        given: &serde_json::value::RawValue,
    ) -> Result<Value, String> {
        let map: std::collections::BTreeMap<String, &serde_json::value::RawValue> =
            serde_json::from_str(given.get()).map_err(|_| "`lenses` must map a name to a lens")?;
        let whole = self.graph();
        let mut ready: Vec<(String, Option<Arc<LensDef>>)> = Vec::new();
        for (name, text) in map {
            let definition: Value = serde_json::from_str(text.get()).map_err(|e| e.to_string())?;
            if definition.is_null() {
                ready.push((name, None));
                continue;
            }
            let kept = LensDef::new(&definition);
            crate::overview::check_lens_owned(&name, definition)?;
            if let Some(rows) = kept.rows() {
                crate::lens_parents::clash(
                    &name,
                    rows.containers.iter().map(|c| c.0.as_str()),
                    &whole,
                )?;
            }
            ready.push((name, Some(Arc::new(kept))));
        }
        for (name, kept) in ready {
            match kept {
                Some(kept) => {
                    self.lenses.insert(name, kept);
                }
                None => {
                    self.lenses.remove(&name);
                }
            }
        }
        Ok(self.lens_keys())
    }

    fn lens_keys(&self) -> Value {
        let keys: serde_json::Map<String, Value> = self
            .lenses
            .iter()
            .map(|(name, d)| (name.clone(), json!(d.key())))
            .collect();
        json!({"ok": true, "lenses": keys, "sourceRevision": self.revision})
    }

    /// The source's own part of a snapshot (`full`: with the graph).
    pub(crate) fn snapshot_source(&self, full: bool) -> Value {
        let graph = self.graph();
        let mut source = json!({"origin": self.origin, "digest": self.digest(), "revision": self.revision,
            "nodes": graph.nodes.len(), "edges": graph.edges.len()});
        if let Some(id) = &self.id {
            source["id"] = json!(id);
        }
        if full {
            source["graph"] = serde_json::to_value(&*graph).unwrap_or(Value::Null);
        }
        source
    }
}

impl View {
    /// Whether this is a lens view.
    pub fn is_lens_view(&self) -> bool {
        self.state.lens_key.is_some()
    }

    /// Provisional (#356): the places of this lens view's last overview by id, to carry into another lens view of the source
    /// (`openView({carryFrom})`). An error for a view that is not a lens view or has not laid out.
    pub fn lens_places(&self) -> Result<Value, String> {
        if !self.is_lens_view() {
            return Err("carryFrom names a view that is not a lens view".into());
        }
        self.session.overview_carry_nodes().map_err(|_| {
            "carryFrom names a lens view that has no overview yet: lay it out first".to_string()
        })
    }

    /// Opens a lens view from the request `{lens: name, overview?, catchUp?, layoutOn?, selection?}`.
    pub(super) fn open_lens(source: &Source, request: &Value) -> Result<(View, Value), Value> {
        if let Some(map) = request.as_object() {
            if let Some(extra) = map
                .iter()
                .find(|(k, v)| !v.is_null() && !OPEN_KEYS.contains(&k.as_str()))
            {
                return Err(failed(format!(
                    "`{}` next to a lens: a lens view takes `lens`, `overview`, `catchUp`, `layoutOn` and `selection` (its limit is the whole graph, its options are the lens's and the overview request's)",
                    extra.0
                )));
            }
        }
        let name = request["lens"].as_str().unwrap_or_default();
        // Provisional (#376): `lensDef` is a definition (the lens travels with the view's descriptor and needs no registry) or `true`
        // (the registered definition, embedded in the descriptor).
        // `null` and `false` mean no `lensDef` (the registry is used), as the clients' `lensDef ? ... : ...` does.
        let given = request
            .get("lensDef")
            .filter(|d| !d.is_null() && **d != json!(false));
        let (definition, embedded) = match given {
            Some(given @ Value::Object(_)) => {
                crate::overview::check_lens(name, given).map_err(failed)?;
                let kept = LensDef::new(given);
                if let Some(rows) = kept.rows() {
                    crate::lens_parents::clash(
                        name,
                        rows.containers.iter().map(|c| c.0.as_str()),
                        &source.graph(),
                    )
                    .map_err(failed)?;
                }
                (Arc::new(kept), true)
            }
            Some(Value::Bool(true)) => (Self::registered_lens(source, name)?, true),
            Some(_) => {
                return Err(failed(
                    "`lensDef` must be a lens definition (or true for the registered one)",
                ))
            }
            None => (Self::registered_lens(source, name)?, false),
        };
        let definition = &definition;
        let catch_up = match request.get("catchUp").filter(|c| !c.is_null()) {
            Some(value) => CatchUp::parse(value).map_err(failed)?,
            None => CatchUp::Redraw,
        };
        let layout_on = match request.get("layoutOn").filter(|c| !c.is_null()) {
            Some(value) => LayoutOn::parse(value).map_err(failed)?,
            None => LayoutOn::Request,
        };
        let state = ViewState {
            source_revision: source.revision,
            catch_up,
            layout_on,
            lens: Some(json!(name)),
            lens_key: Some(definition.key().to_string()),
            lens_def: Some(Arc::clone(definition)),
            lens_embedded: embedded,
            selection: request.get("selection").filter(|s| !s.is_null()).cloned(),
            ..ViewState::default()
        };
        let overview = request.get("overview").filter(|o| !o.is_null()).cloned();
        Self::start_lens(source, state, overview).map_err(failed)
    }

    /// A lens view from its state, its overview laid out when `overview` is a request.
    pub(super) fn start_lens(
        source: &Source,
        state: ViewState,
        overview: Option<Value>,
    ) -> Result<(View, Value), String> {
        let mut view = View {
            state,
            session: EngineSession::new(),
            cache: QueryCache::default(),
            graph_id: source.graph_version,
            adoptable: false,
            key: String::new(),
            patched: 0,
            mark: None,
            lens: Some(LensDrawing::default()),
        };
        let mut answer = json!({"ok": true});
        if let Some(request) = overview {
            let done: Value = serde_json::from_str(&view.overview(source, &request))
                .map_err(|e| e.to_string())?;
            if done["ok"].as_bool() != Some(true) {
                return Err(done["error"]
                    .as_str()
                    .unwrap_or("The overview is refused")
                    .to_string());
            }
            answer = done;
        }
        view.refresh_key(source);
        answer["sourceRevision"] = json!(source.revision);
        answer["viewKey"] = json!(view.key);
        answer["lens"] = json!(view.state.lens);
        answer["lensKey"] = json!(view.state.lens_key);
        Ok((view, answer))
    }

    /// A lens of the source's registry, by name.
    fn registered_lens(source: &Source, name: &str) -> Result<Arc<LensDef>, Value> {
        source.lenses.get(name).map(Arc::clone).ok_or_else(|| {
            failed(format!(
                "Lens {name} is not registered at the source (register it with `openSource({{lenses}})` or the source operation `lenses`, or give the definition as `lensDef`)"
            ))
        })
    }

    /// The lens part of a descriptor's state: `lens` (a name) and `lensKey`, with the definition in `lensDef` (provisional, #376:
    /// the lens travels with the descriptor, the registry is not asked) or else from the source's registry, which must hold that
    /// key. Never a fallback: a definition that is not the key's, or a name the registry lacks, is refused.
    pub(super) fn lens_of_descriptor(
        source: &Source,
        map: &serde_json::Map<String, Value>,
    ) -> Result<Option<(Value, String, Arc<LensDef>)>, Value> {
        let (Some(key), Some(name)) = (
            map.get("lensKey").and_then(Value::as_str),
            map.get("lens").and_then(Value::as_str),
        ) else {
            if map.contains_key("lensKey")
                || map.contains_key("overview")
                || map.contains_key("lensDef")
            {
                return Err(failed(
                    "`lensKey`, `lensDef` and `overview` belong to a descriptor with a `lens` name",
                ));
            }
            return Ok(None);
        };
        if let Some(definition) = map.get("lensDef") {
            // Checked as an overview checks a lens; `state_of_lens` checks that it is the one the key names.
            crate::overview::check_lens(name, definition).map_err(failed)?;
            return Ok(Some((
                json!(name),
                key.to_string(),
                Arc::new(LensDef::new(definition)),
            )));
        }
        let definition = source
            .lenses
            .get(name)
            .ok_or_else(|| failed(format!("Lens {name} is not registered at the source")))?;
        if definition.key() != key {
            return Err(failed(format!(
                "The lens {name} of the source is not the one the descriptor was made with (key {}, the descriptor has {key})",
                definition.key()
            )));
        }
        Ok(Some((json!(name), key.to_string(), Arc::clone(definition))))
    }

    /// The descriptor's lens fields.
    pub(super) fn lens_descriptor(&self, map: &mut serde_json::Map<String, Value>) {
        if let Some(key) = &self.state.lens_key {
            map.insert("lensKey".into(), json!(key));
        }
        if self.state.lens_embedded {
            if let Some(definition) = &self.state.lens_def {
                map.insert("lensDef".into(), definition.to_value());
            }
        }
        if let Some(overview) = &self.state.overview {
            map.insert("overview".into(), overview.clone());
        }
        if let Some(focus) = &self.state.focus {
            map.insert("focus".into(), json!(focus));
        }
        if let Some(depth) = self.state.depth {
            map.insert("depth".into(), json!(depth));
        }
    }

    /// Provisional (#488): `lens_heap` part by part (estimated bytes by structure).
    pub(super) fn lens_parts(&self, source: &Source) -> Value {
        let graph = source.graph();
        let mut parts = serde_json::Map::new();
        let full = source
            .owner
            .snapshot_ref()
            .and_then(|s| s.full_graph.as_ref());
        for (name, bytes) in self.session.lens_heap_parts(Some(&graph), full) {
            parts.insert(name.into(), json!(bytes));
        }
        parts.insert(
            "drawingText".into(),
            json!(self
                .lens
                .as_ref()
                .and_then(|l| l.drawing.as_ref())
                .map_or(0, String::capacity)),
        );
        parts.insert(
            "lensDefinition".into(),
            json!(self
                .state
                .lens_def
                .as_ref()
                .filter(|d| Arc::strong_count(d) == 1)
                .map_or(0, |d| d.heap_bytes())),
        );
        parts.insert(
            "overviewRequest".into(),
            json!(self.state.overview.as_ref().map_or(0, crate::memory::value)),
        );
        Value::Object(parts)
    }

    /// The weight of what a lens view holds beside the source's graph.
    pub(super) fn lens_heap(&self, source: &Source) -> usize {
        let graph = source.graph();
        let full = source
            .owner
            .snapshot_ref()
            .and_then(|s| s.full_graph.as_ref());
        self.session.heap_estimate_beside(Some(&graph), full)
            + self
                .lens
                .as_ref()
                .and_then(|l| l.drawing.as_ref())
                .map_or(0, String::len)
            + self
                .state
                .lens_def
                .as_ref()
                .filter(|d| Arc::strong_count(d) == 1)
                .map_or(0, |d| d.heap_bytes())
            + self.state.overview.as_ref().map_or(0, crate::memory::value)
    }

    /// One request on a lens view (the part of `run` that is theirs).
    pub(super) fn run_lens(&mut self, source: &Source, v: &Value, op: &str) -> String {
        let answer_of =
            |answer: String| with_field(answer, "sourceRevision", &source.revision.to_string());
        let error = |text: String| {
            json!({"ok": false, "sourceRevision": source.revision, "error": text}).to_string()
        };
        let allowed = [
            "overview",
            "overviewTrace",
            "overviewNeighbourhood",
            "details",
            "find",
            "descriptor",
            "memory",
            "exportLens",
        ];
        if !allowed.contains(&op) {
            return error(format!(
                "`{op}` needs a layered drawing, which a lens view does not have (it draws its lens's overview): open a view with a `limit` (a `query` of a lens view is answered by the source: `sourceRead`)"
            ));
        }
        let stale = self.is_stale(source);
        // Behind: on an older revision, or caught up with it but not yet laid out on its new graph.
        let behind = stale || self.lens.as_ref().is_some_and(|l| l.needs_graph);
        // Checked on every request, as on a layered view, not only when the view is behind.
        if v.get("ifBehind")
            .is_some_and(|x| !x.is_null() && x != "catchUp" && x != "answer")
        {
            return error("ifBehind must be \"catchUp\" or \"answer\"".into());
        }
        if behind && v["ifBehind"] == json!("answer") {
            return self.behind_overview(source, op);
        }
        let leave_behind = stale && self.state.layout_on == LayoutOn::Draw && op == "memory";
        let mut caught_up = None;
        if stale && !leave_behind {
            caught_up = Some(self.catch_up_lens(source));
        }
        let pending_graph = self
            .lens
            .as_ref()
            .is_some_and(|l| l.needs_graph || l.graph_sent != source.graph_version);
        let outcome: Result<String, String> = match op {
            "overview" => Ok(self.overview(source, v)),
            "overviewTrace" | "overviewNeighbourhood" | "details" | "find" if pending_graph => Err(format!(
                "The view's overview is of an older graph than the source's: send an `overview` request first (it carries the new graph); `{op}` reads the graph of the last one"
            )),
            "overviewTrace" | "overviewNeighbourhood" => Ok(self.session.run(&v.to_string())),
            // Provisional (#376): in the lens's terms (`overview::reads`): the items of the lens, its groups as containers.
            "details" | "find" => Ok(self
                .session
                .lens_read(op, v, source.content())
                .unwrap_or_else(|e| json!({"ok": false, "error": e}))
                .to_string()),
            "memory" => Ok(self.memory(source)),
            "exportLens" => self.export_lens(source, v),
            _ if v.get("lens").is_some() || v.get("lenses").is_some() => Err(
                "A lens view's lens is part of the view: open another view for another lens".into(),
            ),
            _ => {
                self.refresh_key(source);
                Ok(json!({"ok": true, "descriptor": self.descriptor(source), "viewKey": self.key})
                    .to_string())
            }
        };
        let answer = match outcome {
            Ok(answer) => answer,
            Err(text) => {
                let mut refused = error(text);
                if let Some(done) = &caught_up {
                    refused = with_field(refused, "caughtUp", &done.to_string());
                }
                return refused;
            }
        };
        let mut answer = answer_of(answer);
        if leave_behind {
            answer = with_field(answer, "behind", "true");
            answer = with_field(
                answer,
                "viewRevision",
                &self.state.source_revision.to_string(),
            );
        }
        if caught_up.is_some() || op == "overview" || op == "descriptor" {
            answer = with_field(answer, "viewKey", &json!(self.key).to_string());
        }
        if let Some(done) = caught_up {
            answer = with_field(answer, "caughtUp", &done.to_string());
        }
        answer
    }

    /// An `overview` request, with the view's lens and the source's graph. Records what the view is (the request, the drawing).
    ///
    /// Provisional (#1134): `followLens: true` first takes the definition the source's registry now has under the view's lens name
    /// (after a `setLenses`), so the view follows without being opened again; `start: {carry: true}` then continues from its
    /// places. A refused request leaves the view with the definition it had.
    fn overview(&mut self, source: &Source, request: &Value) -> String {
        let follow = match request.get("followLens") {
            None | Some(Value::Null | Value::Bool(false)) => false,
            Some(Value::Bool(true)) => true,
            Some(_) => return failed("`followLens` must be true or false").to_string(),
        };
        if !follow {
            return self.overview_of_lens(source, request);
        }
        let name = self.state.lens.as_ref().and_then(Value::as_str);
        let registered = match Self::registered_lens(source, name.unwrap_or_default()) {
            Ok(registered) => registered,
            Err(refused) => return refused.to_string(),
        };
        let key = registered.key().to_string();
        let old = (
            self.state.lens_def.replace(registered),
            self.state.lens_key.replace(key),
        );
        let text = self.overview_of_lens(source, request);
        if serde_json::from_str::<OkProbe>(&text).is_ok_and(|a| a.ok) {
            return with_field(text, "lensKey", &json!(self.state.lens_key).to_string());
        }
        (self.state.lens_def, self.state.lens_key) = old;
        text
    }

    fn overview_of_lens(&mut self, source: &Source, request: &Value) -> String {
        let Some(map) = request.as_object() else {
            return failed("An overview request must be an object").to_string();
        };
        if let Some(field) = ["graph", "lens", "lenses"]
            .into_iter()
            .find(|f| map.get(*f).is_some_and(|x| !x.is_null()))
        {
            return failed(format!(
                "`{field}` in the overview of a lens view: the graph is the source's and the lens is the view's"
            ))
            .to_string();
        }
        // Provisional (#356): `focus` and `depth` are state of the view: the last one given (`null` clears it) is kept, not only as a field
        // of the last request. `focus` anchors the request that gives it; `depth` cuts every request after it as well.
        let focus = match map.get("focus") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(Value::String(f)) => Some(Some(f.clone())),
            Some(_) => return failed("`focus` must be a node id (or null)").to_string(),
        };
        let depth = match map.get("depth") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(d) => match d.as_u64() {
                Some(d) => Some(Some(d)),
                None => {
                    return failed("`depth` must be a number of levels >= 0 (or null)").to_string()
                }
            },
        };
        let cut = depth.unwrap_or(self.state.depth);
        let name = self.state.lens.clone().unwrap_or(Value::Null);
        let mut full = request.clone();
        full["op"] = json!("overview");
        if let Some(map) = full.as_object_mut() {
            map.remove("followLens");
        }
        full["lens"] = name.clone();
        if let Some(map) = full.as_object_mut() {
            map.remove("depth");
            if map.get("focus").is_some_and(Value::is_null) {
                map.remove("focus");
            }
        }
        // The definition is parsed from its kept text and handed over by value (#488): the request never holds a copy of it, and
        // the parse is gone with the request.
        let lens_name = name.as_str().unwrap_or_default().to_string();
        let mut definition = self.state.lens_def.as_ref().map(|d| d.to_value());
        if let (Some(cut), Some(definition)) = (cut, definition.as_mut()) {
            // The smaller of the lens's own cut and the view's.
            let own = definition["depth"].as_u64().unwrap_or(u64::MAX);
            definition["depth"] = json!(own.min(cut));
        }
        let lens = self.lens.as_mut().expect("a lens view has its drawing");
        let sent = lens.graph_sent == source.graph_version && !lens.needs_graph;
        let graph = (!sent).then(|| (source.graph(), source.derived()));
        let answer = self.session.run_overview_shared(
            &full,
            graph,
            definition.map(|d| (lens_name.as_str(), d)),
        );
        let t_text = arqlet_model::clock::now();
        let text = answer.to_string();
        arqlet_model::clock::mark("serialize", t_text);
        let lens = self.lens.as_mut().expect("a lens view has its drawing");
        #[derive(Deserialize)]
        struct Answer<'a> {
            ok: bool,
            #[serde(borrow)]
            overview: Option<&'a serde_json::value::RawValue>,
        }
        if let Ok(Answer {
            ok: true,
            overview: Some(overview),
        }) = serde_json::from_str::<Answer>(&text)
        {
            lens.graph_sent = source.graph_version;
            lens.needs_graph = false;
            if let Some(focus) = focus {
                self.state.focus = focus;
            }
            if let Some(depth) = depth {
                self.state.depth = depth;
            }
            let whole = map.get("columns") != Some(&json!(true))
                && (map.get("positionsOnly") != Some(&json!(true))
                    || serde_json::from_str::<WholeProbe>(overview.get())
                        .is_ok_and(|p| p.ids.is_some()));
            lens.drawing = whole.then(|| overview.get().to_string());
            let mut kept = serde_json::Map::new();
            for (k, x) in map {
                if !NOT_STATE.contains(&k.as_str()) && !x.is_null() {
                    kept.insert(k.clone(), x.clone());
                }
            }
            let kept = (!kept.is_empty()).then(|| canonical(&Value::Object(kept)));
            if kept != self.state.overview {
                self.state.overview = kept;
            }
            self.refresh_key(source);
        }
        text
    }

    /// `ifBehind: "answer"` on a lens view that is behind: the old drawing, named as behind.
    fn behind_overview(&self, source: &Source, op: &str) -> String {
        let behind = |mut extra: Value| {
            extra["ok"] = json!(false);
            extra["behind"] = json!(true);
            extra["viewRevision"] = json!(self.state.source_revision);
            extra["sourceRevision"] = json!(source.revision);
            extra.to_string()
        };
        let drawing = self.lens.as_ref().and_then(|l| l.drawing.as_ref());
        match (op, drawing) {
            ("overview", Some(drawing)) => format!(
                "{{\"ok\":true,\"overview\":{drawing},\"behind\":true,\"viewRevision\":{},\"sourceRevision\":{}}}",
                self.state.source_revision, source.revision
            ),
            ("overview", None) => behind(json!({"error":
                "The view is behind and has no whole drawing to give: catch it up (an overview request)"})),
            _ => behind(json!({"error": format!(
                "`ifBehind: \"answer\"` answers `overview` of a lens view with its old drawing; `{op}` needs the view caught up")})),
        }
    }

    /// Takes the source's new revision. A changed graph is handed to the overview by the next `overview` request; under
    /// `layoutOn: "write"` that request is made now from the last one (`catchUp: "patch"`: from the places the view had).
    fn catch_up_lens(&mut self, source: &Source) -> Value {
        let from = self.state.source_revision;
        let rebuilt = source.graph_version != self.graph_id;
        if from != source.revision {
            // Provisional (#513): what the overview kept for the earlier revision is not served at this one.
            self.session.drop_overview_results();
        }
        self.state.source_revision = source.revision;
        self.graph_id = source.graph_version;
        let mut done = json!({"from": from, "to": source.revision, "rebuilt": rebuilt, "replayed": 0,
            "skipped": 0, "dropped": [], "catchUp": if rebuilt { "redraw" } else { "none" }});
        if !rebuilt {
            done["reason"] = json!("only the content changed");
            self.refresh_key(source);
            return done;
        }
        if let Some(lens) = self.lens.as_mut() {
            lens.needs_graph = true;
        }
        let drawn = self.lens.as_ref().is_some_and(|l| l.drawing.is_some());
        done["reason"] = json!("the next overview request lays out on the new graph");
        if self.state.layout_on == LayoutOn::Write {
            if let Some(mut request) = self
                .state
                .overview
                .clone()
                .or_else(|| drawn.then(|| json!({})))
            {
                if self.state.catch_up == CatchUp::Patch {
                    request["start"] = json!({"carry": true});
                    done["catchUp"] = json!("carry");
                }
                let laid: Value =
                    serde_json::from_str(&self.overview(source, &request)).unwrap_or(Value::Null);
                if laid["ok"].as_bool() == Some(true) {
                    done["reason"] = json!("laid out on the new graph");
                } else {
                    done["reason"] = json!(format!(
                        "the overview could not be laid out on the new graph: {}",
                        laid["error"].as_str().unwrap_or("refused")
                    ));
                }
            }
        }
        self.refresh_key(source);
        done
    }

    /// `exportLens`: the snapshot of this view. `full: true` adds the source's graph (and its lenses).
    fn export_lens(&self, source: &Source, v: &Value) -> Result<String, String> {
        let lens = self.lens.as_ref().expect("a lens view has its drawing");
        let full = match v.get("full") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err("full must be true or false".into()),
        };
        if lens.needs_graph || self.state.source_revision != source.revision {
            return Err(format!(
                "The view is on source revision {} and the source is at {}: lay it out on the new graph first (an `overview` request)",
                self.state.source_revision, source.revision
            ));
        }
        let state = self.session.overview_state();
        let drawing = lens
            .drawing
            .as_deref()
            .map(|d| serde_json::from_str::<Value>(d).map_err(|e| e.to_string()))
            .transpose()?;
        let mut snapshot = json!({
            "kind": "lensView",
            "version": SNAPSHOT_VERSION,
            "source": source.snapshot_source(full),
            "descriptor": self.descriptor(source),
            "viewKey": self.key,
            "lens": {"name": self.state.lens, "key": self.state.lens_key, "definition": self.state.lens_def.as_ref().map(|d| d.to_value())},
            "overview": {"state": state, "drawing": drawing},
        });
        if full {
            let lenses: serde_json::Map<String, Value> = source
                .lenses
                .iter()
                .map(|(n, d)| (n.clone(), d.to_value()))
                .collect();
            snapshot["lenses"] = Value::Object(lenses);
        }
        Ok(json!({"ok": true, "snapshot": snapshot, "full": full}).to_string())
    }

    /// `openView({snapshot})`: the view a snapshot holds, on `source`; see the module's text for what it refuses.
    pub(super) fn open_snapshot(source: &Source, request: &Value) -> Result<(View, Value), Value> {
        if let Some(extra) = request.as_object().and_then(|m| {
            m.iter().find(|(k, v)| {
                !v.is_null() && !["snapshot", "scene", "op", "viewKey"].contains(&k.as_str())
            })
        }) {
            return Err(failed(format!(
                "`{}` next to a snapshot: the snapshot holds the view, send one or the other",
                extra.0
            )));
        }
        let snap = &request["snapshot"];
        let bad = |what: &str| failed(format!("The snapshot is not a lens view's: {what}"));
        if snap["kind"] != json!("lensView") {
            return Err(bad("`kind` is not \"lensView\""));
        }
        if snap["version"] != json!(SNAPSHOT_VERSION) {
            return Err(failed(format!(
                "Unsupported lens snapshot version (this engine reads v {SNAPSHOT_VERSION})"
            )));
        }
        let named = &snap["source"];
        let revision = named["revision"]
            .as_u64()
            .ok_or_else(|| bad("the source has no `revision`"))?;
        let mismatch = |why: String| failed(format!("The snapshot is not of this source: {why}"));
        let id = named.get("id").and_then(Value::as_str);
        if id != source.id() {
            return Err(mismatch(format!(
                "it names source {} and this source is {}",
                id.map_or(Value::Null, |i| json!(i)),
                source.id().map_or(Value::Null, |i| json!(i))
            )));
        }
        if named["origin"].as_str() != Some(source.origin()) {
            return Err(mismatch(
                "the graph the source was opened with is another one (origin differs)".into(),
            ));
        }
        if revision > source.revision {
            return Err(failed(format!(
                "The snapshot is for source revision {revision}, ahead of the source ({})",
                source.revision
            )));
        }
        if revision == source.revision && named["digest"].as_str() != Some(source.digest().as_str())
        {
            return Err(mismatch(format!(
                "same revision {revision} but another graph (digest differs)"
            )));
        }
        // The lens: the source's under that name must be the snapshot's; one it lacks stays unregistered (the view keeps the snapshot's copy).
        let lens = &snap["lens"];
        let name = lens["name"]
            .as_str()
            .ok_or_else(|| bad("the lens has no name"))?;
        let definition = lens
            .get("definition")
            .filter(|d| d.is_object())
            .ok_or_else(|| bad("the lens has no definition"))?;
        let key = Source::lens_key(definition);
        if lens["key"].as_str() != Some(key.as_str()) {
            return Err(bad("the lens key is not that of its definition"));
        }
        // An embedded lens is the snapshot's own: its `lensDef` must be the lens's definition (canonical forms equal), never another.
        let embedded = match snap["descriptor"].get("lensDef") {
            None => false,
            Some(embedded @ Value::Object(_)) => {
                if canonical(embedded) != canonical(definition) {
                    return Err(bad("the descriptor's lensDef is not the lens's definition"));
                }
                true
            }
            Some(_) => return Err(bad("the descriptor's lensDef must be a lens definition")),
        };
        if let Some(held) = source.lenses.get(name).filter(|_| !embedded) {
            if held.key() != key {
                return Err(failed(format!(
                    "The lens {name} of the source is not the one of the snapshot (key {}, the snapshot has {key}): another definition under the same name",
                    held.key()
                )));
            }
        }
        crate::overview::check_lens(name, definition).map_err(failed)?;
        // The descriptor holds the rest of the state; its lens must be this one.
        let descriptor = snap["descriptor"]
            .as_object()
            .ok_or_else(|| bad("no descriptor"))?;
        if descriptor.get("lens") != Some(&json!(name))
            || descriptor.get("lensKey").and_then(Value::as_str) != Some(key.as_str())
            || descriptor.get("sourceRevision") != Some(&json!(revision))
        {
            return Err(bad("the descriptor is not that of the lens and revision"));
        }
        let shared = source
            .lenses
            .get(name)
            .filter(|_| !embedded)
            .map_or_else(|| Arc::new(LensDef::new(definition)), Arc::clone);
        let state = Self::state_of_lens(descriptor, name, &key, shared, revision)?;
        let state_overview = &snap["overview"]["state"];
        let drawing = snap["overview"].get("drawing").filter(|d| !d.is_null());
        let mut view = View {
            state,
            session: EngineSession::new(),
            cache: QueryCache::default(),
            graph_id: 0,
            adoptable: false,
            key: String::new(),
            patched: 0,
            mark: None,
            lens: Some(LensDrawing::default()),
        };
        let current = revision == source.revision;
        if !state_overview.is_null() {
            view.session
                .restore_overview(source.graph(), source.derived(), state_overview)
                .map_err(failed)?;
            // The graph of an older revision is not the source's: the overview holds the new one from the next request on.
        }
        let lens_drawing = view.lens.as_mut().expect("just made");
        lens_drawing.drawing = drawing.map(Value::to_string);
        if current {
            view.graph_id = source.graph_version;
            lens_drawing.graph_sent = source.graph_version;
        } else {
            lens_drawing.needs_graph = true;
        }
        // A view restored without an overview has none yet.
        if state_overview.is_null() {
            lens_drawing.graph_sent = 0;
        }
        view.refresh_key(source);
        if let Some(key) = snap["viewKey"].as_str() {
            if current && key != view.key {
                return Err(failed(format!(
                    "The viewKey of the snapshot ({key}) is not that of its descriptor ({})",
                    view.key
                )));
            }
        }
        let mut answer = json!({"ok": true, "sourceRevision": source.revision, "viewKey": view.key,
            "lens": name, "lensKey": key, "restored": true});
        if let Some(drawing) = drawing {
            answer["overview"] = drawing.clone();
        }
        if !current {
            answer["behind"] = json!(true);
            answer["viewRevision"] = json!(revision);
        }
        Ok((view, answer))
    }

    /// The state of a descriptor of a lens view (its fields are checked as `state_of` checks them).
    pub(super) fn state_of_lens(
        map: &serde_json::Map<String, Value>,
        name: &str,
        key: &str,
        definition: Arc<LensDef>,
        revision: u64,
    ) -> Result<ViewState, Value> {
        const KNOWN: [&str; 12] = [
            "focus",
            "lensDef",
            "depth",
            "descriptorVersion",
            "source",
            "sourceRevision",
            "lens",
            "lensKey",
            "overview",
            "selection",
            "catchUp",
            "layoutOn",
        ];
        if let Some(extra) = map.keys().find(|k| !KNOWN.contains(&k.as_str())) {
            return Err(failed(format!(
                "Unknown descriptor field `{extra}` of a lens view"
            )));
        }
        if map.get("descriptorVersion") != Some(&json!(DESCRIPTOR_VERSION)) {
            return Err(failed(format!(
                "Unsupported descriptor version (this engine reads v {DESCRIPTOR_VERSION})"
            )));
        }
        let embedded = map.contains_key("lensDef");
        if embedded && definition.key() != key {
            return Err(failed(format!(
                "The lens {name} of the descriptor is not the one its key names (`lensKey` {key}, the definition has {})",
                definition.key()
            )));
        }
        Ok(ViewState {
            source_revision: revision,
            lens: Some(json!(name)),
            lens_key: Some(key.to_string()),
            lens_def: Some(definition),
            lens_embedded: embedded,
            overview: map.get("overview").filter(|o| !o.is_null()).cloned(),
            focus: match map.get("focus").filter(|o| !o.is_null()) {
                None => None,
                Some(Value::String(s)) => Some(s.clone()),
                Some(_) => return Err(failed("A descriptor's focus must be a node id")),
            },
            depth: match map.get("depth").filter(|o| !o.is_null()) {
                None => None,
                Some(d) => Some(d.as_u64().ok_or_else(|| {
                    failed("A descriptor's depth must be a number of levels >= 0")
                })?),
            },
            selection: map.get("selection").filter(|o| !o.is_null()).cloned(),
            catch_up: match map.get("catchUp") {
                None => CatchUp::Redraw,
                Some(value) => CatchUp::parse(value).map_err(failed)?,
            },
            layout_on: match map.get("layoutOn") {
                None => LayoutOn::Request,
                Some(value) => LayoutOn::parse(value).map_err(failed)?,
            },
            ..ViewState::default()
        })
    }
}

/// Whether an `overview` answer holds the whole drawing (the clusters) and not only the places.
#[derive(Deserialize)]
struct WholeProbe {
    ids: Option<serde::de::IgnoredAny>,
}

/// Whether an answer is `ok`.
#[derive(Deserialize)]
struct OkProbe {
    ok: bool,
}
