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

/// Start before updating, validating paths or looking for another instance.
/// Only file-location invocations get a startup trace. Never log raw arguments.
pub(crate) fn process_entry() -> Option<Trace> {
    let entry = Instant::now();
    let arg = std::env::args_os().nth(1)?;
    let kind = match arg.to_str() {
        Some("--open") => "folder",
        Some("--select") => "file",
        Some("--shortcut") => "shortcut",
        Some(verb) if verb.starts_with("--") => return None,
        _ => "path",
    };
    // A packaged launcher passes timings only to its immediate child. Older
    // launchers and standalone builds still have the OS process creation time.
    let launcher = std::env::var_os("ALDERFLOW_LAUNCH_TIMING_V1");
    if launcher.is_some() {
        // This Windows-only entry point runs before any application threads.
        unsafe { std::env::remove_var("ALDERFLOW_LAUNCH_TIMING_V1") };
    }
    let trace = Trace {
        route: "startup",
        id: NEXT.fetch_add(1, Ordering::Relaxed),
        start: entry,
    };
    let created = process_creation().unwrap_or_else(|| "unavailable".into());
    trace.note("process_entry", format!("kind={kind} created_local={created}"));
    let parsed = launcher.and_then(|raw| {
        let mut fields = raw.to_str()?.split(':');
        let pid = fields.next()?.parse::<u32>().ok()?;
        let started = fields.next()?.parse::<u64>().ok()?;
        let ready = fields.next()?.parse::<u64>().ok()?;
        let spawn = fields.next()?.parse::<u64>().ok()?;
        (fields.next().is_none() && ready <= spawn).then_some((pid, started, ready, spawn))
    });
    if let Some((pid, started, ready, spawn)) = parsed {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default().as_millis() as u64;
        let total = now.saturating_sub(started).saturating_sub(entry.elapsed().as_millis() as u64);
        trace.note("launcher", format!(
            "available=true pid={pid} entry_unix_ms={started} runtime_ready_ms={ready} spawn_ms={spawn} to_main_ms={total}"
        ));
    } else {
        trace.note("launcher", "available=false".into());
    }
    Some(trace)
}

fn process_creation() -> Option<String> {
    use windows::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        Storage::FileSystem::FileTimeToLocalFileTime,
        System::{Threading::{GetCurrentProcess, GetProcessTimes}, Time::FileTimeToSystemTime},
    };
    let mut created = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let mut local = FILETIME::default();
    let mut t = SYSTEMTIME::default();
    unsafe {
        GetProcessTimes(GetCurrentProcess(), &mut created, &mut exit, &mut kernel, &mut user).ok()?;
        FileTimeToLocalFileTime(&created, &mut local).ok()?;
        FileTimeToSystemTime(&local, &mut t).ok()?;
    }
    Some(format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds,
    ))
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
