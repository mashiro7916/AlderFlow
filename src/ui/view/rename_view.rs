use super::*;
use super::dialogs::{modal_action, modal_backdrop, modal_footer, modal_header, modal_surface};

fn field(panel: &BatchPanel, i: usize, title: &'static str, win: &Window, cx: &Cx) -> Div {
    let input = &panel.fields[i];
    let focused = input.focus_handle(cx).is_focused(win);
    div().flex_1().min_w_0().child(minor(title)).child(
        line()
            .id(("rename-field", i))
            .w_full()
            .h(px(36.))
            .mt(px(4.))
            .px_2()
            .overflow_hidden()
            .cursor_text()
            .border_1()
            .rounded_md()
            .border_color(rgb(if focused { TEAL } else { CONTROL }))
            .bg(rgb(PAPER))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    if let Some(state) = &this.rename_panel {
                        state.fields[i].focus_handle(cx).focus(window, cx);
                        cx.notify();
                    }
                }),
            )
            .child(input.clone()),
    )
}
fn toggle((id, text): UiLabel, checked: bool, dates: bool, cx: &Cx) -> Stateful<Div> {
    line()
        .id(id)
        .w_full()
        .gap_2()
        .h(px(32.))
        .cursor_pointer()
        .rounded_md()
        .hover(|d| d.bg(rgb(HOVER)))
        .child(
            line()
                .justify_center()
                .size(px(16.))
                .border_1()
                .rounded_sm()
                .border_color(rgb(if checked { TEAL } else { DIM }))
                .when(checked, |d| {
                    d.bg(rgb(TEAL)).child(icon("\u{e73e}", PAPER, 11.))
                }),
        )
        .child(div().text_size(px(13.)).child(text))
        .on_click(cx.listener(move |this, _, w, cx| {
            if let Some(b) = this.rename_panel.as_mut() {
                if dates {
                    b.dated = !b.dated
                } else {
                    b.numbered = !b.numbered
                }
                this.focus.focus(w, cx);
                this.replan(cx);
            }
        }))
}

impl Browser {
    pub(super) fn batch_window(&self, panel: &BatchPanel, win: &Window, cx: &Cx) -> Div {
        let bounds = win.viewport_size();
        let width = (bounds.width - px(40.)).min(px(1040.));
        let height = (bounds.height - px(40.)).min(px(648.));
        let titlebar = modal_header("\u{e8ac}", crate::tr!("批次重新命名", "名前の一括変更", "Batch rename"), TEAL)
            .child(minor(item_count(panel.items.len())))
            .child(div().flex_1())
            .child(
                line()
                    .id("batch-x")
                    .cursor_pointer()
                    .justify_center()
                    .size(px(32.))
                    .tooltip(tip(crate::tr!("關閉　Esc", "閉じる　Esc", "Close   Esc")))
                    .rounded_md()
                    .hover(|d| d.bg(rgb(HOVER)))
                    .child(icon("\u{e711}", MUTED, 14.))
                    .on_click(cx.listener(|this, _, w, cx| this.finish_batch(w, cx))),
            );
        let digits = line()
            .gap_2()
            .mt(px(3.))
            .child(field(panel, 4, crate::tr!("起始號碼", "開始番号", "Start at"), win, cx))
            .child(field(panel, 5, crate::tr!("位數", "桁数", "Digits"), win, cx));
        let spacer = || div().h(px(12.));
        let rules = div()
            .id("batch-rules")
            .w((width * 0.29).min(px(280.)).max(px(236.)))
            .flex_shrink_0()
            .overflow_y_scroll()
            .h_full()
            .p(px(16.))
            .bg(rgb(CHROME))
            .border_r_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .mb_3()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(crate::tr!("命名規則", "命名規則", "Naming rules")),
            )
            .child(field(panel, 0, crate::tr!("尋找文字", "検索する文字列", "Find text"), win, cx))
            .child(spacer())
            .child(field(panel, 1, crate::tr!("取代為", "置換後の文字列", "Replace with"), win, cx))
            .child(spacer())
            .child(
                line()
                    .gap_2()
                    .child(field(panel, 2, crate::tr!("開頭加上", "先頭に追加", "Prefix"), win, cx))
                    .child(field(panel, 3, crate::tr!("結尾加上", "末尾に追加", "Suffix"), win, cx)),
            )
            .child(div().mt_3().mb_2().h(px(1.)).bg(rgb(BORDER)))
            .child(toggle(ui_label!("加上修改日期", "更新日を追加", "Add date modified"), panel.dated, true, cx))
            .child(toggle(ui_label!("加上流水號", "連番を追加", "Add sequence numbers"), panel.numbered, false, cx))
            .when(panel.numbered, |d| d.child(digits))
            .child(
                div()
                    .mt_3()
                    .text_color(rgb(MUTED))
                    .text_size(px(12.))
                    .line_height(px(19.))
                    .child(crate::tr!(
                        "保留副檔名，依目前排列順序編號。",
                        "拡張子は維持し、現在の並び順で番号を付けます。",
                        "Extensions are kept. Numbers follow the current sort order."
                    )),
            );
        let columns = line()
            .px_3()
            .h(px(36.))
            .w_full()
            .flex_shrink_0()
            .bg(rgb(SUBTLE))
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(div().flex_1().child(minor(crate::tr!("原始名稱", "元の名前", "Original name")).font_weight(FontWeight::SEMIBOLD)))
            .child(div().w(px(30.)))
            .child(div().flex_1().child(minor(crate::tr!("新名稱預覽", "新しい名前のプレビュー", "New name preview")).font_weight(FontWeight::SEMIBOLD)));
        let list = uniform_list(
            "batch-preview",
            panel.items.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, _| {
                let Some(panel) = this.rename_panel.as_ref() else {
                    return Vec::<Stateful<Div>>::new();
                };
                range
                    .filter_map(|i| {
                        let original = panel.items.get(i)?;
                        let change = panel.changes.get(i);
                        let issue = change.and_then(|c| c.issue.as_deref());
                        let changed = change.is_some_and(|c| c.changed);
                        let fg = if issue.is_some() {
                            RED
                        } else if changed {
                            TEAL
                        } else {
                            MUTED
                        };
                        let name = if panel.waiting {
                            "…"
                        } else {
                            change.map(|c| c.name.as_str()).unwrap_or(&original.name)
                        };
                        let tip_text = format!(
                            "{}\n{}\n{}",
                            original.path.display(),
                            name,
                            issue.unwrap_or("")
                        );
                        let file_name = |s: String, color: u32| {
                            div()
                                .min_w_0()
                                .truncate()
                                .text_ellipsis_middle()
                                .text_size(px(13.))
                                .text_color(rgb(color))
                                .child(s)
                        };
                        Some(
                            line()
                                .id(("batch-file", i))
                                .h(px(48.))
                                .px_3()
                                .w_full()
                                .border_b_1()
                                .border_color(rgb(BORDER))
                                .tooltip(tip(tip_text))
                                .when(issue.is_some(), |d| d.bg(rgb(0xfce9e8)))
                                .hover(|d| d.bg(rgb(HOVER)))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(file_name(original.name.clone(), SECONDARY)),
                                )
                                .child(line().w(px(30.)).justify_center().child(icon(
                                    if issue.is_some() {
                                        "\u{e7ba}"
                                    } else {
                                        "\u{e72a}"
                                    },
                                    fg,
                                    12.,
                                )))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(file_name(name.to_owned(), fg))
                                        .when_some(issue, |d, message| {
                                            d.child(
                                                div()
                                                    .truncate()
                                                    .text_size(px(12.))
                                                    .text_color(rgb(RED))
                                                    .child(message.to_owned()),
                                            )
                                        }),
                                ),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&panel.scroll)
        .size_full();
        let preview = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(columns)
            .child(div().flex_1().min_h_0().child(list));
        let body = div()
            .flex()
            .flex_row()
            .w_full()
            .flex_1()
            .min_h_0()
            .child(rules)
            .child(preview);
        let (status, tone) = if let Some(problem) = &panel.problem {
            (problem.clone(), RED)
        } else if panel.waiting {
            (crate::tr!("正在更新預覽…", "プレビューを更新中…", "Updating preview…").to_owned(), MUTED)
        } else if panel.errors > 0 {
            (crate::tf!("檢視 {} 個衝突或無效的名稱", "重複または無効な名前を確認（{} 件）", "Review conflicting or invalid names ({})", panel.errors), RED)
        } else if panel.affected == 0 {
            (crate::tr!(
                "變更命名規則後，右側會顯示新名稱。",
                "命名規則を変更すると、右側に新しい名前が表示されます。",
                "Change the rules to preview new names on the right."
            ).to_owned(), MUTED)
        } else {
            (
                crate::tf!(
                    "將重新命名 {} 項，保留原名 {} 項",
                    "{} 件の名前を変更し、{} 件は元の名前を維持します",
                    "Rename {} · Keep {} unchanged",
                    panel.affected,
                    panel.items.len() - panel.affected
                ),
                TEAL,
            )
        };
        let can_apply = panel.enabled();
        let footer = modal_footer()
            .child(
                div()
                    .id("batch-status")
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.))
                    .text_color(rgb(tone))
                    .tooltip(tip(status.clone()))
                    .child(status)
                    .when(panel.errors > 0 && !panel.waiting, |d| {
                        d.cursor_pointer().underline().on_click(cx.listener(|this, _, _, cx| {
                            if let Some(b) = &this.rename_panel {
                                if let Some(i) = b.changes.iter().position(|c| c.issue.is_some()) {
                                    b.scroll.scroll_to_item(i, ScrollStrategy::Center);
                                    cx.notify();
                                }
                            }
                        }))
                    }),
            )
            .child(
                modal_action("batch-cancel", None)
                    .child(crate::tr!("取消", "キャンセル", "Cancel"))
                    .on_click(cx.listener(|this, _, w, cx| this.finish_batch(w, cx))),
            )
            .child(
                line()
                    .id("batch-apply")
                    .px_4()
                    .h(px(36.))
                    .rounded_md()
                    .text_size(px(13.))
                    .bg(rgb(if can_apply { TEAL } else { BORDER }))
                    .text_color(rgb(if can_apply { PAPER } else { MUTED }))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(crate::tr!("套用新名稱", "新しい名前を適用", "Apply names"))
                    .when(can_apply, |d| {
                        d.cursor_pointer()
                            .hover(|d| d.opacity(0.88))
                            .on_click(cx.listener(|this, _, w, cx| this.apply_batch(w, cx)))
                    }),
            );
        modal_backdrop().child(
            modal_surface()
                .w(width)
                .h(height)
                .child(titlebar)
                .child(body)
                .child(footer),
        )
    }
}
