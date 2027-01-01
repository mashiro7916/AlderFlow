use super::*;
use super::dialogs::{
    modal_action, modal_backdrop, modal_close, modal_footer, modal_header, modal_surface, problem_banner,
};
use crate::ui::workspaces::{SavedLayout, WorkspacePage};

fn action(id: &'static str, glyph: &'static str, label: &'static str, color: u32) -> Stateful<Div> {
    line().id(id).keyboard_button().size(px(32.)).flex_shrink_0().justify_center()
        .rounded_md().cursor_pointer().hover(|d| d.bg(rgb(HOVER)))
        .tooltip(tip(label)).child(icon(glyph, color, 15.))
}

fn note(text: &'static str) -> Div {
    div().text_size(px(13.)).text_color(rgb(SECONDARY)).line_height(px(20.)).child(text)
}

fn saves() -> &'static str {
    crate::tr!(
        "儲存兩欄的分頁、排序、檢視方式、固定的資料夾樹及暫存籃路徑。變更後請按「更新」保存。",
        "両ペインのタブ、並び順、表示形式、固定ツリー、バスケットのパスを保存します。変更後は「更新」を押してください。",
        "Save tabs in both panes, sorting, views, the pinned folder tree and basket paths. Use Update to keep later changes."
    )
}

impl Browser {
    fn workspace_row(
        &self,
        index: Option<usize>,
        name: String,
        layout: &SavedLayout,
        cx: &Cx,
    ) -> Stateful<Div> {
        let open = crate::tr!("切換", "切り替え", "Switch");
        let mut row = line()
            .id(("workspace-row", index.map_or(0, |i| i + 1)))
            .w_full().px(px(14.)).h(px(68.)).gap_1().flex_shrink_0()
            .border_b_1().border_color(rgb(BORDER))
            .when(index.is_none(), |d| d.bg(rgb(SUBTLE)))
            .child(
                line().id("open").keyboard_button().flex_1().min_w_0().gap_3().px_2().py_1().rounded_md()
                    .cursor_pointer().hover(|d| d.bg(rgb(HOVER)))
                    .child(icon(if index.is_none() { "\u{e72b}" } else { "\u{e8a9}" }, TEAL, 17.))
                    .child(
                        div().flex_1().min_w_0().flex().flex_col().gap_1()
                            .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(name.clone()))
                            .child(minor(layout.summary())),
                    )
                    .child(div().text_size(px(13.)).text_color(rgb(TEAL)).flex_shrink_0().child(open))
                    .tooltip(tip(format!("{}\n{}", name, layout.location())))
                    .on_click(cx.listener(move |this, _, w, cx| this.switch_workspace(index, w, cx))),
            );
        if let Some(i) = index {
            row = row
                .child(
                    line().id("replace").keyboard_button().px_2().h(px(32.)).rounded_md().cursor_pointer()
                        .flex_shrink_0().text_size(px(13.)).hover(|d| d.bg(rgb(HOVER)))
                        .tooltip(tip(crate::tr!(
                            "改用目前的分頁和暫存籃",
                            "現在のタブとバスケットで更新",
                            "Update with the current tabs and basket"
                        )))
                        .child(crate::tr!("更新", "更新", "Update"))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.workspace_page(WorkspacePage::Update(i), w, cx)
                        })),
                )
                .child(action("rename", "\u{e8ac}", crate::tr!("重新命名", "名前の変更", "Rename"), SECONDARY)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.workspace_page(WorkspacePage::Rename(i), w, cx)
                    })))
                .child(action("remove", "\u{e74d}", crate::tr!("刪除工作空間", "ワークスペースを削除", "Delete workspace"), RED)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.workspace_page(WorkspacePage::Delete(i), w, cx)
                    })));
        }
        row
    }

    pub(super) fn workspace_modal(&self, bounds: Size<Pixels>, cx: &Cx) -> Div {
        use WorkspacePage::*;
        let page = self.workspaces.page;
        let listing = matches!(page, List);
        let tone = if matches!(page, Delete(_)) { RED } else { TEAL };
        let save = crate::tr!("儲存", "保存", "Save");
        let (heading, primary) = match page {
            List => (
                crate::tr!("工作空間", "ワークスペース", "Workspaces"),
                crate::tr!("儲存目前配置", "現在の配置を保存", "Save current layout"),
            ),
            Create => (crate::tr!("新增工作空間", "新しいワークスペース", "New workspace"), save),
            Rename(_) => (crate::tr!("重新命名工作空間", "ワークスペース名の変更", "Rename workspace"), save),
            Update(_) => (
                crate::tr!("更新工作空間", "ワークスペースを更新", "Update workspace"),
                crate::tr!("更新", "更新", "Update"),
            ),
            Delete(_) => (
                crate::tr!("刪除工作空間", "ワークスペースを削除", "Delete workspace"),
                crate::tr!("刪除", "削除", "Delete"),
            ),
        };
        let mut body = div().id("workspaces-body").min_h_0().w_full()
            .overflow_y_scroll().text_size(px(14.));
        let items = self.workspaces.items();
        if listing {
            body = body.child(div().p(px(18.)).child(note(saves())));
            if let Some(previous) = &self.workspaces.previous {
                body = body.child(self.workspace_row(
                    None,
                    crate::tr!("切換前的配置（暫存）", "切り替え前の配置（一時保存）", "Previous layout (temporary)").into(),
                    previous, cx,
                ));
            }
            if items.is_empty() {
                body = body.child(
                    div().p(px(24.)).child(note(crate::tr!(
                        "尚無已儲存的工作空間。將常用資料夾開好後，儲存目前配置即可隨時切換。",
                        "まだ保存されていません。よく使うフォルダーを開いて現在の配置を保存しましょう。",
                        "No saved workspaces yet. Open folders you use together and save the current layout."
                    ))),
                );
            }
            for (i, item) in items.iter().enumerate() {
                body = body.child(self.workspace_row(Some(i), item.name.clone(), &item.layout, cx));
            }
        } else if matches!(page, Create | Rename(_)) {
            body = body.p(px(20.)).child(minor(crate::tr!("工作空間名稱", "ワークスペース名", "Workspace name")))
                .child(
                    line().mt_1().h(px(40.)).w_full().px_2().border_1().rounded_md()
                        .overflow_hidden().border_color(rgb(if self.problem.is_empty() { TEAL } else { RED }))
                        .child(self.input.clone()),
                )
                .when(matches!(page, Create), |d| d.child(div().mt_3().child(note(saves()))));
        } else if let Update(i) | Delete(i) = page
            && let Some(item) = items.get(i)
        {
            let explanation = if matches!(page, Delete(_)) {
                crate::tr!(
                    "只刪除此工作空間，保留目前的分頁、暫存籃及所有原始檔案。",
                    "このワークスペースのみ削除します。現在のタブ、バスケット、元のファイルは残ります。",
                    "Delete only this workspace. Current tabs, the basket and all original files will be kept."
                )
            } else {
                crate::tr!(
                    "要用目前的分頁、檢視、資料夾樹和暫存籃覆蓋這份配置嗎？",
                    "現在のタブ、表示形式、フォルダーツリー、バスケットでこの配置を上書きしますか？",
                    "Replace this layout with your current tabs, views, folder tree and basket?"
                )
            };
            body = body.p(px(20.))
                .child(div().id("workspace-name").truncate().font_weight(FontWeight::SEMIBOLD)
                    .tooltip(tip(item.name.clone())).child(item.name.clone()))
                .child(minor(item.layout.summary()).mt_1())
                .child(div().mt_3().child(note(explanation)));
        }
        let header = modal_header("\u{e8a9}", heading, tone)
            .child(div().flex_1()).child(modal_close("workspace-close", cx));
        let footer = modal_footer()
            .child(modal_action("workspace-cancel", None)
                .child(if listing { crate::tr!("關閉", "閉じる", "Close") } else { crate::tr!("取消", "キャンセル", "Cancel") })
                .on_click(cx.listener(move |this, _, w, cx| {
                    if listing { this.dismiss(w, cx) } else { this.workspace_page(List, w, cx) }
                })))
            .child(modal_action("workspace-primary", Some(tone))
                .child(primary)
                .on_click(cx.listener(move |this, _, w, cx| {
                    if listing { this.workspace_page(Create, w, cx) } else { this.submit_workspace(w, cx) }
                })));
        modal_backdrop().child(
            modal_surface()
                .w((bounds.width - px(40.)).min(px(if listing { 624. } else { 492. })))
                .max_h((bounds.height - px(40.)).min(px(590.)))
                .child(header)
                .child(body)
                .when(!self.problem.is_empty(), |d| {
                    d.child(problem_banner("workspace-problem", self.problem.clone()))
                })
                .child(footer),
        )
    }
}
