# arqlet-rule-analysis

Evaluation of rules that a graph holds, over the query layer's store seam
([`GraphStore`](https://crates.io/crates/arqlet-query)): the decision table of a cause-effect graph, and the dependencies
of a rule set. Pure and synchronous; it has nothing to do with layout, and the engine does not depend on it.

Part of [Arqlet](https://github.com/intentweave/arqlet), an incremental graph-layout engine.

**Provisional and not published:** the API may change in any release.

## The graph

| Element | Meaning |
|---|---|
| node `cause` | a condition, an input |
| node `gate` | `AND`, `OR` or `NOT` (or `∧ ∨ ¬`): the property `op`, else the label |
| node `effect` | a result of the decision table |
| node `rule`, `field`, `invariant` | a rule, an attribute, a check |
| edge `flow`, `negated` | input of a gate (negated: the input is negated); into an effect: one rule that sets it; into a rule: its condition (at most one) |
| edge `clears` | into an effect: a rule that sets it to false |
| edge `writes` | rule to attribute |
| edge `reads` | attribute to the rule or invariant that reads it |

Other node and edge kinds are not looked at.

## Answers

- `decision_table(store, &TableRequest)`: causes, effects, one column per combination of causes that the constraints (`E`,
  `I`, `O`, `R`; `R`: the first member requires the others) allow, with the elements the column lights; findings `gap` (no
  rule fires) and `conflict` (an effect both set and cleared). With `effect`, the reduced table: only the causes that the
  effect depends on.
- `rule_dependencies(store, &RulesRequest)`: the trigger relation (A writes what B reads), then the findings `conflict`
  (several rules write one attribute under conditions that can hold together; `possible` when a condition is not given as
  data or has too many causes), `unchecked` (written, never read) and `cycle` (strongly connected rules, a rule that
  triggers itself included).

Findings are `{kind, elements, text}`, the input of the viewer's findings overlay (`@arqlet/viewer/findings.js`); the
table is the input of its `decisionTable`. Everything is in the order of the store.

## Limits

Each is refused with a `Refusal` (`code`, `message`): more than 12 causes in a table (`max_causes`, at most 16), more than
2 097 152 cells, more than 10 000 trigger relations or pairs of writers (`max_pairs`), a gate cycle or another graph that
is not a rule graph, and a store with edges that are not loaded.

The expected answers of the tests come from `examples/rule-analysis/` (hand-written, and an independent Python oracle).

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.
