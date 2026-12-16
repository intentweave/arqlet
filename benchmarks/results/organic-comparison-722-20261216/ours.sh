#!/bin/sh
# usage: ours.sh KEY [TAG] [OPTIONS-JSON]   (run in the eval dir) -> one line json to results/ours-KEY-TAG.json plus time file
LC=$ARQLET_ROOT/target/release/layout-command
cd "$(dirname "$0")" || exit 1
mkdir -p results
key=$1; tag=${2:-default}; opts=${3:-}
if [ -n "$opts" ]; then node mkreq.mjs "$key" "$opts" > "results/req-$key-$tag.json"; else cp "req-$key.json" "results/req-$key-$tag.json"; fi
load=$(uptime | sed 's/.*load averages: //')
/usr/bin/time -l "$LC" < "results/req-$key-$tag.json" > "results/out-$key-$tag.json" 2> "results/time-$key-$tag.txt"
instr=$(grep "instructions retired" "results/time-$key-$tag.txt" | awk '{print $1}')
real=$(grep " real" "results/time-$key-$tag.txt" | awk '{print $1}')
echo "{\"key\":\"$key\",\"tag\":\"$tag\",\"instructions\":$instr,\"real\":\"$real\",\"load\":\"$load\"}" > "results/meta-$key-$tag.json"
cat "results/meta-$key-$tag.json"
