//! The search bar is always visible. Only the chosen set of controls opens.
use super::search_filters::labels;
use super::*;
use crate::space::{self, search_data::Preset};
use std::sync::atomic::Ordering;

fn mode_name(mode: u8) -> &'static str {
    match mode {
        0 => crate::tr!("一般", "通常", "Standard"),
        1 => crate::tr!("模糊", "あいまい", "Fuzzy"),
        _ => crate::tr!("正規表示式", "正規表現", "Regex"),
    }
}

fn button(
    id: impl Into<ElementId>,
    glyph: &'static str,
    text: impl Into<SharedString>,
    active: bool,
) -> Stateful<Div> {
    line()
        .id(id)
        .h(px(32.))
        .flex_shrink_0()
        .px(px(8.))
        .gap(px(4.))
        .rounded_md()
        .text_size(px(13.))
        .cursor_pointer()
        .justify_center()
        .border_1()
        .border_color(rgb(if active { ACTIVE_LINE } else { CONTROL }))
        .bg(rgb(if active { MINT } else { PAPER }))
        .text_color(rgb(if active { TEAL } else { SECONDARY }))
        .hover(|d| d.bg(rgb(HOVER)))
        .when(!glyph.is_empty(), |d| {
            d.child(icon(glyph, if active { TEAL } else { MUTED }, 14.))
        })
        .child(text.into())
}
fn hint_box(heading: &'static str, detail: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_col()
        .min_h_0()
        .flex_1()
        .items_center()
        .justify_center()
        .gap_2()
        .child(icon("\u{e721}", TEAL, 23.))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(15.))
                .child(heading),
        )
        .child(
            div()
                .max_w(relative(1.))
                .px_3()
                .text_size(px(13.))
                .text_color(rgb(MUTED))
                .text_center()
                .child(detail.into()),
        )
}

fn menu_box(key: &'static str, height: f32) -> Stateful<Div> {
    div()
        .id(key)
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .min_h(px(64.))
        .max_h(px(height))
        .p_2()
        .gap_1()
        .border_1()
        .border_color(rgb(BORDER))
        .rounded_md()
        .bg(rgb(SUBTLE))
        .overflow_y_scroll()
        .text_size(px(12.5))
}

fn preset_name(q: &Preset) -> String {
    let mut parts = Vec::new();
    if q.mode != 0 {
        parts.push(mode_name(q.mode).to_owned());
    }
    if !q.text.trim().is_empty() {
        parts.push(q.text.clone());
    }
    parts.extend(
        labels(&q.filters)
            .into_iter()
            .map(|(_, name)| name.to_owned()),
    );
    if let Some(path) = &q.scope {
        parts.push(path.display().to_string());
    }
    parts.join("  ·  ")
}

impl Browser {
    fn saved_presets(&self) -> Vec<Preset> {
        let cfg = &self.space.cfg;
        let mut saved = cfg.searches.clone();
        for q in cfg.saved.iter().filter(|q| space::search_available(q)) {
            let p = Preset {
                text: q.clone(),
                ..Default::default()
            };
            if !saved.contains(&p) {
                saved.push(p);
            }
        }
        saved
    }

    fn toggle_search_preset(&mut self, preset: Preset, cx: &mut Cx) {
        let s = &mut self.space;
        let existing = s.cfg.searches.contains(&preset);
        let legacy = preset.mode == 0
            && preset.filters == [0; 7]
            && preset.scope.is_none()
            && s.cfg.saved.contains(&preset.text);
        if existing || legacy {
            s.cfg.searches.retain(|p| p != &preset);
            if legacy {
                s.cfg.saved.retain(|text| text != &preset.text);
            }
            s.info(crate::tr!("已移除搜尋收藏。", "保存した検索を削除しました。", "Saved search removed."));
        } else {
            s.cfg.searches.push(preset);
            s.info(crate::tr!("已收藏搜尋條件與範圍。", "検索条件と範囲を保存しました。", "Search filters and scope saved."));
        }
        s.save();
        cx.notify();
    }

    fn scope_options(&self, width: f32, cx: &Cx) -> Div {
        let s = &self.space;
        let scope = &s.find.scope;
        let mut menu = menu_box("scope-options", 183.);
        let current = self.tab().path.clone();
        let local = self.tab().archive.is_none()
            && current.is_absolute()
            && matches!(current.components().next(),Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)));
        let top = div()
            .flex()
            .flex_wrap()
            .w_full()
            .gap(px(6.))
            .flex_shrink_0()
            .child(
                button("find-all", "\u{e9f9}", crate::tr!("已掃描位置", "スキャン済みの場所", "Scanned locations"), scope.is_none())
                    .on_click(cx.listener(|this, _, _, cx| this.search_scope(None, cx))),
            )
            .child(
                button(
                    "find-current",
                    "\u{e8b7}",
                    crate::tr!("目前資料夾", "現在のフォルダー", "Current folder"),
                    scope.as_ref() == Some(&current),
                )
                .tooltip(tip(if local {
                    current.display().to_string()
                } else {
                    crate::tr!("請先在檔案欄開啟本機資料夾", "先にファイルペインでローカルフォルダーを開いてください", "Open a local folder in the file pane first").into()
                }))
                .when(!local, |d| d.opacity(0.4))
                .when(local, |d| {
                    d.on_click(cx.listener(move |this, _, _, cx| {
                        this.search_scope(Some(current.clone()), cx)
                    }))
                }),
            )
            .child(
                button("find-choose", "\u{e838}", crate::tr!("選擇資料夾…", "フォルダーを選択…", "Choose folder…"), false)
                    .on_click(cx.listener(|this, _, _, cx| this.pick_search_folder(cx))),
            );
        menu = menu.child(top);
        let mut drives = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .flex_shrink_0()
            .w_full()
            .gap(px(6.));
        for (i, (_, path, _, _)) in s.drives.iter().enumerate() {
            let path = path.clone();
            drives = drives.child(
                button(
                    ("search-drive", i),
                    "\u{eda2}",
                    path.display().to_string(),
                    scope.as_ref() == Some(&path),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.search_scope(Some(path.clone()), cx);
                })),
            );
        }
        if !s.drives.is_empty() {
            menu = menu.child(drives);
        }
        let mut roots = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .flex_shrink_0()
            .w_full()
            .gap(px(5.));
        for (i, &id) in s
            .data
            .roots
            .iter()
            .enumerate()
            .filter(|(_, id)| s.data.rows[**id].dir)
        {
            let path = s.data.rows[id].path.clone();
            if s.drives.iter().any(|(_, p, _, _)| p == &path) {
                continue;
            }
            let label = path.display().to_string();
            roots =
                roots.child(
                    line()
                        .id(("scope-dir", i))
                        .max_w(px((width - 46.).max(80.)))
                        .px_2()
                        .h(px(28.))
                        .rounded_md()
                        .cursor_pointer()
                        .hover(|d| d.bg(rgb(HOVER)))
                        .bg(rgb(PAPER))
                        .tooltip(tip(label.clone()))
                        .child(minor(label).text_ellipsis_start())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.search_scope(Some(path.clone()), cx)
                        })),
                );
        }
        div().flex().flex_col().min_h_0().child(
            menu.child(roots)
                .child(minor(crate::tr!("未掃描的位置會建立暫時清單，不改動空間分析範圍。", "未スキャンの場所には一時リストを作成します。容量分析の範囲は変わりません。", "Unscanned locations use a temporary list. Your disk usage scope stays the same.")).flex_shrink_0()),
        )
    }

    fn search_modes(&self, cx: &Cx) -> Div {
        let mode = self.space.find.mode;
        let mut menu = menu_box("mode-options", 184.);
        for (i, (name, description)) in [
            (crate::tr!("一般", "通常", "Standard"), crate::tr!("用空格分隔關鍵字，可搭配 *、?、OR、NOT", "キーワードは空白で区切ります。*、?、OR、NOT も使えます", "Separate keywords with spaces. You can use *, ?, OR and NOT.")),
            (crate::tr!("模糊", "あいまい", "Fuzzy"), crate::tr!("容許少量錯字或相鄰字母顛倒，短詞仍精確比對", "軽微な誤字や隣り合う文字の入れ替えを許容します。短い語は完全一致で検索します", "Allows small typos and swapped adjacent letters. Short words must match exactly.")),
            (crate::tr!("正規表示式", "正規表現", "Regex"), crate::tr!("將整段當作檔名規則，例如 ^IMG_\\d{4}\\.jpg$", "入力全体をファイル名のパターンとして使用します。例 ^IMG_\\d{4}\\.jpg$", "Use the full query as a filename pattern, e.g. ^IMG_\\d{4}\\.jpg$")),
        ]
        .into_iter()
        .enumerate()
        {
            menu = menu.child(
                line()
                    .id(("pick-mode", i))
                    .h(px(31.))
                    .w_full()
                    .flex_shrink_0()
                    .px_2()
                    .gap_2()
                    .cursor_pointer()
                    .rounded_md()
                    .hover(|d| d.bg(rgb(HOVER)))
                    .when(mode == i as u8, |d| d.bg(rgb(MINT)))
                    .tooltip(tip(description))
                    .child(
                        line()
                            .w(px(104.))
                            .flex_shrink_0()
                            .gap_2()
                            .text_color(rgb(if mode == i as u8 { TEAL } else { INK }))
                            .child(icon(if mode == i as u8 { "\u{e73e}" } else { "" }, TEAL, 12.).w(px(12.)))
                            .child(name),
                    )
                    .child(minor(description).flex_1().min_w_0())
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.space.find.mode = i as u8;
                        this.space.find.menu = 0;
                        this.space.query.focus_handle(cx).focus(w, cx);
                        this.space_search(cx);
                    })),
            );
        }
        div().flex().flex_col().min_h_0().child(
            menu.child(
                minor(crate::tr!("例　(東京 OR 大阪) ext:mp4 -備份　　path:D:\\Travel　　size:1GB..5GB", "例　(東京 OR 大阪) ext:mp4 -バックアップ　　path:D:\\Travel　　size:1GB..5GB", "Example　(Tokyo OR Osaka) ext:mp4 -backup　　path:D:\\Travel　　size:1GB..5GB"))
                    .flex_shrink_0(),
            )
            .child(
                minor(crate::tr!("媒體　width:>=1920 height:>=1080 duration:>10m codec:H264", "メディア　width:>=1920 height:>=1080 duration:>10m codec:H264", "Media　width:>=1920 height:>=1080 duration:>10m codec:H264")).flex_shrink_0(),
            ),
        )
    }

    fn search_saved_menu(&self, saved: &[Preset], cx: &Cx) -> Div {
        let mut panel = menu_box("saved-options", 185.);
        if saved.is_empty() {
            panel = panel.child(minor(
                crate::tr!("點搜尋框旁的星號，即可收藏目前的查詢、模式、範圍與篩選條件。", "検索欄の横の星をクリックすると、検索語、モード、範囲、フィルターを保存できます。", "Click the star next to the search box to save the query, mode, scope and filters."),
            ));
        }
        for (i, preset) in saved.iter().enumerate() {
            let apply = preset.clone();
            let remove = preset.clone();
            let name = preset_name(preset);
            panel = panel.child(
                line()
                    .w_full()
                    .min_w_0()
                    .h(px(32.))
                    .flex_shrink_0()
                    .gap_2()
                    .child(
                        line()
                            .id(("pick-saved", i))
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .gap_2()
                            .px_2()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|d| d.bg(rgb(HOVER)))
                            .tooltip(tip(name.clone()))
                            .child(icon("\u{e735}", TEAL, 13.))
                            .child(div().min_w_0().truncate().child(name))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.load_saved_search(apply.clone(), w, cx)
                            })),
                    )
                    .child(
                        button(("remove-saved", i), "\u{e711}", "", false)
                            .tooltip(tip(crate::tr!("移除收藏", "保存した検索を削除", "Remove saved search")))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_search_preset(remove.clone(), cx)
                            })),
                    ),
            );
        }
        div().flex().flex_col().min_h_0().child(panel)
    }

    pub(super) fn fast_search_view(&self, width: f32, height: f32, cx: &Cx) -> Div {
        let s = &self.space;
        let f = &s.find;
        let text = s.query.read(cx).value();
        let preset = f.preset(text.clone());
        let saved = self.saved_presets();
        let starred = saved.contains(&preset);
        let can_save = (!text.trim().is_empty() || f.scope.is_some() || f.filters != [0; 7])
            && space::search_available(&text);
        let compact = width < 580.;
        let inline = width >= 936.;
        let active = labels(&f.filters);
        let title = if f.mode == 2 && compact {
            crate::tr!("正規", "正規", "Regex")
        } else {
            mode_name(f.mode)
        };
        let mut body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .gap(px(if height < 450. { 4. } else { 8. }))
            .text_color(rgb(INK))
            .text_size(px(13.));
        let search = line()
            .when(inline, |d| d.flex_1())
            .when(!inline, |d| d.w_full().flex_shrink_0())
            .min_w_0()
            .gap_2()
            .child(
                line()
                    .h(px(36.))
                    .min_w_0()
                    .flex_1()
                    .gap_2()
                    .px_2()
                    .bg(rgb(PAPER))
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(ACTIVE_LINE))
                    .child(icon("\u{e721}", TEAL, 16.))
                    .child(div().flex_1().min_w_0().child(s.query.clone()))
                    .when(!text.is_empty(), |d| {
                        d.child(
                            line()
                                .id("clear-keywords")
                                .size(px(28.))
                                .rounded_md()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|d| d.bg(rgb(SOFT)))
                                .tooltip(tip(crate::tr!("清除關鍵字", "キーワードをクリア", "Clear keywords")))
                                .child(icon("\u{e711}", MUTED, 12.))
                                .on_click(cx.listener(|this, _, w, cx| {
                                    this.space
                                        .query
                                        .update(cx, |q, cx| q.set(String::new(), cx));
                                    this.space.query.focus_handle(cx).focus(w, cx);
                                    this.space_search(cx);
                                })),
                        )
                    }),
            )
            .child(
                button("find-mode", "", title, f.menu == 4 || f.mode != 0)
                    .child(icon("\u{e70d}", MUTED, 10.))
                    .tooltip(tip(crate::tr!("搜尋模式與語法範例", "検索モードと構文の例", "Search modes and syntax examples")))
                    .on_click(cx.listener(|this, _, _, cx| this.search_menu(4, cx))),
            )
            .child(
                button(
                    "save-query",
                    if starred { "\u{e735}" } else { "\u{e734}" },
                    "",
                    starred,
                )
                .tooltip(tip(if starred {
                    crate::tr!("移除收藏", "保存した検索を削除", "Remove saved search")
                } else {
                    if can_save { crate::tr!("收藏目前的搜尋條件與範圍", "現在の検索条件と範囲を保存", "Save current search and scope") } else { crate::tr!("輸入關鍵字或選擇範圍、篩選條件後即可收藏", "キーワードを入力するか、範囲やフィルターを選択してから保存してください", "Enter keywords or choose a scope or filter to save this search") }
                }))
                .when(can_save, |d| {
                    d.on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_search_preset(preset.clone(), cx)
                    }))
                })
                .when(!can_save, |d| d.opacity(0.45)),
            );
        let scope_name = f
            .scope
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| crate::tr!("所有已掃描位置", "スキャン済みのすべての場所", "All scanned locations").into());
        let options = line()
            .when(!inline, |d| d.w_full())
            .gap_2()
            .min_w_0()
            .flex_shrink_0()
            .child(
                line()
                    .id("find-scope")
                    .min_w_0()
                    .max_w(px(if inline { (width * 0.2).min(360.) } else { (width * 0.42).max(100.) }))
                    .gap_1()
                    .h(px(32.))
                    .rounded_md()
                    .border_1()
                    .px_2()
                    .cursor_pointer()
                    .border_color(rgb(if f.menu == 1 { ACTIVE_LINE } else { CONTROL }))
                    .when(f.menu == 1, |d| d.bg(rgb(MINT)))
                    .hover(|d| d.bg(rgb(HOVER)))
                    .tooltip(tip(crate::tf!("搜尋範圍　{scope_name}", "検索範囲　{scope_name}", "Search scope　{scope_name}")))
                    .child(icon("\u{e8b7}", TEAL, 14.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_ellipsis_start()
                            .child(scope_name),
                    )
                    .child(icon("\u{e70d}", MUTED, 10.))
                    .on_click(cx.listener(|this, _, _, cx| this.search_menu(1, cx))),
            )
            .child(
                button(
                    "find-filters",
                    "\u{e71c}",
                    if active.is_empty() {
                        crate::tr!("篩選", "絞り込み", "Filters").into()
                    } else {
                        crate::tf!("篩選  {}", "絞り込み  {}", "Filters  {}", active.len())
                    },
                    f.menu == 2 || !active.is_empty(),
                )
                .on_click(cx.listener(|this, _, _, cx| this.search_menu(2, cx))),
            )
            .child(
                button(
                    "find-saved",
                    "\u{e728}",
                    if compact { crate::tr!("收藏", "保存済み", "Saved") } else { crate::tr!("搜尋收藏", "保存した検索", "Saved searches") },
                    f.menu == 3,
                )
                .on_click(cx.listener(|this, _, _, cx| this.search_menu(3, cx))),
            )
            .when(!inline, |d| d.child(div().flex_1().min_w_0()))
            .when(s.searching, |d| {
                d.child(
                    button(
                        "find-cancel",
                        "\u{e71a}",
                        if compact || inline { "" } else { crate::tr!("停止", "停止", "Stop") },
                        false,
                    )
                    .tooltip(tip(crate::tr!("停止目前搜尋", "現在の検索を停止", "Stop this search")))
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_search(cx))),
                )
            })
            .when(!s.searching, |d| {
                d.child(
                    button("find-refresh", "\u{e72c}", "", false)
                        .tooltip(tip(if f.use_temp {
                            crate::tr!("重新讀取這個位置　F5", "この場所を再読み込み　F5", "Reload this location　F5")
                        } else {
                            crate::tr!("重新掃描已設定的位置　F5", "設定済みの場所を再スキャン　F5", "Rescan configured locations　F5")
                        }))
                        .on_click(cx.listener(|this, _, _, cx| this.refresh_search(cx))),
                )
            });
        // Keep the search field and its scope together, moving the entire options
        // group to a second line before squeezing the editable field.
        body = if inline {
            body.child(
                line().w_full().min_w_0().flex_shrink_0().gap_2().child(search).child(options),
            )
        } else {
            body.child(search).child(options)
        };
        if !active.is_empty() {
            let mut badges = line()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .gap_1()
                .id("filter-tags")
                .h(px(32.))
                .overflow_x_scroll();
            badges = badges.child(button("reset-filters", "", crate::tr!("清除篩選", "絞り込みを解除", "Clear filters"), false).on_click(
                cx.listener(|this, _, _, cx| {
                    this.space.find.filters = [0; 7];
                    this.space_search(cx);
                }),
            ));
            for (i, label) in active {
                badges = badges.child(button(("filter-tag", i), "\u{e711}", label, true).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.space.find.filters[i] = 0;
                        this.space_search(cx);
                    }),
                ));
            }
            body = body.child(badges);
        }
        body = match f.menu {
            1 => body.child(self.scope_options(width, cx)),
            2 => body.child(
                self.search_filters(width, cx)
                    .h(px((height - 235.).clamp(110., 230.))),
            ),
            3 => body.child(self.search_saved_menu(&saved, cx)),
            4 => body.child(self.search_modes(cx)),
            _ => body,
        };
        let source = f.source();
        let issue = source.and_then(|q| q.failure.as_ref()).or(f.error.as_ref());
        if let Some(message) = issue {
            let problem = if source.is_some_and(|q| q.failure.is_some()) {
                crate::tr!("無法讀取搜尋位置", "検索場所を読み取れません", "Can’t read the search location")
            } else {
                crate::tr!("無法套用搜尋條件", "検索条件を適用できません", "Can’t apply search filters")
            };
            return body.child(hint_box(problem, message.clone()).child(
                button("retry-query", "", crate::tr!("重新搜尋", "再検索", "Search again"), false).on_click(cx.listener(
                    |this, _, _, cx| {
                        if this
                            .space
                            .find
                            .source()
                            .is_some_and(|q| q.failure.is_some())
                        {
                            if this.space.find.use_temp {
                                this.space.find.temporary = None;
                            } else {
                                this.space.find.main = None;
                            }
                        }
                        this.space_search(cx);
                    },
                )),
            ));
        }
        if let Some(src) = source.filter(|src| src.table.is_none()) {
            let count = src.life.status.lock().map(|v| v.1).unwrap_or(0);
            return body.child(hint_box(
                if f.use_temp {
                    crate::tr!("正在讀取所選位置", "選択した場所を読み込み中", "Reading selected location")
                } else {
                    crate::tr!("正在準備搜尋", "検索を準備中", "Preparing search")
                },
                if count > 0 {
                    crate::tf!("已讀取 {count} 項", "{count} 件を読み込みました", "{count} items read")
                } else {
                    crate::tr!("正在建立檔案清單，仍可輸入關鍵字。", "ファイル一覧を作成中です。キーワードは入力できます。", "Building the file list. You can still enter keywords.").into()
                },
            ));
        }
        if source.is_none() {
            if s.index_active() {
                return body.child(hint_box(crate::tr!("正在載入檔案清單", "ファイル一覧を読み込み中", "Loading file list"), crate::tr!("完成後會自動套用目前條件。", "読み込み後、現在の条件を自動的に適用します。", "Your current filters will be applied automatically.")));
            }
            return body.child(
                hint_box(
                    crate::tr!("先選擇搜尋位置", "検索場所を選択してください", "Choose a search location"),
                    crate::tr!("直接搜尋資料夾，或到空間分析建立可重複使用的索引。", "フォルダーを直接検索するか、容量分析で再利用できるインデックスを作成してください。", "Search a folder directly or build a reusable index in Disk usage."),
                )
                .child(
                    line()
                        .gap_2()
                        .child(
                            button("empty-find-folder", "\u{e8b7}", crate::tr!("選擇資料夾", "フォルダーを選択", "Choose folder"), true).on_click(
                                cx.listener(|this, _, _, cx| this.pick_search_folder(cx)),
                            ),
                        )
                        .child(
                            button("empty-find-index", "", crate::tr!("前往空間分析", "容量分析を開く", "Open Disk usage"), false).on_click(
                                cx.listener(|this, _, w, cx| {
                                    this.space_page(SpacePage::Home, w, cx)
                                }),
                            ),
                        ),
                ),
            );
        }
        let summary = if s.searching {
            if f.media {
                crate::tf!("正在篩選媒體屬性　已檢查 {} 項", "メディアの属性で絞り込み中　{} 件を確認済み", "Filtering media properties　{} items checked",
                    f.progress.load(Ordering::Relaxed)
                )
            } else {
                crate::tr!("搜尋中…", "検索中…", "Searching…").to_owned()
            }
        } else {
            crate::tf!("{} 項　　{}　　{} ms", "{} 件　　{}　　{} ms", "{} items　　{}　　{} ms",
                s.matches.len(),
                format_bytes(f.bytes),
                f.elapsed
            )
        };
        let mut info = line()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .h(px(24.))
            .gap_2()
            .child(
                minor(summary)
                    .flex_shrink_0()
                    .text_color(rgb(INK))
                    .font_weight(FontWeight::SEMIBOLD),
            );
        let src = source.unwrap();
        if let Some(note) = src.warning.as_ref() {
            info = info.child(div().flex_1().min_w_0()).child(icon("\u{e7ba}", GOLD, 14.)).child(
                div()
                    .id("source-warning")
                    .truncate()
                    .text_size(px(12.))
                    .text_color(rgb(SECONDARY))
                    .tooltip(tip(note.clone()))
                    .child(note.clone()),
            );
        } else {
            let label = if src.pending {
                crate::tr!("建立快速索引中", "高速インデックスを作成中", "Building quick index")
            } else if f.use_temp {
                crate::tr!("暫時範圍 · 即時更新", "一時範囲 · リアルタイム更新", "Temporary scope · Live")
            } else {
                crate::tr!("已掃描位置 · 即時更新", "スキャン済み · リアルタイム更新", "Scanned locations · Live")
            };
            info = info
                .child(div().flex_1().min_w_0())
                .child(minor(label).text_color(rgb(MUTED)));
        }
        body = body.child(info);
        if !s.matches.is_empty() {
            return body.child(self.search_results(width, cx));
        }
        if s.searching {
            return body.child(div().flex_1());
        }
        body.child(
            hint_box(
                crate::tr!("找不到符合條件的項目", "一致する項目がありません", "No matches found"),
                crate::tr!("試著縮短關鍵字、放寬篩選條件或切換搜尋位置。", "キーワードを短くするか、条件を緩めるか、検索場所を変更してください。", "Try shorter keywords, fewer filters or another location."),
            )
            .child(
                button("reset-query", "", crate::tr!("清除條件並保留位置", "場所を変えずに条件をクリア", "Clear filters and keep location"), false).on_click(cx.listener(
                    |this, _, w, cx| {
                        let preset = Preset {
                            scope: this.space.find.scope.clone(),
                            ..Default::default()
                        };
                        this.load_saved_search(preset, w, cx);
                    },
                )),
            ),
        )
    }

    fn search_menu(&mut self, menu: u8, cx: &mut Cx) {
        self.space.find.menu = if self.space.find.menu == menu {
            0
        } else {
            menu
        };
        if self.space.find.menu == 1 && self.space.drives.is_empty() {
            self.space_drives(cx);
        }
        cx.notify();
    }
}
