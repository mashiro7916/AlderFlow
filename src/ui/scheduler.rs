//! Profile-wide reservations. Only workers wait here. Neither a database
//! transaction nor a Windows shell call runs with this mutex held.
use super::jobs::Drives;
use std::sync::{Condvar, Mutex};
use std::time::Duration;

#[derive(Default)]
struct Slots {
    files: Option<Drives>,
    analysis: Option<Drives>,
    waiting: Option<Drives>,
}

static SLOTS: Mutex<Slots> = Mutex::new(Slots {
    files: None, analysis: None, waiting: None,
});
static WAKE: Condvar = Condvar::new();

pub(super) enum Lease { Files, Analysis }

impl Drop for Lease {
    fn drop(&mut self) {
        let mut state = SLOTS.lock().unwrap_or_else(|e| e.into_inner());
        match self {
            Self::Files => state.files = None,
            Self::Analysis => state.analysis = None,
        }
        WAKE.notify_all();
    }
}

pub(super) fn files(drives: Drives, cancel: impl Fn() -> bool) -> Option<Lease> {
    reserve(Lease::Files, drives, cancel)
}

pub(super) fn analysis(drives: Drives, cancel: impl Fn() -> bool) -> Option<Lease> {
    reserve(Lease::Analysis, drives, cancel)
}

fn reserve(kind: Lease, drives: Drives, cancel: impl Fn() -> bool) -> Option<Lease> {
    let mut state = SLOTS.lock().unwrap_or_else(|e| e.into_inner());
    // The profile has one serial file worker. Give its next mutation
    // priority over new scans of the same drive to avoid starvation.
    loop {
        if cancel() {
            if matches!(kind, Lease::Files) {
                state.waiting = None;
                WAKE.notify_all();
            }
            return None;
        }
        let independent = |mask: Drives| drives.disjoint(mask);
        match kind {
            Lease::Files if state.files.is_none() && state.analysis.is_none_or(independent) => {
                state.waiting = None;
                state.files = Some(drives);
                return Some(kind);
            }
            Lease::Files => state.waiting = Some(drives),
            Lease::Analysis if state.analysis.is_none()
                && state.waiting.is_none_or(independent)
                && state.files.is_none_or(independent) => {
                state.analysis = Some(drives);
                return Some(kind);
            }
            Lease::Analysis => {}
        }
        state = WAKE.wait_timeout(state, Duration::from_millis(100))
            .unwrap_or_else(|e| e.into_inner()).0;
    }
}
