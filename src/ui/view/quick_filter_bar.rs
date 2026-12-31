//! One inline search field per pane. Render only the visible page of file types.
use super::*;

impl Browser {
    pub(super) fn quick_filter_bar(&self, p: usize, width: f32, cx: &Cx) -> Div {
        let t = self.panels[p].tab();
        let id = t.id;
        let shown = t.entries.len();
        let total = t.entries.total();
        let allow_scope = !t.flat && t.archive.is_none();
        let recursive = allow_scope && t.include_subfolders;
        let draft = t.entries.filter_text().trim();
        let narrow = allow_scope && width < 480.;
        let help = if recursive {
            crate::tr!(
                "按 Enter 搜尋目前資料夾及子資料夾，按 Esc 結束搜尋。",
                "Enter でサブフォルダーも検索し、Esc で検索を終了します。",
                "Press Enter to search this folder and its subfolders. Esc closes search."
            )
        } else {
            crate::tr!(
                "輸入檔名即時篩選清單。按 Enter 移到結果，按 Esc 結束搜尋。",
                "名前を入力して一覧を絞り込みます。Enter で結果へ移動し、Esc で検索を終了します。",
                "Type to filter the current list. Enter moves to results. Esc closes search."
            )
        };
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
            .child(line().id(("quick-filter-help", p)).flex_shrink_0()
                .tooltip(tip(help))
                .child(icon("\u{e721}", TEAL, 14.)))
            .child(div().min_w_0().flex_1().overflow_hidden().child(self.filter_inputs[p].clone()));
        let close = line()
            .id(("quick-filter-close", p))
            .size(px(26.)).flex_shrink_0().rounded_md().justify_center().cursor_pointer()
            .hover(|d| d.bg(rgb(HOVER)))
            .tooltip(tip(crate::tr!("結束搜尋　Esc", "検索を終了　Esc", "Close search   Esc")))
            .child(icon("\u{e711}", SECONDARY, 12.))
            .on_click(cx.listener(move |this, _, w, cx| {
                cx.stop_propagation();
                this.clear_quick_filter(p, w, cx);
            }));
        let scope = || {
            line()
                .id(("search-subfolders", p))
                .h(px(26.)).min_w_0().gap_1().px_1().rounded_md()
                .cursor_pointer().hover(|d| d.bg(rgb(HOVER)))
                .tooltip(tip(crate::tr!(
                    "勾選後按 Enter 才會搜尋子資料夾。取消勾選可回到目前資料夾。",
                    "オンにして Enter を押すとサブフォルダーも検索します。オフにすると現在のフォルダーに戻ります。",
                    "Check and press Enter to search subfolders. Uncheck to return to this folder."
                )))
                .child(line().size(px(15.)).flex_shrink_0().justify_center()
                    .rounded(px(3.)).border_1()
                    .border_color(rgb(if recursive { TEAL } else { CONTROL }))
                    .bg(rgb(if recursive { TEAL } else { PAPER }))
                    .when(recursive, |d| d.child(icon("\u{e73e}", PAPER, 11.))))
                .child(minor(crate::tr!("包含子資料夾", "サブフォルダーを含む", "Include subfolders"))
                    .min_w_0().text_color(rgb(INK)))
                .on_click(cx.listener(move |this, _, w, cx| {
                    cx.stop_propagation();
                    if this.panels[p].tab().id == id {
                        this.toggle_subfolders(p, w, cx);
                    }
                }))
        };
        let count = || {
            minor(format!("{shown} / {total}"))
                .id(("quick-filter-count", p)).flex_shrink_0().font_family("Segoe UI")
                .max_w(px((width * 0.28).clamp(54., 130.)))
                .tooltip(tip(crate::tf!(
                    "顯示 {shown} 項，共載入 {total} 項",
                    "読み込み済み {total} 件のうち {shown} 件を表示",
                    "Showing {shown} of {total} loaded items"
                )))
        };
        let field = line().w_full().gap_2()
            .child(editor)
            .when(allow_scope && !narrow, |d| d.child(scope()))
            .when(!narrow, |d| d.child(count()))
            .child(close);
        let mut bar = div().w_full().flex_shrink_0().px_2().py_1().bg(rgb(SUBTLE)).child(field);
        if narrow {
            bar = bar.child(line().w_full().gap_1().mt_1()
                .child(scope()).child(div().flex_1().min_w_0()).child(count()));
        }
        if recursive {
            let status = if !t.searching_subfolders() || draft != t.query.as_str() {
                crate::tr!("按 Enter 搜尋子資料夾", "Enter でサブフォルダーも検索", "Press Enter to search subfolders")
            } else if t.busy {
                crate::tr!("正在搜尋子資料夾…", "サブフォルダーを検索中…", "Searching subfolders…")
            } else if t.error.is_some() {
                crate::tr!("搜尋失敗", "検索に失敗しました", "Search failed")
            } else if total == 10_000 {
                crate::tr!("已達 10,000 筆上限", "上限の 10,000 件に到達", "10,000 result limit reached")
            } else {
                crate::tr!("結果包含子資料夾", "サブフォルダーを含む検索結果", "Results include subfolders")
            };
            bar = bar.child(minor(status).id(("search-scope-status", p))
                .w_full().pt_1().tooltip(tip(status)));
        }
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
        let chip_width = (budget / slots as f32 - 4.).clamp(32., 112.);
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
