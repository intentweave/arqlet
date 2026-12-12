# Profile of the slow WASM paths at 450k nodes (#615)

Profile only; no engine code is changed or committed. Provisional. Follows `warm-start-20261212.md` (#591).

- **Machine:** Apple M3 (8 cores), 16 GiB, macOS 27.2.1, shared with other agents. 1-minute load average 6 to 46 during the runs (recorded in every driver line as `load`); wall times are inflated and noisy. **Instructions retired** (`/usr/bin/time -l`, whole process) and process CPU time (`cpuMs`) are given beside wall time.
- **Revision:** `origin/main` f3222fbb (engine 0.15.0). Build: `--release` (thin LTO, names kept), `wasm32-unknown-unknown`, Rust 1.99.0, Node v24.21.0 (V8 default flags unless stated). Native: `warm_start` example, `--release`.
- **Data:** synthetic, seed 591 (`warm_start gen`), 800 B of properties per node, nodes : edges = 1 : 2.222 as in #591. Sizes 50k / 100k / 200k / 450k nodes (request for `load` with properties 75.5 / 152.5 / 308.6 / 715.2 MiB). Outside the repository, deleted afterwards.
- **Steps:** each a fresh process: `load` with properties = snapshot plus `content`; `export` = `import`, `payload`, `export`, `content` in one process (as `warm-start.mjs wasm export ... props`).
- **Commands:**

```sh
CARGO_BUILD_JOBS=2 cargo build --release -p arqlet-runtime --example warm_start --locked
CARGO_BUILD_JOBS=2 cargo build -p arqlet-wasm --target wasm32-unknown-unknown --release --locked
for n in 50000 100000 200000 450000; do  # edges = n * 2.222, 800 B
  target/release/examples/warm_start gen DIR/n$n $n <edges> 800
  target/release/examples/warm_start export DIR/n$n; target/release/examples/warm_start export DIR/n$n props
done
/usr/bin/time -l target/release/examples/warm_start load DIR/n$n props
/usr/bin/time -l node benchmarks/warm-start.mjs wasm load DIR/n$n props        # also: export
node --cpu-prof --cpu-prof-dir=P benchmarks/warm-start.mjs wasm load DIR/n100000 props   # self time per function
node --no-liftoff ...                                                              # tiering
node --trace-gc ...                                                                # GC count
WARM_START_PREGROW_MIB=1000 node benchmarks/warm-start.mjs wasm load DIR/n100000 props  # driver option added here
```

The driver `benchmarks/warm-start.mjs` gained two small options: `WARM_START_PREGROW_MIB=n` (alloc then free of one block before the step) and, for a module built with the local statistics below, a `grow` field in each line.

## Verdict in one paragraph

**The cost is `memory.grow`, plus the garbage collections V8 starts because of it, not the engine's own work.** In the 450k `load` with properties, 61 % of the CPU samples are in the dlmalloc function that calls `memory.grow` (`dlmalloc::sys::System::alloc`) and 28 % in the V8 garbage collector (together 89 %); the engine's own code is about 11 % (about 13 s of 124 s). dlmalloc grows the memory in steps of about 110 KiB (2,818 / 5,646 / 11,224 grows for 50k / 100k / 200k nodes), and each grow costs more the larger the memory already is, so the total is superlinear (about 2.7 to 2.9 times instructions per doubling), consistent with a quadratic cost from a grow count linear in the size times a per-grow cost that rises with the memory. Growing the memory in a few large blocks (a local experiment, below) brings the 450k `load` from 111 s (p50 in #591) to 6 to 8 s, `payload` from 150 s to 5.6 s and `export` from 25.9 s to 2.7 s, with the answers' sizes unchanged (hashes not compared), and makes the WASM-to-native ratio a constant 2.4 to 2.9 in instructions.

## 1. Scaling curve (WASM `load` with properties, no change to the engine)

| nodes | request MiB | native `load`: ms / process G instr | WASM `load`: ms (cpu ms) / process G instr | ratio instr | wasm memory MiB | grows (count) |
|---:|---:|---:|---:|---:|---:|---:|
| 50k | 75.5 | 506 / 3.2 | 2,352 (2,953) / 20.5 | 6.4 | 317 | 2,818 |
| 100k | 152.5 | 639 / 6.2 | 5,991 (8,034) / 55.1 | 8.9 | 636 | 5,646 |
| 200k | 308.6 | 1,306 / 12.8 | 17,802 (23,026) / 144.5 | 11.3 | 1,296 | 11,224 |
| 450k (#591, p50 of 5) | 715.2 | 2,403 / 29.6 | 111,182 (min 58,483) / 745 | 25 | about 3,100 to 3,700 | not counted |

(The grow counts come from the local statistics build below, run on the same inputs.) Native grows linearly (instructions 3.2, 6.2, 12.8 G per 50k, 100k, 200k: 2.0 times per doubling). WASM grows **2.7 to 2.9 times in instructions and 2.5 to 3.0 times in wall time per doubling**, and the 450k point (2.25 times 200k nodes) costs 6.2 times the 200k wall time. The ratio to native grows with size: **superlinear, which points to the allocator and memory, not to a constant factor.**

Other steps, WASM, no change (wall ms, p50 of one run each; the steps of one process):

| nodes | `import` | `payload` | `export` (structure + properties, 157 MiB at 200k) | `content` |
|---:|---:|---:|---:|---:|
| 50k | 513 | 1,730 | 1,339 | 217 |
| 100k | 888 | 4,500 | 1,371 | 416 |
| 200k | 3,032 | 15,269 (13,180 in a second run) | 2,470 (3,443) | 1,038 |
| 450k (#591, with structure-only export) | 3,550 | 150,245 (min 53,749) | 25,856 (min 11,760) | 1,593 |

`payload` is the step that blows up (2.6, 3.4 times per doubling; 10 times from 200k to 450k). `export` is about flat up to 200k (the answer string is built once) and jumps only near 450k, where the memory is largest: it is the same effect, hitting the growth of the answer's buffer.

## 2. Where the time goes (CPU profile, `node --cpu-prof`, self time)

`load` with properties. Function names come from the name section of the release build.

| | 100k (7.6 s) | 450k (124 s) |
|---|---:|---:|
| `dlmalloc::sys::System::alloc` (the `memory.grow` call) | **52.7 %** (4.0 s) | **61.2 %** (75.9 s) |
| V8 garbage collector | 13.3 % (1.0 s) | 28.1 % (34.8 s) |
| `str::pattern::StrSearcher::next_match` + `is_contained_in` (string search in the runtime) | 9.5 % | 3.6 % |
| `BTreeMap<String, Value>::insert` (`serde_json` `Value` objects) | 5.7 % | 1.6 % |
| `dlmalloc::malloc` / `free` / `unlink_chunk` | 3.9 % | 1.1 % |
| `serde_json` parse (`parse_str`, `skip_to_escape`, `from_utf8`, ...) | about 5 % | about 1.5 % |
| the rest (typed parse, `Column::set`, SipHash, clones) | below 1 % each | below 1 % each |

`--trace-gc` (100k): 975 mark-compact collections (and 1 scavenge) in a 4 MB JavaScript heap, one per about 6 grows: they are triggered by the growth of the WebAssembly memory (external memory), not by the engine's data. Their share grows with the memory: 28 % at 450k.

## 3. Candidates

| | verdict | numbers |
|---|---|---|
| 1. dlmalloc with `memory.grow` | **Confirmed, the dominant cause** (the grow *calls*, and what V8 does on each). | 53 % (100k) and 61 % (450k) of the samples in `System::alloc`; one block of 1,000 MiB grown before the step takes the 100k `load` from 56.9 to 16.1 G instructions and 8.1 to 1.65 s CPU; a block of 1,800 MiB takes the 200k `load` from 144.5 to 30.7 G and 17.8 to 4.5 s wall, and 200k `payload` from 13.2 to 3.5 s. |
| 1b. atomic counters of the allocator wrapper (`Counting`) | **No measurable cost.** | `Counting`, `grew` and `fetch_add` do not appear in the profile (below 0.1 %); on `wasm32-unknown-unknown` without the atomics feature they are plain loads and stores. The patched build of section 4 keeps them and reaches about 2.4 times native in instructions, so they are not a cause. |
| 2. `serde_json::Value` trees, `t.clone()` in `Content::from_answer` | **Minor on WASM, but real.** | `BTreeMap<String, Value>::insert` 5.7 % (100k), 1.6 % (450k); `Value` clone 0.3 to 0.6 %. After the grow cost is removed the engine is 2.4 to 2.9 times native in instructions (the normal range), and native itself spends 46 % of `load` in `Content::from_answer` and the `Value` parse (`warm-start-20261212.md`). The string search (`StrSearcher::next_match`, 9.5 % at 100k) is a lead in the runtime, not yet traced to its caller. |
| 3. memory near 4 GiB | **Partly.** The size matters through the per-grow cost, not through a ceiling effect on its own. | The cost per grow grows with the memory (see below); 450k with a 3,000 MiB block grown first **fails** (`capacity overflow`, an allocation of the 715 MiB request fails: the 4 GiB ceiling leaves no room with that much reserved), with a 2,000 MiB block it runs in 44.7 s and 317 G instructions (the remaining growth, 2,000 to 2,891 MiB, still costs). Peak 3.1 to 3.7 GiB leaves little room for fragmentation. |
| 4. V8 tiering (Liftoff, TurboFan), compile, GC | **Tiering refuted; GC is a consequence of the grows.** | `--no-liftoff` (everything compiled optimised up front): 53.5 G instructions against 55.1 G, 8.5 s against 6.0 s wall at 100k: no gain. GC: 13 % (100k), 28 % (450k) of the samples, 975 collections at 100k, started by the memory growth (above). |

Cost per grow (100k, profile): 4.0 s over 5,646 grows is 0.7 ms; at 450k 75.9 s over an estimated 25,000 grows (about 2.25 times the 200k count) is about 3 ms. The cost per grow rises with the memory already committed (the grow count is linear in the size), which is consistent with a quadratic total; the measured growth is superlinear, 2.7 to 2.9 times instructions per doubling, not a fitted exponent. The instruction counts say the same: the extra of the 100k `load` over the pre-grown run is 40.8 G instructions for 5,646 grows, about 7 M instructions per grow. **What V8 or the kernel does in a grow to make it so expensive was not isolated**, only that it grows with the size and that avoiding the many calls removes it.

Why so many grows: the statistics show 2,738 of the 2,818 grows at 50k come from allocations below 256 KiB, each growing the memory by 1 to 2 pages (64 KiB each; average 1.8 pages): dlmalloc asks `memory.grow` for just what the top of its heap lacks, with no padding, and the Vecs and strings of a 370 MiB request are built by reallocation.

## 4. Experiment: growing in large blocks (local, not committed)

A local patch of the allocator wrapper in `crates/wasm/src/lib.rs` (not committed; it is the diff the file's `Counting` would get): after an allocation that grew the memory, allocate and free once more a block of `max(16 MiB, memory/8)`, so that dlmalloc keeps it as free space and the next small allocations need no grow. Plus the counters of the statistics. The patch is not in the repository and the exact local diff could not be recovered (no stash or reflog entry holds it); the block below is **reconstructed; the run used an equivalent local patch**. The answers keep their sizes (450k `export` and `content`: 374.7 and 344.7 MiB, as in #591); **the hashes were not compared**, so byte identity is unchecked.

| nodes | `load`: ms (cpu ms) / process G instr, **with** the patch | before | native G instr | ratio instr | grows (count) | wasm memory MiB |
|---:|---:|---:|---:|---:|---:|---:|
| 50k | 556 (733) / 9.4 | 2,352 / 20.5 | 3.2 | 2.9 | 12 | 317 |
| 100k | 1,141 (1,327) / 16.5 | 5,991 / 55.1 | 6.2 | 2.7 | 12 | 640 |
| 200k | 2,406 (2,598) / 31.3 | 17,802 / 144.5 | 12.8 | 2.4 | 13 | 1,432 |
| 450k | **6,050** (6,238) / **72.5** | 111,182 (p50, #591) / 745 | 29.6 | **2.4** | 13 | 3,117 |

The 450k "before" figures (111 s, 150 s, 25.9 s, 745 G instructions) come from #591 on revision 0ff5f1ec, under a different load and with a structure-only export. **No unpatched 450k run was repeated on the revision of this profile** (the 124 s run is the profiled one, section 2), so the 10.3 times is across revisions, not a same-revision before and after. The 50k to 200k pairs are same-revision.

(A second 450k run: 7,677 ms, 7,511 ms CPU. 450k with properties at the load average of 8 to 10 at that time; the 111 s of #591 was at 9 to 85. The instruction counts are the comparable figure: 745 G to 72.5 G, 10.3 times fewer.)

450k, the other steps with the patch (one process, load average 8): `import` 3,207 ms, `payload` **5,590 ms** (150,245 in #591), `export` **2,729 ms** (25,856 in #591, whose structure-only export was a different run: the same `export` after `payload` without the patch was not measured at 450k), `content` 1,886 ms; 17 grows in all, wasm memory 2,741 MiB, maxRss 3,505 MiB. The instruction ratio WASM to native is now flat at 2.4 to 2.9 from 50k to 450k: **linear**.

Cost of the patch: the memory is up to 12.5 % larger at the end of a step (1,432 against 1,296 MiB at 200k; 3,117 MiB at 450k, near the 4 GiB ceiling: at 450k the headroom matters, see candidate 3). A simple pre-grow by the host (`WARM_START_PREGROW_MIB`) gives most of it without an engine change (100k: 56.9 to 16.1 G instr), but needs the size known and fails near the ceiling.

```rust
// Reconstructed from the rule above; the run used an equivalent local patch. wasm32 only.
#[cfg(target_arch = "wasm32")]
fn reserve_after_grow(before_pages: usize) {
    let after = core::arch::wasm32::memory_size(0);
    if after > before_pages {
        // The allocation grew the memory: keep max(16 MiB, memory / 8) free for the next small allocations.
        let bytes = (16usize << 20).max(after * 65_536 / 8);
        if let Ok(l) = std::alloc::Layout::from_size_align(bytes, 16) {
            unsafe {
                let q = std::alloc::System.alloc(l);
                if !q.is_null() {
                    std::alloc::System.dealloc(q, l);
                }
            }
        }
    }
}
// In Counting::alloc and ::realloc:
//   let before = core::arch::wasm32::memory_size(0);
//   let p = System.alloc(layout);            // or System.realloc(...)
//   reserve_after_grow(before);              // then the existing counters
```

`lw_grow_stats` (local, in the statistics build only; not a repository export) returned the counters of the wrapper: the number of grows (calls where `memory_size` increased), the pages grown in total, and the number and average pages of the grows caused by allocations below 256 KiB (2,738 of 2,818 at 50k, average 1.8 pages). The driver printed them as the `grow` field of each line.

## 5. Recommendations

1. **Grow the memory geometrically in the allocator wrapper** (cause 1, the main fix). A few lines in `Counting::alloc/realloc` for `wasm32` as in the experiment (reserve `max(16 MiB, memory/8)`; cap it so that the reserve never takes the last of the 4 GiB). Measured: 450k `load` with properties 111 s to 6 to 8 s, `payload` 150 s to 5.6 s, `export` 25.9 s to 2.7 s, process instructions 745 G to 72.5 G; answers unchanged in size. Check the byte identity of the answers, the 4 GiB ceiling (the patch's 3,117 MiB at 450k is close) and `platform-parity`. **Required before the change is adopted** (open conditions of the follow-up):
   - answers byte-identical (hashes compared at 50k, 100k, 150k and 200k against the unpatched build; they were not compared here);
   - `tools/platform-parity.mjs` passes;
   - behaviour near 4 GiB: the reserve must not take room the next large allocation needs (for example, skip the reserve above about 3 GiB); the reserve must bypass the `LIVE` and `PEAK` counters (it is allocated and freed at once, and must not raise the reported peak); a failed reserve (null from `System.alloc`) is ignored.

   Alternatives: a different global allocator for wasm (not tried), or `lw_reserve(bytes)` called by the host (needs the request size; the host knows it).
2. **Cap and release (cause 3).** A ceiling check so that the reserve is given up when the memory is near 4 GiB (the pre-grow of 3,000 MiB failed at 450k); and the engine's peak (3.1 to 3.7 GiB here) is what the binary snapshot or a streaming `load` (#591) would lower: after fix 1 the WASM `load` of 715 MiB is no longer time-bound but memory-bound.
3. **After fix 1, the engine's own cost is 2.4 times native** (instructions): then the earlier findings apply (the typed snapshot parse is 98 % of a structure-only `load`; `Content::from_answer` with `Value` clones and parse is about half of a `load` with properties). The `StrSearcher` share (9.5 % at 100k, before fix 1) should be traced to its caller (a `contains` or `find` on a per-property string).
4. Not worth it: tiering flags (no effect), removing the counting wrapper (not in the profile).

## Not done, limits

- Pre-grow commands used: 100k `WARM_START_PREGROW_MIB=1000`; 200k `WARM_START_PREGROW_MIB=1800`; 450k `WARM_START_PREGROW_MIB=2000` (runs, 44.7 s) and `WARM_START_PREGROW_MIB=3000` (fails), each as `node benchmarks/warm-start.mjs wasm load DIR/n<N> props`.
- `lw_alloc` zero-fills, so the pre-grow touches the whole block: RSS and page faults of the block are counted in the process instructions of the pre-grown runs.
- The GC share was traced (`--trace-gc`) at 100k only; the 450k share (28 %) comes from the CPU profile.
- The profile run is perturbed by the profiler: 124 s against 111 s for the unprofiled #591 p50.

- Single runs per point for the scaling table (load average 6 to 46, wall times inflated); instruction counts are the stable figure. The no-patch 450k profile run took 124 s with the profiler on; the 450k `export` was not re-run without the patch.
- The number of grows at 450k without the patch was not counted (extrapolated). Why a grow is expensive (V8 memory handling, macOS kernel, or the ArrayBuffer and external-memory accounting) was not isolated; no Linux or Chrome measurement was made, so the size of the effect elsewhere is unknown.
- The experiment patch is not in this commit (engine code stays unchanged); it is a ten-line change in `Counting` plus the counters. Rebuild with it to reproduce section 4.
