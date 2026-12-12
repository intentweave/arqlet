# @arqlet/node (provisional)

The Arqlet graph-layout engine as a native Node.js module (Node-API through napi-rs, `crates/node`), with the interface
of the WASM engine of `@arqlet/engine-client` and a WASM fallback. Decided in
[ADR 0030](../../docs/adr/0030-native-node-adapter.md).

- Every call that computes runs on libuv's thread pool, so the event loop keeps running during a layout.
- Sessions keep their snapshot in the module. Different sessions run in parallel, and each session runs its requests
  one at a time, in the order sent.
- Reads of one session (`query`, `neighbourhood`, `details`, `find`, `trace`) run at the same time, each on a thread of
  libuv's pool. The pool has 4 threads unless `UV_THREADPOOL_SIZE` says otherwise, and it also serves other sessions,
  files and DNS: with more reads in flight than threads, the small ones queue behind the large ones (measured in
  `benchmarks/results/reads-parallel-20261209.md`: 8 ms against 0.8 ms median for small reads beside 3 large ones, 16 in
  flight). Set it before the first call that uses the pool (`UV_THREADPOOL_SIZE=16 node app.mjs`); the adapter does not set
  it, since it is a process-wide setting that the host owns (Node reads it once, at the pool's first use; at most 1024).
  `run.exclusiveReads()` counts the reads that had to take the session exclusively (a measurement).
- The answers are the same bytes as the WASM engine's (`node tools/platform-parity.mjs --node`).

```js
import {loadEngine, loadNativeEngine} from '@arqlet/node';
import {createSession} from '@arqlet/engine-client/session.js';

const run = await loadEngine({engine: 'auto'});   // 'native', 'wasm' or 'auto'; default ARQLET_ENGINE, else 'auto'
const session = createSession(run);
await session.import(graph, {limit: 2000});
```

When `'auto'` falls back to WASM, `run.fallbackReason` says why. `nativeLoadError()` gives the same error directly.

### Requests and answers above V8's string limit: `bytes` (provisional, #614)

A JavaScript string holds at most 2^29 - 24 units (about 512 MiB). `run.bytes(request)` and `session.bytes(request, {signal})` take
the request as UTF-8 JSON in a `Buffer` or `Uint8Array` and answer a `Buffer` with the same bytes as the text answer, for `import`,
`load` and `export` of a very large graph. The request is read in place, without a copy, on a pool thread:

- Do not modify, resize or transfer the buffer until the promise settles. A `Uint8Array` over a `SharedArrayBuffer` is refused.
- A string call whose answer passes the limit answers `{ok: false, error: 'tooLargeForString', length, limit, hint}`. A read is
  repeated with `bytes`. A write refused so has already taken effect and its answer is lost: do not repeat it; send such writes with `bytes`.
- A `signal` on `session.bytes` is checked only before the call is sent.
- With the WASM fallback (`engine: 'auto'` without a native module) `bytes` exists too but goes through a string, so the limit still applies.

The raw `nativeBinding()` (the `NativeEngine` class) does not order the calls of one session. Its lock serializes them,
but concurrent `sessionRun` calls on one handle may run in any order. `loadNativeEngine` queues them in the order
sent.

`loadNativeEngine({sessionBytes})` caps the total estimated weight of the sessions. Over that cap, the least recently
used idle session is dropped. `run.sessions()` lists the open sessions.

## Install and platforms

```sh
npm install @arqlet/node
```

The native module comes in one package per platform, installed by npm as an optional dependency of the exact same
version (npm picks the one whose `os`, `cpu` and `libc` match):

| Platform | Package |
|---|---|
| macOS, Apple silicon | `@arqlet/node-darwin-arm64` |
| Linux x64, glibc | `@arqlet/node-linux-x64-gnu` |
| Linux arm64, glibc | `@arqlet/node-linux-arm64-gnu` |
| Windows x64 | `@arqlet/node-win32-x64-msvc` |

The modules are built with the cargo feature `query` (the operation `query`, Cypher over the session's graph); each
package carries its third-party notices (`THIRD_PARTY_NOTICES.md`). On any other platform (musl Linux such as Alpine,
Intel macOS, other architectures, and Linux with a glibc older than 2.35: the Linux modules are built on Ubuntu 24.04 and
need symbols up to `GLIBC_2.35`, checked on both CI builds), or when optional dependencies are switched off, `loadEngine({engine: 'auto'})` falls
back to the WASM engine and sets `run.fallbackReason`; `loadEngine({engine: 'native'})` throws. Build the module for such
a machine from source if you need it.

## Build from source

To build the module for this machine, run:

```sh
node packages/node/build.mjs            # release; --profile fast for tests; --features query for the query operation
node --test packages/node/index.test.mjs
```

The loader looks for the module in this order:

1. the `path` given;
2. `ARQLET_NODE_ADDON`;
3. `arqlet.<platform>-<arch>.node` beside `index.js`;
4. the platform package `@arqlet/node-<key>`, installed with this package.

## Memory: `trimMemory()` (provisional, #488)

Closing a view, a source or a session frees its structures at once (the live heap, `heapBytes` of a `memory` request, falls), but the
allocator may keep the pages, so the process's resident set (RSS) can stay where it was. `run.trimMemory()` asks it to give free pages
back to the operating system (glibc `malloc_trim`, macOS `malloc_zone_pressure_relief`) and answers whether the platform has such a
call (`false` on Windows, musl and in the WASM engine). It runs on the calling thread and can take long on a large heap, so it is never
done on its own. Measured: on macOS it did not lower the footprint (`benchmarks/results/lens-memory-20261209.md`); glibc is not measured.
Lowering the peaks (what the allocator keeps is the high-water mark) is what helped.

One exception to "at once": on a shared session, the revision a large write replaced (8 MiB or more, no reader holding it) is freed
on a release thread, at most two at a time (#551). Right after such a write, `heapBytes`, and a `trimMemory()` called at once, may
still include it.

### A byte cap per session: `maxBytes` (provisional, #590)

`sessionBytes` drops an idle session when the estimates pass it; it never refuses a request, and an allocation that fails in native
code aborts the whole process. For a host that builds large revisions in several sessions of one process, `openSession({maxBytes})`
(or `createSession(engine, {maxBytes})`, or the request `{op: 'sessionLimit', maxBytes}`) gives one session an opt-in cap. A growing
request (`import`, `load`, `patch`, `change`, `diff`, `payload` (with its property loads), `queryWrite`, `expandScope`, and a batch's `write`, `commit` and `properties`) that would
take the session over it answers `{ok: false, error: 'tooLarge', bytes, cap, held}` (`bytes`: the size it would have had, `held`: the
size before) and the session stays exactly as it was: revision, content, change log and open batch. A request is refused only when it takes the session over the cap and makes it larger than it was, so a session that is over (through an uncapped request) can shrink. The open batch counts. `add`, `toggle`, `reveal`, `layout`, `refine`, `keep` and `overview` are not held to the cap: they grow boxes, routes, kept snapshots and caches, and a session can pass its cap through them (a capped request that only shrinks it is still answered).

- **The measure is a portable model, not the heap**: 112 bytes per node and 96 per edge, an index entry, a box and a route, the content's
  cells and the strings, in the same units on native and WASM (`tools/platform-parity.mjs` compares the refusals). It is not the RSS and
  not `heapBytes`: it does not count the change log, kept snapshots, caches, the flat copy of a chunked graph, parse buffers or the
  request's own text. On short strings it is within 0.25 to 4 times the counted heap (a test); a host sets the cap below its memory with a
  factor of its own measurement (`memory`).
- **It refuses before the bulk where the request says enough**: an `import` or `load` is measured once its graph is read into its types
  and before the layout and the tables are built; a `patch` or `change` that only adds, and a batch `write`, from the request alone.
  The request's text and JSON value exist before anything can be measured, so nothing refuses before that. Everything else is built,
  measured and dropped when over (readers never see it), which needs the old revision: a capped session does not take the in-place path.
- **What it does not do**: an allocation failure elsewhere still aborts a native process and traps in WASM; `try_reserve` is used
  nowhere yet. The cap makes it unlikely, not impossible. Freeing after `close` stays host-side (`trimMemory()`, above).

## Accepted gaps (ADR 0030, section 8)

- **Progressive publications are not delivered.** `refineProgressive` answers with its final result only, as the WASM
  engine does without `onPublish`.
- **Phase timings are per process.** With `timings: true` on calls that run at the same time, one request's
  `timings` can include another's phases, or miss some of its own. The answers themselves are unaffected; measure
  phases one request at a time.
- **No musl Linux or Intel macOS binaries.** On those systems, build from source with `build.mjs`, or let
  `loadEngine({engine: 'auto'})` fall back to WASM.

License: MIT OR Apache-2.0.
