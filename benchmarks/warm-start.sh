#!/bin/sh
# Warm-start measurement of #591 (ADR 0046 stage 0): interleaved rounds of import, load and export on native, the Node addon and
# WASM, every step a fresh process under `/usr/bin/time -l` (macOS: instructions retired, peak footprint). Only on a machine you
# may load; the data is generated outside the repository.
#
#   cargo build --release -p arqlet-runtime --example warm_start --locked
#   node packages/node/build.mjs --profile release
#   cargo build -p arqlet-wasm --target wasm32-unknown-unknown --release --locked
#   target/release/examples/warm_start gen DIR            # 450 000 nodes, 1 000 000 edges, 800 B of properties per node
#   sh benchmarks/warm-start.sh DIR ROUNDS > benchmarks/results/warm-start-DATE.jsonl
#
# Output: one JSON line per step result (the drivers' own lines), each followed by a `proc` line with the process totals of
# that run (`maxRssMiB`, `footprintMiB`, `gInstr` = instructions retired in billions, `realS`), tagged with the round.
dir=${1:?usage: warm-start.sh DIR ROUNDS}
rounds=${2:-5}
[ "$(uname -s)" = Darwin ] || { echo "warm-start.sh needs macOS (/usr/bin/time -l: instructions retired, peak footprint)" >&2; exit 1; }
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
  for v in "" props; do
    for s in import load export; do
      for p in native node wasm; do run "$r" "$p" "$s" "$v"; done
    done
    for p in node wasm; do run "$r" "$p" baseline "$v"; done
    # The parse breakdown (native only): once per round.
    run "$r" native breakdown "$v"
  done
  r=$((r + 1))
done
