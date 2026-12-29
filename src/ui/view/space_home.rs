use super::super::space_app::{List, Page};
use super::*;
use crate::space;

fn fraction(value: u64, total: u64) -> f32 {
    if total == 0 {
        0.
    } else {
        (value as f64 / total as f64).min(1.) as f32
    }
}

fn share(value: u64, total: u64) -> String {
    let percent = fraction(value, total) * 100.;
    if total == 0 {
        "—".to_owned()
    } else if value != 0 && percent < 0.1 {
        "<0.1%".to_owned()
    } else {
        format!("{percent:.1}%")
    }
}

fn amount(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + 6);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn meter(value: u64, total: u64, color: u32, height: f32) -> Div {
    div()
        .w_full()
        .h(px(height))
        .flex_shrink_0()
        .rounded_full()
        .bg(rgb(BORDER))
        .child(
            div()
                .h_full()
                .w(relative(fraction(value, total)))
                .rounded_full()
                .bg(rgb(color)),
        )
}

fn heading(text: impl Into<SharedString>) -> Div {
    div()
        .text_color(rgb(INK))
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(14.))
        .truncate()
        .child(text.into())
}

fn home_action(
    id: &'static str,
    glyph: &'static str,
    label: &'static str,
    enabled: bool,
) -> Stateful<Div> {
    let color = if enabled { TEAL } else { DIM };
    line()
        .id(id)
        .h(px(32.))
        .px_2()
        .gap_2()
        .flex_shrink_0()
        .rounded_md()
        .text_color(rgb(color))
        .text_size(px(13.))
        .when(enabled, |d| d.cursor_pointer().hover(|d| d.bg(rgb(MINT))))
        .child(icon(glyph, color, 13.))
        .child(label)
}

// Keep category keys stable for indexing, colors and search queries.
pub(super) fn category_label(key: &'static str) -> &'static str {
    match key {
        "圖片" => crate::tr!("圖片", "画像", "Images"),
        "影片" => crate::tr!("影片", "動画", "Videos"),
        "文件" => crate::tr!("文件", "文書", "Documents"),
        "音樂" => crate::tr!("音樂", "音楽", "Music"),
        "壓縮檔" => crate::tr!("壓縮檔", "圧縮ファイル", "Archives"),
        "程式與開發" => crate::tr!("程式與開發", "プログラム・開発", "Apps and code"),
        "磁碟映像" => crate::tr!("磁碟映像", "ディスクイメージ", "Disk images"),
        "其他" => crate::tr!("其他", "その他", "Other"),
        "音訊" => crate::tr!("音訊", "音声", "Audio"),
        "試算表" => crate::tr!("試算表", "表計算", "Spreadsheets"),
        "簡報" => crate::tr!("簡報", "プレゼン資料", "Presentations"),
        "執行檔與安裝包" => crate::tr!("執行檔與安裝包", "実行ファイル・インストーラー", "Executables and installers"),
        "設計與 3D" => crate::tr!("設計與 3D", "デザイン・3D", "Design and 3D"),
        "字型" => crate::tr!("字型", "フォント", "Fonts"),
        "其他檔案" => crate::tr!("其他檔案", "その他のファイル", "Other files"),
        _ => key,
    }
}

fn category_color(kind: &str) -> u32 {
    match kind {
        "圖片" => 0x9b60c4,
        "影片" => 0xcc6e96,
        "音樂" => 0x6675cf,
        "壓縮檔" => 0xb68648,
        "文件" => 0x3a7dcc,
        "程式與開發" => TEAL,
        "磁碟映像" => 0x517487,
        _ => 0x8292a8,
    }
}

impl Browser {
    fn overview_results(&self, width: f32, cx: &Cx) -> Div {
        let s = &self.space;
        let data = &s.data;
        let total = data.grand.bytes;
        let side_by_side = width >= 705.;
        let mut folders = div()
            .flex()
            .flex_col()
            .min_w_0()
            .gap(px(2.))
            .when(side_by_side, |d| d.flex_1())
            .when(!side_by_side, |d| d.w_full().flex_shrink_0())
            .child(
                line()
                    .h(px(36.))
                    .w_full()
                    .gap_2()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(heading(crate::tr!("占用最多的資料夾", "使用量の多いフォルダー", "Largest folders")))
                    .child(div().flex_1())
                    .child(
                        home_action("space-all-folders", "\u{e8b7}", crate::tr!("瀏覽全部", "すべて参照", "Browse all"), true).on_click(
                            cx.listener(|this, _, w, cx| {
                                this.space_page(Page::Tree, w, cx);
                                this.space.enter_folder(None);
                            }),
                        ),
                    ),
            );
        if s.top_folders.is_empty() {
            folders = folders.child(minor(crate::tr!("掃描範圍內沒有子資料夾。", "スキャン範囲にサブフォルダーがありません。", "No subfolders in the scan scope.")).py_3());
        }
        // The ranking is cached with the catalogue; never walk the full tree in render().
        for &id in &s.top_folders {
            let Some(row) = data.rows.get(id) else {
                continue;
            };
            let t = data.totals[id];
            let path = row.path.display().to_string();
            let hint = crate::tf!("{path}\n{} 個檔案，磁碟占用 {}（{}）", "{path}\n{} ファイル、ディスク上のサイズ {}（{}）", "{path}\n{} files, {} on disk ({})",
                amount(t.files),
                format_bytes(t.bytes),
                share(t.bytes, total)
            );
            folders = folders.child(
                div()
                    .id(("space-top-folder", id))
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .h(px(44.))
                    .flex_shrink_0()
                    .justify_center()
                    .gap(px(5.))
                    .rounded_md()
                    .px(px(6.))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(HOVER)))
                    .tooltip(tip(hint))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.space_page(Page::Tree, w, cx);
                        this.space.enter_folder(Some(id));
                    }))
                    .child(
                        line()
                            .w_full()
                            .min_w_0()
                            .gap_2()
                            .child(icon("\u{e8b7}", GOLD, 15.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_ellipsis_start()
                                    .child(path),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format_bytes(t.bytes)),
                            ),
                    )
                    .child(
                        line()
                            .w_full()
                            .pl(px(23.))
                            .child(meter(t.bytes, total, TEAL, 4.)),
                    ),
            );
        }
        let mut ranked: Vec<_> = data.types.iter().map(|(&kind, &t)| (kind, t)).collect();
        ranked.sort_by_key(|(_, t)| std::cmp::Reverse((t.bytes, t.files)));
        let mut kinds = div()
            .flex()
            .flex_col()
            .min_w_0()
            .gap(px(2.))
            .when(side_by_side, |d| d.flex_1())
            .when(!side_by_side, |d| d.w_full().flex_shrink_0())
            .child(
                line()
                    .h(px(36.))
                    .w_full()
                    .gap_2()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(heading(crate::tr!("檔案類型", "ファイルの種類", "File types")))
                    .child(div().flex_1())
                    .child(
                        home_action(
                            "space-all-types",
                            "\u{e8a5}",
                            crate::tr!("查看全部", "すべて表示", "View all"),
                            !ranked.is_empty(),
                        )
                        .when(!ranked.is_empty(), |d| {
                            d.on_click(cx.listener(|this, _, w, cx| {
                                this.space_page(Page::Types, w, cx);
                            }))
                        }),
                    ),
            );
        if ranked.is_empty() {
            kinds = kinds.child(minor(crate::tr!("掃描範圍內沒有檔案。", "スキャン範囲にファイルがありません。", "No files in the scan scope.")).py_3());
        }
        for (i, (kind, t)) in ranked.into_iter().take(5).enumerate() {
            let color = category_color(kind);
            let kind_name = category_label(kind);
            let hint = crate::tf!("查看「{kind_name}」副檔名分布\n{} 個檔案，占用 {}", "「{kind_name}」の拡張子別内訳を表示\n{} ファイル、使用量 {}", "View extensions for {kind_name}\n{} files using {}",
                amount(t.files),
                format_bytes(t.bytes)
            );
            kinds = kinds.child(
                div()
                    .id(("space-top-kind", i))
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .h(px(44.))
                    .flex_shrink_0()
                    .justify_center()
                    .gap(px(5.))
                    .rounded_md()
                    .px(px(6.))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(HOVER)))
                    .tooltip(tip(hint))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.space_page(Page::Types, w, cx);
                        this.space.kinds = Some(kind);
                        this.space.reset_scroll();
                    }))
                    .child(
                        line()
                            .w_full()
                            .min_w_0()
                            .gap_2()
                            .child(
                                div()
                                    .size(px(10.))
                                    .rounded_sm()
                                    .flex_shrink_0()
                                    .bg(rgb(color)),
                            )
                            .child(div().flex_1().min_w_0().truncate().child(kind_name))
                            .child(minor(share(t.bytes, total)).flex_shrink_0())
                            .child(
                                div()
                                    .w(px(82.))
                                    .text_right()
                                    .flex_shrink_0()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format_bytes(t.bytes)),
                            ),
                    )
                    .child(
                        line()
                            .w_full()
                            .pl(px(18.))
                            .child(meter(t.bytes, total, color, 4.)),
                    ),
            );
        }
        let distribution = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_shrink_0()
            .when(side_by_side, |d| d.flex_row().gap(px(24.)))
            .when(!side_by_side, |d| d.flex_col().gap(px(16.)))
            .child(folders)
            .child(kinds);
        let (history, color) = if let Some(changes) = &s.changes {
            // Controls can be edited after a comparison. Only attribute the net
            // change to the completed comparison, never to a pending date range.
            match changes.net.cmp(&0) {
                std::cmp::Ordering::Greater => (
                    crate::tf!("上次比較淨增加 {}", "前回の比較では {} 増加", "Last comparison · {} increase",
                        format_bytes(changes.net.unsigned_abs())
                    ),
                    RED,
                ),
                std::cmp::Ordering::Less => (
                    crate::tf!("上次比較淨減少 {}", "前回の比較では {} 減少", "Last comparison · {} decrease",
                        format_bytes(changes.net.unsigned_abs())
                    ),
                    TEAL,
                ),
                std::cmp::Ordering::Equal => (crate::tr!("上次比較的總占用量沒有變化", "前回の比較では総使用量に変化なし", "No change in total usage in the last comparison").to_owned(), MUTED),
            }
        } else if s.snapshots.is_empty() {
            (crate::tr!("建立快照，日後就能比較空間變化", "スナップショットを作成すると、後で使用量の変化を比較できます", "Create a snapshot to compare disk usage over time").to_owned(), MUTED)
        } else {
            (
                crate::tf!("已保存 {} 筆快照，可比較不同時間的占用量", "保存済みのスナップショット {} 件で使用量の変化を比較できます", "{} snapshots saved. Compare usage over time.",
                    amount(s.snapshots.len() as u64)
                ),
                MUTED,
            )
        };
        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap(px(16.))
            .child(distribution)
            .child(
                line()
                    .id("overview-history")
                    .w_full()
                    .min_w_0()
                    .h(px(44.))
                    .px(px(10.))
                    .gap_2()
                    .rounded_md()
                    .bg(rgb(SOFT))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(HOVER)))
                    .on_click(cx.listener(|this, _, w, cx| this.space_page(Page::History, w, cx)))
                    .child(icon("\u{e9d2}", TEAL, 16.))
                    .child(heading(crate::tr!("容量歷史", "使用量の履歴", "Usage history")))
                    .child(minor(history).flex_1().min_w_0().text_color(rgb(color)))
                    .child(icon("\u{e76c}", MUTED, 11.)),
            )
    }

    pub(super) fn space_home(&self, width: f32, cx: &Cx) -> Div {
        let s = &self.space;
        let indexed = !s.data.rows.is_empty();
        let edit = !s.busy() && s.confirm.is_none();
        let roots = &s.cfg.roots;
        let show_range = !indexed || s.scope_expanded;
        let compact = width < 565.;
        let mut body = div()
            .id("space-overview-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_y_scroll()
            .gap(px(12.))
            .py(px(4.))
            .text_size(px(13.))
            .text_color(rgb(INK));
        if indexed {
            let stats = s.data.grand;
            let summary = line()
                .w_full()
                .min_w_0()
                .gap_2()
                .flex_shrink_0()
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(heading(crate::tf!("磁碟占用 {}", "ディスク使用量 {}", "{} on disk", format_bytes(stats.bytes)))
                            .text_size(px(16.)))
                        .child(minor(crate::tf!("{} 個檔案　{} 個資料夾", "{} ファイル　{} フォルダー", "{} files　{} folders",
                            amount(stats.files),
                            amount(stats.dirs)
                        ))),
                )
                .child(
                    home_action(
                        "overview-scope",
                        if show_range { "\u{e70e}" } else { "\u{e70d}" },
                        if show_range { crate::tr!("收起範圍", "範囲を閉じる", "Hide scope") } else { crate::tr!("掃描範圍", "スキャン範囲", "Scan scope") },
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.space.scope_expanded = !this.space.scope_expanded;
                        cx.notify();
                    })),
                );
            body = body.child(summary);
        } else {
            let guide = if s.loading() {
                crate::tr!("正在載入上次結果，仍可調整下次掃描的位置。", "前回の結果を読み込んでいます。次のスキャン場所は変更できます。", "Loading previous results. You can still change the next scan locations.")
            } else if s.index_active() {
                crate::tr!("正在分析所選位置，完成後會在這裡顯示結果。", "選択した場所を分析しています。完了するとここに結果が表示されます。", "Analyzing selected locations. Results will appear here when ready.")
            } else if roots.is_empty() {
                crate::tr!("勾選磁碟或加入資料夾。按「開始掃描」後才會建立索引。", "ドライブを選択するか、フォルダーを追加してください。「スキャン開始」を押すとインデックスが作成されます。", "Select drives or add folders, then choose Start scan to build the index.")
            } else {
                crate::tr!("可加入多個位置。掃描包含所選位置和子資料夾。", "複数の場所を追加できます。選択した場所とサブフォルダーをスキャンします。", "Add one or more locations. The scan includes their subfolders.")
            };
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .gap_1()
                    .child(heading(if s.loading() {
                        crate::tr!("正在載入上次結果", "前回の結果を読み込み中", "Loading previous results")
                    } else if s.index_active() {
                        crate::tr!("正在掃描", "スキャン中", "Scanning")
                    } else {
                        crate::tr!("選擇掃描位置", "スキャンする場所を選択", "Choose scan locations")
                    }).text_size(px(16.)))
                    .child(minor(guide)),
            );
        }
        if !show_range {
            // Keep low-space warnings visible when the scan picker is collapsed.
            for (i, (_, path, free, total)) in s.drives.iter().enumerate() {
                if *total == 0 || u128::from(*free) * 10 >= u128::from(*total) {
                    continue;
                }
                let text = crate::tf!("{} 僅剩 {} 可用空間（{}）", "{} の空き容量は残り {}（{}）です", "{} has only {} free ({})",
                    path.display(),
                    format_bytes(*free),
                    share(*free, *total)
                );
                body = body.child(
                    line()
                        .id(("overview-low-drive", i))
                        .w_full()
                        .min_w_0()
                        .flex_shrink_0()
                        .gap_2()
                        .text_color(rgb(RED))
                        .cursor_pointer()
                        .tooltip(tip(crate::tr!("展開掃描範圍以查看磁碟容量", "スキャン範囲を展開してドライブの容量を表示", "Expand the scan scope to see drive capacity")))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.space.scope_expanded = true;
                            cx.notify();
                        }))
                        .child(icon("\u{e7ba}", RED, 14.))
                        .child(div().flex_1().min_w_0().truncate().child(text)),
                );
            }
            body = body.child(self.overview_results(width, cx));
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .overflow_hidden()
                .child(body);
        }
        let current = self.tab().path.clone();
        let chosen = roots.contains(&current);
        let physical = self.tab().archive.is_none() && current.is_absolute();
        let can_add = edit && physical && !chosen;
        let current_tip = if physical {
            current.display().to_string()
        } else {
            crate::tr!("請先在檔案欄開啟實際資料夾", "先にファイルペインで実際のフォルダーを開いてください", "Open a filesystem folder in the file pane first").to_owned()
        };
        let current_button = home_action(
            "space-current",
            "\u{e8b7}",
            if chosen {
                crate::tr!("目前資料夾已加入", "現在のフォルダーは追加済み", "Current folder added")
            } else {
                crate::tr!("加入目前資料夾", "現在のフォルダーを追加", "Add current folder")
            },
            can_add,
        )
        .tooltip(tip(current_tip))
        .when(can_add, |d| {
            d.on_click(cx.listener(move |this, _, _, cx| {
                if !this.space.cfg.roots.contains(&current) {
                    this.space.toggle_path(List::Roots, current.clone());
                    cx.notify();
                }
            }))
        });
        let pick = home_action("space-pick-root", "\u{e710}", crate::tr!("選擇資料夾", "フォルダーを選択", "Choose folder"), edit).when(edit, |d| {
            d.on_click(cx.listener(|this, _, _, cx| this.space_pick(List::Roots, cx)))
        });

        body = body.child(
            line()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .gap_2()
                .child(heading(crate::tr!("本機磁碟", "ローカルドライブ", "Local drives")))
                .when(indexed && !compact, |d| {
                    d.child(minor(crate::tr!("點選磁碟即可加入或移出下次掃描範圍", "ドライブをクリックして次のスキャン対象に追加または除外します", "Click a drive to include or exclude it from the next scan")))
                })
                .child(div().flex_1())
                .child(
                    home_action("space-drive-refresh", "\u{e72c}", crate::tr!("重新整理", "更新", "Refresh"), true)
                        .tooltip(tip(crate::tr!("重新取得可用容量", "空き容量を更新", "Refresh free space")))
                        .on_click(cx.listener(|this, _, _, cx| this.space_drives(cx))),
                ),
        );
        if s.drives.is_empty() {
            body = body.child(
                minor(crate::tr!("目前沒有磁碟容量資訊，仍可在下方加入資料夾。", "ドライブの容量を取得できません。下からフォルダーを追加できます。", "Drive capacity is unavailable. You can still add folders below."))
                    .flex_shrink_0()
                    .py_2(),
            );
        }
        // A single list keeps capacity and free space comparable across drives.
        // For narrow panes the usage bar goes below the label, still in one hit area.
        let mut disks = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .flex_shrink_0();
        for (i, (label, path, free, total)) in s.drives.iter().enumerate() {
            let selected = roots.contains(path);
            let used = total.saturating_sub(*free);
            let low = *total != 0 && u128::from(*free) * 10 < u128::from(*total);
            let color = if low { RED } else { TEAL };
            let path = path.clone();
            let root = path.display().to_string();
            let name = if label.contains(root.trim_end_matches('\\')) {
                label.clone()
            } else {
                format!("{root}  {label}")
            };
            let instruction = if !edit {
                crate::tr!("目前無法變更掃描範圍", "現在はスキャン範囲を変更できません", "Scan scope can’t be changed right now")
            } else if selected {
                crate::tr!("移出掃描範圍", "スキャン範囲から除外", "Remove from scan")
            } else {
                crate::tr!("加入掃描範圍", "スキャン範囲に追加", "Add to scan")
            };
            let capacity = if *total == 0 {
                crate::tr!("無法取得容量", "容量を取得できません", "Capacity unavailable").to_owned()
            } else {
                crate::tf!("可用 {} / {}", "空き {} / {}", "{} free of {}", format_bytes(*free), format_bytes(*total))
            };
            let hint = format!("{instruction}\n{name}\n{capacity}");
            let check = line()
                .size(px(16.))
                .justify_center()
                .flex_shrink_0()
                .rounded_sm()
                .border_1()
                .border_color(rgb(if selected { TEAL } else { DIM }))
                .when(selected, |d| {
                    d.bg(rgb(TEAL)).child(icon("\u{e73e}", PAPER, 11.))
                });
            let name = line()
                .min_w_0()
                .flex_1()
                .gap_2()
                .child(check)
                .child(icon("\u{eda2}", if selected { TEAL } else { SECONDARY }, 16.))
                .child(div().min_w_0().flex_1().truncate().child(name));
            let usage = line()
                .min_w_0()
                .gap_2()
                .when(compact, |d| d.w_full().pl(px(24.)))
                .when(!compact, |d| d.w(px((width * 0.34).min(480.))).flex_shrink_0())
                .child(div().min_w_0().flex_1().child(meter(used, *total, color, 6.)))
                .child(
                    minor(crate::tf!("已用 {}", "使用済み {}", "{} used", share(used, *total)))
                        .w(px(84.))
                        .text_right()
                        .flex_shrink_0()
                        .text_color(rgb(if low { RED } else { SECONDARY })),
                );
            let space = line()
                .justify_end()
                .min_w_0()
                .gap_1()
                .when(!compact, |d| d.w(px(188.)).flex_shrink_0())
                .when(compact, |d| d.max_w(relative(0.6)))
                .when(low, |d| d.child(icon("\u{e7ba}", RED, 13.)))
                .child(minor(capacity).text_color(rgb(if low { RED } else { SECONDARY })));
            let row = div()
                .id(("space-drive", i))
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .px(px(12.))
                .py(px(8.))
                .border_b_1()
                .border_color(rgb(BORDER))
                .tooltip(tip(hint))
                .when(selected, |d| d.bg(rgb(MINT)).text_color(rgb(TEAL)))
                .when(edit, |d| {
                    d.cursor_pointer()
                        .hover(|d| d.bg(rgb(HOVER)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.space.toggle_path(List::Roots, path.clone());
                            cx.notify();
                        }))
                });
            disks = disks.child(if compact {
                row.flex()
                    .flex_col()
                    .gap_1()
                    .child(line().w_full().min_w_0().gap_2().child(name).child(space))
                    .child(usage)
            } else {
                row.flex()
                    .flex_row()
                    .items_center()
                    .gap_3()
                    .h(px(44.))
                    .child(name)
                    .child(usage)
                    .child(space)
            });
        }
        if !s.drives.is_empty() {
            body = body.child(disks);
        }
        let scope_title = if indexed {
            crate::tr!("下次掃描範圍", "次回のスキャン範囲", "Next scan")
        } else {
            crate::tr!("已選位置", "選択した場所", "Selected locations")
        };
        let actions = line()
            .flex_wrap()
            .gap(px(4.))
            .flex_shrink_0()
            .child(current_button)
            .child(pick);
        let mut scope = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap(px(4.))
            .py(px(8.));
        let header = line()
            .w_full()
            .gap(px(5.))
            .flex_shrink_0()
            .child(heading(crate::tf!("{scope_title}（{}）", "{scope_title}（{}）", "{scope_title} ({})", roots.len())))
            .child(div().flex_1());
        scope = if compact {
            scope.child(header).child(actions)
        } else {
            scope.child(header.child(actions))
        };
        for (i, path) in roots.iter().enumerate() {
            let path = path.clone();
            let full = path.display().to_string();
            let drive = s.drives.iter().any(|(_, root, _, _)| root == &path);
            let remove = line()
                .id(("space-unselect", i))
                .h(px(24.))
                .px_2()
                .rounded_md()
                .flex_shrink_0()
                .gap(px(5.))
                .text_size(px(12.))
                .text_color(rgb(if edit { MUTED } else { DIM }))
                .tooltip(tip(crate::tf!("從掃描範圍移除 {full}，檔案會保留", "スキャン範囲から {full} を除外します。ファイルは残ります", "Remove {full} from the scan and keep its files")))
                .when(edit, |d| {
                    d.cursor_pointer()
                        .hover(|d| d.bg(rgb(HOVER)).text_color(rgb(RED)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.space.cfg.roots.contains(&path) {
                                this.space.toggle_path(List::Roots, path.clone());
                                cx.notify();
                            }
                        }))
                })
                .child(icon("\u{e711}", if edit { MUTED } else { DIM }, 10.))
                .child(crate::tr!("移出範圍", "範囲から除外", "Remove from scope"));
            scope = scope.child(
                line()
                    .w_full()
                    .gap_2()
                    .flex_shrink_0()
                    .h(px(32.))
                    .px_2()
                    .bg(rgb(SUBTLE))
                    .child(if drive { icon("\u{eda2}", SECONDARY, 14.) } else { icon("\u{e8b7}", GOLD, 14.) })
                    .child(
                        div()
                            .id(("space-root-label", i))
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .tooltip(tip(full.clone()))
                            .child(full),
                    )
                    .child(remove),
            );
        }
        if indexed {
            scope = scope.child(
                minor(if roots.is_empty() {
                    crate::tr!("請選擇下次要掃描的磁碟或資料夾。", "次にスキャンするドライブまたはフォルダーを選択してください。", "Choose drives or folders for the next scan.")
                } else {
                    crate::tr!("按「重新掃描」套用所選位置。在掃描完成前，仍顯示上次結果。", "「再スキャン」で選択した場所を適用します。完了までは前回の結果を表示します。", "Choose Rescan to apply the selected locations. Previous results stay visible until the scan finishes.")
                })
                .pt_1()
                .pl_1(),
            );
        }
        body = body.child(scope);
        if indexed {
            body = body.child(self.overview_results(width, cx));
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .child(body)
    }

    pub(super) fn space_types(&self, width: f32, cx: &Cx) -> Div {
        let s = &self.space;
        let data = &s.data;
        let total = data.grand.bytes;
        let mut page = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .p(px(if width < 730. { 12. } else { 18. }))
            .gap(px(10.))
            .text_color(rgb(INK))
            .text_size(px(13.));
        if data.types.is_empty() {
            let empty = data.rows.is_empty();
            let message = if empty && s.saved_index {
                crate::tr!("可在背景工作查看載入進度，或前往總覽重新掃描。", "バックグラウンドタスクで進行状況を確認するか、概要から再スキャンしてください。", "Check progress in Background tasks or rescan from Overview.")
            } else if empty {
                crate::tr!("請先在總覽選擇磁碟或資料夾，再按「掃描」。", "概要でドライブまたはフォルダーを選び、「スキャン開始」を押してください。", "Select a drive or folder in Overview, then choose Start scan.")
            } else {
                crate::tr!("掃描範圍內沒有可分類的檔案，請調整範圍再重新掃描。", "分類できるファイルがありません。範囲を変更して再スキャンしてください。", "No files to categorize. Adjust the scope and rescan.")
            };
            return page
                .items_center()
                .justify_center()
                .child(icon("\u{e8a5}", DIM, 27.))
                .child(heading(if empty && s.saved_index {
                    crate::tr!("上次結果尚未載入", "前回の結果は未読み込みです", "Previous results haven’t loaded")
                } else if empty {
                    crate::tr!("尚未掃描", "未スキャン", "No scan yet")
                } else {
                    crate::tr!("沒有檔案可供分析", "分析するファイルがありません", "No files to analyze")
                }))
                .child(minor(message))
                .child(
                    home_action("space-types-home", "\u{e72b}", crate::tr!("返回空間總覽", "概要に戻る", "Back to overview"), true)
                        .on_click(cx.listener(|this, _, w, cx| this.space_page(Page::Home, w, cx))),
                );
        }

        let mut kinds: Vec<(&'static str, space::Totals)> = data
            .types
            .iter()
            .map(|(&kind, &totals)| (kind, totals))
            .collect();
        kinds.sort_by_key(|(_, t)| std::cmp::Reverse((t.bytes, t.files)));
        let active = s
            .kinds
            .filter(|&k| data.types.contains_key(k))
            .unwrap_or(kinds[0].0);
        let selected = data.types[active];
        let active_color = category_color(active);
        let active_name = category_label(active);
        let mut chart = line()
            .w_full()
            .h(px(12.))
            .rounded_md()
            .overflow_hidden()
            .bg(rgb(BORDER))
            .flex_shrink_0();
        let mut categories = div()
            .id("space-type-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .min_w_0()
            .gap(px(3.))
            .p(px(4.));
        for (i, (kind, t)) in kinds.into_iter().enumerate() {
            let color = category_color(kind);
            let kind_name = category_label(kind);
            let chosen = active == kind;
            let hint = crate::tf!("{kind_name}　{} 個檔案　占用 {}（{}）", "{kind_name}　{} ファイル　使用量 {}（{}）", "{kind_name}　{} files　{} on disk ({})",
                amount(t.files),
                format_bytes(t.bytes),
                share(t.bytes, total)
            );
            if t.bytes != 0 {
                chart = chart.child(
                    div()
                        .id(("space-type-segment", i))
                        .h_full()
                        .w(relative(fraction(t.bytes, total)))
                        .flex_shrink_0()
                        .bg(rgb(color))
                        .cursor_pointer()
                        .tooltip(tip(hint.clone()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.space.kinds = Some(kind);
                            this.space.reset_scroll();
                            cx.notify();
                        })),
                );
            }
            categories = categories.child(
                div()
                    .id(("space-kind", i))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .py(px(8.))
                    .px(px(9.))
                    .rounded_md()
                    .flex_shrink_0()
                    .min_w_0()
                    .cursor_pointer()
                    .tooltip(tip(hint))
                    .when(chosen, |d| d.bg(rgb(MINT)))
                    .when(!chosen, |d| d.hover(|d| d.bg(rgb(HOVER))))
                    .child(
                        line()
                            .gap(px(7.))
                            .w_full()
                            .child(
                                div()
                                    .size(px(10.))
                                    .flex_shrink_0()
                                    .rounded_sm()
                                    .bg(rgb(color)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(kind_name),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(rgb(if chosen { TEAL } else { INK }))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format_bytes(t.bytes)),
                            )
                            .child(icon("\u{e76c}", if chosen { TEAL } else { DIM }, 10.)),
                    )
                    .child(
                        line()
                            .w_full()
                            .pl(px(17.))
                            .gap_2()
                            .child(minor(crate::tf!("{} 個檔案", "{} ファイル", "{} files", amount(t.files))))
                            .child(div().flex_1())
                            .child(minor(share(t.bytes, total)).flex_shrink_0()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.space.kinds = Some(kind);
                        this.space.reset_scroll();
                        cx.notify();
                    })),
            );
        }
        page = page
            .child(
                line()
                    .w_full()
                    .gap_2()
                    .flex_shrink_0()
                    .child(heading(crate::tf!("占用空間  {}", "使用量  {}", "Space used  {}", format_bytes(total))))
                    .child(minor(crate::tf!("{} 個檔案", "{} ファイル", "{} files", amount(data.grand.files))))
                    .child(div().flex_1())
                    .when(width >= 800., |d| {
                        d.child(minor(crate::tf!("檔案大小合計 {}", "合計ファイルサイズ {}", "Total file size {}",
                            format_bytes(data.grand.logical)
                        )))
                    })
                    .when(width >= 560., |d| d.child(minor(crate::tr!("依磁碟占用排序", "ディスク使用量順", "Sorted by size on disk")))),
            )
            .child(chart);

        let left = div()
            .flex()
            .flex_col()
            .min_h_0()
            .min_w_0()
            .h_full()
            .w(relative(0.45))
            .rounded_lg()
            .overflow_hidden()
            .border_1()
            .border_color(rgb(BORDER))
            .bg(rgb(PAPER))
            .child(
                line()
                    .h(px(39.))
                    .px(px(12.))
                    .gap_2()
                    .bg(rgb(SOFT))
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(heading(crate::tr!("分類", "種類", "Category")))
                    .child(div().flex_1())
                    .when(width >= 530., |d| d.child(minor(crate::tr!("占全部檔案", "全体の割合", "Share of total")))),
            )
            .child(categories);
        let mut exts: Vec<(String, space::Totals)> = data
            .extensions
            .get(active)
            .into_iter()
            .flat_map(|by_ext| by_ext.iter())
            .map(|(ext, &t)| (ext.clone(), t))
            .collect();
        exts.sort_by(|(a, x), (b, y)| {
            y.bytes
                .cmp(&x.bytes)
                .then_with(|| y.files.cmp(&x.files))
                .then_with(|| a.cmp(b))
        });
        let ext_count = exts.len();
        let extension_list = uniform_list(
            format!("space-ext-{active}"),
            ext_count,
            cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|i| {
                        let (ext, t) = exts.get(i)?;
                        let name = if ext == "(無副檔名)" || ext.is_empty() {
                            crate::tr!("無副檔名", "拡張子なし", "No extension").to_owned()
                        } else {
                            format!(".{ext}")
                        };
                        let query = format!("ext:{ext}");
                        let detail = crate::tf!("列出 {name} 的 {} 個檔案，合計占用 {}", "{name} の {} ファイルを表示。使用量 {}", "List {} files under {name}, using {} in total",
                            amount(t.files),
                            format_bytes(t.bytes)
                        );
                        Some(
                            div()
                                .id(("space-ext-item", i))
                                .flex()
                                .flex_col()
                                .w_full()
                                .h(px(58.))
                                .px(px(11.))
                                .justify_center()
                                .gap(px(4.))
                                .min_w_0()
                                .cursor_pointer()
                                .hover(|d| d.bg(rgb(HOVER)))
                                .tooltip(tip(detail))
                                .child(
                                    line()
                                        .gap_2()
                                        .w_full()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_color(rgb(TEAL))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(name),
                                        )
                                        .when(width >= 620., |d| {
                                            d.child(
                                                minor(crate::tf!("{} 個", "{} 件", "{} files", amount(t.files)))
                                                    .flex_shrink_0(),
                                            )
                                        })
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(format_bytes(t.bytes)),
                                        )
                                        .child(icon("\u{e76c}", DIM, 10.)),
                                )
                                .child(
                                    line()
                                        .w_full()
                                        .gap_2()
                                        .child(div().flex_1().min_w_0().child(meter(
                                            t.bytes,
                                            selected.bytes,
                                            active_color,
                                            5.,
                                        )))
                                        .child(
                                            minor(share(t.bytes, selected.bytes))
                                                .w(px(53.))
                                                .text_right()
                                                .flex_shrink_0(),
                                        ),
                                )
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.space_filter(query.clone(), w, cx)
                                })),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&s.list)
        .size_full();
        let right = div()
            .flex()
            .flex_col()
            .min_h_0()
            .min_w_0()
            .h_full()
            .flex_1()
            .rounded_lg()
            .border_1()
            .border_color(rgb(BORDER))
            .bg(rgb(PAPER))
            .overflow_hidden()
            .child(
                line()
                    .h(px(39.))
                    .pl(px(11.))
                    .pr(px(5.))
                    .gap_2()
                    .flex_shrink_0()
                    .bg(rgb(SOFT))
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .size(px(10.))
                            .rounded_sm()
                            .bg(rgb(active_color))
                            .flex_shrink_0(),
                    )
                    .child(heading(active_name))
                    .child(div().flex_1())
                    .child(
                        home_action(
                            "space-open-kind",
                            "\u{e721}",
                            if width >= 600. {
                                crate::tr!("查看全部檔案", "ファイルをすべて表示", "View all files")
                            } else {
                                crate::tr!("查看", "表示", "View")
                            },
                            true,
                        )
                        .tooltip(tip(crate::tf!("搜尋所有「{active_name}」檔案", "「{active_name}」のファイルをすべて検索", "Find all files in {active_name}")))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.space_filter(format!("type:{active}"), w, cx);
                        })),
                    ),
            )
            .child(
                line()
                    .h(px(30.))
                    .px(px(11.))
                    .gap_2()
                    .flex_shrink_0()
                    .child(minor(crate::tf!("{} 種副檔名", "拡張子 {} 種類", "{} extensions", amount(ext_count as u64))))
                    .child(div().flex_1())
                    .when(width >= 600., |d| {
                        d.child(minor(crate::tf!("占「{active_name}」的比例", "「{active_name}」内の割合", "Share of {active_name}")))
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .child(extension_list),
            );
        page.child(
            line()
                .w_full()
                .min_h_0()
                .min_w_0()
                .flex_1()
                .gap(px(10.))
                .child(left)
                .child(right),
        )
        .child(minor(crate::tr!("點選分類可查看副檔名，再點選副檔名即可列出檔案。", "種類を選ぶと拡張子が表示されます。拡張子を選ぶとファイルを一覧表示します。", "Select a category to see its extensions, then select an extension to list its files.")).flex_shrink_0())
    }
}
