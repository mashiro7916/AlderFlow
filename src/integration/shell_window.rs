//! Publish the active filesystem view to Windows Shell. All ShellWindows RPCs
//! run off the GPUI thread. COM callbacks only enqueue paths for the owning view.
mod com;

use super::{Event, Options, host};
use std::{
    collections::HashMap,
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::{E_FAIL, E_INVALIDARG, HWND},
        System::{
            Com::{CLSCTX_LOCAL_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
                CoTaskMemFree, CoUninitialize, IDispatch},
            Variant::{InitVariantFromBuffer, VARIANT},
        },
        UI::{
            Shell::{
                Common::ITEMIDLIST, ILCombine, ILFindLastID, ILFree, ILGetSize, ILIsParent,
                IShellWindows, SHGetDesktopFolder, SHGetNameFromIDList, SHParseDisplayName, SIGDN_FILESYSPATH,
                SVSI_ENSUREVISIBLE, SVSI_FOCUSED, SVSI_SELECT, SWC_BROWSER, SWC_EXPLORER,
                SWFO_NEEDDISPATCH, ShellWindows,
            },
            WindowsAndMessaging::GetWindowThreadProcessId,
        },
    },
    core::{HSTRING, Result},
};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static WORKER: OnceLock<Option<mpsc::Sender<Change>>> = OnceLock::new();

pub(crate) fn same_folder(a: &Path, b: &Path) -> bool {
    a == b
        || a.components()
            .map(|p| p.as_os_str())
            .zip(b.components().map(|p| p.as_os_str()))
            .all(|(x, y)| x.eq_ignore_ascii_case(y))
            && a.components().count() == b.components().count()
}

struct Target {
    id: u64,
    window: isize,
    folder: PathBuf,
    pidl: OnceLock<Box<[u8]>>,
    live: AtomicBool,
}

impl Target {
    fn hwnd(&self) -> HWND {
        HWND(self.window as _)
    }

    fn folder(&self) -> &Path {
        &self.folder
    }

    fn live(&self) -> bool {
        self.live.load(Ordering::Acquire)
    }

    fn select(&self, child: *const ITEMIDLIST, flags: u32) -> Result<()> {
        // Windows can clear the previous selection before sending the real item.
        let mask = (SVSI_SELECT.0 | SVSI_FOCUSED.0 | SVSI_ENSUREVISIBLE.0) as u32;
        if !self.live() {
            return Err(E_FAIL.into());
        }
        if flags & mask == 0 {
            return Ok(());
        }
        if child.is_null() {
            return Err(E_INVALIDARG.into());
        }
        let folder = self.pidl.get().ok_or(E_FAIL)?.as_ptr().cast::<ITEMIDLIST>();
        let path = unsafe {
            // IShellView normally gets one relative child. Only accept an
            // absolute PIDL when it names a direct child of this exact view.
            let last = ILFindLastID(child);
            if last.is_null()
                || (last.cast_const() != child && !ILIsParent(folder, child, true).as_bool())
            {
                return Err(E_INVALIDARG.into());
            }
            let full = ILCombine(Some(folder), Some(last));
            if full.is_null() {
                return Err(E_FAIL.into());
            }
            let name = SHGetNameFromIDList(full, SIGDN_FILESYSPATH);
            ILFree(Some(full));
            let name = name?;
            let path = PathBuf::from(OsString::from_wide(name.as_wide()));
            CoTaskMemFree(Some(name.0.cast()));
            path
        };
        let Some(parent) = path.parent() else {
            return Err(E_INVALIDARG.into());
        };
        if !same_folder(parent, &self.folder) {
            return Err(E_INVALIDARG.into());
        }
        if !self.live() || !host::send(Event::ShellSelect(self.id, path)) {
            return Err(E_FAIL.into());
        }
        Ok(())
    }
}

/// Each HWND publishes only its active folder. Revoking a registration is
/// asynchronous, so invalidate its identity synchronously on every transition.
pub(crate) struct Binding {
    window: isize,
    folders: bool,
    drives: bool,
    current: Option<Arc<Target>>,
}

impl Binding {
    pub(crate) fn new(window: isize) -> Self {
        Self { window, folders: false, drives: false, current: None }
    }

    pub(crate) fn configure(&mut self, options: &Options) {
        self.withdraw();
        let enabled = self.window != 0 && !crate::storage::portable();
        self.folders = enabled && (options.redirect || options.folders);
        self.drives = enabled && (options.redirect || options.drives);
    }

    pub(crate) fn matches(&self, id: u64) -> bool {
        self.current.as_ref().is_some_and(|t| t.id == id && t.live())
    }

    pub(crate) fn publish(&mut self, folder: Option<&Path>) {
        let Some(path) = folder.filter(|p| {
            p.is_absolute() && if p.parent().is_some() { self.folders } else { self.drives }
        }) else {
            self.withdraw();
            return;
        };
        if let Some(old) = &self.current {
            if old.folder == path {
                return;
            }
            old.live.store(false, Ordering::Release);
        }
        let Some(tx) = WORKER.get_or_init(start_worker) else {
            return;
        };
        let target = Arc::new(Target {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            window: self.window,
            folder: path.to_owned(),
            pidl: OnceLock::new(),
            live: AtomicBool::new(true),
        });
        self.current = Some(target.clone());
        let _ = tx.send(Change::Publish(target));
    }

    // A default folder verb can be the first half of a Shell selection.
    // Even when the tab is already active, that caller may be waiting for a
    // new WindowRegistered notification. A cached path alone cannot satisfy it.
    pub(crate) fn external_open(&mut self, folder: &Path) {
        if self.current.as_ref().is_some_and(|old| same_folder(&old.folder, folder)) {
            self.withdraw();
        }
    }

    fn withdraw(&mut self) {
        if let Some(target) = self.current.take() {
            target.live.store(false, Ordering::Release);
            if let Some(Some(tx)) = WORKER.get() {
                let _ = tx.send(Change::Withdraw(target.window, target.id));
            }
        }
    }
}

impl Drop for Binding {
    fn drop(&mut self) {
        self.withdraw();
    }
}

struct Registration {
    id: u64,
    windows: IShellWindows,
    cookie: Option<i32>,
    // Keep the implementation alive through Revoke.
    _dispatch: IDispatch,
}

// Match the desktop folder parsing used by Windows "show in folder" callers.
// Keep the ordinary display-name parser as a fallback for special paths.
fn folder_location(folder: &Path) -> Result<(Box<[u8]>, VARIANT)> {
    unsafe {
        let mut pidl = std::ptr::null_mut();
        let directory = folder.join("");
        let desktop = SHGetDesktopFolder().and_then(|desktop| {
            desktop.ParseDisplayName(
                HWND::default(), None, &HSTRING::from(directory.as_os_str()),
                None, &mut pidl, std::ptr::null_mut(),
            )
        });
        if desktop.is_err() || pidl.is_null() {
            if !pidl.is_null() {
                CoTaskMemFree(Some(pidl.cast()));
                pidl = std::ptr::null_mut();
            }
            SHParseDisplayName(&HSTRING::from(folder.as_os_str()), None, &mut pidl, 0, None)?;
        }
        if pidl.is_null() {
            return Err(E_FAIL.into());
        }
        let size = ILGetSize(Some(pidl));
        let bytes = Box::<[u8]>::from(std::slice::from_raw_parts(pidl.cast::<u8>(), size as usize));
        CoTaskMemFree(Some(pidl.cast()));
        let location = InitVariantFromBuffer(bytes.as_ptr().cast(), size)?;
        Ok((bytes, location))
    }
}

impl Registration {
    fn open(target: &Arc<Target>) -> Result<Self> {
        unsafe {
            let mut process = 0;
            let tid = GetWindowThreadProcessId(target.hwnd(), Some(&mut process));
            if tid == 0 || process != std::process::id() || !target.live() {
                return Err(E_FAIL.into());
            }
            let (bytes, location) = folder_location(&target.folder)?;
            let _ = target.pidl.set(bytes);
            if !target.live() {
                return Err(E_FAIL.into());
            }
            let mut registration = Self {
                id: target.id,
                windows: CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?,
                cookie: None,
                _dispatch: com::dispatch(target.clone()),
            };
            let shell = &registration.windows;
            let root = VARIANT::default();
            // FindWindowSW looks for SWC_BROWSER when selecting a file.
            // RegisterPending attaches the folder *before* the notification.
            // Never advertise an unpaired registration, or leave a pending
            // cookie behind for Windows to wait on.
            for class in [SWC_BROWSER, SWC_EXPLORER] {
                if !target.live() {
                    return Err(E_FAIL.into());
                }
                let Ok(pending) = shell.RegisterPending(tid as i32, &location, &root, class) else {
                    continue;
                };
                let registered = shell.Register(&registration._dispatch, target.window as i32, class);
                if registered.as_ref().ok().copied() != Some(pending) {
                    let _ = shell.Revoke(pending);
                    if let Ok(orphan) = registered {
                        let _ = shell.Revoke(orphan);
                    }
                    continue;
                }
                registration.cookie = Some(pending);
                let navigation = shell.OnNavigate(pending, &location);
                let mut found = 0;
                let lookup = shell.FindWindowSW(&location, &root, class, &mut found, SWFO_NEEDDISPATCH);
                // A second file manager can own the first matching view.
                // Do not revoke another window or replace a valid browser
                // registration solely because the Shell chose a different one.
                if navigation.is_err() && lookup.is_err() {
                    let _ = shell.Revoke(pending);
                    registration.cookie = None;
                    continue;
                }
                break;
            }
            if registration.cookie.is_none() || !target.live() {
                return Err(E_FAIL.into());
            }
            Ok(registration)
        }
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        if let Some(cookie) = self.cookie.take() {
            unsafe { let _ = self.windows.Revoke(cookie); }
        }
    }
}

enum Change {
    Publish(Arc<Target>),
    Withdraw(isize, u64),
    Stop(mpsc::SyncSender<()>),
}

fn start_worker() -> Option<mpsc::Sender<Change>> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("AlderFlow ShellWindows".into())
        .spawn(move || {
            if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
                return;
            }
            let mut views = HashMap::<isize, Registration>::new();
            let mut finished = None;
            for change in rx {
                match change {
                    Change::Publish(target) => {
                        views.remove(&target.window);
                        if target.live() && let Ok(view) = Registration::open(&target) {
                            views.insert(target.window, view);
                        }
                    }
                    Change::Withdraw(window, id) => {
                        if views.get(&window).is_some_and(|view| view.id == id) {
                            views.remove(&window);
                        }
                    }
                    Change::Stop(done) => {
                        finished = Some(done);
                        break;
                    }
                }
            }
            drop(views);
            unsafe { CoUninitialize(); }
            if let Some(done) = finished {
                let _ = done.send(());
            }
        })
        .ok()?;
    Some(tx)
}

pub(super) fn shutdown() {
    if let Some(Some(tx)) = WORKER.get() {
        let (done, wait) = mpsc::sync_channel(1);
        if tx.send(Change::Stop(done)).is_ok() {
            // A busy Shell or disconnected network drive must not hold up exit.
            let _ = wait.recv_timeout(Duration::from_millis(300));
        }
    }
}
