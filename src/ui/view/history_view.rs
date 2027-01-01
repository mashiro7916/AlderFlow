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

fn history_path((id, label): UiLabel, value: String) -> Div {
    line()
        .w_full()
        .min_w_0()
        .gap_2()
        .child(minor(label).flex_shrink_0())
        .child(
            label_with_tip(id, value, INK)
                .flex_1()
                .text_ellipsis_start(),
        )
}

fn effect_row(i: usize, kind: Kind, e: &Effect) -> Stateful<Div> {
    let (status, color) = if e.undone {
        (crate::tr!("已復原", "元に戻しました", "Undone").to_owned(), TEAL)
    } else if let Some(problem) = &e.undo_issue {
        (crate::tf!("已保留　{problem}", "保持しました　{problem}", "Kept · {problem}"), RED)
    } else if let Some(note) = &e.note {
        let state = if e.ok { crate::tr!("無法復原", "取り消し不可", "Can’t undo") } else { crate::tr!("未完成", "未完了", "Incomplete") };
        (format!("{state}　{note}"), if e.ok { MUTED } else { RED })
    } else {
        (crate::tr!("已完成", "完了", "Completed").to_owned(), TEAL)
    };
    let origin = e
        .source
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| {
            match kind {
                Kind::Paste => crate::tr!("剪貼簿", "クリップボード", "Clipboard"),
                Kind::Archive => crate::tr!("暫存籃", "バスケット", "Basket"),
                Kind::Folder => crate::tr!("新增資料夾", "新しいフォルダー", "New folder"),
                _ => crate::tr!("未取得來源", "元の場所が不明です", "Source unknown"),
            }
            .to_owned()
        });
    let target = if kind == Kind::Recycle {
        crate::tr!("資源回收筒", "ごみ箱", "Recycle Bin").to_owned()
    } else {
        e.target
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| crate::tr!("未取得目的地", "保存先が不明です", "Destination unknown").to_owned())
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
        .child(history_path(ui_label!("來源", "元の場所", "Source"), origin))
        .child(history_path(if e.ok { ui_label!("去向", "移動先", "Destination") } else { ui_label!("目標", "対象", "Target") }, target))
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
        let count = crate::tf!("{} / {} 項", "{} / {} 項目", "{} of {}", r.counts.done, r.effects.len());
        div()
            .id(("op-history", i)).keyboard_button()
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
                        .child(crate::tr!(
                            "同名、已修改或無法辨識的項目會略過，其餘項目照常復原。",
                            "同名の項目、変更済みの項目、識別できない項目はスキップし、残りを元に戻します。",
                            "Items with name conflicts, changes, or unknown identities will be skipped. All others will be restored."
                        )),
                )
                .child(
                    line()
                        .justify_end()
                        .gap_2()
                        .child(
                            modal_action("undo-cancel", None)
                                .child(crate::tr!("取消", "キャンセル", "Cancel"))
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
                                .child(crate::tf!("確認復原 {n} 項", "{n} 項目を元に戻す", "Confirm undo ({n})"))
                                .on_click(cx.listener(|this, _, w, cx| this.submit(w, cx))),
                        ),
                );
        } else {
            let hint = if busy {
                crate::tr!("正在處理檔案…", "ファイルを処理中…", "Processing files…").to_owned()
            } else if can {
                crate::tf!("可復原 {n} 項", "{n} 項目を元に戻せます", "Available to undo  {n}")
            } else if r.counts.undone > 0 {
                crate::tr!("沒有其他可復原的項目", "これ以上元に戻せません", "Nothing else to undo").to_owned()
            } else {
                crate::tr!("這筆操作無法復原，請查看明細。", "この操作は元に戻せません。詳細をご覧ください。", "This action can’t be undone. See details.").to_owned()
            };
            area = area.child(line().gap_2().child(minor(hint).flex_1()).when(can, |d| {
                d.child(
                    modal_action("undo-review", Some(TEAL))
                        .child(icon("\u{e7a7}", PAPER, 14.))
                        .child(crate::tr!("檢視復原內容", "取り消す内容を確認", "Review undo"))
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
                modal_header("\u{e81c}", crate::tr!("操作紀錄", "操作履歴", "History"), TEAL)
                    .child(
                        minor(crate::tf!("{} 筆　·　本機保留 30 天", "{} 件　·　この PC に 30 日間保存", "History ({}) · Kept locally for 30 days", self.timeline.len()))
                            .flex_1()
                            .min_w_0(),
                    )
                    .when(bounds.width >= px(900.), |d| {
                        d.child(minor(crate::tr!(
                            "Ctrl+Z 復原最近一次操作",
                            "Ctrl+Z で直前の操作を元に戻す",
                            "Ctrl+Z to undo the last action"
                        )).flex_shrink_0())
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
                            .child(crate::tr!("清除全部紀錄", "履歴をすべて消去", "Clear all history"))
                            .when(can_clear, |button| {
                                button
                                    .keyboard_button()
                                    .cursor_pointer()
                                    .hover(|d| d.bg(rgb(DANGER_WASH)))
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
            let count = crate::tf!(
                "完成 {} 項　未完成 {} 項　已復原 {} 項",
                "完了 {} 件　未完了 {} 件　取り消し済み {} 件",
                "Completed {} · Incomplete {} · Undone {}",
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
                crate::tr!("還沒有操作紀錄", "操作履歴はありません", "No history yet")
            } else {
                crate::tr!("正在載入操作紀錄…", "操作履歴を読み込み中…", "Loading history…")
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
                        d.child(minor(crate::tr!(
                            "複製、移動或重新命名後，可以在這裡查看明細與復原操作。",
                            "コピー、移動、名前の変更の詳細を確認し、操作を元に戻せます。",
                            "Review and undo copy, move, and rename actions here."
                        )))
                    }),
            );
        }
        modal_backdrop().child(panel)
    }
}
