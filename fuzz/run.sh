#!/bin/sh
# Fuzzes the binary readers (#982): writes the seeds, then runs each named target (default: all) for SECONDS_EACH seconds,
# one job at a time. Needs a nightly toolchain and cargo-fuzz (CARGO_FUZZ_TOOLCHAIN, default `nightly`).
#   SECONDS_EACH=60 sh fuzz/run.sh [record graph page lookup checkpoint roundtrip]
# Corpus, crashing inputs (artifacts/) and seeds stay under fuzz/ and are not committed.
set -eu
cd "$(dirname "$0")/.."
toolchain=${CARGO_FUZZ_TOOLCHAIN:-nightly}
seconds=${SECONDS_EACH:-60}
[ $# -gt 0 ] || set -- record graph page lookup checkpoint roundtrip
ARQLET_FUZZ_SEEDS="$PWD/fuzz/seeds" cargo test --locked -p arqlet-model --test fuzz_seeds
for target in "$@"; do
    mkdir -p "fuzz/corpus/$target" "fuzz/seeds/$target"
    cargo "+$toolchain" fuzz run "$target" "fuzz/corpus/$target" "fuzz/seeds/$target" -- \
        -max_total_time="$seconds" -max_len=65536 -timeout=25 -rss_limit_mb=2048 -malloc_limit_mb=1024 \
        -print_final_stats=1
done
