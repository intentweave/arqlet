# ADR 0047: A public demo page for communication

Date: 2026-12-12.
Status: accepted (owner decisions 2026-12-13, sections 8 and 9). Version 1 is built in `apps/demo/`; section 9 (the explorer) is built on top of it. Provisional throughout. Issue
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
  at an earlier version (profiles, raw and gzip). The demo repeats that measurement with the modules it ships (the query-enabled engine is larger), records it in `benchmarks/results/`, and the budget is set from that result and checked in CI. Version 1: `benchmarks/results/demo-wasm-size-20261213.md` (13.1 MB raw, 3.4 MB gzip, engine 0.16.0); the budget in `apps/demo/figures.json` is set from it.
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
time; record in `datasets.json`, fetched once by `apps/demo/fetch-wikidata.mjs`). The hero image was replaced by the explorer (section 9).

Not built, follow-ups: a test that the page is served with `.wasm` as `application/wasm` by the real host (only two local servers are
walked); the non-blocking check of external links; a lens-expression step (ADR 0050 step 1 is built, but a query seed needs a resident
session holding the graph, and version 1 runs stateless requests); a browser other than Chrome.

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

## 9. The explorer: the page's top section is a Wikidata explorer (owner decision 2026-12-13; provisional)

**Decision.** The audience is people from the graph and visualisation field, who want to see the distinctive capabilities in detail:
stable incremental layout, lenses, partial graphs and queries. The page therefore leads with one dataset, a Wikidata extract (CC0), and
an explorer built on it; the short tour of section 2 stays below, on the other datasets. The hero image of version 1 is replaced by
the explorer (the static image is gone; `hero.mjs` is removed). Functional gaps found on the way are the wanted outcome: where the
engine cannot do what a view needs, the page does not fake it. It records the gap in `apps/demo/GAPS.md` and labels any stand-in on the
page ("Workaround on this page"). The page is not tied to the 0.17 release.

**Data.** `apps/demo/fetch-wikidata.mjs` (run by hand; the build never fetches) writes `apps/demo/data/wikidata-physicists.json`: the
people with the ancestor Arnold Sommerfeld (Q77078) through P184 and more than 25 Wikipedia pages, and the relations P184 doctoral
advisor, P737 influenced by, P108 employer, P69 educated at, P166 award received, P101 field of work, P800 notable work and P61
discoverer or inventor. Node kinds (`person`, `institution`, `award`, `field`, `work`, `discovery`) and edge kinds (the property names)
come from Wikidata; a statement keeps its direction. Institutions and fields shared by at least two people, and awards shared by at
least four, are kept (an entity that connects nobody says nothing); works and discoveries at most two per person. The query texts are in
`apps/demo/data/wikidata-queries.sparql`; the record (source, retrieval date, licence, SHA-256, counts per kind) is in `datasets.json`
and the build checks the hash and the counts.

**Views and the requests behind them.** Every view is an answer of the engine in the worker (`dispatch`), drawn by `@arqlet/viewer`'s
SVG renderer (or, for the overview, one box or disc per answer entry). The page places nothing. Requests are built by
`explorer-model.js`, which the smoke test uses too.

| View | What the visitor does | Requests |
|---|---|---|
| Network | Switch aspects (overlays) on and off: advisor, influence, workplace, education, awards, fields, notable work, discoveries. Choose whether every position is kept, group the people by a relation as containers or swimlanes (memberships, ADR 0022), or draw the aspects organically. Select a box (or hover or focus it for a popup with years, field and relations); ask a prepared Cypher question. | `import` of the whole extract once (direction `lr`, GAPS.md 13; with `memberships` and `groupingPriority` for a grouping; `defaultStrategy: organic` of the aspects that are on for the organic drawing); `filter` with `hide` (edge kinds and node kinds of the aspects that are off, `compact` unless positions are kept), then `scene`; `query` with `view: true`; `query` for a selected entity's relations. |
| Lineages | The advisor relation as metro lines. | `import` with the graph's `octilinear` strategy, `busStyle: lines`, `octilinearRefine`; `filter` hides the other kinds and the people without an advisor edge; `scene`. |
| Lenses | Group the people by workplace, university studied at, field, award or advisor lineage; choose a person to keep in place when the lens changes; select a person to see all their places. | A session in the worker: `overview` with `groups` (a list of paths per person: multiple membership), `referenceEdges: "attributed"`, `leafShape: "box"`, `edgeData`; later requests add `start: {carry: true}` and `focus`. |
| Around a person | Open the neighbourhood of one person along the aspects that are on; open an open end. | A session: `openScope` (`open: true`, `appearance.openEnds`) with the demand loop (`referenceBlocks` over the extract the page holds); `scene`; `expandScope`. |

Overlays here are aspects of one graph that a visitor switches (edge kinds and the node kinds only they show), not the precomputed
overlays of ADR 0049 section 5.

**What the page will not fake.** It does not place a box or route an edge. It does not group by a relation in code and call that a lens
without saying so: the groups of a lens are data the host sends (ADR 0034), the page computes them from the relation's edges, and the
view says so. It does not hide an edge it cannot ask the engine to hide, and it shows no time axis (the extract has no time on its
edges; see GAPS.md). It shows no figure with a unit that is not on the allowlist (rule 7).

**The tour.** Shortened, not re-based: the steps on queries and on a partial graph are gone (the explorer shows both on Wikidata); the
import, edit, lenses and drill-down steps stay on their own datasets, because the Wikidata extract is too small to show a bounded
cut of 3,000 nodes or an edit on nested containers.

**Checks.** `smoke.mjs` runs every view's requests through the shipped module against an independent reading of the dataset
(`explorer-smoke.mjs`: the node and edge kinds each aspect shows, a stale filter refused, positions kept, the prepared questions' rows,
the references of each lens, the held person's place, the scope with open ends and an opening), and `browser-walk.mjs` drives the four
views in real Chrome in both themes (aspects change the drawing, a question outlines its answer, Enter selects a box, every lens draws,
an open end opens, no console message).

## Consequences

A new directory `apps/demo/` with its own build and tests; some shared playground code moves into packages; datasets get recorded sources
and licences; a check ties the page's figures to results files. Nothing in the engine changes, and the playground is unaffected. Version 1 keeps the playground's code as it is: the parts the demo needs are copied (decision 4).
