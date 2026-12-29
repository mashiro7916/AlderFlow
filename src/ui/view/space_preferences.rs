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
        None if start => "選擇基準快照".into(),
        None => "目前掃描結果".into(),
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
                                    .child("新增"),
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
                "掃描位置",
                "包含所選資料夾及其子資料夾。",
                &cfg.roots,
            ),
            (
                List::Exclude,
                "排除位置",
                "下次掃描會略過這些資料夾及其子資料夾。",
                &cfg.exclude,
            ),
            (
                List::Protect,
                "保護位置",
                if space::DUPLICATE_ANALYSIS {
                    "仍會掃描和比對，檔案不能加入整理清單或從比對結果刪除。"
                } else {
                    "仍會掃描，檔案不能加入整理清單。"
                },
                &cfg.protect,
            ),
            (
                List::Prefer,
                "優先保留",
                "重複檔案優先保留這些位置的版本。",
                &cfg.prefer,
            ),
            (
                List::Discard,
                "優先清理",
                "重複檔案優先清理這些位置的版本。",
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
            .child(section_title("掃描範圍與保護"))
            .when(!enabled, |d| d.child(note("工作進行中，完成後即可變更掃描範圍和自動更新。")));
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
                                        .child(minor(format!("{} 個位置", paths.len()))),
                                )
                                .child(note(hint)),
                        )
                        .child(
                            chip(("index-add", section), "加入資料夾", enabled, TEAL)
                                .tooltip(tip(format!("加入「{label}」")))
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
                                .tooltip(tip(format!("從「{label}」移除，保留磁碟上的資料夾")))
                                .when(enabled, |d| {
                                    d.cursor_pointer().hover(|d| d.bg(rgb(HOVER))).on_click(
                                        cx.listener(move |this, _, _, cx| {
                                            this.space.toggle_path(kind, value.clone());
                                            cx.notify();
                                        }),
                                    )
                                })
                                .child(icon("\u{e711}", MUTED, 10.))
                                .child("移除"),
                        ),
                );
            }
            content = content.child(block);
        }
        content = content
            .child(section_title("更新與儲存"))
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
                            .child(caption("自動更新掃描結果"))
                            .child(note("已有結果時，每 15 分鐘在閒置期間更新。")),
                    )
                    .child(minor(if cfg.auto { "開啟" } else { "關閉" }))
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
                            .tooltip(tip("切換自動更新"))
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
                            .child(caption("本機索引與快取"))
                            .child(
                                minor(format!("已用 {}", format_bytes(s.used)))
                                    .flex_1()
                                    .min_w_0(),
                            )
                            .when(s.skipped != 0 && width >= 620., |d| {
                                d.child(minor(format!("上次略過 {} 項", s.skipped)))
                            })
                            .when(!crate::storage::portable(), |d| d.child(
                                chip("index-storage", "更換位置", storage_enabled, TEAL).when(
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
                        "攜帶版的索引與快取固定放在 Data 資料夾，按電腦、帳號與磁碟位置分開保存。"
                    } else {
                        "更換位置時，舊索引與快照仍保留在原處。"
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
                            .child(caption("清除目前位置的索引"))
                            .child(note(
                                "一併清除容量快照與快取，並關閉自動更新。原始檔案會保留。",
                            )),
                    )
                    .child(
                        chip("index-clear", "清除索引與快取", storage_enabled, RED).when(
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
            .child(minor(if start { "基準" } else { "結束" }).flex_shrink_0())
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
                        "選擇基準快照"
                    } else {
                        "選擇結束快照或目前掃描結果"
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
                "建立第一份快照"
            } else if compact {
                "快照"
            } else {
                "建立快照"
            },
            enabled,
            TEAL,
        )
        .tooltip(tip("保存目前的掃描結果，供之後比較。快照不會複製檔案。"))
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
                        "正在載入快照"
                    } else {
                        "尚未建立容量快照"
                    }))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .child("快照只記錄掃描結果。下次掃描後，就能比較哪些檔案占用更多空間。"),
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
            ("今天", first_today),
            ("近 7 天", earlier(7)),
            ("近 30 天", earlier(30)),
        ]
        .into_iter()
        .enumerate()
        {
            let hint = when
                .map(|t| format!("從 {} 比較到目前掃描結果", moment(t)))
                .unwrap_or_else(|| "今天尚未建立快照".to_owned());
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
                chip("changes-custom", "自訂", enabled, TEAL)
                    .when(narrow, |d| d.px(px(7.)))
                    .when(s.custom_history, |d| {
                        d.bg(rgb(MINT)).border_color(rgb(TEAL))
                    })
                    .tooltip(tip("比較兩份快照，或和目前掃描結果比較"))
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
                d.child(minor(format!("{} 筆快照", s.snapshots.len())))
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
                "比較",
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
                toolbar = toolbar.child(minor("結束時間必須晚於基準時間。").text_color(rgb(RED)));
            }
        }
        let mut page = page.child(toolbar);
        if s.custom_history && matches!(s.change_mode, 3 | 4) {
            return page.child(self.snapshot_menu(s.change_mode == 3, cx));
        }
        let Some(changes) = s.changes.as_ref() else {
            let (heading, hint) = if !enabled {
                ("正在處理", "完成後即可查看容量變化。")
            } else if s.custom_history {
                ("比較兩個時間點", "選好基準與結束時間，再按「比較」。")
            } else {
                (
                    "選擇要比較的時段",
                    "選擇上方時段與目前的掃描結果比較，或用「自訂」指定兩份快照。",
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
                        d.child(minor(format!("最近快照　{newest}")))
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
            ("檔案", changes.files.len()),
            ("資料夾", changes.folders.len()),
            ("新增檔", changes.added as usize),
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
                .tooltip(tip(format!("{name}　{count} 項")))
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
            .child(minor("淨變化"))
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
                    "這段期間沒有新增檔案"
                } else {
                    "這段期間未記錄到變化"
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
                    "所在資料夾（僅統計直屬檔案）"
                } else {
                    "名稱與所在位置"
                }))
                .child(div().flex_1())
                .child(minor("磁碟占用變化")),
        )
        .child(div().flex_1().min_h_0().min_w_0().child(list))
    }
}
