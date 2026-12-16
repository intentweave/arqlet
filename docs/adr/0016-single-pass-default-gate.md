# ADR 0016: The gate for making single pass the default

Date: 2026-11-07.
Status: accepted on 2026-11-08. Single pass with the automatic choice is the default from engine 0.2 on.

## Context

`singlePass` is an opt-in that rejects 26 of the 31 unmodified datasets. Its results so far are on a simplified task with a uniform
direction. CLAUDE.md accepts algorithm changes by quality gates, not fingerprints, and the choice of a default strategy is an open
decision. [The first measurement on the real task](../../benchmarks/results/single-pass-raw-20261106.md) is the starting point.

## Decision

Single pass may become the default where all of these hold, measured on the unmodified corpus against the refined default.

Hard, without tolerance:

- valid geometry: no geometry issue on a view where the default has none;
- complete edges in logical direction; cycles, self-loops and parallel edges work;
- stale results are rejected; output is identical for any thread count;
- every operation of `dispatch` works in all three deployment modes, falling back rather than failing.

Quality:

- per view, lexicographic in the order of `DEFAULT_OBJECTIVES`, over seed means: no view worse than the default without a documented
  reason in this ADR;
- line–node hits: no view worse than the default. CLAUDE.md asks for 0 hits, which the default itself misses on 4 views; this stays
  the target. Decided 2026-11-08: "not worse" suffices for the switch.

Deliberate actions:

- what the user placed or configured holds: a moved or pinned node, a direction, a size, a port. This is a gate.
- the movement of the other nodes is reported, not gated: the more a drawing is optimized, the less stable it may be on an edit.
  Measured so far: single pass moves other nodes further than the default on shape, measure and toggle.

A dataset for which the mode does not apply stays byte-identical to the default, apart from option and diagnostic fields.

elk-rs remains the reference for the single-pass target on the uniform task; on mixed views it is no reference, because the adapter
sets one direction at the root.

## Consequences

The switch itself raises `engine_version`, so that old snapshots are rejected explicitly rather than changing meaning: defaults are
omitted from serialized snapshots, and `layoutVersion` is the stale counter of a drawing, not a format version.

## Outcome (2026-11-08)

Measured over five seeds on the 16 unmodified datasets the automatic choice takes, single pass is better than the refined default
on all 16 ([gate](../../benchmarks/results/single-pass-gate-20261108.md)); no view has line–node hits in either pipeline. The 15
other datasets (organic, tree and straight areas, a view budget) fall back and stay byte-identical to the pipeline before, apart
from the option and diagnostic fields. Timing: [at the switch](../../benchmarks/results/single-pass-timing-20261108.md).

The switch: `singlePassAuto`, `singlePass` and `abstractRouting` are on by default and omitted; a fallback writes the two flags as
`false`. `ENGINE_VERSION` is `0.2.0-prototype`, so snapshots of 0.1 are rejected. The reference fingerprints of the new default
are [fingerprints-20261108-single-pass-default.jsonl](../../benchmarks/results/fingerprints-20261108-single-pass-default.jsonl);
`singlePassAuto: false` keeps the pipeline before, and its fingerprints stay those of
`fingerprints-20261021T103351Z.jsonl`.

Known consequences: a pin and a multi-node drag are not single-pass inputs, so such an edit continues on the pipeline before
(the container's inside is then laid out by it); the refinement plans no candidates on a single-pass drawing. (Pins: see the amendment *Pins in single pass*
below; a drag step and a drop with release stay on single pass since #169 and the order hints.)

## Amendment: pins in single pass (2026-11-24)

Status: proposed. Steps P1 and P2 are built behind the option (`pinsInSinglePass`, off; see *Step P1* and *Step P2* below); the behaviour is
accepted by the quality gate as every algorithm change.

### Context

A pin is a node's position in its parent's frame (`LayoutOptions::pins`). Single pass refuses every pin today, and so the
whole view leaves single pass while the pin stays, not only the pinned node:

- a pinned **leaf**: "The hierarchical pipeline does not yet support pinned leaf placement; the previous layout pipeline
  was used";
- a pinned **container**: "Single pass was not used: Fixed-order channel growth does not support pinned nodes".

The pipeline before places the arrangement as it did and then overwrites the pinned boxes with their pins (free siblings
too close to a pin move aside, `PIN_CLEARANCE`). The pinned node is where it was asked to be, and the geometry is valid;
what gets worse is everything else. Seen in the playground and reproduced on `can-bus` (2026-11-24): after a drag with
the pin, routes run along container frames, nodes are entered from the side, and the explicit buses fall apart (`Bus can:
edge … leaves or enters across the flow and keeps its own route`; `limiter-out` is no longer drawn as a bus), and every
later edit, a collapse included, does the same while the pin stays.

Two drags already stay on single pass: a drag step is a preview that only re-routes what the move touches (#169), and a
drop with release becomes an **order hint** (`drop_order`: the node stands after the last node of its rank whose middle
across the flow lies before the drop). Only the drop that keeps the pin, and a pin set by hand, leave it.

### What a pin has to hold in a layered area

A layered area places a node by three things: its **rank** (where it stands along the flow), its **order** in the rank,
and its **coordinate across the flow** (placement). Its coordinate along the flow is its rank's band, which the channels
between the ranks give (channel growth by demand). An exact pin fixes both coordinates; the rank, the order and the cross
coordinate can be derived from it, the along-flow coordinate only within the rank's band.

### Options

1. **Overlay** (as the hierarchical pipeline does for a pinned container): the plan unchanged, the box overwritten with
   the pin after the placement. Exact, but single pass constructs every route from the plan's places, so the edges of a
   pinned node that stands elsewhere would all go to the completing router, and the channels around it would be sized for
   a node that is not there. Close to what the pipeline before draws now.
2. **Pin as an arrangement constraint**: the pin chooses the node's rank (the rank whose band holds its middle along the
   flow, else the nearest), its order (as `drop_order`), and fixes its coordinate across the flow in the placement; along
   the flow it stands in its rank's band. The view stays a layered single-pass drawing, every route is constructed, buses
   are drawn as buses. The node is exactly where it was put across the flow, and along the flow at most half a band away.
3. **Exact along the flow as well**: as 2, and the rank's band is grown so that the pinned node stands at its pin's
   along-flow coordinate inside it (the channel before and after the band shrink and grow accordingly). Exact on both
   axes; it needs channel growth to take a per-node offset inside a band, which "fixed-order channel growth" refuses today,
   and it moves the band for every node of that rank.

### Decision (proposed)

Option 2 first, option 3 only if the measurement shows that the along-flow difference bothers.

For a pinned node (leaf or container) in a layered area under single pass:

- **Rank**: fixed in the ranking, to the rank whose band holds the pin's middle along the flow (bands of the stored plan,
  else of the plan of this layout without the pin), or the nearest. An edge that then runs against the flow is drawn as a
  reversed edge, as an edge of a cycle is; logical direction is kept.
- **Order**: the node stands after the last other node of its rank whose middle across the flow lies before the pin's
  (the rule of `drop_order`), as an order hint that the ordering keeps; several pinned nodes of one rank take the order of
  their pins.
- **Across the flow**: the node's coordinate is fixed in the placement (a fixed variable), and its neighbours keep at
  least the spacing from it. The order above makes that feasible; a fixed container size that leaves no room is reported
  as a geometry issue, as today.
- **Along the flow**: the node stands at the start of its rank's band, as the other nodes do; the difference to the pin
  is reported per pinned node in the layout diagnostics (`Pin x: held across the flow, N along it (rank r)`), so a host
  can show it.
- Organic, tree and radial areas, which hold pins exactly already, and regions (ADR 0020) keep what they do.

The drag in the playground then stays on single pass whatever its end: finish with release gives an order hint, finish
with the pin gives the constraint above.

### Steps

- **P1**: leaf pins in layered areas behind `pinsInSinglePass`. Measured on the layered examples and `can-bus`: a pin by
  hand and a drag with the pin keep the view on single pass, the explicit buses stay buses, geometry valid, every edge in
  logical direction; the distance of each pinned node to its pin along and across the flow; crossings and bends against the
  pipeline before with the same pin.
- **P2**: pinned containers (the same mapping for the container as an element of its parent's area; its inside is laid
  out by single pass as before).
- **P3** (only if P1 shows that the along-flow difference bothers): option 3.
- Then the default decision; while the option is off, the default fingerprints stay identical (they have no pins).

### Step P1 (built 2026-11-25)

Two things differ from the text above:

- **Not only single pass.** `can-bus`, the view the problem was seen on, is not drawn by single pass at all (its routing
  declarations need the completing router): without a pin it is drawn by the hierarchical pipeline, and the pin selected
  the pipeline before that one. The option therefore applies to both: every pipeline with the hierarchical order.
- **Bands.** They are those of the drawing the layout continues. Without one (an import with pins) the view is laid out
  once without the pins first, which costs a second layout.

As built (`crates/layout/src/pinned.rs`): the layout runs without the pins; each becomes a place of its node. The
ranking puts the node in the rank of a sibling in the pin's band, preferring one without an edge to it, and moves other
nodes on only where a link needs a rank between its ends (a link that now runs against the flow is reversed). After the
placement across the flow, the node is set to its pin there, the others of its rank give way in their order, and the node
stands after those whose middle lies before its own, as far as they fit before it. A view with any pin the option does
not take (a container, another strategy, a reversed flow) handles all its pins as before.

Measured ([pins-single-pass-20261125.md](../../benchmarks/results/pins-single-pass-20261125.md)).

### Step P2 (built 2026-11-26)

A pinned container is taken like a pinned leaf, as one element of its parent's area; its inside is laid out as without
the pin. The one addition: the siblings "with an edge to it" are those joined to anything it holds, so that the rank it
takes is that of a sibling it has no edge to where there is one. A view with a pin in an area of another strategy or of
a reversed flow still handles all its pins as before.

Measured ([pins-containers-20261125.md](../../benchmarks/results/pins-containers-20261125.md)), 177 cases:

- The view stays on its pipeline and every pin holds across the flow.
- Along the flow a container stands much further from its pin than a leaf (237 units on average against 28, 2016 at
  most). This is the case for step P3 that P1 did not give; it is open.
- Against the same pin without the option the quality order is better on 11 datasets and worse on 4, two of them for
  what the single-pass drawing or its re-layout does without any pin (`synthetic-2k`, `mixed-large`).
- Open before a default decision: P3 or a rule for the band along the flow; the geometry issues a re-layout leaves on
  `mixed-large`; the crossings the pins add on `can-bus`, `activity-order` and `arqlet-pipeline`.

### Open questions

- The ranking with fixed ranks: longest paths and network simplex both take a fixed rank as a constraint; how far a fixed
  rank against the flow may go before it should be refused rather than reversing edges.
- Pins in a view within a node budget or with communities: the pin names a node that may be hidden or aggregated; today
  `validate_pins` refuses unknown nodes, and the mapping would apply only to visible ones.
- Whether the diagnostic per pinned node is enough for a host, or whether a pinned node's offset belongs in the scene.

## Amendment: a fixed block in single pass, the focus set (#855, #398, #220; 2026-12-16)

Provisional plan of the 0.19 package; step 1 is built behind `focusBlock`.

### The idea: reserve space before placement

Single pass plans the space of a layered area before it places anything (the ranks' bands, the channels between them, the
size of every element). A fixed block fits that order if it is one element of its parent's area: its size comes from its own
inside, the rank and order of the block are chosen like those of a container, and the others are placed around it. Nothing
can then stand in its area, because the area is an element, and routes treat it as the container they already treat: no
route enters a foreign container's interior except through its border.

- **Step 1 (built, `focusBlock`).** The focus set is wrapped in one derived container `focus:block` (kind `focus`, in the view
  only, like the containers of `groups`: `communities::with_focus_block`, `structured`). Single pass places it with
  everything else; the view stays on single pass; buses are drawn by the single-pass bus routing, so the refusal of #855 goes.
  Growth holds the block and its members by pins relative to the block (`pinsInSinglePass`, P2). Limit: pins hold places
  across the flow only; along the flow the rank bands are the arrangement's, so a grown set can move members, reported in
  `moved`.
- **Step 2 (not built): hold along the flow.** The bands (rank offsets) of the area would take the previous run's offsets as
  lower bounds before placement, never a move of placed boxes (a lesson of the packing in rank space). Needs a measure of what
  it costs in area against the unfocused view.
- **Step 2, option C (measured with the prototype option `focusReserve`, commit 7ece3225 on branch `focus-reserve-855`, not merged).** The block reserves N member slots as edgeless placeholders of a
  member's size. Result (`benchmarks/results/focus-reserve-20261216.md`): members still move along the flow in most growths
  (zero movement in 5 to 6 of 25 growths, as without a reserve), because the shift comes from the ranks outside the block
  (the new member leaves its place, channels of its edges change), which a reserve inside the block cannot hold; the area grows
  by up to 90 % over step 1 and the non-single-pass `organic-100` fails the gates with the larger reserve. Not a candidate for
  the default; option B was measured next (below).
- **Step 2, option B (measured, `focusHoldRanks`, prototype dropped).** The rank starts of the drawing it continues were
  lower bounds for the ranks of every layered area, applied before routing. Result (`benchmarks/results/focus-hold-ranks-20261216.md`):
  members still move in 19 of 25 growths, as without it (the same ones); the shift comes from a new rank or a changed rank
  assignment inside the block, which a bound on positions cannot hold, and where the option changed the result it was mostly
  worse (`can-bus` 100 to 1372 units across the flow, `petri-net` by 5 392 to 2270). Not built. Open: fixing the rank
  assignment of the old members, not their positions.
- **Step 2, option A (measured, `focusHoldLayers`, prototype dropped).** The old members of every layered area kept their
  layers on a growth, new members took layers beside them, links against the flow were turned like the cycle break does
  (commit `0374d281` on branch `focus-hold-layers-855`, reverted). Result (`benchmarks/results/focus-hold-layers-20261216.md`):
  zero movement in 8 of 25 growths against 6 without, smaller shifts in 10, area better in 8 and worse in 7 (up to +48 %); not
  built. The members still move because the channels between held layers widen with the tracks of the new edges and the order
  across the flow is not held.
- **Step 3 (not built): organic and bus regions (#398).** The same block as an element of a force or bus region: space is
  planned by the region's size before the forces run, instead of repair rounds.
- **#220 (not solved by the block).** The taps of a bus line are drawn from the bars after the layout (`bus_line.rs`). The three
  causes of the taps through boxes (the half-unit tolerance, the failing tap search on the 40 000-cell grid, bars over
  members) stay there. What the block gives: the focus path no longer adds taps through nodes (it was refused for that reason),
  and, with the boxes placed first, the tap search has the channels the single pass planned. A fix of the tap drawing is a
  separate option with its own gates (line-node hits first).
