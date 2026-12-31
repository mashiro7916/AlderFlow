//! Command availability and dispatch for the active file pane.
use super::*;

mod dialogs;
mod keyboard;
mod navigation;
mod preview;

impl Browser {
    pub(super) fn start_job(&mut self, job: Work) {
        self.queue_work(job, None);
    }

    pub(super) fn transfer_files(&mut self, paths: Vec<PathBuf>, dest: PathBuf, moving: bool) {
        let job = if moving {
            Job::Move(paths, dest)
        } else {
            Job::Copy(paths, dest)
        };
        self.start_job(Work::Shell(job));
    }

    fn choose_tree_copy(&mut self, cx: &mut Cx) {
        // Freeze the list before opening the picker. A scan can finish while it is open.
        let root = self.tab().path.clone();
        let paths = self.tab().paths();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(crate::tr!(
                "選擇位置並建立副本資料夾",
                "保存先を選んでコピーフォルダーを作成",
                "Choose where to create the copied folder"
            ).into()),
        });
        cx.spawn(async move |this, cx| {
            let choice = picker.await;
            let _ = this.update(cx, |this, cx| {
                match choice {
                    Ok(Ok(Some(folders))) => {
                        if let Some(dest) = folders.into_iter().next() {
                            this.start_job(Work::CopyTree { paths, root, dest });
                        }
                    }
                    Ok(Ok(None)) => return,
                    _ => this.error(crate::tr!(
                        "無法開啟資料夾選擇視窗", "保存先を選択できません。", "Could not open the folder picker."
                    )),
                }
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn can(&self, c: Cmd) -> bool {
        use Cmd::*;
        if self.space.visible && c == Collect {
            return false;
        }
        let t = self.tab();
        let n = t.selected.len();
        let archive = t.archive.is_some();
        let other = self.panels[1 - self.active].tab();
        if archive
            && matches!(
                c,
                Rename
                    | Copy
                    | Cut
                    | Delete
                    | Collect
                    | New
                    | Paste
                    | Properties
                    | MoveOther
                    | Compress
                    | QueryLocks
                    | Explorer
                    | Search
            )
        {
            return false;
        }
        match c {
            QuickFilter => !self.space.visible && (t.entries.filtering() || t.error.is_none()),
            Flat => !archive && !self.space.visible && (t.flat || (t.error.is_none() && !t.busy)),
            CopyTree => !archive && !self.space.visible && t.flat && n > 0
                && t.selected.iter().all(|&i| t.entries.get(i).is_some_and(|e| !e.dir)),
            FlatFolder => !archive && !self.space.visible && n == 1
                && t.selected.first().is_some_and(|&i| t.entries.get(i).is_some_and(|e| e.dir)),
            BrowseTags => self.prefs.tags_enabled,
            EditTags => self.prefs.tags_enabled && !archive && !self.space.visible && n > 0,
            ToggleFrequent => !archive && !self.space.visible && n > 0
                && t.selected.iter().all(|&i| t.entries.get(i).is_some_and(|e| !e.dir)),
            QueryLocks => n > 0 && t.selected.iter().all(|&i| !t.entries[i].dir),
            Compress => n > 0,
            Extract => {
                archive
                    || (n == 1
                        && t.selected.first().is_some_and(|&i| {
                            !t.entries[i].dir && archive_ui::supported(&t.entries[i].path)
                        }))
            }
            Open | Preview | Properties | Parent => n == 1,
            Rename => n > 0,
            NewFromSelection => {
                n == 1
                    && t.selected.first().is_some_and(|&i| {
                        t.entries[i].dir || (!archive && archive_ui::supported(&t.entries[i].path))
                    })
            }
            Copy | Cut | Delete | FullPath | Collect => n > 0,
            SelectAll => !t.entries.is_empty(),
            ToOther | MoveOther => {
                !self.single
                    && n > 0
                    && other.error.is_none()
                    && other.archive.is_none()
                    && !other.flat
                    && !other.busy
            }
            Back => !t.back.is_empty() || t.has_locations(),
            Forward => !t.forward.is_empty(),
            Up => t.path.parent().is_some() || !t.query.is_empty(),
            Close => self.panels[self.active].tabs.len() > 1,
            Swap | OtherHere => !self.single,
            Paste | New => t.error.is_none() && !t.has_locations(),
            _ => true,
        }
    }
    pub(super) fn act(&mut self, c: Cmd, w: &mut Window, cx: &mut Cx) {
        use Cmd::*;
        let p = self.active;
        // activate closes the popup. Take the original right-click target first, including in a multi-selection.
        let tree_root = self.menu.take().and_then(|menu| menu.folder);
        self.activate(p, w, cx);
        if !self.can(c) {
            return;
        }
        let path = self.tab().path.clone();
        match c {
            FolderTree => {
                if let Some(root) = tree_root {
                    self.show_folder_tree(root, w, cx);
                }
            }
            QueryLocks => self.show_locks(self.tab().paths(), w, cx),
            Compress => self.prompt(Modal::Zip(self.tab().paths(), path), w, cx),
            Extract => self.choose_extraction(None, cx),
            Up if self.tab().query.is_empty() => {
                if let Some(up) = path.parent() {
                    self.navigate(p, up.to_owned(), cx)
                }
            }
            Up | ClearQuery => {
                let t = self.tab_mut();
                t.query.clear();
                t.reset();
                self.load(p, cx)
            }
            Back | Forward => self.history(c == Back, cx),
            Timeline | Undo => {
                let confirm = c == Undo;
                let mut index = 0;
                if confirm {
                    if !self.timeline_ready || self.pending > 0 {
                        self.info(crate::tr!(
                            "正在讀取紀錄或處理檔案，請稍後再復原。",
                            "履歴の読み込みまたはファイルの処理が終わってから元に戻してください。",
                            "Wait for history to load or file operations to finish before undoing."
                        ));
                        cx.notify();
                        return;
                    }
                    let Some(i) = self
                        .timeline
                        .iter()
                        .position(|r| r.counts.eligible > 0 && r.counts.issues == 0)
                    else {
                        self.info(crate::tr!(
                            "沒有可直接復原的操作。可從操作時間軸查看明細。",
                            "元に戻せる操作はありません。詳しくは操作履歴をご覧ください。",
                            "Nothing to undo. See the activity timeline for details."
                        ));
                        cx.notify();
                        return;
                    };
                    index = i;
                }
                let selected = self.timeline.get(index).map(|r| r.id);
                self.timeline_scroll = UniformListScrollHandle::new();
                if index > 0 {
                    self.timeline_scroll
                        .scroll_to_item(index, ScrollStrategy::Nearest);
                }
                self.prompt(Modal::Timeline { selected, confirm }, w, cx);
            }
            QuickFilter => self.toggle_quick_filter(p, w, cx),
            CopyTree => self.choose_tree_copy(cx),
            Flat => self.toggle_flat(p, cx),
            FlatFolder => {
                if let Some(dir) = self.tab().paths().pop() {
                    self.navigate_in_mode(p, dir, true, cx);
                }
            }
            Workspaces | BrowseTags => {
                if self.space.visible {
                    self.show_files(w, cx);
                }
                if c == Workspaces {
                    self.show_workspaces(w, cx);
                } else {
                    self.show_tags(Vec::new(), w, cx);
                }
            }
            EditTags => self.show_tags(self.tab().paths(), w, cx),
            ToggleFrequent => self.toggle_frequent(self.tab().paths(), cx),
            Collect => self.collect_paths(self.tab().paths(), cx),
            ShowBasket => {
                self.basket_scroll = UniformListScrollHandle::new();
                let dest = self
                    .tab()
                    .archive
                    .as_ref()
                    .and_then(|archive| archive.path.parent().map(Path::to_path_buf))
                    .unwrap_or(path);
                self.prompt(
                    Modal::Basket {
                        dest,
                        drag_excluded: HashSet::new(),
                    },
                    w,
                    cx,
                )
            }
            Address => self.prompt(Modal::Address(p), w, cx),
            Search => self.prompt(Modal::Search(p), w, cx),
            Tab => self.default_tab(path, cx),
            Close => self.close(p, self.panels[p].at, cx),
            New => self.prompt(Modal::Create(path), w, cx),
            Reload => {
                if self.tab().archive.is_some() {
                    self.tab_mut().archive = None;
                    self.tab_mut().reset();
                }
                self.devices(cx);
                self.load(p, cx)
            }
            Pin => {
                if let Some(i) = self.pins.iter().position(|x| x == &path) {
                    self.pins.remove(i);
                    self.info(crate::tr!("已從收藏移除", "お気に入りから削除しました", "Removed from Favorites"))
                } else {
                    self.pins.push(path);
                    self.info(crate::tr!("已加入收藏", "お気に入りに追加しました", "Added to Favorites"))
                }
            }
            Swap => {
                self.panels.swap(0, 1);
                self.active = 1 - p;
            }
            Split => {
                self.single = !self.single;
                if !self.single {
                    self.load(1 - p, cx)
                }
            }
            Hidden => {
                self.hidden = !self.hidden;
                for pane in &mut self.panels {
                    for t in &mut pane.tabs {
                        t.cancel.store(true, Ordering::Relaxed);
                        t.invalidate_rows();
                        t.busy = false;
                    }
                }
                self.load(0, cx);
                self.load(1, cx);
            }
            Open | NewFromSelection => {
                let i = *self.tab().selected.first().unwrap();
                self.open_row(p, i, c == NewFromSelection, w, cx)
            }
            SelectAll => {
                let t = self.tab_mut();
                t.selected = (0..t.entries.len()).collect();
                t.anchor = Some(0);
                t.cursor = Some(0);
            }
            Preview => {
                let e = self.tab().entries[*self.tab().selected.first().unwrap()].clone();
                self.prompt(Modal::Preview(e), w, cx)
            }
            Properties => {
                if let Err(e) = shell::properties(&self.tab().paths()[0]) {
                    self.error(e)
                }
            }
            Explorer => {
                if let Err(e) = shell::open(&path) {
                    self.error(e)
                }
            }
            Parent => {
                if let Some(parent) = self.tab().paths()[0].parent() {
                    self.navigate(p, parent.to_owned(), cx)
                }
            }
            OtherHere => self.navigate(1 - p, path, cx),
            FullPath => {
                let text = self
                    .tab()
                    .paths()
                    .iter()
                    .map(|p| p.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("\r\n");
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.info(crate::tr!("已複製完整路徑", "フルパスをコピーしました", "Full path copied"))
            }
            Copy | Cut => {
                let paths = self.tab().paths();
                match shell::put_files(&paths, c == Cut) {
                    Ok(()) => self.info(crate::tf!(
                        "已{} {} 個項目，請在目的地貼上",
                        "{1} 件を{0}しました。貼り付け先で貼り付けてください。",
                        "{} {} items. Paste them at the destination.",
                        if c == Cut { crate::tr!("剪下", "切り取り", "Cut") } else { crate::tr!("複製", "コピー", "Copied") },
                        paths.len()
                    )),
                    Err(e) => self.error(e),
                }
            }
            Paste => self.paste_here(path),
            Rename if self.tab().selected.len() > 1 => self.show_batch(w, cx),
            Rename => self.prompt(Modal::Rename(self.tab().paths().remove(0)), w, cx),
            Delete => self.prompt(Modal::Recycle(self.tab().paths()), w, cx),
            ToOther | MoveOther => {
                let dest = self.panels[1 - p].tab().path.clone();
                let src = self.tab().paths();
                if let Some(index) = self.tab().archive.clone() {
                    self.prompt(Modal::Extract(Extraction::inside(index, path, src, dest)), w, cx);
                } else {
                    self.transfer_files(src, dest, c == MoveOther);
                }
            }
        }
        cx.notify()
    }
}
