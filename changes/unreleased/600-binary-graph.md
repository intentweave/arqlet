- **Added: the graph as a binary file, `import` and `export` without JSON (ADR 0046 stage 2, #600; provisional).** `import` with
  `bytes: true` reads an `ARQB` graph file (`kind` 1: string table, node and edge columns, the graph's constraints, ports and buses as
  one JSON value) that comes beside the request instead of `graph`, and `export` with `format: "binary"` and `graph` writes one
  (`graph` as an object: that graph as it is, unresolved edges included; `graph: true`: the session's source graph). The session
  answers, exports and lays out as after the JSON import; the same bytes natively and in WASM; every refusal of stage 1 applies
  (`badBinary`, `unsupportedFormat`, `tooLarge`, a snapshot file given as a graph is refused naming its kind) and leaves the session
  as it was. Through the framed call of stage 1 (`lw_session_run_framed`, `sessionRunFramed`, `session.framed`); JSON stays the
  default and the reference. Measured: `benchmarks/results/binary-graph-20261213.md`.
  Refused with `badRequest`: `maxFileBytes` or `verifyCrc` of the wrong type (also for `load`), `graph` with `bytes: true`; with an
  `error` naming the form: `export` `graph` that is neither an object nor `true`; `partialSession`: `graph: true` of a scope session.
