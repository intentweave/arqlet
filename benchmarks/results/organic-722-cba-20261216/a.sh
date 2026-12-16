#!/bin/sh
# Section a of ../organic-722-cba-20261216.md. ARQLET_ROOT is the repository with a release build of layout-command.
# usage: sh a.sh WORKDIR   -> WORKDIR/out-def, out-fb, out-scal (answers, instr.txt), a-scores.jsonl, a-fell.txt
W=$1; D=$ARQLET_ROOT/benchmarks/results/organic-stress-default-722-20261216
LC=$ARQLET_ROOT/target/release/layout-command
node $D/mkall.mjs $W/req-default
node $D/mkall.mjs $W/req-fb '{"organicFallback":"scalableStress"}'
node $D/mkall.mjs $W/req-scal '{"scalableStress":true}'
sh $D/corpus.sh $LC $W/req-default $W/out-def
sh $D/corpus.sh $LC $W/req-fb $W/out-fb
sh $D/corpus.sh $LC $W/req-scal $W/out-scal
for f in $W/out-fb/*.out; do grep -q "organicFallback: the repair" $f && echo "$(basename $f .out) FELL"; done > $W/a-fell.txt
node $D/score2.mjs $W/out-def $W/out-fb $W/out-scal > $W/a-scores.jsonl
