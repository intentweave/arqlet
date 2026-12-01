//! Provisional (#353): the work budget of a read (`ReadBudget`, `Steps`) and the cancel flag of one call, which the host sets from another thread. It is
//! not part of any request: the host (the native Node adapter) installs it for the duration of one call with [`scope`], and a
//! read would ask [`stopped`] between steps (a level of a walk, a thousand nodes of a scan, a thousand steps of the query's
//! executor; `Steps::spend` does it for `details` and `find`). The core crates see only a `&dyn Fn() -> bool` (`arqlet_view::Bound::stop`); the atomic lives here. A call that is stopped answers [`cancelled_answer`] and changes nothing in the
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

/// Cheap enough for the loop of a scan: how many steps pass between two looks at the flag.
const CHECK_EVERY: u64 = 1024;

/// Provisional (#353): the work budget of one `neighbourhood`, `details` or `find` (`maxSteps`) and what to do when it runs out
/// (`overBudget`: `"error"`, the default, or `"answer"`), as for `query`. Without `maxSteps` nothing is bounded and the answer is
/// the one it always was; with `overBudget: "answer"` the answer says `truncated` (`true` when the budget cut it, else `false`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReadBudget {
    pub max_steps: Option<u64>,
    pub partial: bool,
}

impl ReadBudget {
    /// The budget of request `v`; `what` names the operation in the errors (`Neighbourhood`, `Details`, `Find`).
    pub fn of(v: &Value, what: &str) -> Result<ReadBudget, String> {
        let max_steps = match v.get("maxSteps") {
            None | Some(Value::Null) => None,
            Some(n) => Some(
                n.as_u64()
                    .ok_or_else(|| format!("{what} maxSteps must be a whole number"))?,
            ),
        };
        let partial = match v.get("overBudget") {
            None | Some(Value::Null) => false,
            Some(Value::String(s)) if s == "error" => false,
            Some(Value::String(s)) if s == "answer" => true,
            Some(_) => return Err(format!("{what} overBudget must be \"error\" or \"answer\"")),
        };
        Ok(ReadBudget { max_steps, partial })
    }

    /// The error of a call whose budget ran out at step `at`.
    pub fn error(&self, what: &str, at: u64) -> String {
        format!(
            "{what} stopped after {at} steps (the work budget is {})",
            self.max_steps.unwrap_or(0)
        )
    }
}

/// Provisional (#353): the steps one read took against its [`ReadBudget`], and the look at the cancel flag every
/// [`CHECK_EVERY`] steps. `spend` says whether the work may go on; the loop breaks when it does not and the read ends with
/// [`Steps::finish`].
pub struct Steps {
    budget: ReadBudget,
    taken: Cell<u64>,
    over: Cell<Option<u64>>,
    cancelled: Cell<bool>,
}

impl Steps {
    pub fn new(budget: ReadBudget) -> Steps {
        Steps {
            budget,
            taken: Cell::new(0),
            over: Cell::new(None),
            cancelled: Cell::new(false),
        }
    }

    /// The budget this counts against.
    pub fn budget(&self) -> ReadBudget {
        self.budget
    }

    /// Takes `n` steps; `false` when the budget is over or the call was cancelled (the work stops there: a step that does not
    /// fit is not taken, so the answer is the same for a given budget).
    pub fn spend(&self, n: u64) -> bool {
        if self.over.get().is_some() || self.cancelled.get() {
            return false;
        }
        let before = self.taken.get();
        let after = before.saturating_add(n);
        if self.budget.max_steps.is_some_and(|max| after > max) {
            self.over.set(Some(after));
            return false;
        }
        self.taken.set(after);
        if before / CHECK_EVERY != after / CHECK_EVERY && stopped() {
            self.cancelled.set(true);
            return false;
        }
        true
    }

    /// The end of the read: `Err` when it was cancelled, or when the budget ran out and the request did not ask for the answer so
    /// far; else the `truncated` the answer carries (`Some` only with `overBudget: "answer"`).
    pub fn finish(&self, what: &str) -> Result<Option<bool>, String> {
        if self.cancelled.get() || stopped() {
            return Err(CANCELLED.into());
        }
        match self.over.get() {
            Some(at) if !self.budget.partial => Err(self.budget.error(what, at)),
            Some(_) => Ok(Some(true)),
            None => Ok(self.budget.partial.then_some(false)),
        }
    }
}

/// The text of the error of a cancelled call.
pub const CANCELLED: &str = "cancelled";

/// The answer of a cancelled call.
pub fn cancelled_answer() -> Value {
    json!({"ok": false, "error": CANCELLED, "cancelled": true})
}

/// `work` (a call answering JSON text) in a [`scope`] of `flag`; when a read noticed the flag, the answer is
/// [`cancelled_answer`] whatever `work` made of it. A flag that is set before the call starts answers at once, without `work`.
pub fn run_cancellable(flag: Option<CancelFlag>, work: impl FnOnce() -> String) -> String {
    if flag.is_none() {
        return work();
    }
    scope(flag, || {
        if stopped() {
            return cancelled_answer().to_string();
        }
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

    #[test]
    fn steps_stop_at_the_budget_and_say_so() {
        let spend = |max: Option<u64>, partial: bool| {
            let steps = Steps::new(ReadBudget {
                max_steps: max,
                partial,
            });
            let mut done = 0;
            while steps.spend(1) && done < 100 {
                done += 1;
            }
            (done, steps.finish("Find"))
        };
        assert_eq!(spend(None, false), (100, Ok(None)));
        assert_eq!(spend(None, true), (100, Ok(Some(false))));
        assert_eq!(spend(Some(10), true), (10, Ok(Some(true))));
        assert_eq!(
            spend(Some(10), false),
            (
                10,
                Err("Find stopped after 11 steps (the work budget is 10)".into())
            )
        );
    }

    #[test]
    fn steps_notice_the_flag_every_so_often() {
        let flag: CancelFlag = Arc::default();
        scope(Some(flag.clone()), || {
            let steps = Steps::new(ReadBudget::default());
            flag.store(true, Ordering::Relaxed);
            let mut done = 0u64;
            while steps.spend(1) {
                done += 1;
            }
            assert_eq!(done, CHECK_EVERY - 1);
            assert_eq!(steps.finish("Find"), Err(CANCELLED.into()));
        });
    }

    #[test]
    fn a_flag_set_before_the_call_answers_without_running_it() {
        let flag: CancelFlag = Arc::default();
        flag.store(true, Ordering::Relaxed);
        let answer = run_cancellable(Some(flag), || panic!("must not run"));
        assert_eq!(answer, cancelled_answer().to_string());
        // The text `@arqlet/node` answers for a call it did not start (`packages/node/index.js`) is the same bytes.
        assert_eq!(
            answer,
            r#"{"cancelled":true,"error":"cancelled","ok":false}"#
        );
    }

    #[test]
    fn the_budget_is_read_from_the_request() {
        let of = |v: Value| ReadBudget::of(&v, "Find");
        assert_eq!(of(json!({})), Ok(ReadBudget::default()));
        assert_eq!(
            of(json!({"maxSteps": 5, "overBudget": "answer"})),
            Ok(ReadBudget {
                max_steps: Some(5),
                partial: true
            })
        );
        assert!(of(json!({"maxSteps": -1})).is_err());
        assert!(of(json!({"overBudget": "x"})).is_err());
    }
}
