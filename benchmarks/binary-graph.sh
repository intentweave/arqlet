#!/bin/sh
# Binary graph against JSON (ADR 0046 stage 2, #600): interleaved rounds of `import`, from the graph as JSON text and from a graph
# file, on native, the Node addon and WASM; every step a fresh process under `/usr/bin/time -l` (macOS: instructions retired, peak
# footprint). The data is the generated graph of #591 (`warm_start gen`), outside the repository. The import is the one of
# `warm-start.sh` (`limit` 10000, `levelOfDetail` depth 0, `layout: "defer"`, no scene).
#
#   cargo build --release -p arqlet-runtime --example warm_start --locked
#   node packages/node/build.mjs --profile release
#   cargo build -p arqlet-wasm --target wasm32-unknown-unknown --release --locked
#   target/release/examples/warm_start gen DIR && target/release/examples/warm_start graph-binary DIR
#   sh benchmarks/binary-graph.sh DIR ROUNDS > benchmarks/results/binary-graph-DATE.jsonl
dir=${1:?usage: binary-graph.sh DIR ROUNDS}
rounds=${2:-3}
[ "$(uname -s)" = Darwin ] || { echo "binary-graph.sh needs macOS (/usr/bin/time -l)" >&2; exit 1; }
tmp=$(mktemp) || exit 1
trap 'rm -f "$tmp"' EXIT
here=$(cd "$(dirname "$0")/.." && pwd)
native="$here/target/release/examples/warm_start"
stats() { # $1 round, $2 platform, $3 step; reads the `time -l` text on stdin
  awk -v r="$1" -v p="$2" -v s="$3" '
    /real/ && $2=="real" {real=$1}
    /maximum resident set size/ {rss=$1}
    /instructions retired/ {ins=$1}
    /peak memory footprint/ {fp=$1}
    END {printf "{\"proc\":true,\"round\":%d,\"platform\":\"%s\",\"step\":\"%s\",\"maxRssMiB\":%.1f,\"footprintMiB\":%.1f,\"gInstr\":%.2f}\n", r, p, s, rss/1048576, fp/1048576, ins/1e9}'
}
run() { # round platform step
  r=$1; p=$2; s=$3
  if [ "$p" = native ]; then cmd="$native $s $dir"; else cmd="node $here/benchmarks/warm-start.mjs $p $s $dir"; fi
  /usr/bin/time -l $cmd 2>"$tmp" | sed "s/^{/{\"round\":$r,/"
  grep -v '^{' "$tmp" | head -5 >&2
  stats "$r" "$p" "$s" <"$tmp"
}
r=1
while [ "$r" -le "$rounds" ]; do
  for p in native node wasm; do
    run "$r" "$p" import
    run "$r" "$p" import-binary
  done
  run "$r" native graph-binary
  r=$((r + 1))
done
