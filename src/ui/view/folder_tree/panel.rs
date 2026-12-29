//! File-pane sidebar for the same lazy tree used by the folder dialog.
use super::*;

#[derive(Clone, Copy)]
enum Tool {
    Follow,
    Here,
    Reload,
    Close,
    New,
    Rename,
    Clear,
}

impl Browser {
    pub(in crate::ui) fn rail_width(&self, width: f32) -> f32 {
        if self.tree_dock.visible && !self.space.visible && !self.single && width < 1060. {
            0.
        } else {
            sidebar_width(width)
        }
    }

    pub(in crate::ui) fn dock_width(&self, width: f32) -> f32 {
        if !self.tree_dock.visible || self.space.visible {
            return 0.;
        }
        let available = width - self.rail_width(width) - if self.single { 360. } else { 560. };
        self.tree_dock
            .width
            .clamp(220., available.clamp(220., 560.))
    }

    pub(in crate::ui) fn resize_tree(&mut self, e: &MouseMoveEvent, w: &Window, cx: &mut Cx) {
        let Some((x, width)) = self.tree_dock.resize else {
            return;
        };
        if !e.dragging() {
            self.tree_dock.resize = None;
            return;
        }
        self.tree_dock.width = width + f32::from(e.position.x - x);
        self.tree_dock.width = self.dock_width(f32::from(w.viewport_size().width));
        cx.notify();
    }

    pub(in crate::ui) fn end_tree_resize(&mut self) {
        self.tree_dock.resize = None;
    }

    pub(in crate::ui) fn tree_link(&self, cx: &Cx) -> Stateful<Div> {
        let active = self.tree_dock.visible;
        line()
            .id("toggle-folder-tree")
            .w_full()
            .h(px(36.))
            .flex_shrink_0()
            .rounded_md()
            .gap(px(10.))
            .pl(px(12.))
            .pr_2()
            .text_size(px(13.))
            .cursor_pointer()
            .when(active, |d| d.bg(rgb(MINT)).text_color(rgb(TEAL)))
            .when(!active, |d| d.hover(|d| d.bg(rgb(HOVER))))
            .child(icon("\u{e8a9}", if active { TEAL } else { MUTED }, 16.))
            .child(div().flex_1().child(crate::tr!("資料夾樹", "フォルダーツリー", "Folder tree")))
            .child(icon(
                if active { "\u{e76b}" } else { "\u{e76c}" },
                MUTED,
                10.,
            ))
            .tooltip(tip(if active {
                crate::tr!("收合資料夾樹", "フォルダーツリーを閉じる", "Collapse folder tree")
            } else {
                crate::tr!("在側欄顯示資料夾樹", "サイドバーにフォルダーツリーを表示", "Show folder tree in sidebar")
            }))
            .on_click(cx.listener(|this, _, w, cx| this.toggle_dock(w, cx)))
    }

    fn tree_tool(&self, tool: Tool, enabled: bool, cx: &Cx) -> Stateful<Div> {
        let (id, glyph, label) = match tool {
            Tool::Follow => (
                "follow",
                "\u{e707}",
                if self.tree_dock.follow {
                    crate::tr!("跟隨目前位置（已開啟）", "現在の場所に追従（オン）", "Follow location (on)")
                } else {
                    crate::tr!("跟隨目前位置（已關閉）", "現在の場所に追従（オフ）", "Follow location (off)")
                },
            ),
            Tool::Here => ("use-current", "\u{e81d}", crate::tr!(
                "將目前開啟的資料夾設為根目錄",
                "現在のフォルダーをルートに設定",
                "Set current folder as root"
            )),
            Tool::Reload => ("reload", "\u{e72c}", crate::tr!("重新整理資料夾樹", "フォルダーツリーを更新", "Refresh folder tree")),
            Tool::Close => ("hide", "\u{e711}", crate::tr!("收合資料夾樹", "フォルダーツリーを閉じる", "Collapse folder tree")),
            Tool::New => ("new", "\u{e8f4}", crate::tr!(
                "在選取的資料夾內新增資料夾",
                "選択したフォルダー内にフォルダーを作成",
                "Create a folder in the selected folder"
            )),
            Tool::Rename => ("rename", "\u{e8ac}", crate::tr!(
                "重新命名選取的資料夾",
                "選択したフォルダーの名前を変更",
                "Rename selected folder"
            )),
            Tool::Clear => ("clear", "\u{e711}", crate::tr!("清除搜尋", "検索をクリア", "Clear search")),
        };
        let active = matches!(tool, Tool::Follow) && self.tree_dock.follow;
        line()
            .id(format!("tree-tool-{id}"))
            .size(px(28.))
            .flex_shrink_0()
            .justify_center()
            .rounded_md()
            .tooltip(tip(label))
            .when(active, |d| d.bg(rgb(MINT)))
            .child(icon(
                glyph,
                if active {
                    TEAL
                } else if enabled {
                    INK
                } else {
                    DIM
                },
                14.,
            ))
            .when(enabled, |d| {
                d.cursor_pointer()
                    .hover(|d| d.bg(rgb(HOVER)))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.activate(this.active, w, cx);
                        match tool {
                            Tool::Follow => {
                                this.tree_dock.toggle_follow();
                            }
                            Tool::Here => this.use_current_root(cx),
                            Tool::Reload => this.refresh_tree(None, cx),
                            Tool::Close => this.toggle_dock(w, cx),
                            Tool::Clear => this.clear_tree_search(cx),
                            Tool::New | Tool::Rename => {
                                let Some(t) = &this.tree_dock.tree else {
                                    return;
                                };
                                let t = t.read(cx);
                                if t.archive.is_some() {
                                    return;
                                }
                                let path = t.nodes[t.selected].path.clone();
                                if matches!(tool, Tool::New) {
                                    this.prompt(Modal::Create(path), w, cx);
                                } else if path.parent().is_some() {
                                    this.prompt(Modal::Rename(path), w, cx);
                                }
                            }
                        }
                        cx.notify();
                    }))
            })
    }

    fn dock_row(&self, row: usize, width: f32, cx: &Cx) -> Option<Stateful<Div>> {
        let handle = self.tree_dock.tree.as_ref()?;
        let t = handle.read(cx);
        let from_search = self.tree_dock.matches.is_some();
        let (id, path, indent, arrow, selected, expanded, loading, error) =
            if let Some(m) = &self.tree_dock.matches {
                (
                    row,
                    m.paths.get(row)?.clone(),
                    0.,
                    None,
                    false,
                    false,
                    false,
                    None,
                )
            } else {
                let id = *t.visible.get(row)?;
                let n = t.nodes.get(id)?;
                let mut indent: f32 = 0.;
                let mut parent = n.parent;
                let max_indent = (width * 0.35).clamp(56., 144.);
                while let Some(p) = parent {
                    indent += 14.;
                    if indent >= max_indent {
                        break;
                    }
                    parent = t.nodes[p].parent;
                }
                let arrow = match &n.children {
                    Children::Ready(r) if r.is_empty() => None,
                    Children::Failed(_) => Some("\u{e72c}"),
                    _ if n.expanded => Some("\u{e70d}"),
                    _ => Some("\u{e76c}"),
                };
                let error = match &n.children {
                    Children::Failed(s) => Some(s.clone()),
                    _ => None,
                };
                (
                    id,
                    n.path.clone(),
                    indent,
                    arrow,
                    t.selected == id,
                    n.expanded,
                    n.expanded && matches!(n.children, Children::Loading),
                    error,
                )
            };
        let mut button = line()
            .id(("dock-arrow", id))
            .w(px(20.))
            .h_full()
            .flex_shrink_0()
            .justify_center();
        if let Some(glyph) = arrow {
            let tree = handle.clone();
            button = button
                .cursor_pointer()
                .rounded_md()
                .hover(|d| d.bg(rgb(BORDER)))
                .child(icon(glyph, if error.is_some() { RED } else { MUTED }, 11.))
                .on_click(cx.listener(move |this, _, w, cx| {
                    cx.stop_propagation();
                    this.activate(this.active, w, cx);
                    tree.update(cx, |tree, cx| tree.toggle(id, cx));
                }));
        }
        let link = path.clone();
        let tip_text = match error {
            Some(s) => crate::tf!("{}\n{s}　點箭頭重試", "{}\n{s}　矢印をクリックして再試行", "{}\n{s} · Click the arrow to retry", path.display()),
            None => path.display().to_string(),
        };
        let mut label = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(div().truncate().child(title(&path)));
        if from_search {
            let parent = path.parent().unwrap_or(&path);
            label = label.child(minor(parent.display().to_string()).text_ellipsis_start());
        }
        let line = line()
            .id(("dock-folder", id))
            .w_full()
            .h(px(if from_search { 48. } else { 32. }))
            .rounded_md()
            .cursor_pointer()
            .pl(px(3. + indent))
            .pr_2()
            .text_size(px(13.))
            .when(selected, |d| {
                d.bg(rgb(MINT))
                    .text_color(rgb(TEAL))
                    .font_weight(FontWeight::SEMIBOLD)
            })
            .when(!selected, |d| d.hover(|d| d.bg(rgb(HOVER))))
            .when(!from_search, |d| d.child(button))
            .child(icon(if expanded { "\u{e838}" } else { "\u{e8b7}" }, GOLD, 15.).mr(px(6.)))
            .child(label)
            .when(loading, |d| d.child(minor("…")))
            .tooltip(tip(tip_text))
            .on_click(cx.listener(move |this, _, w, cx| {
                cx.stop_propagation();
                this.open_tree_path(link.clone(), w, cx);
            }));
        Some(self.file_target(
            line,
            self.active,
            &path,
            Place::Tree,
            t.archive.is_some(),
            cx,
        ))
    }

    pub(in crate::ui) fn tree_panel(&self, width: f32, cx: &Cx) -> Div {
        let Some(handle) = &self.tree_dock.tree else {
            return div();
        };
        let tree = handle.read(cx);
        let root = &tree.nodes[0].path;
        let target = &tree.nodes[tree.selected].path;
        let read_only = tree.archive.is_some();
        let searching = self.tree_dock.matches.is_some();
        let (len, scroll) = match &self.tree_dock.matches {
            Some(m) => (m.paths.len(), &m.scroll),
            None => (tree.visible.len(), &tree.scroll),
        };
        let list = uniform_list(
            if searching {
                "dock-search-list"
            } else {
                "dock-tree-list"
            },
            len,
            cx.processor(move |this, range: Range<usize>, _, cx| {
                range
                    .filter_map(|i| this.dock_row(i, width, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(scroll)
        .size_full();
        let header = line()
            .w_full()
            .h(px(TAB_STRIP_H))
            .bg(rgb(CHROME))
            .px_2()
            .flex_shrink_0()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(crate::tr!("資料夾樹", "フォルダーツリー", "Folder tree")),
            )
            .child(self.tree_tool(Tool::Follow, true, cx))
            .child(self.tree_tool(
                Tool::Here,
                !self.tab().busy && self.tab().error.is_none(),
                cx,
            ))
            .child(self.tree_tool(Tool::Reload, true, cx))
            .child(self.tree_tool(Tool::Close, true, cx));
        let root_label = line()
            .id("dock-root-label")
            .px_3()
            .py_2()
            .w_full()
            .flex_shrink_0()
            .gap(px(6.))
            .tooltip(tip(root.to_string_lossy()))
            .child(icon("\u{e718}", TEAL, 12.))
            .child(
                minor(root.display().to_string())
                    .flex_1()
                    .min_w_0()
                    .text_ellipsis_start(),
            );
        let search = line()
            .mx_2()
            .mb_2()
            .px_2()
            .h(px(32.))
            .gap_2()
            .flex_shrink_0()
            .rounded_md()
            .border_1()
            .border_color(rgb(if searching { ACTIVE_LINE } else { CONTROL }))
            .bg(rgb(PAPER))
            .child(icon("\u{e721}", MUTED, 13.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(self.tree_dock.input.clone()),
            )
            .when(searching, |d| {
                d.child(self.tree_tool(Tool::Clear, true, cx))
            });
        let mut body = div()
            .flex()
            .flex_col()
            .h_full()
            .min_w_0()
            .flex_1()
            .overflow_hidden()
            .bg(rgb(SUBTLE))
            .child(header)
            .child(root_label)
            .child(search);
        if let Some(m) = &self.tree_dock.matches {
            body = body.child(minor(m.status.clone()).px_3().pb_2().flex_shrink_0());
        }
        body = body.child(
            div()
                .flex_1()
                .min_h_0()
                .px_1()
                .overflow_hidden()
                .child(list),
        );
        if !searching {
            let caption = if read_only {
                crate::tr!("壓縮檔內唯讀", "圧縮ファイル内は読み取り専用", "Archive is read-only").to_owned()
            } else {
                title(target)
            };
            let footer = line()
                .id("tree-selection-tools")
                .h(px(36.))
                .px_2()
                .gap(px(4.))
                .w_full()
                .flex_shrink_0()
                .border_t_1()
                .border_color(rgb(BORDER))
                .tooltip(tip(target.to_string_lossy()))
                .child(icon("\u{e8b7}", GOLD, 14.))
                .child(minor(caption).flex_1().min_w_0())
                .when(!read_only, |d| {
                    d.child(self.tree_tool(Tool::New, true, cx))
                        .child(self.tree_tool(Tool::Rename, target.parent().is_some(), cx))
                });
            body = body.child(footer);
        }
        let splitter = div()
            .id("tree-resize")
            .w(px(5.))
            .h_full()
            .flex_shrink_0()
            .cursor(CursorStyle::ResizeLeftRight)
            .bg(rgb(SUBTLE))
            .border_r_1()
            .border_color(rgb(BORDER))
            .hover(|d| d.bg(rgb(TEAL)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    this.tree_dock.resize = Some((e.position.x, width));
                    cx.stop_propagation();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.end_tree_resize()),
            );
        line()
            .w(px(width))
            .flex_shrink_0()
            .h_full()
            .overflow_hidden()
            .child(body)
            .child(splitter)
    }
}
