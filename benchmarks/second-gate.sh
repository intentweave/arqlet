#!/bin/sh
# Provisional (#481): what the second detail gate (`levelOfDetail.detailSecondGate`) sees on dense synthetic views, as counts: the
# first estimate (boxes and routes), the crossings X and boxes B after the ordering, the second estimate, and the decision. No
# wall time is part of a decision; `wallMs` is recorded beside it only to read the estimates against.
#
#   cargo build --profile fast -p arqlet-runtime --example dense_view
#   sh benchmarks/second-gate.sh > benchmarks/results/second-gate-20261210.jsonl
#
# Rows `warn-*` use the tier `full` (nothing is coarsened, so the first gate's estimate is of the view the options give) and
# `detailSecondGate: warn`; rows `auto-*` use the tier `auto` with `warn` (what the first gate lets through); rows `simplify-*` use
# `auto` with `simplify` (what the second gate does about it). The source is `synthetic:N` (seed fixed in `dense_view`).
BIN=${DENSE_VIEW:-target/fast/examples/dense_view}
run() { # label source options keep
  "$BIN" lay "$2" "$3" 1 "$1" "${4:-0}"
}
for keep in 600 1200 1800 0; do
  run "warn-depth0-19k-keep$keep" synthetic:19000 '{"levelOfDetail":{"detail":"full","detailSecondGate":"warn","depth":0}}' "$keep"
done
for spec in "n100-e1000:100:1000" "n200-e1500:200:1500" "n300-e3000:300:3000"; do
  name=${spec%%:*}; rest=${spec#*:}; nodes=${rest%%:*}; edges=${rest#*:}
  run "warn-$name-100k" synthetic:100000 "{\"levelOfDetail\":{\"detail\":\"full\",\"detailSecondGate\":\"warn\",\"nodes\":$nodes,\"edges\":$edges}}"
done
run "warn-bind-100k" synthetic:100000 '{"levelOfDetail":{"detail":"full","detailSecondGate":"warn","nodes":1000,"edges":3000,"edgesBindCommunities":true}}'
for target in 60 250 1000 5000; do
  run "auto$target-19k" synthetic:19000 "{\"levelOfDetail\":{\"detail\":\"auto\",\"detailTargetMs\":$target,\"detailSecondGate\":\"warn\"}}"
  run "auto$target-100k" synthetic:100000 "{\"levelOfDetail\":{\"detail\":\"auto\",\"detailTargetMs\":$target,\"detailSecondGate\":\"warn\"}}"
done
for target in 60 250 1000; do
  run "simplify$target-19k" synthetic:19000 "{\"levelOfDetail\":{\"detail\":\"auto\",\"detailTargetMs\":$target,\"detailSecondGate\":\"simplify\"}}"
  run "simplify$target-100k" synthetic:100000 "{\"levelOfDetail\":{\"detail\":\"auto\",\"detailTargetMs\":$target,\"detailSecondGate\":\"simplify\"}}"
done
# Flat views (`benchmarks/flat-graph.mjs`, the graph of the tests): many boxes and few crossings, where the box term decides. `lay`
# takes the file; `liftEdges` as the tests do.
FLAT=${TMPDIR:-/tmp}/second-gate-flat.json
flat() { # packages degree seed label gate target
  node benchmarks/flat-graph.mjs "$1" "$2" "$3" "$FLAT"
  "$BIN" lay "$FLAT" "{\"levelOfDetail\":{\"detail\":\"auto\",\"detailTargetMs\":$6,\"detailSecondGate\":\"$5\"},\"liftEdges\":true}" 1 "$4"
}
flat 1200 2 11 flat1200-d2-auto105-warn warn 105
flat 1200 2 11 flat1200-d2-auto105-simplify simplify 105
flat 900 2 11 flat900-d2-auto105-warn warn 105
flat 900 2 11 flat900-d2-auto105-simplify simplify 105
flat 800 1 5 flat800-d1-auto250-warn warn 250
flat 800 1 5 flat800-d1-auto250-simplify simplify 250
flat 600 3 5 flat600-d3-auto250-warn warn 250
flat 700 4 11 flat700-d4-auto250-warn warn 250
flat 500 6 11 flat500-d6-auto250-warn warn 250
