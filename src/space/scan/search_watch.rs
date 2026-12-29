//! Incremental metadata for the search view. The durable space catalogue is
//! still owned by the scan/commit path; we never advance its USN checkpoint.
use super::{handle, inspect, ntfs, path_key, recycle, roots_to_scan};
use crate::space::Row;
use async_channel::{Receiver, Sender};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    fs::{self, OpenOptions},
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt},
    path::{Component, Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
        Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT,
            FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_ATTRIBUTES,
            FILE_NOTIFY_CHANGE_CREATION, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME,
            FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE,
            FILE_SHARE_READ, FILE_SHARE_WRITE, GetDriveTypeW, ReadDirectoryChangesW,
        },
        System::{
            IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
            Threading::{CreateEventW, WaitForSingleObject},
        },
    },
    core::PCWSTR,
};

const OVERFLOW: &str = "變更過於頻繁，部分搜尋結果可能過期。請重新掃描。";
const MAX_PENDING: usize = 32_768;

#[derive(Default)]
pub struct Batch {
    pub removed: Vec<PathBuf>,
    pub upsert: Vec<Row>,
    pub warning: Option<String>,
}

pub struct Watch {
    shared: Arc<Shared>,
    output: Sender<Batch>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        self.output.close();
        self.shared.wake.notify_all();
        // No joins on the UI thread. Each worker cancels and reaps its own I/O.
    }
}

struct Shared {
    stop: AtomicBool,
    excluded: HashSet<PathBuf>,
    queue: Mutex<Pending>,
    wake: Condvar,
}

#[derive(Default)]
struct Pending {
    items: HashMap<PathBuf, Change>,
    warning: Option<String>,
}

struct Change {
    removed: Option<PathBuf>,
    current: Option<PathBuf>,
    // Re-enumerate only a newly created/moved subtree, never a directory whose
    // write timestamp was touched by changes to individual children.
    subtree: bool,
}

impl Shared {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    fn warning(&self, message: String) {
        if let Ok(mut q) = self.queue.lock() {
            q.warning = Some(message);
            self.wake.notify_one();
        }
    }

    fn ignored(&self, key: &Path) -> bool {
        key.ancestors()
            .any(|p| recycle(p) || self.excluded.contains(p))
    }

    fn enqueue(&self, changes: Vec<(u32, PathBuf)>) {
        if changes.is_empty() {
            return;
        }
        let Ok(mut q) = self.queue.lock() else {
            return;
        };
        for (action, path) in changes {
            let key = path_key(&path);
            if self.ignored(&key) {
                continue;
            }
            if q.items.len() >= MAX_PENDING && !q.items.contains_key(&key) {
                q.warning = Some(OVERFLOW.into());
                continue;
            }
            let change = q.items.entry(key).or_insert_with(|| Change {
                removed: None,
                current: None,
                subtree: false,
            });
            // FILE_ACTION_REMOVED / FILE_ACTION_RENAMED_OLD_NAME. A case-only
            // rename has the same folded key, so keep both sides of the pair.
            if matches!(action, 2 | 4) {
                change.removed.get_or_insert(path);
                change.current = None;
                change.subtree = false;
            } else {
                change.current = Some(path);
                change.subtree |= matches!(action, 1 | 5);
            }
        }
        if !q.items.is_empty() || q.warning.is_some() {
            self.wake.notify_one();
        }
    }

    fn next(&self) -> Option<Pending> {
        let mut queue = self.queue.lock().ok()?;
        while queue.items.is_empty() && queue.warning.is_none() {
            if self.stopped() {
                return None;
            }
            (queue, _) = self
                .wake
                .wait_timeout(queue, Duration::from_millis(500))
                .ok()?;
        }
        let limit = Instant::now() + Duration::from_millis(400);
        while !self.stopped() && queue.items.len() < 2048 {
            let left = limit.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            let (q, timeout) = self
                .wake
                .wait_timeout(queue, left.min(Duration::from_millis(130)))
                .ok()?;
            queue = q;
            if timeout.timed_out() {
                break;
            }
        }
        (!self.stopped()).then(|| std::mem::take(&mut *queue))
    }
}

pub fn start(roots: Vec<PathBuf>, excluded: Vec<PathBuf>) -> (Watch, Receiver<Batch>) {
    let (output, receiver) = async_channel::bounded(8);
    let excluded = excluded.iter().map(|p| path_key(p)).collect::<HashSet<_>>();
    let roots = roots_to_scan(&roots, &excluded);
    let shared = Arc::new(Shared {
        stop: AtomicBool::new(false),
        excluded,
        queue: Mutex::default(),
        wake: Condvar::new(),
    });
    let guard = Watch {
        shared: shared.clone(),
        output: output.clone(),
    };
    let launch = thread::Builder::new()
        .name("AlderFlow search changes".into())
        .spawn(move || {
            for root in roots {
                if shared.stopped() {
                    return;
                }
                let state = shared.clone();
                let worker = thread::Builder::new()
                    .name("AlderFlow directory events".into())
                    .spawn(move || {
                        if listen(&root, &state).is_err() && !state.stopped() {
                            state.warning(format!(
                                "無法即時更新「{}」，請重新掃描以取得最新結果。",
                                root.display()
                            ));
                        }
                    });
                if worker.is_err() {
                    shared.warning("無法啟動部分搜尋位置的即時更新。".into());
                }
            }
            while let Some(pending) = shared.next() {
                if !publish(pending, &shared, &output) {
                    break;
                }
            }
            shared.stop.store(true, Ordering::Release);
        });
    if launch.is_err() {
        let _ = guard.output.try_send(Batch {
            warning: Some("無法啟動搜尋即時更新，請手動重新掃描。".into()),
            ..Default::default()
        });
    }
    (guard, receiver)
}

// Inspect each ancestor with OPEN_REPARSE_POINT first. Opening only the final
// component this way would still allow a replacement junction in a parent.
fn safe_directory(path: &Path, checked: &mut HashSet<PathBuf>) -> bool {
    let mut missing = Vec::new();
    for dir in path.ancestors() {
        if checked.contains(dir) {
            break;
        }
        missing.push(dir);
    }
    for dir in missing.into_iter().rev() {
        match inspect(dir.to_owned()) {
            Ok(Some(r)) if r.dir && !r.online => {
                checked.insert(dir.to_owned());
            }
            _ => return false,
        }
    }
    true
}

struct Event(HANDLE);
impl Drop for Event {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn listen(root: &Path, shared: &Shared) -> Result<(), ()> {
    let disk = ntfs::drive(root).ok_or(())?;
    let letter = [u16::from(disk), 58, 92, 0];
    if !matches!(unsafe { GetDriveTypeW(PCWSTR(letter.as_ptr())) }, 2 | 3)
        || !safe_directory(root, &mut HashSet::new())
    {
        return Err(());
    }
    let dir = OpenOptions::new()
        .access_mode(FILE_LIST_DIRECTORY.0)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0)
        .custom_flags(
            FILE_FLAG_BACKUP_SEMANTICS.0
                | FILE_FLAG_OPEN_REPARSE_POINT.0
                | FILE_FLAG_OPEN_NO_RECALL.0
                | FILE_FLAG_OVERLAPPED.0,
        )
        .open(root)
        .map_err(|_| ())?;
    let event = Event(unsafe { CreateEventW(None, true, false, PCWSTR::null()) }.map_err(|_| ())?);
    let flags = FILE_NOTIFY_CHANGE_FILE_NAME
        | FILE_NOTIFY_CHANGE_DIR_NAME
        | FILE_NOTIFY_CHANGE_LAST_WRITE
        | FILE_NOTIFY_CHANGE_SIZE
        | FILE_NOTIFY_CHANGE_ATTRIBUTES
        | FILE_NOTIFY_CHANGE_CREATION;
    // FILE_NOTIFY_INFORMATION must be DWORD aligned. Keep the buffers alive
    // and at stable addresses until GetOverlappedResult confirms completion.
    let mut buffer = vec![0u32; 16 * 1024];
    while !shared.stopped() {
        let mut ov = OVERLAPPED {
            hEvent: event.0,
            ..Default::default()
        };
        let mut count = 0u32;
        unsafe {
            ReadDirectoryChangesW(
                handle(&dir),
                buffer.as_mut_ptr().cast(),
                (buffer.len() * 4) as u32,
                true,
                flags,
                None,
                Some(&mut ov),
                None,
            )
            .map_err(|_| ())?;
            loop {
                let waited = WaitForSingleObject(event.0, 150);
                if waited == WAIT_OBJECT_0 {
                    break;
                }
                if waited == WAIT_TIMEOUT && !shared.stopped() {
                    continue;
                }
                let _ = CancelIoEx(handle(&dir), Some(&ov));
                let _ = GetOverlappedResult(handle(&dir), &ov, &mut count, true);
                return Err(());
            }
            if let Err(err) = GetOverlappedResult(handle(&dir), &ov, &mut count, true) {
                if err.code() == windows::core::HRESULT::from_win32(1022) {
                    shared.warning(OVERFLOW.into());
                    continue;
                }
                return Err(());
            }
        }
        let bytes =
            unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), buffer.len() * 4) };
        let changes = bytes
            .get(..count as usize)
            .and_then(|data| decode(root, data));
        if let Some(changes) = changes {
            shared.enqueue(changes);
        } else {
            shared.warning(OVERFLOW.into());
        }
    }
    Ok(())
}

fn decode(root: &Path, mut data: &[u8]) -> Option<Vec<(u32, PathBuf)>> {
    let mut out = Vec::new();
    loop {
        let word = |n: usize| Some(u32::from_le_bytes(data.get(n..n + 4)?.try_into().ok()?));
        let next = word(0)? as usize;
        let action = word(4)?;
        let size = word(8)? as usize;
        if !(1..=5).contains(&action) || size == 0 || size % 2 != 0 {
            return None;
        }
        let end = 12usize.checked_add(size)?;
        let units = data
            .get(12..end)?
            .chunks_exact(2)
            .map(|p| u16::from_le_bytes([p[0], p[1]]))
            .collect::<Vec<_>>();
        if units.contains(&0) || units.contains(&58) {
            return None;
        }
        let local = PathBuf::from(OsString::from_wide(&units));
        if !local
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
        {
            return None;
        }
        out.push((action, root.join(local)));
        if next == 0 {
            return Some(out);
        }
        if next < end || next % 4 != 0 {
            return None;
        }
        data = data.get(next..)?;
    }
}

fn publish(pending: Pending, shared: &Shared, output: &Sender<Batch>) -> bool {
    let mut batch = Batch {
        warning: pending.warning,
        ..Default::default()
    };
    let mut jobs = Vec::new();
    for change in pending.items.into_values() {
        if let Some(path) = change.removed {
            batch.removed.push(path);
        }
        if let Some(path) = change.current {
            jobs.push((path, change.subtree));
        }
    }
    // Process ancestors first. An added directory already accounts for its
    // descendants, even when Windows also reported them individually.
    jobs.sort_unstable_by_key(|(path, _)| path.as_os_str().len());
    let mut checked = HashSet::new();
    let mut covered = HashSet::new();
    let mut stack = Vec::new();
    for (path, subtree) in jobs {
        if shared.stopped() {
            return false;
        }
        let key = path_key(&path);
        if key.ancestors().skip(1).any(|a| covered.contains(a)) {
            continue;
        }
        let Some(parent) = path.parent() else {
            continue;
        };
        if !safe_directory(parent, &mut checked) {
            continue;
        }
        stack.push(path);
        while let Some(entry) = stack.pop() {
            if shared.stopped() {
                return false;
            }
            let row = match inspect(entry.clone()) {
                Ok(Some(row)) => row,
                Ok(None) => {
                    batch.removed.push(entry);
                    continue;
                }
                Err(_) => continue,
            };
            if row.dir && !row.online && subtree {
                if let Ok(children) = fs::read_dir(&entry) {
                    if path_key(&entry) == key {
                        covered.insert(key.clone());
                    }
                    for child in children.flatten() {
                        if shared.stopped() {
                            return false;
                        }
                        let next = child.path();
                        if !recycle(&next) && !shared.excluded.contains(&path_key(&next)) {
                            stack.push(next);
                        }
                    }
                }
            }
            batch.upsert.push(row);
            if batch.upsert.len() >= 2048
                && output.send_blocking(std::mem::take(&mut batch)).is_err()
            {
                return false;
            }
        }
    }
    if batch.upsert.is_empty() && batch.removed.is_empty() && batch.warning.is_none() {
        return true;
    }
    output.send_blocking(batch).is_ok()
}
