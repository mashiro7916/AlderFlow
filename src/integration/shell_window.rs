//! Publish the active filesystem view to Windows Shell. All ShellWindows RPCs
//! run off the GPUI thread. COM callbacks only enqueue paths for the owning view.
mod com;

use super::timing::Trace;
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
        let trace = (flags & mask != 0).then(|| {
            let trace = Trace::start("shell");
            trace.note("select_received", format!("view={} flags=0x{flags:X}", self.id));
            trace
        });
        if !self.live() {
            if let Some(trace) = trace {
                trace.mark("select_inactive");
            }
            return Err(E_FAIL.into());
        }
        let Some(trace) = trace else { return Ok(()) };
        if child.is_null() {
            trace.mark("select_null_child");
            return Err(E_INVALIDARG.into());
        }
        let folder = self.pidl.get().ok_or_else(|| {
            trace.mark("select_missing_folder");
            E_FAIL
        })?.as_ptr().cast::<ITEMIDLIST>();
        let path = unsafe {
            // IShellView normally gets one relative child. Only accept an
            // absolute PIDL when it names a direct child of this exact view.
            let last = ILFindLastID(child);
            if last.is_null()
                || (last.cast_const() != child && !ILIsParent(folder, child, true).as_bool())
            {
                trace.mark("select_invalid_child");
                return Err(E_INVALIDARG.into());
            }
            let full = ILCombine(Some(folder), Some(last));
            if full.is_null() {
                trace.mark("select_combine_failed");
                return Err(E_FAIL.into());
            }
            trace.mark("resolve_start");
            let name = SHGetNameFromIDList(full, SIGDN_FILESYSPATH);
            ILFree(Some(full));
            let name = name.inspect_err(|e| {
                trace.note("resolve_failed", format!("hr=0x{:08X}", e.code().0));
            })?;
            trace.mark("resolve_done");
            let path = PathBuf::from(OsString::from_wide(name.as_wide()));
            CoTaskMemFree(Some(name.0.cast()));
            path
        };
        let Some(parent) = path.parent() else {
            trace.mark("select_missing_parent");
            return Err(E_INVALIDARG.into());
        };
        if !same_folder(parent, &self.folder) {
            trace.mark("select_parent_mismatch");
            return Err(E_INVALIDARG.into());
        }
        if !self.live() {
            trace.mark("select_inactive");
            return Err(E_FAIL.into());
        }
        let sent = host::send(Event::ShellSelect(self.id, path, trace));
        trace.note("dispatch", format!("sent={sent}"));
        if !sent {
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
        let trace = Trace::start("register");
        let Some(tx) = WORKER.get_or_init(|| start_worker(trace)) else {
            trace.note("register_done", "ok=false reason=worker_unavailable".into());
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
        trace.note("enqueue", format!("view={}", target.id));
        if tx.send(Change::Publish(target, trace)).is_err() {
            trace.note("register_done", "ok=false reason=queue_closed".into());
        }
    }

    // A default folder verb can be the first half of a Shell selection.
    // Even when the tab is already active, that caller may be waiting for a
    // new WindowRegistered notification. A cached path alone cannot satisfy it.
    pub(crate) fn external_open(&mut self, folder: &Path, trace: Trace) {
        if self.current.as_ref().is_some_and(|old| same_folder(&old.folder, folder)) {
            trace.mark("renew_registration");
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

fn registration_call<T>(
    trace: Trace,
    stage: &'static str,
    class: &'static str,
    call: impl FnOnce() -> Result<T>,
) -> Result<T> {
    trace.note(stage, format!("class={class} phase=start"));
    let result = call();
    match &result {
        Ok(_) => trace.note(stage, format!("class={class} phase=done ok=true")),
        Err(e) => trace.note(
            stage,
            format!("class={class} phase=done ok=false hr=0x{:08X}", e.code().0),
        ),
    }
    result
}

// Match the desktop folder parsing used by Windows "show in folder" callers.
// Keep the ordinary display-name parser as a fallback for special paths.
fn folder_location(folder: &Path, trace: Trace) -> Result<(Box<[u8]>, VARIANT)> {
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
            trace.mark("parse_fallback");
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
    fn open(target: &Arc<Target>, trace: Trace) -> Result<Self> {
        unsafe {
            let mut process = 0;
            let tid = GetWindowThreadProcessId(target.hwnd(), Some(&mut process));
            if tid == 0 || process != std::process::id() || !target.live() {
                trace.mark("invalid_target");
                return Err(E_FAIL.into());
            }
            trace.mark("parse_start");
            let (bytes, location) = folder_location(&target.folder, trace).inspect_err(|e| {
                trace.note("parse_failed", format!("hr=0x{:08X}", e.code().0));
            })?;
            let _ = target.pidl.set(bytes);
            trace.mark("parse_done");
            if !target.live() {
                trace.mark("target_inactive");
                return Err(E_FAIL.into());
            }
            trace.mark("shell_create_start");
            let mut registration = Self {
                id: target.id,
                windows: CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER).inspect_err(|e| {
                    trace.note("shell_create_failed", format!("hr=0x{:08X}", e.code().0));
                })?,
                cookie: None,
                _dispatch: com::dispatch(target.clone()),
            };
            trace.mark("shell_ready");
            let shell = &registration.windows;
            let root = VARIANT::default();
            // FindWindowSW looks for SWC_BROWSER when selecting a file.
            // RegisterPending attaches the folder *before* the notification.
            // Never advertise an unpaired registration, or leave a pending
            // cookie behind for Windows to wait on.
            for (class, label) in [(SWC_BROWSER, "browser"), (SWC_EXPLORER, "explorer")] {
                if !target.live() {
                    return Err(E_FAIL.into());
                }
                let Ok(pending) = registration_call(trace, "register_pending", label, || {
                    shell.RegisterPending(tid as i32, &location, &root, class)
                }) else { continue };
                let registered = registration_call(trace, "register", label, || {
                    shell.Register(&registration._dispatch, target.window as i32, class)
                });
                if registered.as_ref().ok().copied() != Some(pending) {
                    let _ = registration_call(trace, "revoke_pending", label, || shell.Revoke(pending));
                    if let Ok(orphan) = registered {
                        trace.note("cookie_mismatch", format!("class={label}"));
                        let _ = registration_call(trace, "revoke_unpaired", label, || shell.Revoke(orphan));
                    }
                    continue;
                }
                registration.cookie = Some(pending);
                let navigation = registration_call(trace, "on_navigate", label, || {
                    shell.OnNavigate(pending, &location)
                });
                let mut found = 0;
                let lookup = shell.FindWindowSW(&location, &root, class, &mut found, SWFO_NEEDDISPATCH);
                let ours = found == target.window as i32;
                match &lookup {
                    Ok(_) => trace.note("lookup_window", format!(
                        "class={label} dispatch=true own_window={ours}"
                    )),
                    Err(e) => trace.note("lookup_window", format!(
                        "class={label} dispatch=false hr=0x{:08X}", e.code().0
                    )),
                }
                // A second file manager can own the first matching view.
                // Do not revoke another window or replace a valid browser
                // registration solely because the Shell chose a different one.
                if navigation.is_err() && lookup.is_err() {
                    let _ = registration_call(trace, "revoke_failed", label, || shell.Revoke(pending));
                    registration.cookie = None;
                    continue;
                }
                trace.note("paired", format!("class={label}"));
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
    Publish(Arc<Target>, Trace),
    Withdraw(isize, u64),
    Stop(mpsc::SyncSender<()>),
}

fn start_worker(first: Trace) -> Option<mpsc::Sender<Change>> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("AlderFlow ShellWindows".into())
        .spawn(move || {
            let init = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            if init.is_err() {
                first.note("worker_init_failed", format!("hr=0x{:08X}", init.0));
                return;
            }
            let mut views = HashMap::<isize, Registration>::new();
            let mut finished = None;
            for change in rx {
                match change {
                    Change::Publish(target, trace) => {
                        trace.note("worker_received", format!("view={}", target.id));
                        views.remove(&target.window);
                        trace.mark("previous_released");
                        if !target.live() {
                            trace.note("register_done", "ok=false reason=inactive".into());
                            continue;
                        }
                        match Registration::open(&target, trace) {
                            Ok(view) => {
                                views.insert(target.window, view);
                                trace.note("register_done", "ok=true cookies=1".into());
                            }
                            Err(e) => trace.note(
                                "register_done",
                                format!("ok=false hr=0x{:08X}", e.code().0),
                            ),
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
