# ADR 0061: Notation profiles: data that shipped with Arqlet, over generic building blocks

Date: 2026-12-22.
Status: accepted (2026-12-23; owner decisions of 2026-12-22 and 2026-12-23 are the base; every name and field is a sketch, provisional). The format of version 1 and four profiles are built (`packages/profiles`, #1154, see its README); of section 4, icons, compartment titles, a compact head, `setsDirection: false` and a `liftRow` lens are not supported and are refused.
Issues: [#1150](https://github.com/intentweave/arqlet/issues/1150) (collapsible compartments), [#1151](https://github.com/intentweave/arqlet/issues/1151) (labels at edge ends), [#1152](https://github.com/intentweave/arqlet/issues/1152) (arrowheads and line styles), [#1153](https://github.com/intentweave/arqlet/issues/1153) (member as association), [#1154](https://github.com/intentweave/arqlet/issues/1154) (the profile format); all milestone 0.22.
Relates to: [ADR 0011](0011-notations-as-adapters-and-label-constraints.md) (notations are adapters, rows, ports, labels), the style sheets of `packages/viewer/style.js` (`STYLE_PRESETS`: `callGraph`, `ruleDependencies`, `causeEffect`; #1003, #1006, #1008), [ADR 0055](0055-lens-with-chosen-rendering.md) (lenses), block diagrams (#769, #1136 to #1143), statecharts (#1007), swimlanes (#1115).

## 1. Context

Hosts ask for diagrams of a known kind: a type diagram from code, a block diagram of a vehicle's software, a state machine, an activity. ADR 0011 settled that the engine does not switch on a notation's name. What is missing is a place for what a notation needs and the engine must not know: which shape a node kind has, which rows it shows, how an edge kind ends, which options give a good picture. Today a host collects this in code (the three viewer presets cover the style only). Every host would redo it.

Not wanted: a UML mode, an AUTOSAR mode, a full modelling tool. The type diagrams meant here are language-near: they show what the code says (member compartments that fold, the base type and interfaces compact at the head, a used interface as a dashed `uses` edge, a member shown as an association or a collection association from its row), always derived from code, not edited as a model.

## 2. Decision: three layers

1. **The engine** knows generic building blocks only: nodes, rows (and compartments of rows), ports with side and order, containers, nets, edge kinds, directions, lenses, drill-down, labels. It never switches behaviour on a notation's name (ADR 0011). A feature that a profile needs is a generic feature with its own acceptance criteria, not a mode.
2. **Notation profiles** are data, shipped by Arqlet in packages of their own (owner decision, 2026-12-22), like `STYLE_PRESETS` but wider (section 4). A host applies a profile and may override any part of it.
3. **Extractors** per source (code, models) stay with the host; Arqlet ships none (owner decision, 2026-12-23). They produce the graph (node kinds, edge kinds, rows) the profile talks about. They are never in the engine and never in a core crate. What Arqlet may ship instead are **format adapters**: readers of an existing diagram or graph format (for example Mermaid's text form) into the graph and a profile's kind vocabulary, optional and outside the core, as the ELK adapter (`crates/elk`) and `tools/intentweave-export` already are for their formats. An adapter reads a format that already describes a diagram; it does not analyse code or models. The first one is `packages/mermaid` (#1183, provisional): flowchart and state diagram, a JavaScript package beside `packages/profiles` and not a crate (reason, syntax source and license in its README).

**Profiles are templates, not diagram types.** Arqlet has no diagram type of its own: a block diagram, for example, is layered placement with declared ports, containers and nets. A profile only combines building blocks; the format is public, so a host builds its own diagram types or styles from the same building blocks, and the profiles Arqlet ships are examples of that format, not a closed list. The test of the building blocks is that a host's own profile never needs an engine change. SysML v2 takes the same stance: it defines standard views (General, Interconnection, Action Flow, State Transition, Sequence, Geometry, Grid, Browser; Part 1, 9.2.20, Table 34) and allows user-defined views beyond them (8.2.3.26), and a view node has any number of textual or graphical compartments (8.2.3.1).

A profile names kinds that an extractor writes. It does not read sources. The contract between layers 2 and 3 is the kind vocabulary of the profile (section 6 lists it per profile).

## 3. What exists and what is missing (checked in the repository, 2026-12-22)

| Need | State |
| --- | --- |
| Rows in a box, sized by the box, rectangle per row | Exists (`nodeRows`, ADR 0011 decision 5; rows of hidden nodes #926/#927). |
| Fold a compartment of rows | Missing. `toggle` folds containers; rows are not collapsible. #1150. |
| Ports with side, order, fixed ports, forwarded ports, nets | Exists or planned: block diagrams #769, #1136 to #1143. |
| One label per edge, placed off nodes | Exists (`edgeLabels`, `LabelSpec`, anchor #772). |
| Labels at the two ends of an edge (role, multiplicity) | Missing. #1151. |
| Arrowhead and line style | One filled triangle, a colour, `dash`, `flow` (#1108). Hollow triangle, diamond, open arrow for `uses` missing. #1152. |
| A row becomes an edge and back | `liftRow` and `dropRow` built (#1153): the row stays in the box and the edge starts at its port. The profile lens is not built. |
| Style rules by kind (`[kind=..]`, `auto`) | Exists (`createStyle`). |
| Profile format, validation, types | Missing. #1154. |
| Swimlanes, statecharts | #1115, #1007. |

## 4. The profile format (sketch)

JSON, versioned, validated, with a hand-written `.d.ts`. Parts, all optional except `profile` and `name`:

```json
{
  "profile": 1,
  "name": "type-diagram",
  "nodeKinds": {
    "class":     {"shape": "box", "compartments": [{"id": "fields", "title": "Fields", "folded": false}, {"id": "methods", "title": "Methods", "folded": true}],
                  "head": ["baseType", "interfaces"], "icon": "class"},
    "interface": {"shape": "box", "compartments": [{"id": "methods"}]}
  },
  "edgeKinds": {
    "inherits":   {"head": "triangle-hollow", "line": "solid", "setsDirection": true},
    "implements": {"head": "triangle-hollow", "line": "dashed", "setsDirection": true},
    "uses":       {"head": "arrow-open", "line": "dashed"},
    "uses":       {"head": "open", "line": "dashed", "setsDirection": false},
    "has":        {"tail": "diamond", "head": "open", "endLabels": true}
  },
  "layout": {"direction": "down", "options": {"nodeRows": true}},
  "lenses": [{"id": "member-as-association", "op": "liftRow"}],
  "drillDown": ["namespace", "type", "members"]
}
```

Rules:

- **Per node kind:** shape, compartments (rows in groups, with a start fold state), icons, what is compact at the head.
- **Per edge kind:** head and tail shape, line style, end labels, and whether the kind sets the main direction (the flow of the layered layout follows kinds with `setsDirection`; the others are drawn across it).
- **Layout:** the options the profile expects (direction, spacing, bundling, which features such as `separateContainers`). The engine receives plain options; it never sees the profile.
- **Lenses and drill-down:** lens operations the host offers with this profile and the levels of the abstraction (ADR 0055; wiring-harness style: rows and ports hidden first).
- **Applying:** `applyProfile(profile, overrides)` returns a style sheet (existing `createStyle` input), node and edge presentation, and the engine options. The host's overrides win, per key, deeply. Unknown keys are refused by the validator with the path.
- **Compatibility:** `profile` is an integer version; a reader refuses a higher one. The three viewer presets are re-expressed as profiles with the same output (acceptance of #1154).

### 4.1 Where a profile lives: data and a JavaScript package, no crate

A profile is JSON with two halves. The **engine half** (layout options, lens operations, drill-down levels, which rows are folded) is nothing but the options and requests every host already sends through `dispatch`; it runs unchanged in all three deployment modes, and the engine never sees the word "profile". The **drawing half** (shapes, arrowheads, line styles, icons, compartment titles) is the viewer's style sheet. So a profile needs no crate: the first packages are the JSON files with a JSON schema and a small JavaScript package (`applyProfile`, the validator, hand-written `.d.ts`) beside the viewer. A crate (`arqlet-profiles`) follows only when a host without JavaScript (a native Rust or backend-only host that renders itself) needs to apply or validate profiles; it would read the same JSON and give the same engine half. What a profile needs from the engine (folding compartments, end labels, a time axis) is a generic building block with its own options, never profile code in a core crate.

## 5. Examples: source, constructs, mapping

| Source | Constructs | Mapping (engine building blocks) |
| --- | --- | --- |
| Types of TypeScript, Rust and Python first; C++ later when a host needs it | TypeScript: class, interface, type alias, enum, module; Rust: struct, enum, trait, `impl` blocks, modules and crates; Python: class, protocol or abstract base class, module, decorators; in all: fields, methods, generics, member types, collections | Node kind per type kind; rows in compartments (fields, properties, methods; in Rust one compartment per `impl` block, a trait implementation as an `implements` edge) that fold; base type and interfaces as head rows or as `inherits`/`implements` edges; a used interface as a dashed `uses` edge; member whose type is in the view: a row, or an edge by `liftRow` (a collection: end label for multiplicity); namespaces as containers. |
| A dependency-injection framework such as Spring | beans, injection points (constructor, field), contexts, aspects | Beans as nodes; context as container; injection as `injects` edge from the injection point's row (row port) to the bean; aspects as a node kind with `advises` edges (dashed); a lens per context; drill-down context, bean, injection points. |
| Classic AUTOSAR | software components (SWCs), sender-receiver and client-server ports, runnables, compositions, delegation connectors | Block diagram (#769, #1136 to #1143): SWC as box, composition as container; ports fixed on the sides with fixed order (#1136), provided and required distinguished by the port's side and glyph; assembly connector as net or edge; delegation connector as a forwarded port through the container border (#1139); runnables as rows. |
| Adaptive AUTOSAR | services, service interfaces, executables, machines, deployment | Service graph: executables as nodes, service interfaces as ports or nodes, `provides`/`requires` edges; a deployment lens that groups executables by machine (container per machine, by a lens grouping, #753). |
| C (and much embedded C++): a time-sliced scheduler | a central scheduler that calls functions in recurring time slices (for example 1 ms, 10 ms, 100 ms) in a fixed order; shared variables or signals that the functions read and write | A **scheduler diagram**: at its core a time series of the functions the scheduler calls; it becomes interesting when it also shows the data communication between them. A profile over building blocks: one lane per time slice in the order of its period (swimlanes, #1115), the called functions as nodes in call order (a `calls next` edge kind that sets the main direction), shared variables as nodes with `reads` and `writes` edges (as the rule dependency preset); findings as an overlay (#1008): a variable written in a slower slice and read in a faster one, a read before the write within one cycle, a variable written in two slices; a lens per slice, drill-down slice, function, variables. The architecture is often the strongest structure of such code, more than its types. |
| State machines | states, transitions | Section 5.1. |
| Activities | actions, flows | Section 5.1. |

### 5.1 State machines and activities: SysML v2 as the reference

Reference for concepts and names is SysML v2 (the newer OMG standard), whose semantic core is KerML. KerML is semantics, not notation: the profile maps SysML v2 concepts onto the engine's building blocks and does not model KerML.

| SysML v2 concept | Building block |
| --- | --- |
| definition (`state def`, `action def`) and usage (`state`, `action`) | Node kind `...Def` and `...Usage`; usage typed by a definition: an edge `typedBy` or a row; shown with a different outline. |
| state with `entry`, `do`, `exit` | Node with three compartments (rows), foldable. |
| nested and parallel states | Containers; parallel regions as lanes or sibling containers (#1007, #1115). |
| transition with trigger, guard, effect | Edge; a label `trigger [guard] / effect` (middle label). |
| initial, final, choice, fork, join, decision, merge | Small node kinds with shape (disc, bar, diamond); fork and join as bars with ports. |
| action succession | Edge kind `succession`, sets the main direction. |
| flow (flow usage; a message is a flow usage, a streaming flow too) | Edge kind `flow`, label with the payload type, different line. |
| parts, ports, interfaces | Nodes, ports, `connects` edges or nets (as the block diagram profile). An interface in SysML v2 is a connection between two ports, with a role name and a multiplicity at each end (8.2.3.14); there is no lollipop (that was SysML v1 and UML). End labels: #1151. |

Graphically the SysML v2 state and action notation stays close to UML (rounded states, pseudostates, fork bars), so the profiles draw what UML readers know. The profiles use the SysML v2 names only; a UML naming variant (a table of display names) is added when a host asks for it, not before (owner decision, 2026-12-22).

Possible extractor sources, on the host side: the SysML v2 textual notation and the Systems Modeling API.

**Verification status.** Checked against the SysML v2.0 Part 1 language specification (OMG formal/2026-03-02): state and action definitions and usages (`state def`, `action def`), the owned entry, do and exit actions of a state (7.18), successions, flow usages (messages and streaming flows are flow usages; "item flow" survives only in passing), fork, join, decision and merge nodes, port and interface definitions, KerML as the foundation, the textual notation, the graphical notation and its standard views (9.2.20), including swimlanes in action flows and lifelines in the sequence view. Not in that document: the Systems Modeling API and Services (a separate specification); its scope as an extractor source is to be checked when a host needs it. Statecharts: #1007.

## 6. The first profiles Arqlet ships

Proposal, in this order of need:

Order decided by the owner (2026-12-22): a state machine and a dependency or call graph first.

1. **state machine** (SysML v2 names; the State Transition View). Needs #1007, #1150 (entry, do, exit as foldable compartments).
2. **dependency graph and call graph**: one family on the same building blocks. A dependency graph shows modules, packages or crates and their imports (containers for the package hierarchy, cycles as marked back edges, the import count as weight, a lens per layer of the architecture); a call graph shows functions and calls. The call graph exists as the `callGraph` preset (#1003, `markBackEdges`, weight as stroke width) and is re-expressed as a profile with the same output (#1154); the dependency graph reuses it with other kinds, then lanes for threads.
3. **rule dependencies**, 4. **cause-effect**: exist as presets; re-expressed as profiles without changing their output.
5. **type diagram** (TypeScript, Rust, Python). Needs #1150 to #1153.
6. **block diagram** (the interconnection view; classic AUTOSAR fits). Needs #1136 to #1143.
7. **scheduler diagram** (a time series of calls, then the data communication). Needs swimlanes #1115, the findings overlay #1008 and later the time axis (question 8).
8. **activity** (SysML v2 actions, swimlanes #1115 for partitions).

Each profile lists its kind vocabulary (node kinds, edge kinds, row kinds) in its documentation; that list is the contract with extractors.

## 7. What stays with the host

- Extractors: parsing code or models, naming ids, writing kinds and rows (format adapters for existing diagram formats are the exception, section 2).
- The choice and the overrides of a profile, and the user interface for folding, lifting and drill-down.
- Fonts and measuring of text (the viewer reports sizes, ADR 0011 decision 4).
- Anything that evaluates (gate logic of cause-effect, execution of a state machine): outside the engine.

## 8. Consequences

- A host gets a diagram of a known kind with one call and a few overrides; the engine's tests keep checking generic behaviour, never a notation.
- The five generic features are useful without profiles (folding rows, end labels, arrowheads).
- A profile is data: a wrong profile gives a wrong picture, never a wrong layout; the validator and golden pictures per profile are the guard.
- Cost: a format to keep stable; the version field and the refusal of unknown keys are the means.
- Packaging: profiles must not enlarge hosts that do not use them (the bundle issue #1131 applies).
- No performance claim is made; nothing here is measured.

## 9. Open questions

1. Decided (2026-12-22): profiles live in packages of their own, not in the viewer.
2. Decided (2026-12-22): no lollipop (SysML v1 and UML only); a used interface is a dashed `uses` edge, an interface between ports a connection with end labels.
3. Does the profile carry the extractor's kind vocabulary as a schema the validator can check a graph against? Proposal: later, optional.
4. Fold state: per profile default only, or also remembered in the session across lens changes?
5. Decided (2026-12-22): no UML naming variant until a host asks for one.
6. Which of the SysML v2 names are stable enough to ship (section 5.1 verification)?
8. Scheduler diagram: a time series needs a building block the engine lacks, placement along one axis by a host-given coordinate (time) with lanes on the other; data communication between calls then is edges between those placed nodes, as messages between lifelines in the SysML v2 sequence view. First version with lanes in call order, the time axis when a host needs it?
9. Is the profile format enough for a host's own diagram types without engine changes? To be shown by one profile written outside Arqlet's packages (a test or an example).
7. Decided (2026-12-22): state machine and dependency or call graph first (section 6).
10. Decided (2026-12-23): no extractors shipped; format adapters (for example Mermaid) may be, each with its own issue and acceptance criteria.
