//! Provisional (ADR 0033 step 2, #366): one source, many views.
//!
//! A [`Source`] holds what is the same for every client of a data set: the whole graph, its read structures (the query
//! store: index, tree, row maps, property indexes) and the content. A [`View`] holds only what one client chose (the
//! limit and options of its view, the edits it made) and what that derives (the drawing: a snapshot of the view's
//! selection, and a cache of reads). Views of one source share the graph and the query structures by reference
//! (`Arc`): a second view of a million-node source costs its own drawing, not another copy of the source.
//!
//! The session (`EngineSession`) is unchanged: a standalone session is a source and one view in one object, and answers the
//! bytes it always did. A view answers what a session with the same steps answers, plus `sourceRevision`.
//!
//! **Source writes.** `patch`, `payload`, `change` and `diff` with `apply` go through [`Source::write`]. Each successful write
//! publishes the next *source revision* (a counter, 1 at open). The writer is an `EngineSession` over the whole graph with an
//! empty view (a bounded import of limit 1 that is never laid out), which keeps the graph, the content and the query store
//! across writes exactly as a session does (patches carry the index over).
//!
//! **Staleness.** A view remembers the source revision it was made for. A request to a view on an older revision first catches
//! up: when only the content changed, the view reads on; when the graph changed, the view is built again on the new graph from
//! its state (`ViewState`: limit, options and the edits it accepted, replayed in order; an edit that no longer applies is
//! dropped and counted). The answer names the revision (`sourceRevision`) and, after a catch-up, says what it did
//! (`caughtUp`). A view's `revision` and `layoutVersion` go on counting from the drawing it replaces, so a host's expected
//! values of the old drawing are refused as stale, never applied silently.
//!
//! **Catch-up by patch** (provisional, #366). A view opened with `catchUp: "patch"` that is behind a write which changed the graph
//! does not draw again: the source keeps the patches of its last writes, and the view applies them to its own drawing as a
//! session applies a `patch` (the same code: bounded selection, `incrementalPatch`, `fixedBlocks` and the other options of the
//! view), several of them laid out once. Three outcomes, named in the answer (`caughtUp.catchUp`):
//!
//! - `"none"`: the writes change nothing the view shows (no removed or changed node or edge of its selection, no added edge between
//!   its nodes, no added node while the view is at its limit): no layout, the view takes the new graph.
//! - `"patch"`: the patch path ran.
//! - `"redraw"`, with a `reason`: the view is drawn again from its state, as without the option. The rule (deterministic, the
//!   same on every platform and thread count): the layout of the view is pending; the source no longer holds the writes (more than
//!   64 revisions or 8 MiB behind) or a write was not logged; more than [`PATCH_MAX_WRITES`] writes behind; the view was patched
//!   [`PATCH_MAX_PATCHED`] revisions since it was last drawn (a patch keeps the places and can drift from what a fresh draw
//!   gives, #234); the view abstracts or has bus lines (a patch lays those out from scratch anyway); the view has edits and a
//!   write removes or changes nodes of its selection (a redraw replays the edits and reports those that no longer apply); the
//!   writes change more than a twentieth of the view (and more than [`PATCH_MIN_ITEMS`] items); more than
//!   [`PATCH_MAX_STAGED`] nodes of the source would be staged by the view itself for the writes whose staging the source did not
//!   keep (each such patch is applied to the whole graph first: that cost grows with writes times source nodes, and above it a redraw
//!   is cheaper, `benchmarks/results/view-catchup-patch-*.md`; a staging the source shares costs the view nothing);
//!   the patch path refuses; or the patched drawing is worse than the one before: more hard violations (overlaps, routes through
//!   nodes, container traversals, shared segments), or more than half again the crossings or bends (a guard against a blow-up,
//!   #234; the drawing before and after are measured with the shared metric, which costs about a tenth of a patch).
//!
//! What the patch path draws is what a session draws that applies the same patches (one `patch` for one write; for several,
//! all but the last with `layout: "defer"`), so it can differ from a fresh draw of the same graph, and a view opened again from
//! its descriptor at this revision is such a fresh draw.
//!
//! **Layout on demand** (provisional, #366 step 2). A write never lays a view out: it publishes a revision and the views are behind
//! it until a request reaches them (this is what the code did before the option; `layoutOn` names it). Writes that came in between
//! are one catch-up (the patches laid out once, or one redraw). The option `layoutOn` of a view says when it catches up:
//!
//! - `"request"` (default): on the first request of any kind.
//! - `"write"`: the store catches the view up right after the write that published the revision (eager; no coalescing: each write
//!   is a layout), and the write's answer lists the views (`laidOut`).
//! - `"draw"`: only a request that needs the drawing catches it up. `query` is answered by the source (the graph and the content are
//!   the source's and already new) and `memory` by the view as it is; both say `behind`, `viewRevision`, `sourceRevision`.
//!
//! A request may carry `ifBehind: "answer"`: a `scene` of a view that is behind then answers with its old drawing, named as behind,
//! and catches up nothing (a host draws it while another call lays the view out). Nothing is applied silently: the old drawing keeps
//! its `revision` and `layoutVersion`, so an edit made against it is refused once the view has caught up, and a view whose first
//! layout is pending has no drawing to give and says so.
//!
//! **Shared staging.** Applying a patch to the whole graph (the staging) does not depend on the view. The source's writer does it for
//! every write anyway; the source keeps that result with the write (`Written::staged`) and a view that catches up by patch takes it
//! instead of applying the patch to a copy of the whole graph itself. The newest staging is the source's own graph; older ones are
//! kept while their graphs fit [`STAGING_KEEP_NODES`] and counted in the source's weight. `PATCH_MAX_STAGED` counts only the patches
//! the view has to stage itself. `openSource({sharedStaging: false})` turns the sharing off (measurements, tests); the drawings are
//! the same either way.
//!
//! **Not here** (see ADR 0033): the canonical descriptor and `viewKey` (#367, `ViewState` is the struct it serializes), leases
//! (#368), reads that go to the source without a view, and the session expressed as a source plus a view.
mod lens;
use crate::engine_session::EngineSession;
use crate::query::QueryCache;
use arqlet_model::{Graph, LayoutOptions, Snapshot};
pub use lens::LensDef;
use lens::LensDrawing;
use serde_json::{json, Value};
use std::sync::Arc;

/// Provisional (#402): the work budget of a `neighbourhood`, `details` or `find` the source answers when the request names no
/// `maxSteps` (steps as `ReadBudget` counts them: edge ends, nodes looked at). A graph of a million nodes fits.
pub const SOURCE_READ_STEPS: u64 = 16_000_000;
/// Provisional (#402): the most a request may ask for (`maxSteps` above it is lowered to it).
pub const SOURCE_READ_STEPS_MAX: u64 = 256_000_000;
/// Provisional (#366): the patch-or-redraw rule's numbers. A view behind by more writes than this, or patched this many
/// revisions since it was drawn, is drawn again; a patch that changes more than `1/PATCH_SHARE` of the view's nodes and edges
/// (and more than `PATCH_MIN_ITEMS` of them) too.
pub const PATCH_MAX_WRITES: usize = 16;
pub const PATCH_MAX_PATCHED: u32 = 32;
pub const PATCH_MIN_ITEMS: usize = 64;
/// Unshared writes behind times nodes of the source above which a redraw is cheaper than patching (see the module's text).
pub const PATCH_MAX_STAGED: usize = 300_000;
const PATCH_SHARE: usize = 20;

/// Provisional (#366): how a view that is behind its source catches up after a write that changed the graph.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CatchUp {
    /// It is drawn again from its state (the default; what 0.13 does).
    #[default]
    Redraw,
    /// It applies the patches of the writes to its drawing, unless the rule says a redraw is better.
    Patch,
}

impl CatchUp {
    fn parse(value: &Value) -> Result<CatchUp, String> {
        match value.as_str() {
            Some("redraw") => Ok(CatchUp::Redraw),
            Some("patch") => Ok(CatchUp::Patch),
            _ => Err("catchUp must be \"redraw\" or \"patch\"".into()),
        }
    }
}

/// Provisional (#366): when a view that is behind its source lays out. A write never lays out a view by itself unless the view asks
/// for it (`Write`); a view is behind until a request reaches it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LayoutOn {
    /// The first request of any kind to the view catches it up (what 0.13 does, and the default).
    #[default]
    Request,
    /// The write lays the view out, before it answers (eager: the view is never behind after a write).
    Write,
    /// Only a request that needs the drawing catches the view up. A `query` is answered from the source's new graph, and `memory`
    /// by the view as it is; both say that the view is behind (`behind`, `viewRevision`, `sourceRevision`).
    Draw,
}

impl LayoutOn {
    fn parse(value: &Value) -> Result<LayoutOn, String> {
        match value.as_str() {
            Some("request") => Ok(LayoutOn::Request),
            Some("write") => Ok(LayoutOn::Write),
            Some("draw") => Ok(LayoutOn::Draw),
            _ => Err("layoutOn must be \"request\", \"write\" or \"draw\"".into()),
        }
    }
}

/// Provisional (#366): what a run of patches changes of what a view shows.
struct Touch {
    /// Anything: a removed or changed node or edge of the view, an edge added between its nodes, a node added while the view is
    /// below its limit, memberships.
    any: bool,
    /// A node of the view's selection is removed or changed.
    nodes_hit: bool,
    /// How many such nodes and edges.
    items: usize,
}

impl Touch {
    /// The projection of `patches` onto the view `snapshot` draws: its selection (the nodes of its source graph) and its edges.
    /// A patch evolves the selection only by adding nodes while it is below the limit (`patch::next_selection`) and by removing
    /// nodes; a run of patches that removes none of its nodes and adds none to it leaves it as it is, so each patch can be judged
    /// against the selection as it is now.
    fn of(snapshot: &Snapshot, patches: &[arqlet_model::GraphPatch]) -> Touch {
        let view = snapshot.source_graph.as_deref().unwrap_or(&snapshot.graph);
        let selected: std::collections::HashSet<&str> =
            view.nodes.iter().map(|n| n.id.as_str()).collect();
        let bounded = snapshot.full_graph.is_some();
        let room =
            !bounded || view.nodes.len() < snapshot.view_limit.unwrap_or(crate::MAX_VIEW_LIMIT);
        let needs_edges = patches
            .iter()
            .any(|p| !p.remove_edges.is_empty() || !p.change_edges.is_empty());
        let edge_ids: std::collections::HashSet<&str> = if needs_edges {
            view.edges.iter().map(|e| e.id.as_str()).collect()
        } else {
            Default::default()
        };
        let mut touch = Touch {
            any: false,
            nodes_hit: false,
            items: 0,
        };
        for patch in patches {
            if patch.memberships.is_some() || !patch.remove_memberships.is_empty() {
                touch.any = true;
                touch.items += 1;
            }
            let hit = patch
                .remove_nodes
                .iter()
                .map(String::as_str)
                .chain(patch.change_nodes.iter().map(|c| c.id.as_str()))
                .filter(|id| selected.contains(id))
                .count();
            touch.nodes_hit |= hit > 0;
            touch.items += hit;
            if room {
                touch.items += patch.nodes.len();
            }
            touch.items += patch
                .edges
                .iter()
                .filter(|e| {
                    selected.contains(e.source.as_str())
                        && e.target.as_deref().is_some_and(|t| selected.contains(t))
                })
                .count();
            touch.items += patch
                .remove_edges
                .iter()
                .filter(|id| edge_ids.contains(id.as_str()))
                .count();
            // An edge changed in place that the view does not draw may get ends it does: counted, to be safe.
            touch.items += patch
                .change_edges
                .iter()
                .filter(|c| {
                    edge_ids.contains(c.id.as_str()) || c.source.is_some() || c.target.is_some()
                })
                .count();
        }
        touch.any |= touch.items > 0;
        touch
    }
}

/// What a view refuses, with the reason: the graph, the content and the change log are the source's, and a view is opened, not
/// imported or loaded; its state is its edits.
fn refusal(op: &str) -> Option<&'static str> {
    Some(match op {
        "patch" | "payload" | "change" | "diff" | "queryWrite" => {
            "belongs to the source, not to a view: write to the source (the views catch up)"
        }
        "add" => {
            "adds a node to a view's own snapshot, which would leave the source's graph: add nodes with a patch to the source"
        }
        "liftRow" | "dropRow" => {
            "adds or removes an edge in a view's own snapshot, which would leave the source's graph: run it on the source"
        }
        "import" | "load" | "keep" | "recall" => {
            "is not for a view: a view is opened on a source, and its state is its edits"
        }
        "build" | "content" | "changesSince" | "exportRows" | "diffRows" | "rowsToChange" | "revisionKey" | "index" | "fold" => {
            "describes the source's content and change log, which a view does not hold"
        }
        "hold" | "holdBudget" => "holds a revision of the source, which a view does not have",
        "release" => {
            "has nothing to give back in a view (its drawing is rebuilt from its state): close the view, or release the source"
        }
        "layoutMode" => "is a mode of a session; a view lays out when its drawing is needed",
        _ => return None,
    })
}

/// The operations that edit one view and are kept in its state to be replayed when the view is built again.
const EDITS: [&str; 18] = [
    "direction",
    "strategy",
    "routing",
    "move",
    "toggle",
    "reveal",
    "filter",
    "overlayAdd",
    "closeGaps",
    "configure",
    "port",
    "settle",
    "pin",
    "restore",
    "shape",
    "measure",
    "refine",
    "refineProgressive",
];

/// The reads of a view that go through the shared query structures.
const CACHED_READS: [&str; 5] = ["query", "neighbourhood", "trace", "details", "find"];

/// How many revisions and how many bytes of heap (estimated) of the writes a source keeps for the views that are behind.
const HISTORY_REVISIONS: usize = 64;
const HISTORY_BYTES: usize = 8 << 20;
/// Provisional (#366): the whole graphs of the older writes' stagings a source keeps beside its own graph (the newest staging is
/// the live graph), counted in nodes: at 10 000 nodes the last 40, at 100 000 the last 4, at 1 000 000 none. A view that is behind
/// a write whose staging was let go stages that patch itself (and the rule's `PATCH_MAX_STAGED` counts only those).
pub const STAGING_KEEP_NODES: usize = 400_000;

/// Provisional (#366): what one source revision changed.
struct Written {
    /// The revision this write published.
    revision: u64,
    /// The write changed the graph (a content-only write did not: a view reads on).
    graph_changed: bool,
    /// The patch it applied (also of a `change` and an applied `diff`), when the graph changed and the change log still has it.
    patch: Option<Value>,
    bytes: usize,
    /// The source's `graph_version` after this write.
    graph_version: u64,
    /// Provisional (#366): the patch staged on the whole graph by the writer (`patch::Staged`), shared by every view that is
    /// behind this write, so that none of them applies the patch to a copy of the whole graph again. Only while it fits
    /// [`STAGING_KEEP_NODES`] (the newest is the source's own graph and costs nothing more).
    staged: Option<Arc<crate::patch::Staged>>,
    /// The heap estimate of `staged`'s graph, once it is one of the older ones (kept beside the source's graph).
    staged_bytes: usize,
}

/// One write behind a view, as a catch-up reads it.
pub(crate) struct WrittenPatch<'a> {
    pub patch: &'a Value,
    pub staged: Option<&'a Arc<crate::patch::Staged>>,
    pub graph_version: u64,
}

/// What a source holds for all its views. Provisional.
pub struct Source {
    /// The host's name for this data set (`openSource`'s `id`), which a view descriptor carries; none unless the host gave one.
    id: Option<String>,
    /// The writer: whole graph, content, query store, change log. Its view is empty and never laid out.
    owner: EngineSession,
    revision: u64,
    /// The whole graph as a shared object when the writer holds none (a graph of fewer than two nodes is not a bounded import of
    /// limit 1): made once per graph, so every call gives the same `Arc`.
    tiny: Option<Arc<Graph>>,
    /// Provisional (#366): what the last writes changed, newest last, one entry per revision (consecutive), so that a view that
    /// is behind can catch up by the patches instead of a redraw. Bounded by count and bytes: a view further behind redraws.
    history: std::collections::VecDeque<Written>,
    history_bytes: usize,
    /// Counts the writes that changed the graph (1 at open). A view tells whether its drawing is of this graph by it, not by the
    /// address of the graph's object: an address of an object that is gone can be taken by the next one.
    graph_version: u64,
    /// Provisional (#366): whether the writer's staging of a write is kept for the views (the default); `openSource`'s
    /// `sharedStaging: false` turns it off (every view then stages for itself, as in 0.13).
    shared_staging: bool,
    /// How many nodes of the older stagings are kept ([`STAGING_KEEP_NODES`]; a field so that a test can lower it).
    staging_keep_nodes: usize,
    /// The connected selection of the graph for a view limit (a pure function of the graph and the limit), kept so that a view
    /// of a limit already seen does not select again; entries of an older graph are dropped.
    selections: std::sync::Mutex<
        std::collections::HashMap<(u64, usize), std::collections::BTreeSet<String>>,
    >,
    /// Provisional (#430): the named lenses of the data set (canonical definitions), which `openView({lens})` opens views on.
    lenses: std::collections::BTreeMap<String, Arc<LensDef>>,
    /// The node ids of the graph of the `graph_version` with it (#1134, `node_ids`).
    node_ids: Option<(u64, arqlet_model::ids::Table)>,
    /// Provisional (#910): the places of each lens's overview (the text of a record's `OVWP`), as `lensPlaces` gives them back.
    places: arqlet_model::binary::OverviewSet,
    /// Provisional (#430): the digest of the graph the source was opened with, the name of its lineage across revisions.
    origin: String,
    /// The digest of the whole graph and the `graph_version` it was made for.
    digest: std::sync::Mutex<Option<(u64, String)>>,
    /// Provisional (#513, ADR 0034 section 12): what the overview derives from the graph of `graph_version` (the hierarchy index and the
    /// results of the layout phase), shared by the lens views; replaced when the graph changes, kept across a content-only revision.
    derived: std::sync::Mutex<(u64, Arc<crate::overview::RevisionDerived>)>,
}

impl Source {
    /// Opens a source on a graph: a request `{"graph": {...}}` (the graph as `import` takes it). Answers the source and
    /// what it holds (`{ok, sourceRevision: 1, nodes, edges}`).
    pub fn open(request: &str) -> Result<(Source, Value), String> {
        Self::open_with(request, None)
    }

    /// Provisional (#905): opens a source on the source graph of a binary snapshot record (`bytes`, as `{"op": "load", "bytes": true}`
    /// reads it) instead of a graph in the request (`{"id"?, "lenses"?, ...}`). A record made lean, or a compact or partial one, has
    /// no whole source graph and is refused by name. The source holds that graph alone: the record's drawing and content are not taken.
    ///
    /// `cap` is the store's limit in bytes: a record longer than it is refused (`tooLarge`) before anything is decoded, and the loading
    /// session holds the cap, so a file whose counts claim more than it is refused before its columns are decoded.
    pub fn open_record(
        request: &str,
        bytes: &[u8],
        cap: Option<u64>,
    ) -> Result<(Source, Value), String> {
        if let Some(cap) = cap.filter(|cap| bytes.len() as u64 > *cap) {
            return Err(format!(
                "tooLarge: the record has {} bytes, the store's limit is {cap}",
                bytes.len()
            ));
        }
        Self::open_with(request, Some((bytes, cap)))
    }

    fn open_with(
        request: &str,
        record: Option<(&[u8], Option<u64>)>,
    ) -> Result<(Source, Value), String> {
        #[derive(serde::Deserialize)]
        struct Open<'a> {
            #[serde(borrow)]
            graph: Option<&'a serde_json::value::RawValue>,
            id: Option<String>,
            #[serde(rename = "sharedStaging")]
            shared_staging: Option<bool>,
            #[serde(borrow)]
            lenses: Option<&'a serde_json::value::RawValue>,
            /// The revision and origin of a source restored from a full snapshot (#430); a fresh source has none.
            revision: Option<u64>,
            origin: Option<String>,
        }
        let open: Open = serde_json::from_str(request).map_err(|e| e.to_string())?;
        if record.is_some() && open.graph.is_some() {
            return Err("openSource takes `graph` or a record (`bytes`), not both".into());
        }
        if record.is_none() && open.graph.is_none() {
            return Err("openSource needs `graph`".into());
        }
        if open.id.as_ref().is_some_and(|id| id.is_empty()) {
            return Err("openSource `id` must not be empty".into());
        }
        let mut owner = EngineSession::new();
        let mode = owner.run(&json!({"op": "layoutMode", "mode": "onDemand"}).to_string());
        debug_assert!(mode.contains("\"ok\":true"));
        // The graph is read into its type in one pass by the session (not through a value of the whole request).
        let mut record_lens = crate::lens_state::Texts::default();
        let answer: Value = match (record, open.graph) {
            (Some((bytes, cap)), _) => {
                let mut loader = EngineSession::new();
                loader.set_max_bytes(cap);
                let (loaded, _) = loader.run_framed(
                    &json!({"op": "load", "bytes": true, "scene": false}).to_string(),
                    bytes,
                );
                let loaded: Value = serde_json::from_str(&loaded).map_err(|e| e.to_string())?;
                if loaded["ok"].as_bool() != Some(true) {
                    let error = loaded["error"].as_str().unwrap_or("The record was refused");
                    return Err(match loaded["reason"].as_str() {
                        Some(reason) => format!("{error}: {reason}"),
                        None => error.to_string(),
                    });
                }
                let shared = loader.snapshot_source_graph()?;
                record_lens = loader.take_record_lens();
                // The loader goes first, so that the graph is taken over when nothing else holds it.
                drop(loader);
                let graph = Arc::try_unwrap(shared).unwrap_or_else(|shared| (*shared).clone());
                let import =
                    r#"{"op":"import","bytes":true,"limit":1,"layout":"defer","scene":false}"#;
                serde_json::from_str(&owner.run_import_of(import, graph))
                    .map_err(|e| e.to_string())?
            }
            (None, graph) => {
                let import = format!(
                    "{{\"op\":\"import\",\"limit\":1,\"layout\":\"defer\",\"scene\":false,\"graph\":{}}}",
                    graph.expect("checked above").get()
                );
                serde_json::from_str(&owner.run(&import)).map_err(|e| e.to_string())?
            }
        };
        if answer["ok"].as_bool() != Some(true) {
            return Err(answer["error"]
                .as_str()
                .unwrap_or("Import failed")
                .to_string());
        }
        owner.forget_pending_changes();
        owner.warm_reads();
        owner.record_staging();
        let mut source = Source {
            id: open.id,
            owner,
            revision: open.revision.filter(|r| *r >= 1).unwrap_or(1),
            tiny: None,
            history: Default::default(),
            history_bytes: 0,
            graph_version: 1,
            shared_staging: open.shared_staging.unwrap_or(true),
            staging_keep_nodes: STAGING_KEEP_NODES,
            selections: Default::default(),
            lenses: Default::default(),
            node_ids: None,
            places: Default::default(),
            origin: String::new(),
            digest: Default::default(),
            derived: Default::default(),
        };
        source.refresh_tiny(true);
        source.origin = match open.origin {
            Some(origin) => origin,
            None => source.digest(),
        };
        // Provisional (#910): the lens state of a record (the request's own lenses go over it, by name).
        let stored = record_lens.0.is_some() || !record_lens.1.is_empty();
        if let Some(text) = &record_lens.0 {
            let lenses: Box<serde_json::value::RawValue> =
                serde_json::from_slice(text).map_err(|e| e.to_string())?;
            source.set_lenses_text(&lenses)?;
        }
        if let Some(lenses) = open.lenses.filter(|l| l.get() != "null") {
            source.set_lenses_text(lenses)?;
        }
        let mut answer = source.describe();
        if stored {
            answer["record"] = crate::lens_state::summary(record_lens.0.as_deref(), &record_lens.1);
        }
        source.places = record_lens.1;
        Ok((source, answer))
    }

    /// Provisional (#910): `{op: "lensPlaces", lens?}`: without `lens`, the overviews the source's record held (`{ok, overviews:
    /// {lens: places}}`); with it, `{ok, lens, start}` where `start` is what an `overview` request takes as `start`, for the next
    /// revision. The places are those of the record, whatever the source's revision is now.
    pub(crate) fn lens_places(&self, request: &str) -> String {
        let lens = crate::protocol::peek_field(request, "lens");
        let places = &self.places;
        let answered = match (places.is_empty(), lens.as_ref().and_then(Value::as_str)) {
            (true, _) => Err("The source was not opened from a record with overviews".to_string()),
            (false, None) => Ok(json!({"ok": true,
                "overviews": crate::lens_state::summary(None, places)["overviews"]})
            .to_string()),
            (false, Some(lens)) => crate::lens_state::start_text(places, lens)
                .map(|start| format!("{{\"ok\":true,\"lens\":{},\"start\":{start}}}", json!(lens))),
        };
        answered.unwrap_or_else(|error| json!({"ok": false, "error": error}).to_string())
    }

    /// The source revision: 1 at open, plus one per successful write.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    fn snapshot(&self) -> &Snapshot {
        self.owner
            .snapshot_ref()
            .expect("a source always holds its snapshot")
    }

    /// The whole graph, shared (the views select from this very object).
    fn graph(&self) -> Arc<Graph> {
        match self.snapshot().whole_arc() {
            Some(arc) => arc.clone(),
            None => self.tiny.clone().expect("a tiny graph is kept"),
        }
    }

    /// Keeps the shared object of a graph the writer holds unshared (fewer than two nodes), made again only when the graph changed.
    fn refresh_tiny(&mut self, changed: bool) {
        self.tiny = match self.snapshot().whole_arc() {
            Some(_) => None,
            None if changed || self.tiny.is_none() => {
                Some(Arc::new(self.snapshot().whole_graph().clone()))
            }
            None => self.tiny.take(),
        };
    }

    fn omitted(&self) -> usize {
        self.snapshot().omitted_unresolved_edges
    }

    fn describe(&self) -> Value {
        let graph = self.snapshot().whole_graph();
        let mut answer = json!({"ok": true, "sourceRevision": self.revision, "nodes": graph.nodes.len(),
            "edges": graph.edges.len()});
        if let Some(id) = &self.id {
            answer["sourceId"] = json!(id);
        }
        answer
    }

    /// The host's name for the data set, if it gave one.
    pub fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    /// The source's weight in heap bytes (graph, content, query structures, once for all its views).
    pub fn heap_estimate(&self) -> usize {
        self.owner.heap_estimate()
            + self.history_bytes
            + self.staging_bytes()
            + self.lenses.values().map(|l| l.heap_bytes()).sum::<usize>()
            + self.node_ids.as_ref().map_or(0, |(_, t)| t.heap_bytes())
            + crate::lens_state::heap_bytes(&self.places)
            + self.derived().heap_bytes()
    }

    /// Provisional (#513): what the overview derives from the source's current graph (made when asked, replaced when the graph changed).
    pub(crate) fn derived(&self) -> Arc<crate::overview::RevisionDerived> {
        let mut kept = self
            .derived
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if kept.0 != self.graph_version {
            let old = std::mem::take(&mut kept.1);
            let next = self.carried(kept.0, old);
            *kept = (self.graph_version, next);
        }
        kept.1.clone()
    }

    /// Provisional (#531): the derived data of the current graph made from `old`, the data of `from_version`, by the patches written since
    /// (the hierarchy index of the patch kinds that can be derived exactly, see `overview::carry`); empty when the patches are not all known.
    fn carried(
        &self,
        from_version: u64,
        old: Arc<crate::overview::RevisionDerived>,
    ) -> Arc<crate::overview::RevisionDerived> {
        let known = old.index_stats().0 > 0;
        let from = self
            .history
            .iter()
            .filter(|w| w.graph_version <= from_version)
            .map(|w| w.revision)
            .max()
            .or_else(|| self.history.front().map(|w| w.revision.saturating_sub(1)));
        let (true, Some(from)) = (known, from) else {
            return Arc::default();
        };
        let Ok(written) = self.patches_since(from) else {
            return Arc::default();
        };
        // The writes must be exactly the changes from `from_version` to now.
        let mut expect = from_version;
        let consecutive = written.iter().all(|w| {
            expect += 1;
            w.graph_version == expect
        }) && expect == self.graph_version;
        let patches: Option<Vec<arqlet_model::GraphPatch>> = written
            .iter()
            .map(|w| serde_json::from_value(w.patch.clone()).ok())
            .collect();
        match patches {
            Some(patches) if consecutive && !patches.is_empty() => {
                crate::overview::carry(old, &self.graph(), &patches)
            }
            _ => Arc::default(),
        }
    }

    /// Provisional (#554): drops what the overview derived from the current graph (a lens view that is still running keeps its own
    /// `Arc` until it is done); the next overview derives it again.
    pub(crate) fn release_derived(&self) {
        let mut kept = self
            .derived
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        kept.1 = Arc::default();
    }

    /// Whether `op` is a write the source takes.
    pub fn is_write(input: &str) -> bool {
        matches!(
            crate::protocol::peek_field(input, "op")
                .as_ref()
                .and_then(Value::as_str),
            Some("patch" | "payload" | "change" | "diff" | "queryWrite" | "lenses")
        )
    }

    /// A write to the source: `patch`, `payload`, `change` or `diff` (a `diff` that does not `apply` only reads and publishes
    /// no revision). Answers what the session answers, plus `sourceRevision` and `graphChanged`. A refused write changes
    /// nothing. The views on the old revision catch up on their next request.
    pub fn write(&mut self, input: &str) -> String {
        let op = crate::protocol::peek_field(input, "op")
            .as_ref()
            .and_then(Value::as_str)
            .map(str::to_string);
        if op.as_deref() == Some("lenses") {
            // Provisional (#430): the registry changes no revision and no graph; a view keeps the lens it was opened with.
            return match serde_json::from_str::<Value>(input)
                .map_err(|e| e.to_string())
                .and_then(|v| self.set_lenses(v.get("lenses").unwrap_or(&Value::Null)))
            {
                Ok(answer) => answer.to_string(),
                Err(error) => json!({"ok": false, "error": error}).to_string(),
            };
        }
        // Provisional (#886): the marks since a sequence are a read of the source's own log.
        if op.as_deref() == Some("changesSince") {
            let v: Value = serde_json::from_str(input).unwrap_or_default();
            if v["marks"].as_bool() == Some(true) {
                let Some(since) = v["sequence"].as_u64() else {
                    return json!({"ok": false, "error": "Missing sequence"}).to_string();
                };
                let mut answer = self.owner.marks_since(since);
                answer["sourceRevision"] = json!(self.revision);
                return answer.to_string();
            }
        }
        if !matches!(
            op.as_deref(),
            Some("patch" | "payload" | "change" | "diff" | "queryWrite")
        ) {
            return json!({"ok": false, "error": "A source takes patch, payload, change, diff, queryWrite and lenses; views take the rest"})
                .to_string();
        }
        // The writer's own counters are hidden: a host's expected values of a drawing mean nothing to the source. The source's
        // optimistic check is its revision.
        for field in ["expectedRevision", "expectedLayoutVersion"] {
            if crate::protocol::peek_field(input, field).is_some_and(|v| !v.is_null()) {
                return json!({"ok": false, "sourceRevision": self.revision,
                    "error": format!("{field} does not apply to a source write: use expectedSourceRevision")})
                .to_string();
            }
        }
        if let Some(expected) =
            crate::protocol::peek_field(input, "expectedSourceRevision").filter(|v| !v.is_null())
        {
            if expected.as_u64() != Some(self.revision) {
                return json!({"ok": false, "stale": true, "sourceRevision": self.revision,
                    "error": format!("Stale source write: expected source revision {expected}, the source is at {}", self.revision)})
                .to_string();
            }
        }
        let before = self.snapshot().whole_arc().cloned();
        let sequence = self.owner.log_sequence();
        self.owner.take_staged();
        let answer = self.owner.run(input);
        let mut value: Value = match serde_json::from_str(&answer) {
            Ok(v) => v,
            Err(e) => return json!({"ok": false, "error": e.to_string()}).to_string(),
        };
        if value["ok"].as_bool() != Some(true) {
            return answer;
        }
        let applies = !matches!(op.as_deref(), Some("diff" | "queryWrite"))
            || value
                .get("applied")
                .and_then(Value::as_bool)
                .unwrap_or_else(|| {
                    serde_json::from_str::<Value>(input)
                        .ok()
                        .and_then(|v| v["apply"].as_bool())
                        .unwrap_or(false)
                });
        let after = self.snapshot().whole_arc().cloned();
        // A graph the writer holds unshared has no object to compare: a payload leaves it, a patch (also inside a change) or an
        // applied diff changes it.
        let unshared_changed = match op.as_deref() {
            Some("payload") => false,
            Some("queryWrite") => value["change"].get("patch").is_some(),
            Some("change") => {
                crate::protocol::peek_field(input, "patch").is_some_and(|v| !v.is_null())
            }
            _ => true,
        };
        let graph_changed = match (&before, &after) {
            (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
            (None, None) => unshared_changed,
            _ => true,
        };
        if applies {
            self.revision += 1;
            // The writer never draws: its pending record would only grow with every write.
            self.owner.forget_pending_changes();
            self.refresh_tiny(graph_changed);
            self.owner.warm_reads();
            if graph_changed {
                self.graph_version += 1;
            }
            let mut staged = self.owner.take_staged();
            // One patch staged, for a write that changed the graph by exactly that one.
            let staged = (staged.len() == 1 && graph_changed && self.shared_staging)
                .then(|| staged.remove(0));
            self.record_write(sequence, graph_changed, staged);
        }
        // A deferred layout is not the source's business: its view is empty. The writer's own answer carries its state; the
        // source's is the revision.
        if let Some(map) = value.as_object_mut() {
            map.remove("scene");
            map.insert("sourceRevision".into(), json!(self.revision));
            map.insert("graphChanged".into(), json!(applies && graph_changed));
        }
        value.to_string()
    }

    /// Keeps what the write that just published `self.revision` changed (the one group it logged).
    fn record_write(
        &mut self,
        sequence: u64,
        graph_changed: bool,
        staged: Option<Arc<crate::patch::Staged>>,
    ) {
        let patch = if graph_changed {
            let since = self.owner.changes_since(sequence);
            match since.get("changes").and_then(Value::as_array) {
                Some(groups) if groups.len() == 1 => groups[0].get("patch").cloned(),
                _ => None,
            }
        } else {
            None
        };
        let bytes = patch.as_ref().map_or(0, crate::memory::value);
        // A patch that large is not kept twice: the entry stays (the revisions stay consecutive), without its patch.
        let patch = patch.filter(|_| bytes <= HISTORY_BYTES);
        let bytes = if patch.is_some() { bytes } else { 0 };
        self.history.push_back(Written {
            revision: self.revision,
            graph_changed,
            patch,
            bytes,
            graph_version: self.graph_version,
            staged: staged.filter(|_| bytes > 0 || !graph_changed),
            staged_bytes: 0,
        });
        self.history_bytes += bytes;
        self.keep_stagings();
        while self.history.len() > HISTORY_REVISIONS
            || (self.history_bytes > HISTORY_BYTES && self.history.len() > 1)
        {
            if let Some(old) = self.history.pop_front() {
                self.history_bytes -= old.bytes;
            }
        }
    }

    /// Keeps the stagings of the newest write and of as many older ones as [`STAGING_KEEP_NODES`] allows; lets go of the rest.
    fn keep_stagings(&mut self) {
        let mut kept = 0usize;
        let mut cut = false;
        let live = self.graph_version;
        for written in self.history.iter_mut().rev() {
            let Some(staged) = written.staged.as_ref() else {
                continue;
            };
            if written.graph_version == live {
                // The live graph: nothing beside the source's own.
                continue;
            }
            // Conservative: all of `whole`'s nodes count, though some are shared with the live revision (edges are not counted
            // here: they weigh in the byte bound).
            kept += staged
                .whole
                .as_ref()
                .map_or(staged.source.nodes.len(), |w| w.nodes().len());
            if cut || kept > self.staging_keep_nodes {
                cut = true;
                written.staged = None;
                written.staged_bytes = 0;
            } else if written.staged_bytes == 0 {
                written.staged_bytes = crate::memory::graph(&staged.source)
                    + staged
                        .whole
                        .as_ref()
                        .map_or(0, |w| crate::memory::source_graph(w));
            }
        }
    }

    /// The bytes the kept stagings of the older writes weigh beside the source's graph.
    fn staging_bytes(&self) -> usize {
        self.history.iter().map(|w| w.staged_bytes).sum()
    }

    /// Provisional (#366): the patches of the revisions after `from`, in order, up to the source's revision; those of writes that
    /// changed no graph are left out. `Err` says why they are not all known (the log has been cut, a write was not logged).
    pub(crate) fn patches_since(&self, from: u64) -> Result<Vec<WrittenPatch<'_>>, String> {
        if from >= self.revision {
            return Ok(Vec::new());
        }
        let Some(first) = self.history.front() else {
            return Err("the source keeps no history of its writes".into());
        };
        if first.revision > from + 1 {
            return Err(format!(
                "the source no longer holds the writes after revision {from} (it keeps the last {HISTORY_REVISIONS}, or {} MiB)",
                HISTORY_BYTES >> 20
            ));
        }
        let mut patches = Vec::new();
        for written in self.history.iter().filter(|w| w.revision > from) {
            if !written.graph_changed {
                continue;
            }
            match &written.patch {
                Some(patch) => patches.push(WrittenPatch {
                    patch,
                    staged: written.staged.as_ref(),
                    graph_version: written.graph_version,
                }),
                None => {
                    return Err(format!(
                        "the patch of revision {} is not kept (the change log dropped it)",
                        written.revision
                    ))
                }
            }
        }
        Ok(patches)
    }

    /// Takes over what a view built that the source's cache lacks (row maps, property indexes), so that the next view shares it.
    pub(crate) fn adopt(&mut self, cache: &QueryCache) {
        self.owner.adopt_reads(cache);
    }

    /// Provisional (#366, #402): whether `input` is a read the source answers itself, without a view: a `query` over the whole
    /// graph and its content (no view limit, no `shownAs`), or `neighbourhood`, `details` and `find` on the whole graph
    /// ([`SOURCE_READ_STEPS`], `source_answer`).
    pub fn is_read(input: &str) -> bool {
        matches!(
            crate::protocol::peek_field(input, "op")
                .as_ref()
                .and_then(Value::as_str),
            Some("query" | "neighbourhood" | "details" | "find")
        )
    }

    /// Whether `input` is a `query` (which a view that is behind hands to the source under `layoutOn: "draw"`).
    pub fn is_query(input: &str) -> bool {
        crate::protocol::peek_field(input, "op")
            .as_ref()
            .and_then(Value::as_str)
            == Some("query")
    }

    /// Provisional (#402, #443): the request as the owner session runs it, and the cap when `maxSteps` was lowered to it.
    /// `neighbourhood`, `details` and `find` get the work budget of a source read when they name none (`default_steps`), and
    /// never more than [`SOURCE_READ_STEPS_MAX`]: a read on a graph of a million nodes cannot run unbounded. A `find` with
    /// `key` and no `maxSteps` keeps none only when the property index answers it (`key_index`, see
    /// `EngineSession::key_index_applies`): the index is a lookup where a budget would make the search a scan. Otherwise such
    /// a find is budgeted like the others. A `query` has its own limits.
    fn owner_request(
        input: &str,
        key_index: bool,
        default_steps: u64,
    ) -> (std::borrow::Cow<'_, str>, Option<u64>) {
        use std::borrow::Cow;
        let op = crate::protocol::peek_field(input, "op");
        if !matches!(
            op.as_ref().and_then(Value::as_str),
            Some("neighbourhood" | "details" | "find")
        ) {
            return (Cow::Borrowed(input), None);
        }
        let Ok(Value::Object(mut v)) = serde_json::from_str::<Value>(input) else {
            return (Cow::Borrowed(input), None);
        };
        let mut capped = None;
        match v.get("maxSteps") {
            None | Some(Value::Null) => {
                let by_index = op.as_ref().and_then(Value::as_str) == Some("find")
                    && key_index
                    && v.get("key").is_some_and(|k| !k.is_null());
                if by_index {
                    return (Cow::Borrowed(input), None);
                }
                v.insert("maxSteps".into(), json!(default_steps));
            }
            Some(n) if n.as_u64().is_some_and(|n| n > SOURCE_READ_STEPS_MAX) => {
                v.insert("maxSteps".into(), json!(SOURCE_READ_STEPS_MAX));
                capped = Some(SOURCE_READ_STEPS_MAX);
            }
            Some(_) => return (Cow::Borrowed(input), None),
        }
        (Cow::Owned(Value::Object(v).to_string()), capped)
    }

    /// Provisional (#402): the owner session's answer to a `neighbourhood`, `details` or `find` as a source gives it: the fields
    /// that describe a drawing (a view's selection and its boxes and routes) are left out, because a source draws nothing:
    /// `shownAs`, `bounds`, `collapsed` and `route` of a node or edge, the drawn line `route` of `details`, `visible` and
    /// `distance` of `neighbourhood`, and the `laidOut` and `layoutState` of the owner's own empty drawing.
    fn source_answer(answer: String, op: &str) -> String {
        let Ok(Value::Object(mut v)) = serde_json::from_str::<Value>(&answer) else {
            return answer;
        };
        if v.get("ok") != Some(&json!(true)) {
            return answer;
        }
        let strip = |o: &mut Value, fields: &[&str]| {
            if let Some(o) = o.as_object_mut() {
                for f in fields {
                    o.remove(*f);
                }
            }
        };
        // What the owner session adds when its empty drawing is made on the first read is a drawing's state too.
        v.remove("laidOut");
        v.remove("layoutState");
        match op {
            "neighbourhood" => {
                v.remove("visible");
                v.remove("distance");
            }
            "details" => {
                v.remove("route");
                if let Some(n) = v.get_mut("node") {
                    strip(n, &["shownAs", "bounds", "collapsed"]);
                }
                if let Some(e) = v.get_mut("edge") {
                    strip(e, &["route"]);
                }
            }
            _ => {
                if let Some(Value::Array(matches)) = v.get_mut("matches") {
                    for m in matches {
                        strip(m, &["shownAs"]);
                    }
                }
            }
        }
        Value::Object(v).to_string()
    }

    fn answered_by_source(&self, input: &str, answer: String, capped: Option<u64>) -> String {
        let op = crate::protocol::peek_field(input, "op");
        let answer = match op.as_ref().and_then(Value::as_str) {
            Some(op @ ("neighbourhood" | "details" | "find")) => Self::source_answer(answer, op),
            _ => answer,
        };
        let answer = match capped {
            Some(cap) => with_field(answer, "maxStepsCapped", &cap.to_string()),
            None => answer,
        };
        with_field(answer, "sourceRevision", &self.revision.to_string())
    }

    /// Provisional (#443): the request the owner session runs for `input` (see `owner_request`), and the cap if it was lowered.
    fn request_for<'a>(&self, input: &'a str) -> (std::borrow::Cow<'a, str>, Option<u64>) {
        Self::owner_request(input, self.owner.key_index_applies(), SOURCE_READ_STEPS)
    }

    /// Provisional (#366): a read of the source with it held shared, any number at once; the text `read` gives. `None` when the
    /// query store lacks a structure the read needs (the caller then calls `read`).
    pub fn read_shared(&self, input: &str) -> Option<String> {
        if !Self::is_read(input) {
            return None;
        }
        let (request, capped) = self.request_for(input);
        let answer = self.owner.run_shared(&request)?;
        Some(self.answered_by_source(input, answer, capped))
    }

    /// Provisional (#408): builds what `read_shared` of this request finds missing (see `EngineSession::prepare_read`), so that
    /// the source is held exclusively for the builds and not for the read.
    pub fn prepare_read(&mut self, input: &str) {
        if Self::is_read(input) {
            let (request, _) = self.request_for(input);
            self.owner.prepare_read(&request);
        }
    }

    /// Provisional (#366, #402): a read on the whole graph, answered by the source (no view is opened or drawn): `query`,
    /// `neighbourhood`, `details`, `find`. Answers as JSON text with `sourceRevision`; the structures it builds stay for the
    /// next read.
    pub fn read(&mut self, input: &str) -> String {
        if !Self::is_read(input) {
            return json!({"ok": false, "error": "A source answers query, neighbourhood, details and find without a view; the other reads belong to a view"})
                .to_string();
        }
        if let Some(answer) = self.read_shared(input) {
            return answer;
        }
        let (request, capped) = self.request_for(input);
        let answer = self.owner.run(&request);
        self.answered_by_source(input, answer, capped)
    }

    /// The content (shared by every view's reads).
    fn content(&self) -> &crate::content::Content {
        self.owner.content_ref()
    }
}

/// Provisional (#367 serializes it): what makes a view, apart from what it derives. A view built again from it on the same
/// source revision draws what the view drew.
#[derive(Clone, Debug, Default)]
pub struct ViewState {
    /// The view limit the first selection was made with.
    pub limit: u64,
    /// The options patch of the first view (as `import` takes it), if any.
    pub options: Option<Value>,
    /// The edits the view accepted, in order (without `expected*` and `scene`).
    pub edits: Vec<Value>,
    /// The source revision the view was made for.
    pub source_revision: u64,
    /// `layout: "defer"` at open: the view was opened without laying out (and is built again so after a rebuild).
    pub layout_deferred: bool,
    /// The edits a catch-up could not replay on a new graph, with what they were and why: `{op, request, error, from, to}`. They
    /// are no longer part of the view (`edits`), and are kept so that nothing the view lost is lost silently.
    pub dropped: Vec<Value>,
    /// Provisional (#367): the lens the host looks through (`{name}` or a definition, as the host keeps it), part of the
    /// descriptor. The engine does not apply it; `overview` takes its own `lens`.
    pub lens: Option<Value>,
    /// Provisional (#367): the host's selection (any JSON), part of the descriptor.
    pub selection: Option<Value>,
    /// Provisional (#366): how the view catches up after a write (`catchUp`); part of the descriptor when not the default.
    pub catch_up: CatchUp,
    /// Provisional (#366): when the view lays out after a write (`layoutOn`); part of the descriptor when not the default.
    pub layout_on: LayoutOn,
    /// Provisional (#430): a lens view: the key of the lens definition it was opened with (`lens` is the name).
    pub lens_key: Option<String>,
    /// Provisional (#430): the lens definition of a lens view, copied from the source's registry at its opening.
    pub lens_def: Option<Arc<LensDef>>,
    /// Provisional (#376): the descriptor carries `lens_def` (`lensDef`), so the view does not depend on the source's lens registry.
    pub lens_embedded: bool,
    /// Provisional (#430): the last `overview` request of a lens view (without graph, lens, places or per-answer flags).
    pub overview: Option<Value>,
    /// Provisional (#356): the node a lens view looks at: the last `focus` an `overview` request gave it (`null` clears it). Kept
    /// per view, not as a field of the last request; part of the descriptor.
    pub focus: Option<String>,
    /// Provisional (#356): the cut depth of a lens view: the last `depth` an `overview` request gave it (`null` clears it); the groups
    /// below it fold into their ancestor, as the lens's own `depth` does (the smaller of the two cuts). Part of the descriptor.
    pub depth: Option<u64>,
}

/// One view of a source. Provisional.
pub struct View {
    state: ViewState,
    /// The drawing and the edits on it: an `EngineSession` that holds no graph or content of its own beyond the view's selection.
    session: EngineSession,
    /// The reads' cache: the source's structures by reference, plus this view's own structure and view data.
    cache: QueryCache,
    /// The source's `graph_version` the drawing was made from (to tell a write that changed the graph from one that did not).
    graph_id: u64,
    /// Whether the cache holds something the source's lacks (set by a read that built it).
    adoptable: bool,
    /// The `viewKey` of the descriptor as it is (kept up to date by every change of the state).
    key: String,
    /// Provisional (#366): the revisions the drawing was patched to since it was drawn.
    patched: u32,
    /// Provisional (#366): the measure of the drawing the last catch-up by patch took (so that the next one does not measure it
    /// again); unknown (`None`) after a redraw and after an edit.
    mark: Option<crate::patch::QualityMark>,
    /// Provisional (#430): what a lens view holds beside its state (`lens_key` is set); `None` for a layered view.
    lens: Option<LensDrawing>,
}

/// Provisional (#368, #425): the edits as the descriptor lists them, reduced to the state they reach, so that the same state
/// reached by different edits has one descriptor and one `viewKey` (the history in `ViewState::edits` stays as it was made).
/// Opened again from the descriptor, the view replays the reduced list.
///
/// Which edits commute, from what the operations do (`toggle_container`, `set_direction`, `relayout_collapsed` in `lib.rs`):
///
/// - `toggle` of x and `toggle` of y: they commute when neither contains the other, and when the drawing a toggle makes depends
///   on the state alone (`toggles_commute`: no `visibleNodeBudget`, `localToggle` or `localToggleAuto`; with them an expanding
///   toggle continues the earlier drawing, so the order is part of the picture). A toggle flips x's membership in the collapsed
///   set, and a toggle of y inside x is accepted only while x is visible (open), so the pair x, y does not commute (y then x
///   replays; x then y is refused). Two toggles of the same node cancel.
/// - `direction` of container c and `direction` of container c': commute when c differs (the root, no `nodeId`, is a
///   container of its own): each lays the view out again from the source graph. Of the same container the last one wins.
/// - `toggle` and `direction` do not commute: a toggle may continue the drawing the direction made, a direction lays out
///   again, and `a_view_rebuilt_from_its_descriptor_answers_like_the_original` (toggle, direction, reveal, toggle) failed with
///   the first two swapped. Toggles do not commute either when the list holds a `configure`, `filter`, `reveal` or `restore`.
/// - Every other edit (`strategy`, `routing`, `move`, `reveal`, `filter`, `configure`, `port`, `settle`, `pin`, `restore`,
///   `shape`, `measure`, `refine`, `refineProgressive`, a toggle or direction with a field besides `op`, `nodeId` and
///   `direction`) is a barrier: it reads or changes what the toggles and directions act on, so nothing moves across it.
///
/// So the edits are cut into runs of the same kind (a barrier, a toggle or a direction ends a run). A run of directions is
/// reduced to the last one per container, in the order of the container's id (the root first). A run of toggles, when they
/// commute and no two toggled nodes are in the same branch of the hierarchy, to the nodes toggled an odd number of times in
/// the order of their ids; otherwise (also when a toggled node is unknown to the view's graph, such as a community or a rest
/// container) the toggles stay in their order with only an adjacent pair of the same node cancelled. `parents` tells the
/// parent of a node of the view's graph (`None` for a node that is not there).
fn normalized_edits(
    edits: &[Value],
    toggles_commute: bool,
    parents: &dyn Fn(&str) -> Option<Option<String>>,
) -> Vec<Value> {
    // `configure` can change the options a toggle ran under, and `filter`, `reveal` and `restore` the selection the rule
    // estimates from (and a `reveal` leaves a partial container that a toggle then shows whole): with any of them in the
    // list the toggles keep their order, as the final state cannot tell what each toggle ran under.
    let toggles_commute = toggles_commute
        && !edits.iter().any(|e| {
            matches!(
                e["op"].as_str(),
                Some("configure" | "filter" | "reveal" | "restore")
            )
        });
    let mut out: Vec<Value> = Vec::with_capacity(edits.len());
    let mut run: Vec<&Value> = Vec::new();
    for edit in edits {
        let kind = plain_kind(edit);
        if kind.is_none() || run.last().is_some_and(|last| plain_kind(last) != kind) {
            flush_run(&mut run, &mut out, toggles_commute, parents);
        }
        if kind.is_some() {
            run.push(edit);
        } else {
            out.push(edit.clone());
        }
    }
    flush_run(&mut run, &mut out, toggles_commute, parents);
    out
}

/// `Some(op)` for a `toggle` or `direction` with no field besides those it takes (the edits that can move), else `None`.
fn plain_kind(edit: &Value) -> Option<&str> {
    let map = edit.as_object()?;
    let op = edit["op"].as_str()?;
    let plain = match op {
        "toggle" => map.keys().all(|k| k == "op" || k == "nodeId") && edit["nodeId"].is_string(),
        "direction" => {
            map.keys()
                .all(|k| k == "op" || k == "nodeId" || k == "direction")
                && map.get("nodeId").is_none_or(Value::is_string)
        }
        _ => false,
    };
    plain.then_some(op)
}

/// Writes the reduced form of a run of plain edits of one kind to `out`, and empties the run.
fn flush_run(
    run: &mut Vec<&Value>,
    out: &mut Vec<Value>,
    toggles_commute: bool,
    parents: &dyn Fn(&str) -> Option<Option<String>>,
) {
    use std::collections::BTreeMap;
    if run.first().is_some_and(|e| e["op"] == "direction") {
        // The last per container (the root's key is the empty text, which sorts first).
        let mut last: BTreeMap<&str, &Value> = BTreeMap::new();
        for edit in run.iter() {
            last.insert(edit["nodeId"].as_str().unwrap_or(""), edit);
        }
        out.extend(last.values().map(|e| (*e).clone()));
    } else if !run.is_empty() {
        let toggles: Vec<&str> = run
            .iter()
            .map(|e| e["nodeId"].as_str().unwrap_or_default())
            .collect();
        let mut parity: BTreeMap<&str, bool> = BTreeMap::new();
        for id in &toggles {
            let odd = parity.entry(id).or_insert(false);
            *odd = !*odd;
        }
        let order: Vec<&str> = if toggles_commute && unrelated(parity.keys().copied(), parents) {
            parity
                .iter()
                .filter(|(_, odd)| **odd)
                .map(|(id, _)| *id)
                .collect()
        } else {
            let mut kept: Vec<&str> = Vec::new();
            for id in toggles {
                if kept.last() == Some(&id) {
                    kept.pop();
                } else {
                    kept.push(id);
                }
            }
            kept
        };
        out.extend(
            order
                .into_iter()
                .map(|id| json!({"op": "toggle", "nodeId": id})),
        );
    }
    run.clear();
}

/// Whether no node of `ids` contains another, and all are nodes of the view's graph.
fn unrelated<'a>(
    ids: impl Iterator<Item = &'a str>,
    parents: &dyn Fn(&str) -> Option<Option<String>>,
) -> bool {
    let ids: Vec<&str> = ids.collect();
    let set: std::collections::HashSet<&str> = ids.iter().copied().collect();
    if ids.len() < 2 {
        // One node cannot contain another; it need not even be known.
        return true;
    }
    for id in &ids {
        let Some(mut at) = parents(id) else {
            return false;
        };
        // The ancestors; a chain longer than the set of toggled nodes plus the graph's depth cannot be told apart from a cycle,
        // so the walk is bounded.
        let mut steps = 0usize;
        while let Some(parent) = at {
            if set.contains(parent.as_str()) {
                return false;
            }
            steps += 1;
            match parents(&parent) {
                Some(next) if steps < 100_000 => at = next,
                _ => return false,
            }
        }
    }
    true
}

/// The version of the descriptor's form.
const DESCRIPTOR_VERSION: u64 = 1;

/// A value with the keys of every object in sorted order and one spelling per number (so its text does not depend on how it
/// was built).
pub fn canonical(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let sorted: std::collections::BTreeMap<&String, Value> =
                map.iter().map(|(k, v)| (k, canonical(v))).collect();
            Value::Object(sorted.into_iter().map(|(k, v)| (k.clone(), v)).collect())
        }
        Value::Array(items) => Value::Array(items.iter().map(canonical).collect()),
        // One spelling per number: `-0.0` and `0.0` are 0, a float with an integral value (below 2^53) is that integer.
        Value::Number(n) if n.is_f64() => match n.as_f64() {
            Some(f) if f == 0.0 => json!(0),
            Some(f) if f.fract() == 0.0 && f.abs() < 9_007_199_254_740_992.0 => json!(f as i64),
            _ => value.clone(),
        },
        other => other.clone(),
    }
}

/// The content address of a canonical descriptor: 16 hexadecimal digits of the project's 64-bit hash (`u64`, wrapping, fixed
/// byte order: the same on every platform) of its text.
pub fn view_key(descriptor: &Value) -> String {
    format!(
        "{:016x}",
        arqlet_model::ids::hash_id(&canonical(descriptor).to_string())
    )
}

fn with_field(mut answer: String, name: &str, value: &str) -> String {
    if answer.ends_with('}') && answer.len() > 2 {
        answer.pop();
        answer.push_str(&format!(",\"{name}\":{value}}}"));
    }
    answer
}

impl View {
    /// Opens a view of `source`: `{"limit": n, "options"?: {...}}` as `import` takes them. Answers as an `import` does, plus
    /// `sourceRevision` and `viewKey`.
    pub fn open(source: &Source, request: &Value) -> Result<(View, Value), String> {
        if request.get("lens").is_some_and(Value::is_string) {
            return Self::open_lens(source, request).map_err(|a| {
                a["error"]
                    .as_str()
                    .unwrap_or("The lens view is refused")
                    .to_string()
            });
        }
        let limit = request["limit"].as_u64().ok_or("Missing limit")?;
        let options = request.get("options").filter(|o| !o.is_null()).cloned();
        let with_scene = request["scene"].as_bool() != Some(false);
        let defer = match request.get("layout") {
            None | Some(Value::Null) => false,
            Some(Value::String(l)) if l == "defer" => true,
            Some(Value::String(l)) if l == "now" => false,
            Some(_) => return Err("layout must be \"defer\" or \"now\"".into()),
        };
        let catch_up = match request.get("catchUp").filter(|c| !c.is_null()) {
            Some(value) => CatchUp::parse(value)?,
            None => CatchUp::Redraw,
        };
        let layout_on = match request.get("layoutOn").filter(|c| !c.is_null()) {
            Some(value) => LayoutOn::parse(value)?,
            None => LayoutOn::Request,
        };
        let mut state = ViewState {
            limit,
            options,
            source_revision: source.revision,
            layout_deferred: defer,
            catch_up,
            layout_on,
            ..ViewState::default()
        };
        for (field, slot) in [
            ("lens", &mut state.lens),
            ("selection", &mut state.selection),
        ] {
            *slot = request.get(field).filter(|o| !o.is_null()).cloned();
        }
        Self::start(source, state, with_scene)
    }

    /// Opens a view from what makes it: the state of a descriptor, drawn on the source's graph, its edits replayed in order.
    fn start(
        source: &Source,
        mut state: ViewState,
        with_scene: bool,
    ) -> Result<(View, Value), String> {
        usize::try_from(state.limit).map_err(|e| e.to_string())?;
        let graph = source.graph();
        let (snapshot, initial, id) = Self::draw(
            source,
            &graph,
            state.limit,
            state.options.as_ref(),
            state.layout_deferred,
        )?;
        let replay = !state.edits.is_empty();
        let mut session = EngineSession::new();
        let mut answer = match initial {
            Some(initial) => {
                session.start_view_deferred(snapshot, initial, with_scene && !replay)?
            }
            None => session.start_view(snapshot, with_scene && !replay)?,
        };
        let edits = std::mem::take(&mut state.edits);
        for (n, edit) in edits.iter().enumerate() {
            let mut request = edit.clone();
            if let Some(map) = request.as_object_mut() {
                map.insert("scene".into(), json!(false));
            }
            let done: Value =
                serde_json::from_str(&session.run(&request.to_string())).unwrap_or(Value::Null);
            if done["ok"].as_bool() != Some(true) {
                return Err(format!(
                    "The descriptor's edit {n} (`{}`) is refused: {}",
                    edit["op"].as_str().unwrap_or("?"),
                    done["error"].as_str().unwrap_or("refused")
                ));
            }
        }
        state.edits = edits;
        if replay && with_scene {
            answer = serde_json::from_str(&session.run(r#"{"op":"scene"}"#))
                .map_err(|e| e.to_string())?;
        }
        let cache = Self::cache_for(source, &session);
        answer["sourceRevision"] = json!(source.revision);
        let mut view = View {
            state,
            session,
            cache,
            graph_id: id,
            adoptable: false,
            key: String::new(),
            patched: 0,
            mark: None,
            lens: None,
        };
        view.refresh_key(source);
        answer["viewKey"] = json!(view.key);
        Ok((view, answer))
    }

    /// `open` for a request of the host: `{descriptor}` (the view a descriptor describes, drawn again; a descriptor of an older
    /// source revision answers `stale` with the current one) or the first state (`limit`, `options`). Answers an `Err` as the
    /// answer to give.
    pub fn open_from(source: &Source, request: &Value) -> Result<(View, Value), Value> {
        let failed = |error: String| json!({"ok": false, "error": error});
        if request.get("snapshot").is_some_and(|s| !s.is_null()) {
            return Self::open_snapshot(source, request);
        }
        if request.get("lens").is_some_and(Value::is_string)
            && request.get("descriptor").is_none_or(Value::is_null)
        {
            return Self::open_lens(source, request);
        }
        let Some(descriptor) = request.get("descriptor").filter(|d| !d.is_null()) else {
            return Self::open(source, request).map_err(failed);
        };
        if let Some(field) = [
            "limit",
            "options",
            "layout",
            "lens",
            "lensDef",
            "selection",
            "catchUp",
            "layoutOn",
        ]
        .into_iter()
        // `lensDef: false` means no `lensDef`, as `null` does.
        .find(|f| {
            request
                .get(*f)
                .is_some_and(|x| !x.is_null() && !(*f == "lensDef" && x == &json!(false)))
        }) {
            return Err(failed(format!(
                "`{field}` next to a descriptor: the descriptor holds it, send one or the other"
            )));
        }
        let state = Self::state_of(source, descriptor)?;
        let with_scene = request["scene"].as_bool() != Some(false);
        let (view, answer) = if state.lens_key.is_some() {
            let overview = state.overview.clone();
            Self::start_lens(source, state, overview).map_err(failed)?
        } else {
            Self::start(source, state, with_scene).map_err(failed)?
        };
        if let Some(key) = request.get("viewKey").and_then(Value::as_str) {
            if key != view.key {
                return Err(failed(format!(
                    "The viewKey {key} is not that of the descriptor ({})",
                    view.key
                )));
            }
        }
        Ok((view, answer))
    }

    /// The state a descriptor describes, checked against the source: the source it names, and that its revision is the source's.
    fn state_of(source: &Source, descriptor: &Value) -> Result<ViewState, Value> {
        let failed = |error: String| json!({"ok": false, "error": error});
        let map = descriptor
            .as_object()
            .ok_or_else(|| failed("A descriptor must be an object".into()))?;
        // `focus` and `depth` are fields of a lens descriptor only (its state_of_lens); a layered one refuses them.
        let lens_descriptor = map.get("lensKey").and_then(Value::as_str).is_some()
            && map.get("lens").and_then(Value::as_str).is_some();
        const KNOWN: [&str; 15] = [
            "descriptorVersion",
            "source",
            "sourceRevision",
            "limit",
            "options",
            "layout",
            "lens",
            "selection",
            "edits",
            "dropped",
            "catchUp",
            "layoutOn",
            "lensKey",
            "lensDef",
            "overview",
        ];
        if let Some(extra) = map.keys().find(|k| {
            !KNOWN.contains(&k.as_str())
                && !(lens_descriptor && matches!(k.as_str(), "focus" | "depth"))
        }) {
            return Err(failed(format!("Unknown descriptor field `{extra}`")));
        }
        if map.get("descriptorVersion") != Some(&json!(DESCRIPTOR_VERSION)) {
            return Err(failed(format!(
                "Unsupported descriptor version (this engine reads v {DESCRIPTOR_VERSION})"
            )));
        }
        if map.get("source").and_then(Value::as_str) != source.id() {
            return Err(failed(format!(
                "The descriptor names source {} and this source is {}",
                map.get("source").unwrap_or(&Value::Null),
                source.id().map_or(Value::Null, |i| json!(i))
            )));
        }
        let revision = map
            .get("sourceRevision")
            .and_then(Value::as_u64)
            .ok_or_else(|| failed("A descriptor needs `sourceRevision`".into()))?;
        if revision < source.revision {
            return Err(
                json!({"ok": false, "stale": true, "sourceRevision": source.revision,
                "descriptorRevision": revision,
                "error": format!("Stale descriptor: it is for source revision {revision}, the source is at {}", source.revision)}),
            );
        }
        if revision > source.revision {
            return Err(failed(format!(
                "The descriptor is for source revision {revision}, ahead of the source ({})",
                source.revision
            )));
        }
        // Provisional (#430): a descriptor that names a lens by key describes a lens view.
        if let Some((name, key, definition)) = Self::lens_of_descriptor(source, map)? {
            return Self::state_of_lens(
                map,
                name.as_str().unwrap_or_default(),
                &key,
                definition,
                revision,
            );
        }
        let list = |name: &str| -> Result<Vec<Value>, Value> {
            match map.get(name) {
                None => Ok(Vec::new()),
                Some(Value::Array(items)) => Ok(items.clone()),
                Some(_) => Err(failed(format!("`{name}` must be a list"))),
            }
        };
        let options = map.get("options").filter(|o| !o.is_null()).cloned();
        if let Some(options) = &options {
            crate::options_from_patch(options).map_err(failed)?;
        }
        Ok(ViewState {
            limit: map
                .get("limit")
                .and_then(Value::as_u64)
                .ok_or_else(|| failed("A descriptor needs `limit`".into()))?,
            options,
            edits: list("edits")?,
            source_revision: revision,
            layout_deferred: map.get("layout") == Some(&json!("defer")),
            dropped: list("dropped")?,
            lens: map.get("lens").filter(|o| !o.is_null()).cloned(),
            selection: map.get("selection").filter(|o| !o.is_null()).cloned(),
            catch_up: match map.get("catchUp") {
                None => CatchUp::Redraw,
                Some(value) => CatchUp::parse(value).map_err(failed)?,
            },
            layout_on: match map.get("layoutOn") {
                None => LayoutOn::Request,
                Some(value) => LayoutOn::parse(value).map_err(failed)?,
            },
            lens_key: None,
            lens_def: None,
            lens_embedded: false,
            overview: None,
            focus: None,
            depth: None,
        })
    }

    /// Provisional (#367): the canonical descriptor of this view: what it is, in a form in which equal views give equal bytes
    /// (keys sorted, what equals the defaults left out). Opened again on the same source revision with `openView({descriptor})`
    /// it answers what this view answers.
    pub fn descriptor(&self, source: &Source) -> Value {
        let mut map = serde_json::Map::new();
        map.insert("descriptorVersion".into(), json!(DESCRIPTOR_VERSION));
        if let Some(id) = source.id() {
            map.insert("source".into(), json!(id));
        }
        map.insert("sourceRevision".into(), json!(self.state.source_revision));
        if !self.is_lens_view() {
            map.insert("limit".into(), json!(self.state.limit));
        }
        self.lens_descriptor(&mut map);
        // The options that differ from the defaults: what `LayoutOptions` serializes (it leaves its defaults out).
        if let Some(options) = self
            .state
            .options
            .as_ref()
            .and_then(|o| crate::options_from_patch(o).ok())
            .and_then(|o| serde_json::to_value(o).ok())
            .filter(|o| o.as_object().is_some_and(|m| !m.is_empty()))
        {
            map.insert("options".into(), options);
        }
        if self.state.layout_deferred {
            map.insert("layout".into(), json!("defer"));
        }
        if self.state.catch_up == CatchUp::Patch {
            map.insert("catchUp".into(), json!("patch"));
        }
        match self.state.layout_on {
            LayoutOn::Request => {}
            LayoutOn::Write => {
                map.insert("layoutOn".into(), json!("write"));
            }
            LayoutOn::Draw => {
                map.insert("layoutOn".into(), json!("draw"));
            }
        }
        for (name, value) in [
            ("lens", &self.state.lens),
            ("selection", &self.state.selection),
        ] {
            if let Some(value) = value {
                map.insert(name.into(), value.clone());
            }
        }
        // The parents of the nodes of the view's own graph (its selection), built only when two toggles must be compared.
        let nodes = self
            .session
            .snapshot_ref()
            .map(|snapshot| snapshot.source_graph.as_deref().unwrap_or(&snapshot.graph));
        let by_id: std::cell::OnceCell<std::collections::HashMap<&str, Option<&str>>> =
            std::cell::OnceCell::new();
        let parents = |id: &str| -> Option<Option<String>> {
            let map = by_id.get_or_init(|| {
                nodes
                    .map(|g| {
                        g.nodes
                            .iter()
                            .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
                            .collect()
                    })
                    .unwrap_or_default()
            });
            map.get(id).map(|p| p.map(String::from))
        };
        // A toggle's drawing depends on the state alone unless it may continue the earlier drawing: with a node budget or
        // `localToggle`, or with `localToggleAuto` (the default) in a view the rule can accept: its estimate is a function of
        // the boxes and routes of the new view, which a view's selection bounds (nodes and edges), and it grows with both.
        let toggles_commute = self.session.snapshot_ref().is_some_and(|s| {
            let selection = s.source_graph.as_deref().unwrap_or(&s.graph);
            s.options.visible_node_budget == 0
                && !s.options.local_toggle
                && (!s.options.local_toggle_auto
                    || arqlet_model::detail::local_toggle_rule(
                        selection.nodes.len() as u64,
                        selection.edges.len() as u64,
                    )
                    .estimate_us
                        < arqlet_model::detail::LOCAL_TOGGLE_MIN_US)
        });
        let edits = normalized_edits(&self.state.edits, toggles_commute, &parents);
        for (name, list) in [("edits", &edits), ("dropped", &self.state.dropped)] {
            if !list.is_empty() {
                map.insert(name.into(), Value::Array(list.clone()));
            }
        }
        canonical(&Value::Object(map))
    }

    /// The `viewKey` of the view as it is: the content address of its descriptor.
    pub fn view_key(&self) -> &str {
        &self.key
    }

    fn refresh_key(&mut self, source: &Source) {
        self.key = view_key(&self.descriptor(source));
    }

    /// The first drawing of a view of the source's graph: the selection and layout an import makes, from the shared graph.
    fn draw(
        source: &Source,
        graph: &Arc<Graph>,
        limit: u64,
        options: Option<&Value>,
        defer: bool,
    ) -> Result<(Snapshot, Option<crate::deferred::Initial>, u64), String> {
        let options = match options {
            Some(patch) => crate::options_from_patch(patch)?,
            None => LayoutOptions::default(),
        };
        let id = source.graph_version;
        let select = |g: &Graph, limit: usize| {
            let mut kept = source
                .selections
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            kept.retain(|(graph, _), _| *graph == id);
            kept.entry((id, limit))
                .or_insert_with(|| crate::select_connected(g, limit))
                .clone()
        };
        let prepared = crate::prepare_import_shared(
            graph.clone(),
            &select,
            source.omitted(),
            limit as usize,
            &options,
        )?;
        // The view's whole graph is the source's chunked graph, not the copy `from_arc` made of the shared one.
        let share = |snapshot: &mut Snapshot| {
            if let (Some(own), Some(theirs)) = (
                snapshot.full_graph.as_mut(),
                source
                    .owner
                    .snapshot_ref()
                    .and_then(|s| s.full_graph.as_ref()),
            ) {
                if Arc::ptr_eq(own.flat(), graph) && Arc::ptr_eq(theirs.flat(), graph) {
                    *own = theirs.clone();
                }
            }
        };
        if defer {
            let (mut snapshot, initial) = crate::defer_prepared(prepared, limit as usize);
            share(&mut snapshot);
            return Ok((snapshot, Some(initial), id));
        }
        let (mut snapshot, _) = crate::layout_prepared_keeping(prepared).map_err(|(e, _)| e)?;
        share(&mut snapshot);
        Ok((snapshot, None, id))
    }

    fn cache_for(source: &Source, session: &EngineSession) -> QueryCache {
        match session.snapshot_ref() {
            Some(snapshot) => source.owner.query_cache_ref().share_for(snapshot),
            None => QueryCache::default(),
        }
    }

    /// The view's state.
    pub fn state(&self) -> &ViewState {
        &self.state
    }

    /// The source revision this view is on.
    pub fn source_revision(&self) -> u64 {
        self.state.source_revision
    }

    /// The view's weight in heap bytes: its drawing, its edits and what its cache holds that the source does not.
    pub fn heap_estimate(&self, source: &Source) -> usize {
        if self.is_lens_view() {
            return self.lens_heap(source);
        }
        let graph = source.owner.snapshot_ref().and_then(|s| s.whole_arc());
        let full = source
            .owner
            .snapshot_ref()
            .and_then(|s| s.full_graph.as_ref());
        self.session.heap_estimate_beside(graph, full)
            + self
                .state
                .edits
                .iter()
                .map(|e| e.to_string().len())
                .sum::<usize>()
    }

    /// Whether `run_shared` may answer `input`: a read of the shared structures.
    pub fn is_shared_read(input: &str) -> bool {
        // (#767: the rows and the content of a session are shared reads there; a view answers them from its source, the exclusive way.)
        EngineSession::is_shared_read(input)
            && !matches!(
                crate::protocol::peek_field(input, "op")
                    .as_ref()
                    .and_then(Value::as_str),
                Some("exportRows" | "diffRows" | "content")
            )
    }

    /// Provisional (#368): whether `input` leaves the view as it is (a read, `scene`, `memory`, a `descriptor` that records
    /// nothing). Anything else is an edit (or unknown) and gets a private copy of a shared view first.
    pub fn is_read_only(input: &str) -> bool {
        let Ok(v) = serde_json::from_str::<Value>(input) else {
            return false;
        };
        match v["op"].as_str().unwrap_or_default() {
            "descriptor" => ["lens", "selection"].iter().all(|f| v.get(*f).is_none()),
            "scene" | "memory" => true,
            // Provisional (#886): the marks are a read of the source's log.
            "changesSince" => v["marks"].as_bool() == Some(true),
            op => CACHED_READS.contains(&op),
        }
    }

    /// Provisional (#368): a copy of the view that shares the graph and the read structures and draws nothing again: the
    /// drawing (the snapshot) is cloned, the state is the same. `None` while the first layout is pending (the caller then opens
    /// the view again from its descriptor).
    pub fn fork(&self, source: &Source) -> Option<View> {
        if self.session.layout_is_pending() {
            return None;
        }
        let snapshot = self.session.snapshot_ref()?.clone();
        let mut session = EngineSession::new();
        session.start_view(snapshot, false).ok()?;
        let cache = Self::cache_for(source, &session);
        Some(View {
            state: self.state.clone(),
            session,
            cache,
            graph_id: self.graph_id,
            adoptable: false,
            key: self.key.clone(),
            patched: self.patched,
            mark: None,
            lens: None,
        })
    }

    /// Whether the view must catch up with the source before it answers.
    pub fn is_stale(&self, source: &Source) -> bool {
        self.state.source_revision != source.revision
    }

    /// `run` for a read, with the view and the source held shared: any number run at once. The bytes `run` gives; `None` when `run`
    /// has to change something first (the view is stale, or a structure of the cache is missing): the caller then calls `run`.
    pub fn run_shared(&self, source: &Source, input: &str) -> Option<String> {
        if self.is_stale(source) || !Self::is_shared_read(input) || self.session.layout_is_pending()
        {
            return None;
        }
        let snapshot = self.session.snapshot_ref()?;
        let v: Value = serde_json::from_str(input).ok()?;
        let (content, cache) = (source.content(), &self.cache);
        let answer = match v["op"].as_str()? {
            "neighbourhood" => crate::trace::neighbourhood_shared(snapshot, &v, cache)?,
            "trace" => crate::trace::trace_shared(snapshot, &v, cache)?,
            "details" => crate::details::details_shared(snapshot, &v, content, cache)?,
            "find" => crate::find::find_shared(snapshot, &v, content, cache)?,
            _ => crate::query::query_shared(snapshot, Some(content), cache, &v)?,
        };
        let text = answer
            .unwrap_or_else(|error| json!({"ok": false, "error": error}))
            .to_string();
        Some(with_field(
            text,
            "sourceRevision",
            &source.revision.to_string(),
        ))
    }

    /// Whether the view built something the source's cache lacks (`Source::adopt` takes it, then `adopted` is called).
    pub fn wants_adopt(&self) -> bool {
        self.adoptable
    }

    /// The cache, for `Source::adopt`.
    pub(crate) fn cache(&self) -> &QueryCache {
        &self.cache
    }

    pub(crate) fn adopted(&mut self) {
        self.adoptable = false;
    }

    /// Catches the view up with the source: what was written since the revision the view is on. Answers what it did:
    /// `{from, to, rebuilt, replayed, skipped, dropped, catchUp, reason?, patches?}` (`catchUp`: `"none"`, `"patch"` or `"redraw"`).
    fn catch_up(&mut self, source: &Source) -> Result<Value, String> {
        let from = self.state.source_revision;
        let graph = source.graph();
        let rebuilt = source.graph_version != self.graph_id;
        let mut replayed = 0usize;
        let mut dropped: Vec<Value> = Vec::new();
        let mut path = "none";
        let mut reason = (!rebuilt).then(|| "only the content changed".to_string());
        let mut patches = 0usize;
        let mut shared_stagings = 0usize;
        let mut incremental = None;
        if rebuilt && self.state.catch_up == CatchUp::Patch {
            match self.patch_up(source, from, &graph) {
                Ok((done, n, with_shared)) => {
                    path = done;
                    patches = n;
                    shared_stagings = with_shared;
                    // What the layout of the patch did (`incrementalPatch: local` or `... full layout: why`), when it says.
                    incremental = self.session.snapshot_ref().and_then(|s| {
                        s.layout_diagnostics
                            .iter()
                            .rev()
                            .find(|n| n.starts_with("incrementalPatch:"))
                            .cloned()
                    });
                    if done == "none" {
                        reason = Some("the writes change nothing the view shows".into());
                    }
                }
                Err(why) => {
                    path = "redraw";
                    reason = Some(why);
                }
            }
        } else if rebuilt {
            path = "redraw";
        }
        let rebuilt = path == "redraw";
        if rebuilt {
            let old = self.session.snapshot_ref();
            let (revision, layout_version) =
                old.map_or((0, 0), |s| (s.revision + 1, s.layout_version + 1));
            let (snapshot, initial, id) = Self::draw(
                source,
                &graph,
                self.state.limit,
                self.state.options.as_ref(),
                self.state.layout_deferred,
            )?;
            let mut session = EngineSession::new();
            match initial {
                Some(initial) => session.start_view_deferred(snapshot, initial, false)?,
                None => session.start_view(snapshot, false)?,
            };
            let mut kept = Vec::new();
            for edit in std::mem::take(&mut self.state.edits) {
                let mut request = edit.clone();
                if let Some(map) = request.as_object_mut() {
                    map.insert("scene".into(), json!(false));
                }
                let answer: Value =
                    serde_json::from_str(&session.run(&request.to_string())).unwrap_or(Value::Null);
                if answer["ok"].as_bool() == Some(true) {
                    replayed += 1;
                    kept.push(edit);
                } else {
                    let error = answer["error"].as_str().unwrap_or("refused").to_string();
                    let lost = json!({"op": edit["op"], "request": edit, "error": error,
                        "from": from, "to": source.revision});
                    dropped.push(
                        json!({"op": edit["op"], "nodeId": edit.get("nodeId"), "error": error}),
                    );
                    self.state.dropped.push(lost);
                }
            }
            session.count_on_from(revision, layout_version);
            self.state.edits = kept;
            self.session = session;
            self.graph_id = id;
            self.patched = 0;
            self.mark = None;
        }
        self.cache = Self::cache_for(source, &self.session);
        self.adoptable = false;
        self.state.source_revision = source.revision;
        self.refresh_key(source);
        let mut done = json!({"from": from, "to": source.revision, "rebuilt": rebuilt,
            "replayed": replayed, "skipped": dropped.len(), "dropped": dropped, "catchUp": path});
        if let Some(reason) = reason {
            done["reason"] = json!(reason);
        }
        if path == "patch" {
            done["patches"] = json!(patches);
            done["sharedStagings"] = json!(shared_stagings);
            if let Some(note) = incremental {
                done["layout"] = json!(note);
            }
        }
        Ok(done)
    }

    /// Provisional (#366): the patch path of a catch-up. `Ok(("patch", writes))` when the writes were applied to the drawing,
    /// `Ok(("none", 0))` when they change nothing it shows (the view takes the new graph, no layout), `Err(reason)` when the rule
    /// says to draw again (see the module's text). On `Err` the view may hold a half-patched drawing: the caller replaces it.
    fn patch_up(
        &mut self,
        source: &Source,
        from: u64,
        graph: &Arc<Graph>,
    ) -> Result<(&'static str, usize, usize), String> {
        if self.session.layout_is_pending() {
            return Err("the view's layout is pending".into());
        }
        let written = source.patches_since(from)?;
        if written.is_empty() {
            return Err("the source recorded no patch for the graph it changed".into());
        }
        let snapshot = self
            .session
            .snapshot_ref()
            .ok_or("the view has no drawing")?;
        if crate::abstracts(&snapshot.options) || !snapshot.graph.buses.is_empty() {
            return Err(
                "the view abstracts or has bus lines: a patch lays it out from scratch".into(),
            );
        }
        let mut patches = Vec::with_capacity(written.len());
        for (n, w) in written.iter().enumerate() {
            patches.push(
                serde_json::from_value::<arqlet_model::GraphPatch>(w.patch.clone())
                    .map_err(|e| format!("write {n} is not a patch this engine reads: {e}"))?,
            );
        }
        let touch = Touch::of(snapshot, &patches);
        if !touch.any {
            self.session.adopt_whole_graph(
                graph.clone(),
                source
                    .owner
                    .snapshot_ref()
                    .and_then(|s| s.full_graph.as_ref()),
                source.omitted(),
            );
            self.graph_id = source.graph_version;
            return Ok(("none", 0, 0));
        }
        // The bounds on the writes and their staging cost count only for a patch: writes outside the view cost no layout
        // however many there are and however large the source is (judged above, before any staging).
        if written.len() > PATCH_MAX_WRITES {
            return Err(format!(
                "{} writes behind (more than {PATCH_MAX_WRITES})",
                written.len()
            ));
        }
        // The stagings the source shares (a staging fits a write that follows the graph the view's drawing is of by one change of
        // the graph); the others this view makes itself, and only those cost a copy of the whole graph each.
        let mut at = self.graph_id;
        let shared: Vec<Option<Arc<crate::patch::Staged>>> = written
            .iter()
            .map(|w| {
                let fits = w.graph_version == at + 1;
                at = w.graph_version;
                w.staged.filter(|_| fits).cloned()
            })
            .collect();
        let own = shared.iter().filter(|s| s.is_none()).count();
        let staged = own.saturating_mul(graph.nodes.len());
        if staged > PATCH_MAX_STAGED {
            return Err(format!(
                "{own} of {} writes behind are not staged by the source, on a source of {} nodes (the patches would stage {staged} nodes, more than {PATCH_MAX_STAGED})",
                written.len(),
                graph.nodes.len()
            ));
        }
        let drift = u32::try_from(patches.len()).unwrap_or(u32::MAX);
        if self.patched.saturating_add(drift) > PATCH_MAX_PATCHED {
            return Err(format!(
                "patched {} revisions since it was drawn (more than {PATCH_MAX_PATCHED})",
                self.patched.saturating_add(drift)
            ));
        }
        if touch.nodes_hit && !self.state.edits.is_empty() {
            return Err(
                "the view has edits and a write removes or changes nodes of its selection".into(),
            );
        }
        let shown = snapshot.graph.nodes.len() + snapshot.graph.edges.len();
        if touch.items > PATCH_MIN_ITEMS && touch.items * PATCH_SHARE > shown {
            return Err(format!(
                "the writes change {} of the view's {shown} nodes and edges (more than one in {PATCH_SHARE})",
                touch.items
            ));
        }
        // The drawing before, measured now (it is gone after the patch) unless the last catch-up measured it.
        let before = match self.mark.take() {
            Some(mark) => mark,
            None => crate::patch::quality_mark(snapshot)
                .map_err(|e| format!("the drawing could not be measured: {e}"))?,
        };
        let changed_edges: usize = patches
            .iter()
            .map(|p| p.edges.len() + p.remove_edges.len() + p.change_edges.len())
            .sum();
        let last = patches.len() - 1;
        for (n, w) in written.iter().enumerate() {
            let mut request = json!({"op": "patch", "patch": w.patch, "scene": false});
            if n < last {
                request["layout"] = json!("defer");
            }
            let text = request.to_string();
            let answer: Value = serde_json::from_str(&match &shared[n] {
                Some(staged) => self.session.run_with_staging(&text, staged.clone()),
                None => self.session.run(&text),
            })
            .unwrap_or(Value::Null);
            if answer["ok"].as_bool() != Some(true) {
                return Err(format!(
                    "the patch path refused write {n}: {}",
                    answer["error"].as_str().unwrap_or("refused")
                ));
            }
        }
        let after = match self.session.snapshot_ref() {
            Some(s) => crate::patch::quality_mark(s)
                .map_err(|e| format!("the patched drawing could not be measured: {e}"))?,
            None => return Err("the view has no drawing".into()),
        };
        crate::patch::patched_view_acceptable(&before, &after, changed_edges)?;
        self.mark = Some(after);
        self.session.adopt_whole_graph(
            graph.clone(),
            source
                .owner
                .snapshot_ref()
                .and_then(|s| s.full_graph.as_ref()),
            source.omitted(),
        );
        self.graph_id = source.graph_version;
        self.patched = self.patched.saturating_add(drift);
        Ok(("patch", patches.len(), shared.iter().flatten().count()))
    }

    /// Runs one request on the view: the reads of the shared structures, the edits of the view, and the reads of its drawing
    /// (`scene`, `trace`, `export`, ...). The graph and the content are the source's: `patch`, `payload`, `change`, `diff` and
    /// `add` are refused (send them to `Source::write`), as are `import` and `load`. A view on an older source revision
    /// catches up first, and the answer says so (`caughtUp`); every answer names the revision (`sourceRevision`).
    pub fn run(&mut self, source: &Source, input: &str) -> String {
        let v: Value = match serde_json::from_str(input) {
            Ok(v) => v,
            Err(e) => return json!({"ok": false, "error": e.to_string()}).to_string(),
        };
        let op = v["op"].as_str().unwrap_or_default().to_string();
        // Provisional (#886): the marks of what the source changed since a sequence are a read of its change log, which a view
        // answers without catching up (a view that is behind is not asked to be drawn again for it).
        if op == "changesSince" && v["marks"].as_bool() == Some(true) {
            let Some(since) = v["sequence"].as_u64() else {
                return json!({"ok": false, "sourceRevision": source.revision, "error": "Missing sequence"})
                    .to_string();
            };
            let mut answer = source.owner.marks_since(since);
            answer["sourceRevision"] = json!(source.revision);
            return answer.to_string();
        }
        if let Some(why) = refusal(&op) {
            return json!({"ok": false, "sourceRevision": source.revision,
                "error": format!("`{op}` {why}")})
            .to_string();
        }
        // Provisional (#430): a lens view answers its lens's overview; the layered operations are not its own.
        if self.is_lens_view() {
            return self.run_lens(source, &v, &op);
        }
        // Provisional (#366): a request may take the old drawing of a view that is behind instead of waiting for its layout.
        let if_behind_answers = match v.get("ifBehind").filter(|x| !x.is_null()) {
            None => false,
            Some(x) if x == "catchUp" => false,
            Some(x) if x == "answer" => true,
            Some(_) => {
                return json!({"ok": false, "sourceRevision": source.revision,
                    "error": "ifBehind must be \"catchUp\" or \"answer\""})
                .to_string()
            }
        };
        let behind = self.is_stale(source);
        if behind && if_behind_answers {
            return self.behind_scene(source, &v, &op);
        }
        // Under `layoutOn: "draw"` a request that does not need the drawing leaves a view that is behind as it is.
        let leave_behind = behind && self.state.layout_on == LayoutOn::Draw && op == "memory";
        let mut caught_up = None;
        if behind && !leave_behind {
            match self.catch_up(source) {
                Ok(done) => caught_up = Some(done),
                Err(error) => {
                    return json!({"ok": false, "stale": true, "sourceRevision": source.revision,
                        "viewRevision": self.state.source_revision,
                        "error": format!("The view is on source revision {} and could not catch up with {}: {error}",
                            self.state.source_revision, source.revision)})
                    .to_string()
                }
            }
        }
        // A request that names the drawing it was made for (`expectedRevision`, `expectedLayoutVersion`) was made for the one the
        // catch-up replaced: refused, the host takes the new state from the answer.
        if let Some(done) = caught_up.as_ref().filter(|d| d["rebuilt"] == json!(true)) {
            if ["expectedRevision", "expectedLayoutVersion"]
                .iter()
                .any(|k| v.get(*k).is_some_and(|x| !x.is_null()))
            {
                let snapshot = self.session.snapshot_ref();
                return json!({"ok": false, "stale": true, "sourceRevision": source.revision, "caughtUp": done,
                    "revision": snapshot.map(|s| s.revision), "layoutVersion": snapshot.map(|s| s.layout_version),
                    "error": "Stale edit revision: the view was drawn again for a newer source revision before this request; take its state from this answer"})
                .to_string();
            }
        }
        let answer = if op == "memory" {
            self.memory(source)
        } else if op == "descriptor" {
            self.descriptor_op(source, &v)
        } else if CACHED_READS.contains(&op.as_str()) {
            self.cached_read(source, &v)
        } else {
            let answer = self.session.run(input);
            if EDITS.contains(&op.as_str()) {
                self.mark = None;
                self.after_edit(source, &v, &answer);
            }
            answer
        };
        let mut answer = with_field(answer, "sourceRevision", &source.revision.to_string());
        if leave_behind {
            answer = with_field(answer, "behind", "true");
            answer = with_field(
                answer,
                "viewRevision",
                &self.state.source_revision.to_string(),
            );
        }
        // An edit, a catch-up and `descriptor` answer the content address of the view as it now is (#367).
        if caught_up.is_some() || EDITS.contains(&op.as_str()) {
            answer = with_field(answer, "viewKey", &json!(self.key).to_string());
        }
        if let Some(done) = caught_up {
            answer = with_field(answer, "caughtUp", &done.to_string());
        }
        answer
    }

    /// Provisional (#366): `ifBehind: "answer"` on a view that is behind its source: the old drawing, named as behind (`behind`,
    /// `viewRevision` the source revision it was drawn for, `sourceRevision`), so that a host can draw it while the layout is made
    /// elsewhere (`layout`). Only `scene` is answered this way; nothing is caught up and nothing is applied.
    fn behind_scene(&mut self, source: &Source, v: &Value, op: &str) -> String {
        let behind = |mut extra: Value| {
            extra["ok"] = json!(false);
            extra["behind"] = json!(true);
            extra["viewRevision"] = json!(self.state.source_revision);
            extra["sourceRevision"] = json!(source.revision);
            extra.to_string()
        };
        if op != "scene" {
            return behind(json!({"error": format!(
                "`ifBehind: \"answer\"` answers `scene` with the old drawing; `{op}` needs the view caught up")}));
        }
        if self.session.layout_is_pending() {
            return behind(json!({"error":
                "The view is behind and has no drawing yet (its first layout is pending): catch it up"}));
        }
        let mut request = v.clone();
        if let Some(map) = request.as_object_mut() {
            map.remove("ifBehind");
        }
        let answer = self.session.run(&request.to_string());
        let mut answer = with_field(answer, "behind", "true");
        answer = with_field(
            answer,
            "viewRevision",
            &self.state.source_revision.to_string(),
        );
        with_field(answer, "sourceRevision", &source.revision.to_string())
    }

    /// Provisional (#366): when the source answers a request instead of this view: a `query` to a view that is behind under
    /// `layoutOn: "draw"` reads the graph and the content, which are the source's and already at the new revision; it needs no
    /// drawing, so the view is not laid out.
    pub fn answers_from_source(&self, source: &Source, input: &str) -> bool {
        self.state.layout_on == LayoutOn::Draw
            && self.is_stale(source)
            && Source::is_query(input)
            && crate::protocol::peek_field(input, "ifBehind").is_none_or(|v| v.is_null())
    }

    /// `descriptor`: the view's canonical descriptor and its `viewKey`. With `lens` or `selection` it first records what the host
    /// keeps there (`null` clears it); the engine does not apply them, they are part of what the view is.
    fn descriptor_op(&mut self, source: &Source, v: &Value) -> String {
        for (field, slot) in [
            ("lens", &mut self.state.lens),
            ("selection", &mut self.state.selection),
        ] {
            if let Some(value) = v.get(field) {
                *slot = Some(value.clone()).filter(|x| !x.is_null());
            }
        }
        self.refresh_key(source);
        json!({"ok": true, "descriptor": self.descriptor(source), "viewKey": self.key}).to_string()
    }

    /// `memory` of a view: what the view alone holds (its drawing, its edits, what its cache holds that the source does not),
    /// beside the source's own weight, which its views share (not the view's).
    fn memory(&self, source: &Source) -> String {
        let mut answer = json!({"ok": true, "estimated": true, "scope": "view", "total": self.heap_estimate(source),
            "sharedSourceTotal": source.heap_estimate(), "edits": self.state.edits.len(),
            "dropped": self.state.dropped.len()});
        // Provisional (#488): what a lens view holds, part by part.
        if self.is_lens_view() {
            answer["parts"] = self.lens_parts(source);
            // Provisional (#513): what the source's revision holds for all its views (counted once, in the source's weight).
            let derived = source.derived();
            answer["sharedDerived"] = json!({"hierarchyIndex": derived.index_bytes(), "resultCache": derived.results_bytes()});
            // Provisional (#513): what the view's overview result cache has served.
            let (entries, hits, misses) = self.session.overview_cache_stats();
            if hits + misses > 0 {
                answer["overviewCache"] =
                    json!({"entries": entries, "hits": hits, "misses": misses});
            }
        }
        answer.to_string()
    }

    /// A read of the shared structures, the exclusive way: the cache may build what it lacks.
    fn cached_read(&mut self, source: &Source, v: &Value) -> String {
        let Some(snapshot) = self.session.snapshot_ref() else {
            return json!({"ok": false, "error": "The view has no drawing"}).to_string();
        };
        let content = source.content();
        // What the source's cache holds since this view took its share (row maps and property indexes another view built and
        // handed over): take them instead of building the same again.
        if source.owner.query_cache_ref().parts() > self.cache.parts() {
            self.cache = Self::cache_for(source, &self.session);
        }
        let cache = &mut self.cache;
        let before = cache.parts();
        let answer = match v["op"].as_str().unwrap_or_default() {
            "neighbourhood" => crate::trace::neighbourhood_cached(snapshot, v, cache),
            "trace" => crate::trace::trace_cached(snapshot, v, cache),
            "details" => crate::details::details_cached(snapshot, v, content, cache),
            "find" => crate::find::find_cached(snapshot, v, content, cache),
            _ => crate::query::query_cached(snapshot, Some(content), cache, v),
        };
        self.adoptable = self.cache.parts() > before;
        // As a session's `details` while its first layout is pending: the answer says the drawing is.
        let answer = answer.map(|a| {
            if v["op"].as_str() == Some("details") && self.session.layout_is_pending() {
                self.session.answer_with_pending(a)
            } else {
                a
            }
        });
        answer
            .unwrap_or_else(|error| json!({"ok": false, "error": error}))
            .to_string()
    }

    /// Keeps an accepted edit in the state and gives the cache the drawing's new revision.
    fn after_edit(&mut self, source: &Source, v: &Value, answer: &str) {
        let accepted = crate::protocol::peek_field(answer, "ok")
            .as_ref()
            .and_then(Value::as_bool)
            == Some(true);
        if !accepted {
            return;
        }
        let mut edit = v.clone();
        if let Some(map) = edit.as_object_mut() {
            for key in [
                "expectedRevision",
                "expectedLayoutVersion",
                "scene",
                "timings",
            ] {
                map.remove(key);
            }
        }
        self.state.edits.push(edit);
        // The edit may have made the drawing from another graph object (it did not, for these operations); then the view reads
        // through a cache of its own.
        self.cache = Self::cache_for(source, &self.session);
        self.adoptable = false;
        self.refresh_key(source);
    }
}

#[cfg(test)]
mod tests {
    /// #425: with a `configure`, `filter`, `reveal` or `restore` anywhere in the list the toggles are not reordered and only
    /// adjacent pairs cancel (the final state cannot tell what each toggle ran under, nor which container was partial).
    #[test]
    fn toggles_keep_their_order_around_configure_filter_reveal_restore() {
        let toggle = |id: &str| json!({"op": "toggle", "nodeId": id});
        let parents = |_: &str| Some(None);
        let plain = normalized_edits(&[toggle("b"), toggle("a"), toggle("b")], true, &parents);
        assert_eq!(plain, vec![toggle("a")]);
        for op in [
            json!({"op": "configure", "options": {"localToggle": false}}),
            json!({"op": "filter", "hide": {"edgeKinds": ["calls"]}}),
            json!({"op": "reveal", "nodeIds": ["x"], "partial": true}),
            json!({"op": "restore"}),
        ] {
            for edits in [
                vec![op.clone(), toggle("b"), toggle("a"), toggle("b")],
                vec![toggle("b"), toggle("a"), toggle("b"), op.clone()],
            ] {
                assert_eq!(normalized_edits(&edits, true, &parents), edits, "{op}");
            }
            // Only adjacent pairs of one node cancel.
            let edits = vec![op.clone(), toggle("a"), toggle("a"), toggle("b")];
            assert_eq!(
                normalized_edits(&edits, true, &parents),
                vec![op.clone(), toggle("b")]
            );
        }
    }

    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    fn big(n: usize) -> String {
        let nodes: Vec<String> = (0..n)
            .map(|i| format!("{{\"id\":\"n{i}\",\"kind\":\"x\",\"label\":\"node {i}\"}}"))
            .collect();
        let edges: Vec<String> = (0..n)
            .map(|i| {
                format!(
                    "{{\"id\":\"e{i}\",\"kind\":\"x\",\"source\":\"n{i}\",\"target\":\"n{}\"}}",
                    (i * 7 + 1) % n
                )
            })
            .collect();
        format!(
            "{{\"graph\":{{\"nodes\":[{}],\"edges\":[{}]}}}}",
            nodes.join(","),
            edges.join(",")
        )
    }

    #[test]
    fn a_graph_of_fewer_than_two_nodes_is_one_shared_object_until_it_changes() {
        let one = r#"{"graph":{"nodes":[{"id":"a","kind":"x","label":"A"}],"edges":[]}}"#;
        let (mut source, _) = Source::open(one).unwrap();
        let first = source.graph();
        assert!(Arc::ptr_eq(&first, &source.graph()));
        // A content write leaves the graph, so a view's drawing is of the same object.
        let payload = r#"{"op":"payload","set":{"nodes":{"a":{"k":1}}}}"#;
        assert!(source.write(payload).contains("\"graphChanged\":false"));
        assert!(Arc::ptr_eq(&first, &source.graph()));
        let patch =
            r#"{"op":"patch","patch":{"nodes":[{"id":"b","kind":"x","label":"B"}],"edges":[]}}"#;
        assert!(source.write(patch).contains("\"graphChanged\":true"));
        assert!(Arc::ptr_eq(&source.graph(), &source.graph()));
    }

    #[test]
    fn an_adoption_checks_what_the_view_built_against_the_content_as_it_is() {
        let (mut source, _) = Source::open(&big(400)).unwrap();
        let tags = r#"{"op":"payload","set":{"nodes":{"n1":{"tag":"a"},"n2":{"tag":"b"},"n3":{"tag":"a"}}}}"#;
        assert!(source.write(tags).contains("\"ok\":true"));
        let (mut view, _) = View::open(&source, &json!({"limit": 30})).unwrap();
        let find = r#"{"op":"find","key":"tag","query":"a"}"#;
        assert!(view.run(&source, find).contains("\"ok\":true"));
        assert!(view.wants_adopt());
        let before = source.owner.query_cache_ref().parts();
        // A content write slips in between the read and the adoption (new rows: the row assignment changes).
        let more = r#"{"op":"payload","set":{"nodes":{"n7":{"tag":"c"}}}}"#;
        assert!(source.write(more).contains("\"ok\":true"));
        source.adopt(view.cache());
        assert_eq!(
            source.owner.query_cache_ref().parts(),
            before,
            "stale structures were taken"
        );
        // Without the write between, the same adoption is taken.
        let (mut other, _) = View::open(&source, &json!({"limit": 30})).unwrap();
        assert!(other.run(&source, find).contains("\"ok\":true"));
        source.adopt(other.cache());
        assert!(source.owner.query_cache_ref().parts() > before);
        // And the answers stay those of a fresh session on the same graph and content.
        let (mut third, _) = View::open(&source, &json!({"limit": 30})).unwrap();
        assert_eq!(third.run(&source, find), other.run(&source, find));
    }

    #[test]
    fn views_share_the_graph_and_the_read_structures_of_their_source() {
        let (source, _) = Source::open(&big(3000)).unwrap();
        let open = |options: Option<Value>| {
            let mut request = json!({"limit": 60});
            if let Some(o) = options {
                request["options"] = o;
            }
            View::open(&source, &request).unwrap().0
        };
        let (a, b) = (open(None), open(Some(json!({"direction": "tb"}))));
        assert!(a.cache.shares_index_with(source.owner.query_cache_ref()));
        assert!(b.cache.shares_index_with(&a.cache));
        // The whole graph is the same object in the source and in both views' snapshots.
        let whole = source.owner.snapshot_ref().unwrap().whole_arc().unwrap();
        for v in [&a, &b] {
            let theirs = v.session.snapshot_ref().unwrap().whole_arc().unwrap();
            assert!(Arc::ptr_eq(whole, theirs));
        }
        // A view weighs its drawing, not the graph or the index: far less than the source.
        let (sw, aw) = (source.heap_estimate(), a.heap_estimate(&source));
        assert!(aw * 10 < sw, "view {aw} bytes against source {sw}");
        assert_eq!(
            a.cache.heap_bytes_unshared() < source.owner.query_cache_ref().heap_bytes() / 10,
            true
        );
    }

    /// The view's whole graph is the source's chunked graph (one `Arc<SourceGraph>`), not a copy: after a write the stale view keeps
    /// the old object and its answers, the catch-up moves it to the new one, and a graph that is not the source's flat form is copied.
    #[test]
    fn a_view_holds_the_chunks_of_its_source_until_it_catches_up() {
        fn full(owner: &crate::engine_session::EngineSession) -> Arc<arqlet_model::SourceGraph> {
            owner.snapshot_ref().unwrap().full_graph.clone().unwrap()
        }
        let (mut source, _) = Source::open(&big(3000)).unwrap();
        let (mut view, _) = View::open(&source, &json!({"limit": 60})).unwrap();
        let old = full(&source.owner);
        assert!(Arc::ptr_eq(&old, &full(&view.session)));
        let details = json!({"op": "details", "nodeId": "n3"}).to_string();
        let answer = view.session.run(&details);
        let whole = serde_json::to_string(&*old).unwrap();

        // A write through the bounded in-place path: the source takes a new object, the stale view keeps everything it had.
        let patch = r#"{"op":"patch","patch":{"nodes":[{"id":"x","kind":"x","label":"X"}],"edges":[{"id":"xe","kind":"x","source":"x","target":"n3"}]}}"#;
        assert!(source.write(patch).contains("\"graphChanged\":true"));
        assert!(view.is_stale(&source));
        let new = full(&source.owner);
        assert!(!Arc::ptr_eq(&old, &new));
        let held = full(&view.session);
        assert!(Arc::ptr_eq(&old, &held));
        assert_eq!(held.nodes().len(), 3000);
        assert_eq!(view.session.run(&details), answer);
        assert_eq!(serde_json::to_string(&*held).unwrap(), whole);
        drop(held);

        // The catch-up moves the view to the source's new object.
        let caught: Value = serde_json::from_str(&view.run(&source, &details)).unwrap();
        assert_eq!(caught["ok"], json!(true), "{caught}");
        assert!(!view.is_stale(&source));
        assert!(Arc::ptr_eq(&new, &full(&view.session)));
        assert_eq!(full(&view.session).nodes().len(), 3001);

        // The fallback: a flat form that is not the source's own (an equal graph in another object) is copied, with equal content.
        let other = Arc::new((**new.flat()).clone());
        assert!(!Arc::ptr_eq(&other, new.flat()));
        view.session
            .adopt_whole_graph(other.clone(), Some(&new), source.omitted());
        let copy = full(&view.session);
        assert!(!Arc::ptr_eq(&new, &copy));
        assert!(Arc::ptr_eq(copy.flat(), &other));
        assert_eq!(
            serde_json::to_string(&*copy).unwrap(),
            serde_json::to_string(&*new).unwrap()
        );
    }

    /// A view told its graph from the source's by the address of the graph's object, which the next graph can take once the
    /// first is freed (two writes in a row could leave a view on the old drawing). It is a counter of the graph's changes.
    #[test]
    fn a_view_follows_every_graph_change_of_its_source_by_a_counter() {
        let (mut source, _) = Source::open(&big(40)).unwrap();
        assert_eq!(source.graph_version, 1);
        let (mut view, _) = View::open(&source, &json!({"limit": 200})).unwrap();
        let scene_nodes = |view: &mut View, source: &Source| -> usize {
            let answer: Value =
                serde_json::from_str(&view.run(source, r#"{"op":"scene"}"#)).unwrap();
            assert_eq!(answer["ok"], json!(true), "{answer}");
            answer["scene"]["nodes"].as_array().unwrap().len()
        };
        assert_eq!(scene_nodes(&mut view, &source), 40);
        // A content write leaves the graph: the counter stays, and the view is not rebuilt.
        let payload = r#"{"op":"payload","set":{"nodes":{"n1":{"k":1}}}}"#;
        assert!(source.write(payload).contains("\"graphChanged\":false"));
        assert_eq!(source.graph_version, 1);
        // Many graph changes in a row, the view asked after each: the old graph is freed each time, so the allocator may hand its
        // address to the next one. The view must follow every one.
        for n in 0..60 {
            let patch = format!(
                r#"{{"op":"patch","patch":{{"nodes":[{{"id":"x{n}","kind":"x","label":"X"}}],"edges":[{{"id":"xe{n}","kind":"x","source":"x{n}","target":"n0"}}]}}}}"#
            );
            assert!(source.write(&patch).contains("\"graphChanged\":true"));
            assert_eq!(source.graph_version, 2 + n);
            assert_eq!(scene_nodes(&mut view, &source), 41 + n as usize);
            assert_eq!(view.graph_id, source.graph_version);
        }
        // Two writes before the view is asked again.
        for n in 60..62 {
            let patch = format!(
                r#"{{"op":"patch","patch":{{"nodes":[{{"id":"x{n}","kind":"x","label":"X"}}],"edges":[]}}}}"#
            );
            assert!(source.write(&patch).contains("\"graphChanged\":true"));
        }
        assert_eq!(scene_nodes(&mut view, &source), 102);
    }

    /// The source keeps the staging of its newest write (its own graph) and of as many older ones as the node budget allows; a view
    /// behind the others stages those patches itself, and the weight of the kept graphs is counted with the source.
    #[test]
    fn the_source_keeps_the_stagings_of_the_older_writes_within_a_node_budget() {
        let (mut source, _) = Source::open(&big(40)).unwrap();
        source.staging_keep_nodes = 100; // two graphs of about 40 nodes
        let none = source.heap_estimate();
        for n in 0..6 {
            let patch = format!(
                r#"{{"op":"patch","patch":{{"nodes":[{{"id":"x{n}","kind":"x","label":"X"}}],"edges":[]}}}}"#
            );
            assert!(source.write(&patch).contains("\"graphChanged\":true"));
        }
        let kept: Vec<bool> = source.history.iter().map(|w| w.staged.is_some()).collect();
        // Oldest first: none of the oldest three, the two older kept ones, the live graph's staging.
        assert_eq!(kept, [false, false, false, true, true, true]);
        let patches = source.patches_since(1).unwrap();
        assert_eq!(patches.len(), 6);
        assert_eq!(patches.iter().filter(|p| p.staged.is_some()).count(), 3);
        assert!(source.staging_bytes() > 0 && source.heap_estimate() > none);
        // Unshared: nothing is kept.
        let off = format!(
            "{{\"sharedStaging\":false,{}",
            big(40).trim_start_matches('{')
        );
        let (mut plain, _) = Source::open(&off).unwrap();
        plain.write(
            r#"{"op":"patch","patch":{"nodes":[{"id":"y","kind":"x","label":"Y"}],"edges":[]}}"#,
        );
        assert!(plain.history.iter().all(|w| w.staged.is_none()));
    }

    #[test]
    fn sources_and_views_are_send_and_sync() {
        assert_send_sync::<Source>();
        assert_send_sync::<View>();
    }

    #[test]
    fn a_source_read_budgets_a_key_find_unless_the_index_answers_it() {
        let req = |v: Value| v.to_string();
        let find = req(json!({"op": "find", "query": "a", "key": "owner"}));
        let steps = |out: &(std::borrow::Cow<str>, Option<u64>)| {
            serde_json::from_str::<Value>(&out.0).unwrap()["maxSteps"].clone()
        };
        // The index applies: no budget, as before.
        let by_index = Source::owner_request(&find, true, 16);
        assert!(matches!(by_index.0, std::borrow::Cow::Borrowed(_)));
        assert_eq!(by_index.1, None);
        // The index does not apply (properties loaded on demand, or the graph's reads do not): the default budget.
        assert_eq!(steps(&Source::owner_request(&find, false, 16)), json!(16));
        // Without a key a find is budgeted whatever the index.
        let plain = req(json!({"op": "find", "query": "a"}));
        assert_eq!(steps(&Source::owner_request(&plain, true, 16)), json!(16));
        // A named budget is kept; one above the cap is lowered to it and reported.
        let named = req(json!({"op": "find", "query": "a", "key": "owner", "maxSteps": 7}));
        assert_eq!(Source::owner_request(&named, false, 16).0, named);
        let huge = req(json!({"op": "details", "nodeId": "a", "maxSteps": u64::MAX}));
        let (lowered, capped) = Source::owner_request(&huge, false, 16);
        assert_eq!(capped, Some(SOURCE_READ_STEPS_MAX));
        assert_eq!(
            serde_json::from_str::<Value>(&lowered).unwrap()["maxSteps"],
            json!(SOURCE_READ_STEPS_MAX)
        );
        // A query has its own limits.
        assert_eq!(
            Source::owner_request(
                &req(json!({"op": "query", "query": "MATCH (n) RETURN n"})),
                false,
                16
            )
            .1,
            None
        );
    }
}
