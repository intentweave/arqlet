# arqlet-testkit

Provisional, test only (`publish = false`, no dependency): the harness of the property tests (#385). A dev-dependency
of the crates that have properties (`arqlet-query-cypher`, `arqlet-routing`, `arqlet-layout`, `arqlet-runtime`).

## Writing a property

```rust
use arqlet_testkit::{check, Config};

#[test]
fn name_of_the_property() {
    check("name_of_the_property", Config::cases(1500), |src| {
        let v = src.vec(0, 20, |s| s.below(100));   // generators draw from `src`
        if v.iter().sum::<u64>() > 10_000 { return Err(format!("{v:?}")); }
        Ok(())                                       // a panic is a failure too
    });
}
```

- A case is a tape of `u64` draws (`below`, `index`, `range`, `chance`, `pick`, `vec`, `float`; `geometry::route` and
  `geometry::rect` for the routing and layout properties). Build generators from these and a failing case shrinks without a
  shrinker of its own: the tape is shortened and its draws set to 0, halved or decremented while the property still fails. A
  draw past the end reads as 0, so "smaller" always means fewer and simpler things. Draw the simplest alternative first.
- The seed of a property is a fixed base mixed with a hash of its name: CI is deterministic. More cases, or another seed,
  when looking for counterexamples: `ARQLET_PROPTEST_CASES=50000 ARQLET_PROPTEST_SEED=7 cargo test --profile fast ...`.
- A failure panics with the property, the shrunk tape and the message the property returned (put the generated input in it).
  Keep the counterexample as a fixed test: write the case out by hand, or replay the tape with `replay(&tape, property)`.
  Do not fix it silently; a known limit is pinned by a test that states the current behaviour.
- Keep a property cheap (the default cases of all of them run in about a second in the `fast` profile) and make sure it is not
  vacuous: count how often the interesting plan or branch is taken, and check that a deliberately broken implementation fails.
- Run new properties once in the debug profile too (integer overflow panics there).

Properties so far: `crates/query-cypher/tests/props.rs`, `crates/routing/src/properties.rs` (and the sweep test in
`fixed_tracks.rs`), `crates/layout/src/labels.rs` (`properties`), `crates/runtime/tests/view_props.rs`.
