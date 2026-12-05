# Baseline for a local patch path (#431, #257; ADR 0040), 2026-12-05

Measurement of what a small write inside the visible view costs today, before any local patch path exists. Nothing in the engine
changed; the driver is `crates/runtime/examples/patch_stream.rs`.

- Machine: Apple M3 (8 cores), 16 GB, macOS 26.0 (Darwin 25.0.0), rustc 1.99.0, `cargo build --release` (release profile, thin LTO).
- Revision: `c0a4afa` (origin/main, merge of #444) plus the driver (no engine change). Branch `local-patch-431`.
- Load: **the machine was shared with other agents**. Load average 7.3 at the start, 4 to 6 during the small views, **20 at the end
  of the 100k run and the start of the 12k plain run, 6.7 to 10 during the 12k and 24k plain runs**
  (`local-patch-baseline-20261205.jsonl.load`). Every time is a single measurement (median of 2 to 3 samples per cell), not a minimum, and
  absolute milliseconds are noisy, up to a factor of two in the large views. Ratios between the rows of one sample (patch, patch with
  options, fresh layout; taken back to back) are the more reliable numbers. This is a baseline to compare a build against on an idle
  machine, not a performance claim.
- Seed: the driver's xorshift stream starts at 7 for every kind and view; the synthetic graph is `synthetic:N` of `toggle_default.rs`
  (package > dir > file > symbol, 231 nodes per package, 1.5 edges per leaf: 70 % inside a file, 15 % inside a package, 15 % across).
  2 079, 2 772, 11 781, 23 793 and 99 792 nodes.
- Rows: `local-patch-baseline-20261205.jsonl` (one JSON line per patch and configuration, plus a `summary` line per view and configuration).

    cargo build --release -p arqlet-runtime --example patch_stream
    target/release/examples/patch_stream NAME synthetic:N|GRAPH.json VARIANT SAMPLES [default,opts] [KINDS]

## What was measured

A drawing is imported (limit 10 000 nodes, so the 11.8k and 23.8k plain views are bounded imports: `fullGraph` kept, 10 000 nodes
selected plus their ancestors, 12 865 boxes at 24k) and each kind of write is then applied to *that* drawing, independently of the
others (not chained), with `patch_snapshot` (the operation behind `patch`, `change`, `diff` with `apply` and the view catch-up), once per
configuration. Per write: the time of `patch_snapshot` (it includes staging the source graph, its structure and the projection), the
diagnostics (`incrementalPatch: ...`, `Fixed blocks: ...`), crossings, bends, line-node hits, hard violations (published metric),
geometry issues, edges without a route or not at their ends, and the displacement of untouched boxes (absolute boxes that exist before
and after, are not named by the change nor are containers above them, and moved or were resized by more than 0.5 units). The reference
is a **fresh layout of the same patched view** (`arqlet_layout::compute(view, None, ...)`, same options, no earlier drawing); its time
is the layout only, so a patch (which also projects) is not exactly comparable to it in the last few percent.

Configurations: `default` (nothing set: the patch lays every node out again from the earlier places) and `opts` (`incrementalPatch` +
`stableOrder` + `fixedBlocks`: every patch path that exists today).

Views: `plain` (default options, every container open, individual edges: a layered drawing with edges across containers; 2.1k, 2.8k, 11.8k
and 23.8k source nodes, the last two bounded) and `open1` / `open-all` (`levelOfDetail` depth 1 / 99, edges lifted: the abstracting
views; 2.8k, 11.8k, 23.8k and a 100k source for `open1`). Kinds: `add_node` (a node into an open container with two edges to its
siblings), `remove_node` (a visible leaf with its edges), `add_edge` (between two siblings), `add_edge_across` (between leaves of
different containers), `remove_edge`, `property` (label and kind of a leaf), `reparent` (a leaf to another open container), and in
bounded views `outside_node` and `outside_edge` (a write the view does not project). In `open1` the visible nodes are collapsed
containers, so only `add_node` (into the open top-level container) had candidates; the other kinds were skipped there.

## Findings

1. **Every write is a warm full layout; no path is local.** `default` places and routes all nodes again: 99 to 100 % of the untouched
   boxes move in the plain views, also for a property-only change. The patch takes 0.82 to 0.87 of a fresh layout's time (median over
   kinds) at 2.1k to 23.8k nodes: the warm start saves little. Absolute (loaded machine): 0.5 s at 2.1k, 0.7 to 0.9 s at 2.8k, 4.6 to 10.5 s at
   11.8k, 6.2 to 13.3 s at 23.8k.
2. **`incrementalPatch` declines every time, with one reason per view type.** 71 of 71 plain writes: `the area <root> is layered; an import is
   cheaper there` (the check runs before any layout and names the first dirty area that is layered, which is the root or a container
   whatever the write). 43 of 43 writes in abstracting views: `the view abstracts`. 0 of 114 writes were local.
3. **`opts` costs more than `default`.** The decline comes after staging, then `fixedBlocks` keeps untouched containers as blocks in placement
   but still routes the whole view: 1.16 (2.1k), 1.30 (2.8k), 1.83 (11.8k), 1.64 (23.8k) times a fresh layout (median over kinds). `fixedBlocks` gave up
   (`Fixed blocks: off (...)`) in 3 of 71 plain writes (all in `reparent` at 2.1k and 2.8k). Crossings of the blocks result are 0.975 to 1.006, bends 0.994 to 1.003 of the
   fresh layout.
4. **Quality of today's warm patch against a fresh layout** (plain): crossings 1.006 to 1.017 at 2.1k to 2.8k, 0.98 to 0.99 at 11.8k, 0.997 to 1.008 at 23.8k;
   bends 0.97 to 0.99. Crossings and bends are not the problem of today's patch; time and stability are. Line-node hits: 0 in all patched
   drawings. G4 (hard violations, which here are shared line segments): the patched drawing is above the fresh layout in 14 of 142 plain rows (6 of 71 in `default`, 8 of 71 in `opts`) of the two
   configurations (e.g. 4 against 0, 3 against 0, 10 against 0 at 23.8k `add_edge_across` in `default`; the synthetic import itself has 3 to 4 shared pairs at
   2.1k and 11.8k, and the fresh layout of the patched view sometimes has none): the warm patch inherits shared lines the fresh layout does not have. The fresh layout of a `reparent` has hits (4
   at 23.8k, 13 in one sample) that the patches do not.
5. **No write fails G3** (missing route, ends not at their ports) and none has more geometry issues than the fresh layout: 0 of 295 rows.
6. **Abstracting views.** `open1` has 72 to 2 592 visible boxes: 16 ms (2.8k), 0.5 s (11.8k), seconds (23.8k); the result equals the fresh layout (the abstracting path always
   lays out from scratch; crossings and bends 1.000), `open-all` at 2.8k is 0.31 s per write, also equal. At a 100k source (`open1`, 2 592 boxes, 21.9k view edges) the import took 85 s
   (`default`) and 55 s (`opts`) here, and one `add_node` patch took 55 s (`default`) and 72 s (`opts`), the same as the fresh layout of the view
   (55 s): the abstract projection and layout dominate, a local path has to avoid both. The other samples of that run did not finish in the 20 minute limit (load 20): **the 100k source has one data point**.
7. **Writes outside the view.** Through the direct `patch` path they are not cheap: 5 to 6 s (11.8k) and 7 to 12 s (23.8k) for a node or an edge under hidden
   containers or between hidden leaves, the same as a write inside (a bounded view is laid out again over its selection). The cheap path of #433 (`catchUp: "none"`) is in the views
   layer (`views.rs`, `patch_up`) and is not reached by this driver. How often a write falls outside: the bounded views hold 10 000 of 11 781
   source nodes (plus ancestors; 85 %) at 12k and 12 865 of 23 793 (54 %) and 14 258 of 28 149 edges (51 %) at 24k, so a uniformly random write lands
   outside 15 % to 49 % of the time here, and about 90 % at a 100k source with a 10k view (arithmetic, not measured). Real change streams are not uniform; measure
   on a real stream before sizing anything on this.
8. **`property`** (label and kind of one leaf) costs a full layout in every configuration and moves 100 % of the boxes in `default` (0 % in `opts` at 2.1k, where `fixedBlocks`
   holds everything but the completion still runs over the whole view). Nothing recognises that a change of `kind`, or of a label that does not resize the box, changes no geometry.

Not measured: chained writes (drift), batches in one patch, WASM, the three deployment modes through `dispatch`, a bounded plain view of a 100k source (the import alone
needs minutes), the deferred layout, a real export. The design's measurement plan lists them.

## Tables

Per view, variant, kind and configuration; `n` is the number of samples (2 or 3), `ms` the median of `patch_snapshot`, `fresh ms` the median fresh
layout of the same patched view, `crossings/fresh` and `bends/fresh` the mean ratio, `hits` and `hard` the values per sample with the fresh layout's in brackets,
`untouched moved` the mean share of untouched boxes that moved, `reason` the most common diagnostic. `outside_*` rows are only shown for bounded views.

| view | variant | kind | config | n | ms (median) | fresh ms | crossings/fresh | bends/fresh | hits (fresh) | hard (fresh) | untouched moved | reason |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| s2k | plain | add_node | default | 2 | 555 | 656 | 1.006 | 0.988 | 0/0 (0/0) | 4/4 (4/4) | 100 % | none (option off) |
| s2k | plain | add_node | opts | 2 | 756 | 656 | 1.000 | 0.999 | 0/0 (0/0) | 4/4 (4/4) | 100 % | full layout: the area <id> is layered; an import is cheaper there |
| s2k | plain | remove_node | default | 2 | 553 | 654 | 1.008 | 0.986 | 0/0 (0/0) | 4/4 (4/4) | 100 % | none (option off) |
| s2k | plain | remove_node | opts | 2 | 766 | 654 | 1.001 | 0.996 | 0/0 (0/0) | 4/4 (4/4) | 100 % | full layout: the area <id> is layered; an import is cheaper there |
| s2k | plain | add_edge | default | 2 | 544 | 647 | 1.007 | 0.989 | 0/0 (0/0) | 4/4 (4/4) | 100 % | none (option off) |
| s2k | plain | add_edge | opts | 2 | 744 | 647 | 1.001 | 0.999 | 0/0 (0/0) | 4/4 (4/4) | 51 % | full layout: the area <id> is layered; an import is cheaper there |
| s2k | plain | add_edge_across | default | 2 | 517 | 618 | 1.013 | 0.992 | 0/0 (0/0) | 4/4 (4/4) | 100 % | none (option off) |
| s2k | plain | add_edge_across | opts | 2 | 705 | 618 | 1.000 | 1.000 | 0/0 (0/0) | 4/4 (4/4) | 94 % | full layout: the area <id> is layered; an import is cheaper there |
| s2k | plain | remove_edge | default | 2 | 509 | 602 | 1.006 | 0.988 | 0/0 (0/0) | 4/4 (4/4) | 100 % | none (option off) |
| s2k | plain | remove_edge | opts | 2 | 711 | 602 | 1.000 | 0.998 | 0/0 (0/0) | 4/4 (4/4) | 100 % | full layout: the area <id> is layered; an import is cheaper there |
| s2k | plain | property | default | 2 | 502 | 601 | 1.006 | 0.988 | 0/0 (0/0) | 4/4 (4/4) | 100 % | none (option off) |
| s2k | plain | property | opts | 2 | 696 | 601 | 1.000 | 0.998 | 0/0 (0/0) | 4/4 (4/4) | 0 % | full layout: the area <id> is layered; an import is cheaper there |
| s2k | plain | reparent | default | 2 | 505 | 652 | 0.994 | 0.991 | 0/0 (0/0) | 4/4 (4/0) | 100 % | none (option off) |
| s2k | plain | reparent | opts | 2 | 1122 | 652 | 0.987 | 1.003 | 0/0 (0/0) | 2/4 (4/0) | 100 % | full layout: the area <id> is layered; an import is cheaper there + blocks off in 1 |
| s3k | plain | add_node | default | 3 | 853 | 967 | 1.007 | 0.981 | 0/0/0 (0/0/0) | 0/0/0 (1/2/2) | 100 % | none (option off) |
| s3k | plain | add_node | opts | 3 | 1259 | 967 | 0.997 | 0.993 | 0/0/0 (0/0/0) | 0/0/0 (1/2/2) | 97 % | full layout: the area <id> is layered; an import is cheaper there |
| s3k | plain | remove_node | default | 3 | 879 | 956 | 1.015 | 0.981 | 0/0/0 (0/0/0) | 0/0/0 (2/1/2) | 100 % | none (option off) |
| s3k | plain | remove_node | opts | 3 | 1277 | 956 | 1.006 | 0.994 | 0/0/0 (0/0/0) | 0/0/0 (2/1/2) | 100 % | full layout: the area <id> is layered; an import is cheaper there |
| s3k | plain | add_edge | default | 3 | 878 | 1041 | 1.008 | 0.983 | 0/0/0 (0/0/0) | 0/0/0 (0/0/1) | 100 % | none (option off) |
| s3k | plain | add_edge | opts | 3 | 1287 | 1041 | 0.998 | 0.994 | 0/0/0 (0/0/0) | 0/0/0 (0/0/1) | 97 % | full layout: the area <id> is layered; an import is cheaper there |
| s3k | plain | add_edge_across | default | 3 | 885 | 1010 | 1.009 | 0.981 | 0/0/0 (0/0/0) | 0/0/0 (2/1/0) | 100 % | none (option off) |
| s3k | plain | add_edge_across | opts | 3 | 1288 | 1010 | 1.002 | 0.996 | 0/0/0 (0/0/0) | 0/0/0 (2/1/0) | 100 % | full layout: the area <id> is layered; an import is cheaper there |
| s3k | plain | remove_edge | default | 3 | 879 | 1071 | 1.010 | 0.981 | 0/0/0 (0/0/0) | 0/0/0 (0/0/1) | 100 % | none (option off) |
| s3k | plain | remove_edge | opts | 3 | 1278 | 1071 | 1.001 | 0.994 | 0/0/0 (0/0/0) | 0/0/0 (0/0/1) | 99 % | full layout: the area <id> is layered; an import is cheaper there |
| s3k | plain | property | default | 3 | 746 | 874 | 1.010 | 0.984 | 0/0/0 (0/0/0) | 0/0/0 (0/0/0) | 100 % | none (option off) |
| s3k | plain | property | opts | 3 | 1079 | 874 | 1.000 | 0.996 | 0/0/0 (0/0/0) | 0/0/0 (0/0/0) | 97 % | full layout: the area <id> is layered; an import is cheaper there |
| s3k | plain | reparent | default | 3 | 723 | 871 | 1.017 | 0.974 | 0/0/0 (0/0/0) | 0/0/0 (2/2/0) | 100 % | none (option off) |
| s3k | plain | reparent | opts | 3 | 1914 | 871 | 1.008 | 0.994 | 0/0/0 (0/0/0) | 0/0/0 (2/2/0) | 94 % | full layout: the area <id> is layered; an import is cheaper there + blocks off in 2 |
| s3k | open1 | add_node | default | 3 | 16 | 15 | 1.000 | 1.000 | 0/0/0 (0/0/0) | 0/0/0 (0/0/0) | 69 % | none (option off) |
| s3k | open1 | add_node | opts | 3 | 16 | 15 | 1.000 | 1.000 | 0/0/0 (0/0/0) | 0/0/0 (0/0/0) | 69 % | full layout: the view abstracts |
| s3k | open-all | add_node | default | 3 | 323 | 318 | 1.000 | 1.000 | 0/0/0 (0/0/0) | 1/1/1 (1/1/1) | 100 % | none (option off) |
| s3k | open-all | add_node | opts | 3 | 324 | 318 | 1.000 | 1.000 | 0/0/0 (0/0/0) | 1/1/1 (1/1/1) | 100 % | full layout: the view abstracts |
| s3k | open-all | remove_node | default | 3 | 316 | 310 | 1.000 | 1.000 | 0/0/0 (0/0/0) | 1/0/0 (1/0/0) | 94 % | none (option off) |
| s3k | open-all | remove_node | opts | 3 | 314 | 310 | 1.000 | 1.000 | 0/0/0 (0/0/0) | 1/0/0 (1/0/0) | 94 % | full layout: the view abstracts |
| s3k | open-all | add_edge | default | 3 | 311 | 311 | 1.000 | 1.000 | 0/0/0 (0/0/0) | 1/1/1 (1/1/1) | 61 % | none (option off) |
| s3k | open-all | add_edge | opts | 3 | 321 | 311 | 1.000 | 1.000 | 0/0/0 (0/0/0) | 1/1/1 (1/1/1) | 61 % | full layout: the view abstracts |
| s3k | open-all | add_edge_across | default | 3 | 314 | 318 | 1.000 | 1.000 | 0/0/0 (0/0/0) | 1/1/1 (1/1/1) | 0 % | none (option off) |
| s3k | open-all | add_edge_across | opts | 3 | 323 | 318 | 1.000 | 1.000 | 0/0/0 (0/0/0) | 1/1/1 (1/1/1) | 0 % | full layout: the view abstracts |
| s3k | open-all | remove_edge | default | 3 | 315 | 310 | 1.000 | 1.000 | 0/0/0 (0/0/0) | 1/0/1 (1/0/1) | 55 % | none (option off) |
| s3k | open-all | remove_edge | opts | 3 | 313 | 310 | 1.000 | 1.000 | 0/0/0 (0/0/0) | 1/0/1 (1/0/1) | 55 % | full layout: the view abstracts |
| s3k | open-all | property | default | 3 | 316 | 311 | 1.000 | 1.000 | 0/0/0 (0/0/0) | 1/1/1 (1/1/1) | 0 % | none (option off) |
| s3k | open-all | property | opts | 3 | 313 | 311 | 1.000 | 1.000 | 0/0/0 (0/0/0) | 1/1/1 (1/1/1) | 0 % | full layout: the view abstracts |
| s3k | open-all | reparent | default | 3 | 324 | 322 | 1.000 | 1.000 | 0/0/0 (0/0/0) | 1/0/0 (1/0/0) | 94 % | none (option off) |
| s3k | open-all | reparent | opts | 3 | 323 | 322 | 1.000 | 1.000 | 0/0/0 (0/0/0) | 1/0/0 (1/0/0) | 94 % | full layout: the view abstracts |
| s12k | open1 | add_node | default | 3 | 546 | 547 | 1.000 | 1.000 | 0/0/0 (0/0/0) | 0/0/0 (0/0/0) | 46 % | none (option off) |
| s12k | open1 | add_node | opts | 3 | 542 | 547 | 1.000 | 1.000 | 0/0/0 (0/0/0) | 0/0/0 (0/0/0) | 46 % | full layout: the view abstracts |
| s24k | open1 | add_node | default | 3 | 3519 | 3506 | 1.000 | 1.000 | 0/0/0 (0/0/0) | 1/1/1 (1/1/1) | 30 % | none (option off) |
| s24k | open1 | add_node | opts | 3 | 3488 | 3506 | 1.000 | 1.000 | 0/0/0 (0/0/0) | 1/1/1 (1/1/1) | 30 % | full layout: the view abstracts |
| s100k | open1 | add_node | default | 1 | 55445 | 55281 | 1.000 | 1.000 | 0 (0) | 0 (0) | 100 % | none (option off) |
| s100k | open1 | add_node | opts | 1 | 72376 | 55281 | 1.000 | 1.000 | 0 (0) | 0 (0) | 100 % | full layout: the view abstracts |
| s12k | plain | add_node | default | 2 | 7047 | 10382 | 0.988 | 0.991 | 0/0 (0/0) | 3/3 (4/4) | 100 % | none (option off) |
| s12k | plain | add_node | opts | 2 | 11286 | 10382 | 1.000 | 0.997 | 0/0 (0/0) | 4/4 (4/4) | 100 % | full layout: the area <id> is layered; an import is cheaper there |
| s12k | plain | remove_node | default | 2 | 9909 | 11458 | 0.990 | 0.992 | 0/0 (0/0) | 3/3 (0/3) | 100 % | none (option off) |
| s12k | plain | remove_node | opts | 2 | 18765 | 11458 | 0.983 | 0.999 | 0/0 (0/0) | 3/4 (0/3) | 100 % | full layout: the area <id> is layered; an import is cheaper there |
| s12k | plain | add_edge | default | 2 | 7137 | 8261 | 0.991 | 0.989 | 0/0 (0/0) | 3/3 (7/8) | 100 % | none (option off) |
| s12k | plain | add_edge | opts | 2 | 20844 | 8261 | 0.985 | 0.997 | 0/0 (0/0) | 2/4 (7/8) | 100 % | full layout: the area <id> is layered; an import is cheaper there |
| s12k | plain | add_edge_across | default | 2 | 4619 | 6951 | 0.983 | 0.999 | 0/0 (0/0) | 3/3 (4/2) | 100 % | none (option off) |
| s12k | plain | add_edge_across | opts | 2 | 17519 | 6951 | 0.975 | 0.998 | 0/0 (0/0) | 4/2 (4/2) | 100 % | full layout: the area <id> is layered; an import is cheaper there |
| s12k | plain | remove_edge | default | 2 | 10456 | 10473 | 0.983 | 0.990 | 0/0 (1/0) | 3/3 (4/0) | 100 % | none (option off) |
| s12k | plain | remove_edge | opts | 2 | 18886 | 10473 | 0.995 | 0.997 | 0/0 (1/0) | 4/4 (4/0) | 100 % | full layout: the area <id> is layered; an import is cheaper there |
| s12k | plain | property | default | 2 | 4773 | 5665 | 0.988 | 0.991 | 0/0 (0/0) | 3/3 (4/4) | 100 % | none (option off) |
| s12k | plain | property | opts | 2 | 15678 | 5665 | 1.000 | 0.997 | 0/0 (0/0) | 4/4 (4/4) | 100 % | full layout: the area <id> is layered; an import is cheaper there |
| s12k | plain | reparent | default | 2 | 7278 | 10477 | 0.982 | 0.991 | 0/0 (0/0) | 3/3 (1/4) | 100 % | none (option off) |
| s12k | plain | reparent | opts | 2 | 11209 | 10477 | 0.976 | 1.000 | 0/0 (0/0) | 4/4 (1/4) | 100 % | full layout: the area <id> is layered; an import is cheaper there |
| s12k | plain | outside_node | default | 2 | 6286 | 7239 | 0.988 | 0.991 | 0/0 (0/0) | 3/3 (4/4) | 100 % | none (option off) |
| s12k | plain | outside_node | opts | 2 | 16669 | 7239 | 1.000 | 0.997 | 0/0 (0/0) | 4/4 (4/4) | 100 % | full layout: the area <id> is layered; an import is cheaper there |
| s12k | plain | outside_edge | default | 2 | 4924 | 5828 | 0.988 | 0.991 | 0/0 (0/0) | 3/3 (4/4) | 100 % | none (option off) |
| s12k | plain | outside_edge | opts | 2 | 10270 | 5828 | 1.000 | 0.997 | 0/0 (0/0) | 4/4 (4/4) | 100 % | full layout: the area <id> is layered; an import is cheaper there |
| s24k | plain | add_node | default | 2 | 6386 | 7668 | 0.998 | 0.984 | 0/0 (0/0) | 0/0 (0/0) | 99 % | none (option off) |
| s24k | plain | add_node | opts | 2 | 12398 | 7668 | 1.000 | 0.998 | 0/0 (0/0) | 0/0 (0/0) | 99 % | full layout: the area <id> is layered; an import is cheaper there |
| s24k | plain | remove_node | default | 2 | 9443 | 7743 | 0.997 | 0.983 | 0/0 (0/0) | 0/0 (3/0) | 99 % | none (option off) |
| s24k | plain | remove_node | opts | 2 | 12589 | 7743 | 0.998 | 0.996 | 0/0 (0/0) | 0/0 (3/0) | 99 % | full layout: the area <id> is layered; an import is cheaper there |
| s24k | plain | add_edge | default | 2 | 6199 | 8260 | 0.998 | 0.984 | 0/0 (0/0) | 0/0 (0/0) | 99 % | none (option off) |
| s24k | plain | add_edge | opts | 2 | 12763 | 8260 | 1.000 | 0.998 | 0/0 (0/0) | 0/0 (0/0) | 99 % | full layout: the area <id> is layered; an import is cheaper there |
| s24k | plain | add_edge_across | default | 2 | 6877 | 8343 | 0.997 | 0.983 | 3/0 (0/0) | 10/0 (0/0) | 99 % | none (option off) |
| s24k | plain | add_edge_across | opts | 2 | 28053 | 8343 | 0.968 | 0.996 | 0/0 (0/0) | 1/1 (0/0) | 100 % | full layout: the area <id> is layered; an import is cheaper there |
| s24k | plain | remove_edge | default | 2 | 10275 | 13473 | 1.008 | 0.985 | 0/0 (0/0) | 0/0 (0/0) | 99 % | none (option off) |
| s24k | plain | remove_edge | opts | 2 | 20476 | 13473 | 0.994 | 1.000 | 0/0 (0/0) | 0/1 (0/0) | 100 % | full layout: the area <id> is layered; an import is cheaper there |
| s24k | plain | property | default | 2 | 13287 | 15669 | 0.998 | 0.984 | 0/0 (0/0) | 0/0 (0/0) | 99 % | none (option off) |
| s24k | plain | property | opts | 2 | 21706 | 15669 | 1.000 | 0.998 | 0/0 (0/0) | 0/0 (0/0) | 99 % | full layout: the area <id> is layered; an import is cheaper there |
| s24k | plain | reparent | default | 2 | 7548 | 9312 | 0.995 | 0.985 | 0/0 (4/0) | 0/0 (13/0) | 99 % | none (option off) |
| s24k | plain | reparent | opts | 2 | 15287 | 9312 | 0.997 | 0.998 | 0/0 (4/0) | 0/0 (13/0) | 99 % | full layout: the area <id> is layered; an import is cheaper there |
| s24k | plain | outside_node | default | 2 | 7092 | 8606 | 0.998 | 0.984 | 0/0 (0/0) | 0/0 (0/0) | 99 % | none (option off) |
| s24k | plain | outside_node | opts | 2 | 14086 | 8606 | 1.000 | 0.998 | 0/0 (0/0) | 0/0 (0/0) | 99 % | full layout: the area <id> is layered; an import is cheaper there |
| s24k | plain | outside_edge | default | 2 | 11716 | 11692 | 0.998 | 0.984 | 0/0 (0/0) | 0/0 (0/0) | 99 % | none (option off) |
| s24k | plain | outside_edge | opts | 2 | 22975 | 11692 | 1.000 | 0.998 | 0/0 (0/0) | 0/0 (0/0) | 99 % | full layout: the area <id> is layered; an import is cheaper there |
