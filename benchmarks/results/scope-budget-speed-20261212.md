# Eviction and expansion under a budget, and paged expansion at hubs: profile, change, before and after (#599, #584, 2026-12-12)

Measurements of `expandScope` and `evictScope` before and after one change, with the driver of
[scopes-memory-20261211.md](scopes-memory-20261211.md) (`crates/runtime/examples/scopes_memory.rs`, same generated graph, seed 586). The change
is in `crates/runtime/src/scope/evict.rs`, `crates/runtime/src/engine_session.rs` and `crates/runtime/src/scope/expand.rs` (paging). Answers
are byte for byte those of the code before (see "Checks").

## Machine, build, load

- **Machine:** Apple M3 (8 cores, 16 GB), macOS 27.2.1, rustc 1.99.0. **Shared and loaded**: the 1-minute load average was 12 to 32 during the
  runs (other agents' builds and tests; my own builds ran during part of the "after" run). Wall times are **not stable**; the instruction counts
  (`proc_pid_rusage`, whole process, millions: "Minstr") are, and are the figure to compare.
- **Build:** `--release` (thin LTO), cargo feature `query`, `CARGO_BUILD_JOBS=3`.
- **Before:** main `132879b1` (driver unchanged). **After:** that plus this change; the driver gained three hub rows (see below), nothing else.
- **Commands:** `scopes_memory ops 5 evict` (before and after), `scopes_memory ops 5 expand` (after; the unpaged hub rows are the "before" of
  the paged ones, same binary). n = 5 per row, so p95 is the maximum.

## Profile (what the budget path spent)

Phase timings inside the operation (temporary `eprintln!`, not kept), 3,000-member tree, `expandScope` under `budget {nodes: 400}` that evicts
2 to 7 members (load 70, so only the proportions count):

| phase | ms | share |
|---|---|---|
| demand rounds of the expansion (`expand`, 3 + 1 calls) | 2 + 2 + 2 + 10 to 36 | 8 to 15 % |
| `sizes` of the session after the expansion | 0.4 to 0.6 | under 1 % |
| pinned set, distances, candidates | 1.4 to 1.6 | under 1 % |
| bisection of the prefix (9 derivations of the whole state, 12 to 17 ms each) | 97 to 165 | **about 60 to 70 %** |
| merge (one more derivation) | 10 to 16 | 5 % |
| patch path (layout of the changed 400-member session) | 32 to 39 | 15 % |

So the inference of #586 was right in kind and wrong in detail: the pinned set and the byte figures are cheap (a 400-member session); what is
repeated is the **derivation of the whole scope state** (members, edges, stubs, boundary, `reparented` rebuilt as JSON, with its lookups by id),
`log2(candidates) + 2` times. For `evictScope` of 2,991 members: 157 ms in `explicit` (42 ms of it in the derivation, the rest cloning the scope
record's lists and the session's members and edges), 77 ms in the patch path; of 9,482: 219 ms (96 ms derivation) and 149 ms patch.

A synthetic probe of the same functions (9,500 members, 28,500 edges, 30,000 boundary entries and stubs; `--profile fast`, no session, load about
15, stable to 1 ms over three runs) agrees: `keep []` 94 ms to 20 ms, `drop` of 100 members 135 ms to 73 ms, `make_room` under `nodes: 400` 131 ms to 13 ms,
under a byte budget that evicts 100 to 200 members 117 to 146 ms to 56 to 75 ms.

## What was built

- Budget in nodes: the shortest prefix is `members - budget`, found without any derivation.
- Budget in bytes: the same bisection, over one index of the session built once (lookups by id, true parents, children), with the boundary entries
  of members that stay borrowed until the one copy that is kept.
- One copy of the scope record's lists per change (the record is moved into the session; a record is cloned without its three lists where the new
  lists replace them; an eviction alone borrows the members and edges).
- Paged expansion at hubs (#584): `limit`, `after`, `maxNew` (ADR 0043 step 6b).

## Before and after: `evictScope` and the expansion under a budget (`ops 5 evict`)

| case | engine Minstr p50, before | after | engine ms p50 / p95, before (load) | after (load) |
|---|---|---|---|---|
| `evictScope keep []`, 2,991 members | 987 | **592** (-40 %) | 68 / 72 (15) | 60 / 292 (21) |
| `expandScope` under `nodes: 400`, 3,000-node tree, evicts 2 to 7 | 3,308 | **968** (-71 %) | 241 / 262 (12) | 237 / 577 (19) |
| `evictScope keep []`, 9,482 members | 3,336 | **2,552** (-23 %) | 476 / 986 (22) | 483 / 1,519 (32) |
| `expandScope` under `nodes: 400`, 9,500-node tree, evicts 1 to 20 | 2,378 | **733** (-69 %) | 173 / 259 (19) | 181 / 228 (29) |

Same evicted members in every run (`evictedNodes` equal). Reading:

- The expansion under a budget costs about **30 % of the instructions** it did. The wall times above do not show it because the "after" run
  was taken at a higher load (and the max of five repetitions is one preempted run); the minimum of the five is 162 ms to 118 ms and 164 to 175 ms
  (the 9,500 tree's expansion was already below the noise). Taking the ratio of instructions to the 328 to 654 ms p95 of the earlier measurement,
  the expected wall time on an idle machine is about 100 to 200 ms; **the 300 ms target at p95 for the budget path was not demonstrated on an
  idle machine** (none was available), only the instruction count.
- `evictScope` of 9,482 members is **not** brought under 300 ms by this change: 2,552 Minstr remain, of which the derivation is a small part
  (the synthetic probe: 20 ms). The rest is the patch path that removes 9,482 members and the answer (the full `stubs`, `boundary` and `evicted`
  lists); that code is outside the scope and eviction code and was not touched. 3,000 members: about 60 ms p50.

## Before and after: a hub's neighbours (`ops 5 expand`, load 21 to 29)

| case | rounds | engine ms p50 / p95 | engine Minstr p50 | added |
|---|---|---|---|---|
| hub #1 (degree 2,600), 1 hop, unpaged (before; unchanged path) | 3 | 1,341 / 1,884 | 10,783 | 2,581 |
| first page, `limit: 250` | 3 | **209 / 230** | 1,162 | 251 |
| first page, `limit: 500` | 3 | 300 / 330 | 1,676 | 501 |
| `maxNew: 500` (refused with `size` and `boundaryCounts`, nothing applied) | 2 | **29 / 35** | 242 | 0 |

A page of 250 meets the 300 ms target at p95 at this load; a page of 500 is at it. The unpaged expansion is as it was (the same path, 10.8 G
instructions). Only the first page was measured; the later pages (a larger session each) were not, so no claim is made about the total work of paging a whole hub.

## Checks

- Answers byte for byte: a digest (FNV-1a of the JSON text) of the new `stubs`, `boundary`, `evictions`, `reparented`, `remove` and sizes of ten
  cases (`evictScope keep []`, `drop` of 100, and eight budgets over a 500-member session, nodes, bytes and both, with refusals) is equal before and
  after, on a synthetic session of 9,500 members; the 74 `scope_` tests of the runtime pass, and the driver's `evictedNodes` are equal.
- `scope_page::` (7 tests): a hub of 2,400 neighbours in pages joins to the unpaged expansion (hub a member and a stub), in any order of the blocks,
  direction and type pages, the cap's refusal with its size changes nothing, the parameters are read strictly, a subtree scope takes no page.
