use super::*;
use super::dialogs::modal_action;
use crate::update::{self, github::{self, Check, Release}};

#[derive(Default)]
pub(in crate::ui) enum UpdateState {
    #[default]
    Idle,
    Checking,
    NoRelease,
    Current,
    Offered(Release),
    Downloading { release: Release, cancel: Arc<AtomicBool>, percent: u8 },
    Failed(String),
}

impl UpdateState {
    pub(super) fn downloading(&self) -> bool {
        matches!(self, Self::Downloading { .. })
    }

    pub(in crate::ui) fn cancel(&mut self) {
        if let Self::Downloading { cancel, release, .. } = self {
            cancel.store(true, Ordering::Release);
            *self = Self::Offered(release.clone());
        }
    }
}

impl Drop for SettingsState {
    fn drop(&mut self) {
        self.update.cancel();
    }
}

fn message(text: impl Into<SharedString>, color: u32) -> Div {
    div().w_full().text_size(px(13.)).text_color(rgb(color))
        .line_height(px(21.)).child(text.into())
}

impl Browser {
    fn check_version(&mut self, cx: &mut Cx) {
        if matches!(self.settings.update, UpdateState::Checking | UpdateState::Downloading { .. }) {
            return;
        }
        self.settings.update = UpdateState::Checking;
        let request = cx.background_spawn(async { github::check() });
        cx.spawn(async move |this, cx| {
            let result = request.await;
            let _ = this.update(cx, |this, cx| {
                this.settings.update = match result {
                    Ok(Check::NoRelease) => UpdateState::NoRelease,
                    Ok(Check::Current) => UpdateState::Current,
                    Ok(Check::Available(release)) => UpdateState::Offered(release),
                    Err(reason) => UpdateState::Failed(reason),
                };
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn update_blocker(&self, cx: &App) -> Option<&'static str> {
        if self.pending != 0 || self.menu_busy || self.lock_panel.busy {
            Some("仍有背景工作在進行，請等工作完成後再更新。")
        } else if self.space.running() {
            Some("空間分析或索引工作尚未結束，請等工作完成後再更新。")
        } else if cx.windows().len() > 1 {
            Some("請先關閉其他 AlderFlow 視窗，再從這個視窗更新。")
        } else if self.settings.original.as_ref().is_some_and(|s| *s != self.integration) {
            Some("Windows 整合有尚未套用的變更，請先套用或捨棄後再更新。")
        } else {
            None
        }
    }

    fn download_version(&mut self, cx: &mut Cx) {
        let UpdateState::Offered(release) = &self.settings.update else { return };
        if self.update_blocker(cx).is_some() {
            cx.notify();
            return;
        }
        let release = release.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        self.settings.update = UpdateState::Downloading {
            release: release.clone(), cancel: cancel.clone(), percent: 0,
        };
        let stop = cancel.clone();
        let (send, progress) = async_channel::unbounded::<u8>();
        let download = cx.background_spawn(async move {
            let last = std::cell::Cell::new(0);
            update::prepare(&release, |bytes| {
                let value = (bytes.saturating_mul(100) / release.size.max(1)).min(100) as u8;
                if value != last.replace(value) {
                    let _ = send.try_send(value);
                }
                !stop.load(Ordering::Acquire)
            })
        });
        cx.spawn(async move |this, cx| {
            while let Ok(value) = progress.recv().await {
                if cancel.load(Ordering::Acquire) { break; }
                let _ = this.update(cx, |this, cx| {
                    if let UpdateState::Downloading { percent, cancel: active, .. } = &mut this.settings.update
                        && Arc::ptr_eq(active, &cancel)
                    {
                        *percent = value;
                        cx.notify();
                    }
                });
            }
            let result = download.await;
            let _ = this.update(cx, |this, cx| {
                // A dismissal, cancellation or later download invalidates this request.
                if cancel.load(Ordering::Acquire)
                    || !matches!(&this.settings.update, UpdateState::Downloading { cancel: active, .. }
                        if Arc::ptr_eq(active, &cancel))
                    || !matches!(this.dialog, Some(Modal::Settings))
                    || this.settings.page != SettingsPage::Version
                {
                    return;
                }
                if this.update_blocker(cx).is_some() {
                    this.settings.update.cancel();
                    cx.notify();
                    return;
                }
                let result = result.and_then(|staged| {
                    this.snapshot(cx).write()
                        .map_err(|e| format!("無法儲存目前設定，已停止更新。{e}"))?;
                    staged.launch()
                });
                match result {
                    Ok(()) => cx.quit(),
                    Err(reason) => {
                        this.settings.update = UpdateState::Failed(reason);
                        cx.notify();
                    }
                }
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn version_preferences(&self, cx: &Cx) -> Div {
        use UpdateState::*;
        let profile = if crate::storage::portable() {
            "攜帶版"
        } else if crate::storage::installed() {
            "安裝版"
        } else {
            "開發版"
        };
        let version = env!("CARGO_PKG_VERSION");
        let state = &self.settings.update;
        let mut header = line()
            .w_full().gap_3().pb_4().border_b_1().border_color(rgb(BORDER))
            .child(div().flex_1().min_w_0()
                .child(div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD)
                    .child(format!("AlderFlow  v{version}")))
                .child(minor(format!("Windows x64　·　{profile}")).mt_1()));
        if !matches!(state, Checking | Downloading { .. }) {
            let label = match state {
                Failed(_) => "重試",
                Offered(_) => "重新檢查",
                _ => "檢查更新",
            };
            header = header.child(modal_action("check-version", None)
                .child(label)
                .on_click(cx.listener(|this, _, _, cx| this.check_version(cx))));
        }
        let mut body = div().p_2().pt_4().child(header);
        let mut status = div().w_full().pt_4();
        status = match state {
            Idle => status.child(message("按「檢查更新」查詢最新正式版。有新版時，會先詢問你是否要下載。", MUTED)),
            Checking => status.child(message("正在向 GitHub 查詢最新正式版…", TEAL)),
            NoRelease => status.child(message("目前尚未發布正式版。", SECONDARY)),
            Current => status.child(message("目前已是最新版本。", SUCCESS)),
            Failed(reason) => status.child(message(reason.clone(), RED)),
            Downloading { release, percent, .. } => {
                let title = if *percent == 100 {
                    "正在核對檔案並準備重新啟動…".to_owned()
                } else {
                    format!("正在下載 v{}　{}%　共 {}", release.version, percent, format_bytes(release.size))
                };
                status.child(message(title, TEAL))
                    .child(div().mt_3().w_full().h(px(6.)).rounded_full().overflow_hidden()
                        .bg(rgb(BORDER))
                        .child(div().h_full().w(relative(*percent as f32 / 100.)).bg(rgb(TEAL))))
            }
            Offered(release) => {
                let blocked = self.update_blocker(cx);
                let mut actions = line().gap_2().mt_3().child(
                    modal_action("update-later", None)
                        .child("稍後再說")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.settings.update = Idle;
                            cx.notify();
                        })),
                );
                if blocked.is_none() {
                    actions = actions.child(modal_action("update-start", Some(TEAL))
                        .child("下載並重新啟動")
                        .on_click(cx.listener(|this, _, _, cx| this.download_version(cx))));
                }
                status = status
                    .child(div().font_weight(FontWeight::SEMIBOLD).text_size(px(15.))
                        .child(format!("有新版本 v{}，要現在更新嗎？", release.version)))
                    .child(message(format!("下載大小 {}。更新會重新啟動 AlderFlow，保留設定、索引和 Windows 整合。", format_bytes(release.size)), MUTED).mt_2())
                    .when(!self.basket.is_empty(), |d| d.child(message("重新啟動會清空暫存籃清單，原始檔案不受影響。", SECONDARY).mt_1()));
                if let Some(reason) = blocked {
                    status = status.child(message(reason, RED).mt_2());
                }
                status = status.child(actions);
                if !release.notes.trim().is_empty() {
                    status = status
                        .child(div().mt_4().mb_1().font_weight(FontWeight::SEMIBOLD).child("更新內容"))
                        .child(message(release.notes.clone(), SECONDARY).overflow_hidden());
                }
                status
            }
        };
        body = body.child(status);
        body
    }
}
