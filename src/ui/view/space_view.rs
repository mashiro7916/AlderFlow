use super::super::space_app::{List, Page, Task as ST};
use super::*;
use crate::space;
mod comparison_view;
mod space_lists;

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
            .child("刪除");
        if s.can_delete_duplicate(target, other) {
            button
                .text_color(rgb(RED))
                .cursor_pointer()
                .hover(|d| d.border_color(rgb(RED)).bg(rgb(PAPER)))
                .tooltip(tip("將此檔案移到資源回收筒，操作前會先確認"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.ask_delete_duplicate(target, other, cx)
                }))
        } else {
            let reason = if s.busy() || s.review.partial {
                "工作進行中或比對未完成，暫時無法刪除。"
            } else if s
                .data
                .rows
                .get(target)
                .is_some_and(|r| s.cfg.protected(&r.path))
            {
                "此檔案位於受保護的位置。"
            } else {
                "此檔案無法安全刪除，請檢查整理清單及比對結果。"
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
            Page::Find => "高速搜尋",
            Page::Dups => "重複檔案",
            Page::Settings => "掃描設定",
            _ => "空間分析",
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
                        .tooltip(tip("返回上一頁　Esc"))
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
            row = row.child(minor(format!("上次掃描 {}", space::date(s.cfg.last))));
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
                    .tooltip(tip("掃描範圍、排除位置與儲存設定"))
                    .child(icon("\u{e713}", INK, 16.))
                    .when(width >= 800., |d| d.child(minor("掃描設定").text_color(rgb(SECONDARY))))
                    .on_click(cx.listener(|this, _, w, cx| this.space_page(Page::Settings, w, cx))),
            );
        }
        if space::DUPLICATE_ANALYSIS && s.page == Page::Settings {
            row = row.child(
                chip("media-settings", "效能與快取", false)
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
            (Home, "總覽"),
            (Tree, "瀏覽"),
            (Large, "清理"),
            (History, "歷史"),
        ];
        let scan_label = if s.scan_queued {
            "等待掃描"
        } else if s.index_active() && !s.loading() {
            "掃描中"
        } else if s.saved_index || !s.data.rows.is_empty() {
            "重新掃描"
        } else {
            "開始掃描"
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
                d.child(minor(format!("掃描範圍　{} 個位置", s.cfg.roots.len())).pr_3())
            })
            .when(choose_scope, |d| {
                let label = if show_scope { "加入資料夾" } else { "選擇範圍" };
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
                            "請先選擇磁碟或資料夾"
                        } else if s.scan_queued {
                            "這次掃描已排入背景工作"
                        } else if s.loading() {
                            "等上次結果載入後，掃描選定範圍"
                        } else if !can_scan {
                            "請在背景工作查看進度"
                        } else {
                            "掃描選定的磁碟與資料夾　F5"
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
            ("正在載入上次結果", "載入後會自動顯示這一頁。")
        } else if s.index_active() || s.scan_queued {
            (
                "正在準備分析結果",
                "掃描進度會顯示在下方，你可以先使用其他頁面。",
            )
        } else if s.saved_index {
            ("尚未載入上次結果", "可以在背景工作重試，或重新掃描。")
        } else if s.cfg.roots.is_empty() {
            (
                "還沒有分析結果",
                "按「選擇範圍」，加入磁碟或資料夾後再開始掃描。",
            )
        } else {
            ("已選好掃描範圍", "按「開始掃描」或 F5 取得分析結果。")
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
                    chip("return-to-scope", "查看掃描範圍", false).on_click(cx.listener(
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
            let paused = control.paused();
            let stopping = control.cancelled.load(Ordering::Relaxed);
            let (stage, n, b, path, index_step) =
                control.status.lock().map(|v| v.clone()).unwrap_or_default();
            let status = if stopping {
                "正在停止"
            } else if paused {
                "已暫停"
            } else {
                stage.as_str()
            };
            let mut detail = div().id("scan-stage").flex_1().min_w_0().text_size(px(12.));
            if comparing {
                let summary = control.summary();
                let top = format!("{status}　{summary}");
                let activity = format!(
                    "已找到 {} 組完全相同、{} 組其他結果　{}",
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
                        format!("{status} · {stage}")
                    } else {
                        stage.clone()
                    };
                    let total = if s.loading() {
                        format!("已載入 {n} 筆")
                    } else {
                        format!("已掃描 {n} 項 · {}", format_bytes(b))
                    };
                    match step {
                        space::IndexStep::Rows(done) if n > 0 => {
                            let percent = (done as u64).saturating_mul(100) / n;
                            format!(
                                "{title}　{done} / {n} 筆（{percent}%）　{total}　{}",
                                path.display()
                            )
                        }
                        _ => format!("{title}　{total}"),
                    }
                } else if n == 0 && b == 0 {
                    format!("{status}　{}", path.display())
                } else if s.loading() || stage.starts_with("準備增量更新") {
                    format!("{status}　已處理 {n} 筆　{}", path.display())
                } else {
                    format!("{status}　{n} 項　{}　{}", format_bytes(b), path.display())
                };
                let text = if s.compare_queued && !stopping {
                    format!("已排定比對　·　{text}")
                } else {
                    text
                };
                detail = detail.truncate().tooltip(tip(text.clone())).child(text);
            }
            row = row
                .child(icon(if paused { "\u{e769}" } else { "\u{e895}" }, if paused { SECONDARY } else { TEAL }, 16.))
                .child(detail)
                .child(
                    chip("pause-space", if paused { "繼續" } else { "暫停" }, paused)
                        .when(stopping, |d| d.opacity(0.4))
                        .when(!stopping, |d| {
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
                            "停止並保留結果"
                        } else {
                            "取消"
                        },
                        false,
                    )
                    .when(stopping, |d| d.opacity(0.4))
                    .when(!stopping, |d| {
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
                "Ctrl+F 輸入關鍵字　　F5 更新範圍　　按欄位名稱排序".to_string()
            } else {
                s.status.clone()
            };
            row = row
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
                        .tooltip(tip(notice.clone()))
                        .child(notice),
                )
                .when(self.failed && !self.failed_paths.is_empty(), |r| {
                    r.child(chip("space-locks", "查詢占用", false).on_click(cx.listener(
                        |this, _, w, cx| this.show_locks(this.failed_paths.clone(), w, cx),
                    )))
                })
                .when(!s.plan.is_empty() && s.page != Page::Plan, |d| {
                    d.child(
                        chip(
                            "space-plan",
                            format!(
                                "查看整理清單　{} 項 · {}",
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
                "將這個檔案移到資源回收筒？",
                if other.is_some() {
                    match s.review.preview.as_ref().map_or(s.review.tab, |v| v.pair.tab) {
                        3 => "兩支影片只有部分內容重疊。這會移走下方整支影片，包含未重疊的部分。",
                        4 => "這兩個檔案名稱相同，內容可能不同。請確認要移走的是下方檔案。",
                        _ => "兩個檔案的畫面相似，內容可能不同。請確認要移走的是下方檔案。",
                    }
                } else {
                    "只會移走下方這個檔案，同組的其他副本會保留。"
                }.to_owned(),
                "移到資源回收筒",
            ),
            ST::Clear=>("清除本機索引？","會移除此位置的檔案索引、30 天容量快照與比對快取，並關閉自動更新。原始檔案不受影響。".to_owned(),"確認清除"),
            _=>("移到資源回收筒？",format!("共 {} 個檔案，預估占用 {}。移到回收筒後通常仍占用原磁碟空間，不會自動清空。",s.plan.len(),format_bytes(s.estimate)),"確認回收"),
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
                    .child(format!(
                        "一般檔案 {ordinary} 個　·　完全相同副本 {copies} 個"
                    )),
            );
            if ordinary != 0 {
                box_ = box_.child(
                    minor("一般檔案不一定有其他副本，請確認清單中的路徑。").text_color(rgb(RED)),
                );
            }
            for &i in s.planned.iter().take(4) {
                box_ = box_
                    .child(minor(s.data.rows[i].path.display().to_string()).text_ellipsis_start());
            }
            if s.planned.len() > 4 {
                box_ = box_.child(minor(format!("另有 {} 項", s.planned.len() - 4)))
            }
        }
        box_ = box_.child(
            line()
                .gap_2()
                .justify_end()
                .child(
                    chip("space-no", "取消", false).on_click(cx.listener(|this, _, _, cx| {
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
                        .child(chip("types-back", "返回總覽", false).on_click(
                            cx.listener(|this, _, w, cx| this.space_page(Page::Home, w, cx)),
                        ))
                        .child(minor("檔案類型")),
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
