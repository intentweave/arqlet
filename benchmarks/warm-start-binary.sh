#!/bin/sh
# Record and warm start of the JSON and the binary record (#827, provisional): interleaved rounds, every step a fresh process under
# `/usr/bin/time -l` (macOS: peak footprint, maximum resident set). Only on a machine you may load; nothing is kept outside DIR.
#
#   cargo build -p arqlet-wasm --target wasm32-unknown-unknown --release --locked
#   sh benchmarks/warm-start-binary.sh DIR FILES ROUNDS > benchmarks/results/warm-start-binary-DATE.jsonl
dir=${1:?usage: warm-start-binary.sh DIR FILES ROUNDS}
files=${2:-1000}
rounds=${3:-3}
[ "$(uname -s)" = Darwin ] || { echo "warm-start-binary.sh needs macOS (/usr/bin/time -l)" >&2; exit 1; }
here=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp) || exit 1
trap 'rm -f "$tmp"' EXIT
mkdir -p "$dir"
run() { # round step format
  /usr/bin/time -l node "$here/benchmarks/warm-start-binary.mjs" "$2" "$3" "$dir" "$files" 2>"$tmp" | sed "s/^{/{\"round\":$1,/"
  LC_ALL=C awk -v r="$1" -v s="$2" -v f="$3" '
    /maximum resident set size/ {rss=$1}
    /peak memory footprint/ {fp=$1}
    /real/ && $2=="real" {real=$1}
    END {gsub(",", ".", real); printf "{\"proc\":true,\"round\":%d,\"step\":\"%s\",\"format\":\"%s\",\"maxRssMiB\":%.1f,\"footprintMiB\":%.1f,\"realS\":%s}\n", r, s, f, rss/1048576, fp/1048576, real}' "$tmp"
}
r=1
while [ "$r" -le "$rounds" ]; do
  for f in pending binary json; do run "$r" write "$f"; done
  for f in json binary pending; do run "$r" warm "$f"; done
  r=$((r + 1))
done
