# @arqlet/mermaid

Provisional, unpublished (#1183, ADR 0061). A **format adapter**: it reads Mermaid's text form into Arqlet's graph and the kinds of a notation profile. It reads a diagram that already exists; it analyses no code or model, and it does not render in Mermaid's look. No engine code, no dependency.

```js
import {readMermaid} from '@arqlet/mermaid';
import {PROFILES, applyProfile} from '@arqlet/profiles';
const {graph, model, profile} = readMermaid(text);            // throws ParseError {line, column, detail}
const {request, style} = applyProfile(graph, PROFILES[profile], {model});
// send `request` with dispatch; draw the scene with createStyle(style)
```

It is a JavaScript package beside `packages/profiles`, not a crate like `crates/elk`: the profiles it feeds are JavaScript, the parser existed in the demo's try-it page (#986, now imported from here), and nothing in the engine changes, so all three deployment modes get the same plain request. A crate follows only if a host without JavaScript needs to read Mermaid.

## What is read

| Mermaid | Graph |
| --- | --- |
| flowchart node and its shapes | `node`; `circle` or `polygon` where the shape is one, else a box |
| `subgraph ... end`, `direction` inside | container `group`, `containerDirections` |
| `-->` `---` `-.->` `-.-` `==>` `===`, with text | edge `arrow`, `open`, `dotted`, `dotted-open`, `thick`, `thick-open`; text in `model.edges[id].text` |
| state, `state "text" as id`, `id : text` | `state`, the text as label |
| `state id { ... }`, `--` | composite `state`; concurrent regions as containers `region` (`C.1`, `C.2`) |
| `[*]` | `initial` or `final`, one of each per composite and region (`.initial`, `C.initial`, `C.2.final`) |
| `<<choice>>`, `<<fork>>`, `<<join>>` | `decision`, `fork`, `join` |
| `A --> B : text` | edge `transition`; the whole text in `model.transitions[id].trigger`, not split into trigger, guard and effect |

Every edge keeps its written direction; cycles, self-loops and parallel edges are kept (ids `a>b`, `a>b#2`). Neither notation has labels at the ends of an edge, so no `edgeEndLabels` come out (#1151 is for class diagrams, a later issue).

## What is refused

Anything else, with line and column: other diagram types (class diagrams included), frontmatter, `%%{...}%%` directives, styling (`classDef`, `class`, `style`, `linkStyle`, `:::`), `click`, accessibility statements, notes, `scale`, `hide`, `<-->`, `--x`, `--o`, `~~~`, `@{...}`, edge ids, a second description of a state, a state in two composites or regions, and a transition between the insides of two composite states.

Normalised, not refused: a longer link (`--->`) is the same link (Mermaid's wish for more ranks is not an engine option); the renderer suffix in `flowchart-elk` is ignored; `<br>` in a flowchart node text becomes a space; other markup in texts is kept as written; `%%` starts a comment.

## Source of the syntax

Written from the public syntax documentation, <https://mermaid.js.org/syntax/flowchart.html> and <https://mermaid.js.org/syntax/stateDiagram.html>, version 13.0.0 shown there (consulted 2026-12-25; the flowchart subset of #986 is older). Mermaid is MIT licensed. No grammar, code or test file of Mermaid was copied, and the package does not depend on it. Behaviour was not compared against Mermaid itself.

Tests: `node --test packages/mermaid/*.test.mjs` (the engine test needs the WASM module or `target/fast/layout-command`).
