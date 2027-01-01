use super::super::space_app::{List, Page, Task as ST};
use super::*;
use crate::space;
mod comparison_view;
mod space_lists;

fn stage_label(key: &str) -> &str {
    match key {
        "準備工作" => crate::tr!("準備工作", "準備中", "Preparing"),
        "載入上次索引" => crate::tr!("載入上次索引", "前回のインデックスを読み込み中", "Loading previous index"),
        "準備增量更新，讀取上次索引" => crate::tr!("準備增量更新，讀取上次索引", "差分更新の準備で前回のインデックスを読み込み中", "Loading previous index for incremental update"),
        "讀取容量快照" => crate::tr!("讀取容量快照", "使用量のスナップショットを読み込み中", "Reading usage snapshots"),
        "檢查整理清單與保留副本" => crate::tr!("檢查整理清單與保留副本", "整理リストと残すコピーを確認中", "Checking cleanup list and copies to keep"),
        "整理資料夾結構" => crate::tr!("整理資料夾結構", "フォルダー構造を整理中", "Organizing folder structure"),
        "彙整容量與搜尋索引" => crate::tr!("彙整容量與搜尋索引", "使用量を集計し、検索インデックスを作成中", "Calculating usage and building search index"),
        "彙總資料夾容量" => crate::tr!("彙總資料夾容量", "フォルダーの使用量を集計中", "Calculating folder sizes"),
        "排序索引資料" => crate::tr!("排序索引資料", "インデックスを並べ替え中", "Sorting index"),
        "確認整理清單中的一般檔案" => crate::tr!("確認整理清單中的一般檔案", "整理リストの通常ファイルを確認中", "Checking regular files in the cleanup list"),
        "準備儲存空間索引" => crate::tr!("準備儲存空間索引", "容量インデックスの保存を準備中", "Preparing to save disk usage index"),
        "提交索引變更" => crate::tr!("提交索引變更", "インデックスの変更を反映中", "Committing index changes"),
        "儲存空間索引" => crate::tr!("儲存空間索引", "容量インデックスを保存中", "Saving disk usage index"),
        "更新已移除項目的索引" => crate::tr!("更新已移除項目的索引", "削除済み項目のインデックスを更新中", "Updating index for removed items"),
        "儲存每日容量快照" => crate::tr!("儲存每日容量快照", "日次の使用量スナップショットを保存中", "Saving daily usage snapshot"),
        "準備磁碟索引" => crate::tr!("準備磁碟索引", "ドライブのインデックスを準備中", "Preparing drive index"),
        "讀取 NTFS 變更日誌" => crate::tr!("讀取 NTFS 變更日誌", "NTFS 変更ジャーナルを読み込み中", "Reading NTFS change journal"),
        "依 NTFS 變更日誌更新索引" => crate::tr!("依 NTFS 變更日誌更新索引", "NTFS 変更ジャーナルからインデックスを更新中", "Updating index from NTFS change journal"),
        "掃描資料夾與檔案" => crate::tr!("掃描資料夾與檔案", "フォルダーとファイルをスキャン中", "Scanning folders and files"),
        "依檔案大小分組" => crate::tr!("依檔案大小分組", "ファイルサイズでグループ化中", "Grouping files by size"),
        "整理前確認重複檔案" => crate::tr!("整理前確認重複檔案", "整理前に重複ファイルを確認中", "Checking duplicates before cleanup"),
        "檢查要刪除的檔案及配對檔案" => crate::tr!("檢查要刪除的檔案及配對檔案", "削除対象と一致するファイルを確認中", "Checking files to delete and their matches"),
        "區分圖片、影片與其他檔案" => crate::tr!("區分圖片、影片與其他檔案", "画像、動画、その他のファイルを分類中", "Classifying images, videos and other files"),
        "圖片特徵與構圖" => crate::tr!("圖片特徵與構圖", "画像の特徴と構図を分析中", "Analyzing image features and composition"),
        "影片粗取樣與候選片段精比" => crate::tr!("影片粗取樣與候選片段精比", "動画を粗くサンプリングし、候補区間を詳細比較中", "Sampling videos and comparing candidate clips"),
        "影片取樣與時間序列比對" => crate::tr!("影片取樣與時間序列比對", "動画をサンプリングし、時系列を比較中", "Sampling and comparing video sequences"),
        "檔案取樣、SHA-256 與逐位元組比對" => crate::tr!("檔案取樣、SHA-256 與逐位元組比對", "サンプリング、SHA-256、バイト単位で比較中", "Comparing samples, SHA-256 hashes and file bytes"),
        _ => key,
    }
}

fn chip(id: impl Into<ElementId>, text: impl Into<SharedString>, active: bool) -> Stateful<Div> {
    line()
        .id(id)
        .h(px(32.))
        .px(px(12.))
        .gap_1()
        .justify_center()
        .flex_shrink_0()
        .text_size(px(13.))
        .rounded_md()
        .border_1()
        .cursor_pointer()
        .border_color(rgb(if active { TEAL } else { CONTROL }))
        .bg(rgb(if active { TEAL } else { PAPER }))
        .text_color(rgb(if active { PAPER } else { INK }))
        .hover(move |d| {
            if active {
                d.opacity(0.87)
            } else {
                d.bg(rgb(HOVER))
            }
        })
        .child(text.into())
}
fn bar() -> Div {
    line()
        .w_full()
        .flex_shrink_0()
        .gap(px(6.))
        .h(px(36.))
        .overflow_hidden()
}
fn empty(label: impl Into<SharedString>) -> Div {
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_3()
        .child(icon("\u{e9d9}", DIM, 27.))
        .child(
            div()
                .text_size(px(13.))
                .text_color(rgb(MUTED))
                .child(label.into()),
        )
}
impl Browser {
    fn duplicate_delete_button(
        &self,
        target: usize,
        other: Option<usize>,
        cx: &Cx,
    ) -> Stateful<Div> {
        let s = &self.space;
        let button = line()
            .id(("delete-duplicate", target))
            .h(px(25.))
            .px_2()
            .rounded_md()
            .flex_shrink_0()
            .justify_center()
            .text_size(px(12.5))
            .border_1()
            .border_color(rgb(BORDER))
            .child(crate::tr!("刪除", "削除", "Delete"));
        if s.can_delete_duplicate(target, other) {
            button
                .text_color(rgb(RED))
                .cursor_pointer()
                .hover(|d| d.border_color(rgb(RED)).bg(rgb(PAPER)))
                .tooltip(tip(crate::tr!("將此檔案移到資源回收筒，操作前會先確認", "確認後、このファイルをごみ箱に移動します", "Move this file to the Recycle Bin after confirmation")))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.ask_delete_duplicate(target, other, cx)
                }))
        } else {
            let reason = if s.busy() || s.review.partial {
                crate::tr!("工作進行中或比對未完成，暫時無法刪除。", "作業中または比較が未完了のため、削除できません。", "Deletion is unavailable while a task is running or comparison is incomplete.")
            } else if s
                .data
                .rows
                .get(target)
                .is_some_and(|r| s.cfg.protected(&r.path))
            {
                crate::tr!("此檔案位於受保護的位置。", "このファイルは保護された場所にあります。", "This file is in a protected location.")
            } else {
                crate::tr!("此檔案無法安全刪除，請檢查整理清單及比對結果。", "安全に削除できません。整理リストと比較結果を確認してください。", "This file can’t be deleted safely. Check the cleanup list and comparison results.")
            };
            button
                .text_color(rgb(MUTED))
                .opacity(0.55)
                .tooltip(tip(reason))
                .on_click(|_, _, cx| cx.stop_propagation())
        }
    }

    pub(super) fn workspace_title(&self, width: f32, cx: &Cx) -> Div {
        let s = &self.space;
        let title = match s.page {
            Page::Find => crate::tr!("高速搜尋", "高速検索", "Quick search"),
            Page::Dups => crate::tr!("重複檔案", "重複ファイル", "Duplicates"),
            Page::Settings => crate::tr!("掃描設定", "スキャン設定", "Scan settings"),
            _ => crate::tr!("空間分析", "容量分析", "Disk usage"),
        };
        let mut row = line()
            .flex_1()
            .min_w_0()
            .gap_2()
            .px_3()
            .overflow_hidden()
            .when(s.page == Page::Settings, |d| {
                d.child(
                    line()
                        .id("settings-back")
                        .size(px(32.))
                        .rounded_md()
                        .cursor_pointer()
                        .justify_center()
                        .hover(|d| d.bg(rgb(HOVER)))
                        .tooltip(tip(crate::tr!("返回上一頁　Esc", "前のページに戻る　Esc", "Back　Esc")))
                        .child(icon("\u{e72b}", INK, 16.))
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.space_page(this.space.settings_return, w, cx);
                        })),
                )
            })
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex_shrink_0()
                    .child(title),
            )
            .child(div().flex_1().min_w_0());
        if s.saved_index && s.cfg.last > 0 && width >= 900. && !matches!(s.page, Page::Settings | Page::Find) {
            row = row.child(minor(crate::tf!("上次掃描 {}", "前回のスキャン {}", "Last scan {}", space::date(s.cfg.last))));
        }
        if s.page != Page::Settings {
            row = row.child(
                line()
                    .id("scan-settings")
                    .h(px(32.))
                    .px(px(8.))
                    .gap_1()
                    .rounded_md()
                    .cursor_pointer()
                    .flex_shrink_0()
                    .hover(|d| d.bg(rgb(HOVER)))
                    .tooltip(tip(crate::tr!("掃描範圍、排除位置與儲存設定", "スキャン範囲、除外場所、保存設定", "Scan scope, exclusions and storage")))
                    .child(icon("\u{e713}", INK, 16.))
                    .when(width >= 800., |d| d.child(minor(crate::tr!("掃描設定", "スキャン設定", "Scan settings")).text_color(rgb(SECONDARY))))
                    .on_click(cx.listener(|this, _, w, cx| this.space_page(Page::Settings, w, cx))),
            );
        }
        if space::DUPLICATE_ANALYSIS && s.page == Page::Settings {
            row = row.child(
                chip("media-settings", crate::tr!("效能與快取", "パフォーマンスとキャッシュ", "Performance and cache"), false)
                    .when(s.can_configure_compare(), |d| {
                        d.on_click(cx.listener(|this, _, w, cx| {
                            this.edit_compare_rules(w, cx);
                            this.space.review.editor_page = 2;
                            cx.notify();
                        }))
                    })
                    .when(!s.can_configure_compare(), |d| d.opacity(0.5)),
            );
        }
        row
    }

    fn analysis_tabs(&self, width: f32, cx: &Cx) -> Div {
        use Page::*;
        let s = &self.space;
        let compact = width < 628.;
        let can_scan = s.can_request_scan() && !s.cfg.roots.is_empty();
        let choose_scope = s.cfg.roots.is_empty() && !s.index_active() && !s.scan_queued;
        let show_scope = s.page == Home && (s.data.rows.is_empty() || s.scope_expanded);
        let can_pick = !s.busy() && s.confirm.is_none();
        let tabs = [
            (Home, crate::tr!("總覽", "概要", "Overview")),
            (Tree, crate::tr!("瀏覽", "参照", "Browse")),
            (Large, crate::tr!("清理", "整理", "Cleanup")),
            (History, crate::tr!("歷史", "履歴", "History")),
        ];
        let scan_label = if s.scan_queued {
            crate::tr!("等待掃描", "スキャン待ち", "Queued")
        } else if s.index_active() && !s.loading() {
            crate::tr!("掃描中", "スキャン中", "Scanning")
        } else if s.saved_index || !s.data.rows.is_empty() {
            crate::tr!("重新掃描", "再スキャン", "Rescan")
        } else {
            crate::tr!("開始掃描", "スキャン開始", "Start scan")
        };
        line()
            .w_full()
            .h(px(48.))
            .flex_shrink_0()
            .px(px(if compact { 8. } else { 16. }))
            .border_b_1()
            .border_color(rgb(BORDER))
            .children(tabs.into_iter().map(|(page, short)| {
                let selected = Some(page) == s.page.section();
                line()
                    .id(format!("analysis-{page:?}"))
                    .h_full()
                    .justify_center()
                    .px(px(if compact { 8. } else { 16. }))
                    .flex_shrink_0()
                    .text_size(px(13.))
                    .cursor_pointer()
                    .border_b_2()
                    .border_color(rgb(if selected { TEAL } else { PAPER }))
                    .text_color(rgb(if selected { TEAL } else { MUTED }))
                    .when(selected, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .when(!selected, |d| {
                        d.hover(|d| d.bg(rgb(SOFT)).text_color(rgb(INK)))
                    })
                    .tooltip(tip(page.label()))
                    .child(if compact { short } else { page.label() })
                    .on_click(cx.listener(move |this, _, w, cx| this.space_page(page, w, cx)))
            }))
            .child(div().flex_1().min_w_0())
            .when(width >= 748. && !s.cfg.roots.is_empty() && !s.index_active(), |d| {
                d.child(minor(crate::tf!("掃描範圍　{} 個位置", "スキャン範囲　{} か所", "Scan scope　{} locations", s.cfg.roots.len())).pr_3())
            })
            .when(choose_scope, |d| {
                let label = if show_scope { crate::tr!("加入資料夾", "フォルダーを追加", "Add folder") } else { crate::tr!("選擇範圍", "範囲を選択", "Choose scope") };
                d.child(
                    chip("choose-scan-range", label, true)
                        .when(show_scope && !can_pick, |d| d.opacity(0.55))
                        .when(!show_scope || can_pick, |d| {
                            d.on_click(cx.listener(move |this, _, w, cx| {
                                if show_scope {
                                    this.space_pick(List::Roots, cx);
                                } else {
                                    this.space.scope_expanded = true;
                                    this.space_page(Home, w, cx);
                                }
                            }))
                        }),
                )
            })
            .when(!choose_scope, |d| {
                d.child(
                    chip("space-go", scan_label, can_scan)
                        .tooltip(tip(if s.cfg.roots.is_empty() {
                            crate::tr!("請先選擇磁碟或資料夾", "先にドライブまたはフォルダーを選択してください", "Choose a drive or folder first")
                        } else if s.scan_queued {
                            crate::tr!("這次掃描已排入背景工作", "このスキャンはバックグラウンドタスクに登録済みです", "This scan is queued in Background tasks")
                        } else if s.loading() {
                            crate::tr!("等上次結果載入後，掃描選定範圍", "前回の結果を読み込んだ後、選択した範囲をスキャンします", "Scan the selected locations after previous results load")
                        } else if !can_scan {
                            crate::tr!("請在背景工作查看進度", "バックグラウンドタスクで進行状況を確認してください", "Check progress in Background tasks")
                        } else {
                            crate::tr!("掃描選定的磁碟與資料夾　F5", "選択したドライブとフォルダーをスキャン　F5", "Scan selected drives and folders　F5")
                        }))
                        .when(can_scan, |d| {
                            d.on_click(cx.listener(|this, _, _, cx| this.space_task(ST::Scan, cx)))
                        })
                        .when(!can_scan, |d| d.bg(rgb(SOFT)).text_color(rgb(MUTED))),
                )
            })
    }

    fn analysis_empty(&self, cx: &Cx) -> Div {
        let s = &self.space;
        let (heading, detail) = if s.loading() {
            (crate::tr!("正在載入上次結果", "前回の結果を読み込み中", "Loading previous results"), crate::tr!("載入後會自動顯示這一頁。", "読み込み後、このページを自動的に表示します。", "This page will appear when loading finishes."))
        } else if s.index_active() || s.scan_queued {
            (
                crate::tr!("正在準備分析結果", "分析結果を準備中", "Preparing analysis results"),
                crate::tr!("掃描進度會顯示在下方，你可以先使用其他頁面。", "下にスキャンの進行状況を表示します。ほかのページも使用できます。", "Scan progress appears below. You can use other pages in the meantime."),
            )
        } else if s.saved_index {
            (crate::tr!("尚未載入上次結果", "前回の結果は未読み込みです", "Previous results haven’t loaded"), crate::tr!("可以在背景工作重試，或重新掃描。", "バックグラウンドタスクから再試行するか、再スキャンしてください。", "Retry in Background tasks or rescan."))
        } else if s.cfg.roots.is_empty() {
            (
                crate::tr!("還沒有分析結果", "分析結果はまだありません", "No analysis results yet"),
                crate::tr!("按「選擇範圍」，加入磁碟或資料夾後再開始掃描。", "「範囲を選択」でドライブまたはフォルダーを追加し、スキャンを開始してください。", "Select Choose scope, add drives or folders, then start the scan."),
            )
        } else {
            (crate::tr!("已選好掃描範圍", "スキャン範囲を選択しました", "Scan scope selected"), crate::tr!("按「開始掃描」或 F5 取得分析結果。", "「スキャン開始」または F5 で分析結果を取得します。", "Select Start scan or press F5 to get results."))
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .gap_2()
            .child(icon("\u{e9f9}", TEAL, 24.))
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(heading),
            )
            .child(minor(detail))
            .when(!s.cfg.roots.is_empty() && !s.index_active(), |d| {
                d.child(
                    chip("return-to-scope", crate::tr!("查看掃描範圍", "スキャン範囲を表示", "View scan scope"), false).on_click(cx.listener(
                        |this, _, w, cx| {
                            this.space.scope_expanded = true;
                            this.space_page(Page::Home, w, cx);
                        },
                    )),
                )
            })
    }

    fn space_footer_height(&self) -> f32 {
        if self.space.task.as_ref().is_some_and(|c| c.is_comparing()) {
            60.
        } else if self.space.task.is_some() {
            48.
        } else {
            40.
        }
    }

    fn space_footer(&self, cx: &Cx) -> Div {
        let s = &self.space;
        let mut row = line()
            .h(px(self.space_footer_height()))
            .w_full()
            .gap_2()
            .px_4()
            .flex_shrink_0()
            .border_t_1()
            .border_color(rgb(BORDER))
            .bg(rgb(CHROME));
        if let Some(control) = &s.task {
            let comparing = control.is_comparing();
            let can_interrupt = control.can_interrupt();
            let paused = control.paused();
            let stopping = control.cancelled.load(Ordering::Relaxed);
            let (stage, n, b, path, index_step) =
                control.status.lock().map(|v| v.clone()).unwrap_or_default();
            let stage_name = stage_label(&stage);
            let status = if stopping {
                crate::tr!("正在停止", "停止中", "Stopping")
            } else if paused {
                crate::tr!("已暫停", "一時停止中", "Paused")
            } else {
                stage_name
            };
            let mut detail = div().id("scan-stage").flex_1().min_w_0().text_size(px(12.));
            if comparing {
                let summary = control.summary();
                let top = format!("{status}　{summary}");
                let activity = crate::tf!("已找到 {} 組完全相同、{} 組其他結果　{}", "完全一致 {} 組、その他 {} 組　{}", "{} exact groups, {} other groups　{}",
                    s.dups.groups.len(),
                    s.dups.report.count(),
                    path.display()
                );
                detail = detail
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .tooltip(tip(format!("{top}\n{activity}")))
                    .child(
                        div()
                            .truncate()
                            .text_color(rgb(TEAL))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(top),
                    )
                    .child(minor(activity));
            } else {
                let text = if let Some(step) = index_step {
                    let title = if paused || stopping {
                        format!("{status} · {stage_name}")
                    } else {
                        stage_name.to_owned()
                    };
                    let total = if s.loading() {
                        crate::tf!("已載入 {n} 筆", "{n} 件を読み込み済み", "{n} records loaded")
                    } else {
                        crate::tf!("已掃描 {n} 項 · {}", "{n} 件をスキャン済み · {}", "{n} items scanned · {}", format_bytes(b))
                    };
                    match step {
                        space::IndexStep::Rows(done) if n > 0 => {
                            let percent = (done as u64).saturating_mul(100) / n;
                            crate::tf!("{title}　{done} / {n} 筆（{percent}%）　{total}　{}", "{title}　{done} / {n} 件（{percent}%）　{total}　{}", "{title}　{done} / {n} records ({percent}%)　{total}　{}",
                                path.display()
                            )
                        }
                        _ => format!("{title}　{total}"),
                    }
                } else if n == 0 && b == 0 {
                    format!("{status}　{}", path.display())
                } else if s.loading() || stage.starts_with("準備增量更新") {
                    crate::tf!("{status}　已處理 {n} 筆　{}", "{status}　{n} 件を処理済み　{}", "{status}　{n} records processed　{}", path.display())
                } else {
                    crate::tf!("{status}　{n} 項　{}　{}", "{status}　{n} 件　{}　{}", "{status}　{n} items　{}　{}", format_bytes(b), path.display())
                };
                let text = if s.compare_queued && !stopping {
                    crate::tf!("已排定比對　·　{text}", "比較を予約済み　·　{text}", "Comparison queued　·　{text}")
                } else {
                    text
                };
                detail = detail.truncate().tooltip(tip(text.clone())).child(text);
            }
            row = row
                .child(icon(if paused { "\u{e769}" } else { "\u{e895}" }, if paused { SECONDARY } else { TEAL }, 16.))
                .child(detail)
                .child(
                    chip("pause-space", if paused { crate::tr!("繼續", "再開", "Resume") } else { crate::tr!("暫停", "一時停止", "Pause") }, paused)
                        .when(!can_interrupt, |d| d.opacity(0.4))
                        .when(can_interrupt, |d| {
                            d.on_click(cx.listener(|this, _, _, cx| {
                                if let Some(c) = &this.space.task {
                                    c.toggle_pause();
                                }
                                cx.notify()
                            }))
                        }),
                )
                .child(
                    chip(
                        "stop-space",
                        if comparing {
                            crate::tr!("停止並保留結果", "結果を残して停止", "Stop and keep results")
                        } else {
                            crate::tr!("取消", "キャンセル", "Cancel")
                        },
                        false,
                    )
                    .when(!can_interrupt, |d| d.opacity(0.4))
                    .when(can_interrupt, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| {
                            this.space.compare_queued = false;
                            if let Some(c) = &this.space.task {
                                c.cancel()
                            }
                            cx.notify()
                        }))
                    }),
                );
        } else {
            let notice = if s.page == Page::Find
                && !s.warn
                && (s.status.starts_with("選擇磁碟")
                    || s.status.starts_with("目前有 ")
                    || s.status.starts_with("找到 "))
            {
                crate::tr!("Ctrl+F 輸入關鍵字　　F5 更新範圍　　按欄位名稱排序", "Ctrl+F でキーワード入力　　F5 で範囲を更新　　列名で並べ替え", "Ctrl+F to enter keywords　　F5 to refresh scope　　Click a column to sort").to_string()
            } else {
                s.status.clone()
            };
            let stale = s.data.stale.len();
            let detail = if stale == 0 {
                notice.clone()
            } else {
                let examples = s.data.stale.iter().take(5)
                    .map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n");
                crate::tf!(
                    "{notice}\n{stale} 個位置離線或無法讀取。保留上次資料，排除容量比較與清理。\n{examples}",
                    "{notice}\n{stale} か所を読み取れません。前回の情報を保持し、容量比較と整理から除外します。\n{examples}",
                    "{notice}\n{stale} offline or unreadable locations. Last known data is excluded from comparisons and cleanup.\n{examples}"
                )
            };
            row = row
                .when(stale > 0, |d| {
                    d.child(div().id("space-stale").text_size(px(12.)).text_color(rgb(GOLD))
                        .tooltip(tip(detail.clone())).child(crate::tf!(
                            "{stale} 處未更新", "{stale} か所未更新", "{stale} locations out of date"
                        )))
                })
                .child(icon(
                    if s.warn { "\u{e7ba}" } else { "\u{e930}" },
                    if s.warn { RED } else { TEAL },
                    14.,
                ))
                .child(
                    div()
                        .id("space-notice")
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.))
                        .truncate()
                        .text_color(rgb(if s.warn { RED } else { MUTED }))
                        .tooltip(tip(detail))
                        .child(notice),
                )
                .when(self.failed && !self.failed_paths.is_empty(), |r| {
                    r.child(chip("space-locks", crate::tr!("查詢占用", "ロックを確認", "Check locks"), false).on_click(cx.listener(
                        |this, _, w, cx| this.show_locks(this.failed_paths.clone(), w, cx),
                    )))
                })
                .when(!s.plan.is_empty() && s.page != Page::Plan, |d| {
                    d.child(
                        chip(
                            "space-plan",
                            crate::tf!("查看整理清單　{} 項 · {}", "整理リスト　{} 件 · {}", "Cleanup list　{} items · {}",
                                s.plan.len(),
                                format_bytes(s.estimate)
                            ),
                            true,
                        )
                        .on_click(cx.listener(|this, _, w, cx| this.space_page(Page::Plan, w, cx))),
                    )
                });
        }
        row
    }
    fn space_confirm(&self, task: &ST, cx: &Cx) -> Div {
        let s = &self.space;
        let (heading,body,action)=match task{
            ST::RecycleOne(_, other) => (
                crate::tr!("將這個檔案移到資源回收筒？", "このファイルをごみ箱に移動しますか？", "Move this file to the Recycle Bin?"),
                if other.is_some() {
                    match s.review.preview.as_ref().map_or(s.review.tab, |v| v.pair.tab) {
                        3 => crate::tr!("兩支影片只有部分內容重疊。這會移走下方整支影片，包含未重疊的部分。", "2 本の動画は一部だけが重複しています。重複しない部分も含め、下の動画全体を移動します。", "These videos overlap only in part. The entire video below will be moved, including unique footage."),
                        4 => crate::tr!("這兩個檔案名稱相同，內容可能不同。請確認要移走的是下方檔案。", "ファイル名は同じですが内容が異なる可能性があります。下のファイルを移動してよいか確認してください。", "The files have the same name but may differ in content. Confirm that you want to move the file below."),
                        _ => crate::tr!("兩個檔案的畫面相似，內容可能不同。請確認要移走的是下方檔案。", "見た目は似ていますが内容が異なる可能性があります。下のファイルを移動してよいか確認してください。", "These files look similar but may differ in content. Confirm that you want to move the file below."),
                    }
                } else {
                    crate::tr!("只會移走下方這個檔案，同組的其他副本會保留。", "下のファイルのみを移動します。同じグループのほかのコピーは残ります。", "Only the file below will be moved. Other copies in this group will be kept.")
                }.to_owned(),
                crate::tr!("移到資源回收筒", "ごみ箱に移動", "Move to Recycle Bin"),
            ),
            ST::Clear=>(crate::tr!("清除本機索引？", "ローカルインデックスを消去しますか？", "Clear the local index?"),crate::tr!("會移除此位置的檔案索引、30 天容量快照與比對快取，並關閉自動更新。原始檔案不受影響。", "この場所のファイルインデックス、30 日分の使用量スナップショット、比較キャッシュを消去し、自動更新をオフにします。元のファイルは残ります。", "Clears the file index, 30 days of usage snapshots and the comparison cache here. Automatic updates will turn off. Original files are unaffected.").to_owned(),crate::tr!("確認清除", "消去する", "Clear")),
            _=>(crate::tr!("移到資源回收筒？", "ごみ箱に移動しますか？", "Move to the Recycle Bin?"),crate::tf!("共 {} 個檔案，預估占用 {}。移到回收筒後通常仍占用原磁碟空間，不會自動清空。", "{} ファイル、推定使用量 {}。ごみ箱に移動後も通常は元のドライブの容量を使用します。ごみ箱は自動では空になりません。", "{} files use an estimated {}. They usually remain on the original drive until you empty the Recycle Bin. It won’t be emptied automatically.",s.plan.len(),format_bytes(s.estimate)),crate::tr!("確認回收", "ごみ箱に移動", "Move to Recycle Bin")),
        };
        let mut box_ = div()
            .occlude()
            .flex()
            .flex_col()
            .p_5()
            .gap_3()
            .w(px(510.))
            .rounded_xl()
            .bg(rgb(PAPER))
            .shadow_lg()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(17.))
                    .child(heading),
            )
            .child(div().text_size(px(13.)).child(body));
        if let ST::RecycleOne(i, _) = task {
            if let Some(file) = s.data.rows.get(*i) {
                let path = file.path.display().to_string();
                box_ = box_.child(
                    div()
                        .id("recycle-one-path")
                        .w_full()
                        .max_h(px(132.))
                        .overflow_y_scroll()
                        .bg(rgb(SOFT))
                        .rounded_md()
                        .p_2()
                        .text_size(px(13.))
                        .tooltip(tip(path.clone()))
                        .child(path),
                );
            }
        }
        if matches!(task, ST::Organize(_)) {
            let copies = s
                .plan
                .iter()
                .filter(|i| s.dups.membership.contains_key(*i))
                .count();
            let ordinary = s.plan.len().saturating_sub(copies);
            box_ = box_.child(
                div()
                    .rounded_md()
                    .bg(rgb(SOFT))
                    .p_2()
                    .text_size(px(13.))
                    .child(crate::tf!("一般檔案 {ordinary} 個　·　完全相同副本 {copies} 個", "通常ファイル {ordinary} 件　·　完全一致のコピー {copies} 件", "{ordinary} regular files　·　{copies} exact copies"
                    )),
            );
            if ordinary != 0 {
                box_ = box_.child(
                    minor(crate::tr!("一般檔案不一定有其他副本，請確認清單中的路徑。", "通常ファイルにはほかのコピーがない場合があります。リストのパスを確認してください。", "Regular files may have no other copies. Check the listed paths.")).text_color(rgb(RED)),
                );
            }
            for &i in s.planned.iter().take(4) {
                box_ = box_
                    .child(minor(s.data.rows[i].path.display().to_string()).text_ellipsis_start());
            }
            if s.planned.len() > 4 {
                box_ = box_.child(minor(crate::tf!("另有 {} 項", "ほか {} 件", "{} more items", s.planned.len() - 4)))
            }
        }
        box_ = box_.child(
            line()
                .gap_2()
                .justify_end()
                .child(
                    chip("space-no", crate::tr!("取消", "キャンセル", "Cancel"), false).on_click(cx.listener(|this, _, _, cx| {
                        this.space.confirm = None;
                        cx.notify()
                    })),
                )
                .child(
                    chip("space-yes", action, true)
                        .bg(rgb(RED))
                        .border_color(rgb(RED))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(task) = this.space.confirm.take() {
                                this.space_task(task, cx)
                            }
                        })),
                ),
        );
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x13233855))
            .flex()
            .items_center()
            .justify_center()
            .child(box_)
    }

    pub(super) fn space_workspace(&self, width: f32, height: f32, cx: &Cx) -> Div {
        let s = &self.space;
        let analysis = s.page.section().is_some();
        let pad = if width < 800. { 12. } else { 16. };
        let available = width - pad * 2.;
        let body_height = height - self.space_footer_height() - if analysis { 48. } else { 0. } - 24.;
        let content = match s.page {
            Page::Find => self.fast_search_view(available, body_height, cx),
            Page::Home => self.space_home(available, cx),
            Page::Settings => self.index_settings(available, cx),
            Page::Types => div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .gap_1()
                .child(
                    bar()
                        .child(chip("types-back", crate::tr!("返回總覽", "概要に戻る", "Back to overview"), false).on_click(
                            cx.listener(|this, _, w, cx| this.space_page(Page::Home, w, cx)),
                        ))
                        .child(minor(crate::tr!("檔案類型", "ファイルの種類", "File types"))),
                )
                .child(self.space_types(available, cx)),
            _ if analysis && s.data.rows.is_empty() => self.analysis_empty(cx),
            Page::Tree | Page::Map => self.space_browse(available, body_height, cx),
            Page::History => self.change_history(available, cx),
            _ => self.space_files(available, body_height, cx),
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .bg(rgb(PAPER))
            .when(analysis, |d| d.child(self.analysis_tabs(width, cx)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .px(px(pad))
                    .py(px(12.))
                    .child(content),
            )
            .child(self.space_footer(cx))
    }

    // Real dialogs cover the entire window, including navigation and commands.
    pub(super) fn space_overlay(&self, bounds: Size<Pixels>, cx: &Cx) -> Div {
        let s = &self.space;
        let w = f32::from(bounds.width);
        let h = f32::from(bounds.height);
        div()
            .absolute()
            .inset_0()
            .occlude()
            .when_some(s.review.draft.as_ref(), |d, rules| {
                d.child(self.rule_editor(rules, w, h, cx))
            })
            .when(s.review.preview.is_some(), |d| {
                d.child(self.pair_details(w, h, cx))
            })
            .when_some(s.confirm.as_ref(), |d, task| {
                d.child(self.space_confirm(task, cx))
            })
    }
}
