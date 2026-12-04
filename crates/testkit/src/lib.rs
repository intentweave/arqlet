//! Provisional, test only (#385): a small property-test harness without a dependency.
//!
//! A *case* is generated from a [`Source`], a tape of `u64` draws. A fresh case draws from a seeded xorshift generator and
//! records every draw (already reduced to its bound). A failing case is shrunk on its tape, not on the value it produced:
//! the tape is shortened (chunks are removed, halving in size), and each draw is set to zero, halved or decremented, as long
//! as the property still fails. A shorter or smaller tape reads back as fewer and smaller things (a draw past the end of the
//! tape is 0), so every generator shrinks without a shrinker of its own. The result is deterministic.
//!
//! ```ignore
//! check("name_of_the_property", Config::default(), |src| {
//!     let n = src.below(10);
//!     if n > 100 { return Err(format!("n = {n}")); }
//!     Ok(())
//! });
//! ```
//!
//! CI runs fixed seeds ([`Config::cases`] cases per property, the seed derived from the property's name). Locally,
//! `ARQLET_PROPTEST_CASES=5000` runs that many cases, and `ARQLET_PROPTEST_SEED=7` changes the base seed.
//! A failure panics with the property, the seed, the shrunk tape and the message. Keep the counterexample as a fixed
//! regression test with [`replay`] (the tape) or by writing the case out by hand.

use std::panic::{catch_unwind, AssertUnwindSafe};

/// The draws of one case: read back from a tape, or drawn from the generator and recorded.
pub struct Source {
    tape: Vec<u64>,
    at: usize,
    rng: Option<u64>,
}

impl Source {
    /// A source drawing from the generator seeded with `seed` (for a test that is not a property).
    pub fn from_seed(seed: u64) -> Source {
        Source::fresh(seed)
    }

    fn fresh(seed: u64) -> Source {
        // splitmix64 step, so that neighbouring seeds do not start xorshift in neighbouring states.
        let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        Source {
            tape: Vec::new(),
            at: 0,
            rng: Some(if z == 0 { 0x2545_F491_4F6C_DD1D } else { z }),
        }
    }

    fn replaying(tape: &[u64]) -> Source {
        Source {
            tape: tape.to_vec(),
            at: 0,
            rng: None,
        }
    }

    /// The tape drawn so far.
    pub fn tape(&self) -> &[u64] {
        &self.tape
    }

    /// A value in `0..bound` (0 when `bound` is 0 or 1). Shrinks toward 0.
    pub fn below(&mut self, bound: u64) -> u64 {
        let bound = bound.max(1);
        let v = match self.rng.as_mut() {
            Some(s) => {
                // xorshift64*
                *s ^= *s >> 12;
                *s ^= *s << 25;
                *s ^= *s >> 27;
                let v = s.wrapping_mul(0x2545_F491_4F6C_DD1D) % bound;
                self.tape.push(v);
                v
            }
            None => self.tape.get(self.at).map_or(0, |v| v % bound),
        };
        self.at += 1;
        v
    }

    /// A value in `0..bound` as `usize`.
    pub fn index(&mut self, bound: usize) -> usize {
        self.below(bound as u64) as usize
    }

    /// A value in `lo..=hi`.
    pub fn range(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.below(hi - lo + 1)
    }

    /// True with probability `num` in `den`. Shrinks toward false.
    pub fn chance(&mut self, num: u64, den: u64) -> bool {
        self.below(den) < num
    }

    /// One element of a non-empty slice. Shrinks toward the first.
    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.index(items.len())]
    }

    /// A vector of `lo..=hi` items; the length shrinks toward `lo`.
    pub fn vec<T>(
        &mut self,
        lo: usize,
        hi: usize,
        mut item: impl FnMut(&mut Source) -> T,
    ) -> Vec<T> {
        let n = lo + self.index(hi - lo + 1);
        (0..n).map(|_| item(self)).collect()
    }

    /// A float from a set that breaks geometry code: grid points `0, step, 2 step, ...` below `span` steps (so that equal
    /// coordinates are common), `-0.0`, values just beside a grid point, very large and tiny values and, with `finite`
    /// false (about one in ten), NaN and the infinities. Shrinks toward `0.0`.
    pub fn float(&mut self, step: f64, span: u64, finite: bool) -> f64 {
        let kind = self.below(if finite { 36 } else { 40 });
        let grid = (self.below(span.max(1)) as f64) * step;
        match kind {
            0..=23 => grid,
            24..=26 => -grid,
            27 => -0.0,
            28 => grid + 1e-12,
            29 => grid - 1e-12,
            30 => grid + 1e-7,
            31 => grid + step / 3.0,
            32 => grid * 1e9,
            33 => 1e300,
            34 => -1e300,
            35 => 5e-324,
            36 => f64::NAN,
            37 => f64::INFINITY,
            38 => f64::NEG_INFINITY,
            _ => f64::MAX,
        }
    }
}

/// Generators of geometry for the routing and layout properties, as plain tuples (this crate has no dependency).
pub mod geometry {
    use super::Source;

    /// The points of a route. On a grid of `step` below `span` steps; with `orthogonal` each segment runs along one axis
    /// (a segment of length 0 is common). With `awkward` a point's coordinate is sometimes a value from [`Source::float`]
    /// (`-0.0`, a hair off the grid, 1e300, tiny; NaN and the infinities unless `finite`). One to `max_points` points.
    pub fn route(
        src: &mut Source,
        orthogonal: bool,
        awkward: bool,
        finite: bool,
        step: f64,
        span: u64,
        max_points: usize,
    ) -> Vec<(f64, f64)> {
        let n = 1 + src.index(max_points);
        let mut pts: Vec<(f64, f64)> = Vec::new();
        let mut at = (src.below(span) as f64 * step, src.below(span) as f64 * step);
        for k in 0..n {
            if k > 0 {
                if orthogonal {
                    let d = src.below(span) as f64 * step;
                    if src.chance(1, 2) {
                        at.0 = d;
                    } else {
                        at.1 = d;
                    }
                } else {
                    at = (src.below(span) as f64 * step, src.below(span) as f64 * step);
                }
            }
            let mut p = at;
            if awkward && src.chance(1, 4) {
                // A hair off the line it should be on: below, at and above the 1e-6 tolerance of the routing code.
                let jitter = *src.pick(&[1e-7, -1e-7, 5e-7, 9.9e-7, 1e-6, 1.1e-6, -2e-6]);
                if src.chance(1, 2) {
                    p.0 += jitter;
                } else {
                    p.1 += jitter;
                }
            }
            if awkward && src.chance(1, 8) {
                let v = src.float(step, span, finite);
                if src.chance(1, 2) {
                    p.0 = v;
                } else {
                    p.1 = v;
                }
            }
            pts.push(p);
        }
        pts
    }

    /// A box `(x, y, width, height)` on a grid of `step`; sometimes empty, with `-0.0` or a very large side.
    pub fn rect(src: &mut Source, step: f64, span: u64, awkward: bool) -> (f64, f64, f64, f64) {
        let side = |src: &mut Source| src.below(span / 2 + 1) as f64 * step;
        let (mut x, mut y) = (src.below(span) as f64 * step, src.below(span) as f64 * step);
        let (mut w, mut h) = (side(src), side(src));
        if awkward && src.chance(1, 6) {
            match src.below(4) {
                0 => w = 0.0,
                1 => x = -0.0,
                2 => w = 1e12,
                _ => {
                    h = 1e9;
                    y = -1e9;
                }
            }
        }
        (x, y, w, h)
    }
}

/// How many cases a property runs and from which seed.
#[derive(Clone, Copy, Debug)]
pub struct Config {
    /// Cases without the environment variable.
    pub cases: u32,
    /// The base seed; the seed of a property is this mixed with a hash of its name.
    pub seed: u64,
    /// The most replays the shrinker spends.
    pub shrink_steps: u32,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            cases: 200,
            seed: 0x4152_514C_4554,
            shrink_steps: 2000,
        }
    }
}

impl Config {
    pub fn cases(cases: u32) -> Config {
        Config {
            cases,
            ..Config::default()
        }
    }
}

/// The outcome of a property on one case: `Err` with what was wrong. A panic is a failure too.
pub type Outcome = Result<(), String>;

fn hash(name: &str) -> u64 {
    // FNV-1a in u64.
    name.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01B3)
    })
}

fn run_case(prop: &dyn Fn(&mut Source) -> Outcome, src: &mut Source) -> Outcome {
    match catch_unwind(AssertUnwindSafe(|| prop(src))) {
        Ok(r) => r,
        Err(p) => Err(format!(
            "panic: {}",
            p.downcast_ref::<String>()
                .cloned()
                .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default()
        )),
    }
}

/// Replays `tape` on `prop`; the fixed regression test of a counterexample (`Err` when it still fails).
pub fn replay(tape: &[u64], prop: impl Fn(&mut Source) -> Outcome) -> Outcome {
    run_case(&prop, &mut Source::replaying(tape))
}

/// A failing case, shrunk.
#[derive(Debug)]
pub struct Failure {
    pub seed: u64,
    pub case: u32,
    pub tape: Vec<u64>,
    pub message: String,
    pub shrink_replays: u32,
}

/// Shrinks the tape of a failing case: removes chunks (half, quarter, ... one draw), then zeroes, halves and decrements
/// draws, repeating until nothing is accepted or `steps` replays are spent.
pub fn shrink(
    prop: &dyn Fn(&mut Source) -> Outcome,
    mut tape: Vec<u64>,
    mut message: String,
    steps: u32,
) -> (Vec<u64>, String, u32) {
    let mut used = 0;
    let try_tape = |candidate: &[u64], used: &mut u32| -> Option<String> {
        if *used >= steps {
            return None;
        }
        *used += 1;
        run_case(prop, &mut Source::replaying(candidate)).err()
    };
    loop {
        let before = tape.clone();
        // Remove chunks.
        let mut chunk = tape.len().div_ceil(2).max(1);
        loop {
            let mut start = 0;
            while start < tape.len() {
                let end = (start + chunk).min(tape.len());
                let mut cand = tape.clone();
                cand.drain(start..end);
                if let Some(m) = try_tape(&cand, &mut used) {
                    tape = cand;
                    message = m;
                } else {
                    start += chunk;
                }
            }
            if chunk == 1 {
                break;
            }
            chunk = chunk.div_ceil(2);
        }
        // Make draws smaller.
        for i in 0..tape.len() {
            for smaller in [0, tape[i] / 2, tape[i].saturating_sub(1)] {
                if smaller < tape[i] {
                    let mut cand = tape.clone();
                    cand[i] = smaller;
                    if let Some(m) = try_tape(&cand, &mut used) {
                        tape = cand;
                        message = m;
                    }
                }
            }
        }
        if tape == before || used >= steps {
            break;
        }
    }
    // Trailing zeros read back the same as the end of the tape.
    while tape.last() == Some(&0) {
        tape.pop();
    }
    (tape, message, used)
}

/// Runs `prop` on `cases` fixed-seed cases; the first failure is shrunk and returned. See [`check`].
pub fn find_failure(
    name: &str,
    config: Config,
    prop: impl Fn(&mut Source) -> Outcome,
) -> Option<Failure> {
    let cases = std::env::var("ARQLET_PROPTEST_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(config.cases);
    let base = std::env::var("ARQLET_PROPTEST_SEED")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(config.seed);
    let seed = base ^ hash(name);
    for case in 0..cases {
        let case_seed = seed.wrapping_add(u64::from(case).wrapping_mul(0x9E37_79B9));
        let mut src = Source::fresh(case_seed);
        if let Err(message) = run_case(&prop, &mut src) {
            let (tape, message, shrink_replays) =
                shrink(&prop, src.tape.clone(), message, config.shrink_steps);
            return Some(Failure {
                seed: case_seed,
                case,
                tape,
                message,
                shrink_replays,
            });
        }
    }
    None
}

/// Runs the named property; panics on the first failure with its seed, the shrunk tape and the message.
pub fn check(name: &str, config: Config, prop: impl Fn(&mut Source) -> Outcome) {
    if let Some(f) = find_failure(name, config, prop) {
        panic!(
            "property `{name}` failed (case {}, seed {}, shrunk in {} replays)\n  tape: {:?}\n  {}",
            f.case, f.seed, f.shrink_replays, f.tape, f.message
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draws_are_deterministic_and_bounded() {
        let draw = || {
            let mut s = Source::fresh(5);
            (0..20).map(|_| s.below(7)).collect::<Vec<_>>()
        };
        assert_eq!(draw(), draw());
        assert!(draw().iter().all(|v| *v < 7));
        assert_eq!(Source::fresh(5).below(0), 0);
    }

    #[test]
    fn a_failing_vector_property_shrinks_to_the_smallest_case() {
        // Fails when some element is at least 100: the smallest case is the single element 100.
        let prop = |s: &mut Source| {
            let v = s.vec(0, 30, |s| s.below(1000));
            match v.iter().find(|x| **x >= 100) {
                Some(x) => Err(format!("{v:?} has {x}")),
                None => Ok(()),
            }
        };
        let f = find_failure("shrinks", Config::cases(500), prop).expect("fails");
        assert_eq!(f.message, "[100] has 100", "{f:?}");
        assert_eq!(f.tape, vec![1, 100]);
        assert!(replay(&f.tape, prop).is_err());
    }

    #[test]
    fn a_panic_is_a_failure_and_a_passing_property_passes() {
        let f = find_failure("panics", Config::cases(50), |s| {
            assert!(s.below(10) < 3, "too big");
            Ok(())
        })
        .expect("fails");
        assert!(f.message.contains("too big"), "{f:?}");
        assert_eq!(f.tape, vec![3]);
        check("passes", Config::cases(50), |s| {
            (s.below(10) < 10).then_some(()).ok_or("no".into())
        });
    }

    #[test]
    fn floats_include_the_awkward_values() {
        let mut s = Source::fresh(1);
        let v: Vec<f64> = (0..4000).map(|_| s.float(10.0, 20, false)).collect();
        assert!(v.iter().any(|x| x.is_nan()));
        assert!(v.iter().any(|x| x.is_infinite()));
        assert!(v.iter().any(|x| *x == 0.0 && x.is_sign_negative()));
        let mut s = Source::fresh(1);
        assert!((0..4000).all(|_| s.float(10.0, 20, true).is_finite()));
    }
}
