use super::*;
use super::dialogs::{modal_action, modal_backdrop, modal_close, modal_header, modal_surface, problem_banner};
use crate::history::{Effect, Kind, Record};

fn label_with_tip(id: &'static str, text: String, color: u32) -> Stateful<Div> {
    div()
        .id(id)
        .min_w_0()
        .truncate()
        .text_size(px(12.))
        .text_color(rgb(color))
        .tooltip(tip(text.clone()))
        .child(text)
}

fn history_path(label: &'static str, value: String) -> Div {
    line()
        .w_full()
        .min_w_0()
        .gap_2()
        .child(minor(label).flex_shrink_0())
        .child(
            label_with_tip(label, value, INK)
                .flex_1()
                .text_ellipsis_start(),
        )
}

fn effect_row(i: usize, kind: Kind, e: &Effect) -> Stateful<Div> {
    let (status, color) = if e.undone {
        ("已復原".to_owned(), TEAL)
    } else if let Some(problem) = &e.undo_issue {
        (format!("已保留　{problem}"), RED)
    } else if let Some(note) = &e.note {
        let state = if e.ok { "無法復原" } else { "未完成" };
        (format!("{state}　{note}"), if e.ok { MUTED } else { RED })
    } else {
        ("已完成".to_owned(), TEAL)
    };
    let origin = e
        .source
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| {
            match kind {
                Kind::Paste => "剪貼簿",
                Kind::Archive => "暫存籃",
                Kind::Folder => "新增資料夾",
                _ => "未取得來源",
            }
            .to_owned()
        });
    let target = if kind == Kind::Recycle {
        "資源回收筒".to_owned()
    } else {
        e.target
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "未取得目的地".to_owned())
    };
    let name = e
        .source
        .as_ref()
        .or(e.target.as_ref())
        .map(|p| title(p))
        .unwrap_or_else(|| kind.label().to_owned());
    div()
        .id(("history-effect", i))
        .w_full()
        .h(px(104.))
        .min_w_0()
        .flex()
        .flex_col()
        .justify_center()
        .gap(px(4.))
        .px(px(16.))
        .border_b_1()
        .border_color(rgb(BORDER))
        .child(
            div()
                .truncate()
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(name),
        )
        .child(history_path("來源", origin))
        .child(history_path(if e.ok { "去向" } else { "目標" }, target))
        .child(label_with_tip("effect-state", status, color))
}

fn state_color(record: &Record) -> u32 {
    if record.counts.issues > 0 || record.counts.done == 0 {
        RED
    } else if record.counts.undone == record.counts.done {
        MUTED
    } else if record.error {
        RED
    } else {
        TEAL
    }
}

impl Browser {
    fn history_row(&self, i: usize, selected: u64, cx: &Cx) -> Stateful<Div> {
        let r = &self.timeline[i];
        let id = r.id;
        let active = id == selected;
        let color = state_color(r);
        let count = format!("{} / {} 項", r.counts.done, r.effects.len());
        div()
            .id(("op-history", i))
            .w_full()
            .h(px(84.))
            .min_w_0()
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(4.))
            .px_3()
            .cursor_pointer()
            .border_b_1()
            .border_color(rgb(BORDER))
            .when(active, |d| d.bg(rgb(MINT)).border_color(rgb(ACTIVE_LINE)))
            .when(!active, |d| d.hover(|h| h.bg(rgb(HOVER))))
            .child(
                line()
                    .w_full()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(14.))
                            .text_color(rgb(if active { TEAL } else { INK }))
                            .child(r.kind.label()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(12.))
                            .text_color(rgb(color))
                            .child(r.state()),
                    ),
            )
            .child(
                div()
                    .truncate()
                    .text_ellipsis_middle()
                    .text_size(px(13.))
                    .child(r.first_name()),
            )
            .child(
                line()
                    .w_full()
                    .gap_2()
                    .child(minor(r.at.clone()).flex_1())
                    .child(minor(count).flex_shrink_0()),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.dialog = Some(Modal::Timeline {
                    selected: Some(id),
                    confirm: false,
                });
                cx.notify()
            }))
    }

    fn undo_controls(&self, r: &Record, confirm: bool, cx: &Cx) -> Div {
        let id = r.id;
        let busy = self.pending > 0;
        let n = r.counts.eligible;
        let can = n > 0 && !busy;
        let mut area = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_2()
            .px(px(16.))
            .py_3()
            .border_t_1()
            .border_color(rgb(BORDER))
            .bg(rgb(SUBTLE));
        if let Some(msg) = &r.last_undo {
            area = area.child(label_with_tip(
                "undo-status",
                msg.clone(),
                if r.counts.issues > 0 { RED } else { TEAL },
            ));
        }
        if can && confirm {
            area = area
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(r.kind.instruction()),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(MUTED))
                        .child("同名、已修改或無法辨識的項目會略過，其餘項目照常復原。"),
                )
                .child(
                    line()
                        .justify_end()
                        .gap_2()
                        .child(
                            modal_action("undo-cancel", None)
                                .child("取消")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.dialog = Some(Modal::Timeline {
                                        selected: Some(id),
                                        confirm: false,
                                    });
                                    cx.notify();
                                })),
                        )
                        .child(
                            modal_action("undo-accept", Some(TEAL))
                                .child(format!("確認復原 {n} 項"))
                                .on_click(cx.listener(|this, _, w, cx| this.submit(w, cx))),
                        ),
                );
        } else {
            let hint = if busy {
                "正在處理檔案…".to_owned()
            } else if can {
                format!("可復原 {n} 項")
            } else if r.counts.undone > 0 {
                "沒有其他可復原的項目".to_owned()
            } else {
                "這筆操作無法復原，請查看明細。".to_owned()
            };
            area = area.child(line().gap_2().child(minor(hint).flex_1()).when(can, |d| {
                d.child(
                    modal_action("undo-review", Some(TEAL))
                        .child(icon("\u{e7a7}", PAPER, 14.))
                        .child("檢視復原內容")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.dialog = Some(Modal::Timeline {
                                selected: Some(id),
                                confirm: true,
                            });
                            cx.notify();
                        })),
                )
            }));
        }
        area
    }

    pub(super) fn timeline_modal(
        &self,
        selected: Option<u64>,
        confirm: bool,
        bounds: Size<Pixels>,
        cx: &Cx,
    ) -> Div {
        let can_clear = self.timeline_ready && !self.timeline.is_empty() && self.pending == 0;
        let mut panel = modal_surface()
            .w((bounds.width - px(40.)).min(px(992.)))
            .h((bounds.height - px(40.)).min(px(680.)))
            .child(
                modal_header("\u{e81c}", "操作紀錄", TEAL)
                    .child(
                        minor(format!("{} 筆　·　本機保留 30 天", self.timeline.len()))
                            .flex_1()
                            .min_w_0(),
                    )
                    .when(bounds.width >= px(900.), |d| {
                        d.child(minor("Ctrl+Z 復原最近一次操作").flex_shrink_0())
                    })
                    .child(
                        line()
                            .id("history-clear-all")
                            .flex_shrink_0()
                            .h(px(32.))
                            .px(px(10.))
                            .justify_center()
                            .rounded_md()
                            .text_size(px(13.))
                            .text_color(rgb(if can_clear { RED } else { DIM }))
                            .child("清除全部紀錄")
                            .when(can_clear, |button| {
                                button
                                    .cursor_pointer()
                                    .hover(|d| d.bg(rgb(0xfce9e8)))
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        if this.timeline_ready
                                            && !this.timeline.is_empty()
                                            && this.pending == 0
                                        {
                                            this.prompt(Modal::ClearHistory, w, cx);
                                        }
                                    }))
                            }),
                    )
                    .child(modal_close("history-close", cx)),
            );
        if let Some(msg) = &self.timeline_notice {
            panel = panel.child(problem_banner("history-warning", msg.clone()));
        }
        if let Some(r) = selected
            .and_then(|id| self.timeline.iter().find(|r| r.id == id))
            .or_else(|| self.timeline.first())
        {
            let id = r.id;
            let left = uniform_list(
                "timeline-operations",
                self.timeline.len(),
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    range
                        .map(|i| this.history_row(i, id, cx))
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.timeline_scroll)
            .size_full();
            let record = Arc::clone(r);
            let details = uniform_list(
                format!("history-details-{id}"),
                r.effects.len(),
                cx.processor(move |_, range: std::ops::Range<usize>, _, _| {
                    range
                        .map(|i| effect_row(i, record.kind, &record.effects[i]))
                        .collect::<Vec<_>>()
                }),
            )
            .size_full();
            let total = r.effects.len();
            let count = format!(
                "完成 {} 項　未完成 {} 項　已復原 {} 項",
                r.counts.done,
                total - r.counts.done,
                r.counts.undone
            );
            let header = div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .px(px(16.))
                .py_3()
                .bg(rgb(SUBTLE))
                .flex_shrink_0()
                .border_b_1()
                .border_color(rgb(BORDER))
                .child(
                    line()
                        .gap_2()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(16.))
                                .child(r.kind.label()),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(state_color(r)))
                                .child(r.state()),
                        )
                        .child(div().flex_1())
                        .child(minor(r.at.clone())),
                )
                .child(minor(count))
                .child(label_with_tip(
                    "history-summary",
                    r.message.clone(),
                    if r.error { RED } else { INK },
                ));
            panel = panel.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        div()
                            .w((bounds.width * 0.30).min(px(296.)))
                            .h_full()
                            .flex_shrink_0()
                            .bg(rgb(CHROME))
                            .border_r_1()
                            .border_color(rgb(BORDER))
                            .child(left),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .h_full()
                            .flex_1()
                            .min_w_0()
                            .child(header)
                            .child(div().flex_1().min_h_0().overflow_hidden().child(details))
                            .child(self.undo_controls(r, confirm, cx)),
                    ),
            );
        } else {
            let msg = if self.timeline_ready {
                "還沒有操作紀錄"
            } else {
                "正在載入操作紀錄…"
            };
            panel = panel.child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(icon("\u{e81c}", DIM, 34.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(msg))
                    .when(self.timeline_ready, |d| {
                        d.child(minor("複製、移動或重新命名後，可以在這裡查看明細與復原操作。"))
                    }),
            );
        }
        modal_backdrop().child(panel)
    }
}
