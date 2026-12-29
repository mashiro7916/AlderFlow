//! Opt-in, out-of-process Explorer handoff. This worker never changes shell
//! associations or attaches code to Explorer. Only newly created frames qualify.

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
        Foundation::{CloseHandle, HWND, LPARAM, WPARAM},
        System::{
            Com::{
                CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize,
            },
            SystemInformation::GetSystemWindowsDirectoryW,
            Threading::{
                OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                QueryFullProcessImageNameW,
            },
            Variant::VARIANT,
        },
        UI::{
            Input::KeyboardAndMouse::{
                GetAsyncKeyState, IsWindowEnabled, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, VK_XBUTTON1,
                VK_XBUTTON2,
            },
            Shell::{
                Folder2, FolderItem, IShellFolderViewDual, IShellWindows, IWebBrowser2,
                ShellWindows,
            },
            WindowsAndMessaging::{
                DispatchMessageW, EnumWindows, FindWindowExW, GA_ROOT, GUITHREADINFO, GetAncestor,
                GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetLastActivePopup,
                GetWindowThreadProcessId, IsChild, IsIconic, IsWindowVisible, MSG, PM_REMOVE,
                PeekMessageW, PostMessageW, TranslateMessage, WM_CLOSE, WM_QUIT,
            },
        },
    },
    core::{BOOL, Interface, PCWSTR, PWSTR, w},
};

const POLL: Duration = Duration::from_millis(200);
const MAX_AGE: Duration = Duration::from_secs(2);
const SELECTION_GRACE: Duration = Duration::from_millis(400);

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

pub fn watch(
    stop: Arc<AtomicBool>,
    forward: impl Fn(PathBuf, Option<PathBuf>) -> bool,
) -> Result<(), String> {
    if stop.load(Ordering::Acquire) {
        return Ok(());
    }
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
        .ok()
        .map_err(|err| err.to_string())?;
    let _apartment = Apartment;

    // Include hidden frames and windows awaiting COM registration. Never
    // forget a handle in this session, even if a later enumeration misses it.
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
    while !stop.load(Ordering::Acquire) {
        let mut msg = MSG::default();
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            if msg.message == WM_QUIT || stop.load(Ordering::Acquire) {
                return Ok(());
            }
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        // Idle polling uses only class-filtered Win32 lookups. No folder
        // contents, selections, or COM objects are read for old windows.
        let mut after = None;
        while let Ok(frame) =
            unsafe { FindWindowExW(None, after, w!("CabinetWClass"), PCWSTR::null()) }
        {
            after = Some(frame);
            if seen.insert(frame.0 as isize) {
                pending.push(Candidate {
                    frame,
                    created: Instant::now(),
                    activated: false,
                    previous: None,
                });
            }
        }
        pending.retain_mut(|candidate| candidate.poll(&stop, &forward));
        thread::sleep(POLL);
    }
    Ok(())
}

struct Candidate {
    frame: HWND,
    created: Instant,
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
        forward: &impl Fn(PathBuf, Option<PathBuf>) -> bool,
    ) -> bool {
        if stop.load(Ordering::Acquire) || self.created.elapsed() >= MAX_AGE {
            return false;
        }
        if unsafe { GetForegroundWindow() } != self.frame {
            return !self.activated && self.created.elapsed() < Duration::from_millis(800);
        }
        self.activated = true;

        let Some(view) = snapshot(self.frame) else {
            return self.previous.is_none();
        };
        let Some((previous, observed)) = &self.previous else {
            self.previous = Some((view, Instant::now()));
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
                return true;
            }
            return false;
        }
        if view.selected.is_none() && observed.elapsed() < SELECTION_GRACE {
            return true;
        }
        let unchanged = || {
            !stop.load(Ordering::Acquire)
                && self.created.elapsed() < MAX_AGE
                && foreground_tab(self.frame) == Some(view.tab)
        };
        if unchanged()
            && forward(view.folder.clone(), view.selected.clone())
            && unchanged()
            && snapshot(self.frame).as_ref() == Some(&view)
            && unchanged()
        {
            // A declined/timed-out request or a changed window stays open.
            let _ = unsafe { PostMessageW(Some(self.frame), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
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
            let browser: IWebBrowser2 = windows.Item(&VARIANT::from(i)).ok()?.cast().ok()?;
            let hwnd = HWND(browser.HWND().ok()?.0 as *mut _);
            if hwnd == frame || GetAncestor(hwnd, GA_ROOT) == frame {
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
