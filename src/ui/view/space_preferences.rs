use super::super::space_app::{List, Task};
use super::*;
use crate::space;

fn chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    enabled: bool,
    color: u32,
) -> Stateful<Div> {
    line()
        .id(id)
        .h(px(32.))
        .px(px(12.))
        .justify_center()
        .flex_shrink_0()
        .rounded_md()
        .border_1()
        .border_color(rgb(CONTROL))
        .text_size(px(13.))
        .text_color(rgb(if enabled { color } else { DIM }))
        .when(enabled, |d| d.cursor_pointer().hover(|d| d.bg(rgb(HOVER))))
        .child(label.into())
}

fn caption(label: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(13.))
        .text_color(rgb(INK))
        .font_weight(FontWeight::SEMIBOLD)
        .truncate()
        .child(label.into())
}

fn path_text(id: impl Into<ElementId>, path: &Path) -> Stateful<Div> {
    let text = path.display().to_string();
    div()
        .id(id)
        .min_w_0()
        .flex_1()
        .truncate()
        .text_ellipsis_start()
        .text_size(px(12.))
        .text_color(rgb(INK))
        .tooltip(tip(text.clone()))
        .child(text)
}

fn signed(value: i64) -> String {
    let sign = if value > 0 {
        "+"
    } else if value < 0 {
        "−"
    } else {
        ""
    };
    format!("{sign}{}", format_bytes(value.unsigned_abs()))
}

fn delta_color(value: i64) -> u32 {
    if value > 0 {
        RED
    } else if value < 0 {
        TEAL
    } else {
        MUTED
    }
}

fn moment(ms: u64) -> String {
    format!("{}:{:02}", space::date(ms / 1000), ms / 1000 % 60)
}

fn snapshot_label(value: Option<u64>, start: bool) -> String {
    match value {
        Some(t) => moment(t),
        None if start => crate::tr!("選擇基準快照", "基準のスナップショットを選択", "Choose baseline snapshot").into(),
        None => crate::tr!("目前掃描結果", "現在のスキャン結果", "Current scan").into(),
    }
}

fn change_row(
    i: usize,
    entry: &(PathBuf, i64, bool),
    folder: bool,
    max: u64,
    width: f32,
) -> Stateful<Div> {
    let (path, change, new) = entry;
    let color = delta_color(*change);
    let bar_width = if width >= 790. { 132. } else { 70. };
    let ratio = change.unsigned_abs() as f32 / max.max(1) as f32;
    let name = title(path);
    let parent = path
        .parent()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    line()
        .id(("space-change-item", i))
        .w_full()
        .min_w_0()
        .h(px(52.))
        .px(px(15.))
        .gap_3()
        .border_b_1()
        .border_color(rgb(BORDER))
        .hover(|d| d.bg(rgb(SOFT)))
        .tooltip(tip(path.display().to_string()))
        .child(icon(
            if folder { "\u{e8b7}" } else { "\u{e7c3}" },
            if folder { GOLD } else { MUTED },
            16.,
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(
                    line()
                        .min_w_0()
                        .w_full()
                        .gap_2()
                        .child(caption(name).min_w_0())
                        .when(*new, |d| {
                            d.child(
                                div()
                                    .flex_shrink_0()
                                    .rounded_sm()
                                    .px(px(5.))
                                    .text_size(px(12.))
                                    .text_color(rgb(TEAL))
                                    .bg(rgb(MINT))
                                    .child(crate::tr!("新增", "新規", "New")),
                            )
                        }),
                )
                .child(minor(parent).text_ellipsis_start()),
        )
        .when(width >= 475., |d| {
            d.child(
                div()
                    .w(px(bar_width))
                    .flex_shrink_0()
                    .rounded_full()
                    .h(px(5.))
                    .bg(rgb(HOVER))
                    .when(*change != 0, |d| {
                        d.child(
                            div()
                                .h_full()
                                .rounded_full()
                                .w(px((bar_width * ratio).clamp(2., bar_width)))
                                .bg(rgb(color)),
                        )
                    }),
            )
        })
        .child(
            div()
                .flex_shrink_0()
                .w(px(98.))
                .text_right()
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(color))
                .child(signed(*change)),
        )
}

impl Browser {
    pub(super) fn index_settings(&self, width: f32, cx: &Cx) -> Div {
        let s = &self.space;
        let cfg = &s.cfg;
        let enabled = !s.busy();
        let storage_enabled = !s.running() && !s.scan_queued && !s.compare_queued;
        let pad = if width >= 800. { 12. } else { 0. };
        let section_title = |label: &'static str| {
            div()
                .w_full()
                .pt(px(12.))
                .pb(px(4.))
                .text_size(px(16.))
                .text_color(rgb(INK))
                .font_weight(FontWeight::SEMIBOLD)
                .child(label)
        };
        let note = |label: &'static str| {
            div()
                .min_w_0()
                .text_size(px(12.))
                .text_color(rgb(MUTED))
                .child(label)
        };
        let groups = [
            (
                List::Roots,
                crate::tr!("掃描位置", "スキャン対象", "Scan locations"),
                crate::tr!("包含所選資料夾及其子資料夾。", "選択したフォルダーとサブフォルダーを含みます。", "Includes selected folders and their subfolders."),
                &cfg.roots,
            ),
            (
                List::Exclude,
                crate::tr!("排除位置", "除外する場所", "Excluded locations"),
                crate::tr!("下次掃描會略過這些資料夾及其子資料夾。", "次回のスキャンでは、これらのフォルダーとサブフォルダーを除外します。", "The next scan skips these folders and their subfolders."),
                &cfg.exclude,
            ),
            (
                List::Protect,
                crate::tr!("保護位置", "保護する場所", "Protected locations"),
                if space::DUPLICATE_ANALYSIS {
                    crate::tr!("仍會掃描和比對，檔案不能加入整理清單或從比對結果刪除。", "スキャンと比較は行います。整理リストへの追加や比較結果からの削除はできません。", "Files are scanned and compared. You can’t add them to the cleanup list or delete them from comparison results.")
                } else {
                    crate::tr!("仍會掃描，檔案不能加入整理清單。", "スキャンは行いますが、整理リストには追加できません。", "Files are scanned but can’t be added to the cleanup list.")
                },
                &cfg.protect,
            ),
            (
                List::Prefer,
                crate::tr!("優先保留", "優先して残す", "Prefer to keep"),
                crate::tr!("重複檔案優先保留這些位置的版本。", "重複ファイルは、これらの場所にあるものを優先して残します。", "Prefer to keep duplicates in these locations."),
                &cfg.prefer,
            ),
            (
                List::Discard,
                crate::tr!("優先清理", "優先して整理", "Prefer to remove"),
                crate::tr!("重複檔案優先清理這些位置的版本。", "重複ファイルは、これらの場所にあるものを優先して整理します。", "Prefer to remove duplicates in these locations."),
                &cfg.discard,
            ),
        ];
        let mut content = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .px(px(pad))
            .pb(px(24.))
            .child(section_title(crate::tr!("掃描範圍與保護", "スキャン範囲と保護", "Scan scope and protection")))
            .when(!enabled, |d| d.child(note(crate::tr!("工作進行中，完成後即可變更掃描範圍和自動更新。", "作業が完了すると、スキャン範囲と自動更新の設定を変更できます。", "You can change scan scope and auto-update settings when the task finishes."))));
        for (section, (kind, label, hint, paths)) in groups.into_iter().enumerate() {
            if !space::DUPLICATE_ANALYSIS && matches!(kind, List::Prefer | List::Discard) {
                continue;
            }
            let mut block = div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .py(px(12.))
                .gap_1()
                .border_b_1()
                .border_color(rgb(BORDER))
                .child(
                    line()
                        .w_full()
                        .gap_3()
                        .min_w_0()
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    line()
                                        .gap_2()
                                        .child(caption(label))
                                        .child(minor(crate::tf!("{} 個位置", "{} か所", "{} locations", paths.len()))),
                                )
                                .child(note(hint)),
                        )
                        .child(
                            chip(("index-add", section), crate::tr!("加入資料夾", "フォルダーを追加", "Add folder"), enabled, TEAL)
                                .tooltip(tip(crate::tf!("加入「{label}」", "「{label}」に追加", "Add to {label}")))
                                .when(enabled, |d| {
                                    d.on_click(cx.listener(move |this, _, _, cx| {
                                        this.space_pick(kind, cx);
                                    }))
                                }),
                        ),
                );
            for (i, path) in paths.iter().enumerate() {
                let value = path.clone();
                let id = format!("index-{section}-{i}");
                block = block.child(
                    line()
                        .w_full()
                        .min_w_0()
                        .bg(rgb(SUBTLE))
                        .h(px(32.))
                        .gap_2()
                        .pl(px(8.))
                        .pr(px(4.))
                        .flex_shrink_0()
                        .child(icon("\u{e8b7}", GOLD, 13.))
                        .child(path_text(format!("{id}-path"), path))
                        .child(
                            line()
                                .id(id)
                                .rounded_md()
                                .h(px(24.))
                                .px(px(8.))
                                .gap_1()
                                .flex_shrink_0()
                                .text_size(px(12.))
                                .text_color(rgb(if enabled { MUTED } else { DIM }))
                                .tooltip(tip(crate::tf!("從「{label}」移除，保留磁碟上的資料夾", "「{label}」から除外します。ディスク上のフォルダーは残ります", "Remove from {label} and keep the folder on disk")))
                                .when(enabled, |d| {
                                    d.cursor_pointer().hover(|d| d.bg(rgb(HOVER))).on_click(
                                        cx.listener(move |this, _, _, cx| {
                                            this.space.toggle_path(kind, value.clone());
                                            cx.notify();
                                        }),
                                    )
                                })
                                .child(icon("\u{e711}", MUTED, 10.))
                                .child(crate::tr!("移除", "削除", "Remove")),
                        ),
                );
            }
            content = content.child(block);
        }
        content = content
            .child(section_title(crate::tr!("更新與儲存", "更新と保存", "Updates and storage")))
            .child(
                line()
                    .w_full()
                    .min_w_0()
                    .py(px(12.))
                    .gap_3()
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(caption(crate::tr!("自動更新掃描結果", "スキャン結果を自動更新", "Update scan results automatically")))
                            .child(note(crate::tr!("已有結果時，每 15 分鐘在閒置期間更新。", "結果がある場合、アイドル時に 15 分ごとに更新します。", "Existing results update every 15 minutes while idle."))),
                    )
                    .child(minor(if cfg.auto { crate::tr!("開啟", "オン", "On") } else { crate::tr!("關閉", "オフ", "Off") }))
                    .child(
                        line()
                            .id("index-auto-switch")
                            .rounded_full()
                            .px(px(3.))
                            .w(px(39.))
                            .h(px(22.))
                            .flex_shrink_0()
                            .bg(rgb(if cfg.auto { TEAL } else { DIM }))
                            .when(cfg.auto, |d| d.justify_end())
                            .tooltip(tip(crate::tr!("切換自動更新", "自動更新の切り替え", "Toggle automatic updates")))
                            .when(!enabled, |d| d.opacity(0.5))
                            .when(enabled, |d| {
                                d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                                    this.space.cfg.auto = !this.space.cfg.auto;
                                    this.space.save();
                                    cx.notify();
                                }))
                            })
                            .child(div().size(px(16.)).rounded_full().bg(rgb(PAPER))),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .py(px(12.))
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(
                        line()
                            .min_w_0()
                            .w_full()
                            .gap_2()
                            .child(caption(crate::tr!("本機索引與快取", "ローカルのインデックスとキャッシュ", "Local index and cache")))
                            .child(
                                minor(crate::tf!("已用 {}", "使用済み {}", "{} used", format_bytes(s.used)))
                                    .flex_1()
                                    .min_w_0(),
                            )
                            .when(s.skipped != 0 && width >= 620., |d| {
                                d.child(minor(crate::tf!("上次略過 {} 項", "前回は {} 件をスキップ", "{} items skipped last time", s.skipped)))
                            })
                            .when(!crate::storage::portable(), |d| d.child(
                                chip("index-storage", crate::tr!("更換位置", "場所を変更", "Change location"), storage_enabled, TEAL).when(
                                    storage_enabled,
                                    |d| {
                                        d.on_click(cx.listener(|this, _, _, cx| {
                                            this.space_pick(List::Storage, cx);
                                        }))
                                    },
                                ),
                            )),
                    )
                    .child(
                        line()
                            .gap_2()
                            .min_w_0()
                            .w_full()
                            .child(icon("\u{e8b7}", GOLD, 14.))
                            .child(path_text("index-storage-path", &cfg.folder())),
                    )
                    .child(note(if crate::storage::portable() {
                        crate::tr!("攜帶版的索引與快取固定放在 Data 資料夾，按電腦、帳號與磁碟位置分開保存。", "ポータブル版のインデックスとキャッシュは、PC、アカウント、ドライブの場所ごとに Data フォルダーに保存されます。", "The portable edition stores indexes and caches in Data, separately for each computer, account and drive location.")
                    } else {
                        crate::tr!("更換位置時，舊索引與快照仍保留在原處。", "保存場所を変えても、既存のインデックスとスナップショットは元の場所に残ります。", "Changing the location leaves existing indexes and snapshots in place.")
                    })),
            )
            .child(
                line()
                    .w_full()
                    .min_w_0()
                    .gap_3()
                    .py(px(14.))
                    .flex_shrink_0()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(caption(crate::tr!("清除目前位置的索引", "現在の場所のインデックスを消去", "Clear index at current location")))
                            .child(note(
                                crate::tr!("一併清除容量快照與快取，並關閉自動更新。原始檔案會保留。", "使用量のスナップショットとキャッシュも消去し、自動更新をオフにします。元のファイルは残ります。", "Also clears usage snapshots and caches and turns off automatic updates. Original files are kept."),
                            )),
                    )
                    .child(
                        chip("index-clear", crate::tr!("清除索引與快取", "インデックスとキャッシュを消去", "Clear index and cache"), storage_enabled, RED).when(
                            storage_enabled,
                            |d| {
                                d.on_click(cx.listener(|this, _, _, cx| {
                                    this.space.confirm = Some(Task::Clear);
                                    cx.notify();
                                }))
                            },
                        ),
                    ),
            );
        div().flex_1().min_h_0().min_w_0().flex().flex_col().child(
            div()
                .id("space-index-settings-scroll")
                .flex_1()
                .min_h_0()
                .min_w_0()
                .overflow_y_scroll()
                .child(content),
        )
    }

    fn snapshot_field(&self, start: bool, enabled: bool, cx: &Cx) -> Stateful<Div> {
        let mode = if start { 3 } else { 4 };
        let selected = if start {
            self.space.start
        } else {
            self.space.end
        };
        let text = snapshot_label(selected, start);
        let expanded = self.space.change_mode == mode;
        let hint = selected
            .map(|ms| format!("{text}.{:03}", ms % 1000))
            .unwrap_or_else(|| text.clone());
        line()
            .id(("space-snapshot-field", mode))
            .min_w_0()
            .flex_1()
            .h(px(33.))
            .px_2()
            .gap_2()
            .rounded_md()
            .border_1()
            .border_color(rgb(if expanded { TEAL } else { BORDER }))
            .when(expanded, |d| d.bg(rgb(MINT)))
            .tooltip(tip(hint))
            .when(enabled, |d| {
                d.cursor_pointer()
                    .hover(|d| d.bg(rgb(HOVER)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.space.change_mode = if this.space.change_mode == mode {
                            0
                        } else {
                            mode
                        };
                        cx.notify();
                    }))
            })
            .child(minor(if start { crate::tr!("基準", "基準", "From") } else { crate::tr!("結束", "終了", "To") }).flex_shrink_0())
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_size(px(12.))
                    .text_color(rgb(if enabled { INK } else { MUTED }))
                    .child(text),
            )
            .child(icon(
                if expanded { "\u{e70e}" } else { "\u{e70d}" },
                MUTED,
                11.,
            ))
    }

    fn snapshot_menu(&self, start: bool, cx: &Cx) -> Div {
        let count = self.space.snapshots.len() + usize::from(!start);
        let list = uniform_list(
            if start {
                "changes-start-picker"
            } else {
                "changes-end-picker"
            },
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let active = if start {
                    this.space.start
                } else {
                    this.space.end
                };
                range
                    .filter_map(|i| {
                        let item = if !start && i == 0 {
                            None
                        } else {
                            Some(*this.space.snapshots.get(i - usize::from(!start))?)
                        };
                        let label = snapshot_label(item, start);
                        let selected = item == active;
                        Some(
                            line()
                                .id(("changes-pick-time", i))
                                .w_full()
                                .min_w_0()
                                .h(px(35.))
                                .px_3()
                                .gap_2()
                                .cursor_pointer()
                                .hover(|d| d.bg(rgb(HOVER)))
                                .when(selected, |d| d.bg(rgb(MINT)))
                                .child(icon(
                                    if selected { "\u{e73e}" } else { "\u{e81c}" },
                                    if selected { TEAL } else { MUTED },
                                    13.,
                                ))
                                .child(caption(label))
                                .when_some(item, |d, ms| {
                                    d.child(minor(format!(".{:03}", ms % 1000)))
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if this.space.running() {
                                        return;
                                    }
                                    if start {
                                        this.space.start = item;
                                    } else {
                                        this.space.end = item;
                                    }
                                    if active != item {
                                        this.space.changes = None;
                                    }
                                    this.space.change_mode = 0;
                                    cx.notify();
                                })),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .size_full();
        div()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                line()
                    .px_3()
                    .h(px(31.))
                    .flex_shrink_0()
                    .bg(rgb(SOFT))
                    .child(minor(if start {
                        crate::tr!("選擇基準快照", "基準のスナップショットを選択", "Choose baseline snapshot")
                    } else {
                        crate::tr!("選擇結束快照或目前掃描結果", "終了時点のスナップショットまたは現在のスキャン結果を選択", "Choose the ending snapshot or current scan")
                    })),
            )
            .child(div().flex_1().min_h_0().child(list))
    }

    pub(super) fn change_history(&self, width: f32, cx: &Cx) -> Div {
        let s = &self.space;
        let enabled = !s.running();
        let narrow = width < 560.;
        let compact = width < 435.;
        let page = div().flex_1().min_h_0().min_w_0().flex().flex_col();
        let save = chip(
            "changes-save",
            if s.snapshots.is_empty() {
                crate::tr!("建立第一份快照", "最初のスナップショットを作成", "Create first snapshot")
            } else if compact {
                crate::tr!("快照", "スナップショット", "Snapshot")
            } else {
                crate::tr!("建立快照", "スナップショットを作成", "Create snapshot")
            },
            enabled,
            TEAL,
        )
        .tooltip(tip(crate::tr!("保存目前的掃描結果，供之後比較。快照不會複製檔案。", "後で比較できるよう現在のスキャン結果を保存します。ファイルはコピーしません。", "Save the current scan for comparison. Snapshots don’t copy files.")))
        .when(enabled, |d| {
            d.on_click(cx.listener(|this, _, _, cx| {
                this.space.change_mode = 0;
                this.space_task(Task::Save, cx);
            }))
        });
        if s.snapshots.is_empty() {
            return page.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .px_3()
                    .child(icon("\u{e81c}", DIM, 27.))
                    .child(caption(if s.loading() {
                        crate::tr!("正在載入快照", "スナップショットを読み込み中", "Loading snapshots")
                    } else {
                        crate::tr!("尚未建立容量快照", "使用量のスナップショットはまだありません", "No usage snapshots yet")
                    }))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .child(crate::tr!("快照只記錄掃描結果。下次掃描後，就能比較哪些檔案占用更多空間。", "スナップショットにはスキャン結果だけを記録します。次回のスキャン後、使用量が増えたファイルを確認できます。", "Snapshots record only scan results. After the next scan, compare which files use more space.")),
                    )
                    .when(!s.loading(), |d| {
                        d.child(save.mt_2().bg(rgb(MINT)).border_color(rgb(MINT)))
                    }),
            );
        }

        // Snapshot IDs are newest first. Use actual timestamps for all labels:
        // the oldest available snapshot may cover less than the requested period.
        let now = space::now();
        let today = space::date(now);
        let n_today = s
            .snapshots
            .partition_point(|&t| space::date(t / 1000).get(..10) == today.get(..10));
        let first_today = n_today.checked_sub(1).map(|i| s.snapshots[i]);
        let earlier = |days: u64| {
            let target = now.saturating_sub(days * 86_400).saturating_mul(1000);
            let pos = s.snapshots.partition_point(|&t| t > target);
            s.snapshots.get(pos).or_else(|| s.snapshots.last()).copied()
        };
        let mut shortcuts = line()
            .w_full()
            .min_w_0()
            .gap(px(if narrow { 4. } else { 8. }));
        for (i, (label, when)) in [
            (crate::tr!("今天", "今日", "Today"), first_today),
            (crate::tr!("近 7 天", "過去 7 日間", "Last 7 days"), earlier(7)),
            (crate::tr!("近 30 天", "過去 30 日間", "Last 30 days"), earlier(30)),
        ]
        .into_iter()
        .enumerate()
        {
            let hint = when
                .map(|t| crate::tf!("從 {} 比較到目前掃描結果", "{} と現在のスキャン結果を比較", "Compare {} with the current scan", moment(t)))
                .unwrap_or_else(|| crate::tr!("今天尚未建立快照", "今日のスナップショットはまだありません", "No snapshots today").to_owned());
            shortcuts = shortcuts.child(
                chip(
                    ("changes-period", i),
                    label,
                    enabled && when.is_some(),
                    TEAL,
                )
                .when(narrow, |d| d.px(px(7.)))
                .tooltip(tip(hint))
                .when(enabled && when.is_some(), |d| {
                    d.on_click(cx.listener(move |this, _, _, cx| {
                        this.space.custom_history = false;
                        this.space.start = when;
                        this.space.end = None;
                        this.space.change_mode = 0;
                        this.space.changes = None;
                        this.space_task(Task::Compare, cx);
                        cx.notify();
                    }))
                }),
            );
        }
        shortcuts = shortcuts
            .child(
                chip("changes-custom", crate::tr!("自訂", "カスタム", "Custom"), enabled, TEAL)
                    .when(narrow, |d| d.px(px(7.)))
                    .when(s.custom_history, |d| {
                        d.bg(rgb(MINT)).border_color(rgb(TEAL))
                    })
                    .tooltip(tip(crate::tr!("比較兩份快照，或和目前掃描結果比較", "2 つのスナップショットを比較するか、現在のスキャン結果と比較します", "Compare two snapshots or compare one with the current scan")))
                    .when(enabled, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| {
                            this.space.custom_history = !this.space.custom_history;
                            if this.space.change_mode >= 3 {
                                this.space.change_mode = 0;
                            }
                            cx.notify();
                        }))
                    }),
            )
            .child(div().flex_1())
            .when(width >= 630., |d| {
                d.child(minor(crate::tf!("{} 筆快照", "スナップショット {} 件", "{} snapshots", s.snapshots.len())))
            })
            .child(save);
        let reversed = matches!((s.start, s.end), (Some(a), Some(b)) if a >= b);
        let compare = enabled && s.start.is_some() && !reversed;
        let mut toolbar = div()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_2()
            .px(px(if narrow { 6. } else { 12. }))
            .py(px(10.))
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(shortcuts);
        if s.custom_history {
            let start = self.snapshot_field(true, enabled, cx);
            let end = self.snapshot_field(false, enabled, cx);
            let go = chip(
                "changes-run",
                crate::tr!("比較", "比較", "Compare"),
                compare,
                if compare { PAPER } else { MUTED },
            )
            .when(compare, |d| {
                d.bg(rgb(TEAL))
                    .border_color(rgb(TEAL))
                    .hover(|d| d.bg(rgb(TEAL)).opacity(0.9))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.space.changes = None;
                        this.space.change_mode = 0;
                        this.space_task(Task::Compare, cx);
                        cx.notify();
                    }))
            });
            if narrow {
                toolbar = toolbar
                    .child(line().w_full().min_w_0().child(start))
                    .child(line().w_full().min_w_0().gap_2().child(end).child(go));
            } else {
                toolbar = toolbar.child(
                    line()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .child(start)
                        .child(icon("\u{e72a}", MUTED, 12.))
                        .child(end)
                        .child(go),
                );
            }
            if reversed {
                toolbar = toolbar.child(minor(crate::tr!("結束時間必須晚於基準時間。", "終了日時は基準日時より後にしてください。", "The end time must be later than the baseline.")).text_color(rgb(RED)));
            }
        }
        let mut page = page.child(toolbar);
        if s.custom_history && matches!(s.change_mode, 3 | 4) {
            return page.child(self.snapshot_menu(s.change_mode == 3, cx));
        }
        let Some(changes) = s.changes.as_ref() else {
            let (heading, hint) = if !enabled {
                (crate::tr!("正在處理", "処理中", "Processing"), crate::tr!("完成後即可查看容量變化。", "完了後に使用量の変化を確認できます。", "Usage changes will appear when processing finishes."))
            } else if s.custom_history {
                (crate::tr!("比較兩個時間點", "2 つの時点を比較", "Compare two points in time"), crate::tr!("選好基準與結束時間，再按「比較」。", "基準と終了の日時を選び、「比較」を押してください。", "Choose the start and end times, then select Compare."))
            } else {
                (
                    crate::tr!("選擇要比較的時段", "比較する期間を選択", "Choose a comparison period"),
                    crate::tr!("選擇上方時段與目前的掃描結果比較，或用「自訂」指定兩份快照。", "上の期間を選んで現在のスキャン結果と比較するか、「カスタム」で 2 つのスナップショットを指定します。", "Select a period above to compare with the current scan, or choose Custom to compare two snapshots."),
                )
            };
            return page.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .px_3()
                    .child(icon("\u{e81c}", DIM, 25.))
                    .child(caption(heading))
                    .child(div().text_size(px(12.)).text_color(rgb(MUTED)).child(hint))
                    .when(!s.custom_history && enabled, |d| {
                        let newest = moment(s.snapshots[0]);
                        d.child(minor(crate::tf!("最近快照　{newest}", "最新のスナップショット　{newest}", "Latest snapshot　{newest}")))
                    }),
            );
        };

        let mode = s.change_mode.min(2);
        let mut tabs = line()
            .min_w_0()
            .w_full()
            .px(px(if narrow { 6. } else { 12. }))
            .gap(px(if narrow { 4. } else { 7. }))
            .h(px(42.))
            .flex_shrink_0();
        for (index, (name, count)) in [
            (crate::tr!("檔案", "ファイル", "Files"), changes.files.len()),
            (crate::tr!("資料夾", "フォルダー", "Folders"), changes.folders.len()),
            (crate::tr!("新增檔", "新規ファイル", "New files"), changes.added as usize),
        ]
        .into_iter()
        .enumerate()
        {
            let label = if compact {
                name.to_owned()
            } else {
                format!("{name} {count}")
            };
            tabs = tabs.child(
                chip(
                    ("changes-mode", index),
                    label,
                    true,
                    if mode == index { TEAL } else { MUTED },
                )
                .tooltip(tip(crate::tf!("{name}　{count} 項", "{name}　{count} 件", "{name}　{count} items")))
                .when(narrow, |d| d.px(px(6.)))
                .when(mode == index, |d| d.bg(rgb(MINT)).border_color(rgb(MINT)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.space.change_mode = index;
                    cx.notify();
                })),
            );
        }
        let range = format!(
            "{}  →  {}",
            snapshot_label(s.start, true),
            snapshot_label(s.end, false)
        );
        let net = line()
            .flex_shrink_0()
            .gap_2()
            .child(minor(crate::tr!("淨變化", "純増減", "Net change")))
            .child(caption(signed(changes.net)).text_color(rgb(delta_color(changes.net))));
        if !s.custom_history {
            page = page.child(
                line()
                    .w_full()
                    .min_w_0()
                    .px_3()
                    .pt_2()
                    .gap_3()
                    .flex_shrink_0()
                    .child(
                        line()
                            .id("compared-range")
                            .min_w_0()
                            .flex_1()
                            .tooltip(tip(range.clone()))
                            .child(minor(range)),
                    )
                    .child(net),
            );
        } else {
            tabs = tabs.child(div().flex_1()).child(net);
        }
        page = page.child(tabs);
        let data = if mode == 1 {
            &changes.folders
        } else {
            &changes.files
        };
        let count = if mode == 2 {
            changes.added_indices.len()
        } else {
            data.len()
        };
        if count == 0 {
            return page.child(line().flex_1().min_h_0().justify_center().child(minor(
                if mode == 2 {
                    crate::tr!("這段期間沒有新增檔案", "この期間に追加されたファイルはありません", "No new files in this period")
                } else {
                    crate::tr!("這段期間未記錄到變化", "この期間に記録された変化はありません", "No changes recorded in this period")
                },
            )));
        }
        let max = if mode == 2 {
            changes
                .added_indices
                .first()
                .into_iter()
                .chain(changes.added_indices.last())
                .filter_map(|&i| data.get(i))
                .map(|r| r.1.unsigned_abs())
                .max()
        } else {
            data.first()
                .into_iter()
                .chain(data.last())
                .map(|r| r.1.unsigned_abs())
                .max()
        }
        .unwrap_or(1);
        let list = uniform_list(
            format!("changes-rows-{mode}-{:?}-{:?}", s.start, s.end),
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, _| {
                let Some(result) = this.space.changes.as_ref() else {
                    return Vec::new();
                };
                let entries = if mode == 1 {
                    &result.folders
                } else {
                    &result.files
                };
                range
                    .filter_map(|i| {
                        let idx = if mode == 2 {
                            *result.added_indices.get(i)?
                        } else {
                            i
                        };
                        Some(change_row(i, entries.get(idx)?, mode == 1, max, width))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .size_full();
        page.child(
            line()
                .px_3()
                .h(px(28.))
                .flex_shrink_0()
                .bg(rgb(SOFT))
                .child(minor(if mode == 1 {
                    crate::tr!("所在資料夾（僅統計直屬檔案）", "保存先フォルダー（直下のファイルのみ）", "Containing folder (direct files only)")
                } else {
                    crate::tr!("名稱與所在位置", "名前と場所", "Name and location")
                }))
                .child(div().flex_1())
                .child(minor(crate::tr!("磁碟占用變化", "ディスク使用量の変化", "Change on disk"))),
        )
        .child(div().flex_1().min_h_0().min_w_0().child(list))
    }
}
