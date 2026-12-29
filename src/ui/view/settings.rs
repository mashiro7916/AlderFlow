use super::*;
use super::dialogs::{modal_action, modal_close, modal_footer, modal_header, modal_surface, problem_banner};
use super::integration_view::{section, switch_row};

fn divider() -> Div {
    div().mx_2().my_2().h(px(1.)).bg(rgb(BORDER))
}

fn hint(text: &'static str) -> Div {
    div()
        .px_2()
        .pb_1()
        .text_size(px(12.))
        .line_height(px(19.))
        .text_color(rgb(MUTED))
        .child(text)
}

pub(super) fn choice(
    group: &'static str,
    index: usize,
    label: &'static str,
    selected: bool,
) -> Stateful<Div> {
    let color = if selected { TEAL } else { SECONDARY };
    line()
        .id((group, index))
        .flex_1()
        .min_w_0()
        .h(px(36.))
        .justify_center()
        .gap_1()
        .rounded_md()
        .border_1()
        .border_color(rgb(if selected { TEAL } else { CONTROL }))
        .bg(rgb(if selected { MINT } else { PAPER }))
        .text_color(rgb(color))
        .cursor_pointer()
        .when(selected, |d| d.font_weight(FontWeight::SEMIBOLD))
        .when(!selected, |d| d.hover(|d| d.bg(rgb(HOVER))))
        .when(selected, |d| d.child(icon("\u{e73e}", color, 12.)))
        .child(div().min_w_0().truncate().child(label))
}

fn choices<T: Copy + Eq + 'static, const N: usize>(
    group: &'static str,
    current: T,
    options: [(&'static str, T); N],
    columns: usize,
    select: fn(&mut Preferences, T),
    cx: &Cx,
) -> Div {
    let mut rows = div().w_full().px_2();
    for (row, entries) in options.chunks(columns).enumerate() {
        let mut buttons = line().w_full().gap_2().py_1();
        for (col, &(label, value)) in entries.iter().enumerate() {
            let button = choice(group, row * columns + col, label, current == value)
                .on_click(cx.listener(move |this, _, _, cx| {
                    select(&mut this.prefs, value);
                    this.save_preferences(cx);
                }));
            buttons = buttons.child(button);
        }
        rows = rows.child(buttons);
    }
    rows
}

fn preference(
    id: &'static str,
    label: &'static str,
    note: &'static str,
    checked: bool,
    change: fn(&mut Browser, &mut Window, &mut Cx),
    cx: &Cx,
) -> Stateful<Div> {
    switch_row(id, label, note, checked)
        .on_click(cx.listener(move |this, _, w, cx| {
            change(this, w, cx);
            this.save_preferences(cx);
        }))
}

impl Browser {
    fn appearance_preferences(&self, cx: &Cx) -> Div {
        let mut themes = line().w_full().px_2().py_1().gap_2();
        for (i, theme) in [Theme::System, Theme::Light, Theme::Dark].into_iter().enumerate() {
            let selected = self.theme == theme;
            themes = themes.child(
                choice("settings-theme", i, theme.label(), selected)
                    .when(!selected, |d| d.child(icon(theme.icon(), MUTED, 14.)))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.theme = theme;
                        this.theme.apply(w);
                        this.save_preferences(cx);
                    })),
            );
        }
        div()
            .child(section("色彩模式"))
            .child(themes)
            .child(divider())
            .child(section("檔案管理"))
            .child(preference(
                "settings-thumbs", "顯示圖片與影片縮圖",
                "關閉後，清單和圖示檢視會顯示檔案類型圖示。高速搜尋可單獨切換縮圖。",
                self.prefs.thumbnails,
                |b, _, _| b.prefs.thumbnails = !b.prefs.thumbnails, cx,
            ))
            .child(preference(
                "settings-disk", "顯示磁碟可用空間",
                "檔案欄寬度足夠時，在底部顯示用量條與剩餘容量。",
                self.prefs.disk_space,
                |b, _, _| b.prefs.disk_space = !b.prefs.disk_space, cx,
            ))
    }

    fn tab_preferences(&self, cx: &Cx) -> Div {
        use NewTabFolder::*;
        let folder = &self.prefs.new_tab;
        let buttons = line()
            .w_full()
            .gap_2()
            .py_1()
            .child(
                choice("settings-folder", 0, "目前位置", matches!(folder, Current))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.prefs.new_tab = Current;
                        this.save_preferences(cx);
                    })),
            )
            .child(
                choice("settings-folder", 1, "指定資料夾…", matches!(folder, Custom(_)))
                    .on_click(cx.listener(|this, _, _, cx| this.pick_new_tab_folder(cx))),
            );
        let mut options = div().w_full().px_2().child(buttons);
        if let Custom(wide) = folder {
            let path = OsString::from_wide(wide).to_string_lossy().into_owned();
            options = options.child(
                line()
                    .id("settings-chosen-path")
                    .w_full()
                    .py_2()
                    .gap_2()
                    .cursor_pointer()
                    .tooltip(tip(path.clone()))
                    .child(icon("\u{e8b7}", GOLD, 16.))
                    .child(minor(path).flex_1().min_w_0().text_color(rgb(INK)))
                    .child(minor("變更…").text_color(rgb(TEAL)).flex_shrink_0())
                    .on_click(cx.listener(|this, _, _, cx| this.pick_new_tab_folder(cx))),
            );
        }
        div()
            .child(section("啟動時"))
            .child(preference(
                "settings-restore", "還原上次開啟的分頁",
                "關閉後，下次啟動會從主目錄和下載資料夾開始。現有分頁會保留到關閉視窗。",
                self.prefs.restore_tabs,
                |b, _, _| b.prefs.restore_tabs = !b.prefs.restore_tabs, cx,
            ))
            .child(divider())
            .child(section("新分頁的預設位置"))
            .child(hint("按「＋」或 Ctrl + T 時開啟以下位置。從其他程式或資料夾開啟時，會使用指定的路徑。"))
            .child(options)
            .child(hint("如果指定的資料夾無法使用，會改開目前位置。"))
    }

    fn browsing_preferences(&self, cx: &Cx) -> Div {
        use NewTabView::{Auto, Fixed, Inherit};
        div()
            .child(section("新分頁的檢視方式"))
            .child(hint("沿用目前分頁的檢視方式，或讓每個新分頁使用指定的版面。"))
            .child(choices(
                "settings-view", self.prefs.tab_view,
                [
                    ("沿用目前檢視", Inherit), ("自動", Auto), ("詳細資料", Fixed(LayoutMode::Details)),
                    ("中圖示", Fixed(LayoutMode::Medium)), ("大圖示", Fixed(LayoutMode::Large)),
                    ("特大圖示", Fixed(LayoutMode::ExtraLarge)),
                ],
                3, |p, mode| p.tab_view = mode, cx,
            ))
            .child(section("新分頁的排序方式"))
            .child(choices(
                "settings-sort", self.prefs.tab_sort,
                [
                    ("名稱", NewTabSort::Name), ("最新修改", NewTabSort::Recent),
                    ("由大到小", NewTabSort::Largest), ("類型", NewTabSort::Type),
                ],
                4, |p, sort| p.tab_sort = sort, cx,
            ))
            .child(divider())
            .child(section("瀏覽行為"))
            .child(preference(
                "settings-hidden", "顯示隱藏項目",
                "在檔案清單顯示隱藏的檔案與資料夾。也可按 Ctrl + H 切換。",
                self.hidden, |b, w, cx| b.act(Cmd::Hidden, w, cx), cx,
            ))
    }

    fn portable_preferences(&self, cx: &Cx) -> Div {
        let mut body = div()
            .child(section("攜帶版資料"))
            .child(hint("設定與索引儲存在程式旁的 Data 資料夾。攜帶版不會變更 Windows 的預設開啟方式、右鍵選單或登入啟動設定。"));
        if let Some(folder) = crate::storage::data_dir() {
            let path = folder.to_string_lossy().into_owned();
            body = body.child(
                line()
                    .id("portable-path")
                    .w_full().px_2().py_2().gap_2()
                    .tooltip(tip(path.clone()))
                    .child(icon("\u{e8b7}", GOLD, 16.))
                    .child(minor(path).min_w_0().flex_1())
                    .child(modal_action("portable-open", None).child("開啟資料夾")
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.dismiss(w, cx);
                            this.show_files(w, cx);
                            this.activate(this.active, w, cx);
                            this.navigate(this.active, folder.clone(), cx);
                        }))),
            );
        }
        body
    }

    pub(super) fn settings_view(&self, bounds: Size<Pixels>, cx: &Cx) -> Div {
        use SettingsPage::*;
        if self.menu_busy {
            return self.integration_view(bounds, cx);
        }
        let page = self.settings.page;
        let portable = crate::storage::portable();
        let windows = page == Windows && !portable;
        let pending = self.settings.original.as_ref().is_some_and(|o| *o != self.integration);
        let mut nav = div()
            .id("settings-nav")
            .h_full()
            .w(px(172.))
            .flex_shrink_0()
            .overflow_y_scroll()
            .border_r_1()
            .border_color(rgb(BORDER))
            .bg(rgb(SOFT))
            .p_2();
        for (target, glyph, label) in [
            (Appearance, "\u{e790}", "外觀"),
            (Tabs, "\u{e8f1}", "分頁與啟動"),
            (Browsing, "\u{e8b7}", "檔案瀏覽"),
            if portable {
                (Windows, "\u{e88e}", "攜帶版資料")
            } else {
                (Windows, "\u{e782}", "Windows 整合")
            },
            (Version, "\u{e895}", "版本"),
        ] {
            let selected = page == target;
            let color = if selected { TEAL } else { SECONDARY };
            nav = nav.child(
                line()
                    .id(("settings-page", target as usize))
                    .h(px(38.))
                    .w_full()
                    .mb_1()
                    .px_2()
                    .gap_2()
                    .rounded_md()
                    .cursor_pointer()
                    .text_color(rgb(color))
                    .when(selected, |d| d.bg(rgb(MINT)).font_weight(FontWeight::SEMIBOLD))
                    .when(!selected, |d| d.hover(|d| d.bg(rgb(HOVER))))
                    .child(icon(glyph, color, 16.))
                    .child(label)
                    .when(target == Windows && pending, |d| {
                        d.child(div().flex_1()).child(div().size(px(6.)).rounded_full().bg(rgb(TEAL)))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.settings_page(target, cx))),
            );
        }
        let content = if windows {
            self.integration_view(bounds, cx)
        } else {
            let body = match page {
                Appearance => self.appearance_preferences(cx),
                Tabs => self.tab_preferences(cx),
                Browsing => self.browsing_preferences(cx),
                Windows => self.portable_preferences(cx),
                Version => self.version_preferences(cx),
            };
            let footer = if page == Version && self.settings.update.downloading() {
                modal_footer()
                    .child(minor("離開這一頁會取消下載").flex_1().min_w_0())
                    .child(modal_action("update-cancel", None)
                        .child("取消下載")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.settings.update.cancel();
                            cx.notify();
                        })))
            } else if pending {
                modal_footer()
                    .child(minor("Windows 整合尚未套用").min_w_0().flex_1())
                    .child(modal_action("settings-discard", None)
                        .child("捨棄整合變更")
                        .on_click(cx.listener(|this, _, w, cx| this.dismiss(w, cx))))
                    .child(modal_action("settings-review", Some(TEAL))
                        .child("回到 Windows 整合")
                        .on_click(cx.listener(|this, _, _, cx| this.settings_page(Windows, cx))))
            } else if page == Version {
                modal_footer()
                    .child(minor("更新來源　GitHub · mashiro7916/AlderFlow").flex_1().min_w_0())
                    .child(modal_action("version-close", None)
                        .child("關閉")
                        .on_click(cx.listener(|this, _, w, cx| this.dismiss(w, cx))))
            } else {
                modal_footer()
                    .child(minor(if self.settings.notice.is_empty() {
                        "一般設定會自動儲存"
                    } else {
                        ""
                    }).min_w_0().flex_1())
                    .child(modal_action("settings-done", Some(TEAL))
                        .child("完成")
                        .on_click(cx.listener(|this, _, w, cx| this.dismiss(w, cx))))
            };
            div()
                .flex().flex_col().flex_1().h_full().min_w_0().min_h_0()
                .child(
                    div()
                        .id(("settings-scroll", page as usize))
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(body.w_full().px_3().pt_1().pb_4()),
                )
                .when(!self.settings.notice.is_empty(), |d| {
                    d.child(problem_banner("settings-notice", self.settings.notice.clone()))
                })
                .child(footer)
        };
        modal_surface()
            .w((bounds.width - px(32.)).min(px(836.)))
            .h((bounds.height - px(32.)).min(px(616.)))
            .text_size(px(13.))
            .text_color(rgb(INK))
            .child(
                modal_header("\u{e713}", "設定", TEAL)
                    .child(minor(if windows {
                        "Windows 整合需按「套用」才會生效"
                    } else {
                        ""
                    }).flex_1().min_w_0())
                    .child(modal_close("settings-close", cx)),
            )
            .child(line().w_full().flex_1().min_h_0().child(nav).child(content))
    }
}
