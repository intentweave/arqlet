- A layout session in the write path (#252, ADR 0023 step W1, provisional): `createWriteSession` of
  `@arqlet/engine-client/write-session.js` keeps one session per precomputed view, applies each change group as a patch and
  hands every view's scene and lean snapshot, with the digest of the source graph, to the host's store. No new engine
  operation. Example: `examples/write-path/`.
