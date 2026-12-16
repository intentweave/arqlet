#!/bin/sh
BIN=$1; REQ=$2; OUT=$3; mkdir -p "$OUT"; : > "$OUT/instr.txt"
for req in "$REQ"/*.json; do
  n=$(basename "$req" .json)
  /usr/bin/time -l "$BIN" < "$req" > "$OUT/$n.out" 2> "$OUT/$n.time"
  echo "$n $(grep "instructions retired" "$OUT/$n.time" | awk "{print \$1}")" >> "$OUT/instr.txt"
done
echo done
