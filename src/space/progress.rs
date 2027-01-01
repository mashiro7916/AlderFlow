//! Cancellation, pause state and progress shared between indexing and comparison workers.
use std::{
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
#[derive(Default)]
pub struct Control {
    // Serialize accepting a cancellation with the final check immediately
    // before COMMIT. Do not hold this mutex during SQLite calls or pauses.
    sealed: Mutex<bool>,
    pub warnings: Mutex<Vec<String>>,
    pub(crate) stale: Mutex<std::collections::HashSet<PathBuf>>,
    pub paused: AtomicBool,
    comparing: AtomicBool,
    pub events: Mutex<Vec<crate::media_compare::Delta>>,
    pairs: AtomicU64,
    cumulative: AtomicU64,
    timing: Mutex<StageTiming>,
    pub cache_hits: AtomicU64,
    pub cache_failed: AtomicBool,
    pub gpu_count: AtomicU64,
    pub cpu_count: AtomicU64,
    pub cancelled: AtomicBool,
    pub skipped: AtomicU64,
    pub status: Mutex<(String, u64, u64, PathBuf, Option<IndexStep>)>,
    #[cfg(test)]
    pub index_trace: Mutex<Vec<(String, u64, u64, Option<IndexStep>)>>,
}
#[derive(Clone, Copy)]
pub enum IndexStep {
    Rows(usize),
    Finalizing,
}

#[derive(Default)]
struct StageTiming {
    total: u64,
    done: u64,
    start: Option<std::time::Instant>,
    pause: Option<std::time::Instant>,
}
impl Control {
    pub fn begin_compare(&self) {
        self.cumulative.store(0, Ordering::Relaxed);
        self.comparing.store(true, Ordering::Relaxed);
    }
    pub fn is_comparing(&self) -> bool {
        self.comparing.load(Ordering::Relaxed)
    }
    pub fn paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }
    pub fn can_interrupt(&self) -> bool {
        !*self.sealed.lock().unwrap() && !self.cancelled.load(Ordering::Relaxed)
    }
    pub fn seal(&self) -> Result<(), String> {
        loop {
            self.check()?;
            let mut sealed = self.sealed.lock().unwrap();
            if self.cancelled.load(Ordering::Relaxed) || self.paused() {
                continue;
            }
            *sealed = true;
            return Ok(());
        }
    }
    pub fn toggle_pause(&self) {
        let sealed = self.sealed.lock().unwrap();
        if *sealed || self.cancelled.load(Ordering::Relaxed) {
            return;
        }
        let mut t = self.timing.lock().unwrap();
        if self.paused.fetch_xor(true, Ordering::Relaxed) {
            if let Some(at) = t.pause.take() {
                if let Some(start) = t.start.as_mut() {
                    *start += at.elapsed();
                }
            }
        } else {
            t.pause = Some(std::time::Instant::now());
        }
    }
    pub fn phase(&self, name: &str, total: usize) {
        self.stage(name);
        let now = std::time::Instant::now();
        *self.timing.lock().unwrap() = StageTiming {
            total: total as u64,
            done: 0,
            start: Some(now),
            pause: self.paused().then_some(now),
        };
    }
    pub fn advance(&self, path: &Path) {
        let mut t = self.timing.lock().unwrap();
        t.done += 1;
        self.cumulative.fetch_add(1, Ordering::Relaxed);
        let done = t.done;
        drop(t);
        self.progress(done, 0, path);
    }
    pub fn fraction(&self) -> Option<f32> {
        let t = self.timing.lock().unwrap();
        (t.total > 0).then(|| t.done.min(t.total) as f32 / t.total as f32)
    }
    pub fn summary(&self) -> String {
        let t = self.timing.lock().unwrap();
        let mut parts = Vec::new();
        let cumulative = self.cumulative.load(Ordering::Relaxed);
        if cumulative > 0 {
            parts.push(format!("累計處理 {cumulative} 項次"));
        }
        if let Some(start) = t.start.filter(|_| t.total > 0) {
            let secs = t
                .pause
                .unwrap_or_else(std::time::Instant::now)
                .saturating_duration_since(start)
                .as_secs_f64();
            parts.push(format!("本階段 {}/{}", t.done, t.total));
            if t.done > 0 && secs >= 0.5 && t.done < t.total {
                let rate = t.done as f64 / secs;
                let left = ((t.total - t.done) as f64 / rate).ceil() as u64;
                let eta = if left >= 60 {
                    format!("{}分{}秒", left / 60, left % 60)
                } else {
                    format!("{left}秒")
                };
                parts.push(format!("{rate:.2} 項/秒 · 本階段約剩 {eta}"));
            }
        }
        let counts = [
            ("快取", &self.cache_hits),
            ("GPU", &self.gpu_count),
            ("CPU", &self.cpu_count),
        ];
        for (name, counter) in counts {
            let n = counter.load(Ordering::Relaxed);
            if n > 0 {
                parts.push(format!("{name} {n}"));
            }
        }
        if self.cache_failed.load(Ordering::Relaxed) {
            parts.push("部分快取無法使用".into());
        }
        parts.join(" · ")
    }
    pub fn emit(&self, event: crate::media_compare::Delta) {
        self.events.lock().unwrap().push(event);
    }
    pub fn matched(&self, pair: crate::media_compare::Pair) -> Result<(), String> {
        if self.pairs.fetch_add(1, Ordering::Relaxed) >= 250_000 {
            return Err("已達 25 萬筆配對上限，僅保留部分結果，請縮小範圍或調高門檻。".into());
        }
        self.emit(crate::media_compare::Delta::Match(pair));
        Ok(())
    }
    pub fn issue(&self, i: usize, reason: String) {
        self.emit(crate::media_compare::Delta::Issue(i, reason));
        self.skip();
    }
    pub fn check(&self) -> Result<(), String> {
        loop {
            if self.cancelled.load(Ordering::Relaxed) {
                return Err(crate::tr!("工作已取消", "タスクをキャンセルしました。", "Task canceled.").into());
            }
            if !self.paused.load(Ordering::Relaxed) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(85))
        }
    }
    pub fn stage(&self, s: &str) {
        if self.is_comparing() {
            *self.timing.lock().unwrap() = StageTiming::default();
        }
        if let Ok(mut status) = self.status.lock() {
            *status = (s.to_owned(), 0, 0, PathBuf::new(), None)
        }
    }
    // The scan's logical byte total is independent of SQLite row progress.
    // Publish the phase and counters together, including during commit and snapshot work.
    pub fn index_step(&self, label: &str, total: usize, step: IndexStep, path: Option<&Path>) {
        if let Ok(mut status) = self.status.lock() {
            status.0.clear();
            status.0.push_str(label);
            status.1 = total as u64;
            status.3.clear();
            if let Some(path) = path {
                status.3.push(path);
            }
            status.4 = Some(step);
            #[cfg(test)]
            self.index_trace
                .lock()
                .unwrap()
                .push((status.0.clone(), status.1, status.2, status.4));
        }
    }
    pub fn progress(&self, n: u64, bytes: u64, path: &Path) {
        if let Ok(mut status) = self.status.lock() {
            status.1 = n;
            status.2 = bytes;
            status.3 = path.to_owned()
        }
    }
    pub fn skip(&self) {
        self.skipped.fetch_add(1, Ordering::Relaxed);
    }
    pub fn cancel(&self) {
        let sealed = self.sealed.lock().unwrap();
        if !*sealed {
            self.cancelled.store(true, Ordering::Relaxed);
        }
    }
}
