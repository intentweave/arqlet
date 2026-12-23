# Releasing to crates.io and npm

Provisional. Arqlet is a prototype; releases are `0.x` and may break any API.

## What is published

| Registry | Package | Contents |
|---|---|---|
| crates.io | `arqlet` | facade: re-exports the engine crates, `dispatch` and `dispatch_streaming` |
| crates.io | `arqlet-model`, `arqlet-topology`, `arqlet-routing`, `arqlet-scene`, `arqlet-view`, `arqlet-layout`, `arqlet-reference`, `arqlet-elk`, `arqlet-runtime`, and (provisional, since 0.8.0) `arqlet-query`, `arqlet-query-cypher`, `arqlet-query-model`, `arqlet-query-json` | the engine crates, exact internal versions (`=x.y.z`) |
| npm | `arqlet` | entry point: re-exports engine client and viewer, types from contracts |
| npm | `@arqlet/engine-client` | `arqlet.wasm` and `arqlet-engine-query.wasm` (the engine with the operation `query`, loaded on request; both built by `prepack`), loader, worker, ELK-style call, presets |
| npm | `@arqlet/viewer` | SVG renderer, navigation, route helpers, React Flow mapping |
| npm | `@arqlet/contracts` | bundled TypeScript types (`dist/index.d.ts`, built by `prepack`) |
| npm | `@arqlet/query` (provisional) | `arqlet-query.wasm` (built by `prepack`), loader and types: queries without the layout engine |
| npm | `@arqlet/node-darwin-arm64`, `@arqlet/node-linux-x64-gnu`, `@arqlet/node-linux-arm64-gnu`, `@arqlet/node-win32-x64-msvc` (provisional) | the native module of one platform each (`arqlet.node`, built with the feature `query` by the `node-binaries` job), licenses and `THIRD_PARTY_NOTICES.md` |
| npm | `@arqlet/node` (provisional) | native Node adapter: loader and types, the four platform packages as exact-version optional dependencies, WASM fallback (ADR 0030) |

Not published: `arqlet-wasm` (its output ships in `@arqlet/engine-client`), `arqlet-contracts` (tooling), `arqlet-node`
(the native Node adapter as a crate; its module ships in the platform packages of `@arqlet/node`, ADR 0030), `arqlet-query-cli` (provisional tool of the query layer), `arqlet-query-wasm` (its output ships in
`@arqlet/query`), `@arqlet/containment-tree`, `@arqlet/playground`, the examples and the Intentweave exporter.

## Version bump

1. Set `version` in `[workspace.package]` and every `=x.y.z` in `[workspace.dependencies]` of `Cargo.toml`.
2. Set `version` in `packages/{arqlet,engine-client,viewer,contracts,query,node}/package.json` and in the four
   `packages/node-<platform>/package.json` (`node tools/node-platforms.mjs --write` writes the latter from
   `packages/node/package.json`). Internal npm dependencies use `workspace:^` (the platform packages `workspace:*`);
   pnpm replaces them with the released version.
3. Run `node tools/changelog.mjs`: it moves the fragments in `changes/unreleased/` (one file per change, see
   `changes/README.md`) to the end of *Unreleased* in `CHANGELOG.md` and deletes them. Then, in `CHANGELOG.md`, move the entries
   under *Unreleased* to a section `## x.y.z — <date>` with a short summary and,
   when anything breaks, an *Upgrading from* section; keep an empty *Unreleased* above it. Update the version in
   `README.md` (status line and the `arqlet = "x.y"` dependency) and the packaging row of `docs/specification.md`.
   **Engine version (#1130).** `ENGINE_VERSION` (`crates/model/src/lib.rs`) is not bumped with every release: it is raised, to the
   release's version, only when the release changes the default output (the stored records of earlier versions are then
   refused). The rule: a change that moves the default fingerprints (`CLAUDE.md`, Layout options) puts the sentence
   `Default output changed.` into its changelog fragment. If the release's notes contain it, `ENGINE_VERSION` must be raised
   (also `engineVersion` in `packages/engine-client/engine-version.js`, which `@arqlet/engine-client`, `@arqlet/node` and
   the `arqlet` package export). `node tools/changelog.mjs` writes the last line of *Unreleased*, `Engine version: unchanged`
   or `Engine version: x.y.z (records of earlier versions are refused)`, from `ENGINE_VERSION` and its value at the previous
   release tag (move it into the release's section with the entries). `node tools/release-check.mjs x.y.z` fails when the
   notes say the default output changed and the version was not raised, when it was raised to anything but the release's
   version, when the line is missing or does not match, or when the JavaScript constant differs. Before the version bump,
   `node tools/release-check.mjs --engine` runs the first of these on the fragments and *Unreleased* (it says what is still
   to raise; it is not part of CI, since it fails on purpose until the release that raises the version).
4. Run the checks in `CLAUDE.md` and `sh apps/playground/build.sh examples/fixtures/small.json`.
5. Regenerate and review the query support matrix (`docs/query-support-matrix.md`, #500): run
   `ARQLET_PIN=1 cargo test --profile fast -p arqlet-query-cypher --test coverage` and read the diff of the matrix (and of
   `examples/cypher/generated.jsonl`, then `python3 examples/cypher/oracle.py --check`). It is a release gate: the shapes with
   a fast plan may only go up (`MIN_FAST_*` in `crates/query-cypher/tests/coverage/main.rs`: raise them with the matrix), a
   shape that is not linear is either fixed or listed with its reason in `crates/query-cypher/tests/coverage/allow.txt`, and a
   `finding:` line there is a known cliff that the release notes name or that is fixed first. The nightly workflow
   `query-coverage.yml` (3-way, 100k nodes) must be green on the release commit; its matrix is an artifact of the run.
   The Python oracle checks the pairwise cases (`generated.jsonl`); the nightly 3-way cases are checked against the forced
   path walk only.

## Minimum Rust version

The workspace declares `rust-version` once (`Cargo.toml`), and every crate inherits it. It follows what the dependencies
need and stays well behind stable, so that toolchains pinned by companies, distributions and CI images keep working;
raise it when a dependency or a language feature needs it, not to follow stable. The CI job `msrv` checks the workspace
and the WASM adapter with exactly that version. A change of edition is a separate decision.

## Rust API promise

The host API of the facade crate `arqlet` (the list in its crate documentation and README, #933) holds across the patch
releases of a minor version; everything else is provisional and may change in any release. A release checks it:

1. `cargo test -p arqlet --test api --test host` compiles and runs the host API alone (import, patch, overview, export record,
   and the installs of a native host); a change that makes `crates/arqlet/tests/api.rs` fail to compile is a change of the
   host API.
2. For each name of the host API that changed since the last tag (`git diff vX.Y.Z -- crates/arqlet crates/runtime/src/protocol.rs
   crates/runtime/src/host.rs crates/runtime/src/shared_sessions.rs crates/runtime/src/engine_session.rs crates/model/src`, looking at `pub` items
   in the list), the upgrade notes of the release have a "Rust API" entry (a fragment in `changes/unreleased/` that starts
   with `**Rust API:**`). A removed name was deprecated (`#[deprecated(note = ...)]`) in the minor version before, where
   that was possible.
3. `cargo doc -p arqlet --no-deps` has no warning about the items of the list.

## Dry run

```sh
cargo publish --dry-run --workspace --exclude arqlet-wasm --exclude arqlet-contracts --exclude arqlet-node \
  --exclude arqlet-query-cli --exclude arqlet-query-wasm
for p in contracts engine-client viewer arqlet query; do (cd packages/$p && pnpm pack --pack-destination /tmp/arqlet-pack); done
```

The native Node packages are dry-run by the workflow `node-binaries.yml`, in a release and on a pull request that has the
label `node-binaries` or changes `node-binaries.yml` or `release.yml` (the jobs of every workflow: CONTRIBUTING.md, "CI and
platforms"): on each platform's runner it builds `arqlet-node --features query`, runs the parity check
(`node tools/platform-parity.mjs --node`) and the package tests, packs the platform package with `pnpm pack`
(`prepack --node-module` copies the module as `arqlet.node` and writes the notices of that platform's target), installs it with
`@arqlet/node` into an empty project and loads the module natively. For one platform by hand (here the one you are on):

```sh
cargo build --release -p arqlet-node --features query --locked
for p in node-darwin-arm64 node; do (cd packages/$p && pnpm pack --pack-destination /tmp/arqlet-pack); done   # your platform's package
```

`prepack` (`tools/npm-prepack.mjs`) copies the license files and `CHANGELOG.md`, builds the WASM for `engine-client`
and `query` (Rust with `wasm32-unknown-unknown`) and bundles the contract types. For those two packages it also writes
`THIRD_PARTY_NOTICES.md`, the copyright and license notices of the Rust crates linked into their WASM
(`tools/third-party-notices.mjs`; a crate without a license file fails `node tools/third-party-notices.mjs --check`, for
the query module with `--package arqlet-query-wasm`, and a release waits for a decision on it). `engine-client` builds
the engine twice (`arqlet-wasm`, then with `--features query`) and ships both modules, with `THIRD_PARTY_NOTICES.md` for
the default one and `THIRD_PARTY_NOTICES-query.md` for the other (`node tools/third-party-notices.mjs --check --features query`).
Check a tarball by installing it into an empty project.

## Publish with the release workflow

Publishing cannot be undone (crates.io only allows yanking; npm unpublish is limited to 72 hours).

After the version bump is merged to `main`, a tag publishes the release (`.github/workflows/release.yml`, #120):

```sh
node tools/release-check.mjs x.y.z     # every version agrees (the workflow checks it again)
git tag -a vx.y.z -m x.y.z && git push origin vx.y.z
```

The workflow then runs, in this order:

1. `verify`: the release check (and the CHANGELOG section as the release notes), `cargo fmt --check`, the workspace
   tests, the dry run of the crates (`cargo publish --dry-run --workspace`), and the npm packages packed with
   `pnpm pack`, installed into an empty project and imported.
2. `crates`: the crates not yet on crates.io, with trusted publishing (`rust-lang/crates-io-auth-action`: a short-lived
   token from GitHub's OIDC token; no token is stored).
   In parallel, `node-binaries` (the workflow `node-binaries.yml`, called from `release.yml`): the native Node modules,
   built and checked on the four platforms' runners, uploaded as the artifacts `node-package-<key>`.
3. `npm`: the packages not yet on npm, in dependency order: `pnpm pack` (it runs `prepack` and resolves `workspace:^`
   to the released version), then `npm publish` of the tarball with trusted publishing; npm adds provenance itself.
   Last, the four platform packages of `@arqlet/node` from the `node-binaries` artifacts (the job fails if one
   platform is missing: no partial set), then `@arqlet/node`, which needs them.
4. `github-release`: the GitHub release of the tag, with the CHANGELOG section.

The publishing jobs run in the GitHub environment `release`. Each skips versions the registry already has, so a run that
failed half way is run again from the Actions page. `crates` logs in to crates.io only when a crate is left to publish,
so a tag after a release by hand works without trusted publishing. Run by hand (`workflow_dispatch`, with a version),
the workflow only runs `verify`: a dry run that never publishes.

Afterwards, [check the release](#check-the-release).

### One-time setup

Trusted publishing is configured per package on the registries. Each package must exist there already (all of them do
since 0.8.0 except `@arqlet/query`); a new crate or npm package is published once by hand (below) before it can be added.
Until that is done for `@arqlet/query`, the workflow's `npm` job fails at it; it comes last, so the other packages are
published, and the job is run again after the setup. The first release of a package that is already tagged is published
from the checked-out tag, which needs `--no-git-checks` (without it pnpm refuses a detached HEAD):
`pnpm --filter <package> publish --access public --no-git-checks`.

- **GitHub:** an environment `release` (Settings → Environments). Required reviewers on it make every release wait for
  an approval before anything is published.
- **crates.io:** for every published crate (`arqlet`, `arqlet-model`, `arqlet-topology`, `arqlet-routing`,
  `arqlet-scene`, `arqlet-view`, `arqlet-layout`, `arqlet-reference`, `arqlet-elk`, `arqlet-runtime`, `arqlet-query`,
  `arqlet-query-cypher`, `arqlet-query-model`, `arqlet-query-json`): Settings → Trusted Publishing → add GitHub, owner
  `intentweave`, repository `arqlet`, workflow `release.yml`, environment `release`.
- **npm:** for `arqlet`, `@arqlet/contracts`, `@arqlet/engine-client`, `@arqlet/viewer`, `@arqlet/query`, `@arqlet/node` and
  the four `@arqlet/node-darwin-arm64`, `@arqlet/node-linux-x64-gnu`, `@arqlet/node-linux-arm64-gnu` and
  `@arqlet/node-win32-x64-msvc` (nine packages; the five new ones are published once by hand first, below): Settings → Trusted
  publisher → GitHub Actions, organization `intentweave`, repository `arqlet`, workflow `release.yml`, environment
  `release`. Then the package can forbid token publishing (Settings → Publishing access).

Requirements the workflow meets: `id-token: write` on the publishing jobs, npm 11.5.1 or later, and no `registry-url`
in `setup-node` (it writes a token into `.npmrc`, which keeps npm from using OIDC).

## First publication of the native Node packages

The first release that contains these packages is a new version (0.11.0, not 0.10.0). Trusted publishing needs each package to exist on npm already, so the first release of `@arqlet/node` and its four
platform packages is published by hand, from the artifacts of a workflow run of that version (the platform modules can
only be built on their own platforms; the artifacts are what the runners built and checked):

1. Prepare the version as usual and merge it. Run `release.yml` by hand (`workflow_dispatch` with the version; it builds
   the modules and publishes nothing) or take the `node-binaries` run of the tag. Wait until it is green. A manual run's
   artifacts are only the release's if the run built the tag's commit: compare `gh run view "$run" --repo
   intentweave/arqlet --json headSha -q .headSha` with `git rev-parse "v$v^{commit}"`; they must be equal.
2. Download the four tarballs (use an empty folder of its own, the artifacts are untrusted until checked):

   ```sh
   v=x.y.z; run=<run id of the workflow run>
   mkdir -p /tmp/arqlet-node-release && cd /tmp/arqlet-node-release
   gh run download "$run" --repo intentweave/arqlet --pattern 'node-package-*' --dir .
   ls */*.tgz      # arqlet-node-{darwin-arm64,linux-x64-gnu,linux-arm64-gnu,win32-x64-msvc}-$v.tgz, one per folder
   ```

   Check that each contains `package/arqlet.node`, both license files and `package/THIRD_PARTY_NOTICES.md`
   (`tar -tzf`), and that the version is the release's.
3. Publish the four platform packages, then `@arqlet/node` (the platform packages must exist first):

   ```sh
   npm login                                    # the account that owns the @arqlet organisation
   for t in ./*/arqlet-node-*-$v.tgz; do npm publish "$t" --access public; done
   cd <checkout of the tag> && pnpm install --frozen-lockfile --ignore-scripts
   (cd packages/node && pnpm pack --pack-destination /tmp/arqlet-node-release/node)
   npm publish /tmp/arqlet-node-release/node/arqlet-node-$v.tgz --access public
   ```

   Tarball paths are relative with `./` or absolute: npm reads `dir/file.tgz` as a GitHub shorthand `user/repo` and tries to
   fetch that repository instead of the file.

   Without trusted publishing there is no provenance for these first versions.
4. Set up trusted publishing for the five new packages (npm: package → Settings → Trusted publisher → GitHub Actions,
   organization `intentweave`, repository `arqlet`, workflow `release.yml`, environment `release`). The workflow file is
   `release.yml` for all of them, although the modules are built by the called `node-binaries.yml`: npm checks the
   calling workflow of the run that publishes.
5. Check it: `for p in node node-darwin-arm64 node-linux-x64-gnu node-linux-arm64-gnu node-win32-x64-msvc; do npm view
   "@arqlet/$p@$v" version; done`, then install `@arqlet/node@$v` into an empty project and load it with `loadEngine({engine:
   'native'})`.

A tag pushed before the new packages exist runs `verify`, `node-binaries` and `crates`, then the `npm` job publishes
the existing packages, fails at the first new platform package (trusted publishing is not set up for it yet), and
`github-release` is skipped. After the manual publication and the trusted-publisher setup, re-run the failed jobs of that
run: published versions are skipped and the GitHub release is created.

From the next release on, the tag publishes everything, skipping what is on npm already.

## Publish by hand (fallback)

For a first release of a new package, or when the workflow cannot be used.

```sh
cargo login                       # token from crates.io
cargo publish --workspace --exclude arqlet-wasm --exclude arqlet-contracts --exclude arqlet-node \
  --exclude arqlet-query-cli --exclude arqlet-query-wasm
npm login                         # the account that owns the @arqlet organisation
pnpm -r --filter @arqlet/contracts --filter @arqlet/engine-client --filter @arqlet/viewer --filter arqlet --filter @arqlet/query publish --access public
git tag -a vx.y.z -m x.y.z && git push origin vx.y.z
```

`cargo publish --workspace` publishes in dependency order. `pnpm -r publish` publishes in dependency order as well and
skips versions that already exist. Push the tag only when the registries show every package (see below): it starts the
release workflow too, which finds every version published already and only creates the GitHub release. A package that
is still missing would be published by the workflow, which needs trusted publishing.

## Check the release

A release is done only when it installs from the registries. A publish command that ran is not enough: a package can be
missing after it, and a new version can take some minutes to appear.

```sh
v=x.y.z
# 1. Every npm package has the version.
for p in arqlet @arqlet/engine-client @arqlet/viewer @arqlet/contracts @arqlet/query @arqlet/node @arqlet/node-darwin-arm64 @arqlet/node-linux-x64-gnu @arqlet/node-linux-arm64-gnu @arqlet/node-win32-x64-msvc; do
  npm view "$p@$v" version >/dev/null 2>&1 && echo "$p $v" || echo "$p MISSING"
done
# 2. The npm entry point installs into an empty project and imports.
(cd "$(mktemp -d)" && npm init -y >/dev/null && npm install --no-audit --no-fund "arqlet@$v" &&
  node --input-type=module -e "if (!Object.keys(await import('arqlet')).length) throw Error('arqlet exports nothing')")
# 3. The facade crate resolves from crates.io and builds with its dependencies.
(cd "$(mktemp -d)" && cargo init --quiet --name release-check && cargo add "arqlet@=$v" && cargo build)
```

The query crates are not dependencies of the facade; look them up separately (`cargo info arqlet-query-cypher@x.y.z`,
likewise for the other three).

## The binary record between the crate and `@arqlet/node`

A host's writer can make the binary snapshot record (ADR 0046, `export` with `format: "binary"`, through
`EngineSession::run_framed` of the `arqlet` crate) and serve processes load it with `@arqlet/node` or the WASM engine
(`load` with `bytes: true`, `session.restoreBinary`). The same bytes come out of the crate, the native module and the WASM
engine, so:

- **A record made by `arqlet` x.y loads in `@arqlet/node` x.y** (native and WASM), and the reverse. The release keeps the crate
  and the packages at one version, and with it the engine version that the record names (`ENGINE_VERSION`, `engineVersion` in
  every answer).
- **What the loader checks, and what it answers.** The record's format and the engine are checked at the door, and a refused
  record leaves the session as it was: a record of another engine version (or schema version) is `engineMismatch`, reason
  `Incompatible snapshot`; a record whose format major version is higher than the reader's is `unsupportedFormat`; a file that
  is cut short, damaged or not a record is `badBinary`; one over the byte cap is `tooLarge`. There is no migration and no
  range: `ENGINE_VERSION` is bumped by a release, not by every change (`docs/stability.md`), and a record is read
  only by the engine version that wrote it. Two releases that share the engine version load each other's records.
- **A host keeps the graph, not the record, as the thing of record** and makes the records again after an upgrade: a source
  cache that meets a record of another engine version counts `rejected.engineVersion` and imports the graph instead.
- CI makes a record with the crate (`crates/arqlet/examples/record_handoff.rs`) and loads it with the Node package, native and
  WASM, and the reverse; the answers must be equal, and a record of another engine version or format must be refused with the
  errors above (`packages/node/record-handoff.test.mjs`, job `wasm-js`).

## The `query` feature

`arqlet-runtime` has an optional feature `query` (the operation `query`, ADR 0021 M5b) that depends on the query crates.
`cargo publish` needs every dependency, optional ones too, to exist on the registry, so since 0.8.0 `arqlet-query`,
`arqlet-query-cypher`, `arqlet-query-model` and `arqlet-query-json` are published (provisional, with the publish metadata,
a README and the licenses of the other crates); `cargo publish --workspace` publishes them before `arqlet-runtime`. Their
one third-party dependency, `decypher`, is recorded in `docs/architecture.md`. The engine's npm artifact is built without
the feature, so `decypher` is not in the engine package and its notices need no entry there. It is in `@arqlet/query`,
whose notices `prepack` writes.

## Later

- A smaller WASM (size-optimised profile or `wasm-opt`); only with unchanged output.
