# Row export: the cost of one page on a large source (#813), 2026-12-17

Provisional, indicative, one graph, one run, **a loaded machine** (1-minute load average 21 on 8 cores). Raw line: `row-page-scan-20261217.jsonl`; driver `benchmarks/row_page_scan.py`.

**Setup.** Apple M3 (8 cores), macOS 27.2.1, `cargo build --release -p arqlet-runtime --bin layout-command --locked` (thin LTO), revision `bd060320` (main) with only the driver added. One `layout-command --sessions` process; synthetic seeded graph (seed 1): 170,000 nodes in a tree and 330,000 edges between random pairs, 500,000 elements, no properties; `import` with `layout: "defer"`, `limit` 10000 (a bounded session). Wall clock from request line written to answer line read, so it includes JSON in and out.

**exportRows, `limit` 1000, 500 pages in cursor order.** First page 23.2 ms (cold), median 6.8 ms, p90 8.0 ms, last page 5.5 ms, whole walk 3.45 s.

**diffRows, `limit` 1000.** Against the hashes of the whole export (500,000 base rows, an empty answer): 765 ms. Against its second half (250,000 base rows, 1000 answer rows): 220 ms. These include reading and checking the base (JSON of 500,000 `{kind, id, hash}` rows), which the host sends anyway.

**Reading.** The page time does not grow with the position in the export (the later pages are, if anything, quicker, since the cursor leaves fewer rows to select from): the per-page scan of the graph (`O(n)` select, `O(page)` answer) costs a few milliseconds at 500 thousand elements, below the cost of writing the page as JSON. No index is justified by this measurement; the cases that could change that (a source with large properties, many readers at once) are not measured. One run on a loaded machine: a repeat on an idle one is open.
