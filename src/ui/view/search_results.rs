//! Virtualized search results. Result IDs can refer to a temporary directory
//! search or live changes, so they must never be used as catalogue offsets.
use super::*;
use crate::space::{self, Row};

const SIZE_W: f32 = 88.;
const DATE_W: f32 = 132.;
const TOOLS_W: f32 = 68.;
const CHECK_W: f32 = 24.;
const ART_W: f32 = 24.;
const PREVIEW_W: f32 = 44.;

fn same_file(a: &Row, b: &Row) -> bool {
    a.path == b.path
        && a.identity == b.identity
        && a.modified == b.modified
        && a.dir == b.dir
        && a.size == b.size
        && a.online == b.online
}

fn result_button(
    id: &'static str,
    glyph: &'static str,
    hint: &'static str,
    active: bool,
) -> Stateful<Div> {
    line()
        .id(id)
        .size(px(32.))
        .flex_shrink_0()
        .justify_center()
        .rounded_md()
        .tooltip(tip(hint))
        .when(active, |d| d.cursor_pointer().hover(|d| d.bg(rgb(HOVER))))
        .child(icon(glyph, if active { SECONDARY } else { DISABLED }, 15.))
}

impl Browser {
    // Dispatch only against the same record that was rendered. A watcher may
    // have replaced the source table between laying out a row and clicking it.
    fn current_result(&mut self, n: usize, id: usize, expected: &Row, cx: &mut Cx) -> bool {
        let s = &mut self.space;
        if s.page != SpacePage::Find || !s.visible {
            return false;
        }
        if s.matches.get(n) == Some(&id)
            && s.find
                .result_row(id)
                .is_some_and(|(row, _)| same_file(row, expected))
        {
            return true;
        }
        s.info(crate::tr!("搜尋結果已更新，請重新選取檔案。", "検索結果が更新されました。ファイルを選択し直してください。", "Search results changed. Select the files again."));
        cx.notify();
        false
    }

    fn result_sort(&self, key: u8, label: &'static str, cx: &Cx) -> Stateful<Div> {
        let find = &self.space.find;
        let active = find.sort == key;
        let desc = if active { !find.desc } else { key >= 3 };
        let color = if active { TEAL } else { MUTED };
        line()
            .id(("result-order", key as usize))
            .h(px(28.))
            .gap(px(4.))
            .px(px(4.))
            .rounded_md()
            .cursor_pointer()
            .text_size(px(12.))
            .text_color(rgb(color))
            .hover(|d| d.bg(rgb(HOVER)))
            .tooltip(tip(crate::tf!("依{}{}排序", "{}を{}で並べ替え", "Sort by {} ({})",
                label,
                if desc { crate::tr!("由大到小", "降順", "descending") } else { crate::tr!("由小到大", "昇順", "ascending") }
            )))
            .when(active, |d| {
                d.bg(rgb(MINT)).font_weight(FontWeight::SEMIBOLD)
            })
            .child(label)
            .when(active, |d| {
                d.child(icon(
                    if find.desc { "\u{e74b}" } else { "\u{e74a}" },
                    TEAL,
                    11.,
                ))
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.space.find.sort = key;
                this.space.find.desc = desc;
                this.space_search(cx);
            }))
    }

    pub(super) fn search_results(&self, width: f32, cx: &Cx) -> Div {
        let s = &self.space;
        let thumbs = s.find.thumbs;
        let mut header = line()
            .w_full()
            .h(px(36.))
            .flex_shrink_0()
            .min_w_0()
            .px_2()
            .gap_2()
            .border_b_1()
            .border_color(rgb(BORDER))
            .bg(rgb(SUBTLE));
        let toggle = line()
            .id("results-thumbnails")
            .h(px(28.))
            .px(px(4.))
            .gap_1()
            .justify_center()
            .flex_shrink_0()
            .cursor_pointer()
            .rounded_md()
            .tooltip(tip(if thumbs {
                crate::tr!("關閉縮圖，改用緊湊清單", "サムネイルを非表示にしてコンパクトな一覧に切り替え", "Hide thumbnails and use a compact list")
            } else {
                crate::tr!("顯示圖片與影片縮圖", "画像と動画のサムネイルを表示", "Show image and video thumbnails")
            }))
            .when(thumbs, |d| d.bg(rgb(MINT)))
            .hover(|d| d.bg(rgb(HOVER)))
            .child(icon("\u{eb9f}", if thumbs { TEAL } else { MUTED }, 14.))
            .when(width >= 425., |d| {
                d.child(minor(crate::tr!("縮圖", "サムネイル", "Thumbnails")).text_color(rgb(if thumbs { TEAL } else { MUTED })))
            })
            .on_click(cx.listener(|this, _, _, cx| {
                this.space.find.thumbs = !this.space.find.thumbs;
                cx.notify();
            }));
        if width >= 815. {
            header = header
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .pl(px(CHECK_W + if thumbs { PREVIEW_W } else { ART_W } + 12.))
                        .child(self.result_sort(1, crate::tr!("名稱", "名前", "Name"), cx)),
                )
                .child(
                    div()
                        .w(px(width * 0.27))
                        .flex_shrink_0()
                        .child(self.result_sort(2, crate::tr!("路徑", "パス", "Path"), cx)),
                )
                .child(
                    line()
                        .w(px(SIZE_W))
                        .justify_end()
                        .child(self.result_sort(3, crate::tr!("大小", "サイズ", "Size"), cx)),
                )
                .child(
                    line()
                        .w(px(DATE_W))
                        .justify_center()
                        .child(self.result_sort(4, crate::tr!("修改日期", "更新日時", "Modified"), cx)),
                )
                .child(line().w(px(TOOLS_W)).justify_end().child(toggle));
        } else {
            // Compact rows stack the path under the name. Keep every sort
            // option visible even when its corresponding column cannot fit.
            header = header
                .child(self.result_sort(1, crate::tr!("名稱", "名前", "Name"), cx))
                .child(self.result_sort(2, crate::tr!("路徑", "パス", "Path"), cx))
                .child(self.result_sort(3, crate::tr!("大小", "サイズ", "Size"), cx))
                .child(self.result_sort(
                    4,
                    if width < 405. {
                        crate::tr!("日期", "日付", "Date")
                    } else {
                        crate::tr!("修改日期", "更新日時", "Modified")
                    },
                    cx,
                ))
                .child(div().flex_1().min_w_0())
                .child(toggle);
        }
        let list = uniform_list(
            if thumbs {
                "search-preview-list"
            } else {
                "search-compact-list"
            },
            s.matches.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, win, cx| {
                let scale = win.scale_factor();
                range
                    .map(|n| this.result_item(n, width, scale, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&s.list)
        .size_full();
        div()
            .w_full()
            .min_w_0()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(header)
            .child(div().flex_1().min_h_0().overflow_hidden().child(list))
    }

    fn result_item(&mut self, n: usize, width: f32, scale: f32, cx: &Cx) -> Stateful<Div> {
        let s = &self.space;
        let wide = width >= 815.;
        let thumbs = s.find.thumbs;
        let height = if thumbs {
            56.
        } else if wide {
            36.
        } else {
            48.
        };
        let base = line()
            .id(("search-result", n))
            .w_full()
            .h(px(height))
            .min_w_0()
            .px_2()
            .gap_2()
            .when(thumbs || !wide, |d| d.border_b_1().border_color(rgb(BORDER)));
        let Some(&id) = s.matches.get(n) else {
            return base;
        };
        let Some((row, total)) = s.find.result_row(id) else {
            return base;
        };
        let stale = s.find.stale(id);
        let expected = Arc::new(row.clone());
        let plan_id = s
            .find
            .plan_id(id)
            .filter(|&p| s.data.rows.get(p).is_some_and(|r| same_file(row, r)));
        let planned = plan_id.is_some_and(|p| s.plan.contains(&p));
        let safe = plan_id.is_some() && s.cfg.can_plan(row);
        let toggle = safe && !s.running() && !s.scan_queued && s.confirm.is_none();
        let hint = if stale {
            space::stale_label()
        } else if row.online {
            crate::tr!("僅限線上，不會自動下載", "オンラインのみ。自動ダウンロードは行いません", "Online only. This item won’t download automatically.")
        } else if row.dir {
            crate::tr!("資料夾不加入整理清單", "フォルダーは整理リストに追加できません", "Folders can’t be added to the cleanup list")
        } else if plan_id.is_none() {
            crate::tr!("即時或暫時搜尋結果可加入暫存籃，更新掃描後可加入整理清單", "リアルタイム検索や一時検索の結果はバスケットに追加できます。再スキャンすると整理リストにも追加できます。", "Add live or temporary results to the basket. Rescan to add them to the cleanup list.")
        } else if !safe {
            crate::tr!("受保護的位置、硬連結或無法確認身分的檔案不能加入整理清單", "保護された場所のファイル、ハードリンク、識別できないファイルは整理リストに追加できません。", "Files in protected locations, hard links and unidentified files can’t be added to the cleanup list.")
        } else if !toggle {
            crate::tr!("工作進行中，暫時無法勾選", "作業中は選択できません", "Selection is unavailable while a task is running")
        } else if planned {
            crate::tr!("移出整理清單", "整理リストから削除", "Remove from cleanup list")
        } else {
            crate::tr!("加入整理清單", "整理リストに追加", "Add to cleanup list")
        };
        let check = line()
            .id("result-check")
            .size(px(CHECK_W))
            .flex_shrink_0()
            .justify_center()
            .tooltip(tip(hint))
            .rounded_md()
            .when(toggle, |d| d.cursor_pointer().hover(|d| d.bg(rgb(HOVER))))
            .child(icon(
                if row.online {
                    "\u{e753}"
                } else if row.dir {
                    ""
                } else if !safe {
                    "\u{e72e}"
                } else if planned {
                    "\u{e73a}"
                } else {
                    "\u{e739}"
                },
                if planned {
                    TEAL
                } else if toggle {
                    MUTED
                } else {
                    DIM
                },
                14.,
            ))
            .when(toggle, |d| {
                let item = expected.clone();
                d.on_click(cx.listener(move |this, _, _, cx| {
                    if !this.current_result(n, id, &item, cx) {
                        return;
                    }
                    if let Some(p) = plan_id.filter(|&p| {
                        this.space.find.plan_id(id) == Some(p)
                            && this
                                .space
                                .data
                                .rows
                                .get(p)
                                .is_some_and(|r| same_file(r, &item))
                    }) {
                        this.space.toggle(p);
                        cx.notify();
                    }
                }))
            });
        let date = if row.modified == 0 {
            "—".to_owned()
        } else {
            space::date(row.modified)
        };
        let name = title(&row.path);
        let parent = row.path.parent().unwrap_or(&row.path).display().to_string();
        let size = if row.dir {
            "—".to_owned()
        } else {
            format_bytes(row.size)
        };
        let hover = if row.dir {
            format!("{}\n{}", row.path.display(), date)
        } else {
            crate::tf!("{}\n大小 {} · 磁碟占用 {} · {}", "{}\nサイズ {} · ディスク上のサイズ {} · {}", "{}\nSize {} · Size on disk {} · {}",
                row.path.display(),
                size,
                format_bytes(total.bytes),
                date
            )
        };
        let mut art = line()
            .justify_center()
            .flex_shrink_0()
            .size(px(if thumbs { PREVIEW_W } else { ART_W }))
            .rounded_sm()
            .overflow_hidden();
        if row.dir {
            art = art.child(icon("\u{e8b7}", GOLD, if thumbs { 22. } else { 16. }));
        } else {
            let file = Entry {
                path: row.path.clone(),
                name: name.clone(),
                dir: false,
                hidden: false,
                size: row.size,
                modified: row.modified,
                date: date.clone(),
                kind: model::file_kind(&row.path, false),
            };
            // Use the existing bounded thumbnail queue and only request the
            // rows GPUI asks us to paint. Never hydrate an online placeholder.
            let image = if thumbs && !row.online && !stale {
                self.thumbs.picture(&file, LayoutMode::Medium, scale)
            } else {
                None
            };
            art = if let Some(pic) = image {
                art.child(img(pic).size(px(PREVIEW_W)).object_fit(ObjectFit::Contain))
            } else {
                art.child(file_icon(&file).text_size(px(if thumbs { 21. } else { 15. })))
            };
        }
        let can_preview = !row.online && !stale;
        let mut label = line()
            .id("result-name")
            .flex_1()
            .min_w_0()
            .gap_2()
            .h_full()
            .tooltip(tip(hover))
            .when(can_preview, |d| {
                let item = expected.clone();
                d.cursor_pointer()
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if this.current_result(n, id, &item, cx) {
                            if item.dir {
                                this.search_locate(id, w, cx);
                            } else {
                                this.search_preview(id, w, cx);
                            }
                        }
                    }))
            });
        label = label.child(art).child(
            div()
                .min_w_0()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .truncate()
                        .text_size(px(14.))
                        .text_color(rgb(if planned { TEAL } else { INK }))
                        .when(planned, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .child(if stale { format!("{} · {name}", space::stale_label()) } else { name }),
                )
                .when(!wide, |d| {
                    d.child(minor(parent.clone()).text_ellipsis_start())
                })
                .when(wide && thumbs, |d| {
                    d.child(minor(if row.online {
                        crate::tr!("僅限線上", "オンラインのみ", "Online only")
                    } else if row.dir {
                        crate::tr!("資料夾", "フォルダー", "Folder")
                    } else {
                        super::space_home::category_label(space::category(&row.path))
                    }))
                }),
        );
        let locate = !stale && (!row.dir || !row.online);
        let reveal = result_button(
            "result-reveal",
            "\u{e8da}",
            if stale {
                space::stale_label()
            } else if !locate {
                crate::tr!("僅限線上", "オンラインのみ", "Online only")
            } else if row.dir {
                crate::tr!("在 AlderFlow 開啟資料夾", "AlderFlow でフォルダーを開く", "Open folder in AlderFlow")
            } else {
                crate::tr!("在 AlderFlow 開啟所在位置", "AlderFlow で保存場所を開く", "Open containing folder in AlderFlow")
            },
            locate,
        )
        .when(locate, |d| {
            let item = expected.clone();
            d.on_click(cx.listener(move |this, _, w, cx| {
                if this.current_result(n, id, &item, cx) {
                    this.search_locate(id, w, cx);
                }
            }))
        });
        let basket = result_button(
            "result-basket",
            "\u{e7bf}",
            if stale {
                space::stale_label()
            } else if row.online {
                crate::tr!("僅限線上，無法加入暫存籃", "オンラインのみのため、バスケットに追加できません", "Online-only items can’t be added to the basket")
            } else {
                crate::tr!("加入暫存籃", "バスケットに追加", "Add to basket")
            },
            !row.online && !stale,
        )
        .when(!row.online && !stale, |d| {
            d.on_click(cx.listener(move |this, _, _, cx| {
                if !this.current_result(n, id, &expected, cx) {
                    return;
                }
                this.collect_paths(vec![expected.path.clone()], cx);
                this.space.info(this.status.clone());
                cx.notify();
            }))
        });
        base.when(planned, |d| d.bg(rgb(MINT)))
            .when(!planned, |d| d.hover(|d| d.bg(rgb(HOVER))))
            .child(
                line()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .h_full()
                    .child(check)
                    .child(label),
            )
            .when(wide, |d| {
                d.child(
                    div()
                        .id("result-parent")
                        .w(px(width * 0.27))
                        .flex_shrink_0()
                        .tooltip(tip(parent.clone()))
                        .child(minor(parent).pl_1().text_ellipsis_start()),
                )
            })
            .child(
                div()
                    .w(px(if width < 455. { 64. } else { SIZE_W }))
                    .flex_shrink_0()
                    .text_right()
                    .text_color(rgb(SECONDARY))
                    .text_size(px(13.))
                    .truncate()
                    .child(size),
            )
            .when(width >= 635., |d| {
                d.child(minor(date).text_center().w(px(DATE_W)).flex_shrink_0())
            })
            .child(
                line()
                    .w(px(TOOLS_W))
                    .flex_shrink_0()
                    .justify_end()
                    .gap(px(4.))
                    .child(reveal)
                    .child(basket),
            )
    }
}
