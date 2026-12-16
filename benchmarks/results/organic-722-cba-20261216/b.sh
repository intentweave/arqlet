#!/bin/sh
# Section b of ../organic-722-cba-20261216.md. Run in a copy of ../organic-comparison-722-20261216/ with the libraries installed beside it
# (node_modules); ARQLET_ROOT is the repository, with a release build of layout-command.
# usage: sh b.sh   -> results/ (answers) and b-scores.jsonl
mkdir -p results
for key in a4 a8 d500 d1000 d2000; do
  ./ours.sh $key norepair '{"graph":{"defaultRouting":"straight"},"options":{"scalableStress":true,"straightDetours":false,"organicRepair":false}}'
  ./ours.sh $key repair1500 '{"graph":{"defaultRouting":"straight"},"options":{"scalableStress":true,"straightDetours":false}}'
  ./ours.sh $key off '{"options":{"scalableStress":true}}'
  for lib in d3-sized fa2-100-noverlap fcose; do
    /usr/bin/time -l node run.mjs $lib $key > results/lib-$key-$lib.json 2> results/time-$key-$lib.txt
    echo "$key $lib $(grep 'instructions retired' results/time-$key-$lib.txt | awk '{print $1}')"
  done
done
node score.mjs results/out-*-norepair.json results/out-*-repair1500.json results/lib-*.json > b-scores.jsonl
