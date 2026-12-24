# write-path: a layout session in the write path (example, provisional)

A writer keeps one engine session per view it precomputes, applies each change group as a patch and stores, per revision,
every view's scene and lean snapshot with the digest of the source graph ([ADR 0023](../../docs/adr/0023-primary-store-replicas-and-change-stream.md)
step W1, `createWriteSession` of `@arqlet/engine-client/write-session.js`, #252). `store.mjs` is a directory as the version
store; `run.mjs` writes, restarts the writer and reads.

```sh
sh apps/playground/build.sh examples/fixtures/small.json   # builds packages/engine-client/arqlet.wasm
node examples/write-path/run.mjs                            # ARQLET_ENGINE=native uses @arqlet/node
```

- The store is called once per version with all views. It must keep all of it or nothing (a transaction, or a rename).
- A reader draws `scene` of a record as it is. To change the view, it loads the snapshot (lean: with the source graph).
- A restarted writer needs the source graph of the version it resumes from, in the engine's order (the digest is of the
  graph's text): the store's `source()` gives it. It costs an export of the whole graph, so a large source keeps it less
  often and replays the groups after it with `resume` and `apply`.
- Views beyond their `limit` are bounded: their snapshots are whole, graph included.
- Not covered: properties (`payload`); the host keeps them with its own data.
