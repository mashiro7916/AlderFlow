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
        .id((group, index)).keyboard_button()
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
        .tooltip(tip(label))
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
        use crate::language::Language;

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
            .child(section(crate::tr!("顯示語言", "表示言語", "Display language")))
            .child(choices(
                "settings-language", self.prefs.language,
                [
                    ("繁體中文", Language::ZhTw),
                    ("日本語", Language::Ja),
                    ("English", Language::En),
                ],
                3,
                |prefs, language| {
                    prefs.language = language;
                    language.set_current();
                },
                cx,
            ))
            .child(divider())
            .child(section(crate::tr!("色彩模式", "カラーモード", "Color mode")))
            .child(themes)
            .child(divider())
            .child(section(crate::tr!("檔案管理", "ファイル管理", "File management")))
            .child(preference(
                "settings-thumbs", crate::tr!("顯示圖片與影片縮圖", "画像と動画のサムネイルを表示", "Show image and video thumbnails"),
                crate::tr!(
                    "關閉後，清單和圖示檢視會顯示檔案類型圖示。高速搜尋可單獨切換縮圖。",
                    "オフにするとリストとアイコン表示にファイルの種類別のアイコンを使います。高速検索では個別に設定できます。",
                    "When off, list and icon views show file type icons. Quick search has its own thumbnail setting."
                ),
                self.prefs.thumbnails,
                |b, _, _| b.prefs.thumbnails = !b.prefs.thumbnails, cx,
            ))
            .child(preference(
                "settings-disk", crate::tr!("顯示磁碟可用空間", "ドライブの空き容量を表示", "Show free disk space"),
                crate::tr!(
                    "檔案欄寬度足夠時，在底部顯示用量條與剩餘容量。",
                    "ファイルペインの幅が十分な場合、下部に使用量バーと空き容量を表示します。",
                    "Show a usage bar and free space at the bottom of the file pane when it’s wide enough."
                ),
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
                choice("settings-folder", 0, crate::tr!("目前位置", "現在の場所", "Current location"), matches!(folder, Current))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.prefs.new_tab = Current;
                        this.save_preferences(cx);
                    })),
            )
            .child(
                choice("settings-folder", 1, crate::tr!("指定資料夾…", "フォルダーを選択…", "Choose folder…"), matches!(folder, Custom(_)))
                    .on_click(cx.listener(|this, _, _, cx| this.pick_new_tab_folder(cx))),
            );
        let mut options = div().w_full().px_2().child(buttons);
        if let Custom(wide) = folder {
            let path = OsString::from_wide(wide).to_string_lossy().into_owned();
            options = options.child(
                line()
                    .id("settings-chosen-path").keyboard_button()
                    .w_full()
                    .py_2()
                    .gap_2()
                    .cursor_pointer()
                    .tooltip(tip(path.clone()))
                    .child(icon("\u{e8b7}", GOLD, 16.))
                    .child(minor(path).flex_1().min_w_0().text_color(rgb(INK)))
                    .child(minor(crate::tr!("變更…", "変更…", "Change…")).text_color(rgb(TEAL)).flex_shrink_0())
                    .on_click(cx.listener(|this, _, _, cx| this.pick_new_tab_folder(cx))),
            );
        }
        div()
            .child(section(crate::tr!("啟動時", "起動時", "On startup")))
            .child(preference(
                "settings-restore", crate::tr!("還原上次開啟的分頁", "前回のタブを復元", "Restore previous tabs"),
                crate::tr!(
                    "關閉後，下次啟動會從主目錄和下載資料夾開始。現有分頁會保留到關閉視窗。",
                    "オフにすると次回はホームとダウンロードを開きます。現在のタブはウィンドウを閉じるまで残ります。",
                    "When off, the next session opens Home and Downloads. Current tabs stay open until you close the window."
                ),
                self.prefs.restore_tabs,
                |b, _, _| b.prefs.restore_tabs = !b.prefs.restore_tabs, cx,
            ))
            .child(divider())
            .child(section(crate::tr!("新分頁的預設位置", "新しいタブの既定の場所", "Default location for new tabs")))
            .child(hint(crate::tr!(
                "按「＋」或 Ctrl + T 時開啟以下位置。從其他程式或資料夾開啟時，會使用指定的路徑。",
                "「＋」または Ctrl + T で次の場所を開きます。他のアプリやフォルダーから開く場合は、指定されたパスを使います。",
                "Open this location with + or Ctrl + T. Other apps and folders open the path they specify."
            )))
            .child(options)
            .child(hint(crate::tr!(
                "如果指定的資料夾無法使用，會改開目前位置。",
                "指定したフォルダーが使えない場合は、現在の場所を開きます。",
                "If the folder is unavailable, the new tab opens at the current location."
            )))
    }

    fn frequent_preferences(&self, cx: &Cx) -> Div {
        let limit = self.prefs.frequent_limit;
        let step = |id: &'static str, glyph: &'static str, label: &'static str, next: u8| {
            let enabled = next != limit;
            line()
                .id(id)
                .size(px(34.))
                .flex_shrink_0()
                .justify_center()
                .rounded_md()
                .tooltip(tip(label))
                .child(icon(glyph, if enabled { SECONDARY } else { DISABLED }, 13.))
                .when(enabled, |d| {
                    d.keyboard_button().cursor_pointer()
                        .hover(|d| d.bg(rgb(HOVER)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.prefs.frequent_limit = next;
                            this.save_preferences(cx);
                        }))
                })
        };
        let adjust = line()
            .h(px(36.))
            .flex_shrink_0()
            .rounded_md()
            .border_1()
            .border_color(rgb(CONTROL))
            .bg(rgb(PAPER))
            .child(step("frequent-less", "\u{e738}", crate::tr!(
                "減少一名", "1 件減らす", "Show one fewer file"
            ), limit.saturating_sub(1)))
            .child(div().w(px(42.)).text_center().font_weight(FontWeight::SEMIBOLD).child(limit.to_string()))
            .child(step("frequent-more", "\u{e710}", crate::tr!(
                "增加一名", "1 件増やす", "Show one more file"
            ), limit.saturating_add(1).min(100)));
        let mut controls = line().w_full().px_2().py_1().gap_2().child(adjust);
        for (value, label) in [(0u8, crate::tr!("關閉", "オフ", "Off")), (5, "5"), (10, "10"), (20, "20")] {
            controls = controls.child(
                choice("frequent-limit", usize::from(value), label, limit == value)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.prefs.frequent_limit = value;
                        this.save_preferences(cx);
                    })),
            );
        }
        div()
            .child(section(crate::tr!(
                "快速存取 · 常用排行顯示數量",
                "クイックアクセス · よく使うファイルの表示件数",
                "Quick access · Most used files"
            )))
            .child(hint(crate::tr!(
                "依 Windows 互動次數顯示前 1 至 100 名。設為 0 時只顯示手動加入的檔案，不讀取 Windows 紀錄。",
                "Windows の操作回数順に上位 1～100 件を表示します。0 にすると履歴を読み込まず、固定したファイルだけを表示します。",
                "Show the top 1–100 files by Windows interaction count. Set to 0 to show only pinned files and skip reading Windows history."
            )))
            .child(controls)
    }

    fn browsing_preferences(&self, cx: &Cx) -> Div {
        use NewTabView::{Auto, Fixed, Inherit};
        div()
            .child(preference(
                "settings-tags", crate::tr!("檔案標籤", "ファイルタグ", "File tags"),
                crate::tr!(
                    "用顏色和名稱分類檔案與資料夾，從側欄跨資料夾查看。關閉後仍會保留標籤。",
                    "名前と色でファイルやフォルダーを分類し、サイドバーから一覧できます。オフにしてもタグは残ります。",
                    "Organize files and folders with colored tags and browse them from the sidebar. Turning this off keeps your tags."
                ),
                self.prefs.tags_enabled, |b, _, _| {
                    b.prefs.tags_enabled = !b.prefs.tags_enabled;
                    b.tags = tags::Tags::load(b.prefs.tags_enabled);
                }, cx,
            ))
            .child(divider())
            .child(self.frequent_preferences(cx))
            .child(divider())
            .child(section(crate::tr!("新分頁的檢視方式", "新しいタブの表示", "New tab view")))
            .child(hint(crate::tr!(
                "沿用目前分頁的檢視方式，或讓每個新分頁使用指定的版面。",
                "現在のタブの表示を引き継ぐか、新しいタブのレイアウトを指定します。",
                "Use the current tab’s view or choose a layout for all new tabs."
            )))
            .child(choices(
                "settings-view", self.prefs.tab_view,
                [
                    (crate::tr!("沿用目前檢視", "現在の表示を継承", "Use current view"), Inherit), (crate::tr!("自動", "自動", "Auto"), Auto), (crate::tr!(
                        "詳細資料",
                        "詳細",
                        "Details"
                    ), Fixed(LayoutMode::Details)),
                    (crate::tr!("中圖示", "中アイコン", "Medium icons"), Fixed(LayoutMode::Medium)), (crate::tr!(
                        "大圖示",
                        "大アイコン",
                        "Large icons"
                    ), Fixed(LayoutMode::Large)),
                    (crate::tr!("特大圖示", "特大アイコン", "Extra large icons"), Fixed(LayoutMode::ExtraLarge)),
                ],
                3, |p, mode| p.tab_view = mode, cx,
            ))
            .child(section(crate::tr!("新分頁的排序方式", "新しいタブの並べ替え", "Sort new tabs by")))
            .child(choices(
                "settings-sort", self.prefs.tab_sort,
                [
                    (crate::tr!("名稱", "名前", "Name"), NewTabSort::Name), (crate::tr!(
                        "最新修改",
                        "更新日時順",
                        "Recently modified"
                    ), NewTabSort::Recent),
                    (crate::tr!("由大到小", "サイズの大きい順", "Largest first"), NewTabSort::Largest), (crate::tr!(
                        "類型",
                        "種類",
                        "Type"
                    ), NewTabSort::Type),
                ],
                4, |p, sort| p.tab_sort = sort, cx,
            ))
            .child(divider())
            .child(section(crate::tr!("瀏覽行為", "閲覧設定", "Browsing")))
            .child(preference(
                "settings-hidden", crate::tr!("顯示隱藏項目", "隠しファイルを表示", "Show hidden items"),
                crate::tr!(
                    "在檔案清單顯示隱藏的檔案與資料夾。也可按 Ctrl + H 切換。",
                    "一覧に隠しファイルと隠しフォルダーを表示します。Ctrl + H でも切り替えられます。",
                    "Show hidden files and folders in the list. You can also press Ctrl + H to toggle this."
                ),
                self.hidden, |b, w, cx| b.act(Cmd::Hidden, w, cx), cx,
            ))
    }

    fn portable_preferences(&self, cx: &Cx) -> Div {
        let mut body = div()
            .child(section(crate::tr!("攜帶版資料", "ポータブル版データ", "Portable data")))
            .child(hint(crate::tr!(
                "設定與索引儲存在程式旁的 Data 資料夾。攜帶版不會變更 Windows 的預設開啟方式、右鍵選單或登入啟動設定。",
                "設定とインデックスは実行ファイルと同じ場所の Data フォルダーに保存されます。ポータブル版では Windows の既定のアプリ、右クリックメニュー、スタートアップ設定を変更しません。",
                "Settings and indexes are stored in the Data folder next to the app. The portable edition leaves Windows defaults, context menus and startup settings unchanged."
            )));
        if let Some(folder) = crate::storage::data_dir() {
            let path = folder.to_string_lossy().into_owned();
            body = body.child(
                line()
                    .id("portable-path")
                    .w_full().px_2().py_2().gap_2()
                    .tooltip(tip(path.clone()))
                    .child(icon("\u{e8b7}", GOLD, 16.))
                    .child(minor(path).min_w_0().flex_1())
                    .child(modal_action("portable-open", None).child(crate::tr!("開啟資料夾", "フォルダーを開く", "Open folder"))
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
            .w(if bounds.width < px(740.) { px(60.) } else { px(180.) })
            .flex_shrink_0()
            .overflow_y_scroll()
            .border_r_1()
            .border_color(rgb(BORDER))
            .bg(rgb(SOFT))
            .p_2();
        for (target, glyph, label) in [
            (Appearance, "\u{e790}", crate::tr!("外觀", "外観", "Appearance")),
            (Tabs, "\u{e8f1}", crate::tr!("分頁與啟動", "タブと起動", "Tabs & startup")),
            (Browsing, "\u{e8b7}", crate::tr!("檔案瀏覽", "ファイルの表示", "Browsing")),
            if portable {
                (Windows, "\u{e88e}", crate::tr!("攜帶版資料", "ポータブル版データ", "Portable data"))
            } else {
                (Windows, "\u{e782}", crate::tr!("Windows 整合", "Windows 連携", "Windows"))
            },
            (Version, "\u{e895}", crate::tr!("版本", "バージョン", "Version")),
        ] {
            let selected = page == target;
            let color = if selected { TEAL } else { SECONDARY };
            nav = nav.child(
                line()
                    .id(("settings-page", target as usize)).keyboard_button()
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
                    .tooltip(tip(label))
                    .child(icon(glyph, color, 16.))
                    .when(bounds.width >= px(740.), |d| d.child(div().min_w_0().truncate().child(label)))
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
                    .child(minor(crate::tr!(
                        "離開這一頁會取消下載",
                        "このページを離れるとダウンロードを中止します",
                        "Leaving this page cancels the download"
                    )).flex_1().min_w_0())
                    .child(modal_action("update-cancel", None)
                        .child(crate::tr!("取消下載", "ダウンロードを中止", "Cancel download"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.settings.update.cancel();
                            cx.notify();
                        })))
            } else if pending {
                modal_footer()
                    .child(minor(crate::tr!("Windows 整合尚未套用", "Windows 連携は未適用です", "Windows changes pending")).min_w_0().flex_1())
                    .child(modal_action("settings-discard", None)
                        .child(crate::tr!("捨棄整合變更", "変更を破棄", "Discard changes"))
                        .on_click(cx.listener(|this, _, w, cx| this.dismiss(w, cx))))
                    .child(modal_action("settings-review", Some(TEAL))
                        .child(crate::tr!("回到 Windows 整合", "Windows 連携に戻る", "Back to Windows"))
                        .on_click(cx.listener(|this, _, _, cx| this.settings_page(Windows, cx))))
            } else if page == Version {
                modal_footer()
                    .child(minor(crate::tr!(
                        "更新來源　GitHub · mashiro7916/AlderFlow",
                        "更新元　GitHub · mashiro7916/AlderFlow",
                        "Updates from GitHub · mashiro7916/AlderFlow"
                    )).flex_1().min_w_0())
                    .child(modal_action("version-close", None)
                        .child(crate::tr!("關閉", "閉じる", "Close"))
                        .on_click(cx.listener(|this, _, w, cx| this.dismiss(w, cx))))
            } else {
                modal_footer()
                    .child(minor(if self.settings.notice.is_empty() {
                        crate::tr!("一般設定會自動儲存", "一般設定は自動保存されます", "General settings save automatically")
                    } else {
                        ""
                    }).min_w_0().flex_1())
                    .child(modal_action("settings-done", Some(TEAL))
                        .child(crate::tr!("完成", "完了", "Done"))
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
                modal_header("\u{e713}", crate::tr!("設定", "設定", "Settings"), TEAL)
                    .child(minor(if windows {
                        crate::tr!(
                            "Windows 整合需按「套用」才會生效",
                            "Windows 連携の変更は「適用」で有効になります",
                            "Click Apply to save Windows integration changes"
                        )
                    } else {
                        ""
                    }).flex_1().min_w_0())
                    .child(modal_close("settings-close", cx)),
            )
            .child(line().w_full().flex_1().min_h_0().child(nav).child(content))
    }
}
