//! One local message window per installation and Windows logon session.
//! Only navigation requests cross processes. Changes to integration settings
//! go through the user's explicit Apply/Restore action, never through IPC.
use super::{Event, Options, Request, reg};
use std::{
    cell::Cell,
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicIsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        System::{DataExchange::COPYDATASTRUCT, LibraryLoader::GetModuleHandleW, Threading::*},
        UI::{Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
    core::{HSTRING, PCWSTR, PWSTR, w},
};

const TRAY: u32 = WM_APP + 201;
const RELOAD: u32 = WM_APP + 202;
const STOP: u32 = WM_APP + 203;
const TOKEN: usize = 0x41463135;
const KEY: i32 = 1515;
static SEND: OnceLock<async_channel::Sender<Event>> = OnceLock::new();
static BROKER: AtomicIsize = AtomicIsize::new(0);
static RESIDENT: AtomicBool = AtomicBool::new(false);
thread_local! {
    static SHELL_RESTART:Cell<u32>=const { Cell::new(0) };
    static E_HANDLED:Cell<bool>=const { Cell::new(false) };
}

fn instance() -> String {
    let path = std::env::current_exe().unwrap_or_default();
    let id = crc32fast::hash(path.to_string_lossy().to_lowercase().as_bytes());
    format!("AlderFlow.Shell.15.{id:08x}")
}
pub(super) fn send(event: Event) -> bool {
    SEND.get().is_some_and(|tx| tx.try_send(event).is_ok())
}
pub fn resident() -> bool {
    RESIDENT.load(Ordering::Acquire)
}
fn other() -> Option<HWND> {
    unsafe { FindWindowW(&HSTRING::from(instance()), PCWSTR::null()).ok() }
}
pub fn signal_reload() {
    if let Some(window) = other() {
        unsafe {
            let _ = PostMessageW(Some(window), RELOAD, WPARAM(0), LPARAM(0));
        }
    }
}
pub fn changed(next: &Options) {
    RESIDENT.store(next.resident(), Ordering::Release);
    let ptr = BROKER.load(Ordering::Acquire);
    if ptr != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(ptr as _)), RELOAD, WPARAM(0), LPARAM(0));
        }
    }
}

fn same_exe(hwnd: HWND) -> Option<u32> {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut text = vec![0u16; 32768];
        let mut n = text.len() as u32;
        let ok = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(text.as_mut_ptr()),
            &mut n,
        )
        .is_ok();
        let _ = CloseHandle(process);
        let path = PathBuf::from(OsString::from_wide(&text[..n as usize]));
        (ok && path
            .as_os_str()
            .eq_ignore_ascii_case(std::env::current_exe().ok()?.as_os_str()))
        .then_some(pid)
    }
}
fn deliver(window: HWND, request: &Request) -> Result<(), String> {
    let trace = request.trace;
    if let Some(trace) = trace {
        trace.mark("validate_receiver");
    }
    let pid = same_exe(window).ok_or(crate::tr!("無法識別已開啟的 AlderFlow 視窗。", "既存の AlderFlow ウィンドウを識別できません。", "Cannot identify the open AlderFlow window."))?;
    if let Some(trace) = trace {
        trace.note("receiver_ready", format!("receiver_pid={pid}"));
    }
    unsafe {
        let sender = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            PCWSTR::null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )
        .map_err(|e| e.to_string())?;
        let _ = AllowSetForegroundWindow(pid);
        let packet = request.pack();
        let copy = COPYDATASTRUCT {
            dwData: TOKEN,
            cbData: packet.len() as u32,
            lpData: packet.as_ptr() as _,
        };
        let mut accepted = 0;
        if let Some(trace) = trace {
            trace.mark("ipc_send");
        }
        let sending = Instant::now();
        let sent = SendMessageTimeoutW(
            window,
            WM_COPYDATA,
            WPARAM(sender.0 as usize),
            LPARAM(&copy as *const _ as isize),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            3000,
            Some(&mut accepted),
        );
        let call_ms = sending.elapsed().as_secs_f64() * 1000.0;
        let _ = DestroyWindow(sender);
        if let Some(trace) = trace {
            trace.note("ipc_return", format!(
                "sent={} accepted={} call_ms={call_ms:.3}", sent.0 != 0, accepted == 1,
            ));
        }
        if sent.0 == 0 || accepted != 1 {
            return Err(crate::tr!("AlderFlow 未回應，請稍後再試。", "AlderFlow が応答しません。後でもう一度お試しください。", "AlderFlow is not responding. Try again later.").into());
        }
    }
    Ok(())
}

pub struct Guard {
    worker: Option<thread::JoinHandle<()>>,
    lock: HANDLE,
}
impl Drop for Guard {
    fn drop(&mut self) {
        unsafe {
            let id = BROKER.swap(0, Ordering::AcqRel);
            if id != 0 {
                let _ = PostMessageW(Some(HWND(id as _)), STOP, WPARAM(0), LPARAM(0));
            }
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
            let _ = CloseHandle(self.lock);
        }
    }
}

fn send_location(mut req: Request, source: &'static str, sender_pid: u32, entry: Instant) -> bool {
    if req.dir.is_some() {
        let trace = super::timing::Trace::start("open");
        trace.note("received", format!(
            "source={source} item={} sender_pid={sender_pid} decode_ms={:.3}",
            req.item.is_some(), entry.elapsed().as_secs_f64() * 1000.0,
        ));
        req.trace = Some(trace);
    }
    let trace = req.trace;
    let sent = send(Event::Open(req, None));
    if !sent && let Some(trace) = trace {
        trace.mark("queue_failed");
    }
    sent
}

pub fn connect(
    first: Option<Request>,
) -> Result<Option<(Guard, async_channel::Receiver<Event>)>, String> {
    let trace = first.as_ref().and_then(|req| req.trace);
    if let Some(trace) = trace {
        trace.mark("lookup_instance");
    }
    let name = HSTRING::from(format!("Local\\{}", instance()));
    let lock = unsafe { CreateMutexW(None, false, &name) }.map_err(|e| e.to_string())?;
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe {
            let _ = CloseHandle(lock);
        }
        for attempt in 0..80 {
            if let Some(previous) = other() {
                if let Some(trace) = trace {
                    trace.note("instance_found", format!("attempts={}", attempt + 1));
                }
                if let Some(req) = first.as_ref() {
                    deliver(previous, req)?;
                } else {
                    signal_reload();
                }
                return Ok(None);
            }
            thread::sleep(Duration::from_millis(25));
        }
        if let Some(trace) = trace {
            trace.mark("instance_unavailable");
        }
        return Err(crate::tr!("另一個 AlderFlow 正在啟動或關閉，請稍後再試。", "別の AlderFlow が起動中または終了中です。後でもう一度お試しください。", "Another AlderFlow instance is starting or closing. Try again later.").into());
    }
    let (tx, rx) = async_channel::bounded(128);
    let _ = SEND.set(tx);
    if let Some(req) = first {
        if let Some(trace) = trace {
            trace.mark("primary_instance");
        }
        send_location(req, "launch", std::process::id(), Instant::now());
    }
    let (ready, done) = mpsc::sync_channel(1);
    let worker = thread::spawn(move || {
        let result = worker_window();
        match result {
            Ok(hwnd) => {
                BROKER.store(hwnd.0 as isize, Ordering::Release);
                let mut state = Runtime::default();
                state.reload(hwnd);
                let _ = ready.send(Ok(()));
                pump(hwnd, &mut state);
            }
            Err(err) => {
                let _ = ready.send(Err(err));
            }
        }
    });
    let guard = Guard {
        worker: Some(worker),
        lock,
    };
    done.recv()
        .map_err(|_| crate::tr!("Windows 整合未能啟動。", "Windows 連携を開始できませんでした。", "Windows integration could not start.").to_string())??;
    Ok(Some((guard, rx)))
}

fn worker_window() -> Result<HWND, String> {
    unsafe {
        let name = HSTRING::from(instance());
        let module = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let cls = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: module.into(),
            lpszClassName: PCWSTR(name.as_ptr()),
            ..Default::default()
        };
        if RegisterClassW(&cls) == 0 {
            return Err(windows::core::Error::from_thread().to_string());
        }
        SHELL_RESTART.set(RegisterWindowMessageW(w!("TaskbarCreated")));
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            &name,
            w!("AlderFlow"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(module.into()),
            None,
        )
        .map_err(|e| e.to_string())
    }
}

fn pump(hwnd: HWND, state: &mut Runtime) {
    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.hwnd == hwnd && msg.message == STOP {
                break;
            }
            if msg.hwnd == hwnd && msg.message == RELOAD {
                state.reload(hwnd);
                send(Event::Reload);
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        state.disable(hwnd);
        let _ = DestroyWindow(hwnd);
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_COPYDATA if l.0 != 0 && w.0 != 0 => {
                // Windows marshals WM_COPYDATA before invoking this procedure.
                let entry = Instant::now();
                let data = &*(l.0 as *const COPYDATASTRUCT);
                if data.dwData != TOKEN
                    || data.lpData.is_null()
                    || data.cbData == 0
                    || data.cbData > 768 * 1024
                {
                    return LRESULT(0);
                }
                // Link the two processes without trusting any ID in the packet.
                let Some(sender_pid) = same_exe(HWND(w.0 as _)) else {
                    return LRESULT(0);
                };
                let bytes =
                    std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize);
                let ok = Request::unpack(bytes)
                    .is_some_and(|r| send_location(r, "ipc", sender_pid, entry));
                return LRESULT(ok as isize);
            }
            WM_HOTKEY if w.0 == KEY as usize => {
                send(Event::Open(Request::default(), None));
            }
            TRAY => match l.0 as u32 {
                WM_LBUTTONUP => {
                    send(Event::Open(Request::default(), None));
                }
                WM_RBUTTONUP => tray_menu(hwnd),
                _ => {}
            },
            WM_CLOSE => return LRESULT(0),
            m if m != 0 && m == SHELL_RESTART.get() => {
                if resident() {
                    tray(hwnd, true);
                }
                // Explorer discarded its ShellWindows registrations.
                send(Event::Reload);
            }
            _ => return DefWindowProcW(hwnd, msg, w, l),
        }
        LRESULT(0)
    }
}

fn tray_menu(hwnd: HWND) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let _ = AppendMenuW(menu, MF_STRING, 1, &HSTRING::from(crate::tr!("開啟 AlderFlow", "AlderFlow を開く", "Open AlderFlow")));
        let _ = AppendMenuW(menu, MF_STRING, 2, &HSTRING::from(crate::tr!("Windows 整合設定", "Windows 連携の設定", "Windows integration settings")));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, 3, &HSTRING::from(crate::tr!("結束 AlderFlow", "AlderFlow を終了", "Quit AlderFlow")));
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            None,
            hwnd,
            None,
        )
        .0;
        let _ = DestroyMenu(menu);
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        match cmd {
            1 | 2 => {
                send(Event::Open(
                    Request {
                        settings: cmd == 2,
                        ..Default::default()
                    },
                    None,
                ));
            }
            3 => {
                send(Event::Exit);
            }
            _ => {}
        }
    }
}
fn tray(hwnd: HWND, add: bool) -> bool {
    unsafe {
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 15,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: TRAY,
            ..Default::default()
        };
        if !add {
            return Shell_NotifyIconW(NIM_DELETE, &data).as_bool();
        }
        let path = HSTRING::from(std::env::current_exe().unwrap_or_default().as_os_str());
        let app_icon = ExtractIconW(None, &path, 0);
        let own = app_icon.0 as usize > 1;
        data.hIcon = if own {
            app_icon
        } else {
            LoadIconW(None, IDI_APPLICATION).unwrap_or_default()
        };
        for (dst, c) in data
            .szTip
            .iter_mut()
            .zip(crate::tr!("AlderFlow · Windows 整合", "AlderFlow · Windows 連携", "AlderFlow · Windows integration").encode_utf16())
        {
            *dst = c;
        }
        let ok = Shell_NotifyIconW(NIM_ADD, &data).as_bool()
            || Shell_NotifyIconW(NIM_MODIFY, &data).as_bool();
        if own {
            let _ = DestroyIcon(app_icon);
        }
        ok
    }
}

// Request the single shortcut from Windows first. If Explorer has reserved
// Win+E, filter only E with the Windows modifier on our message thread.
unsafe extern "system" fn hotkey(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if code == 0 && l.0 != 0 && (*(l.0 as *const KBDLLHOOKSTRUCT)).vkCode == 0x45 {
            let msg = w.0 as u32;
            if msg == WM_KEYUP || msg == WM_SYSKEYUP {
                if E_HANDLED.replace(false) {
                    return LRESULT(1);
                }
            } else if msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN {
                if E_HANDLED.get() {
                    return LRESULT(1);
                }
                let down = |k: VIRTUAL_KEY| GetAsyncKeyState(k.0 as i32) < 0;
                if (down(VK_LWIN) || down(VK_RWIN))
                    && !down(VK_CONTROL)
                    && !down(VK_SHIFT)
                    && !down(VK_MENU)
                    && send(Event::Open(Request::default(), None))
                {
                    E_HANDLED.set(true);
                    return LRESULT(1);
                }
            }
        }
        CallNextHookEx(None, code, w, l)
    }
}

#[derive(Default)]
struct Runtime {
    stop: Option<Arc<AtomicBool>>,
    hook: Option<HHOOK>,
    registered: bool,
    tray: bool,
}
impl Runtime {
    fn disable(&mut self, hwnd: HWND) {
        if let Some(cancel) = self.stop.take() {
            cancel.store(true, Ordering::Release);
        }
        unsafe {
            if let Some(h) = self.hook.take() {
                let _ = UnhookWindowsHookEx(h);
            }
            if self.registered {
                let _ = UnregisterHotKey(Some(hwnd), KEY);
                self.registered = false;
            }
        }
        E_HANDLED.set(false);
        if self.tray {
            tray(hwnd, false);
            self.tray = false;
        }
        RESIDENT.store(false, Ordering::Release);
    }
    fn reload(&mut self, hwnd: HWND) {
        self.disable(hwnd);
        let options = reg::read();
        super::timing::settings(&options);
        if !options.resident() {
            return;
        }
        RESIDENT.store(true, Ordering::Release);
        self.tray = tray(hwnd, true);
        if !self.tray {
            send(Event::Warning(
                crate::tr!("目前無法顯示系統匣圖示，請從 AlderFlow 的 Windows 整合設定管理背景功能。", "通知領域のアイコンを表示できません。Windows 連携設定でバックグラウンド機能を管理してください。", "Cannot show the tray icon. Manage background features in Windows integration settings.").into(),
            ));
        }
        if options.hotkey {
            unsafe {
                self.registered =
                    RegisterHotKey(Some(hwnd), KEY, MOD_WIN | MOD_NOREPEAT, 0x45).is_ok();
                if !self.registered {
                    let module = GetModuleHandleW(None).ok().map(Into::into);
                    match SetWindowsHookExW(WH_KEYBOARD_LL, Some(hotkey), module, 0) {
                        Ok(h) => self.hook = Some(h),
                        Err(e) => {
                            send(Event::Warning(crate::tf!("無法啟用 Win + E，Windows 保留原有行為。\n{e}", "Win + E を有効にできませんでした。Windows の動作は変更されません。\n{e}", "Could not enable Win + E. Windows kept its default behavior.\n{e}"
                            )));
                        }
                    }
                }
            }
        }
        if options.redirect {
            let cancel = Arc::new(AtomicBool::new(false));
            self.stop = Some(cancel.clone());
            thread::spawn(move || {
                let worker = cancel.clone();
                let status = super::redirect::watch(cancel.clone(), move |dir, item, trace| {
                    if worker.load(Ordering::Acquire) {
                        return None;
                    }
                    let (ack, wait) = mpsc::sync_channel(1);
                    let (finish, done) = async_channel::bounded(1);
                    let req = Request {
                        trace: Some(trace),
                        dir: Some(dir),
                        item,
                        ..Default::default()
                    };
                    let handoff = super::Handoff { ready: ack, done };
                    if !send(Event::Open(req, Some(handoff))) {
                        trace.mark("queue_failed");
                        return None;
                    }
                    let reply = wait.recv_timeout(Duration::from_millis(1150));
                    let loaded = reply.unwrap_or(false) && !worker.load(Ordering::Acquire);
                    trace.mark(match reply {
                        Ok(true) => "ack_ready",
                        Ok(false) => "ack_missing",
                        Err(mpsc::RecvTimeoutError::Timeout) => "ack_timeout",
                        Err(mpsc::RecvTimeoutError::Disconnected) => "ack_cancelled",
                    });
                    Some(super::Forwarded { loaded, done: finish })
                });
                if let Err(e) = status
                    && !cancel.load(Ordering::Acquire)
                {
                    send(Event::Warning(crate::tf!("檔案總管視窗轉交暫停：{e}", "エクスプローラーからの転送を一時停止しました。{e}", "Explorer handoff paused. {e}")));
                }
            });
        }
    }
}
