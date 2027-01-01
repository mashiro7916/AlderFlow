//! A tab owns one directory listing. All file commands use the same visible
//! indices as the rows, so a filtered-out item cannot remain selected.
use super::*;
use std::{collections::HashMap, ops::Index};

#[derive(Default)]
pub(super) struct Listing {
    rows: Arc<Vec<Entry>>,
    filter: Option<Filter>,
}

#[derive(Default)]
struct Filter {
    // Unlike the draft checkbox, this changes only on Enter or when leaving
    // recursive results. A submitted search can have an empty name.
    submitted: bool,
    large: bool,
    pending: bool,
    task: Option<Cancel>,
    // Reuse the last name matches independently of the extension facet.
    previous: Option<(String, Arc<Vec<usize>>)>,
    text: String,
    extension: Option<String>,
    // Fold the names once per listing. Offsets and extension IDs keep the
    // per-keystroke loop independent of file metadata and filesystem I/O.
    names: String,
    keys: Vec<(usize, usize)>,
    types: HashMap<String, usize>,
    shown: Vec<usize>,
    matches: usize,
    facets: Vec<(String, usize)>,
}

const DIRECTORY: usize = usize::MAX;
const BACKGROUND_AT: usize = 4096;

struct Cancel(Arc<AtomicBool>);
impl Drop for Cancel {
    fn drop(&mut self) { self.0.store(true, Ordering::Release); }
}

struct Projection {
    needle: String,
    matches: Arc<Vec<usize>>,
    shown: Vec<usize>,
    facets: Vec<(String, usize)>,
}

// Walk the shared rows directly. Only one previous projection is retained.
// Prefix refinement can skip every row excluded by the previous name query.
fn project(
    rows: &[Entry], needle: String, extension: Option<String>,
    candidates: Option<Arc<Vec<usize>>>, stop: &AtomicBool,
) -> Option<Projection> {
    let mut counts = HashMap::<String, usize>::new();
    let mut matched = Vec::new();
    let mut shown = Vec::new();
    let mut name = String::new();
    let len = candidates.as_ref().map_or(rows.len(), |v| v.len());
    for n in 0..len {
        if n % 128 == 0 && stop.load(Ordering::Acquire) { return None; }
        let i = candidates.as_ref().map_or(n, |v| v[n]);
        let row = &rows[i];
        name.clear();
        if row.name.is_ascii() {
            name.push_str(&row.name);
            name.make_ascii_lowercase();
        } else {
            name.push_str(&row.name.to_lowercase());
        }
        if !needle.is_empty() && !name.contains(&needle) { continue; }
        matched.push(i);
        let ext = if row.dir { None } else {
            let value = Path::new(&name).extension().and_then(|s| s.to_str()).unwrap_or("");
            if let Some(count) = counts.get_mut(value) {
                *count += 1;
            } else {
                counts.insert(value.to_owned(), 1);
            }
            Some(value)
        };
        if extension.is_none() || ext == extension.as_deref() { shown.push(i); }
    }
    if stop.load(Ordering::Acquire) { return None; }
    if let Some(ext) = extension { counts.entry(ext).or_default(); }
    let mut facets: Vec<_> = counts.into_iter().collect();
    facets.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    Some(Projection { needle, matches: Arc::new(matched), shown, facets })
}

impl Filter {
    fn rebuild(&mut self, rows: &[Entry]) {
        self.task = None;
        self.previous = None;
        self.pending = false;
        self.large = rows.len() >= BACKGROUND_AT;
        if self.large {
            self.names = String::new();
            self.keys = Vec::new();
            self.types = HashMap::new();
            self.facets.clear();
            self.matches = 0;
            self.shown.clear();
            self.pending = true;
            return;
        }
        self.names.clear();
        self.keys.clear();
        self.types.clear();
        self.keys.reserve(rows.len());
        for e in rows {
            let offset = self.names.len();
            self.names.push_str(&e.name);
            if e.name.is_ascii() {
                self.names[offset..].make_ascii_lowercase();
            } else {
                self.names.truncate(offset);
                self.names.push_str(&e.name.to_lowercase());
            }
            let kind = if e.dir {
                DIRECTORY
            } else {
                let ext = Path::new(&self.names[offset..]).extension()
                    .and_then(|s| s.to_str()).unwrap_or("");
                if let Some(&id) = self.types.get(ext) {
                    id
                } else {
                    let id = self.types.len();
                    self.types.insert(ext.to_owned(), id);
                    id
                }
            };
            self.keys.push((offset, kind));
        }
        self.apply();
    }

    fn apply(&mut self) {
        if self.large {
            self.task = None;
            self.pending = true;
            return;
        }
        let needle = self.text.trim().to_lowercase();
        let mut counts = vec![0_usize; self.types.len()];
        let wanted = self.extension.as_ref().and_then(|s| self.types.get(s)).copied();
        self.shown.clear();
        self.matches = 0;
        for (i, &(start, kind)) in self.keys.iter().enumerate() {
            let end = self.keys.get(i + 1).map_or(self.names.len(), |next| next.0);
            if !needle.is_empty() && !self.names[start..end].contains(&needle) {
                continue;
            }
            self.matches += 1;
            if kind != DIRECTORY {
                counts[kind] += 1;
            }
            if self.extension.is_none() || wanted == Some(kind) {
                self.shown.push(i);
            }
        }
        self.facets.clear();
        for (ext, &id) in &self.types {
            if counts[id] != 0 || wanted == Some(id) {
                self.facets.push((ext.clone(), counts[id]));
            }
        }
        // A refresh can remove the last matching extension. Keep its chip
        // available so it is always possible to remove that restriction.
        if wanted.is_none() && let Some(ext) = &self.extension {
            self.facets.push((ext.clone(), 0));
        }
        self.facets.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    }
}

impl Listing {
    pub(super) fn all(&self) -> &[Entry] { &self.rows }
    pub(super) fn total(&self) -> usize { self.rows.len() }
    pub(super) fn filter_pending(&self) -> bool {
        self.filter.as_ref().is_some_and(|f| f.pending)
    }
    pub(super) fn filtering(&self) -> bool { self.filter.is_some() }
    pub(super) fn constrained(&self) -> bool {
        self.filter.as_ref().is_some_and(|f| !f.text.trim().is_empty() || f.extension.is_some())
    }
    pub(super) fn filter_text(&self) -> &str {
        self.filter.as_ref().map_or("", |f| f.text.as_str())
    }
    pub(super) fn extension(&self) -> Option<&str> {
        self.filter.as_ref().and_then(|f| f.extension.as_deref())
    }
    pub(super) fn facets(&self) -> &[(String, usize)] {
        self.filter.as_ref().map_or(&[], |f| f.facets.as_slice())
    }
    pub(super) fn name_matches(&self) -> usize {
        self.filter.as_ref().map_or(self.total(), |f| f.matches)
    }
    pub(super) fn len(&self) -> usize {
        self.filter.as_ref().map_or(self.total(), |f| f.shown.len())
    }
    pub(super) fn is_empty(&self) -> bool { self.len() == 0 }
    fn raw(&self, i: usize) -> Option<usize> {
        match &self.filter {
            Some(f) => f.shown.get(i).copied(),
            None => (i < self.rows.len()).then_some(i),
        }
    }
    fn visible(&self, i: usize) -> Option<usize> {
        match &self.filter {
            Some(f) => f.shown.binary_search(&i).ok(),
            None => (i < self.rows.len()).then_some(i),
        }
    }
    pub(super) fn get(&self, i: usize) -> Option<&Entry> { self.rows.get(self.raw(i)?) }
    pub(super) fn first(&self) -> Option<&Entry> { self.get(0) }
    pub(super) fn iter(&self) -> impl Iterator<Item = &Entry> {
        (0..self.len()).map(|i| &self[i])
    }
    fn rebuild(&mut self) {
        if let Some(f) = &mut self.filter {
            f.rebuild(&self.rows);
        }
    }
    pub(super) fn replace(&mut self, rows: Vec<Entry>) {
        self.rows = Arc::new(rows);
        self.rebuild();
    }
    pub(super) fn extend(&mut self, rows: Vec<Entry>) {
        if !rows.is_empty() {
            Arc::make_mut(&mut self.rows).extend(rows);
            self.rebuild();
        }
    }
    pub(super) fn clear(&mut self) {
        self.rows = Arc::default();
        self.rebuild();
    }
}

impl Index<usize> for Listing {
    type Output = Entry;
    fn index(&self, i: usize) -> &Entry {
        &self.rows[self.filter.as_ref().map_or(i, |f| f.shown[i])]
    }
}

impl Tab {
    // Convert via underlying row numbers, including for identical names from
    // different folders. Never infer identity from a name or displayed position.
    fn change_view(&mut self, order: Option<Vec<usize>>, edit: impl FnOnce(&mut Listing)) {
        let map = |i| {
            let raw = self.entries.raw(i)?;
            match &order {
                Some(targets) => targets.get(raw).copied(),
                None => Some(raw),
            }
        };
        let selection: Vec<_> = self.selected.iter().copied().filter_map(map).collect();
        let cursor = self.cursor.and_then(map);
        let anchor = self.anchor.and_then(map);
        if let Some(mut targets) = order {
            if let Some(f) = &mut self.entries.filter { f.task = None; }
            let rows = Arc::make_mut(&mut self.entries.rows);
            for i in 0..targets.len() {
                while targets[i] != i {
                    let j = targets[i];
                    rows.swap(i, j);
                    targets.swap(i, j);
                }
            }
            self.entries.rebuild();
        }
        edit(&mut self.entries);
        self.selected = selection.into_iter().filter_map(|i| self.entries.visible(i)).collect();
        self.cursor = cursor.and_then(|i| self.entries.visible(i)).or_else(|| self.selected.first().copied());
        self.anchor = anchor.and_then(|i| self.entries.visible(i)).or(self.cursor);
    }

    pub(super) fn apply_flat_order(&mut self, targets: Vec<usize>) {
        self.change_view(Some(targets), |_| {});
    }

    fn set_filter_text(&mut self, text: String) {
        self.facet_start = 0;
        if !self.entries.filtering() {
            self.filter_scroll = Some(self.scroll.clone());
        }
        self.change_view(None, |list| {
            if let Some(f) = &mut list.filter {
                f.text = text;
                f.apply();
            } else {
                let mut f = Filter { text, ..Default::default() };
                f.rebuild(&list.rows);
                list.filter = Some(f);
            }
        });
        self.scroll = UniformListScrollHandle::new();
    }

    pub(super) fn searching_subfolders(&self) -> bool {
        self.entries.filter.as_ref().is_some_and(|f| f.submitted)
    }

    fn pending_search(&self) -> bool {
        self.include_subfolders && (!self.searching_subfolders()
            || self.entries.filter_text().trim() != self.query)
    }

    fn submit_scope(&mut self) {
        if let Some(f) = &mut self.entries.filter {
            self.include_subfolders = true;
            self.query = f.text.trim().to_owned();
            f.submitted = true;
            self.facet_start = 0;
        }
    }

    pub(super) fn restore_folder_search(&mut self, text: String) {
        self.set_filter_text(text);
        if !self.flat {
            self.submit_scope();
        }
    }

    pub(super) fn clear_search_scope(&mut self) {
        self.include_subfolders = false;
        self.query.clear();
        if let Some(f) = &mut self.entries.filter {
            f.submitted = false;
        }
    }

    pub(super) fn close_filter(&mut self) {
        self.clear_search_scope();
        if !self.entries.filtering() { return; }
        self.change_view(None, |list| list.filter = None);
        self.scroll = self.filter_scroll.take().unwrap_or_else(UniformListScrollHandle::new);
        self.facet_start = 0;
    }
}

impl Browser {
    pub(super) fn new_filter_inputs(w: &mut Window, cx: &mut Cx) -> [Entity<Input>; 2] {
        std::array::from_fn(|p| {
            let editor = cx.new(|cx| Input::new(String::new(), String::new(), cx));
            cx.subscribe_in(&editor, w, move |this, editor, event, w, cx| {
                if this.dialog.is_some() || this.space.visible || this.rename_panel.is_some()
                    || this.marquee.is_some() || this.menu.is_some() || this.crumb_menu.is_some()
                    || this.more_open || this.jobs_open || (this.single && this.active != p)
                    || this.filter_owners[p] != this.panels[p].tab().id
                {
                    return;
                }
                match event {
                    InputEvent::Changed => {
                        let text = editor.read(cx).value();
                        let tab = this.panels[p].tab_mut();
                        if tab.error.is_some() && !tab.entries.filtering() { return; }
                        if !tab.entries.filtering() && text.trim().is_empty() {
                            editor.update(cx, |e, cx| e.set(String::new(), cx));
                            return;
                        }
                        tab.set_filter_text(text);
                        this.active = p;
                        if !editor.focus_handle(cx).is_focused(w) {
                            editor.focus_handle(cx).focus(w, cx);
                        }
                        cx.notify();
                    }
                    InputEvent::Submit => this.submit_folder_search(p, w, cx),
                    InputEvent::Cancel => this.clear_quick_filter(p, w, cx),
                }
            }).detach();
            editor
        })
    }

    // Editors belong to panes. The text, type restriction and projected rows
    // belong to tabs and survive switching panes, rescans and sorting.
    fn schedule_filter(&mut self, p: usize, cx: &mut Cx) {
        let tab = self.panels[p].tab_mut();
        let id = tab.id;
        let Some(f) = tab.entries.filter.as_mut() else { return };
        if !f.pending || f.task.is_some() { return; }
        let stop = Arc::new(AtomicBool::new(false));
        let rows = tab.entries.rows.clone();
        let needle = f.text.trim().to_lowercase();
        let extension = f.extension.clone();
        let previous = f.previous.as_ref()
            .filter(|(query, _)| needle.starts_with(query.as_str()))
            .map(|(_, hits)| hits.clone());
        f.task = Some(Cancel(stop.clone()));
        let check = stop.clone();
        let task = cx.background_spawn(async move {
            if check.load(Ordering::Acquire) { return None; }
            project(&rows, needle, extension, previous, &check)
        });
        cx.spawn(async move |this, cx| {
            let Some(result) = task.await else { return };
            if stop.load(Ordering::Acquire) { return; }
            let _ = this.update(cx, |this, cx| {
                let Some(tab) = this.panels.iter_mut().flat_map(|pane| &mut pane.tabs)
                    .find(|tab| tab.id == id) else { return };
                if !tab.entries.filter.as_ref().and_then(|f| f.task.as_ref())
                    .is_some_and(|running| Arc::ptr_eq(&running.0, &stop)) { return; }
                // Swap the projection and remap selection as one UI operation.
                tab.change_view(None, |list| {
                    let Some(f) = &mut list.filter else { return };
                    f.task = None;
                    f.pending = false;
                    f.matches = result.matches.len();
                    f.previous = Some((result.needle, result.matches));
                    f.shown = result.shown;
                    f.facets = result.facets;
                });
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn sync_filter_inputs(&mut self, cx: &mut Cx) {
        let placeholder = crate::tr!("搜尋檔案…", "ファイルを検索…", "Search files…");
        for p in 0..2 {
            self.schedule_filter(p, cx);
            let t = self.panels[p].tab();
            let changed = self.filter_owners[p] != t.id;
            self.filter_owners[p] = t.id;
            let text = t.entries.filter_text();
            self.filter_inputs[p].update(cx, |e, cx| e.sync_filter(text, placeholder, changed, cx));
        }
    }

    pub(super) fn show_folder_search(&mut self, p: usize, w: &mut Window, cx: &mut Cx) {
        let tab = self.panels[p].tab_mut();
        if !tab.entries.filtering() {
            tab.set_filter_text(String::new());
        }
        // Ctrl+F always focuses the same editor, even when a filter is active.
        self.filter_owners[p] = tab.id;
        let text = tab.entries.filter_text().to_owned();
        self.filter_inputs[p].update(cx, |e, cx| {
            e.set(text, cx);
            e.select_all_text(cx);
        });
        self.filter_inputs[p].focus_handle(cx).focus(w, cx);
        cx.notify();
    }

    pub(super) fn toggle_subfolders(&mut self, p: usize, w: &mut Window, cx: &mut Cx) {
        let tab = self.panels[p].tab_mut();
        if tab.flat || tab.archive.is_some() || !tab.entries.filtering() { return; }
        self.active = p;
        if tab.include_subfolders {
            let reload = tab.searching_subfolders();
            tab.clear_search_scope();
            if reload {
                // Invalidate the previous worker via load(), retaining both
                // the draft text and the selected extension in the local view.
                tab.invalidate_rows();
                self.load(p, cx);
            }
        } else {
            tab.include_subfolders = true;
        }
        self.filter_inputs[p].focus_handle(cx).focus(w, cx);
        cx.notify();
    }

    fn submit_folder_search(&mut self, p: usize, w: &mut Window, cx: &mut Cx) {
        let tab = self.panels[p].tab_mut();
        if tab.archive.is_none() && !tab.flat && tab.entries.filtering()
            && (tab.pending_search() || (tab.include_subfolders && tab.error.is_some()))
        {
            tab.submit_scope();
            tab.invalidate_rows();
            self.load(p, cx);
        } else {
            self.focus_filter_results(p, false, w, cx);
        }
    }

    pub(super) fn clear_quick_filter(&mut self, p: usize, w: &mut Window, cx: &mut Cx) {
        let tab = self.panels[p].tab_mut();
        let reload = tab.searching_subfolders();
        if reload {
            tab.invalidate_rows();
        }
        tab.close_filter();
        self.filter_inputs[p].update(cx, |e, cx| e.set(String::new(), cx));
        self.activate(p, w, cx);
        if reload {
            self.load(p, cx);
        }
    }

    pub(super) fn choose_extension(
        &mut self, p: usize, ext: Option<String>, w: &mut Window, cx: &mut Cx,
    ) {
        let tab = self.panels[p].tab_mut();
        if !tab.entries.filtering() { return; }
        tab.change_view(None, |list| {
            if let Some(f) = &mut list.filter {
                f.extension = if f.extension == ext { None } else { ext };
                f.apply();
            }
        });
        tab.scroll = UniformListScrollHandle::new();
        if tab.pending_search() {
            self.active = p;
            self.filter_inputs[p].focus_handle(cx).focus(w, cx);
            cx.notify();
        } else {
            self.activate(p, w, cx);
        }
    }

    pub(super) fn focus_filter_results(
        &mut self, p: usize, last: bool, w: &mut Window, cx: &mut Cx,
    ) {
        let t = self.panels[p].tab();
        if t.entries.is_empty() { return; }
        let index = if last { t.entries.len() - 1 } else { 0 };
        let width = self.pane_width(f32::from(w.viewport_size().width));
        let cols = t.mode().cols(width);
        if t.selected.is_empty() {
            self.select(p, index, false, false);
        }
        let tab = self.panels[p].tab();
        tab.scroll.scroll_to_item(tab.cursor.unwrap_or(index) / cols, ScrollStrategy::Nearest);
        self.activate(p, w, cx);
    }
}
