//! Opt-in, out-of-process Explorer handoff. This worker never changes shell
//! associations or attaches code to Explorer. Only newly created frames qualify.

use super::timing::Trace;
use std::{
    collections::HashSet,
    ffi::OsString,
    mem::size_of,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::{CloseHandle, E_NOINTERFACE, HWND, LPARAM, WAIT_FAILED, WPARAM},
        System::{
            Com::{
                CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize,
            },
            SystemInformation::GetSystemWindowsDirectoryW,
            Threading::{
                GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                QueryFullProcessImageNameW,
            },
            Variant::VARIANT,
        },
        UI::{
            Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
            Input::KeyboardAndMouse::{
                GetAsyncKeyState, IsWindowEnabled, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, VK_XBUTTON1,
                VK_XBUTTON2,
            },
            Shell::{
                Folder2, FolderItem, IShellFolderViewDual, IShellWindows, IWebBrowser2, IWebBrowserApp,
                ShellWindows,
            },
            WindowsAndMessaging::{
                DispatchMessageW, EnumWindows, FindWindowExW, GA_ROOT, GUITHREADINFO, GetAncestor,
                GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetLastActivePopup,
                GetWindowThreadProcessId, IsChild, IsIconic, IsWindowVisible, MSG, PM_REMOVE,
                IsWindow, MsgWaitForMultipleObjectsEx, PeekMessageW, PostMessageW,
                PostThreadMessageW, TranslateMessage, WM_APP, WM_CLOSE, WM_QUIT,
                CHILDID_SELF, EVENT_OBJECT_CREATE, EVENT_OBJECT_SHOW, EVENT_SYSTEM_FOREGROUND,
                MWMO_INPUTAVAILABLE, OBJID_WINDOW, QS_ALLINPUT, WINEVENT_OUTOFCONTEXT,
                WINEVENT_SKIPOWNPROCESS,
            },
        },
    },
    core::{BOOL, Interface, PCWSTR, PWSTR, w},
};

const RESCAN: u32 = WM_APP + 1;
const SWEEP: Duration = Duration::from_millis(200);
const SETTLE: Duration = Duration::from_millis(45);
const MAX_AGE: Duration = Duration::from_secs(2);
const SELECTION_GRACE: Duration = Duration::from_millis(400);

// Out-of-context notifications run on this worker's thread. Do not enter COM
// or act on an event HWND here. Only a fresh enumeration can admit a frame.
unsafe extern "system" fn window_event(
    _: HWINEVENTHOOK, event: u32, hwnd: HWND, object: i32, child: i32, _: u32, _: u32,
) {
    if event != EVENT_SYSTEM_FOREGROUND
        && (object != OBJID_WINDOW.0 || child != CHILDID_SELF as i32)
    {
        return;
    }
    let mut name = [0u16; 32];
    unsafe {
        let len = GetClassNameW(hwnd, &mut name) as usize;
        if name[..len].iter().copied().eq("CabinetWClass".encode_utf16()) {
            let _ = PostThreadMessageW(GetCurrentThreadId(), RESCAN, WPARAM(0), LPARAM(0));
        }
    }
}

struct Hook(HWINEVENTHOOK);

impl Hook {
    fn subscribe(event: u32) -> Self {
        Self(unsafe {
            SetWinEventHook(event, event, None, Some(window_event), 0, 0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS)
        })
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe { let _ = UnhookWinEvent(self.0); }
        }
    }
}

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

pub fn watch(
    stop: Arc<AtomicBool>,
    forward: impl Fn(PathBuf, Option<PathBuf>, Trace) -> Option<super::Forwarded>,
) -> Result<(), String> {
    if stop.load(Ordering::Acquire) {
        return Ok(());
    }
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
        .ok()
        .map_err(|err| err.to_string())?;
    let _apartment = Apartment;

    let _hooks = [EVENT_OBJECT_CREATE, EVENT_OBJECT_SHOW, EVENT_SYSTEM_FOREGROUND]
        .map(Hook::subscribe);

    // Include hidden frames and windows awaiting COM registration. A missed
    // enumeration must never make an existing Explorer window eligible again.
    unsafe extern "system" fn remember(hwnd: HWND, param: LPARAM) -> BOOL {
        // EnumWindows invokes this synchronously on the calling thread.
        let seen = unsafe { &mut *(param.0 as *mut HashSet<isize>) };
        seen.insert(hwnd.0 as isize);
        BOOL(1)
    }
    let mut seen = HashSet::<isize>::new();
    unsafe {
        EnumWindows(
            Some(remember),
            LPARAM(std::ptr::from_mut(&mut seen) as isize),
        )
    }
    .map_err(|err| err.to_string())?;

    let mut pending = Vec::new();
    let mut sweep = Instant::now();
    let mut probe = sweep;
    let mut prune = sweep + Duration::from_secs(30);
    while !stop.load(Ordering::Acquire) {
        let mut msg = MSG::default();
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            if msg.message == WM_QUIT || stop.load(Ordering::Acquire) {
                return Ok(());
            }
            if msg.hwnd.is_invalid() && msg.message == RESCAN {
                sweep = Instant::now();
                continue;
            }
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        // The bounded sweep covers missed notifications or unavailable hooks.
        // Intervening WinEvents must not collapse the two stability samples.
        let now = Instant::now();
        if now >= prune {
            seen.retain(|&raw| unsafe { IsWindow(Some(HWND(raw as _))).as_bool() });
            prune = now + Duration::from_secs(30);
        }
        if now >= sweep {
            let mut after = None;
            while let Ok(frame) =
                unsafe { FindWindowExW(None, after, w!("CabinetWClass"), PCWSTR::null()) }
            {
                after = Some(frame);
                if seen.insert(frame.0 as isize) {
                    pending.push(Candidate {
                        frame,
                        created: Instant::now(),
                        trace: Trace::start("explorer"),
                        activated: false,
                        previous: None,
                    });
                }
            }
            sweep = now + SWEEP;
        }
        if !pending.is_empty() && now >= probe {
            pending.retain_mut(|candidate| candidate.poll(&stop, &forward));
            probe = Instant::now() + SETTLE;
        }
        let deadline = if pending.is_empty() { sweep } else { sweep.min(probe) };
        let timeout = deadline.saturating_duration_since(Instant::now()).as_millis().max(1) as u32;
        let wait = unsafe {
            MsgWaitForMultipleObjectsEx(None, timeout, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
        };
        if wait == WAIT_FAILED {
            thread::sleep(Duration::from_millis(timeout.into()));
        }
    }
    Ok(())
}

struct Candidate {
    frame: HWND,
    created: Instant,
    trace: Trace,
    activated: bool,
    previous: Option<(View, Instant)>,
}

#[derive(PartialEq, Eq)]
struct View {
    tab: HWND,
    folder: PathBuf,
    selected: Option<PathBuf>,
}

impl Candidate {
    // Keep only candidates that are still starting up or settling. No retries
    // after an attempted handoff, a change of focus, or user interaction.
    fn poll(
        &mut self,
        stop: &AtomicBool,
        forward: &impl Fn(PathBuf, Option<PathBuf>, Trace) -> Option<super::Forwarded>,
    ) -> bool {
        if stop.load(Ordering::Acquire) {
            self.trace.mark("candidate_stopped");
            return false;
        }
        if self.created.elapsed() >= MAX_AGE {
            self.trace.mark("candidate_expired");
            return false;
        }
        if unsafe { GetForegroundWindow() } != self.frame {
            if self.activated {
                self.trace.mark("foreground_lost");
                return false;
            }
            if self.created.elapsed() < Duration::from_millis(800) {
                return true;
            }
            self.trace.mark("foreground_timeout");
            return false;
        }
        if !self.activated {
            self.activated = true;
            self.trace.mark("foreground");
        }

        let Some(view) = snapshot(self.frame) else {
            if self.previous.is_some() {
                self.trace.mark("snapshot_lost");
                return false;
            }
            return true;
        };
        let Some((previous, observed)) = &self.previous else {
            let selected = view.selected.is_some();
            self.previous = Some((view, Instant::now()));
            self.trace.note("snapshot_ready", format!("selected={selected}"));
            return true;
        };
        if previous != &view {
            // "Show in folder" can apply the selection after navigation.
            if previous.tab == view.tab
                && previous.folder == view.folder
                && previous.selected.is_none()
                && view.selected.is_some()
            {
                self.previous = Some((view, Instant::now()));
                self.trace.mark("selection_added");
                return true;
            }
            self.trace.mark("view_changed");
            return false;
        }
        if view.selected.is_none() && observed.elapsed() < SELECTION_GRACE {
            return true;
        }
        self.trace.note(
            "view_stable",
            format!("stable_ms={} selected={}", observed.elapsed().as_millis(), view.selected.is_some()),
        );
        let unchanged = || {
            !stop.load(Ordering::Acquire)
                && self.created.elapsed() < MAX_AGE
                && foreground_tab(self.frame) == Some(view.tab)
        };
        if !unchanged() {
            self.trace.mark("forward_skipped");
            return false;
        }
        self.trace.mark("forward_start");
        let Some(reply) = forward(view.folder.clone(), view.selected.clone(), self.trace) else {
            self.trace.mark("forward_no_reply");
            return false;
        };
        self.trace.note("forward_reply", format!("loaded={}", reply.loaded));
        // Keep the original open on a timeout, interaction or selection
        // change. Release the UI's activation gate only after this decision.
        let eligible = reply.loaded
            && unchanged()
            && snapshot(self.frame).as_ref() == Some(&view)
            && unchanged();
        let posted = eligible
            && unsafe { PostMessageW(Some(self.frame), WM_CLOSE, WPARAM(0), LPARAM(0)) }.is_ok();
        let _ = reply.done.try_send(());
        self.trace.note("close_decision", format!("eligible={eligible} posted={posted}"));
        false
    }
}

// Mouse movement alone is harmless. Require focus in the folder view and
// opt out on editing, menus, drag/capture, modal UI, or unfamiliar controls.
fn folder_view_focused(frame: HWND, tab: HWND) -> bool {
    let mut gui = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    let buttons = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2];
    unsafe {
        if GetGUIThreadInfo(0, &mut gui).is_err()
            || gui.hwndActive != frame
            || gui.flags.0 != 0
            || !gui.hwndCaret.is_invalid()
            || !gui.hwndCapture.is_invalid()
            || !gui.hwndMenuOwner.is_invalid()
            || !gui.hwndMoveSize.is_invalid()
            || GetLastActivePopup(frame) != frame
            || !IsChild(tab, gui.hwndFocus).as_bool()
            || buttons.iter().any(|key| GetAsyncKeyState(key.0 as i32) < 0)
        {
            return false;
        }
        let mut name = [0u16; 64];
        let size = GetClassNameW(gui.hwndFocus, &mut name) as usize;
        matches!(
            String::from_utf16_lossy(&name[..size]).as_str(),
            "DirectUIHWND" | "SysListView32" | "SHELLDLL_DefView"
        )
    }
}

// Require positive evidence of a single visible tab. Unknown Explorer layouts
// and additional hidden tab hosts are deliberately left alone.
fn foreground_tab(frame: HWND) -> Option<HWND> {
    unsafe {
        if GetForegroundWindow() != frame
            || !IsWindowVisible(frame).as_bool()
            || !IsWindowEnabled(frame).as_bool()
            || IsIconic(frame).as_bool()
        {
            return None;
        }
        let class = w!("ShellTabWindowClass");
        let tab = FindWindowExW(Some(frame), None, class, PCWSTR::null()).ok()?;
        if !IsWindowVisible(tab).as_bool()
            || FindWindowExW(Some(frame), Some(tab), class, PCWSTR::null()).is_ok()
        {
            return None;
        }
        folder_view_focused(frame, tab).then_some(tab)
    }
}

fn is_explorer(frame: HWND) -> bool {
    let mut pid = 0;
    let mut image = [0u16; 1024];
    let mut len = image.len() as u32;
    let mut root = [0u16; 1024];
    unsafe {
        if GetWindowThreadProcessId(frame, Some(&mut pid)) == 0 || pid == 0 {
            return false;
        }
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let result = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(image.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        let n = GetSystemWindowsDirectoryW(Some(&mut root)) as usize;
        if result.is_err() || n == 0 || n >= root.len() {
            return false;
        }
        let explorer = PathBuf::from(OsString::from_wide(&root[..n])).join("explorer.exe");
        OsString::from_wide(&image[..len as usize]).eq_ignore_ascii_case(explorer.as_os_str())
    }
}

fn snapshot(frame: HWND) -> Option<View> {
    let tab = foreground_tab(frame)?;
    if !is_explorer(frame) {
        return None;
    }
    // Require exactly one matching Shell registration too. Some versions of
    // Explorer expose a frame HWND, others can expose a descendant HWND.
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).ok()?;
        let count = windows.Count().ok()?;
        let mut found = None;
        for i in 0..count {
            let entry = windows.Item(&VARIANT::from(i)).ok()?;
            // AlderFlow and other registered browsers may only implement
            // IWebBrowserApp. Require the full Explorer interface on a match.
            let app = match entry.cast::<IWebBrowserApp>() {
                Ok(app) => app,
                Err(e) if e.code() == E_NOINTERFACE => continue,
                Err(_) => return None,
            };
            let hwnd = HWND(app.HWND().ok()?.0 as *mut _);
            if hwnd == frame || GetAncestor(hwnd, GA_ROOT) == frame {
                let browser = app.cast::<IWebBrowser2>().ok()?;
                if found.is_some() || browser.Busy().ok()?.as_bool() {
                    return None;
                }
                found = Some(browser);
            }
        }
        if windows.Count().ok()? != count {
            return None;
        }
        let view: IShellFolderViewDual = found?.Document().ok()?.cast().ok()?;
        let location: Folder2 = view.Folder().ok()?.cast().ok()?;
        let folder = filesystem_path(location.Self_().ok()?)?;
        if !folder.is_dir() {
            return None;
        }
        let items = view.SelectedItems().ok()?;
        let selected = match items.Count().ok()? {
            0 => None,
            1 => {
                let path = filesystem_path(items.Item(&VARIANT::from(0i32)).ok()?)?;
                if path.parent() != Some(folder.as_path()) || !path.exists() {
                    return None;
                }
                Some(path)
            }
            _ => return None,
        };
        Some(View {
            tab,
            folder,
            selected,
        })
    }
}

fn filesystem_path(item: FolderItem) -> Option<PathBuf> {
    if !unsafe { item.IsFileSystem() }.ok()?.as_bool() {
        return None;
    }
    let raw = unsafe { item.Path() }.ok()?;
    let path = PathBuf::from(OsString::from_wide(&raw));
    path.is_absolute().then_some(path)
}
