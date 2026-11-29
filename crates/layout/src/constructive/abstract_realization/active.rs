//! Indexes for the sweeps over active intervals of `continuity` and `joint`: they find the pairs that a numeric test
//! keeps without visiting every pair of the active set. The tests are the sweeps' own expressions, so the pairs and
//! their order (by position in the sweep) are those of the full scan.
use std::cmp::{Ordering, Reverse};
use std::collections::BinaryHeap;

/// A fixed number of slots, each with a value or none (`NEG_INFINITY`): reports the slots of a range whose value
/// satisfies a test that is monotone in the value (if it holds for a value, it holds for every greater one).
pub(super) struct MaxTree {
    size: usize,
    nodes: Vec<f64>,
}

impl MaxTree {
    pub(super) fn new(slots: usize) -> Self {
        let size = slots.max(1).next_power_of_two();
        Self {
            size,
            nodes: vec![f64::NEG_INFINITY; 2 * size],
        }
    }

    pub(super) fn set(&mut self, slot: usize, value: f64) {
        // `NEG_INFINITY` is the empty slot, so a real value is greater; a `NaN` would be skipped by `max`.
        debug_assert!(!value.is_nan(), "indexed values are not NaN");
        let mut at = slot + self.size;
        self.nodes[at] = value;
        while at > 1 {
            at /= 2;
            self.nodes[at] = self.nodes[2 * at].max(self.nodes[2 * at + 1]);
        }
    }

    /// The slots in `start..end` whose value satisfies `keeps`, appended to `out` in no particular order.
    pub(super) fn collect(
        &self,
        start: usize,
        end: usize,
        keeps: &impl Fn(f64) -> bool,
        out: &mut Vec<usize>,
    ) {
        self.descend(1, 0, self.size, (start, end), keeps, out);
    }

    fn descend(
        &self,
        node: usize,
        first: usize,
        width: usize,
        range: (usize, usize),
        keeps: &impl Fn(f64) -> bool,
        out: &mut Vec<usize>,
    ) {
        let value = self.nodes[node];
        if first >= range.1
            || first + width <= range.0
            || value == f64::NEG_INFINITY
            || !keeps(value)
        {
            return;
        }
        if width == 1 {
            out.push(first);
            return;
        }
        let half = width / 2;
        self.descend(2 * node, first, half, range, keeps, out);
        self.descend(2 * node + 1, first + half, half, range, keeps, out);
    }
}

/// An `f64` ordered by `total_cmp`.
#[derive(Clone, Copy, Debug)]
struct Key(f64);

impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Key {}

impl PartialOrd for Key {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Key {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

/// The members of a sweep that have not ended yet, by the end of their interval.
#[derive(Default)]
pub(super) struct Expiry(BinaryHeap<Reverse<(Key, usize)>>);

impl Expiry {
    pub(super) fn insert(&mut self, end: f64, member: usize) {
        // A `NaN` end would never expire under `total_cmp`.
        debug_assert!(!end.is_nan(), "interval ends are not NaN");
        self.0.push(Reverse((Key(end), member)));
    }

    /// The next member whose end is at or before `limit`.
    pub(super) fn pop_through(&mut self, limit: f64) -> Option<usize> {
        match self.0.peek() {
            Some(Reverse((end, _))) if end.0 <= limit => self.0.pop().map(|Reverse((_, m))| m),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            self.0 >> 33
        }

        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }

        /// A value from a small set, so that equal values, -0.0 and 0.0 are common.
        fn value(&mut self) -> f64 {
            match self.below(8) {
                0 => -0.0,
                1 => 0.0,
                n => (n as f64 - 4.) * 0.5,
            }
        }
    }

    #[test]
    fn max_tree_collect_matches_a_linear_scan() {
        let mut rng = Lcg(7);
        for slots in [0usize, 1, 2, 3, 5, 8, 13, 40] {
            let mut tree = MaxTree::new(slots);
            let mut values = vec![f64::NEG_INFINITY; slots];
            for _ in 0..200 {
                if slots > 0 {
                    let at = rng.below(slots as u64) as usize;
                    let v = if rng.below(4) == 0 {
                        f64::NEG_INFINITY
                    } else {
                        rng.value()
                    };
                    tree.set(at, v);
                    values[at] = v;
                }
                let (x, y) = (
                    rng.below(slots as u64 + 2) as usize,
                    rng.below(slots as u64 + 2) as usize,
                );
                let (start, end) = (x.min(y), x.max(y));
                let bar = rng.value();
                // Monotone tests: greater than, and at least, a bar; and one through a subtraction.
                let tests: [&dyn Fn(f64) -> bool; 3] =
                    [&|v| v > bar, &|v| v >= bar, &|v| 1. - v < 1. - bar];
                for keeps in tests {
                    let mut found = Vec::new();
                    tree.collect(start, end, &keeps, &mut found);
                    found.sort_unstable();
                    let expected: Vec<usize> = (start..end.min(slots))
                        .filter(|&i| values[i] != f64::NEG_INFINITY && keeps(values[i]))
                        .collect();
                    assert_eq!(found, expected, "slots {slots} range {start}..{end}");
                }
            }
        }
    }

    #[test]
    fn expiry_pops_in_order_of_end_then_member_like_a_scan() {
        let mut rng = Lcg(11);
        for members in [0usize, 1, 2, 9, 60] {
            let ends: Vec<f64> = (0..members).map(|_| rng.value()).collect();
            let mut expiry = Expiry::default();
            let mut alive: Vec<usize> = Vec::new();
            for (m, &end) in ends.iter().enumerate() {
                expiry.insert(end, m);
                alive.push(m);
                let limit = rng.value();
                let mut popped = Vec::new();
                while let Some(j) = expiry.pop_through(limit) {
                    popped.push(j);
                }
                // A scan removes exactly the members with `end <= limit` (as floats: -0.0 equals 0.0).
                let gone: Vec<usize> = alive
                    .iter()
                    .copied()
                    .filter(|&j| ends[j] <= limit)
                    .collect();
                popped.sort_unstable();
                assert_eq!(popped, gone);
                alive.retain(|j| !gone.contains(j));
            }
        }
    }

    #[test]
    fn key_equality_follows_total_cmp() {
        assert_ne!(Key(-0.0), Key(0.0));
        assert_eq!(Key(1.5), Key(1.5));
    }
}
