#!/bin/bash
# The idle-machine measurement for the 0.19 write-model decision (#859): one script, run once, on a machine with nothing else running.
# Provisional; it measures, it does not decide. Raw JSONL goes to OUT (never into the repository); the results file is written by hand
# from it (`benchmarks/results/`, with the machine line this script prints first).
#
#   bash benchmarks/idle-sweep-019.sh [OUT]            # default OUT: ${TMPDIR:-/tmp}/idle-019
#   SMOKE=1 bash benchmarks/idle-sweep-019.sh [OUT]    # tiny sizes, one repetition, no wait for idle: proves the script works
#
# What it measures, in order (after one release build and the wait for an idle machine):
#   1. Write costs (#859, #528, #580, #856): `crates/runtime/examples/write_costs.rs` on the synthetic 180k and 1M graphs (seeded, 2.2
#      edges a node) in each graph form, flat (unbounded path, the flat source), chunked (the same, on the chunked source of ADR 0053)
#      and compact (`graphForm: "compact"`, ADR 0048): a small patch (10 nodes and 10 edges added, changed, removed), a large patch
#      (1 % of the nodes and of the edges, the same three), `diffRows` after a small patch, `exportRows`. Per case: wall time, thread
#      CPU time, instructions retired, the `memory` total after the case, hash of the answer and of the state read back (compared with
#      the flat form's by `write-costs-summary.py`); per process: maximum RSS, peak footprint, instructions of the whole run
#      (`/usr/bin/time -l`). A form that does not run a case says "not supported" with the refusal text (today: compact refuses
#      `patch`, `exportRows` and `diffRows`). 5 repetitions, one process each.
#   2. Full passes (#550): queries over all nodes and all edges (cold: builds the query index; warm), the first pages of `exportRows`,
#      in the same forms and sizes, from the same example (group `reads`).
#   3. Reads in parallel (#788): `benchmarks/parallel-reads.mjs` at 180k and 1M nodes with 1, 2, 4, 8 readers, 5 repetitions, for
#      three native modules: `main` (this checkout; no cap on the full-pass reads), `cap-default` (branch `reads-cap-788`, the cap at
#      its default, the performance cores) and `cap-32` (the same module with `ARQLET_HEAVY_READS=32`, which never binds). The modules
#      are built once into OUT/modules and chosen with `ARQLET_NODE_ADDON`; the branch is checked out as a detached worktree in OUT.
#   4. Organic import (#722): `benchmarks/organic-import.mjs`: `defaultStrategy: "organic"` import of seeded 200-node graphs of 40 to
#      506 edges (the issue's single runs: 25 ms, 0.35 s, 4.8 s, 18 s, 28 s) and denser ones, 5 repetitions, one process per run,
#      killed after ORGANIC_TIMEOUT seconds (default 300) and recorded as timed out. The explorer's own data is not in the repository:
#      put its graphs (JSON, outside the repository) in ORGANIC_FILES (space separated) to measure them too.
#
# Records first (OUT/environment.json): machine, macOS version, revisions, toolchain; every run line carries the 1-minute load.
# The wait for idle: the 1-minute load average below 5 and no cargo or rustc process, ten one-minute checks in a row (at most
# IDLE_MAX_MINUTES, default 480, then the script stops). Nothing is claimed here: no figure goes anywhere without a results file.
#
# Expected duration on an idle Apple M3 (an estimate from single runs, not a measurement): build 10 to 20 minutes (three native
# builds), wait for idle at least 10 minutes, write costs and full passes about 1.5 to 3 hours (the 1M diffRows needs the whole row
# list of the base: 3.2M rows, minutes and GBs for each of 10 processes), parallel reads about 2 to 3 hours (three modules, 1M at
# eight readers is minutes a run), organic import up to 1 hour (the dense inputs may hit the timeout). Plan for about 6 to 8 hours.
# A smoke run takes about 10 minutes, nearly all of it the build.
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT" || exit 1
OUT=${1:-${TMPDIR:-/tmp}/idle-019}
case "$OUT" in "$ROOT"/*) echo "OUT must be outside the repository" >&2; exit 1;; esac
mkdir -p "$OUT" || exit 1

if [ "${SMOKE:-0}" = 1 ]; then
  NODES=${NODES:-2000}; REPS=${REPS:-1}; READERS=${READERS:-"1 2"}; READ_REPS=${READ_REPS:-1}; ORGANIC_REPS=${ORGANIC_REPS:-1}
  ORGANIC_ONLY=${ORGANIC_ONLY:-aspects-2-workplace}; SKIP_IDLE=1
else
  NODES=${NODES:-"180000 1000000"}; REPS=${REPS:-5}; READERS=${READERS:-"1 2 4 8"}; READ_REPS=${READ_REPS:-5}; ORGANIC_REPS=${ORGANIC_REPS:-5}
  ORGANIC_ONLY=${ORGANIC_ONLY:-}; SKIP_IDLE=${SKIP_IDLE:-0}
fi
READS_REF=${READS_REF:-reads-cap-788}
ORGANIC_TIMEOUT=${ORGANIC_TIMEOUT:-300}
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-3}
log() { echo "[$(date +%H:%M:%S)] $*"; }
load1() { sysctl -n vm.loadavg | awk '{print $2}' | tr , .; }   # a decimal comma in some locales

# ---- (a) build once ----------------------------------------------------------------------------------------------------------
mkdir -p "$OUT/bin" "$OUT/modules/main" "$OUT/modules/cap"
log "build: write_costs (release)"
nice cargo build --release -p arqlet-runtime --features query --example write_costs --locked || exit 1
cp target/release/examples/write_costs "$OUT/bin/write_costs" || exit 1
log "build: native module of this checkout (main)"
nice node packages/node/build.mjs --features query || exit 1
cp packages/node/arqlet.*.node "$OUT/modules/main/arqlet.node" || exit 1
HAVE_CAP=0
if git rev-parse --verify -q "$READS_REF" >/dev/null; then
  log "build: native module of $READS_REF (detached worktree in OUT, shared target directory)"
  rm -rf "$OUT/src-cap"; git worktree prune
  if git worktree add --detach "$OUT/src-cap" "$READS_REF" >/dev/null 2>&1 \
     && (cd "$OUT/src-cap" && CARGO_TARGET_DIR="$ROOT/target" nice cargo build -p arqlet-node --release --locked --features query); then
    case "$(uname)" in Darwin) lib=libarqlet_node.dylib;; *) lib=libarqlet_node.so;; esac
    cp "target/release/$lib" "$OUT/modules/cap/arqlet.node" && HAVE_CAP=1
  fi
  git worktree remove --force "$OUT/src-cap" 2>/dev/null
fi
[ "$HAVE_CAP" = 1 ] || log "WARNING: no module of $READS_REF; the cap variants are skipped"

# ---- (b) wait for an idle machine --------------------------------------------------------------------------------------------
wait_idle() {
  local ok=0 waited=0 max=${IDLE_MAX_MINUTES:-480} l busy
  log "waiting for idle: load1 < 5 and no cargo/rustc, 10 checks of one minute in a row"
  while [ "$ok" -lt 10 ]; do
    l=$(load1); busy=$(pgrep -x cargo; pgrep -x rustc)
    if awk -v l="$l" 'BEGIN{exit !(l < 5)}' && [ -z "$busy" ]; then ok=$((ok + 1)); else ok=0; fi
    [ "$ok" -ge 10 ] && break
    waited=$((waited + 1))
    [ "$waited" -gt "$max" ] && { log "not idle after $max minutes; stopping"; exit 2; }
    sleep 60
  done
  log "idle (load1 $(load1))"
}
if [ "$SKIP_IDLE" = 1 ]; then log "SMOKE/SKIP_IDLE: not waiting for an idle machine (figures are not measurements)"; else wait_idle; fi

# ---- (c) record the machine ---------------------------------------------------------------------------------------------------
python3 - "$OUT" "$ROOT" "$READS_REF" "$(load1)" <<'PY'
import json, subprocess, sys, platform
out, root, ref, load = sys.argv[1:5]
def sh(*c):
    try: return subprocess.run(c, capture_output=True, text=True, cwd=root).stdout.strip()
    except Exception as e: return str(e)
env = {
  "date": sh("date", "-u", "+%Y-%m-%dT%H:%M:%SZ"),
  "machine": sh("sysctl", "-n", "machdep.cpu.brand_string") or platform.machine(),
  "cores": sh("sysctl", "-n", "hw.ncpu"), "memBytes": sh("sysctl", "-n", "hw.memsize"),
  "perfCores": sh("sysctl", "-n", "hw.perflevel0.physicalcpu"),
  "macOS": sh("sw_vers", "-productVersion"), "kernel": platform.platform(),
  "revision": sh("git", "rev-parse", "HEAD"), "dirty": bool(sh("git", "status", "--porcelain", "--untracked-files=no")),
  "readsRef": ref, "readsRefRevision": sh("git", "rev-parse", ref),
  "rustc": sh("rustc", "--version"), "node": sh("node", "--version"), "python": platform.python_version(),
  "build": "cargo --release (thin LTO), node module with --features query", "load1AtStart": load,
}
json.dump(env, open(out + "/environment.json", "w"), indent=1)
print(json.dumps(env))
PY

# ---- 1 and 2: write costs and full passes ------------------------------------------------------------------------------------
# One process per run, wrapped in `/usr/bin/time -l`; the process line carries max RSS, peak footprint and instructions of the run.
run_costs() { # group outfile
  local group=$1 file=$2 n form rep tmp err
  : > "$file"
  for n in $NODES; do
    for rep in $(seq 1 "$REPS"); do
      for form in flat chunked compact; do   # interleaved across repetitions, so a drifting machine hits all forms alike
        tmp=$(mktemp); err=$(mktemp)
        log "write_costs $n $form $group rep $rep"
        /usr/bin/time -l "$OUT/bin/write_costs" "$n" "$form" "$group" "$rep" > "$tmp" 2> "$err"
        python3 - "$n" "$form" "$group" "$rep" "$(load1)" "$tmp" "$err" <<'PY' >> "$file"
import json, re, sys
nodes, form, group, rep, load, out, err = sys.argv[1:8]
text = open(err).read()
def num(pat):
    m = re.search(r"^\s*(\d+)\s+" + pat, text, re.M)
    return int(m.group(1)) if m else None
for line in open(out):
    if line.strip().startswith("{"):
        print(line.strip())
print(json.dumps({"measure": "process", "nodes": int(nodes), "form": form, "group": group, "rep": int(rep), "load1Before": float(load.replace(",", ".")),
  "maxRssBytes": num("maximum resident set size"), "peakFootprintBytes": num("peak memory footprint"),
  "instructionsRetired": num("instructions retired"), "exitOk": "Command terminated abnormally" not in text}))
PY
        rm -f "$tmp" "$err"
      done
    done
  done
}
run_costs writes "$OUT/write-costs.jsonl"
run_costs reads "$OUT/full-passes.jsonl"
python3 benchmarks/write-costs-summary.py "$OUT/write-costs.jsonl" > "$OUT/write-costs-summary.md" 2>&1
python3 benchmarks/write-costs-summary.py "$OUT/full-passes.jsonl" > "$OUT/full-passes-summary.md" 2>&1

# ---- 3: reads in parallel, main against the cap ---------------------------------------------------------------------------------
run_reads() { # variant addon heavy
  local variant=$1 addon=$2 heavy=$3 n r tmp err
  for n in $NODES; do
    for r in $READERS; do
      tmp=$(mktemp); err=$(mktemp)
      log "parallel-reads $variant nodes $n readers $r"
      if [ -n "$heavy" ]; then
        ARQLET_NODE_ADDON="$addon" ARQLET_HEAVY_READS="$heavy" /usr/bin/time -l node benchmarks/parallel-reads.mjs --nodes "$n" --reads "$r" --reps "$READ_REPS" > "$tmp" 2> "$err"
      else
        ARQLET_NODE_ADDON="$addon" /usr/bin/time -l node benchmarks/parallel-reads.mjs --nodes "$n" --reads "$r" --reps "$READ_REPS" > "$tmp" 2> "$err"
      fi
      python3 - "$variant" "$n" "$r" "$(load1)" "$tmp" "$err" <<'PY' >> "$OUT/parallel-reads.jsonl"
import json, re, sys
variant, nodes, readers, load, out, err = sys.argv[1:7]
text = open(err).read()
def num(pat):
    m = re.search(r"^\s*(\d+)\s+" + pat, text, re.M)
    return int(m.group(1)) if m else None
for line in open(out):
    line = line.strip()
    if line.startswith("{"):
        row = json.loads(line)
        row.update({"variant": variant, "readers": int(readers), "load1Before": float(load.replace(",", "."))})
        print(json.dumps(row))
print(json.dumps({"measure": "process", "variant": variant, "nodes": int(nodes), "readers": int(readers), "load1Before": float(load.replace(",", ".")),
  "maxRssBytes": num("maximum resident set size"), "instructionsRetired": num("instructions retired"),
  "exitOk": "Command terminated abnormally" not in text and "Error" not in text}))
PY
      rm -f "$tmp" "$err"
    done
  done
}
: > "$OUT/parallel-reads.jsonl"
run_reads main "$OUT/modules/main/arqlet.node" ""
if [ "$HAVE_CAP" = 1 ]; then
  run_reads cap-default "$OUT/modules/cap/arqlet.node" ""
  run_reads cap-32 "$OUT/modules/cap/arqlet.node" 32
fi

# ---- 4: organic import (#722) ---------------------------------------------------------------------------------------------------
log "organic import ($ORGANIC_REPS repetitions, timeout ${ORGANIC_TIMEOUT}s per run)"
: > "$OUT/organic-import.jsonl"
organic_args=(--reps "$ORGANIC_REPS" --timeout "$ORGANIC_TIMEOUT")
[ -n "$ORGANIC_ONLY" ] && organic_args+=(--only "$ORGANIC_ONLY")
if [ -n "${ORGANIC_FILES:-}" ]; then
  for f in $ORGANIC_FILES; do ARQLET_NODE_ADDON="$OUT/modules/main/arqlet.node" node benchmarks/organic-import.mjs "${organic_args[@]}" --file "$f" --only none >> "$OUT/organic-import.jsonl"; done
fi
ARQLET_NODE_ADDON="$OUT/modules/main/arqlet.node" node benchmarks/organic-import.mjs "${organic_args[@]}" >> "$OUT/organic-import.jsonl"

log "done: $OUT (environment.json, write-costs.jsonl, full-passes.jsonl, *-summary.md, parallel-reads.jsonl, organic-import.jsonl)"
