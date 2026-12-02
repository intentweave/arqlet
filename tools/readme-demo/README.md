# README interaction recording

`docs/assets/examples/explore-graph.gif` is a capture of a real browser running
Arqlet's WASM engine, `createSession`, `createViewController`, and `renderSvg`.
The graph is the synthetic seven-node fixture in `index.html`; no local or private
source data is used. It shows a collapsed service, its expanded components, a
highlighted API-to-store path, and the collapsed service again.

The four browser screenshots are held for two seconds each. Processing pauses
are omitted, so the GIF demonstrates features, **not execution latency**. It is
not a recording of the playground UI: this is a small standalone consumer of the
same engine, controller and SVG viewer. It does not show the WebGL overview.
The published GIF was recorded against engine source commit
`c056f95` (the base of this documentation branch), with Node 24 and headless Chrome
on macOS. Frame size: 1000 × 640; four frames, eight seconds, looping.

## Reproduce

From the repository root, with Node 24+, Rust's `wasm32-unknown-unknown` target,
and Google Chrome installed:

```sh
cargo build -p arqlet-wasm --target wasm32-unknown-unknown --release --locked
OUT=/tmp/arqlet-readme-frames node tools/readme-demo/record.mjs
```

The recorder starts its own loopback-only server and an isolated headless Chrome
profile, clicks the three controls, checks that the graph renders, captures four
PNGs, then shuts down Chrome and the server. No npm dependencies are needed.
`CHROME` overrides the executable path (the default is the macOS app path).
`ARQLET_DEMO_WASM` overrides the WASM path. It writes the frame paths and a small
`provenance.json` with the capture time and module path to `OUT`.

On macOS, encode with the system ImageIO framework (no extra dependency):

```sh
swift tools/readme-demo/encode.swift /tmp/arqlet-readme-frames \
  docs/assets/examples/explore-graph.gif
cp /tmp/arqlet-readme-frames/1.png docs/assets/examples/explore-graph.png
```

On other systems, an optional GIF encoder can use `0.png` through `3.png` in that
order, with a two-second delay per frame and looping enabled. Open the GIF and
inspect all frames after encoding, especially node labels and the highlighted
path. Browser/font changes can alter the pixels; the GIF is a documentation
asset, not a golden screenshot test or a performance result.

For a static view, the PNGs in `OUT` can be used without the encoder. The page
can also be opened on the recorder's temporary server while adapting the capture.
