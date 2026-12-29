use super::*;
use crate::media_compare::{self as compare, Kind, LABELS, Rules};

fn result_label(key: &'static str) -> &'static str {
    match key {
        "完全相同" => crate::tr!("完全相同", "完全一致", "Identical"),
        "相似圖片" => crate::tr!("相似圖片", "類似画像", "Similar images"),
        "相似影片" => crate::tr!("相似影片", "類似動画", "Similar videos"),
        "片段重疊" => crate::tr!("片段重疊", "重複区間", "Overlapping clips"),
        "同名檔案" => crate::tr!("同名檔案", "同名ファイル", "Same name"),
        "未比對" => crate::tr!("未比對", "未比較", "Skipped"),
        _ => key,
    }
}

fn overlay() -> Div {
    div()
        .absolute()
        .inset_0()
        .occlude()
        .bg(rgba(0x13233866))
        .flex()
        .items_center()
        .justify_center()
}
fn heading(text: &'static str) -> Div {
    div()
        .mt_1()
        .text_size(px(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(TEAL))
        .child(text)
}
fn rule_check(
    id: &'static str,
    text: &'static str,
    on: bool,
    field: fn(&mut Rules) -> &mut bool,
    cx: &Cx,
) -> Stateful<Div> {
    line()
        .id(id)
        .h(px(31.))
        .flex_shrink_0()
        .gap(px(6.))
        .rounded_md()
        .px_2()
        .cursor_pointer()
        .hover(|d| d.bg(rgb(HOVER)))
        .text_size(px(13.))
        .child(icon(
            if on { "\u{e73a}" } else { "\u{e739}" },
            if on { TEAL } else { MUTED },
            15.,
        ))
        .child(text)
        .on_click(cx.listener(move |this, _, _, cx| {
            if let Some(r) = &mut this.space.review.draft {
                let flag = field(r);
                *flag = !*flag;
                cx.notify()
            }
        }))
}
fn adjust(
    id: &'static str,
    text: &'static str,
    value: u32,
    unit: &'static str,
    field: fn(&mut Rules) -> &mut u32,
    minimum: u32,
    maximum: u32,
    cx: &Cx,
) -> Stateful<Div> {
    let step = |sign: bool| {
        line()
            .id(if sign { "raise" } else { "lower" })
            .size(px(27.))
            .justify_center()
            .rounded_md()
            .cursor_pointer()
            .bg(rgb(SOFT))
            .hover(|d| d.bg(rgb(MINT)))
            .text_size(px(16.))
            .text_color(rgb(TEAL))
            .tooltip(tip(crate::tr!("按住 Shift 每次調整 10", "Shift を押しながら操作すると 10 ずつ変更", "Hold Shift to adjust by 10")))
            .child(if sign { "＋" } else { "−" })
            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                if let Some(r) = &mut this.space.review.draft {
                    let amount = if e.modifiers().shift { 10 } else { 1 };
                    let val = field(r);
                    *val = if sign {
                        val.saturating_add(amount)
                    } else {
                        val.saturating_sub(amount)
                    }
                    .clamp(minimum, maximum);
                    cx.notify()
                }
            }))
    };
    line()
        .id(id)
        .w_full()
        .h(px(32.))
        .flex_shrink_0()
        .pl_2()
        .gap_2()
        .text_size(px(13.))
        .child(text)
        .child(div().flex_1())
        .child(step(false))
        .child(
            div()
                .w(px(72.))
                .text_center()
                .font_weight(FontWeight::SEMIBOLD)
                .child(format!("{value}{unit}")),
        )
        .child(step(true))
}

fn choices(
    id: &'static str,
    label: &'static str,
    value: u32,
    options: &[(u32, &'static str)],
    field: fn(&mut Rules) -> &mut u32,
    cx: &Cx,
) -> Div {
    bar()
        .pl_2()
        .child(div().flex_1().text_size(px(13.)).child(label))
        .children(options.iter().map(|&(n, text)| {
            chip((id, n as usize), text, value == n).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(r) = &mut this.space.review.draft {
                    *field(r) = n;
                    cx.notify()
                }
            }))
        }))
}

fn note(text: &'static str) -> Div {
    div()
        .text_size(px(12.))
        .text_color(rgb(MUTED))
        .flex_shrink_0()
        .child(text)
}

mod format_picker;

impl Browser {
    fn performance_choices(&self, r: &Rules, cx: &Cx) -> Stateful<Div> {
        div().id("compare-performance").flex().flex_col().flex_1().min_h_0()
            .overflow_y_scroll().p_4().gap_2()
            .child(heading(crate::tr!("搜尋模式", "検索モード", "Search mode")))
            .child(choices("compare-mode", crate::tr!("相似圖片與影片", "類似画像と動画", "Similar images and videos"), r.mode,
                &[(2, crate::tr!("快速", "高速", "Fast")), (1, crate::tr!("平衡", "バランス", "Balanced")), (0, crate::tr!("完整", "全件", "Full"))], |v| &mut v.mode, cx))
            .child(note(match r.mode {
                0 => crate::tr!("逐對檢查同類型檔案。檔案越多，所需時間越長。完整內容比對不受此設定影響。", "同じ種類のファイルをすべてペアで確認します。数が多いほど時間がかかります。完全一致の比較には影響しません。", "Checks every pair of the same type. More files take longer. This setting doesn’t affect exact content matching."),
                2 => crate::tr!("先以較少的特徵篩選候選，再精細比對。速度優先，可能略過短片段或差異較大的副本。", "少数の特徴で候補を絞ってから詳細に比較します。高速ですが、短い区間や差の大きいコピーを見逃す場合があります。", "Uses fewer features to shortlist files before detailed comparison. May miss short clips or copies with larger differences."),
                _ => crate::tr!("使用圖片及影片特徵索引縮小比對範圍。可能漏掉部分相似項目，需逐對檢查請選「完整」。", "画像と動画の特徴インデックスで候補を絞ります。見逃しを避けて全ペアを確認するには「全件」を選択してください。", "Uses image and video feature indexes to narrow the search. Some matches may be missed. Select Full to check every pair."),
            }))
            .child(heading(crate::tr!("硬體加速", "ハードウェアアクセラレーション", "Hardware acceleration")))
            .child(choices("compare-cpu", crate::tr!("CPU 平行工作量", "CPU 並列処理量", "CPU parallelism"), r.cpu_percent,
                &[(25, "25%"), (50, "50%"), (75, "75%"), (100, "100%")], |v| &mut v.cpu_percent, cx))
            .child(note(crate::tr!("依邏輯處理器數量分配工作執行緒，實際 CPU 使用率會隨解碼及磁碟讀取變動。", "論理プロセッサー数に応じてスレッドを割り当てます。CPU 使用率はデコードとディスク読み込みによって変動します。", "Thread count is based on logical processors. Actual CPU usage varies with decoding and disk reads.")))
            .child(rule_check("compare-gpu", crate::tr!("使用 GPU 硬體解碼影片（自動選擇）", "動画を GPU でデコード（自動選択）", "Use GPU video decoding (automatic)"), r.gpu, |v| &mut v.gpu, cx))
            .child(note(crate::tr!("使用 Windows D3D11。顯示卡或影片格式不支援時，會自動改用 CPU 解碼。", "Windows D3D11 を使用します。GPU や動画形式が非対応の場合は CPU デコードに切り替えます。", "Uses Windows D3D11. Falls back to CPU decoding for unsupported graphics cards or video formats.")))
            .child(heading(crate::tr!("本機媒體快取", "ローカルメディアキャッシュ", "Local media cache")))
            .child(rule_check("compare-cache", crate::tr!("保存並重用圖片與影片指紋", "画像と動画のフィンガープリントを保存して再利用", "Save and reuse image and video fingerprints"), r.cache, |v| &mut v.cache, cx))
            .when(r.cache, |d| d.child(choices("compare-cache-mb", crate::tr!("空間上限", "容量の上限", "Size limit"), r.cache_mb,
                &[(512, "512 MB"), (2048, "2 GB"), (4096, "4 GB")], |v| &mut v.cache_mb, cx)))
            .child(note(crate::tr!("檔案未變動且指紋仍適用時，可略過重新解碼。調整影片取樣間隔可能需要重建指紋。", "ファイルが未変更でフィンガープリントが有効なら再デコードを省略します。動画のサンプリング間隔を変えると再作成が必要になる場合があります。", "Unchanged files with valid fingerprints skip decoding. Changing the video sampling interval may require new fingerprints.")))
    }

    pub(super) fn rule_editor(&self, r: &Rules, width: f32, height: f32, cx: &Cx) -> Div {
        let valid = r.validate();
        let mut controls = div()
            .id("compare-options")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_4()
            .gap(px(6.))
            .child(heading(crate::tr!("比對範圍", "比較範囲", "Comparison scope")))
            .child(
                bar()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_size(px(13.))
                            .text_color(rgb(TEAL))
                            .child(r.selected_formats().summary()),
                    )
                    .child(
                        chip("choose-formats", crate::tr!("變更副檔名", "拡張子を変更", "Change extensions"), false).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.space.review.editor_page = 0;
                                cx.notify()
                            },
                        )),
                    ),
            )
            .child(heading(crate::tr!("一般規則", "共通ルール", "General rules")))
            .child(
                line()
                    .flex_shrink_0()
                    .gap_2()
                    .child(rule_check(
                        "exact",
                        crate::tr!("完整內容相同", "内容が完全に一致", "Identical contents"),
                        r.exact,
                        |v| &mut v.exact,
                        cx,
                    ))
                    .child(rule_check(
                        "same-name",
                        crate::tr!("完整檔名相同（含副檔名）", "拡張子を含むファイル名が一致", "Same filename and extension"),
                        r.names,
                        |v| &mut v.names,
                        cx,
                    )),
            )
            .child(
                minor(crate::tr!("只有完整內容相同的檔案可套用批次保留規則。同名和相似項目需人工確認。", "一括で残すルールは内容が完全一致する場合のみ適用できます。同名や類似の項目は個別に確認してください。", "Bulk keep rules apply only to identical files. Review similar files and matching names manually."))
                    .flex_shrink_0(),
            );
        if r.pictures {
            controls = controls
                .child(heading(crate::tr!("圖片", "画像", "Images")))
                .child(
                    line()
                        .flex_shrink_0()
                        .gap_2()
                        .child(rule_check(
                            "similar",
                            crate::tr!("相似圖片", "類似画像", "Similar images"),
                            r.similar,
                            |v| &mut v.similar,
                            cx,
                        ))
                        .when(r.similar, |d| {
                            d.child(rule_check(
                                "crop",
                                crate::tr!("容許輕微中心裁切", "軽い中央トリミングを許容", "Allow slight center cropping"),
                                r.crop,
                                |v| &mut v.crop,
                                cx,
                            ))
                        }),
                )
                .when(r.similar, |d| {
                    d.child(adjust(
                        "pic-min",
                        crate::tr!("圖片相似度至少", "画像の最小類似度", "Minimum image similarity"),
                        r.photo_min,
                        "%",
                        |v| &mut v.photo_min,
                        50,
                        100,
                        cx,
                    ))
                })
        }
        if r.videos {
            controls = controls.child(heading(crate::tr!("影片", "動画", "Videos"))).child(
                line()
                    .flex_shrink_0()
                    .gap_2()
                    .child(rule_check(
                        "whole",
                        crate::tr!("整部影片相似", "動画全体が類似", "Similar full videos"),
                        r.whole,
                        |v| &mut v.whole,
                        cx,
                    ))
                    .child(rule_check(
                        "clips",
                        crate::tr!("有重疊片段", "重複区間あり", "Overlapping clips"),
                        r.clips,
                        |v| &mut v.clips,
                        cx,
                    ))
                    .when(r.clips || r.whole, |d| {
                        d.child(rule_check(
                            "speed",
                            crate::tr!("嘗試常見變速", "一般的な再生速度の違いを考慮", "Try common speed changes"),
                            r.speed,
                            |v| &mut v.speed,
                            cx,
                        ))
                    }),
            );
            if r.whole || r.clips {
                controls=controls
                    .child(adjust("movie-min",crate::tr!("連續畫面相似度至少", "連続フレームの最小類似度", "Minimum frame sequence similarity"),r.movie_min,"%",|v|&mut v.movie_min,50,100,cx))
                    .child(adjust("whole-cover",crate::tr!("整片判定要求兩邊各覆蓋至少", "全体一致に必要な各動画の最小一致率", "Minimum coverage of each video for a full match"),r.full_coverage,"%",|v|&mut v.full_coverage,50,100,cx))
                    .when(r.clips,|d|d.child(adjust("clip-len",crate::tr!("重疊片段至少持續", "重複区間の最小時間", "Minimum overlap duration"),r.clip_secs,crate::tr!(" 秒", " 秒", " s"),|v|&mut v.clip_secs,1,3600,cx))
                        .child(adjust("clip-cover",crate::tr!("重疊片段占較短影片至少", "短い動画に対する重複区間の最小割合", "Minimum overlap in shorter video"),r.clip_coverage,"%",|v|&mut v.clip_coverage,0,100,cx)))
                    .child(bar().pl_2().child(div().flex_1().text_size(px(13.)).child(crate::tr!("畫面取樣間隔", "フレームのサンプリング間隔", "Frame sampling interval")))
                        .children([500,1000,2000].into_iter().map(|ms|{
                            chip(("interval",ms as usize),crate::tf!("{} 秒", "{} 秒", "{} s",ms as f64/1000.),r.step_ms==ms)
                                .on_click(cx.listener(move|this,_,_,cx|{
                                    if let Some(r)=&mut this.space.review.draft{r.step_ms=ms;cx.notify()}
                                }))
                        })))
                    .child(div().text_size(px(12.)).text_color(rgb(MUTED)).flex_shrink_0()
                        .child(crate::tr!("先分整片與片段，再依所選規則列出。只比畫面，不比聲音。時間為取樣估計值，短片段請用較密的取樣。", "動画全体と区間を区別し、ルールに従って表示します。映像だけを比較します。時間は推定値です。短い区間には短いサンプリング間隔を使用してください。", "Full videos and clips are classified separately. Only visuals are compared. Times are estimates. Use shorter sampling intervals for short clips.")));
            }
        }
        let page = self.space.review.editor_page;
        let panel_width = (width - 48.).min(752.);
        if page == 0 {
            controls = self.extension_choices(r, panel_width, cx);
        } else if page == 2 {
            controls = self.performance_choices(r, cx);
        }
        let mut panel = div()
            .occlude()
            .flex()
            .flex_col()
            .w(px(panel_width))
            .h(px((height - 38.).min(754.)))
            .rounded_xl()
            .overflow_hidden()
            .bg(rgb(PAPER))
            .shadow_lg()
            .border_1()
            .border_color(rgb(BORDER))
            .child(
                line()
                    .h(px(53.))
                    .px_4()
                    .gap_2()
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(icon("\u{e713}", TEAL, 18.))
                    .child(
                        div()
                            .text_size(px(17.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(crate::tr!("重複檔案設定", "重複ファイルの設定", "Duplicate settings")),
                    )
                    .child(div().flex_1())
                    .children(
                        [(0usize, crate::tr!("副檔名", "拡張子", "Extensions")), (1, crate::tr!("判定規則", "判定ルール", "Matching rules")), (2, crate::tr!("效能與快取", "パフォーマンスとキャッシュ", "Performance and cache"))].map(
                            |(index, label)| {
                                chip(("rule-page", index), label, page == index).on_click(
                                    cx.listener(move |this, _, w, cx| {
                                        this.space.review.editor_page = index;
                                        this.focus.focus(w, cx);
                                        cx.notify()
                                    }),
                                )
                            },
                        ),
                    ),
            )
            .child(controls);
        if let Err(msg) = &valid {
            panel = panel.child(
                div()
                    .flex_shrink_0()
                    .px_4()
                    .text_color(rgb(RED))
                    .text_size(px(13.))
                    .child(msg.clone()),
            )
        }
        panel = panel.child(
            line()
                .flex_shrink_0()
                .h(px(57.))
                .border_t_1()
                .border_color(rgb(BORDER))
                .gap_2()
                .px_4()
                .child(
                    chip("restore-rules", crate::tr!("恢復預設", "既定値に戻す", "Restore defaults"), false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.space.review.draft = Some(Rules::default());
                            this.space.review.format_group = 0;
                            this.change_formats(|s| s.set_all(true), cx)
                        },
                    )),
                )
                .child(div().flex_1())
                .child(chip("dismiss-rules", crate::tr!("取消", "キャンセル", "Cancel"), false).on_click(cx.listener(
                    |this, _, w, cx| {
                        this.space.review.close();
                        this.focus.focus(w, cx);
                        cx.notify()
                    },
                )))
                .children([false, true].map(|start| {
                    chip(
                        if start { "apply-run" } else { "apply-only" },
                        if start {
                            crate::tr!("儲存並比對", "保存して比較", "Save and compare")
                        } else {
                            crate::tr!("儲存規則", "ルールを保存", "Save rules")
                        },
                        start,
                    )
                    .when(start && self.space.index_active(), |d| {
                        d.tooltip(tip(crate::tr!("儲存規則，索引完成後自動開始比對", "ルールを保存し、インデックス作成後に自動で比較", "Save rules and compare automatically after indexing")))
                    })
                    .when(
                        valid.is_err() || start && !self.space.can_request_compare(),
                        |d| d.opacity(0.45),
                    )
                    .when(
                        valid.is_ok() && (!start || self.space.can_request_compare()),
                        |d| {
                            d.on_click(cx.listener(move |this, _, w, cx| {
                                if let Some(draft) = this.space.review.draft.take() {
                                    if draft.validate().is_err() {
                                        this.space.review.draft = Some(draft);
                                        cx.notify();
                                        return;
                                    }
                                    this.space.review.format_groups.clear();
                                    this.focus.focus(w, cx);
                                    this.space.cfg.compare = draft;
                                    this.space.save();
                                    if start {
                                        this.request_compare(cx)
                                    } else {
                                        this.space.info(crate::tr!("已儲存判定規則，下次比對時套用。", "判定ルールを保存しました。次回の比較で適用します。", "Matching rules saved for the next comparison."))
                                    }
                                    cx.notify()
                                }
                            }))
                        },
                    )
                })),
        );
        overlay().child(panel)
    }

    pub(super) fn result_tabs(&self, cx: &Cx) -> Div {
        let s = &self.space;
        let report = &s.dups.report;
        let tab = s.review.tab;
        let streaming = s.task.as_ref().is_some_and(|c| c.is_comparing());
        let mut tabs = line()
            .id("match-types")
            .w_full()
            .h(px(34.))
            .flex_shrink_0()
            .gap_1()
            .overflow_x_scroll();
        for (i, label) in LABELS.into_iter().enumerate() {
            let label = result_label(label);
            let n = match i {
                0 => s.dups.groups.len(),
                5 => report.issues.len(),
                _ => report.grouped[i].groups.len(),
            };
            let enabled = match i {
                0 => s.cfg.compare.exact,
                1 => s.cfg.compare.pictures && s.cfg.compare.similar,
                2 => s.cfg.compare.videos && s.cfg.compare.whole,
                3 => s.cfg.compare.videos && s.cfg.compare.clips,
                4 => s.cfg.compare.names,
                _ => false,
            };
            if n == 0 && i != tab && !(streaming && enabled) {
                continue;
            }
            let unit = if i == 5 { crate::tr!("項", "件", "items") } else { crate::tr!("組", "組", "groups") };
            tabs = tabs.child(
                chip(("report-tab", i), format!("{label} {n} {unit}"), tab == i).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.space.review.tab_pinned = true;
                        if this.space.review.tab != i {
                            this.space.review.tab = i;
                            this.space.reset_scroll();
                        }
                        cx.notify()
                    }),
                ),
            );
        }
        let mut out = div()
            .flex()
            .flex_col()
            .w_full()
            .gap_1()
            .flex_shrink_0()
            .child(tabs);
        if !streaming && s.review.partial {
            out = out.child(minor(crate::tr!("比對未完成，以下只列出已找到的結果。", "比較は未完了です。見つかった結果のみを表示します。", "Comparison is incomplete. Only results found so far are shown.")).text_color(rgb(RED)));
        }
        if !streaming
            && (report.rules != s.cfg.compare
                || report.roots != s.cfg.scope
                || report.cross != s.cfg.cross)
        {
            out = out.child(
                minor(crate::tr!("正在顯示上次的結果。已修改範圍或規則，請重新比對。", "前回の結果を表示しています。範囲またはルールが変更されたため、再度比較してください。", "Showing previous results. The scope or rules changed. Run the comparison again.")).text_color(rgb(RED)),
            );
        }
        out
    }

    pub(super) fn visual_matches(&self, cx: &Cx) -> Div {
        let s = &self.space;
        let tab = s.review.tab;
        let count = if tab == 5 {
            s.dups.report.issues.len()
        } else {
            s.dups.report.grouped[tab].rows.len()
        };
        if count == 0 {
            return empty(if s.task.as_ref().is_some_and(|c| c.is_comparing()) {
                crate::tr!("這個類別尚無結果，找到符合的檔案時會自動顯示。", "この種類の一致はまだありません。見つかり次第表示します。", "Matches in this category will appear as they are found.")
            } else {
                crate::tr!("這個類別沒有符合的結果。", "この種類に一致する結果はありません。", "No matches in this category.")
            });
        }
        let list = uniform_list(
            format!("match-groups-{tab}"),
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|n| this.media_row(tab, n, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&s.list)
        .size_full();
        div().flex_1().min_h_0().overflow_hidden().child(list)
    }

    fn media_row(&self, tab: usize, n: usize, cx: &Cx) -> Stateful<Div> {
        let s = &self.space;
        let root = div()
            .id(("media-row", n))
            .w_full()
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(4.))
            .border_b_1()
            .border_color(rgb(BORDER))
            .px_2()
            .hover(|d| d.bg(rgb(SOFT)));
        if tab == 5 {
            let Some((i, reason)) = s.dups.report.issues.get(n) else {
                return root.h(px(72.));
            };
            let path = s.data.rows[*i].path.display().to_string();
            let i = *i;
            return root
                .h(px(72.))
                .child(
                    line()
                        .gap_2()
                        .child(
                            div()
                                .id("skipped-path")
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_ellipsis_start()
                                .text_size(px(13.))
                                .tooltip(tip(path.clone()))
                                .child(path),
                        )
                        .child(chip("show-skipped", crate::tr!("開啟位置", "場所を開く", "Open location"), false).on_click(
                            cx.listener(move |this, _, w, cx| this.space_locate(i, w, cx)),
                        )),
                )
                .child(
                    minor(reason.clone())
                        .id("why-skipped")
                        .text_color(rgb(RED))
                        .tooltip(tip(reason.clone())),
                );
        }
        let report = &s.dups.report;
        let grouped = &report.grouped[tab];
        let Some(&(g, i)) = grouped.rows.get(n) else {
            return root.h(px(70.));
        };
        let group = &grouped.groups[g];
        let first = n == 0 || grouped.rows[n - 1].0 != g;
        let links = grouped.links(i);
        let Some(&k) = links
            .iter()
            .find(|&&k| !s.plan.contains(&report.tabs[tab][k].other(i)))
            .or_else(|| links.first())
        else {
            return root.h(px(70.));
        };
        let pair = &report.tabs[tab][k];
        let peer = pair.other(i);
        let file = &s.data.rows[i];
        let path = file.path.display().to_string();
        let detail = if links.len() > 1 {
            crate::tf!("{} 筆符合", "{} 件一致", "{} matches", links.len())
        } else if let Some(score) = pair.score {
            format!("{score:.1}%")
        } else {
            super::super::space_home::category_label(Kind::of(&file.path).label()).to_owned()
        };
        let group_label = if first {
            crate::tf!("第 {} 組　共 {} 檔", "グループ {}　{} 件", "Group {}　{} files", g + 1, group.len())
        } else {
            format!("#{}", g + 1)
        };
        let partial = grouped.partial(g);
        let mut badge = div()
            .id(("group-label", i))
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(px(113.))
            .gap_1()
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(rgb(if first { TEAL } else { MUTED }))
                    .when(first, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .child(group_label),
            );
        if partial {
            badge = badge
                .tooltip(tip(
                    crate::tr!("同組內只有部分檔案直接相符。按「查看原因」可逐筆查看這個檔案實際符合的對象。", "グループ内の一部のファイルだけが直接一致します。「理由を表示」でこのファイルと一致する相手を確認できます。", "Only some files in this group match directly. Select View reason to see this file’s direct matches."),
                ))
                .child(minor(crate::tr!("部分相符", "部分一致", "Partial match")).text_color(rgb(TEAL)));
        }
        root.h(px(70.))
            .when(first, |d| d.border_t_1().border_color(rgb(TEAL)))
            .child(
                line()
                    .w_full()
                    .gap_2()
                    .child(badge)
                    .child(
                        div()
                            .id(("group-file", i))
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .flex_1()
                            .gap_1()
                            .tooltip(tip(path.clone()))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(title(&file.path)),
                            )
                            .child(minor(path).truncate().text_ellipsis_start()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_end()
                            .gap_1()
                            .flex_shrink_0()
                            .child(minor(detail).text_color(rgb(TEAL)))
                            .child(minor(format_bytes(file.size))),
                    )
                    .child(
                        chip(("group-reason", i), crate::tr!("查看原因", "理由を表示", "View reason"), false).on_click(cx.listener(
                            move |this, _, _, cx| this.preview_group_match(tab, i, k, 1, cx),
                        )),
                    )
                    .child(
                        line()
                            .id(("locate-media", i))
                            .size(px(25.))
                            .justify_center()
                            .cursor_pointer()
                            .rounded_md()
                            .hover(|d| d.bg(rgb(MINT)))
                            .tooltip(tip(crate::tr!("在 AlderFlow 開啟位置", "AlderFlow で場所を開く", "Open location in AlderFlow")))
                            .child(icon("\u{e8da}", TEAL, 14.))
                            .on_click(
                                cx.listener(move |this, _, w, cx| this.space_locate(i, w, cx)),
                            ),
                    )
                    .child(self.duplicate_delete_button(i, Some(peer), cx)),
            )
    }

    pub(super) fn pair_details(&self, width: f32, height: f32, cx: &Cx) -> Div {
        let s = &self.space;
        let Some(view) = s.review.preview.as_ref() else {
            return div();
        };
        let pair = &view.pair;
        let caption = match pair.score {
            Some(score) => crate::tf!("{}　{score:.1}%　·　需人工確認", "{}　{score:.1}%　·　要確認", "{}　{score:.1}%　·　Review required", result_label(LABELS[pair.tab])),
            None => crate::tr!("檔名符合　·　內容需人工確認", "ファイル名が一致　·　内容を要確認", "Filename match　·　Review contents").into(),
        };
        let mut panel = div()
            .occlude()
            .flex()
            .flex_col()
            .w(px((width - 48.).min(1120.)))
            .h(px((height - 40.).min(720.)))
            .rounded_xl()
            .overflow_hidden()
            .bg(rgb(PAPER))
            .shadow_lg()
            .border_1()
            .border_color(rgb(BORDER))
            .child(
                line()
                    .px_4()
                    .h(px(50.))
                    .gap_2()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .flex_shrink_0()
                    .child(icon("\u{e890}", TEAL, 18.))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(caption),
                    )
                    .child(div().flex_1())
                    .child(chip("close-pair", crate::tr!("關閉", "閉じる", "Close"), false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.space.review.close();
                            cx.notify()
                        },
                    ))),
            )
            .child(
                div()
                    .id("pair-explanation")
                    .max_h(px(83.))
                    .overflow_y_scroll()
                    .bg(rgb(MINT))
                    .text_color(rgb(TEAL))
                    .text_size(px(13.))
                    .px_4()
                    .py_2()
                    .child(crate::tf!("判定原因　{}", "判定理由　{}", "Match reason　{}", pair.reason)),
            );
        if let Some((file, current)) = view.context {
            let tab = pair.tab;
            let links = s.dups.report.grouped[tab].links(file);
            if links.len() > 1 {
                if let Some(at) = links.iter().position(|&idx| idx == current) {
                    let prev = links[(at + links.len() - 1) % links.len()];
                    let next = links[(at + 1) % links.len()];
                    let position = view.position;
                    panel = panel.child(
                        line()
                            .h(px(42.))
                            .px_4()
                            .gap_2()
                            .w_full()
                            .flex_shrink_0()
                            .border_b_1()
                            .border_color(rgb(BORDER))
                            .child(
                                minor(crate::tr!("左側為所選檔案，可切換查看直接相符的檔案或片段。", "左側が選択したファイルです。直接一致するファイルや区間を切り替えて確認できます。", "The selected file is on the left. Step through its matching files or clips."))
                                    .flex_1()
                                    .min_w_0(),
                            )
                            .child(
                                chip("previous-match", crate::tr!("上一筆", "前へ", "Previous"), false).on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.preview_group_match(tab, file, prev, position, cx)
                                    },
                                )),
                            )
                            .child(minor(format!("{} / {}", at + 1, links.len())).flex_shrink_0())
                            .child(chip("next-match", crate::tr!("下一筆", "次へ", "Next"), false).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.preview_group_match(tab, file, next, position, cx)
                                },
                            ))),
                    );
                }
            }
        }
        let mut cards = div()
            .flex()
            .flex_row()
            .gap_3()
            .px_4()
            .py_3()
            .flex_1()
            .min_h_0()
            .w_full();
        for (side, i) in [pair.left, pair.right].into_iter().enumerate() {
            let r = &s.data.rows[i];
            let path = r.path.display().to_string();
            let mut card = div()
                .id(("compare-card", side))
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    line()
                        .gap_2()
                        .flex_shrink_0()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(TEAL))
                                .child(if side == 0 { "A" } else { "B" }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title(&r.path)),
                        )
                        .child(minor(format_bytes(r.size)).flex_shrink_0()),
                )
                .child(
                    minor(path.clone())
                        .id("full-path")
                        .text_ellipsis_start()
                        .tooltip(tip(path))
                        .flex_shrink_0(),
                );
            let area = div()
                .flex()
                .flex_1()
                .min_h_0()
                .items_center()
                .justify_center()
                .rounded_lg()
                .overflow_hidden()
                .bg(rgb(SOFT));
            card = card.child(match &view.frames[side] {
                None => area.child(minor(crate::tr!("正在載入預覽…", "プレビューを読み込み中…", "Loading preview…"))),
                Some(Ok(image)) => area.child(
                    img(image.clone())
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                ),
                Some(Err(e)) => area.child(
                    div()
                        .text_size(px(13.))
                        .text_color(rgb(MUTED))
                        .px_3()
                        .child(e.clone()),
                ),
            });
            if let Some(spans) = pair.spans {
                let range = spans[side];
                let duration = range.duration.max(0.01);
                let start = (range.from / duration).clamp(0., 1.);
                let span = ((range.to - range.from) / duration).clamp(0., 1. - start);
                let current =
                    range.from + (range.to - range.from) * [0.12, 0.5, 0.88][view.position];
                card = card
                    .child(
                        div()
                            .w_full()
                            .h(px(7.))
                            .rounded_full()
                            .overflow_hidden()
                            .bg(rgb(BORDER))
                            .flex_shrink_0()
                            .child(
                                div()
                                    .ml(relative(start as f32))
                                    .w(relative(span as f32))
                                    .h_full()
                                    .bg(rgb(TEAL)),
                            ),
                    )
                    .child(minor(range.text()).text_color(rgb(TEAL)).flex_shrink_0())
                    .child(
                        minor(crate::tf!("預覽時間 {}　·　重疊約 {:.1} 秒", "プレビュー時刻 {}　·　重複は約 {:.1} 秒", "Preview at {}　·　About {:.1} s overlap",
                            compare::clock(current),
                            range.to - range.from
                        ))
                        .flex_shrink_0(),
                    );
            }
            cards = cards.child(
                card.child(
                    line()
                        .justify_end()
                        .flex_shrink_0()
                        .gap_2()
                        .child(
                            chip("pair-locate", crate::tr!("在 AlderFlow 開啟位置", "AlderFlow で場所を開く", "Open location in AlderFlow"), false).on_click(
                                cx.listener(move |this, _, w, cx| {
                                    this.space.review.close();
                                    this.space_locate(i, w, cx)
                                }),
                            ),
                        )
                        .child(self.duplicate_delete_button(
                            i,
                            Some(if side == 0 { pair.right } else { pair.left }),
                            cx,
                        )),
                ),
            );
        }
        panel = panel.child(cards);
        if let (Some(_), Some((file, idx))) = (pair.spans, view.context) {
            let tab = pair.tab;
            panel = panel.child(
                line()
                    .h(px(50.))
                    .px_4()
                    .gap_2()
                    .border_t_1()
                    .border_color(rgb(BORDER))
                    .flex_shrink_0()
                    .child(minor(crate::tr!("並排查看重疊區間的同一位置，時間為取樣估計。", "重複区間の同じ位置を並べて表示します。時刻はサンプリングによる推定値です。", "Compare the same point in the overlap side by side. Times are estimated from samples.")).flex_1())
                    .children([crate::tr!("前段", "前半", "Start"), crate::tr!("中段", "中間", "Middle"), crate::tr!("後段", "後半", "End")].into_iter().enumerate().map(
                        |(k, label)| {
                            chip(("jump-pair", k), label, view.position == k).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.preview_group_match(tab, file, idx, k, cx)
                                },
                            ))
                        },
                    )),
            )
        }
        overlay().child(panel)
    }
}
