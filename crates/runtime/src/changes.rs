//! Provisional (ADR 0023, step R2): the change log of a session. Every change of the source, structure (`patch`) or content
//! (`payload`) or both at once (`change`), is one numbered group in one sequence; `changesSince` answers the groups after
//! a number, so that a replica that took a snapshot at that number can apply them in order and arrive at the same state.
//! The log is bounded by count and bytes; a replica that has fallen out of it is told to resync (take a new snapshot and
//! the content). View decisions (open, close, filter, …) are not changes of the source and are not logged.
use crate::change_marks::{marks, Cascade, Unknown};
use serde_json::{json, Value};
use std::collections::VecDeque;

/// How many groups and how many bytes of heap (estimated, see `crate::memory`) the log keeps at most.
pub const MAX_GROUPS: usize = 1_000;
pub const MAX_BYTES: usize = 16 << 20;
/// Provisional (#886): the heap the log keeps at most for what writes took along (`marks`), apart from `MAX_BYTES`. A cascade that
/// does not fit is dropped and its group stays: only the marks over it are refused.
pub const MARKS_MAX_BYTES: usize = 16 << 20;

/// One change group: its number and what it changed (`patch`, `payload`, or both).
#[derive(Clone, Debug)]
struct Group {
    sequence: u64,
    /// Shared, so that a clone of the log (the rollback of a capped session, #590) copies no group.
    change: std::sync::Arc<Value>,
    /// Provisional (#886): what a removal of nodes or content took along (`marks`). Not counted in `bytes`.
    cascade: std::sync::Arc<Cascade>,
    cascade_bytes: usize,
    bytes: usize,
}

/// The change log of a session.
#[derive(Clone, Debug, Default)]
pub struct ChangeLog {
    /// The number of the last change (0 before the first). It never goes back, also not when the log is cleared.
    pub sequence: u64,
    groups: VecDeque<Group>,
    bytes: usize,
    /// The heap the cascades of the groups hold, within `MARKS_MAX_BYTES`.
    cascade_bytes: usize,
    /// The number up to which the log was cleared: changes up to it are not in the log any more.
    cleared_at: u64,
    /// Whether the log was cleared (or started on) before: the first clear of a fresh log has no replica behind it.
    was_cleared: bool,
}

impl ChangeLog {
    /// Appends a group and answers its number.
    pub fn push(&mut self, change: Value) -> Result<u64, String> {
        self.push_with(change, Cascade::default())
    }

    /// Whether `push` has a sequence number left (it fails only when the counter would overflow).
    pub fn can_push(&self) -> bool {
        self.sequence.checked_add(1).is_some()
    }

    /// Appends a group that removed nodes, with what the removal took along (#886).
    pub fn push_with(&mut self, change: Value, cascade: Cascade) -> Result<u64, String> {
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or("Change sequence overflow")?;
        // Bounded by the heap the group holds (estimated), not by its JSON text: a value takes several times its text.
        let bytes = crate::memory::value(&change);
        // A group larger than the whole log (a bulk load of content) is not kept twice: the log forgets everything up to
        // it, so a replica behind it resyncs (takes the snapshot and the content) instead.
        if bytes > MAX_BYTES {
            self.clear();
            return Ok(self.sequence);
        }
        // What the write took along is kept in a budget of its own: it never makes the log forget a group.
        let mut cascade_bytes = cascade.heap();
        let cascade = if cascade_bytes > MARKS_MAX_BYTES {
            cascade_bytes = 0;
            Cascade::unknown(Unknown::TooLarge)
        } else {
            cascade
        };
        self.groups.push_back(Group {
            sequence: self.sequence,
            change: std::sync::Arc::new(change),
            cascade: std::sync::Arc::new(cascade),
            cascade_bytes,
            bytes,
        });
        self.bytes += bytes;
        self.cascade_bytes += cascade_bytes;
        // The oldest cascades go first (their groups stay) until the rest fits.
        if self.cascade_bytes > MARKS_MAX_BYTES {
            for g in self.groups.iter_mut() {
                if g.cascade_bytes > 0 {
                    self.cascade_bytes -= g.cascade_bytes;
                    g.cascade_bytes = 0;
                    g.cascade = std::sync::Arc::new(Cascade::unknown(Unknown::TooLarge));
                    if self.cascade_bytes <= MARKS_MAX_BYTES {
                        break;
                    }
                }
            }
        }
        while self.groups.len() > MAX_GROUPS || (self.bytes > MAX_BYTES && self.groups.len() > 1) {
            if let Some(old) = self.groups.pop_front() {
                self.bytes -= old.bytes;
                self.cascade_bytes -= old.cascade_bytes;
                self.cleared_at = old.sequence;
            }
        }
        Ok(self.sequence)
    }

    /// The heap the log holds (estimated, see `crate::memory`).
    pub fn heap_estimate(&self) -> usize {
        self.groups.capacity() * std::mem::size_of::<Group>()
            + self
                .groups
                .iter()
                .map(|g| crate::memory::value(&g.change) + g.cascade.heap())
                .sum::<usize>()
    }

    /// An empty log that goes on from `sequence` (a recycled engine): changes up to it are not in the log, so a replica
    /// behind it resyncs.
    pub fn starting_at(sequence: u64) -> Self {
        ChangeLog {
            sequence,
            cleared_at: sequence,
            was_cleared: true,
            ..Default::default()
        }
    }

    /// Forgets every group (a new graph: a replica has to resync). A clear counts as a change: the sequence goes on by one,
    /// so that a replica at the head (`since == sequence` before the clear) is behind `cleared_at` afterwards and resyncs
    /// instead of being told "no changes" (#403: an import, a load or a released log leave the old head).
    pub fn clear(&mut self) {
        // The first import into a fresh session (nothing logged, never cleared) has no replica behind it: the numbers stay.
        if self.sequence > 0 || self.was_cleared {
            self.sequence = self.sequence.saturating_add(1);
        }
        self.was_cleared = true;
        // A new list, so that the room of the old one is given back too.
        self.groups = VecDeque::new();
        self.bytes = 0;
        self.cascade_bytes = 0;
        self.cleared_at = self.sequence;
    }

    /// The groups after `since`, or `resync` when some of them are not in the log any more.
    pub fn since(&self, since: u64) -> Value {
        if since > self.sequence {
            return json!({"ok": false, "error": format!("Unknown change {since}: the log is at {}", self.sequence)});
        }
        if since < self.cleared_at {
            return json!({"ok": true, "sequence": self.sequence, "resync": true});
        }
        let changes: Vec<Value> = self
            .groups
            .iter()
            .filter(|g| g.sequence > since)
            .map(|g| {
                let mut entry = (*g.change).clone();
                entry["sequence"] = json!(g.sequence);
                entry
            })
            .collect();
        json!({"ok": true, "sequence": self.sequence, "changes": changes})
    }
}

impl ChangeLog {
    /// Provisional (#886): the nodes and edges added, changed and removed since `since`, netted (see `change_marks`). A revision
    /// the log no longer holds is refused with its number, never answered from a newer one.
    pub fn marks_since(&self, since: u64) -> Value {
        if since > self.sequence {
            return json!({"ok": false, "revision": since,
                "error": format!("Unknown change {since}: the log is at {}", self.sequence)});
        }
        if since < self.cleared_at {
            return json!({"ok": false, "revision": since,
                "error": format!("Revision {since} is no longer held: the change log starts after {}", self.cleared_at)});
        }
        let first = self.groups.partition_point(|g| g.sequence <= since);
        match marks(
            self.groups
                .range(first..)
                .map(|g| (&*g.change, &*g.cascade)),
        ) {
            Ok(m) => json!({"ok": true, "sequence": self.sequence, "since": since, "marks": m}),
            Err(error) => json!({"ok": false, "revision": since, "error": error}),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cascade(ids: usize) -> Cascade {
        Cascade {
            nodes: (0..ids).map(|i| format!("n{i}")).collect(),
            ..Default::default()
        }
    }

    fn patch(id: &str) -> Value {
        json!({"patch": {"removeNodes": [id]}})
    }

    /// #886: what writes took along is kept in a budget of its own: it never makes the log forget a group, so a replica that
    /// follows the plain `changesSince` is told what it was told without marks.
    #[test]
    fn cascades_stay_outside_the_budget_of_the_groups() {
        let (mut armed, mut plain) = (ChangeLog::default(), ChangeLog::default());
        for i in 0..5 {
            // 400,000 ids of about 40 bytes: 16 MB each, as much as the whole budget of the groups.
            armed
                .push_with(patch(&format!("a{i}")), cascade(400_000))
                .unwrap();
            plain.push(patch(&format!("a{i}"))).unwrap();
        }
        assert_eq!(armed.since(0), plain.since(0));
        assert_eq!(armed.since(0)["changes"].as_array().unwrap().len(), 5);
        // Marks: the ranges whose cascades were given up are refused by the reason.
        let a = armed.marks_since(0);
        assert_eq!(a["ok"], false, "{a}");
        assert!(
            a["error"].as_str().unwrap().contains("budget of its own"),
            "{a}"
        );
        assert_eq!(armed.marks_since(5)["ok"], true);
        assert!(armed.cascade_bytes <= MARKS_MAX_BYTES);
    }

    #[test]
    fn a_trimmed_group_takes_its_cascade_with_it() {
        let mut log = ChangeLog::default();
        for i in 0..MAX_GROUPS + 3 {
            log.push_with(patch(&format!("a{i}")), cascade(2)).unwrap();
        }
        assert_eq!(log.groups.len(), MAX_GROUPS);
        assert_eq!(
            log.cascade_bytes,
            log.groups.iter().map(|g| g.cascade_bytes).sum::<usize>()
        );
    }
}
