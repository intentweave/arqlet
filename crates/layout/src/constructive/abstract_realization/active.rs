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
#[derive(Clone, Copy, PartialEq)]
struct Key(f64);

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
