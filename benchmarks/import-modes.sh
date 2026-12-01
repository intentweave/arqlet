#!/bin/bash
# Import of a graph with many roots, bounded view, with and without the first layout (#349, #350).
# Usage: bash benchmarks/import-modes.sh BEFORE_CHECKOUT AFTER_CHECKOUT OUT.jsonl
# Both checkouts need `cargo build --release -p arqlet-runtime --example import_modes --locked` (the example file of the
# AFTER checkout copied into BEFORE's crates/runtime/examples if it has none). One process per row, maximum resident size from
# `/usr/bin/time -l` (macOS, bytes), the 1-minute load before each row. Run on an idle machine for timings.
set -u
before=$1
after=$2
out=$3
: > "$out"
run() { # checkout label nodes mode reps
  exe="$1/target/release/examples/import_modes"
  for rep in $(seq 1 "$5"); do
    load=$(sysctl -n vm.loadavg | awk '{print $2}')
    row=$(mktemp)
    timing=$(mktemp)
    /usr/bin/time -l "$exe" "$3" "$4" 10000 > "$row" 2> "$timing"
    rss=$(awk '/maximum resident set size/ {print $1}' "$timing")
    python3 - "$2" "$rep" "$load" "$rss" "$row" <<'PY' >> "$out"
import json, sys
label, rep, load, rss, path = sys.argv[1:6]
row = json.loads(open(path).read().strip().splitlines()[-1])
row.update({"build": label, "rep": int(rep), "load1": float(load.replace(",", ".")), "maxRssMB": round(int(rss) / 1e6, 1)})
print(json.dumps(row))
PY
    rm -f "$row" "$timing"
  done
}
for nodes in 100000 1000000; do
  reps=3
  [ "$nodes" = 1000000 ] && reps=1
  run "$before" before "$nodes" immediate "$reps"
  run "$after" after "$nodes" immediate "$reps"
  run "$after" after "$nodes" defer "$reps"
  run "$after" after "$nodes" defer-scene "$reps"
done
