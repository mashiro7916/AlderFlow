use super::*;
use crate::integration::{Event, Options, Request, host, reg};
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

impl Browser {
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
        self.show_files(w, cx);
        let matched = if r.right.is_none() {
            self.tab_at_path(dir)
        } else {
            None
        };
        if let Some((pane, idx)) = matched {
            self.active = pane;
            self.panels[pane].at = idx;
            self.tab_mut().clear();
            self.load(pane, cx);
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
        let width = f32::from(w.viewport_size().width);
        let pane = self.pane_width(width);
        if show_item && let Some(item) = &r.item {
            self.tab_mut().reveal_program = Some((item.clone(), pane));
        }
        self.tab_mut().handoff = ready;
        cx.notify();
    }
}
fn same_folder(a: &Path, b: &Path) -> bool {
    a == b
        || a.components()
            .map(|p| p.as_os_str())
            .zip(b.components().map(|p| p.as_os_str()))
            .all(|(x, y)| x.eq_ignore_ascii_case(y))
            && a.components().count() == b.components().count()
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
                        Event::Open(req, receipt) => {
                            let quiet = receipt.is_some();
                            if quiet && !options.redirect {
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
                            let target = if let Some(h) = chosen {
                                h
                            } else {
                                let extra = !handles.is_empty();
                                let opening =
                                    app.update(|cx| create_window(cx, quiet, extra, &req));
                                match opening.await {
                                    Ok(window) => window,
                                    Err(e) => {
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
                            let (ready, loaded) = mpsc::sync_channel(1);
                            let routed = target
                                .update(app, |this, w, cx| {
                                    this.receive_path(
                                        &req,
                                        options.select,
                                        quiet.then_some(ready),
                                        w,
                                        cx,
                                    );
                                    if !quiet {
                                        activate_window(w);
                                    }
                                })
                                .is_ok();
                            if let Some(reply) = receipt
                                && routed
                            {
                                app.spawn(async move |cx| {
                                    let wait = cx.background_executor().spawn(async move {
                                        loaded
                                            .recv_timeout(Duration::from_millis(1000))
                                            .unwrap_or(false)
                                    });
                                    let success = wait.await;
                                    let _ = reply.send(success);
                                    // Let the Windows worker make its final foreground/selection
                                    // decision before putting this view in front of Explorer.
                                    cx.background_executor()
                                        .timer(Duration::from_millis(210))
                                        .await;
                                    let _ = target.update(cx, |_, w, _| activate_window(w));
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
