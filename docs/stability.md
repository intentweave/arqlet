# Stability policy (draft)

Status: draft for issue #251. It writes down what the repository states and enforces today, and says plainly what is
not promised. Nothing below declares an API stable: **today every operation, request and answer field, npm function,
Rust API and the snapshot format is provisional.** The section "When something is declared stable" is a proposal that
is not in force until a release says so in the CHANGELOG.

## What holds today

**Versions.** Releases are `0.x`. The CHANGELOG states that every release may change the API, the JSON protocol and the
snapshot format, and that a minor version adds or changes capabilities. There are no patch-level guarantees beyond that.
Published crates depend on each other by exact version (`=x.y.z`), so one release is one set. A change that breaks a
host is listed under *Upgrading from 0.N* in the CHANGELOG of the release that makes it (every release since 0.4 has
such a section); read it before you move.

**What "provisional" means.** A provisional item may change shape, meaning or name, or be removed, in any release,
including a minor one. It is marked in four places: the heading or entry in the CHANGELOG and the integration guide
(`(provisional)`), the doc comment of the Rust item or field (`Provisional: ...`), the hand-written `.d.ts` beside the
JavaScript module, and the package descriptions (`@arqlet/contracts` is "types only; provisional"). What provisional does
not mean: the item is untested or may behave differently from what its documentation says. Every one has tests and a
CHANGELOG entry.

**What the project does hold to, and enforces.**

- *Defaults do not change silently.* A new option or field is opt-in; defaults are omitted from serialized output, so a
  request without it is answered byte for byte as before. The reference layouts are checked against stored fingerprints
  (`benchmarks/results/fingerprints-*.jsonl`; `CLAUDE.md`, *Layout options*), and a change of the default needs an
  accepted decision, not a side effect.
- *Same answer everywhere.* The answer to a request is the same for any thread count and natively and in WASM, and the
  native builds of every supported platform agree (`tools/platform-parity.mjs`, CI workflow `platforms.yml`).
- *Stale results are not applied silently.* Edits carry a revision and a layout version, and a stale one is refused
  (`Stale edit revision`) or reported (`stale: true`).
- *Logical edge direction, cycles, self-loops and parallel edges* are preserved in every output.
- *Readers are strict.* Many Rust request and answer types are `deny_unknown_fields`. A typed Rust reader of an older
  version therefore refuses an answer that has a newer field, and a request with a misspelt or unknown field is an
  error, not ignored. A JavaScript host reading JSON is not affected by new answer fields; one that sends a field an
  older engine does not know gets the engine's error.

## Snapshots and engine versions

- A snapshot carries `schemaVersion` (1) and `engineVersion`. The engine's `ENGINE_VERSION` (`arqlet_model`) is raised by a
  release that changes the default output, not by every release and not by every change (#1130): the changelog of each release
  has one line, `Engine version: unchanged` or `Engine version: x.y.z (records of earlier versions are refused)`, and
  `tools/release-check.mjs` fails a release that changed the default output (`Default output changed.` in its notes) without
  raising it. A host reads the value without its package.json: `engineVersion`, exported by `@arqlet/engine-client`,
  `@arqlet/node` and `arqlet` under that name in every release (it is the value records carry, not the package version);
  compare it with the `engineVersion` of stored records before an upgrade. An edit, `patch` or other
  operation that takes a snapshot refuses one whose `schemaVersion` is not 1 or whose `engineVersion` is not exactly the
  engine's: the error is `Incompatible snapshot`. There is no migration and no range: **a snapshot is read only by the
  engine version that wrote it.**
- The rule for a host: keep the graph (or its source), not the snapshot, as the thing of record. After an engine upgrade
  import again. A stored snapshot used as a warm start (`createSnapshotRecord`, `load`) is checked by the source cache,
  which imports the graph instead and counts the reason (`rejected.engineVersion`); redo the precompute with each deploy
  ([guide](integration-guide.md), *Warm start from a stored snapshot*). The binary record (ADR 0046) follows the same rule: a record
  made by the crate loads in `@arqlet/node` of the same engine version, and another version is refused as `engineMismatch`, a newer
  format as `unsupportedFormat` (`docs/releasing.md`, *The binary record between the crate and `@arqlet/node`*).
- A lean snapshot (`omitSource`) is valid only with the graph it was made from: the engine checks the graph against the
  snapshot's `sourceDigest` and refuses a mismatch.
- A change of the engine version does not by itself change a default layout: each release states whether the reference
  fingerprints differ (the 0.12.0 notes: "metadata only").

## What a host can store

| Item | Rule today |
|---|---|
| The graph and your own ids | Yours. Arqlet never changes ids of your nodes and edges. |
| A full snapshot, a lean snapshot, a stored record | Only for the engine version that wrote it (above). Cache, not record. |
| A compact bookmark (`b1.…`) | The prefix is the format version: a reader refuses any other. Opened on another revision of the graph it restores what still exists and reports `missing` and `ignored`; `sameSource` says whether the graph is the one it was made for. Ids of communities the engine makes are not stable across revisions. |
| A long-form bookmark | Belongs to the graph it was made for (refused on another unless forced, which restores in part). |
| An overview's places by node id (`start.nodes`) | Read by any version of the engine: entries that name no node are ignored and listed (`continuation.ignored`). An overview answer has `schemaVersion: 1` and no engine version, and a layout may differ between versions, so treat stored places as a starting hint, not as a record. Group ids derived from a path (`group:<container>:<path>`) are stable for the same path; ids you give (`{id}` steps of `groups`) are yours. |
| Cluster ids made by the engine (`community:<container>:<level>.<k>`) | Not stable when the graph or the options change. |

## What stays provisional

Everything, today. In particular, hosts use these and should expect changes announced in *Upgrading from*: `import`
and the edits, scene and columns, sessions, `overview` with its server-result fields, bookmarks, `estimate`, the view
controller, `query`, `diff` and the source cache. The marking rules above stay in force for anything new: an item is
provisional from the release that adds it and until a release declares otherwise.

## When something is declared stable (proposal, not in force)

This is what a declaration would mean, so that it can be reviewed first. It would apply to an item only from the release
whose CHANGELOG declares it, and the item would lose its `provisional` marker in the same change.

1. *Additive only inside a minor version.* A stable operation, field or function does not change meaning or disappear in
   a patch release; new optional request fields and new answer fields may appear, so readers must ignore answer fields
   they do not know (this needs the typed Rust readers to stop denying unknown answer fields first, which they do now).
2. *Deprecation.* A stable item is marked `Deprecated` in the CHANGELOG, the doc comment and the `.d.ts` for at least one
   minor release before it is removed, and still answers as before during that time. No item is marked deprecated today.
3. *Breaks only at a minor version while the project is `0.x`*, listed in *Upgrading from*, with the old behaviour behind
   an option where that is possible.
4. *Snapshots.* The refusal rule above would stay (engine versions are exact) until a migration is built; a stable
   declaration for snapshots would need that migration, or a stated re-import rule, first.

Candidates for a first declaration, from what hosts use, to be decided one by one with tests that pin the contract:
`import` and the edits with their revision rules, the scene and columns formats, session `import`/`patch`/`diff`,
`query` and its `truncated` flag, bookmarks `b1`. Declaring any of them is a decision for a later release and needs an
ADR; this page does not make it.

See also: [CHANGELOG](../CHANGELOG.md), [releasing](releasing.md), [specification](specification.md) section 8 (status of
every capability), [integration guide](integration-guide.md).
