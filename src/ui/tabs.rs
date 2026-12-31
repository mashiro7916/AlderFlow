//! Directory tabs, pane selection and per-tab listing state.
use super::*;
pub(super) struct Tab {
    pub(super) archive: Option<Arc<crate::archive::Archive>>,
    pub(super) reveal_program: Option<(PathBuf, f32)>,
    pub(super) handoff: Option<crate::integration::Receipt>,
    pub(super) id: u64,
    pub(super) path: PathBuf,
    pub(super) back: Vec<PathBuf>,
    pub(super) forward: Vec<PathBuf>,
    // The checkbox is a draft until Enter. The submitted term is independent
    // of subsequent edits, so refreshes cannot start a new search while typing.
    pub(super) include_subfolders: bool,
    pub(super) query: String,
    pub(super) flat: bool,
    pub(super) flat_count: usize,
    pub(super) flat_skipped: usize,
    pub(super) entries: quick_filter::Listing,
    pub(super) facet_start: usize,
    pub(super) filter_scroll: Option<UniformListScrollHandle>,
    pub(super) selected: BTreeSet<usize>,
    pub(super) cursor: Option<usize>,
    pub(super) anchor: Option<usize>,
    pub(super) scroll: UniformListScrollHandle,
    pub(super) layout: Option<LayoutMode>,
    pub(super) media_folder: bool,
    pub(super) sort: usize,
    pub(super) desc: bool,
    pub(super) busy: bool,
    pub(super) refresh_pending: bool,
    pub(super) error: Option<String>,
    pub(super) cancel: Arc<AtomicBool>,
    pub(super) space: Option<(u64, u64)>,
}
impl Tab {
    pub(super) fn new(path: PathBuf) -> Self {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self {
            archive: None,
            reveal_program: None,
            handoff: None,
            id: COUNTER.fetch_add(1, Ordering::Relaxed),
            path,
            back: vec![],
            forward: vec![],
            include_subfolders: false,
            query: String::new(),
            flat: false,
            flat_count: 0,
            flat_skipped: 0,
            entries: Default::default(),
            facet_start: 0,
            filter_scroll: None,
            selected: BTreeSet::new(),
            cursor: None,
            anchor: None,
            scroll: UniformListScrollHandle::new(),
            layout: None,
            media_folder: false,
            sort: 0,
            desc: false,
            busy: false,
            refresh_pending: false,
            error: None,
            cancel: Arc::new(AtomicBool::new(false)),
            space: None,
        }
    }
    pub(super) fn has_locations(&self) -> bool {
        self.flat || self.searching_subfolders()
    }
    pub(super) fn paths(&self) -> Vec<PathBuf> {
        self.selected
            .iter()
            .filter_map(|i| self.entries.get(*i).map(|e| e.path.clone()))
            .collect()
    }
    pub(super) fn clear(&mut self) {
        self.reveal_program = None;
        self.handoff = None;
        self.selected.clear();
        self.cursor = None;
        self.anchor = None;
    }
    pub(super) fn reset(&mut self) {
        self.include_subfolders = false;
        self.query.clear();
        self.entries = Default::default();
        self.filter_scroll = None;
        self.facet_start = 0;
        self.invalidate_rows();
    }
    pub(super) fn invalidate_rows(&mut self) {
        if self
            .archive
            .as_ref()
            .is_some_and(|a| !self.path.starts_with(&a.path))
        {
            self.archive = None;
        }
        self.clear();
        self.entries.clear();
        self.flat_count = 0;
        self.flat_skipped = 0;
        self.media_folder = false;
        self.error = None;
        self.space = None;
        self.scroll = UniformListScrollHandle::new();
    }
    pub(super) fn reveal(&mut self, path: &Path, width: f32) -> bool {
        // An external reveal must not lose its selection to a stale filter.
        self.close_filter();
        let Some(index) = self.entries.iter().position(|entry| {
            entry.path.as_os_str().eq_ignore_ascii_case(path.as_os_str())
        }) else {
            return false;
        };
        self.selected = BTreeSet::from([index]);
        self.cursor = Some(index);
        self.anchor = self.cursor;
        self.scroll
            .scroll_to_item(index / self.mode().cols(width), ScrollStrategy::Nearest);
        true
    }
    pub(super) fn replace(&mut self, entries: Vec<Entry>) {
        let keep: HashSet<_> = self.paths().into_iter().collect();
        let old_mode = self.mode();
        self.media_folder = !self.flat && self.archive.is_none() && entries.iter().any(|e| media(e).is_some());
        if self.mode() != old_mode {
            self.scroll = UniformListScrollHandle::new();
        }
        self.entries.replace(entries);
        self.selected = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| keep.contains(&e.path).then_some(i))
            .collect();
        let revealed = self.reveal_program.take()
            .is_none_or(|(path, width)| self.reveal(&path, width));
        if let Some(ready) = self.handoff.take() {
            let _ = ready.send(revealed);
        }
        self.cursor = self.selected.first().copied();
        self.anchor = self.cursor;
    }
}
impl Drop for Tab {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
pub(super) struct Pane {
    pub(super) tabs: Vec<Tab>,
    pub(super) at: usize,
}
impl Pane {
    pub(super) fn tab(&self) -> &Tab {
        &self.tabs[self.at]
    }
    pub(super) fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.at]
    }
}
