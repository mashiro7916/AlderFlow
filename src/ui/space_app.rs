//! Workspace state shared by storage analysis, search and optional duplicate review.
mod cleanup;
mod navigation;
mod queue;
mod worker;

use super::*;
use crate::space::{self, Catalog, Changes, Control, Duplicates, Settings};
use crate::{
    media_compare,
    space::{db, scan},
};
use std::collections::BTreeMap;
use std::time::Duration;
use worker::{index_size, missing_scope, run};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Page {
    Home,
    Tree,
    Map,
    Types,
    Large,
    Find,
    Dups,
    History,
    Plan,
    Settings,
}
impl Page {
    pub fn section(self) -> Option<Self> {
        match self {
            Self::Home | Self::Types => Some(Self::Home),
            Self::Tree | Self::Map => Some(Self::Tree),
            Self::Large | Self::Plan => Some(Self::Large),
            Self::History => Some(Self::History),
            _ => None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Home => crate::tr!("空間總覽", "容量の概要", "Overview"),
            Self::Tree => crate::tr!("空間瀏覽", "容量の内訳", "Explore usage"),
            Self::Map => crate::tr!("磁碟地圖", "ディスクマップ", "Disk map"),
            Self::Types => crate::tr!("檔案類型", "ファイルの種類", "File types"),
            Self::Large => crate::tr!("清理建議", "整理の提案", "Cleanup tips"),
            Self::Find => crate::tr!("高速搜尋", "高速検索", "Quick search"),
            Self::Dups => crate::tr!("重複檔案", "重複ファイル", "Duplicates"),
            Self::History => crate::tr!("容量歷史", "容量の履歴", "Usage history"),
            Self::Plan => crate::tr!("整理清單", "整理リスト", "Cleanup list"),
            Self::Settings => crate::tr!("掃描設定", "スキャン設定", "Scan settings"),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cleanup {
    Large,
    Old,
    Empty,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum List {
    Roots,
    Exclude,
    Scope,
    Protect,
    Prefer,
    Discard,
    Storage,
    Move,
}
#[derive(Clone)]
pub(crate) enum Task {
    Load,
    Scan,
    ScopeScan,
    Find,
    Save,
    Compare,
    Clear,
    Organize(Option<PathBuf>),
    RecycleOne(usize, Option<usize>),
}
pub(crate) enum Output {
    Index(Catalog, Vec<u64>, bool),
    Dups,
    History(Vec<u64>, Option<Changes>),
    Ready(
        Vec<PathBuf>,
        Option<PathBuf>,
        BTreeMap<PathBuf, u64>,
        Option<usize>,
    ),
    Cleared,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IndexWork {
    Load,
    Scan,
    Scope,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CompareStart {
    Queue,
    LoadFirst,
    Now,
    Missing,
}

fn compare_start(index: Option<IndexWork>, has_rows: bool, saved: bool) -> CompareStart {
    if index.is_some() {
        CompareStart::Queue
    } else if has_rows {
        CompareStart::Now
    } else if saved {
        CompareStart::LoadFirst
    } else {
        CompareStart::Missing
    }
}

// Consume the request even if the index failed or was cancelled at commit time.
// No subsequent task may accidentally run a stale comparison.
fn take_queued_compare(
    queued: &mut bool,
    job: Option<IndexWork>,
    control: &Control,
    output: &Result<Output, String>,
) -> bool {
    job.is_some()
        && std::mem::take(queued)
        && !control.cancelled.load(Ordering::Relaxed)
        && matches!(output, Ok(Output::Index(data, _, _)) if !data.rows.is_empty())
}

fn switch_list(
    from: Page,
    to: Page,
    list: &mut UniformListScrollHandle,
    scrolls: &mut std::collections::HashMap<Page, UniformListScrollHandle>,
) {
    if from == to {
        return;
    }
    let next = scrolls
        .remove(&to)
        .unwrap_or_else(UniformListScrollHandle::new);
    scrolls.insert(from, std::mem::replace(list, next));
}

fn analysis_section(current: Page, next: Page) -> Page {
    match next {
        Page::Home
        | Page::Tree
        | Page::Map
        | Page::Types
        | Page::Large
        | Page::Plan
        | Page::History => next,
        _ => current,
    }
}

impl Task {
    pub fn label(&self) -> &'static str {
        match self {
            Task::Scan => crate::tr!("掃描磁碟與資料夾", "ドライブとフォルダーをスキャン", "Scan drives and folders"),
            Task::Load => crate::tr!("讀取上次結果", "前回の結果を読み込む", "Load previous results"),
            Task::ScopeScan => crate::tr!("準備比對範圍", "比較範囲を準備", "Prepare comparison scope"),
            Task::Find => crate::tr!("重複檔案比對", "重複ファイルを比較", "Compare duplicates"),
            Task::Save => crate::tr!("儲存容量快照", "容量のスナップショットを保存", "Save usage snapshot"),
            Task::Compare => crate::tr!("比較容量變化", "容量の変化を比較", "Compare usage"),
            Task::Clear => crate::tr!("清除本機快取", "ローカルキャッシュを消去", "Clear local cache"),
            Task::Organize(_) => crate::tr!("檢查整理清單", "整理リストを確認", "Check cleanup list"),
            Task::RecycleOne(..) => crate::tr!("檢查保留副本", "残すコピーを確認", "Check retained copies"),
        }
    }
}

pub(crate) struct SpacePanel {
    pub visible: bool,
    pub(super) drives_busy: jobs::Drives,
    pub last_section: Page,
    pub settings_return: Page,
    pub scope_expanded: bool,
    pub top_folders: Vec<usize>,
    pub browse_selected: Option<usize>,
    pub browse_ratio: f32,
    pub browse_mode: u8,
    pub browse_drag: Option<(f32, f32)>,
    pub cleanup: Cleanup,
    pub custom_history: bool,
    pub goal_expanded: bool,
    scrolls: std::collections::HashMap<Page, UniformListScrollHandle>,
    pub find: super::search_controller::SearchPanel,
    pub scan_queued: bool,
    pub open_once: bool,
    pub saved_index: bool,
    index_work: Option<IndexWork>,
    pub compare_queued: bool,
    pub page: Page,
    pub cfg: Settings,
    saved_cfg: Settings,
    pub data: Arc<Catalog>,
    pub task: Option<Arc<Control>>,
    pub status: String,
    pub warn: bool,
    pub skipped: u64,
    pub folder: Option<usize>,
    pub kinds: Option<&'static str>,
    pub sort: u8,
    pub query: Entity<Input>,
    pub goal: Entity<Input>,
    pub matches: Vec<usize>,
    pub stop: Arc<AtomicBool>,
    pub searching: bool,
    pub large_min: u64,
    pub list: UniformListScrollHandle,
    pub dups: Arc<Duplicates>,
    pub compared: bool,
    pub review: super::compare_panel::CompareState,
    pub rule: usize,
    pub snapshots: Vec<u64>,
    pub start: Option<u64>,
    pub end: Option<u64>,
    pub changes: Option<Changes>,
    pub change_mode: usize,
    pub plan: BTreeSet<usize>,
    pub planned: Vec<usize>,
    pub estimate: u64,
    pub confirm: Option<Task>,
    pub used: u64,
    pub drives: Vec<(String, PathBuf, u64, u64)>,
    pub return_preview: bool,
    pub before: Option<BTreeMap<PathBuf, u64>>,
    pub awaiting: bool,
    recycling_one: Option<usize>,
    pub free_delta: String,
    pub tree_rows: Vec<usize>,
    pub zoom: f32,
    pub last_status: u64,
}
impl Drop for SpacePanel {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.cancel()
        }
        self.stop.store(true, Ordering::Relaxed);
    }
}
fn pref_file() -> Option<PathBuf> {
    if crate::storage::portable() {
        crate::storage::device_dir().map(|p| p.join("space.json"))
    } else {
        settings_file().map(|p| p.with_file_name("space.json"))
    }
}
impl SpacePanel {
    pub(super) fn new(cx: &mut Cx) -> Self {
        let (cfg, recovery) = session::read_settings::<Settings>(pref_file());
        let query = cx.new(|cx| Input::new(String::new(), crate::tr!(
            "搜尋檔名、資料夾或路徑",
            "ファイル名、フォルダー、パスを検索",
            "Search file names, folders or paths"
        ).into(), cx));
        let goal = cx.new(|cx| {
            Input::new(
                if cfg.target == 0 {
                    String::new()
                } else {
                    format!("{}GB", cfg.target as f64 / 1073741824.)
                },
                crate::tr!("例如 50GB", "例　50GB", "e.g. 50GB").into(),
                cx,
            )
        });
        Self {
            visible: false,
            drives_busy: jobs::Drives::ALL,
            last_section: Page::Home,
            settings_return: Page::Home,
            scope_expanded: false,
            top_folders: Vec::new(),
            browse_selected: None,
            browse_ratio: 0.50,
            browse_mode: 0,
            browse_drag: None,
            cleanup: Cleanup::Large,
            custom_history: false,
            goal_expanded: false,
            scrolls: Default::default(),
            find: Default::default(),
            scan_queued: false,
            open_once: false,
            saved_index: cfg.last > 0,
            index_work: None,
            compare_queued: false,
            page: Page::Home,
            saved_cfg: cfg.clone(),
            cfg,
            data: Arc::new(Catalog::default()),
            task: None,
            warn: recovery.is_some(),
            status: recovery.unwrap_or_else(|| crate::tr!(
                "選擇磁碟或資料夾後按「掃描」。", "ドライブまたはフォルダーを選択して「スキャン」を押してください。",
                "Choose a drive or folder, then select Scan."
            ).into()),
            skipped: 0,
            folder: None,
            kinds: None,
            sort: 0,
            query,
            goal,
            matches: vec![],
            stop: Arc::new(AtomicBool::new(false)),
            searching: false,
            large_min: 100 * 1024 * 1024,
            list: UniformListScrollHandle::new(),
            dups: Arc::new(Duplicates::default()),
            compared: false,
            review: Default::default(),
            rule: 0,
            snapshots: vec![],
            start: None,
            end: None,
            changes: None,
            change_mode: 0,
            plan: BTreeSet::new(),
            planned: vec![],
            estimate: 0,
            confirm: None,
            used: 0,
            drives: vec![],
            return_preview: false,
            before: None,
            awaiting: false,
            recycling_one: None,
            free_delta: String::new(),
            tree_rows: vec![],
            zoom: 1.,
            last_status: 0,
        }
    }
    pub fn save(&mut self) {
        let Some(file) = pref_file() else { return };
        if let Err(e) = self.save_changes(&file) {
            self.error(crate::tf!("無法儲存分析設定。{e}", "分析設定を保存できません。{e}", "Couldn’t save analysis settings. {e}"))
        }
    }
    // Merge only fields edited in this window. A background scan updating
    // its timestamp cannot roll back a newer list of roots or protected paths.
    fn save_changes(&mut self, file: &Path) -> Result<(), String> {
        let (latest, _) = session::read_settings::<Settings>(Some(file.to_path_buf()));
        let encode = |cfg: &Settings| serde_json::to_value(cfg).map_err(|e| e.to_string());
        let base = encode(&self.saved_cfg)?;
        let edits = encode(&self.cfg)?;
        let mut merged = encode(&latest)?;
        let changed_elsewhere = || crate::tr!(
            "另一個視窗已更改相同設定，請重新開啟視窗後再試。",
            "別のウィンドウで同じ設定が変更されました。ウィンドウを開き直してください。",
            "Another window changed the same setting. Reopen this window before trying again."
        ).to_owned();
        if latest.location != self.saved_cfg.location && latest.location != self.cfg.location {
            return Err(changed_elsewhere());
        }
        let before = base.as_object().ok_or_else(changed_elsewhere)?;
        let after = edits.as_object().ok_or_else(changed_elsewhere)?;
        let target = merged.as_object_mut().ok_or_else(changed_elsewhere)?;
        for key in before.keys().chain(after.keys()) {
            if before.get(key) == after.get(key) { continue; }
            if target.get(key) != before.get(key) && target.get(key) != after.get(key) && key != "last" {
                return Err(changed_elsewhere());
            }
            match after.get(key) {
                Some(v) => { target.insert(key.clone(), v.clone()); }
                None => { target.remove(key); }
            }
        }
        let committed: Settings = serde_json::from_value(merged).map_err(|e| e.to_string())?;
        session::write_settings(file, &committed)?;
        self.saved_cfg = committed.clone();
        self.cfg = committed;
        Ok(())
    }

    pub fn info(&mut self, t: impl Into<String>) {
        self.status = t.into();
        self.warn = false
    }
    pub fn error(&mut self, t: impl Into<String>) {
        self.status = t.into();
        self.warn = true
    }
    // Reading an immutable snapshot does not lock preferences or scan scopes.
    // Database operations still share a single task slot.
    pub fn busy(&self) -> bool {
        self.awaiting || (self.task.is_some() && !self.loading())
    }
    pub fn running(&self) -> bool {
        self.task.is_some() || self.awaiting
    }
    pub fn loading(&self) -> bool {
        self.index_work == Some(IndexWork::Load)
    }
    pub fn index_active(&self) -> bool {
        self.index_work.is_some()
    }
    pub fn can_request_scan(&self) -> bool {
        !self.awaiting
            && !self.scan_queued
            && self.index_work != Some(IndexWork::Scan)
            && self
                .task
                .as_ref()
                .is_none_or(|c| !c.cancelled.load(Ordering::Relaxed))
    }
    pub fn can_request_compare(&self) -> bool {
        space::DUPLICATE_ANALYSIS
            && !self.awaiting
            && !self.compare_queued
            && self
                .task
                .as_ref()
                .is_none_or(|t| self.index_active() && !t.cancelled.load(Ordering::Relaxed))
    }
    pub fn can_configure_compare(&self) -> bool {
        self.can_request_compare()
    }
    fn can_pick(&self, kind: List) -> bool {
        match kind {
            List::Scope => self.can_configure_compare(),
            List::Storage => {
                !crate::storage::portable() && !self.running() && !self.scan_queued && !self.compare_queued
            }
            _ => !self.busy(),
        }
    }
    pub fn reset_scroll(&mut self) {
        self.list = UniformListScrollHandle::new()
    }
    pub fn paths(&mut self, kind: List) -> &mut Vec<PathBuf> {
        match kind {
            List::Roots => &mut self.cfg.roots,
            List::Exclude => &mut self.cfg.exclude,
            List::Scope => &mut self.cfg.scope,
            List::Protect => &mut self.cfg.protect,
            List::Prefer => &mut self.cfg.prefer,
            List::Discard => &mut self.cfg.discard,
            _ => unreachable!(),
        }
    }
    pub fn toggle_path(&mut self, kind: List, p: PathBuf) {
        if !self.can_pick(kind) {
            return;
        }
        let list = self.paths(kind);
        if let Some(i) = list.iter().position(|v| v == &p) {
            list.remove(i);
        } else {
            list.push(p);
        }
        if matches!(kind, List::Roots | List::Exclude) {
            self.info(crate::tr!(
                "範圍已變更，按「掃描」套用新範圍。",
                "範囲を変更しました。「スキャン」を押して適用してください。",
                "Scope changed. Click Scan to apply it."
            ))
        }
        if kind == List::Protect {
            self.plan
                .retain(|&i| !self.cfg.protected(&self.data.rows[i].path));
            self.plan_totals()
        }
        self.save()
    }
    pub fn set_index(&mut self, data: Catalog, snapshots: Vec<u64>) {
        self.stop.store(true, Ordering::Relaxed);
        let keep: std::collections::HashMap<_, _> = self
            .plan
            .iter()
            .filter(|i| !self.dups.membership.contains_key(*i))
            .filter_map(|&i| self.data.rows.get(i))
            .map(|r| (r.path.clone(), (r.identity, r.size, r.modified)))
            .collect();
        let previous_folder = self
            .folder
            .and_then(|i| self.data.rows.get(i))
            .map(|r| r.path.clone());
        // Each location contributes its largest direct subfolders. Showing
        // ancestors and descendants together would count their bytes twice.
        let mut top = Vec::new();
        for &root in &data.roots {
            if !data.rows[root].dir {
                continue;
            }
            let previous = top.len();
            top.extend(
                data.members(Some(root))
                    .iter()
                    .copied()
                    .filter(|&id| data.rows[id].dir && data.totals[id].bytes != 0)
                    .take(5),
            );
            if previous == top.len() && data.totals[root].bytes > 0 {
                top.push(root);
            }
        }
        top.sort_unstable_by_key(|&id| std::cmp::Reverse(data.totals[id].bytes));
        top.truncate(5);
        self.top_folders = top;
        self.data = Arc::new(data);
        self.find.reset_base();
        self.scrolls.clear();
        self.snapshots = snapshots;
        self.start = self.snapshots.last().copied();
        self.end = None;
        self.changes = None;
        self.change_mode = 0;
        self.custom_history = false;
        self.browse_selected = None;
        self.reset_scroll();
        self.matches.clear();
        self.searching = false;
        self.dups = Arc::new(Duplicates::default());
        self.compared = false;
        self.review.partial = false;
        self.review.tab_pinned = false;
        self.review.tab = 0;
        if self.review.draft.is_none() {
            self.review.close();
        }
        self.plan.clear();
        if !keep.is_empty() {
            for (i, row) in self.data.rows.iter().enumerate() {
                if keep.get(&row.path) == Some(&(row.identity, row.size, row.modified))
                    && !self.data.is_stale(i)
                    && self.cfg.can_plan(row)
                {
                    self.plan.insert(i);
                }
            }
        }
        self.plan_totals();
        self.kinds = None;
        let folder =
            previous_folder.and_then(|p| self.data.rows.iter().position(|r| r.dir && r.path == p));
        self.enter_folder(folder);
    }
}

#[cfg(test)]
mod index_progress_regression;
#[cfg(test)]
mod video_speed_test;
