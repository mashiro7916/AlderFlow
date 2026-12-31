//! Filter controls stay inside their pane. Render one page of extensions only.
use super::*;

impl Browser {
    pub(super) fn quick_filter_bar(&self, p: usize, width: f32, cx: &Cx) -> Div {
        let t = self.panels[p].tab();
        let id = t.id;
        let shown = t.entries.len();
        let total = t.entries.total();
        let label = crate::tr!("快速篩選", "クイックフィルター", "Quick filter");
        let help = crate::tr!(
            "篩選已載入的檔名。Enter 回到清單，Esc 清除篩選。",
            "読み込み済みの名前を絞り込みます。Enter で一覧に戻り、Esc で解除します。",
            "Filter loaded names. Enter returns to the list. Esc clears the filter."
        );
        let editor = line()
            .id(("quick-filter-field", p))
            .flex_1().min_w_0().h(px(32.)).gap_2().px_2()
            .bg(rgb(PAPER)).border_1().rounded_md()
            .border_color(rgb(if p == self.active { ACTIVE_LINE } else { CONTROL }))
            .overflow_hidden()
            .capture_any_mouse_down(cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                // Input's own mouse handler places the caret and takes keyboard focus.
                this.active = p;
                cx.notify();
            }))
            .child(line().id(("quick-filter-help", p)).gap_1().flex_shrink_0()
                .tooltip(tip(help))
                .child(icon("\u{e71c}", TEAL, 14.))
                .when(width >= 540., |d| d.child(minor(label).text_color(rgb(TEAL)))))
            .child(div().min_w_0().flex_1().overflow_hidden().child(self.filter_inputs[p].clone()));
        let close = line()
            .id(("quick-filter-close", p))
            .size(px(26.)).flex_shrink_0().rounded_md().justify_center().cursor_pointer()
            .hover(|d| d.bg(rgb(HOVER)))
            .tooltip(tip(crate::tr!(
                "清除篩選　Esc", "フィルターを解除　Esc", "Clear filter   Esc"
            )))
            .child(icon("\u{e711}", SECONDARY, 12.))
            .on_click(cx.listener(move |this, _, w, cx| {
                cx.stop_propagation();
                this.clear_quick_filter(p, w, cx);
            }));
        let field = line().w_full().gap_2()
            .child(editor)
            .child(minor(format!("{shown} / {total}"))
                .id(("quick-filter-count", p)).flex_shrink_0().font_family("Segoe UI")
                .tooltip(tip(crate::tf!(
                    "顯示 {shown} 項，共載入 {total} 項",
                    "読み込み済み {total} 件のうち {shown} 件を表示",
                    "Showing {shown} of {total} loaded items"
                ))))
            .child(close);

        let mut bar = div().w_full().flex_shrink_0().px_2().py_1().bg(rgb(SUBTLE)).child(field);
        let facets = t.entries.facets();
        let active = t.entries.extension();
        if facets.is_empty() && active.is_none() {
            return bar;
        }

        // Keep All reachable on every page. Leave room for the selected type
        // even when a narrower search removed its last match.
        let available = (width - 20.).max(1.);
        let paged = (facets.len() + 1) as f32 * 84. > available;
        let budget = available - if paged { 56. } else { 0. };
        let page = ((budget / 84.) as usize).saturating_sub(1).max(1);
        let last = facets.len().saturating_sub(1) / page * page;
        let start = (t.facet_start / page * page).min(last);
        let end = (start + page).min(facets.len());
        let slice = &facets[start..end];
        let pinned = active.filter(|&key| !slice.iter().any(|(s, _)| s == key));
        let slots = 1 + slice.len() + usize::from(pinned.is_some());
        let chip_width = (budget / slots as f32 - 4.).clamp(48., 112.);
        let chip = |key: Option<&str>, count: usize, slot: usize| {
            let selected = active == key;
            let value = key.map(str::to_owned);
            let title = match key {
                None => crate::tr!("全部", "すべて", "All").to_owned(),
                Some("") => crate::tr!("無副檔名", "拡張子なし", "No extension").to_owned(),
                Some(ext) => ext.to_uppercase(),
            };
            line()
                .id(format!("ext-{p}-{slot}"))
                .w(px(chip_width)).h(px(24.)).flex_shrink_0().gap_1()
                .px(px(6.)).justify_center().rounded_md().cursor_pointer()
                .text_size(px(12.)).text_color(rgb(if selected { TEAL } else { SECONDARY }))
                .when(selected, |d| d.bg(rgb(MINT)).font_weight(FontWeight::SEMIBOLD))
                .when(!selected, |d| d.hover(|d| d.bg(rgb(HOVER))))
                .tooltip(tip(format!("{title}  ·  {count}")))
                .child(div().min_w_0().truncate().child(title))
                .child(minor(count.to_string()).font_family("Segoe UI")
                    .max_w(px(chip_width * 0.44)).flex_shrink_0())
                .on_click(cx.listener(move |this, _, w, cx| {
                    cx.stop_propagation();
                    if this.panels[p].tab().id == id {
                        this.choose_extension(p, value.clone(), w, cx);
                    }
                }))
        };
        let prev = start.saturating_sub(page);
        let next = (start + page).min(last);
        let arrow = |forward: bool, pos: usize| {
            let (glyph, title) = if forward {
                ("\u{e76c}", crate::tr!("更多副檔名", "次の拡張子", "More file types"))
            } else {
                ("\u{e76b}", crate::tr!("上一組副檔名", "前の拡張子", "Previous file types"))
            };
            line().id(format!("quick-types-{p}-{forward}"))
                .size(px(24.)).flex_shrink_0().justify_center().rounded_md()
                .tooltip(tip(title))
                .child(icon(glyph, if pos == start { DISABLED } else { MUTED }, 12.))
                .when(pos != start, |d| d.cursor_pointer().hover(|d| d.bg(rgb(HOVER)))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        cx.stop_propagation();
                        if this.panels[p].tab().id == id {
                            if this.active != p {
                                this.activate(p, w, cx);
                            }
                            this.panels[p].tab_mut().facet_start = pos;
                            cx.notify();
                        }
                    })))
        };
        let mut row = line().id(("quick-types", p)).w_full().h(px(28.)).mt_1().gap_1()
            .child(chip(None, t.entries.name_matches(), 0));
        if let Some(key) = pinned {
            row = row.child(chip(Some(key), shown, 1));
        }
        for (i, (key, count)) in slice.iter().enumerate() {
            row = row.child(chip(Some(key.as_str()), *count, i + 2));
        }
        if paged {
            row = row.child(div().flex_1().min_w_0())
                .child(arrow(false, prev)).child(arrow(true, next))
                .on_scroll(cx.listener(move |this, e: &ScrollEvent, _, cx| {
                    let delta = e.delta.pixel_delta(px(18.));
                    let step = if delta.y != px(0.) { delta.y } else { delta.x };
                    if step == px(0.) || this.panels[p].tab().id != id {
                        return;
                    }
                    cx.stop_propagation();
                    this.panels[p].tab_mut().facet_start = if step < px(0.) { next } else { prev };
                    cx.notify();
                }));
        }
        bar = bar.child(row);
        bar
    }
}
