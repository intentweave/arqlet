#!/bin/sh
# Binary snapshot against JSON (ADR 0046 stage 1, #600): interleaved rounds of `export` and `load`, as JSON text and as a snapshot
# file, on native, the Node addon and WASM; every step a fresh process under `/usr/bin/time -l` (macOS: instructions retired, peak
# footprint). The data is the generated graph of #591 (`warm_start gen`), outside the repository. Run `warm-start.sh`'s `export`
# steps once first (it writes the JSON snapshot the `load` steps read); this script writes the files of the binary steps itself.
#
#   cargo build --release -p arqlet-runtime --example warm_start --locked
#   node packages/node/build.mjs --profile release
#   cargo build -p arqlet-wasm --target wasm32-unknown-unknown --release --locked
#   target/release/examples/warm_start gen DIR && target/release/examples/warm_start export DIR && target/release/examples/warm_start export DIR props
#   sh benchmarks/binary-snapshot.sh DIR ROUNDS > benchmarks/results/binary-snapshot-DATE.jsonl
dir=${1:?usage: binary-snapshot.sh DIR ROUNDS}
rounds=${2:-3}
[ "$(uname -s)" = Darwin ] || { echo "binary-snapshot.sh needs macOS (/usr/bin/time -l)" >&2; exit 1; }
tmp=$(mktemp) || exit 1
trap 'rm -f "$tmp"' EXIT
here=$(cd "$(dirname "$0")/.." && pwd)
native="$here/target/release/examples/warm_start"
stats() { # $1 round, $2 platform, $3 step, $4 variant; reads the `time -l` text on stdin
  awk -v r="$1" -v p="$2" -v s="$3" -v v="$4" '
    /real/ && $2=="real" {real=$1}
    /maximum resident set size/ {rss=$1}
    /instructions retired/ {ins=$1}
    /peak memory footprint/ {fp=$1}
    END {printf "{\"proc\":true,\"round\":%d,\"platform\":\"%s\",\"step\":\"%s\",\"variant\":\"%s\",\"maxRssMiB\":%.1f,\"footprintMiB\":%.1f,\"gInstr\":%.2f}\n", r, p, s, v, rss/1048576, fp/1048576, ins/1e9}'
}
run() { # round platform step variant
  r=$1; p=$2; s=$3; v=$4
  if [ "$p" = native ]; then cmd="$native $s $dir $v"; else cmd="node $here/benchmarks/warm-start.mjs $p $s $dir $v"; fi
  /usr/bin/time -l $cmd 2>"$tmp" | sed "s/^{/{\"round\":$r,\"variant\":\"${v:-structure}\",/"
  grep -v '^{' "$tmp" | head -5 >&2
  stats "$r" "$p" "$s" "${v:-structure}" <"$tmp"
}
r=1
while [ "$r" -le "$rounds" ]; do
  # The properties variant on native only: its WASM and Node steps take minutes (#591) or cannot run (the string limit).
  for v in "" props; do
    for p in native node wasm; do
      [ "$v" = props ] && [ "$p" != native ] && continue
      run "$r" "$p" export-binary "$v"
      run "$r" "$p" load-binary "$v"
      run "$r" "$p" load "$v"
      [ "$p" = native ] || run "$r" "$p" export "$v"
    done
    run "$r" native export "$v"
  done
  r=$((r + 1))
done
