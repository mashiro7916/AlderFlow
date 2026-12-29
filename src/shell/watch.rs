//! Two independent directory notification workers. No filesystem calls run on the UI thread.
use std::{
    collections::hash_map::DefaultHasher,
    fs::{self, ReadDir},
    hash::{Hash, Hasher},
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::PathBuf,
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

use async_channel::{Sender, TrySendError};
use windows::{
    Win32::{
        Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
        Storage::FileSystem::{
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_NOTIFY_CHANGE_ATTRIBUTES,
            FILE_NOTIFY_CHANGE_CREATION, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME,
            FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FindCloseChangeNotification,
            FindFirstChangeNotificationW, FindNextChangeNotification,
        },
        System::Threading::WaitForSingleObject,
    },
    core::PCWSTR,
};

const COALESCE: Duration = Duration::from_millis(200);
const CONTROL_POLL_MS: u32 = 100;
const RETRY_NATIVE: Duration = Duration::from_secs(30);

pub struct Watcher {
    panes: [Pane; 2],
}

#[derive(Clone, PartialEq)]
struct Target {
    id: u64,
    path: PathBuf,
    recursive: bool,
}

struct Pane {
    selected: Option<Target>,
    control: mpsc::Sender<Command>,
}

enum Command {
    Watch(Target),
    Clear,
    Stop,
}

impl Watcher {
    pub fn new() -> (Self, async_channel::Receiver<u64>) {
        let (events, receiver) = async_channel::bounded(8);
        let panes = std::array::from_fn(|_| {
            let (control, commands) = mpsc::channel();
            let events = events.clone();
            // Closing the last control sender stops the worker. Never join a
            // worker synchronously: a network provider may still be opening.
            thread::spawn(move || worker(commands, events));
            Pane {
                selected: None,
                control,
            }
        });
        (Self { panes }, receiver)
    }

    pub fn set(&mut self, pane: usize, id: u64, path: PathBuf, recursive: bool) {
        let Some(slot) = self.panes.get_mut(pane) else {
            return;
        };
        let target = Target {
            id,
            path,
            recursive,
        };
        if slot.selected.as_ref() == Some(&target) {
            return;
        }
        let _ = slot.control.send(Command::Watch(target.clone()));
        slot.selected = Some(target);
    }

    pub fn clear(&mut self, pane: usize) {
        let Some(slot) = self.panes.get_mut(pane) else {
            return;
        };
        if slot.selected.take().is_some() {
            let _ = slot.control.send(Command::Clear);
        }
    }
}

fn worker(commands: Receiver<Command>, events: Sender<u64>) {
    let mut command = Command::Clear;
    loop {
        // Skip intermediate destinations when the user navigates rapidly.
        while let Ok(latest) = commands.try_recv() {
            command = latest;
        }
        command = match command {
            Command::Stop => return,
            Command::Clear => commands.recv().unwrap_or(Command::Stop),
            Command::Watch(target) => monitor(&target, &commands, &events),
        };
    }
}

fn interrupt(commands: &Receiver<Command>, timeout: Duration) -> Option<Command> {
    match commands.recv_timeout(timeout) {
        Ok(command) => Some(command),
        Err(RecvTimeoutError::Disconnected) => Some(Command::Stop),
        Err(RecvTimeoutError::Timeout) => None,
    }
}

struct Notification(HANDLE);

impl Notification {
    fn open(target: &Target) -> Option<Self> {
        let mut name: Vec<u16> = target.path.as_os_str().encode_wide().collect();
        if name.is_empty() || name.contains(&0) {
            return None;
        }
        name.push(0);
        let filter = FILE_NOTIFY_CHANGE_FILE_NAME
            | FILE_NOTIFY_CHANGE_DIR_NAME
            | FILE_NOTIFY_CHANGE_SIZE
            | FILE_NOTIFY_CHANGE_LAST_WRITE
            | FILE_NOTIFY_CHANGE_CREATION
            | FILE_NOTIFY_CHANGE_ATTRIBUTES;
        unsafe { FindFirstChangeNotificationW(PCWSTR(name.as_ptr()), target.recursive, filter) }
            .ok()
            .map(Self)
    }
}

impl Drop for Notification {
    fn drop(&mut self) {
        unsafe {
            let _ = FindCloseChangeNotification(self.0);
        }
    }
}

fn monitor(target: &Target, commands: &Receiver<Command>, events: &Sender<u64>) -> Command {
    let mut native = Notification::open(target);
    let mut retry_at = Instant::now() + RETRY_NATIVE;
    let mut poll = MetadataPoll::default();
    if native.is_none() {
        poll.step(target);
    }
    loop {
        if let Some(command) = interrupt(commands, Duration::ZERO) {
            return command;
        }
        if events.is_closed() {
            return Command::Stop;
        }
        if let Some(handle) = native.as_ref() {
            let status = unsafe { WaitForSingleObject(handle.0, CONTROL_POLL_MS) };
            if status == WAIT_TIMEOUT {
                continue;
            }
            // Hold the signal for one fixed window instead of extending a
            // deadline on every write. Re-arm before publishing the refresh.
            if let Some(command) = interrupt(commands, COALESCE) {
                return command;
            }
            if status != WAIT_OBJECT_0 || unsafe { FindNextChangeNotification(handle.0) }.is_err() {
                native = None;
                retry_at = Instant::now() + RETRY_NATIVE;
                poll = MetadataPoll::default();
                poll.step(target);
            }
        } else {
            let delay = if poll.stack.is_empty() {
                Duration::from_secs(4)
            } else {
                Duration::from_millis(500)
            };
            if let Some(command) = interrupt(commands, delay) {
                return command;
            }
            if Instant::now() >= retry_at {
                native = Notification::open(target);
                retry_at = Instant::now() + RETRY_NATIVE;
                if native.is_some() {
                    // Close fallback enumerators and refresh once across the handoff.
                    poll = MetadataPoll::default();
                }
            }
            if native.is_none() && !poll.step(target) {
                continue;
            }
        }

        // Backpressure is bounded, and switching panes always takes priority.
        loop {
            if let Some(command) = interrupt(commands, Duration::ZERO) {
                return command;
            }
            match events.try_send(target.id) {
                Ok(()) => break,
                Err(TrySendError::Closed(_)) => return Command::Stop,
                Err(TrySendError::Full(_)) => {
                    if let Some(command) = interrupt(commands, COALESCE) {
                        return command;
                    }
                }
            }
        }
    }
}

// Providers without change notifications get a time-sliced metadata walk.
// Win32 directory entries already carry the attributes, file size and times.
// No file contents are opened, and directory links are never followed.
#[derive(Default)]
struct MetadataPoll {
    stack: Vec<ReadDir>,
    state: DefaultHasher,
    previous: Option<u64>,
}

impl MetadataPoll {
    fn step(&mut self, target: &Target) -> bool {
        if self.stack.is_empty() {
            self.state = DefaultHasher::new();
            match fs::read_dir(&target.path) {
                Ok(entries) => self.stack.push(entries),
                Err(error) => {
                    error.raw_os_error().hash(&mut self.state);
                    return self.complete();
                }
            }
        }
        let start = Instant::now();
        for _ in 0..512 {
            let entry = match self.stack.last_mut().and_then(Iterator::next) {
                Some(Ok(entry)) => entry,
                Some(Err(error)) => {
                    error.raw_os_error().hash(&mut self.state);
                    break;
                }
                None => {
                    self.stack.pop();
                    if self.stack.is_empty() {
                        return self.complete();
                    }
                    continue;
                }
            };
            entry.path().hash(&mut self.state);
            if let Ok(meta) = entry.metadata() {
                meta.file_attributes().hash(&mut self.state);
                meta.file_size().hash(&mut self.state);
                meta.last_write_time().hash(&mut self.state);
                meta.creation_time().hash(&mut self.state);
                if target.recursive
                    && meta.is_dir()
                    && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
                {
                    if let Ok(children) = fs::read_dir(entry.path()) {
                        self.stack.push(children);
                    }
                }
            }
            if start.elapsed() >= Duration::from_millis(20) {
                break;
            }
        }
        false
    }

    fn complete(&mut self) -> bool {
        let current = self.state.finish();
        self.previous
            .replace(current)
            .is_some_and(|old| old != current)
    }
}
