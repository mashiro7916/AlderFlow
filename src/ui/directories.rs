//! Directory lifetimes, refresh scheduling and asynchronous listing requests.
use super::*;

impl Browser {
    pub(super) fn toggle_flat(&mut self, p: usize, cx: &mut Cx) {
        let tab = self.panels[p].tab_mut();
        // Always allow leaving a slow recursive listing, even while it loads.
        if tab.archive.is_some() || (!tab.flat && tab.busy) {
            return;
        }
        tab.flat = !tab.flat;
        // Flat mode supplies its own traversal. Keep the live name/type
        // restrictions but discard any separately submitted recursive query.
        tab.clear_search_scope();
        tab.invalidate_rows();
        self.load(p, cx);
    }

    // Both search results and flat listings include descendants.
    pub(super) fn sync_watchers(&mut self) {
        for (i, pane) in self.panels.iter_mut().enumerate() {
            let hidden = self.single && self.active != i;
            // A tab switch or collapsing the second pane should stop any unseen
            // traversal. Reactivating the tab uses the normal refresh path.
            for (j, tab) in pane.tabs.iter_mut().enumerate() {
                if tab.flat && tab.busy && (hidden || j != pane.at) {
                    tab.cancel.store(true, Ordering::Relaxed);
                    tab.busy = false;
                }
            }
            if hidden {
                self.watcher.clear(i);
                continue;
            }
            let t = pane.tab();
            if t.archive.is_some() || (t.busy && t.path.ancestors().any(archive_ui::supported)) {
                self.watcher.clear(i);
                continue;
            }
            self.watcher
                .set(i, t.id, t.path.clone(), t.has_locations());
        }
    }
    pub(super) fn directory_changed(&mut self, id: u64, cx: &mut Cx) {
        self.tags.invalidate();
        if self.pending != 0 {
            return;
        } // completed operations already request a refresh
        let Some(p) = self.panels.iter().position(|pane| pane.tab().id == id) else {
            return;
        };
        if self.single && self.active != p {
            return;
        }
        if self.panels[p].tab().busy || self.marquee.as_ref().is_some_and(|drag| drag.tab == id) {
            self.panels[p].tab_mut().refresh_pending = true;
        } else {
            self.load(p, cx)
        }
    }
    pub(super) fn devices(&mut self, cx: &mut Cx) {
        let task = cx.background_spawn(async { model::drives() });
        cx.spawn(async move |this, cx| {
            let drives = task.await;
            let _ = this.update(cx, |this, cx| {
                this.drives = drives;
                cx.notify()
            });
        })
        .detach();
    }
    pub(super) fn sort_listing(&mut self, p: usize, cx: &mut Cx) {
        let tab = self.panels[p].tab_mut();
        if !tab.flat || tab.error.is_some() {
            self.load(p, cx);
            return;
        }
        // A scan or sort already in flight will pick up the latest choice.
        if tab.busy || tab.entries.total() < 2 {
            cx.notify();
            return;
        }
        let (id, col, desc) = (tab.id, tab.sort, tab.desc);
        tab.cancel.store(true, Ordering::Relaxed);
        let check = Arc::new(AtomicBool::new(false));
        tab.cancel = check.clone();
        tab.busy = true;
        let order = model::flat_order(tab.entries.all(), col, desc);
        let task = cx.background_spawn(async move { order() });
        cx.spawn(async move |this, cx| {
            let positions = task.await;
            if check.load(Ordering::Relaxed) {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                let Some(tab) = this.panels.iter_mut()
                    .flat_map(|pane| &mut pane.tabs)
                    .find(|t| t.id == id && Arc::ptr_eq(&t.cancel, &check)) else { return };
                tab.busy = false;
                if this.marquee.as_ref().is_some_and(|drag| drag.tab == id)
                    || tab.entries.total() != positions.len()
                {
                    tab.refresh_pending = true;
                } else {
                    tab.apply_flat_order(positions);
                }
                this.after_listing(id, col, desc, cx);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn after_listing(&mut self, id: u64, col: usize, desc: bool, cx: &mut Cx) {
        let Some(p) = self.panels.iter().position(|pane| pane.tab().id == id) else { return };
        let tab = self.panels[p].tab_mut();
        if std::mem::take(&mut tab.refresh_pending) {
            self.directory_changed(id, cx);
        } else if tab.flat && tab.error.is_none() && (tab.sort, tab.desc) != (col, desc) {
            self.sort_listing(p, cx);
        }
    }

    pub(super) fn load(&mut self, p: usize, cx: &mut Cx) {
        self.tags.invalidate();
        let tab = self.panels[p].tab_mut();
        tab.cancel.store(true, Ordering::Relaxed);
        if tab.flat && self.single && p != self.active {
            tab.busy = false;
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        tab.cancel = cancel.clone();
        tab.busy = true;
        tab.refresh_pending = false;
        tab.error = None;
        let (id, path, query, col, desc, hidden) = (
            tab.id,
            tab.path.clone(),
            tab.searching_subfolders().then(|| tab.query.clone()),
            tab.sort,
            tab.desc,
            self.hidden,
        );
        let check = cancel.clone();
        let cached = tab.archive.clone();
        let progress = if tab.flat {
            // One pending batch at most. Keep existing rows stable during a refresh.
            let preview = tab.entries.total() == 0;
            let token = check.clone();
            let (tx, rx) = async_channel::bounded::<(usize, Vec<Entry>)>(1);
            cx.spawn(async move |this, cx| {
                while let Ok((count, rows)) = rx.recv().await {
                    if token.load(Ordering::Relaxed) {
                        break;
                    }
                    let updated = this.update(cx, |this, cx| {
                        let Some(tab) = this.panels.iter_mut()
                            .flat_map(|pane| &mut pane.tabs)
                            .find(|t| t.id == id && t.busy && Arc::ptr_eq(&t.cancel, &token))
                        else { return false };
                        tab.flat_count = count;
                        tab.entries.extend(rows);
                        cx.notify();
                        true
                    });
                    if !matches!(updated, Ok(true)) {
                        break;
                    }
                }
            }).detach();
            Some((tx, preview))
        } else {
            None
        };
        let task = cx.background_spawn(async move {
            let mut skipped = 0;
            let (mut data, archive) = if let Some((tx, preview)) = progress {
                // Only duplicate the first few screens while sorting the complete list
                // in the worker. Beyond that, publish counts without copying more paths.
                let limit = if preview { 4096 } else { 0 };
                let mut sent = 0;
                let mut last = std::time::Instant::now();
                let data = model::scan_flat(&path, hidden, "", &cancel, |entries| {
                    if entries.len() != 64 && last.elapsed().as_millis() < 100 {
                        return;
                    }
                    last = std::time::Instant::now();
                    let end = entries.len().min(limit);
                    if !tx.is_full() && tx.try_send((entries.len(), entries[sent..end].to_vec())).is_ok() {
                        sent = end;
                    }
                }).map(|(entries, missed)| {
                    skipped = missed;
                    entries
                });
                if let Ok(entries) = &data {
                    let end = entries.len().min(limit);
                    let _ = tx.try_send((entries.len(), entries[sent..end].to_vec()));
                }
                (data, None)
            } else {
                archive_ui::listing(&path, cached, hidden, query.as_deref(), &cancel)
            };
            if !cancel.load(Ordering::Relaxed) {
                if let Ok(entries) = &mut data {
                    model::sort(entries, col, desc);
                }
            }
            let space = if archive.is_some() || cancel.load(Ordering::Relaxed) {
                None
            } else {
                model::disk_space(&path)
            };
            (data, space, archive, skipped)
        });
        cx.spawn(async move |this, cx| {
            let (result, space, archive, skipped) = task.await;
            if check.load(Ordering::Relaxed) {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                if let Some(tab) = this
                    .panels
                    .iter_mut()
                    .flat_map(|p| p.tabs.iter_mut())
                    .find(|t| t.id == id)
                {
                    if !Arc::ptr_eq(&tab.cancel, &check) {
                        return;
                    }
                    tab.busy = false;
                    if this.marquee.as_ref().is_some_and(|drag| drag.tab == id) {
                        tab.refresh_pending = true;
                        return;
                    }
                    if tab.flat {
                        tab.flat_count = result.as_ref().map_or(0, Vec::len);
                        tab.flat_skipped = skipped;
                    }
                    tab.space = space;
                    tab.archive = archive;
                    if tab.archive.is_some() {
                        tab.clear_search_scope();
                    }
                    match result {
                        Ok(entries) => tab.replace(entries),
                        Err(e) => {
                            tab.clear();
                            tab.entries.clear();
                            tab.error = Some(e)
                        }
                    }
                    this.after_listing(id, col, desc, cx);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
}
