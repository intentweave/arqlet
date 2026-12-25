# ADR 0047: A public demo page for communication

Date: 2026-12-12.
Status: accepted (owner decisions 2026-12-13, section 8). Version 1 is built in `apps/demo/`. Provisional throughout. Issue
[#608](https://github.com/intentweave/arqlet/issues/608) (milestone 0.17).

## Why

The playground (`apps/playground/`) is a development tool: it has three execution modes, a loopback backend, comparison and demand pages,
German labels in places, and it is built to find defects, not to explain the engine. A reader who wants to judge Arqlet in a few minutes
has no page for that. This ADR decides what a separate public demo page shows, on which data, in what form, and by which rules for
figures. It does not build anything and does not change the playground's role.

The page is communication, so the main risk is overclaiming. The project status is a bounded correctness prototype (CLAUDE.md); the page
must not read stronger than that.

## 1. Audience and story

**Audience.** (a) Developers who evaluate graph layout engines and want to see behaviour, options and limits; (b) teams with large
technical graphs (code, infrastructure, dependency or architecture graphs) who want to know whether nested, incrementally updated views
fit them.

**Messages.** Each is backed by something in the repository; the page links to it.

1. **Nested, deterministic layout of cyclic graphs.** Containers, cycles, self-loops, parallel edges and logical edge direction are
   handled from the start (specification section 8; the curated inputs of `benchmarks/curated/`). Native and WASM give identical
   responses (`tools/platform-parity.mjs`).
2. **Edits are local and resumable.** An edit invalidates the parent and ancestor layouts and reuses unchanged subtree geometry
   (`patch`, incremental scheduling, ADR 0001); a stale result is rejected by revision, never applied silently.
3. **Large graphs are read at several levels of abstraction.** The cluster overview, lenses and drill-down (ADR 0018, ADR 0034) and
   partial graphs that open a scope and expand it (ADR 0043, ADR 0044), instead of drawing everything.
4. **The same engine runs in the browser and elsewhere, and can be queried.** WASM in a worker (ADR 0019), a Cypher read layer
   (ADR 0021) over the same graph.

Not messages: speed claims, "scales to N", or a verdict against other engines. Where the page shows a measured figure, section 5 applies.

## 2. The guided tour

A short linear tour (about five minutes), each step a view with one sentence of text and a link to the document that defines it. A step
may be skipped; after the tour the page offers free use of the same controls. Every step names an existing, provisional capability.

| Step | What the visitor does | Capability shown |
|---|---|---|
| 1. Import and lay out | Pick a dataset; it is imported into a bounded nested view and laid out in the browser. | `import` through the WASM engine; view selection and layered layout (specification section 8); cycles and parallel edges visible in a state-machine dataset. |
| 2. Edit with a stable layout | Add a node or edge, toggle a direction; the changed part moves, the rest stays. | `patch` and local edits with ancestor invalidation and reuse of unchanged subtrees; revision check on results. |
| 3. Drill down, lenses | Open a container in the view (`reveal`, with paging for large containers); switch between two lenses of the same graph. | The `lenses` of the overview request (named viewpoints on one graph, ADR 0034, #356) and `options.containment` (the hierarchy as canonical containment, #530). The drill-down here is the view's `reveal`, not the overview's expand. Provisional, opt-in. |
| 4. Cluster overview | Zoom out to the whole graph as discs in the containment hierarchy, then expand a cluster. | Operation `overview` and its renderer (ADR 0018), within its `nodeBudget` (the page states the budget it uses); communities with their names (#296). The drill-down here is the overview's expand. Provisional. |
| 5. Ask a question | Run a prepared Cypher query; its result highlights nodes in the view. | The read-only query layer (ADR 0021): a few prepared queries plus an editable box, within the executor's limits. Highlighting nodes of a laid-out view needs the engine built with the `query` feature (`loadEngine({query: true})`, `arqlet-engine-query.wasm`, larger than the default engine); `@arqlet/query` alone is query-only and has no view. Writes are not offered (Cypher writes are parked, ADR 0039). |
| 6. Partial graph | Open a scope around an anchor, see the open ends, expand by hops. | `openScope` and `expandScope`, open ends in the scene (#447, #448, ADR 0043), the memory budget and eviction. In browser-only mode the blocks come from `referenceBlocks` over the whole dataset that the page holds (as in the playground: `scopeStore`, `apps/playground/app.js`), so "partial" applies to the engine's session state and scene, not to what the page loads. Building blocks is a host cost, and this is not storage-backed loading. Provisional, opt-in. |

If a step's capability is not in a release when the page is built, the step is left out; the page does not mock it. The tour is data (a
list of steps, each with a dataset, a request, a caption and a link to the document that defines the capability), not code, so a step
can change without touching the page's logic.

**Lenses, not one layout (decision of 2026-12-13, [ADR 0049](0049-lenses-over-partial-graphs.md)).** The tour shows one graph through
several lenses rather than one layout: the containment lens (the hierarchy as canonical containment, `options.containment`), a lens
expression with query seeds and an expansion rule ([ADR 0050](0050-lens-expression.md)), and the overview with drill-down. Each is shown
only if it is built on `main` when the page is built. Version 1 shows the containment lens and the overview with drill-down; the lens
expression of ADR 0050 is proposed and not built, so its step is left out (a seed by a Cypher query, which is built, stands in its
place as step 5). The table above is the first design; the steps of the built tour are the data in `apps/demo/tour.json`.

## 3. Datasets

Rules: curated public or synthetic data only; every dataset has a recorded source, licence, version or revision, SHA-256 and the options
of its import; nothing is fetched from a third party at run time. **Evaluation data, customer graphs and any export that must not be
published never enter the repository folder or the page** (CLAUDE.md rule). A dataset without an explicit licence is not used.

Candidates (each needs the record above before it is accepted; this ADR accepts none):

- **Synthetic or hand-authored, seeded where generated** (`benchmarks/generate.py`, hashes and seeds in `benchmarks/manifest.json`): state machine with back edges, workflow
  DAG, nested cloud architecture, VLAN network, UML class and ER diagrams, BPMN pools, org chart, and `synthetic-2k` for a larger view.
  Licence: the repository's (`MIT OR Apache-2.0`).
- **Arqlet's own structure** (the code graph generated from this repository, the pipeline example): the repository's licence. It drifts
  with the repository state (the local copy changes), so the page ships a frozen copy and names the revision.
- **A dependency graph of a large open-source project** (for example a package manager's lockfile graph or a build system's target graph
  of a permissively licensed project). Steps 4 and 6 need a graph of a size that a small synthetic one only fakes. Candidate only: the
  project, revision, licence and an extraction script (kept in the repository, run offline) are decided with the dataset record. Where the
  licence requires a notice, the page carries it.
- **A larger synthetic graph** with a seed and a generator in `benchmarks/`, for steps 4 and 6 if no suitable public graph is found. It is
  labelled "generated" on the page.

Next to every dataset the page shows name, source, licence, node and edge counts (those of the file, not of the bounded view) and whether
it is synthetic or hand-authored (`benchmarks/manifest.json` marks some datasets `hand-authored`). A dataset has a size limit and a load time that are left to measurement; neither is set here. Dataset attributions that a licence requires go on a notices page of the site (section 4).

## 4. Form

**Browser-only first (deployment mode 2).** The WASM engine imports, lays out and runs every operation in a worker; no backend. The result
is a **static site** built from the repository: HTML, JS, CSS, the WASM module and the dataset files. It does not require
`SharedArrayBuffer` or cross-origin isolation (CLAUDE.md; ADR 0019 keeps it optional). WASM runs serially, so the page must work with the
single-thread engine and say so where it matters.

**Where the source lives.** `apps/demo/`, beside `apps/playground/`. The playground stays a development tool with its backend, its
diagnostic pages and its own tests; the demo has its own build script and tests, and cannot break the playground, or the other way round.

**Sharing code without making the playground a product.** The demo does not import from `apps/playground/`. It builds on the scoped
packages, which already offer most of what it needs: `@arqlet/engine-client` (worker, ABI, `createViewController`, `createSourceCache`,
`openScopeWith`), `@arqlet/viewer` (zoom viewer, overview renderer, scene view; keyboard navigation), `@arqlet/query` and
`@arqlet/contracts` (types). The React Flow mapping of the viewer is optional; the demo needs no React. What is playground-only and must
move into a package or be rewritten for the demo: the `scopeStore`/`referenceBlocks` host (blocks over the page's whole graph), the dataset
picker, and the query box. Each moves into a package (with a hand-written `.d.ts`, as the rules require) and the playground then imports it
from there, or the demo writes its own. Copying is the fallback; a copy carries a comment naming its origin. The tour, the captions and the
dataset records belong to the demo. This partly decides open question 4.

**Modules and profile.** The page ships the default engine, and the query-enabled engine (`arqlet-engine-query.wasm`) if step 5 is kept;
both are built with the `wasm-size` profile. The query-enabled engine is larger. Reference size: `benchmarks/results/wasm-size-20261111.md`
(4.8 MB raw, 1.2 MB gzip at 0.2.1; not the current engine).

**Third-party notices.** With every WASM module it serves, the page ships `THIRD_PARTY_NOTICES.md` (generated by
`tools/third-party-notices.mjs`, as `tools/npm-prepack.mjs` does for the npm packages), because MIT and Apache-2.0 require the notices for
a distribution. A check fails the build when a served module has none.

**Fonts and assets.** System fonts only, no font CDN (no third-party request). Any bundled font, icon or image has its licence recorded
next to the dataset records.

**Serving.** The static site is served with `.wasm` as `application/wasm` and a Content Security Policy that allows only its own origin
(plus `wasm-unsafe-eval` if the engine needs it); the build tests both.

**Accessibility (first version).** The tour is usable by keyboard (the viewer's keyboard navigation is the base); each step's result is
also given as a text list, since the viewers draw to canvas, WebGL or SVG (the playground's containment tree, with its `tree` and
`treeitem` roles, is a model); text contrast is checked; `prefers-reduced-motion` turns off the overview animations.

**Labels.** The bounded view is labelled on the page, for example "showing N of M nodes". The page shows the version of the engine it ships.

**Provisional.** The page marks every provisional capability as such (a label in the step, linked to its document); its own URL scheme and
layout are provisional too. Dispatch stays the only way to run an operation (CLAUDE.md), so the demo adds no graph semantics.

## 5. Rules for figures and claims

1. A performance statement on the page (a time, a size, a rate, a memory figure) links to a results file in `benchmarks/results/` that
   records machine, build and revision. No such file, no figure.
2. The page does not write "fast", "instant", "real time", "scales to N" or similar without a measurement that the sentence cites. A
   duration the visitor sees in their own browser (a stopwatch beside a step) is labelled as what it is: measured here, one run, not a result.
3. Comparisons with other engines repeat the method of `docs/comparison.md` (same input, the bounded view, one scorer, pinned versions,
   evaluation only) and link its tables; they are not condensed into a ranking. Failures stay visible, as the document reports them.
   That document measured 15 or 31 bounded views with a 150-node limit: a comparison is shown only for the views it measured, never for
   the large datasets. Other engines are links only, with no code or output on the page (elkjs is EPL-2.0 OR GPL-3.0-or-later).
4. Quality figures (crossings, bends, area) are cited from a results file with the engine version of that file. When the engine has moved
   on, the page says the figure is from an earlier version, and it shows the version of the engine it ships.
5. Provisional, opt-in and experimental features carry that word. Planned features are not shown as built.
6. Limits are stated next to the step: the bounded view of the layered layout, serial WASM, the executor's query limits.
7. A script checks the page text (section 7): every number followed by a unit (a regex over ms, s, MB, KB, nodes, edges and similar) must be on an allowlist entry that names its results file or its dataset record, and every link to `benchmarks/results/` must resolve.

## 6. Out of scope

- A server mode (backend refinement, backend-only, sessions behind a service) and its hosting: **decided separately**. The page does not
  depend on one.
- Hosting of the static site beyond the fact that it is a static site.
- User accounts, uploads of private data, storage of anything from a visit, and analytics or tracking of any kind. The page makes no
  request to a third party.
- Writes through Cypher, semantic search and the storage adapter.

## 7. Build and CI

- `apps/demo/build.sh` builds the WASM engine (as `apps/playground/build.sh` does, target `wasm32-unknown-unknown`), copies the datasets
  with their records and writes a static folder (git-ignored, like `apps/playground/generated/`).
- **Smoke test** (`apps/demo/smoke.mjs`, Node 24+): loads the built folder, runs every tour step's request through the module, checks that
  each response is valid and that the same request twice gives identical output. A browser check (as `ui-regression.mjs` does for the
  playground) walks the tour and fails on any console error.
- **Link check:** every internal link, every link into `docs/` and `benchmarks/results/`, and every dataset record must resolve. External
  links are checked in a separate, non-blocking job so an outside outage does not fail a build.
- **No isolation:** a test fails if the built page needs cross-origin isolation headers or `SharedArrayBuffer`.
- **Size budget of the WASM bundle: to be measured, not set here.** `benchmarks/results/wasm-size-20261111.md` records the engine's size
  at an earlier version (profiles, raw and gzip). The demo repeats that measurement with the modules it ships (the query-enabled engine is larger), records it in `benchmarks/results/`, and the budget is set from that result and checked in CI. Version 1: `benchmarks/results/demo-wasm-size-20261213.md` (13.1 MB raw, 3.4 MB gzip, engine 0.16.0); the budget in `apps/demo/figures.json` was set from it. Version 2: `benchmarks/results/demo-wasm-size-20261215.md` (14.5 MB raw, 3.7 MB gzip, engine 0.17.0); the budget is set from it.
- CI builds the demo on a pull request that touches `apps/demo/`, the WASM crates or the packages it uses, in the manner of the
  playground's build in `ci.yml`.

### Status of sections 4 and 7 in version 1

Built (`apps/demo/smoke.mjs`, run by `apps/demo/build.sh` and the CI job `demo`): every tour step's requests through the shipped
module with the step's checks and identical output on a second run; step 2 compares the boxes the edit did not touch before and
after and asserts the stale refusal; step 6 checks that every edge across the frontier has its member end among the members and its
other end among the stubs; no `SharedArrayBuffer` and no isolation headers in the folder; notices and licences next to the module;
the size budget; internal links, links into `docs/` and `benchmarks/results/`, and the dataset hashes (at build); the figures
allowlist (rule 7). The page carries a Content Security Policy as a `<meta>` tag, written to need only its own origin.

Built after version 1 (polish pass): a browser walk (`apps/demo/browser-walk.mjs`, run by `build.sh` and so by the CI job `demo`) that
opens the built folder in a real headless Chrome through the DevTools protocol (the client of `apps/playground/browser-checks`, no new
dependency), under `serve.mjs` and under `python3 -m http.server`, in the light and the dark theme, walks every step with its lens
buttons and drill-down, and fails on a console error or warning, an exception, a CSP violation, a failed or 4xx/5xx request, a
step that reports a failure or draws nothing, a missing hero image or intro, a broken theme toggle, and contrast below 4.5 (text) or 3
(stub boxes, edges) in the computed styles. This also covers "the Content Security Policy holds in a real browser" and `.wasm` served
by two different servers. It reproduced no failure of steps 2 to 4 on a freshly built folder; with a dataset file missing it fails
as it should. A light theme (default) with a dark one by `prefers-color-scheme` or a remembered toggle; an intro with the capabilities,
links and what the tour shows; a hero image (a Wikidata extract, CC0, laid out by the engine in the metro style and inlined at build
time; record in `datasets.json`, fetched once by `apps/demo/fetch-wikidata.mjs`).

Built later (#608 follow-ups): a lens-expression step, "A lens from a query" (`tour.json` step `lens-expression`, `"session": true`). A query
seed needs a resident session holding the graph, so a step with `"session": true` runs its requests in one engine session (`runStep` in
`tour.js`; the page's worker opens it, `smoke.mjs` uses the module's own): the first request gives the graph, the second leaves it out. Two
lenses with the seed `MATCH (n) WHERE n.id = 'f0/s0' RETURN n` on the generated code index: one hop, and two hops busiest first with a limit of 30
added. The smoke test takes the expected members and edges from a walk over the dataset (not the engine's code) and checks that a stateless
request gives the same members; the browser walk checks the summary and the seed text on screen. The page states no figure for it. Also built:
the non-blocking check of external links, `node apps/demo/check-links.mjs [--strict]`. It lists the external `href` and `src` of the built HTML
files and the repository documents the tour names, asks each once (HEAD, GET where HEAD is refused) and prints the failures. It needs the
network, so `build.sh` and CI never run it; it exits 0 whatever it finds unless `--strict` is given. The extraction and the reporting are
unit-tested without a network (`check-links.test.mjs`, run by `build.sh`).

Not built, follow-ups: a test that the page is served with `.wasm` as `application/wasm` by the real host (only two local servers are
walked); a browser other than Chrome.

## 8. Decisions on the open questions (owner, 2026-12-13)

1. **Large graph:** version 1 uses a **generated** graph (generator and seed in `benchmarks/`, deterministic) for the large steps; a
   real public graph comes later, with the record of section 3.
2. **One WASM module:** the query-enabled engine (`arqlet-engine-query.wasm`) only, built with the `wasm-size` profile. Its size is
   measured and stated on the page and in a results file (section 7).
3. **Language:** English only.
4. **UI code:** a small part of the playground's UI is copied (the copy names its origin); packages are extracted only once both the
   playground and the demo need the same code.
5. **Visitor-supplied graphs:** none in version 1.
6. **Stopwatch:** none on the page.
7. **Mobile:** desktop only, with a note on small screens.
8. **Versioning:** the page is **pinned to an engine release**. The build takes the version from the workspace (`Cargo.toml`) and the
   page shows it; the page is rebuilt for a new release.
9. **Comparison:** links only (section 5, rule 3).

## 9. Version 2: one scrolling page (accepted 2026-12-21)

Issue [#1058](https://github.com/intentweave/arqlet/issues/1058) (milestone 0.21). Owner decisions of 2026-12-21: the seven tour steps become
scroll sections of one page and the step buttons go; the Wikidata explorer of draft #706 becomes one section and is taken over file by
file onto a branch from `main` (not merged; #706 is closed afterwards); this design is approved before anything is built. Sections 3 and
5 (datasets, figures and claims) and the form of section 4 (static, browser-only, CSP, no isolation) are unchanged. This section replaces
the "the explorer leads the page" direction of the unmerged branch of #706. Provisional, like the page.

### 9.1 Shape of the page

A fixed order, each section a heading with an id (the fragment) and two to three **beats**: a beat is a short caption block. On a
desktop screen the graphic sits in a sticky stage and the captions scroll past it; the position of the page is the only state. The
page is native scrolling: no wheel capture, no scroll snapping, no scroll-jacking. On a small screen (desktop only, section 8, decision 7)
the graphic is a static picture of the first beat above the captions.

Datasets are those of version 1 (state-tcp, cloud-architecture, the generated code-index-3000, each with its record) and the Wikidata
extract of #706 (200 nodes, 506 edges, CC0, retrieved 2026-12-13; its record in `datasets.json` carries source, query text, licence and
SHA-256, and is the only record added). The 20-node extract of version 1 is replaced by it. Nothing is fetched at run time.

The tour stays data: `tour.json` gets, per step, `beats` (caption, camera target, the indices of `requests` the beat needs, the view
to show). The smoke test checks that every index and every named node exists in the answers.

### 9.2 The sections

All requests go through `dispatch` (stateless) or a worker session, as in version 1. "Fires" names the engine call; every other scroll
effect is a camera movement on geometry the page already holds.

| # | Id | Message (section 1) | Dataset | Requests |
|---|---|---|---|---|
| 0 | `top` | Whole page | Wikidata extract, advisor lines | none at run time: a static metro drawing made at build time (as the hero of version 1, `hero.mjs` kept and fed with the new extract) |
| 1 | `import` | 1 nested, deterministic, cycles | state-tcp (11/19) | `import` (limit 40), `scene` |
| 2 | `edit` | 2 local, resumable edits | cloud-architecture (34/32) | `import` (limit 100), `scene`; `add` with `expectedRevision`, `scene`; a second `add` on the old revision |
| 3 | `lenses` | 3 abstraction levels | code-index-3000 (generated) | `overview` containment, budget 150; `overview` with `containment: {split: 20}` |
| 4 | `drill-down` | 3 | code-index-3000 | `overview`, budget 40; the same with `expand: ["f0"]` |
| 5 | `query` | 4 queried in the browser | state-tcp | `import`, `scene`, `query` with `view: true` |
| 6 | `lens-expression` | 3 and 4 | code-index-3000 | in a session: `overview` with `lenses` (seed by query, `hops`, `limit`), the second request without the graph |
| 7 | `partial` | 3 partial graphs | state-tcp | `openScope` with the demand loop (`referenceBlocks`), then `expandScope` at a stub |
| 8 | `explorer` | 3 and 4 on real data | Wikidata extract | the requests of #706's four views (9.4) |

What the visitor sees and what scrolling does, per section (a beat is named b0, b1, b2; "camera" is the viewBox of the section's SVG,
a pure function of the beat and the progress inside it):

- **0 `top`.** The metro map fills the stage. Scrolling zooms from the whole map into one advisor line and then hands the stage to
  section 1. Fires nothing. Back: the camera is a function of position, so the map returns as it was.
- **1 `import`.** b0: the laid-out state machine whole, cycles visible. b1: the camera moves to the nodes of one cycle (ids named in
  `tour.json`). b2: the camera moves to one back edge and its arrowhead (logical direction). Fires `import` and `scene` once, when the
  section is one screen away (prefetch); no call at b1 and b2. Back: camera only.
- **2 `edit`.** b0: the cloud architecture, camera on `app-a`. b1: fires `add` (then `scene`) with the snapshot's revision; the new box
  appears, the others do not move (the page compares and says how many kept their place, as in version 1). b2: fires the second `add`
  on the old revision; the refusal is shown as text, not as a drawing. Snapshots are values held by the page, so scrolling back to b0
  shows the earlier answer from the cache, with no undo request, and scrolling forward again shows the cached answer: an edit is
  fired once per visit of the section.
- **3 `lenses`.** b0: containment overview, camera on the whole disc. b1: the camera zooms into one large container and the second
  answer (communities) cross-fades in. Both requests are prefetched in order (b0 first); b1 only shows the second.
- **4 `drill-down`.** b0: overview with a bounded cut (budget 40). b1: the camera zooms toward the disc `f0`; when progress in b1
  passes 0.5 it fires the `expand: ["f0"]` request (prefetched when b1 was entered, so normally already cached) and the opened
  container cross-fades in while the camera goes on into it. Back: the cut before opening returns from the cache.
- **5 `query`.** b0: the scene. b1: fires `query` (prefetched at b0); the named nodes are highlighted and the camera fits them. The
  result table stays in "Result as text". The editable box is not part of version 2.
- **6 `lens-expression`.** b0: the lens around one symbol, one hop; camera on the seed. b1: the lens with two hops, busiest first, 30
  added, the camera zooms out to fit it; the page says the expansion stopped at its limit. The graph is sent once, in the first request
  of the session.
- **7 `partial`.** b0: the scope around one anchor with its open ends; camera on the anchor. b1: fires `expandScope` at one open end;
  new members appear, the earlier ones stay; the camera fits the grown scope. The picture is the engine's scene with open ends
  (#447), replacing the ring drawing of version 1 (9.5 lists the cost and the fallback).
- **8 `explorer`.** Not pinned and not scroll-driven: a normal section with its own controls (a tool, not a story). Scrolling only moves
  it in and out of view; its state (aspects, lens, selection, the open session) is held while the page is scrolled away. On entry the
  camera fits the drawing once.

Limits stay next to every section (budgets, bounded view, serial WASM, executor limits), as in version 1. The captions keep the
word "provisional" where the step does (rule 5).

### 9.3 How scrolling drives the engine

- **Position is the state.** A scroll controller reads, once per animation frame and only while a section intersects the viewport
  (`IntersectionObserver`), which beat is current and the progress inside it. A scroll event handler only sets a flag; it never calls
  the engine and never lays out. The camera is applied only when its value changed by more than a small epsilon.
- **Requests fire at beats, not at pixels.** A beat becomes current when it has held for a dwell of about 150 ms (so a fast scroll
  through the page runs nothing for the sections it passes) with a hysteresis of about 10% of a beat's height at its borders (no
  flicker at a boundary). The values are parameters to be tuned in the build; no figure here is measured. At most one request chain per
  section is in flight; when the current beat changes, the pending chain is dropped and the new one starts.
- **Prefetch one beat ahead.** When a beat becomes current, the requests of the next beat of the same section run when the worker is idle,
  so a beat's answer is normally cached before its caption arrives. Prefetch does not cross sections except for the first requests of the
  next section when that section is one screen away.
- **Answers are cached by (section, beat).** Requests are deterministic (identical output on a second run, as the smoke test checks), so
  a cached answer equals a recomputed one. The cache holds the sections' answers for the page's life; code-index overviews are the
  largest, and their size is checked when built, not claimed here.
- **Stale results.** Each request chain carries the section visit and the beat it was fired for. An answer is drawn only if both are still
  current (the page's existing `token` rule, CLAUDE.md); otherwise it is discarded, never applied, and the cache keeps it only if its
  request is still valid for its own beat. A session answer additionally carries its `revision` and layout version; the edit section's
  second `add` carries `expectedRevision` and its refusal is part of the content. The engine cannot cancel a running request, so nothing on
  the scroll path may be long: the explorer's organic drawing is out (9.5).
- **Sessions.** One worker (the tour's). One resident session per dataset that needs one: code-index-3000 (sections 3, 4 and 6 share it; the
  graph is sent once), the scope of section 7, and the explorer's. A session opens when its first section is one screen away and closes when
  all its sections are two screens away, or at `pagehide`; answers already cached survive it, so scrolling back needs no session unless
  the visitor interacts. Stateless sections (1, 2, 5) hold no session.
- **`prefers-reduced-motion`.** No interpolation: the camera jumps to the keyframe of the beat, the cross-fades are cuts (morph
  duration 0), smooth scrolling for fragment links is off, and the stage is not pinned (the captions and the graphic of a beat
  stand side by side). Beats are then selected by the captions entering the viewport, not by progress.
- **Keyboard and assistive technology.** Scrolling is the browser's (arrow keys, Space, Page Down, Home, End all work); focus is never
  moved by scrolling. A skip list `nav` offers the eight sections as links. Each section has Previous and Next beat buttons that scroll
  to the beat's caption (so nothing needs a wheel). The graphic is focusable; the viewer's keys (arrows pan, `+` `-` zoom) act only
  while it has focus, and `Escape` returns the focus to the section heading. The text list and the summary of version 1 stay; the
  `aria-live` summary is updated once when a beat settles, not while scrolling. Contrast and the CSP rules of section 4 hold.
- **Fragments and history.** `#import`, `#edit`, `#lenses`, `#drill-down`, `#query`, `#lens-expression`, `#partial` (the step ids of
  version 1, so old links work) and `#explorer`, `#top`. A fragment link or a reload scrolls to the section start (b0); the state is
  computed from the position once scroll restoration has finished. The address is updated with `history.replaceState` when a section
  settles (not on every scroll, no history entry per section). Back and forward use the browser's scroll restoration.

### 9.4 Taking over the explorer of #706

By file, from `origin/demo-wikidata-explorer`, onto a branch from `main`; the files are copied (`git show`), the branch is not merged.

- **Taken over, adapted:** `explorer.js` (835 lines), `explorer-model.js`, `explorer-style.js`, `explorer.json`, `engine-host.js` (the
  worker with sessions; the page's own `demo.js` worker code moves into it, one worker for the whole page), `explorer-smoke.mjs`,
  `data/wikidata-physicists.json`, `data/wikidata-physicists-years.json`, `data/wikidata-queries.sparql`, `fetch-wikidata.mjs`, the
  dataset records in `datasets.json`, the explorer's rules in `demo.css`, `build.mjs` and `smoke.mjs` (the file lists and the call of
  `explorerSmoke`), the explorer part of `browser-walk.mjs`, and `packages/viewer/navigation.js` with its `.d.ts` and README line (the
  `wheel: 'modifier'` option, `keys`, `limits`: the plain wheel scrolls the page, the pinch zooms).
- **Changed on the way:** the workarounds that closed issues made unnecessary are removed after a check against the current engine
  (overlays by an aspect without moving the rest, #1037; refusal of unknown `hide` keys, #1039; route ends with `auto`, #720, so the
  forced `lr` is re-tested; label geometry and box size by rows, #712 and #725; lens subgraph and group by relation, #657 and #711;
  open ends by edge type, #716; collapse positions and lanes, #727; the metro map of several components, #717). Each removal keeps its
  assertion in `explorer-smoke.mjs`. Views that need a gap still open are labelled or dropped (9.5). The four views stay: Network,
  Lineages, Lenses, Around a person.
- **Dropped:** `apps/demo/GAPS.md` (outdated; the open gaps are the table in 9.5 and their issues), the "explorer on top" text and the
  tour changes of the branch (`tour.json`, `tour.js`, `index.html`, `demo.js` diffs: the tour steps on query and partial stay, so
  the branch's shortening of the tour is not taken), its ADR section 9 text and `docs/specification.md` line (replaced by this section),
  `CHANGELOG.md` (a file under `changes/unreleased/` instead), and the removal of `hero.mjs`.
- **Order of work.** The explorer as a section comes after the scroll controller, since it needs only a normal section and the shared
  worker; it can ship before the tour sections are converted.

### 9.5 Missing capabilities

Size: S under a day of work, M a few days, L more. "Needed" says whether the page can ship without it. Issues in the table were read
on 2026-12-21; a missing number means none exists and one would be filed under #1058 once this design is approved.

| Item | Layer | Issue | Size | Ship without it? |
|---|---|---|---|---|
| Scroll controller: beats, progress, dwell and hysteresis, caching by (section, beat), stale discard, camera path (keyframes from node ids or bounds, easing, reduced-motion jump) | page | none | M | No: the core of the page |
| Camera on SVG (`viewBox` from the boxes of named nodes, margin, interpolation) | page | none | S | No; it is the page's own code, no viewer change |
| Wheel passes to the page unless a modifier is held, for `bindSceneNavigation`, the overview navigation and `createZoomViewer`; `bindNavigation` has it on the branch of #706 | viewer | none | S to M | Yes: the SVG sections need only `bindNavigation`; the GPU viewers are not used in version 2 |
| Labels and detail by scale in `renderSvg` (hide labels below a legible size, show them on zoom) | viewer | none | M | Yes: beats choose camera targets where labels are legible |
| SVG overview renderer and a static overview image (the overview has only the GPU renderer; the page draws its own discs) | viewer | #295 (open, 0.21; covers scenes, and overviews) | M | Yes: the page keeps its own SVG discs, as in version 1; with no WebGL nothing else is needed |
| Request cancellation inside the engine (a running request cannot be stopped; the page discards) | engine | none | L | Yes: nothing long on the scroll path |
| Section 7 as an engine scene with open ends instead of the ring drawing | page | #447, #448 (closed) | M | Yes: keep the ring drawing, with the expansion as the beat |
| Overview edge and reference routes instead of straight lines | engine | #1042 (open, 0.21) | M | Yes: straight lines, labelled as such (sections 3, 4, 6 and the Lenses view) |
| Edge labels once per bundle; labels switched on without moving the drawing | engine | #1040 (open, 0.21) | M | Yes: labels off in the explorer's Network view or shown with the move said |
| Organic drawing in the explorer: import time, with a grouping, no repair rounds | engine | #722, #724, #398 (open, 0.21) | L | Yes: organic is not offered (it is slow enough to block the one worker; #722) |
| A dense layered view with all aspects on is a hairball: bundling, channel groups | engine | #718 (open, 0.21) | L | Yes: selection and highlight of neighbours; aspects off by default |
| Time on edges (employer and education periods; order a lineage by time) | engine | #715 (open, backlog) | L | Yes: no time view, as in #706 |
| Explorer rebuilt on the closed engine issues (overlays #1037, #1039, #720, #712, #725, #657, #711, #727, #717) | page | those | M | No: part of the take-over (9.4) |
| Scroll helpers and `prefers-reduced-motion` emulation in the browser walk (wheel or `scrollTo`, `Emulation.setEmulatedMedia`) | tests | none | S | No |
| Posters of beat 0 per section for no script and for print (build-time SVG of the scene) | page | #295 (scene part exists as `sceneToSvg`) | S | Yes |

### 9.6 Acceptance criteria

The page has `data-section` and `data-beat` on the stage and `data-camera` (the viewBox) so the walk can read them. In `smoke.mjs` (Node,
no browser) each section's requests, with the checks of its step, run through the shipped module with identical output on a second run, as
today. In `browser-walk.mjs` the walk scrolls with `scrollTo` and with wheel events, with the light and the dark theme and, in a second
pass, with `prefers-reduced-motion: reduce`, and fails on a console message, CSP violation or failed request as today.

- **All sections.** Loading `#<id>` shows that section's heading in the viewport and `data-section=<id>`; scrolling to b1 and back to b0
  gives the same `data-camera` and the same drawing (identical SVG text) as the first visit; no engine request is sent while a burst of scroll
  events passes over a section (counted at the worker); with reduced motion the camera has only the keyframe values;
  Tab reaches the skip list, the beat buttons and the graphic in that order; Escape in the graphic returns the focus to the heading.
- **`top`.** The inlined drawing is present with no engine request at all; its record is the extract's.
- **`import`.** Smoke: `import` and `scene` ok, at least 11 boxes and 19 routes (the graph has cycles). Walk: b1
  camera box contains the ids named for the cycle; one `import` and one `scene` in total across b0 to b2.
- **`edit`.** Smoke: the edit makes revision 1; at least 20 unchanged boxes keep position and size; the second `add` is refused.
  Walk: no `add` before b1 and none before b2 for the refused one; the text shows the count of kept boxes and the refusal; scrolling back
  to b0 and on to b1 sends no second `add`.
- **`lenses`.** Smoke: first answer 150 nodes and no communities, second at least one community. Walk: b1 shows the second answer after
  the cross-fade (none with reduced motion); both buttons or beats work.
- **`drill-down`.** Smoke: shown 40 with at least one collapsed container; with `expand: ["f0"]` shown 39. Walk: the expand request is
  sent once, only after b1; the discs after it differ from those before; scrolling back restores the discs before.
- **`query`.** Smoke: at least one row and two nodes. Walk: `query` is sent at b0 or b1, not before the section is one screen away;
  the highlighted nodes equal the answer's `shown.nodes`; the camera contains them.
- **`lens-expression`.** Smoke: first lens 19 nodes, second 31 and its bound reached; only the first request carries the graph. Walk:
  one session opened, closed when the section is two screens away (counted at the worker), the summary names the limit.
- **`partial`.** Smoke: incomplete scope with at least one stub; every edge across the frontier has its member end among the members
  and its other end among the stubs; after `expandScope` the earlier members are still there with their positions. Walk: expanding
  once at b1, not at b0.
- **`explorer`.** Smoke: `explorerSmoke` of the branch (kinds per aspect, stale filter refused, positions kept by an overlay, prepared
  questions' rows against an independent reading of the file, references per lens, the held person, the scope with open ends). Walk:
  each of the four views draws, aspects change the drawing, an open end opens, a plain wheel over the drawing scrolls the page and
  ctrl-wheel zooms it, state survives scrolling away and back, no console message.
- **Page.** No `SharedArrayBuffer` and no isolation headers; the size budget; the figures allowlist (rule 7) over the new captions;
  every internal link and fragment resolves; `sh apps/demo/build.sh` stays the one command.

### 9.7 Open questions for the owner, each with a recommendation

**Decided (owner, 2026-12-21):** all eight recommendations below are accepted. Of the items the page can ship without (9.5),
#1040 (edge labels per bundle, labels on without moving) and #1042 (overview routes) are built in 0.21, so the explorer and the
lens sections use them once they land; the others keep their fallbacks.

1. **Where does the explorer go?** The branch of #706 put it first. Recommend: last section, after the tour, with a link in the top
   navigation. The tour is the story; the explorer is the tool the story ends in, and it is the one section that is not scroll-driven.
2. **One worker or two?** Recommend one, with the organic drawing dropped from the explorer (#722, #724). Two workers double the module's memory for a
   page that has no long request left once organic is gone. Revisit when #722 is closed.
3. **Camera in SVG or the GPU viewers?** Recommend SVG `viewBox` for all sections in version 2: the views are bounded (at most 150 nodes
   in a drawing, 200 in the explorer), it needs no viewer change, and reduced motion and print are simple. The zoom viewer with its
   hand-over from overview to scene (#306) is the follow-up when a section needs more than the bound.
4. **Keep the ring drawing of step 7 or draw the scope as an engine scene?** Recommend the engine scene with open ends (the explorer's
   Around view already does it), so the page places nothing; ship with the ring drawing if it slips.
5. **Order of work: is the take-over of the explorer first?** Recommend the explorer first (it exists, and 9.4 is a copy and a
   check against the closed issues), then the scroll controller with sections 1 to 8 converted one at a time, each behind its own
   acceptance test; the page can be published after each.
6. **Editable query box and extra prepared queries.** Recommend none in version 2; the explorer's prepared questions suffice.
7. **Scroll length.** Each section about two to three screens. Recommend this and a review by the owner on the built page, since the
   right length cannot be measured and is a matter of taste.
8. **Hero.** Recommend a build-time metro drawing from the new extract (section 0) rather than dropping it: it is the page's one picture
   before any request runs.

### 9.8 Visual language and transitions (accepted 2026-12-21)

Issue #1058; owner direction of 2026-12-21; not accepted. It changes how 9.2 is drawn, not what it fires. The direction: a
large-format product page on which **one object persists and transforms through the whole scroll**: large surfaces, very large type,
little text per screen, monochrome with sections alternating light and dark, hairline grid lines with small "+" markers at the
crossings, the object first whole, then zoomed and cropped, then as a thin white line drawing on black, then variants side by side in
cards. Everything below is provisional, in the page and in `packages/viewer`; no figure is a measurement, and the engine changes only
where marked.

**1. The continuous object and the hand-over.**

- **The object is one new hand-authored graph, `arqlet-object`**, about 50 nodes and 70 edges, three levels of containers (four to
  six top-level groups), kinds in three or four values, one feedback cycle through two groups, one self-loop, one pair of parallel
  edges, labels of at most 18 characters. It stays inside the 150-node bound of 9.3 with room, and `renderSvg` draws it with plain
  elements. Its record is the repository's licence, source `hand-authored (apps/demo/data/arqlet-object.json)`, SHA-256 and import
  options in `datasets.json`, node and edge counts of the file; no third-party data. Hand-authored, so there is no generator and no
  seed; the section 3 labels apply ("hand-authored"). Reusing `cloud-architecture` (34/32, nested, but no cycle) is the fallback
  (question 1).
- **Sections on the object:** `top`, `import`, a new `strategies`, `edit`, `drill-down` (b0 and b1), `query`. The layered answer is
  imported once and kept; the other drawings are answers to `strategy` requests on the same graph (9.2's rule: all through `dispatch`).
- **Sections that keep another dataset:** `lenses`, `lens-expression` and the third beat of `drill-down` (code-index-3000: 3000 nodes
  cannot be drawn as one SVG), `partial` (state-tcp, which the scope operations are shown on) and `explorer` (Wikidata extract). The
  object is not needed there; what is needed is a **hand-over that says so**. At the end of the object's last section the drawing
  collapses to its group discs (a collapse the engine already answers) and the caption says that the next graph is larger; the stage
  cuts, with no morph between unrelated graphs (a morph between datasets would suggest a correspondence that does not exist), to the
  disc overview of the next dataset, which is drawn in the same style tokens so the surface does not change. The visitor therefore
  sees the same visual language, not the same nodes.
- **`top`:** the object drawn whole at build time (`sceneToSvg`, as `hero.mjs` does today with the extract), replacing the metro map of
  the extract as the first picture. The Wikidata metro drawing becomes the poster of `explorer` (9.5, last row). Question 2.

**2. Per section: transition, what is seen, scrolling back.** A transition is from one scene (an answer already cached) to another.
"Camera" is the viewBox of 9.3. All transitions are functions of the scroll progress inside the beat (below, 3): scrolling back
plays them in reverse, and no engine call happens on the way back (the cache of 9.3 holds both ends).

| Section | Theme | From scene to scene | The visitor sees | Back |
|---|---|---|---|---|
| `top` | light | none; whole object, then the camera crops to one group | the whole drawing on white, one very large line of type, grid with "+" markers; the group fills the stage | camera only |
| `import` | dark | layered object to the same scene in line-drawing style | the fills fade, strokes thin to hairlines, white on black; the camera moves to the cycle and then to one back edge with its arrowhead | style and camera only |
| `strategies` (new, 1b) | light | layered, organic, octilinear (three `strategy` answers of the same graph) | nodes glide to their places in the next drawing, edges are straight lines while they move and become routes when they arrive; at the end three small cards show the three drawings side by side with their names | the reverse glide |
| `edit` | dark | scene at revision 0, scene at revision 1 (`add`) | one box grows in at its place and every other box stays where it is (the page counts them, as in 9.2); the refused second `add` is text | cached scene at b0, no undo request |
| `drill-down` b0-b1 | light | collapsed containers, one container expanded (`expand`) | the children grow out of the container's box, the siblings keep their places; collapsing folds the children back into the box | the same, reversed |
| `drill-down` b2 and `lenses` | dark | object collapsed to group discs, then the overview of code-index-3000 | the hand-over (1): a cut at the end of the beat, then the discs of the larger graph; the lens answer cross-fades as in 9.2 | cut back at the same progress |
| `query` | dark | full drawing to line drawing where only the hits stay bright | the whole object is dimmed to a faint hairline, the rows' nodes and the edges between them are bright; the camera fits them | style only |
| `lens-expression`, `partial`, `explorer` | light, dark, light | as 9.2 (code-index-3000, state-tcp, Wikidata extract) | the same tokens and grid; no morph; the explorer is a tool, not a story | as 9.2 |

Themes alternate down the page (light, dark, light, dark, ...), so a section boundary is a change of surface; the stage of a section
is one theme from its first to its last beat, and a transition inside a section never changes the theme.

The three strategy answers of `strategies` are three `strategy` requests on the session, fired once as a chain when the section is
one screen away (prefetch rule of 9.3); the engine does **not** keep places across strategies (#749), so the glide is the viewer's
interpolation of two independent layouts (see 4), not an engine guarantee, and the caption says "same graph, three drawings", not
"the layout moves".

**3. The scene transition in the viewer** (new module `packages/viewer/scene-transition.js` with a hand-written `.d.ts`; provisional).

```
sceneTransition(from: Scene, to: Scene, options?: TransitionOptions): SceneTransition
SceneTransition.at(t: number): Scene        // a pure function of t in [0, 1]; t = 0 is `from`, t = 1 is `to` (deep-equal)
renderSvg(host, transition.at(t), options)  // the existing drawing; an intermediate scene is an ordinary Scene
```

The intermediate `Scene` is what `renderSvg` already draws, so there is **one renderer** and the transition adds no second drawing
path. With `keyed: true` (existing) only elements whose markup changed are replaced, which is what a drag uses today.

- **Matching by id.** Nodes (leaves and containers) by `id`; routes by route `id`; an element only in `from` is *leaving*, only in `to`
  *entering*. The match is on ids of the two scenes as the engine answered them; no heuristic matching by label or position.
- **Bounds.** A matched node's `bounds` (x, y, width, height) interpolate linearly after the alignment of 4, with the easing below.
  Container bounds interpolate like leaves, so a container that grows pushes its frame out while its children enter.
- **Entering and leaving children.** An entering node has no `from` bounds: its start bounds are a box of its own size, centred in the
  box of its **nearest visible ancestor in `from`** (the nearest ancestor by `parentId` that exists in `from`, which for an expand is
  the container that was collapsed: the ancestor's own `bounds` in `from`, scaled to zero area at its centre when the node has no
  visible ancestor, which is a fade-in in place). It grows to its `to` bounds. A leaving node ends in the same way in the box of its
  nearest visible ancestor in `to`, which for a collapse is the box it folds into. Opacity runs with the growth, so a child is not
  drawn at full size outside its ancestor. Grow and fold are the same function mirrored, so scrolling back is exact.
- **Collapsed containers and aggregated edges.** A collapsed container (`collapsed: true`) and its expanded form share an `id`, so
  they match and the box resizes. An aggregate route (`aggregate`, `members`) that exists on only one side is entering or leaving as
  any route; when its endpoint nodes both match, its ends follow the endpoints. Aggregates are not split into their members during
  the transition (that would need member geometry the collapsed scene does not hold): they fade as the children enter.
- **Edges in motion and at rest.** The idea of ADR 0060 (proposed: straight lines in motion, routes at rest) applies without any
  engine change: for `0 < t < 1` a matched route is drawn as a **straight segment between the (clipped) borders of its interpolated
  endpoints**, or, where both ends have the same number of route points (a same-strategy move such as an edit), as the polyline of
  linearly interpolated points; at `t = 0` and `t = 1` it is exactly the engine's route, so the drawing at rest is the engine's, byte
  for byte. The straight segment is drawn with the route's style, thin, and logical direction is kept (the arrowhead is on the
  target end of the logical edge, as in every output); self-loops keep their loop, scaled with the node. Routes with more than a
  few points are not resampled in version 2 (a straight line in motion is cheap and honest; resampling is a later refinement,
  question 5).
- **Timing is a pure function of scroll progress.** The page maps the progress `p` of a beat (9.3) to `t = ease(clamp((p - a) / (b -
  a)))` with `a` and `b` the transition's window inside the beat (for example the middle of the beat, so the beat starts and ends at
  rest: a caption is read over a complete drawing, never a half-moved one) and `ease` a smoothstep. There is no time, no
  `requestAnimationFrame` loop of the transition's own and no state: the same `p` gives the same scene, which makes the walk (9.6)
  deterministic and scrolling back exact. The window and the easing are parameters, not measured values.
- **Reduced motion: cut.** With `prefers-reduced-motion: reduce` the page does not call `at` with an intermediate `t`: the drawing
  is `from` before the beat's switch and `to` after it (9.3: the jump). The API has no motion of its own to switch off.
- **Provisional.** The module name, `TransitionOptions` (`ease`, `routes: "straight" | "interpolate"`, `align`, see 4), the grow and
  fold rule and the straight line in motion. Non-goals: morphs between unrelated graphs, labels flying between boxes (labels of
  matched nodes stay at the box centre; the label of an entering node fades), animation of the GPU viewers, any call into the engine.
  The scene contract (`packages/contracts`) is unchanged; a scene built by the transition is not a contract value (no `revision`; it
  is a drawing, never stored or sent), which the `.d.ts` says.

**4. Aligning two layouts so the camera does not jump.** Two answers for the same graph have independent origins and sizes. The
viewer aligns `to` onto `from` before interpolating, in this order of preference, chosen by `options.align`:

1. `{anchor: nodeId}`: translate `to` so that the node's box centre is the same in both. Used where one node is the subject (the
   edit section: the new node is entering, the anchor is a node the caption names, normally the edited one's neighbour). Same
   strategy and an engine that keeps places (edit, expand): the offset is zero and the alignment changes nothing.
2. `"shared"` (default): a translation and a uniform scale that fit the shared nodes' centres of `to` onto those of `from` by least
   squares over the matched leaves (closed form for a translation and one scale; no rotation, so the drawing is never turned). With
   fewer than two shared leaves it falls back to the centroid of all matched boxes.
3. `"none"`: no alignment (the explicit case, and the default for a transition inside one answer).

The **camera** is not interpolated in scene space by the viewer; the page's camera (9.3) is a viewBox keyed to the beats. It computes
the box of the node set a beat names in the *aligned* scene `to`, so a beat that follows a transition looks at the same nodes the
previous beat showed. A pure function of the two scenes and the options, tested on fixtures (5, table). The alignment is not a layout
claim: shared nodes may move relative to each other (strategies differ), which is the point of the glide.

**5. Style tokens and themes for `renderSvg`.** The viewer already has `style.js` (`StyleSheet`: `theme` tokens over `DEFAULT_THEME`,
`rules`, `palette`, `font`). The proposal adds, in the same module and without a change to the default:

- **Theme sheets `MONO_LIGHT` and `MONO_DARK`** (exports of `style.js`): `StyleSheet` values that set every token of `StyleTheme` to a
  neutral scale (background and surface shades, one ink, one accent that is a shade, not a hue); the fills of `leafFill`, `frameFill`
  and `selectedFill` are the surface, the strokes are the ink. The highlight is a stroke weight and ink, not a colour, so the
  monochrome holds for the whole page.
- **A line-drawing mode `lineDrawing: true`** (an option of the style sheet): no fills (fill `none` for leaves and containers, the
  page surface shows through), hairline strokes (a `strokeWidth` in scene units that stays 1 px at the page's scale through
  `vector-effect: non-scaling-stroke`), no shadows, labels in the ink. Arrowheads stay filled (a hollow arrowhead is unreadable).
- **Highlight and dim:** the existing `faded` of `SceneNode` (focus set, #843) dims a node; the rule is extended so the sheet can
  say how much (`dimOpacity`, default as today), and a style rule on `[faded]` and a `highlight` set in the options (ids) apply the
  bright and the dim states by id, so the `query` section sets the highlight from the answer's `shown.nodes`. Routes follow their
  endpoints (bright between two highlighted nodes, dim otherwise).
- **Label visibility by scale** (9.5's "labels and detail by scale", M, not a blocker): `labels: {minSize}` hides a label whose drawn
  height (font size times the page's scale) is below `minSize`, and a container's title stays longer than a leaf's. With the camera
  of a beat on a group, labels appear as the camera arrives, which is also what keeps the whole-object picture quiet.
- **Typography scale:** the viewer's text sizes are scene units (font size in the style), so the page sets only the family
  (`font`, existing) and the size classes in CSS for the page's type; the drawing's type scales with the scene, not with the
  page's headline sizes. The scale of the page (below, 6) is therefore independent of the drawing's.
- **How the page sets them: both, by role.** Colours come from **CSS custom properties** on the section (`--ink`, `--surface`,
  `--hair`, `--accent`), read once per theme change (`getComputedStyle`) into the sheet and passed as options: the SVG has the
  colours as attributes today and a property indirection in the drawing would make `sceneToSvg` and the export depend on the page's
  CSS. Mode switches (`lineDrawing`, `highlight`, label threshold) are **options**, since they are not styling that a stylesheet
  can express (a set of ids; a scale threshold). `themechange` (existing, `theme.js`) re-draws the visible stages.
- **The default stays the same:** with no sheet or `style: undefined`, `renderSvg` draws as today (`isDefault`); the golden
  files (`golden.test.mjs`) and `svg-export` do not change; the new sheets are opt-in values, tested next to the golden tests.

**6. The page's visual system: plain CSS** (`apps/demo/demo.css`, no framework, no external font, no image of its own).

- **Grid.** A page-wide hairline grid made of CSS `background` gradients or a few absolutely placed rules (1 px, the `--hair` colour
  at low contrast), a small "+" at selected crossings (a pseudo-element with a CSS-drawn cross), purely decorative
  (`aria-hidden`, no text). The grid is the layout: sections are rows of the grid; captions sit in fixed columns.
- **Type.** One system font stack (no download, CSP of section 4 unchanged); a scale of a few sizes by `clamp()` in CSS from a small
  size for captions to a very large size for the section line (one short line per section, at most about eight words, the rest in
  the beats). Weights: two. Line lengths bounded by a column width.
- **Light and dark sections** by `data-tone="light|dark"` on each section, setting the custom properties; the sticky stage reads the
  tone of its section. The page's own light/dark toggle of `theme.js` is kept for the **default**: tone alternation is a property of
  the sections, and the toggle swaps which tone the *first* section has (the alternation stays), question 4.
- **Accessibility.** Contrast of body text and of the drawing's ink against its surface at least 4.5:1 and of hairlines and the
  "+" markers decorative only (they carry no information); the drawing's dim state keeps the dimmed ink at least 3:1 where the
  dimmed nodes still carry labels the visitor may need (a check on the computed colours in the walk). A visible focus ring (a 2 px
  outline in the ink, offset, never removed) on links, beat buttons and the graphic. `prefers-reduced-motion: reduce`: no
  transition (3), no pinned stage, grid unchanged. `forced-colors`: the drawing uses system colours through the existing
  `currentColor` fallbacks of the sheet, checked in the walk's emulation if available. The text list and the `aria-live` summary of 9.3
  stay: the drawing's transitions are not announced.

**7. New work items.** Layer: engine, viewer, page. Size as in 9.5. "Engine change": none is proposed; the one place one could
help (keeping places across strategies, #749) is not required.

| Item | Layer | Size | Depends on | Acceptance check |
|---|---|---|---|---|
| Scene transition: match by id, grow and fold, aggregates, straight routes in motion, `at(t)` | viewer | M | none | `packages/viewer/scene-transition.test.mjs`: `at(0)` and `at(1)` deep-equal `from` and `to` on fixtures (expand, collapse, edit, strategy change); every id of `from` or `to` is in `at(0.5)`; an entering child's bounds at `t` near 0 lie inside its ancestor's `from` box; routes at `t` in (0,1) keep source and target ids and direction; same inputs give the same output |
| Layout alignment (anchor, shared fit, centroid fallback) | viewer | S | scene transition | same test file: two layouts of one graph with a known offset and scale are aligned back; fewer than two shared leaves falls back; no rotation |
| Style sheets `MONO_LIGHT`, `MONO_DARK`, `lineDrawing`, `highlight`, `dimOpacity`, label threshold | viewer | M | none (label threshold: 9.5's M item) | `style.test.mjs` and `golden.test.mjs`: default output unchanged byte for byte; the new sheets give no fill in line mode, the highlighted ids bright and the others dim; `svg-export.test.mjs` keeps the same elements; contrast of the sheets' ink and surface computed in the test |
| Reduced-motion and progress mapping `t(p)` (pure function with window and easing) | page | S | scene transition | a unit test on the function (monotone, 0 at the beat's start, 1 at its end, clamp); `browser-walk.mjs`: with reduced motion `data-camera` takes only keyframe values and no intermediate scene is drawn |
| Page visual system: grid, "+" markers, type scale, tones, focus ring | page | S-M | none | `smoke.mjs`: every section has `data-tone`, tones alternate; `browser-walk.mjs`: focus ring visible on Tab stops, contrast of text against surface at least 4.5:1 in both tones, no external request, CSP clean |
| Dataset `arqlet-object` (hand-authored, record) | page | S | none | `smoke.mjs`: record present with SHA-256 matching the file; imports with cycle, self-loop, parallel edges, at least two container levels; `strategy` answers for layered, organic and octilinear have the same node ids |
| Section `strategies` and its `tour.json` beats; hand-over beats at the end of `drill-down` | page | M | scene transition, dataset, style sheets | `smoke.mjs`: the three answers' ids are equal; `browser-walk.mjs`: the sections' stage scene at b2 equals the third answer; no engine request during the glide |
| Posters (9.5) for the new look: build-time SVG of beat 0 in each tone | page | S | style sheets | the poster of `top` exists with no script; link and size checks |
| (Later) resampled polylines in motion; places kept across strategies (#749) | viewer, engine | M, L | scene transition | not needed for version 2; no acceptance until chosen |

**Decided (owner, 2026-12-21):** all eight recommendations below are accepted. One change to the palette: the page need not be
black and white. The theme sheets are token sets, so besides the monochrome pair the page may use a colour gradient of its own
(for the surfaces, the highlight or the sections' tones); it must not imitate a well-known brand's gradient. The palette is chosen
on the built page with the owner; the tests check contrast whatever the palette.

**8. Open questions for the owner, each with a recommendation.**

1. **The object: a new hand-authored graph or `cloud-architecture`?** Recommend the new `arqlet-object`, built to show cycles,
   self-loops, parallel edges, nesting and three kinds in one drawing, so one object carries every message. `cloud-architecture` is
   the fallback and costs less, but it has no cycle, so `import` would need another graph.
2. **`top` shows the object, not the Wikidata metro map.** Recommend yes: the object is the page's subject, and the metro map
   moves to the explorer as its poster (and as `octilinear` in `strategies`).
3. **Is `strategies` a new section (1b) or a beat of `import`?** Recommend a section: it is the place where the visitor sees the one
   object change drawing, and it needs its own cards. It adds one to the nine sections of 9.2 and changes 9.7's length estimate.
4. **Does the visitor's light/dark toggle stay?** Recommend yes, as the choice of which tone the first section has (alternation is
   fixed), so both sets of colours are tested and an owner's choice of surface is kept.
5. **Straight lines in motion, or resampled polylines?** Recommend straight lines in version 2 (cheap, honest, and the same idea as
   ADR 0060), resampled polylines only if the walk shows the jump at the end of the glide to be distracting.
6. **Hand-over to the larger graphs: a cut or a zoom-out through the discs?** Recommend the cut after the collapse to discs: the
   object collapsed to its group discs and then the larger graph's discs are visually the same form, and no morph claims a
   correspondence that does not exist.
7. **Very large type: how many words per screen?** Recommend one line of at most about eight words per section plus the beats'
   captions of at most two short sentences; the text list of 9.3 carries the rest. The figures allowlist (rule 7) runs over all of it.
8. **Does 9.8 replace 9.2's dataset column, or sit beside it?** Recommend that, once accepted, 9.2's table is updated in the same
   change (sections `top`, `import`, `edit`, `query` and the start of `drill-down` on `arqlet-object`); until then 9.2 stands.

### 9.9 As built (#1058, first slices; provisional)

Built in the order of decision 5: the explorer, then the scroll controller, then the seven sections and the map.

- **Explorer taken over** file by file as 9.4 says (`explorer.js`, `explorer-model.js`, `explorer-style.js`, `explorer.json`, `engine-host.js`, `explorer-smoke.mjs`,
  the Wikidata data with its records, `fetch-wikidata.mjs`, the explorer rules of `demo.css`, `navigation.js` of the viewer); not taken: `GAPS.md`, the
  branch's changelog, ADR text, tour shortening and the removal of `hero.mjs`. Re-checked against the engine: the free direction (#720) works, so the page
  sends the extract's own `auto` and the forced `lr` is gone; `overlayAdd` (#1037) keeps every box in place when it is
  asked of a view whose hidden kept their room (checked in `explorer-smoke.mjs`, tolerance 0), but asked of a view that was laid out without what is hidden
  (the compact view the page shows) it did not finish within 30 s of CPU time for 38 edges in the shipped module (one run, loaded machine, not a
  measurement; to be filed against #1037), and the engine refuses it on grouped views and on a graph with `buses`; so every aspect change stays a `filter`
  and "keep every position" is not offered; the organic drawing is removed (9.5). Found on the way: `appearance.openEnds: true` is refused by the current engine (a level: `"all"`), and with
  `"all"` the scene draws stubs as greyed nodes (`scene.stubs`) and no `openEnds` list, so the Around view and section 7 draw stubs and open them by a press.
  Not removed because the gaps are open: labels per bundle and labels without moving (#1040), overview routes (#1042), time on edges (#715).
- **Scroll controller** (`scroll.js`): position from the caption rectangles, beat tracker with dwell (150 ms) and hysteresis (10 %), camera keyframes per beat
  with a hold and an eased move, a jump with reduced motion; the DOM loop runs while a section is on screen, a scroll event only sets a flag.
  `scroll.test.mjs` tests the pure parts.
- **Sections** are data (`tour.json` `beats`: caption, `show`, `needs`, `prefetch`, `camera`, `switch`), built by `story.js` and drawn by `views.js`.
  Differences from the plan above, all deliberate: sections 3, 4 and 6 do not share one session (sections 3 and 4 are stateless requests, section 6 holds its own
  session), and the engine's scene with open ends is used in section 7 (the ring drawing is gone). After `expandScope` the engine lays the scope out again:
  the earlier members stay in the scope but do not keep their positions (0 of 5 in the build run), so the beat says so with a count instead of promising it.
  Overview edges are straight lines (hook for #1042 in `views.js`); the explorer's labels hook for #1040 is in `explorer.js`. No simulation code (#888).
- **Found on the way.** An `svg` element has no `hidden` property: the page sets the attribute and `demo.css` hides it (`svg.drawing[hidden]`). The hero
  picture's 200 stations are no tab stops (they stood before the first beat button). With `prefers-reduced-motion` the stage stays pinned and the camera
  jumps; an unpinned layout made the position meaningless (all beats at once under the middle line). `python3 -m http.server` resets connections when the
  page asks for its twenty modules at once (listen backlog 5), so the walk starts it with a backlog of 128. A filter continued from a filtered snapshot left
  route ends 3 units off their boxes with the free direction, so the explorer filters from the import every time.
- **Checks:** `smoke.mjs` (each beat's indices and named nodes, the scope's stubs and members), `scroll-walk.mjs` and `explorer-walk.mjs` in the browser walk,
  a normal pass in both themes and a pass with `prefers-reduced-motion` emulated.

### 9.10 Visual language as built (#1058, provisional)

What 9.8 asked and what the page does now; the differences are deliberate and are open for the owner (below).

- **Page** (`demo.css`, `look.js`). One scrolling page with very large type (one line per section, a gradient rule under it), a hairline grid (the edges
  of the stage and of the captions) with "+" markers where they meet the rule above the stage, system fonts only, a 2 px focus ring in the ink. Every
  section, the header and the footer have `data-tone`; the tones alternate down the page and the visitor's light/dark choice decides which tone the first
  has (decision 4). The sheet's colours (`--bg`, `--text`, `--canvas`, the surface gradient, the heading rule) are set on the section by `look.js` from the
  sheet's page tokens, so page and drawing share one palette; `color-scheme` follows the tone, so the explorer's `light-dark()` colours follow it too.
- **Sheet by section.** Light tone: `signal` (`signalBold` for `edit` and `partial`, which show many boxes small), `monoLight` for `query`. Dark tone: `volt`
  (`voltBold` for `edit`), `tide` for `lenses`, `drill-down`, `lens-expression`, `partial` and the explorer, `monoDark` for `query`. The monochrome sheets
  run as a line drawing with `highlight` set from the query's rows and `dimOpacity` 0.5 (dimmed ink keeps 3:1, tested in `look.test.mjs`); the hit is a
  heavy stroke in the ink, not a hue. `clay` is not used. The overview sections (discs) keep the viewer's cluster colours on the section's surface.
- **Transitions** (`glide.js`, `story.js`). `glideAt(position, settledBeat)` is a pure function that says which pair of beats the page is between and the
  eased `t` over the second part of a beat (the same window as the camera). The frame is `sceneTransition(from, to, {align: "none"}).at(t)` drawn by
  `renderSvg` with `keyed: true` into a second svg (`class="drawing transition"`, `data-glide="0>1@0.866"`, hidden at rest). Applied to the pairs of beats
  that show two scenes of one answer chain: `edit` (revision 0 to 1) and `partial` (scope before and after the expansion). `align: "none"` because the camera's
  keyframes are in each answer's own coordinates; the glide is therefore consistent at both ends, but a layout that moves its origin slides. With reduced
  motion `glideAt` is always null: the drawing is the one of the settled beat. To have both ends, `edit` and `partial` prefetch the second beat's request
  while beat 0 is on screen (the rule of 9.3, one beat ahead); the box or the members are drawn at beat 1 only. Between unrelated graphs there is no
  morph: the stage cuts, as 9.8 item 1 says.
- **Viewer side change.** The frames of `sceneTransition` were ordered by depth, which gave containers other colours in a multicolour sheet than the
  drawing at rest had; they now keep the order of `from` (test in `scene-transition.test.mjs`).
- **Wiring.** `edgeRoutes: "detour"` (#1042) in the `lenses`, `drill-down` and `lens-expression` requests; `drawOverview` draws the engine's route per edge
  and falls back to the straight line (checked in `smoke.mjs`: `routes.routing`). `bundleLabels: true` (#1040) beside `edgeLabels` in the explorer.
  Not wired: labels without moving the boxes (`configure` with `keepBoxes`, a session operation; the explorer filters statelessly).
- **Checks.** `look.test.mjs` (tone alternation, a sheet in both tones, contrast of every sheet's ink and of the muted text, the dim level),
  `glide.test.mjs`, and in the browser walk: tones alternate, the sheet of each tone, text at 4.5:1 on every surface, the transition state halfway between
  two beats (the frame, the camera and the position agree, no engine request), and no intermediate scene with reduced motion.
- **The shared object (#1089, built).** `arqlet-object` (`apps/demo/data/arqlet-object.json`, hand-authored: 49 nodes, 74 edges, six groups, Orders with two sub-groups and Billing with one, a feedback cycle Orders to Billing to the event bus and back, a self-loop on the scheduler, a pair of parallel events; record in `datasets.json`) is the data of `import`, the new `strategies`, `edit`, `query` and `drill-down`, in that page order (`query` before `drill-down`, so that the object ends folded and the hand-over is the last beat of its last section; 9.8's table had them the other way). `strategies` sends three `import` requests of the same graph (the layered one, then with `defaultStrategy` organic and octilinear and a free direction; the tour's `{"$ref": "graph", "with", "omit"}`) and has four beats, ending on layered again so that `edit` starts from the drawing the visitor left; the boxes glide, routes stay orthogonal in motion (#1090). `drill-down` is no longer the overview of the code index: it is the object's scene, with `toggle` of all containers collapsed and then `toggle` of `orders` (`start` without carry), three beats (whole, Orders open and the rest folded, everything folded with the caption saying the next graph is larger), and the page cuts to the disc overview of `lenses` (code index, as 9.8 says; no morph). `lenses`, `lens-expression` and `partial` keep their datasets. Each section still imports for itself (the layered answer is not kept across sections; a request per section, 49 nodes). The sheets: `drill-down` is signal or volt like the other object sections; `query` keeps the monochrome pair. Not built: the three small cards of `strategies`, an organic drawing that keeps places (the engine does not, #749).
- **The hero is the object; the overview with `expand` is back (#1089, owner answers of 2026-12-22, built).** (1) `top` shows `arqlet-object`: `hero.mjs` lays it out at build time (an `import` with `limit` 100 and a `scene` through the built module) and draws it with the viewer's `renderSvg`. **Layered, not the metro style.** The metro style (`octilinear`, `octilinearRefine`, buses as lines) draws the object's buses as lines, and the object has none: it has groups nested two levels deep, which the metro sheet would draw as plain frames with unlabelled routes; the octilinear drawing of the object already is a beat of `strategies`. The sheets are the page's own: `signal` and `volt` (the sheets of `top` in the light and the dark tone), so the build makes two SVGs from one scene (same boxes and routes, colours only; their ids carry the sheet's name) and `demo.css` shows the one of the section's `data-sheet`. The camera goes from the whole drawing to the group Orders (`data-container-id="orders"`). The Wikidata metro map is gone from the page; its extract stays, as the data of the explorer. `smoke.mjs` counts the leaves and routes of both drawings against the object and checks that they share no id; the walk checks the drawing of the tone, its routes and boxes, and the zoom to Orders and back. (2) The code-index overview with `expand` (node budget 40, the group `f0` opened) is a third beat of `lenses` (requests 2 and 3, the second beat's cut at 0.5 as before PR #1096; checks: 40 shown with a closed container, 39 shown after the expansion). (3) Approved as built: `query` before `drill-down`, the strategies in sequence and not as cards, the monochrome pairing of `query`, each section importing the object for itself.
- **Not built:** label visibility by
  scale (`labels.minSize`; the camera zooms, and the scale is not known when a drawing is made), posters in both tones, a test under `forced-colors`.
- **Open for the owner.** (1) Straight edges while moving look busy on the 34-node edit drawing (long diagonals); fading them or `routes: "interpolate"`
  where both routes have as many points are options. (2) The tone assignment (header and top light, then alternating) and the sheet per section.
  (3) Whether the big type should carry the gradient itself (the rule under it does now). (4) The object section: built (#1089).

- **Liquid bridges in `lenses` (#1097, provisional).** The section offers a toggle (two buttons with `aria-pressed`, native keyboard support) between the rounded routes of `round.js` (the default, #1090) and the liquid style of `packages/viewer/liquid.js` (`view.style: "liquid"` in `tour.json` makes the toggle available). The first version drew a bridge for 91 of 455 pairs and thick bands along the detour routes plus arrows for the other 364: busier than the routes, not like a viscous liquid. Now only pairs whose discs are within 1.5 times the smaller radius of each other and not blocked by a third disc get a bridge (two arcs and two cubic curves tangent to both circles, neck on a capped square-root scale of the edge count); every other connected pair is a thin faint line (1 px on screen, low opacity), along the engine's detour route when there is one. There are no thick bands and no arrows. Direction is in the fill: a gradient from the source colour to the target colour; for a pair with edges both ways the same two-stop gradient runs from the lower to the higher disc index and names no direction (chosen over splitting the neck: it keeps the shape one closed path), and a faint line has no direction. Colour alone does not carry it: the connection list of the text view says "A to B (count)". Switching redraws from the answers held, at once, with no fade. The walk checks the default, the keyboard switch, no bridge point inside a third disc, and the instant switch under reduced motion. The module is in the viewer because it is pure geometry on the overview answer.
- **Layered steps extended: side nodes, grouping (#1099, owner request of 2026-12-22, provisional).** (1) The layered requests of the object (hero, `import`, `edit`, `query`, `drill-down`) add `keepPortsOffCorners` (#1094) and `sideNodesByPeers` (#1099) to the port options. Measured on the object with `op: "metrics"` (`benchmarks/eval/ports-tracks-gate.mjs --only-object`, `fast` build): with the port options and `keepPortsOffCorners` alone, crossings (shared-endpoint ones included) 131, shared-endpoint 10, bends 223, length 93,179, line-node hits 0, corner ports 2; with `sideNodesByPeers`, crossings 89, shared-endpoint 20, bends 305, length 120,301, hits 0, corner ports 0. Kept: crossings fall and the hits stay 0; the owner accepts the extra bends (crossings rank before bends). (2) The `swimlanes` section (an invented order process in pools and lanes, dataset `order-process`, a copy of the hand-authored `benchmarks/inputs/bpmn-pools.json`) was taken out of the first version because the engine placed pool and lane boxes freely, not as stripes (owner decision of 2026-12-22). It is back with the provisional option `swimlanes` of #1115 (after `grouping`): beat 0 draws the pools and lanes as plain containers, the later beats the same graph with `swimlanes: {containers: [lane:sales, lane:fulfilment]}` together with `sideNodesByPeers` (owner's choice: fewest crossings), where the shop's lanes are the stripes `membershipLanes` with the pool as `area` that the viewer draws as bands across the pool with the name at the stripe's start. `smoke.mjs` checks two stripes with the pool as area, no lane box in the view, the lanes as boxes in the plain drawing, every edge in its logical direction and 0 line-node hits. (3) New section `grouping` (after `strategies`, dataset `arqlet-object-flat`: the object without its nine group nodes and `parentId`s, 40 nodes, 74 edges): one layered drawing without groups, one with the domain's `groups` option (a map node to a path of names, nine boxes of kind `group`, nested), one with `communities: 6` and `communityResolution: 0.5` (five communities named by their best connected member, nested; edges between communities are one weighted route per pair, so 62 routes for 74 edges). Each is its own layout; the viewer glides the boxes between them as in `strategies`. The group boxes exist in the view only; both options are provisional. `sideNodesByPeers` has no effect there (no container runs across its parent), so the section does not set it. The text view of the section counts the nodes, the group boxes by kind and the weighted routes, and lists each group's members. Checks: `smoke.mjs` (same nodes in the three views, kinds, weighted routes and 0 line-node hits through the engine's `metrics` on every scene of the layered sections), `scroll-walk.mjs` (beats drawn, no console error, the transition of `grouping` prefetched, and for every beat with `camera.all` the drawn boxes inside the visible stage). The `communityResolution: 0.5` of the third drawing is accepted by the owner (2026-12-22). The layered beat of `strategies` sends the same options as the `import` step (same picture, so its caption "the drawing of the section before" stays exact).


- **Bundled strands and flowing edges in `lenses` (#1109, #1108, provisional).** The toggle has a third button, Bundled (all three are buttons with `aria-pressed`; Enter or Space on the focused one switches). `packages/viewer/bundle.js` makes one path per edge: the control polygon is the chain of disc centres from the source up to the lowest common container and down to the target, pulled towards the chord by the strength (0.85, the value Holten's paper recommends; 0 is straight), and drawn as a clamped uniform cubic B-spline (exact conversion to cubic Bezier segments; the math is derived in the module). Strands are in the colour of the source disc, 1.5 px on screen (`non-scaling-stroke`), at 0.45 opacity, drawn under the discs; they may pass over discs. Chosen: endpoints at the disc centres (hidden under a leaf disc, a dot inside a translucent container); a container disc that is the common ancestor adds its centre as a control point, so a strand through a container bends towards its middle. The flow (`packages/viewer/flow.js`, `renderSvg`'s `flow` option) is used here and not in `edit`: for the faint lines of the liquid style (only pairs with one direction; a pair with edges both ways stays a plain line, it has no one direction) and for every bundled strand. Dashes of 6 and 9 px move at 24 px per second, a little faster with the logarithm of the weight, capped at 60. The CSS animation rules live in `demo.css` (the page's policy forbids an inline style element; a test compares them with the viewer's). With reduced motion nothing moves and each flowing line has a small static arrowhead at its target (the `reduced` flag of the drawing); the text view lists the connections in words. Open: whether the bundled drawing needs a strength slider; whether `edit` should flow too. Owner decisions of 2026-12-22 (built): a bundled strand is cut where it leaves the source disc and where it enters the target disc (`trimSegments`; it starts and ends on the discs' boundaries, not at the centres; a strand to an ancestor disc stays inside it and keeps that end), and a pair with edges both ways is drawn as two slightly offset strands, one per direction and each flowing its own way, in the bundled style and in the faint lines of the liquid style (the bridges keep their direction-less gradient).

- **Soft group hulls and curved edges in the organic beat of `strategies` (#1107, #1110, provisional).** Hulls: `packages/viewer/bubble-hulls.js` (`bubbleHulls`, pure) makes one closed smooth outline per container around its leaves (a field over a grid, thresholded with marching squares, the distance blurred and the outline corner-cut; our own derivation), joins members that are far apart by a narrow neck found by a cheapest-path search that goes round the boxes of other groups and follows the routes between members, and reports `outside` (members not wholly inside: always empty) and `nonMembers` (boxes of other groups whose centre is inside: avoided, minimised; the page's walk allows at most three on the object). `drawScene` draws them when the step's `view.hulls` lists the scene (the organic one): the hull replaces the container's frame (same colour from the sheet's groups, fill 0.16, nested groups 0.10, the frame's rectangle not drawn, its title moved to the top of the hull), under the edges and boxes. The layered and octilinear beats keep their frames. Curved edges: the beat's request sets `defaultRouting: "curve"` (the engine's name; `"curved"` is refused). Measured with the engine's `metrics` operation on the routes of the drawn scene (a native `layout-command` of 2026-12-18, `--profile fast`, one run; not a benchmark): on the object and three organic scenes (`organic-clusters`, `large-organic-200`, `large-organic-450`) the curve has 0 line-node hits and 0 invalid routes, crossings no worse than straight (127 against 147 on the object, 0/0, 21/22, 51/51) and shorter routes than the engine's default organic routes (object 35962 against 42320 units). The figures score the sampled curve of the drawn scene, not the corner scene the snapshot's metrics use for curves. Owner decisions of 2026-12-22 (built): hulls of different groups do not overlap (groups are done in order; a later hull is zero inside an earlier outline and within `clearance` of other groups' boxes; nested groups may overlap, the inner hull is lighter and inside the outer one; `hullOverlaps` counts and the walk checks 0 overlaps between top-level hulls); the title of every hull, nested ones included, is placed by `titlePlacements` in free space at the top of its own hull (no two title boxes intersect, none over a box; the walk checks this with the browser's own boxes); each beat of `strategies` has its own summary (`view.notes` for the frames beats, the hull sentence for the organic one). Not built: hulls for the other beats or sections, a hull around groups collapsed to discs, dragging a hull.
- **A metro beat in `strategies` (owner request of 2026-12-22, provisional).** After the octilinear beat one more beat shows the same scene (the same answer, no new layout) in the viewer's `STYLE_PRESETS.metro` with the colours from the page's CSS variables (`metroLinksSheet` in `explorer-style.js`; the preset draws buses as lines, the object has none, so the sheet adds thick links, 5 units, coloured by edge kind). A `show` may carry `style: "metro"`; it is part of the drawing's key, and the transition to the next beat uses the section's own sheet. The walk checks the same routes and boxes, a larger line width than the octilinear beat, one colour per edge kind and no request.

## 10. Publishing: what has to be in place (#1211, not published)

Nothing is published. Publishing needs the owner's explicit OK, and a host and domain of the owner's choice.

**Legal pages.** There is no legal notice page of its own: every page links "Impressum" in its footer to
`https://engtwin.dev/imprint/` (owner decision of 2026-12-25; a link only, nothing is loaded from there). `privacy.html` states the
technical facts and holds marked placeholders for the texts only the owner can supply. The normal build works with them.
**Release check:** `node apps/demo/check-release.mjs [folder]` (default `apps/demo/generated`) fails while a placeholder is left
and names each one; run it on the folder that is to be uploaded, after `sh apps/demo/build.sh`.

**What the page requests and stores.** Only its own files; no cookie; one `localStorage` entry (`arqlet-demo-theme`) written only
by the theme button. A try-it link holds the diagram and options, encoded, not encrypted, after `#`. `smoke.mjs` checks the bundles
for other storage and request APIs, the browser walk checks the requested origins and the storage. A host that adds cookies,
analytics or injected scripts makes the privacy page wrong.

**What a host must do** (measured on the built folder, engine 0.21.0, commit `825aa630`, one build, macOS arm64; gzip level 9,
brotli quality 11; sizes, not timings):

- Static files only, over HTTPS (the clipboard button needs a secure context). No server code, no rewrite rules.
- 32 files, 17.7 MB (4.5 MB gzip, 3.0 MB brotli). The largest is `arqlet-engine-query.wasm`: 16.4 MB, 4.3 MB gzip, 2.8 MB brotli.
  The host's per-file limit must allow it, and it should be compressed. Next: `data/code-index-3000.json`, 0.49 MB.
- Content types: `.html` `text/html; charset=utf-8`, `.js` `text/javascript`, `.css` `text/css`, `.json` `application/json`,
  `.wasm` `application/wasm` (needed to compile while downloading), `.md` and the licence files `text/plain; charset=utf-8`.
- Caching: only `chunk-<hash>.js` has a content hash in its name and may be `public, max-age=31536000, immutable`. Every other
  file keeps its name across releases, the module, the worker and the entry scripts included: send `Cache-Control: no-cache`
  with `ETag` or `Last-Modified`, so that one release's files are not mixed with another's.
- A sub-path works (all references are relative).
- No cross-origin isolation is needed.
- Security headers: each page carries its Content Security Policy as a `<meta>` tag, which does not cover `frame-ancestors`, nor
  (in browsers that take a worker's policy from its own response) the worker. A host can send it as a header as well, with
  `frame-ancestors 'none'`: `default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; style-src-attr
  'unsafe-inline'; img-src 'self' data:; connect-src 'self'; worker-src 'self'; object-src 'none'; base-uri 'none';
  form-action 'none'; frame-ancestors 'none'`. Also tolerated: `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`,
  `X-Frame-Options: DENY`, `Cross-Origin-Opener-Policy: same-origin`, `Cross-Origin-Resource-Policy: same-origin`,
  `Cross-Origin-Embedder-Policy: require-corp`, a `Permissions-Policy` that turns off camera, microphone, geolocation and
  payment (do not turn off `clipboard-write`), and `Strict-Transport-Security`.

## Consequences

A new directory `apps/demo/` with its own build and tests; some shared playground code moves into packages; datasets get recorded sources
and licences; a check ties the page's figures to results files. Nothing in the engine changes, and the playground is unaffected. Version 1 keeps the playground's code as it is: the parts the demo needs are copied (decision 4).
