# ADR 0047: A public demo page for communication

Date: 2026-12-12.
Status: proposed. A design for review before anything is built; nothing here is built. Provisional throughout. Issue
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
| 3. Drill down, lenses | Open a container; switch between two lenses (viewpoints) of the same graph. | Containment drill-down and overview lenses (ADR 0034, #356, #530), `reveal` paging for large containers. Provisional, opt-in. |
| 4. Cluster overview | Zoom out to the whole graph as discs in the containment hierarchy, then into a cluster. | Operation `overview` and its renderer (ADR 0018); community detection with named communities (#296). Provisional. |
| 5. Ask a question | Run a prepared Cypher query; its result highlights nodes in the view. | The read-only query layer (`@arqlet/query`, ADR 0021): a few prepared queries plus an editable box, within the executor's limits. Writes are not offered (Cypher writes are parked, ADR 0039). |
| 6. Partial graph | Open a scope around an anchor, see the open ends, expand by hops. | `openScope` and `expandScope`, open ends in the scene (#447, #448, ADR 0043), the memory budget and eviction. Provisional, opt-in. |

If a step's capability is not in a release when the page is built, the step is left out; the page does not mock it. The tour is data (a
list of steps, each with a dataset, a request and a caption), not code, so a step can change without touching the page's logic.

## 3. Datasets

Rules: curated public or synthetic data only; every dataset has a recorded source, licence, version or revision, SHA-256 and the options
of its import; nothing is fetched from a third party at run time. **Evaluation data, customer graphs and any export that must not be
published never enter the repository folder or the page** (CLAUDE.md rule). A dataset without an explicit licence is not used.

Candidates (each needs the record above before it is accepted; this ADR accepts none):

- **Synthetic, seeded** (`benchmarks/generate.py`, hashes and seeds in `benchmarks/manifest.json`): state machine with back edges, workflow
  DAG, nested cloud architecture, VLAN network, UML class and ER diagrams, BPMN pools, org chart, and `synthetic-2k` for a larger view.
  Licence: the repository's (`MIT OR Apache-2.0`).
- **Arqlet's own structure** (the code graph generated from this repository, the pipeline example): the repository's licence. It drifts
  with the repository state, so the page ships a frozen copy and names the revision.
- **A dependency graph of a large open-source project** (for example a package manager's lockfile graph or a build system's target graph
  of a permissively licensed project). Steps 4 and 6 need a graph of a size that a small synthetic one only fakes. Candidate only: the
  project, revision, licence and an extraction script (kept in the repository, run offline) are decided with the dataset record. Where the
  licence requires a notice, the page carries it.
- **A larger synthetic graph** with a seed and a generator in `benchmarks/`, for steps 4 and 6 if no suitable public graph is found. It is
  labelled "generated" on the page.

Next to every dataset the page shows name, source, licence, node and edge counts (those of the file, not of the bounded view) and whether
it is synthetic.

## 4. Form

**Browser-only first (deployment mode 2).** The WASM engine imports, lays out and runs every operation in a worker; no backend. The result
is a **static site** built from the repository: HTML, JS, CSS, the WASM module and the dataset files. It does not require
`SharedArrayBuffer` or cross-origin isolation (CLAUDE.md; ADR 0019 keeps it optional). WASM runs serially, so the page must work with the
single-thread engine and say so where it matters.

**Where the source lives.** `apps/demo/`, beside `apps/playground/`. The playground stays a development tool with its backend, its
diagnostic pages and its own tests; the demo has its own build script and tests, and cannot break the playground, or the other way round.

**Sharing code without making the playground a product.** The demo does not import from `apps/playground/`. Shared parts live in packages
that already are products or are meant to be: `packages/engine-client` (worker, ABI), `packages/viewer` (zoom viewer, overview renderer,
scene view) and `packages/query` (`@arqlet/query`). Where the playground has code the demo needs and no package has it yet, the code moves
into a package (with a hand-written `.d.ts`, as the rules require) and the playground then imports it from there. Copying is the fallback;
a copy carries a comment naming its origin. The tour, the captions and the dataset records belong to the demo.

**Provisional.** The page marks every provisional capability as such (a label in the step, linked to its document); its own URL scheme and
layout are provisional too. Dispatch stays the only way to run an operation (CLAUDE.md), so the demo adds no graph semantics.

## 5. Rules for figures and claims

1. A performance statement on the page (a time, a size, a rate, a memory figure) links to a results file in `benchmarks/results/` that
   records machine, build and revision. No such file, no figure.
2. The page does not write "fast", "instant", "real time", "scales to N" or similar without a measurement that the sentence cites. A
   duration the visitor sees in their own browser (a stopwatch beside a step) is labelled as what it is: measured here, one run, not a result.
3. Comparisons with other engines repeat the method of `docs/comparison.md` (same input, the bounded view, one scorer, pinned versions,
   evaluation only) and link its tables; they are not condensed into a ranking. Failures stay visible, as the document reports them.
4. Quality figures (crossings, bends, area) are cited from a results file with the engine version of that file. When the engine has moved
   on, the page says the figure is from an earlier version.
5. Provisional, opt-in and experimental features carry that word. Planned features are not shown as built.
6. Limits are stated next to the step: the bounded view of the layered layout, serial WASM, the executor's query limits.
7. A script checks the page text (section 7): every figure with a unit and every link to `benchmarks/results/` must resolve.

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
  at an earlier version (profiles, raw and gzip). The demo repeats that measurement with the module it ships (and the query module if it is
  separate), records it in `benchmarks/results/`, and the budget is set from that result and checked in CI.
- CI builds the demo on a pull request that touches `apps/demo/`, the WASM crates or the packages it uses, in the manner of the
  playground's build in `ci.yml`.

## 8. Open questions

1. **Which large public graph** (the dependency graph of which project, at which revision, under which licence) carries steps 4 and 6, and
   whether a generated graph is enough for a first version.
2. **One WASM module or two** (layout engine plus the query-only module): size against load time.
3. **Languages.** Parts of the playground are German; the demo is English first. Whether a second language is wanted is open.
4. **How much of the playground's UI moves into packages** before the demo can start, against copying a small part first.
5. **Visitor-supplied graphs** that stay in the browser: wanted or not, under which size limit and with which wording about privacy.
6. **A stopwatch in the page** (section 5, rule 2): useful to a developer, risky if a reader takes it for a benchmark.
7. **Mobile and accessibility** for a first version (keyboard use of the tour, reduced motion for the overview animations).
8. **Versioning:** whether the page is pinned to a release of the engine or follows `main`; pinning makes every cited figure checkable
   against one version.
9. **Comparison view:** whether the demo shows any other engine's output or only links to `docs/comparison.md`.

## Consequences

A new directory `apps/demo/` with its own build and tests; some shared playground code moves into packages; datasets get recorded sources
and licences; a check ties the page's figures to results files. Nothing in the engine changes, and the playground is unaffected.
