//! State shared by the file-operation worker, the Shell progress sink and
//! the jobs panel. No Shell/COM object is accessed from the UI thread.
use super::identity::Guards;
use std::{path::Path, sync::{Arc, Condvar, Mutex, MutexGuard}};

#[derive(Default)]
struct State {
    started: bool,
    cooperative: bool,
    cancelled: bool,
    pause_requested: bool,
    sleepers: usize,
    completed: u32,
    total: u32,
}

#[derive(Default)]
pub struct FileProgress {
    state: Mutex<State>,
    wake: Condvar,
    guards: Option<Arc<Guards>>,
}

impl FileProgress {
    pub(crate) fn source_tag_key(&self, path: &Path) -> Option<(u64, [u8; 16], u64)> {
        self.guards.as_ref()?.source_tag_key(path)
    }

    pub(crate) fn guarded(guards: Arc<Guards>) -> Self {
        Self { guards: Some(guards), ..Self::default() }
    }

    pub(crate) fn validate_sources(&self) -> Result<(), String> {
        if self.cancelled() {
            return Err(crate::tr!("已取消排隊的檔案操作。", "待機中のファイル操作をキャンセルしました。", "Queued file operation canceled.").into());
        }
        self.guards.as_ref().map_or(Ok(()), |g| g.check_work())
    }

    pub(super) fn validate_destination(&self) -> Result<(), String> {
        self.guards.as_ref().map_or(Ok(()), |g| g.check_destination())
    }

    pub(crate) fn validate_path(&self, path: &Path) -> Result<(), String> {
        self.guards.as_ref().map_or(Ok(()), |g| g.check_source(path))
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    // Claim a queue entry and test cancellation atomically. A request that
    // lost the race to a non-interruptible operation must not be reported as
    // an effective cancellation.
    pub(crate) fn begin(&self, cooperative: bool) -> bool {
        let mut state = self.lock();
        if state.cancelled || state.started {
            return false;
        }
        state.started = true;
        state.cooperative = cooperative;
        true
    }

    pub(super) fn finish(&self) {
        let mut state = self.lock();
        state.cooperative = false;
        state.pause_requested = false;
        self.wake.notify_all();
    }

    pub fn started(&self) -> bool {
        self.lock().started
    }
    pub fn cancelled(&self) -> bool {
        self.lock().cancelled
    }
    pub fn paused(&self) -> bool {
        self.lock().pause_requested
    }
    pub fn waiting(&self) -> bool {
        self.lock().sleepers != 0
    }
    pub fn can_pause(&self) -> bool {
        let state = self.lock();
        state.cooperative && !state.cancelled
    }
    pub fn toggle_pause(&self) {
        let mut state = self.lock();
        if !state.cooperative || state.cancelled {
            return;
        }
        state.pause_requested = !state.pause_requested;
        if !state.pause_requested {
            self.wake.notify_all();
        }
    }
    pub fn cancel(&self) {
        let mut state = self.lock();
        if state.started && !state.cooperative {
            return;
        }
        state.cancelled = true;
        state.pause_requested = false;
        self.wake.notify_all();
    }

    /// Estimates in Shell work units, not bytes or files. Zero total means
    /// Windows has not given us a usable denominator.
    pub fn progress(&self) -> (u32, u32) {
        let state = self.lock();
        (state.completed, state.total)
    }

    pub(super) fn report(&self, total: u32, completed: u32) {
        if total == 0 {
            return;
        }
        let mut state = self.lock();
        state.total = total;
        state.completed = completed.min(total);
    }

    // The worker or a Shell callback can sleep here. UI actions only hold
    // the mutex briefly and cancel always wakes an outstanding pause.
    pub(super) fn checkpoint(&self) -> bool {
        let mut state = self.lock();
        if state.pause_requested {
            state.sleepers += 1;
            while state.pause_requested && !state.cancelled {
                state = self.wake.wait(state).unwrap_or_else(|e| e.into_inner());
            }
            state.sleepers -= 1;
        }
        !state.cancelled
    }
}

#[cfg(test)]
mod tests {
    use super::FileProgress;
    use std::{
        sync::Arc,
        thread,
        time::{Duration, Instant},
    };

    #[test]
    fn v012_queued_cancel_prevents_start_no_assumed_progress() {
        let p = FileProgress::default();
        assert_eq!(p.progress(), (0, 0));
        p.cancel();
        assert!(!p.begin(true));
        assert!(p.cancelled() && !p.started() && !p.can_pause());
        let p = FileProgress::default();
        assert!(p.begin(false));
        p.cancel();
        p.toggle_pause();
        assert!(!p.paused() && !p.cancelled() && !p.can_pause());
    }

    #[test]
    fn v012_shell_progress_and_cooperative_controls() {
        let p = Arc::new(FileProgress::default());
        assert!(p.begin(true));
        p.report(100, 12);
        p.report(0, 0);
        assert_eq!(p.progress(), (12, 100));
        p.report(150, 68);
        assert_eq!(p.progress(), (68, 150));
        for cancel in [false, true] {
            p.toggle_pause();
            assert!(p.paused() && !p.waiting());
            let worker = p.clone();
            let join = thread::spawn(move || worker.checkpoint());
            let deadline = Instant::now() + Duration::from_secs(3);
            while !p.waiting() && Instant::now() < deadline {
                thread::yield_now();
            }
            let asleep = p.waiting();
            if cancel {
                p.cancel();
            } else {
                p.toggle_pause();
            }
            assert_eq!(join.join().unwrap(), !cancel);
            assert!(asleep && !p.waiting() && !p.paused());
        }
        p.finish();
        assert!(!p.can_pause() && p.cancelled());
    }
}
