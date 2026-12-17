#!/bin/sh
# The binary record in chunks against the buffered path (#911): interleaved rounds of the export and the load, each step a fresh
# process under `/usr/bin/time -l` (macOS: instructions retired, peak footprint). The data is the generated graph of #591
# (`warm_start gen`), outside the repository. Checks that the file of the stream is the buffered file (`cmp`) and that the two
# loads answer the same (`answerFnv`).
#
#   cargo build --profile fast -p arqlet-runtime --example warm_start --locked
#   target/fast/examples/warm_start gen DIR 200000 450000
#   sh benchmarks/record-stream.sh DIR ROUNDS > benchmarks/results/record-stream-911-DATE.jsonl
dir=${1:?usage: record-stream.sh DIR ROUNDS}
rounds=${2:-3}
[ "$(uname -s)" = Darwin ] || { echo "record-stream.sh needs macOS (/usr/bin/time -l)" >&2; exit 1; }
tmp=$(mktemp) || exit 1
trap 'rm -f "$tmp"' EXIT
here=$(cd "$(dirname "$0")/.." && pwd)
native="${WARM_START:-$here/target/fast/examples/warm_start}"
run() { # round step
  /usr/bin/time -l "$native" "$2" "$dir" 2>"$tmp" | sed "s/^{/{\"round\":$1,/"
  LC_ALL=C awk -v r="$1" -v s="$2" '
    /maximum resident set size/ {rss=$1}
    /instructions retired/ {ins=$1}
    /peak memory footprint/ {fp=$1}
    END {printf "{\"proc\":true,\"round\":%d,\"step\":\"%s\",\"maxRssMiB\":%.1f,\"footprintMiB\":%.1f,\"gInstr\":%.2f}\n", r, s, rss/1048576, fp/1048576, ins/1e9}' <"$tmp"
}
r=1
while [ "$r" -le "$rounds" ]; do
  run "$r" export-binary
  run "$r" export-stream
  [ "$r" = 1 ] && { cmp "$dir/snapshot.arqb" "$dir/snapshot-stream.arqb" && echo '{"check":"the streamed file is the buffered file"}'; }
  run "$r" load-buffered
  run "$r" load-stream
  r=$((r + 1))
done
