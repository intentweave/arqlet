#!/bin/sh
# The run of oracle-quality-20261208 (issue #452, step 2), serial, then the in-process import times of Arqlet (rows `arqlet-in-process-import`).
# Usage: sh benchmarks/eval/oracle-quality.sh OUT.jsonl   (from the repository root; needs the datasets and the release build)
set -e
OUT=${1:-benchmarks/results/oracle-quality-20261208.jsonl}
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
cd "$ROOT/benchmarks/eval"
node oracle-quality.mjs --datasets --reps 3 --timeout 120 --out "$ROOT/$OUT"
cd "$ROOT"
LOAD=$(sysctl -n vm.loadavg | awk '{print $2}' | tr , .)
for l in 150 500 1500 3000 6000 10000; do
  ./target/release/examples/oracle_chain import 24000 $l 3 | LOAD=$LOAD node -e '
const l = require("fs").readFileSync(0, "utf8").trim().split("\n").map(JSON.parse);
const r = l.filter(x => !x.warmup).map(x => x.ms).sort((a, b) => a - b);
console.log(JSON.stringify({summary: "arqlet-in-process-import", source: "synthetic-24k", limit: l[0].limit, viewNodes: l[0].nodes, boxes: l[0].boxes, routes: l[0].routes,
  warmupMs: l[0].ms, runsMs: r, medianMs: r[1], load1: Number(process.env.LOAD), note: "includes the selection of the bounded view from the 24k source graph"}))' >> "$OUT"
done
