//! Workspace selection, drive discovery, location picking and opening results.
use super::*;

impl SpacePanel {
    pub fn cleanup_rows(&self) -> &[usize] {
        match self.cleanup {
            Cleanup::Large => {
                let n = self
                    .data
                    .large
                    .partition_point(|&i| self.data.rows[i].size >= self.large_min);
                &self.data.large[..n]
            }
            Cleanup::Old => &self.data.old_files,
            Cleanup::Empty => &self.data.empty_items,
        }
    }
    pub fn enter_folder(&mut self, id: Option<usize>) {
        self.browse_selected = None;
        self.browse_drag = None;
        self.folder = id;
        self.zoom = 1.;
        self.tree_rows = self.data.members(id).to_vec();
        let data = &self.data;
        match self.sort {
            1 => self
                .tree_rows
                .sort_unstable_by_key(|&i| std::cmp::Reverse(data.totals[i].files)),
            2 => self
                .tree_rows
                .sort_unstable_by_key(|&i| std::cmp::Reverse(data.rows[i].modified)),
            3 => self
                .tree_rows
                .sort_unstable_by_key(|&i| std::cmp::Reverse(data.totals[i].logical)),
            _ => {}
        }
        if self.page == Page::Tree || self.page == Page::Map {
            self.reset_scroll();
        } else {
            self.scrolls.remove(&Page::Tree);
            self.scrolls.remove(&Page::Map);
        }
    }
}

impl Browser {
    pub(crate) fn bind_space(&mut self, w: &mut Window, cx: &mut Cx) {
        let q = self.space.query.clone();
        cx.subscribe_in(&q, w, |this, _, event, w, cx| match event {
            InputEvent::Changed | InputEvent::Submit => this.space_search(cx),
            InputEvent::Cancel => {
                this.space.find.menu = 0;
                this.focus.focus(w, cx);
                cx.notify();
            }
        })
        .detach();
        let goal = self.space.goal.clone();
        cx.subscribe_in(&goal, w, |this, _, event, w, cx| match event {
            InputEvent::Cancel => {
                this.space.goal_expanded = false;
                this.focus.focus(w, cx);
                cx.notify();
            }
            InputEvent::Submit => this.apply_space_goal(w, cx),
            InputEvent::Changed => {}
        })
        .detach();
    }

    pub(crate) fn apply_space_goal(&mut self, w: &mut Window, cx: &mut Cx) {
        let value = self.space.goal.read(cx).value();
        let target = if value.trim().is_empty() {
            0
        } else if let Some(n) = space::parse_size(&value) {
            n
        } else {
            self.space.error(crate::tr!(
                "請輸入有效的容量，例如 50GB。",
                "有効な容量を入力してください（例　50GB）。",
                "Enter a valid size, such as 50GB."
            ));
            cx.notify();
            return;
        };
        self.space.cfg.target = target;
        self.space.goal_expanded = false;
        self.space.info(if target == 0 {
            crate::tr!("已移除釋放目標。", "解放する容量の目標を削除しました。", "Free space goal removed.")
        } else {
            crate::tr!("已更新釋放目標。", "解放する容量の目標を更新しました。", "Free space goal updated.")
        });
        self.space.save();
        self.focus.focus(w, cx);
        cx.notify();
    }

    pub(crate) fn space_open(&mut self, page: Page, w: &mut Window, cx: &mut Cx) {
        if self.dialog.is_some()
            || self.space.confirm.is_some()
            || self.space.review.preview.is_some()
            || self.space.review.draft.is_some()
        {
            return;
        }
        self.space_page(page, w, cx);
        if page == Page::Home || !self.space.open_once {
            self.space_drives(cx);
        }
        if !self.space.open_once {
            self.space.open_once = true;
            self.space_index_info(cx);
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_secs(60))
                        .await;
                    if this
                        .update(cx, |this, cx| {
                            let s = &this.space;
                            if s.cfg.auto
                                && !s.data.rows.is_empty()
                                && !s.cfg.roots.is_empty()
                                && !s.running()
                                && s.plan.is_empty()
                                && s.confirm.is_none()
                                && s.review.preview.is_none()
                                && s.review.draft.is_none()
                                && !s.return_preview
                                && this.pending == 0
                                && space::now().saturating_sub(s.cfg.last.max(s.last_status)) >= 900
                            {
                                this.space_task(Task::Scan, cx)
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
    }

    // Reading a saved snapshot never starts a disk scan.
    fn space_index_info(&mut self, cx: &mut Cx) {
        let folder = self.space.cfg.folder();
        let last = self.space.cfg.last;
        let task = cx.background_spawn(async move {
            let saved = folder.join("catalog.sqlite3").is_file()
                && (last > 0 || folder.join("journal.json").is_file());
            let used = index_size(&folder);
            (folder, saved, used)
        });
        cx.spawn(async move |this, cx| {
            let (folder, saved, used) = task.await;
            let _ = this.update(cx, |this, cx| {
                let s = &mut this.space;
                if s.cfg.folder() == folder
                    && s.cfg.last == last
                    && !s.running()
                    && s.data.rows.is_empty()
                {
                    s.saved_index = saved;
                    s.used = used;
                    if saved {
                        this.space_task(Task::Load, cx);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn space_drives(&mut self, cx: &mut Cx) {
        let drives = self.drives.clone();
        let bg = cx.background_spawn(async move {
            let drives = if drives.is_empty() {
                model::drives()
            } else {
                drives
            };
            drives
                .into_iter()
                .filter(|(name, _)| !name.starts_with("網路") && !name.starts_with("光碟"))
                .filter_map(|(label, path)| {
                    let (free, total) = space::capacity(&path)?;
                    Some((label, path, free, total))
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let list = bg.await;
            let _ = this.update(cx, |this, cx| {
                this.space.drives = list;
                cx.notify()
            });
        })
        .detach()
    }

    pub(crate) fn show_files(&mut self, w: &mut Window, cx: &mut Cx) {
        self.space.visible = false;
        self.space.stop.store(true, Ordering::Relaxed);
        self.space.searching = false;
        self.space.browse_drag = None;
        self.more_open = false;
        self.jobs_open = false;
        self.menu = None;
        self.focus.focus(w, cx);
        cx.notify();
    }

    pub(crate) fn space_section(&mut self, w: &mut Window, cx: &mut Cx) {
        let page = if self.space.visible && self.space.page.section().is_some() {
            Page::Home
        } else {
            self.space.last_section
        };
        self.space_open(page, w, cx);
    }

    pub(crate) fn space_page(&mut self, page: Page, w: &mut Window, cx: &mut Cx) {
        if page == Page::Dups && !space::DUPLICATE_ANALYSIS {
            return;
        }
        self.space.visible = true;
        self.more_open = false;
        self.jobs_open = false;
        self.menu = None;
        let s = &mut self.space;
        if page == Page::Settings && s.page != Page::Settings {
            s.settings_return = s.page;
        }
        if s.page != page {
            s.browse_drag = None;
        }
        switch_list(s.page, page, &mut s.list, &mut s.scrolls);
        s.page = page;
        s.last_section = analysis_section(s.last_section, page);
        s.confirm = None;
        if page == Page::Find {
            s.query.focus_handle(cx).focus(w, cx);
            self.space_search(cx);
        } else {
            s.stop.store(true, Ordering::Relaxed);
            s.searching = false;
            s.find.menu = 0;
            self.focus.focus(w, cx)
        }
        cx.notify()
    }

    pub(crate) fn space_filter(&mut self, text: String, w: &mut Window, cx: &mut Cx) {
        self.space.query.update(cx, |input, cx| input.set(text, cx));
        self.space.find.filters = [0; 7];
        self.space.find.mode = 0;
        self.space.find.scope = None;
        self.space.find.menu = 0;
        self.space_page(Page::Find, w, cx);
    }

    pub(crate) fn space_pick(&mut self, kind: List, cx: &mut Cx) {
        self.pick_for_task(kind, false, cx);
    }
    pub(crate) fn pick_for_task(&mut self, kind: List, start: bool, cx: &mut Cx) {
        if !self.space.can_pick(kind) {
            return;
        }
        let pending = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: !matches!(kind, List::Storage | List::Move),
            prompt: Some(crate::tr!("選擇資料夾", "フォルダーを選択", "Choose folder").into()),
        });
        cx.spawn(async move |this, cx| {
            let result = pending.await;
            let _ = this.update(cx, |this, cx| {
                if !this.space.visible || this.dialog.is_some() || !this.space.can_pick(kind) {
                    return;
                }
                match result {
                    Ok(Ok(Some(paths))) => {
                        for path in paths {
                            match kind {
                                List::Storage => {
                                    if this.space.running() {
                                        return;
                                    }
                                    if path.starts_with(r"\\") {
                                        this.space.error(crate::tr!(
                                            "索引請存放於本機磁碟。",
                                            "インデックスはローカルドライブに保存してください。",
                                            "Store the index on a local drive."
                                        ));
                                        break;
                                    }
                                    let cfg = &mut this.space.cfg;
                                    if crate::storage::installed()
                                        && let Some(old) = &cfg.location
                                        && old != &path
                                        && !cfg.previous_index_locations.contains(old)
                                    {
                                        cfg.previous_index_locations.push(old.clone());
                                    }
                                    cfg.location = Some(path);
                                    this.space.cfg.last = 0;
                                    this.space.save();
                                    this.space.set_index(Catalog::default(), vec![]);
                                    this.space.saved_index = false;
                                    this.space.used = 0;
                                    this.space.info(crate::tr!(
                                        "已切換儲存位置，正在尋找上次結果。",
                                        "保存先を変更しました。前回の結果を検索しています。",
                                        "Storage location changed. Looking for previous results."
                                    ));
                                    this.space_index_info(cx);
                                    break;
                                }
                                List::Move => {
                                    this.space_task(Task::Organize(Some(path)), cx);
                                    break;
                                }
                                _ => {
                                    if !this.space.paths(kind).contains(&path) {
                                        this.space.toggle_path(kind, path)
                                    }
                                }
                            }
                        }
                        if start && kind == List::Scope && !this.space.cfg.scope.is_empty() {
                            this.request_compare(cx);
                        } else if start && kind == List::Roots && !this.space.cfg.roots.is_empty() {
                            this.space_task(Task::Scan, cx);
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => this.space.error(crate::tr!(
                        "無法開啟資料夾選擇視窗。",
                        "フォルダーの選択画面を開けません。",
                        "Couldn’t open the folder picker."
                    )),
                }
                cx.notify()
            });
        })
        .detach()
    }

    pub(crate) fn space_preview(&mut self, i: usize, w: &mut Window, cx: &mut Cx) {
        let Some(r) = self.space.data.rows.get(i) else {
            return;
        };
        if r.dir {
            self.space.enter_folder(Some(i));
            self.space_page(Page::Tree, w, cx);
            return;
        }
        if self.space.data.is_stale(i) {
            self.space.error(space::stale_label());
            cx.notify();
            return;
        }
        if r.online {
            self.space.error(crate::tr!(
                "僅限線上的項目不會自動下載。",
                "オンラインのみの項目は自動ダウンロードされません。",
                "Online-only items aren’t downloaded automatically."
            ));
            cx.notify();
            return;
        }
        let item = Entry {
            path: r.path.clone(),
            name: title(&r.path),
            dir: false,
            hidden: false,
            size: r.size,
            modified: 0,
            date: space::date(r.modified),
            kind: model::file_kind(&r.path, false),
        };
        self.space.return_preview = true;
        self.prompt(Modal::Preview(item), w, cx)
    }
    pub(crate) fn space_locate(&mut self, i: usize, w: &mut Window, cx: &mut Cx) {
        let Some(r) = self.space.data.rows.get(i) else {
            return;
        };
        if self.space.data.is_stale(i) {
            self.space.error(space::stale_label());
            cx.notify();
            return;
        }
        self.space_locate_path(r.path.clone(), r.dir, w, cx);
    }

    pub(crate) fn space_locate_path(
        &mut self,
        path: PathBuf,
        folder: bool,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        let p = if self.single {
            self.active
        } else {
            1 - self.active
        };
        self.space.review.preview = None;
        self.dismiss(w, cx);
        self.show_files(w, cx);
        if folder {
            self.navigate(p, path, cx);
        } else if let Some(dir) = path.parent() {
            self.navigate(p, dir.to_owned(), cx);
            let width = f32::from(w.viewport_size().width);
            let pane = self.pane_width(width);
            self.tab_mut().reveal_program = Some((path, pane))
        }
    }
}
