#!/bin/sh
# Peak memory of writing and loading a large binary snapshot record, one buffer against chunks (#1133, provisional): interleaved
# rounds, every step a fresh process under `/usr/bin/time -l` (macOS: maximum resident set, peak footprint). Only on a machine you
# may load; the data lives in DIR, outside the repository.
#
#   python3 -c 'import json,importlib.util as u; s=u.spec_from_file_location("g","benchmarks/generate.py"); g=u.module_from_spec(s); s.loader.exec_module(g); json.dump(g.synthetic(150000,12), open("DIR/graph.json","w"))'
#   sh benchmarks/snapshot-chunks.sh DIR ROUNDS native wasm > benchmarks/results/snapshot-chunks-1133-DATE.jsonl
dir=${1:?usage: snapshot-chunks.sh DIR ROUNDS ENGINE...}
rounds=${2:-3}
shift 2
[ "$(uname -s)" = Darwin ] || { echo "snapshot-chunks.sh needs macOS (/usr/bin/time -l)" >&2; exit 1; }
here=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp) || exit 1
trap 'rm -f "$tmp"' EXIT
run() { # round step engine mode
  /usr/bin/time -l node "$here/benchmarks/snapshot-chunks.mjs" "$2" "$3" "$4" "$dir" 2>"$tmp" | sed "s/^{/{\"round\":$1,/"
  LC_ALL=C awk -v r="$1" -v s="$2" -v e="$3" -v m="$4" '
    /maximum resident set size/ {rss=$1}
    /peak memory footprint/ {fp=$1}
    END {printf "{\"proc\":true,\"round\":%d,\"step\":\"%s\",\"engine\":\"%s\",\"mode\":\"%s\",\"maxRssMiB\":%.1f,\"footprintMiB\":%.1f}\n", r, s, e, m, rss/1048576, fp/1048576}' <"$tmp"
}
r=1
while [ "$r" -le "$rounds" ]; do
  for e in "$@"; do
    run "$r" write "$e" one
    run "$r" write "$e" chunks
    [ "$r" = 1 ] && { cmp "$dir/record-one.bin" "$dir/record-chunks.bin" && echo "{\"check\":\"$e: the streamed file is the buffered file\"}"; }
    run "$r" load "$e" one
    run "$r" load "$e" chunks
  done
  r=$((r + 1))
done
