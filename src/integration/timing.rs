//! Local timings for Windows file-location requests. The first observable
//! event is in AlderFlow, not the user's click in another process.
//! Keep paths, filenames, window handles and free-form error text out of this log.
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::Path,
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, SyncSender},
    },
    time::{Duration, Instant},
};
use windows::Win32::System::SystemInformation::GetLocalTime;

const LIMIT: u64 = 1024 * 1024;
static NEXT: AtomicU64 = AtomicU64::new(1);
static WRITER: OnceLock<Option<SyncSender<Message>>> = OnceLock::new();

#[derive(Clone, Copy, Debug)]
pub(crate) struct Trace {
    route: &'static str,
    id: u64,
    start: Instant,
}

impl Trace {
    pub(crate) fn start(route: &'static str) -> Self {
        let trace = Self {
            route,
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            start: Instant::now(),
        };
        trace.mark("start");
        trace
    }

    pub(crate) fn mark(self, stage: &'static str) {
        self.note(stage, String::new());
    }

    pub(crate) fn note(self, stage: &'static str, detail: String) {
        // Capture both clocks before queuing. Disk latency cannot inflate the
        // timestamps, and changing the system clock cannot skew elapsed_ms.
        let elapsed = self.start.elapsed().as_secs_f64() * 1000.0;
        let now = unsafe { GetLocalTime() };
        let Some(tx) = WRITER.get_or_init(start_writer) else { return };
        let line = format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03} id={}-{} route={} elapsed_ms={:.3} stage={}{}{}\r\n",
            now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond,
            now.wMilliseconds, std::process::id(), self.id, self.route, elapsed, stage,
            if detail.is_empty() { "" } else { " " }, detail,
        );
        // A slow or unwritable log must never block the Shell or UI thread.
        let _ = tx.try_send(Message::Line(line));
    }
}

pub(super) fn settings(options: &super::Options) {
    if options.folders || options.drives || options.redirect {
        Trace::start("config").note("settings", format!(
            "folders={} drives={} redirect={} select={}",
            options.folders, options.drives, options.redirect, options.select,
        ));
    }
}

enum Message {
    Line(String),
    Finish(SyncSender<()>),
}

fn start_writer() -> Option<SyncSender<Message>> {
    let (tx, rx) = mpsc::sync_channel(1024);
    std::thread::Builder::new()
        .name("AlderFlow shell timing".into())
        .spawn(move || {
            let Some(root) = crate::storage::data_dir() else { return };
            let dir = root.join("Logs");
            let path = dir.join("shell-timing.log");
            for message in rx {
                match message {
                    Message::Line(line) => {
                        let _ = append(&path, &line);
                    }
                    Message::Finish(done) => {
                        let _ = done.send(());
                        break;
                    }
                }
            }
        })
        .ok()?;
    Some(tx)
}

fn append(path: &Path, line: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    // One current and one previous file, both readable while the app runs.
    if fs::metadata(path).is_ok_and(|m| m.len() + line.len() as u64 > LIMIT) {
        fs::rename(path, path.with_extension("previous.log"))?;
    }
    OpenOptions::new().create(true).append(true).open(path)?.write_all(line.as_bytes())
}

pub(super) fn shutdown() {
    if let Some(Some(tx)) = WRITER.get() {
        let (done, wait) = mpsc::sync_channel(1);
        if tx.try_send(Message::Finish(done)).is_ok() {
            let _ = wait.recv_timeout(Duration::from_millis(100));
        }
    }
}
