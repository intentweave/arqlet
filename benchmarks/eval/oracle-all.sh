#!/bin/sh
# Re-run of the whole oracle baseline from a committed tree (issue #452), serial: stability, then quality. From the repository root.
set -e
rm -f benchmarks/results/oracle-stability-20261208.jsonl benchmarks/results/oracle-quality-20261208.jsonl
sh benchmarks/eval/oracle-stability.sh benchmarks/results/oracle-stability-20261208.jsonl
sh benchmarks/eval/oracle-quality.sh benchmarks/results/oracle-quality-20261208.jsonl
echo ORACLE_ALL_DONE
