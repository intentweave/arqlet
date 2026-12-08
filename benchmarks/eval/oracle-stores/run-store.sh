#!/bin/sh
# One store at one size, serially: a memory run (load, resident size) and the full run (cases, expand, write), each in its own
# process with a time limit. A run that hits the limit keeps the lines it wrote.
#   sh benchmarks/eval/oracle-stores/run-store.sh STORE NODES OUTPREFIX [LIMIT_SECONDS]
set -u
store=$1; nodes=$2; out=$3; limit=${4:-1800}
here=$(dirname "$0")
node_bin=${NODE:-node}
for tag in mem full; do
  phases=memory; [ "$tag" = full ] && phases=cases,expand,write,memory
  $node_bin --expose-gc "$here/run.mjs" --store "$store" --nodes "$nodes" --phases "$phases" --tag "$tag" --out "$out.$store.$nodes.$tag.part" &
  pid=$!
  ( sleep "$limit"; kill -9 $pid 2>/dev/null && echo "{\"store\":\"$store\",\"nodes\":$nodes,\"run\":\"$tag\",\"metric\":\"timeout\",\"limitSeconds\":$limit}" >> "$out.$store.$nodes.$tag.part" ) &
  watcher=$!
  wait $pid
  kill $watcher 2>/dev/null
done
cat "$out.$store.$nodes.mem.part" "$out.$store.$nodes.full.part" >> "$out.jsonl"
rm -f "$out.$store.$nodes."*.part
