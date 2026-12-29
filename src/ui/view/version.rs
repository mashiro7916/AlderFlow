use super::*;
use super::dialogs::modal_action;
use super::settings::choice;
use crate::update::{self, github::{self, Channel, Check, Release}};

#[derive(Default)]
pub(in crate::ui) enum UpdateState {
    #[default]
    Idle,
    Checking(Arc<()>),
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
        if matches!(self, Self::Checking(_)) {
            *self = Self::Idle;
        } else if let Self::Downloading { cancel, release, .. } = self {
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
    fn select_update_channel(&mut self, channel: Channel, cx: &mut Cx) {
        if self.settings.update.downloading() || channel == self.prefs.update_channel {
            return;
        }
        self.prefs.update_channel = channel;
        self.settings.update = UpdateState::Idle;
        self.save_preferences(cx);
    }

    fn check_version(&mut self, cx: &mut Cx) {
        if matches!(self.settings.update, UpdateState::Checking(_) | UpdateState::Downloading { .. }) {
            return;
        }
        let channel = self.prefs.update_channel;
        let token = Arc::new(());
        self.settings.update = UpdateState::Checking(token.clone());
        let request = cx.background_spawn(async move { github::check(channel) });
        cx.spawn(async move |this, cx| {
            let result = request.await;
            let _ = this.update(cx, |this, cx| {
                // Even switching away and back must invalidate the previous check.
                if !matches!(&this.settings.update, UpdateState::Checking(active)
                    if Arc::ptr_eq(active, &token))
                {
                    return;
                }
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
            "本機執行檔"
        };
        let version = github::VERSION;
        let installed = Channel::installed();
        let channel = self.prefs.update_channel;
        let target = channel.label();
        let switching = channel != installed;
        let state = &self.settings.update;
        let mut header = line()
            .w_full().gap_3().pb_4().border_b_1().border_color(rgb(BORDER))
            .child(div().flex_1().min_w_0()
                .child(div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD)
                    .child(format!("AlderFlow  v{version}")))
                .child(minor(format!("目前執行{}　·　Windows x64　·　{profile}", installed.label())).mt_1()));
        if !matches!(state, Checking(_) | Downloading { .. }) {
            let label = match state {
                Failed(_) => "重試",
                Offered(_) => "重新檢查",
                _ => "檢查更新",
            };
            header = header.child(modal_action("check-version", None)
                .child(label)
                .on_click(cx.listener(|this, _, _, cx| this.check_version(cx))));
        }
        let mut channels = line().w_full().gap_2().pt_3()
            .child(div().flex_shrink_0().font_weight(FontWeight::SEMIBOLD).child("更新頻道"));
        if state.downloading() {
            channels = channels.child(minor(format!("{target}（下載期間無法變更）")));
        } else {
            for (i, option) in [Channel::Stable, Channel::Develop].into_iter().enumerate() {
                channels = channels.child(
                    choice("update-channel", i, option.label(), option == channel)
                        .on_click(cx.listener(move |this, _, _, cx| this.select_update_channel(option, cx))),
                );
            }
        }
        let mut body = div().p_2().pt_4().child(header).child(channels);
        if channel == Channel::Develop {
            body = body.child(message("開發版提供測試中的功能，可能較不穩定。", SECONDARY).mt_2());
        }
        let mut status = div().w_full().pt_3();
        status = match state {
            Idle => status.child(message(format!("按「檢查更新」查詢最新{target}。確認後才會下載並重新啟動。"), MUTED)),
            Checking(_) => status.child(message(format!("正在向 GitHub 查詢最新{target}…"), TEAL)),
            NoRelease => status.child(message(format!("目前尚未發布{target}。"), SECONDARY)),
            Current => status.child(message(format!("目前已是最新{target}。"), SUCCESS)),
            Failed(reason) => status.child(message(reason.clone(), RED)),
            Downloading { release, percent, .. } => {
                let title = if *percent == 100 {
                    "正在核對檔案並準備重新啟動…".to_owned()
                } else {
                    format!("正在下載{target} v{}　{}%　共 {}", release.version, percent, format_bytes(release.size))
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
                        .child(if switching { "下載並切換版本" } else { "下載並重新啟動" })
                        .on_click(cx.listener(|this, _, _, cx| this.download_version(cx))));
                }
                let question = if switching {
                    format!("要從{} v{version} 切換至{target} v{} 嗎？", installed.label(), release.version)
                } else {
                    format!("要更新至{target} v{} 嗎？", release.version)
                };
                status = status
                    .child(div().font_weight(FontWeight::SEMIBOLD).text_size(px(15.)).child(question))
                    .when(switching && channel == Channel::Stable, |d| {
                        d.child(message("穩定版的版本號可能較低。較舊的版本可能無法從設定切回開發版。", SECONDARY).mt_2())
                    })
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
