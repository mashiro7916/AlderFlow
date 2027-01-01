use super::*;
use super::dialogs::{
    modal_action, modal_backdrop, modal_close, modal_footer, modal_header, modal_surface, problem_banner,
};
use crate::ui::tags::{COLORS, Index, Item, Page, Panel};
use std::rc::Rc;

const GLYPH: &str = "\u{e8ec}";

fn dot(color: u32) -> Div {
    div().size(px(12.)).flex_shrink_0().rounded(px(6.)).bg(rgb(color))
}

fn tool(id: &'static str, glyph: &'static str, label: &'static str, color: u32) -> Stateful<Div> {
    line().id(id).keyboard_button().size(px(32.)).flex_shrink_0().justify_center().rounded_md()
        .cursor_pointer().hover(|d| d.bg(rgb(BORDER))).tooltip(tip(label))
        .child(icon(glyph, color, 15.))
}

fn back(cx: &Cx) -> Stateful<Div> {
    modal_action("tags-back", None)
        .child(crate::tr!("返回", "戻る", "Back"))
        .on_click(cx.listener(|this, _, w, cx| this.tag_page(Page::List, w, cx)))
}

impl Browser {
    fn tag_list(&self, index: &Index, panel: &Panel, cx: &Cx) -> Div {
        let n = panel.selection.len();
        let counts = index.counts(panel);
        let note = if n == 0 {
            crate::tr!(
                "點選標籤即可查看各資料夾中的項目。右鍵點選檔案或資料夾可加入標籤。",
                "タグを選ぶとフォルダーをまたいで一覧表示できます。項目を右クリックしてタグを付けます。",
                "Choose a tag to see items across folders. Right-click a file or folder to assign tags."
            ).to_owned()
        } else {
            crate::tf!(
                "已選取 {n} 個項目。點選標籤即可套用或移除，變更會立即儲存。",
                "{n} 項目を選択中。タグをクリックすると追加または解除され、すぐに保存されます。",
                "{n} selected. Click a tag to apply or remove it. Changes are saved immediately."
            )
        };
        let mut list = div().id("tags-list").w_full().flex_1().min_h_0().overflow_y_scroll()
            .px_3().pb_2();
        if index.tags().is_empty() {
            list = list.child(
                div().w_full().py_4().text_center().text_color(rgb(MUTED))
                    .child(crate::tr!("尚無標籤", "まだタグがありません", "No tags yet")),
            );
        }
        for (i, (&id, tag)) in index.tags().iter().enumerate() {
            let color = tag.color;
            let assigned = counts.get(&id).copied().unwrap_or(0);
            let all = n > 0 && assigned == n;
            let count = if n == 0 {
                tag.items.len().to_string()
            } else {
                format!("{assigned} / {n}")
            };
            let check = line().size(px(17.)).flex_shrink_0().justify_center()
                .rounded(px(4.)).border_1()
                .border_color(rgb(if assigned == 0 { CONTROL } else { TEAL }))
                .bg(rgb(if all { TEAL } else { PAPER }))
                .when(all, |d| d.child(icon("\u{e73e}", PAPER, 11.)))
                .when(assigned != 0 && !all, |d| d.child(div().w(px(9.)).h(px(2.)).bg(rgb(TEAL))));
            let action = if n == 0 {
                crate::tr!("檢視項目", "項目を表示", "View items")
            } else if all {
                crate::tr!("從選取項目移除此標籤", "選択項目からタグを外す", "Remove tag from selection")
            } else {
                crate::tr!("套用到全部選取項目", "選択したすべての項目に追加", "Apply to entire selection")
            };
            list = list.child(
                line().id(("tag-row", i)).w_full().h(px(44.)).gap_1().pr_1().rounded_md()
                    .hover(|d| d.bg(rgb(HOVER)))
                    .child(
                        line().id("tag-select").keyboard_button().h_full().flex_1().min_w_0().px_2().gap_3()
                            .cursor_pointer()
                            .tooltip(tip(format!("{} · {action}", tag.name)))
                            .when(n != 0, |d| d.child(check))
                            .child(dot(color))
                            .child(div().min_w_0().flex_1().truncate().child(tag.name.clone()))
                            .child(minor(count).flex_shrink_0())
                            .when(n == 0, |d| d.child(icon("\u{e76c}", MUTED, 12.)))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                if n == 0 {
                                    this.tag_page(Page::Files(id), w, cx);
                                } else {
                                    this.toggle_tag(id, cx);
                                }
                            })),
                    )
                    .child(
                        tool("tag-edit", "\u{e70f}", crate::tr!("編輯標籤", "タグを編集", "Edit tag"), SECONDARY)
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.tag_page(Page::Edit(Some(id), color), w, cx);
                            })),
                    )
                    .child(
                        tool("tag-delete", "\u{e74d}", crate::tr!("刪除標籤", "タグを削除", "Delete tag"), RED)
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.tag_page(Page::Delete(id), w, cx);
                            })),
                    ),
            );
        }
        div().size_full().flex().flex_col()
            .child(div().w_full().px(px(20.)).py_3().text_size(px(13.)).text_color(rgb(MUTED)).child(note))
            .child(list)
    }

    fn tagged_row(&self, row: usize, id: u64, item: &Item, cx: &Cx) -> Stateful<Div> {
        let path = item.path();
        let open = item.clone();
        let locate = item.clone();
        let folder = item.folder;
        let parent = path.parent().map(|p| p.display().to_string()).unwrap_or_default();
        line().id(("tagged-item", row)).w_full().h(px(54.)).pl(px(20.)).pr_3().gap_2()
            .hover(|d| d.bg(rgb(HOVER)))
            .child(
                line().id("tag-open").keyboard_button().h_full().min_w_0().flex_1().gap_3().cursor_pointer()
                    .tooltip(tip(path.display().to_string()))
                    .child(if folder { icon("\u{e8b7}", GOLD, 17.) } else { path_icon(&path) })
                    .child(
                        div().min_w_0().flex_1()
                            .child(div().truncate().text_ellipsis_middle().child(title(&path)))
                            .child(minor(parent).text_ellipsis_start()),
                    )
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if !open.current() {
                            this.problem = tags::unavailable();
                            cx.notify();
                            return;
                        }
                        if folder {
                            this.space_locate_path(open.path(), true, w, cx);
                        } else {
                            this.open_frequent(&open.path(), w, cx);
                        }
                    })),
            )
            .child(
                tool("tag-locate", "\u{e838}", crate::tr!(
                    "開啟所在位置", "保存場所を開く", "Open file location"
                ), SECONDARY).on_click(cx.listener(move |this, _, w, cx| {
                    if !locate.current() {
                        this.problem = tags::unavailable();
                        cx.notify();
                        return;
                    }
                    this.space_locate_path(locate.path(), false, w, cx);
                })),
            )
            .child(
                tool("tag-unlink", "\u{e711}", crate::tr!(
                    "移除此標籤，保留原檔", "このタグだけを外す", "Remove this tag and keep the original"
                ), MUTED).on_click(cx.listener(move |this, _, _, cx| {
                    this.untag_item(id, &path, cx);
                })),
            )
    }

    fn tag_editor(&self, selected: u32, cx: &Cx) -> Div {
        let mut colors = line().w_full().gap_2().flex_wrap();
        let names = [
            crate::tr!("紅色", "赤", "Red"), crate::tr!("琥珀色", "琥珀色", "Amber"),
            crate::tr!("綠色", "緑", "Green"), crate::tr!("藍色", "青", "Blue"),
            crate::tr!("靛色", "藍色", "Indigo"), crate::tr!("紫色", "紫", "Purple"),
            crate::tr!("粉色", "ピンク", "Pink"), crate::tr!("灰色", "グレー", "Gray"),
        ];
        for (i, color) in COLORS.into_iter().enumerate() {
            colors = colors.child(
                line().id(("tag-color", i)).keyboard_button().size(px(32.)).justify_center()
                    .rounded(px(16.)).border_2()
                    .border_color(rgb(if color == selected { TEAL } else { PAPER }))
                    .cursor_pointer().hover(|d| d.bg(rgb(HOVER))).tooltip(tip(names[i]))
                    .child(dot(color).size(px(20.)).rounded(px(10.)))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if let Some(Modal::Tags(Panel { page: Page::Edit(_, current), .. })) = &mut this.dialog {
                            *current = color;
                            this.input.focus_handle(cx).focus(w, cx);
                            cx.notify();
                        }
                    })),
            );
        }
        let editor = div().size_full().id("tag-editor").overflow_y_scroll().p(px(20.))
            .child(minor(crate::tr!("標籤名稱", "タグ名", "Tag name")).mb_1())
            .child(
                line().h(px(40.)).w_full().px_2().border_1().rounded_md()
                    .border_color(rgb(if self.problem.is_empty() { TEAL } else { RED }))
                    .overflow_hidden().child(self.input.clone()),
            )
            .child(minor(crate::tr!("顏色", "色", "Color")).mt_4().mb_1())
            .child(colors);
        div().size_full().child(editor)
    }

    pub(super) fn tags_modal(&self, panel: &Panel, bounds: Size<Pixels>, cx: &Cx) -> Div {
        let is_edit = matches!(panel.page, Page::Edit(..));
        let compact = is_edit || matches!(panel.page, Page::Delete(_));
        let heading = match panel.page {
            Page::Edit(None, _) => crate::tr!("新增標籤", "新しいタグ", "New tag"),
            Page::Edit(Some(_), _) => crate::tr!("編輯標籤", "タグを編集", "Edit tag"),
            Page::Delete(_) => crate::tr!("刪除標籤？", "タグを削除しますか？", "Delete tag?"),
            _ => crate::tr!("檔案標籤", "ファイルタグ", "File tags"),
        };
        let mut header = modal_header(GLYPH, heading, TEAL);
        let mut footer = modal_footer();
        let index = self.tags.index();
        let body = match (&index, panel.page) {
            (None, _) => div(),
            (Some(index), Page::List) => {
                let color = COLORS[index.tags().len() % COLORS.len()];
                footer = footer
                    .child(modal_action("tags-add", None)
                        .child(icon("\u{e710}", SECONDARY, 14.))
                        .child(crate::tr!("新增標籤", "新しいタグ", "New tag"))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.tag_page(Page::Edit(None, color), w, cx);
                        })))
                    .child(div().flex_1())
                    .child(modal_action("tags-done", Some(TEAL))
                        .child(crate::tr!("完成", "完了", "Done"))
                        .on_click(cx.listener(|this, _, w, cx| this.dismiss(w, cx))));
                self.tag_list(index, panel, cx)
            }
            (Some(_), Page::Edit(id, color)) => {
                let label = if id.is_none() && !panel.selection.is_empty() {
                    crate::tr!("建立並套用", "作成して適用", "Create and apply")
                } else {
                    crate::tr!("儲存", "保存", "Save")
                };
                footer = footer.child(back(cx))
                    .child(modal_action("tags-save", Some(TEAL)).child(label)
                        .on_click(cx.listener(|this, _, w, cx| this.submit_tag(w, cx))));
                self.tag_editor(color, cx)
            }
            (Some(index), Page::Delete(id)) => {
                footer = footer.child(back(cx))
                    .child(modal_action("tags-delete", Some(RED))
                        .child(crate::tr!("刪除標籤", "タグを削除", "Delete tag"))
                        .on_click(cx.listener(move |this, _, w, cx| this.delete_tag(id, w, cx))));
                let name = index.tags().get(&id).map(|t| t.name.as_str()).unwrap_or("");
                div().size_full().p(px(20.))
                    .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(name.to_owned()))
                    .child(div().mt_2().text_color(rgb(SECONDARY)).child(crate::tr!(
                        "此標籤會從所有項目移除，檔案和資料夾會保留。",
                        "すべての項目からこのタグを外します。ファイルとフォルダーは残ります。",
                        "This removes the tag from all items. Files and folders will be kept."
                    )))
            }
            (Some(index), Page::Files(id)) => {
                footer = footer.child(back(cx));
                let mut content = div().size_full();
                if let Some(tag) = index.tags().get(&id) {
                    header = header.child(dot(tag.color))
                        .child(div().min_w_0().truncate().child(tag.name.clone()))
                        .child(minor(tag.items.len().to_string()).flex_shrink_0());
                    if !tag.items.is_empty() {
                        let snapshot = Rc::clone(index);
                        content = content.child(uniform_list(
                            ("tag-files", id as usize), tag.items.len(),
                            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                                range.filter_map(|i| {
                                    let item = snapshot.tags().get(&id)?.items.get(i)?;
                                    Some(this.tagged_row(i, id, item, cx))
                                }).collect::<Vec<_>>()
                            }),
                        ).size_full());
                    } else {
                        content = content.child(div().p_4().child(minor(crate::tr!(
                            "尚未加入任何項目", "項目がありません", "No items with this tag"
                        ))));
                    }
                } else {
                    content = content.child(div().p_4().child(minor(crate::tr!(
                        "此標籤已移除", "このタグは削除されました", "This tag was deleted"
                    ))));
                }
                content
            }
        };
        header = header.child(div().flex_1()).child(modal_close("close-tags", cx));
        let height = if compact { 328. } else { 530. };
        modal_backdrop().child(
            modal_surface()
                .w((bounds.width - px(32.)).min(px(if compact { 450. } else { 640. })))
                .h((bounds.height - px(32.)).min(px(height + if self.problem.is_empty() { 0. } else { 76. })))
                .text_color(rgb(INK)).text_size(px(14.))
                .child(header)
                .child(div().flex_1().min_h_0().overflow_hidden().child(body))
                .when(!self.problem.is_empty(), |d| {
                    d.child(problem_banner("tags-error", self.problem.clone()))
                })
                .child(footer),
        )
    }
}
