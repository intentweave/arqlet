//! Provisional (#1012): stable sorts that cost little code in the WASM module.
//!
//! The standard library's stable sort is instantiated once per element type and comparison (hundreds of times here) and made
//! about a fifth of the size-profile WASM module. On `wasm32` these methods sort a permutation of indices with one non-generic
//! merge sort (the comparison is a `dyn` call) and apply it to the slice; elsewhere they call the standard sort. A stable sort is
//! determined by its comparison, so both give the same order for any consistent comparison (a total preorder).
use std::cmp::Ordering;

/// `sort`, `sort_by` and `sort_by_key` of a slice under other names, so that a call site chooses this implementation.
pub trait StableSort<T> {
    fn stable_sort(&mut self)
    where
        T: Ord;
    fn stable_sort_by<F: FnMut(&T, &T) -> Ordering>(&mut self, compare: F);
    fn stable_sort_by_key<K: Ord, F: FnMut(&T) -> K>(&mut self, key: F);
}

impl<T> StableSort<T> for [T] {
    fn stable_sort(&mut self)
    where
        T: Ord,
    {
        self.stable_sort_by(|a, b| a.cmp(b));
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn stable_sort_by<F: FnMut(&T, &T) -> Ordering>(&mut self, compare: F) {
        self.sort_by(compare);
    }

    #[cfg(target_arch = "wasm32")]
    fn stable_sort_by<F: FnMut(&T, &T) -> Ordering>(&mut self, mut compare: F) {
        sort_by_indices(self, &mut compare);
    }

    fn stable_sort_by_key<K: Ord, F: FnMut(&T) -> K>(&mut self, mut key: F) {
        self.stable_sort_by(|a, b| key(a).cmp(&key(b)));
    }
}

/// The permutation: `order[k]` is the index of the element that goes to position `k`.
#[cfg(any(target_arch = "wasm32", test))]
fn sorted_order(len: usize, compare: &mut dyn FnMut(usize, usize) -> Ordering) -> Vec<u32> {
    let mut order: Vec<u32> = (0..len as u32).collect();
    let mut scratch: Vec<u32> = Vec::new();
    // Runs of RUN elements by insertion sort, then merges of runs of doubling width.
    const RUN: usize = 8;
    for chunk in order.chunks_mut(RUN) {
        for i in 1..chunk.len() {
            let mut j = i;
            while j > 0 && compare(chunk[j] as usize, chunk[j - 1] as usize) == Ordering::Less {
                chunk.swap(j, j - 1);
                j -= 1;
            }
        }
    }
    let mut width = RUN;
    while width < len {
        scratch.clear();
        let mut start = 0;
        while start < len {
            let mid = (start + width).min(len);
            let end = (start + 2 * width).min(len);
            let (mut a, mut b) = (start, mid);
            while a < mid && b < end {
                // The left run wins ties: the sort is stable.
                if compare(order[b] as usize, order[a] as usize) == Ordering::Less {
                    scratch.push(order[b]);
                    b += 1;
                } else {
                    scratch.push(order[a]);
                    a += 1;
                }
            }
            scratch.extend_from_slice(&order[a..mid]);
            scratch.extend_from_slice(&order[b..end]);
            start = end;
        }
        std::mem::swap(&mut order, &mut scratch);
        width *= 2;
    }
    order
}

#[cfg(any(target_arch = "wasm32", test))]
fn sort_by_indices<T, F: FnMut(&T, &T) -> Ordering>(items: &mut [T], compare: &mut F) {
    if items.len() < 2 {
        return;
    }
    let mut order = sorted_order(items.len(), &mut |i, j| compare(&items[i], &items[j]));
    // Apply the permutation in place, cycle by cycle.
    for start in 0..order.len() {
        let mut at = start;
        loop {
            let next = order[at] as usize;
            order[at] = at as u32;
            if next == start {
                break;
            }
            items.swap(at, next);
            at = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shared_sort_gives_the_standard_order() {
        let mut seed = 12345u64;
        for len in [0usize, 1, 2, 3, 7, 8, 9, 16, 17, 100, 257, 1000] {
            let mut rows: Vec<(u32, usize)> = (0..len)
                .map(|i| {
                    seed = seed
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    (((seed >> 33) % 13) as u32, i)
                })
                .collect();
            let mut expected = rows.clone();
            expected.sort_by(|a, b| a.0.cmp(&b.0));
            sort_by_indices(&mut rows, &mut |a: &(u32, usize), b: &(u32, usize)| {
                a.0.cmp(&b.0)
            });
            assert_eq!(rows, expected, "length {len}");
        }
    }
}
