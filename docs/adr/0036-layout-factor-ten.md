# ADR 0036: Layout at least ten times faster for large layered views

Date: 2026-12-03.
Status: proposed (draft after a measurement spike). Nothing is built.

Related: [ADR 0035](0035-border-contracts-incremental-layout.md) (incremental patch), [ADR 0016](0016-single-pass-default-gate.md)
(gates), [ADR 0019](0019-engine-interface.md) (sessions), [ADR 0034](0034-overview-lenses.md) (overview), #257, #262 (index-based
data), #272 (compositional, parallel containers). Measurements:
[factor10-spike-20261203.md](../../benchmarks/results/factor10-spike-20261203.md) (rows in the jsonl beside it); earlier
[patch-layered-baseline-20261203.md](../../benchmarks/results/patch-layered-baseline-20261203.md),
[fixed-blocks-20261203.md](../../benchmarks/results/fixed-blocks-20261203.md).

## Context and numbers

A layered view of 11 781 nodes (synthetic package > dir > file > symbol, one machine, release, default single pass) imports in
11.8 s (minimum of runs) and 23 793 nodes in 48.7 s. The spike measured:

- Growth: t is proportional to N^1.69 overall and N^1.87 above 6k. Every counted phase has an exponent above 1.2:
  placement 1.71 (37 % of 12k and 24k), routing 1.54 (36 % / 33 %; construction 1.50, finalization 1.68, abstract plan
  1.68, port resolution 1.85, track conflict check 1.98, growth 1.33), the rest 1.98 (27 % / 30 %). Memory grows as
  N^1.28 (3.3 GB at 24k). A factor ten at 12k is 1.2 s; at 24k it is 4.9 s. Because the exponent is above 1, a constant
  factor ten at 12k is a factor of about 7 at 24k and 5 at 100k.
- Constant factors: one quadratic lookup in the model (`Graph::nearest` behind `area_mode`, a linear scan of all nodes per
  ancestor step) is 24 % to 27 % of the time at 12k to 24k; string comparison (`memcmp`) is 21 % of all samples; allocation
  about 5 %; plan and map clones 5 % to 10 % (estimates, one sampled run per size). Removing the lookup gives about 1.3x to
  1.4x; all constant-factor work on the present algorithms together, about 2x (estimate).
- Reference: elk-rs layered on the same graphs takes 3.5 s at 12k and 12.4 s at 24k (3.4x and 3.9x faster than Arqlet), with a
  similar number of bends and an exponent of about 1.4. So even a complete match of elk-rs on this form is a factor 3 to 4,
  and a factor ten needs an approach that does less work, not a faster version of the same work.
- Incremental: a patch costs about 9 s at 12k even with `fixedBlocks` (earlier results); that is a separate lever (ADR 0035)
  and not part of the factor ten of the import.

No approach below has been built; the expected factors are derived from these measurements, with the assumptions stated.

## The four approaches

### 1. Lay out only what is visible (level of detail)

Containers are drawn as blocks with an estimated size; the inside is laid out on zoom or expand. The first view lays out the
top levels only: for the synthetic form, packages as blocks (about 50 at 12k) with their aggregated edges, then one
container at a time.

- Expected factor: the cost depends on the visible nodes, not on N. With a first view of 500 to 1000 visible nodes, the 1.4k
  row (0.4 s) is the upper bound for the first view: about 30x at 12k and 120x at 24k, then a growing time per expansion
  (a 231-node package is below 0.1 s by the same fit, an estimate). A full drawing of everything is not faster; it is
  deferred. The factor is for time to first view and per interaction, not for "all nodes laid out".
- Quality risk: the block size is an estimate, so expanding a container changes its size and displaces its neighbours
  (reflow); the gates (crossings, bends, 0 line-node hits) hold per laid-out view but not between the estimate and the
  expansion. Needs a size contract (a bound the inside must respect) or a relayout of the parent on expand, which costs
  the parent's layer again.
- Effort: large. Estimated sizes, aggregated edges at several levels (the abstraction-layers vision and ADR 0034 are the
  nearest existing parts), expand protocol, border contracts of ADR 0035 as the stable interface between levels.
- Deployment modes: works in all three (each expand is an operation through `dispatch`); in the split mode the backend can
  precompute the top level and the browser expands locally. Determinism: the result of an expand depends on the order of
  earlier expands unless the inner layout depends only on the container and its contract; that must be a rule.
- Product change: the user sees blocks first and detail on demand, no complete drawing of 12k nodes at once; export and
  search over the whole graph need a separate path.

### 2. Two stages: a linear draft, quality in the background

A first drawing from linear methods (Brandes-Koepf placement, per-channel interval colouring or left-edge routing instead of
the global solver), then the current quality pass in the background; the draft is replaced by revision and stale rules.

- Expected factor: elk-rs, which places with Brandes-Koepf, takes 3.5 s at 12k, a factor 3.4 under today; that is the measured
  anchor for "linear placement and routing of this form on this machine", and still has exponent 1.4. The draft is therefore
  an estimated 3x to 4x at 12k, not ten, unless it also drops the work elk-rs does (hierarchy-wide layering, full
  orthogonal routing). A draft without orthogonal routing (straight or monotone polylines) would be a further factor
  (routing is 36 % of today's time), reaching 6x to 8x by arithmetic (estimate, not measured). The final quality is today's time.
- Quality risk: the draft fails the gates by design (bends and crossings measured against default and elk-rs). It must be
  marked a draft in the scene and in the snapshot; the stale and revision rules already exist for the replacement. The
  danger is a draft the user starts to work on, which the quality pass then rearranges (a displacement the project does not
  gate, see "Optimization over stability" memory, but a visible jump).
- Effort: medium to large. Two placement and routing paths to keep consistent with the border contracts, and two sets of
  fingerprints; the default path stays byte-identical until the quality pass is the default.
- Deployment modes: fits the split mode best (backend draft and background quality, browser shows the draft); browser-only
  needs the second worker (exists); backend-only trivial. Determinism: both stages deterministic; the order of
  arrival does not change the final result because the final result replaces the draft.
- Product change: a draft drawing within seconds, a quality drawing later, a visible state "refining".

### 3. Compositional per container, parallel and cached (#272)

Each container is laid out from its own content and a border contract, in parallel, and cached by content (ADR 0035
contracts).

- Expected factor: two effects. (a) Superlinearity: laying out the containers separately turns N^1.7 into the sum of
  small cases; extrapolating the fit down to a 231-node package gives 0.02 s (an extrapolation below the measured range, so
  only an upper bound on the gain); taking 0.1 s each to stay conservative, 50 packages sum to about 5 s against 11.8 s, a
  2x gain from the exponent alone (estimate). The cross-package edges stay a global part, which is the top-level layout
  and the global routing, the share that does not shrink. (b) Parallelism: 8 CPUs on native builds; at best 4x to 6x of the
  parallel part; serial on WASM. Cache hits on a patch bring the patch cost down (ADR 0035's aim), not the import.
  Together 4x to 8x on native for the import with the global part limiting it (Amdahl; estimate), about 2x on WASM, and
  the patch case improves most.
- Quality risk: the contract fixes the container's border before its inside is known, which is where the 0035 spike saw the
  cost (rank and order changes at the border). The gates apply per area; crossings across the border depend on the order
  agreed at the border and can rise. The existing `fixedBlocks` work is the nearest evidence and its results show the
  quality still needs to be measured on the default path.
- Effort: large, partly begun (ADR 0035 steps 1 to 3 in part, `parallel_map` in the runtime exists).
- Deployment modes: all three; parallel path only native (as `parallel_map` today), identical output for any thread count (a
  test exists and must extend to the new jobs). Determinism: needs a fixed order of acceptance, the project's rule.
- Product change: none visible, apart from faster imports and patches and a larger cache in memory (RSS is already
  N^1.28).

### 4. Rewrite the core phases with linear methods and index-based data (#262)

Replace string keys and `BTreeMap<String, _>` by dense indexes, remove the quadratic lookups, and use linear methods in the
phases (counting-based ordering, interval structures instead of pair constraints, per-channel sweeps).

- Expected factor: the measured part is small and certain: the model lookup (1.3x to 1.4x), then string comparison and
  allocation (estimate 1.2x to 1.3x), together about 2x at 12k, with a better exponent after the quadratic lookup is gone.
  Linear methods per phase are not measured; the phases' exponents (1.3 to 2.0) show what is to be gained from the
  algorithms. If every phase reached an exponent of 1.1, the 24k time would be about 4x lower from the exponent change alone
  (arithmetic from the fit, assumption), and the constant factor adds about 2x: 8x at 24k and about 5x at 12k.
- Quality risk: output changes wherever the algorithm changes (constraints solved differently); every algorithm change needs
  the quality gates and a fingerprint file of its own; a pure index change keeps the output byte-identical and is checked by
  the stored fingerprints (the project's rule for pure speedups).
- Effort: the largest and most open-ended; the first step (the lookup index) is small and independent.
- Deployment modes: unchanged for all three, WASM gains the same factor (no threads needed), also reduces the 32-bit
  memory risk. Determinism: unchanged if the index order is the sorted id order the layout already uses.
- Product change: none.

## Comparison

| | factor at 12k (estimate, basis) | factor at 24k | gates | effort | WASM | product change |
|---|---|---|---|---|---|---|
| 1 level of detail | time to first view about 30x, not for the full drawing (0.4 s row) | about 120x | per view, not across an expand | large | yes | blocks first |
| 2 draft then quality | 3x to 4x with linear placement and routing (elk-rs anchor), 6x to 8x without orthogonal routing | similar | draft fails the gates by design | medium to large | yes | draft state |
| 3 compositional, cached, parallel | 4x to 8x native (Amdahl), about 2x WASM, patch best | higher (superlinear share) | border contract risk | large | serial, 2x | none |
| 4 linear core, indexes | about 2x certain, 5x if all phases reach 1.1 | up to 8x | byte-identical for index work | largest | yes, same factor | none |

None of the approaches alone gives ten times for the complete, high quality drawing of 12k nodes on every platform. Ten
times is reached by combining a change of what is computed with a change of how: approach 1 for the first view and
interaction; 4's first step and 3 for the rest.

## Recommendation (proposed)

1. Do first, as an independent change with a before and after sweep: the model lookup index (`Graph::nearest`, and the other
   linear id scans the profile shows). Output stays byte-identical (stored fingerprints); expected 1.3x to 1.4x at 12k to 24k and a
   lower exponent. This is the first step of approach 4 and takes days, not weeks.
2. Take approach 3 next, as it is begun (ADR 0035, `fixedBlocks`, `parallel_map`): it attacks both the exponent and the
   patch cost, keeps the full drawing, and is the only one that is neither a draft nor a different product. Gate it on the
   quality gates with the default fingerprints unchanged until accepted. Expected 4x to 8x on native; measure the parallel
   share with the global part separated before committing to the figure.
3. Plan approach 1 as the product answer to "10x" for interaction: time to first view and per expand, built on the border
   contracts and the abstraction-layers vision. It is the only route to 10x or more at 24k and beyond, and the cost
   no longer grows with the number of nodes laid out.
4. Do not start approach 2 as a separate engine path: its draft is 3x to 4x if it follows elk-rs and ten times only
   without orthogonal routing, and it adds a second path to keep consistent. Revisit it if the product accepts a draft
   without orthogonal routing.
5. Before any claim: repeat the profile on an idle machine and on a second graph form (a real export, kept outside the
   repository), since the synthetic form's exponents are a property of this one form and one machine.

## Consequences

Only measurements and a driver were added. The first step changes no output. Accepting approach 1 changes the product (blocks
and expand). Approach 3's gains depend on the share of global work, which the spike did not measure.
