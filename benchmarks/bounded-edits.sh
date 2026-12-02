#!/bin/bash
# Edits of a bounded session (#363): small patch, diff with apply (~1 % changed), shape, direction, with the first layout
# immediate and with layoutMode onDemand, and the whole-graph work alone. One process per row, the 1-minute load before it.
# Usage: bash benchmarks/bounded-edits.sh OUT.jsonl   (after `cargo build --release -p arqlet-runtime --example bounded_edits --locked`)
set -u
out=$1
exe=target/release/examples/bounded_edits
: > "$out"
for nodes in 176000 1000000; do
  for mode in whole ops ops ops ops ops; do
    load=$(sysctl -n vm.loadavg | awk '{print $2}')
    "$exe" "$nodes" "$mode" | python3 -c "
import json, sys
row = json.loads(sys.stdin.read().strip().splitlines()[-1])
row['load1'] = float('$load'.replace(',', '.'))
print(json.dumps(row))" >> "$out"
  done
done
