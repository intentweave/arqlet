# Contributing to Arqlet

Thank you for your interest. Arqlet is a prototype: APIs, the JSON protocol and the
snapshot format are provisional. Please open an issue to discuss larger changes
before you start.

## Before you open a pull request

Run the checks that CI runs:

```sh
cargo fmt --all -- --check
cargo check --workspace --locked
cargo test --workspace --locked
```

For changes to the browser, WASM, runtime protocol or demo, also run
`sh apps/playground/build.sh examples/fixtures/small.json`.

Project rules that reviews check (details in [CLAUDE.md](CLAUDE.md) and
[AGENTS.md](AGENTS.md)):

- The core crates stay synchronous, deterministic and free of browser, Node,
  file system and network dependencies.
- Logical edge direction is preserved; cycles, self-loops and parallel edges must
  work.
- Stale layout results are never applied silently.
- Performance claims need a reproducible measurement in `benchmarks/results/`.
- Output must be identical for any thread count. Default output stays
  byte-identical unless a change is accepted behind an option first.
- No code copied from other projects without recording its source revision,
  license and notices. Code from EPL- or GPL-licensed layout engines (such as ELK)
  must not be copied at all.

## License of contributions

Arqlet is licensed under either of the Apache License, Version 2.0
([LICENSE-APACHE](LICENSE-APACHE)) or the MIT license ([LICENSE-MIT](LICENSE-MIT)),
at your option. Unless you explicitly state otherwise, any contribution
intentionally submitted for inclusion in the work by you, as defined in the
Apache-2.0 license, shall be dual licensed as above, without any additional terms
or conditions.

## Developer Certificate of Origin (DCO)

Every commit must be signed off. A sign-off certifies the Developer Certificate of
Origin below: you wrote the change, or otherwise have the right to submit it
under the project's license. Add it with `git commit -s`, which appends

```text
Signed-off-by: Your Name <your.email@example.com>
```

using your `user.name` and `user.email`. A real name or a known identity is
expected; anonymous contributions cannot be accepted. To sign off commits you have
already made, use `git commit --amend -s` for the last one or
`git rebase --signoff main` for a branch. A CI check (`.github/workflows/dco.yml`)
rejects pull requests with unsigned commits.

```text
Developer Certificate of Origin
Version 1.1

Copyright (C) 2004, 2006 The Linux Foundation and its contributors.

Everyone is permitted to copy and distribute verbatim copies of this
license document, but changing it is not allowed.


Developer's Certificate of Origin 1.1

By making a contribution to this project, I certify that:

(a) The contribution was created in whole or in part by me and I
    have the right to submit it under the open source license
    indicated in the file; or

(b) The contribution is based upon previous work that, to the best
    of my knowledge, is covered under an appropriate open source
    license and I have the right under that license to submit that
    work with modifications, whether created in whole or in part
    by me, under the same open source license (unless I am
    permitted to submit under a different license), as indicated
    in the file; or

(c) The contribution was provided directly to me by some other
    person who certified (a), (b) or (c) and I have not modified
    it.

(d) I understand and agree that this project and the contribution
    are public and that a record of the contribution (including all
    personal information I submit with it, including my sign-off) is
    maintained indefinitely and may be redistributed consistent with
    this project or the open source license(s) involved.
```

## CI and platforms

Workflows (`.github/workflows/`), and what runs when:

| Workflow | Jobs | Pull request | `main`, release |
| --- | --- | --- | --- |
| `ci.yml` | `changes`, then in parallel `lint` (fmt, Cypher oracle, release check), `rust-check`, `rust-build` (builds the tests once, uploads the binaries) and `rust-test` (shards that run them: the runtime's integration tests in two groups, `rest` for everything else), `rust-test-query` (the runtime's query feature tests), `wasm-query` (query WASM module and its package, isolation guard), `wasm-js` (`build.sh`, native Node module, typechecks, React Flow example, notices), `msrv`; `check` collects them | by the changed paths, below | everything |
| `platforms.yml` | `plan`, `platform` (one job per platform), `compare` | Linux x64, `fast` builds | all four platforms, `release` builds |
| `node-binaries.yml` | `plan`, `platform` (four platforms) | only with the label `node-binaries`, or when it changes `node-binaries.yml` or `release.yml` | every release (called by `release.yml`), and by hand |
| `export.yml`, `dco.yml` | export package tests, sign-off check | as before | as before |

The changed paths of a pull request (`tools/ci-changes.sh`) choose the jobs of `ci.yml`:

- documentation only (`docs/`, any `*.md`, `benchmarks/results/`): `lint` and `check` only; the Rust and WASM jobs, and the
  jobs of `platforms.yml`, are skipped;
- JavaScript only (`packages/`, `apps/`, `examples/`, the pnpm files, but not what the Rust tests read: `examples/fixtures`,
  `examples/cypher`, `packages/viewer/fixtures`, `packages/contracts/src/generated`): `rust-test`, `rust-test-query` and `msrv` are skipped, the
  WASM and JavaScript jobs run;
- anything else, including a change of `.github/` or `Cargo.*`: everything.

Within the Rust jobs a pull request tests only the crates it changes and the crates that depend on them
(`tools/ci-crates.mjs`, from `cargo metadata`; dev dependencies count): a change in `crates/query-cli` runs that crate's tests,
a change in `crates/layout` runs layout, the runtime and the crates above them. A path that belongs to no crate and that the
Rust tests may read (the lock file, workspace manifests, `.github/`, `tools/`, fixtures and datasets) runs everything, as does
`main` after a merge and a release. The runtime's integration tests (`crates/runtime/tests/all.rs`) are split by module into
the shards `runtime-1` and `runtime-2` (`tools/ci-shards.json`; `runtime-1` lists its modules, `runtime-2` is `["*"]` and runs every other module, so a new module needs no entry;
the lists are balanced by measured time, the method is recorded in that file). The one result
of the workflow is `check`.

A skipped job counts as passed for a required check, and `check` always reports (it fails if any job failed). The Rust tests
run in the profile `ci-test` (`Cargo.toml`): optimised, but with `overflow-checks` and `debug-assertions` as in the debug
profile, so an integer overflow still panics in CI (`--profile fast` wraps it). Run them the same way locally with
`cargo test --workspace --profile ci-test`.

All four platforms (Linux x64 and arm64, macOS arm64, Windows x64) run on `main` after a merge, on a pull request
labelled `all-platforms`, and automatically when a pull request changes `crates/model/src/math.rs`, `Cargo.lock`, the
platforms workflow or `tools/platform-parity.mjs`. Add the label when a change could compute differently per platform
(floating-point math outside `PortableMath`, `usize` arithmetic, hashing) and you want to know before the merge. These runs
use `release` builds; a pull request on Linux x64 alone uses `fast` builds, whose parity digests are the same
(`ARQLET_PARITY_PROFILE=fast node tools/platform-parity.mjs --digest --node`). Add the label `node-binaries` to a pull
request that changes the node packages, `crates/node` or the packaging tools, to run the four-platform dry run of the
native Node packages before the merge. For now (hosted macOS runners are short, Windows jobs take the longest) a pull
request runs only the Linux platforms of both, also with a label; macOS and Windows run on `main` after the merge and in
the release. Run `node tools/platform-parity.mjs --node` on a Mac before a platform-sensitive pull request.

Actions are pinned to a commit SHA with the version as a comment (`uses: actions/checkout@<sha> # v7.0.1`), so a moved
tag cannot change what runs; Dependabot (`.github/dependabot.yml`) proposes updates weekly as one grouped pull request.
The repository allows only GitHub-owned actions plus `Swatinem/rust-cache` and `rust-lang/crates-io-auth-action`
(Settings → Actions → General); a workflow that uses another action fails until the owner adds it there. Dependabot's
pull requests are exempt from the sign-off check (they cannot sign off); every other commit needs it.
