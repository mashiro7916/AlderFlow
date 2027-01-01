use super::*;
use super::dialogs::{modal_action, modal_backdrop, modal_close, modal_footer, modal_header, modal_surface, problem_banner};
use crate::ui::frequent::Ranking;

const ROW_H: f32 = 54.;
const GLYPH: &str = "\u{e734}";

fn caption() -> &'static str {
    crate::tr!("常用", "よく使うファイル", "Frequent")
}

fn heading(id: &'static str, label: &'static str, note: &'static str) -> Stateful<Div> {
    line()
        .id(id)
        .w_full()
        .h(px(ROW_H))
        .px(px(20.))
        .gap_3()
        .bg(rgb(SUBTLE))
        .text_size(px(13.))
        .text_color(rgb(SECONDARY))
        .child(div().font_weight(FontWeight::SEMIBOLD).flex_shrink_0().child(label))
        .child(minor(note).min_w_0().flex_1())
        .tooltip(tip(note))
}

fn row_button(id: &'static str, glyph: &'static str, label: &'static str, color: u32) -> Stateful<Div> {
    line()
        .id(id).keyboard_button()
        .size(px(32.))
        .flex_shrink_0()
        .justify_center()
        .rounded_md()
        .cursor_pointer()
        .hover(|d| d.bg(rgb(BORDER)))
        .tooltip(tip(label))
        .child(icon(glyph, color, 15.))
}

impl Browser {
    pub(super) fn frequent_link(&self, cx: &Cx) -> Stateful<Div> {
        line()
            .id("sidebar-frequent")
            .w_full()
            .h(px(32.))
            .flex_shrink_0()
            .pl(px(12.))
            .pr_2()
            .gap(px(10.))
            .rounded_md()
            .cursor_pointer()
            .text_size(px(13.))
            .text_color(rgb(INK))
            .hover(|d| d.bg(rgb(HOVER)))
            .child(icon(GLYPH, MUTED, 16.))
            .child(div().flex_1().min_w_0().truncate().child(caption()))
            .tooltip(tip(crate::tr!(
                "查看手動加入與經常使用的檔案",
                "固定したファイルとよく使うファイルを表示",
                "Show pinned and frequently used files"
            )))
            .on_click(cx.listener(|this, _, w, cx| this.show_frequent(w, cx)))
    }

    fn frequent_row(
        &self,
        index: usize,
        path: &Path,
        count: Option<u32>,
        pinned: bool,
        cx: &Cx,
    ) -> Stateful<Div> {
        let target = path.to_owned();
        let locate = target.clone();
        let pin = target.clone();
        let parent = path.parent().map(|p| p.display().to_string()).unwrap_or_default();
        let toggle = if pinned {
            row_button("unpin", "\u{e77a}", crate::tr!(
                "取消固定，檔案仍可能出現在排行中",
                "固定を解除します。利用回数によっては一覧に残ります",
                "Unpin this file. It may still appear in the ranking."
            ), GOLD)
        } else {
            row_button("pin", "\u{e718}", crate::tr!(
                "加入常用", "よく使うファイルに追加", "Add to Frequent"
            ), SECONDARY)
        };
        line()
            .id(("frequent-file", index))
            .w_full()
            .h(px(ROW_H))
            .pl(px(20.))
            .pr_3()
            .gap_2()
            .hover(|d| d.bg(rgb(HOVER)))
            .child(
                line()
                    .id("open").keyboard_button()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .gap_3()
                    .cursor_pointer()
                    .tooltip(tip(crate::tf!(
                        "開啟 {}", "{} を開く", "Open {}", path.display()
                    )))
                    .child(path_icon(path))
                    .child(
                        div().flex_1().min_w_0()
                            .child(div().truncate().text_ellipsis_middle().text_size(px(14.)).child(title(path)))
                            .child(minor(parent).text_ellipsis_start()),
                    )
                    .on_click(cx.listener(move |this, _, w, cx| this.open_frequent(&target, w, cx))),
            )
            .when_some(count, |d, n| {
                d.child(minor(crate::tf!("{n} 次", "{n} 回", "{n}×")).flex_shrink_0().text_color(rgb(SECONDARY)))
            })
            .child(
                row_button("locate", "\u{e838}", crate::tr!(
                    "開啟所在位置", "保存場所を開く", "Open file location"
                ), SECONDARY)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.space_locate_path(locate.clone(), false, w, cx);
                    })),
            )
            .child(toggle.on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_frequent(vec![pin.clone()], cx);
            })))
    }

    pub(super) fn frequent_modal(&self, ranking: &Arc<Ranking>, bounds: Size<Pixels>, cx: &Cx) -> Div {
        let saved = self.frequent_files.paths().len();
        let top = ranking.top(&self.frequent_files, self.prefs.frequent_limit);
        let show_ranking = !matches!(ranking.as_ref(), Ranking::Off);
        let rows = 1 + saved + show_ranking as usize + top.len();
        let expected = if matches!(ranking.as_ref(), Ranking::Loading) {
            rows + usize::from(self.prefs.frequent_limit)
        } else {
            rows
        };
        let height = (118. + ROW_H * expected as f32 + if self.problem.is_empty() { 0. } else { 76. })
            .clamp(240., 560.);
        let ranking = Arc::clone(ranking);
        let note = match ranking.as_ref() {
            Ranking::Off => "",
            Ranking::Loading => crate::tr!("正在讀取 Windows 紀錄…", "Windows の履歴を読み込み中…", "Reading Windows history…"),
            Ranking::Unavailable => crate::tr!(
                "無法讀取 Windows 紀錄，請稍後重新開啟常用。",
                "Windows の履歴を読み込めません。後でもう一度開いてください。",
                "Unable to read Windows history. Reopen Frequent to try again."
            ),
            Ranking::Ready { .. } if top.is_empty() => crate::tr!(
                "目前沒有其他檔案的紀錄。", "ほかのファイルの履歴はありません。", "No history for other files yet."
            ),
            Ranking::Ready { .. } => crate::tr!(
                "依 Windows 互動次數排序，已固定的檔案不重複顯示。",
                "Windows の操作回数順です。固定したファイルは除きます。",
                "Ranked by Windows interactions, excluding pinned files."
            ),
        };
        let list = uniform_list(
            "frequent-list",
            rows,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                let paths = this.frequent_files.paths();
                range.filter_map(|i| {
                    if i == 0 {
                        return Some(heading("pinned-heading", crate::tr!(
                            "手動加入", "固定済み", "Pinned"
                        ), crate::tr!(
                            "在檔案上按右鍵，選擇「加入常用」即可固定。",
                            "ファイルを右クリックし「よく使うファイルに追加」で固定できます。",
                            "Right-click a file and choose Add to Frequent to pin it here."
                        )));
                    }
                    if let Some(path) = paths.get(i - 1) {
                        return Some(this.frequent_row(i, path, ranking.count(path), true, cx));
                    }
                    if i == saved + 1 {
                        return Some(heading("ranked-heading", crate::tr!(
                            "常用排行", "利用回数順", "Most used"
                        ), note));
                    }
                    let file = top.get(i.checked_sub(saved + 2)?)?;
                    Some(this.frequent_row(i, &file.path, Some(file.count), false, cx))
                }).collect::<Vec<_>>()
            }),
        ).size_full();
        let header = modal_header(GLYPH, caption(), TEAL)
            .child(div().flex_1())
            .child(modal_close("close-frequent", cx));
        let footer = modal_footer()
            .child(minor(crate::tr!(
                "點選檔名開啟檔案", "ファイル名をクリックして開く", "Click a file name to open it"
            )).min_w_0().flex_1())
            .child(
                modal_action("frequent-settings", None)
                    .child(icon("\u{e713}", SECONDARY, 14.))
                    .child(crate::tr!("排行設定", "表示件数の設定", "Ranking settings"))
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.open_settings(SettingsPage::Browsing, w, cx);
                    })),
            );
        modal_backdrop().child(
            modal_surface()
                .w((bounds.width - px(32.)).min(px(720.)))
                .h((bounds.height - px(32.)).min(px(height)))
                .child(header)
                .child(div().flex_1().min_h_0().overflow_hidden().child(list))
                .when(!self.problem.is_empty(), |d| {
                    d.child(problem_banner("frequent-problem", self.problem.clone()))
                })
                .child(footer),
        )
    }
}
