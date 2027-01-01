use super::*;

// Keep file actions in the same order as the selection changes. Narrow windows
// drop captions, never the command or its shortcut.
impl Browser {
    fn toolbar_caption(&self, c: Cmd, title: &'static str) -> &'static str {
        match c {
            Cmd::New => crate::tr!("新增資料夾", "新規作成", "New folder"),
            Cmd::Rename if self.tab().selected.len() > 1 => crate::tr!("批次改名", "一括変更", "Batch rename"),
            Cmd::Delete => crate::tr!("回收", "ごみ箱", "Recycle"),
            Cmd::Split => crate::tr!("雙欄", "2 画面", "Split"),
            Cmd::Search => crate::tr!("搜尋此處", "検索", "Search"),
            Cmd::Extract => crate::tr!("解壓縮", "展開", "Extract"),
            Cmd::FullPath => crate::tr!("複製路徑", "パスをコピー", "Copy path"),
            _ => title,
        }
    }

    pub(super) fn button(&self, p: usize, c: Cmd, label: bool, cx: &Cx) -> Stateful<Div> {
        let (mut glyph, (button_id, name), key) = desc(c);
        let t = self.panels[p].tab();
        let pinned = c == Cmd::Pin && self.pins.contains(&t.path);
        let is_on = (c == Cmd::Split && !self.single)
            || (c == Cmd::Hidden && self.hidden)
            || (c == Cmd::Search && t.entries.filtering());
        let enabled = match c {
            Cmd::Search => t.entries.filtering() || t.error.is_none(),
            Cmd::Up => t.path.parent().is_some() || t.searching_subfolders(),
            Cmd::Back => !t.back.is_empty() || t.has_locations(),
            Cmd::Forward => !t.forward.is_empty(),
            _ => self.can(c),
        };
        let title = match c {
            Cmd::Pin if pinned => {
                glyph = "\u{e735}";
                crate::tr!("移除收藏", "お気に入りから削除", "Remove from favorites")
            }
            Cmd::Rename if t.selected.len() > 1 => crate::tr!("批次改名", "一括で名前を変更", "Batch rename"),
            Cmd::Split if self.single => crate::tr!("切換為雙欄", "2 画面に切り替え", "Switch to two panes"),
            Cmd::Split => crate::tr!("切換為單欄", "1 画面に切り替え", "Switch to one pane"),
            Cmd::Extract if t.selected.is_empty() => crate::tr!("全部解壓縮至…", "すべて展開…", "Extract all to…"),
            _ => name,
        };
        let caption = self.toolbar_caption(c, title);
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
            .id(format!("button-{p}-{button_id}"))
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

    pub(super) fn toolbar(&self, width: f32, w: &Window, cx: &Cx) -> Div {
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
            // Reserve all controls at their compact widths first. Spend the
            // remaining space on complete, measured captions in priority order.
            let archive = self.tab().archive.is_some();
            let priority: &[Cmd] = if archive {
                &[Extract, Split, Preview, SelectAll, FullPath]
            } else {
                &[New, Split, Rename, Cut, Copy, Paste, Preview, Delete]
            };
            let fixed = 20. + 40. + 120. + 3. * BUTTON_EDGE
                + if rail == 0. { 2. * BUTTON_EDGE } else { 0. }
                + if archive { 4. * BUTTON_EDGE + 26. } else { 7. * BUTTON_EDGE + 39. };
            let mut remaining = available - fixed;
            let mut reserve = |label: &'static str, extra: f32| {
                let needed = label_width(w, label, 13.) + extra;
                if remaining < needed {
                    return false;
                }
                remaining -= needed;
                true
            };
            let find = crate::tr!("高速搜尋", "高速検索", "Quick search");
            let mut labels = Vec::new();
            let mut show_find = false;
            for (rank, &cmd) in priority.iter().enumerate() {
                if rank == 2 {
                    show_find = reserve(find, 12.);
                }
                let (_, (_, label), _) = desc(cmd);
                if reserve(self.toolbar_caption(cmd, label), 10.) {
                    labels.push(cmd);
                }
            }
            let show_hint = show_find && reserve("Ctrl+Shift+F", 12.);
            row = row.child(div().w(px(8.)).flex_shrink_0());
            if archive {
                row = row
                    .child(self.button(p, Extract, labels.contains(&Extract), cx))
                    .child(sep())
                    .child(self.button(p, SelectAll, labels.contains(&SelectAll), cx))
                    .child(self.button(p, FullPath, labels.contains(&FullPath), cx))
                    .child(self.button(p, Preview, labels.contains(&Preview), cx));
            } else {
                row = row
                    .child(self.button(p, New, labels.contains(&New), cx))
                    .child(sep())
                    .children([Cut, Copy, Paste].map(|c| self.button(p, c, labels.contains(&c), cx)))
                    .child(sep())
                    .child(self.button(p, Rename, labels.contains(&Rename), cx))
                    .child(self.button(p, Preview, labels.contains(&Preview), cx))
                    .child(self.button(p, Delete, labels.contains(&Delete), cx));
            }
            row = row
                .child(div().flex_1().min_w_0())
                .child(self.button(p, Split, labels.contains(&Split), cx))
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
                        .tooltip(tip(crate::tr!(
                            "高速搜尋所有已掃描的位置　Ctrl+Shift+F",
                            "スキャン済みの場所をすべて高速検索　Ctrl+Shift+F",
                            "Quick search in all scanned locations   Ctrl+Shift+F"
                        )))
                        .child(icon("\u{e721}", SECONDARY, 15.))
                        .when(show_find, |d| d.child(find))
                        .when(show_hint, |d| d.child(shortcut("Ctrl+Shift+F")))
                        .on_click(
                            cx.listener(|this, _, w, cx| this.space_open(SpacePage::Find, w, cx)),
                        ),
                );
        }
        row.when(rail == 0. && !self.space.visible, |d| {
                d.child(
                    line()
                        .id("toolbar-disk")
                        .size(px(BUTTON_EDGE))
                        .flex_shrink_0()
                        .justify_center()
                        .rounded(px(CONTROL_RADIUS))
                        .cursor_pointer()
                        .hover(|d| d.bg(rgb(HOVER)))
                        .tooltip(tip(crate::tr!("空間分析", "容量分析", "Disk usage")))
                        .child(icon("\u{e9f9}", SECONDARY, 16.))
                        .on_click(cx.listener(|this, _, w, cx| this.space_section(w, cx))),
                )
            })
            .when(rail == 0., |d| {
                d.child(
                    line()
                        .id("toolbar-settings")
                        .size(px(BUTTON_EDGE))
                        .flex_shrink_0()
                        .justify_center()
                        .rounded(px(CONTROL_RADIUS))
                        .cursor_pointer()
                        .hover(|d| d.bg(rgb(HOVER)))
                        .tooltip(tip(crate::tr!("設定", "設定", "Settings")))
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
                        .tooltip(tip(crate::tr!("更多檔案與檢視操作", "その他のファイル操作と表示オプション", "More file and view options")))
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
        let message = self.task_message().unwrap_or_else(|| self.status.clone());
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
                    .child(crate::tr!("查詢檔案占用", "使用中のアプリを確認", "Check file locks"))
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.show_locks(this.failed_paths.clone(), w, cx)
                    })),
            );
        }
        if !self.single {
            let destination = self.panels[1 - self.active].tab();
            let count = self.tab().selected.len();
            let archive = self.tab().archive.is_some();
            if count > 0 && self.can(Cmd::ToOther) && !self.failed && self.pending == 0 {
                footer = footer.child(
                    line()
                        .id("transfer-target")
                        .max_w(px(272.))
                        .min_w_0()
                        .gap(px(6.))
                        .tooltip(tip(format!("{} → {}", item_count(count), destination.path.display())))
                        .child(minor(format!("{} →", item_count(count))).flex_shrink_0().text_color(rgb(TEAL)))
                        .child(icon("\u{e8b7}", GOLD, 14.))
                        .child(minor(destination.path.display().to_string()).min_w_0()
                            .text_ellipsis_start().text_color(rgb(SECONDARY))),
                );
            }
            for cmd in [Cmd::ToOther, Cmd::MoveOther] {
                if archive && cmd == Cmd::MoveOther {
                    continue;
                }
                let (_, _, key) = desc(cmd);
                let enabled = self.can(cmd);
                let (id, name) = match (cmd == Cmd::ToOther, self.active) {
                    (true, 0) if archive => ui_label!("解壓至右欄", "右側に展開", "Extract to right"),
                    (true, _) if archive => ui_label!("解壓至左欄", "左側に展開", "Extract to left"),
                    (true, 0) => ui_label!("複製至右欄", "右側にコピー", "Copy to right"),
                    (true, _) => ui_label!("複製至左欄", "左側にコピー", "Copy to left"),
                    (false, 0) => ui_label!("移至右欄", "右側に移動", "Move to right"),
                    _ => ui_label!("移至左欄", "左側に移動", "Move to left"),
                };
                let help = if count == 0 {
                    crate::tr!("請先選取檔案或資料夾", "先にファイルかフォルダーを選択してください", "Select files or folders first").to_owned()
                } else if !enabled {
                    crate::tr!(
                        "另一欄正在讀取或無法寫入，請選擇可用的資料夾",
                        "反対側は読み込み中か書き込み不可です。書き込み可能なフォルダーを選んでください",
                        "The other pane is loading or read-only. Choose a writable folder."
                    ).to_owned()
                } else {
                    crate::tf!(
                        "{name}　{key}\n{count} 個項目 → {}",
                        "{name}　{key}\n{count} 項目 → {}",
                        "{name}   {key}\nItems ({count}) → {}",
                        destination.path.display()
                    )
                };
                let ink = if enabled { TEAL } else { DIM };
                footer = footer.child(
                    line()
                        .id(id)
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
