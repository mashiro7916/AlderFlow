// Category checkboxes and the extension grid share the same draft as the rule editor.
use super::*;

fn format_check(state: Option<bool>) -> Div {
    let color = if state == Some(false) { DIM } else { TEAL };
    div()
        .size(px(16.))
        .flex_shrink_0()
        .rounded_sm()
        .border_1()
        .border_color(rgb(color))
        .flex()
        .items_center()
        .justify_center()
        .bg(rgb(if state == Some(false) { PAPER } else { TEAL }))
        .when(state == Some(true), |d| {
            d.child(icon("\u{e73e}", PAPER, 12.))
        })
        .when(state.is_none(), |d| {
            d.child(div().w(px(9.)).h(px(2.)).bg(rgb(PAPER)))
        })
}

impl Browser {
    fn format_line(&self, group: usize, row: usize, cols: usize, cx: &Cx) -> Div {
        let state = &self.space.review;
        let mut view = line().w_full().h(px(38.)).gap_1();
        let Some(entries) = state.format_groups.get(group) else {
            return view;
        };
        let Some(selection) = state.draft.as_ref().and_then(|r| r.selection.as_ref()) else {
            return view;
        };
        for n in row * cols..(row + 1) * cols {
            let Some((ext, count)) = entries.get(n) else {
                view = view.child(div().flex_1().min_w_0());
                continue;
            };
            let checked = selection.enabled(ext);
            let name = if ext.is_empty() {
                crate::tr!("無副檔名", "拡張子なし", "No extension").to_owned()
            } else {
                format!(".{ext}")
            };
            let ext = ext.clone();
            view = view.child(
                line()
                    .id(("format-cell", n))
                    .flex_1()
                    .min_w_0()
                    .h(px(34.))
                    .gap(px(7.))
                    .px_2()
                    .rounded_md()
                    .cursor_pointer()
                    .when(checked, |d| d.bg(rgb(SOFT)))
                    .hover(|d| d.bg(rgb(MINT)))
                    .tooltip(tip(crate::tf!("{name}　索引中有 {count} 個檔案", "{name}　インデックス内に {count} ファイル", "{name}　{count} indexed files")))
                    .child(format_check(Some(checked)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .child(name),
                    )
                    .when(*count > 0, |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(11.))
                                .text_color(rgb(MUTED))
                                .child(count.to_string()),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.change_formats(|s| s.set_ext(&ext, !s.enabled(&ext)), cx);
                    })),
            );
        }
        view
    }

    pub(super) fn extension_choices(&self, rules: &Rules, width: f32, cx: &Cx) -> Stateful<Div> {
        use crate::media_compare::formats;
        let state = &self.space.review;
        let active = state.format_group;
        let selection = rules.selected_formats();
        let entries = &state.format_groups[active];
        let selected = entries
            .iter()
            .filter(|(ext, _)| selection.enabled(ext))
            .count();
        let all = selection.status(active) == Some(true);
        let cols = if width >= 690. {
            3
        } else if width >= 520. {
            2
        } else {
            1
        };
        let mut categories = div()
            .id("format-groups")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(3.));
        for (g, &label) in formats::LABELS.iter().enumerate() {
            let label = super::super::super::space_home::category_label(label);
            let status = selection.status(g);
            let current = g == active;
            categories = categories.child(
                line()
                    .w_full()
                    .flex_shrink_0()
                    .h(px(35.))
                    .rounded_md()
                    .when(current, |d| d.bg(rgb(MINT)))
                    .child(
                        line()
                            .id(("format-check", g))
                            .w(px(34.))
                            .h_full()
                            .justify_center()
                            .cursor_pointer()
                            .rounded_md()
                            .hover(|d| d.bg(rgb(HOVER)))
                            .tooltip(tip(crate::tf!("{}「{label}」的所有格式", "「{label}」の全形式を{}", "{} all formats in {label}",
                                if status == Some(true) {
                                    crate::tr!("取消勾選", "選択解除", "Deselect")
                                } else {
                                    crate::tr!("勾選", "選択", "Select")
                                }
                            )))
                            .child(format_check(status))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.space.review.format_group = g;
                                this.change_formats(
                                    |s| s.set_group(g, s.status(g) != Some(true)),
                                    cx,
                                );
                            })),
                    )
                    .child(
                        line()
                            .id(("format-group", g))
                            .h_full()
                            .flex_1()
                            .min_w_0()
                            .pr_2()
                            .text_size(px(13.))
                            .cursor_pointer()
                            .rounded_md()
                            .hover(|d| d.bg(rgb(HOVER)))
                            .when(current, |d| {
                                d.text_color(rgb(TEAL)).font_weight(FontWeight::SEMIBOLD)
                            })
                            .child(div().flex_1().min_w_0().truncate().child(label))
                            .child(icon("\u{e76c}", if current { TEAL } else { DIM }, 10.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.space.review.format_group = g;
                                cx.notify();
                            })),
                    ),
            );
        }
        let list = uniform_list(
            format!("extension-grid-{active}-{cols}"),
            entries.len().div_ceil(cols),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|n| this.format_line(active, n, cols, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .size_full();

        let tools = bar()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.))
                    .text_color(rgb(TEAL))
                    .child(selection.summary()),
            )
            .child(chip("formats-all", crate::tr!("全部勾選", "すべて選択", "Select all"), false).on_click(
                cx.listener(|this, _, _, cx| this.change_formats(|s| s.set_all(true), cx)),
            ))
            .child(chip("formats-clear", crate::tr!("全部取消", "すべて解除", "Deselect all"), false).on_click(
                cx.listener(|this, _, _, cx| this.change_formats(|s| s.set_all(false), cx)),
            ));
        let left = div()
            .w(px(178.))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .pr_2()
            .border_r_1()
            .border_color(rgb(BORDER))
            .child(
                bar()
                    .pl_2()
                    .text_size(px(13.))
                    .text_color(rgb(MUTED))
                    .child(crate::tr!("檔案類別", "ファイルの種類", "File categories")),
            )
            .child(categories);
        let right = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                bar()
                    .gap_1()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(13.))
                            .child(format!(
                                "{}　{selected} / {}",
                                super::super::super::space_home::category_label(formats::LABELS[active]),
                                entries.len()
                            )),
                    )
                    .child(
                        chip("formats-only", crate::tr!("只選這類", "この種類のみ", "Only this category"), false)
                            .tooltip(tip(crate::tr!("取消其他類別，並勾選這一類的全部副檔名", "ほかの種類を解除して、この種類の拡張子をすべて選択", "Clear other categories and select every extension in this one")))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.change_formats(
                                    |s| {
                                        s.set_all(false);
                                        s.set_group(active, true);
                                    },
                                    cx,
                                )
                            })),
                    )
                    .child(
                        chip(
                            "formats-group-toggle",
                            if all { crate::tr!("取消本類", "この種類を解除", "Clear category") } else { crate::tr!("全選本類", "この種類を全選択", "Select category") },
                            false,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.change_formats(|s| s.set_group(active, !all), cx)
                        })),
                    ),
            )
            .child(div().min_h_0().flex_1().overflow_hidden().child(list));

        div()
            .id("extension-picker")
            .flex()
            .flex_col()
            .min_h_0()
            .flex_1()
            .p_4()
            .gap_2()
            .child(tools)
            .child(
                div()
                    .w_full()
                    .min_h_0()
                    .flex_1()
                    .flex()
                    .gap_3()
                    .border_t_1()
                    .border_color(rgb(BORDER))
                    .pt_2()
                    .child(left)
                    .child(right),
            )
            .child(note(
                crate::tr!("點類別名稱查看格式，勾選方框可整類選取。橫線代表部分勾選。", "種類名をクリックして形式を表示します。チェックボックスで種類全体を選択できます。横線は一部選択を示します。", "Click a category to see formats. Check its box to select all formats. A dash indicates partial selection."),
            ))
            .child(note(
                crate::tr!("格式旁的數字是索引中的檔案數。只有圖片和影片會比對畫面，其餘類別依一般規則比對。", "形式の横の数字はインデックス内のファイル数です。画像と動画のみ見た目で比較し、ほかは共通ルールを適用します。", "Numbers show indexed file counts. Visual comparison applies to images and videos. Other categories follow the general rules."),
            ))
    }
}
