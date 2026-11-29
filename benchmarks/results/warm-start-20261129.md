# Warm start from a stored snapshot: `load` against `import` (#305)

Measured 2026-11-29 at commit 52e485e (branch `warm-start`, on main f25935d; the engine is main's as of f25935d: main has
changed since (interned ids, #302), so a repeat on the current main will differ; the tree measured is that commit except that
the cache's engine-version probe, a later comment edit and the review changes (the record's `content` and `sequence`,
`session.load` fix) came after the runs and do not touch the engine or the timed paths, apart from the record now carrying
`content`, which is empty for these runs). Machine: Apple M3 (8 cores, 16 GB), macOS 26.0 arm64, rustc 1.99.0, Node v24.21.0. Build: `release`
(lto thin), native binaries and `@arqlet/node` built from main at f25935d (the engine is unchanged by the branch; the working
tree also held the engine-client changes of #305). Data: the `benchmarks/overview/generate.py` graphs of `throughput.py`
(seed 1; code-index shaped; 100 000 and 1 000 000 nodes; SHA-256 in the rows), first view `levelOfDetail {nodes: 1000, edges:
3000}`, `liftEdges`, limit 10 000. Raw rows: `warm-start-20261129.jsonl` (engine, `layout-command --sessions`, one fresh
process per measurement under `/usr/bin/time -l`), `warm-start-compress-20261129.jsonl` (Node zlib),
`warm-start-cache-20261129.jsonl` (the source cache end to end in a Node host). Drivers: `benchmarks/scaling/warm_start.py`,
`warm_start_compress.mjs`, `warm_start_cache.mjs`, `warm_start_summary.py` (this file's tables).

**Which numbers to trust.** The machine was shared with other builds and agents the whole time: the 1-minute load average was
4 to 6.5 on 8 cores (recorded per row). Every row has 3 repetitions and the spread is small (the min-max in each cell), so
the *ratios* between variants run back to back are reliable; the absolute times are probably higher than on an idle machine and
should not be quoted as such. The profile rows ran under `sample` (slower, one repetition, a load of up to 9 in one row): only
the shares are used, never their times. The 1M `load-lean` profile is too short (0.05 s) to hold samples and is empty.
Compression times run in one Node process on the same loaded machine: ratios and decompression are reliable, compress times are
upper bounds. Memory is the process's true peak resident size (`/usr/bin/time -l`), not polled.

## 1. Engine: `load` of an exported snapshot against `import` (native session, no scene in the answer)

Variants: `import` (the graph as one request), `load-whole` (snapshot with its source graph), `load-lean` (source graph left
out, `sourceDigest` in its place), `load-whole-scene` (`load` with the scene in the answer: what `session.load` asks for;
the cache asks for none). `+digest`, `+export`, `+memory` are a second message to the session started by `load-whole` (the
peak memory of those rows is that of the whole process, `export` included).

| size | variant | reps | seconds median (min-max) | peak resident MB median (min-max) | load1 range |
|---|---|---|---|---|---|
| 100000 | import | 3 | 0.795 (0.768-0.872) | 229 (227-229) | 5.73-6.53 |
| 100000 | load-lean | 3 | 0.012 (0.012-0.012) | 14 (14-14) | 5.73-5.89 |
| 100000 | load-whole | 3 | 0.075 (0.074-0.078) | 75 (75-75) | 5.73-5.89 |
| 100000 | load-whole-scene | 3 | 0.179 (0.174-0.186) | 178 (177-178) | 5.73-5.89 |
| 100000 | load-whole+digest | 3 | 0.027 (0.027-0.029) | 341 (341-341) | 4.02-4.02 |
| 100000 | load-whole+export | 3 | 0.189 (0.167-0.195) | 341 (341-341) | 4.02-4.02 |
| 100000 | load-whole+memory | 3 | 0.005 (0.004-0.005) | 341 (341-341) | 4.02-4.02 |
| 1000000 | import | 3 | 5.585 (5.312-5.632) | 1772 (1648-1775) | 4.66-4.85 |
| 1000000 | load-lean | 3 | 0.028 (0.028-0.029) | 30 (30-30) | 4.66-5.2 |
| 1000000 | load-whole | 3 | 0.672 (0.643-0.679) | 631 (631-631) | 4.66-4.87 |
| 1000000 | load-whole-scene | 3 | 1.713 (1.640-1.768) | 1554 (1538-1554) | 4.66-5.2 |
| 1000000 | load-whole+digest | 3 | 0.330 (0.327-0.338) | 2939 (2744-2941) | 5.38-5.44 |
| 1000000 | load-whole+export | 3 | 1.819 (1.797-2.816) | 2939 (2744-2941) | 5.38-5.44 |
| 1000000 | load-whole+memory | 3 | 0.024 (0.024-0.026) | 2939 (2744-2941) | 5.38-5.41 |

- 100000: graph 17458968 B, whole snapshot 20517194 B, lean 3116903 B
- 1000000: graph 180627896 B, whole snapshot 187330347 B, lean 7306432 B

Read: at 1M nodes the engine's `load` of the whole snapshot takes 0.67 s against 5.6 s for `import` (8.3x; 10.6x at 100k) with
631 MB of peak memory against 1.77 GB (2.8x less). The lean snapshot loads in 0.03 s (it holds no source graph; a session
started from it has nothing to diff against). `digest`, which the cache runs to verify a stored record, costs 0.33 s at 1M
(half of the load); `export`, which a precompute runs once, 1.8 s and 2.9 GB of peak memory, since the whole snapshot is built
as one answer.

### Share of JSON parsing in `load`

`sample` profile of the process during the message (call tree split as in `throughput.py`):

- profile 100000 import: 836 busy samples (1 ms): layout 63%, structure 15%, json parse 8%, projection 5%, other 3%, validate 3%, index 3%
- profile 100000 load-whole: 75 busy samples (1 ms): json parse 84%, other 16%
- profile 100000 load-lean: 12 busy samples (1 ms): json parse 92%, other 8%
- profile 1000000 import: 6913 busy samples (1 ms): structure 31%, layout 30%, json parse 12%, validate 9%, other 7%, index 6%, projection 5%, json write 0%
- profile 1000000 load-whole: 691 busy samples (1 ms): json parse 84%, other 16%, json write 0%
- profile 1000000 load-lean: 0 busy samples (1 ms): 

JSON parsing is 84% of the engine's `load` at both sizes (about 0.56 s of 0.67 s at 1M), against 8% (100k) and 12% (1M) of an
import, whose time is layout and structure.

## 2. Snapshot size and compression (Node zlib; zstd is `zlib.zstdCompressSync` in Node 24, no dependency)

Whole = with the source graph; lean = without. `raw` rows give `JSON.parse` in a JS host. 3 repetitions per row.

| size | snapshot | codec | level | bytes | ratio | compress ms | decompress ms (or JSON.parse ms) | load1 |
|---|---|---|---|---|---|---|---|---|
| 100000 | lean | raw | | 3116903 | 1 | | 15 (12-17) | 5.91-5.91 |
| 100000 | lean | brotli | 5 | 275549 | 11.3 | 28 (28-28) | 3 (3-4) | 5.91-5.91 |
| 100000 | lean | brotli | 8 | 269166 | 11.6 | 56 (55-58) | 3 (3-3) | 5.91-5.91 |
| 100000 | lean | gzip | 6 | 341921 | 9.1 | 27 (27-28) | 3 (2-3) | 5.91-5.91 |
| 100000 | lean | gzip | 9 | 319825 | 9.7 | 97 (95-99) | 2 (2-2) | 5.91-5.91 |
| 100000 | lean | zstd | 3 | 346179 | 9.0 | 6 (5-6) | 2 (2-2) | 5.91-5.91 |
| 100000 | lean | zstd | 10 | 263141 | 11.8 | 35 (35-36) | 2 (2-2) | 5.91-5.91 |
| 100000 | whole | raw | | 20517194 | 1 | | 131 (127-156) | 5.9-5.9 |
| 100000 | whole | brotli | 5 | 1581369 | 13.0 | 171 (168-172) | 19 (18-19) | 5.9-5.9 |
| 100000 | whole | brotli | 8 | 1584256 | 13.0 | 473 (467-657) | 19 (17-21) | 5.9-5.9 |
| 100000 | whole | gzip | 6 | 2043201 | 10.0 | 157 (152-166) | 16 (13-17) | 5.9-5.9 |
| 100000 | whole | gzip | 9 | 1888677 | 10.9 | 743 (740-765) | 14 (13-15) | 5.9-5.9 |
| 100000 | whole | zstd | 3 | 2001696 | 10.2 | 43 (40-46) | 17 (15-18) | 5.91-5.91 |
| 100000 | whole | zstd | 10 | 1449307 | 14.2 | 282 (239-307) | 11 (11-13) | 5.91-5.91 |
| 1000000 | lean | raw | | 7306432 | 1 | | 39 (30-40) | 5.25-5.25 |
| 1000000 | lean | brotli | 5 | 458626 | 15.9 | 54 (54-55) | 5 (5-7) | 5.15-5.15 |
| 1000000 | lean | brotli | 8 | 455586 | 16.0 | 123 (122-124) | 5 (5-6) | 5.15-5.15 |
| 1000000 | lean | gzip | 6 | 718174 | 10.2 | 59 (58-59) | 5 (4-5) | 5.25-5.25 |
| 1000000 | lean | gzip | 9 | 692176 | 10.6 | 325 (323-331) | 4 (4-4) | 5.15-5.25 |
| 1000000 | lean | zstd | 3 | 540145 | 13.5 | 9 (9-9) | 4 (4-4) | 5.15-5.15 |
| 1000000 | lean | zstd | 10 | 450336 | 16.2 | 63 (63-66) | 3 (3-4) | 5.15-5.15 |
| 1000000 | whole | raw | | 187330347 | 1 | | 1125 (1102-1250) | 5.76-5.91 |
| 1000000 | whole | brotli | 5 | 14126300 | 13.3 | 1460 (1425-1484) | 169 (163-207) | 5.75-5.81 |
| 1000000 | whole | brotli | 8 | 14269487 | 13.1 | 4519 (4120-4702) | 199 (173-275) | 5.48-5.75 |
| 1000000 | whole | gzip | 6 | 18352255 | 10.2 | 1348 (1339-1375) | 125 (123-168) | 5.76-5.76 |
| 1000000 | whole | gzip | 9 | 16959641 | 11.0 | 7181 (7096-7390) | 199 (143-322) | 5.49-5.71 |
| 1000000 | whole | zstd | 3 | 17630542 | 10.6 | 263 (260-275) | 113 (111-126) | 5.44-5.44 |
| 1000000 | whole | zstd | 10 | 13108175 | 14.3 | 1927 (1910-2079) | 95 (94-101) | 5.25-5.44 |

Read: the whole snapshot is about as large as the source graph as JSON (187 MB against 181 MB at 1M) and compresses 10 to 14
times: gzip 6 18.4 MB, zstd 3 17.6 MB (and 4x faster to write and as fast to read), zstd 10 13.1 MB, brotli 5 14.1 MB. Decompression
costs 0.1 to 0.2 s at 1M for every codec, so the codec is a storage and write-time decision, not a cold-start one. The lean snapshot
is 7.3 MB raw (0.45 to 0.72 MB compressed) at 1M.

## 3. The source cache end to end (native engine in Node, file source, one process per measurement)

`use()` from nothing resident to the session answering, including the source's own read (`readMs`: for import the graph file
read and `JSON.parse`d; for a warm start the record file read, decompressed and `JSON.parse`d), the JSON round trip into the
engine, the engine's work, and (with the digest) the verification.

| size | variant | reps | use() total ms median (min-max) | of it the source's own read ms | peak resident MB | held MB | load1 |
|---|---|---|---|---|---|---|---|
| 100000 | import | 3 | 1559 (1551-1574) | 89 (86-89) | 448 (446-450) | 56 | 5.1 |
| 100000 | warm-zstd (digest verified) | 3 | 272 (268-273) | 129 (126-132) | 294 (294-294) | 36 | 5.1 |
| 100000 | warm-zstd-nodigest | 3 | 238 (235-240) | 128 (126-128) | 304 (294-304) | 36 | 5.1 |
| 100000 | warm-gzip (digest verified) | 3 | 271 (268-275) | 129 (124-131) | 293 (293-304) | 36 | 5.1 |
| 1000000 | import | 3 | 12656 (12262-13833) | 1034 (1005-1157) | 3212 (3102-3213) | 539 | 4.0-5.0 |
| 1000000 | warm-zstd (digest verified) | 3 | 2432 (2299-3775) | 1312 (1209-1369) | 2003 (1905-2005) | 337 | 4.0-4.8 |
| 1000000 | warm-zstd-nodigest | 3 | 2149 (2130-2499) | 1306 (1276-1618) | 2000 (2000-2004) | 337 | 4.0-4.8 |
| 1000000 | warm-gzip (digest verified) | 3 | 2465 (2388-2477) | 1355 (1277-1360) | 2024 (2022-2083) | 337 | 4.0-4.6 |

Read (the factors apply to a record of the *current* revision; a record older than the source is caught up by `diff` only
for graphs within the import limit of 10 000 nodes, since the cache refreshes larger ones by import: for them an older record
is not loaded at all (`rejected.bounded`) and the start is an import. No catch-up row was measured: at 100k and 1M it would be
the import row, and below the limit the load is too small to matter.) End to end a cold start at 1M nodes takes 2.1 to 2.5 s from a stored snapshot against 12.7 s by import (5.2x with the
digest verified, 5.9x without) and 2.0 GB of peak process memory against 3.2 GB; at 100k 0.27 s against 1.56 s (5.7x). Of the
warm 2.4 s at 1M, 1.3 s is the host's read of the record (file, decompression and `JSON.parse` in JS: 1.1 s of it), 0.3 s the digest,
and the rest the engine's `load` (0.67 s) and the JSON round trip into it. The host's parse and re-stringify of the record is thus
larger than the engine's own parse. The held size is smaller after a warm start (337 against 539 MB at 1M): the structure and indexes an import builds are not
part of a snapshot and are, most likely, rebuilt lazily by the first operation that needs them (not verified: no row measures
the held size after a first request). Admission uses the record's `bytes` (539 MB), the conservative figure. Precompute (`prepare` row of the jsonl): import 6.3 s, record 2.7 s, zstd 0.27 s at 1M.

## 4. Is a compact snapshot encoding worth building?

Not now. The measured warm start already is 5 to 8 times faster than import and 10 to 14 times smaller on disk with plain
compression. A binary or columnar encoding could remove at most the engine's parse (0.56 s of the 0.67 s `load`, 84%) and
part of the host's 1.3 s read; it would be a new format to version and to keep byte-identical on every platform, for a gain of
under a second on a cold start that takes 2.4 s. The cheaper lever, if the cold start at 1M is to be shorter, is not a format but
handing the decompressed text straight to the engine (`session.text` of `@arqlet/node` takes the request as text) so the host
neither parses nor re-stringifies it: an estimate of about 1.3 s saved (the host's parse; the stringify was not measured on its
own), keeping `engineVersion`, the source node count and the digest as small fields beside the text in the record. That is not
built here: it needs the measurement to be repeated with it.
