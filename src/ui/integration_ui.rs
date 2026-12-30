use super::*;
use crate::integration::shell_window::same_folder;
use crate::integration::{Event, Options, Request, host, reg, timing::Trace};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::time::Duration;

fn activate_window(w: &mut Window) {
    use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};
    if let Ok(handle) = HasWindowHandle::window_handle(&*w) {
        if let RawWindowHandle::Win32(native) = handle.as_raw() {
            let hwnd = HWND(native.hwnd.get() as _);
            unsafe {
                if IsIconic(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                } else if !IsWindowVisible(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_SHOW);
                }
                let _ = SetForegroundWindow(hwnd);
            }
        }
    }
    w.activate_window();
}

pub(super) fn window_id(w: &Window) -> isize {
    match HasWindowHandle::window_handle(w).map(|handle| handle.as_raw()) {
        Ok(RawWindowHandle::Win32(native)) => native.hwnd.get(),
        _ => 0,
    }
}

fn window_state(w: &Window, trace: Trace, stage: &'static str) {
    use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};
    let hwnd = HWND(window_id(w) as _);
    if hwnd.is_invalid() {
        trace.note(stage, "available=false".into());
        return;
    }
    unsafe {
        trace.note(stage, format!(
            "visible={} minimized={} foreground={}",
            IsWindowVisible(hwnd).as_bool(), IsIconic(hwnd).as_bool(), GetForegroundWindow() == hwnd,
        ));
    }
}

fn activate_location(w: &mut Window, cx: &mut Cx, trace: Option<Trace>) {
    if let Some(trace) = trace {
        trace.mark("activate_start");
    }
    activate_window(w);
    if let Some(trace) = trace {
        window_state(w, trace, "window_state");
        // GPUI's next frame is an observable milestone, not a claim about
        // when the compositor presented the selected item to the monitor.
        cx.on_next_frame(w, move |_, w, _| window_state(w, trace, "next_frame"));
    }
}

impl Browser {
    pub(super) fn sync_shell_location(&mut self) {
        let tab = self.panels[self.active].tab();
        let available = self.can_route()
            && !self.space.visible
            && tab.archive.is_none()
            && tab.query.is_empty()
            && tab.error.is_none()
            && !(tab.busy && tab.path.ancestors().any(archive_ui::supported));
        self.shell.publish(available.then_some(tab.path.as_path()));
    }

    fn shell_select(
        &mut self,
        token: u64,
        path: &Path,
        trace: Trace,
        select: bool,
        w: &mut Window,
        cx: &mut Cx,
    ) -> bool {
        // Navigation may have overtaken a queued COM callback.
        self.sync_shell_location();
        if !self.shell.matches(token)
            || !path.parent().is_some_and(|dir| same_folder(&self.tab().path, dir))
        {
            return false;
        }
        let request = Request {
            trace: Some(trace),
            dir: Some(self.tab().path.clone()),
            item: Some(path.to_owned()),
            ..Default::default()
        };
        self.receive_path(&request, select, None, w, cx);
        activate_location(w, cx, Some(trace));
        true
    }

    pub(super) fn integration_settings(&mut self, w: &mut Window, cx: &mut Cx) {
        self.open_settings(SettingsPage::Windows, w, cx);
    }

    pub(super) fn apply_integration(&mut self, restore: bool, w: &mut Window, cx: &mut Cx) {
        if self.menu_busy {
            return;
        }
        let had_menu = reg::read().context;
        let result = if restore { reg::restore() } else { reg::apply(&self.integration) };
        if let Err(reason) = result {
            self.integration_notice = reason;
            cx.notify();
            return;
        }
        if restore {
            self.integration = Options::default();
        }
        host::changed(&self.integration);
        let enable = self.integration.context;
        self.settings.original = Some(self.integration.clone());
        if !enable && !had_menu && !self.menu_retry {
            self.dismiss(w, cx);
            self.info(if restore {
                crate::tr!("已還原 Windows 整合設定。", "Windows 連携の設定を元に戻しました。", "Windows integration settings restored.")
            } else if self.integration.resident() {
                crate::tr!(
                    "已套用 Windows 整合。關閉視窗後，可從系統匣結束 AlderFlow。",
                    "Windows 連携を適用しました。ウィンドウを閉じた後はシステムトレイから AlderFlow を終了できます。",
                    "Windows integration applied. After closing the window, you can quit AlderFlow from the system tray."
                )
            } else {
                crate::tr!("已套用 Windows 整合設定。", "Windows 連携の設定を適用しました。", "Windows integration settings applied.")
            });
            cx.notify();
            return;
        }

        self.menu_busy = true;
        self.integration_notice.clear();
        cx.notify();
        let task = cx.background_spawn(async move { crate::integration::menu::configure(enable) });
        cx.spawn_in(w, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, w, cx| {
                use crate::integration::menu::MenuResult;
                this.menu_busy = false;
                this.menu_retry = result.is_err();
                match result {
                    Ok(state) => {
                        this.dismiss(w, cx);
                        this.info(match state {
                            MenuResult::Registered =>
                                crate::tr!(
                                    "已註冊 Windows 11 右鍵選單。若第一層尚未顯示，請登出 Windows 後再登入。",
                                    "Windows 11 の右クリックメニューに登録しました。最上位に表示されない場合は、Windows からサインアウトして再度サインインしてください。",
                                    "Windows 11 context menu registered. If it’s missing from the top level, sign out of Windows and back in."
                                ),
                            MenuResult::Classic => crate::tr!(
                                "已啟用傳統右鍵選單。",
                                "従来の右クリックメニューを有効にしました。",
                                "Classic context menu enabled."
                            ),
                            MenuResult::Disabled if restore => crate::tr!(
                                "已還原 Windows 整合設定。",
                                "Windows 連携の設定を元に戻しました。",
                                "Windows integration settings restored."
                            ),
                            MenuResult::Disabled => crate::tr!(
                                "已關閉 AlderFlow 右鍵選單。",
                                "AlderFlow の右クリックメニューを無効にしました。",
                                "AlderFlow context menu disabled."
                            ),
                        });
                    }
                    Err(reason) => {
                        let note = if enable {
                            crate::tr!(
                                "已套用傳統選單，但未完成 Windows 11 第一層選單註冊。可按「重試註冊」。",
                                "従来のメニューを適用しましたが、Windows 11 の最上位メニューへの登録は未完了です。「登録を再試行」を押してください。",
                                "The classic menu is enabled, but Windows 11 top-level registration is incomplete. Click “Retry registration”."
                            )
                        } else {
                            crate::tr!(
                                "已關閉選單，但未完整移除擴充套件。可按「重試移除」。",
                                "メニューを無効にしましたが、拡張機能の削除は未完了です。「削除を再試行」を押してください。",
                                "The menu is disabled, but the extension wasn’t fully removed. Click “Retry removal”."
                            )
                        };
                        this.integration_notice = format!("{note}\n{reason}");
                    }
                }
                cx.notify();
            });
        }).detach();
    }

    fn tab_at_path(&self, path: &Path) -> Option<(usize, usize)> {
        for p in [self.active, 1 - self.active] {
            let pane = &self.panels[p];
            for idx in std::iter::once(pane.at).chain(0..pane.tabs.len()) {
                let t = &pane.tabs[idx];
                if t.archive.is_none() && t.query.is_empty() && same_folder(&t.path, path) {
                    return Some((p, idx));
                }
            }
        }
        None
    }
    fn can_route(&self) -> bool {
        self.dialog.is_none()
            && self.rename_panel.is_none()
            && self.marquee.is_none()
            && self.space.confirm.is_none()
            && self.space.review.draft.is_none()
            && self.space.review.preview.is_none()
    }
    fn receive_path(
        &mut self,
        r: &Request,
        show_item: bool,
        ready: Option<mpsc::SyncSender<bool>>,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        if r.settings {
            if self.can_route() {
                self.integration_settings(w, cx);
            }
            return;
        }
        let Some(dir) = &r.dir else {
            return;
        };
        self.route_generation = self.route_generation.wrapping_add(1);
        self.show_files(w, cx);
        let matched = if r.right.is_none() {
            self.tab_at_path(dir)
        } else {
            None
        };
        let item = r.item.as_deref().filter(|_| show_item);
        if let Some(trace) = r.trace {
            trace.note("route", format!(
                "existing_tab={} requested_item={} select={}",
                matched.is_some(), r.item.is_some(), item.is_some(),
            ));
        }
        let mut pending = true;
        if let Some((pane, idx)) = matched {
            let switched = self.active != pane || self.panels[pane].at != idx;
            self.active = pane;
            self.panels[pane].at = idx;
            let width = self.pane_width(f32::from(w.viewport_size().width));
            let tab = self.tab_mut();
            let resolving = tab.busy && tab.reveal_program.is_some();
            let busy = tab.busy;
            let failed = tab.error.is_some();
            tab.clear();
            let found = item.is_some_and(|path| tab.reveal(path, width));
            if let Some(trace) = r.trace {
                trace.note("lookup", format!("found={found} busy={busy} switched={switched}"));
            }
            pending = !found && (item.is_some() || busy || failed || switched);
            // A repeated click on a visible file should neither cancel a scan
            // nor wait for disk space, sorting, or a second directory listing.
            // A missing download may have arrived after an older scan started.
            let missing = item.is_some() && !found;
            if (missing && !resolving) || (!busy && (switched || failed)) {
                self.load(pane, cx);
            }
        } else {
            if r.right.is_some() {
                self.active = 0;
                self.single = false;
            }
            self.extra(dir.clone(), cx);
        }
        if let Some(right) = &r.right {
            self.active = 1;
            self.extra(right.clone(), cx);
        }
        self.activate(self.active, w, cx);
        if pending {
            let width = self.pane_width(f32::from(w.viewport_size().width));
            self.tab_mut().reveal_program = item.map(|path| (path.to_owned(), width));
            self.tab_mut().handoff = ready;
            self.tab_mut().location_trace = r.trace;
            if let Some(trace) = r.trace {
                trace.mark("listing_wait");
            }
        } else {
            if let Some(trace) = r.trace {
                let outcome = if item.is_some() { "selected" } else { "folder" };
                trace.note("selection_done", format!("source=cache outcome={outcome}"));
            }
            if let Some(reply) = ready {
                let _ = reply.send(true);
            }
        }
        self.sync_shell_location();
        cx.notify();
    }
}
fn windows_in_order(cx: &App) -> Vec<WindowHandle<Browser>> {
    let mut list = cx.window_stack().unwrap_or_default();
    for handle in cx.windows() {
        if !list.iter().any(|h| h.window_id() == handle.window_id()) {
            list.push(handle);
        }
    }
    list.into_iter()
        .filter_map(|h| h.downcast::<Browser>())
        .collect()
}

fn create_window(
    cx: &mut App,
    quiet: bool,
    extra: bool,
    request: &Request,
) -> Task<anyhow::Result<WindowHandle<Browser>>> {
    let (mut panes, locations, mut session) = super::initial_panes();
    if extra && let Some(dir) = &request.dir {
        panes[0] = Pane {
            at: 0,
            tabs: vec![Tab::new(dir.clone())],
        };
        session.focused = 0;
        session.single = true;
    }
    let mut s = size(px(1290.), px(795.));
    if let Some(display) = cx.primary_display() {
        let a = display.bounds().size;
        s.width = s.width.min(a.width * 0.94);
        s.height = s.height.min(a.height * 0.89);
    }
    let opts = WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some("AlderFlow".into()),
            ..Default::default()
        }),
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, s, cx))),
        window_min_size: Some(size(px(850.), px(510.))),
        focus: !quiet,
        show: !quiet,
        ..Default::default()
    };
    cx.open_window(opts, move |win, cx| {
        cx.new(|cx| Browser::new(panes, locations, session, win, cx))
    })
}

pub(crate) fn run(rx: async_channel::Receiver<Event>) {
    gpui_platform::application()
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            input::init(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() && !host::resident() {
                    cx.quit();
                }
            })
            .detach();
            cx.spawn(async move |app| {
                let mut options = reg::read();
                while let Ok(event) = rx.recv().await {
                    match event {
                        Event::Warning(message) => {
                            crate::integration::alert(&message);
                        }
                        Event::Reload => {
                            options = reg::read();
                            for h in app.update(|cx| windows_in_order(cx)) {
                                let _ = h.update(app, |this, _, _| {
                                    this.shell.configure(&options);
                                    this.sync_shell_location();
                                });
                            }
                            app.update(|cx| {
                                if cx.windows().is_empty() && !host::resident() {
                                    cx.quit();
                                }
                            });
                        }
                        Event::Exit => {
                            let handles = app.update(|cx| windows_in_order(cx));
                            let mut blocked = false;
                            for h in &handles {
                                if h.update(app, |this, w, cx| {
                                    if this.pending > 0 || !this.can_route() {
                                        activate_window(w);
                                        this.error(crate::tr!(
                                            "請完成檔案工作或關閉對話框，再從系統匣結束。",
                                            "ファイル操作を完了するかダイアログを閉じてから、システムトレイで終了してください。",
                                            "Finish file operations or close the dialog before quitting from the system tray."
                                        ));
                                        cx.notify();
                                        true
                                    } else {
                                        false
                                    }
                                })
                                .unwrap_or(false)
                                {
                                    blocked = true;
                                    break;
                                }
                            }
                            if !blocked {
                                for (i, h) in handles.iter().enumerate() {
                                    let _ = h.update(app, |this, _, cx| {
                                        if i == 0 {
                                            let _ = this.snapshot(cx).write();
                                        }
                                        if let Some(task) = &this.space.task {
                                            task.cancel();
                                        }
                                    });
                                }
                                app.update(|cx| cx.quit());
                                break;
                            }
                        }
                        Event::ShellSelect(token, path, trace) => {
                            trace.mark("ui_received");
                            let mut handled = false;
                            for h in app.update(|cx| windows_in_order(cx)) {
                                if h.update(app, |this, w, cx| {
                                    this.shell_select(token, &path, trace, options.select, w, cx)
                                }).unwrap_or(false) {
                                    handled = true;
                                    break;
                                }
                            }
                            if !handled {
                                trace.mark("view_unavailable");
                            }
                        }
                        Event::Open(req, receipt) => {
                            let trace = req.trace;
                            if let Some(trace) = trace {
                                trace.mark("ui_received");
                            }
                            let quiet = receipt.is_some();
                            if quiet && !options.redirect {
                                if let Some(trace) = trace {
                                    trace.mark("redirect_disabled");
                                }
                                continue;
                            }
                            let handles = app.update(|cx| windows_in_order(cx));
                            let mut chosen = None;
                            if req.dir.is_none() {
                                chosen = handles.first().copied();
                            } else {
                                for h in &handles {
                                    let (free, existing) = h
                                        .update(app, |this, _, _| {
                                            (
                                                this.can_route(),
                                                req.dir
                                                    .as_deref()
                                                    .and_then(|p| this.tab_at_path(p))
                                                    .is_some(),
                                            )
                                        })
                                        .unwrap_or_default();
                                    if free && chosen.is_none() {
                                        chosen = Some(*h);
                                    }
                                    if free && existing {
                                        chosen = Some(*h);
                                        break;
                                    }
                                }
                            }
                            if let Some(trace) = trace {
                                trace.mark(if chosen.is_some() { "reuse_window" } else { "create_window" });
                            }
                            let target = if let Some(h) = chosen {
                                h
                            } else {
                                let extra = !handles.is_empty();
                                let opening =
                                    app.update(|cx| create_window(cx, quiet, extra, &req));
                                match opening.await {
                                    Ok(window) => window,
                                    Err(e) => {
                                        if let Some(trace) = trace {
                                            trace.mark("create_failed");
                                        }
                                        crate::integration::alert(&crate::tf!(
                                            "無法開啟 AlderFlow 視窗\n{e}",
                                            "AlderFlow ウィンドウを開けません\n{e}",
                                            "Couldn’t open the AlderFlow window.\n{e}"
                                        ));
                                        if handles.is_empty() && !host::resident() {
                                            app.update(|cx| cx.quit());
                                        }
                                        continue;
                                    }
                                }
                            };
                            let (ready, done) = match receipt {
                                Some(h) => (Some(h.ready), Some(h.done)),
                                None => (None, None),
                            };
                            let routed = target.update(app, |this, w, cx| {
                                if chosen.is_none() {
                                    this.shell.configure(&options);
                                } else if !quiet && req.item.is_none() && req.right.is_none()
                                    && let (Some(dir), Some(trace)) = (req.dir.as_deref(), trace)
                                {
                                    this.shell.external_open(dir, trace);
                                }
                                this.receive_path(&req, options.select, ready, w, cx);
                                this.sync_shell_location();
                                if !quiet {
                                    activate_location(w, cx, trace);
                                } else if let Some(trace) = trace {
                                    trace.mark("gate_wait");
                                }
                                (this.route_generation, this.tab().id)
                            });
                            if routed.is_err() && let Some(trace) = trace {
                                trace.mark("route_failed");
                            }
                            if let Some(done) = done
                                && let Ok((generation, tab)) = routed
                            {
                                app.spawn(async move |cx| {
                                    // Wait for the final Explorer decision, not a fixed delay.
                                    // A stalled Shell RPC must not strand a hidden window.
                                    use std::future::{Future, poll_fn};
                                    use std::pin::pin;
                                    let mut decision = pin!(done.recv());
                                    let mut timeout = pin!(cx.background_executor()
                                        .timer(Duration::from_millis(1500)));
                                    let gate = poll_fn(|task| {
                                        if let std::task::Poll::Ready(result) = decision.as_mut().poll(task) {
                                            std::task::Poll::Ready(if result.is_ok() {
                                                "gate_released"
                                            } else {
                                                "gate_disconnected"
                                            })
                                        } else {
                                            timeout.as_mut().poll(task).map(|_| "gate_timeout")
                                        }
                                    }).await;
                                    if let Some(trace) = trace {
                                        trace.mark(gate);
                                    }
                                    let activated = target.update(cx, |this, w, cx| {
                                        if this.route_generation == generation
                                            && this.tab().id == tab
                                            && req.dir.as_deref().is_some_and(|dir| {
                                                same_folder(&this.tab().path, dir)
                                            })
                                        {
                                            activate_location(w, cx, trace);
                                        } else if let Some(trace) = trace {
                                            trace.mark("superseded");
                                        }
                                    });
                                    if activated.is_err() && let Some(trace) = trace {
                                        trace.mark("window_closed");
                                    }
                                })
                                .detach();
                            }
                        }
                    }
                }
            })
            .detach();
        });
}
