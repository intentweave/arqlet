# @arqlet/profiles

Provisional, unpublished (ADR 0061, #1154). Notation profiles are data: a profile names the kinds that an extractor writes and says how to size, label and style them. The engine never sees a profile; `applyProfile` returns the plain import request a host sends through `dispatch` (all three deployment modes) and a style sheet for `createStyle` of `@arqlet/viewer`. No dependency, no engine code.

```js
import {PROFILES, applyProfile} from '@arqlet/profiles';
const {request, style, lenses} = applyProfile(graph, PROFILES['state-machine'], {model, overrides: {layout: {options: {markBackEdges: false}}}});
// send `request` with dispatch; draw the scene with createStyle(style); a lens: {op: 'lens', graph: request.graph, lens: lenses.name}
```

- `validateProfile(profile)`: returns it or throws `ProfileError`; its `faults` (`{path, message}`, one line each in the message) name **every** fault, such as `profile.nodeKinds.state.colour: unknown key`. A `profile` version above 1 is refused.
- What neither the viewer nor the engine supports is refused, not ignored: icons, `setsDirection: false` (the engine takes every edge into the layering), unknown style properties, theme tokens, engine options and lens keys. Engine options that carry graph data other than those listed in `profile.js` (such as `pins` or `groups`) go on the request `applyProfile` returns.
- `applyProfile(graph, profile, {model, overrides, measure, direction, level, limit})`. Override rules, the host wins: `overrides` is a partial profile merged over it (objects deeply, arrays replaced), also `layout.options`; a kind's `head`, `tail` or `line` given by the host wins over the profile's style rules; rules the host gives (`style.rules`) replace the profile's and stand over its kinds. Direction: `direction` or `overrides.layout.direction`, else the graph's `defaultDirection`, else the profile's. A level's `levelOfDetail` stands over the profile's options and under the host's.
- Format (version 1), types in `profile.d.ts`:
  - `profile`, `name`, `title`, `model`;
  - `nodeKinds`: `shape`, `points`, `size`, `bar`, `layer`, `lane`, `text` with `compartments` (`id`, `prefix`, `foldable`, `folded`);
  - `edgeKinds`: `head`, `tail`, `line`, `setsDirection` (only `true`), `label`, `endLabels`;
  - `layout`: `direction`, `options`; `lenses` (operation `lens`); `drillDown` (`id`, `levelOfDetail`); `style` (a sheet of `createStyle`).

## The viewer's presets as profiles

`call-graph`, `rule-dependencies` and `cause-effect` give the very style sheets of `STYLE_PRESETS.callGraph`, `ruleDependencies` and `causeEffect` (tested), which stay in the viewer unchanged. `call-graph` sets `markBackEdges`; `cause-effect` sets the direction `lr`, causes first, effects last and gates as circles (the `layerHints` of `causeEffectOptions`; ordering causes by a field stays with that function). Kinds: nodes `function` (any kind is drawn alike) and edges `calls` for a call graph; `ruleSet`, `rule`, `businessObject`, `field`, `reads`, `writes`; `cause`, `gate`, `effect`, `flow`, `negated`, and the viewer's `constraint` routes.

## Kind vocabulary: `flowchart`

Nodes `node` and containers `group`; edges `arrow`, `open` (no head), `dotted`, `dotted-open`, `thick`, `thick-open`; the text of an edge is `model.edges[edgeId].text`. Also for dependency drawings: back edges are marked. Written by the Mermaid adapter (`packages/mermaid`, #1183).

## Kind vocabulary: `state-machine` (the contract with extractors)

SysML v2 names (State Transition View). Extractors are the host's; this list is what they write.

- Node kinds: `state` (leaf, or a container for a composite state; `parentId` nests), `region` (container inside a state, one lane per orthogonal region), `initial`, `final`, `decision`, `merge`, `fork`, `join`, `history`, `deepHistory` (pseudostates; the profile sets their shape and size).
- Edge kind: `transition` (source to target in logical direction).
- Row kinds: the compartments of a leaf `state`, `entry`, `do`, `exit`, shown as `entry / action`; the state's name is the first row `title`. A compartment with `foldable: true` (provisional, #1150) names itself in its row (`compartment`), so a host can fold it with `measure` `foldCompartments`. Composite states show theirs under the title.
- Model texts: `model.states[stateId].{entry,do,exit}` (a text or a list of texts, one row each) and `model.transitions[edgeId].{trigger,guard,effect}`; a transition's label is `trigger [guard] / effect`.
- Options: `markBackEdges`, `layerHints` (initial first, final last), `swimlanes` over `region`.

Tests: `node --test packages/profiles/*.test.mjs` (the engine tests need the WASM module or `target/fast/layout-command`); the golden picture is `golden/state-machine.txt` (`UPDATE_GOLDEN=1` rewrites it after review).
