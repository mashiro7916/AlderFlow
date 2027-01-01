//! The popup and the pinned sidebar share a tree. Children enter the arena in contiguous
//! ranges, so expanding or closing a branch never invalidates other row IDs.
use super::*;
use std::ops::Range;

mod dock;
mod panel;
mod search;
pub(in crate::ui) use dock::{Dock, TreePrefs};

enum Children {
    Unknown,
    Loading,
    Ready(Range<usize>),
    Failed(String),
}

struct Node {
    path: PathBuf,
    parent: Option<usize>,
    expanded: bool,
    children: Children,
}

impl Node {
    fn new(path: PathBuf, parent: Option<usize>) -> Self {
        Self {
            path,
            parent,
            expanded: false,
            children: Children::Unknown,
        }
    }
}

pub(in crate::ui) struct FolderTree {
    nodes: Vec<Node>,
    visible: Vec<usize>,
    selected: usize,
    scroll: UniformListScrollHandle,
    hidden: bool,
    archive: Option<Arc<crate::archive::Archive>>,
    cancel: Arc<AtomicBool>,
    restore: HashSet<PathBuf>,
    reveal: Option<PathBuf>,
}

impl Drop for FolderTree {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

enum TreeEvent {
    Close,
    Open(PathBuf),
    Pin,
}
impl EventEmitter<TreeEvent> for FolderTree {}

impl Browser {
    pub(in crate::ui) fn show_folder_tree(&mut self, root: PathBuf, w: &mut Window, cx: &mut Cx) {
        let p = self.active;
        let hidden = self.hidden;
        let archive = self
            .tab()
            .archive
            .clone()
            .filter(|a| root.starts_with(&a.path));
        let tree = cx.new(|cx| FolderTree::new(root, hidden, archive, None, cx));
        cx.subscribe_in(&tree, w, move |this, tree, event, w, cx| {
            this.dismiss(w, cx);
            match event {
                TreeEvent::Open(path) => this.navigate(p, path.clone(), cx),
                TreeEvent::Pin => this.dock_tree(tree.clone(), cx),
                TreeEvent::Close => {}
            }
        })
        .detach();
        self.prompt(Modal::FolderTree(tree), w, cx);
    }
}

impl FolderTree {
    fn new(
        root: PathBuf,
        hidden: bool,
        archive: Option<Arc<crate::archive::Archive>>,
        expanded: Option<HashSet<PathBuf>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let open_root = expanded.as_ref().is_none_or(|set| set.contains(&root));
        let mut tree = Self {
            nodes: vec![Node::new(root, None)],
            visible: vec![0],
            selected: 0,
            scroll: UniformListScrollHandle::new(),
            hidden,
            archive,
            cancel: Arc::new(AtomicBool::new(false)),
            restore: expanded.unwrap_or_default(),
            reveal: None,
        };
        tree.restore.remove(&tree.nodes[0].path);
        if open_root {
            tree.expand(0, cx);
        }
        tree
    }

    fn expanded_paths(&self) -> HashSet<PathBuf> {
        self.restore
            .iter()
            .cloned()
            .chain(
                self.nodes
                    .iter()
                    .filter(|n| n.expanded)
                    .map(|n| n.path.clone()),
            )
            .collect()
    }

    // Descend one loaded level at a time. A later click supersedes an unfinished reveal.
    fn locate(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.reveal.clone() else {
            return;
        };
        let mut id = 0;
        let mut relayout = false;
        loop {
            let node = &self.nodes[id];
            if node.path == path {
                self.selected = id;
                self.reveal = None;
                if relayout {
                    self.rebuild();
                }
                if let Some(i) = self.visible.iter().position(|&n| n == id) {
                    self.scroll.scroll_to_item(i, ScrollStrategy::Nearest);
                }
                cx.notify();
                return;
            }
            if !path.starts_with(&node.path) {
                self.reveal = None;
                return;
            }
            if !node.expanded {
                self.nodes[id].expanded = true;
                relayout = true;
            }
            match &self.nodes[id].children {
                Children::Ready(r) => {
                    let Some(child) = r.clone().find(|&i| path.starts_with(&self.nodes[i].path))
                    else {
                        self.reveal = None;
                        break;
                    };
                    id = child;
                }
                Children::Unknown => {
                    self.expand(id, cx);
                    break;
                }
                Children::Loading => break,
                Children::Failed(_) => {
                    self.reveal = None;
                    break;
                }
            }
        }
        if relayout {
            self.rebuild();
            cx.notify();
        }
    }

    fn rebuild(&mut self) {
        let mut stack = vec![0];
        self.visible.clear();
        while let Some(id) = stack.pop() {
            self.visible.push(id);
            let node = &self.nodes[id];
            if node.expanded
                && let Children::Ready(children) = &node.children
            {
                stack.extend(children.clone().rev());
            }
        }
    }

    fn toggle(&mut self, id: usize, cx: &mut Context<Self>) {
        self.reveal = None;
        self.selected = id;
        let node = &mut self.nodes[id];
        if matches!(node.children, Children::Loading | Children::Ready(_)) {
            node.expanded = !node.expanded;
            self.rebuild();
            cx.notify();
            return;
        }
        self.expand(id, cx);
    }

    fn expand(&mut self, id: usize, cx: &mut Context<Self>) {
        let node = &mut self.nodes[id];
        node.expanded = true;
        node.children = Children::Loading;
        let path = node.path.clone();
        let archive = self.archive.clone();
        let hidden = self.hidden;
        let cancel = self.cancel.clone();
        let task = cx
            .background_spawn(async move { archive_ui::folders(&path, archive, hidden, &cancel) });
        cx.spawn(async move |tree, cx| {
            let result = task.await;
            let _ = tree.update(cx, |tree, cx| {
                let children = match result {
                    Ok(paths) => {
                        let start = tree.nodes.len();
                        tree.nodes
                            .extend(paths.into_iter().map(|path| Node::new(path, Some(id))));
                        Children::Ready(start..tree.nodes.len())
                    }
                    Err(err) => Children::Failed(err),
                };
                let loaded = match &children {
                    Children::Ready(r) => r.clone(),
                    _ => 0..0,
                };
                tree.nodes[id].children = children;
                for child in loaded {
                    if tree.restore.remove(&tree.nodes[child].path) {
                        tree.expand(child, cx);
                    }
                }
                tree.rebuild();
                tree.locate(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn open(&self, cx: &mut Context<Self>) {
        cx.emit(TreeEvent::Open(self.nodes[self.selected].path.clone()));
    }

    pub(in crate::ui) fn key(&mut self, key: &str, held: bool, cx: &mut Context<Self>) {
        let id = self.selected;
        let node = &self.nodes[id];
        let row = self.visible.iter().position(|&i| i == id).unwrap_or(0);
        let next = match key {
            "up" => self.visible[row.saturating_sub(1)],
            "down" => self.visible[(row + 1).min(self.visible.len() - 1)],
            "home" => 0,
            "end" => *self.visible.last().unwrap(),
            "left"
                if !node.expanded
                    || matches!(node.children, Children::Failed(_))
                    || matches!(&node.children, Children::Ready(r) if r.is_empty()) =>
            {
                node.parent.unwrap_or(id)
            }
            "right" if node.expanded && !matches!(node.children, Children::Failed(_)) => {
                if let Children::Ready(r) = &node.children
                    && !r.is_empty()
                {
                    r.start
                } else {
                    id
                }
            }
            "left" | "right" | "space" if !held => return self.toggle(id, cx),
            "enter" if !held => return self.open(cx),
            "escape" => return cx.emit(TreeEvent::Close),
            _ => return,
        };
        self.selected = next;
        if let Some(row) = self.visible.iter().position(|&i| i == next) {
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    // Continue a vertical line through a subtree only if the ancestor has a later sibling.
    fn guides(&self, id: usize) -> Div {
        let mut column = id;
        let mut lines = Vec::new();
        while let Some(parent) = self.nodes[column].parent {
            let last =
                matches!(&self.nodes[parent].children, Children::Ready(r) if r.end == column + 1);
            let mut cell = div().relative().w(px(20.)).h_full().flex_shrink_0();
            if column == id || !last {
                cell = cell.child(
                    div()
                        .absolute()
                        .left(px(10.))
                        .top_0()
                        .w(px(1.))
                        .h(px(if last { 16. } else { 32. }))
                        .bg(rgb(BORDER)),
                );
            }
            if column == id {
                cell = cell.child(
                    div()
                        .absolute()
                        .left(px(10.))
                        .top(px(16.))
                        .w(px(10.))
                        .h(px(1.))
                        .bg(rgb(BORDER)),
                );
            }
            lines.push(cell);
            if lines.len() == 18 {
                break;
            }
            column = parent;
        }
        line()
            .h_full()
            .flex_shrink_0()
            .children(lines.into_iter().rev())
    }

    fn row(&self, id: usize, cx: &Context<Self>) -> Stateful<Div> {
        let node = &self.nodes[id];
        let selected = self.selected == id;
        let empty = matches!(&node.children, Children::Ready(r) if r.is_empty());
        let failed = matches!(node.children, Children::Failed(_));
        let accent = if selected { TEAL } else { MUTED };
        let mut arrow = line()
            .id(("tree-arrow", id))
            .size(px(24.))
            .flex_shrink_0()
            .rounded_md()
            .justify_center();
        if !empty {
            let glyph = if failed {
                "\u{e72c}"
            } else if node.expanded {
                "\u{e70d}"
            } else {
                "\u{e76c}"
            };
            arrow = arrow
                .cursor_pointer()
                .hover(|d| d.bg(rgb(BORDER)))
                .child(icon(
                    glyph,
                    if failed { RED } else { accent },
                    if failed { 13. } else { 10. },
                ))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle(id, cx);
                }));
        }
        let mut row = line()
            .id(("tree-node", id))
            .w_full()
            .h(px(32.))
            .pl_1()
            .pr_2()
            .rounded_md()
            .cursor_default()
            .text_size(px(13.))
            .when(selected, |d| d.bg(rgb(MINT)).text_color(rgb(TEAL)))
            .when(!selected, |d| d.hover(|d| d.bg(rgb(HOVER))))
            .when(id == 0 || selected, |d| d.font_weight(FontWeight::SEMIBOLD))
            .child(self.guides(id))
            .child(arrow)
            .child(icon(
                if node.expanded && !empty {
                    "\u{e838}"
                } else {
                    "\u{e8b7}"
                },
                GOLD,
                16.,
            ))
            .child(
                div()
                    .ml_2()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(title(&node.path)),
            )
            .tooltip(tip(node.path.to_string_lossy()))
            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.selected = id;
                if e.click_count() == 2 {
                    this.open(cx);
                }
                cx.notify();
            }));
        match &node.children {
            Children::Loading if node.expanded => row = row.child(minor(crate::tr!("讀取中…", "読み込み中…", "Loading…"))),
            Children::Ready(r) if r.is_empty() => row = row.child(minor(crate::tr!(
                "沒有子資料夾",
                "サブフォルダーはありません",
                "No subfolders"
            ))),
            Children::Failed(err) => {
                row = row.child(
                    line()
                        .id(("tree-error", id))
                        .flex_shrink_0()
                        .tooltip(tip(err.clone()))
                        .child(minor(crate::tr!(
                            "無法讀取，點左側重試",
                            "読み込み失敗。左の矢印で再試行",
                            "Can’t read. Click the arrow to retry"
                        )).text_color(rgb(RED))),
                );
            }
            _ => {}
        }
        row
    }
}

impl Render for FolderTree {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bounds = w.viewport_size();
        let root = self.nodes[0].path.to_string_lossy().into_owned();
        let selected = self.nodes[self.selected]
            .path
            .to_string_lossy()
            .into_owned();
        let list = uniform_list(
            "folder-tree-list",
            self.visible.len(),
            cx.processor(|this, range: Range<usize>, _, cx| {
                range
                    .filter_map(|row| this.visible.get(row).map(|&id| this.row(id, cx)))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full();

        let header = line()
            .w_full()
            .h(px(64.))
            .flex_shrink_0()
            .px_4()
            .gap_3()
            .child(
                line()
                    .size(px(32.))
                    .rounded(px(CONTROL_RADIUS))
                    .justify_center()
                    .bg(rgb(MINT))
                    .child(icon("\u{e8a9}", TEAL, 18.)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(17.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(crate::tr!("資料夾樹", "フォルダーツリー", "Folder tree")),
                    )
                    .child(minor(root).text_ellipsis_start()),
            )
            .child(
                line()
                    .id("tree-pin")
                    .h(px(32.))
                    .px_2()
                    .gap_2()
                    .flex_shrink_0()
                    .cursor_pointer()
                    .rounded_md()
                    .text_color(rgb(TEAL))
                    .text_size(px(13.))
                    .bg(rgb(MINT))
                    .hover(|d| d.opacity(0.82))
                    .child(icon("\u{e718}", TEAL, 14.))
                    .child(crate::tr!("固定到側欄", "サイドバーに固定", "Pin to sidebar"))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(TreeEvent::Pin))),
            )
            .child(
                line()
                    .id("tree-close")
                    .size(px(32.))
                    .cursor_pointer()
                    .rounded_md()
                    .justify_center()
                    .hover(|d| d.bg(rgb(HOVER)))
                    .tooltip(tip(crate::tr!("關閉　Esc", "閉じる　Esc", "Close   Esc")))
                    .child(icon("\u{e711}", MUTED, 13.))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(TreeEvent::Close))),
            );
        let footer = line()
            .w_full()
            .flex_shrink_0()
            .h(px(64.))
            .bg(rgb(SUBTLE))
            .px_4()
            .gap_3()
            .child(
                div()
                    .id("tree-selection")
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .tooltip(tip(selected.clone()))
                    .child(
                        div()
                            .truncate()
                            .text_ellipsis_start()
                            .text_size(px(13.))
                            .child(selected),
                    )
                    .child(minor(crate::tr!(
                        "方向鍵展開或收合，按 Enter 開啟",
                        "矢印キーで展開・折りたたみ、Enter で開く",
                        "Arrow keys to expand or collapse · Enter to open"
                    ))),
            )
            .child(
                line()
                    .id("tree-open")
                    .flex_shrink_0()
                    .h(px(32.))
                    .px_3()
                    .rounded_md()
                    .cursor_pointer()
                    .justify_center()
                    .gap_2()
                    .bg(rgb(TEAL))
                    .text_color(rgb(PAPER))
                    .text_size(px(13.))
                    .hover(|d| d.opacity(0.88))
                    .tooltip(tip(crate::tr!("開啟選取的資料夾　Enter", "選択したフォルダーを開く　Enter", "Open selected folder   Enter")))
                    .child(crate::tr!("開啟資料夾", "フォルダーを開く", "Open folder"))
                    .child(icon("\u{e72a}", PAPER, 13.))
                    .on_click(cx.listener(|this, _, _, cx| this.open(cx))),
            );
        div()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(12.))
            .shadow_md()
            .w((bounds.width * 0.80).min(px(780.)))
            .h((bounds.height * 0.80).min(px(710.)))
            .bg(rgb(PAPER))
            .border_1()
            .border_color(rgb(BORDER))
            .child(header)
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .min_h_0()
                    .overflow_hidden()
                    .p_2()
                    .bg(rgb(SOFT))
                    .border_y_1()
                    .border_color(rgb(BORDER))
                    .child(list),
            )
            .child(footer)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use super::{
        Arc, AtomicBool, Children, FolderTree, Node, Path, PathBuf, UniformListScrollHandle,
        archive_ui, fs,
    };

    #[test]
    fn collapsing_a_branch_keeps_its_siblings_and_cached_children() {
        let root = PathBuf::from(r"D:\專案");
        let mut tree = FolderTree {
            nodes: vec![
                Node::new(root.clone(), None),
                Node::new(root.join("影片"), Some(0)),
                Node::new(root.join("照片"), Some(0)),
                Node::new(root.join(r"影片\第一段"), Some(1)),
            ],
            visible: vec![],
            selected: 1,
            scroll: UniformListScrollHandle::new(),
            hidden: false,
            archive: None,
            cancel: Arc::new(AtomicBool::new(false)),
            restore: HashSet::new(),
            reveal: None,
        };
        tree.nodes[0].expanded = true;
        tree.nodes[0].children = Children::Ready(1..3);
        tree.nodes[1].expanded = true;
        tree.nodes[1].children = Children::Ready(3..4);
        tree.rebuild();
        assert_eq!(tree.visible, [0, 1, 3, 2]);
        tree.nodes[1].expanded = false;
        tree.rebuild();
        assert_eq!(tree.visible, [0, 1, 2]);
        tree.nodes[1].expanded = true;
        tree.rebuild();
        assert_eq!(tree.visible, [0, 1, 3, 2]);
        assert_eq!(tree.nodes[tree.visible[2]].path, root.join(r"影片\第一段"));
    }

    #[test]
    fn folder_navigation_reads_one_level_in_natural_order() {
        let exe = std::env::current_exe().unwrap();
        let root = exe
            .parent()
            .unwrap()
            .join(format!("nav-test-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let early = root.join("Folder2");
        let late = root.join("Folder10");
        let sub = early.join("下一層");
        let file = root.join("非資料夾.txt");
        for path in [&late, &early, &sub] {
            fs::create_dir(path).unwrap();
        }
        fs::write(&file, b"").unwrap();
        let cancel = AtomicBool::new(false);
        let list = |p: &Path| archive_ui::folders(p, None, false, &cancel).unwrap();
        assert_eq!(list(&root), [early.clone(), late.clone()]);
        assert_eq!(list(&early), [sub.clone()]);
        assert!(list(&sub).is_empty());
        fs::remove_file(file).unwrap();
        for path in [&sub, &early, &late, &root] {
            fs::remove_dir(path).unwrap();
        }
    }
}
