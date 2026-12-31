use super::*;

impl Browser {
    pub(in crate::ui) fn activate(&mut self, p: usize, w: &mut Window, cx: &mut Cx) {
        self.active = p;
        self.crumb_menu = None;
        self.more_open = false;
        self.jobs_open = false;
        self.menu = None;
        self.focus.focus(w, cx);
        cx.notify();
    }
    pub(in crate::ui) fn navigate(&mut self, p: usize, path: PathBuf, cx: &mut Cx) {
        self.navigate_in_mode(p, path, false, cx);
    }
    pub(super) fn navigate_in_mode(&mut self, p: usize, path: PathBuf, flat: bool, cx: &mut Cx) {
        self.space.visible = false;
        self.active = p;
        let t = self.tab_mut();
        if t.path != path {
            t.back.push(std::mem::replace(&mut t.path, path));
            t.forward.clear();
        }
        t.query.clear();
        t.flat = flat;
        t.reset();
        self.load(p, cx);
    }
    pub(super) fn history(&mut self, back: bool, cx: &mut Cx) {
        let t = self.tab_mut();
        if !t.query.is_empty() && back {
            t.query.clear();
            t.reset();
            self.load(self.active, cx);
            return;
        }
        if back && t.flat {
            self.toggle_flat(self.active, cx);
            return;
        }
        let to = if back { t.back.pop() } else { t.forward.pop() };
        if let Some(path) = to {
            let old = std::mem::replace(&mut t.path, path);
            if back {
                t.forward.push(old)
            } else {
                t.back.push(old)
            }
            t.flat = false;
            t.query.clear();
            t.reset();
            self.load(self.active, cx);
        }
    }
    pub(in crate::ui) fn switch(&mut self, p: usize, i: usize, cx: &mut Cx) {
        self.active = p;
        if i >= self.panels[p].tabs.len() {
            return;
        }
        self.panels[p].at = i;
        let t = self.tab();
        if !t.busy {
            self.load(p, cx)
        }
        cx.notify();
    }
    pub(in crate::ui) fn close(&mut self, p: usize, i: usize, cx: &mut Cx) {
        let pane = &mut self.panels[p];
        if pane.tabs.len() == 1 || i >= pane.tabs.len() {
            return;
        }
        pane.tabs.remove(i);
        if pane.at > i || pane.at >= pane.tabs.len() {
            pane.at -= 1
        }
        let current = pane.at;
        self.switch(p, current, cx);
    }
    pub(super) fn default_tab(&mut self, current: PathBuf, cx: &mut Cx) {
        let NewTabFolder::Custom(raw) = &self.prefs.new_tab else {
            return self.extra(current, cx);
        };
        let path = PathBuf::from(OsString::from_wide(raw));
        if path == current {
            return self.extra(current, cx);
        }

        // A disconnected network folder may take a while to answer. Reserve the tab
        // immediately, but never replace a location the user has since navigated to.
        let p = self.active;
        let tab = self.insert_tab(path.clone());
        tab.busy = true;
        let id = tab.id;
        let pending = tab.cancel.clone();
        let check = cx.background_spawn(async move { path.is_absolute() && path.is_dir() });
        cx.spawn(async move |this, cx| {
            let available = check.await;
            let _ = this.update(cx, |this, cx| {
                let pane = &mut this.panels[p];
                let Some(tab) = pane.tabs.iter_mut().find(|t| t.id == id) else {
                    return;
                };
                if !Arc::ptr_eq(&tab.cancel, &pending) {
                    return;
                }
                tab.busy = false;
                if !available {
                    tab.path = current;
                    this.info(crate::tr!(
                        "找不到新分頁的預設資料夾，已改用目前位置。",
                        "新しいタブの既定のフォルダーが見つからないため、現在の場所を開きました。",
                        "Couldn’t find the default folder for new tabs. Opened the current location instead."
                    ));
                }
                if this.panels[p].tab().id == id {
                    this.load(p, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn insert_tab(&mut self, path: PathBuf) -> &mut Tab {
        let p = &mut self.panels[self.active];
        let mut new_tab = Tab::new(path);
        new_tab.layout = match self.prefs.tab_view {
            NewTabView::Inherit => p.tab().layout,
            NewTabView::Auto => None,
            NewTabView::Fixed(mode) => Some(mode),
        };
        (new_tab.sort, new_tab.desc) = match self.prefs.tab_sort {
            NewTabSort::Name => (0, false),
            NewTabSort::Recent => (2, true),
            NewTabSort::Largest => (1, true),
            NewTabSort::Type => (3, false),
        };
        p.tabs.insert(p.at + 1, new_tab);
        p.at += 1;
        p.tab_mut()
    }

    pub(in crate::ui) fn extra(&mut self, path: PathBuf, cx: &mut Cx) {
        self.insert_tab(path);
        self.load(self.active, cx);
    }
    pub(in crate::ui) fn select(&mut self, p: usize, i: usize, ctrl: bool, shift: bool) {
        self.active = p;
        let t = self.tab_mut();
        if i >= t.entries.len() {
            return;
        }
        if !ctrl {
            t.selected.clear();
        }
        if shift {
            let a = t.anchor.unwrap_or(i);
            t.selected.extend(a.min(i)..=a.max(i));
        } else {
            if !t.selected.insert(i) {
                t.selected.remove(&i);
            }
            t.anchor = Some(i);
        }
        t.cursor = Some(i);
    }
    pub(in crate::ui) fn open_row(
        &mut self,
        p: usize,
        i: usize,
        in_tab: bool,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        self.active = p;
        let Some(e) = self.tab().entries.get(i) else {
            return;
        };
        let path = e.path.clone();
        if self.tab().archive.is_some() && !e.dir {
            self.prompt(Modal::Preview(e.clone()), w, cx);
        } else if e.dir || archive_ui::supported(&path) {
            if in_tab {
                self.extra(path, cx)
            } else {
                self.navigate(p, path, cx)
            }
        } else {
            if let Err(e) = shell::open(&path) {
                self.error(e)
            }
        }
        cx.notify();
    }
}
