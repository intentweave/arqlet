#!/bin/sh
# The storage-adapter measurement (ADR 0042 section 9): starts the PostgreSQL + Apache AGE container, runs the driver at each size
# and removes the container.
#   sh benchmarks/eval/storage-age/run.sh [OUT.jsonl] ["100000 1000000"] [rg|j|rgj]
# The third argument picks the schemas: rg = R and G (run.mjs, the default), j = schema J (run-j.mjs, plain PostgreSQL with jsonb
# and overlays), rgj = all three, one process per schema and size. J_PHASES=load,commit (an environment variable) runs only those
# phases of schema J.
# Needs docker (a running daemon, for example Colima), Node 24+, Rust (for the native module). The container listens on
# 127.0.0.1:5455 only. If the docker CLI cannot find its credential helper, point DOCKER_CONFIG at a folder with an empty
# config.json before running.
set -eu
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root"
out=${1:-benchmarks/results/storage-age-$(date +%Y%m%d).jsonl}
sizes=${2:-"100000 1000000"}
which=${3:-rg}
image='apache/age@sha256:cd6e62c12924b0e04f69f5f23326c94a55ac13e77a66c7594da1c4f4328a397d'
name=arqlet-age

docker rm -fv "$name" >/dev/null 2>&1 || true
cleanup() { docker rm -fv "$name" >/dev/null 2>&1 || true; rm -f "$out".*.part "$out".*.jpart; }
trap cleanup EXIT
trap 'cleanup; exit 1' INT TERM

# pg (node-postgres) goes to a git-ignored folder under target/; it is not a dependency of the repository.
[ -d target/age-eval/node_modules/pg ] || npm install --prefix target/age-eval pg@8.23.1
# Arqlet's native module with the query layer, for the diff comparison and the filter baseline.
ls packages/node/arqlet.*.node >/dev/null 2>&1 || node packages/node/build.mjs --profile release --features query

docker run -d --name "$name" -e POSTGRES_PASSWORD=arqlet-age-eval -p 127.0.0.1:5455:5432 "$image" >/dev/null
until docker exec "$name" pg_isready -U postgres -h 127.0.0.1 >/dev/null 2>&1; do sleep 1; done

: > "$out"
for n in $sizes; do
  case $which in
    *r*) node --expose-gc --max-old-space-size=6144 benchmarks/eval/storage-age/run.mjs --nodes "$n" --out "$out.$n.part"
         cat "$out.$n.part" >> "$out"; rm -f "$out.$n.part" ;;
  esac
  case $which in
    *j*) node --expose-gc --max-old-space-size=6144 benchmarks/eval/storage-age/run-j.mjs --nodes "$n" ${J_PHASES:+--phases $J_PHASES} --out "$out.$n.jpart"
         cat "$out.$n.jpart" >> "$out"; rm -f "$out.$n.jpart" ;;
  esac
done
