// Factor-ten spike (2026-12-03): elk-rs `layout()` time on the synthetic nested graph of `border_contract import`, through the
// shared adapter (INCLUDE_CHILDREN, layered, ORTHOGONAL; the adapter's leaf size). Evaluation only; elk-rs is the pinned
// `@openedges/elk-layout` 0.12.1 of benchmarks/eval/package.json, installed outside this worktree: set ELK_MODULES to the
// folder `.../benchmarks/eval/node_modules`.
//
//   BC_DUMP=/tmp/g12000.json target/release/examples/border_contract import synthetic 12000 1     # writes the graph
//   ELK_MODULES=<arqlet checkout>/benchmarks/eval/node_modules node benchmarks/experiments/factor10-elkrs.mjs /tmp/g12000.json
//
// Prints one JSON line: elk-rs ms (layout() only), bends and edges. Crossings are not counted (not cheap at this size).
import {createRequire} from "node:module";
import {readFileSync} from "node:fs";
import {elkLayout} from "../eval/elk-adapter.mjs";

const require = createRequire(`${process.env.ELK_MODULES}/`);
const ElkRs = require("@openedges/elk-layout");
const doc = JSON.parse(readFileSync(process.argv[2], "utf8"));
const view = {
  nodes: doc.nodes.map(n => ({id: n.id, parentId: n.parentId ?? null})),
  edges: doc.edges.map(e => ({id: e.id, source: e.source, target: e.target})),
  defaultDirection: "lr",
};
const started = performance.now();
try {
  const laid = await elkLayout(view, new (ElkRs.default ?? ElkRs)());
  const bends = laid.edges.reduce((s, e) => s + Math.max(0, e.points.length - 2), 0);
  console.log(JSON.stringify({nodes: view.nodes.length, edges: view.edges.length, elkRsMs: Math.round(laid.ms),
    bends, totalMs: Math.round(performance.now() - started)}));
} catch (error) {
  console.log(JSON.stringify({nodes: view.nodes.length, failed: String(error.message ?? error).split("\n")[0].slice(0, 200),
    afterMs: Math.round(performance.now() - started)}));
}
