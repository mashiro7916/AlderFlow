//! Pinned tree controller and window state. Only directory paths are persisted.
use super::*;
use std::time::Duration;

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub(in crate::ui) struct TreePrefs {
    root: Vec<u16>,
    expanded: Vec<Vec<u16>>,
    width: f32,
    follow: bool,
}

impl Default for TreePrefs {
    fn default() -> Self {
        Self {
            root: Vec::new(),
            expanded: Vec::new(),
            width: 280.,
            follow: true,
        }
    }
}

pub(super) struct Matches {
    pub(super) paths: Vec<PathBuf>,
    pub(super) status: String,
    pub(super) scroll: UniformListScrollHandle,
    cancel: Arc<AtomicBool>,
}

impl Drop for Matches {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub(in crate::ui) struct Dock {
    pub(super) tree: Option<Entity<FolderTree>>,
    pub(super) visible: bool,
    pub(super) width: f32,
    pub(super) resize: Option<(Pixels, f32)>,
    pub(super) follow: bool,
    pub(super) input: Entity<Input>,
    pub(super) matches: Option<Matches>,
    watch: Option<Subscription>,
    pub(super) last: Option<PathBuf>,
}

impl Dock {
    pub(in crate::ui) fn toggle_follow(&mut self) {
        self.follow = !self.follow;
        self.last = None;
    }

    pub(in crate::ui) fn new(w: &mut Window, cx: &mut Cx) -> Self {
        let input = cx.new(|cx| Input::new(String::new(), crate::tr!("搜尋子資料夾", "サブフォルダーを検索", "Search subfolders").into(), cx));
        cx.subscribe_in(&input, w, |this, input, event, w, cx| match event {
            InputEvent::Changed => this.find_tree(input.read(cx).value(), cx),
            InputEvent::Cancel => {
                this.clear_tree_search(cx);
                this.focus.focus(w, cx);
            }
            InputEvent::Submit => {
                if let Some(path) = this
                    .tree_dock
                    .matches
                    .as_ref()
                    .and_then(|m| m.paths.first())
                    .cloned()
                {
                    this.open_tree_path(path, w, cx);
                }
            }
        })
        .detach();
        Self {
            tree: None,
            visible: false,
            width: 280.,
            resize: None,
            follow: true,
            input,
            matches: None,
            watch: None,
            last: None,
        }
    }

    pub(in crate::ui) fn focused(&self, w: &Window, cx: &App) -> bool {
        self.visible && self.input.focus_handle(cx).is_focused(w)
    }

    pub(in crate::ui) fn snapshot(&self, cx: &App) -> TreePrefs {
        let mut prefs = TreePrefs {
            width: self.width,
            follow: self.follow,
            ..Default::default()
        };
        if self.visible
            && let Some(tree) = &self.tree
        {
            let tree = tree.read(cx);
            // Archive handles are only valid for the open archive session.
            if tree.archive.is_none() {
                prefs.root = tree.nodes[0].path.as_os_str().encode_wide().collect();
                prefs.expanded = tree
                    .expanded_paths()
                    .into_iter()
                    .map(|p| p.as_os_str().encode_wide().collect())
                    .collect();
            }
        }
        prefs
    }
}

impl Browser {
    pub(in crate::ui) fn restore_tree(&mut self, prefs: TreePrefs, cx: &mut Cx) {
        self.tree_dock.width = prefs.width.clamp(220., 560.);
        self.tree_dock.follow = prefs.follow;
        if prefs.root.is_empty() {
            return;
        }
        let path = PathBuf::from(OsString::from_wide(&prefs.root));
        if !path.is_absolute() {
            return;
        }
        let expanded = prefs
            .expanded
            .iter()
            .map(|s| PathBuf::from(OsString::from_wide(s)))
            .filter(|p| p.starts_with(&path))
            .collect();
        let tree = cx.new(|cx| FolderTree::new(path, self.hidden, None, Some(expanded), cx));
        self.dock_tree(tree, cx);
    }

    pub(super) fn dock_tree(&mut self, tree: Entity<FolderTree>, cx: &mut Cx) {
        self.clear_tree_search(cx);
        self.tree_dock.watch = Some(cx.observe(&tree, |_, _, cx| cx.notify()));
        self.tree_dock.tree = Some(tree);
        self.tree_dock.visible = true;
        self.tree_dock.last = None;
        cx.notify();
    }

    pub(super) fn use_current_root(&mut self, cx: &mut Cx) {
        let tab = self.tab();
        let path = tab.path.clone();
        let archive = tab.archive.clone().filter(|a| path.starts_with(&a.path));
        let tree = cx.new(|cx| FolderTree::new(path, self.hidden, archive, None, cx));
        self.dock_tree(tree, cx);
    }

    pub(super) fn toggle_dock(&mut self, w: &mut Window, cx: &mut Cx) {
        self.activate(self.active, w, cx);
        if self.tree_dock.visible {
            self.clear_tree_search(cx);
            self.tree_dock.visible = false;
            self.tree_dock.resize = None;
        } else if self.tree_dock.tree.is_some() {
            self.tree_dock.visible = true;
            self.tree_dock.last = None;
        } else {
            self.use_current_root(cx);
        }
        cx.notify();
    }

    pub(in crate::ui) fn sync_tree(&mut self, cx: &mut Cx) {
        if !self.tree_dock.visible || self.space.visible {
            return;
        }
        let Some(tree) = self.tree_dock.tree.clone() else {
            return;
        };
        if tree.read(cx).hidden != self.hidden {
            self.refresh_tree(None, cx);
            return;
        }
        if !self.tree_dock.follow || self.tree_dock.last.as_ref() == Some(&self.tab().path) {
            return;
        }
        let path = self.tab().path.clone();
        self.tree_dock.last = Some(path.clone());
        tree.update(cx, |tree, cx| {
            tree.reveal = path.starts_with(&tree.nodes[0].path).then_some(path);
            tree.locate(cx);
        });
    }

    pub(super) fn open_tree_path(&mut self, path: PathBuf, w: &mut Window, cx: &mut Cx) {
        self.activate(self.active, w, cx);
        self.clear_tree_search(cx);
        if let Some(tree) = &self.tree_dock.tree {
            tree.update(cx, |tree, cx| {
                tree.reveal = Some(path.clone());
                tree.locate(cx);
            });
        }
        self.tree_dock.last = Some(path.clone());
        self.navigate(self.active, path, cx);
    }

    pub(super) fn clear_tree_search(&mut self, cx: &mut Cx) {
        self.tree_dock.matches = None;
        self.tree_dock
            .input
            .update(cx, |field, cx| field.set(String::new(), cx));
        cx.notify();
    }

    fn find_tree(&mut self, query: String, cx: &mut Cx) {
        self.tree_dock.matches = None;
        cx.notify();
        let query = query.trim().to_owned();
        if query.is_empty() {
            return;
        }
        let Some(t) = &self.tree_dock.tree else {
            return;
        };
        let tree = t.read(cx);
        let root = tree.nodes[0].path.clone();
        let archive = tree.archive.clone();
        let hidden = self.hidden;
        let cancel = Arc::new(AtomicBool::new(false));
        self.tree_dock.matches = Some(Matches {
            paths: Vec::new(),
            status: crate::tr!("搜尋中…", "検索中…", "Searching…").into(),
            scroll: UniformListScrollHandle::new(),
            cancel: cancel.clone(),
        });
        let executor = cx.background_executor().clone();
        let token = cancel.clone();
        let task = cx.background_spawn(async move {
            executor.timer(Duration::from_millis(320)).await;
            if token.load(Ordering::Relaxed) {
                return Ok((Vec::new(), false));
            }
            search::find(root, archive, hidden, query, token)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                let Some(m) = &mut this.tree_dock.matches else {
                    return;
                };
                if !Arc::ptr_eq(&cancel, &m.cancel) {
                    return;
                }
                m.status = match result {
                    Ok((paths, more)) => {
                        m.paths = paths;
                        if more {
                            crate::tr!("只列出前 200 個資料夾", "先頭の 200 件のみ表示", "Showing the first 200 folders").into()
                        } else if m.paths.is_empty() {
                            crate::tr!("找不到符合的資料夾", "該当するフォルダーがありません", "No matching folders").into()
                        } else {
                            crate::tf!("找到 {} 個資料夾", "{} 件のフォルダーが見つかりました", "Folders found  {}", m.paths.len())
                        }
                    }
                    Err(message) => message,
                };
                cx.notify();
            });
        })
        .detach();
    }

    // Rebuild only the previously expanded branches. Use the Shell's actual paths
    // so a rename keeps the selected branch and its open descendants attached.
    pub(super) fn refresh_tree(&mut self, change: Option<&crate::history::Record>, cx: &mut Cx) {
        use crate::history::Kind;
        let Some(handle) = &self.tree_dock.tree else {
            return;
        };
        let old = handle.read(cx);
        let mut root = old.nodes[0].path.clone();
        let mut selected = old.nodes[old.selected].path.clone();
        let mut expanded = old.expanded_paths();
        let archive = old.archive.clone();
        if let Some(change) = change {
            if archive.is_some() {
                return;
            }
            let mut relevant = false;
            let known: HashSet<&Path> = old.nodes.iter().map(|n| n.path.as_path()).collect();
            for e in change.effects.iter().filter(|e| e.ok) {
                let from = e.source.as_deref();
                let to = e.target.as_deref();
                if !from
                    .into_iter()
                    .chain(to)
                    .any(|p| p.starts_with(&root) || root.starts_with(p))
                {
                    continue;
                }
                relevant = true;
                if change.kind == Kind::Folder
                    && let Some(path) = to
                {
                    if let Some(parent) = path.parent() {
                        expanded.insert(parent.to_owned());
                    }
                    selected = path.to_owned();
                }
                if matches!(change.kind, Kind::Rename | Kind::Move)
                    && let (Some(before), Some(after)) = (from, to)
                    && (root.starts_with(before)
                        || selected.starts_with(before)
                        || known.contains(before))
                {
                    let remap = |p: &mut PathBuf| {
                        if let Ok(rest) = p.strip_prefix(before) {
                            *p = if rest.as_os_str().is_empty() {
                                after.to_owned()
                            } else {
                                after.join(rest)
                            };
                        }
                    };
                    remap(&mut root);
                    remap(&mut selected);
                    expanded = expanded
                        .into_iter()
                        .map(|mut p| {
                            remap(&mut p);
                            p
                        })
                        .collect();
                    for tab in self.panels.iter_mut().flat_map(|p| &mut p.tabs) {
                        if tab.path.starts_with(before) {
                            remap(&mut tab.path);
                            tab.reset();
                        }
                    }
                }
            }
            if !relevant {
                return;
            }
        }
        let query = self.tree_dock.input.read(cx).value();
        let tree = cx.new(|cx| {
            let mut tree = FolderTree::new(root, self.hidden, archive, Some(expanded), cx);
            tree.reveal = Some(selected);
            tree.locate(cx);
            tree
        });
        let visible = self.tree_dock.visible;
        self.dock_tree(tree, cx);
        self.tree_dock.visible = visible;
        self.tree_dock.last = Some(self.tab().path.clone());
        if !query.is_empty() {
            self.tree_dock
                .input
                .update(cx, |f, cx| f.set(query.clone(), cx));
            self.find_tree(query, cx);
        }
    }

    pub(in crate::ui) fn tree_after_work(&mut self, recorded: bool, cx: &mut Cx) {
        if self.tree_dock.tree.is_none() {
            return;
        }
        let record = recorded.then(|| self.timeline.first().cloned()).flatten();
        self.refresh_tree(record.as_deref(), cx);
    }
}
