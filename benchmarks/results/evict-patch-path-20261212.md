# `evictScope` of thousands of members: profile of the patch path and one change (#599, 2026-12-12)

Continues [scope-budget-speed-20261212.md](scope-budget-speed-20261212.md): after PR #604, `evictScope` of 9,482 members still took about
2,550 Minstr. This file profiles the rest and records one change and its before and after. Driver: `crates/runtime/examples/scopes_memory.rs`
(`ops 5 evict`, seed 586, unchanged), `--release` (thin LTO), cargo feature `query`.

## Machine, build, load

- **Machine:** Apple M3 (8 cores, 16 GB), macOS 27.2.1, rustc 1.99.0. **Shared and loaded** (two other agents): the 1-minute load average was 6 to 30
  during the runs, the load recorded by the driver per row is in the table. Wall times are **not stable**; the instruction counts (`proc_pid_rusage`,
  whole process, millions: "Minstr") are the figure to compare.
- **Before:** `origin/scope-budget-speed` (`b444ac4d`, PR #604, open at the time). **After:** that plus this change, measured at commit `a0bc74e0`
  (the later head `90ce1674` only merges main into it and does not touch `crates/layout`). Two binaries, run interleaved (before, after, before, after),
  n = 5 per row, so p95 is the maximum.
- **Command lines** (from the repository root of each checkout, one `--release` (thin LTO) build per revision, `--features query`):
  `cargo build --release -p arqlet-runtime --features query --example scopes_memory`, then
  `target/release/examples/scopes_memory ops 5 evict` (binary copied aside per revision; seed 586 is the driver's constant; `ops REPS PARTS` =
  `5`, `evict`; the `expand` control row is `ops 5 expand`). Instructions are the driver's `proc_pid_rusage` counts.
- **Options of the measured session:** the driver's `openScope` carries **no `options`**, so the session ran with the defaults: `minPortSpacing` 0, but
  `layeredConstruction` true and `trackSpacing` 6. In `compute_mode_selected` the spacing is `minPortSpacing.max(trackSpacing)` = 6 with the layered
  construction, so the branch that makes the port demand ran and **both changes were in the measured path**. (A session with `layeredConstruction: false`
  and `minPortSpacing` 0 returns before the port demand: there only change 1 applies.) The effect of each change is separated in the next section.

## Which change gives what (added after review, same driver, 9,482 members)

A third binary at the "after" revision with change 2 reverted (`port_demand_of(p, spacing, |_| true)`: the borrow only), `ops 5 evict`, one
interleaved pass (both, then borrow only), instructions retired, p50 of 5:

| case | before (`b444ac4d`, table below) | change 1 only (borrow) | both |
|---|---|---|---|
| 3,000-node tree, 2,991 evicted | 593 Minstr | 375.5 | 353.3 |
| 9,500-node tree, 9,482 evicted | 2,445 and 2,333 | 1,296.5 | 1,230.7 |

So change 1 (the borrow instead of the clone) gives about -46 % on the 9,482 case, and change 2 (the port demand of the graph's nodes) a further
-5 % (about 66 Minstr) at the default spacing of 6. Single pass of each, n = 5, loaded machine (the row's load 3 to 18): the second figure is small
enough to be within what a repeat could move, so read it as "change 1 is nearly all of it". The p50 wall times of that pass (90 and 36 ms at 3,000;
229 and 104 ms at 9,500 for both and borrow only) are not comparable: the load differed by a factor of 2 to 4 between the rows (17.8 / 8.2 and
7.6 / 3.2) and **the 3,000-node row went the other way** (90 ms with both, 36 ms with the borrow only), which is load, not the code.

## Profile: where the 9,482-member `evictScope` goes

Temporary `Instant` probes (not kept) around the phases of the operation, 9,500-member tree, run at load 20 to 46, so only the proportions count
(one run at load about 13, before the change: total 193 ms):

| phase | ms | share | what it is |
|---|---|---|---|
| `evict::explicit` (the derivation of the new scope state) | 43 | 22 % | borrowed lists, lookups by id of the 9,500 members and 28,500 edges |
| patch path, staging (`stage_with`, incremental structure) | 3.6 | 2 % | the removal itself: 9,482 `removeNodes` through the incremental path |
| patch path, edge delta (`EdgeDelta::record`, 28k dropped edges) | 1.3 | 1 % | |
| patch path, **layout of the 18 members that stay** | **94** | **49 %** | `arqlet_layout::compute(&projected, Some(previous), all dirty)`; the same call **without** the previous drawing: 0.5 ms |
| patch path, rest (parse of the patch, copy of the request, drop of the replaced snapshot of 9,500 nodes and 28,500 routes) | 30 | 15 % | proportional to what is removed |
| answer's lists (`stubs`, `boundary`, `reparented`, `evicted`) | under 1 | under 1 % | the remaining view is 18 members: the lists are small |
| rest (drop of the replaced scope record, request parsing) | about 20 | 10 % | |

So the answer's full lists are not a cost of an eviction (they are the remaining state, which is small) and no change of the answer's shape is needed.
The patch removal is cheap too. What was not proportional to the change was the **layout of the small remaining view with the large previous drawing
as its start**: two places in `arqlet-layout` read or copied the whole previous drawing, though the layout places every node again:

1. `compute_counted_buses` copied the previous snapshot (`p.clone()`, 9,500 boxes, 28,500 routes, plans, ports) to expand its bus lines, which
   changes nothing in a drawing without a bus given as taps (and in the `None` branch the copy was not even used).
2. `compute_mode_selected` (layered construction, with a port spacing above 0: `minPortSpacing`, or at least `trackSpacing` = 6 with `layeredConstruction`, the default) built the
   port demand of every node of the previous drawing, of which the layout reads only the nodes it still has.

## Change

- `crates/layout/src/lib.rs`, `crates/layout/src/bus_line.rs`: the previous snapshot is borrowed when no bus is given as taps
  (`bus_line::has_tap_buses`); the port demand of the previous drawing is made for the nodes of the graph only (`port_demand_of`). Same results by
  construction (the expansion is a no-op without taps; the demand of absent nodes is never read: `minimum` is only looked up by the id of a node of the graph).
- Test: `crates/runtime/tests/evict_patch_path.rs` runs `patch` (graph with and without a bus given as taps) and `evictScope` of a scope session, each
  with `minPortSpacing: 24` and `layeredConstruction: true` and with the default options, with the previous drawing present, and pins the whole
  answer and the exported snapshot to hashes recorded from `b444ac4d`.
- Not changed: the shape of the answer, the patch path, the layout's output.

## Before and after (`evictScope keep []`, engine Minstr p50 of 5 / engine ms p50 / p95; load of the row)

The loads differ per row (the figure after "load" is the 1-minute average the driver recorded for that row), and so do the wall times.
**In the first pair of the 3,000-node row the wall time went the other way** (62 / 69 ms before at load 16, 82 / 105 ms after at load 25; the second
pair, 66 / 81 and 44 / 59 ms at loads 10 and 11, went down): only the instruction count (593 to 347) is a comparison.

| case | before | after |
|---|---|---|
| 3,000-node tree, 2,991 evicted | 593 Minstr; 62 / 69 ms (load 16); 66 / 81 ms (load 10) | **347 Minstr (-41 %)**; 82 / 105 ms (load 25); 44 / 59 ms (load 11) |
| 9,500-node tree, 9,482 evicted | 2,445 and 2,333 Minstr; 409 / 857 ms (load 30); 228 / 417 ms (load 17) | **1,206 and 1,189 Minstr (-50 %)**; 165 / 295 ms (load 14); 129 / 195 ms (load 6) |
| `expandScope` under `nodes: 400`, 9,500 tree (control) | 727 Minstr | 727 Minstr (unchanged: its layout is of 400 members, with a small previous) |

At the quietest load of each pair (about 6 to 17), the p50 of the 9,482-member eviction is 228 ms before and 129 ms after, p95 417 ms and 195 ms;
under heavy load (14 to 30) 409 / 857 against 165 / 295 ms. The instruction count is the figure to rely on: **-50 %**. The p95 under 300 ms is met in
both "after" runs and was not before, but at n = 5 and a loaded machine this is an observation, not a demonstration on an idle machine.

## What remains (1,190 Minstr for 9,482 members)

By the proportions above, after the change: `explicit` about a third, the removal, the copy of the request and the drop of the replaced snapshot and
scope record about a third (proportional to the members that go), the layout of the remaining view still reads the previous drawing a little (about 18 ms:
the filtered copy of its boxes and the like, not found further). Not done: a shorter derivation in `explicit`, and a deferred layout for the removal
(`layoutMode` of the session: the layout of 18 members is 15 %, so a deferral would not change the order of magnitude).

## Checks

- Default layouts are byte-identical: `benchmarks/fingerprint_compare.py` of `fingerprints-20261210-default-0.15.0.jsonl` against a new run of the release
  `bench` (limit 100, threads 1 and 4): 14 of 14 views identical (`layerweave-code` is the drifted local input and was not run).
- `cargo fmt --all -- --check`, `cargo check --workspace --locked`, `cargo test --workspace --profile fast --locked`: pass.
- `cargo test -p arqlet-runtime --features query --test all scope_` (debug): 84 passed.
- `ARQLET_PARITY_PROFILE=fast node tools/platform-parity.mjs`: 95 of 95 identical between native and WASM.
