use super::*;

impl Browser {
    fn tabs(&self, p: usize, width: f32, cx: &Cx) -> Div {
        let pane = &self.panels[p];
        let count = pane.tabs.len();
        let current = self.active == p;
        // Reserve the side switch, tab scrollers and new-tab button before sizing labels.
        let side = if self.single { 0. } else { 48. };
        let space = width - side - BUTTON_EDGE - 20.;
        let all_fit = count as f32 * 112. <= space;
        let slots = if all_fit {
            count
        } else {
            ((space - 56.) / 112.) as usize
        }
        .max(1);
        let first = pane
            .at
            .saturating_sub(slots / 2)
            .min(count.saturating_sub(slots));
        let earlier = first > 0;
        let later = first + slots < count;
        let arrows = usize::from(earlier) + usize::from(later);
        let tab_w = ((space - 28. * arrows as f32) / slots as f32 - 4.).clamp(72., 212.);
        let mut bar = line()
            .h(px(TAB_STRIP_H))
            .w_full()
            .flex_shrink_0()
            .bg(rgb(CHROME))
            .gap(px(4.))
            .px(px(8.))
            .pt(px(4.))
            .overflow_hidden();
        if !self.single {
            let label = if p == 0 { "左欄" } else { "右欄" };
            bar = bar.child(
                line()
                    .id(("pane-switch", p))
                    .w(px(44.))
                    .h(px(26.))
                    .mb_1()
                    .flex_shrink_0()
                    .justify_center()
                    .rounded(px(CONTROL_RADIUS))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(12.))
                    .cursor_pointer()
                    .text_color(rgb(if current { PAPER } else { MUTED }))
                    .when(current, |d| d.bg(rgb(TEAL)))
                    .when(!current, |d| d.hover(|d| d.bg(rgb(PAPER))))
                    .tooltip(tip(format!("切換至{label}　Tab")))
                    .child(label)
                    .on_click(cx.listener(move |this, _, w, cx| this.activate(p, w, cx))),
            );
        }
        if earlier {
            bar = bar.child(
                line()
                    .id(("earlier", p))
                    .size(px(24.))
                    .flex_shrink_0()
                    .justify_center()
                    .cursor_pointer()
                    .rounded_sm()
                    .hover(|d| d.bg(rgb(PAPER)))
                    .tooltip(tip("前一個隱藏分頁"))
                    .child(icon("\u{e76b}", MUTED, 12.))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.activate(p, w, cx);
                        this.switch(p, first - 1, cx)
                    })),
            );
        }
        for (i, t) in pane.tabs.iter().enumerate().skip(first).take(slots) {
            let active = i == pane.at;
            let (glyph, color) = if !t.query.is_empty() {
                ("\u{e721}", TEAL)
            } else if t.archive.is_some() {
                ("\u{f012}", GOLD)
            } else {
                ("\u{e8b7}", if active { GOLD } else { MUTED })
            };
            let name = if t.query.is_empty() {
                title(&t.path)
            } else {
                t.query.clone()
            };
            let tab = line()
                .id(("tab", t.id))
                .w(px(tab_w))
                .min_w_0()
                .h_full()
                .pl(px(10.))
                .pr(px(6.))
                .gap(px(6.))
                .cursor_pointer()
                .rounded_t_md()
                .text_color(rgb(if active { INK } else { SECONDARY }))
                .when(active, |d| {
                    d.bg(rgb(PAPER)).font_weight(FontWeight::SEMIBOLD)
                })
                .when(!active, |d| d.hover(|d| d.bg(rgb(SOFT))))
                .child(icon(glyph, color, 14.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.))
                        .child(name),
                )
                .tooltip(tip(t.path.to_string_lossy()))
                .on_click(cx.listener(move |this, _, w, cx| {
                    this.activate(p, w, cx);
                    this.switch(p, i, cx)
                }))
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _, _, cx| this.close(p, i, cx)),
                )
                .when(count > 1, |d| {
                    d.child(
                        line()
                            .id("close-tab")
                            .justify_center()
                            .size(px(22.))
                            .rounded_sm()
                            .flex_shrink_0()
                            .hover(|d| d.bg(rgb(BORDER)))
                            .tooltip(tip("關閉分頁　Ctrl+W"))
                            .child(icon("\u{e711}", MUTED, 10.))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                cx.stop_propagation();
                                this.activate(p, w, cx);
                                this.close(p, i, cx)
                            })),
                    )
                });
            let blocked = t.archive.is_some() || t.busy || t.error.is_some();
            bar = bar.child(self.file_target(tab, p, &t.path, Place::Tab(t.id), blocked, cx));
        }
        if later {
            bar = bar.child(
                line()
                    .id(("later", p))
                    .size(px(24.))
                    .flex_shrink_0()
                    .justify_center()
                    .cursor_pointer()
                    .rounded_sm()
                    .hover(|d| d.bg(rgb(PAPER)))
                    .tooltip(tip("下一個隱藏分頁"))
                    .child(icon("\u{e76c}", MUTED, 12.))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.activate(p, w, cx);
                        this.switch(p, first + slots, cx)
                    })),
            );
        }
        bar.child(self.button(p, Cmd::Tab, false, cx))
    }

    fn nav(&self, p: usize, width: f32, w: &Window, cx: &Cx) -> Div {
        let layout = breadcrumbs::NavLayout::new(width);
        let location = self.breadcrumbs(p, layout.field_width, w, cx);
        line()
            .h(px(NAV_H))
            .w_full()
            .flex_shrink_0()
            .px(px(8.))
            .overflow_hidden()
            .child(self.button(p, Cmd::Back, false, cx))
            .when(layout.forward, |d| {
                d.child(self.button(p, Cmd::Forward, false, cx))
            })
            .child(self.button(p, Cmd::Up, false, cx))
            .when(layout.reload, |d| {
                d.child(self.button(p, Cmd::Reload, false, cx))
            })
            .child(location)
            .child(self.button(p, Cmd::Pin, false, cx))
            .child(self.button(p, Cmd::Search, layout.search_label, cx))
    }

    fn headers(&self, p: usize, width: f32, cx: &Cx) -> Div {
        let t = self.panels[p].tab();
        let grid = t.mode() != LayoutMode::Details;
        let mut headers = line()
            .h(px(32.))
            .flex_shrink_0()
            .w_full()
            .pl(px(8.))
            .pr(px(12.))
            .bg(rgb(SUBTLE))
            .border_y_1()
            .border_color(rgb(BORDER))
            .text_size(px(12.))
            .text_color(rgb(MUTED));
        if grid && width >= 405. {
            headers = headers.child(div().pl_1().pr_2().text_color(rgb(DIM)).child("排序"));
        }
        for (i, key, size) in [
            (0, "名稱", 0.),
            (3, "類型", 95.),
            (1, "大小", 85.),
            (2, "修改日期", 134.),
        ] {
            if !grid && ((i == 3 && width < 665.) || (i == 2 && width < 465.)) {
                continue;
            }
            headers = headers.child(
                line()
                    .id(format!("head-{p}-{i}"))
                    .h_full()
                    .pl(px(if i == 0 && !grid { 38. } else { 7. }))
                    .gap_1()
                    .when(grid, |d| d.pr(px(9.)).flex_shrink_0())
                    .when(!grid && i == 0, |d| d.flex_1().min_w_0())
                    .when(!grid && i != 0, |d| d.w(px(size)).flex_shrink_0())
                    .when(!grid && i == 1, |d| d.justify_end().pr_2())
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(HOVER)))
                    .child(key)
                    .when(t.sort == i, |d| {
                        d.font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(TEAL))
                            .child(icon(
                                if t.desc { "\u{e70d}" } else { "\u{e70e}" },
                                TEAL,
                                10.,
                            ))
                    })
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.activate(p, w, cx);
                        let t = this.tab_mut();
                        t.desc = if t.sort == i { !t.desc } else { i == 2 };
                        t.sort = i;
                        this.load(p, cx)
                    })),
            )
        }
        if grid && width >= 410. {
            let name = match t.mode() {
                LayoutMode::Medium => "中圖示",
                LayoutMode::Large => "大圖示",
                LayoutMode::ExtraLarge => "特大圖示",
                LayoutMode::Details => "詳細資料",
            };
            headers = headers.child(div().flex_1()).child(
                div()
                    .id(("mode-label", p))
                    .tooltip(tip("Ctrl + 滾輪調整縮圖大小"))
                    .child(name),
            )
        }
        headers
    }

    pub(super) fn pane(&self, p: usize, width: f32, w: &Window, cx: &Cx) -> Stateful<Div> {
        let t = self.panels[p].tab();
        let total = t.entries.len();
        let selected = t.selected.len();
        let amount = t
            .selected
            .iter()
            .filter_map(|i| t.entries.get(*i))
            .filter(|e| !e.dir)
            .fold(0u64, |s, e| s.saturating_add(e.size));
        let mut pane = div()
            .id(("pane", p))
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .bg(rgb(PAPER))
            .when(p == 0 && !self.single, |d| {
                d.border_r_1().border_color(rgb(CONTROL))
            })
            .child(self.tabs(p, width, cx))
            .child(self.nav(p, width, w, cx));
        if let Some(index) = &t.archive {
            pane = pane.child(self.archive_bar(p, index, cx));
        }
        if !t.query.is_empty() {
            let q = if total == 10000 {
                "已達 10,000 筆上限"
            } else {
                "含子資料夾"
            };
            pane = pane.child(
                line()
                    .px_3()
                    .h(px(34.))
                    .flex_shrink_0()
                    .bg(rgb(MINT))
                    .gap_2()
                    .child(icon("\u{e721}", TEAL, 14.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .child(format!("{}   ·   {q}", t.query)),
                    )
                    .child(self.button(p, Cmd::ClearQuery, false, cx)),
            );
        }
        pane = pane.child(self.headers(p, width, cx));
        let mut content = div()
            .id(("viewport", p))
            .capture_any_mouse_down(cx.listener(move |this, event: &MouseDownEvent, w, cx| {
                this.start_marquee(p, width, event, w, cx);
            }))
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, w, cx| {
                if event.modifiers.control
                    && this.marquee.is_none()
                    && this.dialog.is_none()
                    && this.rename_panel.is_none()
                    && this.menu.is_none()
                {
                    let dy = event.delta.pixel_delta(px(18.)).y;
                    if dy != px(0.) {
                        let choice = this.panels[p].tab().mode().step(dy > px(0.));
                        this.layout(p, choice, w, cx);
                        cx.stop_propagation();
                    }
                }
            }))
            .relative()
            .flex()
            .flex_col()
            .w_full()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                    this.activate(p, w, cx);
                    this.tab_mut().clear();
                    this.menu = Some(FileMenu {
                        at: e.position,
                        folder: Some(this.tab().path.clone()),
                        breadcrumb: false,
                    });
                }),
            );
        let blocked = t.archive.is_some() || t.busy || t.error.is_some();
        content = self.file_target(content, p, &t.path, Place::Pane, blocked, cx);
        if total == 0 {
            let (glyph, message, note, action) = if t.busy {
                ("\u{e895}", "正在讀取資料夾…", None, None)
            } else if let Some(err) = &t.error {
                (
                    "\u{e7ba}",
                    "無法讀取資料夾",
                    Some(err.clone()),
                    Some(Cmd::Reload),
                )
            } else if !t.query.is_empty() {
                (
                    "\u{e721}",
                    "找不到符合的項目",
                    Some("試試較短的檔名或其他關鍵字".into()),
                    Some(Cmd::Search),
                )
            } else if t.archive.is_some() {
                ("\u{f012}", "這裡沒有檔案", None, None)
            } else {
                ("\u{e8b7}", "這個資料夾是空的", None, Some(Cmd::New))
            };
            let color = if t.error.is_some() { RED } else { MUTED };
            let mut state = div()
                .size_full()
                .flex()
                .flex_col()
                .justify_center()
                .items_center()
                .px_4()
                .gap_2()
                .child(icon(glyph, color, 28.))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(15.))
                        .text_color(rgb(if t.error.is_some() { RED } else { SECONDARY }))
                        .child(message),
                );
            if let Some(note) = note {
                state = state.child(
                    div()
                        .id(("empty-note", p))
                        .max_w(px((width - 40.).min(460.)))
                        .line_clamp(2)
                        .text_center()
                        .text_size(px(13.))
                        .text_color(rgb(MUTED))
                        .tooltip(tip(note.clone()))
                        .child(note),
                );
            }
            if let Some(cmd) = action {
                let (symbol, title, key) = desc(cmd);
                let caption = match cmd {
                    Cmd::Reload => "重新讀取",
                    Cmd::Search => "修改搜尋",
                    _ => title,
                };
                state = state.child(
                    line()
                        .id(("empty-action", p))
                        .mt_1()
                        .px_3()
                        .gap_2()
                        .h(px(BUTTON_EDGE))
                        .rounded(px(CONTROL_RADIUS))
                        .bg(rgb(MINT))
                        .text_color(rgb(TEAL))
                        .text_size(px(13.))
                        .cursor_pointer()
                        .tooltip(tip(format!("{title}　{key}")))
                        .hover(|d| d.bg(rgb(HOVER)))
                        .child(icon(symbol, TEAL, 14.))
                        .child(caption)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.activate(p, w, cx);
                            this.act(cmd, w, cx);
                        })),
                );
            }
            content = content.child(state);
        } else {
            let mode = t.mode();
            let cols = mode.cols(width);
            let list = uniform_list(
                format!("items-{}-{mode:?}-{cols}", t.id),
                total.div_ceil(cols),
                cx.processor(move |this, range: std::ops::Range<usize>, win, cx| {
                    this.gallery_rows(p, width, range, win, cx)
                }),
            )
            .track_scroll(&t.scroll)
            .size_full();
            content = content.child(list);
            let handle = t.scroll.0.borrow().base_handle.clone();
            let view = f32::from(handle.bounds().size.height);
            let max = f32::from(handle.max_offset().y);
            if max > 1. && view > 1. {
                let thumb = (view * view / (view + max)).clamp(24., view.max(24.));
                let ratio = max / (view - thumb).max(1.);
                let top = (-f32::from(handle.offset().y) / ratio).max(0.);
                content = content.child(
                    div()
                        .id(("thumb", p))
                        .absolute()
                        .top(px(top))
                        .right(px(1.))
                        .w(px(7.))
                        .h(px(thumb))
                        .rounded_full()
                        .bg(rgb(CONTROL))
                        .occlude()
                        .hover(|d| d.bg(rgb(DIM)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.drag_scroll = Some((p, e.position.y, ratio))
                            }),
                        ),
                )
            }
        }
        if let Some(rect) = self.marquee_box(p) {
            content = content.child(rect);
        }
        let stats = if t.busy {
            "讀取中…".into()
        } else if t.error.is_some() {
            "無法讀取".into()
        } else if selected == 0 {
            format!("{total} 個項目")
        } else if amount == 0 {
            format!("已選取 {selected} / {total} 項")
        } else {
            format!("已選取 {selected} / {total} 項　{}", format_bytes(amount))
        };
        let mut bottom = line()
            .h(px(36.))
            .w_full()
            .flex_shrink_0()
            .px_3()
            .gap_2()
            .bg(rgb(SUBTLE))
            .border_t_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .id(("pane-stats", p))
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.))
                    .text_color(rgb(if t.error.is_some() {
                        RED
                    } else if selected > 0 && self.active == p {
                        TEAL
                    } else {
                        MUTED
                    }))
                    .when(selected > 0, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .truncate()
                    .tooltip(tip(stats.clone()))
                    .child(stats),
            );
        if let Some((free, full)) = t.space {
            if self.prefs.disk_space && full > 0 && width >= 552. {
                let used = (1. - free as f32 / full as f32).clamp(0., 1.);
                let meter = if used > 0.93 { RED } else { METER };
                bottom = bottom
                    .child(
                        line()
                            .id(("disk-free", p))
                            .flex_shrink_0()
                            .gap_2()
                            .tooltip(tip(format!(
                                "已使用 {:.0}%　共 {}，可用 {}",
                                used * 100.,
                                format_bytes(full),
                                format_bytes(free)
                            )))
                            .child(
                                div()
                                    .h(px(5.))
                                    .w(px(56.))
                                    .rounded_sm()
                                    .overflow_hidden()
                                    .bg(rgb(BORDER))
                                    .child(div().h_full().w(relative(used)).bg(rgb(meter))),
                            )
                            .child(
                                minor(format!("可用 {}", format_bytes(free)))
                                    .when(used > 0.93, |d| d.text_color(rgb(RED))),
                            ),
                    )
                    .child(sep());
            }
        }
        pane.child(content)
            .child(bottom.child(self.layout_buttons(p, cx)))
    }
}
