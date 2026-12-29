use super::super::super::space_app::Cleanup;
use super::*;

pub(super) fn field(id: &'static str, input: Entity<Input>) -> Stateful<Div> {
    line()
        .id(id)
        .h(px(32.))
        .flex_1()
        .min_w_0()
        .px_2()
        .rounded_md()
        .border_1()
        .border_color(rgb(ACTIVE_LINE))
        .bg(rgb(PAPER))
        .overflow_hidden()
        .child(input)
}
fn small(id: &'static str, glyph: &'static str, tip_text: &'static str) -> Stateful<Div> {
    line()
        .id(id)
        .size(px(32.))
        .rounded_md()
        .justify_center()
        .flex_shrink_0()
        .cursor_pointer()
        .hover(|d| d.bg(rgb(MINT)))
        .tooltip(tip(tip_text))
        .child(icon(glyph, TEAL, 14.))
}
impl Browser {
    fn space_controls(&self, width: f32, cx: &Cx) -> Div {
        let s = &self.space;
        let mut block = div().flex().flex_col().gap(px(5.)).w_full().flex_shrink_0();
        if matches!(s.page, Page::Large | Page::Plan) {
            let compact = width < 560.;
            let mut nav = bar();
            for (i, (kind, long, short)) in [
                (Cleanup::Large, "大型檔案", "大型"),
                (Cleanup::Old, "一年未修改", "一年未改"),
                (Cleanup::Empty, "空白項目", "空白"),
            ]
            .into_iter()
            .enumerate()
            {
                let active = s.page == Page::Large && s.cleanup == kind;
                nav = nav.child(
                    chip(
                        ("cleanup-tab", i),
                        if compact { short } else { long },
                        false,
                    )
                    .when(compact, |d| d.px(px(8.)))
                    .when(active, |d| {
                        d.bg(rgb(MINT))
                            .border_color(rgb(ACTIVE_LINE))
                            .text_color(rgb(TEAL))
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .on_click(cx.listener(move |this, _, w, cx| {
                        let changed = this.space.cleanup != kind;
                        this.space_page(Page::Large, w, cx);
                        if changed {
                            this.space.cleanup = kind;
                            this.space.reset_scroll();
                        }
                        cx.notify();
                    })),
                );
            }
            block = block.child(
                nav.child(div().flex_1().min_w_0()).child(
                    chip(
                        "review-plan",
                        format!("整理清單  {}", s.plan.len()),
                        s.page == Page::Plan,
                    )
                    .on_click(cx.listener(|this, _, w, cx| this.space_page(Page::Plan, w, cx))),
                ),
            );
        }
        match s.page {
            Page::Large => {
                block = match s.cleanup {
                    Cleanup::Large => {
                        let mut sizes = bar().child(minor("檔案大小至少"));
                        for (i, (label, mb)) in
                            [("100 MB", 100u64), ("1 GB", 1024), ("10 GB", 10240)]
                                .into_iter()
                                .enumerate()
                        {
                            let threshold = mb * 1024 * 1024;
                            sizes = sizes.child(
                                chip(("big-size", i), label, false)
                                    .when(width < 500., |d| d.px(px(6.)))
                                    .when(s.large_min == threshold, |d| {
                                        d.bg(rgb(MINT))
                                            .border_color(rgb(ACTIVE_LINE))
                                            .text_color(rgb(TEAL))
                                            .font_weight(FontWeight::SEMIBOLD)
                                    })
                                    .on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.space.large_min = threshold;
                                        this.space.reset_scroll();
                                        cx.notify();
                                    }),
                                ),
                            );
                        }
                        block.child(
                            sizes.child(
                                chip("custom-big", if width < 500. { "自訂" } else { "自訂搜尋" }, false)
                                    .tooltip(tip("在高速搜尋設定其他大小條件"))
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        this.space_filter("size:>500MB".to_owned(), w, cx);
                                        this.space
                                            .query
                                            .update(cx, |field, cx| field.select_all_text(cx));
                                    })),
                            ),
                        )
                    }
                    Cleanup::Old => block.child(minor(
                        "依磁碟占用排序。修改日期超過一年，仍可能是常用檔案。",
                    )),
                    Cleanup::Empty => {
                        block.child(minor("包含零位元組檔案和空資料夾。資料夾僅供查看。"))
                    }
                };
            }
            Page::Dups => {
                let streaming = s.task.as_ref().is_some_and(|c| c.is_comparing());
                let editable = s.can_configure_compare();
                let start_enabled = s.can_request_compare();
                let queued = s.compare_queued;
                let action = if queued {
                    "取消排程"
                } else if streaming {
                    "比對中…"
                } else {
                    "開始比對"
                };
                let help = if queued {
                    "只取消後續比對，索引工作會繼續"
                } else if s.index_active() {
                    "等索引完成後自動比對"
                } else if s.saved_index && s.data.rows.is_empty() {
                    "先讀取上次結果，缺少的範圍會接著掃描"
                } else if s.data.rows.is_empty() {
                    "選擇要比對的資料夾就能開始"
                } else {
                    "依目前的範圍和判定規則比對"
                };
                let mut line1 = bar()
                    .child(
                        chip("add-scope", "加入比對範圍", false)
                            .when(!editable, |d| d.opacity(0.45))
                            .when(editable, |d| {
                                d.on_click(
                                    cx.listener(|this, _, _, cx| this.space_pick(List::Scope, cx)),
                                )
                            }),
                    )
                    .child(
                        chip(
                            "cross-scope",
                            if s.cfg.cross {
                                "只比不同位置"
                            } else {
                                "所有副本"
                            },
                            s.cfg.cross,
                        )
                        .when(!editable, |d| d.opacity(0.45))
                        .tooltip(tip("切換成只比較兩個以上範圍之間的副本"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.space.can_configure_compare() {
                                this.space.cfg.cross = !this.space.cfg.cross;
                                this.space.save();
                                cx.notify()
                            }
                        })),
                    );
                line1 = line1
                    .child(div().flex_1())
                    .child(
                        chip("dup-settings", "判定規則", false)
                            .when(!editable, |d| d.opacity(0.45))
                            .tooltip(tip("指定副檔名、相似度、CPU、GPU 與快取設定"))
                            .when(editable, |d| {
                                d.on_click(
                                    cx.listener(|this, _, w, cx| this.edit_compare_rules(w, cx)),
                                )
                            }),
                    )
                    .child(
                        chip(
                            "dup-report",
                            if s.review.saving {
                                "匯出中…"
                            } else {
                                "匯出 CSV"
                            },
                            false,
                        )
                        .tooltip(tip("輸出比對結果、原因、時間範圍及未能解碼的檔案"))
                        .when(!s.compared || s.busy() || s.review.saving, |d| {
                            d.opacity(0.4)
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.export_duplicates(cx))),
                    )
                    .child(
                        chip("dup-scan", action, !queued)
                            .tooltip(tip(help))
                            .when(!queued && !start_enabled, |d| d.opacity(0.55))
                            .when(queued, |d| {
                                d.on_click(
                                    cx.listener(|this, _, _, cx| this.cancel_queued_compare(cx)),
                                )
                            })
                            .when(!queued && start_enabled, |d| {
                                d.on_click(cx.listener(|this, _, _, cx| this.request_compare(cx)))
                            }),
                    );
                block = block.child(line1);
                if queued {
                    let hint = if s.task.as_ref().is_some_and(|c| c.paused()) {
                        "已排定比對。請按「繼續」恢復索引，完成後會自動開始比對。"
                    } else {
                        "已排定比對，前一項工作完成後會自動開始。"
                    };
                    block = block.child(minor(hint).text_color(rgb(TEAL)));
                } else if s.index_active() && !s.data.rows.is_empty() && start_enabled {
                    block = block.child(
                        minor("索引處理中。現在按「開始比對」即可排定比對。").text_color(rgb(TEAL)),
                    );
                }
                if s.cfg.scope.is_empty() {
                    block = block.child(minor(
                        "預設比對已掃描的位置。可直接加入其他資料夾，系統會略過雲端占位檔與硬連結。",
                    ))
                } else {
                    let mut scopes = line()
                        .id("dup-scopes")
                        .w_full()
                        .h(px(31.))
                        .gap_2()
                        .overflow_x_scroll();
                    for (i, path) in s.cfg.scope.iter().enumerate() {
                        let path = path.clone();
                        scopes = scopes.child(
                            chip(
                                ("scope", i),
                                if !editable {
                                    title(&path)
                                } else {
                                    format!("{}  ×", title(&path))
                                },
                                false,
                            )
                            .tooltip(tip(path.display().to_string()))
                            .when(editable, |d| {
                                d.on_click(cx.listener(move |this, _, _, cx| {
                                    this.space.toggle_path(List::Scope, path.clone());
                                    cx.notify()
                                }))
                            }),
                        );
                    }
                    block = block.child(scopes)
                }
                let formats = s.cfg.compare.selected_formats();
                if (0..crate::media_compare::formats::LABELS.len())
                    .any(|i| formats.status(i) != Some(true))
                {
                    let text = format!("副檔名　{}", formats.summary());
                    block = block.child(
                        minor(text.clone())
                            .text_color(rgb(TEAL))
                            .id("active-extensions")
                            .tooltip(tip(text)),
                    );
                }
                if s.compared || streaming {
                    block = block.child(self.result_tabs(cx));
                }
                if !s.busy() && !s.review.partial && s.review.tab == 0 && !s.dups.groups.is_empty()
                {
                    block = block.child(
                        bar()
                            .child(
                                minor(format!(
                                    "{} 組　最多可少用 {}",
                                    s.dups.groups.len(),
                                    format_bytes(s.dups.potential)
                                ))
                                .flex_1(),
                            )
                            .child(
                                chip(
                                    "dup-rule",
                                    ["保留最新", "保留最舊", "保留最短路徑"][s.rule],
                                    false,
                                )
                                .tooltip(tip("點擊切換，優先保留與保護位置可在索引設定指定"))
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.space.rule = (this.space.rule + 1) % 3;
                                        cx.notify()
                                    },
                                )),
                            )
                            .child(chip("dup-mark", "勾選其餘副本", true).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.space.apply_rule();
                                    cx.notify()
                                },
                            ))),
                    );
                }
            }
            Page::Plan => {
                let enabled = !s.plan.is_empty() && !s.running() && !s.scan_queued;
                let has_goal = s.cfg.target > 0;
                let summary = if has_goal {
                    format!(
                        "已選 {} 項 · {} / 目標 {}",
                        s.plan.len(),
                        format_bytes(s.estimate),
                        format_bytes(s.cfg.target)
                    )
                } else {
                    format!(
                        "已選 {} 項 · 預估占用 {}",
                        s.plan.len(),
                        format_bytes(s.estimate)
                    )
                };
                block = block.child(
                    bar()
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(summary),
                        )
                        .child(
                            chip(
                                "toggle-plan-goal",
                                if s.goal_expanded {
                                    "收起目標"
                                } else if has_goal {
                                    "變更目標"
                                } else {
                                    "設定目標"
                                },
                                false,
                            )
                            .on_click(cx.listener(|this, _, w, cx| {
                                this.space.goal_expanded = !this.space.goal_expanded;
                                if this.space.goal_expanded {
                                    this.space.goal.focus_handle(cx).focus(w, cx);
                                } else {
                                    this.focus.focus(w, cx);
                                }
                                cx.notify();
                            })),
                        ),
                );
                if has_goal {
                    let progress = (s.estimate as f64 / s.cfg.target as f64).min(1.) as f32;
                    block = block.child(
                        div()
                            .w_full()
                            .h(px(4.))
                            .rounded_full()
                            .bg(rgb(BORDER))
                            .child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .w(relative(progress))
                                    .bg(rgb(TEAL)),
                            ),
                    );
                }
                if s.goal_expanded {
                    block = block.child(
                        bar()
                            .child(minor("釋放目標"))
                            .child(field("space-goal", s.goal.clone()))
                            .child(
                                chip("goal-set", "套用", false)
                                    .tooltip(tip("例如 50GB，留空可移除目標"))
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        this.apply_space_goal(w, cx);
                                    })),
                            ),
                    );
                }
                if !s.plan.is_empty() {
                    let controls = bar()
                        .child(chip("plan-reset", "取消全選", false).when(enabled, |d| {
                            d.on_click(cx.listener(|this, _, _, cx| {
                                this.space.plan.clear();
                                this.space.plan_totals();
                                this.space.reset_scroll();
                                cx.notify();
                            }))
                        }))
                        .child(div().flex_1().min_w_0())
                        .child(
                            chip(
                                "plan-basket",
                                if width < 495. {
                                    "暫存籃"
                                } else {
                                    "加入暫存籃"
                                },
                                false,
                            )
                            .when(enabled, |d| {
                                d.on_click(cx.listener(|this, _, _, cx| {
                                    let paths = this
                                        .space
                                        .planned
                                        .iter()
                                        .map(|&i| this.space.data.rows[i].path.clone())
                                        .collect::<Vec<_>>();
                                    if !paths.is_empty() {
                                        this.collect_paths(paths, cx);
                                        this.space.info(this.status.clone());
                                        cx.notify();
                                    }
                                }))
                            }),
                        )
                        .child(chip("plan-move", "移動至…", false).when(enabled, |d| {
                            d.on_click(
                                cx.listener(|this, _, _, cx| this.space_pick(List::Move, cx)),
                            )
                        }))
                        .child(
                            chip(
                                "plan-trash",
                                if width < 495. {
                                    "回收…"
                                } else {
                                    "移至資源回收筒…"
                                },
                                false,
                            )
                            .text_color(rgb(RED))
                            .when(enabled, |d| {
                                d.on_click(cx.listener(|this, _, w, cx| {
                                    if !this.space.running() && !this.space.plan.is_empty() {
                                        this.focus.focus(w, cx);
                                        this.space.confirm = Some(ST::Organize(None));
                                        cx.notify();
                                    }
                                }))
                            }),
                        );
                    block = block
                        .child(controls.when(!enabled, |d| d.opacity(0.48)))
                        .child(minor("移至資源回收筒後，檔案仍會占用空間，直到清空為止。"));
                } else if !s.free_delta.is_empty() {
                    block = block.child(minor(s.free_delta.clone()));
                }
            }
            _ => {}
        }
        block
    }

    fn space_item(&self, n: usize, width: f32, cx: &Cx) -> Stateful<Div> {
        let s = &self.space;
        let (group, i) = match s.page {
            Page::Dups => s.dups.mapped.get(n).map(|&(g, i)| (Some(g), i)),
            Page::Plan => s.planned.get(n).map(|&i| (None, i)),
            Page::Large => s.cleanup_rows().get(n).map(|&i| (None, i)),
            Page::Tree => s.tree_rows.get(n).map(|&i| (None, i)),
            _ => s.matches.get(n).map(|&i| (None, i)),
        }
        .unwrap_or((None, usize::MAX));
        let Some(r) = s.data.rows.get(i) else {
            return div().id(("outdated-row", n)).h(px(52.));
        };
        let total = s.data.totals[i];
        let selected = s.plan.contains(&i);
        let tree = s.page == Page::Tree;
        let protected = s.cfg.protected(&r.path);
        let allowed = s.cfg.can_plan(r);
        let location = r.path.display().to_string();
        let tooltip = format!(
            "{}\n大小 {}　占用 {}　{}",
            location,
            format_bytes(total.logical),
            format_bytes(total.bytes),
            space::date(r.modified)
        );
        let parent = s.data.parents[i]
            .map(|p| s.data.totals[p])
            .unwrap_or(s.data.grand);
        let ratio = total.bytes as f64 / parent.bytes.max(1) as f64;
        let share = total.bytes as f64 / s.data.grand.bytes.max(1) as f64;
        let secondary = if r.online {
            "僅限線上　·　不會自動下載".to_owned()
        } else if r.dir {
            format!(
                "{} 個檔案　{} 個子資料夾　{}",
                total.files,
                total.dirs,
                space::date(r.modified)
            )
        } else if tree {
            format!(
                "{}　·　{}　·　{}",
                space::category(&r.path),
                format_bytes(r.size),
                space::date(r.modified)
            )
        } else {
            location
        };
        let mut row = line()
            .id(("space-file", n))
            .w_full()
            .h(px(52.))
            .gap_2()
            .px_2()
            .border_b_1()
            .border_color(rgb(BORDER))
            .when(selected, |d| d.bg(rgb(MINT)))
            .when(!selected, |d| d.hover(|d| d.bg(rgb(HOVER))))
            .when(
                group.is_some()
                    && n > 0
                    && s.dups.mapped.get(n - 1).is_some_and(|v| Some(v.0) != group),
                |d| d.border_t_2().border_color(rgb(TEAL)),
            );
        if r.dir {
            row = row.child(small("open-level", "\u{e8b7}", "查看資料夾容量").on_click(
                cx.listener(move |this, _, w, cx| {
                    this.space.enter_folder(Some(i));
                    this.space_page(Page::Tree, w, cx)
                }),
            ))
        } else if allowed
            && (s.running() || s.scan_queued || s.page == Page::Dups && s.review.partial)
        {
            row = row.child(
                line()
                    .id("locked-selection")
                    .size(px(32.))
                    .flex_shrink_0()
                    .justify_center()
                    .opacity(0.5)
                    .tooltip(tip(if s.page == Page::Dups {
                        "工作進行中或比對未完成，暫不開放勾選整理。"
                    } else {
                        "工作進行中，暫不開放勾選整理。"
                    }))
                    .child(icon(
                        if selected { "\u{e73a}" } else { "\u{e739}" },
                        MUTED,
                        15.,
                    )),
            )
        } else if allowed {
            row = row.child(
                small(
                    "check-file",
                    if selected { "\u{e73a}" } else { "\u{e739}" },
                    if selected {
                        "移出整理清單"
                    } else {
                        "加入整理清單"
                    },
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.space.toggle(i);
                    cx.notify()
                })),
            )
        } else {
            row = row.child(
                line()
                    .id("read-only")
                    .size(px(32.))
                    .justify_center()
                    .flex_shrink_0()
                    .tooltip(tip(if protected {
                        "受保護的位置"
                    } else if r.online {
                        "僅限線上"
                    } else if r.links > 1 {
                        "硬連結不列入清理"
                    } else {
                        "這個項目不符合整理條件"
                    }))
                    .child(icon(
                        if protected { "\u{e72e}" } else { "\u{e753}" },
                        MUTED,
                        14.,
                    )),
            )
        }
        if let Some(g) = group {
            row = row.child(
                div()
                    .w(px(52.))
                    .flex_shrink_0()
                    .text_color(rgb(TEAL))
                    .text_size(px(12.))
                    .child(format!("#{} ×{}", g + 1, s.dups.groups[g].len())),
            );
        }
        row = row.child(
            div()
                .id("item-name")
                .flex()
                .flex_col()
                .gap(px(3.))
                .flex_1()
                .min_w_0()
                .cursor_pointer()
                .tooltip(tip(tooltip))
                .child(
                    div()
                        .truncate()
                        .text_size(px(14.))
                        .when(selected, |d| d.font_weight(FontWeight::SEMIBOLD).text_color(rgb(TEAL)))
                        .child(title(&r.path)),
                )
                .child(minor(secondary).text_ellipsis_start())
                .on_click(cx.listener(move |this, _, w, cx| {
                    if this.space.page == Page::Dups {
                        this.space.review.tab_pinned = true;
                    }
                    this.space_preview(i, w, cx)
                })),
        );
        if tree {
            row = row.child(
                div()
                    .flex_shrink_0()
                    .w(px(if width > 740. { 142. } else { 103. }))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(minor(format!(
                        "{:.1}% / {:.1}%",
                        ratio * 100.,
                        share * 100.
                    )))
                    .child(
                        div()
                            .w_full()
                            .rounded_full()
                            .h(px(5.))
                            .bg(rgb(BORDER))
                            .child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .bg(rgb(TEAL))
                                    .w(relative(ratio.clamp(0., 1.) as f32)),
                            ),
                    ),
            );
        } else if width >= 790. {
            row = row.child(minor(space::date(r.modified)).w(px(126.)).flex_shrink_0())
        }
        row.child(
            div()
                .flex()
                .flex_col()
                .w(px(88.))
                .flex_shrink_0()
                .text_right()
                .child(div().text_size(px(13.)).child(format_bytes(if tree {
                    total.bytes
                } else {
                    total.logical
                })))
                .child(minor(if tree {
                    format_bytes(total.logical)
                } else {
                    format_bytes(total.bytes)
                })),
        )
        .child(
            small("reveal-row", "\u{e8da}", "在 AlderFlow 開啟位置")
                .on_click(cx.listener(move |this, _, w, cx| this.space_locate(i, w, cx))),
        )
        .child(
            small("basket-one", "\u{e7bf}", "加入暫存籃").on_click(cx.listener(
                move |this, _, _, cx| {
                    let Some(r) = this.space.data.rows.get(i) else {
                        return;
                    };
                    if r.online {
                        this.space.error("已略過僅限線上的檔案。");
                        cx.notify();
                        return;
                    }
                    this.collect_paths(vec![r.path.clone()], cx);
                    this.space.info(this.status.clone());
                    cx.notify()
                },
            )),
        )
        .when(group.is_some(), |row| {
            row.child(self.duplicate_delete_button(i, None, cx))
        })
    }

    pub(super) fn space_files(&self, width: f32, height: f32, cx: &Cx) -> Div {
        let s = &self.space;
        let mut body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .w_full()
            .gap_1()
            .child(self.space_controls(width, cx));
        if s.data.rows.is_empty() {
            let hint = match (s.saved_index, s.page == Page::Dups) {
                (_, false) if s.loading() => "正在讀取上次結果，可繼續使用其他功能。",
                (_, true) if s.compare_queued => "若要修改比對範圍或判定規則，請先按「取消排程」。",
                (_, true) if s.index_active() => {
                    "索引處理中。按「開始比對」後，索引完成時會自動開始比對。"
                }
                (true, true) => "按「開始比對」使用上次結果，缺少的範圍會接著掃描。",
                (true, false) => "正在讀取上次結果。若已取消，可從背景工作重試或重新掃描。",
                (false, true) => "加入資料夾或直接按「開始比對」選擇位置，程式會自動準備比對範圍。",
                (false, false) => "選擇磁碟或資料夾後，按「開始掃描」。",
            };
            return body.child(empty(hint));
        }
        if s.page == Page::Dups
            && s.review.tab != 0
            && (s.compared || s.task.as_ref().is_some_and(|c| c.is_comparing()))
        {
            return body.child(self.visual_matches(cx));
        }
        if s.page == Page::Map {
            if s.tree_rows.is_empty() {
                return body.child(empty("目前沒有可顯示的內容。"));
            }
            return body.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.space_map(width, (height - 73.).max(95.), cx)),
            );
        }
        let len = match s.page {
            Page::Tree => s.tree_rows.len(),
            Page::Large => s.cleanup_rows().len(),
            Page::Find => s.matches.len(),
            Page::Plan => s.planned.len(),
            Page::Dups => s.dups.mapped.len(),
            _ => 0,
        };
        if len == 0 {
            let msg = if s.page == Page::Find && s.searching {
                "正在搜尋…"
            } else if s.page == Page::Dups && s.task.as_ref().is_some_and(|c| c.is_comparing()) {
                "這個類別尚無結果，找到符合的檔案時會自動顯示。"
            } else if s.page == Page::Dups && s.compare_queued {
                "等候索引完成後顯示新的比對結果。"
            } else if s.page == Page::Dups && s.index_active() {
                "索引處理中。可先設定「判定規則」或按「開始比對」排定比對。"
            } else if s.page == Page::Dups && !s.compared {
                "先設定「判定規則」，再按「開始比對」。圖片和影片會分開處理。"
            } else if s.page == Page::Plan {
                "清單目前是空的。先從上方分類或空間瀏覽勾選要整理的檔案。"
            } else if s.page == Page::Large {
                match s.cleanup {
                    Cleanup::Large => "這個範圍沒有符合大小條件的檔案。",
                    Cleanup::Old => "沒有超過一年未修改的檔案。",
                    Cleanup::Empty => "沒有空檔案或空資料夾。",
                }
            } else {
                "目前沒有符合的項目。"
            };
            return body.child(empty(msg));
        }
        let headers = bar()
            .px_2()
            .gap_2()
            .border_b_1()
            .border_color(rgb(BORDER))
            .bg(rgb(SUBTLE))
            .child(
                minor(if s.page == Page::Dups {
                    format!("{len} 項　同組大小、SHA-256 與逐位元組內容均相同")
                } else {
                    format!("名稱與位置　{len} 項")
                })
                .pl(px(40.))
                .min_w_0()
                .flex_1(),
            )
            .when(s.page == Page::Tree, |d| {
                d.child(minor("上層 / 總占比").w(px(if width > 740. { 142. } else { 103. })))
            })
            .when(s.page != Page::Tree && width >= 790., |d| {
                d.child(minor("修改日期").w(px(126.)))
            })
            .child(
                minor(if s.page == Page::Tree {
                    "占用 / 大小"
                } else {
                    "大小 / 占用"
                })
                .w(px(88.))
                .text_right(),
            )
            .child(minor("操作").w(px(72.)).text_center());
        let list = uniform_list(
            format!("space-{:?}-{:?}", s.page, s.folder),
            len,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|i| this.space_item(i, width, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&s.list)
        .size_full();
        body = body
            .child(headers)
            .child(div().flex_1().min_h_0().overflow_hidden().child(list));
        body
    }
}
