use super::*;

// Keep file actions in the same order as the selection changes. Narrow windows
// drop captions, never the command or its shortcut.
impl Browser {
    pub(super) fn button(&self, p: usize, c: Cmd, label: bool, cx: &Cx) -> Stateful<Div> {
        let (mut glyph, name, key) = desc(c);
        let t = self.panels[p].tab();
        let pinned = c == Cmd::Pin && self.pins.contains(&t.path);
        let is_on = c == Cmd::Split && !self.single || c == Cmd::Hidden && self.hidden;
        let enabled = match c {
            Cmd::Search => t.archive.is_none(),
            Cmd::Up => t.path.parent().is_some() || !t.query.is_empty(),
            Cmd::Back => !t.back.is_empty() || !t.query.is_empty(),
            Cmd::Forward => !t.forward.is_empty(),
            _ => self.can(c),
        };
        let title = match c {
            Cmd::Pin if pinned => {
                glyph = "\u{e735}";
                "移除收藏"
            }
            Cmd::Rename if t.selected.len() > 1 => "批次改名",
            Cmd::Split if self.single => "切換為雙欄",
            Cmd::Split => "切換為單欄",
            Cmd::Extract if t.selected.is_empty() => "全部解壓縮至…",
            _ => name,
        };
        let caption = match c {
            Cmd::Delete => "回收",
            Cmd::Split => "雙欄",
            Cmd::Search => "搜尋此處",
            Cmd::Extract => "解壓縮",
            Cmd::FullPath => "複製路徑",
            _ => title,
        };
        let fg = match c {
            _ if !enabled => DISABLED,
            Cmd::Delete => RED,
            Cmd::New | Cmd::Extract => TEAL,
            _ if pinned => GOLD,
            _ if is_on => TEAL,
            _ => SECONDARY,
        };
        let primary = enabled && matches!(c, Cmd::New | Cmd::Extract);
        let help = if key.is_empty() {
            title.to_owned()
        } else {
            format!("{title}　{key}")
        };
        line()
            .id(format!("button-{p}-{name}"))
            .justify_center()
            .flex_shrink_0()
            .rounded(px(CONTROL_RADIUS))
            .gap(px(6.))
            .h(px(BUTTON_EDGE))
            .when(label, |d| d.px(px(8.)))
            .when(!label, |d| d.w(px(BUTTON_EDGE)))
            .text_size(px(13.))
            .text_color(rgb(fg))
            .tooltip(tip(help))
            .when(is_on || primary, |d| {
                d.bg(rgb(MINT)).font_weight(FontWeight::SEMIBOLD)
            })
            .when(enabled, |d| {
                d.cursor_pointer()
                    .hover(|d| d.bg(rgb(if c == Cmd::Delete { DANGER_WASH } else { HOVER })))
                    .active(|d| d.bg(rgb(BORDER)))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.active = p;
                        this.act(c, w, cx)
                    }))
            })
            .child(icon(glyph, fg, 15.))
            .when(label, |d| d.child(caption))
    }

    pub(super) fn toolbar(&self, width: f32, cx: &Cx) -> Div {
        use Cmd::*;
        let p = self.active;
        let rail = self.rail_width(width);
        let brand_width = if rail > 0. {
            rail
        } else {
            self.dock_width(width).min(192.)
        };
        let available = width - brand_width;
        let brand = line()
            .w(px(brand_width))
            .h_full()
            .bg(rgb(if rail > 0. { SOFT } else { PAPER }))
            .when(rail > 0., |d| d.border_r_1().border_color(rgb(BORDER)))
            .pl(px(16.))
            .gap_2()
            .flex_shrink_0()
            .child(folder_mark())
            .child(
                div()
                    .font_family("Segoe UI")
                    .text_size(px(19.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("AlderFlow"),
            );
        let mut row = line()
            .h(px(TOOLBAR_H))
            .w_full()
            .flex_shrink_0()
            .pr(px(12.))
            .gap(px(2.))
            .border_b_1()
            .border_color(rgb(BORDER))
            .bg(rgb(PAPER))
            .child(brand);
        if self.space.visible {
            row = row.child(self.workspace_title(width, cx));
        } else {
            row = row.child(div().w(px(8.)).flex_shrink_0());
            if self.tab().archive.is_some() {
                row = row
                    .child(self.button(p, Extract, true, cx))
                    .child(sep())
                    .child(self.button(p, SelectAll, available >= 790., cx))
                    .child(self.button(p, FullPath, available >= 850., cx))
                    .child(self.button(p, Preview, available >= 730., cx));
            } else {
                row = row
                    .child(self.button(p, New, available >= 680., cx))
                    .child(sep())
                    .children([Cut, Copy, Paste].map(|c| self.button(p, c, available >= 1010., cx)))
                    .child(sep())
                    .child(self.button(p, Rename, available >= 880., cx))
                    .child(self.button(p, Preview, available >= 1100., cx))
                    .child(self.button(p, Delete, available >= 1100., cx));
            }
            row = row
                .child(div().flex_1().min_w_0())
                .child(self.button(p, Split, available >= 755., cx))
                .child(
                    line()
                        .id("global-find")
                        .gap(px(8.))
                        .h(px(BUTTON_EDGE))
                        .px_2()
                        .rounded(px(CONTROL_RADIUS))
                        .text_color(rgb(SECONDARY))
                        .text_size(px(13.))
                        .flex_shrink_0()
                        .cursor_pointer()
                        .hover(|d| d.bg(rgb(HOVER)))
                        .active(|d| d.bg(rgb(BORDER)))
                        .tooltip(tip("高速搜尋所有已掃描的位置　Ctrl+Shift+F"))
                        .child(icon("\u{e721}", SECONDARY, 15.))
                        .when(available >= 820., |d| d.child("高速搜尋"))
                        .when(available >= 1230., |d| d.child(shortcut("Ctrl+Shift+F")))
                        .on_click(
                            cx.listener(|this, _, w, cx| this.space_open(SpacePage::Find, w, cx)),
                        ),
                );
        }
        row.when(rail == 0., |d| {
                d.child(
                    line()
                        .id("toolbar-settings")
                        .size(px(BUTTON_EDGE))
                        .flex_shrink_0()
                        .justify_center()
                        .rounded(px(CONTROL_RADIUS))
                        .cursor_pointer()
                        .hover(|d| d.bg(rgb(HOVER)))
                        .tooltip(tip("設定"))
                        .child(icon("\u{e713}", SECONDARY, 16.))
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.open_settings(SettingsPage::Appearance, w, cx);
                        })),
                )
            })
            .when(!self.space.visible, |d| {
                d.child(
                    line()
                        .id("file-more")
                        .size(px(BUTTON_EDGE))
                        .rounded(px(CONTROL_RADIUS))
                        .justify_center()
                        .flex_shrink_0()
                        .cursor_pointer()
                        .when(self.more_open, |d| d.bg(rgb(MINT)))
                        .hover(|d| d.bg(rgb(HOVER)))
                        .tooltip(tip("更多檔案與檢視操作"))
                        .child(icon("\u{e712}", SECONDARY, 16.))
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.focus.focus(w, cx);
                            this.menu = None;
                            this.jobs_open = false;
                            this.more_open = !this.more_open;
                            cx.notify();
                        })),
                )
            })
            .child(sep())
            .child(self.jobs_button(cx))
    }

    pub(super) fn footer(&self, cx: &Cx) -> Div {
        if let Some(status) = self.drag_footer() {
            return status;
        }
        let message = if self.pending > 0 {
            format!("處理中 {} 項　{}", self.pending, self.status)
        } else {
            self.status.clone()
        };
        let (glyph, col) = if self.failed {
            ("\u{e7ba}", RED)
        } else if self.pending > 0 {
            ("\u{e895}", TEAL)
        } else {
            ("\u{e930}", SUCCESS)
        };
        let mut footer = line()
            .w_full()
            .h(px(FOOTER_H))
            .px_3()
            .gap(px(8.))
            .flex_shrink_0()
            .border_t_1()
            .border_color(rgb(BORDER))
            .bg(rgb(if self.failed { DANGER_WASH } else { SOFT }))
            .child(icon(glyph, col, 14.))
            .child(
                div()
                    .id("message")
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.))
                    .text_color(rgb(if self.failed { RED } else { SECONDARY }))
                    .truncate()
                    .tooltip(tip(message.clone()))
                    .child(message),
            );
        if self.failed && !self.failed_paths.is_empty() {
            footer = footer.child(
                line()
                    .id("failed-owners")
                    .gap_2()
                    .px_3()
                    .h(px(28.))
                    .flex_shrink_0()
                    .rounded(px(CONTROL_RADIUS))
                    .text_size(px(13.))
                    .bg(rgb(PAPER))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(HOVER)))
                    .child(icon("\u{e72e}", TEAL, 14.))
                    .child("查詢檔案占用")
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.show_locks(this.failed_paths.clone(), w, cx)
                    })),
            );
        }
        if !self.single {
            let destination = self.panels[1 - self.active].tab();
            let count = self.tab().selected.len();
            let archive = self.tab().archive.is_some();
            if count > 0 && !self.failed && self.pending == 0 {
                footer = footer.child(
                    line()
                        .id("transfer-target")
                        .max_w(px(232.))
                        .min_w_0()
                        .gap(px(6.))
                        .tooltip(tip(destination.path.display().to_string()))
                        .child(icon("\u{e8b7}", GOLD, 14.))
                        .child(minor(title(&destination.path)).text_color(rgb(SECONDARY))),
                );
            }
            for cmd in [Cmd::ToOther, Cmd::MoveOther] {
                if archive && cmd == Cmd::MoveOther {
                    continue;
                }
                let (_, _, key) = desc(cmd);
                let enabled = self.can(cmd);
                let name = match (cmd == Cmd::ToOther, self.active) {
                    (true, 0) if archive => "解壓至右欄",
                    (true, _) if archive => "解壓至左欄",
                    (true, 0) => "複製至右欄",
                    (true, _) => "複製至左欄",
                    (false, 0) => "移至右欄",
                    _ => "移至左欄",
                };
                let help = if count == 0 {
                    "請先選取檔案或資料夾".to_owned()
                } else if !enabled {
                    "另一欄正在讀取或無法寫入，請選擇可用的資料夾".to_owned()
                } else {
                    format!(
                        "{name}　{key}\n{count} 個項目 → {}",
                        destination.path.display()
                    )
                };
                let ink = if enabled { TEAL } else { DIM };
                footer = footer.child(
                    line()
                        .id(name)
                        .flex_shrink_0()
                        .gap(px(6.))
                        .px_2()
                        .h(px(28.))
                        .rounded(px(CONTROL_RADIUS))
                        .text_size(px(13.))
                        .text_color(rgb(ink))
                        .tooltip(tip(help))
                        .when(enabled, |d| {
                            d.cursor_pointer()
                                .bg(rgb(PAPER))
                                .hover(|d| d.bg(rgb(MINT)))
                                .active(|d| d.bg(rgb(BORDER)))
                                .on_click(cx.listener(move |this, _, w, cx| this.act(cmd, w, cx)))
                        })
                        .child(icon(
                            if self.active == 0 {
                                "\u{e72a}"
                            } else {
                                "\u{e72b}"
                            },
                            ink,
                            13.,
                        ))
                        .child(name)
                        .child(shortcut(key)),
                )
            }
        }
        footer
    }
}

fn shortcut(text: &'static str) -> Div {
    div()
        .font_family("Segoe UI")
        .text_size(px(12.))
        .text_color(rgb(MUTED))
        .child(text)
}

// The same divided folder as the application icon. The divider echoes the two panes.
fn folder_mark() -> Div {
    div()
        .relative()
        .w(px(28.))
        .h(px(24.))
        .flex_shrink_0()
        .child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .w(px(13.))
                .h(px(9.))
                .rounded_t_sm()
                .bg(rgb(TEAL)),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .top(px(4.))
                .w_full()
                .h(px(19.))
                .rounded_sm()
                .bg(rgb(TEAL)),
        )
        .child(
            div()
                .absolute()
                .left(px(3.))
                .top(px(8.))
                .w(px(22.))
                .h(px(12.))
                .rounded_sm()
                .bg(rgb(PAPER)),
        )
        .child(
            div()
                .absolute()
                .left(px(13.))
                .top(px(10.))
                .w(px(2.))
                .h(px(8.))
                .bg(rgb(TEAL)),
        )
}
