# Changelog fragments

Each change writes its changelog entry to a new file in `unreleased/` instead of editing `CHANGELOG.md`, so pull requests
that run in parallel do not conflict there.

- Name: `<issue>-<slug>.md`, lower case, for example `740-subgraph-lens-cache.md`.
- Content: one or more list entries in the style of `CHANGELOG.md` (each starts with `- `, a bold first sentence naming the
  change and its issue, then what a host sees: new keys, refusals, limits, and how to keep the old behaviour).
- A change without a user-visible effect (tests only, internal refactor) needs no fragment.

At a release, `node tools/changelog.mjs` appends the fragments to *Unreleased* in issue order and deletes them
(`docs/releasing.md`, step 3). CI runs `node tools/changelog.mjs --check`.
