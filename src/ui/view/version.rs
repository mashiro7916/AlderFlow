use super::*;
use super::dialogs::modal_action;
use super::settings::choice;
use super::integration_view::switch_row;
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
        let newer_versions_only = self.prefs.newer_versions_only;
        let token = Arc::new(());
        self.settings.update = UpdateState::Checking(token.clone());
        let request = cx.background_spawn(async move { github::check(channel, newer_versions_only) });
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
            Some(crate::tr!(
                "仍有背景工作在進行，請等工作完成後再更新。",
                "バックグラウンド処理が完了してから更新してください。",
                "Wait for background tasks to finish before updating."
            ))
        } else if self.space.running() {
            Some(crate::tr!(
                "空間分析或索引工作尚未結束，請等工作完成後再更新。",
                "容量分析またはインデックス処理が完了してから更新してください。",
                "Wait for disk usage analysis or indexing to finish before updating."
            ))
        } else if cx.windows().len() > 1 {
            Some(crate::tr!(
                "請先關閉其他 AlderFlow 視窗，再從這個視窗更新。",
                "他の AlderFlow ウィンドウをすべて閉じてから、このウィンドウで更新してください。",
                "Close all other AlderFlow windows, then update from this window."
            ))
        } else if self.settings.original.as_ref().is_some_and(|s| *s != self.integration) {
            Some(crate::tr!(
                "Windows 整合有尚未套用的變更，請先套用或捨棄後再更新。",
                "Windows 連携の変更を適用または破棄してから更新してください。",
                "Apply or discard pending Windows integration changes before updating."
            ))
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
                        .map_err(|e| crate::tf!(
                            "無法儲存目前設定，已停止更新。{e}",
                            "現在の設定を保存できないため、更新を中止しました。{e}",
                            "Couldn’t save current settings. The update stopped. {e}"
                        ))?;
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
            crate::tr!("攜帶版", "ポータブル版", "Portable")
        } else if crate::storage::installed() {
            crate::tr!("安裝版", "インストール版", "Installed")
        } else {
            crate::tr!("本機執行檔", "ローカル実行ファイル", "Local executable")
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
                .child(minor(crate::tf!(
                    "目前執行{}　·　Windows x64　·　{profile}",
                    "実行中のバージョン　{}　·　Windows x64　·　{profile}",
                    "Running {} · Windows x64 · {profile}", installed.label())).mt_1()));
        if !matches!(state, Checking(_) | Downloading { .. }) {
            let label = match state {
                Failed(_) => crate::tr!("重試", "再試行", "Retry"),
                Offered(_) => crate::tr!("重新檢查", "再確認", "Check again"),
                _ => crate::tr!("檢查更新", "更新を確認", "Check for updates"),
            };
            header = header.child(modal_action("check-version", None)
                .child(label)
                .on_click(cx.listener(|this, _, _, cx| this.check_version(cx))));
        }
        let mut channels = line().w_full().gap_2().pt_3()
            .child(div().flex_shrink_0().font_weight(FontWeight::SEMIBOLD).child(crate::tr!(
                "更新頻道",
                "更新チャネル",
                "Update channel"
            )));
        if state.downloading() {
            channels = channels.child(minor(crate::tf!(
                "{target}（下載期間無法變更）",
                "{target}（ダウンロード中は変更できません）",
                "{target} (locked during download)"
            )));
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
            body = body.child(message(crate::tr!(
                "開發版提供測試中的功能，可能較不穩定。",
                "開発版にはテスト中の機能が含まれるため、動作が不安定な場合があります。",
                "Development builds include experimental features and may be less stable."
            ), SECONDARY).mt_2());
        }
        if !state.downloading() {
            body = body.child(
                switch_row(
                    "newer-versions-only",
                    crate::tr!("只顯示較新的版本", "新しいバージョンのみ表示", "Only show newer versions"),
                    crate::tr!(
                        "切換頻道時也會略過舊版。若要切回較舊的版本，請關閉此選項再檢查更新。",
                        "チャネルを切り替えても旧版は表示されません。旧版に戻すには、オフにして更新を確認してください。",
                        "Older releases are hidden even when switching channels. To go back, turn this off and check again."
                    ),
                    self.prefs.newer_versions_only,
                )
                .mt_2()
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.settings.update.downloading() {
                        return;
                    }
                    this.prefs.newer_versions_only = !this.prefs.newer_versions_only;
                    // Drop the previous offer or request token before applying a new filter.
                    this.settings.update = UpdateState::Idle;
                    this.save_preferences(cx);
                })),
            );
        }
        let mut status = div().w_full().pt_3();
        status = match state {
            Idle => status.child(message(crate::tf!(
                "按「檢查更新」查詢最新{target}。確認後才會下載並重新啟動。",
                "「更新を確認」で最新の{target}を確認できます。ダウンロードと再起動は承認後に行います。",
                "Click “Check for updates” to find the latest {target} release. Download and restart require your confirmation."
            ), MUTED)),
            Checking(_) => status.child(message(crate::tf!(
                "正在向 GitHub 查詢最新{target}…",
                "GitHub で最新の{target}を確認しています…",
                "Checking GitHub for the latest {target} release…"
            ), TEAL)),
            NoRelease => status.child(message(crate::tf!(
                "目前尚未發布{target}。",
                "{target}はまだ公開されていません。",
                "No releases on the {target} channel yet."
            ), SECONDARY)),
            Current => status.child(message(crate::tf!(
                "目前沒有較新的{target}。",
                "現在より新しい{target}はありません。",
                "No newer release is available on the {target} channel."
            ), SUCCESS)),
            Failed(reason) => status.child(message(reason.clone(), RED)),
            Downloading { release, percent, .. } => {
                let title = if *percent == 100 {
                    crate::tr!(
                        "正在核對檔案並準備重新啟動…",
                        "ファイルを確認し、再起動の準備をしています…",
                        "Checking files and preparing to restart…"
                    ).to_owned()
                } else {
                    crate::tf!(
                        "正在下載{target} v{}　{}%　共 {}",
                        "{target} v{} をダウンロード中　{}%　合計 {}",
                        "Downloading {target} v{} · {}% of {}", release.version, percent, format_bytes(release.size))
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
                        .child(crate::tr!("稍後再說", "後で", "Later"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.settings.update = Idle;
                            cx.notify();
                        })),
                );
                if blocked.is_none() {
                    actions = actions.child(modal_action("update-start", Some(TEAL))
                        .child(if switching { crate::tr!("下載並切換版本", "ダウンロードして切り替え", "Download and switch") } else { crate::tr!(
                            "下載並重新啟動",
                            "ダウンロードして再起動",
                            "Download and restart"
                        ) })
                        .on_click(cx.listener(|this, _, _, cx| this.download_version(cx))));
                }
                let question = if switching {
                    crate::tf!(
                        "要從{} v{version} 切換至{target} v{} 嗎？",
                        "{} v{version} から{target} v{} に切り替えますか？",
                        "Switch from {} v{version} to {target} v{}?", installed.label(), release.version)
                } else {
                    crate::tf!("要更新至{target} v{} 嗎？", "{target} v{} に更新しますか？", "Update to {target} v{}?", release.version)
                };
                status = status
                    .child(div().font_weight(FontWeight::SEMIBOLD).text_size(px(15.)).child(question))
                    .when(release.is_downgrade, |d| {
                        d.child(message(crate::tr!(
                            "這會安裝較舊的版本，部分功能可能無法使用。",
                            "旧版に戻すと、一部の機能が使えなくなる場合があります。",
                            "This installs an older version. Some features may no longer be available."
                        ), SECONDARY).mt_2())
                    })
                    .child(message(crate::tf!(
                        "下載大小 {}。更新會重新啟動 AlderFlow，保留設定、索引和 Windows 整合。",
                        "ダウンロードサイズは {} です。AlderFlow は再起動し、設定、インデックス、Windows 連携は保持されます。",
                        "The download is {}. AlderFlow will restart and keep your settings, indexes and Windows integration.", format_bytes(release.size)), MUTED).mt_2())
                    .child(message(crate::tr!(
                        "內建更新會更新主程式與選單元件。更新啟動器或解除安裝程式時，請用同版安裝檔覆蓋安裝。攜帶版請保留資料目錄，更新 ZIP 中的程式檔。",
                        "本体とメニューはここで更新できます。起動用プログラムとアンインストーラーは同じ版のセットアップで上書きしてください。ポータブル版はデータを残し、ZIP 内のプログラムを置き換えてください。",
                        "This updates the app and menu helper. Run the matching installer to refresh the launcher and uninstaller. For portable copies, keep your data folder and replace the program files from the ZIP."
                    ), MUTED).mt_2())
                    .when(!self.basket.is_empty(), |d| d.child(message(crate::tr!(
                        "重新啟動會清空暫存籃清單，原始檔案不受影響。",
                        "再起動するとバスケットの一覧が空になります。元のファイルは残ります。",
                        "Restarting clears the Basket list. Your original files stay in place."
                    ), SECONDARY).mt_1()));
                if let Some(reason) = blocked {
                    status = status.child(message(reason, RED).mt_2());
                }
                status = status.child(actions);
                let notes = release.notes.text(self.prefs.language);
                if !notes.trim().is_empty() {
                    status = status
                        .child(div().mt_4().mb_1().font_weight(FontWeight::SEMIBOLD).child(crate::tr!(
                            "更新內容",
                            "更新内容",
                            "Release notes"
                        )))
                        .child(message(notes.to_owned(), SECONDARY).overflow_hidden());
                }
                status
            }
        };
        body = body.child(status);
        body
    }
}
