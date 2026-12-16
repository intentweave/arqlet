#!/bin/sh
# experimental binary (local, uncommitted patch: first improving node instead of best of all nodes), see the record
cd "$(dirname "$0")" || exit 1
for k in a4 a8 d1000 d2000; do
  FIRST_IMPROVEMENT=1 /usr/bin/time -l ./target-trace/release/layout-command  < req-$k.json > results/out-$k-firstimp.json 2> trace-fi-$k.txt
  echo "$k instr $(grep 'instructions retired' trace-fi-$k.txt | awk '{print $1}') moves $(grep -c 'TRACE move' trace-fi-$k.txt)"
  grep greedy_end trace-fi-$k.txt
done
