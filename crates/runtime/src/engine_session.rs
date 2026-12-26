//! Provisional (ADR 0019, step 3): a session that keeps its snapshot inside the engine. A host sends only the change
//! (`{"op": "toggle", "nodeId": …}`), not the whole snapshot, and gets back what it draws (the new versions, the collapsed
//! containers and the scene), not the whole snapshot. The snapshot leaves the session only on request (`export`), for
//! saving or for handing the view to another engine (`load`).
//!
//! A plain value without global state: a Rust host owns one per view; the WASM adapter keeps them by handle.
//!
//! Requests (JSON, as for `dispatch`, without `snapshot`):
//! - `import` (as `dispatch`), `load` (`snapshot`): start the session on a graph or on a snapshot;
//! - every operation on a snapshot (`toggle`, `reveal`, `direction`, `move`, `refine`, …): applied to the session's
//!   snapshot; `expectedRevision` and `expectedLayoutVersion` default to the session's own, and a request that names
//!   other ones is refused as stale;
//! - `scene`, `trace`, `neighbourhood`, `intent`, `compactBookmark`, `readBookmark`: read the session's snapshot;
//! - `export`: the whole snapshot;
//! - `estimate` (provisional, ADR 0024 C3): the heap a request (`request`, as this session takes it) will need at its
//!   peak, on the session's view (`crate::estimate`);
//! - `keep` (provisional, #148): keeps the current snapshot under a mark (`{ok, mark}`; the same mark while the snapshot is
//!   unchanged), at most `limit` (default 32, up to 1000) snapshots, the oldest dropped first; `recall` (`mark`) makes a
//!   kept snapshot current again, so a step back restores the geometry instead of laying out again. A recall is refused
//!   (`{ok: false, evicted: true}` or `{ok: false, changed: true}`) when the mark is no longer kept or the graph's
//!   revision changed since; the restored snapshot gets the next layout version, so answers to the replaced one stay
//!   stale. `import` and `load` drop the kept snapshots, `load` with `keep: true` (the same graph continued) keeps them;
//! - `columns` (provisional, step 4): the scene as columns (`columns::SceneColumns`). The answer lists the id tables and
//!   each column's name, type and length; the numbers stay in the session (`EngineSession::columns`, in WASM
//!   `lw_session_column`) until the snapshot changes.
//!
//! Answers to `import`, `load` and the operations: `{ok, revision, layoutVersion, collapsedIds, scene}` (`"scene": false`
//! in the request leaves the scene out).
//!
//! `overview` keeps its own state beside the snapshot (`overview::OverviewSession`): the first request carries the
//! graph, later ones leave it out and lay out on the kept graph and cluster hierarchy; a `start` without positions
//! continues from the last overview. The answer is that of `dispatch`. Every other operation (`elkLayout`, …) goes to
//! `dispatch` unchanged.
use crate::deferred::{needs_layout, Pending};
use crate::protocol::{handle, Request, Response};
use arqlet_model::Snapshot;
use arqlet_model::StableSort;
use serde_json::{json, Value};

mod lens_retain;

/// The error of a `diff` that names a `revisionKey` and no graph while the session holds another key (or none) for its source
/// graph: the host sends the graph. Provisional (#354); hosts recognise it by this text.
pub const REVISION_KEY_UNKNOWN: &str =
    "Unknown revisionKey: the session holds no such key for its source graph, send the graph";

/// Provisional (ADR 0041, step a): the session's snapshot behind an `Arc`, so that a published revision shares it (publishing is a
/// count, not a copy of the view). It reads like an `Option<Snapshot>`; a change goes through `as_mut`/`take`, which copy the snapshot
/// only while a revision (or a kept clone) still holds it, and not at all when the session is the only holder.
#[derive(Clone, Default)]
pub(crate) struct SnapSlot(Option<std::sync::Arc<Snapshot>>);

impl From<Snapshot> for SnapSlot {
    fn from(snapshot: Snapshot) -> Self {
        SnapSlot(Some(std::sync::Arc::new(snapshot)))
    }
}

impl SnapSlot {
    pub(crate) fn as_ref(&self) -> Option<&Snapshot> {
        self.0.as_deref()
    }
    pub(crate) fn as_mut(&mut self) -> Option<&mut Snapshot> {
        self.0.as_mut().map(std::sync::Arc::make_mut)
    }
    pub(crate) fn take(&mut self) -> Option<Snapshot> {
        self.0
            .take()
            .map(|a| std::sync::Arc::try_unwrap(a).unwrap_or_else(|a| (*a).clone()))
    }
    pub(crate) fn replace(&mut self, snapshot: Snapshot) -> Option<Snapshot> {
        let before = self.take();
        self.0 = Some(std::sync::Arc::new(snapshot));
        before
    }
    pub(crate) fn set(&mut self, snapshot: Snapshot) {
        self.0 = Some(std::sync::Arc::new(snapshot));
    }
    pub(crate) fn is_some(&self) -> bool {
        self.0.is_some()
    }
    /// The address of the held snapshot (`0` for none): changes whenever the snapshot is copied or replaced.
    pub(crate) fn address(&self) -> usize {
        self.0
            .as_ref()
            .map_or(0, |a| std::sync::Arc::as_ptr(a) as usize)
    }
    /// Whether nothing but this slot holds the snapshot.
    pub(crate) fn is_unique(&self) -> bool {
        self.0.as_ref().is_none_or(|a| {
            std::sync::Arc::strong_count(a) == 1 && std::sync::Arc::weak_count(a) == 0
        })
    }
}

/// A view whose snapshot stays in the engine.
#[derive(Default)]
pub struct EngineSession {
    snapshot: SnapSlot,
    /// Provisional (ADR 0060, #888): the force simulation `simulate` steps, beside the snapshot and never in it.
    simulation: crate::simulate::Slot,
    /// Provisional (#836): the overlay (a layout of the whole model, made earlier) this session holds, a delivery of one in pieces.
    /// Beside the snapshot, never in it; nothing of it is exported.
    overlay: crate::scope::lens_overlay_session::OverlaySession,
    /// The scene as columns, built by a `columns` request; dropped when the snapshot changes.
    columns: Option<crate::columns::SceneColumns>,
    /// Provisional (ADR 0023, D1): the scene `sceneDifference` last answered, which the next difference is taken from.
    scene_held: Option<crate::scene_difference::Held>,
    overview: crate::overview::OverviewSession,
    /// Provisional (ADR 0023, R1): the properties of nodes and edges, beside the snapshot and never in it. A new import
    /// starts it empty; `load` (a hand-over of the same graph) keeps it.
    content: crate::content::Content,
    /// Provisional (ADR 0023, R2): the numbered changes of the source (`patch`, `payload`, `change`). A new import or a
    /// `load` clears it (a replica has to resync); the sequence goes on.
    log: crate::changes::ChangeLog,
    /// Provisional (#148): earlier snapshots by mark (`keep`, `recall`), oldest first, and the next mark.
    kept: Vec<(u64, Snapshot)>,
    next_mark: u64,
    /// Provisional (#294): set while the snapshot's source graph is ahead of its drawing (deferred patches); see
    /// `crate::deferred`.
    pending: Option<Pending>,
    /// ADR 0041 step e: the view of the last bounded layout, see `ViewMark`.
    view_mark: Option<ViewMark>,
    /// Tests: the next layout is refused (before it replaces the snapshot).
    #[cfg(test)]
    refuse_layout: bool,
    /// Provisional (#294): the session mode `layoutMode: "onDemand"`: patches defer unless a request says `layout: "now"`.
    on_demand: bool,
    /// Provisional (#605, ADR 0048 stage 2, PR 5): the `graphForm` the last import asked for, and why the session holds the flat form
    /// when it asked for `compact` (see `crate::graph_form`). Not part of any answer but `memory`.
    form_requested: crate::graph_form::GraphForm,
    form_reason: Option<&'static str>,
    /// Provisional (#318): the query store's index, kept while the source graph and the content stay as they are; see
    /// `crate::query::QueryCache`. Dropped by every request that is not known to leave both alone.
    query_cache: crate::query::QueryCache,
    /// Provisional (ADR 0049 addendum, #726): the lens view of the operation `lens` (a layered drawing of a lens over the session's
    /// graph), beside the snapshot and never in it. An import or a load drops it.
    lens_view: Option<crate::lens_render::LensView>,
    /// Provisional (ADR 0055 L3): the named lens views, beside the unnamed one; the session's union of members is over all of them
    /// (`lens_union`). Dropped with the unnamed one.
    lens_views: std::collections::BTreeMap<String, crate::lens_render::LensView>,
    /// Provisional (#910): the lens definitions and overview places (JSON texts) of the binary record the session was last loaded
    /// from, as `lensState` answers them; dropped by an import or a load.
    record_lens: crate::lens_state::Texts,
    /// Provisional (#838, ADR 0045 I10): the lookup indexes the session knows (its own, and the ones `openIndex` opened).
    lookups: crate::lookup::Lookups,
    /// Provisional (#693): whether the session's scope was opened with a choice of `liftEdges` (or `crossingEdges`) and of
    /// `levelOfDetail` (or `visibleNodeBudget`) named, `null` and `false` included, which the snapshot's options cannot say. A
    /// fresh re-import of the scope applies the default of a large scope only to what was never named.
    named_view: (bool, bool),
    /// Provisional (#352): the weight of everything but the query store (`heap_estimate`), kept from one estimate to the next
    /// while only requests ran that leave the source graph and the content alone (`reads_only`, with no layout pending), so
    /// that weighing a session after a read does not pass over the graph again. Reset by every other entry that may change it.
    weight_rest: WeightRest,
    /// The weight of the open lens views as `lens_heap` last made it (#1132): of use only while `weight_rest` holds, and dropped
    /// by every lens request.
    lens_weight: WeightRest,
    /// Provisional (ADR 0053, slice 4): the deferred writes that took the flat path since the last layout or other read of the
    /// source graph; the chunked state starts after `CHUNK_AFTER` of them (`enter_chunks`).
    flat_deferred: u32,
    /// Provisional (ADR 0054, S1): the elements (nodes and edges added, changed or removed) the writes of the chunked source have
    /// touched since it was made or last folded; with the live elements of the source it says when a fold is recommended
    /// (`fold_state`). Meaningful only while the source is chunked (`chunked_pending`).
    fold_delta: u64,
    /// Provisional (ADR 0054, S1): the chunks of the source when it was made or last folded, to say which the writes touched.
    fold_base: Option<FoldBase>,
    /// Provisional (#550): what the structure's index described when the source became chunked (`enter_chunks`), so that making the
    /// flat source again (`materialise_chunks`) takes over the parts of the index the writes did not touch.
    index_base: Option<IndexBase>,
    /// Provisional (#778): what is at a node of the chunked source of an unbounded session while it holds tombstones, made by the
    /// first removal of a stretch of writes and kept up by each write after it; dropped when the chunks are made flat or compact.
    chunk_adj: Option<crate::patch::bounded::Adjacency>,
    /// Provisional (ADR 0054, S3): the ids of the compact base, for the patches that cost what they change (`compact_patch_fast`).
    compact_index: Option<std::sync::Arc<crate::patch::compact_plan::CompactIndex>>,
    /// Provisional (ADR 0054, S3; tests and measurements): how many patches took the path that costs what they change.
    compact_fast: u64,
    /// Provisional (ADR 0054, S3, #1013; tests and measurements): how many reads of rows were answered from the columns and the delta.
    compact_fast_reads: u64,
    /// Provisional (ADR 0054, S3, #1035): the path of the last request on a compact session (`byKey`, or `plain` with the reason), set by
    /// `run_on_compact` and reported with `reportPath`.
    compact_path: Option<(&'static str, Option<&'static str>)>,
    /// Provisional (#886): set by the first `changesSince` with `marks`. Only from then on does a write that removes nodes find what the
    /// removal takes along (one pass over the graph); before it the write costs what it did, and a marks range with such a write is refused.
    marks_armed: std::sync::atomic::AtomicBool,
    /// Provisional (#304): the ids of the source graph as hash tables, for the count of content that names ids the graph lacks;
    /// made for one graph (not kept alive by it), made again when the source graph is another.
    graph_ids: Option<crate::content::GraphIds>,
    /// ADR 0041 step e: the whole graph of a bounded view that `load` or `load_text` brought in and nothing has validated since
    /// (those do not validate `fullGraph`). The in-place path and the pre-check through the id tables assume a valid graph, so
    /// they decline while this is the session's `full_graph`; the copying path validates, and its result is another graph.
    unvalidated: Option<std::sync::Weak<arqlet_model::SourceGraph>>,
    /// Provisional (#354): the host's key for the content of the source graph (`revisionKey`), valid while the source graph is
    /// the one it was recorded for.
    revision_key: Option<RevisionKey>,
    /// Provisional (#366): a staging made elsewhere (by the source's writer) for the patch about to run; taken by the next
    /// `patch_deferred` and dropped when that request ends. See `run_with_staging`.
    staging_in: Option<std::sync::Arc<crate::patch::Staged>>,
    /// Provisional (#366): the stagings this session made (or was given) for its patches since the last `take_staged`, when it
    /// records them (the source's writer does, to share them with the views that are behind).
    staging_out: Option<Vec<std::sync::Arc<crate::patch::Staged>>>,
    /// Provisional (#493, ADR 0041 section 6, MVP): the open batch, if any; see `crate::batch`.
    batch: Option<crate::batch::Batch>,
    /// Provisional (#588, ADR 0045): the open build buffer, if any; see `crate::build`. While it is open only `build` runs.
    build: Option<crate::build::Build>,
    /// The builds this session has begun (the `buildId` of the next is one more).
    builds: u64,
    /// Provisional (#448, ADR 0043 addendum, step 2): the scope this session was opened on (`openScope` with `open: true`), or that a
    /// `load` restored: the part of the graph it does not hold (stubs, boundary edges), the store revision it was read at. Beside
    /// the snapshot, never in it (an `export` stamps it into the snapshot it hands out, `load` takes it out again). `None` for every
    /// ordinary session, whose answers are then unchanged. A new `import` makes the session ordinary again.
    partial: Option<std::sync::Arc<arqlet_model::PartialScope>>,
    /// Provisional (#590): the byte cap of this session in the portable model of `crate::cap` (`None`: none, and then nothing of
    /// it runs). Set when the session is opened or by `sessionLimit`.
    max_bytes: Option<u64>,
    /// Set while a capped request runs, so that the requests it makes of itself are not held to the cap again.
    in_cap: bool,
    /// The refusal a hook inside a request made (an import or load that is over the cap once its graph is read); the answer of
    /// the request is replaced by it.
    refused: Option<Value>,
    /// The size of the session in the model (without the open batch), for the state `publish_key` names.
    model_memo: Option<((u64, u64, u64, u64, bool, usize, u64), u64)>,
    /// A batch that a commit applied, kept (while the session has a cap) in case the commit is undone.
    spent_batch: Option<crate::batch::Batch>,
    /// Provisional (ADR 0046, stage 1): the bytes beside a framed request (`run_framed`).
    framed: Framed,
    /// Provisional (ADR 0057, D1): the revisions this session holds for its host (`hold`), shared with the revisions made from it.
    holds: crate::holds::Holds,
    /// Provisional (ADR 0057, D1): how many revisions may be held (`holdBudget`; a store sets its own before every request).
    hold_limits: HoldLimits,
    /// Provisional (ADR 0057, D3): set on a revision a hold keeps (its own session, which never changes): its row hashes are kept.
    held: bool,
    /// Provisional (ADR 0057, D3): the row hashes of a held revision (empty and unused anywhere else).
    row_hashes: crate::rows::RowHashes,
}

/// Provisional (ADR 0057, D3): what a held revision weighs, by part (see `EngineSession::hold_parts_beside`).
#[derive(Clone, Copy, Default)]
pub(crate) struct HoldParts {
    pub base: u64,
    pub flat: u64,
    pub dense: u64,
    pub hashes: u64,
}

impl HoldParts {
    pub(crate) fn total(&self) -> u64 {
        self.base + self.flat + self.dense + self.hashes
    }
}

/// Provisional (ADR 0057, D1): the one budget of kept and held revisions as a hold sees it: the most revisions and bytes, and what
/// the store already keeps for reads that name a revision (none in a session of its own).
#[derive(Clone, Copy)]
pub(crate) struct HoldLimits {
    pub count: u64,
    pub bytes: u64,
    pub kept_count: usize,
    pub kept_bytes: u64,
}

impl Default for HoldLimits {
    fn default() -> Self {
        HoldLimits {
            count: 0,
            bytes: u64::MAX,
            kept_count: 0,
            kept_bytes: 0,
        }
    }
}

/// The fields the text reading of `import` needs besides the import's own; everything else (the graph too) is skipped unparsed.
#[derive(serde::Deserialize)]
struct ImportHead {
    op: Option<String>,
    scene: Option<Value>,
    timings: Option<Value>,
    layout: Option<Value>,
    bytes: Option<Value>,
    #[serde(rename = "graphForm")]
    graph_form: Option<Value>,
}

/// The head of a request the text reading of `import` takes, or `None` when the request goes the general way. One definition for
/// `import_text` and for the gate of the compact file reader (#600): the file is read into the columns only where this reading will
/// take the result, so a head the two readings read differently (a repeated key, an escaped `op`) is never left without its graph.
fn import_head(input: &str, strip_timings: bool) -> Option<ImportHead> {
    // An import that names `nextMark` (#250) goes the general way, which takes it out of the request. `graphForm` (#605, #839)
    // does not: the general way parses the whole request into a `Value` tree, the largest block of an import's peak.
    if !input.contains("\"import\"")
        || input.contains("\"nextMark\"")
        || !crate::protocol::is_object_text(input)
    {
        return None;
    }
    let head: ImportHead = serde_json::from_str(input).ok()?;
    if head.op.as_deref() != Some("import") || (head.timings.is_some() && !strip_timings) {
        return None;
    }
    Some(head)
}

/// The buffer of a framed call: the snapshot file a `load` reads (already decoded and checked), and the one an `export` wrote.
#[derive(Default)]
struct Framed {
    /// Set while `run_framed` runs; only then may `bytes: true` and `format: "binary"` be used.
    active: bool,
    decoded: Option<arqlet_model::binary::Decoded>,
    /// The graph file an `import` with `bytes: true` reads (ADR 0046 stage 2), already decoded.
    graph: Option<arqlet_model::Graph>,
    /// Provisional (#600, ADR 0059): the same file read straight into the compact columns (`import_stream`), when the request is of the
    /// plain shape; then `graph` is empty and `import_text` takes this.
    streamed: Option<(Snapshot, crate::deferred::Initial, (usize, usize, usize))>,
    /// Provisional (#600): a snapshot file with a pending layout read the same way (`load` with `bytes: true` and `graphForm:
    /// "compact"`): the file's other parts, the session's view of the whole graph and its first layout. `decoded` is then empty.
    streamed_load: Option<(Snapshot, crate::deferred::Initial, (usize, usize, usize))>,
    /// The checkpoint file a `build` `resume` with `bytes: true` reads (#838), already decoded.
    checkpoint: Option<arqlet_model::binary::Checkpoint>,
    /// The lookup index an `openIndex` with `bytes: true` reads (#838), already decoded.
    index: Option<arqlet_model::lookup::LookupIndex>,
    /// Provisional (#600, ADR 0046 stage 3): the rows of the diff pages a `rowsToChange` with `bytes: true` reads, as JSON rows.
    rows: Option<Vec<Value>>,
    out: Option<Vec<u8>>,
    /// Set while `export_stream` runs: an `export` with `format: "binary"` makes a writer (`writer`) instead of the file (`out`).
    stream: bool,
    writer: Option<RecordWriter>,
}

/// Provisional (#911): what `EngineSession::export_stream` gives the file in: chunks, on demand.
pub type RecordWriter = arqlet_model::binary::RecordWriter<Snapshot>;

/// What an `export` made of the snapshot file: the bytes, or (`export_stream`) the writer that gives them in chunks.
enum Record {
    Bytes(Vec<u8>),
    Stream(RecordWriter),
}

/// Provisional (#911): a snapshot file that is fed in chunks and read as it comes (`EngineSession::record_loader`), checked against
/// the limits of the request and the byte cap of the session as soon as the file says what it holds (its header and table), before
/// its body is read. A refusal is the answer text of the framed `load`.
pub struct RecordLoader {
    reader: arqlet_model::binary::SnapshotReader,
    refused: Option<String>,
    cap: Option<u64>,
    held: u64,
}

impl RecordLoader {
    /// The next piece of the file, in order. An `Err` is final; the session that the loader came from is not changed by any piece.
    pub fn feed(&mut self, piece: &[u8]) -> Result<(), String> {
        if let Some(refusal) = &self.refused {
            return Err(refusal.clone());
        }
        let result = self.reader.feed(piece);
        // The claim grows as the graphs are read (#982), so it is looked at after every piece.
        let tells_size = match &result {
            Ok(()) => true,
            Err(e) => e.kind == arqlet_model::binary::ErrorKind::TooLarge,
        };
        let mut over = None;
        if let (true, Some(claim), Some(cap)) = (tells_size, self.reader.claimed(), self.cap) {
            let bound = crate::binary::claimed_model(&claim);
            if bound > cap && bound > self.held {
                over = Some(crate::cap::refusal(bound, cap, self.held).to_string());
            }
        }
        let result = match over {
            Some(refusal) => Err(refusal),
            None => result.map_err(|e| crate::binary::refusal(&e).to_string()),
        };
        if let Err(refusal) = &result {
            self.refused = Some(refusal.clone());
        }
        result
    }

    /// Makes the loader refuse every piece and the end with `refusal` (the answer text), as a host does for a stream it will not open.
    pub fn refuse(&mut self, refusal: String) {
        self.refused = Some(refusal);
    }

    /// The snapshot, once every piece has been fed; hand it to `EngineSession::run_loaded`.
    pub fn finish(self) -> Result<arqlet_model::binary::Decoded, String> {
        if let Some(refusal) = self.refused {
            return Err(refusal);
        }
        self.reader
            .finish()
            .map_err(|e| crate::binary::refusal(&e).to_string())
    }
}

/// What a capped request puts back when it is refused after it ran (#590): the parts it changes that are shared or cheap to hold.
/// Caches (the query store, columns, the overview's results, the id tables) are made again, not put back.
struct Backup {
    snapshot: SnapSlot,
    content: crate::content::Content,
    log: crate::changes::ChangeLog,
    pending: Option<Pending>,
    next_mark: u64,
    kept: Option<Vec<(u64, Snapshot)>>,
    partial: Option<std::sync::Arc<arqlet_model::PartialScope>>,
    view_mark: Option<ViewMark>,
    unvalidated: Option<std::sync::Weak<arqlet_model::SourceGraph>>,
    revision_key: Option<RevisionKey>,
    /// How many stagings `staging_out` held (`None`: it records none).
    staging_len: Option<usize>,
}

/// Provisional (#354): a host's opaque key for the content of a source graph, bound to the graph it was recorded for (not kept
/// alive by it: the pointer of a graph that is gone cannot be taken by another while the `Weak` holds its allocation) and to
/// its size.
#[derive(Clone)]
struct RevisionKey {
    key: String,
    graph: std::sync::Weak<arqlet_model::Graph>,
    nodes: usize,
    edges: usize,
}

/// A `RevisionKey` without its `Weak`, while a patch runs (the graph's address stands for it).
struct HeldKey {
    /// The snapshot's revision when the key was let go of: the key comes back only for that revision.
    revision: u64,
    key: String,
    address: usize,
    nodes: usize,
    edges: usize,
}

/// `Cell<Option<usize>>` that is `Sync` (#353: a session is read by several threads at once): the value `usize::MAX` stands for
/// none (a weight that large does not occur).
#[derive(Default)]
struct WeightRest(std::sync::atomic::AtomicUsize);

impl WeightRest {
    fn get(&self) -> Option<usize> {
        match self.0.load(std::sync::atomic::Ordering::Relaxed) {
            usize::MAX => None,
            n => Some(n),
        }
    }
    fn set(&self, value: Option<usize>) {
        self.0.store(
            value.map_or(usize::MAX, |n| n.min(usize::MAX - 1)),
            std::sync::atomic::Ordering::Relaxed,
        );
    }
}

/// A snapshot that left its source out (`sourceDigest`, no `sourceGraph`) gets it back from `source` for a session's `load`
/// (#250), after the fingerprint is checked, as `protocol::attach_source` does for a stateless request. A whole snapshot
/// keeps its own graph (a `source` beside it is ignored).
fn attach_lean_source(
    snapshot: &mut Snapshot,
    source: Option<arqlet_model::Graph>,
) -> Result<(), String> {
    let Some(digest) = snapshot.source_digest.clone() else {
        return Ok(());
    };
    if snapshot.source_graph.is_some() {
        snapshot.source_digest = None;
        return Ok(());
    }
    let mut graph = source.ok_or(
        "The snapshot left its source graph out (sourceDigest): send that graph as source",
    )?;
    crate::resolved_source(&mut graph);
    if arqlet_model::source_digest(&graph) != digest {
        return Err("The source does not match the snapshot's sourceDigest".into());
    }
    graph.shrink_to_fit();
    snapshot.source_graph = Some(std::sync::Arc::new(graph));
    snapshot.source_digest = None;
    Ok(())
}

/// Provisional (#827): the session state of a snapshot exported with its first layout pending (`pending_limit`): the import it
/// was made by, deferred again from its source graph, with the revisions, the counts and the open ends the snapshot names.
fn reopen_pending(mut stored: Snapshot) -> Result<(Snapshot, crate::deferred::Initial), String> {
    let limit = stored.pending_limit.take().unwrap_or_default();
    // The graph is taken out of the snapshot, so that it is not copied to be owned.
    let shared = match (stored.full_graph.take(), stored.source_graph.take()) {
        (Some(full), _) => full.flat().clone(),
        (None, Some(source)) => source,
        (None, None) => {
            return Err("A snapshot with a pending layout needs its source graph".into())
        }
    };
    let graph = std::sync::Arc::try_unwrap(shared).unwrap_or_else(|shared| (*shared).clone());
    let (snapshot, initial) = crate::defer_import(graph, limit, &stored.options)?;
    Ok((reopened_from(stored, snapshot), initial))
}

/// What a reopened snapshot takes over from the stored one: its revisions, the unresolved edges it omitted and its open ends.
fn reopened_from(stored: Snapshot, mut snapshot: Snapshot) -> Snapshot {
    snapshot.revision = stored.revision;
    snapshot.base_revision = stored.base_revision;
    snapshot.layout_version = stored.layout_version;
    snapshot.omitted_unresolved_edges = stored.omitted_unresolved_edges;
    snapshot.open_edges = stored.open_edges;
    snapshot
}

/// A snapshot with nothing in it, for a request to be read against before the session's own is handed to it (#248).
pub(crate) fn empty_snapshot() -> Snapshot {
    serde_json::from_str(
        r#"{"schemaVersion":1,"engineVersion":"","revision":0,"baseRevision":null,"graph":{"nodes":[],"edges":[]},"boxes":{},"routes":[],"recomputedContainers":[],"omittedUnresolvedEdges":0}"#,
    )
    .expect("an empty snapshot reads")
}

/// ADR 0041 step e: the view graph of a bounded session (the snapshot's `source_graph`) as the last layout made it from the whole
/// graph and the selection (`restrict`, or `patch::bounded::refresh_view`, which equals it), and the revision of that drawing: the
/// view the next layout refreshes from what changed since, instead of restricting the whole graph again. Valid while the
/// snapshot's view is that very graph (the mark holds it weakly, so the address is the allocation's) and the pending set starts at
/// that revision.
#[derive(Clone)]
struct ViewMark {
    view: std::sync::Weak<arqlet_model::Graph>,
    revision: u64,
}

/// What a deferred patch changes in the snapshot, to put back when a later part of the same `change` is refused.
struct Stash {
    /// #521: set when the patch was applied to the chunked whole graph of a bounded view (`patch::bounded`): the id tables the
    /// session had before, to make them again (`full_graph` is the previous revision, which this holds).
    undo: Option<crate::patch::bounded::Undo>,
    full_graph: Option<std::sync::Arc<arqlet_model::SourceGraph>>,
    source_graph: Option<std::sync::Arc<arqlet_model::Graph>>,
    structure: Option<std::sync::Arc<arqlet_model::ViewStructure>>,
    omitted: usize,
    revision: u64,
    pending: Option<Pending>,
}

// Tests: the chunked source of deferred writes (ADR 0053, slice 4) is switched off on this thread (the flat path runs: the twin the
// tests compare with).
#[cfg(test)]
thread_local! {
    static CHUNKS_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(crate) fn disable_chunks_for_tests(off: bool) {
    CHUNKS_OFF.with(|c| c.set(off));
}

/// Provisional (ADR 0053, slice 4): the deferred writes of a stretch that take the flat path before the chunked state starts. The
/// chunks cost about 1,400 Minstr (180k nodes, `benchmarks/results/node-writes-chunks-20261214.md`) on the first write and the first
/// flat read, a flat deferred write about 330: starting after four of them bounds the loss of a stretch that ends there at about
/// two times, and a stretch of one write per layout costs what it did.
/// Provisional (ADR 0054, S1): the share of the live elements of a chunked source, in thousandths, that the writes since its last
/// fold may touch before the answers of the writes recommend one (`foldRecommended`). Set from the measurement
/// `benchmarks/results/fold-s1-20261216.md`.
pub const FOLD_RECOMMEND_PER_MILLE: u64 = 50;

/// Provisional (ADR 0054, S1): what a chunked source holds (`EngineSession::fold_state`).
struct FoldState {
    delta: u64,
    live: u64,
    dead: u64,
    positions: u64,
}

/// The chunks of the node and edge lists at one moment (`EngineSession::fold_base`).
struct FoldBase {
    nodes: arqlet_model::chunked::ChunkMarks<arqlet_model::Node>,
    edges: arqlet_model::chunked::ChunkMarks<arqlet_model::Edge>,
}

/// Provisional (#550): the index of the flat source a session made chunked, with the chunks of that moment.
struct IndexBase {
    index: std::sync::Arc<arqlet_model::GraphIndex>,
    nodes: arqlet_model::chunked::ChunkMarks<arqlet_model::Node>,
    edges: arqlet_model::chunked::ChunkMarks<arqlet_model::Edge>,
    lineage: std::sync::Weak<()>,
}

/// Provisional (ADR 0054, S1): the share of the positions of a chunked source, in thousandths, that tombstones may take before the
/// answers of the writes recommend a compaction (`compactRecommended`). Set from `benchmarks/results/fold-s1-20261216.md`.
pub const COMPACT_RECOMMEND_PER_MILLE: u64 = 50;

impl FoldState {
    /// Whether the touched elements are past their share of the live ones (`u64` throughout: `usize` is 32 bits in WASM).
    fn fold_due(&self) -> bool {
        self.delta > 0
            && self.delta.saturating_mul(1000)
                >= self.live.max(1).saturating_mul(FOLD_RECOMMEND_PER_MILLE)
    }

    /// Whether the tombstones are past their share of the positions.
    fn compact_due(&self) -> bool {
        self.dead > 0
            && self.dead.saturating_mul(1000)
                >= self
                    .positions
                    .max(1)
                    .saturating_mul(COMPACT_RECOMMEND_PER_MILLE)
    }
}

/// The elements a patch touches: added, changed and removed nodes and edges, as named (a removed node's own edges are not counted).
fn patch_elements(patch: &arqlet_model::GraphPatch) -> u64 {
    (patch.nodes.len()
        + patch.edges.len()
        + patch.change_nodes.len()
        + patch.change_edges.len()
        + patch.remove_nodes.len()
        + patch.remove_edges.len()) as u64
}

const CHUNK_AFTER: u32 = 4;

#[cfg(test)]
thread_local! {
    static CHUNK_AFTER_TEST: std::cell::Cell<u32> = const { std::cell::Cell::new(CHUNK_AFTER) };
}

/// Tests: the number of flat deferred writes before the chunks start (0: with the first write).
/// A test that sets it exercises the chunks, so a flat session's deferred writes do not take the in-place path on this thread
/// (`in_place_deferred_applies`: #528, where a write in place and the chunks compete).
#[cfg(test)]
pub(crate) fn set_chunk_after_for_tests(n: u32) {
    CHUNK_AFTER_TEST.with(|c| c.set(n));
    FLAT_IN_PLACE_OFF.with(|c| c.set(true));
}

#[cfg(test)]
thread_local! {
    static FLAT_IN_PLACE_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Tests: a flat session's (no communities) deferred writes are left to the chunks on this thread.
fn flat_in_place_off() -> bool {
    #[cfg(test)]
    {
        FLAT_IN_PLACE_OFF.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        false
    }
}

fn chunk_after() -> u32 {
    #[cfg(test)]
    {
        CHUNK_AFTER_TEST.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        CHUNK_AFTER
    }
}

#[cfg(test)]
thread_local! {
    static IN_PLACE_DEFER_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Tests: deferred writes do not take the in-place path (the copying path runs: the twin the tests compare with).
#[cfg(test)]
pub(crate) fn disable_in_place_defer_for_tests(off: bool) {
    IN_PLACE_DEFER_OFF.with(|c| c.set(off));
}

fn in_place_defer_disabled() -> bool {
    #[cfg(test)]
    {
        IN_PLACE_DEFER_OFF.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        false
    }
}

fn chunks_disabled() -> bool {
    #[cfg(test)]
    {
        CHUNKS_OFF.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        false
    }
}

/// How many snapshots `keep` holds unless the request names a limit.
const KEEP_LIMIT: usize = 32;

/// The answer of an `export` of a graph file: the bytes beside `{ok: true, bytes: true}`, with the id index `LKUP` when the request
/// has `lookup: true` (provisional, #600); a refused write is the refusal of the codec.
fn graph_file_answer(
    v: &Value,
    written: Result<Vec<u8>, arqlet_model::binary::BinaryError>,
) -> (Value, Option<Record>) {
    let with_index = written.and_then(|bytes| {
        if v["lookup"] == true {
            arqlet_model::binary::add_lookup(&bytes, &arqlet_model::binary::DecodeLimits::default())
        } else {
            Ok(bytes)
        }
    });
    match with_index {
        Ok(bytes) => (
            json!({"ok": true, "bytes": true}),
            Some(Record::Bytes(bytes)),
        ),
        Err(e) => (crate::binary::refusal(&e), None),
    }
}

impl EngineSession {
    /// An empty session; `import` or `load` starts it.
    pub fn new() -> Self {
        Self::default()
    }

    /// Lets go of what the snapshot keeps to avoid deriving its structure again (`Snapshot::structure`: the structured view of
    /// the source graph and its index, about as large as the graph itself), before a request that replaces the source graph
    /// and derives its own (an import, a patch). The snapshot and its answers stay the same; the next view that needs the
    /// structure derives it again, as after a `load`. Held through such a request, it would sit beside the new graph's
    /// at the peak (#248).
    fn release_structure(&mut self) {
        self.release_structure_unless_patchable(false);
    }

    /// `release_structure`, except that with `patching` a structure the incremental patch builds on (#260: it updates
    /// the structure and its index instead of deriving them from the whole graph) is kept.
    fn release_structure_unless_patchable(&mut self, patching: bool) {
        if patching
            && self
                .snapshot
                .as_ref()
                .is_some_and(crate::patch::builds_on_structure)
        {
            return;
        }
        // (`as_mut` copies a shared snapshot: only when there is a structure to drop.)
        if self
            .snapshot
            .as_ref()
            .is_some_and(|s| s.structure.is_some())
        {
            if let Some(snapshot) = self.snapshot.as_mut() {
                snapshot.structure = None;
            }
        }
    }

    /// The session's snapshot, if it has one. A layout that deferred patches left pending is made first (#294), so the
    /// snapshot is always one whole drawing of its graph, never the new source graph beside an older drawing; `None` when
    /// that layout fails (the session keeps its state). `layout_pending` tells without making it.
    pub fn snapshot(&mut self) -> Option<&Snapshot> {
        self.weight_rest.set(None);
        if self.lay_out_pending().is_err() {
            return None;
        }
        self.snapshot.as_ref()
    }

    /// Provisional (#318): whether the query store's index is kept (it is built by the first query after a change).
    pub fn query_index_kept(&self) -> bool {
        self.query_cache.is_built()
    }

    /// Provisional (#314): how often the query index was built from scratch, carried over a patch, or dropped at one.
    pub fn query_index_stats(&self) -> crate::query::CacheStats {
        self.query_cache.stats()
    }

    /// Provisional (#344; tests and debugging): whether the row maps and property indexes the query store kept equal a fresh
    /// build from the session's graph and content. `Err` names the first difference.
    #[doc(hidden)]
    pub fn verify_query_index(&self) -> Result<(), String> {
        match self.snapshot.as_ref() {
            Some(snapshot) => self.query_cache.verify(snapshot, &self.content),
            None => Ok(()),
        }
    }

    /// Tests: the whole graph in chunks that an unbounded session holds while deferred writes are pending (ADR 0053, slice 4).
    #[cfg(test)]
    pub(crate) fn chunked_whole(&self) -> Option<std::sync::Arc<arqlet_model::SourceGraph>> {
        self.snapshot
            .as_ref()
            .filter(|s| s.chunked_pending())
            .and_then(|s| s.full_graph.clone())
    }

    /// Tests: the id tables the session keeps for its whole graph (if it keeps any for the graph it has) equal a fresh build.
    #[cfg(test)]
    pub(crate) fn verify_graph_ids(&self) -> Result<(), String> {
        let (Some(ids), Some(arc)) = (
            self.graph_ids.as_ref(),
            self.snapshot.as_ref().and_then(|s| s.whole_arc()),
        ) else {
            return Ok(());
        };
        // The tables of a chunked whole graph describe the chunks (positions are those of the flat form).
        let chunked = self.snapshot.as_ref().and_then(|s| s.full_graph.as_ref());
        if let Some(full) = chunked.filter(|f| f.has_tombstones() && ids.describes_source(f)) {
            // With tombstones (#778) the positions are those of the lists, the dead ones included.
            ids.agrees_with_source(full)?;
            if let Some(adj) = &self.chunk_adj {
                if adj.describes(full) {
                    adj.verify(full, ids)?;
                }
            }
            return Ok(());
        }
        if chunked.is_some_and(|full| ids.describes_source(full)) {
            return ids.agrees_with(arc);
        }
        if !ids.describes(arc) {
            return Ok(());
        }
        ids.agrees_with(arc)
    }

    /// Provisional (#352; tests and debugging): `neighbourhood`, `details` and `find` answered over the whole graph, by the
    /// functions that build what they need for the request, with the session's snapshot and content: what the session's own
    /// answer from its kept structures must equal, byte for byte. Any other operation is refused.
    #[doc(hidden)]
    pub fn read_whole_graph(&self, v: &Value) -> Value {
        let result = match (self.snapshot.as_ref(), v["op"].as_str()) {
            (None, _) => Err("The session has no view yet: import or load one first.".to_string()),
            (Some(s), Some("neighbourhood")) => crate::trace::neighbourhood_on(s, v),
            (Some(s), Some("trace")) => crate::trace::trace_on(s, v),
            (Some(s), Some("details")) => {
                crate::details::details_on_with(s, v, Some(&self.content))
            }
            (Some(s), Some("find")) => crate::find::find_on_with(s, v, Some(&self.content)),
            _ => Err("Not a read of this kind".to_string()),
        };
        result.unwrap_or_else(|error| crate::protocol::error_answer(&error))
    }

    /// Provisional (#344 item 7; tests): a smaller limit of work (nodes times keys) for `index` than the real one.
    #[doc(hidden)]
    pub fn set_index_cap_for_tests(&mut self, cap: usize) {
        self.query_cache.set_cap_for_tests(cap);
    }

    /// Provisional (#344; tests): forgets the query store's index, so that the next query builds it from scratch.
    #[doc(hidden)]
    pub fn drop_query_index(&mut self) {
        self.query_cache.clear();
    }

    /// Provisional (#366): the session records the staging of every patch it applies (`take_staged`).
    pub(crate) fn record_staging(&mut self) {
        self.staging_out.get_or_insert_with(Vec::new);
    }

    /// Provisional (#366): the stagings recorded since the last call, in the order the patches ran.
    pub(crate) fn take_staged(&mut self) -> Vec<std::sync::Arc<crate::patch::Staged>> {
        self.staging_out
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    /// Provisional (#366): `run` for a `patch` whose staging (the patch applied to the whole graph, which does not depend on the
    /// view) was made already for the same graph and patch, by the source's writer: the view takes it instead of applying the
    /// patch to a copy of the whole graph again. A staging that does not fit the graph (another edge count before) is
    /// not used and the patch is staged here; the answer is the one `run` gives either way.
    pub(crate) fn run_with_staging(
        &mut self,
        input: &str,
        staged: std::sync::Arc<crate::patch::Staged>,
    ) -> String {
        self.staging_in = Some(staged);
        let answer = self.run(input);
        self.staging_in = None;
        answer
    }

    /// Whether a deferred layout is pending (`layoutPending` of the answers).
    pub fn layout_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// Provisional (ADR 0033 step 2): the session part of a view over a shared source (`crate::views`): starts on the snapshot an
    /// import of the source's graph gave and answers as that import does (state, scene and counts of a bounded selection).
    pub(crate) fn start_view(
        &mut self,
        snapshot: Snapshot,
        with_scene: bool,
    ) -> Result<Value, String> {
        self.load(snapshot);
        let mut answer = self.summary(with_scene)?;
        self.add_import_counts(&mut answer);
        Ok(answer)
    }

    /// `start_view` for a view that opens without laying out (`layout: "defer"`, #350): the placeholder snapshot of the
    /// import and its first layout pending; the layout is made by the first request that needs the drawing.
    pub(crate) fn start_view_deferred(
        &mut self,
        snapshot: Snapshot,
        initial: crate::deferred::Initial,
        with_scene: bool,
    ) -> Result<Value, String> {
        self.load(snapshot);
        self.pending = Some(Pending::first(initial));
        let mut answer = self.summary(with_scene)?;
        self.add_import_counts(&mut answer);
        Ok(answer)
    }

    /// Takes over what a view's cache built (see `QueryCache::adopt`), checked against this session's graph and content.
    pub(crate) fn adopt_reads(&mut self, view: &crate::query::QueryCache) {
        if let Some(s) = self.snapshot.as_ref() {
            self.query_cache.adopt(view, s.whole_graph(), &self.content);
        }
    }

    /// Whether the view's first layout (or one a patch deferred) is still to be made.
    pub(crate) fn layout_is_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// The answer with the fields a pending layout adds (`details` of a placeholder says the drawing is pending).
    pub(crate) fn answer_with_pending(&self, answer: Value) -> Value {
        self.with_pending(answer)
    }

    /// The source's writer never draws: what its deferred patches recorded (ids by the thousand after many writes, and the
    /// prepared import of the first layout) is not needed and is let go after each write. The layout stays pending.
    pub(crate) fn forget_pending_changes(&mut self) {
        if let Some(p) = self.pending.as_mut() {
            *p = Pending::new(p.layout_revision, 0);
        }
    }

    /// Provisional (#366): the sequence of the last change the session logged.
    pub(crate) fn log_sequence(&self) -> u64 {
        self.log.sequence
    }

    /// Provisional (#366): the change groups after `sequence` (`changesSince`'s answer).
    pub(crate) fn changes_since(&self, sequence: u64) -> Value {
        self.log.since(sequence)
    }

    /// Provisional (#886): `changesSince` with `marks: true`.
    pub(crate) fn marks_since(&self, sequence: u64) -> Value {
        self.marks_armed
            .store(true, std::sync::atomic::Ordering::Relaxed);
        self.log.marks_since(sequence)
    }

    /// Provisional (#886): what removing nodes takes along, against the graph before the write.
    fn removal_cascade(&self, patch: &Value) -> crate::change_marks::Cascade {
        use crate::change_marks::Unknown;
        let armed = self.marks_armed.load(std::sync::atomic::Ordering::Relaxed);
        let graph = match self.snapshot.as_ref() {
            _ if !armed => Err(Unknown::NotArmed),
            Some(s) if s.compact_whole.is_none() => Ok(s.whole_ref()),
            _ => Err(Unknown::NoGraph),
        };
        crate::change_marks::Cascade::of(patch, graph)
    }

    /// Provisional (#886): the ids whose properties a `clear` or `dropKeys` of `payload` takes, found before it is applied. Empty
    /// for a payload without them; unknown before marks were asked for. (`loaded` and `evict` are not data changes: nothing.)
    fn payload_cascade(&self, payload: &Value) -> crate::change_marks::Cascade {
        use crate::change_marks::{Cascade, Unknown};
        let takes = payload.get("clear").and_then(Value::as_bool) == Some(true)
            || payload.get("dropKeys").is_some_and(|k| !k.is_null());
        if !takes {
            return Cascade::default();
        }
        if !self.marks_armed.load(std::sync::atomic::Ordering::Relaxed) {
            return Cascade::unknown(Unknown::NotArmed);
        }
        let (content_nodes, content_edges) = self.content.taken_by(payload);
        Cascade {
            content_nodes,
            content_edges,
            ..Default::default()
        }
    }

    /// Provisional (#366): the whole graph a view's drawing is of is now `graph`, a graph that differs from the one it held only
    /// where the drawing does not show it (a change outside the view's projection), or the very graph the drawing was just
    /// patched to (the view then shares the source's object instead of holding the copy its own patch made). `omitted` is the
    /// source's count of edges left out. A bounded view keeps its selection and its drawing; one that holds the whole graph
    /// keeps the drawing and drops the structure it kept for the earlier graph object.
    pub(crate) fn adopt_whole_graph(
        &mut self,
        graph: std::sync::Arc<arqlet_model::Graph>,
        full: Option<&std::sync::Arc<arqlet_model::SourceGraph>>,
        omitted: usize,
    ) {
        let Some(snapshot) = self.snapshot.as_mut() else {
            return;
        };
        snapshot.omitted_unresolved_edges = omitted;
        if snapshot.full_graph.is_some() {
            snapshot.source_bounded = Some(graph.nodes.len());
            // The source's chunked graph when it is the one `graph` is the flat form of (shared, not copied).
            snapshot.full_graph = Some(match full {
                Some(full) if full.flat_ptr_eq(&graph) => full.clone(),
                _ => std::sync::Arc::new(arqlet_model::SourceGraph::from_arc(graph)),
            });
        } else {
            snapshot.source_graph = Some(graph);
            if snapshot.structure.is_some() {
                snapshot.structure = None;
            }
        }
        self.columns = None;
        self.weight_rest.set(None);
    }

    /// The snapshot as it is (no layout is pending in a view).
    pub(crate) fn snapshot_ref(&self) -> Option<&Snapshot> {
        self.snapshot.as_ref()
    }

    /// The parts a view reads through, beside its snapshot: the content and the query store of the source's writer.
    pub(crate) fn content_ref(&self) -> &crate::content::Content {
        &self.content
    }

    /// Provisional (#508, measurements): the marks of on-demand loading, shared by `Arc` with the revisions made from this session.
    #[doc(hidden)]
    pub fn loaded_marks(&self) -> Option<std::sync::Arc<crate::content::Loaded>> {
        self.content.loaded.clone()
    }

    /// Provisional (#507, measurements): a deep copy of the snapshot as the in-place path would have to make it beside a published
    /// revision (without a pending layout being made first).
    #[doc(hidden)]
    pub fn snapshot_copy_for_measurement(&self) -> Option<Snapshot> {
        self.snapshot.as_ref().cloned()
    }

    pub(crate) fn query_cache_ref(&self) -> &crate::query::QueryCache {
        &self.query_cache
    }

    /// Builds what a read of the query store needs (index, tree) for the snapshot, so that the views sharing it read at once.
    pub(crate) fn warm_reads(&mut self) {
        if let Some(snapshot) = self.snapshot.as_ref() {
            self.query_cache.warm(snapshot);
        }
    }

    /// A view that replaces its drawing with a rebuilt one goes on counting from the one it replaces, so that a host's
    /// `expectedRevision` and `expectedLayoutVersion` of the old drawing stay stale.
    pub(crate) fn count_on_from(&mut self, revision: u64, layout_version: u64) {
        if let Some(s) = self.snapshot.as_mut() {
            s.revision = s.revision.max(revision);
            s.layout_version = s.layout_version.max(layout_version);
        }
    }

    /// `heap_estimate` of a view: its own parts, not the whole graph and the query structures it shares with its source.
    pub(crate) fn heap_estimate_beside(
        &self,
        shared: Option<&std::sync::Arc<arqlet_model::Graph>>,
        shared_full: Option<&std::sync::Arc<arqlet_model::SourceGraph>>,
    ) -> usize {
        self.heap_estimate_rest_beside(shared, shared_full)
            + self.query_cache.heap_bytes_unshared()
            + self.batch_heap()
    }

    /// Provisional (#488): the parts of a lens view's session beside its source's graph, by name: the overview session's
    /// own, the rest of the session (snapshot, kept snapshots, content) and the query structures.
    pub(crate) fn lens_heap_parts(
        &self,
        shared: Option<&std::sync::Arc<arqlet_model::Graph>>,
        shared_full: Option<&std::sync::Arc<arqlet_model::SourceGraph>>,
    ) -> Vec<(&'static str, usize)> {
        let mut parts = self.overview.heap_parts_beside(shared);
        parts.push((
            "snapshotAndRest",
            self.heap_estimate_rest_beside(shared, shared_full)
                - self.overview.heap_estimate_beside(shared),
        ));
        parts.push(("queryCache", self.query_cache.heap_bytes_unshared()));
        parts
    }

    /// Starts the session on a snapshot (a hand-over from another engine, or a saved one).
    pub fn load(&mut self, snapshot: Snapshot) {
        self.weight_rest.set(None);
        self.query_cache.clear();
        self.unvalidated = snapshot.full_graph.as_ref().map(std::sync::Arc::downgrade);
        self.snapshot.set(snapshot);

        self.lens_view = None;
        self.lens_views.clear();
        self.columns = None;
        self.pending = None;
        self.kept.clear();
    }

    /// `keep`: the current snapshot under a mark (the last one again while the snapshot is unchanged).
    fn keep(&mut self, v: &Value) -> Result<Value, String> {
        let limit = match v.get("limit") {
            None => KEEP_LIMIT,
            Some(l) => l
                .as_u64()
                .filter(|l| (1..=1000).contains(l))
                .ok_or("keep limit must be a whole number from 1 to 1000")?
                as usize,
        };
        let current = self.current()?;
        let same = self.kept.last().filter(|(_, s)| {
            s.revision == current.revision && s.layout_version == current.layout_version
        });
        let mark = match same {
            Some((mark, _)) => *mark,
            None => {
                let snapshot = current.clone();
                self.next_mark = self.next_mark.wrapping_add(1);
                self.kept.push((self.next_mark, snapshot));
                self.next_mark
            }
        };
        if self.kept.len() > limit {
            let drop = self.kept.len() - limit;
            self.kept.drain(..drop);
        }
        Ok(json!({"ok": true, "mark": mark, "kept": self.kept.len()}))
    }

    /// `recall`: the kept snapshot of `mark` becomes current, with the next layout version.
    fn recall(&mut self, v: &Value, with_scene: bool) -> Result<Value, String> {
        let mark = v["mark"].as_u64().ok_or("recall needs a mark")?;
        let current = self.current()?;
        let (revision, layout_version) = (current.revision, current.layout_version);
        let Some((_, kept)) = self.kept.iter().find(|(m, _)| *m == mark) else {
            return Ok(json!({"ok": false, "evicted": true,
                "error": format!("The snapshot of mark {mark} is no longer kept")}));
        };
        if kept.revision != revision {
            return Ok(json!({"ok": false, "changed": true,
                "error": format!("The graph changed since mark {mark} (revision {} to {revision})", kept.revision)}));
        }
        let mut restored = kept.clone();
        restored.layout_version = layout_version
            .checked_add(1)
            .ok_or("Layout version overflow")?;
        self.snapshot.set(restored);

        self.lens_view = None;
        self.lens_views.clear();
        self.columns = None;
        self.summary(with_scene)
    }

    /// The scene's columns of the last `columns` request, valid until the snapshot changes (provisional, ADR 0019
    /// step 4). A host that views them as memory must not keep the view across a change of this session.
    pub fn columns(&self) -> Option<&crate::columns::SceneColumns> {
        self.columns.as_ref()
    }

    /// Provisional (#430): one `overview` request on a graph that is a shared object (a lens view's source graph, no copy); `graph`
    /// is handed over as a request's `graph` is (the first time, and again when the source's graph changed), `None` keeps the
    /// session's. The answer is the one a request with the same graph gives.
    pub(crate) fn run_overview_shared(
        &mut self,
        request: &Value,
        graph: Option<(
            std::sync::Arc<arqlet_model::Graph>,
            std::sync::Arc<crate::overview::RevisionDerived>,
        )>,
        lens: Option<(&str, Value)>,
    ) -> Value {
        let threads = request["threads"]
            .as_u64()
            .unwrap_or(1)
            .clamp(1, crate::MAX_THREADS as u64) as usize;
        let answer = self.overview.run_arc_derived(
            request,
            graph.map(|(graph, derived)| (graph, Some(derived))),
            threads,
            lens,
        );
        // The caller hands the lens with every request: the session keeps none of it.
        self.overview.forget_lenses();
        answer
    }

    /// Provisional (#376): `find` or `details` of a lens view, in the lens's terms (`overview::reads`), from the overview's hierarchy and
    /// the source's `content`.
    pub(crate) fn lens_read(
        &self,
        op: &str,
        request: &Value,
        content: &crate::content::Content,
    ) -> Result<Value, String> {
        match op {
            "find" => self.overview.lens_find(request, content),
            _ => self.overview.lens_details(request, content),
        }
    }

    /// Provisional (#356): the places of the last overview, to carry into another view (`overview::carry_nodes`).
    pub(crate) fn overview_carry_nodes(&self) -> Result<Value, String> {
        self.overview.carry_nodes()
    }

    /// Provisional (#513): (entries, hits, misses) of the overview's result cache.
    pub fn overview_cache_stats(&self) -> (usize, u64, u64) {
        self.overview.result_cache_stats()
    }

    /// Provisional (#513): a lens view's results are of the source revision it was caught up to; another revision drops them.
    pub(crate) fn drop_overview_results(&mut self) {
        self.overview.drop_results();
    }

    pub(crate) fn overview_state(&self) -> Option<Value> {
        self.overview.export_state()
    }

    pub(crate) fn restore_overview(
        &mut self,
        graph: std::sync::Arc<arqlet_model::Graph>,
        derived: std::sync::Arc<crate::overview::RevisionDerived>,
        state: &Value,
    ) -> Result<(), String> {
        self.overview.restore(graph, Some(derived), state)
    }

    /// The numbers of the last `overview` request with `columns: true`, valid until the session's next overview request.
    pub fn overview_columns(&self) -> Option<&crate::columns::OverviewColumns> {
        self.overview.columns()
    }

    /// Provisional (#590): sets (`Some`) or removes (`None`) the byte cap of this session, in the portable model of `crate::cap`.
    /// Answers the refusal (`tooLarge`) and changes nothing when the session is over the new cap already.
    pub fn set_max_bytes(&mut self, cap: Option<u64>) -> Option<Value> {
        if let Some(cap) = cap {
            let held = self.model_total();
            if held > cap {
                return Some(crate::cap::refusal(held, cap, held));
            }
        }
        self.max_bytes = cap;
        None
    }

    /// Provisional (#590): the byte cap of this session.
    pub fn max_bytes(&self) -> Option<u64> {
        self.max_bytes
    }

    /// Provisional (#590): what the session holds in the portable model of `crate::cap`, with the open batch.
    pub fn model_bytes(&self) -> u64 {
        self.model_total()
    }

    fn model_session(&self) -> u64 {
        self.snapshot.as_ref().map_or(0, crate::cap::snapshot_model) + self.content.model_bytes()
    }

    fn model_total(&self) -> u64 {
        let key = self.publish_key();
        let session = match self.model_memo {
            Some((k, bytes)) if k == key => bytes,
            _ => self.model_session(),
        };
        session + self.model_beside()
    }

    /// The part of the model beside the snapshot and the content: the open batch, the overlay and (#1233) the scene kept for
    /// `sceneDifference`.
    fn model_beside(&self) -> u64 {
        self.batch.as_ref().map_or(0, |b| b.bytes)
            + self.overlay.bytes()
            + self.scene_held.as_ref().map_or(0, |h| h.model_bytes())
    }

    fn cap_backup(&mut self, op: &str) -> Backup {
        Backup {
            snapshot: self.snapshot.clone(),
            content: self.content.clone(),
            log: self.log.clone(),
            pending: self.pending.clone(),
            next_mark: self.next_mark,
            // Taken, not cloned: a cloned copy would double the memory of a session near its cap. `capped` puts it back.
            kept: matches!(op, "import" | "load" | "expandScope" | "refreshScope")
                .then(|| std::mem::take(&mut self.kept)),
            partial: self.partial.clone(),
            view_mark: self.view_mark.clone(),
            unvalidated: self.unvalidated.clone(),
            revision_key: self.revision_key.clone(),
            staging_len: self.staging_out.as_ref().map(Vec::len),
        }
    }

    fn cap_undo(&mut self, b: Backup) {
        self.snapshot = b.snapshot;
        self.content = b.content;
        self.log = b.log;
        self.pending = b.pending;
        self.next_mark = b.next_mark;
        if let Some(kept) = b.kept {
            self.kept = kept;
        }
        self.partial = b.partial;
        self.view_mark = b.view_mark;
        self.unvalidated = b.unvalidated;
        self.revision_key = b.revision_key;
        if let (Some(log), Some(len)) = (self.staging_out.as_mut(), b.staging_len) {
            log.truncate(len);
        }
        if let Some(batch) = self.spent_batch.take() {
            self.batch = Some(batch);
        }
        self.columns = None;
        self.graph_ids = None;
        self.weight_rest.set(None);
        self.query_cache.clear();
        self.overview.drop_results();
    }

    /// Provisional (#590): `f` is a request that may grow the session, held to the cap. `op`, `action` and `value` describe it.
    /// Refused before it runs when its own size says it cannot fit (a batch write; a patch or change that only adds); otherwise
    /// run, measured and undone when over (see `crate::cap`).
    fn capped<R>(
        &mut self,
        cap: u64,
        op: &str,
        action: Option<&str>,
        value: Option<&Value>,
        keeps: bool,
        f: impl FnOnce(&mut Self) -> R,
        refused: impl Fn(Value) -> R,
    ) -> R {
        let held = self.model_total();
        if op == "batch" && action == Some("write") {
            let wanted = value.map_or(0, crate::cap::write_model);
            if held + wanted > cap {
                return refused(crate::cap::refusal(held + wanted, cap, held));
            }
            return f(self);
        }
        if matches!(op, "patch" | "change") {
            let patch = value
                .and_then(|v| v.get("patch"))
                .filter(|p| !p.is_null())
                .and_then(|p| {
                    <arqlet_model::GraphPatch as serde::Deserialize>::deserialize(p).ok()
                });
            if let Some(patch) = patch.filter(crate::cap::patch_only_adds) {
                let wanted = crate::cap::patch_added(&patch);
                if held + wanted > cap {
                    return refused(crate::cap::refusal(held + wanted, cap, held));
                }
            }
        }
        let mut backup = self.cap_backup(op);
        let key = self.publish_key();
        let batch_before = self.batch.as_ref().map(|b| b.writes);
        self.in_cap = true;
        self.spent_batch = None;
        let answer = f(self);
        self.in_cap = false;
        if let Some(refusal) = self.refused.take() {
            self.cap_undo(backup);
            return refused(refusal);
        }
        let unchanged = self.publish_key() == key
            && self.batch.as_ref().map(|b| b.writes) == batch_before
            && self.spent_batch.is_none();
        if unchanged {
            // The kept snapshots were taken for the request; it did nothing, so they are as they were.
            if let Some(kept) = backup.kept.take() {
                self.kept = kept;
            }
            return answer;
        }
        let session = self.model_session();
        let after = session + self.model_beside();
        // A session that is over its cap already (by a request that is not held to it) may shrink: only a request that makes
        // it larger than it was, and than the cap, is refused.
        if after > cap && after > held {
            self.cap_undo(backup);
            return refused(crate::cap::refusal(after, cap, held));
        }
        self.spent_batch = None;
        if keeps {
            // A `load` with `keep: true` continues the same graph: the snapshots it was taken from stay.
            if let Some(kept) = backup.kept.take() {
                self.kept = kept;
            }
        }
        self.model_memo = Some((self.publish_key(), session));
        answer
    }

    /// The hook of an import: refuses (and says so in `refused`) when the graph read from the request is over the cap, before the
    /// layout, the snapshot and the id tables are made.
    fn import_over_cap(&mut self, graph: &arqlet_model::Graph) -> Option<Value> {
        let cap = self.max_bytes?;
        let bytes = crate::cap::graph_ref_model(arqlet_model::GraphRef::Flat(graph))
            + crate::cap::drawing_floor(graph);
        let held = self.model_total();
        // A session over its cap already may be replaced by a graph that is not larger than it.
        if bytes <= cap || bytes <= held {
            return None;
        }
        let refusal = crate::cap::refusal(bytes, cap, held);
        self.refused = Some(refusal.clone());
        Some(refusal)
    }

    /// The hook of a load, the same for the snapshot (and the content) a request brings.
    fn load_over_cap(
        &mut self,
        snapshot: &Snapshot,
        content: Option<&crate::content::Content>,
    ) -> Option<Value> {
        let cap = self.max_bytes?;
        let bytes = crate::cap::snapshot_model(snapshot) + content.map_or(0, |c| c.model_bytes());
        let held = self.model_total();
        // A session over its cap already may be replaced by a graph that is not larger than it.
        if bytes <= cap || bytes <= held {
            return None;
        }
        let refusal = crate::cap::refusal(bytes, cap, held);
        self.refused = Some(refusal.clone());
        Some(refusal)
    }

    /// `sessionLimit`: `{maxBytes: n}` sets the cap, `{maxBytes: null}` removes it, no field only reads it.
    fn session_limit(&mut self, v: &Value) -> Result<Value, String> {
        match v.get("maxBytes") {
            None => {}
            Some(Value::Null) => self.max_bytes = None,
            Some(n) => {
                let cap = n
                    .as_u64()
                    .filter(|n| *n >= 1)
                    .ok_or("maxBytes must be a whole number of at least 1, or null")?;
                if let Some(refusal) = self.set_max_bytes(Some(cap)) {
                    return Ok(refusal);
                }
            }
        }
        Ok(json!({"ok": true, "maxBytes": self.max_bytes, "bytes": self.model_total()}))
    }

    /// Runs one request given as JSON text and answers as JSON text.
    pub fn run(&mut self, input: &str) -> String {
        if let Some(cap) = self.max_bytes.filter(|_| !self.in_cap) {
            let op = crate::protocol::peek_op_early(input);
            let action = matches!(op.as_deref(), Some("batch" | "build"))
                .then(|| {
                    crate::protocol::peek_field(input, "action")
                        .as_ref()
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .flatten();
            if crate::cap::grows(op.as_deref(), action.as_deref()) {
                let value = matches!(op.as_deref(), Some("patch" | "change" | "batch"))
                    .then(|| serde_json::from_str::<Value>(input).ok())
                    .flatten();
                return self.capped(
                    cap,
                    op.as_deref().unwrap_or_default(),
                    action.as_deref(),
                    value.as_ref(),
                    op.as_deref() == Some("load")
                        && crate::protocol::peek_field(input, "keep")
                            .is_some_and(|k| k.as_bool() == Some(true)),
                    |s| s.run_plain(input),
                    |r| r.to_string(),
                );
            }
        }
        self.run_plain(input)
    }

    /// Provisional (ADR 0046, stage 1): `run` with bytes beside the request and bytes beside the answer. The request is JSON as
    /// always; `{"op": "load", "bytes": true}` reads the snapshot file in `bytes`, `{"op": "export", "format": "binary"}` answers
    /// `"bytes": true` and the file as the second part. A request that does not use the buffer is refused when it has one (a stray
    /// buffer is never ignored). A file that is refused (`badBinary`, `unsupportedFormat`, `engineMismatch`, `tooLarge`) leaves the
    /// session as it was.
    pub fn run_framed(&mut self, request: &str, bytes: &[u8]) -> (String, Option<Vec<u8>>) {
        let head: Value = serde_json::from_str(request).unwrap_or(Value::Null);
        match self.framed_with(&head, Some(request), bytes, |s| s.run(request)) {
            Ok(answered) => answered,
            Err(refusal) => (refusal.to_string(), None),
        }
    }

    /// Provisional (#930): `run_framed` for a typed request (`handle`): the buffers are those of `run_framed`, the answer a
    /// `Response`.
    pub fn handle_framed(&mut self, request: Request, bytes: &[u8]) -> (Response, Option<Vec<u8>>) {
        // A typed import carries its graph: a graph file beside it would be a second graph (`handle` takes the import).
        if matches!(request, Request::Import { .. }) {
            return (
                Response::Answer(json!({"ok": false, "error": "badRequest",
                    "reason": "handle_framed takes no import: the typed import carries its graph, send it through handle"})),
                None,
            );
        }
        let v = match self.typed_value(request) {
            Ok(v) => v,
            Err(refusal) => return (Response::Answer(refusal), None),
        };
        match self.framed_with(&v, None, bytes, |s| s.run_value(&v)) {
            Ok((answer, out)) => (Response::Answer(answer), out),
            Err(refusal) => (Response::Answer(refusal), None),
        }
    }

    /// The checks and the buffers of a framed call; `go` runs the request. `head` is the request as the checks read it.
    fn framed_with<R>(
        &mut self,
        head: &Value,
        text: Option<&str>,
        bytes: &[u8],
        go: impl FnOnce(&mut Self) -> R,
    ) -> Result<(R, Option<Vec<u8>>), Value> {
        let loads = head["op"] == "load" && head["bytes"] == true;
        let imports = head["op"] == "import" && head["bytes"] == true;
        // Provisional (#913): a column batch of the build buffer is a frame beside its `append`.
        let appends = head["op"] == "build" && head["action"] == "append" && head["bytes"] == true;
        // Provisional (#838): a checkpoint file of an open build is the buffer of a `resume`.
        let resumes = head["op"] == "build" && head["action"] == "resume" && head["bytes"] == true;
        // Provisional (#838): the index file (or the record) of an `openIndex`.
        let opens = head["op"] == "openIndex" && head["bytes"] == true;
        // Provisional (#600, ADR 0046 stage 3): the diff pages of a `rowsToChange`.
        let pages = head["op"] == "rowsToChange" && head["bytes"] == true;
        if !bytes.is_empty() && !loads && !imports && !appends && !opens && !resumes && !pages {
            return Err(json!({"ok": false, "error": "unexpectedBytes",
                "reason": "only {\"op\": \"load\", \"bytes\": true}, {\"op\": \"import\", \"bytes\": true}, {\"op\": \"openIndex\", \"bytes\": true}, {\"op\": \"rowsToChange\", \"bytes\": true}, {\"op\": \"build\", \"action\": \"append\", \"bytes\": true} and {\"op\": \"build\", \"action\": \"resume\", \"bytes\": true} take a buffer"}));
        }
        if pages {
            if bytes.is_empty() {
                return Err(json!({"ok": false, "error": "badBinary",
                    "reason": "rowsToChange with bytes: true needs the page files (kind 5 of a diffRows)"}));
            }
            let limits = Self::decode_limits(head)?;
            // The pages are read and checked first, and the rows of all of them together are limited before any is made JSON.
            let mut pages = Vec::new();
            let mut total = 0u64;
            // The strings of all pages together, summed before a page is decoded (#982), against the session's cap or, without
            // one, what one reader allows.
            let default_cap = cfg!(target_pointer_width = "32").then_some(1u64 << 31);
            let cap = self.max_bytes.or(default_cap);
            let held = cap.map_or(0, |_| self.model_total());
            let mut strings = 0u64;
            for file in
                arqlet_model::binary::split_pages(bytes).map_err(|e| crate::binary::refusal(&e))?
            {
                // The sizing reads no body: the section checksums are left to the decode.
                let unchecked = arqlet_model::binary::DecodeLimits {
                    verify_crc: false,
                    ..limits
                };
                let named = arqlet_model::binary::page_string_bytes(file, &unchecked)
                    .map_err(|e| crate::binary::refusal(&e))?;
                strings = strings.saturating_add(named);
                match cap {
                    Some(cap) if strings > cap && strings > held => {
                        return Err(crate::cap::refusal(strings, cap, held));
                    }
                    None if strings > limits.max_string_bytes => {
                        return Err(json!({"ok": false, "error": "tooLarge",
                            "reason": format!("the columns name more than {} bytes of strings", limits.max_string_bytes),
                            "section": "STRS"}));
                    }
                    _ => {}
                }
                let limits = arqlet_model::binary::DecodeLimits {
                    max_string_bytes: u64::MAX,
                    ..limits
                };
                let page = arqlet_model::binary::decode_page(file, &limits)
                    .map_err(|e| crate::binary::refusal(&e))?;
                if !page.diff {
                    return Err(json!({"ok": false, "error": "badBinary",
                        "reason": "rowsToChange takes the pages of a diffRows (with ops), not of an exportRows"}));
                }
                // The key, when there is one, does not cover the bodies' hashes; they are checked here, keyed or not.
                page.check_hashes()
                    .map_err(|e| crate::binary::refusal(&e))?;
                total += page.rows.len() as u64;
                if total > arqlet_model::binary::PAGE_MAX_ROWS {
                    return Err(json!({"ok": false, "error": "tooLarge",
                        "reason": format!("the pages hold more than {} rows together", arqlet_model::binary::PAGE_MAX_ROWS)}));
                }
                pages.push(page);
            }
            self.framed.rows = Some(
                pages
                    .iter()
                    .flat_map(|p| p.rows.iter().map(arqlet_model::binary::PageRow::to_json))
                    .collect(),
            );
        }
        if resumes {
            if bytes.is_empty() {
                return Err(json!({"ok": false, "error": "badBinary",
                    "reason": "build resume with bytes: true needs the checkpoint file"}));
            }
            // Before anything is decoded: what the file claims, in the portable model, against the build's budget and the
            // process-wide cap (a lower bound: the entities' index entries and the strings once).
            let limits = Self::decode_limits(head)?;
            let claim = arqlet_model::binary::claimed_checkpoint(bytes, &limits)
                .map_err(|e| crate::binary::refusal(&e))?;
            if let Some(refusal) = crate::build::precheck_resume(head, &claim)? {
                return Err(refusal);
            }
            self.framed.checkpoint = Some(self.read_file(
                head,
                bytes,
                arqlet_model::binary::claimed_checkpoint,
                arqlet_model::binary::decode_checkpoint,
            )?);
        }
        if opens {
            if bytes.is_empty() {
                return Err(json!({"ok": false, "error": "badBinary",
                    "reason": "openIndex with bytes: true needs the index file or the record"}));
            }
            let limits = Self::decode_limits(head)?;
            self.framed.index = Some(
                arqlet_model::binary::decode_index(bytes, &limits)
                    .map_err(|e| crate::binary::refusal(&e))?
                    .ok_or_else(|| {
                        json!({"ok": false, "error": "noIndex",
                            "reason": "the record has no lookup index (LIDX): seal the build with `index`"})
                    })?,
            );
        }
        if appends {
            if bytes.is_empty() {
                return Err(json!({"ok": false, "error": "badBinary",
                    "reason": "build append with bytes: true needs the column frame"}));
            }
            // Before the frame is decoded: an open build, its number and the budget, from the header.
            let refused = self
                .build
                .as_ref()
                .ok_or_else(|| "No build is open".to_string())
                .and_then(|b| b.precheck_frame(head, crate::build_frame::counts(bytes)));
            match refused {
                Err(error) => return Err(json!({"ok": false, "error": error})),
                Ok(Some(answer)) => return Err(answer),
                Ok(None) => {}
            }
            self.framed.graph =
                Some(crate::build_frame::decode(bytes).map_err(
                    |reason| json!({"ok": false, "error": "badBinary", "reason": reason}),
                )?);
        }
        if imports {
            if bytes.is_empty() {
                return Err(
                    json!({"ok": false, "error": "badBinary", "reason": "import with bytes: true needs the graph file"}),
                );
            }
            if head.get("graph").is_some() {
                return Err(json!({"ok": false, "error": "badRequest",
                    "reason": "import takes `graph` or `bytes: true`, not both"}));
            }
            // Provisional (#600, ADR 0059): a plain request reads the file into the compact columns; anything else, and any
            // doubt (a refusal included), takes the typed graph below, which gives its answers and refusals.
            if let Some(streamed) = self.stream_file_import(head, text, bytes) {
                self.framed.streamed = Some(streamed);
            } else {
                self.framed.graph = Some(self.read_file(
                    head,
                    bytes,
                    arqlet_model::binary::claimed_graph,
                    |b, l| arqlet_model::binary::decode_graph(b, l),
                )?);
            }
        }
        if loads {
            if bytes.is_empty() {
                return Err(
                    json!({"ok": false, "error": "badBinary", "reason": "load with bytes: true needs the snapshot file"}),
                );
            }
            // Provisional (#600): a pending snapshot read into the compact columns when the request asks for them and is plain;
            // anything else, and any doubt (a refusal included), takes the typed read below, which gives its answers.
            if let Some((decoded, streamed)) = self.stream_file_load(head, bytes) {
                self.framed.decoded = Some(decoded);
                self.framed.streamed_load = Some(streamed);
            } else {
                self.framed.decoded = Some(self.read_file(
                    head,
                    bytes,
                    arqlet_model::binary::claimed,
                    arqlet_model::binary::decode_snapshot,
                )?);
            }
        }
        self.framed.active = true;
        let answer = go(self);
        self.framed.active = false;
        self.framed.decoded = None;
        self.framed.graph = None;
        self.framed.streamed = None;
        self.framed.streamed_load = None;
        self.framed.checkpoint = None;
        self.framed.index = None;
        self.framed.rows = None;
        Ok((answer, self.framed.out.take()))
    }

    /// Provisional (#930): one typed request on the session, answered as `run` answers the same request as JSON text, and
    /// without writing or parsing JSON text: the graph of an `import` moves into the session as it is, and the other
    /// requests reach the operations as values. `Edit::resident` gives the versions an edit expects (the session's own
    /// snapshot is the one it works on; a request that carries a snapshot of its own is refused by name).
    pub fn handle(&mut self, request: Request) -> Response {
        let v = match self.typed_value(request) {
            Ok(v) => v,
            Err(refusal) => return Response::Answer(refusal),
        };
        let answer = self.run_value(&v);
        self.framed.graph = None;
        Response::Answer(answer)
    }

    /// The request as the session's operations read it (an import has its graph put beside it, as a framed import has), or
    /// the refusal of a request that brings a snapshot: a resident session works on its own, and a request that names
    /// another one would be answered about the wrong view (`Edit::resident` is the edit without one).
    fn typed_value(&mut self, mut request: Request) -> Result<Value, Value> {
        if let Some(snapshot) = request.snapshot_mut() {
            let placeholder = snapshot.graph.nodes.is_empty()
                && snapshot.graph.edges.is_empty()
                && snapshot.boxes.is_empty()
                && snapshot.routes.is_empty()
                && snapshot.revision == 0;
            if !placeholder {
                return Err(json!({"ok": false, "error": "badRequest",
                    "reason": "a resident session works on its own snapshot: a request with a snapshot of its own is refused (use Edit::resident)"}));
            }
        }
        if let Request::Import {
            graph,
            limit,
            options,
        } = request
        {
            self.framed.graph = Some(*graph);
            let mut v = json!({"op": "import", "limit": limit, "bytes": true});
            if let Some(options) = options {
                v["options"] = options;
            }
            return Ok(v);
        }
        Ok(request.to_value())
    }

    /// Provisional (#911): `run_framed` of an `export` with `format: "binary"`, with the file as a writer that gives it in chunks
    /// (`RecordWriter::next_chunk`) instead of one buffer. The answer is the one of the framed export, with `size` (the length of
    /// the file) added; the writer holds its own copy of the snapshot as it was (the view's size: the graphs are shared, not
    /// copied), so the session may change while the chunks are taken. No writer: the request was refused or is not an export of
    /// the snapshot file (`graph` files are not streamed).
    pub fn export_stream(&mut self, request: &str) -> (String, Option<RecordWriter>) {
        let head: Value = serde_json::from_str(request).unwrap_or(Value::Null);
        if head["op"] != "export" || head["format"] != "binary" || head.get("graph").is_some() {
            return (
                json!({"ok": false, "error": "badRequest",
                    "reason": "a streamed export is the snapshot file: `op` export, `format` binary, not with `graph`"})
                .to_string(),
                None,
            );
        }
        self.framed.active = true;
        self.framed.stream = true;
        let answer = self.run(request);
        self.framed.active = false;
        self.framed.stream = false;
        self.framed.out = None;
        (answer, self.framed.writer.take())
    }

    /// Provisional (#911): the reader of a snapshot file for `{"op": "load", "bytes": true}` that is fed in chunks. It knows the
    /// request's `maxFileBytes` and `verifyCrc` and the byte cap of the session as they are now. Another request gives a loader
    /// that refuses (`badRequest`).
    pub fn record_loader(&self, request: &str) -> RecordLoader {
        let head: Value = serde_json::from_str(request).unwrap_or(Value::Null);
        let refused = if head["op"] == "load" && head["bytes"] == true {
            None
        } else {
            Some(
                json!({"ok": false, "error": "badRequest",
                    "reason": "a streamed record is read by {\"op\": \"load\", \"bytes\": true}"})
                .to_string(),
            )
        };
        let (limits, refused) = match Self::decode_limits(&head) {
            Ok(limits) => (limits, refused),
            Err(refusal) => (
                arqlet_model::binary::DecodeLimits::default(),
                Some(refusal.to_string()),
            ),
        };
        // Without a cap of the session, a 32-bit build (WASM) still refuses a file whose counts claim more than its memory can hold.
        let default_cap = cfg!(target_pointer_width = "32").then_some(1u64 << 31);
        let cap = self.max_bytes.or(default_cap);
        let held = self.model_total();
        let mut limits = limits;
        // With a cap, the reader stops at what the cap allows (#982); `feed` answers that as the cap's refusal.
        if let Some(cap) = cap {
            limits.max_string_bytes = cap.max(held);
        }
        RecordLoader {
            reader: arqlet_model::binary::SnapshotReader::new(limits),
            refused,
            cap,
            held,
        }
    }

    /// Provisional (#911): the `load` of a snapshot that a `RecordLoader` read; the answer is the one of the framed load.
    pub fn run_loaded(&mut self, request: &str, decoded: arqlet_model::binary::Decoded) -> String {
        let head: Value = serde_json::from_str(request).unwrap_or(Value::Null);
        if !(head["op"] == "load" && head["bytes"] == true) {
            return json!({"ok": false, "error": "badRequest",
                "reason": "a streamed record is read by {\"op\": \"load\", \"bytes\": true}"})
            .to_string();
        }
        self.framed.decoded = Some(decoded);
        self.framed.active = true;
        let answer = self.run(request);
        self.framed.active = false;
        self.framed.decoded = None;
        answer
    }

    /// The limits a framed read takes from its request: `maxFileBytes` and `verifyCrc`.
    pub(crate) fn decode_limits(head: &Value) -> Result<arqlet_model::binary::DecodeLimits, Value> {
        let mut limits = arqlet_model::binary::DecodeLimits::default();
        let bad = |reason: &str| json!({"ok": false, "error": "badRequest", "reason": reason});
        match head.get("maxFileBytes") {
            None => {}
            Some(m) => match m.as_u64() {
                Some(max) => limits.max_bytes = limits.max_bytes.min(max),
                None => return Err(bad("maxFileBytes must be a whole number of bytes")),
            },
        }
        match head.get("verifyCrc") {
            None => {}
            Some(Value::Bool(b)) => limits.verify_crc = *b,
            Some(_) => return Err(bad("verifyCrc must be true or false")),
        }
        Ok(limits)
    }

    /// Provisional (#600, ADR 0059): the import of a graph file into the compact columns, for the plain request of the text path
    /// (`op`, `bytes`, `limit`, `scene`, `layout: "defer"`, `graphForm: "compact"`, the two file limits; no cap of the session).
    /// `None` for any other request and any doubt: the typed path then reads the same bytes.
    fn stream_file_import(
        &self,
        head: &Value,
        text: Option<&str>,
        bytes: &[u8],
    ) -> Option<(Snapshot, crate::deferred::Initial, (usize, usize, usize))> {
        // Only for a request text that `import_text` will take as it is read here (it takes the streamed import from the session):
        // the value `head` and the text can read a repeated key or an escape differently.
        import_head(text?, false)?.bytes?;
        let fields = head.as_object()?;
        const PLAIN: [&str; 8] = [
            "op",
            "bytes",
            "limit",
            "scene",
            "layout",
            "graphForm",
            "maxFileBytes",
            "verifyCrc",
        ];
        if self.max_bytes.is_some()
            || fields.keys().any(|k| !PLAIN.contains(&k.as_str()))
            || fields.get("layout") != Some(&json!("defer"))
            || fields.get("graphForm") != Some(&json!("compact"))
            || fields.get("scene").is_some_and(|s| !s.is_boolean())
        {
            return None;
        }
        let limit = fields.get("limit")?.as_u64()?;
        let limits = Self::decode_limits(head).ok()?;
        // As `read_file`: a 32-bit build refuses a file whose counts claim more than its memory can hold; the typed path says so.
        if cfg!(target_pointer_width = "32") {
            let claim = arqlet_model::binary::claimed_graph(bytes, &limits).ok()?;
            let bound = crate::binary::claimed_model(&claim);
            if bound > (1u64 << 31) && bound > self.model_total() {
                return None;
            }
        }
        crate::import_stream::defer_import_file(bytes, &limits, limit)
    }

    /// Provisional (#600): the load of a snapshot file with a pending layout into the compact columns, for the plain request
    /// (`op`, `bytes`, `scene`, `graphForm: "compact"`, the two file limits; no cap of the session, no `source`, `content`,
    /// `nextMark`, `sequence` or `keep`: the request's own fields stay with the typed path, which reads them). `None` for any other
    /// request and any doubt: the typed path then reads the same bytes.
    fn stream_file_load(
        &self,
        head: &Value,
        bytes: &[u8],
    ) -> Option<(
        arqlet_model::binary::Decoded,
        (Snapshot, crate::deferred::Initial, (usize, usize, usize)),
    )> {
        let fields = head.as_object()?;
        const PLAIN: [&str; 6] = [
            "op",
            "bytes",
            "scene",
            "graphForm",
            "maxFileBytes",
            "verifyCrc",
        ];
        if self.max_bytes.is_some()
            || fields.keys().any(|k| !PLAIN.contains(&k.as_str()))
            || fields.get("graphForm") != Some(&json!("compact"))
            || fields.get("scene").is_some_and(|s| !s.is_boolean())
        {
            return None;
        }
        let limits = Self::decode_limits(head).ok()?;
        if cfg!(target_pointer_width = "32") {
            let claim = arqlet_model::binary::claimed(bytes, &limits).ok()?;
            let bound = crate::binary::claimed_model(&claim);
            if bound > (1u64 << 31) && bound > self.model_total() {
                return None;
            }
        }
        let (decoded, snapshot, initial, whole) =
            crate::import_stream::defer_load_file(bytes, &limits)?;
        Some((decoded, (snapshot, initial, whole)))
    }

    /// The file of a framed `load` (a snapshot) or `import` (a graph), checked and decoded; `tooLarge` before the first column is
    /// decoded when the file's own counts (a lower bound) already pass the session's cap (ADR 0046, section 5, step 2).
    fn read_file<T>(
        &mut self,
        head: &Value,
        bytes: &[u8],
        claim: fn(
            &[u8],
            &arqlet_model::binary::DecodeLimits,
        )
            -> Result<arqlet_model::binary::Claimed, arqlet_model::binary::BinaryError>,
        decode: fn(
            &[u8],
            &arqlet_model::binary::DecodeLimits,
        ) -> Result<T, arqlet_model::binary::BinaryError>,
    ) -> Result<T, Value> {
        let mut limits = Self::decode_limits(head)?;
        // Without a cap of the session, a 32-bit build (WASM) still refuses a file whose counts claim more than its memory can hold.
        let default_cap = cfg!(target_pointer_width = "32").then_some(1u64 << 31);
        if let Some(cap) = self.max_bytes.or(default_cap) {
            let claim = claim(bytes, &limits).map_err(|e| crate::binary::refusal(&e))?;
            let bound = crate::binary::claimed_model(&claim);
            let held = self.model_total();
            if bound > cap && bound > held {
                return Err(crate::cap::refusal(bound, cap, held));
            }
            // The host's cap has decided: the reader's own limit on strings is for a host without one (#982).
            limits.max_string_bytes = u64::MAX;
        }
        decode(bytes, &limits).map_err(|e| crate::binary::refusal(&e))
    }

    fn run_plain(&mut self, input: &str) -> String {
        // Provisional (#723): `start` on an import is not built for sessions; refused by name, never ignored.
        if input.contains("\"start\"") {
            let start = crate::protocol::peek_field(input, "start");
            let op = crate::protocol::peek_op_early(input);
            if let Some(refusal) =
                crate::warm_import::refuse_in_session(op.as_deref(), start.as_ref())
            {
                return refusal.to_string();
            }
        }
        // Provisional (phase timings): a request with `timings: true` is run as if it had no such field, and its answer
        // gets the timings. Not through a JSON value of the request and its copy: with a graph in it (an import, an
        // overview) they would take several times its size (#247, #263).
        if crate::asks_for_timings(input) && !crate::estimate::is_estimate(input) {
            return crate::timed(|| self.run_text(input, true));
        }
        self.run_text(input, false)
    }

    /// Provisional (#443): whether a `find` by key answers from the property index of the query store (no scan, so no work
    /// budget is needed): the graph's reads apply and the properties are not loaded on demand (`key_order` gives none then).
    pub(crate) fn key_index_applies(&self) -> bool {
        self.content.loaded.is_none()
            && self
                .snapshot
                .as_ref()
                .is_some_and(crate::trace::reads_apply)
    }

    /// Provisional (#353): whether `input` is a request `run_shared` may answer (a short `query`, `neighbourhood`, `details` or
    /// `find`, without `timings` or `reportPath`, #1035: the path is the session's own to report). A host that holds the session shared
    /// tries this first.
    pub fn is_shared_read(input: &str) -> bool {
        input.len() <= 1 << 16
            && !crate::asks_for_timings(input)
            && crate::protocol::peek_field(input, "reportPath").is_none()
            && matches!(
                crate::protocol::peek_field(input, "op")
                    .as_ref()
                    .and_then(Value::as_str),
                Some(
                    "query"
                        | "neighbourhood"
                        | "trace"
                        | "details"
                        | "find"
                        | "exportRows"
                        | "diffRows"
                        | "content"
                )
            )
    }

    /// Provisional (#408): builds what a shared read of `input` finds missing in the query store (the index, the tree, the count
    /// of ignored content, the row maps), and nothing else: no answer is made, so the caller holds the session exclusively for
    /// the time of the builds and not for the read itself, and answers it with `run_shared` after. A property index a query
    /// builds for its own use is not made here (it depends on the query); such a read still takes the exclusive way.
    pub fn prepare_read(&mut self, input: &str) {
        if self.holds_compact() || !self.shared_allowed(input) {
            return;
        }
        let Some(snapshot) = self.snapshot.as_ref() else {
            return;
        };
        let op = crate::protocol::peek_field(input, "op");
        if op.as_ref().and_then(Value::as_str) == Some("query") {
            // The exclusive path of a query makes all of it before it runs; a query that returns a constant makes just that.
            let _ = crate::query::query_cached(
                snapshot,
                Some(&self.content),
                &mut self.query_cache,
                &json!({"op": "query", "query": "RETURN 1"}),
            );
        }
        // The structures of the other reads too: a small read that arrives while this one runs would otherwise find the tree
        // missing and wait for the write lock behind it.
        if crate::trace::reads_apply(snapshot) {
            self.query_cache.warm(snapshot);
        }
    }

    /// Provisional (#491): `prepare_read` with the session held shared: when the query store holds nothing yet, builds what the
    /// read needs off to the side and sets it once (`QueryCache::build_lazy`), so that a cold read needs no write lock, which would
    /// wait for every running read and keep the new ones out while it waits. `false` when it built nothing (the store holds
    /// something already, or the read needs nothing of it); `prepare_read` then builds what is missing.
    pub fn prepare_read_shared(&self, input: &str) -> bool {
        if self.holds_compact() {
            return false;
        }
        if !self.shared_allowed(input) {
            return false;
        }
        let Some(snapshot) = self.snapshot.as_ref() else {
            return false;
        };
        let query = crate::protocol::peek_field(input, "op")
            .as_ref()
            .and_then(Value::as_str)
            == Some("query");
        self.query_cache.build_lazy(snapshot, &self.content, query)
    }

    /// Provisional (#353): `run` for a read, with the session held shared (`&self`), so that several reads run at once on one
    /// session. The answer is the text `run` gives, byte for byte; `None` when `run` would have to change the session first:
    /// the request is not a shared read, a layout is pending, nothing is imported yet, or the query store lacks a structure
    /// the read needs (the first read after a change builds it, exclusively; the reads after it find it). The caller then
    /// calls `run`. A read changes nothing the next read or the weight of the session could see.
    pub fn run_shared(&self, input: &str) -> Option<String> {
        // Provisional (ADR 0057, D1): a read that names a held revision answers from it, whatever this revision is.
        if input.contains("\"hold\"") {
            if let Ok(v) = serde_json::from_str::<Value>(input) {
                match self.hold_target(&v) {
                    Some(Ok(held)) => return held.run_held(&v),
                    Some(Err(gone)) => return Some(gone.to_string()),
                    None => {}
                }
            }
        }
        if self.holds_compact() || !self.shared_allowed(input) {
            return None;
        }
        let snapshot = self.snapshot.as_ref()?;
        let v: Value = serde_json::from_str(input).ok()?;
        // Provisional (ADR 0044, 8a): a query that demands the structure of a scope session builds its own graph: the exclusive way.
        if self.partial.is_some() && crate::query::wants_structure(&v) {
            return None;
        }
        if let Some(stale) = self.stale_content_pin(&v) {
            return Some(stale.to_string());
        }
        let cache = &self.query_cache;
        let answer = match v["op"].as_str()? {
            "neighbourhood" => crate::trace::neighbourhood_shared(snapshot, &v, cache)?,
            "trace" => crate::trace::trace_shared(snapshot, &v, cache)?,
            "details" => crate::details::details_shared(snapshot, &v, &self.content, cache)?,
            "find" => crate::find::find_shared(snapshot, &v, &self.content, cache)?,
            // Provisional (#767): the rows and the content read the snapshot and the content only, which a revision holds.
            op @ ("exportRows" | "diffRows") => self.rows_answer(op, &v, None),
            "content" => Ok(self.content_answer(false)),
            _ => crate::query::query_shared(snapshot, Some(&self.content), cache, &v)?,
        };
        let answer = answer.unwrap_or_else(|error| crate::protocol::error_answer(&error));
        // As `answer` gives it: only `details` of a placeholder says the drawing is pending.
        let mut answer = if self.pending.is_some() && v["op"].as_str() == Some("details") {
            self.with_pending(answer)
        } else {
            answer
        };
        if let Some(partial) = &self.partial {
            match crate::scope::check_store_revision(partial, &v) {
                Ok(()) => crate::scope::annotate(partial, &v, &mut answer),
                Err(error) => {
                    answer = json!({"ok": false, "error": "stale", "message": error, "storeRevision": partial.store_revision})
                }
            }
        }
        Some(answer.to_string())
    }

    /// Provisional (#553): whether `input` may be answered with the session held shared (`run_shared`, `prepare_read_shared`):
    /// a shared read, and either no layout is pending, or the read does not need the drawing: a `query` over the source graph
    /// (not `view: true`) or a read that `answer` gives from the placeholder of a deferred first layout (`reads_from_placeholder`).
    /// Anything else with a layout pending makes the layout first, which only the exclusive way may do.
    fn shared_allowed(&self, input: &str) -> bool {
        if self.build.is_some() || !Self::is_shared_read(input) {
            return false;
        }
        // Provisional (#600): a page as a file is a framed answer, which the exclusive way gives.
        if crate::protocol::peek_field(input, "format")
            .as_ref()
            .and_then(Value::as_str)
            == Some("binary")
        {
            return false;
        }
        let rows_or_content = matches!(
            crate::protocol::peek_field(input, "op")
                .as_ref()
                .and_then(Value::as_str),
            Some("exportRows" | "diffRows" | "content")
        );
        if self.pending.is_none() && !rows_or_content {
            return true;
        }
        let Ok(v) = serde_json::from_str::<Value>(input) else {
            return false;
        };
        match v["op"].as_str() {
            // Provisional (#767): they read the source graph and the content, never the drawing, so a pending layout does not matter
            // (the exclusive way does not make it for them either, `needs_layout`). Not the forms that need the session itself:
            // display `fields` (they fill the answer's scene and may evict payload), and `content` of some nodes or with `marks`
            // (`scoped_content` builds the id tables, the marks come from the writer's counter).
            Some("exportRows" | "diffRows") => v.get("fields").is_none(),
            Some("content") => {
                v.get("nodeIds").is_none()
                    && v.get("keys").is_none()
                    && v.get("marks").is_none()
                    && v.get("fields").is_none()
            }
            Some("query") => !crate::deferred::needs_layout(&v),
            _ => self.reads_from_placeholder(&v),
        }
    }

    /// Provisional (ADR 0041, step a): the revision a reader holds: the snapshot, the content and the pending flag as they are,
    /// and a query store that shares what this one keeps (`share_for`). Immutable once published: readers use `run_shared` and
    /// `prepare_read_shared` on it, nothing else.
    pub(crate) fn read_revision(&self) -> EngineSession {
        EngineSession {
            snapshot: self.snapshot.clone(),
            content: self.content.clone(),
            partial: self.partial.clone(),
            // Only whether one is open (`shared_allowed` declines then, and the exclusive way refuses).
            build: self.build.as_ref().map(|_| crate::build::Build::default()),
            // Provisional (#767): only the number of the last change (the rows' cursors and `content` say it), not the groups.
            log: crate::changes::ChangeLog::starting_at(self.log.sequence),
            // Provisional (ADR 0057): the holds are found from any revision, without the writer.
            holds: self.holds.clone(),
            // Readers only ask whether a layout is pending.
            pending: self.pending.as_ref().map(|p| Pending {
                patches: p.patches,
                placeholder: p.is_placeholder(),
                ..Pending::new(p.layout_revision, 0)
            }),
            query_cache: self
                .snapshot
                .as_ref()
                .map(|s| self.query_cache.share_for(s))
                .unwrap_or_default(),
            ..Default::default()
        }
    }

    /// Provisional (ADR 0041, step a): takes over what the readers of `revision` (made by `read_revision` from this session as it
    /// is now) built into its query store, so that the next write carries it over instead of dropping it.
    pub(crate) fn absorb_revision(&mut self, revision: &EngineSession) {
        if let Some(snapshot) = self.snapshot.as_ref() {
            self.query_cache
                .absorb_from(&revision.query_cache, snapshot, &self.content);
        }
    }

    /// Provisional (ADR 0041, step a): what readers can tell of this session apart: two sessions with the same key answer every
    /// shared read the same. A request that leaves the key as it was needs no new revision.
    pub(crate) fn publish_key(&self) -> (u64, u64, u64, u64, bool, usize, u64) {
        // The address of the snapshot changes whenever it is copied, replaced or taken for a change while it is shared (a published
        // revision always shares it), so a change of the snapshot is a change of the key.
        let (revision, layout_version) = self
            .snapshot
            .as_ref()
            .map_or((0, 0), |s| (s.revision, s.layout_version));
        (
            revision,
            layout_version,
            self.content.revision,
            self.log.sequence,
            self.pending.is_some(),
            self.snapshot.address(),
            // (#767) An open build refuses every read but `build`: a revision made while one is open (and the one after it is sealed
            // or aborted) is another revision, so that readers never answer for a session that would refuse them.
            self.scope_stamp()
                .wrapping_add(u64::from(self.build.is_some())),
        )
    }

    /// What the scope record adds to `publish_key` (#585): the store revision a scope session reads at, hashed (FNV-1a, in `u64`: the
    /// same on every platform). A refresh that changes only the open ends moves nothing else the key names, besides the sequence
    /// that clearing the log bumps; with the revision in the key the change is seen without that dependency. 0 without a scope.
    fn scope_stamp(&self) -> u64 {
        self.partial.as_ref().map_or(0, |p| {
            p.store_revision
                .to_string()
                .bytes()
                .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
                    (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
                })
        })
    }

    /// Provisional (ADR 0041, step a): whether the session is the only holder of its snapshot and of the structure the in-place path
    /// edits (no published revision, no kept clone, no older revision a slow reader still holds): the writer may then edit in place.
    pub(crate) fn is_unshared(&self) -> bool {
        self.snapshot.is_unique()
            && self.snapshot.as_ref().is_none_or(|s| {
                // The session's own query store holds the source graph too, and lets go of it for a patch that only adds.
                let holds = self.query_cache.holds_source(s);
                match &s.full_graph {
                    // ADR 0041 step e: a bounded view edits its whole graph where it stands (`patch::bounded`).
                    Some(full) => std::sync::Arc::strong_count(full) == 1,
                    None => {
                        // The id tables and the count of unknown ids hold the source graph by a `Weak`; the in-place write lets
                        // go of both first (`stage_in_place_keeping_ids`), so they do not make the session shared (#1081).
                        let own = s.source_graph.as_ref().map_or(0, |g| {
                            usize::from(self.graph_ids.as_ref().is_some_and(|i| i.describes(g)))
                                + self.content.unknown_weak_holds(g)
                        });
                        crate::patch::unshared(s, holds, own)
                    }
                }
            })
    }

    /// Provisional (ADR 0041, step a): the size of the graph an in-place patch would edit (the whole graph of a bounded view, ADR
    /// 0041 step e), or `0` for a session without a view.
    pub(crate) fn in_place_nodes(&self) -> usize {
        self.snapshot.as_ref().map_or(0, |s| match &s.full_graph {
            Some(full) => full.live_nodes(),
            None => s.source_graph.as_ref().map_or(0, |g| g.nodes.len()),
        })
    }

    /// Provisional (ADR 0041, measurements): what publishing copied before the snapshot was shared: the snapshot and the content,
    /// deeply.
    #[doc(hidden)]
    pub fn deep_copy_for_measurement(&self) -> (Option<Snapshot>, crate::content::Content) {
        (self.snapshot.as_ref().cloned(), self.content.clone())
    }

    /// Provisional (ADR 0041, step a): the weight of the whole query store, shared parts included (a write that built something into
    /// it has a larger one).
    pub(crate) fn cache_total_bytes(&self) -> usize {
        self.query_cache.heap_bytes()
    }

    /// Provisional (ADR 0041, step a): the weight of the view this (published) session holds as a copy of its own, when `writer`
    /// has copied its snapshot since (the two no longer share it); `0` while they share it.
    pub(crate) fn copy_bytes_beside(&self, writer: &EngineSession) -> usize {
        if self.snapshot.address() == writer.snapshot.address() {
            return 0;
        }
        self.snapshot.as_ref().map_or(0, |s| {
            crate::memory::graph(&s.graph)
                + crate::memory::boxes(&s.boxes)
                + crate::memory::routes(&s.routes, s.routes.capacity())
        })
    }

    /// Provisional (ADR 0041, step a): the weight of the structures this session's query store keeps alone (not the ones it
    /// shares with the session it was made from): the growth of a revision's weight while its readers build.
    pub(crate) fn cache_bytes(&self) -> usize {
        self.query_cache.heap_bytes_unshared()
    }

    /// Provisional (ADR 0057, D3): what a held revision weighs beside `writer` in the portable model of `crate::cap` (`u64`, counts
    /// times fixed sizes: the same on every platform, unlike the estimate by the sizes of Rust types), by part: `base`, nothing while
    /// it shares the writer's snapshot, else its snapshot's model; `flat` and `dense`, the flat form and the compact twin a reader
    /// made of its chunked source (they belong to it only once the writer has moved on); `hashes`, its row-hash table (charged whole, built or not). This is the weight a hold is charged.
    pub(crate) fn hold_parts_beside(&self, writer: &EngineSession) -> HoldParts {
        let mut parts = HoldParts::default();
        // The row-hash table is charged whole from the hold on (its size is known from the row count), built or not.
        if let Some(s) = self.snapshot.as_ref() {
            if crate::rows::readable(s, &self.content, self.partial.is_some()).is_ok() {
                parts.hashes = crate::rows::table_model(s);
            }
        }
        if self.snapshot.address() != writer.snapshot.address() {
            if let Some(s) = self.snapshot.as_ref() {
                parts.base = crate::cap::snapshot_model(s);
                (parts.flat, parts.dense) = crate::cap::source_caches_model(s);
            }
        }
        parts
    }

    pub(crate) fn hold_bytes_beside(&self, writer: &EngineSession) -> u64 {
        self.hold_parts_beside(writer).total()
    }

    /// Provisional (ADR 0054, S3; tests and measurements): how many patches of this session took the compact path that costs what
    /// they change (not the plain whole graph).
    #[doc(hidden)]
    pub fn compact_fast_writes(&self) -> u64 {
        self.compact_fast
    }

    /// Provisional (ADR 0054, S3, #1013; tests and measurements): how many `exportRows` and `diffRows` of this session were answered
    /// from the compact columns and the delta, with no plain graph made.
    #[doc(hidden)]
    pub fn compact_fast_reads(&self) -> u64 {
        self.compact_fast_reads
    }

    /// Provisional (ADR 0057, D3; tests and measurements): how many row hashes this held revision has computed so far.
    #[doc(hidden)]
    pub fn row_hashes_computed(&self) -> u64 {
        self.row_hashes.computed()
    }

    /// Provisional (ADR 0057, D3; tests and measurements): the row hashes computed so far by the revision a hold names.
    #[doc(hidden)]
    pub fn held_row_hashes_computed(&self, hold: &str) -> Option<u64> {
        self.holds
            .resolve(hold, &Value::Null)
            .ok()
            .map(|h| h.row_hashes_computed())
    }

    /// Provisional (ADR 0054, S0): what this (held) revision weighs that `published` does not share, by part: unshared chunks and
    /// tails, the flat form, the compact twin, and the rest (view, boxes, routes, content that moved on, what its readers built).
    /// Costs a pointer comparison per chunk once the revision has weighed its own chunks (`memo`).
    pub(crate) fn weight_beside(
        &self,
        published: &EngineSession,
        memo: &crate::memory::WeightMemo,
    ) -> crate::memory::RevisionWeight {
        use crate::memory;
        let mut w = memory::RevisionWeight::default();
        let (Some(s), p) = (self.snapshot.as_ref(), published.snapshot.as_ref()) else {
            return w;
        };
        if let Some(full) = &s.full_graph {
            let pf = p.and_then(|p| p.full_graph.as_ref());
            if !pf.is_some_and(|pf| std::sync::Arc::ptr_eq(pf, full)) {
                w.add(memory::source_beside(full, pf.map(|a| &**a), None, memo, 0));
            }
        }
        if self.snapshot.address() != published.snapshot.address() {
            let mine = s.source_graph.as_deref().unwrap_or(&s.graph);
            let theirs = p.map(|p| p.source_graph.as_deref().unwrap_or(&p.graph));
            let bytes = memory::graph_unshared(mine, theirs, memo);
            // With a whole graph in chunks the source graph is the drawing's selection: a view, not the flat form.
            if s.full_graph.is_some() {
                w.other += bytes;
            } else {
                w.flat += bytes;
            }
            if s.source_graph.is_some() {
                w.other += memory::graph_unshared(&s.graph, p.map(|p| &p.graph), memo);
            }
            w.other +=
                (memory::boxes(&s.boxes) + memory::routes(&s.routes, s.routes.capacity())) as u64;
        }
        if self.content.revision != published.content.revision {
            w.other += self.content.heap_bytes() as u64;
        }
        w.other += self.cache_bytes() as u64;
        w
    }

    /// Provisional (tests and measurements, #353): the query store's counters (reads answered from the kept structures,
    /// including those answered shared).
    #[doc(hidden)]
    pub fn read_stats(&self) -> crate::query::CacheStats {
        self.query_cache.stats()
    }

    /// `run` without the timings of a request; `strip_timings` reads the request as if it had no `timings` field. An `import` or a
    /// `load` that succeeds ends every hold (ADR 0057): the session then holds another graph, and a key of the old one is `gone`.
    fn run_text(&mut self, input: &str, strip_timings: bool) -> String {
        let answer = self.run_text_inner(input, strip_timings);
        self.end_holds_after(input, &answer);
        answer
    }

    fn end_holds_after(&self, input: &str, answer: &str) {
        if self.holds.is_empty()
            || !matches!(
                crate::protocol::peek_op_early(input).as_deref(),
                Some("import" | "load")
            )
        {
            return;
        }
        if serde_json::from_str::<Value>(answer).is_ok_and(|a| a["ok"].as_bool() == Some(true)) {
            self.holds.reset();
        }
    }

    fn run_text_inner(&mut self, input: &str, strip_timings: bool) -> String {
        // The text paths below read a graph or answer a read before `answer` could refuse them: the checks that `run_value`
        // makes first are made here too (`pre_refusal`, the one function of both routes).
        if self.holds_compact() || self.build.is_some() {
            let op = crate::protocol::peek_field(input, "op");
            let mut view =
                crate::protocol::peek_field(input, "view").map(|view| json!({"view": view}));
            // Provisional (#600): the graph file of a compact session is the one `export` it serves.
            if op.as_ref().and_then(Value::as_str) == Some("export") {
                view = Some(json!({
                    "format": crate::protocol::peek_field(input, "format"),
                    "graph": crate::protocol::peek_field(input, "graph"),
                }));
            }
            if let Some(refusal) =
                self.pre_refusal(op.as_ref().and_then(Value::as_str), view.as_ref())
            {
                return refusal.to_string();
            }
        }
        if input.len() > 1 << 16
            || self.pending.is_some()
            || !keeps_weight(
                crate::protocol::peek_field(input, "op")
                    .as_ref()
                    .and_then(Value::as_str),
                || {
                    crate::protocol::peek_field(input, "action")
                        .as_ref()
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                },
            )
        {
            self.weight_rest.set(None);
        }
        // (`run_value` decides again for what goes the general way; a large request is never a read: skip peeking at it.)
        if input.len() > 1 << 16
            || !keeps_query_index(
                crate::protocol::peek_field(input, "op")
                    .as_ref()
                    .and_then(Value::as_str),
            )
        {
            self.query_cache.clear();
        }
        // An import read in one pass, without a JSON value of the whole graph (which takes several times the graph's own
        // memory and, in WASM, stays as the high-water mark of the linear memory). The same request as the general way;
        // anything the one-pass reading refuses goes the general way, with the errors it has always given.
        if let Some(answer) = self.import_text(input, strip_timings) {
            self.overview.drop_results();
            return answer.to_string();
        }
        if let Some(answer) = self.load_text(input) {
            self.overview.drop_results();
            return answer.to_string();
        }
        // The first overview carries the whole graph: read into its type apart from the rest of the request (#263).
        if let Some(answer) = self.overview_text(input, strip_timings) {
            let t = arqlet_model::clock::now();
            let text = answer.to_string();
            arqlet_model::clock::mark("serialize", t);
            return text;
        }
        // Provisional (#277): a `diff` brings a whole revision of the graph: read into its type, not into a value.
        if let Some(answer) = self.diff_text(input, strip_timings) {
            self.overview.drop_results();
            return answer.to_string();
        }
        // Provisional (ADR 0024, C3): an estimate read in one pass too (it may carry an import's graph).
        if crate::estimate::is_estimate(input) {
            return self
                .with_pending(crate::estimate::estimate_in_session(
                    input,
                    self.snapshot.as_ref(),
                ))
                .to_string();
        }
        match serde_json::from_str::<Value>(input) {
            Ok(mut v) => {
                if strip_timings {
                    if let Some(map) = v.as_object_mut() {
                        map.remove("timings");
                    }
                }
                if v["op"].as_str() == Some("payload")
                    && v.get("timings").is_none()
                    && self.partial.is_none()
                {
                    return self.payload_owned(v).to_string();
                }
                self.run_value(&v).to_string()
            }
            Err(e) => json!({"ok": false, "error": e.to_string()}).to_string(),
        }
    }

    /// `run` for a well-formed `overview`: its `graph` read straight into its type, the rest as a value. The same answer
    /// as the general way; anything this reading refuses goes the general way.
    fn overview_text(&mut self, input: &str, strip_timings: bool) -> Option<Value> {
        #[derive(serde::Deserialize)]
        struct Head {
            op: Option<String>,
        }
        if !input.contains("\"overview\"")
            || !crate::protocol::is_object_text(input)
            || !serde_json::from_str::<Head>(input)
                .is_ok_and(|h| h.op.as_deref() == Some("overview"))
        {
            return None;
        }
        let t_parse = arqlet_model::clock::now();
        let (mut rest, graph) =
            crate::protocol::split_typed::<arqlet_model::Graph>(input, "graph").ok()?;
        arqlet_model::clock::mark("parse", t_parse);
        // No graph and none held (#905): the general way takes the snapshot's source graph, or refuses by name.
        if graph.is_none() && !self.overview.is_open() {
            return None;
        }
        if strip_timings {
            rest.remove("timings");
        }
        // A `graph` that is there but not a graph (null, a number) goes the general way, which answers the error.
        let rest = Value::Object(rest);
        let threads = rest["threads"]
            .as_u64()
            .unwrap_or(1)
            .clamp(1, crate::MAX_THREADS as u64) as usize;
        Some(self.overview.run_with(&rest, graph, threads))
    }

    /// `run` for a well-formed `load`: the snapshot read straight into its type, without a JSON value of it (a recycled
    /// engine receives a whole snapshot; the value would take several times its memory and stay as WASM's high-water
    /// mark). The same as the general way; anything this reading refuses goes the general way.
    fn load_text(&mut self, input: &str) -> Option<Value> {
        #[derive(serde::Deserialize)]
        struct LoadText {
            op: String,
            snapshot: Snapshot,
            content: Option<Value>,
            sequence: Option<u64>,
            scene: Option<Value>,
            keep: Option<bool>,
            source: Option<arqlet_model::Graph>,
            #[serde(rename = "nextMark")]
            next_mark: Option<u64>,
        }
        if !input.contains("\"load\"") || !crate::protocol::is_object_text(input) {
            return None;
        }
        let mut load: LoadText = serde_json::from_str(input).ok()?;
        if load.op != "load" || load.snapshot.pending_limit.is_some() {
            return None;
        }
        let content = match load.content.as_ref().filter(|c| !c.is_null()) {
            Some(c) => Some(crate::content::Content::from_answer(c).ok()?),
            None => None,
        };
        // A lean snapshot (`sourceDigest`) gets its source graph back from `source`, checked against the digest (#250).
        if let Err(error) = attach_lean_source(&mut load.snapshot, load.source.take()) {
            return Some(json!({"ok": false, "error": error}));
        }
        // Read from text, lists grow by doubling; the snapshot is kept, so they are trimmed.
        load.snapshot.graph.shrink_to_fit();
        if let Some(source) = load.snapshot.source_graph.take() {
            let mut source =
                std::sync::Arc::try_unwrap(source).unwrap_or_else(|shared| (*shared).clone());
            source.shrink_to_fit();
            load.snapshot.source_graph = Some(std::sync::Arc::new(source));
        }
        if let Some(p) = &load.snapshot.partial {
            let graph = load
                .snapshot
                .source_graph
                .as_deref()
                .unwrap_or(&load.snapshot.graph);
            // Refused the general way, which answers the reason.
            if crate::scope::validate_partial(p, graph).is_err() {
                return None;
            }
        }
        if let Some(refusal) = self.load_over_cap(&load.snapshot, content.as_ref()) {
            return Some(refusal);
        }
        self.unvalidated = load
            .snapshot
            .full_graph
            .as_ref()
            .map(std::sync::Arc::downgrade);
        self.partial = load.snapshot.partial.take();
        self.form_requested = Default::default();
        self.form_reason = None;
        self.snapshot.set(load.snapshot);

        self.lens_view = None;
        self.lens_views.clear();
        self.columns = None;
        self.pending = None;
        // As the general `load`: the kept snapshots stay only with `keep: true` (#148).
        if load.keep != Some(true) {
            self.kept.clear();
        }
        // Marks are never reused (#250): a session continued from a checkpoint takes the counter of the one it continues.
        if let Some(next) = load.next_mark {
            self.next_mark = self.next_mark.max(next);
        }
        if let Some(content) = content {
            self.content = content;
        }
        match load.sequence {
            Some(sequence) => self.log = crate::changes::ChangeLog::starting_at(sequence),
            None => self.log.clear(),
        }
        let with_scene = load.scene.as_ref().and_then(Value::as_bool) != Some(false);
        Some(match self.summary(with_scene) {
            Ok(answer) => self.with_stored_import(answer),
            Err(error) => json!({"ok": false, "error": error}),
        })
    }

    /// `run` for a well-formed `import` without `timings`: the request read straight into its types.
    fn import_text(&mut self, input: &str, strip_timings: bool) -> Option<Value> {
        let head = import_head(input, strip_timings)?;
        // Provisional (ADR 0046, stage 2): a graph file beside the request goes the general way, unless `framed_with` has read it
        // into the compact columns already (#600, ADR 0059).
        if head.bytes.is_some() {
            let (snapshot, initial, whole) = self.framed.streamed.take()?;
            self.release_structure();
            let with_scene = head.scene.as_ref().and_then(Value::as_bool) != Some(false);
            return Some(
                self.hold_streamed_import(snapshot, initial, whole, with_scene)
                    .unwrap_or_else(|error| json!({"ok": false, "error": error})),
            );
        }
        // Provisional (#350): `layout: "defer"`, or the session mode without `layout: "now"`, leaves the first layout for later.
        let defer = match head.layout {
            None | Some(Value::Null) => self.on_demand,
            Some(Value::String(l)) if l == "defer" => true,
            Some(Value::String(l)) if l == "now" => false,
            // Anything else is refused by the general way, which says so.
            Some(_) => return None,
        };
        // A `graphForm` that is not one of the two goes the general way, which says so.
        let form = match &head.graph_form {
            // (`null` reads as absent here and is refused by the general way.)
            None if input.contains("\"graphForm\"") => return None,
            None => crate::graph_form::GraphForm::run_default(),
            Some(f) => {
                crate::graph_form::GraphForm::of_request(&json!({ "graphForm": f })).ok()??
            }
        };
        self.release_structure();
        // Provisional (#839, #971): a structure-only import read into the compact columns without the typed graph, where the
        // request is of the plain shape it proves equal to the flat path (`import_stream`); anything else goes on below.
        if defer && form == crate::graph_form::GraphForm::Compact && self.max_bytes.is_none() {
            if let Some((snapshot, initial, whole)) =
                crate::import_stream::defer_import_streamed(input)
            {
                let with_scene = head.scene.as_ref().and_then(Value::as_bool) != Some(false);
                return Some(
                    self.hold_streamed_import(snapshot, initial, whole, with_scene)
                        .unwrap_or_else(|error| json!({"ok": false, "error": error})),
                );
            }
        }
        let (request, _) = crate::protocol::Request::from_json_delivered(input).ok()?;
        if let Request::Import { graph, .. } = &request {
            if let Some(refusal) = self.import_over_cap(graph) {
                return Some(refusal);
            }
        }
        let with_scene = head.scene.as_ref().and_then(Value::as_bool) != Some(false);
        let applied = if defer {
            self.import_deferred(request, with_scene)
        } else {
            self.apply(handle(request), with_scene)
        };
        Some(match applied {
            Ok(mut answer) => {
                self.content = Default::default();
                self.log.clear();
                self.lookups.drop_own();
                // As the general `import`: the kept snapshots (#148) belong to the graph that was replaced.
                self.kept.clear();

                self.lens_view = None;
                self.lens_views.clear();
                self.partial = None;
                self.add_import_counts(&mut answer);
                self.hold_graph_form(form, defer);
                answer
            }
            Err(error) => json!({"ok": false, "error": error}),
        })
    }

    /// Provisional (#839): the session after an import read into the compact base (`import_stream`): what `import_deferred`, the
    /// bookkeeping of `import_text` and `hold_graph_form` leave after a deferred, compact import of the flat path.
    fn hold_streamed_import(
        &mut self,
        snapshot: Snapshot,
        initial: crate::deferred::Initial,
        whole: (usize, usize, usize),
        with_scene: bool,
    ) -> Result<Value, String> {
        let counts = crate::import_counts_of(&snapshot, whole);
        self.snapshot.set(snapshot);
        self.columns = None;
        self.pending = Some(Pending::first(initial));
        match self.summary(with_scene) {
            Ok(mut answer) => {
                self.content = Default::default();
                self.log.clear();
                self.lookups.drop_own();
                self.kept.clear();
                self.lens_view = None;
                self.lens_views.clear();
                self.partial = None;
                self.add_counts(&mut answer, Some(counts));
                self.form_requested = crate::graph_form::GraphForm::Compact;
                self.form_reason = None;
                self.graph_ids = None;
                self.chunk_adj = None;
                self.weight_rest.set(None);
                Ok(answer)
            }
            Err(error) => Err(error),
        }
    }

    /// Provisional (#350): an import that builds the source graph, the structure and the indexes and leaves the layout: the
    /// session holds a placeholder snapshot (the graph the import lays out, no geometry) and a pending first layout.
    fn import_deferred(&mut self, request: Request, with_scene: bool) -> Result<Value, String> {
        let Request::Import {
            graph,
            limit,
            options,
        } = request
        else {
            return Err("Unexpected request".into());
        };
        let options = match options {
            Some(patch) => crate::options_from_patch(&patch)?,
            None => arqlet_model::LayoutOptions::default(),
        };
        let (snapshot, initial) = crate::defer_import(*graph, limit as usize, &options)?;
        self.snapshot.set(snapshot);
        self.columns = None;
        self.pending = Some(Pending::first(initial));
        self.summary(with_scene)
    }

    /// Provisional (#350): the first layout of a deferred import, made as the import makes it. The snapshot is the one an
    /// immediate import gives, with the revision the session has (a patch before it advanced the revision). If the layout is
    /// refused the session keeps its placeholder and its pending layout.
    fn lay_out_first(&mut self) -> Result<(), String> {
        let mut pending = self.pending.take().ok_or("No layout is pending")?;
        let Some(initial) = pending.initial.take() else {
            self.pending = Some(pending);
            return Err("No first layout is pending".into());
        };
        let Some(mut placeholder) = self.snapshot.take() else {
            return Err("The session has no view yet".into());
        };
        let limit = initial.limit;
        let mut prepared = initial.prepared;
        let shell = placeholder.graph.shell();
        prepared.put_laid_out(std::mem::replace(&mut placeholder.graph, shell));
        // (#583) The layout does not read the whole graph: it stays in the placeholder's chunks, and the snapshot takes them over.
        let whole_kept = prepared.whole_released();
        #[cfg(test)]
        let laid = if std::mem::take(&mut self.refuse_layout) {
            Err(("refused first layout (a test)".to_string(), prepared))
        } else {
            crate::layout_prepared_keeping(prepared)
        };
        #[cfg(not(test))]
        let laid = crate::layout_prepared_keeping(prepared);
        match laid {
            Ok((mut snapshot, _)) => {
                snapshot.revision = placeholder.revision;
                snapshot.base_revision = placeholder.base_revision;
                if whole_kept {
                    snapshot.full_graph = placeholder.full_graph.clone();
                }
                // (#605) A compact base is the whole graph in another form: it stays the snapshot's as the chunks do.
                snapshot.compact_whole = placeholder.compact_whole.clone();
                // (#387) The source graph the placeholder shares stays the snapshot's (a `revisionKey` recorded before the
                // layout binds to it). Not after patches: they replace it (`lay_out_pending`).
                if pending.patches == 0 {
                    if let Some(shared) = placeholder.source_graph.clone() {
                        snapshot.source_graph = Some(shared);
                    }
                }
                self.snapshot.set(snapshot);
                self.pending = Some(pending);
                self.columns = None;
                Ok(())
            }
            Err((error, mut prepared)) => {
                placeholder.graph = prepared.take_laid_out();
                prepared.release_whole();
                pending.initial = Some(Box::new(crate::deferred::Initial { prepared, limit }));
                self.snapshot.set(placeholder);
                self.pending = Some(pending);
                Err(error)
            }
        }
    }

    /// Provisional (#349): an import whose view is a selection says what it keeps and leaves out (`kept`, `dropped`).
    fn add_import_counts(&self, answer: &mut Value) {
        let counts = self.snapshot.as_ref().and_then(crate::import_counts);
        self.add_counts(answer, counts);
    }

    fn add_counts(&self, answer: &mut Value, counts: Option<Value>) {
        if let (Some(map), Some(Value::Object(extra))) = (answer.as_object_mut(), counts) {
            map.extend(extra);
        }
        // Provisional (#460): the detail tier's report, as the snapshot of a one-shot import carries it (a session's answer has
        // no snapshot).
        let detail = self.snapshot.as_ref().and_then(|s| s.detail.as_ref());
        if let (Some(map), Some(detail)) = (answer.as_object_mut(), detail) {
            map.insert(
                "detail".into(),
                serde_json::to_value(detail).unwrap_or(Value::Null),
            );
        }
    }

    /// Runs one request given as a JSON value.
    pub fn run_value(&mut self, v: &Value) -> Value {
        if let Some(cap) = self.max_bytes.filter(|_| !self.in_cap) {
            let op = v["op"].as_str().unwrap_or_default();
            if crate::cap::grows(Some(op), v["action"].as_str()) {
                return self.capped(
                    cap,
                    op,
                    v["action"].as_str(),
                    Some(v),
                    op == "load" && v["keep"].as_bool() == Some(true),
                    |s| s.run_value_plain(v),
                    |r| r,
                );
            }
        }
        self.run_value_plain(v)
    }

    fn run_value_plain(&mut self, v: &Value) -> Value {
        // Provisional (#1035): `reportPath` asks which path the request took on this session (see `compact_path`).
        let report = v.get("reportPath").and_then(Value::as_bool) == Some(true);
        if report {
            self.compact_path = None;
        }
        let mut answer = self.run_value_inner(v);
        if report && answer.is_object() && answer.get("pathTaken").is_none() {
            let taken = if self.holds_compact() {
                self.compact_path.map(|(path, why)| match why {
                    Some(why) => json!({"path": path, "why": why}),
                    None => json!({"path": path}),
                })
            } else {
                Some(json!({"path": "flat"}))
            };
            if let Some(taken) = taken {
                answer["pathTaken"] = taken;
            }
        }
        if matches!(v["op"].as_str(), Some("import" | "load"))
            && answer["ok"].as_bool() == Some(true)
        {
            self.holds.reset();
            // Provisional (#836): an overlay is a layer over one model; a session that starts another holds none.
            self.overlay.clear();
        }
        answer
    }

    fn run_value_inner(&mut self, v: &Value) -> Value {
        if let Some(refusal) =
            crate::warm_import::refuse_in_session(v["op"].as_str(), v.get("start"))
        {
            return refusal;
        }
        if let Some(refusal) = self.pre_refusal(v["op"].as_str(), Some(v)) {
            return refusal;
        }
        // Provisional (ADR 0054, S3): a compact session writes through a delta and reads the rows on the plain whole graph.
        if self.holds_compact() {
            match v["op"].as_str() {
                // The graph file of a compact session is written from the columns first (#600): no layout, no whole graph made plain.
                Some(op)
                    if crate::graph_form::written_on_compact(op)
                        && !self.writes_graph_file_of_compact(v) =>
                {
                    return self.run_on_compact(op, v);
                }
                // A hold keeps the revision with its delta in place, where the memos of the revision live.
                Some("hold") => self.install_compact_delta(),
                _ => {}
            }
        }
        // Provisional (#513): a write, an import or a load moves the session's revision; the overview's kept results are of the
        // earlier one (the overview reads its own graph, so they would still be right, but nothing is served across a revision).
        if moves_revision(v["op"].as_str(), || v["action"].as_str().map(str::to_owned)) {
            self.overview.drop_results();
        }
        // (#726) A session that starts again has no lens view; one that is written keeps it, behind its source.
        if matches!(v["op"].as_str(), Some("import" | "load")) {
            self.lens_view = None;
            self.lens_views.clear();
            self.record_lens = Default::default();
            self.lookups.drop_own();
        }
        // Provisional (#838): a scope session is another graph than the index was made of.
        if matches!(
            v["op"].as_str(),
            Some("openScope" | "expandScope" | "refreshScope" | "evictScope")
        ) {
            self.lookups.drop_own();
        }
        if !keeps_weight(v["op"].as_str(), || v["action"].as_str().map(str::to_owned))
            || self.pending.is_some()
        {
            self.weight_rest.set(None);
        }
        if !keeps_query_index(v["op"].as_str()) {
            self.query_cache.clear();
        }
        // Provisional (phase timings), as `dispatch` adds them.
        if v.get("timings").and_then(Value::as_bool) == Some(true) {
            let mut plain = v.clone();
            if let Some(map) = plain.as_object_mut() {
                map.remove("timings");
            }
            let answer = crate::timed(|| self.run_value(&plain).to_string());
            return serde_json::from_str(&answer)
                .unwrap_or_else(|e| json!({"ok": false, "error": e.to_string()}));
        }
        // Provisional (#344, item 7): the first query after the store was dropped makes the configured indexes through the
        // lazy path's own functions (never any other request: a toggle or a refine pays nothing for the configuration).
        if v["op"].as_str() == Some("query") && self.query_cache.configured_pending() {
            self.build_configured_indexes();
        }
        // #698: a scope session takes no `visibleNodeBudget` on any request with options (an import ends the scope).
        if self.partial.is_some() && !matches!(v["op"].as_str(), Some("import" | "load")) {
            if let Some(error) = refuse_visible_node_budget(v) {
                return json!({"ok": false, "error": error});
            }
        }
        // Provisional (#448, step 2): a request for another store revision than the scope was read at is refused, and the reads
        // that the cut can affect say what it cut.
        if let Some(partial) = self.partial.as_ref().filter(|_| v["op"] != "refreshScope") {
            if let Err(error) = crate::scope::check_store_revision(partial, v) {
                return json!({"ok": false, "error": "stale", "message": error, "storeRevision": partial.store_revision});
            }
        }
        // Provisional (ADR 0049 section 3): the display fields of a lens, checked before anything is changed.
        let fields = match crate::fields::FieldList::parse(v) {
            Ok(fields) => fields,
            Err(error) => return json!({"ok": false, "error": error}),
        };
        // The demand's limits are read by the answer of what is missing: a malformed `maxDemand` or `round` is refused up front.
        if fields.is_some() {
            if let Err(error) = crate::demand::limits(v) {
                return json!({"ok": false, "error": error});
            }
        }
        let mut answer = match self.answer(v) {
            Ok(answer) => answer,
            Err(error) => match self.refused.clone() {
                Some(refusal) => refusal,
                None => crate::protocol::error_answer(&error),
            },
        };
        if let Some(partial) = &self.partial {
            crate::scope::annotate(partial, v, &mut answer);
        }
        if let Some(fields) = fields {
            if let Err(error) = self.show_fields(v, &fields, &mut answer) {
                return json!({"ok": false, "error": error});
            }
        }
        answer
    }

    /// Provisional (ADR 0049 section 3): puts the display fields on the scene of an answer. What is not loaded is marked missing in
    /// the scene and demanded (`demand`, as the payload's, or `demandSize` and `maxDemand` when it is more than the request allows;
    /// the answer is `ok` either way). When nothing is missing the elements read are the most recently read and the payload is
    /// brought within its budget, as after a query.
    fn show_fields(
        &mut self,
        v: &Value,
        fields: &crate::fields::FieldList,
        answer: &mut Value,
    ) -> Result<(), String> {
        if answer["ok"] != true || !answer["scene"].is_object() {
            return Ok(());
        }
        let filled = fields.fill(&mut answer["scene"], &self.content);
        if !filled.missing.is_empty() {
            let (columns, cells) = filled.columns();
            let asked = crate::demand::answer("scene", columns, vec![], vec![], cells, v)?;
            for key in ["demand", "demandSize", "maxDemand"] {
                if let Some(value) = asked.get(key) {
                    answer[key] = value.clone();
                }
            }
        } else {
            if fields.text {
                self.size_boxes_by_text(fields, answer)?;
            }
            if self.content.payload_budget().is_some() {
                self.content
                    .touch_payload(&filled.read_nodes, &filled.read_edges);
                while let Some(change) = self.content.payload_evictions() {
                    self.content.apply(&change, None, None)?;
                    self.log.push(json!({"payload": change}))?;
                }
            }
        }
        Ok(())
    }

    /// Provisional (#725): `fields.text`. The loaded values of the nodes become the text of their boxes (`measure` with
    /// `nodeText`), so the boxes are high enough for the lines and the routes end on them; the scene of the answer is the new one,
    /// with the fields, and `revision` and `layoutVersion` say what the drawing is now. Text that is already the session's changes
    /// nothing (a second request answers the same drawing).
    fn size_boxes_by_text(
        &mut self,
        fields: &crate::fields::FieldList,
        answer: &mut Value,
    ) -> Result<(), String> {
        let mut texts = fields.texts(&answer["scene"]);
        let held = &self.current()?.options.node_text;
        texts.retain(|id, spec| held.get(id) != Some(spec));
        if !texts.is_empty() {
            let request = json!({"op": "measure", "nodeText": texts});
            self.edit(&request, false)?;
            answer["scene"] = self.scene_value()?;
            fields.fill(&mut answer["scene"], &self.content);
        }
        let current = self.current()?;
        answer["revision"] = json!(current.revision);
        answer["layoutVersion"] = json!(current.layout_version);
        Ok(())
    }

    /// Provisional (#448, step 4): `expandScope` grows the scope of a scope session. Request: `at` (ids of stubs or members; by
    /// default the stubs that end a boundary edge: the frontier) with `hops` (default 0: those nodes themselves become members),
    /// or `moreHops: k` (k more hops from the declared anchors, with the declared direction and edge kinds); `direction` and
    /// `edgeTypes` for the traversal; `blocks`, `round` and `maxDemand` as `openScope`; `layout: "fresh"` for a re-import of the
    /// union instead of the patch; the patch's `expectedRevision` and `expectedLayoutVersion`; `scene`. A block of another store
    /// revision is refused (`stale`), a request that needs blocks is answered with the demand, and the session is unchanged in
    /// both cases. The new members join through the patch path (the drawing keeps its state and is laid out again by the patch's
    /// own rules) or, with `layout: "fresh"`, through `import` of the sorted union, which is what `openScope` of the larger scope
    /// gives. The change log is cleared (a replica's `changesSince` answers `resync`; it restores from `export`).
    fn expand_scope(&mut self, v: &Value) -> Result<Value, String> {
        let Some(partial) = self.partial.clone() else {
            return Err("expandScope needs a scope session (openScope with open: true)".into());
        };
        if self.batch.is_some() {
            return Err(
                "A batch is open: expandScope is refused until it is committed or aborted".into(),
            );
        }
        let keep = match v.get("keep") {
            None | Some(Value::Null) => Vec::new(),
            Some(k) => k
                .as_array()
                .and_then(|l| {
                    l.iter()
                        .map(|x| x.as_str().map(str::to_string))
                        .collect::<Option<Vec<_>>>()
                })
                .ok_or("expandScope: keep must be a list of strings")?,
        };
        let current = self.current()?;
        let graph = current.source_graph.as_deref().unwrap_or(&current.graph);
        let expanded = match crate::scope::expand::expand(&partial, graph, v) {
            Ok(crate::scope::expand::Outcome::Expanded(e)) => *e,
            Ok(crate::scope::expand::Outcome::Nothing) => {
                let mut answer = json!({"ok": true, "expanded": false, "revision": current.revision,
                    "layoutVersion": current.layout_version, "added": {"nodes": 0, "edges": 0}});
                answer["storeRevision"] = partial.store_revision.clone();
                answer["completeness"] = crate::scope::expand::completeness_of(&partial);
                return Ok(answer);
            }
            Err(refusal) => return Ok(refusal),
        };
        // Step 6: a session with a budget makes room (evicts the farthest unpinned members) or refuses, before anything is applied.
        let expanded = match crate::scope::evict::make_room(&partial, graph, expanded, &keep) {
            Ok(e) => e,
            Err(refusal) => return Ok(refusal),
        };
        // Provisional (#598): what the early check left (a session with a budget) is checked with the eviction known.
        let after =
            (graph.nodes.len() + expanded.nodes.len()).saturating_sub(expanded.remove.len());
        if let Err(mut refusal) = (crate::scope::Cap {
            view: Some(crate::MAX_VIEW_LIMIT),
            ..Default::default()
        })
        .check(after)
        {
            refusal["atLeast"] = json!(false);
            return Ok(refusal);
        }
        let added = json!({"nodes": expanded.nodes.len(), "edges": expanded.edges.len()});
        let mut answer = self.merge_scope_change(v, expanded)?;
        answer["expanded"] = json!(true);
        answer["added"] = added;
        Ok(answer)
    }

    /// Provisional (#448, step 6): `evictScope` takes members of a scope session back to stubs, on the host's say. Request:
    /// `{keep: [ids]}` (everything that is not in the declared scope, in `keep` or an ancestor of those goes) or `{drop: [ids]}`
    /// (exactly those members; a member of the declared scope is refused as `pinned`), with the patch's `layout` (`"patch"` or
    /// `"fresh"`), `scene`, `expectedRevision` and `expectedLayoutVersion`. Ids that are no members are left out and listed as
    /// `absent`. The change goes through the patch path like an expansion (in reverse): one revision, the log cleared, the open
    /// ends and counts recomputed. Nothing to evict answers `{evicted: [], changed: false}` and changes nothing.
    fn evict_scope(&mut self, v: &Value) -> Result<Value, String> {
        let Some(partial) = self.partial.clone() else {
            return Err("evictScope needs a scope session (openScope with open: true)".into());
        };
        if self.batch.is_some() {
            return Err(
                "A batch is open: evictScope is refused until it is committed or aborted".into(),
            );
        }
        let current = self.current()?;
        let graph = current.source_graph.as_deref().unwrap_or(&current.graph);
        let (merge, absent) = match crate::scope::evict::explicit(&partial, graph, v) {
            Ok(done) => done,
            Err(refusal) => return Ok(refusal),
        };
        let Some(merge) = merge else {
            let mut answer = json!({"ok": true, "changed": false, "evicted": [], "absent": absent,
                "revision": current.revision, "layoutVersion": current.layout_version});
            answer["storeRevision"] = partial.store_revision.clone();
            answer["completeness"] = crate::scope::expand::completeness_of(&partial);
            return Ok(answer);
        };
        let mut answer = self.merge_scope_change(v, merge)?;
        answer["changed"] = json!(true);
        answer["absent"] = json!(absent);
        Ok(answer)
    }

    /// The merge of an accepted change of a scope session's members (an expansion, an eviction, or both): through the patch path
    /// under the session's own revision, or with `layout: "fresh"` through the import of the sorted union. The answer is the
    /// patch's or the import's, plus the new scope record (`scope`, `scopeKey`, `storeRevision`, `completeness`, `stubs`,
    /// `boundary`, `boundaryCounts`, `reparented`, `rounds`), `evicted` when members went back to stubs, and `scopeSize` and
    /// `budget` for a session with a budget. A change that the patch path refuses leaves the scope as it was.
    fn merge_scope_change(
        &mut self,
        v: &Value,
        mut expanded: crate::scope::expand::Expanded,
    ) -> Result<Value, String> {
        // Provisional (#598): `"defer"` is the patch path with the layout left for the first request that needs the drawing (the
        // session mode `onDemand` does the same without it); `"fresh"` defers through the session mode only.
        let (fresh, defer) = match v.get("layout").and_then(Value::as_str) {
            None | Some("patch") => (false, false),
            Some("fresh") => (true, false),
            Some("defer") => (false, true),
            Some(other) => {
                return Err(format!(
                    "{}: layout must be \"patch\", \"fresh\" or \"defer\", not {other:?}",
                    v["op"].as_str().unwrap_or("expandScope")
                ))
            }
        };
        let gone: std::collections::BTreeSet<&str> =
            expanded.remove.iter().map(String::as_str).collect();
        // ADR 0051 section 6 (#693): a scope that grows across the threshold is drawn again with the default of a large scope.
        let held_nodes = {
            let current = self.current()?;
            current
                .source_graph
                .as_deref()
                .unwrap_or(&current.graph)
                .nodes
                .len()
        };
        let after = held_nodes.saturating_sub(expanded.remove.len()) + expanded.nodes.len();
        let fresh = fresh || self.crosses_into_large_default(v, after);
        // The union a fresh layout imports (a copy, taken before the session is touched).
        let union = if fresh {
            let current = self.current()?;
            let graph = current.source_graph.as_deref().unwrap_or(&current.graph);
            let mut nodes: Vec<arqlet_model::Node> = graph
                .nodes
                .iter()
                .filter(|n| !gone.contains(n.id.as_str()))
                .cloned()
                .collect();
            for n in &mut nodes {
                if let Some((_, parent)) = expanded.reparent.iter().find(|(id, _)| *id == n.id) {
                    n.parent_id = Some(parent.clone());
                }
                if expanded.orphan.contains(&n.id) {
                    n.parent_id = None;
                }
            }
            nodes.extend(expanded.nodes.iter().cloned());
            nodes.stable_sort_by(|a, b| a.id.cmp(&b.id));
            let mut edges: Vec<arqlet_model::Edge> = graph
                .edges
                .iter()
                .filter(|e| {
                    !gone.contains(e.source.as_str())
                        && !e.target.as_deref().is_some_and(|t| gone.contains(t))
                })
                .cloned()
                .collect();
            edges.extend(expanded.edges.iter().cloned());
            edges.stable_sort_by(|a, b| a.id.cmp(&b.id));
            Some((nodes, edges))
        } else {
            None
        };
        // The new record is moved out of the change (one copy of its lists, not three) and shared with the session.
        let new_partial = std::sync::Arc::new(std::mem::take(&mut expanded.partial));
        let before = self.partial.replace(std::sync::Arc::clone(&new_partial));
        let mut large_default = None;
        let result = if let Some((nodes, edges)) = union {
            let members = nodes.len().max(1);
            let mut import = json!({"op": "import", "graph": {"nodes": nodes, "edges": edges}, "limit": members});
            for key in ["scene", "nextMark"] {
                if let Some(value) = v.get(key) {
                    import[key] = value.clone();
                }
            }
            let named = self.seed_options(&mut import, v);
            large_default = crate::scope::apply_large_scope_default(&mut import, members, named);
            self.named_view = named;
            self.answer(&import).map(|answer| {
                // `import` makes the session ordinary again: the new scope goes back in.
                self.partial = Some(std::sync::Arc::clone(&new_partial));
                answer
            })
        } else {
            let mut changes: Vec<Value> = expanded
                .reparent
                .iter()
                .map(|(id, parent)| json!({"id": id, "parentId": parent}))
                .collect();
            changes.extend(
                expanded
                    .orphan
                    .iter()
                    .map(|id| json!({"id": id, "parentId": null})),
            );
            let mut patch = json!({"nodes": expanded.nodes, "edges": expanded.edges});
            if !changes.is_empty() {
                patch["changeNodes"] = json!(changes);
            }
            if !expanded.remove.is_empty() {
                patch["removeNodes"] = json!(expanded.remove);
            }
            let mut request = json!({"op": "patch", "patch": patch});
            if defer {
                request["layout"] = json!("defer");
            }
            for key in ["scene", "expectedRevision", "expectedLayoutVersion"] {
                if let Some(value) = v.get(key) {
                    request[key] = value.clone();
                }
            }
            let done = self.edit(&request, v["scene"].as_bool() != Some(false));
            if done.is_ok() {
                // As the `patch` operation: the content marks follow the new members (they have no content yet), and the
                // change log is forgotten, so that a replica behind it resyncs (`changesSince` does not answer "no changes").
                self.structure_changed(&request["patch"]);
                self.log.clear();
            }
            done
        };
        let mut answer = match result {
            Ok(answer) => answer,
            Err(error) => {
                self.partial = before;
                return Err(error);
            }
        };
        if let Some(report) = large_default {
            answer["scopeDefault"] = report;
        }
        let p = &*new_partial;
        answer["scope"] = p.scope.clone();
        answer["scopeKey"] = json!(p.scope_key);
        answer["storeRevision"] = p.store_revision.clone();
        answer["completeness"] = crate::scope::expand::completeness_of(p);
        answer["stubs"] = json!(p.stubs);
        answer["boundary"] = json!(p.boundary);
        answer["boundaryCounts"] = json!(crate::scope::expand::counts_of(p));
        answer["reparented"] = json!(p.reparented);
        answer["rounds"] = json!(v["round"].as_u64().unwrap_or(0));
        if !expanded.remove.is_empty() || v["op"] == "evictScope" {
            answer["evicted"] = json!(expanded.remove);
        }
        if let Some(size) = &expanded.size {
            answer["scopeSize"] = size.json();
        }
        if let Some(page) = &expanded.page {
            answer["page"] = page.clone();
        }
        if let Some(budget) = &p.budget {
            answer["budget"] = budget.clone();
        }
        Ok(answer)
    }

    /// Provisional (#585): `refreshScope` brings a scope session to a newer store revision by diff. Request: `storeRevision` (the
    /// revision the blocks were read at, required), `blocks`, `round` and `maxDemand` as `openScope`, `layout` (`"patch"`, the
    /// default, or `"fresh"`), `options` (with a fresh layout, as the import takes them), `scene`, `expectedRevision` and
    /// `expectedLayoutVersion`. The declared scope is resolved again from the blocks (the demand names its anchors, then the
    /// members the new revision reaches), compared with the members the session holds, and the difference is applied as one
    /// change: through the patch path, or, with `layout: "fresh"` (or when the difference cannot be said as a patch), through the
    /// import of the new members. The stubs, boundary and completeness are those of the new scope; the expansions and evictions are
    /// forgotten (the session is the declared scope at the new revision); the change log is cleared. A request that needs blocks
    /// is answered with the demand, and every refusal leaves the session as it was. The same store revision is nothing to do.
    fn refresh_scope(&mut self, v: &Value) -> Result<Value, String> {
        let Some(partial) = self.partial.clone() else {
            return Err("refreshScope needs a scope session (openScope with open: true)".into());
        };
        // As `expandScope`: `"defer"` is the patch path with the layout left for the first request that needs the drawing.
        let (fresh, defer) = match v.get("layout").and_then(Value::as_str) {
            None | Some("patch") => (false, false),
            Some("fresh") => (true, false),
            Some("defer") => (false, true),
            Some(other) => {
                return Err(format!(
                    "refreshScope: layout must be \"patch\", \"fresh\" or \"defer\", not {other:?}"
                ))
            }
        };
        // A layout that is pending stays pending unless the request names the layout (criterion D1): a refresh without `layout` is
        // a deferred one there, as the session mode `onDemand` makes it for a session that has no pending layout.
        let defer = defer || (self.pending.is_some() && v.get("layout").is_none_or(Value::is_null));
        crate::diff::check_expected(v, self.current()?, None, None)?;
        let scope_record = |answer: &mut Value, p: &arqlet_model::PartialScope, rounds: u64| {
            answer["scope"] = p.scope.clone();
            answer["scopeKey"] = json!(p.scope_key);
            answer["storeRevision"] = p.store_revision.clone();
            answer["completeness"] = crate::scope::expand::completeness_of(p);
            answer["stubs"] = json!(p.stubs);
            answer["boundary"] = json!(p.boundary);
            answer["boundaryCounts"] = json!(crate::scope::expand::counts_of(p));
            answer["reparented"] = json!(p.reparented);
            answer["rounds"] = json!(rounds);
            if let Some(budget) = &p.budget {
                answer["budget"] = budget.clone();
            }
        };
        if v.get("storeRevision") == Some(&partial.store_revision) {
            let current = self.current()?;
            let mut answer = json!({"ok": true, "refreshed": false, "changed": false,
                "revision": current.revision, "layoutVersion": current.layout_version});
            scope_record(&mut answer, &partial, 0);
            return Ok(answer);
        }
        let refreshed = match crate::scope::refresh::refresh(&partial, v) {
            Ok(refreshed) => refreshed,
            Err(refusal) => return Ok(refusal),
        };
        let (members, _) = crate::diff::revision_of(&refreshed.graph)?;
        // ADR 0051 section 6 (#693): a scope refreshed across the threshold is drawn again with the default of a large scope.
        let fresh = fresh || self.crosses_into_large_default(v, members.nodes.len());
        let current = self.current()?;
        let diff = crate::diff::compare(current, &members, 0);
        let (revision, layout_version) = (current.revision, current.layout_version);
        let held = current.source_graph.as_deref().unwrap_or(&current.graph);
        let kept: std::collections::BTreeSet<&str> =
            members.nodes.iter().map(|n| n.id.as_str()).collect();
        let released: Vec<&str> = held
            .nodes
            .iter()
            .map(|n| n.id.as_str())
            .filter(|id| !kept.contains(id))
            .collect();
        let new = &refreshed.partial;
        let record_same = new.stubs == partial.stubs
            && new.boundary == partial.boundary
            && new.reparented == partial.reparented;
        let history = !partial.expansions.is_empty() || !partial.evictions.is_empty();
        let mut answer = if diff.is_empty() && record_same && !history && !fresh {
            // Nothing the session draws changed: only the revision it reads at. A replica must still resync (its record is older).
            self.partial = Some(std::sync::Arc::new(new.clone()));
            self.log.clear();
            json!({"ok": true, "refreshed": true, "changed": false,
                "revision": revision, "layoutVersion": layout_version})
        } else {
            let counts = json!({
                "nodes": {"added": diff.nodes_added, "removed": diff.nodes_removed, "changed": diff.nodes_changed},
                "edges": {"added": diff.edges_added, "removed": diff.edges_removed, "changed": diff.edges_changed}});
            let released = (!released.is_empty()).then(|| json!(released));
            let before = self.partial.replace(std::sync::Arc::new(new.clone()));
            let mut large_default = None;
            let applied = if fresh || !diff.expressible() {
                let mut import = json!({"op": "import", "graph": refreshed.graph, "limit": members.nodes.len().max(1)});
                for key in ["scene", "nextMark"] {
                    if let Some(value) = v.get(key) {
                        import[key] = value.clone();
                    }
                }
                let named = self.seed_options(&mut import, v);
                large_default = crate::scope::apply_large_scope_default(
                    &mut import,
                    members.nodes.len(),
                    named,
                );
                self.named_view = named;
                if defer {
                    import["layout"] = json!("defer");
                }
                // `import` makes the session ordinary again: the new scope goes back in.
                self.answer(&import).inspect(|_| {
                    self.partial = Some(std::sync::Arc::new(new.clone()));
                })
            } else {
                let mut request = json!({"op": "patch", "patch": diff.patch});
                if defer {
                    request["layout"] = json!("defer");
                }
                for key in ["scene", "expectedRevision", "expectedLayoutVersion"] {
                    if let Some(value) = v.get(key) {
                        request[key] = value.clone();
                    }
                }
                let done = self.edit(&request, v["scene"].as_bool() != Some(false));
                if done.is_ok() {
                    // As the `patch` operation: the content marks follow the new members, and a replica behind the log resyncs.
                    self.structure_changed(&request["patch"]);
                }
                done
            };
            let mut answer = match applied {
                Ok(answer) => answer,
                Err(error) => {
                    self.partial = before;
                    return Err(error);
                }
            };
            self.log.clear();
            answer["changed"] = json!(true);
            answer["refreshed"] = json!(true);
            answer["diff"] = counts;
            if let Some(report) = large_default {
                answer["scopeDefault"] = report;
            }
            if let Some(released) = released {
                answer["released"] = released;
            }
            if let Some(size) = &refreshed.size {
                answer["scopeSize"] = size.json();
            }
            answer
        };
        answer["previousStoreRevision"] = partial.store_revision.clone();
        scope_record(&mut answer, new, refreshed.rounds);
        Ok(answer)
    }

    /// Provisional (#448, step 2): `openScope` with `open: true`. The request is that of the stateless `openScope` (scope,
    /// blocks, revision, round, maxDemand) plus the import's `options`, `layout`, `scene` and `nextMark`. While blocks are
    /// still needed the answer is the demand (or a refusal) and the session is unchanged. Once the scope is resolved the
    /// members are imported as an ordinary graph (the import path, no other graph semantics: stubs and boundary edges are not
    /// nodes and not edges) and the session keeps the scope definition, the store revision, the stubs, the boundary and
    /// `reparented`. The answer is the import's, plus `scope`, `scopeKey`, `storeRevision`, `completeness`, `stubs`, `boundary`,
    /// `boundaryCounts`, `reparented` and `rounds`. Layout simply lays out the members (open ends in layout are step 3).
    fn open_scope(&mut self, v: &Value) -> Result<Value, String> {
        if v.get("limit").is_some_and(|l| !l.is_null()) {
            return Err("openScope with open takes no `limit`: the scope is the bound".into());
        }
        if let Some(refusal) = refuse_visible_node_budget(v) {
            return Err(refusal);
        }
        // Provisional (#598): the bounds that refuse by the member count are checked as the members become known, before the
        // blocks of the next level are asked for: the view limit of the session, and the nodes of a budget.
        let budget = match v.get("budget").filter(|b| !b.is_null()) {
            Some(b) => Some(
                crate::scope::evict::parse_budget(b)
                    .map_err(|m| format!("openScope: budget: {m}"))?,
            ),
            None => None,
        };
        // Provisional (ADR 0049 section 3): the byte budget of the payload (properties of nodes and edges), in portable bytes.
        let payload_budget = match v.get("payloadBudget").filter(|b| !b.is_null()) {
            Some(b) => {
                Some(crate::content::budget_bytes(b).map_err(|m| format!("openScope: {m}"))?)
            }
            None => None,
        };
        // ADR 0043 step 6d: the automatic first page at hubs.
        let auto_page = match v.get("autoPage") {
            Some(a) => crate::scope::expand::stored_auto_page(a)
                .map_err(|m| format!("openScope: autoPage: {m}"))?,
            None => None,
        };
        let cap = crate::scope::Cap {
            view: Some(crate::MAX_VIEW_LIMIT),
            budget_nodes: budget
                .as_ref()
                .and_then(|b| b.nodes)
                .and_then(|n| usize::try_from(n).ok()),
            budget_bytes: budget.as_ref().and_then(|b| b.bytes),
        };
        // Provisional (ADR 0050, step 1): the seeds of a query are the nodes it returns over the graph this session holds.
        let seed_ids = match crate::scope::query_seed(&v["scope"]) {
            Some((query, params, column)) => {
                match self.query_seed_ids(&query, &params, column.as_deref()) {
                    Ok(ids) => Some(ids),
                    Err(refusal) => return Ok(refusal),
                }
            }
            None => None,
        };
        let scoped = crate::scope::open_scope_capped(v, &cap, seed_ids.as_deref());
        if scoped["ok"].as_bool() != Some(true) {
            return Ok(scoped);
        }
        let mut partial =
            crate::scope::partial_of(&scoped).ok_or("openScope answered without a scope")?;
        // Step 6: a budget. The declared scope is what a session never holds less than, so a scope that does not fit is refused.
        partial.auto_page = auto_page;
        let mut size = None;
        if let Some(budget) = budget {
            let nodes: Vec<arqlet_model::Node> =
                serde_json::from_value(scoped["graph"]["nodes"].clone())
                    .map_err(|e| e.to_string())?;
            let edges: Vec<arqlet_model::Edge> =
                serde_json::from_value(scoped["graph"]["edges"].clone())
                    .map_err(|e| e.to_string())?;
            match crate::scope::evict::check_open(&budget, &nodes, &edges, &partial) {
                Ok(s) => size = Some(s),
                Err(refusal) => return Ok(refusal),
            }
            let mut canonical = serde_json::Map::new();
            if let Some(n) = budget.nodes {
                canonical.insert("nodes".into(), json!(n));
            }
            if let Some(n) = budget.bytes {
                canonical.insert("bytes".into(), json!(n));
            }
            partial.budget = Some(Value::Object(canonical));
        }
        let members = scoped["graph"]["nodes"].as_array().map_or(0, Vec::len);
        let mut import = json!({"op": "import", "graph": scoped["graph"], "limit": members.max(1)});
        for key in ["options", "layout", "scene", "nextMark", "graphForm"] {
            if let Some(value) = v.get(key) {
                import[key] = value.clone();
            }
        }
        // ADR 0051 section 6 (#693): the default of a large scope; the answer says it applied.
        let large_default =
            crate::scope::apply_large_scope_default(&mut import, members, (false, false));
        self.named_view = crate::scope::named_view_options(&v["options"]);
        // The import's own answer carries the scene, and the scene draws the open ends of the scope: the scope is set before the
        // import (which clears it again once it has answered) and put back where it was when the import is refused.
        let before = self.partial.replace(std::sync::Arc::new(partial.clone()));
        let mut answer = match self.answer(&import) {
            Ok(answer) => answer,
            Err(error) => {
                self.partial = before;
                return Err(error);
            }
        };
        self.partial = Some(std::sync::Arc::new(partial));
        // The import began a content without a budget; the session now loads its payload on demand, within it.
        if let Some(bytes) = payload_budget {
            self.content
                .apply(&json!({"loaded": {"payloadBudget": bytes}}), None, None)?;
            answer["payloadBudget"] = json!(bytes);
        }
        for (to, from) in [
            ("scope", "scope"),
            ("scopeKey", "scopeKey"),
            ("storeRevision", "revision"),
            ("completeness", "completeness"),
            ("stubs", "stubs"),
            ("boundary", "boundary"),
            ("boundaryCounts", "boundaryCounts"),
            ("reparented", "reparented"),
            ("rounds", "rounds"),
        ] {
            answer[to] = scoped[from].clone();
        }
        // Provisional (ADR 0050, step 1): the hash of an expression and the bound of its rule, when it has them.
        for key in ["q", "bound"] {
            if let Some(value) = scoped.get(key) {
                answer[key] = value.clone();
            }
        }
        if let Some(report) = large_default {
            answer["scopeDefault"] = report;
        }
        if let Some(size) = size {
            answer["scopeSize"] = size.json();
        }
        if let Some(budget) = self.partial.as_ref().and_then(|p| p.budget.clone()) {
            answer["budget"] = budget;
        }
        if let Some(auto_page) = self.partial.as_ref().and_then(|p| p.auto_page.clone()) {
            answer["autoPage"] = auto_page;
        }
        Ok(answer)
    }

    /// Provisional (ADR 0050, step 1): the ids of the nodes a query seed returns, ascending, from the graph this session holds. Only a
    /// session that holds a whole graph can read one: a scope session would have to demand the frontier of the query (ADR 0044),
    /// which a later step does. Needs the cargo feature `query`. The `Err` is the refusal the request answers.
    fn query_seed_ids(
        &mut self,
        query: &str,
        params: &Value,
        column: Option<&str>,
    ) -> Result<Vec<String>, Value> {
        let refuse =
            |code: &str, message: String| json!({"ok": false, "error": code, "message": message});
        let Some(snapshot) = self.snapshot.as_ref() else {
            return Err(refuse(
                "scope",
                "a query seed reads the graph of the session: import or load one first".into(),
            ));
        };
        if self.partial.is_some() {
            return Err(refuse(
                "scope",
                "a query seed on a scope session is not supported yet (it would demand the frontier of the query, ADR 0044)".into(),
            ));
        }
        let request = json!({"op": "query", "query": query, "params": params});
        let answer = crate::query::query_cached(
            snapshot,
            Some(&self.content),
            &mut self.query_cache,
            &request,
        )
        .map_err(|e| refuse("scope", format!("the query of the seeds failed: {e}")))?;
        if answer["ok"].as_bool() != Some(true) {
            return Err(answer);
        }
        crate::scope::seed_ids_of_answer(&answer, column)
    }

    /// Provisional (#344, item 7): builds the property indexes the session was configured with (`index`), now. Nothing
    /// happens without a configuration, while a deferred layout is pending, or without a view.
    fn build_configured_indexes(&mut self) -> Vec<String> {
        if self.query_cache.configured().is_empty() || self.pending.is_some() {
            return Vec::new();
        }
        match self.snapshot.as_ref() {
            Some(snapshot) => self.query_cache.build_configured(snapshot, &self.content),
            None => Vec::new(),
        }
    }

    /// Provisional (#344, item 7): `{"op": "index", "keys": [...]}` sets the node properties whose index the session keeps
    /// ready, replacing the list (`[]` clears it). Each entry is a key (a string) or `{"on": "nodes", "key": k}`; an index
    /// spans every node that has a value of the key (a label is no part of it). The indexes are built at once, in the order
    /// given, by this request only. When a request drops the query store (an import, a toggle, a refine, a load) the setting
    /// stays and is marked pending: the next `query` builds the configured indexes (through the lazy path's functions), no other
    /// request does. A patch carries the indexes over as it always did; a payload leaves the changed columns to be made by the
    /// query that reads them, or by `index` again. All entries are checked first; a refused request changes nothing, and so
    /// does one whose work (nodes times keys) is above `MAX_INDEX_WORK`. Without `keys` the request only reports:
    /// `{ok, keys, kept}`; with them `{ok, keys, built}`. `[]` clears the setting and frees its indexes.
    fn index_config(&mut self, v: &Value) -> Result<Value, String> {
        #[cfg(not(feature = "query"))]
        {
            let _ = v;
            Err("index needs the cargo feature `query` of arqlet-runtime".into())
        }
        #[cfg(feature = "query")]
        {
            const MAX_KEYS: usize = 64;
            const MAX_KEY_BYTES: usize = 256;
            if v.get("keys").is_none() {
                let kept = match self.snapshot.as_ref() {
                    Some(s) if self.pending.is_none() => {
                        self.query_cache.kept_configured(s, &self.content)
                    }
                    _ => Vec::new(),
                };
                return Ok(
                    json!({"ok": true, "keys": self.query_cache.configured(), "kept": kept}),
                );
            }
            let list =v.get("keys").and_then(Value::as_array).ok_or(
                "index needs `keys`: an array of property keys (or objects {\"on\":\"nodes\",\"key\":k})",
            )?;
            if list.len() > MAX_KEYS {
                return Err(format!(
                    "index takes at most {MAX_KEYS} keys, got {}",
                    list.len()
                ));
            }
            let mut keys: Vec<String> = Vec::new();
            for (i, entry) in list.iter().enumerate() {
                let key = match entry {
                    Value::String(k) => k.as_str(),
                    Value::Object(o) => {
                        if let Some(bad) = o.keys().find(|k| !matches!(k.as_str(), "on" | "key")) {
                            return Err(format!("index entry {i}: unknown field {bad}"));
                        }
                        match o.get("on").and_then(Value::as_str) {
                            None | Some("nodes") => {}
                            Some("edges") => {
                                return Err(format!(
                                    "index entry {i}: indexes of edge properties are not supported (`on` must be \"nodes\")"
                                ))
                            }
                            Some(other) => {
                                return Err(format!(
                                    "index entry {i}: `on` must be \"nodes\", got {other:?}"
                                ))
                            }
                        }
                        if o.get("on").is_some_and(|on| !on.is_string()) {
                            return Err(format!("index entry {i}: `on` must be \"nodes\""));
                        }
                        o.get("key")
                            .and_then(Value::as_str)
                            .ok_or_else(|| format!("index entry {i}: `key` must be a string"))?
                    }
                    _ => {
                        return Err(format!(
                            "index entry {i} must be a string or an object {{\"on\", \"key\"}}"
                        ))
                    }
                };
                if key.is_empty() {
                    return Err(format!("index entry {i}: the key is empty"));
                }
                if crate::content::VIRTUAL_KEYS.contains(&key) {
                    return Err(format!(
                        "index entry {i}: {key} is a property of the model itself, not of the content"
                    ));
                }
                if key.len() > MAX_KEY_BYTES {
                    return Err(format!(
                        "index entry {i}: the key is longer than {MAX_KEY_BYTES} bytes"
                    ));
                }
                if keys.iter().any(|k| k == key) {
                    return Err(format!("index entry {i}: {key} is listed twice"));
                }
                keys.push(key.to_string());
            }
            // Against the content, when the session has a view: a key that no node has, a column of mixed types or content that
            // loads on demand cannot be indexed, and saying so now beats an index that silently never exists.
            if self.snapshot.is_some() && !keys.is_empty() {
                if self.content.loaded.is_some() {
                    return Err(
                        "index: the session loads its content on demand (payload with `loaded`); a property index needs complete content"
                            .into(),
                    );
                }
                let side = self.content.side(true);
                for key in &keys {
                    let column = side
                        .column(key)
                        .ok_or_else(|| format!("index: no node has the property {key}"))?;
                    if column.kind().is_none() {
                        return Err(format!(
                            "index: the values of {key} are not of one type (boolean, integer, float or string), so no index can be built"
                        ));
                    }
                }
            }
            if let Some(snapshot) = self.snapshot.as_ref() {
                let nodes = arqlet_model::GraphRead::node_count(&crate::reads::graph_of(snapshot));
                if crate::query::index_work(nodes, keys.len()) > self.query_cache.index_cap() {
                    return Err(format!(
                        "index: {} keys over {nodes} nodes is above the limit of {} (nodes times keys); name fewer keys",
                        keys.len(),
                        self.query_cache.index_cap()
                    ));
                }
            }
            self.query_cache.set_configured(keys.clone());
            // With a layout pending nothing is built now (the snapshot is the older drawing's): the first query after the
            // layout does.
            if self.pending.is_some() {
                self.query_cache.mark_pending();
            }
            let built = self.build_configured_indexes();
            Ok(json!({"ok": true, "keys": keys, "built": built}))
        }
    }

    /// The id tables of the source graph for `Content`, made when the session has none for this graph (an `Arc`: a source
    /// graph that is not shared has none, and the content then counts from the graph's ids as it always did).
    /// Selected properties for a bounded view (#338), without exporting unrelated rows or loaded marks.
    fn scoped_content(&mut self, v: &Value) -> Result<Value, String> {
        use std::collections::{BTreeMap, BTreeSet};
        let ids: BTreeSet<String> = serde_json::from_value(v["nodeIds"].clone())
            .map_err(|_| "content nodeIds must be a list of strings")?;
        let keys: Option<BTreeSet<String>> = v
            .get("keys")
            .map(|keys| serde_json::from_value(keys.clone()))
            .transpose()
            .map_err(|_| "content keys must be a list of strings")?;
        crate::demand::limits(v)?;
        self.refresh_graph_ids();
        // The first bounded read can allocate the source id tables; memory accounting must see them.
        self.weight_rest.set(None);
        let snapshot = self.snapshot.as_ref().ok_or("Nothing imported yet")?;
        let graph = snapshot.whole_graph();
        let reads = if self.graph_ids.is_none() {
            crate::trace::kept_reads(
                snapshot,
                Some(crate::trace::CacheRef::Mut(&mut self.query_cache)),
            )
        } else {
            None
        };
        let mut nodes = BTreeMap::new();
        let mut missing: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut rows = Vec::new();
        for id in ids {
            let at = if let Some(reads) = &reads {
                reads.node(&id).map(|p| p as usize)
            } else if let Some(index) = &self.graph_ids {
                index.node_position(graph, &id)
            } else {
                graph.nodes.iter().position(|node| node.id == id)
            };
            let node = at
                .map(|p| &graph.nodes[p])
                .ok_or_else(|| format!("Unknown node in content: {id}"))?;
            let values = if let Some(keys) = &keys {
                let mut values = BTreeMap::new();
                for key in keys {
                    if !self.content.known(true, &id, &node.kind, key) {
                        missing.entry(key.clone()).or_default().push(id.clone());
                    }
                    if let Some(value) = self.content.side(true).value(&id, key) {
                        values.insert(key.clone(), value);
                    }
                }
                values
            } else {
                if self
                    .content
                    .loaded
                    .as_ref()
                    .is_some_and(|loaded| !loaded.row_loaded(true, &id))
                {
                    rows.push(id.clone());
                }
                self.content.node(&id).unwrap_or_default()
            };
            nodes.insert(id, values);
        }
        if !missing.is_empty() || !rows.is_empty() {
            let cells = missing.values().map(|ids| ids.len() as u64).sum();
            let columns = missing
                .into_iter()
                .map(|(key, ids)| json!({"on": "nodes", "key": key, "ids": ids}))
                .collect();
            return crate::demand::answer("content", columns, rows, vec![], cells, v);
        }
        Ok(
            json!({"ok": true, "contentRevision": self.content.revision, "sequence": self.log.sequence,
            "nodes": nodes, "edges": {}}),
        )
    }

    fn refresh_graph_ids(&mut self) {
        // The whole graph of a bounded view is chunked (#521): its tables are those of the chunked source, which is the same
        // lists in the same order as the flat form readers get.
        if let Some(full) = self.snapshot.as_ref().and_then(|s| s.full_graph.as_ref()) {
            if !self
                .graph_ids
                .as_ref()
                .is_some_and(|i| i.describes_source(full))
            {
                self.graph_ids = Some(crate::content::GraphIds::of_source(full));
            }
            return;
        }
        let source = self.snapshot.as_ref().and_then(|s| s.whole_arc());
        match source {
            Some(a) if self.graph_ids.as_ref().is_some_and(|i| i.describes(a)) => {}
            Some(a) => self.graph_ids = Some(crate::content::GraphIds::new(a)),
            None => self.graph_ids = None,
        }
    }

    /// Provisional (ADR 0049 section 3): after a query of a session with a payload budget. What the answer read is the most recently
    /// read (only an answer that has rows reads what it needs; a demand's reads are not kept); then the least recently read elements
    /// go until the payload is within the budget, as a payload change (`evict`) that goes into the change log like any other. The
    /// structure is not touched.
    fn keep_payload_within_budget(&mut self, answered: bool) -> Result<(), String> {
        let (nodes, edges) = self.query_cache.take_payload_reads();
        if !answered {
            return Ok(());
        }
        self.content.touch_payload(&nodes, &edges);
        while let Some(change) = self.content.payload_evictions() {
            self.content.apply(&change, None, None)?;
            self.log.push(json!({"payload": change}))?;
        }
        Ok(())
    }

    /// `payload`: applies it and says whether it goes into the change log (a change of the content, or of what is loaded).
    /// Provisional (#845, ADR 0058 D2): `columns`, see `crate::column_load`. The loads are `payload` writes, each in the change log.
    fn columns_op(&mut self, v: &Value) -> Result<Value, String> {
        self.compact_chunks();
        let request = match crate::column_load::plan(self.current()?, &self.content, v)? {
            Ok(request) => request,
            Err(refusal) => return Ok(refusal),
        };
        if let Some(request) = request {
            // One request, applied or not: if the log refuses it, the content is as it was.
            let saved = self.content.clone();
            let cascade = self.payload_cascade(&request);
            let (_, log) = self.payload_apply(&request)?;
            if log {
                if let Err(e) = self
                    .log
                    .push_with(json!({"payload": payload_part(&request)}), cascade)
                {
                    self.content = saved;
                    return Err(e);
                }
            }
        }
        Ok(json!({"ok": true, "columns": self.content.column_report(),
            "memoryBytes": self.content.heap_bytes(), "contentRevision": self.content.revision,
            "sequence": self.log.sequence}))
    }

    fn payload_apply(&mut self, v: &Value) -> Result<(Value, bool), String> {
        // A payload reads the whole graph by position (#778).
        self.compact_chunks();
        let before = self.content.revision;
        self.refresh_graph_ids();
        let graph = self.snapshot.as_ref().map(|s| s.whole_ref());
        let answer = self.content.apply(v, graph, self.graph_ids.as_ref())?;
        // A change of the marks (what the host loaded) goes into the log too, so that a replica answers as the primary does
        // (a demand where the primary has one, null where it is complete): #278.
        let log = self.content.revision != before || v.get("loaded").is_some_and(|l| !l.is_null());
        Ok((answer, log))
    }

    /// Provisional (#448, step 2): the refusal of an operation that writes the graph of a scope session, `None` otherwise. Every way
    /// into the session (the value path in `answer`, the text paths of `run_text` that read a graph into its type) asks it.
    fn scope_write_refusal(&self, op: Option<&str>) -> Option<String> {
        if self.partial.is_some()
            && matches!(
                op,
                Some(
                    "patch"
                        | "change"
                        | "diff"
                        | "payload"
                        | "payloadColumns"
                        | "queryWrite"
                        | "batch"
                        | "add"
                )
            )
        {
            return Some(format!(
                "{} is refused on a scope session: it holds a cut of the store's graph (open a scope again, or import a whole graph)",
                op.unwrap_or("")
            ));
        }
        None
    }

    /// `payload` for a request the session owns (read from text): its parts go into the change log by being moved, not copied.
    fn payload_owned(&mut self, mut v: Value) -> Value {
        if self.pending.is_some() && needs_layout(&v) {
            return self.run_value(&v);
        }
        let result = (|| -> Result<Value, String> {
            let (mut answer, log) = self.payload_apply(&v)?;
            if log {
                answer["sequence"] = json!(self
                    .log
                    .push(json!({"payload": payload_part_owned(&mut v)}))?);
            }
            Ok(answer)
        })();
        result.unwrap_or_else(|error| json!({"ok": false, "error": error}))
    }

    /// The part of `import` after the request is read: the cap, the layout (or its deferral), and a session that starts again.
    fn import_request(
        &mut self,
        request: Request,
        defer: bool,
        next_mark: Option<u64>,
        with_scene: bool,
        form: crate::graph_form::GraphForm,
    ) -> Result<Value, String> {
        if let Request::Import { graph, .. } = &request {
            if self.import_over_cap(graph).is_some() {
                return Err("tooLarge".into());
            }
        }
        let mut answer = if defer {
            self.import_deferred(request, with_scene)?
        } else {
            self.apply(handle(request), with_scene)?
        };
        self.content = Default::default();
        self.log.clear();
        self.lookups.drop_own();
        self.kept.clear();
        self.partial = None;
        self.add_import_counts(&mut answer);
        if let Some(next) = next_mark {
            self.next_mark = self.next_mark.max(next);
        }
        self.hold_graph_form(form, defer);
        Ok(answer)
    }

    /// Provisional (#605, PR 5): after an import, moves the whole graph into the compact base when the import asked for `graphForm:
    /// "compact"` and the session can hold it (a deferred, bounded import: the structure-only session); else the session stays flat and
    /// says why (`memory`). The tables keyed by the chunks' positions are dropped with the chunks.
    fn hold_graph_form(&mut self, form: crate::graph_form::GraphForm, deferred: bool) {
        // Set only here, after the import succeeded: a refused import leaves what the session reported before.
        self.form_requested = form;
        self.form_reason = None;
        if self.form_requested != crate::graph_form::GraphForm::Compact {
            return;
        }
        if !deferred {
            self.form_reason = Some("layoutNow");
            return;
        }
        let Some(snapshot) = self.snapshot.as_mut() else {
            return;
        };
        match crate::graph_form::compact_snapshot(snapshot) {
            Ok(()) => {
                self.graph_ids = None;
                self.chunk_adj = None;
                self.weight_rest.set(None);
            }
            Err(why) => self.form_reason = Some(why),
        }
    }

    /// Provisional (#605, PR 5): whether the session holds its whole graph as the compact base.
    fn holds_compact(&self) -> bool {
        self.snapshot
            .as_ref()
            .is_some_and(|s| s.compact_whole.is_some())
    }

    /// Provisional (ADR 0054, S3): the compact snapshot with a delta in place (an empty one when it had none): the memos of a revision
    /// (its plain graph, its folded columns) live in its delta, never in the base that every revision shares.
    fn install_compact_delta(&mut self) {
        if let Some(with) = self
            .snapshot
            .as_ref()
            .and_then(Snapshot::with_compact_delta)
        {
            if self
                .snapshot
                .as_ref()
                .is_some_and(|s| s.compact_delta.is_none())
            {
                self.snapshot.set(with);
            }
        }
    }

    /// Provisional (ADR 0054, S3, #856): runs `op` (`crate::graph_form::written_on_compact`) on a session that holds the compact base.
    /// The whole graph of the revision (base with delta applied) is made plain once (kept with the delta), the request runs as it does
    /// on a flat session (so its answer is the flat session's), and the snapshot it leaves goes back to the compact form: the
    /// same base and delta when the whole graph is untouched (a read), else the next delta over the same base (`between`). The base
    /// is never written; the previous revision keeps its delta. The cost of a write is O(N) in this slice (the plain graph is made and
    /// compared), not O(change): see `benchmarks/results/compact-delta-856-*.md`.
    fn run_on_compact(&mut self, op: &str, v: &Value) -> Value {
        if self.snapshot.as_ref().is_none() {
            return json!({"ok": false, "error": "the session holds no snapshot"});
        }
        if op == "patch" {
            // What is refused is refused before anything is made (no delta installed, no memo): a stale request first, as on a flat
            // session, then what the compact form cannot hold.
            if let Some(held) = self.snapshot.as_ref() {
                for (key, now) in [
                    ("expectedRevision", held.revision),
                    ("expectedLayoutVersion", held.layout_version),
                ] {
                    if v.get(key)
                        .filter(|x| !x.is_null())
                        .is_some_and(|x| x.as_u64() != Some(now))
                    {
                        return json!({"ok": false, "error": "Stale edit revision"});
                    }
                }
                if let (Some(base), Ok(patch)) = (
                    held.compact_whole.as_ref(),
                    serde_json::from_value::<arqlet_model::GraphPatch>(v["patch"].clone()),
                ) {
                    let probe;
                    let delta = match held.compact_delta.as_ref() {
                        Some(d) => d,
                        None => {
                            probe = std::sync::Arc::new(
                                arqlet_model::compact_delta::CompactDelta::new(base),
                            );
                            &probe
                        }
                    };
                    if let Err(why) = delta.admits(base, &patch) {
                        return crate::graph_form::write_refusal(why);
                    }
                }
            }
        }
        let mut why = Some(if op == "export" {
            "export"
        } else {
            "op without a path by key"
        });
        if op == "patch" {
            match self.compact_patch_fast(v) {
                Ok(answer) => {
                    self.compact_path = Some(("byKey", None));
                    return answer;
                }
                Err(reason) => why = Some(reason),
            }
        }
        if matches!(op, "exportRows" | "diffRows") {
            match self.compact_rows_fast(op, v) {
                Ok(answer) => {
                    self.compact_path = Some(("byKey", None));
                    return answer;
                }
                Err(reason) => why = Some(reason),
            }
        }
        self.compact_path = Some(("plain", why));
        self.install_compact_delta();
        let Some(held) = self.snapshot.as_ref().cloned() else {
            return json!({"ok": false, "error": "the session holds no snapshot"});
        };
        let Some(whole) = self.inflate_compact(&held) else {
            self.snapshot.set(held);
            return json!({"ok": false, "error": "the compact session has no whole graph"});
        };
        // What a write changes beside the snapshot, to put back when it is refused after it ran (cheap: the groups and the sides are shared).
        let before =
            (op == "patch").then(|| (self.pending.clone(), self.log.clone(), self.content.clone()));
        let answer = self.run_value_inner(v);
        if !self.deflate_compact(&held, &whole) {
            // The write left what the compact form cannot hold, which `admits` could not foresee: nothing is applied, the session
            // is as it was (never a snapshot without its whole graph, never a silent change of form).
            self.snapshot.set(held);
            self.forget_flat_tables();
            if let Some((pending, log, content)) = before {
                (self.pending, self.log, self.content) = (pending, log, content);
            }
            self.columns = None;
            return json!({"ok": false, "error": "graphForm", "op": op, "graphForm": "compact",
                "message": "the compact form cannot hold the result; nothing was applied (a fold frees the keys of removed elements; else import with graphForm \"flat\")"});
        }
        // A one-shot read does not leave the plain graph behind, nor does the last page of a walk: while a next page can be asked for
        // the plain graph stays, a write or a fold ends it too.
        if matches!(op, "exportRows" | "diffRows" | "export")
            && answer.get("next").is_none_or(Value::is_null)
        {
            if let Some(s) = self.snapshot.as_mut() {
                if let Some(d) = s.compact_delta.as_ref().filter(|d| d.holds_flat()) {
                    s.compact_delta = Some(std::sync::Arc::new(d.without_flat()));
                }
            }
        }
        answer
    }

    /// The table of the compact base's ids, made when the base is not the one it describes.
    fn compact_index_for(
        &mut self,
        base: &std::sync::Arc<arqlet_model::compact::CompactWhole>,
    ) -> Option<std::sync::Arc<crate::patch::compact_plan::CompactIndex>> {
        if !self
            .compact_index
            .as_ref()
            .is_some_and(|i| i.describes(base))
        {
            self.compact_index = Some(std::sync::Arc::new(
                crate::patch::compact_plan::CompactIndex::build(base),
            ));
        }
        self.compact_index.clone().filter(|i| i.usable())
    }

    /// Provisional (ADR 0054, S3, #1013): `exportRows` and `diffRows` of a compact session read from its columns and its delta: a page costs
    /// the rows it reads (`rows::Source`), and no plain graph of the revision is made. `None` (nothing changed) for what the plain path
    /// answers: a request for other kinds than nodes and edges, display fields, a binary page, a hold, a scope session. Errors are the
    /// plain path's words (the same functions refuse them).
    fn compact_rows_fast(&mut self, op: &str, v: &Value) -> Result<Value, &'static str> {
        if self.held {
            return Err("a held session");
        }
        if self.partial.is_some() {
            return Err("a scope session");
        }
        if v.get("fields").is_some() {
            return Err("rows with display fields");
        }
        if v.get("kinds").is_some() {
            return Err("rows of kinds");
        }
        if v["format"].as_str() == Some("binary") {
            return Err("binary rows");
        }
        if crate::holds::names_hold(v) {
            return Err("rows of a hold");
        }
        let base = self
            .snapshot
            .as_ref()
            .and_then(|s| s.compact_whole.clone())
            .ok_or("no compact base")?;
        let index = self
            .compact_index_for(&base)
            .ok_or("no id table (base too large)")?;
        let snapshot = self.snapshot.as_ref().ok_or("no snapshot")?;
        let empty;
        let delta = match snapshot.compact_delta.as_ref() {
            Some(d) => d,
            None => {
                empty = std::sync::Arc::new(arqlet_model::compact_delta::CompactDelta::new(&base));
                &empty
            }
        };
        let source = crate::rows::Source {
            base: &base,
            delta,
            index: &index,
        };
        let answer = crate::rows::readable(snapshot, &self.content, false)
            .and_then(|()| {
                crate::diff::check_expected(
                    v,
                    snapshot,
                    Some(self.log.sequence),
                    Some(self.content.revision),
                )
            })
            .and_then(|()| {
                let ctx = crate::rows::Ctx {
                    snapshot,
                    content: &self.content,
                    sequence: self.log.sequence,
                    cache: None,
                    compact: Some(&source),
                };
                if op == "exportRows" {
                    crate::rows::export_rows(ctx, v, None)
                } else {
                    crate::rows::diff_rows(ctx, v, None, None)
                }
            });
        self.compact_fast_reads += u64::from(answer.is_ok());
        Ok(answer.unwrap_or_else(|e| crate::protocol::error_answer(&e)))
    }

    /// Provisional (ADR 0054, S3, #856): a deferred `patch` of the clean shapes (`patch::compact_plan`) on a compact session, applied
    /// by key to the delta: it costs what it changes (the ids of the base are found by a table made once per base), no plain graph of
    /// the revision is made. The session records what `patch_deferred` records of a bounded view (the pending patch, the selection of
    /// the view, the revision, the change log). An error (nothing changed) for any other request: it runs on the plain whole graph.
    ///
    /// The error is the reason for the plain path (#1035), reported with `reportPath` and pinned by `tests/compact_paths.rs`.
    fn compact_patch_fast(&mut self, v: &Value) -> Result<Value, &'static str> {
        use crate::patch::compact_plan as plan;
        if self.batch.is_some() || self.build.is_some() {
            return Err("an open batch or build");
        }
        if self.partial.is_some() {
            return Err("a scope session");
        }
        if self.staging_in.is_some() || self.staging_out.is_some() {
            return Err("a staged write");
        }
        if !matches!(self.wants_defer(v), Ok(true)) {
            return Err("not deferred");
        }
        let patch: arqlet_model::GraphPatch = serde_json::from_value(v["patch"].clone())
            .map_err(|_| "a patch that does not parse")?;
        // Nothing after the commit may fail: the log must have a number left for it (the plain path words that refusal).
        if patch.is_empty() || patch.omitted_only() || !self.log.can_push() {
            return Err("an empty patch or a full change log");
        }
        let base = self
            .snapshot
            .as_ref()
            .and_then(|s| s.compact_whole.clone())
            .ok_or("no compact base")?;
        let index = self
            .compact_index_for(&base)
            .ok_or("no id table (base too large)")?;
        let snapshot = self.snapshot.as_ref().ok_or("no snapshot")?;
        // A patch the plain path answers at once, whatever the session defers (memberships that move nothing), is its to answer.
        // (Not a property-only patch: it goes by key.)
        if self.pending.is_none() && crate::patch::memberships_move_nothing(snapshot, &patch) {
            return Err("a patch that needs no layout");
        }
        if !snapshot.open_edges.is_empty() {
            return Err("open edges");
        }
        if snapshot.schema_version != 1 || snapshot.engine_version != arqlet_model::ENGINE_VERSION {
            return Err("a snapshot of another engine version");
        }
        if snapshot.revision.checked_add(1).is_none() {
            return Err("revision overflow");
        }
        let delta = match snapshot.compact_delta.as_ref() {
            Some(d) => d.clone(),
            None => std::sync::Arc::new(arqlet_model::compact_delta::CompactDelta::new(&base)),
        };
        let view = plan::View {
            base: &base,
            delta: &delta,
            index: &index,
        };
        let edit = plan::plan(&view, &patch)?;
        let (cascade_nodes, cascade_edges) = (edit.cascade_nodes, edit.cascade_edges);
        let edges_before = delta.live_counts().1;
        // The selection of the view after the patch (`bounded::select_added`, with the lookups of the base and the delta).
        let limit = snapshot.view_limit.unwrap_or(crate::MAX_VIEW_LIMIT);
        let mut selection = match self.pending.as_mut().and_then(|p| p.selection.take()) {
            Some(selection) => selection,
            None => snapshot
                .source_graph
                .as_deref()
                .unwrap_or(&snapshot.graph)
                .nodes
                .iter()
                .map(|n| n.id.clone())
                .collect(),
        };
        for id in &edit.removed_ids {
            selection.remove(id);
        }
        let fresh: std::collections::HashMap<&str, Option<&str>> = patch
            .nodes
            .iter()
            .map(|n| (n.id.as_str(), n.parent_id.as_deref()))
            .collect();
        let (mut left_out, mut start) = (0, Vec::new());
        for node in &patch.nodes {
            if selection.contains(&node.id) {
                continue;
            }
            if selection.len() < limit {
                selection.insert(node.id.clone());
                start.push(node.id.as_str());
            } else {
                left_out += 1;
            }
        }
        // The nodes moved into the view's selection start the walk up as well, from their new parents.
        for id in &edit.moved {
            if selection.contains(id) {
                start.push(id.as_str());
            }
        }
        let parent_after = |id: &str| -> Option<String> {
            match fresh.get(id) {
                Some(p) => p.map(str::to_owned),
                None => match edit.moves.get(id) {
                    Some(p) => p.clone(),
                    None => view.node(id).and_then(|n| n.parent_id),
                },
            }
        };
        for id in start {
            let mut at = parent_after(id);
            while let Some(parent) = at {
                if !selection.insert(parent.clone()) {
                    break;
                }
                at = parent_after(&parent);
            }
        }
        let staged = crate::patch::Staged {
            source: std::sync::Arc::new(base.rest().shell()),
            whole: None,
            omitted: snapshot.omitted_unresolved_edges + edit.omitted_new,
            removed: edit.removed_ids.clone(),
            structure: None,
            edges_dropped: edit.edges_dropped.clone(),
            edges_added: edit.edges.iter().map(|e| e.id.clone()).collect(),
            nodes_added: patch.nodes.iter().map(|n| n.id.clone()).collect(),
            nodes_changed: edit.nodes_changed.clone(),
            nodes_moved: edit.moved.clone(),
            edges_re_ended: Vec::new(),
            edges_changed: edit.edges_changed.clone(),
            edges_before,
            delta: None,
        };
        // Nothing can be refused from here on: the write is made.
        let revision = snapshot.revision + 1;
        let omitted = patch.omitted_unresolved_edges.unwrap_or(staged.omitted);
        // Nothing else holds the delta now (the lookups are done): an unshared one is edited where it stands.
        drop(view);
        drop((index, delta));
        self.overview.drop_results();
        self.release_structure_unless_patchable(true);
        let snapshot = self.snapshot.as_mut().ok_or("no snapshot")?;
        let current = snapshot.compact_delta.take().unwrap_or_else(|| {
            std::sync::Arc::new(arqlet_model::compact_delta::CompactDelta::new(&base))
        });
        let next = arqlet_model::compact_delta::CompactDelta::extended(
            current,
            edit.node_changes,
            edit.edge_changes,
            edit.removed_edges,
            edit.removed_nodes,
            edit.nodes,
            edit.edges,
            edit.memberships,
        );
        let pending = self
            .pending
            .get_or_insert_with(|| Pending::new(snapshot.revision, staged.edges_before));
        if pending.initial.is_some() && pending.patches == 0 {
            pending.layout_revision = snapshot.revision;
            pending.edges_before = staged.edges_before;
        }
        pending.record(&staged);
        // The view is made by `restrict` from the whole graph, as for a patch the plan did not read.
        pending.unread = true;
        pending.selection = Some(selection);
        snapshot.omitted_unresolved_edges = omitted;
        snapshot.compact_delta = Some(std::sync::Arc::new(next));
        snapshot.revision = revision;
        // The view is pending now, so the answer is the head and the pending fields: no scene, and nothing that can fail.
        let head = Self::summary_head(snapshot);
        self.columns = None;
        self.forget_flat_tables();
        let mut answer = self.with_pending(head);
        if left_out > 0 {
            answer["droppedFromView"] = json!(left_out);
        }
        self.compact_fast += 1;
        self.structure_changed(&v["patch"]);
        // What a removal takes along is what the plan found (marks asked for), else not recorded (`NotArmed`), as the plain path does.
        let cascade = if self.marks_armed.load(std::sync::atomic::Ordering::Relaxed) {
            crate::change_marks::Cascade {
                nodes: cascade_nodes,
                edges: cascade_edges,
                ..Default::default()
            }
        } else {
            crate::change_marks::Cascade::of(
                &v["patch"],
                Err(crate::change_marks::Unknown::NotArmed),
            )
        };
        if let Ok(sequence) = self
            .log
            .push_with(json!({"patch": v["patch"].clone()}), cascade)
        {
            answer["sequence"] = json!(sequence);
        }
        Ok(answer)
    }

    /// Provisional (ADR 0054, S3): the session's snapshot becomes the inflated form of the compact `held` one (see `Snapshot::inflated`);
    /// the chunked whole graph it was given is returned, to tell afterwards whether it was written.
    fn inflate_compact(
        &mut self,
        held: &Snapshot,
    ) -> Option<std::sync::Arc<arqlet_model::SourceGraph>> {
        let inflated = held.inflated();
        let whole = inflated.full_graph.clone()?;
        self.snapshot.set(inflated);
        self.forget_flat_tables();
        Some(whole)
    }

    /// Provisional (ADR 0054, S3): the other way: the snapshot the session holds goes back to the compact form over the base of `held`.
    fn deflate_compact(
        &mut self,
        held: &Snapshot,
        whole: &std::sync::Arc<arqlet_model::SourceGraph>,
    ) -> bool {
        self.forget_flat_tables();
        match self.snapshot.take() {
            Some(post) => match post.deflated(held, whole) {
                Ok(compact) => {
                    self.snapshot.set(compact);
                    true
                }
                Err((_, _)) => false,
            },
            None => false,
        }
    }

    /// The tables kept over a plain whole graph (id tables, adjacency, the query store, columns) describe the graph that was swapped.
    fn forget_flat_tables(&mut self) {
        self.graph_ids = None;
        self.chunk_adj = None;
        self.fold_base = None;
        self.index_base = None;
        self.columns = None;
        self.weight_rest.set(None);
        self.query_cache.clear();
    }

    /// Provisional (ADR 0054, S3): `fold` on a compact session: the base and the delta become a new compact base, published as the next
    /// revision with an empty delta. No answer of a read changes. A session without a delta is not folded (`emptyDelta`).
    fn fold_compact(&mut self, v: &Value) -> Result<Value, String> {
        let held = self.current()?.clone();
        if v.get("expectedRevision")
            .filter(|x| !x.is_null())
            .is_some_and(|x| x.as_u64() != Some(held.revision))
        {
            return Err("Stale edit revision".into());
        }
        let Some(base) = held.compact_whole.as_ref() else {
            return Err("The session holds no compact graph".into());
        };
        let empty;
        let delta = match held.compact_delta.as_ref() {
            Some(d) => d,
            None => {
                empty = std::sync::Arc::new(arqlet_model::compact_delta::CompactDelta::new(base));
                &empty
            }
        };
        let mut answer = self.summary(false)?;
        answer["op"] = json!("fold");
        if delta.is_empty() && delta.rest_is(base) {
            answer["folded"] = json!(false);
            answer["reason"] = json!("emptyDelta");
            return Ok(answer);
        }
        let counts = delta.counts();
        let (nodes, edges) = delta.live_counts();
        // The folded columns, made by a reader of this revision or here (the same: `read_form`).
        let Some(new_base) = delta.read_form(base).cloned() else {
            return Ok(
                json!({"ok": false, "error": "graphForm", "op": "fold", "graphForm": "compact",
                "message": "the compact form cannot hold the graph after the delta; nothing was folded"}),
            );
        };
        let Some(revision) = held.revision.checked_add(1) else {
            return Err("Revision overflow".into());
        };
        if let Some(s) = self.snapshot.as_mut() {
            s.compact_whole = Some(new_base.clone());
            s.compact_delta = None;
            s.revision = revision;
        }
        self.forget_flat_tables();
        // The answer of the new revision; if it cannot be made, the session is as it was.
        answer = match self.summary(false) {
            Ok(a) => a,
            Err(e) => {
                self.snapshot.set(held);
                self.forget_flat_tables();
                return Err(e);
            }
        };
        answer["op"] = json!("fold");
        answer["folded"] = json!(true);
        answer["fold"] = json!({"form": "compact", "nodes": nodes, "edges": edges,
            "addedNodes": counts.added_nodes, "changedNodes": counts.changed_nodes, "removedNodes": counts.removed_nodes,
            "addedEdges": counts.added_edges, "changedEdges": counts.changed_edges, "removedEdges": counts.removed_edges});
        Ok(answer)
    }

    /// Provisional (#605, PR 5): the refusal of `op` when the session holds the compact base and the operation is not one it serves.
    fn compact_refusal(&self, op: Option<&str>, v: Option<&Value>) -> Option<Value> {
        (self.holds_compact() && !crate::graph_form::served_on_compact(op, v))
            .then(|| crate::graph_form::refusal(op))
    }

    /// Provisional (#605, #588): what a request is refused for before anything else runs, by what the session holds: a compact
    /// graph (the operations it does not serve) and an open build (only build requests run). Both routes, `run` (on the text
    /// of the request) and `run_value` (so `handle`), ask it first.
    fn pre_refusal(&self, op: Option<&str>, v: Option<&Value>) -> Option<Value> {
        if let Some(refusal) = self.compact_refusal(op, v) {
            return Some(refusal);
        }
        (self.build.is_some() && op != Some("build"))
            .then(|| json!({"ok": false, "error": Self::build_open(op)}))
    }

    fn build_open(op: Option<&str>) -> String {
        format!(
            "A build is open: {} is refused until it is sealed or aborted (only build requests run)",
            op.unwrap_or("")
        )
    }

    /// Provisional (#913): `build` `append` of a batch a Rust host holds as `GraphColumns` (and the rows of its ports), with no JSON
    /// value and no frame; answered as the request `append` is. `build_id` is the number `begin` answered.
    pub fn build_append_columns<S: AsRef<str>>(
        &mut self,
        build_id: u64,
        seq: u64,
        columns: arqlet_model::GraphColumns<'_, S>,
        ports: Vec<arqlet_model::Port>,
        edge_ports: Vec<arqlet_model::EdgePorts>,
    ) -> Value {
        let result = self
            .build
            .as_mut()
            .ok_or_else(|| "No build is open".to_string())
            .and_then(|build| {
                build.check_id(&json!({"buildId": build_id}))?;
                build.append_columns(seq, columns, ports, edge_ports)
            });
        result.unwrap_or_else(|error| json!({"ok": false, "error": error}))
    }

    /// Provisional (#588, ADR 0045, `crate::build`): `build` with `begin`, `append`, `seal` and `abort`.
    fn build_op(&mut self, v: &Value, with_scene: bool) -> Result<Value, String> {
        match v["action"].as_str() {
            Some("begin") => {
                if self.build.is_some() {
                    return Err("A build is already open".into());
                }
                if self.batch.is_some() {
                    return Err(
                        "A batch is open: build begin is refused until it is committed or aborted"
                            .into(),
                    );
                }
                let build = crate::build::Build::begin(v, self.builds + 1)?;
                self.builds += 1;
                let answer = build.open_answer();
                self.build = Some(build);
                Ok(answer)
            }
            Some("append") => {
                let build = self.build.as_mut().ok_or("No build is open")?;
                build.check_id(v)?;
                let frame = self.framed.graph.take();
                if v["bytes"] == true && frame.is_none() {
                    return Err("build append with bytes: true needs the column frame beside the request (a framed call)".into());
                }
                build.append(v, frame)
            }
            Some("checkpoint") => {
                // Provisional (#838, ADR 0045 I7): the open buffer as a file beside the answer; the build stays open.
                if !self.framed.active {
                    return Err("build checkpoint answers bytes: make a framed call (run_framed, lw_session_run_framed, sessionRunFramed)".into());
                }
                let build = self.build.as_ref().ok_or("No build is open")?;
                build.check_id(v)?;
                let meta = match v.get("meta").filter(|m| !m.is_null()) {
                    None => None,
                    Some(m) => Some(
                        m.as_str()
                            .filter(|m| m.len() <= 4096)
                            .ok_or("meta must be a text of at most 4096 bytes")?,
                    ),
                };
                if crate::guard::stopped() {
                    return Ok(crate::guard::cancelled_answer());
                }
                let file = build.checkpoint(meta)?;
                let mut answer = build.open_answer();
                answer["bytes"] = json!(true);
                answer["size"] = json!(file.len());
                self.framed.out = Some(file);
                Ok(answer)
            }
            Some("resume") => {
                // Provisional (#838, ADR 0045 I7): `begin` from a checkpoint file (`bytes: true`): the buffer holds what the file held.
                if self.build.is_some() {
                    return Err("A build is already open".into());
                }
                if self.batch.is_some() {
                    return Err(
                        "A batch is open: build resume is refused until it is committed or aborted"
                            .into(),
                    );
                }
                let file = self.framed.checkpoint.take().ok_or(
                    "build resume needs the checkpoint file beside the request (a framed call with bytes: true)",
                )?;
                let meta = file.meta.clone();
                let build = match crate::build::Build::resume(v, self.builds + 1, file)? {
                    Ok(build) => build,
                    Err(refusal) => return Ok(refusal),
                };
                self.builds += 1;
                let mut answer = build.open_answer();
                if let Some(meta) = meta {
                    answer["build"]["meta"] = json!(meta);
                }
                answer["build"]["resumed"] = json!(true);
                self.build = Some(build);
                Ok(answer)
            }
            Some("status") => {
                let build = self.build.as_ref().ok_or("No build is open")?;
                build.check_id(v)?;
                Ok(build.open_answer())
            }
            Some("limit") => crate::build::limit_op(v),
            Some("abort") => {
                self.build.as_ref().ok_or("No build is open")?.check_id(v)?;
                let build = self.build.take().ok_or("No build is open")?;
                Ok(build.abort_answer())
            }
            Some("seal") => {
                self.build.as_ref().ok_or("No build is open")?.check_id(v)?;
                // Everything `import` refuses for its request's sake (`limit`, `options`, `layout`) and the payload is checked
                // before the buffer is taken: such a refusal leaves it open. (The graph's own faults are checked by `build.seal`.)
                let limit = v["limit"].as_u64().ok_or("Missing limit")?;
                usize::try_from(limit).map_err(|e| e.to_string())?;
                let defer = self.wants_defer(v)?;
                // Provisional (#838): the key specification of the lookup index, checked before the buffer is taken.
                let index_spec = crate::lookup::Spec::parse(v)?;
                let options = match v.get("options").filter(|o| !o.is_null()) {
                    Some(patch) => crate::options_from_patch(patch)?,
                    None => arqlet_model::LayoutOptions::default(),
                };
                {
                    let probe: arqlet_model::Graph = serde_json::from_value(
                        json!({"nodes": [{"id": "probe", "kind": "probe", "label": "probe", "parentId": null}], "edges": []}),
                    )
                    .map_err(|e| e.to_string())?;
                    // The list of `importOrder` is checked against the sealed graph below, not against this one node.
                    let mut probed = options.clone();
                    probed.import_order.clear();
                    crate::prepare_import(probe, limit as usize, &probed)?;
                }
                if let Some(payload) = self.build.as_ref().and_then(|b| b.payload_preview()) {
                    crate::content::Content::default().apply(
                        &json!({"op": "payload", "set": payload}),
                        None,
                        None,
                    )?;
                }
                if crate::guard::stopped() {
                    return Ok(crate::guard::cancelled_answer());
                }
                // Provisional (#971): `graphForm: "compact"` on a deferred seal of a structure-only session reads the buffer straight
                // into the compact columns, with no flat graph (`import_stream`); what it cannot prove equal goes the flat way below.
                let form = match crate::graph_form::GraphForm::of_request(v)? {
                    Some(form) => form,
                    None => crate::graph_form::GraphForm::run_default(),
                };
                let mut build = self.build.take().ok_or("No build is open")?;
                // A compact session refuses `payload` (it reads the flat whole graph), and the seal applies the buffer's payload
                // to the session it makes: a build with a payload is sealed in the flat form, whatever `graphForm` asks.
                let form = if build.payload_preview().is_some() {
                    crate::graph_form::GraphForm::Flat
                } else {
                    form
                };
                let streamed = if defer
                    && form == crate::graph_form::GraphForm::Compact
                    && self.max_bytes.is_none()
                    && v.get("options").is_none_or(Value::is_null)
                {
                    build.seal_streamed(limit as usize)
                } else {
                    None
                };
                let (mut answer, nodes, edges) = if let Some((snapshot, initial, whole)) = streamed {
                    crate::import_stream::note_streamed_seal();
                    self.release_structure();
                    // The buffer is in the columns now: an error is the flat path's (it too has consumed the buffer by then).
                    let answer = self.hold_streamed_import(snapshot, initial, whole, with_scene)?;
                    (answer, whole.1, whole.2)
                } else {
                    let graph = match build.seal() {
                        Ok(graph) => graph,
                        Err(error) => {
                            self.build = Some(build);
                            return Err(error);
                        }
                    };
                    let (nodes, edges) = (graph.nodes.len(), graph.edges.len());
                    if self.import_over_cap(&graph).is_some() {
                        build.unseal(graph);
                        self.build = Some(build);
                        return Err("tooLarge".into());
                    }
                    if let Err(error) =
                        crate::check_import_order(&graph, limit as usize, &options, &options)
                    {
                        build.unseal(graph);
                        self.build = Some(build);
                        return Err(error);
                    }
                    if crate::guard::stopped() {
                        build.unseal(graph);
                        self.build = Some(build);
                        return Ok(crate::guard::cancelled_answer());
                    }
                    // Past this point `import` consumes the graph; what it can still refuse is a layout that fails (not a request).
                    let request = Request::Import {
                        graph: Box::new(graph),
                        limit,
                        options: v.get("options").cloned(),
                    };
                    self.release_structure();
                    let answer = self.import_request(request, defer, None, with_scene, form)?;
                    (answer, nodes, edges)
                };
                if let Some(payload) = build.payload() {
                    let request = json!({"op": "payload", "set": payload});
                    let (_, log) = self.payload_apply(&request)?;
                    if log {
                        self.log.push(json!({"payload": payload_part(&request)}))?;
                    }
                }
                answer["build"] = build.sealed_answer(nodes, edges);
                // Provisional (#838, ADR 0045 I10): the lookup index of the sealed graph and payload. The seal itself has
                // succeeded, so an index that cannot be made is said in the answer, not refused.
                self.lookups.drop_own();
                if let Some(spec) = index_spec {
                    let made = match self.snapshot.as_ref() {
                        Some(snapshot) => {
                            spec.build(snapshot, &self.content, self.partial.is_some())
                        }
                        None => Err("the session holds no snapshot".to_string()),
                    };
                    answer["build"]["index"] = match made {
                        Ok(index) => {
                            let (entries, bytes) = (index.len(), index.heap_bytes());
                            let source = spec.source().to_string();
                            self.lookups.set_own(&source, index, self.lookup_stamp());
                            json!({"source": source, "entries": entries, "bytes": bytes})
                        }
                        Err(reason) => json!({"built": false, "reason": reason}),
                    };
                }
                Ok(answer)
            }
            _ => Err("build needs `action`: begin, append, seal, abort, status, limit, checkpoint or resume".into()),
        }
    }

    /// Provisional (#767): `exportRows` and `diffRows`, from `&self`: the one body of the exclusive way (`answer`) and of the shared
    /// one (`run_shared`), so that both give the same bytes.
    fn rows_answer(
        &self,
        op: &str,
        v: &Value,
        bin: Option<&mut crate::rows::PageOut>,
    ) -> Result<Value, String> {
        if op == "diffRows" && crate::holds::names_hold(v) {
            return self.diff_rows_held(v, bin);
        }
        let ctx = self.rows_ctx(v, true)?;
        if op == "exportRows" {
            crate::rows::export_rows(ctx, v, bin)
        } else if op == "rowsToChange" {
            crate::rows::rows_to_change(ctx, v)
        } else {
            crate::rows::diff_rows(ctx, v, None, bin)
        }
    }

    /// Provisional (#600, ADR 0046 stage 3): `rowsToChange` with the rows of the diff pages beside the request (`bytes: true`).
    fn rows_to_change_framed(&mut self, v: &Value) -> Result<Value, String> {
        if v["bytes"] != true {
            return self.rows_answer("rowsToChange", v, None);
        }
        if v.get("rows").is_some() {
            return Err("rowsToChange takes `rows` or `bytes: true`, not both".into());
        }
        let rows = self.framed.rows.take().ok_or(
            "rowsToChange with bytes: true needs the page files beside the request (a framed call)",
        )?;
        let mut v = v.clone();
        v["rows"] = Value::Array(rows);
        self.rows_answer("rowsToChange", &v, None)
    }

    /// Provisional (#600, ADR 0046 stage 3): `exportRows` and `diffRows` as the exclusive way runs them: with `format: "binary"` (a
    /// framed call) the page is the file beside the answer, `contentKey: true` adds the content key; otherwise the JSON answer.
    fn rows_framed(&mut self, op: &str, v: &Value) -> Result<Value, String> {
        if v["format"].as_str() != Some("binary") {
            return self.rows_answer(op, v, None);
        }
        if !self.framed.active {
            return Err(format!(
                "{op} with format binary answers bytes: make a framed call (run_framed, lw_session_run_framed, sessionRunFramed)"
            ));
        }
        let mut out = crate::rows::PageOut {
            key: v["contentKey"].as_bool() == Some(true),
            bytes: Vec::new(),
        };
        let answer = self.rows_answer(op, v, Some(&mut out))?;
        if !out.bytes.is_empty() {
            self.framed.out = Some(out.bytes);
        }
        Ok(answer)
    }

    /// The session as the rows are read from it; `expected` says whether the request's `expected...` fields are checked (not for the
    /// base of a diff, which is another revision).
    fn rows_ctx(&self, v: &Value, expected: bool) -> Result<crate::rows::Ctx<'_>, String> {
        self.rows_ctx_on(self.current()?, v, expected)
    }

    /// `rows_ctx` over `snapshot`, which is this session's own or, for a held compact revision, its inflated form (the rows are made
    /// from the plain whole graph, `Snapshot::inflated`).
    fn rows_ctx_on<'a>(
        &'a self,
        snapshot: &'a Snapshot,
        v: &Value,
        expected: bool,
    ) -> Result<crate::rows::Ctx<'a>, String> {
        crate::rows::readable(snapshot, &self.content, self.partial.is_some())?;
        if expected {
            crate::diff::check_expected(
                v,
                snapshot,
                Some(self.log.sequence),
                Some(self.content.revision),
            )?;
        }
        Ok(crate::rows::Ctx {
            snapshot,
            content: &self.content,
            sequence: self.log.sequence,
            cache: self.held.then_some(&self.row_hashes),
            compact: None,
        })
    }

    /// Provisional (ADR 0057, D4): `diffRows` with `base: {hold}` and/or `head: {hold}` (`hold` at the top says the head too): the held
    /// revision's rows stand where a list of hashes would. A key that is gone is refused with `gone`, never answered from another
    /// revision.
    fn diff_rows_held(
        &self,
        v: &Value,
        bin: Option<&mut crate::rows::PageOut>,
    ) -> Result<Value, String> {
        let name = |x: &Value| x.get("hold").and_then(Value::as_str).map(str::to_owned);
        let held = |n: Option<String>| match n {
            None => Ok(None),
            Some(n) => self.holds.resolve(&n, v).map(Some),
        };
        let (head, base) = match (
            held(name(&v["head"]).or_else(|| name(v))),
            held(name(&v["base"])),
        ) {
            (Ok(head), Ok(base)) => (head, base),
            (Err(gone), _) | (_, Err(gone)) => return Ok(gone),
        };
        // Provisional (ADR 0054, S3): a held compact revision gives its rows from the plain whole graph made from its base and delta.
        let inflated = |s: &EngineSession| -> Result<Option<Snapshot>, String> {
            s.holds_compact()
                .then(|| s.current().map(Snapshot::inflated))
                .transpose()
        };
        let head_flat = match &head {
            Some(h) => inflated(h)?,
            None => inflated(self)?,
        };
        let base_flat = match &base {
            Some(b) => inflated(b)?,
            None => None,
        };
        let ctx = match (&head, &head_flat) {
            (Some(h), Some(f)) => h.rows_ctx_on(f, v, true)?,
            (Some(h), None) => h.rows_ctx(v, true)?,
            (None, Some(f)) => self.rows_ctx_on(f, v, true)?,
            (None, None) => self.rows_ctx(v, true)?,
        };
        let base = match (&base, &base_flat) {
            (Some(b), Some(f)) => Some(b.rows_ctx_on(f, v, false)?),
            (Some(b), None) => Some(b.rows_ctx(v, false)?),
            (None, _) => None,
        };
        crate::rows::diff_rows(ctx, v, base, bin)
    }

    /// Provisional (ADR 0057, D1): the held revision a read names with `hold` at the top (for the reads `run_shared` answers, but not
    /// `diffRows`, which takes it as its head or base); `None` when it names none, `Some(Err(gone))` when the key is gone.
    fn hold_target(&self, v: &Value) -> Option<Result<std::sync::Arc<EngineSession>, Value>> {
        let name = v.get("hold")?.as_str()?;
        matches!(
            v["op"].as_str()?,
            "query" | "neighbourhood" | "trace" | "details" | "find" | "exportRows" | "content"
        )
        .then(|| self.holds.resolve(name, v))
    }

    /// Provisional (ADR 0057, D1): this held revision answers `v` (a read naming a hold) as the same read issued serially at it:
    /// `hold` is taken out of the request. `None` when it needs something only a writer can build.
    pub(crate) fn run_held(&self, v: &Value) -> Option<String> {
        let mut plain = v.clone();
        plain.as_object_mut()?.remove("hold");
        let text = plain.to_string();
        // Provisional (ADR 0054, S3): a held compact revision answers on a session of its own (the exclusive way, which it can run:
        // the shared one declines a compact snapshot), made from the held snapshot, so it sees exactly that revision.
        if self.holds_compact() {
            return Some(self.read_revision().run(&text));
        }
        self.run_shared(&text).or_else(|| {
            self.prepare_read_shared(&text)
                .then(|| self.run_shared(&text))
                .flatten()
        })
    }

    /// Provisional (ADR 0057, D1): the held revision that `request` (a read) names with `hold` at the top, resolved on this revision
    /// (a store's published one): `Ok(None)` when it names none, `Err(refusal)` when the key is gone.
    pub(crate) fn pin_hold(
        &self,
        v: &Value,
    ) -> Result<Option<std::sync::Arc<EngineSession>>, Value> {
        self.hold_target(v).transpose()
    }

    /// Provisional (ADR 0057, D1): `hold`: keeps the revision the session stands at. Refused `overBudget` when the one budget of kept
    /// and held revisions has no room (the default has none: `holdBudget`, or the store's `RevisionBudget`).
    fn hold_op(&mut self, v: &Value) -> Result<Value, String> {
        let revision = self
            .snapshot
            .as_ref()
            .map(|s| s.revision)
            .ok_or("hold needs a session with a graph")?;
        if self.batch.is_some() {
            return Err("hold is refused while a batch is open: it would hold the last revision, not the batch".into());
        }
        self.holds.tick(v)?;
        let limits = self.hold_limits;
        let (count, bytes) = self.holds.load(self);
        let mut held = self.read_revision();
        // The held revision has no holds of its own: the table holding it would otherwise hold itself.
        held.holds = Default::default();
        held.held = true;
        // What the new hold would weigh (its row-hash table is charged whole from now on) is part of what it needs.
        let weight = held.hold_bytes_beside(self);
        let need_count = count as u64 + 1 + limits.kept_count as u64;
        let need_bytes = bytes
            .saturating_add(weight)
            .saturating_add(limits.kept_bytes);
        if need_count > limits.count || need_bytes > limits.bytes {
            return Ok(
                json!({"ok": false, "error": "overBudget", "needBytes": need_bytes,
                "budgetBytes": (limits.bytes != u64::MAX).then_some(limits.bytes),
                "needCount": need_count, "budgetCount": limits.count}),
            );
        }
        let key = self.publish_key();
        let (name, expires) = self.holds.add(std::sync::Arc::new(held), key, revision);
        Ok(
            json!({"ok": true, "hold": name, "revision": revision, "contentRevision": self.content.revision,
            "layoutVersion": self.snapshot.as_ref().map_or(0, |s| s.layout_version),
            "sequence": self.log.sequence, "bytes": weight, "expiresMs": expires}),
        )
    }

    /// Provisional (ADR 0057, D1): `release` with a `hold`: ends it.
    fn release_hold(&mut self, v: &Value) -> Result<Value, String> {
        let name = v["hold"].as_str().ok_or("hold must be a key")?;
        Ok(match self.holds.release(name, v) {
            Ok(()) => json!({"ok": true, "released": true}),
            Err(gone) => gone,
        })
    }

    /// Provisional (ADR 0057, D1): `holdBudget`: how many revisions this session may hold and the most bytes they may weigh. A store
    /// sets its own budget before every request, so there this changes nothing.
    fn hold_budget(&mut self, v: &Value) -> Result<Value, String> {
        let count = v["count"].as_u64().ok_or("holdBudget needs count")?;
        // `u64` end to end: a budget over 4 GiB is the same budget in WASM (where `usize` is 32 bits) as natively.
        self.hold_limits.count = count;
        self.hold_limits.bytes = match v.get("bytes").filter(|b| !b.is_null()) {
            None => u64::MAX,
            Some(b) => b.as_u64().ok_or("bytes must be a whole number")?,
        };
        Ok(
            json!({"ok": true, "count": count, "bytes": v.get("bytes").cloned().unwrap_or(Value::Null)}),
        )
    }

    /// Provisional (ADR 0057): the store's view of the holds of this session: how many and what they weigh beside it.
    pub(crate) fn hold_load(&self) -> (usize, u64) {
        if self.holds.is_empty() {
            return (0, 0);
        }
        self.holds.load(self)
    }

    /// Provisional (ADR 0057): how many holds there are (the table is shared with the revisions made from this session).
    pub(crate) fn hold_count(&self) -> usize {
        self.holds.len()
    }

    /// Provisional (ADR 0057): whether a hold was made at this publish key.
    pub(crate) fn holds_key(&self, key: &crate::holds::Key) -> bool {
        self.holds.holds_key(key)
    }

    /// Provisional (ADR 0057): the budget a hold is checked against: the store's (`RevisionBudget`), and what it keeps already.
    pub(crate) fn set_hold_limits(&mut self, limits: HoldLimits) {
        self.hold_limits = limits;
    }

    /// Provisional (#647, ADR 0049 section 3a): a read that names `expectedContentRevision` (`details`, `find`, `query`, `content`)
    /// is answered only from that revision of the payload: when the content is at another one, the refusal `error: "stale"` with
    /// the current `contentRevision`, and no values. The structure's revision plays no part: a payload write never moves it.
    fn stale_content_pin(&self, v: &Value) -> Option<Value> {
        if !matches!(
            v["op"].as_str(),
            Some("details" | "find" | "query" | "content")
        ) {
            return None;
        }
        let expected = v.get("expectedContentRevision")?.as_u64()?;
        (expected != self.content.revision).then(|| {
            json!({"ok": false, "error": "stale", "contentRevision": self.content.revision,
                "message": format!("Stale content: expected revision {expected}, the content is at {}", self.content.revision)})
        })
    }

    fn answer(&mut self, v: &Value) -> Result<Value, String> {
        // Provisional (ADR 0057, D1): a read that names a held revision answers from it.
        if let Some(target) = self.hold_target(v) {
            return match target {
                Err(gone) => Ok(gone),
                Ok(held) => match held.run_held(v) {
                    Some(text) => serde_json::from_str(&text).map_err(|e| e.to_string()),
                    None => Err("This read cannot be answered from a held revision (it needs a structure only the writer builds)".into()),
                },
            };
        }
        if let Some(stale) = self.stale_content_pin(v) {
            return Ok(stale);
        }
        // ADR 0053, slice 4: only a write and a read of the whole graph (`query`) run on the chunked source of an unbounded session;
        // any other request finds the flat source graph.
        // `changesSince` reads the change log only, so it leaves the source as it is: the source cache's ping (#824) costs O(1).
        if !matches!(
            v["op"].as_str(),
            Some(
                "patch"
                    | "change"
                    | "query"
                    | "payload"
                    | "content"
                    | "memory"
                    | "changesSince"
                    | "fold"
            )
        ) {
            self.materialise_chunks(false);
            // The whole graph of a bounded view keeps its tombstones through writes (#965), and is compact for any other request.
            self.compact_chunks();
            self.flat_deferred = 0;
        } else if !matches!(
            v["op"].as_str(),
            Some("patch" | "change" | "memory" | "changesSince" | "fold")
        ) {
            // Removed entries are tombstones in the chunks (#778); a reader that counts or walks the lists by position needs them
            // compact.
            self.compact_chunks();
        }
        let with_scene = v["scene"].as_bool() != Some(false);
        // Provisional (#588): while a build buffer is open nothing but `build` runs, a read included: nothing is sealed yet.
        if self.build.is_some() && v["op"].as_str() != Some("build") {
            return Err(Self::build_open(v["op"].as_str()));
        }
        // Provisional (#493): while a batch is open, only reads and `batch` run: every other request may change the source, the
        // snapshot or the revision the batch was begun at (an allow-list, so that a new operation is refused until it is judged).
        if self.batch.is_some()
            && !reads_only(v["op"].as_str())
            && !matches!(
                v["op"].as_str(),
                Some(
                    "batch"
                        | "changesSince"
                        | "estimate"
                        | "index"
                        // Provisional (#836): the overlay is held beside the graph and reads none: it cannot change the source,
                        // the snapshot or the revision a batch was begun at.
                        | "openOverlay"
                        | "overlayPiece"
                        | "refreshOverlay"
                )
            )
        {
            return Err(format!(
                "A batch is open: {} is refused until it is committed or aborted (reads and batch requests run)",
                v["op"].as_str().unwrap_or("")
            ));
        }
        // Provisional (#836): the session form of `openOverlay`, `overlayPiece` and `refreshOverlay`, held to the byte cap.
        let cap = self.max_bytes.map(|cap| (cap, self.model_total()));
        if let Some(answer) = self.overlay.handle(v, cap) {
            return Ok(answer);
        }
        // Provisional (#448, step 2): a scoped session reads one store revision and holds a cut of the graph; an edit of its graph
        // would leave the boundary describing what is no longer there (the writes belong to the store adapter, step 7; the expansion of step 4 is the only merge), so none is applied.
        // Provisional (ADR 0049 section 3): a payload that says what it loaded fills the content cache of the session (the answer to a
        // property demand); the store is not written.
        // Only that: `op`, `set` and `loaded` (the host's answer to a demand), and not `loaded: {complete: true}`, which ends the
        // tracking. `unset`, `clear`, `dropKeys` and `evict` stay refused.
        let cache_fill = v["op"].as_str() == Some("payload")
            && v.get("loaded").is_some_and(|l| {
                l.is_object() && l.get("complete").and_then(Value::as_bool) != Some(true)
            })
            && v.as_object().is_some_and(|m| {
                m.keys()
                    .all(|k| matches!(k.as_str(), "op" | "set" | "loaded"))
            });
        if let Some(error) = self
            .scope_write_refusal(v["op"].as_str())
            .filter(|_| !cache_fill)
        {
            return Err(error);
        }
        // `release` of `content` drops properties of the cut as a `payload` does (the other parts are caches).
        if self.partial.is_some()
            && v["op"].as_str() == Some("release")
            && v["parts"]
                .as_array()
                .is_some_and(|p| p.iter().any(|x| x.as_str() == Some("content")))
        {
            return Err(
                "release of content is refused on a scope session: it holds the content of a cut of the store's graph".into(),
            );
        }
        // Provisional (ADR 0023, D1): a difference from another version is refused before anything is laid out or computed.
        if v["op"].as_str() == Some("sceneDifference") {
            if v.get("fields").is_some() {
                return Err("sceneDifference takes no display fields: ask `scene` for them".into());
            }
            if let Some(refusal) = v.get("from").and_then(|from| {
                crate::scene_difference::Held::refusal(self.scene_held.as_ref(), from)
            }) {
                return Ok(refusal);
            }
        }
        // Provisional (#294): a request that needs the drawing makes the deferred layout first. What it names as expected
        // is what the host was told while the layout was pending (the revision of the graph, the layout version of the
        // drawing before), so that is checked first; the layout then makes the next version, which the request takes.
        // The layout is undone when the request itself is then refused (a bad argument), so a refused request changes nothing.
        // Provisional (#350): a read that needs only the graph and the view's projection answers from the placeholder of a
        // deferred import without making the first layout.
        if self.reads_from_placeholder(v) {
            let snapshot = self
                .snapshot
                .as_ref()
                .ok_or("The session has no view yet: import or load one first.")?;
            let op = v["op"].as_str().unwrap_or_default();
            // (#352) From the structures the session keeps, as a laid-out view's reads are.
            let answer = match op {
                "neighbourhood" => {
                    crate::trace::neighbourhood_cached(snapshot, v, &mut self.query_cache)?
                }
                "trace" => crate::trace::trace_cached(snapshot, v, &mut self.query_cache)?,
                "find" => {
                    crate::find::find_cached(snapshot, v, &self.content, &mut self.query_cache)?
                }
                _ => crate::details::details_cached(
                    snapshot,
                    v,
                    &self.content,
                    &mut self.query_cache,
                )?,
            };
            // The boxes of a node are not known yet: `details` says the drawing is pending.
            return Ok(if op == "details" {
                self.with_pending(answer)
            } else {
                answer
            });
        }
        // The graph file of a compact session needs no layout, but its expectations are checked as for any request that would have
        // made one (`Stale edit revision`).
        if self.pending.is_some() && needs_layout(v) && self.writes_graph_file_of_compact(v) {
            self.check_expected(v)?;
        }
        if self.pending.is_some() && needs_layout(v) && !self.writes_graph_file_of_compact(v) {
            self.check_expected(v)?;
            let undo = self.lay_out_pending()?;
            let mut later = v.clone();
            later["expectedLayoutVersion"] = Value::Null;
            return match self.answer(&later) {
                // Provisional (#1233): a kept scene the cap refuses is a refusal like any other: the layout is undone. (The
                // first layout of a deferred import has nothing to undo and stays, as after any refused request, #350.)
                Ok(mut refusal)
                    if v["op"] == "sceneDifference" && refusal["error"] == "tooLarge" =>
                {
                    if let Some((snapshot, pending)) = undo {
                        self.snapshot.set(snapshot);
                        self.pending = Some(pending);
                        self.columns = None;
                        refusal["held"] = json!(self.model_total());
                    }
                    Ok(refusal)
                }
                Ok(mut answer) => {
                    // An answer that is not a state (`find`, `keep`, …) says that a layout was made and what the state is
                    // now, for a host that tracks it; a state answer (`toggle`) carries the state itself.
                    if let (Some(map), Ok(s)) = (answer.as_object_mut(), self.current()) {
                        map.insert("laidOut".into(), json!(true));
                        // (`columns` has a revision and layout version of its own, but no collapsed containers.)
                        if !map.contains_key("collapsedIds") {
                            map.insert(
                                "layoutState".into(),
                                json!({"revision": s.revision, "layoutVersion": s.layout_version,
                                    "collapsedIds": s.collapsed_ids}),
                            );
                        }
                    }
                    Ok(answer)
                }
                Err(error) => {
                    if let Some((snapshot, pending)) = undo {
                        self.snapshot.set(snapshot);
                        self.pending = Some(pending);
                        self.columns = None;
                    }
                    Err(error)
                }
            };
        }
        match v["op"].as_str() {
            Some("openScope") if v["open"].as_bool() == Some(true) => self.open_scope(v),
            Some("expandScope") => self.expand_scope(v),
            Some("refreshScope") => self.refresh_scope(v),
            // Provisional (#590): the byte cap of the session.
            Some("sessionLimit") => self.session_limit(v),
            Some("evictScope") => self.evict_scope(v),
            Some("import") => {
                self.release_structure();
                // Provisional (#250): `nextMark` sets the counter of `keep`'s marks (never lower), so that a session
                // started again for recovery does not give a mark that the lost one gave for another snapshot.
                let next_mark = v.get("nextMark").and_then(Value::as_u64);
                // Provisional (#350): `layout: "defer"`, or the session mode `onDemand` without `layout: "now"`, leaves the first
                // layout for the first request that needs the drawing.
                let defer = self.wants_defer(v)?;
                let form = crate::graph_form::GraphForm::of_request(v)?;
                let request = if v["bytes"].as_bool() == Some(true) {
                    // Provisional (ADR 0046, stage 2): the graph is the file beside the request (`run_framed`).
                    let graph = self.framed.graph.take().ok_or(
                        "import with bytes: true needs the graph file beside the request (a framed call)",
                    )?;
                    let limit = v["limit"].as_u64().ok_or("Missing limit")?;
                    usize::try_from(limit).map_err(|e| e.to_string())?;
                    Request::Import {
                        graph: Box::new(graph),
                        limit,
                        options: v.get("options").cloned(),
                    }
                } else if v.get("nextMark").is_some()
                    || v.get("layout").is_some()
                    || v.get("graphForm").is_some()
                {
                    let mut plain = v.clone();
                    if let Some(map) = plain.as_object_mut() {
                        map.remove("nextMark");
                        map.remove("layout");
                        map.remove("graphForm");
                    }
                    Request::from_value(&plain)?
                } else {
                    Request::from_value(v)?
                };
                let form = form.unwrap_or_else(crate::graph_form::GraphForm::run_default);
                self.import_request(request, defer, next_mark, with_scene, form)
            }
            // Provisional (ADR 0023, R1): set, unset or clear properties of nodes and edges, as one change.
            Some("payload") => {
                let cascade = self.payload_cascade(v);
                let (mut answer, log) = self.payload_apply(v)?;
                if log {
                    answer["sequence"] = json!(self
                        .log
                        .push_with(json!({"payload": payload_part(v)}), cascade)?);
                }
                Ok(answer)
            }
            Some("batch") => self.batch_op(v, with_scene),
            Some("build") => self.build_op(v, with_scene),
            Some("patch") => {
                let cascade = self.removal_cascade(&v["patch"]);
                let mut answer = self.edit(v, with_scene)?;
                self.structure_changed(&v["patch"]);
                answer["sequence"] = json!(self
                    .log
                    .push_with(json!({"patch": v["patch"].clone()}), cascade)?);
                Ok(answer)
            }
            // Provisional (ADR 0023, R2): structure and content changed together, as one group: all of it or nothing.
            Some("change") => self.change(v, with_scene),
            // Provisional (#277): the patch and the payload from a new revision, returned, or with `apply` applied as one change.
            Some("diff") => self.diff(v, with_scene),
            // Provisional (#354): the host's key for the content of the source graph (see `diff`'s `revisionKey`).
            Some("revisionKey") => self.revision_key_op(v),
            // Provisional (#294): the deferred layout, made now (`compute: false`: only the state); the session mode.
            Some("layout") => self.layout(v, with_scene),
            Some("layoutMode") => self.layout_mode(v),
            // Provisional (#592, ADR 0045 I2): the rows of the source graph with content hashes, paged; and the rows that differ
            // from the base the host holds.
            Some(op @ ("exportRows" | "diffRows")) => self.rows_framed(op, v),
            // Provisional (#588, ADR 0045 S2): the rows of `diffRows` as the body of a `change` for this session.
            Some("rowsToChange") => self.rows_to_change_framed(v),
            // Provisional (#838, ADR 0045 I10): the lookup index, see `crate::lookup`.
            Some("lookup") => self.lookups.lookup(v, self.lookup_stamp()),
            // Provisional (#845, ADR 0058, first slice): the references of this session's nodes resolved against the other indexes.
            Some("join") => {
                let snapshot = self.current()?;
                crate::join::join(
                    &self.lookups,
                    snapshot,
                    &self.content,
                    v,
                    self.lookup_stamp(),
                    self.max_bytes,
                    self.model_total(),
                )
            }
            // Provisional (#845, ADR 0058 D2): payload columns per kind for a session that holds structure only.
            Some("payloadColumns") => self.columns_op(v),
            Some("openIndex") => {
                let name = v["source"]
                    .as_str()
                    .filter(|n| !n.is_empty())
                    .ok_or("openIndex needs `source`: the name this index is asked under")?;
                // Provisional (#845): without a framed call (the HTTP backend, `layout-command`), the file is `data`, base64 text,
                // bounded by the same `maxFileBytes` (and the decoder's limits) as the bytes of a framed call.
                let index = match (self.framed.index.take(), v.get("data")) {
                    (Some(index), _) => index,
                    (None, Some(Value::String(data))) => {
                        let limits = match Self::decode_limits(v) {
                            Ok(limits) => limits,
                            Err(refusal) => return Ok(refusal),
                        };
                        let bytes = crate::lookup::base64_decode(data, limits.max_bytes)
                            .map_err(|reason| format!("openIndex: {reason}"))?;
                        match arqlet_model::binary::decode_index(&bytes, &limits) {
                            Ok(Some(index)) => index,
                            Ok(None) => {
                                return Ok(json!({"ok": false, "error": "noIndex",
                                    "reason": "the record has no lookup index (LIDX): seal the build with `index`"}))
                            }
                            Err(e) => return Ok(crate::binary::refusal(&e)),
                        }
                    }
                    (None, _) => {
                        return Err("openIndex needs the index file: `bytes: true` beside it (a framed call), or `data`, its base64 text".into())
                    }
                };
                // Provisional (#838): an opened index is charged to the session's byte cap, beside the model it holds.
                if let Some(cap) = self.max_bytes {
                    if !self.lookups.is_own_name(name) {
                        let bytes = self.lookups.opened_after(name, &index);
                        let held = self.model_total();
                        if held + bytes > cap {
                            return Ok(crate::cap::refusal(bytes, cap, held));
                        }
                    }
                }
                self.lookups.open(name, index)
            }
            Some("closeIndex") => {
                let name = v["source"]
                    .as_str()
                    .ok_or("closeIndex needs `source`: the name the index was opened under")?;
                self.lookups.close(name)
            }
            Some("exportIndex") => {
                if !self.framed.active {
                    return Err("exportIndex answers bytes: make a framed call (run_framed, lw_session_run_framed, sessionRunFramed)".into());
                }
                let (source, index) = self
                    .lookups
                    .fresh_own(self.lookup_stamp())
                    .ok_or("the session has no lookup index of its current state: seal a build with `index`")?;
                let (source, entries) = (source.to_string(), index.len());
                let bytes = arqlet_model::binary::encode_index(index).map_err(|e| e.to_string())?;
                self.framed.out = Some(bytes);
                Ok(json!({"ok": true, "bytes": true, "source": source, "entries": entries}))
            }
            Some("changesSince") => {
                let since = v["sequence"].as_u64().ok_or("Missing sequence")?;
                // Provisional (#886): `marks: true` answers what changed since, by id, instead of the groups.
                if v["marks"].as_bool() == Some(true) {
                    return Ok(self.marks_since(since));
                }
                Ok(self.log.since(since))
            }
            // Provisional (ADR 0023, R7): what the session holds, part by part, and giving parts back.
            Some("memory") => {
                self.holds.tick(v)?;
                let mut answer = self.memory();
                // Provisional (ADR 0057, D1): the held revisions, each with what it does not share with the session.
                if !self.holds.is_empty() {
                    let holds = self.holds.list(self);
                    // The sum of what they weigh (the portable model of D3: snapshot, flat form, compact twin and row hashes).
                    answer["holdsBytes"] = json!(holds
                        .iter()
                        .filter_map(|h| h["bytes"].as_u64())
                        .sum::<u64>());
                    answer["holds"] = Value::Array(holds);
                }
                // Provisional (ADR 0054, S1), opt-in (`recommendations: true`): the delta of a chunked source against its live elements.
                if asks_recommendations(v) {
                    self.add_fold_state(&mut answer);
                }
                Ok(answer)
            }
            // Provisional (ADR 0054, S1): folds the chunked source into a new base; see `fold`.
            Some("fold") if self.holds_compact() => self.fold_compact(v),
            Some("fold") => self.fold(v),
            // Provisional (#344, item 7): property indexes built ahead of the first query.
            Some("index") => self.index_config(v),
            // Provisional (ADR 0024, C3): the peak a request will need, before it runs, on this session's view.
            Some("estimate") => Ok(self.with_pending(crate::estimate::estimate_in_session(
                &v.to_string(),
                self.snapshot.as_ref(),
            ))),
            // Provisional (ADR 0057, D1): the held revisions; `release` with a `hold` ends one, with `parts` gives parts back.
            Some("hold") => self.hold_op(v),
            Some("holdBudget") => self.hold_budget(v),
            Some("release") if v.get("hold").is_some() => self.release_hold(v),
            Some("release") => self.release(v),
            // A bounded view reads only its own requested properties; no filter retains the replica export.
            Some("content") if v.get("nodeIds").is_some() => self.scoped_content(v),
            Some("content") => {
                if v.get("keys").is_some() {
                    return Err("content keys needs nodeIds".into());
                }
                Ok(self.content_answer(v.get("marks").and_then(Value::as_bool) == Some(true)))
            }
            Some("load") => {
                // Provisional (#600): `graphForm: "compact"` holds a bounded, deferred snapshot's whole graph as the compact
                // columns, as `import` does; checked first, so that a refusal changes nothing.
                let form = crate::graph_form::GraphForm::of_request(v)?
                    .unwrap_or_else(crate::graph_form::GraphForm::run_default);
                let streamed = self.framed.streamed_load.take();
                // Provisional (ADR 0046, stage 1): `bytes: true` loads the snapshot file that came beside the request
                // (`run_framed`); the file's content (`PAYL`), when it has one, stands for the request's `content`.
                let binary = v["bytes"].as_bool() == Some(true);
                let mut packed: Option<Value> = None;
                let mut record_lens = crate::lens_state::Texts::default();
                let mut record_lookup = None;
                let mut snapshot: Snapshot = if binary {
                    let decoded = self.framed.decoded.take().ok_or(
                        "load with bytes: true needs the snapshot file beside the request (a framed call)",
                    )?;
                    // Provisional (#910): the lens state of the file, checked before anything of the session changes.
                    if let Some(text) = &decoded.lenses {
                        serde_json::from_slice::<
                            std::collections::BTreeMap<String, &serde_json::value::RawValue>,
                        >(text)
                        .map_err(|e| format!("badBinary: LENS: {e}"))?;
                    }
                    record_lens = (decoded.lenses, decoded.overviews);
                    record_lookup = decoded.lookup;
                    if let Some(text) = decoded.content {
                        packed = Some(serde_json::from_slice(&text).map_err(|e| e.to_string())?);
                    }
                    decoded.snapshot
                } else {
                    // A missing or null snapshot is a host's mistake (typically the answer of an `export` that was refused, or a
                    // client that had nothing to export): say so instead of a serde message about a struct.
                    if !v["snapshot"].is_object() {
                        return Err(
                            "load needs `snapshot`: the whole snapshot that `export` answered (it is missing or not an object; was the export refused?)"
                                .into(),
                        );
                    }
                    crate::scope::check_partial_shape(&v["snapshot"])?;
                    serde_json::from_value(v["snapshot"].clone()).map_err(|e| e.to_string())?
                };
                let source = match v.get("source").filter(|g| !g.is_null()) {
                    Some(g) => Some(
                        serde_json::from_value::<arqlet_model::Graph>(g.clone())
                            .map_err(|e| e.to_string())?,
                    ),
                    None => None,
                };
                attach_lean_source(&mut snapshot, source)?;
                // Provisional (#827): a snapshot exported with its layout pending is made again as the import it was.
                let mut first = None;
                let mut whole = None;
                if let Some((view, initial, counts)) = streamed {
                    // The same state `reopen_pending` makes, from the columns the file was read into.
                    snapshot = reopened_from(snapshot, view);
                    first = Some(initial);
                    whole = Some(counts);
                } else if snapshot.pending_limit.is_some() {
                    let (reopened, initial) = reopen_pending(snapshot)?;
                    snapshot = reopened;
                    first = Some(initial);
                }
                // Provisional (ADR 0023, R7): a recycled engine takes over the content as it was (with its revision) and
                // the change log's number; the log's groups stay behind, so a replica behind that number resyncs.
                let content = match packed
                    .as_ref()
                    .or(v.get("content").filter(|c| !c.is_null()))
                {
                    Some(c) => Some(crate::content::Content::from_answer(c)?),
                    None => None,
                };
                if let Some(p) = &snapshot.partial {
                    let graph = snapshot.source_graph.as_deref().unwrap_or(&snapshot.graph);
                    crate::scope::validate_partial(p, graph)?;
                }
                if self.load_over_cap(&snapshot, content.as_ref()).is_some() {
                    return Err("tooLarge".into());
                }
                self.partial = snapshot.partial.take();
                self.form_requested = Default::default();
                self.form_reason = None;
                let compacted = whole.is_some();
                self.snapshot.set(snapshot);
                if compacted {
                    // The columns hold the graph already (the streamed read): what `hold_graph_form` leaves after the same load.
                    self.form_requested = crate::graph_form::GraphForm::Compact;
                    self.graph_ids = None;
                    self.chunk_adj = None;
                    self.weight_rest.set(None);
                }

                self.lens_view = None;
                self.lens_views.clear();
                self.record_lens = record_lens;
                self.columns = None;
                let reopened = first.is_some();
                self.pending = first.map(Pending::first);
                // The kept snapshots (#148) stay only when the host says the snapshot continues the same graph (a drag,
                // a refinement): a revision is a counter, not a name of the graph.
                if v["keep"].as_bool() != Some(true) {
                    self.kept.clear();
                }
                // Marks are never reused (#250): a session continued from a checkpoint takes the counter of the one it
                // continues (`content` with `marks: true` gives it); the snapshots kept before are not carried.
                let from_file = |key: &str| packed.as_ref().and_then(|p| p[key].as_u64());
                if let Some(next) = v
                    .get("nextMark")
                    .and_then(Value::as_u64)
                    .or_else(|| from_file("nextMark"))
                {
                    self.next_mark = self.next_mark.max(next);
                }
                if let Some(content) = content {
                    self.content = content;
                }
                match v
                    .get("sequence")
                    .and_then(Value::as_u64)
                    .or_else(|| from_file("sequence"))
                {
                    Some(sequence) => self.log = crate::changes::ChangeLog::starting_at(sequence),
                    None => self.log.clear(),
                }
                // Provisional (#838): the record's lookup index describes the state it was written at, which is this one.
                self.lookups.drop_own();
                if let Some(index) = record_lookup {
                    self.lookups
                        .set_own(crate::lookup::OWN, index, self.lookup_stamp());
                }
                let mut answer = self.with_stored_import(self.summary(with_scene)?);
                if let (Some((_, nodes, _)), Some(map)) = (whole, answer.as_object_mut()) {
                    // As the answer of the flat load, which counts the whole graph before it is compacted.
                    map.insert("nodes".into(), json!(nodes));
                }
                if !compacted {
                    self.hold_graph_form(form, reopened);
                }
                if self.record_lens.0.is_some() || !self.record_lens.1.is_empty() {
                    answer["lensState"] = crate::lens_state::summary(
                        self.record_lens.0.as_deref(),
                        &self.record_lens.1,
                    );
                }
                if reopened {
                    // The digest of the source graph, for a host that checks it without making the layout (#827).
                    answer["digest"] = crate::find::digest_on(self.current()?)["digest"].clone();
                }
                Ok(answer)
            }
            // Provisional (ADR 0019, step 4): the scene as columns. The answer describes them (versions, id tables,
            // name, type and length of each column); the numbers stay in the session, see `columns()`.
            Some("columns") => {
                let current = self.current()?;
                // The columns do not carry the previews of `appearance.containerPreview` (#968): not built, and said so.
                let scene =
                    crate::filter::scene_without_previews_with(current, self.partial.as_deref())?;
                let columns = crate::columns::SceneColumns::from_scene(&scene);
                let mut answer = columns.describe();
                answer["ok"] = json!(true);
                if current.options.appearance.container_preview.is_some() {
                    answer["previews"] = json!("rowSceneOnly");
                }
                self.columns = Some(columns);
                Ok(answer)
            }
            Some("export") => self.export(v),
            // Provisional (#910): the lens definitions and overview places of the record the session was loaded from.
            Some("lensState") => Ok(self.lens_state_answer(v)),
            Some("keep") => self.keep(v),
            Some("recall") => self.recall(v, with_scene),
            Some("scene") => Ok(json!({"ok": true, "scene": self.scene_value()?})),
            // Provisional (ADR 0023, D1): with `from`, the difference from the scene answered before; without, the whole one.
            Some("sceneDifference") => {
                let scene = self.scene_value()?;
                let base = v.get("from").and(self.scene_held.as_ref());
                let (answer, held) = crate::scene_difference::answer(base, scene);
                // #1233: the kept scene is held to the byte cap; refused, the one held before stays.
                if let Some(cap) = self.max_bytes {
                    let total = self.model_total();
                    let before = self.scene_held.as_ref().map_or(0, |h| h.model_bytes());
                    let bytes = total - before + held.model_bytes();
                    if bytes > cap && bytes > total {
                        return Ok(crate::cap::refusal(bytes, cap, total));
                    }
                }
                self.scene_held = Some(held);
                // It reads the graph only, but the session now holds more.
                self.weight_rest.set(None);
                Ok(answer)
            }
            // Paths and neighbourhoods on the overview's graph: the session's, unless the request brings one.
            Some("overviewTrace" | "overviewNeighbourhood") if v.get("graph").is_none() => {
                let graph = self.overview.graph().cloned().ok_or(
                    "The session has no overview yet: send the first overview with its graph.",
                );
                Ok(crate::trace::graph_read_response(
                    graph.map_err(String::from),
                    v,
                ))
            }
            Some("overview") => {
                let threads = v["threads"]
                    .as_u64()
                    .unwrap_or(1)
                    .clamp(1, crate::MAX_THREADS as u64) as usize;
                // Provisional (#905): an overview without a graph, on a session that has none of its own yet, takes the source graph
                // of the session's snapshot (a loaded record, an import): the host does not send the graph again. Shared, not copied.
                if !self.overview.is_open() && v.get("graph").is_none_or(Value::is_null) {
                    let graph = self.overview_source_graph()?;
                    return Ok(self.overview.run_arc(v, Some(graph), threads));
                }
                Ok(self.overview.run(v, threads))
            }
            Some("trace") => {
                let snapshot = self
                    .snapshot
                    .as_ref()
                    .ok_or("The session has no view yet: import or load one first.")?;
                crate::trace::trace_cached(snapshot, v, &mut self.query_cache)
            }
            Some("neighbourhood") => {
                let snapshot = self
                    .snapshot
                    .as_ref()
                    .ok_or("The session has no view yet: import or load one first.")?;
                crate::trace::neighbourhood_cached(snapshot, v, &mut self.query_cache)
            }
            Some("details") => {
                let snapshot = self
                    .snapshot
                    .as_ref()
                    .ok_or("The session has no view yet: import or load one first.")?;
                crate::details::details_cached(snapshot, v, &self.content, &mut self.query_cache)
            }
            Some("find") => {
                let snapshot = self
                    .snapshot
                    .as_ref()
                    .ok_or("The session has no view yet: import or load one first.")?;
                crate::find::find_cached(snapshot, v, &self.content, &mut self.query_cache)
            }
            Some("peek") => crate::peek::peek_on(self.current()?, v),
            // Provisional (ADR 0060, #888): a force simulation of a flat view, stepped by the host; its state is the slot's.
            Some("simulate") if v["action"].as_str() == Some("rest") => {
                self.simulate_rest(v, with_scene)
            }
            Some("simulate") => {
                let snapshot = self
                    .snapshot
                    .as_ref()
                    .ok_or("The session has no view yet: import or load one first.")?;
                crate::simulate::run(&mut self.simulation, snapshot, v)
            }
            // Provisional (ADR 0039, step 1): a write query as one change (patch and payload), applied with `apply: true`.
            Some("queryWrite") => self.query_write(v, with_scene),
            // Provisional (ADR 0021, M5b): a query over the source graph and the session's content.
            Some("query") => {
                let snapshot = self
                    .snapshot
                    .as_ref()
                    .ok_or("The session has no view yet: import or load one first.")?;
                let answer = match self.partial.as_deref() {
                    // Provisional (ADR 0044, stage 8a): a scope session that demands the structure it is missing.
                    Some(partial) if crate::query::wants_structure(v) => {
                        crate::query::query_scoped(
                            snapshot,
                            Some(&self.content),
                            Some(&mut self.query_cache),
                            partial,
                            v,
                        )
                    }
                    _ => crate::query::query_cached(
                        snapshot,
                        Some(&self.content),
                        &mut self.query_cache,
                        v,
                    ),
                };
                if self.content.payload_budget().is_some() {
                    let answered = answer.as_ref().is_ok_and(|a| a["ok"] == json!(true));
                    self.keep_payload_within_budget(answered)?;
                }
                answer
            }
            Some("lens") if v.get("graph").is_none() => {
                self.lens_weight.set(None);
                self.lens_op(v)
            }
            Some("digest") => Ok(crate::find::digest_on(self.current()?)),
            Some("compactBookmark") => crate::bookmark::compact_on(self.current()?, v),
            Some("readBookmark") => crate::bookmark::read_on(self.current()?, v),
            Some("intent") => {
                Ok(json!({"ok": true, "intent": crate::history::intent_of(self.current()?)}))
            }
            Some("toggle" | "reveal") if crate::toggle_carry::wants(v) => {
                self.toggle_carry_op(v, with_scene)
            }
            Some("liftRow" | "dropRow") => self.row_lift_op(v, with_scene),
            Some(
                "direction" | "strategy" | "routing" | "move" | "add" | "toggle" | "reveal"
                | "filter" | "overlayAdd" | "closeGaps" | "configure" | "port" | "settle" | "pin"
                | "restore" | "shape" | "measure" | "refine" | "refineProgressive",
            ) => self.edit(v, with_scene),
            // Everything that does not read the session's view.
            _ => serde_json::from_str(&crate::dispatch(&v.to_string())).map_err(|e| e.to_string()),
        }
    }

    /// What the session holds in heap bytes, estimated cheaply (no JSON text of any part): the source graph, the structure's
    /// view and index, the view graph, boxes, routes, content, change log, columns and overview, without the layered plans
    /// and the rest of the snapshot. For a store that weighs its sessions after every message (`SessionStore`).
    pub fn heap_estimate(&self) -> usize {
        let rest = match self.weight_rest.get() {
            Some(rest) => rest,
            None => {
                let rest = self.heap_estimate_rest();
                self.lens_weight.set(None);
                self.weight_rest.set(Some(rest));
                rest
            }
        };
        rest + self.query_cache.heap_bytes()
            + self.batch_heap()
            + self.lens_heap()
            + usize::try_from(self.hold_load().1).unwrap_or(usize::MAX)
    }

    /// Provisional (#838): the state a lookup index describes: the change log's number and the content's revision, which every write
    /// of the source moves.
    fn lookup_stamp(&self) -> (u64, u64) {
        (self.log.sequence, self.content.revision)
    }

    /// The lookup indexes and the open lens views, outside the kept weight of the parts. The views' weight is kept on its own: the
    /// session is weighed after every message, and that weight goes through the whole graph (#1132).
    fn lens_heap(&self) -> usize {
        let kept = self.weight_rest.get().and(self.lens_weight.get());
        self.lookups.heap_bytes()
            + kept.unwrap_or_else(|| {
                let weight = self.lens_views_heap();
                self.lens_weight.set(Some(weight));
                weight
            })
    }

    fn lens_views_heap(&self) -> usize {
        self.snapshot.as_ref().map_or(0, |session| {
            crate::lens_share::heap(
                session,
                self.lens_view.iter().chain(self.lens_views.values()),
            )
        })
    }

    /// Provisional (#509): the open batch's overlay, outside the kept weight of the parts (a batch write changes it, not them).
    fn batch_heap(&self) -> usize {
        self.batch
            .as_ref()
            .map_or(0, crate::batch::Batch::heap_bytes)
            + self
                .build
                .as_ref()
                .map_or(0, crate::build::Build::heap_bytes)
    }

    /// `heap_estimate` made again from the session's parts, whatever was kept (tests).
    #[doc(hidden)]
    pub fn heap_estimate_fresh(&self) -> usize {
        self.heap_estimate_rest()
            + self.query_cache.heap_bytes()
            + self.batch_heap()
            + self.lookups.heap_bytes()
            + self.lens_views_heap()
    }

    /// The parts of `heap_estimate` that only a request that is not `reads_only` changes.
    fn heap_estimate_rest(&self) -> usize {
        self.heap_estimate_rest_beside(None, None)
    }

    /// `heap_estimate_rest`, leaving out the whole graph `shared` (a view's weight beside its source's, ADR 0033 step 2).
    fn heap_estimate_rest_beside(
        &self,
        shared: Option<&std::sync::Arc<arqlet_model::Graph>>,
        shared_full: Option<&std::sync::Arc<arqlet_model::SourceGraph>>,
    ) -> usize {
        use crate::memory;
        let is_shared = |g: &std::sync::Arc<arqlet_model::Graph>| {
            shared.is_some_and(|x| std::sync::Arc::ptr_eq(x, g))
        };
        let mut total = self.content.heap_bytes()
            + self.log.heap_estimate()
            + self.columns.as_ref().map_or(0, memory::columns)
            + self.scene_held.as_ref().map_or(0, |h| h.heap_bytes())
            + self.overview.heap_estimate_beside(shared)
            + self.kept_estimate()
            + self.graph_ids.as_ref().map_or(0, |i| i.heap_bytes())
            + self.chunk_adj.as_ref().map_or(0, |a| a.heap_bytes())
            + self.compact_index.as_ref().map_or(0, |i| i.heap_bytes())
            + self.pending.as_ref().map_or(0, Pending::heap_estimate)
            + self.partial.as_ref().map_or(0, |p| memory::partial(p));
        if let Some(s) = self.snapshot.as_ref() {
            let source = s.source_graph.as_deref().unwrap_or(&s.graph);
            if !s.source_graph.as_ref().is_some_and(is_shared) {
                total += memory::graph(source);
            }
            total += memory::boxes(&s.boxes) + memory::routes(&s.routes, s.routes.capacity());
            if s.source_graph.is_some() {
                total += memory::graph(&s.graph);
            }
            // The chunks of the whole graph count unless this very chunked graph is the source's (a view that shares it). A flat form
            // that is the shared graph does not hold the chunks: after `from_arc` they are a copy, and count.
            if let Some(full) = s
                .full_graph
                .as_ref()
                .filter(|f| !shared_full.is_some_and(|x| std::sync::Arc::ptr_eq(x, f)))
            {
                total += memory::source_graph_beside(full, shared);
            }
            if let Some(compact) = &s.compact_whole {
                total += memory::compact_whole_split(compact).total();
            }
            if let Some(b) = s.compact_bytes() {
                total += (b.delta + b.read + b.flat) as usize;
                // The graph's own fields the delta holds (constraints, ports, buses, memberships; a copy of the base's).
                total += s
                    .compact_delta
                    .as_ref()
                    .map_or(0, |d| memory::graph(d.rest()));
            }
            if let Some(structure) = &s.structure {
                let shared = s
                    .source_graph
                    .as_ref()
                    .is_some_and(|src| std::sync::Arc::ptr_eq(src, &structure.view));
                if !shared {
                    total += memory::graph_beside(&structure.view, Some(source));
                }
                total += memory::index(&structure.index);
                total += structure
                    .cache
                    .as_ref()
                    .map_or(0, |c| memory::patch_cache(c));
                if let Some(base) = &structure.base {
                    if !s
                        .source_graph
                        .as_ref()
                        .is_some_and(|src| std::sync::Arc::ptr_eq(src, &base.view))
                    {
                        total += memory::graph_beside(&base.view, Some(source));
                    }
                    total += memory::index(&base.index);
                }
            }
            total += kept_blocks(s).heap_bytes();
        }
        total
    }

    /// What the session holds, part by part, in heap bytes estimated from sizes and lengths (`crate::memory`); a shared
    /// part is counted once. `nodes` is the source graph's node count, `perNode` the total over it.
    fn memory(&self) -> Value {
        use crate::memory;
        let mut parts = serde_json::Map::new();
        // Provisional (#766): the same bytes by what they hold. Every part below goes into exactly one category, so the categories
        // add up to `total`; the graphs are split (`memory::Split`), the other parts are whole.
        let mut by = memory::Split::default();
        let (mut adjacency, mut indexes, mut layout_state, mut caches) =
            (0usize, 0usize, 0usize, 0usize);
        let mut other = 0usize;
        let mut nodes = 0usize;
        if let Some(s) = self.snapshot.as_ref() {
            let source = s.source_graph.as_deref().unwrap_or(&s.graph);
            nodes = s.whole_node_count();
            let split = memory::graph_split_beside(source, None);
            by.add(split);
            parts.insert("sourceGraph".into(), json!(split.total()));
            // Provisional (#349): the whole graph of a bounded import, beside the selection the view is derived from.
            if let Some(full) = &s.full_graph {
                let split = memory::source_graph_split(full, s.source_graph.as_ref());
                by.add(split);
                parts.insert("fullGraph".into(), json!(split.total()));
            }
            // Provisional (#605, PR 5): the whole graph as the compact base (columns replace the node and edge records and their
            // strings, so the bytes are `records` of the breakdown).
            if let Some(compact) = &s.compact_whole {
                let split = memory::compact_whole_split(compact);
                by.add(split);
                parts.insert("compactGraph".into(), json!(split.total()));
            }
            // Provisional (ADR 0054, S3): the writes since the base (`compactDelta`), and what readers made of base and delta: the
            // folded columns (`compactRead`) and the plain graph (`flatForm`), each only while it is held. All are `records`.
            if let Some(b) = s.compact_bytes() {
                let rest =
                    s.compact_delta
                        .as_ref()
                        .map_or(0, |d| crate::memory::graph(d.rest())) as u64;
                for (name, bytes) in [
                    ("compactDelta", b.delta + rest),
                    ("compactRead", b.read),
                    ("flatForm", b.flat),
                ] {
                    if bytes > 0 || name == "compactDelta" {
                        by.records += bytes as usize;
                        parts.insert(name.into(), json!(bytes));
                    }
                }
            }
            if s.source_graph.is_some() {
                let split = memory::graph_split_beside(&s.graph, None);
                by.add(split);
                parts.insert("viewGraph".into(), json!(split.total()));
            }
            if let Some(structure) = &s.structure {
                let shared = s
                    .source_graph
                    .as_ref()
                    .is_some_and(|src| std::sync::Arc::ptr_eq(src, &structure.view));
                if !shared {
                    let split = memory::graph_split_beside(&structure.view, Some(source));
                    by.add(split);
                    parts.insert("structureView".into(), json!(split.total()));
                }
                let (table, vectors) = memory::index_split(&structure.index);
                indexes += table;
                adjacency += vectors;
                parts.insert("structureIndex".into(), json!(table + vectors));
                if let Some(cache) = &structure.cache {
                    let bytes = memory::patch_cache(cache);
                    caches += bytes;
                    parts.insert("patchCache".into(), json!(bytes));
                }
                if let Some(base) = &structure.base {
                    let shared = s
                        .source_graph
                        .as_ref()
                        .is_some_and(|src| std::sync::Arc::ptr_eq(src, &base.view));
                    let view = if shared {
                        memory::Split::default()
                    } else {
                        memory::graph_split_beside(&base.view, Some(source))
                    };
                    by.add(view);
                    let (table, vectors) = memory::index_split(&base.index);
                    indexes += table;
                    adjacency += vectors;
                    parts.insert(
                        "structureBase".into(),
                        json!(view.total() + table + vectors),
                    );
                }
            }
            // Provisional (#1219): what the linked lists of those graphs keep beside their own headers (entry headers and the
            // text of replaced or removed entries), left out while no list is linked.
            let kept = kept_blocks(s).heap_bytes();
            if kept > 0 {
                by.records += kept;
                parts.insert("keptBlocks".into(), json!(kept));
            }
            let boxes = memory::boxes(&s.boxes);
            let routes = memory::routes(&s.routes, s.routes.capacity());
            let plans = memory::layered_plans(s);
            let rest = memory::snapshot_rest(s);
            layout_state += boxes + routes + plans + rest;
            parts.insert("boxes".into(), json!(boxes));
            parts.insert("routes".into(), json!(routes));
            parts.insert("layeredPlans".into(), json!(plans));
            parts.insert("snapshotRest".into(), json!(rest));
        }
        // The record of a scope session (#583): the stubs and boundary entries, JSON values; not counted before.
        if let Some(partial) = &self.partial {
            let bytes = memory::partial(partial);
            other += bytes;
            parts.insert("partialScope".into(), json!(bytes));
        }
        // The whole graph a pending first layout holds beside the placeholder's (#583: none since the import lets it go).
        if let Some(whole) = self
            .pending
            .as_ref()
            .and_then(|p| p.initial.as_ref())
            .and_then(|i| i.prepared.held_whole())
        {
            let split = memory::graph_split_beside(whole, None);
            by.add(split);
            parts.insert("pendingImport".into(), json!(split.total()));
        }
        let content = self.content.heap_bytes();
        let change_log = self.log.heap_estimate();
        parts.insert("content".into(), json!(content));
        parts.insert("changeLog".into(), json!(change_log));
        if let Some(ids) = &self.graph_ids {
            let bytes = ids.heap_bytes();
            indexes += bytes;
            parts.insert("contentIds".into(), json!(bytes));
        }
        // Provisional (#778): what is at a node of the chunked source, kept while it holds tombstones.
        if let Some(adj) = &self.chunk_adj {
            let bytes = adj.heap_bytes();
            adjacency += bytes;
            parts.insert("chunkIndex".into(), json!(bytes));
        }
        // Provisional (ADR 0054, S3): the ids of the compact base (a derived table: the first patch after an import or a fold makes it).
        if let Some(index) = &self.compact_index {
            let bytes = index.heap_bytes();
            adjacency += bytes;
            parts.insert("compactIndex".into(), json!(bytes));
        }
        let columns = self.columns.as_ref().map_or(0, memory::columns);
        let overview = self.overview.heap_estimate();
        layout_state += columns + overview;
        parts.insert("columns".into(), json!(columns));
        parts.insert("overview".into(), json!(overview));
        if let Some(held) = &self.scene_held {
            layout_state += held.heap_bytes();
            parts.insert("sceneHeld".into(), json!(held.heap_bytes()));
        }
        // The kept query index (built by the first `find` or `neighbourhood`; #583), whole: what this session's store holds, also
        // when its published revision holds the same index (readers build into the revision, the writer takes it over, and the
        // `Arc` counts then say "shared", which the unshared figure read as "not ours": the part was missing, +55 B per element).
        // The structure's own index (`structureIndex`) is another object, counted apart.
        let query = self.query_cache.heap_bytes();
        if query > 0 {
            caches += query;
            parts.insert("queryCache".into(), json!(query));
        }
        let kept = self.kept_estimate();
        layout_state += kept;
        parts.insert("kept".into(), json!(kept));
        // Provisional (ADR 0055 L3): the drawings of the open lens views (their derived graphs, boxes, routes and member lists).
        let lens = self.lens_heap();
        if lens > 0 {
            layout_state += lens;
            parts.insert("lensViews".into(), json!(lens));
        }
        // Provisional (#509): the open batch's overlay; left out while no batch is open.
        if self.batch.is_some() {
            let bytes = self.batch_heap();
            other += bytes;
            parts.insert("batch".into(), json!(bytes));
        }
        if let Some(pending) = &self.pending {
            let bytes = pending.heap_estimate();
            layout_state += bytes;
            parts.insert("pendingLayout".into(), json!(bytes));
        }
        let total: u64 = parts.values().filter_map(Value::as_u64).sum();
        let mut answer = json!({"ok": true, "estimated": true, "parts": parts, "total": total, "nodes": nodes,
            "perNode": if nodes == 0 { 0 } else { total / nodes as u64 }});
        // Provisional (#605, PR 5): the form the whole graph is held in, named only when it is not the default; and, when `compact`
        // was asked for and the session holds the flat form, why.
        if self.holds_compact() {
            answer["graphForm"] = json!("compact");
            if let Some(d) = self
                .snapshot
                .as_ref()
                .and_then(|s| s.compact_delta.as_ref())
            {
                let c = d.counts();
                answer["delta"] = json!({"addedNodes": c.added_nodes, "changedNodes": c.changed_nodes, "removedNodes": c.removed_nodes,
                    "addedEdges": c.added_edges, "changedEdges": c.changed_edges, "removedEdges": c.removed_edges,
                    "nextNodeKey": c.next_node_key, "nextEdgeKey": c.next_edge_key});
            }
        } else if self.form_requested == crate::graph_form::GraphForm::Compact {
            answer["graphFormRequested"] = json!("compact");
            if let Some(why) = self.form_reason {
                answer["graphFormReason"] = json!(why);
            }
        }
        // Provisional (#766): `total` by what the bytes hold, beside `parts` (not in it), so `parts` and `total` are what they were.
        // `ids`: the id strings of nodes and edges; `idCopies`: `parentId`, `source` and `target`, which name another element by a
        // copy of its id; `kindsAndLabels`; `records`: the node and edge structs; `adjacency`: the parent, container and edge-end
        // vectors of the structure's index; `indexes`: id lookups; `layoutState`: boxes, routes, plans, columns, overview, kept
        // revisions and a pending layout; `changeLog`; `caches`: the query index and the patch cache; `content`: properties;
        // `other`: ports, buses and memberships, the scope record and a batch. The categories add up to `total`.
        answer["breakdown"] = json!({
            "ids": by.ids, "idCopies": by.id_copies, "kindsAndLabels": by.kinds_and_labels, "records": by.records,
            "adjacency": adjacency, "indexes": indexes, "layoutState": layout_state, "changeLog": change_log,
            "caches": caches, "content": content, "other": other + by.other,
        });
        // Provisional (#778): the removed entries the chunked source still holds as tombstones (their strings and records are in
        // `ids`, `idCopies`, `kindsAndLabels` and `records` until the lists are compact, their bits in `records`).
        if let Some(full) = self
            .snapshot
            .as_ref()
            .and_then(|s| s.full_graph.as_ref())
            .filter(|f| f.has_tombstones())
        {
            answer["tombstones"] = json!({
                "nodes": full.nodes().dead_len(),
                "edges": full.edges().dead_len(),
                "bytes": full.nodes().dead_bytes() + full.edges().dead_bytes(),
            });
        }
        // Provisional (ADR 0049 section 3): the payload apart, in the portable model (not the heap: `parts.content` is that, and
        // already in `total`), for a session that loads it on demand.
        if let Some(payload) = self.content.payload_stats() {
            answer["payload"] = payload;
        }
        // Provisional (ADR 0055 L3): the members the open lens views need, each once, with the reference counts; the members are the
        // source graph's (already in `sourceGraph`), so this is no part of `total`.
        if self.lens_view.is_some() || !self.lens_views.is_empty() {
            if let Ok(union) = self.lens_union() {
                answer["lensUnion"] = union;
            }
        }
        // Provisional (#513): what the overview's result cache holds and has served; left out until an overview used it.
        let (entries, hits, misses) = self.overview_cache_stats();
        if hits + misses > 0 {
            answer["overviewCache"] = json!({"entries": entries, "hits": hits, "misses": misses});
        }
        self.with_pending(answer)
    }

    /// Provisional (#350): whether `v` is a read of a deferred import's placeholder that gives the answer it gives once the
    /// layout exists, so it does not need the layout: `neighbourhood`, `trace` and `find` read the graph and the visible
    /// nodes and edges of the view's projection (which the placeholder has), and `details` of a node reads those and adds the
    /// node's bounds, which it leaves out (`layoutPending` says so). Not after a patch (the view is then the earlier one), and
    /// not for a view with buses (their lines come from the layout) or hub references.
    fn reads_from_placeholder(&self, v: &Value) -> bool {
        let (Some(pending), Some(snapshot)) = (&self.pending, self.snapshot.as_ref()) else {
            return false;
        };
        if !pending.is_placeholder()
            || pending.patches > 0
            || !snapshot.graph.buses.is_empty()
            || snapshot.options.hub_refs.is_some()
        {
            return false;
        }
        match v["op"].as_str() {
            Some("neighbourhood" | "trace" | "find") => true,
            Some("details") => v.get("edgeId").is_none_or(Value::is_null),
            _ => false,
        }
    }

    /// `answer` with the fields that say the layout is pending (`layoutPending`, `layoutRevision`, `pendingPatches`), when it
    /// is; as it is otherwise.
    fn with_pending(&self, mut answer: Value) -> Value {
        if let (Some(pending), Some(map)) = (&self.pending, answer.as_object_mut()) {
            if let Some(fields) = pending.describe().as_object() {
                map.extend(fields.clone());
            }
        }
        answer
    }

    /// Refuses a request whose `expectedRevision` or `expectedLayoutVersion` is not the session's (before a deferred layout
    /// makes the next version).
    fn check_expected(&self, v: &Value) -> Result<(), String> {
        let current = self.current()?;
        let named = |key: &str| v.get(key).filter(|x| !x.is_null());
        if named("expectedRevision").is_some_and(|x| x.as_u64() != Some(current.revision))
            || named("expectedLayoutVersion")
                .is_some_and(|x| x.as_u64() != Some(current.layout_version))
        {
            return Err("Stale edit revision".into());
        }
        Ok(())
    }

    /// Whether a `patch`, `change` or `diff` request defers its layout: `layout: "defer"`, or the session mode without
    /// `layout: "now"`.
    fn wants_defer(&self, v: &Value) -> Result<bool, String> {
        match v.get("layout") {
            None | Some(Value::Null) => Ok(self.on_demand),
            Some(Value::String(l)) if l == "defer" => Ok(true),
            Some(Value::String(l)) if l == "now" => Ok(false),
            Some(_) => Err("layout must be \"defer\" or \"now\"".into()),
        }
    }

    /// The layout of the deferred patches: once, from the drawing the snapshot holds, as one patch that changed what all of
    /// them changed (`patch::lay_out`, with the share limits of the incremental patch: above them the view is laid out from
    /// the start). The snapshot gets the next layout version and keeps its revision. Nothing changes when it fails.
    fn lay_out_pending(&mut self) -> Result<Option<(Snapshot, Pending)>, String> {
        // Provisional (ADR 0054, S3): the layout reads the plain whole graph of a compact session, made for it; what it leaves goes back
        // to the compact form, and so does the snapshot it hands back to undo it.
        if self.pending.is_some() && self.holds_compact() {
            self.install_compact_delta();
            let held = self
                .snapshot
                .as_ref()
                .cloned()
                .ok_or("The session has no view yet")?;
            let whole = self
                .inflate_compact(&held)
                .ok_or("the compact session has no whole graph")?;
            let laid = self.lay_out_pending_plain();
            if !self.deflate_compact(&held, &whole) {
                self.snapshot.set(held);
                self.forget_flat_tables();
                return Err("the compact form cannot hold the result; nothing was applied".into());
            }
            return laid.map(|undo| {
                undo.map(|(snapshot, pending)| {
                    let back = snapshot
                        .clone()
                        .deflated(&held, &whole)
                        .unwrap_or_else(|(_, flat)| flat);
                    (back, pending)
                })
            });
        }
        self.lay_out_pending_plain()
    }

    fn lay_out_pending_plain(&mut self) -> Result<Option<(Snapshot, Pending)>, String> {
        if self.pending.is_none() {
            return Ok(None);
        }
        // ADR 0053, slice 4: the layout reads the flat source graph.
        self.flat_deferred = 0;
        if self
            .snapshot
            .as_ref()
            .is_some_and(Snapshot::chunked_pending)
        {
            crate::patch::phases::time("layout.materialise", || self.materialise_chunks(false));
        }
        let Some(pending) = self.pending.as_ref() else {
            return Ok(None);
        };
        // Provisional (#350): the first layout of an import is made as the import makes it. Patches recorded before it are
        // laid out from it, as one patch (what a session that imported with a layout and then deferred them does); a request
        // refused after it keeps the layout, so nothing is handed back to undo.
        if pending.initial.is_some() {
            let patched = self.snapshot.as_ref().map(|s| {
                (
                    s.source_graph.clone(),
                    s.full_graph.clone(),
                    s.structure.clone(),
                    s.revision,
                    s.omitted_unresolved_edges,
                )
            });
            let patches = pending.patches;
            self.lay_out_first()?;
            if patches == 0 {
                self.pending = None;
                return Ok(None);
            }
            if let (Some(s), Some((source, full, structure, revision, omitted))) =
                (self.snapshot.as_mut(), patched)
            {
                if s.full_graph.is_some() {
                    // The selection's graph stays the drawing's; the patches changed the whole graph.
                    s.full_graph = full;
                } else {
                    s.source_graph = source;
                    s.structure = structure;
                }
                s.revision = revision;
                s.omitted_unresolved_edges = omitted;
            }
        }
        let Some(pending) = self.pending.as_ref() else {
            return Ok(None);
        };
        let snapshot = self.current()?;
        let source = snapshot
            .source_graph
            .clone()
            .ok_or("A deferred layout needs the source graph")?;
        // Provisional (#349): of a bounded view the patches changed the whole graph, which the layout restricts to the selection.
        let bounded = snapshot.full_graph.clone();
        let structure = snapshot
            .structure
            .clone()
            .filter(|kept| std::sync::Arc::ptr_eq(kept.source.flat(), &source));
        let laid = crate::patch::Laid {
            source,
            omitted: snapshot.omitted_unresolved_edges,
            removed: pending.removed.clone(),
            moved: pending.moved.clone(),
            structure,
            edges: crate::patch::EdgeCounts {
                changed: pending.edges.changed(),
                before: pending.edges_before,
            },
            revision: snapshot.revision,
            base_revision: pending.layout_revision,
            patch_omitted: None,
            delta: None,
        };
        let result = if bounded.is_some() {
            let selection = match &pending.selection {
                Some(selection) => selection.clone(),
                None => snapshot
                    .source_graph
                    .as_deref()
                    .unwrap_or(&snapshot.graph)
                    .nodes
                    .iter()
                    .map(|n| n.id.clone())
                    .collect(),
            };
            // ADR 0041 step e: the view of the selection is the drawing's view with the writes since, when that is known to be the
            // restriction of the whole graph (`ViewMark`) and the writes are of the clean shape; else it is made from the whole graph.
            let view = crate::patch::phases::time("layout.refresh", || {
                let full = bounded.as_ref()?;
                let old = snapshot.source_graph.as_ref()?;
                let ids = self
                    .graph_ids
                    .as_ref()
                    .filter(|i| i.describes_source(full))?;
                let mark = self.view_mark.as_ref()?;
                if mark.view.as_ptr() != std::sync::Arc::as_ptr(old)
                    || mark.revision != pending.layout_revision
                {
                    return None;
                }
                let view = crate::patch::bounded::refresh_view(
                    old,
                    crate::patch::bounded::Src::Chunked(full),
                    ids,
                    pending,
                    &selection,
                )?;
                #[cfg(test)]
                {
                    let whole = crate::patch::restrict(full, &selection);
                    assert_eq!(
                        serde_json::to_string(&view).unwrap(),
                        serde_json::to_string(&whole).unwrap(),
                        "a refreshed view is the restriction of the whole graph"
                    );
                    crate::patch::bounded::note_refresh();
                }
                Some(view)
            });
            crate::patch::phases::time("patch.layout", || {
                crate::patch::lay_out_bounded(
                    snapshot,
                    bounded.clone().expect("a bounded view"),
                    &selection,
                    pending.edges.re_ended(),
                    laid,
                    view,
                )
            })?
        } else {
            crate::patch::phases::time("patch.layout", || crate::patch::lay_out(snapshot, laid))?
        };
        // The snapshot before it and the pending set are handed back, for a caller that may have to undo the layout.
        #[cfg(test)]
        if std::mem::take(&mut self.refuse_layout) {
            return Err("refused after the edit (a test)".into());
        }
        let mark = result.full_graph.as_ref().and(
            result
                .source_graph
                .as_ref()
                .map(|v| (std::sync::Arc::downgrade(v), result.revision)),
        );
        let before = self.snapshot.replace(result);
        let pending = self.pending.take();
        self.view_mark = mark.map(|(view, revision)| ViewMark { view, revision });
        self.columns = None;
        Ok(before.zip(pending))
    }

    /// `layout`: makes the deferred layout (a no-op when none is pending) and answers as `scene: false` or the view would;
    /// with `compute: false` only says whether it is pending. `layoutPending` is always in the answer.
    fn layout(&mut self, v: &Value, with_scene: bool) -> Result<Value, String> {
        let compute = v.get("compute").and_then(Value::as_bool) != Some(false);
        let coalesced = self.pending.as_ref().map(|p| p.patches);
        if compute && self.pending.is_some() {
            self.check_expected(v)?;
            self.lay_out_pending()?;
        }
        let mut answer = self.summary(with_scene && compute)?;
        answer["layoutPending"] = json!(self.pending.is_some());
        if let (true, Some(patches)) = (compute, coalesced) {
            answer["laidOut"] = json!(true);
            answer["coalescedPatches"] = json!(patches);
        }
        Ok(answer)
    }

    /// `layoutMode`: `mode` `onDemand` (patches defer their layout unless they say `layout: "now"`) or `immediate` (the
    /// default); without `mode` only says which. A layout that is pending when the mode goes back to `immediate` is made by the
    /// next request that needs it, as before.
    fn layout_mode(&mut self, v: &Value) -> Result<Value, String> {
        match v.get("mode").filter(|m| !m.is_null()).map(Value::as_str) {
            None => {}
            Some(Some("onDemand")) => self.on_demand = true,
            Some(Some("immediate")) => self.on_demand = false,
            Some(_) => return Err("layoutMode mode must be \"onDemand\" or \"immediate\"".into()),
        }
        Ok(
            json!({"ok": true, "layoutMode": if self.on_demand { "onDemand" } else { "immediate" },
            "layoutPending": self.pending.is_some()}),
        )
    }

    fn stash(&self) -> Option<Stash> {
        let s = self.snapshot.as_ref()?;
        Some(Stash {
            undo: None,
            full_graph: s.full_graph.clone(),
            source_graph: s.source_graph.clone(),
            structure: s.structure.clone(),
            omitted: s.omitted_unresolved_edges,
            revision: s.revision,
            pending: self.pending.clone(),
        })
    }

    /// Puts back what `stash` took (a first layout that a pending import made before the failure stays: the pending first layout is
    /// restored with it and is made again from the same inputs when needed, giving the same drawing; the columns, derived from the snapshot, are not restored: a host asks for them again).
    fn unstash(&mut self, stash: Stash) {
        if let Some(s) = self.snapshot.as_mut() {
            s.full_graph = stash.full_graph;
            if let Some(undo) = stash.undo {
                // The edit was made beside the previous revision, which the stash holds: it is put back with its id tables.
                self.graph_ids = s.full_graph.as_ref().map(|before| undo.ids(before));
            }
            s.source_graph = stash.source_graph;
            s.structure = stash.structure;
            s.omitted_unresolved_edges = stash.omitted;
            s.revision = stash.revision;
        }
        self.pending = stash.pending;
        self.columns = None;
    }

    /// Whether the whole graph of a bounded view is one that passed `validate` (it is not while it is what `load` brought in).
    fn whole_trusted(&self) -> bool {
        match (&self.unvalidated, self.snapshot.as_ref()) {
            (Some(loaded), Some(s)) => s
                .full_graph
                .as_ref()
                .is_none_or(|g| !std::sync::Weak::ptr_eq(loaded, &std::sync::Arc::downgrade(g))),
            _ => true,
        }
    }

    /// Provisional (#528): whether a deferred write may edit the source graph and structure of the session where they stand: an
    /// unbounded session (with communities or without: a flat session's write costs what it changes, from the first write of a
    /// stretch, where the chunked state of `enter_chunks` copies the lists once and flattens them again at the next read), no view
    /// that follows a source, no scope, no first layout pending, and a snapshot that nothing but the session holds.
    fn in_place_deferred_applies(&self) -> bool {
        !in_place_defer_disabled()
            && self.staging_in.is_none()
            && self.staging_out.is_none()
            && self.partial.is_none()
            && self.pending.as_ref().is_none_or(|p| p.initial.is_none())
            && self.snapshot.is_unique()
            && self.snapshot.as_ref().is_some_and(|s| {
                s.full_graph.is_none()
                    && s.source_bounded.is_none()
                    && (s.options.communities > 0 || !flat_in_place_off())
            })
    }

    /// #528: `patch::stage_in_place` for the session: the id tables of the payload and the count of ids with content that the graph
    /// lacks hold the source graph by a `Weak` (which keeps it from being edited where it stands), so they are taken out for the
    /// edit and made again for the graph after it: the tables are extended by the ids the patch adds (as the bounded path's
    /// undo log does), the count follows the patch. A patch that is not taken puts them back for the graph they were made for.
    fn stage_in_place_keeping_ids(
        &mut self,
        patch: &arqlet_model::GraphPatch,
    ) -> Option<crate::patch::Staged> {
        let before = self
            .snapshot
            .as_ref()
            .and_then(|s| s.source_graph.as_ref())
            .map(std::sync::Arc::as_ptr);
        let described = self.graph_ids.as_ref().is_some_and(|ids| {
            self.snapshot
                .as_ref()
                .and_then(|s| s.source_graph.as_ref())
                .is_some_and(|a| ids.describes(a))
        });
        let unknown = self
            .snapshot
            .as_ref()
            .and_then(|s| s.source_graph.as_ref())
            .and_then(|a| self.content.take_unknown(a));
        let tables = if described {
            self.graph_ids
                .take()
                .map(crate::content::GraphIds::into_tables)
        } else {
            None
        };
        let taken = self
            .snapshot
            .as_mut()
            .and_then(|s| crate::patch::stage_in_place(s, patch));
        let source = self
            .snapshot
            .as_ref()
            .and_then(|s| s.source_graph.as_ref())
            .cloned();
        match (taken, source) {
            (Some((staged, gone)), Some(source)) => {
                if let Some((mut nodes, mut edges)) = tables {
                    let (n, e) = (source.nodes.len(), source.edges.len());
                    // A removal renumbers the tables where they stand; an addition extends them by a tail.
                    nodes.renumber_removed(&gone.nodes);
                    edges.renumber_removed(&gone.edges);
                    // What follows the removal is the tail the patch adds.
                    let nodes = if staged.nodes_added.is_empty() {
                        nodes
                    } else {
                        nodes.extended(n, n - staged.nodes_added.len(), |p| {
                            arqlet_model::GraphRead::node_id_str(&*source, p)
                        })
                    };
                    let edges = if staged.edges_added.is_empty() {
                        edges
                    } else {
                        edges.extended(e, e - staged.edges_added.len(), |p| {
                            arqlet_model::GraphRead::edge_id_str(&*source, p)
                        })
                    };
                    let ids = crate::content::GraphIds::from_tables(&source, nodes, edges);
                    self.content.carry_unknown(
                        unknown,
                        &ids,
                        &staged.nodes_added,
                        &staged.removed,
                        &staged.edges_added,
                        &staged.edges_dropped,
                    );
                    self.graph_ids = Some(ids);
                }
                Some(staged)
            }
            (_, source) => {
                // Not taken: the graph is the one it was (the same allocation: a patch that is not applied puts it back).
                debug_assert_eq!(before, source.as_ref().map(std::sync::Arc::as_ptr));
                if let (Some((nodes, edges)), Some(source)) = (tables, source) {
                    let ids = crate::content::GraphIds::from_tables(&source, nodes, edges);
                    self.content.keep_unknown(&ids, unknown);
                    self.graph_ids = Some(ids);
                }
                None
            }
        }
    }

    /// Provisional (ADR 0053, slice 4): a deferred write to an unbounded session whose source graph is flat starts the chunked
    /// state: the whole graph becomes a `SourceGraph` beside the drawing (`source_graph`, `structure` and `graph` stay the drawing's),
    /// so that this write and the ones that follow cost the chunks they touch (`bounded_apply`). O(N) once (the chunks are a copy of
    /// the lists; the id tables are kept, their positions are the same). Only for a source that passed `validate` and a view that is
    /// the source (`builds_on_structure`, no communities); `false` (nothing changed) for any other session.
    fn enter_chunks(&mut self, patch: &arqlet_model::GraphPatch) -> bool {
        if chunks_disabled()
            || self.staging_in.is_some()
            || self.staging_out.is_some()
            || self.partial.is_some()
            || self.pending.as_ref().is_some_and(|p| p.initial.is_some())
        {
            return false;
        }
        let Some(snapshot) = self.snapshot.as_ref() else {
            return false;
        };
        if snapshot.full_graph.is_some()
            || snapshot.source_bounded.is_some()
            || snapshot.options.communities != 0
            || !snapshot.open_edges.is_empty()
            || snapshot.revision.checked_add(1).is_none()
            || !crate::patch::builds_on_structure(snapshot)
        {
            return false;
        }
        // The first writes of a stretch stay on the flat path: one write per layout costs what it did.
        if self.flat_deferred < chunk_after() {
            self.flat_deferred += 1;
            return false;
        }
        // A patch the plan does not take (a refusal, or a shape it leaves to the whole-graph path) makes no chunks: the copy would
        // be for nothing. The check is the plan's own, on the flat graph (it only says whether the whole-graph path would accept).
        self.refresh_graph_ids();
        let planned = match (self.snapshot.as_ref(), self.graph_ids.as_ref()) {
            (Some(snapshot), Some(ids)) => crate::patch::bounded::plan(
                snapshot,
                ids,
                self.pending.as_ref(),
                patch,
                false,
                None,
            )
            .is_some(),
            _ => false,
        };
        if !planned {
            return false;
        }
        let Some(source) = self.snapshot.as_ref().and_then(|s| s.source_graph.clone()) else {
            return false;
        };
        let full = std::sync::Arc::new(arqlet_model::SourceGraph::from_arc(source.clone()));
        if let Some(ids) = self.graph_ids.take() {
            self.graph_ids = Some(if ids.describes(&source) {
                let (nodes, edges) = ids.into_tables();
                crate::content::GraphIds::from_source_tables(&full, nodes, edges)
            } else {
                ids
            });
        }
        self.fold_base = Some(FoldBase {
            nodes: full.nodes().marks(),
            edges: full.edges().marks(),
        });
        self.index_base = self
            .snapshot
            .as_ref()
            .and_then(|s| s.structure.as_ref())
            .filter(|kept| std::sync::Arc::ptr_eq(kept.source.flat(), &source))
            .map(|kept| IndexBase {
                index: kept.index.clone(),
                nodes: full.nodes().marks(),
                edges: full.edges().marks(),
                lineage: full.lineage(),
            });
        if let Some(snapshot) = self.snapshot.as_mut() {
            snapshot.full_graph = Some(full);
        }
        true
    }

    /// Takes back `enter_chunks` (a write that was refused before it changed anything): the drawing's fields were never touched.
    fn leave_chunks(&mut self, entered: bool) {
        if entered {
            self.materialise_chunks(true);
        }
    }

    /// Provisional (ADR 0053, slice 4): the source graph of an unbounded session in chunks becomes the flat `source_graph` again
    /// (the first read that needs the lists as slices pays this, O(N); the structure is made again by the layout). A no-op for any
    /// other snapshot. The id tables keep their positions. `keep_structure` for the take-back of a write that changed nothing.
    fn materialise_chunks(&mut self, keep_structure: bool) {
        if !self
            .snapshot
            .as_ref()
            .is_some_and(Snapshot::chunked_pending)
        {
            return;
        }
        self.fold_base = None;
        let index_base = self.index_base.take();
        let Some(snapshot) = self.snapshot.as_mut() else {
            return;
        };
        let Some(full) = snapshot.full_graph.take() else {
            return;
        };
        // The flat form of a source with tombstones is its compact form (`to_graph`), numbered from 0: the id tables follow.
        let renumber = full.has_tombstones().then(|| {
            (
                full.nodes().dead_positions(),
                full.edges().dead_positions(),
                full.nodes().len(),
                full.edges().len(),
            )
        });
        self.chunk_adj = None;
        let flat = full.flat().clone();
        snapshot.source_graph = Some(flat.clone());
        if !keep_structure {
            // The structure of the new source, as the layout would make it for a view that is its source (what `enter_chunks`
            // required): the next write builds on it (`builds_on_structure`) and the layout takes it, as after a flat write.
            snapshot.structure = Some(std::sync::Arc::new(arqlet_model::ViewStructure {
                source: arqlet_model::Whole::Flat(flat.clone()),
                key: crate::structure_key(&snapshot.options),
                view: flat.clone(),
                validated: true,
                source_validated: true,
                index: std::sync::Arc::new(
                    index_base
                        .as_ref()
                        .filter(|b| !full.has_tombstones() && full.in_lineage(&b.lineage))
                        .and_then(|b| {
                            // (#550) The parents and ends of the entries in the chunks no write touched are those of the index
                            // from before the writes (the positions did not move): only the touched chunks and the new entries
                            // are looked up.
                            let nodes = full.nodes().touched_chunks_since(&b.nodes);
                            let edges = full.edges().touched_chunks_since(&b.edges);
                            let (n_chunk, e_chunk) = (
                                arqlet_model::chunked::NODE_CHUNK,
                                arqlet_model::chunked::EDGE_CHUNK,
                            );
                            let index = arqlet_model::GraphIndex::extended(
                                &b.index,
                                flat.clone(),
                                &|i| nodes.get(i / n_chunk).is_some_and(|t| !t),
                                &|i| edges.get(i / e_chunk).is_some_and(|t| !t),
                            );
                            // The oracle of the debug and test builds: the index made from the flat source.
                            #[cfg(debug_assertions)]
                            if let Some(index) = &index {
                                let whole = arqlet_model::GraphIndex::of_shared(flat.clone());
                                assert!(
                                    index.parent == whole.parent
                                        && index.container == whole.container
                                        && index.ends == whole.ends,
                                    "the index taken over from before the writes differs from the one of the flat source"
                                );
                            }
                            index
                        })
                        .unwrap_or_else(|| arqlet_model::GraphIndex::of_shared(flat.clone())),
                ),
                partial: Default::default(),
                base: None,
                cache: None,
            }));
            if !crate::patch::builds_on_structure(snapshot) {
                snapshot.structure = None;
            }
        }
        self.columns = None;
        if let Some(ids) = self.graph_ids.take() {
            self.graph_ids = Some(if ids.describes_source(&full) {
                let (nodes, edges) = ids.into_tables();
                match &renumber {
                    Some((dead_nodes, dead_edges, n, e)) => crate::content::GraphIds::from_tables(
                        &flat,
                        renumbered(nodes, dead_nodes, *n, |i| flat.nodes[i].id.as_str()),
                        renumbered(edges, dead_edges, *e, |i| flat.edges[i].id.as_str()),
                    ),
                    None => crate::content::GraphIds::from_tables(&flat, nodes, edges),
                }
            } else {
                ids
            });
        }
    }

    /// Provisional (ADR 0054, S1): what a chunked source holds: the elements its writes touched since it was made or last folded,
    /// its live elements (nodes and edges), its tombstones and its positions (live and dead); `None` while the source is not chunked.
    fn add_fold_state(&self, answer: &mut Value) {
        if let Some(f) = self.fold_state() {
            answer["fold"] = json!({"delta": f.delta, "base": f.live, "recommended": f.fold_due(),
                "recommendAtPerMille": FOLD_RECOMMEND_PER_MILLE,
                "tombstones": f.dead, "positions": f.positions, "compactRecommended": f.compact_due(),
                "compactAtPerMille": COMPACT_RECOMMEND_PER_MILLE});
        }
    }

    fn fold_state(&self) -> Option<FoldState> {
        let snapshot = self.snapshot.as_ref().filter(|s| s.chunked_pending())?;
        let full = snapshot.full_graph.as_ref()?;
        Some(FoldState {
            delta: self.fold_delta,
            live: full.live_nodes() as u64 + full.live_edges() as u64,
            dead: (full.nodes().dead_len() + full.edges().dead_len()) as u64,
            positions: (full.nodes().len() + full.edges().len()) as u64,
        })
    }

    /// Provisional (ADR 0054, S1): a fold of the chunked source: the writes since the last fold become the base and the result is
    /// published as the next revision with an empty delta. The tombstones stay and every position stays where it is, so no chunk is
    /// rebuilt (the chunks the writes touched were copied when they were written; the others are shared with earlier revisions
    /// and keep their `Arc`): the fold is O(chunks) and the answer says how many chunks the delta had touched. It changes no
    /// answer: the content and the digest stay, the revision number advances. `expectedRevision` is checked as a patch checks it.
    /// A session whose source is not chunked, or has no delta, is not folded (`folded: false`, nothing is published).
    ///
    /// With `compact: true` the fold is also a compaction: the tombstones are removed (the live entries are numbered from 0, the id
    /// tables follow, as every reader by position does it first). The chunks in front of the first tombstone keep their `Arc`; the
    /// ones behind it move down and are rebuilt, which is O(entries behind the first tombstone) whatever the delta (#890).
    fn fold(&mut self, v: &Value) -> Result<Value, String> {
        let current = self.current()?;
        if v.get("expectedRevision")
            .filter(|x| !x.is_null())
            .is_some_and(|x| x.as_u64() != Some(current.revision))
        {
            return Err("Stale edit revision".into());
        }
        let compact = v.get("compact").and_then(Value::as_bool) == Some(true);
        let revision = current.revision;
        let reason = match self.fold_state() {
            None => Some("notChunked"),
            Some(s) if s.delta == 0 && !(compact && s.dead > 0) => Some("emptyDelta"),
            _ => None,
        };
        if let Some(reason) = reason {
            let mut answer = self.summary(false)?;
            answer["op"] = json!("fold");
            answer["folded"] = json!(false);
            answer["reason"] = json!(reason);
            return Ok(answer);
        }
        let revision = revision.checked_add(1).ok_or("Revision overflow")?;
        let delta = self.fold_delta;
        let compacted = compact && self.fold_state().is_some_and(|s| s.dead > 0);
        // A compaction builds the compact source beside the one it replaces, which a capped request keeps to put back (and a reader
        // pinned to the previous revision keeps in any case): the session holds both. Under a cap that must fit, or the request is
        // refused (`tooLarge`) and nothing changes.
        if let (true, Some(cap)) = (compacted, self.max_bytes) {
            let copy = self
                .snapshot
                .as_ref()
                .and_then(|s| s.full_graph.as_deref())
                .map(|g| crate::cap::graph_ref_model(arqlet_model::GraphRef::Chunked(g)));
            if let Some(copy) = copy {
                let held = self.model_total();
                if held + copy > cap {
                    let refusal = crate::cap::refusal(held + copy, cap, held);
                    self.refused = Some(refusal.clone());
                    return Ok(refusal);
                }
            }
        }
        // The chunks as they are, held weakly (a weak count keeps the address from being reused and leaves a sole owner able to move
        // the entries out), to say afterwards which the fold kept.
        let (kept_before, touched) = {
            let full = self
                .snapshot
                .as_ref()
                .and_then(|s| s.full_graph.as_deref())
                .ok_or("The session has no chunked source")?;
            let touched = match &self.fold_base {
                Some(b) => (
                    full.nodes().touched_since(&b.nodes),
                    full.edges().touched_since(&b.edges),
                ),
                None => (full.nodes().chunk_count(), full.edges().chunk_count()),
            };
            ((full.nodes().marks(), full.edges().marks()), touched)
        };
        let removed = if compacted {
            let dead = self.fold_state().map_or(0, |s| s.dead);
            self.compact_chunks();
            dead
        } else {
            0
        };
        let full = self
            .snapshot
            .as_ref()
            .and_then(|s| s.full_graph.clone())
            .ok_or("The session has no chunked source")?;
        // The chunks of the folded source that are those from before it: all of them without a compaction.
        let kept = full.nodes().kept_chunks(&kept_before.0);
        let kept_edges = full.edges().kept_chunks(&kept_before.1);
        let stats = json!({
            "delta": delta,
            "compacted": compacted,
            "tombstones": full.nodes().dead_len() + full.edges().dead_len(),
            "tombstonesRemoved": removed,
            "nodeChunks": full.nodes().chunk_count(), "nodeChunksTouched": touched.0, "nodeChunksKept": kept,
            "edgeChunks": full.edges().chunk_count(), "edgeChunksTouched": touched.1, "edgeChunksKept": kept_edges,
            "nodes": full.live_nodes(), "edges": full.live_edges(),
        });
        self.fold_base = Some(FoldBase {
            nodes: full.nodes().marks(),
            edges: full.edges().marks(),
        });
        drop(kept_before);
        drop(full);
        self.snapshot
            .as_mut()
            .ok_or("The session has no view yet")?
            .revision = revision;
        self.fold_delta = 0;
        self.columns = None;
        // A compaction moved the positions the query store and the weights were made on; a fold moved nothing.
        if compacted {
            self.query_cache.clear();
            self.weight_rest.set(None);
        } else {
            self.query_cache.restamp(revision);
        }
        let mut answer = self.summary(false)?;
        answer["op"] = json!("fold");
        answer["folded"] = json!(true);
        answer["fold"] = stats;
        Ok(answer)
    }

    /// Provisional (#778): the chunked source of an unbounded session without its tombstones: the live entries are numbered from 0
    /// again, as in the flat form, and the id tables are renumbered with them (their slots keep their place, no id is hashed). O(N)
    /// at the worst; a no-op for a source with none. A reader that counts or walks the lists by position calls it first.
    fn compact_chunks(&mut self) {
        // A bounded view's whole graph holds them too (#965): a removal leaves tombstones there as well. Looked at without
        // `as_mut`, which counts as a change of the snapshot (a store would publish it).
        if !self
            .snapshot
            .as_ref()
            .and_then(|s| s.full_graph.as_ref())
            .is_some_and(|f| f.has_tombstones())
        {
            return;
        }
        let Some(snapshot) = self.snapshot.as_mut() else {
            return;
        };
        let Some(full) = snapshot.full_graph.take() else {
            return;
        };
        let (before_nodes, before_edges) = (full.nodes().len(), full.edges().len());
        let described = self
            .graph_ids
            .as_ref()
            .is_some_and(|i| i.describes_source(&full));
        // Moved, not cloned, when no revision is held: the strings of the live entries behind the first dead chunk are moved into
        // the new chunks and memory does not double meanwhile. A held revision (a clone, a published one) makes the clone.
        let mut owned = std::sync::Arc::try_unwrap(full).unwrap_or_else(|held| (*held).clone());
        let (dead_nodes, dead_edges) = owned.compact();
        let compact = std::sync::Arc::new(owned);
        if described {
            if let Some(ids) = self.graph_ids.take() {
                let (nodes, edges) = ids.into_tables();
                self.graph_ids = Some(crate::content::GraphIds::from_source_tables(
                    &compact,
                    renumbered(nodes, &dead_nodes, before_nodes, |i| {
                        compact.nodes().raw(i).id.as_str()
                    }),
                    renumbered(edges, &dead_edges, before_edges, |i| {
                        compact.edges().raw(i).id.as_str()
                    }),
                ));
            }
        } else {
            self.graph_ids = None;
        }
        snapshot.full_graph = Some(compact);
        self.fold_base = None;
        self.chunk_adj = None;
        self.columns = None;
    }

    /// Provisional (#778): the index of what is at a node of the chunked source, made when a patch removes nodes (one pass over the
    /// lists, once for the run of writes after it) and dropped when it is not the index of this source's positions. Only for the
    /// chunked source of an unbounded session, which holds tombstones; a bounded view renumbers.
    fn refresh_chunk_adjacency(&mut self, patch: &arqlet_model::GraphPatch) {
        let Some(snapshot) = self.snapshot.as_ref() else {
            return;
        };
        let Some(full) = snapshot
            .full_graph
            .as_ref()
            .filter(|_| snapshot.chunked_pending())
        else {
            self.chunk_adj = None;
            return;
        };
        if self.chunk_adj.as_ref().is_some_and(|a| !a.describes(full)) {
            self.chunk_adj = None;
        }
        if self.chunk_adj.is_none() && !patch.remove_nodes.is_empty() {
            if let Some(ids) = self.graph_ids.as_ref().filter(|i| i.describes_source(full)) {
                // A removal that names an id that is not there, or twice, is refused whatever the index says: it does not pay for one.
                let mut seen = std::collections::HashSet::new();
                let named_ok = patch
                    .remove_nodes
                    .iter()
                    .all(|id| ids.node_position(&**full, id).is_some() && seen.insert(id.as_str()));
                if named_ok {
                    self.chunk_adj = Some(crate::patch::bounded::Adjacency::build(full, ids));
                }
            }
        }
    }

    /// ADR 0041 step e: the patch applied to the whole graph of a bounded view where it stands (`patch::bounded`), when it is of
    /// the clean shape and nothing else holds the graph; `None` (nothing changed) otherwise. The id tables of the session follow the
    /// edit, and so does the count of ids with content that the graph lacks.
    fn bounded_apply(
        &mut self,
        patch: &arqlet_model::GraphPatch,
    ) -> Option<crate::patch::bounded::Applied> {
        if self.staging_in.is_some() || self.staging_out.is_some() || !self.whole_trusted() {
            return None;
        }
        let snapshot = self.snapshot.as_ref()?;
        snapshot.full_graph.as_ref()?;
        snapshot.revision.checked_add(1)?;
        self.refresh_graph_ids();
        self.refresh_chunk_adjacency(patch);
        let plan = {
            let snapshot = self.snapshot.as_ref()?;
            let ids = self.graph_ids.as_ref()?;
            crate::patch::bounded::plan(
                snapshot,
                ids,
                self.pending.as_ref(),
                patch,
                true,
                self.chunk_adj.as_ref(),
            )?
        };
        let ids = self.graph_ids.take()?;
        let unknown = self.content.unknown_counts(&ids);
        // The next revision of the whole graph is built beside this one (#521): a reader that holds the snapshot costs the chunks
        // the patch touches, not a copy of the graph. The snapshot itself is not changed here.
        let snapshot = self.snapshot.as_ref()?;
        let omitted = snapshot.omitted_unresolved_edges;
        let mut applied = crate::patch::bounded::apply(
            snapshot,
            ids,
            plan,
            patch,
            omitted,
            self.chunk_adj.as_mut(),
        );
        let ids = std::mem::replace(&mut applied.ids, crate::content::GraphIds::empty());
        self.content.carry_unknown(
            unknown,
            &ids,
            &applied.staged.nodes_added,
            &applied.staged.removed,
            &applied.staged.edges_added,
            &applied.staged.edges_dropped,
        );
        self.graph_ids = Some(ids);
        Some(applied)
    }

    /// A `patch` that defers its layout, or one that arrives while a layout is pending (it then finishes the layout, for
    /// all the patches together): validated and applied to the source graph and the structure at once, the drawing left
    /// as it was. `None` for a patch that changes no geometry and finds nothing pending: the plain path answers it.
    fn patch_deferred(
        &mut self,
        v: &Value,
        defer: bool,
        with_scene: bool,
    ) -> Result<Option<Value>, String> {
        let current = self.current()?;
        if current.schema_version != 1 || current.engine_version != arqlet_model::ENGINE_VERSION {
            return Err("Incompatible snapshot".into());
        }
        let expected = |key: &str, now: u64| {
            v.get(key)
                .filter(|x| !x.is_null())
                .map_or(true, |x| x.as_u64() == Some(now))
        };
        if !expected("expectedRevision", current.revision)
            || !expected("expectedLayoutVersion", current.layout_version)
        {
            return Err("Stale edit revision".into());
        }
        let patch: arqlet_model::GraphPatch =
            serde_json::from_value(v["patch"].clone()).map_err(|e| {
                format!("patch must be {{nodes?, edges?, removeNodes?, removeEdges?}}: {e}")
            })?;
        if self.pending.is_none() && crate::patch::needs_no_layout(current, &patch) {
            return Ok(None);
        }
        if patch.is_empty() {
            if !defer {
                self.lay_out_pending()?;
            }
            return self.summary(with_scene).map(Some);
        }
        // #528: a deferred write to an unbounded session with communities (the chunks do not apply to it) that nothing else holds
        // edits the source graph and the structure where they stand.
        let taken = if defer && self.in_place_deferred_applies() {
            self.stage_in_place_keeping_ids(&patch)
        } else {
            None
        };
        if taken.is_none() {
            // The copying paths derive their own structure where they do not build on this one.
            self.release_structure_unless_patchable(true);
        }
        // ADR 0053, slice 4: a deferred write to an unbounded session edits the whole graph in chunks (the first one makes them).
        let counted = self.flat_deferred;
        let entered = taken.is_none() && defer && self.enter_chunks(&patch);
        let chunked = self
            .snapshot
            .as_ref()
            .is_some_and(|s| s.full_graph.is_some());
        let bounded = chunked
            && !self
                .snapshot
                .as_ref()
                .is_some_and(Snapshot::chunked_pending);
        // ADR 0041 step e: a clean write to a bounded view edits the whole graph where it stands.
        let mut undo = None;
        let mut reads_view = false;
        let in_place = if taken.is_some() {
            None
        } else {
            crate::patch::phases::time("stage.bounded", || self.bounded_apply(&patch))
        };
        let staged = match (taken, in_place) {
            (Some(staged), _) => staged,
            (None, Some(applied)) => {
                undo = Some(applied.undo);
                reads_view = applied.reads_view;
                applied.staged
            }
            (None, None) => {
                let given = self.staging_in.take();
                let current = self.current()?;
                let edges = match &current.full_graph {
                    Some(full) => Some(full.live_edges()),
                    None => current.source_graph.as_deref().map(|w| w.edges.len()),
                };
                let staged = match given {
                    Some(given) if edges.is_some_and(|n| n == given.edges_before) => {
                        Ok((*given).clone())
                    }
                    _ => crate::patch::phases::time("patch.stage", || {
                        crate::patch::stage(current, &patch)
                    }),
                };
                match staged {
                    Ok(staged) => staged,
                    Err(error) => {
                        // Refused before anything changed: the chunks this request made are taken back, and the refusal does
                        // not count toward the stretch. One that made the chunks (O(N)) is not made again by the next
                        // refusals: the stretch starts over, so a run of refused writes costs what it did on the flat path.
                        self.leave_chunks(entered);
                        self.flat_deferred = if entered { 0 } else { counted };
                        return Err(error);
                    }
                }
            }
        };
        if let Some(log) = self.staging_out.as_mut() {
            log.push(std::sync::Arc::new(staged.clone()));
        }
        let planned = undo.is_some();
        if chunked && !planned {
            // The copying path validated the whole graph (or refused); what it made is a graph of its own.
            self.unvalidated = None;
        }
        let mut stash = self.stash();
        if let (Some(stash), Some(undo)) = (stash.as_mut(), undo.take()) {
            stash.undo = Some(undo);
        }
        if let Some(stash) = stash.as_mut().filter(|_| entered) {
            // The session was not chunked before this request.
            stash.full_graph = None;
            stash.undo = None;
        }
        let in_place = stash.as_ref().is_some_and(|s| s.undo.is_some());
        let ids = self.graph_ids.as_ref();
        let snapshot = self
            .snapshot
            .as_mut()
            .ok_or("The session has no view yet")?;
        let revision = snapshot
            .revision
            .checked_add(1)
            .ok_or("Revision overflow")?;
        let pending = self
            .pending
            .get_or_insert_with(|| Pending::new(snapshot.revision, staged.edges_before));
        // The first patch before the first layout of an import: the drawing it will be laid out from is the import's.
        if pending.initial.is_some() && pending.patches == 0 {
            pending.layout_revision = snapshot.revision;
            pending.edges_before = staged.edges_before;
        }
        pending.record(&staged);
        // A patch `plan` did not read: the writes alone do not say how the view changed (`refresh_view` declines).
        pending.unread |= !planned || !reads_view;
        // Provisional (#349): the selection of a bounded view evolves per patch, as when each patch is laid out at once.
        let mut left_out = 0;
        if bounded {
            let selection = pending.selection.get_or_insert_with(|| {
                snapshot
                    .source_graph
                    .as_deref()
                    .unwrap_or(&snapshot.graph)
                    .nodes
                    .iter()
                    .map(|n| n.id.clone())
                    .collect()
            });
            let limit = snapshot.view_limit.unwrap_or(crate::MAX_VIEW_LIMIT);
            left_out = crate::patch::phases::time("patch.selection", || match ids {
                Some(ids) if in_place => crate::patch::bounded::select_added(
                    selection,
                    &staged.removed,
                    &staged.nodes_added,
                    &staged.nodes_moved,
                    crate::patch::bounded::Src::Chunked(
                        staged.whole.as_ref().expect("a patch made in place"),
                    ),
                    ids,
                    limit,
                ),
                _ => crate::patch::next_selection(
                    selection,
                    &staged.removed,
                    &staged.nodes_added,
                    &staged.nodes_moved,
                    &staged.source,
                    limit,
                ),
            });
        }
        snapshot.omitted_unresolved_edges =
            patch.omitted_unresolved_edges.unwrap_or(staged.omitted);
        // Provisional (#349): on a bounded view the patch changes the whole graph; the selection's graph and structure stay
        // those of the drawing until the layout is made.
        if chunked {
            snapshot.full_graph = Some(staged.whole.unwrap_or_else(|| {
                std::sync::Arc::new(arqlet_model::SourceGraph::from_arc(staged.source))
            }));
        } else {
            snapshot.source_graph = Some(staged.source);
            snapshot.structure = staged.structure;
        }
        snapshot.revision = revision;
        if chunked && !bounded {
            if entered {
                self.fold_delta = 0;
            }
            self.fold_delta = self.fold_delta.saturating_add(patch_elements(&patch));
        }
        self.columns = None;
        if !defer {
            #[cfg(test)]
            {
                // A request refused after the edit (tests): the layout is refused, as one that fails is.
                self.refuse_layout = in_place && crate::patch::bounded::forced_refusal();
            }
            let laid = self.lay_out_pending();
            if let Err(error) = laid {
                if let Some(stash) = stash {
                    self.unstash(stash);
                }
                return Err(error);
            }
        }
        let mut answer = self.summary(with_scene)?;
        // Provisional (#349): added nodes the view's limit left out of the drawing (they are in the whole graph).
        if left_out > 0 {
            answer["droppedFromView"] = json!(left_out);
        }
        // Provisional (ADR 0054, S1): the delta of the chunked source has passed its share of the base; the host decides when to fold.
        if asks_recommendations(v) {
            if let Some(f) = self.fold_state() {
                if f.fold_due() {
                    answer["foldRecommended"] = json!(true);
                }
                if f.compact_due() {
                    answer["compactRecommended"] = json!(true);
                }
            }
        }
        Ok(Some(answer))
    }

    /// The kept snapshots (`keep`): their view graphs, boxes and routes, and a source graph only when it is not the one
    /// of the current snapshot (it is shared while the graph is unchanged).
    fn kept_estimate(&self) -> usize {
        use crate::memory;
        let current = self.snapshot.as_ref().and_then(|s| s.source_graph.as_ref());
        self.kept
            .iter()
            .map(|(_, s)| {
                let shared = match (&s.source_graph, current) {
                    (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
                    _ => false,
                };
                memory::graph(&s.graph)
                    + memory::boxes(&s.boxes)
                    + memory::routes(&s.routes, s.routes.capacity())
                    + match (&s.source_graph, shared) {
                        (Some(source), false) => memory::graph(source),
                        _ => 0,
                    }
            })
            .sum()
    }

    /// Provisional (#278): a patch changed the structure. Whole-column and kind marks stay valid for the elements that were
    /// there; the nodes and edges the patch added or changed are unknown to them until loaded.
    fn structure_changed(&mut self, patch: &Value) {
        if let Some(loaded) = self.content.loaded.as_mut() {
            let ids = |part: &str| -> Vec<String> {
                patch
                    .get(part)
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|i| i.get("id").and_then(Value::as_str).map(String::from))
                            .collect()
                    })
                    .unwrap_or_default()
            };
            let mut nodes = ids("nodes");
            nodes.extend(ids("changeNodes"));
            let mut edges = ids("edges");
            edges.extend(ids("changeEdges"));
            let removed = |part: &str| -> Vec<String> {
                patch
                    .get(part)
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|i| i.as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default()
            };
            let (gone_nodes, gone_edges) = (removed("removeNodes"), removed("removeEdges"));
            // A patch that touches no mark leaves the `Arc` alone: a revision that holds it keeps sharing, nothing is copied (#508).
            if loaded.structure_would_change(&nodes, &edges, &gone_nodes, &gone_edges) {
                std::sync::Arc::make_mut(loaded).structure_changed(
                    &nodes,
                    &edges,
                    &gone_nodes,
                    &gone_edges,
                );
            }
        }
    }

    /// `release`: gives parts back (`parts`: `content`, `changeLog`, `columns`, `overview`, `kept`; `keys` with `content`
    /// forgets only those keys). The snapshot stays. Releasing content is a change of the content and goes into the change log.
    fn release(&mut self, v: &Value) -> Result<Value, String> {
        let parts: Vec<&str> = v["parts"]
            .as_array()
            .ok_or("release needs parts: content, changeLog, columns, overview, kept, sceneHeld")?
            .iter()
            .map(|p| p.as_str().ok_or("release parts are strings"))
            .collect::<Result<_, _>>()?;
        if let Some(unknown) = parts.iter().find(|p| {
            !matches!(
                **p,
                "content" | "changeLog" | "columns" | "overview" | "kept" | "sceneHeld"
            )
        }) {
            return Err(format!("release does not know the part {unknown}"));
        }
        let before = self.memory()["total"].as_u64().unwrap_or(0);
        if parts.contains(&"content") {
            let change = match v.get("keys") {
                Some(keys) => json!({"dropKeys": keys}),
                None => json!({"clear": true}),
            };
            let revision = self.content.revision;
            let tracking = self.content.loaded.is_some();
            let cascade = self.payload_cascade(&change);
            self.content.apply(&change, None, None)?;
            if self.content.revision != revision || tracking {
                self.log.push_with(json!({"payload": change}), cascade)?;
            }
        }
        if parts.contains(&"changeLog") {
            self.log.clear();
        }
        if parts.contains(&"columns") {
            self.columns = None;
        }
        if parts.contains(&"sceneHeld") {
            self.scene_held = None;
        }
        if parts.contains(&"overview") {
            self.overview = Default::default();
        }
        if parts.contains(&"kept") {
            self.kept.clear();
        }
        let mut answer = self.memory();
        answer["released"] = json!(before.saturating_sub(answer["total"].as_u64().unwrap_or(0)));
        Ok(answer)
    }

    /// An operation on the session's snapshot, with the session's versions unless the request names its own (then a stale
    /// request is refused as always).
    fn edit(&mut self, v: &Value, with_scene: bool) -> Result<Value, String> {
        if v["op"].as_str() != Some("patch") {
            return self.edit_inner(v, with_scene);
        }
        // Provisional (#314): a patch carries the kept query index over instead of dropping it. A refused patch leaves the
        // snapshot as it was (and with it the index's graph); anything else the index cannot follow is dropped at the next use.
        let parsed = serde_json::from_value::<arqlet_model::GraphPatch>(v["patch"].clone());
        // A patch that only adds leaves the cache no hold of the graph, so that the snapshot's patch can edit it in place.
        let held = self
            .query_cache
            .hold(self.snapshot.as_ref(), parsed.as_ref().ok());
        // The host's revision key holds the graph by a `Weak`, which would keep a patch from editing the graph where it stands: it
        // is let go of, and held again when the graph is the same afterwards (a refused patch, one that changed nothing).
        let key = self.release_revision_key();
        let answer = match self.edit_inner(v, with_scene) {
            Ok(answer) => answer,
            Err(e) => {
                self.query_cache.restore(held, self.snapshot.as_ref());
                self.regain_revision_key(key);
                return Err(e);
            }
        };
        self.regain_revision_key(key);
        match parsed {
            Ok(patch) => {
                self.query_cache
                    .carry(held, self.snapshot.as_ref(), &patch, &self.content);
            }
            Err(_) => self.query_cache.clear(),
        }
        Ok(answer)
    }

    /// Provisional (ADR 0060, slice 4): `simulate rest`: the finish of the simulation's positions, published as the next
    /// snapshot of the session (a new layout version); the answer is the summary of an edit and the report of the finish.
    fn simulate_rest(&mut self, v: &Value, with_scene: bool) -> Result<Value, String> {
        let snapshot = self
            .snapshot
            .as_ref()
            .ok_or("The session has no view yet: import or load one first.")?;
        let (after, report) =
            match crate::simulate::rest_snapshot(&mut self.simulation, snapshot, v) {
                Ok(done) => done,
                Err(refusal) => return Ok(refusal),
            };
        self.snapshot.set(after);
        self.pending = None;
        self.columns = None;
        let mut answer = self.summary(with_scene)?;
        if let Some(map) = answer.as_object_mut() {
            map.insert("op".into(), json!("simulate"));
            map.insert("action".into(), json!("rest"));
            map.insert("rest".into(), report);
        }
        Ok(answer)
    }

    /// Provisional (#727): a `toggle` that keeps the places (`start`) or sets many containers (`containers`) on the session's view;
    /// the answer is the summary of an edit and, with `start.carry`, the report of what it did to the places.
    fn toggle_carry_op(&mut self, v: &Value, with_scene: bool) -> Result<Value, String> {
        let current = self.current()?;
        let mut v = v.clone();
        if v["expectedRevision"].is_null() {
            v["expectedRevision"] = json!(current.revision);
        }
        if v["expectedLayoutVersion"].is_null() {
            v["expectedLayoutVersion"] = json!(current.layout_version);
        }
        // As `edit_inner` (#248): the toggle works on the session's snapshot itself, not on a copy; a refusal gives it back.
        let columns = self.columns.take();
        let mut snapshot = self.snapshot.take().ok_or("The session has no view yet")?;
        let (after, report) = match crate::toggle_carry::run(&mut snapshot, &v) {
            Ok(done) => done,
            Err(e) => {
                self.snapshot = SnapSlot::from(snapshot);
                self.columns = columns;
                return Err(e);
            }
        };
        drop(snapshot);
        self.snapshot.set(after);
        self.pending = None;
        let mut answer = self.summary(with_scene)?;
        if let (Some(report), Some(map)) = (report, answer.as_object_mut()) {
            crate::toggle_carry::insert_carried(map, report);
        }
        Ok(answer)
    }

    /// Provisional (#1153): `liftRow` and `dropRow` on the session's view. They change the source graph's edges and ports,
    /// which no patch says, so the change log is cleared: a replica resyncs.
    fn row_lift_op(&mut self, v: &Value, with_scene: bool) -> Result<Value, String> {
        let current = self.current()?;
        if self.partial.is_some() {
            return Err("liftRow and dropRow do not apply to a scope session".into());
        }
        let mut v = v.clone();
        if v["expectedRevision"].is_null() {
            v["expectedRevision"] = json!(current.revision);
        }
        if v["expectedLayoutVersion"].is_null() {
            v["expectedLayoutVersion"] = json!(current.layout_version);
        }
        let (after, report) = crate::row_lift::run(current, &v)?;
        self.snapshot.set(after);
        self.log.clear();
        self.columns = None;
        self.pending = None;
        let mut answer = self.summary(with_scene)?;
        crate::row_lift::report_into(&mut answer, report);
        Ok(answer)
    }

    fn edit_inner(&mut self, v: &Value, with_scene: bool) -> Result<Value, String> {
        // A patch derives the structure of the changed graph itself (`patch_snapshot`): the earlier one is not held beside it.
        if v["op"].as_str() == Some("patch") && self.snapshot.is_some() {
            let defer = self.wants_defer(v)?;
            let bounded = self
                .snapshot
                .as_ref()
                .is_some_and(|s| s.full_graph.is_some());
            if defer || bounded || self.pending.is_some() {
                if let Some(answer) = self.patch_deferred(v, defer, with_scene)? {
                    return Ok(answer);
                }
            }
            self.release_structure_unless_patchable(true);
        }
        let current = self.current()?;
        let mut v = v.clone();
        // Read above; the request below is the plain one (a deferral that does not apply here is not an option of it).
        if let Some(map) = v.as_object_mut() {
            map.remove("layout");
        }
        if v["expectedRevision"].is_null() {
            v["expectedRevision"] = json!(current.revision);
        }
        if v["expectedLayoutVersion"].is_null() {
            v["expectedLayoutVersion"] = json!(current.layout_version);
        }
        // #248: the edit works on the session's snapshot itself, not on a copy of it beside it (a view's routes and
        // geometry, a share of the peak). The request is read against an empty snapshot first, so one that cannot be read
        // leaves the session as it is, and the snapshot is handed back when the edit is refused. Not for `add` (its snapshot
        // does not come back) and not with bus lines (the edit turns them into nodes first, which would change the
        // snapshot that is kept when the edit is refused): those work on a copy.
        let in_place = v["op"].as_str() != Some("add") && current.graph.buses.is_empty();
        if !in_place {
            let request = Request::from_value_on(&v, Box::new(current.clone()))?;
            return self.apply(handle(request), with_scene);
        }
        let mut request = Request::from_value_on(&v, Box::new(empty_snapshot()))?;
        let Some(slot) = request.snapshot_mut() else {
            return Err("Unexpected request".into());
        };
        // The columns are the drawing's as it was: let go of them while the edit builds the next one (they are made again
        // by `columns`), and keep them when the edit is refused.
        let columns = self.columns.take();
        *slot = self.snapshot.take().ok_or("The session has no view yet")?;
        let (response, kept) = crate::protocol::handle_keeping(request);
        if let Response::Error(_) = response {
            self.snapshot = kept.map_or_else(SnapSlot::default, |s| SnapSlot::from(*s));
            self.columns = columns;
        }
        self.apply(response, with_scene)
    }

    /// The key the host recorded for the content of the session's source graph (`revisionKey`), if the source graph is still
    /// the one it was recorded for.
    fn held_revision_key(&self) -> Option<&str> {
        let held = self.revision_key.as_ref()?;
        let current = self.snapshot.as_ref()?.whole_arc()?;
        (std::ptr::eq(held.graph.as_ptr(), std::sync::Arc::as_ptr(current))
            && held.nodes == current.nodes.len()
            && held.edges == current.edges.len())
        .then_some(held.key.as_str())
    }

    /// The key and the graph it was recorded for, without the `Weak` (`None` when that graph is gone: the key is stale).
    fn release_revision_key(&mut self) -> Option<HeldKey> {
        let held = self.revision_key.take()?;
        let revision = self.snapshot.as_ref()?.revision;
        (held.graph.strong_count() > 0).then(|| HeldKey {
            revision,
            key: held.key,
            address: held.graph.as_ptr() as usize,
            nodes: held.nodes,
            edges: held.edges,
        })
    }

    /// Records the key `release_revision_key` let go of again, when the session's source graph is still that very graph.
    fn regain_revision_key(&mut self, held: Option<HeldKey>) {
        let Some(held) = held else { return };
        let current = self
            .snapshot
            .as_ref()
            .filter(|s| s.revision == held.revision)
            .and_then(|s| s.whole_arc());
        if let Some(g) = current {
            if std::sync::Arc::as_ptr(g) as usize == held.address
                && g.nodes.len() == held.nodes
                && g.edges.len() == held.edges
            {
                self.revision_key = Some(RevisionKey {
                    key: held.key,
                    graph: std::sync::Arc::downgrade(g),
                    nodes: held.nodes,
                    edges: held.edges,
                });
            }
        }
    }

    /// Records `key` as the key of the content of the session's source graph as it is now.
    fn record_revision_key(&mut self, key: &str) {
        self.revision_key =
            self.snapshot
                .as_ref()
                .and_then(|s| s.whole_arc())
                .map(|g| RevisionKey {
                    key: key.to_string(),
                    graph: std::sync::Arc::downgrade(g),
                    nodes: g.nodes.len(),
                    edges: g.edges.len(),
                });
    }

    /// `revisionKey`: with `set`, records the host's key for the content of the source graph as it is; always answers the
    /// key held now (`null` when none is, or the source graph changed since it was recorded).
    fn revision_key_op(&mut self, v: &Value) -> Result<Value, String> {
        self.current()?;
        if let Some(key) = v.get("set").filter(|k| !k.is_null()) {
            let key = key.as_str().ok_or("revisionKey set must be a string")?;
            self.record_revision_key(key);
        }
        Ok(json!({"ok": true, "revisionKey": self.held_revision_key()}))
    }

    /// `diff`: compares the new revision `graph` (and the complete new `payload`, when given) with the session's source
    /// graph and content, and answers the `patch` and `payload` that lead there. With `apply: true` and an expressible
    /// difference they are applied as one `change` (logged, so a replica follows); otherwise nothing changes.
    fn diff(&mut self, v: &Value, with_scene: bool) -> Result<Value, String> {
        // Provisional (#354): no `graph`, but the `revisionKey` the host recorded for this very source graph: the revision is
        // the graph the session holds, and nothing of it is read or compared.
        if v.get("graph").is_none_or(Value::is_null) {
            let key = v.get("revisionKey").and_then(Value::as_str);
            if key.is_some() && key == self.held_revision_key() {
                return self.diff_revision(v, None, with_scene);
            }
            if key.is_some() {
                return Err(REVISION_KEY_UNKNOWN.into());
            }
        }
        let revision = crate::diff::revision_of(&v["graph"])?;
        self.diff_revision(v, Some(revision), with_scene)
    }

    /// `run` for a well-formed `diff`: its `graph` read straight into its type, the rest as a value (#277). The same
    /// answer as the general way; anything this reading refuses goes the general way, which answers the error.
    fn diff_text(&mut self, input: &str, strip_timings: bool) -> Option<Value> {
        if !input.contains("\"diff\"") || !crate::protocol::is_object_text(input) {
            return None;
        }
        let (mut rest, graph) =
            crate::protocol::split_typed::<arqlet_model::Graph>(input, "graph").ok()?;
        // One pass: the graph is read into its type with the rest; any other operation goes the general way.
        if rest.get("op").and_then(Value::as_str) != Some("diff") {
            return None;
        }
        let graph = graph?;
        if let Some(error) = self.scope_write_refusal(Some("diff")) {
            return Some(json!({"ok": false, "error": error}));
        }
        if strip_timings {
            rest.remove("timings");
        }
        let rest = Value::Object(rest);
        let with_scene = rest["scene"].as_bool() != Some(false);
        Some(
            match crate::diff::resolved_revision(graph)
                .and_then(|revision| self.diff_revision(&rest, Some(revision), with_scene))
            {
                Ok(answer) => answer,
                Err(error) => json!({"ok": false, "error": error}),
            },
        )
    }

    fn diff_revision(
        &mut self,
        v: &Value,
        revision: Option<(arqlet_model::Graph, usize)>,
        with_scene: bool,
    ) -> Result<Value, String> {
        use crate::diff;
        // The option is read (and refused when wrong) whether the revision is applied or not.
        self.wants_defer(v)?;
        // Every expectation is checked first, whatever the diff finds (also for a payload-only or an empty one).
        diff::check_expected(
            v,
            self.current()?,
            Some(self.log.sequence),
            Some(self.content.revision),
        )?;
        // Provisional (#354): the payload is compared row by row against the content (no table of the new properties).
        let wanted = v.get("payload").filter(|p| !p.is_null());
        let payload_delta = match wanted {
            Some(p) => diff::diff_payload(&self.content, p)?,
            None => None,
        };
        // `None`: the revision is the source graph itself (a `revisionKey` that matches).
        let (graph_diff, omitted) = match revision {
            Some((new, omitted)) => (diff::compare(self.current()?, &new, omitted), omitted),
            None => {
                let snapshot = self.current()?;
                (
                    diff::compare_same(snapshot),
                    snapshot.omitted_unresolved_edges,
                )
            }
        };
        // Provisional (#354): the revision's key, recorded when the session's source graph is the revision's.
        let revision_key = v.get("revisionKey").and_then(Value::as_str);
        if let Some(key) = revision_key {
            if graph_diff.expressible() && graph_diff.patch.is_empty() {
                self.record_revision_key(key);
            }
        }
        let payload = payload_delta;
        let mut answer = json!({"ok": true, "patch": graph_diff.patch, "omittedUnresolvedEdges": omitted,
            "applied": false});
        if let Some(payload) = &payload {
            answer["payload"] = payload.clone();
        }
        diff::merge(&mut answer, diff::describe(&graph_diff, payload.as_ref()));
        if v.get("apply").and_then(Value::as_bool) != Some(true) || !graph_diff.expressible() {
            return Ok(answer);
        }
        let mut group = json!({});
        if let Some(layout) = v.get("layout") {
            group["layout"] = layout.clone();
        }
        if !graph_diff.patch.is_empty() {
            group["patch"] = answer["patch"].clone();
        }
        // Provisional (#278): a complete `payload` makes the content complete, so a session that loads on demand stops
        // tracking with it, whether the payload differs or not (what it had loaded is part of what the payload says).
        let completes = wanted.is_some() && self.content.loaded.is_some();
        let nothing = graph_diff.patch.is_empty() && payload.is_none();
        if let Some(payload) = payload {
            group["payload"] = payload;
        }
        if completes {
            if nothing {
                // No change to apply, but the mode ends, and the log says so for a replica.
                let none = json!({"loaded": {"complete": true}});
                let applied = self.content.apply(&none, None, None)?;
                let sequence = self.log.push(json!({"payload": none}))?;
                // `applied` stays false (no patch, no new revision), but the session did change: `changed` and the new
                // numbers say so, so that a host that journals what it applied (#250) does not miss it.
                answer["changed"] = json!(true);
                answer["sequence"] = json!(sequence);
                answer["contentRevision"] = applied["contentRevision"].clone();
                return Ok(answer);
            }
            if group.get("payload").is_none() {
                group["payload"] = json!({});
            }
            group["payload"]["loaded"] = json!({"complete": true});
        }
        // Nothing to change: no group, no new revision (the expectations were checked above).
        if nothing {
            return Ok(answer);
        }
        let mut applied = self.change(&group, with_scene)?;
        applied["applied"] = json!(true);
        if let Some(key) = revision_key {
            if !graph_diff.patch.is_empty() {
                self.record_revision_key(key);
            }
        }
        diff::merge(&mut answer, applied);
        Ok(answer)
    }

    /// Provisional (ADR 0039, step 1): `queryWrite`. The query is run on the revision the session holds (all its reads see the
    /// state before the query) and answers the `change` it describes with its counters and the token it was read at
    /// (`sequence`, the change log's). Without `apply: true` that is all: nothing changes. With `apply: true` the change is
    /// applied by `change` in the same exclusive call (one revision, one log group, all or nothing). `expectedSequence`,
    /// `expectedRevision`, `expectedLayoutVersion` and `expectedContentRevision` are checked first, for both.
    fn query_write(&mut self, v: &Value, with_scene: bool) -> Result<Value, String> {
        let apply = match v.get("apply") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err("queryWrite apply must be true or false".into()),
        };
        if v.get("view").is_some_and(|x| !x.is_null()) {
            return Err("queryWrite has no `view`: it answers a change, not rows".into());
        }
        let wants_defer = self.wants_defer(v)?;
        // The id tables of the whole graph judge the change against the model without a copy of it (ADR 0041 step e). Only
        // for a bounded session: the tables hold their graph weakly, and a weak reference keeps an unbounded session's
        // patch from editing its graph in place (`fast::in_place`).
        let tables = self.whole_trusted()
            && self
                .snapshot
                .as_ref()
                .is_some_and(|s| s.full_graph.is_some());
        if tables {
            self.refresh_graph_ids();
        }
        let snapshot = self
            .snapshot
            .as_ref()
            .ok_or("The session has no view yet: import or load one first.")?;
        let sequence = self.log.sequence;
        crate::diff::check_expected(v, snapshot, Some(sequence), Some(self.content.revision))?;
        // The ids a query leaves unnamed are a function of what the session read (ADR 0039, section 3).
        let mut request = v.clone();
        if request.get("idPrefix").is_none_or(Value::is_null) {
            request["idPrefix"] = json!(format!("w{sequence}"));
        }
        let mut answer = crate::query::write_cached(
            snapshot,
            Some(&self.content),
            &mut self.query_cache,
            &request,
            self.graph_ids.as_ref().filter(|_| tables),
        )?;
        if answer["ok"] != json!(true) {
            return Ok(answer);
        }
        let (revision, layout_version, content_revision) = (
            snapshot.revision,
            snapshot.layout_version,
            self.content.revision,
        );
        let change = answer["change"].clone();
        let empty = change.as_object().is_none_or(|c| c.is_empty());
        if !apply || empty {
            answer["applied"] = json!(false);
            answer["revision"] = json!(revision);
            answer["layoutVersion"] = json!(layout_version);
            answer["contentRevision"] = json!(content_revision);
            answer["sequence"] = json!(sequence);
            return Ok(answer);
        }
        let mut group = json!({"expectedSequence": sequence});
        for part in ["patch", "payload"] {
            if let Some(p) = change.get(part) {
                group[part] = p.clone();
            }
        }
        if wants_defer {
            group["layout"] = json!("defer");
        }
        let applied = self.change(&group, with_scene)?;
        answer["applied"] = json!(true);
        if let (Some(map), Value::Object(done)) = (answer.as_object_mut(), applied) {
            for (key, value) in done {
                if key != "ok" {
                    map.insert(key, value);
                }
            }
        }
        Ok(answer)
    }

    /// Provisional (#493): the batch writer; see `crate::batch` for the requests and the net change.
    fn batch_op(&mut self, v: &Value, with_scene: bool) -> Result<Value, String> {
        use crate::batch::{bulk_payload, Batch, Ctx};
        match v["action"].as_str() {
            Some("begin") => {
                if self.batch.is_some() {
                    return Err("A batch is already open".into());
                }
                let revision = self.current()?.revision;
                if let Some(expected) = v.get("expectedRevision").filter(|x| !x.is_null()) {
                    if expected.as_u64() != Some(revision) {
                        return Err("Stale edit revision".into());
                    }
                }
                self.refresh_graph_ids();
                if self.graph_ids.is_none() {
                    return Err("A batch needs a session with a shared source graph".into());
                }
                let limit = crate::batch::Limit::from_request(v)?;
                let content = self.content.revision;
                self.batch = Some(Batch::new(revision, content).with_limit(limit));
                let mut answer = json!({"ok": true, "batch": {"open": true, "startRevision": revision, "startContentRevision": content}});
                if let Some(w) = limit.writes {
                    answer["batch"]["maxWrites"] = json!(w);
                }
                if let Some(b) = limit.bytes {
                    answer["batch"]["maxBytes"] = json!(b);
                }
                Ok(answer)
            }
            Some("write") => {
                let mut batch = self.batch.take().ok_or("No batch is open")?;
                self.refresh_graph_ids();
                let result = match (self.snapshot.as_ref(), self.graph_ids.as_ref()) {
                    (Some(s), Some(ids)) => batch.write(
                        &Ctx {
                            graph: s.whole_graph(),
                            ids,
                            content: &self.content,
                        },
                        v,
                    ),
                    _ => Err("The session has no shared source graph".into()),
                };
                if self.max_bytes.is_some() && result.as_ref().is_ok_and(|a| a["ok"] == true) {
                    batch.bytes += crate::cap::write_model(v);
                }
                self.batch = Some(batch);
                result
            }
            Some("abort") => {
                let batch = self.batch.take().ok_or("No batch is open")?;
                Ok(
                    json!({"ok": true, "batch": {"aborted": true, "writes": batch.writes, "startRevision": batch.start_revision}}),
                )
            }
            Some("commit") => {
                let batch = self.batch.take().ok_or("No batch is open")?;
                let (revision, content_revision) =
                    (self.current()?.revision, self.content.revision);
                if revision != batch.start_revision
                    || content_revision != batch.start_content_revision
                {
                    let message = format!(
                        "Stale batch: begun at revision {} (content {}), the session is at revision {} (content {})",
                        batch.start_revision, batch.start_content_revision, revision, content_revision
                    );
                    self.batch = Some(batch);
                    return Err(message);
                }
                let clock0 = arqlet_model::clock::now();
                self.refresh_graph_ids();
                let net = match (self.snapshot.as_ref(), self.graph_ids.as_ref()) {
                    (Some(s), Some(ids)) => batch.net(&Ctx {
                        graph: s.whole_graph(),
                        ids,
                        content: &self.content,
                    }),
                    _ => {
                        self.batch = Some(batch);
                        return Err("The session has no shared source graph".into());
                    }
                };
                if net.is_empty {
                    let mut answer = self.summary(with_scene)?;
                    answer["batch"] = json!({"committed": true, "empty": true, "startRevision": batch.start_revision,
                        "revision": revision, "writes": batch.writes, "net": {"counts": net.counts}});
                    return Ok(answer);
                }
                let mut request = json!({"op": "change", "expectedRevision": revision});
                if !net.patch.as_object().is_none_or(|o| o.is_empty()) {
                    request["patch"] = net.patch.clone();
                }
                let mut payload = serde_json::Map::new();
                for (key, part) in [("set", &net.set), ("unset", &net.unset)] {
                    if part.as_object().is_some_and(|o| !o.is_empty()) {
                        payload.insert(key.into(), part.clone());
                    }
                }
                if !payload.is_empty() {
                    request["payload"] = Value::Object(payload);
                }
                if let Some(layout) = v.get("layout") {
                    request["layout"] = layout.clone();
                }
                let clock1 = arqlet_model::clock::now();
                match self.change(&request, with_scene) {
                    Ok(mut answer) => {
                        let now = self.snapshot.as_ref().map_or(revision, |s| s.revision);
                        answer["batch"] = json!({"committed": true, "startRevision": batch.start_revision, "revision": now,
                            "writes": batch.writes,
                            "net": {"patch": net.patch, "payload": net.payload, "counts": net.counts}});
                        // On request (`journal: true`, #497): the `change` this commit applied, so that a host can journal the
                        // commit as one replayable entry (`net.payload` is the merge form, not the `set`/`unset` a change takes).
                        if v.get("journal").and_then(Value::as_bool) == Some(true) {
                            answer["batch"]["replay"] = request.clone();
                        }
                        // Provisional (phase timings): the net change and the change, in the top-level `timings` of a request with
                        // `timings: true` (`batchNet`, `batchChange`); wall clock, so not part of the deterministic answer.
                        if let (Some(a), Some(b), Some(c)) =
                            (clock0, clock1, arqlet_model::clock::now())
                        {
                            arqlet_model::clock::add(arqlet_model::clock::Phases {
                                batch_net: b - a,
                                batch_change: c - b,
                                ..Default::default()
                            });
                        }
                        // Provisional (#590): kept for a capped session, in case the commit is undone for the cap.
                        if self.max_bytes.is_some() {
                            self.spent_batch = Some(batch);
                        }
                        Ok(answer)
                    }
                    Err(error) => {
                        self.batch = Some(batch);
                        Err(error)
                    }
                }
            }
            // The bulk property patch: merge patches for many entities as one content change, no layout, no structure.
            Some("properties") => {
                if self.batch.is_some() {
                    return Err("A batch is open: put the properties in batch write".into());
                }
                let merge = v
                    .get("merge")
                    .ok_or("properties needs `merge`: {nodes: {id: patch}, edges: {id: patch}}")?;
                let (payload, entities) = bulk_payload(&self.content, merge)?;
                let Some(payload) = payload else {
                    return Ok(
                        json!({"ok": true, "contentRevision": self.content.revision, "entities": entities, "changed": false}),
                    );
                };
                let (mut answer, log) = self.payload_apply(&payload)?;
                if log {
                    answer["sequence"] = json!(self.log.push(json!({"payload": payload}))?);
                }
                answer["entities"] = json!(entities);
                answer["changed"] = json!(log);
                Ok(answer)
            }
            _ => Err("batch needs an action: begin, write, commit, abort or properties".into()),
        }
    }

    /// `change`: a `patch` and a `payload` applied as one group (`expectedSequence` refuses a stale one). If either part
    /// is refused, the snapshot and the content stay as they were.
    fn change(&mut self, v: &Value, with_scene: bool) -> Result<Value, String> {
        if let Some(expected) = v.get("expectedSequence").and_then(Value::as_u64) {
            if expected != self.log.sequence {
                return Err(format!(
                    "Stale change: expected sequence {expected}, the log is at {}",
                    self.log.sequence
                ));
            }
        }
        let has_patch = v.get("patch").is_some_and(|p| !p.is_null());
        let has_payload = ["set", "unset", "clear", "dropKeys", "loaded", "evict"]
            .iter()
            .any(|k| v.get("payload").and_then(|p| p.get(k)).is_some());
        if !has_patch && !has_payload {
            return Err("A change needs a patch, a payload or both".into());
        }
        let defer = self.wants_defer(v)?;
        let mut cascade = if has_patch {
            self.removal_cascade(&v["patch"])
        } else {
            Default::default()
        };
        if has_payload {
            let taken = self.payload_cascade(&v["payload"]);
            cascade.unknown = cascade.unknown.or(taken.unknown);
            cascade.content_nodes = taken.content_nodes;
            cascade.content_edges = taken.content_edges;
        }
        // A structure a deferred write could edit in place (#1220) is kept until it is tried (`patch_deferred`).
        if has_patch
            && !(defer
                && self.in_place_deferred_applies()
                && self.snapshot.as_ref().is_some_and(crate::patch::editable))
        {
            self.release_structure_unless_patchable(true);
        }
        // A patch that defers its layout changes the source graph, the structure and the revision only: those are put back
        // when the payload is refused, without a copy of the whole snapshot (#294).
        // ADR 0041 step e: the patch of a bounded view is taken back by `patch_deferred` itself when its layout is refused (its stash
        // and the undo log of the edit it made in place), a deferred one builds no scene, and nothing after the patch can be refused
        // when the payload passes `Content::refusal` and the log has room: nothing is copied to be put back (a copy held beside the
        // snapshot would hold the whole graph, which keeps the patch from editing it where it stands). A request that asks for a
        // scene of the immediate layout, or whose payload can be refused, keeps the copy.
        // (A deferred patch that changes no geometry and finds nothing pending is not staged by `patch_deferred`: the plain path
        // builds the scene after the edit, and that can fail, so it asks for the copy.)
        let stages_deferred = defer
            && self.snapshot.as_ref().is_some_and(|s| {
                serde_json::from_value::<arqlet_model::GraphPatch>(v["patch"].clone())
                    .is_ok_and(|p| self.pending.is_some() || !crate::patch::needs_no_layout(s, &p))
            });
        // #528: the same holds for a deferred patch that edits the source graph and structure of an unbounded session in place
        // (`in_place_deferred_applies`): a stash would hold them and keep it off that path, and a refused patch leaves the session
        // as it was (the copying path judges before it changes anything).
        let bounded_bare = has_patch
            && self.log.sequence < u64::MAX
            && self.snapshot.as_ref().is_some_and(|s| {
                s.full_graph.is_some() || (defer && self.in_place_deferred_applies())
            })
            && (!with_scene || stages_deferred)
            && (!has_payload || self.content.refusal(&v["payload"]).is_ok());
        let light = !bounded_bare
            && defer
            && has_patch
            && self.snapshot.as_ref().is_some_and(|s| {
                serde_json::from_value::<arqlet_model::GraphPatch>(v["patch"].clone())
                    .is_ok_and(|p| self.pending.is_some() || !crate::patch::needs_no_layout(s, &p))
            });
        let stash = if light { self.stash() } else { None };
        // ADR 0041, step b: rolling back is "do not publish", so nothing is copied to be put back when nothing can be refused after
        // the session changed. A patch that is refused leaves the snapshot as it was (its own undo, or the snapshot handed back
        // by `edit_inner`), unless it defers or the view is bounded (those paths stage first and are put back as before); a
        // payload that `Content::refusal` lets pass is not refused after the patch; the log's sequence has room. The copy the
        // rollback held raised the counts of the source graph and the structure, which kept the patch off the in-place path
        // (#487); a payload alone applies to the content all or nothing. The other cases keep the copy.
        // A scene is built after the edit, and can fail (as can any step after the session changed): a change that asks for one keeps
        // the copy. Hosts that write at scale ask for `scene: false`.
        let bare = bounded_bare
            || !light
                && self.log.sequence < u64::MAX
                && (!has_patch
                    || (!defer
                        && !with_scene
                        && self.pending.is_none()
                        && self
                            .snapshot
                            .as_ref()
                            .is_some_and(|s| s.full_graph.is_none())
                        && (!has_payload || self.content.refusal(&v["payload"]).is_ok())));
        let (snapshot, columns, pending, content) =
            crate::patch::phases::time("change.rollback", || {
                if bare {
                    (SnapSlot::default(), None, None, None)
                } else if light {
                    (SnapSlot::default(), None, None, Some(self.content.clone()))
                } else {
                    (
                        self.snapshot.clone(),
                        self.columns.clone(),
                        self.pending.clone(),
                        Some(self.content.clone()),
                    )
                }
            });
        let result = (|| -> Result<Value, String> {
            let mut answer = if has_patch {
                let mut request = json!({"op": "patch", "patch": v["patch"].clone()});
                for key in ["expectedRevision", "expectedLayoutVersion"] {
                    if let Some(x) = v.get(key) {
                        request[key] = x.clone();
                    }
                }
                request["layout"] = json!(if defer { "defer" } else { "now" });
                let answer = self.edit(&request, with_scene)?;
                self.structure_changed(&v["patch"]);
                answer
            } else {
                self.summary(with_scene)?
            };
            if has_payload {
                self.refresh_graph_ids();
                let graph = self.snapshot.as_ref().map(|s| s.whole_ref());
                let content = self
                    .content
                    .apply(&v["payload"], graph, self.graph_ids.as_ref())?;
                answer["contentRevision"] = content["contentRevision"].clone();
            }
            Ok(answer)
        })();
        match result {
            Ok(mut answer) => {
                let mut group = json!({});
                if has_patch {
                    group["patch"] = v["patch"].clone();
                }
                if has_payload {
                    group["payload"] = payload_part(&v["payload"]);
                }
                answer["sequence"] = json!(self.log.push_with(group, cascade)?);
                Ok(answer)
            }
            Err(error) => {
                match stash {
                    Some(stash) => self.unstash(stash),
                    None if !bare => {
                        self.snapshot = snapshot;
                        self.columns = columns;
                        self.pending = pending;
                    }
                    None => {}
                }
                if let Some(content) = content {
                    self.content = content;
                }
                Err(error)
            }
        }
    }

    /// The answer of `content` for the whole session (`marks`: with the counter of `keep`'s marks, as `nextMark`).
    fn content_answer(&self, marks: bool) -> Value {
        let mut answer = json!({"ok": true, "contentRevision": self.content.revision,
            "sequence": self.log.sequence, "nodes": self.content.side(true), "edges": self.content.side(false)});
        // Provisional (#278): only a session that loads on demand has marks to hand over.
        if let Some(loaded) = &self.content.loaded {
            answer["loaded"] = loaded.to_json();
        }
        // Provisional (#250): `marks: true` adds the counter of `keep`'s marks, which `load` takes as `nextMark`.
        if marks {
            answer["nextMark"] = json!(self.next_mark);
        }
        answer
    }

    /// `export`: the whole snapshot. With `omitSource` (provisional, #250) the source graph is left out and its digest
    /// (`sourceDigest`) is given, when the host says it holds that graph: without `haveDigest` it is trusted, with it the
    /// snapshot is lean only if the digest matches (`lean: true`), otherwise whole. A view of a bounded import (`sourceBounded`:
    /// the source graph is the selection, and `fullGraph` the whole graph, #349) is always whole, `fullGraph` included: the
    /// host cannot hold what the selection kept, and a lean snapshot of it would need a second digest and a second graph.
    ///
    /// Provisional (#827): `layout: "pending"` leaves a pending first layout pending: the snapshot holds the source graph, the
    /// options, the revisions and the view limit but no drawing (`pendingLimit`), `load` makes a session whose layout is pending
    /// again, and the answer says `layoutPending: true`. Any other pending layout (patches recorded since a drawing, or since the
    /// first layout was pending) is made first, as without it. Not with `omitSource`.
    fn export(&mut self, v: &Value) -> Result<Value, String> {
        let mut laid = false;
        if v.get("layout").is_some() && v["layout"].as_str() != Some("pending") {
            return Err("export layout must be \"pending\"".into());
        }
        if v["layout"].as_str() == Some("pending") {
            if v["omitSource"].as_bool() == Some(true) {
                return Err(
                    "export with layout pending holds the source graph: not with omitSource".into(),
                );
            }
            laid = self.pending.is_some() && !self.keeps_first_layout_pending();
            if laid {
                self.lay_out_pending()?;
            }
        }
        let (mut answer, record) = self.export_parts(v)?;
        match record {
            Some(Record::Bytes(bytes)) => self.framed.out = Some(bytes),
            Some(Record::Stream(writer)) => self.framed.writer = Some(writer),
            None => {}
        }
        // A layout made here is said, as for the reads that make one (`answer`).
        if let (true, Some(map), Ok(s)) = (laid, answer.as_object_mut(), self.current()) {
            map.insert("laidOut".into(), json!(true));
            map.insert(
                "layoutState".into(),
                json!({"revision": s.revision, "layoutVersion": s.layout_version, "collapsedIds": s.collapsed_ids}),
            );
        }
        Ok(answer)
    }

    /// Provisional (#910): `{op: "lensState", lens?}`: `{ok, lenses, overviews}` of the record the session was loaded from (the
    /// definitions as they were stored, the overviews as the counts of their places); with `lens`, `start`: the places of that
    /// lens as `start` takes them. A session loaded from a record without them, or from none, answers empty.
    fn lens_state_answer(&self, v: &Value) -> Value {
        let (lenses, overviews) = (self.record_lens.0.as_deref(), &self.record_lens.1);
        let mut answer = json!({"ok": true});
        if let Some(lens) = v.get("lens").and_then(Value::as_str) {
            return match crate::lens_state::start_text(overviews, lens)
                .and_then(|t| serde_json::from_str::<Value>(&t).map_err(|e| e.to_string()))
            {
                Ok(start) => json!({"ok": true, "lens": lens, "start": start}),
                Err(error) => json!({"ok": false, "error": error}),
            };
        }
        let state = crate::lens_state::summary(lenses, overviews);
        answer["overviews"] = state["overviews"].clone();
        answer["lenses"] = match lenses.and_then(|t| serde_json::from_slice::<Value>(t).ok()) {
            Some(map) => map,
            None => json!({}),
        };
        answer
    }

    /// Provisional (#600): whether `v` is the `export` of the graph file of a compact session: written from the columns, so the
    /// layout the session may still owe is not made for it.
    fn writes_graph_file_of_compact(&self, v: &Value) -> bool {
        v["op"].as_str() == Some("export")
            && v["format"].as_str() == Some("binary")
            && v["graph"].as_bool() == Some(true)
            && self.partial.is_none()
            && self.holds_compact()
            // A delta (writes since the import) changes the graph: the columns of the base alone would write the old one.
            && self
                .snapshot
                .as_ref()
                .is_some_and(|s| s.compact_delta.is_none())
    }

    /// Whether the session's pending layout is the first one with nothing recorded since (what `export` with `layout: "pending"`
    /// can leave pending).
    fn keeps_first_layout_pending(&self) -> bool {
        self.partial.is_none()
            && self
                .pending
                .as_ref()
                .is_some_and(|p| p.initial.is_some() && p.patches == 0)
    }

    /// `export` without touching the session: the answer, and the snapshot file when `format` is `binary` (provisional, ADR 0046
    /// stage 1: the snapshot as a file, which goes beside the answer; `content: true` adds the session's content, `PAYL`, the
    /// answer of `content` with the marks). The decisions of `omitSource` are the same for both forms.
    fn export_parts(&self, v: &Value) -> Result<(Value, Option<Record>), String> {
        let binary = v["format"].as_str() == Some("binary");
        if binary && !self.framed.active {
            return Err(
                "export with format binary answers bytes: make a framed call (run_framed, lw_session_run_framed, sessionRunFramed)"
                    .into(),
            );
        }
        let graph_file = v["graph"].as_bool() == Some(true) || v["graph"].is_object();
        if v.get("graph").is_some() && !graph_file {
            return Err(
                "export `graph` must be an object (a graph to write as it is) or true (the session's source graph)"
                    .into(),
            );
        }
        if !binary && graph_file {
            return Err("export with `graph` writes the graph file: it needs format binary".into());
        }
        match v.get("lookup") {
            None => {}
            Some(Value::Bool(false)) => {}
            Some(Value::Bool(_)) if graph_file => {}
            Some(Value::Bool(_)) => {
                return Err(
                    "export `lookup` adds the id index to a graph file: it needs `graph`".into(),
                )
            }
            Some(_) => return Err("export `lookup` must be true or false".into()),
        }
        if let (true, Some(given)) = (graph_file, v["graph"].as_object()) {
            // Provisional (ADR 0046, stage 2): `graph` as an object is a graph to write as it is (what an adapter or a host tool
            // converts from JSON, unresolved edges included); the session is not read.
            let graph: arqlet_model::Graph =
                serde_json::from_value(Value::Object(given.clone())).map_err(|e| e.to_string())?;
            return Ok(graph_file_answer(
                v,
                arqlet_model::binary::encode_graph(&graph),
            ));
        }
        if !binary && v.get("format").is_some_and(|f| f.as_str() != Some("json")) {
            return Err("export format must be \"json\" or \"binary\"".into());
        }
        // Provisional (#600): the graph file of a compact session is written from the columns, without the layout the session
        // may still owe (the first view is not made for it).
        if v["graph"].as_bool() == Some(true) && self.partial.is_none() {
            if let Some(compact) = self
                .snapshot
                .as_ref()
                .filter(|s| s.compact_delta.is_none())
                .and_then(|s| s.compact_whole.as_deref())
            {
                return Ok(graph_file_answer(
                    v,
                    arqlet_model::binary::encode_compact_graph(compact),
                ));
            }
        }
        // A scoped session hands its scope out inside the snapshot, so that a replica restored from it knows it is partial.
        let stamped;
        let leaves_pending =
            v["layout"].as_str() == Some("pending") && self.keeps_first_layout_pending();
        let mut snapshot = match &self.partial {
            None if leaves_pending => {
                // The drawing is the placeholder's: not written. A bounded view's selection is rebuilt from the whole graph.
                let mut copy = self.current()?.clone();
                copy.graph = copy.graph.shell();
                if copy.full_graph.is_some() {
                    copy.source_graph = None;
                }
                copy.pending_limit = self
                    .pending
                    .as_ref()
                    .and_then(|p| p.initial.as_ref())
                    .map(|i| i.limit);
                stamped = copy;
                &stamped
            }
            Some(partial) => {
                let mut copy = self.current()?.clone();
                copy.partial = Some(partial.clone());
                stamped = copy;
                &stamped
            }
            None => self.current()?,
        };
        if v["graph"].as_bool() == Some(true) {
            // A scope session's source graph is the subset it holds: never written as if it were the graph.
            if self.partial.is_some() {
                return Ok((
                    json!({"ok": false, "error": "partialSession",
                        "reason": "a partial (scope) session holds a subset of the graph: export `graph` as an object, or the snapshot"}),
                    None,
                ));
            }
            // Provisional (ADR 0046, stage 2): the source graph the session holds (the whole import of a bounded view; the
            // unresolved edges that the import left out are not in it, `omittedUnresolvedEdges` counts them), as a graph file
            // (kind 1). `omitSource` and `content` do not apply to it.
            let written = match snapshot.whole_ref() {
                arqlet_model::GraphRef::Flat(g) => arqlet_model::binary::encode_graph(g),
                arqlet_model::GraphRef::Chunked(g) => arqlet_model::binary::encode_source_graph(g),
            };
            return Ok(graph_file_answer(v, written));
        }
        // What the answer says besides the snapshot: `lean` and the digest of the source graph (`omitSource`, provisional, #250).
        // Without `haveDigest` the host is trusted to hold the graph, with it the snapshot is lean only if the digest matches. A
        // view of a bounded import (`sourceBounded`: the source graph is the selection, and `fullGraph` the whole graph, #349) is
        // always whole, `fullGraph` included: the host cannot hold what the selection kept.
        let mut extra: Option<(bool, Option<String>)> = None;
        let lean_snapshot;
        if v["omitSource"].as_bool() == Some(true) {
            extra = Some((false, None));
            if let Some(source) = snapshot.source_graph.as_deref() {
                let digest = crate::find::whole_source_digest(snapshot, source);
                let held = match v.get("haveDigest").and_then(Value::as_str) {
                    Some(have) => have == digest,
                    None => true,
                };
                if !held || snapshot.source_bounded.is_some() {
                    extra = Some((false, Some(digest)));
                } else {
                    // The shared source graph and structure are not copied; the rest of the snapshot is the view's size.
                    let mut lean = snapshot.clone();
                    lean.source_graph = None;
                    lean.source_digest = Some(digest.clone());
                    lean_snapshot = lean;
                    snapshot = &lean_snapshot;
                    extra = Some((true, Some(digest)));
                }
            }
        }
        let mut answer = json!({"ok": true});
        if leaves_pending {
            answer["layoutPending"] = json!(true);
            // What `digest` answers, from the graph the placeholder holds (no layout is made for it).
            answer["digest"] = crate::find::digest_on(self.current()?)["digest"].clone();
        }
        if let Some((lean, digest)) = extra {
            answer["lean"] = json!(lean);
            if let Some(digest) = digest {
                answer["sourceDigest"] = json!(digest);
            }
        }
        if !binary {
            if ["lenses", "overviews"]
                .iter()
                .any(|k| v.get(*k).is_some_and(|x| !x.is_null()))
            {
                return Err("export with `lenses` or `overviews` writes the record's lens state: it needs format binary".into());
            }
            answer["snapshot"] = serde_json::to_value(snapshot).map_err(|e| e.to_string())?;
            return Ok((answer, None));
        }
        let content = (v["content"].as_bool() == Some(true))
            .then(|| self.content_answer(true).to_string().into_bytes());
        let mut lens = crate::lens_state::from_request(v)?;
        // Provisional (#838): the session's own lookup index, when it describes the state that is written.
        lens.lookup = self
            .lookups
            .fresh_own(self.lookup_stamp())
            .map(|(_, index)| index.clone());
        if self.framed.stream {
            return Ok(
                match arqlet_model::binary::RecordWriter::with_lens(snapshot.clone(), content, lens)
                {
                    Ok(writer) => {
                        answer["bytes"] = json!(true);
                        answer["size"] = json!(writer.size());
                        (answer, Some(Record::Stream(writer)))
                    }
                    Err(e) => (crate::binary::refusal(&e), None),
                },
            );
        }
        match arqlet_model::binary::encode_snapshot_with(snapshot, content.as_deref(), lens) {
            Ok(bytes) => {
                answer["bytes"] = json!(true);
                Ok((answer, Some(Record::Bytes(bytes))))
            }
            Err(e) => Ok((crate::binary::refusal(&e), None)),
        }
    }

    /// Provisional (ADR 0049 addendum, #726): the operation `lens` of a session. Without `toggle` it draws the lens over the
    /// session's graph (a view that is the same as before in structure keeps its places, its collapsed groups and its version;
    /// otherwise the lens view is laid out again and its `lensVersion` advances); with `toggle` it collapses or expands a group of
    /// the open view. `revision`, `lensVersion` and `layoutVersion` name what the host saw: another value is refused naming both.
    fn lens_op(&mut self, v: &Value) -> Result<Value, String> {
        if let Some(close) = v.get("close").filter(|c| !c.is_null()) {
            if let Some(key) = ["view", "lens", "toggle", "containers", "retain"]
                .iter()
                .find(|k| v.get(**k).is_some_and(|x| !x.is_null()))
            {
                return Err(format!(
                    "A lens request with close names no {key}: close a view alone, then ask for the lens"
                ));
            }
            return self.lens_close(close);
        }
        let name = match v.get("view").filter(|n| !n.is_null()) {
            None => return self.lens_op_retaining(v, None),
            Some(Value::String(n)) if !n.is_empty() => n.clone(),
            Some(_) => return Err("The lens view name (view) must be a non-empty text".into()),
        };
        // A named view is the same operation on its own slot: the unnamed slot holds it while the request runs.
        let mut slot = self.lens_views.remove(&name);
        if slot.is_none() && crate::lens_render::collapse_of(v)?.is_some() {
            return Err(format!(
                "No lens view named {name} is open: ask for the lens with view {name} before a toggle"
            ));
        }
        std::mem::swap(&mut self.lens_view, &mut slot);
        let result = self.lens_op_retaining(v, slot.as_ref());
        std::mem::swap(&mut self.lens_view, &mut slot);
        if let Some(view) = slot {
            self.lens_views.insert(name.clone(), view);
        }
        let mut answer = result?;
        if let Some(map) = answer.as_object_mut() {
            map.insert("view".into(), json!(name));
        }
        Ok(answer)
    }

    /// Provisional (ADR 0055 L3): `{op: "lens", close: name}` closes a named lens view (`close: true` the unnamed one) and releases
    /// the members no other view needs. Answers what was released and kept, and the union that is left.
    fn lens_close(&mut self, close: &Value) -> Result<Value, String> {
        let before = self.lens_union_counts().len();
        let name = match close {
            Value::Bool(true) => {
                self.lens_view
                    .take()
                    .ok_or("No unnamed lens view is open")?;
                Value::Null
            }
            Value::String(n) if !n.is_empty() => {
                self.lens_views
                    .remove(n)
                    .ok_or_else(|| format!("No lens view named {n} is open"))?;
                json!(n)
            }
            _ => {
                return Err("close is the name of a lens view, or true for the unnamed one".into())
            }
        };
        let after = self.lens_union_counts().len();
        // Released: what the closed view held and no view holds now; kept: what another view still needs.
        let released = before - after;
        Ok(
            json!({"ok": true, "closed": name, "released": released, "kept": after, "union": self.lens_union()?}),
        )
    }

    /// The reference count of every member the open lens views need: how many views hold it. A view holds the members it recorded when
    /// it was drawn (ADR 0055 L3); a write that came after changes none of them (re-deriving the views is L4).
    fn lens_union_counts(&self) -> std::collections::BTreeMap<&str, u32> {
        let mut counts: std::collections::BTreeMap<&str, u32> = std::collections::BTreeMap::new();
        for view in self.lens_view.iter().chain(self.lens_views.values()) {
            for id in view.members.iter().flat_map(|m| m.iter()) {
                *counts.entry(id.as_str()).or_insert(0) += 1;
            }
        }
        counts
    }

    /// Provisional (ADR 0055 L3): the union of the members of the open lens views, each once: the views, their members, the members
    /// by the number of views that need them, and the bytes of the members (the portable model of `cap`: a node, and an edge that
    /// joins two members of one view) held once against the bytes the views would hold apart. Counts come from the members the views
    /// recorded; the bytes are read from the source as it is now, so a member a write removed has no bytes. A view drawn at another
    /// revision than the source's says `behind` and its `sourceRevision`.
    fn lens_union(&self) -> Result<Value, String> {
        let current = self.current()?;
        let graph = current.whole_graph();
        let views: Vec<(Option<&str>, &crate::lens_render::LensView)> = self
            .lens_view
            .iter()
            .map(|view| (None, view))
            .chain(
                self.lens_views
                    .iter()
                    .map(|(n, view)| (Some(n.as_str()), view)),
            )
            .collect();
        let sets: Vec<std::collections::BTreeSet<&str>> = views
            .iter()
            .map(|(_, view)| {
                view.members
                    .iter()
                    .flat_map(|m| m.iter())
                    .map(String::as_str)
                    .collect()
            })
            .collect();
        let held_by = |id: &str| -> Vec<usize> {
            (0..sets.len()).filter(|i| sets[*i].contains(id)).collect()
        };
        let mut per_view: Vec<(u64, u64)> = sets.iter().map(|s| (s.len() as u64, 0)).collect();
        let mut counts: std::collections::BTreeMap<u32, u64> = std::collections::BTreeMap::new();
        let (mut refs, mut once, mut apart) = (0u64, 0u64, 0u64);
        let members = self.lens_union_counts();
        for c in members.values() {
            refs += u64::from(*c);
            *counts.entry(*c).or_insert(0) += 1;
        }
        for node in &graph.nodes {
            let held = held_by(&node.id);
            if held.is_empty() {
                continue;
            }
            let bytes = crate::scope::evict::node_bytes(node);
            once += bytes;
            apart += bytes * held.len() as u64;
            for i in held {
                per_view[i].1 += bytes;
            }
        }
        for edge in &graph.edges {
            let Some(target) = edge.target.as_deref() else {
                continue;
            };
            let held: Vec<usize> = (0..sets.len())
                .filter(|i| sets[*i].contains(edge.source.as_str()) && sets[*i].contains(target))
                .collect();
            if held.is_empty() {
                continue;
            }
            let bytes = crate::scope::evict::edge_bytes(edge);
            once += bytes;
            apart += bytes * held.len() as u64;
            for i in held {
                per_view[i].1 += bytes;
            }
        }
        let shared: u64 = counts
            .iter()
            .filter(|(c, _)| **c >= 2)
            .map(|(_, n)| n)
            .sum();
        Ok(json!({
            "views": views.len(),
            "members": members.len(),
            "memberRefs": refs,
            "shared": shared,
            "counts": counts.iter().map(|(c, n)| (c.to_string(), json!(n))).collect::<serde_json::Map<_, _>>(),
            "bytes": once,
            "bytesApart": apart,
            "perView": views.iter().zip(&per_view).map(|((name, view), (m, b))| {
                let mut entry = json!({
                    "view": name, "members": m, "bytes": b, "lensVersion": view.lens_version,
                    "sourceRevision": view.source_revision,
                });
                if view.source_revision != current.revision {
                    entry["behind"] = json!(true);
                }
                entry
            }).collect::<Vec<_>>(),
        }))
    }

    /// `unnamed`: the unnamed view while a named one holds its slot.
    fn lens_op_one(
        &mut self,
        v: &Value,
        unnamed: Option<&crate::lens_render::LensView>,
    ) -> Result<Value, String> {
        let revision = self.current()?.revision;
        let named = |key: &str| v.get(key).and_then(Value::as_u64);
        if let Some(r) = named("revision").filter(|r| *r != revision) {
            return Err(format!(
                "Stale lens request: revision {r}, the source is at revision {revision}"
            ));
        }
        if let Some(how) = crate::lens_render::collapse_of(v)? {
            let view = self
                .lens_view
                .as_mut()
                .ok_or("No lens view is open: ask for the lens first")?;
            if let Some(l) = named("lensVersion").filter(|l| *l != view.lens_version) {
                return Err(format!(
                    "Stale lens request: lensVersion {l}, the lens is at lensVersion {}",
                    view.lens_version
                ));
            }
            if let Some(l) = named("layoutVersion").filter(|l| *l != view.snapshot.layout_version) {
                return Err(format!(
                    "Stale lens request: layoutVersion {l}, the lens is at layoutVersion {}",
                    view.snapshot.layout_version
                ));
            }
            if view.source_revision != revision {
                return Err(format!(
                    "The lens view was drawn at revision {} and the source is at revision {revision}: ask for the lens again",
                    view.source_revision
                ));
            }
            if view.overview.is_some() || view.scene {
                return Err(crate::lens_render::refuse_on(view, "toggle"));
            }
            let (carry, tolerance) = crate::lens_render::carry_of(v)?;
            let (after, report) = crate::lens_render::toggle(view, &how, carry, tolerance)?;
            view.snapshot = after;
            // #1132: what the new drawing holds of the source's and the other views' lists is shared again.
            if let (Some(snapshot), Some(view)) = (self.snapshot.as_ref(), self.lens_view.as_mut())
            {
                crate::lens_share::share(
                    view,
                    snapshot.whole_graph(),
                    self.lens_views.values().chain(unnamed),
                );
            }
            let view = self.lens_view.as_ref().ok_or("No lens view")?;
            return crate::lens_render::view_answer(view, revision, Some(report), false);
        }
        // A request that names the versions it saw is checked against the open view before anything is resolved, as a toggle is: a
        // switch built on an older view is refused, not diffed against a newer one.
        if let Some(view) = self.lens_view.as_ref() {
            if let Some(l) = named("lensVersion").filter(|l| *l != view.lens_version) {
                return Err(format!(
                    "Stale lens request: lensVersion {l}, the lens is at lensVersion {}",
                    view.lens_version
                ));
            }
            if let Some(l) = named("layoutVersion").filter(|l| *l != view.snapshot.layout_version) {
                return Err(format!(
                    "Stale lens request: layoutVersion {l}, the lens is at layoutVersion {}",
                    view.snapshot.layout_version
                ));
            }
        }
        let def = crate::lens_render::lens_of(v, None)?;
        // Provisional (ADR 0055 L5): a scope session demands what the lens lacks, and draws nothing until it has it.
        let (partial_graph, coverage) = match self.partial.as_deref() {
            None => (None, None),
            Some(partial) => {
                use crate::scope::lens_demand::Lensed;
                match crate::scope::lens_demand::prepare(
                    partial,
                    self.current()?.whole_graph(),
                    v,
                    &def,
                )? {
                    Lensed::Stopped(answer) => return Ok(answer),
                    Lensed::Ready { graph, coverage } => (graph, Some(coverage)),
                }
            }
        };
        let graph = match &partial_graph {
            Some(graph) => graph,
            None => self.current()?.whole_graph(),
        };
        let mut resolved = crate::lens_render::resolve_with(graph, &def, Some(&self.content))?;
        resolved.threads = crate::lens_render::threads_of(v);
        let (carry, tolerance) = crate::lens_render::carry_of(v)?;
        let unchanged = self
            .lens_view
            .as_ref()
            .is_some_and(|view| view.signature == resolved.signature);
        let mut report = None;
        if unchanged {
            if let Some(view) = self.lens_view.as_mut() {
                // A request naming another source revision was refused above. The lens was resolved on the source as it is now
                // and drew the same boxes, so the open view is the drawing of this revision: it is not revived, it is current.
                view.source_revision = revision;
                view.coverage = coverage;
                // The same lens again: every box is where it was (also with `carry: "required"`: nothing was laid out, so
                // nothing was declined).
                if carry != crate::lens_render::Carry::Off {
                    let mut same = crate::lens_render::report_of(
                        &view.snapshot,
                        &view.snapshot,
                        tolerance,
                        None,
                    )?;
                    same.containers = Some(crate::lens_render::containers_changed(
                        &view.snapshot,
                        &view.snapshot,
                    ));
                    report = Some(same);
                }
            }
        } else {
            let version = self
                .lens_view
                .as_ref()
                .map_or(1, |view| view.lens_version + 1);
            let (view, made) = match self.lens_view.as_ref() {
                // A switch of the open view: its places are carried where `start.carry` asks for it.
                Some(prev) => {
                    crate::lens_render::switch(prev, resolved, version, revision, carry, tolerance)?
                }
                None if carry != crate::lens_render::Carry::Off => {
                    return Err(
                        "start.carry names places to keep, and no lens view is open: ask for the lens without it first"
                            .into(),
                    )
                }
                None => (crate::lens_render::view_of(resolved, version, revision)?, None),
            };
            // #1132: before the cap, which counts what is shared once.
            let mut view = view;
            crate::lens_share::share(
                &mut view,
                self.current()?.whole_graph(),
                self.lens_views.values().chain(unnamed),
            );
            // ADR 0055 6.1 (provisional): a view that takes the session over `maxBytes` is refused, naming the budget; no view is closed.
            if let Some(cap) = self.max_bytes {
                let session = self.snapshot.as_ref().ok_or("No snapshot")?;
                let rest = || self.lens_views.values().chain(unnamed);
                let held = self.model_total()
                    + crate::lens_share::model(session, rest().chain(self.lens_view.iter()));
                let bytes =
                    self.model_total() + crate::lens_share::model(session, rest().chain([&view]));
                if bytes > cap && bytes > held {
                    let mut refusal = crate::cap::refusal(bytes, cap, held);
                    refusal["message"] = json!("The lens view would take the session over its byte cap (maxBytes); no lens view was closed or changed");
                    return Ok(refusal);
                }
            }
            view.coverage = coverage;
            self.lens_view = Some(view);
            report = made;
        }
        let view = self.lens_view.as_ref().ok_or("No lens view")?;
        crate::lens_render::view_answer(view, revision, report, false)
    }

    /// Provisional (#905): the source graph of the session's snapshot for an overview, or the refusal that names why there is none.
    fn overview_source_graph(&self) -> Result<std::sync::Arc<arqlet_model::Graph>, String> {
        const FIRST: &str =
            "The session has no overview yet: send the first overview with its graph";
        if self.snapshot.as_ref().is_none() {
            return Err(format!("{FIRST}, or import or load a view first."));
        }
        self.snapshot_source_graph()
            .map_err(|why| format!("{FIRST}: {why}."))
    }

    /// Provisional (#910): the lens state of the record the session was loaded from, taken out.
    pub(crate) fn take_record_lens(&mut self) -> crate::lens_state::Texts {
        std::mem::take(&mut self.record_lens)
    }

    /// Provisional (#905): the whole source graph of the session's snapshot, shared, or why there is none (a compact or partial
    /// snapshot, a loaded record made lean).
    pub(crate) fn snapshot_source_graph(
        &self,
    ) -> Result<std::sync::Arc<arqlet_model::Graph>, String> {
        let snapshot = self
            .snapshot
            .as_ref()
            .ok_or("the session holds no snapshot")?;
        if snapshot.compact_whole.is_some() || self.partial.is_some() {
            return Err(
                "the session's snapshot is compact or partial, so it has no whole source graph"
                    .into(),
            );
        }
        snapshot.whole_arc().cloned().ok_or_else(|| {
            "the loaded record has no source graph (it was made lean, with sourceDigest only)"
                .into()
        })
    }

    /// Provisional (#905): `request` (an `import` with `bytes: true`) on `graph` as the graph file, without a copy through JSON.
    pub(crate) fn run_import_of(&mut self, request: &str, graph: arqlet_model::Graph) -> String {
        self.framed.graph = Some(graph);
        let answer = self.run(request);
        self.framed.graph = None;
        answer
    }

    fn current(&self) -> Result<&Snapshot, String> {
        self.snapshot
            .as_ref()
            .ok_or_else(|| "The session has no view yet: import or load one first.".to_string())
    }

    /// Provisional (#693): the `options` of a fresh re-import of the scope: the session's current options (they travel with the
    /// snapshot), the request's `options` over them key by key. Returns what was named, for `apply_large_scope_default`: by the
    /// request, by the session's own options, or at its opening.
    fn seed_options(&self, import: &mut Value, v: &Value) -> (bool, bool) {
        let mut options = self
            .snapshot
            .as_ref()
            .and_then(|s| serde_json::to_value(&s.options).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        // Options that are not an object go to the import as given, which refuses them.
        if v.get("options")
            .is_some_and(|o| !o.is_null() && !o.is_object())
        {
            import["options"] = v["options"].clone();
            return (false, false);
        }
        for (k, value) in v["options"].as_object().into_iter().flatten() {
            options[k] = value.clone();
        }
        let (lift, budget) = crate::scope::named_view_options(&options);
        import["options"] = options;
        (lift || self.named_view.0, budget || self.named_view.1)
    }

    /// Provisional (ADR 0051 section 6, #693): whether a change that takes the scope's members from what the session holds to
    /// `after` crosses into the default of a large scope and should therefore be drawn again with it (a fresh layout): the
    /// request names no layout and none of the view options, and neither did the session (a scope that began below the threshold
    /// has the plain options). A scope that was opened coarse is not crossing: its patches keep its options.
    fn crosses_into_large_default(&self, v: &Value, after: usize) -> bool {
        if v.get("layout").is_some_and(|l| !l.is_null()) {
            return false;
        }
        let Some(current) = self.snapshot.as_ref() else {
            return false;
        };
        let held = current.source_graph.as_deref().unwrap_or(&current.graph);
        let o = &current.options;
        let session_named = o.lift_edges.is_some()
            || o.crossing_edges.is_some()
            || o.level_of_detail.is_some()
            || o.visible_node_budget != 0
            || self.named_view != (false, false);
        let mut dry = json!({"options": v.get("options").cloned().unwrap_or(Value::Null)});
        held.nodes.len() < crate::scope::LARGE_SCOPE_MEMBERS
            && !session_named
            && crate::scope::apply_large_scope_default(&mut dry, after, (false, false)).is_some()
    }

    /// Keeps a new snapshot (the old one stays when the operation was refused) and answers with what a host draws.
    fn apply(&mut self, response: Response, with_scene: bool) -> Result<Value, String> {
        match response {
            Response::Snapshot(snapshot) => {
                self.snapshot.set(*snapshot);
                self.columns = None;
                self.pending = None;
                self.summary(with_scene)
            }
            Response::Error(e) => Err(e),
            Response::Encoded(text) => serde_json::from_str(&text).map_err(|e| e.to_string()),
            #[allow(unreachable_patterns)]
            _ => Err("Unexpected answer".into()),
        }
    }

    /// The scene of the current view, with the open ends of the scope when this is a scope session (`appearance.openEnds`).
    fn scene_value(&self) -> Result<Value, String> {
        crate::filter::scene_with(self.current()?, self.partial.as_deref())
            .and_then(|scene| serde_json::to_value(scene).map_err(|e| e.to_string()))
    }

    /// Provisional (#827): what a `load` answers of the import the snapshot was made by, for a host that checks it against what a
    /// fresh import would use: its `options`, the view `limit` where the snapshot knows it (a bounded view, or a layout that is
    /// pending) and the `nodes` of the whole graph.
    fn with_stored_import(&self, mut answer: Value) -> Value {
        if let (Some(map), Some(s)) = (answer.as_object_mut(), self.snapshot.as_ref()) {
            map.insert(
                "options".into(),
                serde_json::to_value(&s.options).unwrap_or(Value::Null),
            );
            map.insert(
                "limit".into(),
                json!(self
                    .pending
                    .as_ref()
                    .and_then(|p| p.initial.as_ref())
                    .map(|i| i.limit)
                    .or(s.view_limit)),
            );
            if s.compact_whole.is_none() {
                let nodes = match s.whole_ref() {
                    arqlet_model::GraphRef::Flat(g) => g.nodes.len(),
                    arqlet_model::GraphRef::Chunked(g) => g.live_nodes(),
                };
                map.insert("nodes".into(), json!(nodes));
            }
        }
        answer
    }

    /// The first fields of every write's answer.
    fn summary_head(s: &Snapshot) -> Value {
        json!({
            "ok": true,
            "revision": s.revision,
            "layoutVersion": s.layout_version,
            "collapsedIds": s.collapsed_ids,
        })
    }

    fn summary(&self, with_scene: bool) -> Result<Value, String> {
        let s = self.current()?;
        let mut answer = Self::summary_head(s);
        // Provisional (#294): while the layout is pending the drawing is of an earlier revision, so no scene is given as the
        // answer's: a host asks for it (`scene`, `layout`) and gets the layout made.
        if self.pending.is_some() {
            return Ok(self.with_pending(answer));
        }
        if with_scene {
            answer["scene"] = self.scene_value()?;
        }
        Ok(answer)
    }
}

/// Whether a request leaves the query store's index usable: a read, or an operation that the store follows (#314): `patch`
/// (also inside `change` and an applied `diff`) carries the index over, and `payload` changes only the content, whose
/// revision the query checks. Anything else drops it.
/// Provisional (#513): whether a request may move the session's revision (a write, an import, a load, a batch that opens or
/// commits); the overview's result cache does not outlive such a request. A content-only `payload` and a `release` of other parts
/// leave the overview's graph as it is and keep the results (`release` of `overview` drops them itself).
fn moves_revision(op: Option<&str>, action: impl FnOnce() -> Option<String>) -> bool {
    match op {
        Some(
            "import" | "load" | "patch" | "change" | "diff" | "queryWrite" | "expandScope"
            | "refreshScope" | "evictScope" | "liftRow" | "dropRow",
        ) => true,
        Some("batch") => !matches!(action().as_deref(), Some("write" | "abort")),
        _ => false,
    }
}

/// Provisional (ADR 0054, S1): whether the host asked for the fold recommendations (`recommendations: true` on a write or on
/// `memory`). Without it the answers are those of a flat source.
fn asks_recommendations(v: &Value) -> bool {
    v.get("recommendations").and_then(Value::as_bool) == Some(true)
}

fn keeps_query_index(op: Option<&str>) -> bool {
    reads_only(op)
        || matches!(
            op,
            Some(
                "patch" | "change" | "diff" | "payload" | "queryWrite" | "index" | "batch" | "fold"
            )
        )
}

/// Whether a request leaves the weight of the session's parts (`weight_rest`) as it was: a read, and the `batch` requests that
/// only fill or drop the open batch (`write`, `abort`: they read the graph and change nothing else; the batch itself is not part
/// of the weight). Without this a batch write on a shared session weighed the whole session again (about 1 ms at 100k nodes,
/// against 1 us for the write). `begin` and `commit` weigh again (they may make the id tables or change the session).
fn keeps_weight(op: Option<&str>, action: impl FnOnce() -> Option<String>) -> bool {
    reads_only(op)
        || op == Some("fold")
        || (op == Some("batch") && matches!(action().as_deref(), Some("write" | "abort")))
}

/// Provisional (#318): the operations known to leave the source graph and the content as they are; the session keeps the
/// query store through them. Any other operation (and any unknown one) drops it.
fn reads_only(op: Option<&str>) -> bool {
    matches!(
        op,
        Some(
            "query"
                | "lens"
                | "simulate"
                | "sessionLimit"
                | "lensState"
                | "details"
                | "find"
                | "peek"
                | "trace"
                | "neighbourhood"
                | "digest"
                | "scene"
                | "sceneDifference"
                | "content"
                | "exportRows"
                | "diffRows"
                | "rowsToChange"
                | "lookup"
                | "join"
                | "openIndex"
                | "closeIndex"
                | "exportIndex"
                | "memory"
                | "hold"
                | "holdBudget"
                | "export"
                | "intent"
                | "compactBookmark"
                | "readBookmark"
        )
    )
}

/// Provisional (#1219): `memory::kept_blocks` over every flat graph of a snapshot.
fn kept_blocks(s: &Snapshot) -> crate::memory::KeptBlocks {
    let mut graphs: Vec<&arqlet_model::Graph> = vec![s.source_graph.as_deref().unwrap_or(&s.graph)];
    if s.source_graph.is_some() {
        graphs.push(&s.graph);
    }
    if let Some(structure) = &s.structure {
        graphs.push(&structure.view);
        graphs.extend(structure.base.as_ref().map(|b| &*b.view));
    }
    crate::memory::kept_blocks(&graphs, s.full_graph.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dispatch;

    /// #508: the `memory` answer's `content` part counts the marks of on-demand loading (it did not before), once, however many
    /// revisions share them; `total` and `heap_estimate` follow.
    #[test]
    fn memory_counts_the_marks_of_on_demand_loading() {
        let mut session = EngineSession::new();
        session.run_value(&json!({"op":"import","graph":fixture()}));
        let content = |s: &EngineSession| s.memory()["parts"]["content"].as_u64().unwrap();
        let plain = content(&session);
        let ids: Vec<String> = (0..100).map(|i| format!("row{i:03}")).collect();
        session.run_value(&json!({"op":"payload","loaded":{"rows":{"nodes": ids}}}));
        let marks = session.content_ref().loaded.clone().expect("tracking");
        // 100 rows of 6 bytes at 48 bytes of entry overhead (strings counted by capacity, which is the length here).
        assert_eq!(marks.heap_bytes(), 100 * (6 + 48));
        let counted = content(&session);
        assert_eq!(counted, plain + 100 * (6 + 48));
        // Shared with a published revision, the marks are still counted once.
        let _held = session.read_revision();
        assert_eq!(content(&session), counted);
    }

    /// #546: `verify_query_index` compares the kept property indexes of edge keys with a fresh build, as it does for node keys.
    #[cfg(feature = "query")]
    #[test]
    fn verify_checks_the_edge_index_entries() {
        for edges in [false, true] {
            let mut session = EngineSession::new();
            let nodes: Vec<Value> = (0..6)
                .map(|i| json!({"id": format!("n{i}"), "kind": "fn", "label": format!("n{i}")}))
                .collect();
            let links: Vec<Value> = (0..6)
                .map(|i| {
                    json!({"id": format!("e{i}"), "kind": "calls",
                    "source": format!("n{i}"), "target": format!("n{}", (i + 1) % 6)})
                })
                .collect();
            let a = session.run_value(&json!({"op":"import",
                "graph":{"nodes":nodes,"edges":links},"limit":10,"scene":false}));
            assert_eq!(a["ok"], true, "{a}");
            let content = |prefix: &str| -> serde_json::Map<String, Value> {
                (0..6)
                    .map(|i| (format!("{prefix}{i}"), json!({"k": i % 3})))
                    .collect()
            };
            let a = session.run_value(&json!({"op":"payload",
                "set":{"nodes":content("n"),"edges":content("e")}}));
            assert_eq!(a["ok"], true, "{a}");
            let q = if edges {
                "MATCH (a)-[r]->(b) WHERE r.k > 0 RETURN r.id"
            } else {
                "MATCH (a) WHERE a.k > 0 RETURN a.id"
            };
            let a = session.run_value(&json!({"op":"query","query":q}));
            assert_eq!(a["ok"], true, "{a}");
            assert_eq!(session.verify_query_index(), Ok(()), "edges {edges}");
            // After a patch (an edge and its content added) the kept index is carried or built anew: valid either way.
            let a = session.run_value(&json!({"op":"patch","scene":false,"patch":{"edges":[
                {"id":"e6","kind":"calls","source":"n0","target":"n3"}]}}));
            assert_eq!(a["ok"], true, "{a}");
            let a = session.run_value(&json!({"op":"payload","set":{"edges":{"e6":{"k":2}}}}));
            assert_eq!(a["ok"], true, "{a}");
            let a = session.run_value(&json!({"op":"query","query":q}));
            assert_eq!(a["ok"], true, "{a}");
            assert_eq!(
                session.verify_query_index(),
                Ok(()),
                "after a patch, edges {edges}"
            );
            assert!(
                session.query_cache.corrupt_order_for_tests(edges, "k"),
                "no kept index for edges {edges}"
            );
            let err = session.verify_query_index().expect_err("corrupt entry");
            assert!(err.contains("differs from a fresh build"), "{err}");
            assert_eq!(err.contains("edge index"), edges, "{err}");
        }
    }

    /// #583 lever 2: a first layout that fails keeps the placeholder and the pending layout, and still holds the whole graph once;
    /// the retry lays out as an immediate import does.
    #[test]
    fn a_failed_first_layout_is_retried_from_the_placeholder() {
        let nodes: Vec<Value> = (0..40)
            .map(|i| json!({"id": format!("n{i}"), "kind": "fn", "label": format!("n{i}")}))
            .collect();
        let edges: Vec<Value> = (1..40)
            .map(|i| json!({"id": format!("e{i}"), "kind": "c", "source": format!("n{}", i - 1), "target": format!("n{i}")}))
            .collect();
        let request =
            json!({"op":"import","graph":{"nodes":nodes,"edges":edges},"limit":10,"scene":false});
        let mut immediate = EngineSession::new();
        immediate.run_value(&request);
        let mut deferred = EngineSession::new();
        let mut deferring = request.clone();
        deferring["layout"] = json!("defer");
        let answer = deferred.run_value(&deferring);
        assert_eq!(answer["layoutPending"], true, "{answer}");
        let held = |s: &EngineSession| s.memory()["parts"]["pendingImport"].as_u64();
        let before = held(&deferred).unwrap();
        deferred.refuse_layout = true;
        let refused = deferred.run_value(&json!({"op":"scene"}));
        assert_eq!(refused["ok"], false, "{refused}");
        assert!(deferred.layout_pending());
        assert_eq!(
            held(&deferred),
            Some(before),
            "released again after a refusal"
        );
        let a = deferred.run_value(&json!({"op":"scene"}));
        let b = immediate.run_value(&json!({"op":"scene"}));
        assert_eq!(a["ok"], true, "{a}");
        assert_eq!(a["scene"], b["scene"]);
        assert_eq!(
            deferred.run_value(&json!({"op":"export"}))["snapshot"],
            immediate.run_value(&json!({"op":"export"}))["snapshot"]
        );
        assert!(held(&deferred).is_none());
    }

    /// #590: a refused patch leaves no staging behind (views behind the source's writer would share it for another write).
    #[test]
    fn a_refused_patch_takes_its_staging_back() {
        let mut session = EngineSession::new();
        session.record_staging();
        let nodes: Vec<Value> = (0..10)
            .map(|i| json!({"id": format!("n{i}"), "kind": "fn", "label": format!("n{i}")}))
            .collect();
        let a = session.run_value(
            &json!({"op":"import","graph":{"nodes":nodes,"edges":[]},"limit":5,"scene":false}),
        );
        assert_eq!(a["ok"], true, "{a}");
        let ok = session.run_value(&json!({"op":"patch","scene":false,
            "patch":{"nodes":[{"id":"x","kind":"fn","label":"x"}]}}));
        assert_eq!(ok["ok"], true, "{ok}");
        assert_eq!(session.take_staged().len(), 1);
        let cap = session.model_bytes() + 600;
        assert!(session.set_max_bytes(Some(cap)).is_none());
        let many: Vec<Value> = (0..200)
            .map(|i| json!({"id": format!("m{i}"), "kind": "fn", "label": format!("m{i}")}))
            .collect();
        // A removal, so that the request is built before it is measured, and refused after the staging was recorded.
        let refused = session.run_value(&json!({"op":"patch","scene":false,
            "patch":{"nodes":many,"removeNodes":["n9"]}}));
        assert_eq!(refused["error"], "tooLarge", "{refused}");
        assert!(
            session.take_staged().is_empty(),
            "the refused patch left a staging"
        );
    }

    fn fixture() -> Value {
        serde_json::from_str(include_str!("../../../examples/fixtures/small.json")).unwrap()
    }

    #[test]
    fn scoped_content_reads_only_requested_nodes_and_keys_without_changing_the_export() {
        let mut session = EngineSession::new();
        session.run_value(&json!({"op":"import","graph":fixture(),"limit":100}));
        session.run_value(&json!({"op":"payload","set":{"nodes":{"a":{"owner":"Ada","secret":"hidden"},"b":{"owner":"Bob"}}}}));
        let whole = session.run_value(&json!({"op":"content"}));
        let part =
            session.run_value(&json!({"op":"content","nodeIds":["a"],"keys":["owner","absent"]}));
        assert_eq!(part["ok"], true);
        assert_eq!(part["nodes"], json!({"a":{"owner":"Ada"}}));
        assert_eq!(part["edges"], json!({}));
        assert!(part.get("loaded").is_none());
        assert_eq!(session.run_value(&json!({"op":"content"})), whole);
        assert_eq!(
            session.run_value(&json!({"op":"content","nodeIds":["a"]}))["nodes"],
            json!({"a":{"owner":"Ada","secret":"hidden"}})
        );
        assert_eq!(
            session.run_value(&json!({"op":"content","nodeIds":[]}))["nodes"],
            json!({})
        );
        assert_eq!(
            session.run_value(&json!({"op":"content","nodeIds":["unknown"]}))["ok"],
            false
        );
        assert_eq!(
            session.run_value(&json!({"op":"content","keys":["owner"]}))["ok"],
            false
        );
    }

    #[test]
    fn scoped_content_demands_missing_cells_or_rows_and_respects_loaded_absence() {
        let mut session = EngineSession::new();
        session.run_value(&json!({"op":"import","graph":fixture(),"limit":100}));
        session.run_value(&json!({"op":"payload","loaded":{}}));
        let request = json!({"op":"content","nodeIds":["a","b"],"keys":["owner"]});
        let demand = session.run_value(&request);
        assert_eq!(
            demand["demand"]["columns"],
            json!([{"on":"nodes","key":"owner","ids":["a","b"]}])
        );
        assert_eq!(demand["demandSize"], 2);
        assert_eq!(
            session.run_value(
                &json!({"op":"content","nodeIds":["a","b"],"keys":["owner"],"maxDemand":1})
            )["ok"],
            false
        );
        session.run_value(&json!({"op":"payload","set":{"nodes":{"a":{"owner":"Ada"}}},"loaded":{"columns":[{"on":"nodes","key":"owner","ids":["a","b"]}]}}));
        let answer = session.run_value(&request);
        assert_eq!(answer["ok"], true);
        assert_eq!(answer["nodes"], json!({"a":{"owner":"Ada"},"b":{}}));
        let all = session.run_value(&json!({"op":"content","nodeIds":["a"]}));
        assert_eq!(all["demand"]["rows"]["nodes"], json!(["a"]));
        session.run_value(&json!({"op":"payload","loaded":{"rows":{"nodes":["a"]}}}));
        assert_eq!(
            session.run_value(&json!({"op":"content","nodeIds":["a"]}))["ok"],
            true
        );
    }

    /// #250: a `diff` that only completes the payload marks changes the session without a patch: it says `changed`, with the
    /// new `sequence` and `contentRevision`; `applied` stays false. Other answers carry none of these fields.
    #[test]
    fn a_diff_that_completes_the_marks_says_it_changed() {
        let mut session = EngineSession::new();
        session.run_value(&json!({"op": "import", "graph": fixture(), "limit": 100}));
        session.run_value(&json!({"op": "payload", "loaded": {}}));
        let before = session.run_value(&json!({"op": "content"}));
        let done = session.run_value(
            &json!({"op": "diff", "graph": fixture(), "payload": {"nodes": {}, "edges": {}}, "apply": true}),
        );
        assert_eq!(done["ok"], json!(true), "{done}");
        assert_eq!(done["applied"], json!(false));
        assert_eq!(done["changed"], json!(true));
        assert!(done["sequence"].as_u64() > before["sequence"].as_u64());
        let content = session.run_value(&json!({"op": "content"}));
        assert_eq!(content["sequence"], done["sequence"]);
        assert_eq!(content["contentRevision"], done["contentRevision"]);
        assert!(content.get("loaded").is_none(), "the mode ended");
        // A diff that finds nothing, without marks to complete, has none of these fields.
        let empty = session.run_value(&json!({"op": "diff", "graph": fixture(), "apply": true}));
        assert!(
            empty.get("changed").is_none() && empty.get("sequence").is_none(),
            "{empty}"
        );
    }

    /// #493: a batch begun at a revision the session has left is refused at commit, and stays open to be aborted (while a batch
    /// is open every request but a read and `batch` is refused, so nothing in the protocol moves the revision; the check guards
    /// the paths that will).
    #[test]
    fn a_batch_of_another_revision_is_refused_at_commit() {
        let mut session = EngineSession::new();
        session
            .run_value(&json!({"op": "import", "graph": fixture(), "limit": 100, "scene": false}));
        assert_eq!(
            session.run_value(&json!({"op": "batch", "action": "begin"}))["ok"],
            true
        );
        let w = session.run_value(
            &json!({"op": "batch", "action": "write", "payload": {"nodes": {"a": {"k": 1}}}}),
        );
        assert_eq!(w["ok"], true, "{w}");
        session.snapshot.as_mut().unwrap().revision += 1;
        let c = session.run_value(&json!({"op": "batch", "action": "commit", "scene": false}));
        assert!(c["error"].as_str().unwrap().contains("Stale batch"), "{c}");
        assert_eq!(
            session.run_value(&json!({"op": "batch", "action": "abort"}))["ok"],
            true
        );
    }

    /// #250: the counter of `keep`'s marks goes with `content` (`marks: true`) and comes back as `nextMark` of `load` and
    /// `import`: a session continued from a checkpoint never gives a mark of the one it continues; `content` without
    /// `marks` is unchanged.
    #[test]
    fn marks_are_never_reused_across_a_load() {
        let mut session = EngineSession::new();
        session.run_value(&json!({"op": "import", "graph": fixture(), "limit": 100}));
        let first = session.run_value(&json!({"op": "keep"}));
        assert_eq!(first["mark"], json!(1));
        assert!(session
            .run_value(&json!({"op": "content"}))
            .get("nextMark")
            .is_none());
        let content = session.run_value(&json!({"op": "content", "marks": true}));
        assert_eq!(content["nextMark"], json!(1));
        let exported = session.run_value(&json!({"op": "export"}));
        let mut fresh = EngineSession::new();
        let loaded = fresh.run_value(
            &json!({"op": "load", "snapshot": exported["snapshot"].clone(),
            "nextMark": content["nextMark"].clone(), "scene": false}),
        );
        assert_eq!(loaded["ok"], json!(true), "{loaded}");
        let mark = fresh.run_value(&json!({"op": "keep"}));
        assert_eq!(mark["mark"], json!(2), "the count goes on");
        assert_eq!(
            fresh.run_value(&json!({"op": "recall", "mark": 1}))["evicted"],
            json!(true)
        );
        // An import takes it too, and never lowers it.
        let mut again = EngineSession::new();
        let imported = again
            .run_value(&json!({"op": "import", "graph": fixture(), "limit": 100, "nextMark": 4}));
        assert_eq!(imported["ok"], json!(true), "{imported}");
        assert_eq!(again.run_value(&json!({"op": "keep"}))["mark"], json!(5));
        again.run_value(&json!({"op": "import", "graph": fixture(), "limit": 100, "nextMark": 2}));
        assert_eq!(again.run_value(&json!({"op": "keep"}))["mark"], json!(6));
    }

    /// #250: `export` with `omitSource` leaves the source graph out and gives its digest; `load` with that snapshot and the
    /// graph as `source` (checked against the digest) continues exactly: the same export again, byte for byte. A source that
    /// does not match, or none, is refused; `haveDigest` that differs (or `""`) answers the whole snapshot with the digest.
    /// #826: the source digest (the `digest` operation and `export` with `omitSource`) is of the source graph, so it does not
    /// depend on the view limit: the same graph imported at limit 1 (a bounded view) and at limit 100 (the whole graph) gives one.
    #[test]
    fn the_source_digest_does_not_depend_on_the_view_limit() {
        let digests = |limit: u64| {
            let mut session = EngineSession::new();
            let first =
                session.run_value(&json!({"op": "import", "graph": fixture(), "limit": limit}));
            assert_eq!(first["ok"], json!(true), "{first}");
            let digest = session.run_value(&json!({"op": "digest"}))["digest"].clone();
            let exported = session.run_value(&json!({"op": "export", "omitSource": true}));
            (digest, exported["sourceDigest"].clone(), first)
        };
        let (whole, whole_export, _) = digests(100);
        let (bounded, bounded_export, first) = digests(1);
        assert!(
            first["dropped"]["nodes"].as_u64() > Some(0),
            "limit 1 selects: {first}"
        );
        assert_eq!(whole, bounded);
        assert_eq!(whole_export, bounded_export);
        assert_eq!(whole, whole_export);
    }

    #[test]
    fn a_lean_export_loads_back_with_its_source() {
        let mut session = EngineSession::new();
        let first = session.run_value(&json!({"op": "import", "graph": fixture(), "limit": 100}));
        assert_eq!(first["ok"], json!(true), "{first}");
        session.run_value(&json!({"op": "toggle", "nodeId": "root"}));
        let whole = session.run_value(&json!({"op": "export"}));
        let lean = session.run_value(&json!({"op": "export", "omitSource": true}));
        assert_eq!(lean["lean"], json!(true), "{lean}");
        let digest = lean["sourceDigest"].as_str().unwrap().to_string();
        assert!(lean["snapshot"]["sourceGraph"].is_null());
        assert_eq!(lean["snapshot"]["sourceDigest"], json!(digest));
        // The digest the stateless path computes for the same source.
        let stateless = whole["snapshot"]["sourceGraph"].clone();
        let mut graph: arqlet_model::Graph = serde_json::from_value(stateless).unwrap();
        crate::resolved_source(&mut graph);
        assert_eq!(arqlet_model::source_digest(&graph), digest);
        // Held digest equal: lean; different, or `""`: whole, with the digest.
        let same =
            session.run_value(&json!({"op": "export", "omitSource": true, "haveDigest": digest}));
        assert_eq!(same["lean"], json!(true));
        for have in ["", "0000000000000000"] {
            let other =
                session.run_value(&json!({"op": "export", "omitSource": true, "haveDigest": have}));
            assert_eq!(other["lean"], json!(false), "{other}");
            assert_eq!(other["sourceDigest"], json!(digest));
            assert!(!other["snapshot"]["sourceGraph"].is_null());
        }
        let mut again = EngineSession::new();
        let source = fixture();
        let loaded =
            again.run_value(&json!({"op": "load", "snapshot": lean["snapshot"], "source": source}));
        assert_eq!(loaded["ok"], json!(true), "{loaded}");
        assert_eq!(again.run_value(&json!({"op": "export"})), whole);
        // Through the text path too (`load_text`), and the toggle that follows is the same on both.
        let text =
            json!({"op": "load", "snapshot": lean["snapshot"], "source": fixture()}).to_string();
        let mut third = EngineSession::new();
        let loaded: Value = serde_json::from_str(&third.run(&text)).unwrap();
        assert_eq!(loaded["ok"], json!(true), "{loaded}");
        let next = json!({"op": "toggle", "nodeId": "root"});
        assert_eq!(third.run_value(&next), session.run_value(&next));
        // Refused: no source, a source that is another graph.
        let mut refused = EngineSession::new();
        let none = refused.run_value(&json!({"op": "load", "snapshot": lean["snapshot"]}));
        assert_eq!(none["ok"], json!(false), "{none}");
        let mut other = fixture();
        other["nodes"].as_array_mut().unwrap().pop();
        let wrong = refused
            .run_value(&json!({"op": "load", "snapshot": lean["snapshot"], "source": other}));
        assert_eq!(wrong["ok"], json!(false), "{wrong}");
        assert!(wrong["error"].as_str().unwrap().contains("does not match"));
        let wrong: Value = serde_json::from_str(&refused.run(
            &json!({"op": "load", "snapshot": lean["snapshot"], "source": other}).to_string(),
        ))
        .unwrap();
        assert!(
            wrong["error"].as_str().unwrap().contains("does not match"),
            "{wrong}"
        );
        // A view of a bounded import is always whole: the host cannot hold the selection.
        let mut bounded = EngineSession::new();
        bounded.run_value(&json!({"op": "import", "graph": fixture(), "limit": 2}));
        let b = bounded.run_value(&json!({"op": "export", "omitSource": true}));
        assert!(
            b["snapshot"]["sourceBounded"].is_number() == (b["lean"] == json!(false)),
            "{}",
            b["lean"]
        );
    }

    /// #148: `recall` makes a kept snapshot current again with its geometry, under the next layout version; a stale request
    /// to the replaced snapshot stays refused, a changed graph or an evicted mark is refused, `import` drops what is kept.
    #[test]
    fn recall_restores_a_kept_snapshot_with_its_geometry() {
        let mut session = EngineSession::new();
        let first = session.run_value(&json!({"op": "import", "graph": fixture(), "limit": 100}));
        assert_eq!(first["ok"], json!(true), "{first}");
        let geometry = |session: &mut EngineSession| {
            let s = session.run_value(&json!({"op": "export"}))["snapshot"].clone();
            (
                s["boxes"].clone(),
                s["routes"].clone(),
                s["collapsedIds"].clone(),
            )
        };
        let start = geometry(&mut session);
        let m0 = session.run_value(&json!({"op": "keep"}))["mark"].clone();
        assert_eq!(
            session.run_value(&json!({"op": "keep"}))["mark"],
            m0,
            "unchanged: the same mark"
        );
        let toggled = session.run_value(&json!({"op": "toggle", "nodeId": "root"}));
        let closed = geometry(&mut session);
        let m1 = session.run_value(&json!({"op": "keep"}))["mark"].clone();
        assert_ne!(m0, m1);
        let back = session.run_value(&json!({"op": "recall", "mark": m0}));
        assert_eq!(back["ok"], json!(true), "{back}");
        assert_eq!(
            geometry(&mut session),
            start,
            "the geometry of the kept snapshot"
        );
        let v1 = toggled["layoutVersion"].as_u64().unwrap();
        assert_eq!(
            back["layoutVersion"].as_u64(),
            Some(v1 + 1),
            "the next layout version"
        );
        assert_eq!(back["scene"]["nodes"], first["scene"]["nodes"]);
        assert_eq!(back["scene"]["routes"], first["scene"]["routes"]);
        let stale = session.run_value(&json!({"op": "toggle", "nodeId": "root",
            "expectedRevision": toggled["revision"], "expectedLayoutVersion": v1}));
        assert_eq!(
            stale["ok"],
            json!(false),
            "an answer to the replaced snapshot stays stale"
        );
        let forth = session.run_value(&json!({"op": "recall", "mark": m1}));
        assert_eq!(forth["ok"], json!(true));
        assert_eq!(geometry(&mut session), closed);
        // The kept snapshots count in the memory and can be given back.
        assert!(
            session.run_value(&json!({"op": "memory"}))["parts"]["kept"]
                .as_u64()
                .unwrap()
                > 0
        );
        // Only `limit` snapshots are kept: the oldest goes.
        session.run_value(&json!({"op": "toggle", "nodeId": "root"}));
        session.run_value(&json!({"op": "keep", "limit": 2}));
        let gone = session.run_value(&json!({"op": "recall", "mark": m0}));
        assert_eq!(
            (gone["ok"].clone(), gone["evicted"].clone()),
            (json!(false), json!(true)),
            "{gone}"
        );
        // A changed graph (a patch, a new revision) is not restored from a snapshot of the earlier one.
        let m2 = session.run_value(&json!({"op": "keep"}))["mark"].clone();
        let patched = session.run_value(&json!({"op": "patch", "patch": {"nodes": [{"id": "extra", "kind": "k", "label": "extra"}]}}));
        assert_eq!(patched["ok"], json!(true), "{patched}");
        let changed = session.run_value(&json!({"op": "recall", "mark": m2}));
        assert_eq!(
            (changed["ok"].clone(), changed["changed"].clone()),
            (json!(false), json!(true)),
            "{changed}"
        );
        // A `load` of the same graph continued (`keep: true`) keeps them, one without it drops them.
        let m3 = session.run_value(&json!({"op": "keep"}))["mark"].clone();
        let current = session.run_value(&json!({"op": "export"}))["snapshot"].clone();
        session.run(&json!({"op": "load", "snapshot": current, "keep": true}).to_string());
        assert_eq!(
            session.run_value(&json!({"op": "recall", "mark": m3}))["ok"],
            json!(true)
        );
        session.run(&json!({"op": "load", "snapshot": current}).to_string());
        assert_eq!(
            session.run_value(&json!({"op": "recall", "mark": m3}))["evicted"],
            json!(true)
        );
        // A new import starts without kept snapshots.
        session.run_value(&json!({"op": "import", "graph": fixture(), "limit": 100}));
        let after = session.run_value(&json!({"op": "recall", "mark": m1}));
        assert_eq!(after["evicted"], json!(true));
    }

    /// A session answers like `dispatch` on the same snapshot: the scene of every step is the scene `dispatch` gives
    /// for the snapshot it would have sent, and the snapshot it exports is that snapshot.
    #[test]
    fn a_session_answers_like_dispatch_on_the_same_snapshot() {
        let mut session = EngineSession::new();
        let graph = fixture();
        let first = session.run_value(&json!({"op": "import", "graph": graph, "limit": 100}));
        assert_eq!(first["ok"], json!(true), "{first}");
        let sent: Value = serde_json::from_str(&dispatch(
            &json!({"op": "import", "graph": graph, "limit": 100}).to_string(),
        ))
        .unwrap();
        let scene = |s: &Value| -> Value {
            serde_json::from_str::<Value>(&dispatch(
                &json!({"op": "scene", "snapshot": s}).to_string(),
            ))
            .unwrap()["scene"]
                .clone()
        };
        assert_eq!(first["scene"], scene(&sent["snapshot"]));
        // A toggle: no snapshot in the request, the same result as sending it.
        let toggled = session.run_value(&json!({"op": "toggle", "nodeId": "root"}));
        let s = &sent["snapshot"];
        let by_dispatch: Value = serde_json::from_str(&dispatch(
            &json!({"op": "toggle", "snapshot": s, "nodeId": "root",
                "expectedRevision": s["revision"], "expectedLayoutVersion": s["layoutVersion"]})
            .to_string(),
        ))
        .unwrap();
        assert_eq!(toggled["collapsedIds"], json!(["root"]));
        assert_eq!(
            toggled["layoutVersion"],
            by_dispatch["snapshot"]["layoutVersion"]
        );
        assert_eq!(toggled["scene"], scene(&by_dispatch["snapshot"]));
        let exported = session.run_value(&json!({"op": "export"}));
        assert_eq!(exported["snapshot"], by_dispatch["snapshot"]);
    }

    /// The columns hold what the scene's JSON holds (as `f32`), in the scene's order, and are dropped by a change.
    #[test]
    fn columns_match_the_scene_and_end_with_a_change() {
        let mut session = EngineSession::new();
        let first = session.run_value(&json!({"op": "import", "graph": fixture(), "limit": 100}));
        let scene = &first["scene"];
        assert!(session.columns().is_none());
        let described = session.run_value(&json!({"op": "columns"}));
        assert_eq!(described["ok"], json!(true), "{described}");
        let c = session.columns().expect("columns kept");
        let nodes = scene["nodes"].as_array().unwrap();
        let routes = scene["routes"].as_array().unwrap();
        assert!(!nodes.is_empty() && !routes.is_empty());
        assert_eq!(c.node_ids.len(), nodes.len());
        assert_eq!(c.node_bounds.len(), nodes.len() * 4);
        for (i, n) in nodes.iter().enumerate() {
            assert_eq!(c.node_ids[i], n["id"].as_str().unwrap());
            for (k, key) in ["x", "y", "width", "height"].iter().enumerate() {
                assert_eq!(
                    c.node_bounds[i * 4 + k],
                    n["bounds"][key].as_f64().unwrap() as f32
                );
            }
            let parent = n["parentId"]
                .as_str()
                .and_then(|p| nodes.iter().position(|m| m["id"] == p));
            assert_eq!(
                c.node_parent[i],
                parent.map_or(crate::columns::NONE, |p| p as u32)
            );
            assert_eq!(
                c.node_flags[i] & crate::columns::FLAG_CONTAINER != 0,
                n["container"] == json!(true)
            );
        }
        assert_eq!(c.route_offsets.len(), routes.len() + 1);
        for (i, r) in routes.iter().enumerate() {
            let points = r["points"].as_array().unwrap();
            let (a, b) = (c.route_offsets[i] as usize, c.route_offsets[i + 1] as usize);
            assert_eq!(b - a, points.len());
            for (k, p) in points.iter().enumerate() {
                assert_eq!(c.route_points[(a + k) * 2], p["x"].as_f64().unwrap() as f32);
                assert_eq!(
                    c.route_points[(a + k) * 2 + 1],
                    p["y"].as_f64().unwrap() as f32
                );
            }
            let end = |id: &str| {
                nodes
                    .iter()
                    .position(|m| m["id"] == id)
                    .map_or(crate::columns::NONE, |p| p as u32)
            };
            assert_eq!(c.route_source[i], end(r["source"].as_str().unwrap()));
            assert_eq!(c.route_target[i], end(r["target"].as_str().unwrap()));
        }
        // The description names every column with its length.
        let listed = described["columns"].as_array().unwrap();
        assert_eq!(listed.len(), c.columns().len());
        assert_eq!(listed[0]["name"], json!("nodeBounds"));
        assert_eq!(listed[0]["length"], json!(nodes.len() * 4));
        // The same view gives the same columns again; a change drops them.
        let again = session.run_value(&json!({"op": "columns"}));
        assert_eq!(again, described);
        session.run_value(&json!({"op": "toggle", "nodeId": "root", "scene": false}));
        assert!(session.columns().is_none());
    }

    #[test]
    fn a_stale_request_is_refused_and_the_view_stays() {
        let mut session = EngineSession::new();
        session
            .run_value(&json!({"op": "import", "graph": fixture(), "limit": 100, "scene": false}));
        let stale = session
            .run_value(&json!({"op": "toggle", "nodeId": "root", "expectedLayoutVersion": 7}));
        assert_eq!(stale, json!({"ok": false, "error": "Stale view request"}));
        let still = session.run_value(&json!({"op": "intent"}));
        assert_eq!(still["ok"], json!(true));
        assert_eq!(
            session.snapshot().unwrap().collapsed_ids,
            Vec::<String>::new()
        );
        let refused = session.run_value(&json!({"op": "toggle", "nodeId": "nope"}));
        assert_eq!(refused["ok"], json!(false));
        assert_eq!(
            session.snapshot().unwrap().layout_version,
            0,
            "a refused change leaves the view as it was"
        );
    }

    /// #248: an edit works on the session's own snapshot; a refusal of any kind (not readable, not applicable) gives it
    /// back with its columns, and an edit that is answered is the answer of the same edit on a copy of the snapshot.
    #[test]
    fn an_edit_in_place_gives_the_snapshot_back_when_refused() {
        let mut session = EngineSession::new();
        session
            .run_value(&json!({"op": "import", "graph": fixture(), "limit": 100, "scene": false}));
        let columns = session.run_value(&json!({"op": "columns"}));
        assert_eq!(columns["ok"], json!(true), "{columns}");
        assert!(session.columns().is_some());
        let before = serde_json::to_string(session.snapshot().unwrap()).unwrap();
        for request in [
            json!({"op": "toggle"}),
            json!({"op": "toggle", "nodeId": "nope"}),
            json!({"op": "direction", "direction": "sideways"}),
            json!({"op": "patch", "patch": {"nodes": 3}}),
            json!({"op": "toggle", "nodeId": "root", "expectedRevision": 9}),
        ] {
            let refused = session.run_value(&request);
            assert_eq!(refused["ok"], json!(false), "{request}: {refused}");
            assert_eq!(
                serde_json::to_string(session.snapshot().unwrap()).unwrap(),
                before,
                "{request}"
            );
            assert!(session.columns().is_some(), "{request}");
        }
        // An answered edit is that of the same edit through `dispatch` on a copy of the snapshot.
        let copy = serde_json::to_value(session.snapshot().unwrap()).unwrap();
        let answered = session.run_value(&json!({"op": "direction", "direction": "lr"}));
        assert_eq!(answered["ok"], json!(true), "{answered}");
        let stateless: Value = serde_json::from_str(&crate::dispatch(
            &json!({"op": "direction", "direction": "lr", "snapshot": copy, "expectedRevision": copy["revision"], "expectedLayoutVersion": copy["layoutVersion"]}).to_string(),
        ))
        .unwrap();
        assert_eq!(
            serde_json::to_value(session.snapshot().unwrap()).unwrap(),
            stateless["snapshot"]
        );
        assert!(
            session.columns().is_none(),
            "the columns went with the drawing"
        );
    }

    #[test]
    fn a_view_handed_over_continues_in_another_session() {
        let mut backend = EngineSession::new();
        backend
            .run_value(&json!({"op": "import", "graph": fixture(), "limit": 100, "scene": false}));
        let saved = backend.run_value(&json!({"op": "export"}))["snapshot"].clone();
        let mut browser = EngineSession::new();
        let loaded = browser.run_value(&json!({"op": "load", "snapshot": saved}));
        assert_eq!(loaded["ok"], json!(true));
        let a = backend.run_value(&json!({"op": "toggle", "nodeId": "root"}));
        let b = browser.run_value(&json!({"op": "toggle", "nodeId": "root"}));
        assert_eq!(a, b, "both continue the same view identically");
        let traced = browser.run_value(&json!({"op": "trace", "from": "a", "to": "b"}));
        assert_eq!(traced["ok"], json!(true), "{traced}");
    }

    #[test]
    fn an_empty_session_says_so() {
        let mut session = EngineSession::new();
        let answer = session.run_value(&json!({"op": "toggle", "nodeId": "root"}));
        assert_eq!(answer["ok"], json!(false));
        assert!(answer["error"].as_str().unwrap().contains("import or load"));
        // Operations that need no view still work.
        assert_eq!(
            session.run_value(&json!({"op": "optionDefaults"}))["ok"],
            json!(true)
        );
        assert!(session.run("not json").contains(r#""ok":false"#));
    }
}

/// The part of a `payload` request that a change log keeps and a replica applies: `set`, `unset`, `clear`.
/// `payload_part` of a request that is no longer needed: the parts are moved.
fn payload_part_owned(v: &mut Value) -> Value {
    let mut part = json!({});
    if let Some(map) = v.as_object_mut() {
        for key in ["set", "unset", "clear", "dropKeys", "loaded", "evict"] {
            if let Some(x) = map.remove(key) {
                part[key] = x;
            }
        }
    }
    part
}

fn payload_part(v: &Value) -> Value {
    let mut part = json!({});
    for key in ["set", "unset", "clear", "dropKeys", "loaded", "evict"] {
        if let Some(x) = v.get(key) {
            part[key] = x.clone();
        }
    }
    part
}

/// The id table of a chunked source after its tombstones were dropped (#778): `dead` the dead positions (ascending) of a list of
/// `len` positions, `id_of` the ids of the compact list. The slots keep their place; a table with a tail is made anew.
fn renumbered<'a>(
    table: arqlet_model::ids::Table,
    dead: &[usize],
    len: usize,
    id_of: impl Fn(usize) -> &'a str,
) -> arqlet_model::ids::Table {
    let kept = len - dead.len();
    table.renumbered(
        kept,
        kept,
        |p| {
            let below = dead.partition_point(|&d| d < p);
            if dead.get(below) == Some(&p) {
                None
            } else {
                Some(p - below)
            }
        },
        id_of,
    )
}

/// #698: the older first-view budget lays out the aggregated drawing of the whole scope (N = 100 on 3,000 members took 8 to
/// 17 s for a toggle, N = 500 did not finish); `levelOfDetail.nodes` is the budget that fits a scope.
fn refuse_visible_node_budget(v: &Value) -> Option<String> {
    v["options"]["visibleNodeBudget"]
        .as_u64()
        .filter(|&n| n > 0)?;
    Some(
        "a scope session takes no `visibleNodeBudget` (it does not finish on large scopes): use `levelOfDetail.nodes`, the same \
         first-view budget in the time of a scope"
            .into(),
    )
}
