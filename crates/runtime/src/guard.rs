//! Provisional (#353, not wired to the reads yet): the cancel flag of one call, which the host sets from another thread. It is
//! not part of any request: the host (the native Node adapter) installs it for the duration of one call with [`scope`], and a
//! read would ask [`stopped`] between steps (a level of a walk, a thousand nodes of a scan, a thousand steps of the query's
//! executor). The core crates see only a `&dyn Fn() -> bool` (`arqlet_view::Bound::stop`); the atomic lives here. A call that is stopped answers [`cancelled_answer`] and changes nothing in the
//! session (a read changes none; a layout a read had to make first is undone as for any refused read). Browser and WASM hosts run a
//! call to its end inside a worker, so they cancel by dropping the answer or terminating the worker; nothing is installed there.
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// The flag a host sets to cancel the call it belongs to.
pub type CancelFlag = Arc<AtomicBool>;

thread_local! {
    static FLAG: RefCell<Option<CancelFlag>> = const { RefCell::new(None) };
    static TRIPPED: Cell<bool> = const { Cell::new(false) };
}

/// Runs `work` with `flag` as the cancel flag of the calling thread; the previous one is restored after, also on a panic.
pub fn scope<R>(flag: Option<CancelFlag>, work: impl FnOnce() -> R) -> R {
    struct Restore(Option<CancelFlag>, bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            FLAG.with(|f| *f.borrow_mut() = self.0.take());
            TRIPPED.with(|t| t.set(self.1));
        }
    }
    let _restore = Restore(
        FLAG.with(|f| f.replace(flag)),
        TRIPPED.with(|t| t.replace(false)),
    );
    work()
}

/// Whether the call running on this thread was cancelled; remembered (see [`tripped`]). Cheap: one relaxed load.
pub fn stopped() -> bool {
    let set = FLAG.with(|f| {
        f.borrow()
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
    });
    if set {
        TRIPPED.with(|t| t.set(true));
    }
    set
}

/// Whether a read of the current [`scope`] noticed the flag.
pub fn tripped() -> bool {
    TRIPPED.with(Cell::get)
}

/// The text of the error of a cancelled call.
pub const CANCELLED: &str = "cancelled";

/// The answer of a cancelled call.
pub fn cancelled_answer() -> Value {
    json!({"ok": false, "error": CANCELLED, "cancelled": true})
}

/// `work` (a call answering JSON text) in a [`scope`] of `flag`; when a read noticed the flag, the answer is
/// [`cancelled_answer`] whatever `work` made of it.
pub fn run_cancellable(flag: Option<CancelFlag>, work: impl FnOnce() -> String) -> String {
    if flag.is_none() {
        return work();
    }
    scope(flag, || {
        let answer = work();
        if tripped() {
            cancelled_answer().to_string()
        } else {
            answer
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flag_is_seen_only_inside_its_scope() {
        let flag: CancelFlag = Arc::default();
        assert!(!stopped());
        scope(Some(flag.clone()), || {
            assert!(!stopped());
            flag.store(true, Ordering::Relaxed);
            assert!(stopped() && tripped());
        });
        assert!(!stopped() && !tripped());
    }
}
