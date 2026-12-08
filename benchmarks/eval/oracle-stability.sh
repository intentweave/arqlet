#!/bin/sh
# The runs of oracle-stability-20261208 (issue #452, step 1), one after the other (timing-sensitive: never in parallel).
# Usage: sh benchmarks/eval/oracle-stability.sh OUT.jsonl
set -e
OUT=${1:-benchmarks/results/oracle-stability-20261208.jsonl}
cd "$(dirname "$0")"
for n in 3000 12000 24000; do
  for state in collapsed open1; do
    node oracle-stability.mjs --kind toggle --n $n --state $state --steps 50 --seed 1 --reps 3 --ext-reps 3 --ext-budget 600 --out "../../$OUT" 2>&1 | tail -3
  done
done
for n in 3000 12000 24000; do
  node oracle-stability.mjs --kind patch --n $n --steps 50 --seed 1 --reps 3 --ext-reps 1 --ext-budget 900 --out "../../$OUT" 2>&1 | tail -3
done
