# view-cache: a stateless HTTP host over the view cache (example, provisional)

[ADR 0033](../../docs/adr/0033-shared-source-many-views.md) step 4 (#368). No dependencies beyond Node 24 and the WASM engine.

```sh
sh apps/playground/build.sh examples/fixtures/small.json        # builds packages/engine-client/arqlet.wasm
node examples/view-cache/server.mjs examples/fixtures/small.json --id orders --port 8780
curl -X QUERY localhost:8780/sources/orders/view -d '{"limit": 3, "request": {"op": "scene"}}'
node --test examples/view-cache/view-cache.test.mjs              # the same flow, asserted
```

- `QUERY /sources/<id>/view` takes the cache request as its body; `POST` with the same body is accepted (proxies and CDNs
  support `QUERY` unevenly). The body names the view by `descriptor`, `{limit, options}`, `viewKey` or `leaseToken`, may carry
  `request` (an operation on the view) and `lease: {ttlMs}`. The host adds `now` (its clock): the engine reads none.
- The server keeps nothing per client. 200 answers carry `viewKey`, `sourceRevision` and `cache: {hit, shared, forked, admitted}`;
  404 is `unknown` (view or lease: send the descriptor); 409 is `stale` (the descriptor names a revision the source has left).
- `POST /sources/<id>/write` applies a source `patch`, to show a new revision and a view catching up.
- Routing is optional: every process loads the source and answers any request. Routing by source id raises the hit rate only.
- `engine.mjs` calls the WASM exports (`lw_source_open`, `lw_source_run`, `lw_cache_run`, `lw_cache_stats`) directly; there is no
  `engine-client` wrapper yet. The test also asserts the `viewKey`s that the native flow of `crates/runtime/tests/view_cache.rs`
  produces.
