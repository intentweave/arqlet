#!/bin/sh
# interleaved sweep: per input, ours (release layout-command) then every library; two repetitions
cd "$(dirname "$0")" || exit 1
mkdir -p results
for rep in 1 2; do
  for key in a4 a8 d500 d1000 d2000; do
    ./ours.sh $key rep$rep
    for lib in d3-default d3-sized forcegraph-300 forcegraph-900 cose fcose cola fa2-100 fa2-100-noverlap; do
      load=$(uptime | sed 's/.*load averages: //')
      /usr/bin/time -l node run.mjs $lib $key > results/lib-$key-$lib-rep$rep.json 2> results/time-$key-$lib-rep$rep.txt
      instr=$(grep "instructions retired" results/time-$key-$lib-rep$rep.txt | awk '{print $1}')
      real=$(grep " real" results/time-$key-$lib-rep$rep.txt | awk '{print $1}')
      ms=$(node -e "try{console.log(JSON.parse(require('fs').readFileSync('results/lib-$key-$lib-rep$rep.json')).layoutMs)}catch(e){console.log('FAILED')}")
      echo "{\"key\":\"$key\",\"lib\":\"$lib\",\"rep\":$rep,\"layoutMs\":\"$ms\",\"real\":\"$real\",\"instructions\":${instr:-0},\"load\":\"$load\"}"
    done
  done
done
