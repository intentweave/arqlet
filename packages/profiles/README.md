# @arqlet/profiles

Provisional, unpublished (ADR 0061, #1154). Notation profiles are data: a profile names the kinds that an extractor writes and says how to size, label and style them. The engine never sees a profile; `applyProfile` returns the plain import request a host sends through `dispatch` (all three deployment modes) and a style sheet for `createStyle` of `@arqlet/viewer`. No dependency, no engine code.

```js
import {PROFILES, applyProfile} from '@arqlet/profiles';
const {request, style} = applyProfile(graph, PROFILES['state-machine'], {model, overrides: {layout: {options: {markBackEdges: false}}}});
// send `request` with dispatch; draw the scene with createStyle(style)
```

- `validateProfile(profile)`: returns it or throws `ProfileError` with the path (`profile.nodeKinds.state.colour: unknown key`); refuses a `profile` version above 1.
- `applyProfile(graph, profile, {model, overrides, measure, direction, limit})`: `overrides` is a partial profile merged over it (objects deeply, arrays replaced), also `layout.options`. `model` holds the texts by id under the keys of `profile.model`. The graph gets the `shape` and `points` of its kinds where it has none.
- Format (version 1): `profile`, `name`, `title`, `model`, `nodeKinds` (`shape`, `points`, `size`, `bar`, `layer`, `lane`, `text` with `compartments`), `edgeKinds` (`label` parts), `layout.options`, `style`. Types: `index.d.ts`. Folding, end labels, arrowheads and lenses of ADR 0061 section 4 are added with their generic features (#1150 to #1152).

## Kind vocabulary: `state-machine` (the contract with extractors)

SysML v2 names (State Transition View). Extractors are the host's; this list is what they write.

- Node kinds: `state` (leaf, or a container for a composite state; `parentId` nests), `region` (container inside a state, one lane per orthogonal region), `initial`, `final`, `decision`, `merge`, `fork`, `join`, `history`, `deepHistory` (pseudostates; the profile sets their shape and size).
- Edge kind: `transition` (source to target in logical direction).
- Row kinds: the compartments of a leaf `state`, `entry`, `do`, `exit`, shown as `entry / action`; the state's name is the first row `title`. A compartment with `foldable: true` (provisional, #1150) names itself in its row (`compartment`), so a host can fold it with `measure` `foldCompartments`. Composite states show theirs under the title.
- Model texts: `model.states[stateId].{entry,do,exit}` (a text or a list of texts, one row each) and `model.transitions[edgeId].{trigger,guard,effect}`; a transition's label is `trigger [guard] / effect`.
- Options: `markBackEdges`, `layerHints` (initial first, final last), `swimlanes` over `region`.

Tests: `node --test packages/profiles/index.test.mjs`; the golden picture is `golden/state-machine.txt` (`UPDATE_GOLDEN=1` rewrites it after review).
