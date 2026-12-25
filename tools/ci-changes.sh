#!/bin/sh
# Which CI jobs a change needs. Reads the changed paths (one per line) on standard input and prints, as `name=true|false`:
#   rust     the Rust tests and the minimum-version check (anything that is not documentation and not JavaScript-only)
#   wasm_js  the WASM and JavaScript jobs (anything that is not documentation)
# Documentation only: docs/, any *.md, benchmarks/results/. JavaScript only: packages/, apps/, examples/, tests/ and the pnpm
# files at the root, except what the Rust tests read (examples/fixtures, examples/cypher, examples/lens, examples/rule-analysis,
# packages/viewer/fixtures, packages/contracts/src/generated, two files of apps/demo/data). Any other path, a `.github/` file or a no change at all is treated as everything.
# Used by .github/workflows/ci.yml and platforms.yml on pull requests; `main` and releases do not ask.
set -eu
rust=false
wasm_js=false
seen=no
while IFS= read -r f; do
  [ -n "$f" ] || continue
  seen=yes
  case "$f" in
    docs/query-support-matrix.md) rust=true; continue ;;
    docs/*|*.md|benchmarks/results/*) continue ;;
    examples/fixtures/*|examples/cypher/*|examples/lens/*|examples/rule-analysis/*|packages/viewer/fixtures/*|packages/contracts/src/generated/*|apps/demo/data/arqlet-object.json|apps/demo/data/wikidata-physicists.json) rust=true ;;
    packages/*|apps/*|examples/*|tests/*|pnpm-lock.yaml|pnpm-workspace.yaml|package.json) ;;
    *) rust=true ;;
  esac
  wasm_js=true
done
if [ "$seen" = no ]; then rust=true; wasm_js=true; fi
echo "rust=$rust"
echo "wasm_js=$wasm_js"
