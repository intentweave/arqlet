#!/bin/sh
# usage: variants.sh KEY...   runs the option variants of ours on each key
cd "$(dirname "$0")" || exit 1
for key in "$@"; do
  ./ours.sh $key directed '{"options":{"directedRepair":true}}'
  ./ours.sh $key scalable '{"options":{"scalableStress":true}}'
  ./ours.sh $key noforces '{"options":{"organicForces":false}}'
  ./ours.sh $key straight '{"graph":{"defaultRouting":"straight"}}'
done
