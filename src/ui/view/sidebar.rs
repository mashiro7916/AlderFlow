use super::*;

impl Browser {
    fn workspace_link(
        &self,
        destination: Option<SpacePage>,
        label: &'static str,
        glyph: &'static str,
        cx: &Cx,
    ) -> Stateful<Div> {
        let active = match destination {
            None => !self.space.visible,
            Some(SpacePage::Home) => {
                self.space.visible
                    && (self.space.page.section().is_some()
                        || self.space.page == SpacePage::Settings)
            }
            Some(page) => self.space.visible && self.space.page == page,
        };
        line()
            .id(format!("workspace-{destination:?}"))
            .w_full()
            .h(px(36.))
            .flex_shrink_0()
            .rounded(px(CONTROL_RADIUS))
            .gap(px(10.))
            .pl(px(12.))
            .pr(px(8.))
            .cursor_pointer()
            .text_size(px(13.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(if active { PAPER } else { SECONDARY }))
            .when(active, |d| d.bg(rgb(TEAL)))
            .when(!active, |d| d.hover(|d| d.bg(rgb(HOVER))))
            .tooltip(tip(match destination {
                None => crate::tr!("瀏覽檔案與資料夾", "ファイルとフォルダーを表示", "Browse files and folders"),
                Some(SpacePage::Find) => crate::tr!(
                    "搜尋所有已掃描的位置　Ctrl+Shift+F",
                    "スキャン済みの場所をすべて検索　Ctrl+Shift+F",
                    "Search all scanned locations   Ctrl+Shift+F"
                ),
                Some(SpacePage::Home) => crate::tr!(
                    "查看磁碟用量與大型檔案",
                    "ディスク使用量と大きなファイルを確認",
                    "View disk usage and large files"
                ),
                _ => label,
            }))
            .child(icon(glyph, if active { PAPER } else { SECONDARY }, 16.))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .on_click(cx.listener(move |this, _, w, cx| match destination {
                None => this.show_files(w, cx),
                Some(SpacePage::Home) => this.space_section(w, cx),
                Some(page) => this.space_open(page, w, cx),
            }))
    }
    fn side_link(
        &self,
        id: String,
        label: String,
        path: PathBuf,
        glyph: &'static str,
        is_pin: bool,
        cx: &Cx,
    ) -> Stateful<Div> {
        let selected = !self.space.visible && self.tab().path == path;
        let color = if selected { TEAL } else { MUTED };
        let to = path.clone();
        let drop_path = path.clone();
        let link = line()
            .id(id)
            .gap(px(10.))
            .pl(px(12.))
            .pr_2()
            .w_full()
            .h(px(32.))
            .flex_shrink_0()
            .cursor_pointer()
            .rounded_md()
            .text_color(rgb(if selected { TEAL } else { INK }))
            .text_size(px(13.))
            .when(selected, |d| {
                d.bg(rgb(MINT)).font_weight(FontWeight::SEMIBOLD)
            })
            .when(!selected, |d| d.hover(|d| d.bg(rgb(HOVER))))
            .tooltip(tip(path.to_string_lossy()))
            .child(icon(glyph, if is_pin { GOLD } else { color }, 16.))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                let p = if e.modifiers().shift && !this.single {
                    1 - this.active
                } else {
                    this.active
                };
                if this.space.visible {
                    this.show_files(w, cx);
                }
                this.activate(p, w, cx);
                if e.modifiers().control {
                    this.extra(to.clone(), cx)
                } else {
                    this.navigate(p, to.clone(), cx)
                }
            }))
            .when(is_pin, |d| {
                d.child(
                    line()
                        .id("unpin")
                        .size(px(24.))
                        .justify_center()
                        .rounded_md()
                        .hover(|d| d.bg(rgb(BORDER)))
                        .child(icon("\u{e711}", MUTED, 10.))
                        .tooltip(tip(crate::tr!("移除收藏", "お気に入りから削除", "Remove from favorites")))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.pins.retain(|item| item != &path);
                            cx.notify()
                        })),
                )
            });
        self.file_target(link, self.active, &drop_path, Place::Sidebar, false, cx)
    }
    pub(super) fn sidebar(&self, width: f32, cx: &Cx) -> Stateful<Div> {
        let section = |name: &'static str| {
            line()
                .mt_2()
                .h(px(28.))
                .w_full()
                .flex_shrink_0()
                .px_3()
                .gap_2()
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(MUTED))
                .child(name)
                .child(div().h(px(1.)).flex_1().bg(rgb(BORDER)))
        };
        let symbols = [
            "\u{e80f}", "\u{e7f4}", "\u{e896}", "\u{e8a5}", "\u{eb9f}", "\u{e8d6}", "\u{e714}",
        ];
        let mut places = div()
            .id("sidebar-places")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .when(!self.space.visible, |d| d.child(self.tree_link(cx)));
        if !self.pins.is_empty() {
            places = places
                .child(section(crate::tr!("收藏", "お気に入り", "Favorites")))
                .children(self.pins.iter().enumerate().map(|(i, path)| {
                    self.side_link(
                        format!("pin-{i}"),
                        title(path),
                        path.clone(),
                        "\u{e735}",
                        true,
                        cx,
                    )
                }));
        }
        places = places
            .child(section(crate::tr!("快速存取", "クイックアクセス", "Quick access")))
            .child(self.frequent_link(cx))
            .children(self.places.iter().enumerate().map(|(i, (name, path))| {
                self.side_link(
                    format!("place-{i}"),
                    crate::language::place_label(name).to_owned(),
                    path.clone(),
                    symbols.get(i).copied().unwrap_or("\u{e8b7}"),
                    false,
                    cx,
                )
            }))
            .child(section(crate::tr!("磁碟機", "ドライブ", "Drives")))
            .children(self.drives.iter().enumerate().map(|(i, (name, path))| {
                self.side_link(
                    format!("drive-{i}"),
                    crate::language::drive_label(name),
                    path.clone(),
                    "\u{eda2}",
                    false,
                    cx,
                )
            }));
        let activity = line()
            .id("sidebar-timeline")
            .w_full()
            .h(px(36.))
            .flex_shrink_0()
            .rounded(px(CONTROL_RADIUS))
            .gap(px(10.))
            .pl(px(12.))
            .text_size(px(13.))
            .cursor_pointer()
            .hover(|d| d.bg(rgb(HOVER)))
            .tooltip(tip(crate::tr!(
                "操作紀錄與復原　Ctrl+Shift+H",
                "操作履歴と取り消し　Ctrl+Shift+H",
                "History and undo   Ctrl+Shift+H"
            )))
            .child(icon("\u{e81c}", MUTED, 16.))
            .child(crate::tr!("操作紀錄", "操作履歴", "History"))
            .on_click(cx.listener(|this, _, w, cx| this.act(Cmd::Timeline, w, cx)));
        div()
            .id("sidebar")
            .w(px(width))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(SOFT))
            .border_r_1()
            .border_color(rgb(BORDER))
            .px(px(8.))
            .py_2()
            .child(self.workspace_link(None, crate::tr!("檔案管理", "ファイル", "Files"), "\u{e8b7}", cx))
            .child(self.workspace_link(Some(SpacePage::Find), crate::tr!("高速搜尋", "高速検索", "Quick search"), "\u{e721}", cx))
            .child(self.workspace_link(Some(SpacePage::Home), crate::tr!("空間分析", "容量分析", "Disk usage"), "\u{e9f9}", cx))
            .when(crate::space::DUPLICATE_ANALYSIS, |d| {
                d.child(self.workspace_link(Some(SpacePage::Dups), crate::tr!("重複檔案", "重複ファイル", "Duplicates"), "\u{e8c8}", cx))
            })
            .child(
                div()
                    .w_full()
                    .h(px(1.))
                    .my_2()
                    .bg(rgb(BORDER))
                    .flex_shrink_0(),
            )
            .child(places)
            .child(
                div()
                    .w_full()
                    .h(px(1.))
                    .my_2()
                    .bg(rgb(BORDER))
                    .flex_shrink_0(),
            )
            .child(self.basket_link(cx))
            .child(activity)
            .child(
                line()
                    .id("app-settings")
                    .h(px(36.))
                    .w_full()
                    .flex_shrink_0()
                    .pl(px(12.))
                    .gap(px(10.))
                    .rounded_md()
                    .cursor_pointer()
                    .text_size(px(13.))
                    .hover(|d| d.bg(rgb(HOVER)))
                    .tooltip(tip(crate::tr!(
                        "設定外觀、新分頁位置與檔案瀏覽方式",
                        "外観、新しいタブの場所、ファイルの表示方法を設定",
                        "Customize appearance, new tab location, and browsing options"
                    )))
                    .child(icon("\u{e713}", MUTED, 16.))
                    .child(crate::tr!("設定", "設定", "Settings"))
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.open_settings(SettingsPage::Appearance, w, cx);
                    })),
            )
    }
}
