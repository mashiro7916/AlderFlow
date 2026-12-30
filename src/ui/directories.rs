//! Directory lifetimes, refresh scheduling and asynchronous listing requests.
use super::*;

impl Browser {
    // Keep watchers limited to visible tabs. Searching includes descendants.
    pub(super) fn sync_watchers(&mut self) {
        for (i, pane) in self.panels.iter().enumerate() {
            if self.single && self.active != i {
                self.watcher.clear(i);
                continue;
            }
            let t = pane.tab();
            if t.archive.is_some() || (t.busy && t.path.ancestors().any(archive_ui::supported)) {
                self.watcher.clear(i);
                continue;
            }
            self.watcher
                .set(i, t.id, t.path.clone(), !t.query.is_empty());
        }
    }
    pub(super) fn directory_changed(&mut self, id: u64, cx: &mut Cx) {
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
    pub(super) fn load(&mut self, p: usize, cx: &mut Cx) {
        let tab = self.panels[p].tab_mut();
        tab.cancel.store(true, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        tab.cancel = cancel.clone();
        tab.busy = true;
        tab.refresh_pending = false;
        tab.error = None;
        let (id, path, query, col, desc, hidden) = (
            tab.id,
            tab.path.clone(),
            tab.query.clone(),
            tab.sort,
            tab.desc,
            self.hidden,
        );
        let check = cancel.clone();
        let cached = tab.archive.clone();
        let task = cx.background_spawn(async move {
            let (mut data, archive) = archive_ui::listing(&path, cached, hidden, &query, &cancel);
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
            (data, space, archive)
        });
        cx.spawn(async move |this, cx| {
            let (result, space, archive) = task.await;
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
                    let again = std::mem::take(&mut tab.refresh_pending);
                    tab.space = space;
                    tab.archive = archive;
                    match result {
                        Ok(entries) => {
                            if let Some(trace) = tab.location_trace {
                                trace.mark("listing_ready");
                            }
                            tab.replace(entries);
                        }
                        Err(e) => {
                            if let Some(trace) = tab.location_trace.take() {
                                trace.mark("listing_failed");
                            }
                            tab.clear();
                            tab.entries.clear();
                            tab.error = Some(e)
                        }
                    }
                    if again {
                        this.directory_changed(id, cx)
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
}
