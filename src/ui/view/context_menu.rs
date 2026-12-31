use super::*;

impl Browser {
    pub(super) fn popup(&self, at: Point<Pixels>, bounds: Size<Pixels>, cx: &Cx) -> Div {
        use Cmd::*;
        let in_archive = self.tab().archive.is_some();
        let context = self.menu.as_ref().filter(|_| !self.more_open);
        // Group by intent. Only show groups that apply to this location.
        let groups: &[&[Cmd]] = if context.is_some_and(|menu| menu.breadcrumb) {
            &[&[FolderTree]]
        } else if self.more_open {
            &[
                &[QuickFilter, Flat, Hidden, Pin, Swap, OtherHere],
                &[Workspaces, BrowseTags],
                &[FullPath, Compress, Extract, QueryLocks],
                &[Explorer],
            ]
        } else if in_archive && self.tab().selected.is_empty() {
            &[&[FolderTree, Extract], &[QuickFilter, SelectAll, Reload]]
        } else if in_archive {
            &[
                &[Open, FolderTree, NewFromSelection, Preview],
                &[Extract, ToOther],
                &[FullPath, SelectAll],
            ]
        } else if self.tab().selected.is_empty() {
            &[
                &[New, Paste, ShowBasket],
                &[FolderTree, Flat, QuickFilter, Search, SelectAll, Pin, OtherHere],
                &[Reload, Explorer],
            ]
        } else {
            &[
                &[Open, FolderTree, FlatFolder, NewFromSelection, Parent, Preview],
                &[Cut, Copy, CopyTree, FullPath, ToggleFrequent, EditTags, Collect, ToOther, MoveOther],
                &[Compress, Extract, QueryLocks],
                &[Rename, Delete, Properties],
            ]
        };
        let visible = |c: &Cmd| match c {
            FolderTree => context.is_some_and(|menu| menu.folder.is_some()),
            Swap | OtherHere | ToOther | MoveOther => !self.single,
            Flat => !in_archive,
            CopyTree | EditTags | BrowseTags | FlatFolder | ToggleFrequent | Extract | QueryLocks | NewFromSelection => self.can(*c),
            _ => true,
        };
        let groups: Vec<Vec<_>> = groups
            .iter()
            .map(|g| g.iter().copied().filter(visible).collect::<Vec<_>>())
            .filter(|g| !g.is_empty())
            .collect();
        let rows = groups.iter().map(Vec::len).sum::<usize>().max(1) as f32;
        let available = f32::from(bounds.height) - 16.;
        let chrome = 14. + groups.len().saturating_sub(1) as f32 * 9.;
        let row_h = ((available - chrome) / rows).floor().clamp(26., 32.);
        let height = (rows * row_h + chrome).min(available);
        let left = at.x.min(bounds.width - px(COMMAND_MENU_W + 8.)).max(px(8.));
        let top = at.y.min(bounds.height - px(height + 8.)).max(px(8.));
        let mut popup = div()
            .id("context-menu")
            .absolute()
            .left(left)
            .top(top)
            .w(px(COMMAND_MENU_W))
            .max_h(px(available))
            .overflow_y_scroll()
            .p(px(6.))
            .rounded_lg()
            .border_1()
            .border_color(rgb(BORDER))
            .bg(rgb(PAPER))
            .shadow_md()
            .occlude();
        for (group, cmds) in groups.into_iter().enumerate() {
            if group > 0 {
                popup = popup.child(div().h(px(1.)).my_1().mx_2().bg(rgb(BORDER)));
            }
            for cmd in cmds {
                let (symbol, label, key) = desc(cmd);
                let enabled = self.can(cmd);
                let col = if !enabled {
                    DIM
                } else if cmd == Delete {
                    RED
                } else {
                    INK
                };
                let (id, label) = if cmd == Hidden && self.hidden {
                    ui_label!("不顯示隱藏項目", "隠し項目を非表示", "Hide hidden items")
                } else if cmd == Hidden {
                    ui_label!("顯示隱藏項目", "隠し項目を表示", "Show hidden items")
                } else if in_archive && cmd == ToOther {
                    if self.active == 0 {
                        ui_label!("解壓縮至右欄", "右側に展開", "Extract to right pane")
                    } else {
                        ui_label!("解壓縮至左欄", "左側に展開", "Extract to left pane")
                    }
                } else if cmd == ToOther {
                    if self.active == 0 {
                        ui_label!("複製至右欄", "右側にコピー", "Copy to right")
                    } else {
                        ui_label!("複製至左欄", "左側にコピー", "Copy to left")
                    }
                } else if cmd == MoveOther {
                    if self.active == 0 {
                        ui_label!("移至右欄", "右側に移動", "Move to right")
                    } else {
                        ui_label!("移至左欄", "左側に移動", "Move to left")
                    }
                } else if in_archive && cmd == Extract && self.tab().selected.is_empty() {
                    ui_label!("全部解壓縮至…", "すべて展開…", "Extract all to…")
                } else if cmd == Pin && self.pins.contains(&self.tab().path) {
                    ui_label!("移除收藏", "お気に入りから削除", "Remove from favorites")
                } else if cmd == QuickFilter && self.tab().entries.filtering() {
                    ui_label!("清除快速篩選", "クイックフィルターを解除", "Clear quick filter")
                } else if cmd == Flat && self.tab().flat {
                    ui_label!("結束平面檢視", "フラット表示を終了", "Exit flat view")
                } else if cmd == ToggleFrequent && self.selection_is_frequent() {
                    ui_label!("從常用移除", "よく使うファイルから削除", "Remove from Frequent")
                } else if cmd == Rename && self.tab().selected.len() > 1 {
                    ui_label!("批次改名", "一括で名前を変更", "Batch rename")
                } else {
                    label
                };
                popup = popup.child(
                    line()
                        .id(id)
                        .rounded_md()
                        .h(px(row_h))
                        .gap(px(10.))
                        .px_2()
                        .text_size(px(13.))
                        .text_color(rgb(col))
                        .when(enabled, |d| {
                            d.cursor_pointer()
                                .hover(|d| {
                                    d.bg(rgb(if cmd == Delete { DANGER_WASH } else { HOVER }))
                                })
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    cx.stop_propagation();
                                    this.act(cmd, w, cx)
                                }))
                        })
                        .child(icon(symbol, if enabled { col } else { DISABLED }, 14.))
                        .child(div().min_w_0().flex_1().truncate().child(label))
                        .when(!key.is_empty(), |d| {
                            d.child(minor(key).font_family("Segoe UI").flex_shrink_0())
                        }),
                );
            }
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .on_any_mouse_down(cx.listener(|this, _, _, cx| {
                this.menu = None;
                this.more_open = false;
                cx.notify()
            }))
            .child(popup.on_any_mouse_down(|_, _, cx| cx.stop_propagation()))
    }
}
