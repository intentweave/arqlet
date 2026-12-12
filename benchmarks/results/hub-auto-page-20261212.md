# Automatic first page at hubs: expansion of a hub, before and after (ADR 0043 step 6d, 2026-12-12)

Target (#586): an expansion under **300 ms at p95**. Driver: `crates/runtime/examples/scopes_memory.rs`, part `expand` (from PR #627), the case
"hub #1 (degree 2600), 1 hop" (`expandScope` at the hub, `hops: 1`, no page field; the scope is one leaf with the hub as a stub, so the first round
demands the hub's adjacency). The driver got one switch, `AUTOPAGE=1`, which opens its sessions with `autoPage: true` (above 500, page 250);
nothing else in it changed.

## Machine, build, revision, load, n

- Apple M3 (8 cores), macOS 27.2.1, rustc 1.99.0, `--release` (thin LTO), cargo feature `query`; synthetic graph of #586 (seed 586, 176,000 nodes,
  385,605 edges, hub degrees 2,600 / 1,701 / 1,100 / 700 / 450). Measured at head `c6a8a833` (branch `hub-auto-page` on main `b4ecb7f2`); the review fixes that followed (a refactor of the candidate scan in `expand.rs`, validation of `autoPage`) were not re-measured.
- **Load: shared machine, 1-minute load average 15 to 33 during the runs, given per row.** Not an idle machine; the figures are an upper
  bound for an idle one (instruction counts do not move with load and are given).
- n = 5 repetitions per row (p95 is the maximum for n <= 19). Two passes (1 and 2), each running the four modes one after the other with
  the same binary: `plain` (no option, the code of main for this case), `auto` (`AUTOPAGE=1`), `lazy` (`LAZY=1`: opened and expanded with `layout: "defer"`),
  `lazyauto` (both). "Before" is the same binary without the option: the path below the threshold is the unchanged code, so there is no second build.
- Times are `engine + host` (the host's block building from an index, as in `serve-targets-20261212.md`), 3 rounds in every row. `Mi` = engine
  instructions retired (millions).

```sh
cargo build --release -p arqlet-runtime --features query --example scopes_memory
E=target/release/examples/scopes_memory
$E ops 7 expand                         # before (plain)
AUTOPAGE=1 $E ops 7 expand              # after
LAZY=1 $E ops 7 expand                  # before, layout: "defer"
LAZY=1 AUTOPAGE=1 $E ops 7 expand       # after, layout: "defer"
```

## The hub (degree 2,600), one hop, no page requested: first page (250 of 2,581 members)

| mode | pass | p50 / p95 ms | Mi | first view after | load | against 300 ms |
|---|---|---|---|---|---|---|
| before (unpaged, 2,581 new members) | 1 | 1,269 / 2,156 | 10,822 | | 32 | missed |
| before | 2 | 871 / 878 | 10,749 | | 21 | missed |
| **after (`autoPage: true`; first page: 250 of 2,581 members)** | 1 | 130 / 150 | 1,171 | | 29 | met in these runs |
| **after** | 2 | 109 / 116 | 1,170 | | 20 | met in these runs |
| before, `layout: "defer"` | 1 | 452 / 473 | 3,623 | 586 ms | 25 | missed (and the view is another 0.59 s) |
| before, `layout: "defer"` | 2 | 409 / 472 | 3,612 | 533 ms | 17 | missed |
| **after, `layout: "defer"` (first page, 250 members)** | 1 | 105 / 148 | 948 | 22 ms | 24 | met in these runs |
| **after, `layout: "defer"`** | 2 | 101 / 116 | 947 | 21 ms | 16 | met in these runs |

For comparison, in the same runs the explicit `limit: 250` request took 119 / 128 ms (pass 1, load 31) and 104 / 106 ms (pass 2, load 21), 1,165 Mi:
the automatic page costs the same as the explicit one, plus about 6 Mi for counting the candidates (1,170 against 1,165 Mi): unchanged within 0.5 % for opted-in sessions, and unchanged code for sessions without the option. Instructions fell
from 10.8 G to 1.17 G (-89 %). The answer of the automatic page is the explicit page's, byte for byte (tests `scope_autopage::`; parity line
"auto page at a hub").

## Below the threshold: nothing changes

The cases of the part that are not over 500 new members were run with the option on as well. Instructions (p50 Mi, user mode, does not depend on
load), plain / auto: ordinary stub, 1 hop 24.5 / 24.6; subtree stub, 1 level 171.4 / 171.3; all child stubs of a 9.5k tree 890.8 / 893.6; hub of degree
1,100 at 0 hops (`hops: 0` is not paged) 197.6 / 197.6. The wall times of those rows differ by noise (load). The answers of the unpaged path are
byte-identical to the answers without the option (tests).

## What this does not show

- The page is the first 250 of 2,581 neighbours; the remaining 2,331 take ten more pages (their cost was not measured here; a later page also lays out its
  members), so a host that needs the whole neighbourhood may pay more in total than with one unpaged expansion. The option
  buys the first answer within the target, not the whole neighbourhood.
- n is 5 per row and the load was 15 to 33: the p95 figures are maxima of five runs under load. The 300 ms target is met with a factor of two or
  more of margin in all four "after" rows; the "before" rows miss it in all four.
- A hub of 501 to about 1,000 new members is paged although an unpaged expansion would have been within the target (0.28 ms per new member at load 13
  puts 1,000 at about 280 ms): the default threshold 500 is a margin for load, not the edge of the target. It was not measured at other
  thresholds.
- Layout of the first page (`layout: "patch"`, the default) of 250 members is included in the times above; `lazy` rows leave it to the first view.
