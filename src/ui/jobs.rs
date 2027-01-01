//! One FIFO for shell operations. Analysis owns a separate read slot; queued
//! mutations don't run between a safety check and its corresponding operation.
use super::*;
use crate::shell::{FileProgress, identity::Guards};
use std::collections::VecDeque;

// Drive letters are deliberately conservative. UNC, devices and unknown work
// go through the serial path. The CPU/GPU analysis slot remains single-owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Drives(u32);

impl Drives {
    pub const ALL: Self = Self(u32::MAX);
    pub fn disjoint(self, other: Self) -> bool {
        self.0 & other.0 == 0
    }

    fn of(path: &Path) -> u32 {
        use std::path::{Component, Prefix};
        match path.components().next() {
            Some(Component::Prefix(p)) => match p.kind() {
                Prefix::Disk(v) | Prefix::VerbatimDisk(v) if v.is_ascii_alphabetic() => {
                    1 << (v.to_ascii_uppercase() - b'A')
                }
                _ => u32::MAX,
            },
            _ => u32::MAX,
        }
    }
    fn paths(paths: &[PathBuf]) -> u32 {
        paths.iter().fold(0, |m, p| m | Self::of(p))
    }
    pub(super) fn file(work: &Work) -> Self {
        let mask =
            match work {
                Work::CopyTree { paths: files, dest: to, .. }
                | Work::Shell(Job::Copy(files, to) | Job::Move(files, to))
                | Work::Archive(files, to) => Self::paths(files) | Self::of(to),
                Work::Shell(Job::Recycle(files)) => Self::paths(files),
                Work::Shell(Job::Rename(file, _) | Job::NewFolder(file, _))
                | Work::Paste(_, file) => Self::of(file),
                Work::Extract(req) => Self::of(&req.source) | Self::of(&req.dest),
                _ => u32::MAX,
            };
        Self(if mask == 0 { u32::MAX } else { mask })
    }
    pub fn analysis(task: &space_app::Task, s: &SpacePanel) -> Self {
        use space_app::Task;
        let cache = Self::of(&s.cfg.folder());
        let mask = match task {
            Task::Scan => Self::paths(&s.cfg.roots) | cache,
            Task::ScopeScan => Self::paths(&s.cfg.scope) | cache,
            Task::Find if !s.cfg.scope.is_empty() => Self::paths(&s.cfg.scope) | cache,
            Task::Find => s
                .data
                .roots
                .iter()
                .fold(cache, |m, &i| m | Self::of(&s.data.rows[i].path)),
            Task::Load => cache,
            _ => u32::MAX,
        };
        Self(mask)
    }
}

fn capture(work: &Work) -> Arc<Guards> {
    match work {
        Work::Shell(Job::Copy(paths, dest) | Job::Move(paths, dest)) => {
            Guards::capture(paths, Some(dest), true)
        }
        Work::Shell(Job::Recycle(paths)) => Guards::capture(paths, None, true),
        Work::Shell(Job::Rename(path, _)) => Guards::capture([path], path.parent(), false),
        Work::Shell(Job::NewFolder(dir, _)) | Work::Paste(_, dir) => {
            Guards::capture([], Some(dir), false)
        }
        Work::CopyTree { paths, dest, .. } | Work::Archive(paths, dest) => {
            Guards::capture(paths, Some(dest), false)
        }
        Work::Extract(request) => Guards::capture([&request.source], Some(&request.dest), false),
        Work::Batch(changes) => Guards::capture(
            changes.iter().filter(|c| c.changed).map(|c| &c.source), None, false,
        ),
        Work::Undo(_) | Work::ClearHistory => Guards::capture([], None, false),
    }
}

#[derive(Clone)]
pub(super) enum Retry {
    Analysis(space_app::Task),
    Copy(Vec<PathBuf>, PathBuf, Arc<Guards>),
    Move(Vec<PathBuf>, PathBuf, Arc<Guards>),
    Recycle(Vec<PathBuf>, Arc<Guards>),
    Plan(space_app::Task),
}

impl Retry {
    fn for_work(work: &Work, guards: &Arc<Guards>) -> Option<Self> {
        match work {
            Work::Shell(Job::Copy(paths, to)) => Some(Self::Copy(paths.clone(), to.clone(), guards.clone())),
            Work::Shell(Job::Move(paths, to)) => Some(Self::Move(paths.clone(), to.clone(), guards.clone())),
            Work::Shell(Job::Recycle(paths)) => Some(Self::Recycle(paths.clone(), guards.clone())),
            _ => None,
        }
    }
    fn failed_only(mut self, effects: &[crate::history::Effect]) -> Option<Self> {
        let (selected, guards) = match &mut self {
            Self::Copy(paths, _, guards) | Self::Move(paths, _, guards)
            | Self::Recycle(paths, guards) => (paths, guards),
            _ => return Some(self),
        };
        let failed: HashSet<_> = effects
            .iter()
            .filter(|e| !e.ok)
            .filter_map(|e| e.source.as_ref())
            .collect();
        let done: HashSet<_> = effects
            .iter()
            .filter(|e| e.ok)
            .filter_map(|e| e.source.as_ref())
            .collect();
        selected.retain(|p| failed.contains(p) && !done.contains(p));
        if selected.is_empty() {
            return None;
        }
        *guards = guards.subset(selected);
        Some(self)
    }
}

pub(super) struct FileTicket {
    pub label: String,
    pub paths: Vec<String>,
    pub progress: Arc<FileProgress>,
    pub work: Option<Work>,
    retry: Option<Retry>,
    pub planned: bool,
    history_revision: u64,
    pub drives: Drives,
}
impl FileTicket {
    fn new(work: Work, plan: Option<space_app::Task>) -> Self {
        let guards = capture(&work);
        Self::with_guards(work, plan, guards)
    }

    fn with_guards(work: Work, plan: Option<space_app::Task>, guards: Arc<Guards>) -> Self {
        let label = match &work {
            Work::CopyTree { paths, dest, .. } => crate::tf!(
                "保留結構複製 {} 個檔案至 {}", "階層を保ち {} ファイルを {} にコピー",
                "Copy {} files with folders to {}", paths.len(), dest.display()
            ),
            Work::Shell(Job::Copy(f, to)) => crate::tf!("複製 {} 項至 {}", "{} 件を {} にコピー", "Copy {} items to {}", f.len(), to.display()),
            Work::Shell(Job::Move(f, to)) => crate::tf!("移動 {} 項至 {}", "{} 件を {} に移動", "Move {} items to {}", f.len(), to.display()),
            Work::Shell(Job::Recycle(f)) => crate::tf!(
                "移至資源回收筒 · {} 項",
                "ごみ箱に移動 · {} 件",
                "Move to Recycle Bin · {} items", f.len()),
            Work::Shell(Job::NewFolder(_, n)) => crate::tf!("建立資料夾 · {n}", "フォルダーを作成 · {n}", "Create folder · {n}"),
            Work::Shell(Job::Rename(_, n)) => crate::tf!("重新命名為 {n}", "{n} に名前を変更", "Rename to {n}"),
            Work::Paste(..) => crate::tr!("智慧貼上", "スマート貼り付け", "Smart paste").into(),
            Work::Extract(..) => crate::tr!("解壓縮", "展開", "Extract").into(),
            Work::Archive(..) => crate::tr!("建立壓縮檔", "圧縮ファイルを作成", "Create archive").into(),
            Work::Batch(v) => crate::tf!("批次重新命名 · {} 項", "一括名前変更 · {} 件", "Batch rename · {} items", v.len()),
            Work::Undo(_) => crate::tr!("復原操作", "操作を元に戻す", "Undo operation").into(),
            Work::ClearHistory => crate::tr!("清除操作紀錄", "操作履歴を消去", "Clear activity history").into(),
        };
        let mut paths = Vec::new();
        let mut route = |source: Option<&PathBuf>, dest: Option<&Path>| {
            if let Some(p) = source {
                paths.push(crate::tf!("來源　{}", "元　{}", "From  {}", p.display()));
            }
            if let Some(p) = dest {
                paths.push(crate::tf!("目的地　{}", "先　{}", "To  {}", p.display()));
            }
        };
        match &work {
            Work::Shell(Job::Copy(items, dest) | Job::Move(items, dest))
            | Work::CopyTree { paths: items, dest, .. } | Work::Archive(items, dest) =>
                route(items.first(), Some(dest)),
            Work::Shell(Job::Rename(path, name)) =>
                route(Some(path), Some(&path.with_file_name(name))),
            Work::Shell(Job::Recycle(items)) => route(items.first(), None),
            Work::Shell(Job::NewFolder(dir, name)) => route(None, Some(&dir.join(name))),
            Work::Extract(req) => route(Some(&req.source), Some(&req.dest)),
            Work::Paste(_, dest) => route(None, Some(dest)),
            Work::Batch(items) => if let Some(item) = items.first() {
                route(Some(&item.source), Some(&item.source.with_file_name(&item.name)));
            },
            _ => {}
        }
        let planned = plan.is_some();
        let retry = plan.map(Retry::Plan).or_else(|| Retry::for_work(&work, &guards));
        Self {
            label,
            paths,
            drives: Drives::file(&work),
            history_revision: 0,
            progress: Arc::new(FileProgress::guarded(guards)),
            work: Some(work),
            retry,
            planned,
        }
    }
}

pub(super) struct Notice {
    pub record: Option<u64>,
    pub paths: Vec<String>,
    pub label: String,
    pub message: String,
    pub failed: bool,
    pub retry: Option<Retry>,
}

#[derive(Default)]
pub(super) struct Jobs {
    pub files: VecDeque<FileTicket>,
    pub notices: VecDeque<Arc<Notice>>,
    // Freeze the source while a recycle/rename prompt is waiting for input.
    pub(super) confirming: Option<Arc<Guards>>,
}
impl Drop for Jobs {
    fn drop(&mut self) {
        for job in &self.files {
            job.progress.cancel();
        }
    }
}
impl Jobs {
    pub fn notice(&mut self, label: String, message: String, failed: bool, retry: Option<Retry>) {
        self.notices.push_front(Arc::new(Notice {
            record: None,
            paths: Vec::new(),
            label,
            message,
            failed,
            retry,
        }));
        self.notices.truncate(12);
    }
    pub fn complete(
        &mut self,
        result: &Result<String, String>,
        latest: Option<&crate::history::Record>,
    ) -> bool {
        let Some(job) = self.files.pop_front() else {
            return false;
        };
        let cancelled = job.progress.cancelled() && result.is_err();
        let retry = if result.is_err() && !cancelled {
            job.retry.and_then(|retry| match retry {
                Retry::Plan(_) => Some(retry),
                _ => latest.and_then(|record| retry.failed_only(&record.effects)),
            })
        } else {
            None
        };
        let message = match result {
            Ok(t) | Err(t) => t.clone(),
        };
        self.notice(job.label, message, result.is_err() && !cancelled, retry);
        if let Some(notice) = self.notices.front_mut().and_then(Arc::get_mut) {
            notice.paths = job.paths;
            notice.record = latest.map(|record| record.id);
        }
        job.planned
    }
}

impl Browser {
    pub(super) fn conflicts(&self, task: &space_app::Task) -> bool {
        if matches!(task, space_app::Task::Load) {
            return false;
        }
        self.jobs
            .files
            .front()
            .is_some_and(|job| !Drives::analysis(task, &self.space).disjoint(job.drives))
    }
    pub(super) fn queue_work(&mut self, work: Work, plan: Option<space_app::Task>) {
        self.submit_ticket(FileTicket::new(work, plan));
    }
    pub(super) fn queue_confirmed(&mut self, job: Job) {
        let work = Work::Shell(job);
        let Some(guards) = self.jobs.confirming.take() else {
            self.error(crate::tr!(
                "無法確認原始項目，請重新選取。",
                "元の項目を確認できません。選び直してください。",
                "Could not identify the original item. Select it again."
            ));
            return;
        };
        self.submit_ticket(FileTicket::with_guards(work, None, guards));
    }
    fn submit_ticket(&mut self, mut item: FileTicket) {
        item.history_revision = self.queue.revision;
        if item.planned {
            // Do not displace the running ticket. Its completion pops the front.
            let running = self.jobs.files.front().is_some_and(|job| job.work.is_none());
            self.jobs.files.insert(usize::from(running), item);
        } else {
            self.jobs.files.push_back(item);
        }
        self.pending = self.jobs.files.len();
        self.info(
            if self.pending > 1
                || self.space.task.is_some()
                    && !self.space.loading()
                    && self
                        .jobs
                        .files
                        .front()
                        .is_some_and(|job| !self.space.drives_busy.disjoint(job.drives))
            {
                crate::tr!(
                    "工作已排入佇列，可在「背景工作」查看或取消。",
                    "キューに追加しました。「バックグラウンドタスク」で確認やキャンセルができます。",
                    "Task queued. View or cancel it in Background tasks."
                )
            } else {
                crate::tr!("正在處理檔案…", "ファイルを処理しています…", "Processing files…")
            },
        );
        self.dispatch_files();
    }
    pub(super) fn dispatch_files(&mut self) {
        while let Some(front) = self.jobs.files.front_mut() {
            if self.space.task.is_some()
                && !self.space.loading()
                && !self.space.drives_busy.disjoint(front.drives)
            {
                return;
            }
            let Some(work) = front.work.take() else {
                return;
            };
            if self.queue.send((work, front.progress.clone(), front.history_revision)).is_ok() {
                return;
            }
            self.jobs.files.pop_front();
            self.pending = self.jobs.files.len();
            self.error(crate::tr!("無法連接至檔案工作執行緒。", "ファイル処理用のスレッドに接続できません。", "Couldn’t connect to the file worker."));
        }
    }
    pub(super) fn cancel_file(&mut self, p: &Arc<FileProgress>, cx: &mut Cx) {
        let Some(idx) = self
            .jobs
            .files
            .iter()
            .position(|j| Arc::ptr_eq(&j.progress, p))
        else {
            return;
        };
        if self.jobs.files[idx].work.is_some() {
            self.jobs.files.remove(idx);
            self.pending = self.jobs.files.len();
            self.info(crate::tr!("已取消排隊的檔案操作。", "待機中のファイル操作をキャンセルしました。", "Queued file operation canceled."));
            self.wake_jobs(cx);
        } else if !p.started() || p.can_pause() {
            p.cancel();
        }
        cx.notify();
    }

    pub(super) fn toggle_jobs(&mut self, cx: &mut Cx) {
        self.more_open = false;
        self.menu = None;
        self.jobs_open = !self.jobs_open;
        self.job_generation = self.job_generation.wrapping_add(1);
        let ticket = self.job_generation;
        if self.jobs_open {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(300))
                        .await;
                    if this
                        .update(cx, |this, cx| {
                            if !this.jobs_open || ticket != this.job_generation {
                                return false;
                            }
                            if this.pending > 0 {
                                cx.notify();
                            }
                            true
                        })
                        .ok()
                        != Some(true)
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        cx.notify();
    }
    pub(super) fn retry_work(&mut self, notice: &Arc<Notice>, w: &mut Window, cx: &mut Cx) {
        if !self.jobs.notices.iter().any(|n| Arc::ptr_eq(n, notice)) {
            return;
        }
        let Some(retry) = notice.retry.as_ref() else {
            return;
        };
        self.jobs_open = false;
        match retry {
            Retry::Analysis(task) => self.retry_analysis(task.clone(), w, cx),
            Retry::Copy(paths, to, guards) | Retry::Move(paths, to, guards) => {
                let job = if matches!(retry, Retry::Move(..)) {
                    Job::Move(paths.clone(), to.clone())
                } else {
                    Job::Copy(paths.clone(), to.clone())
                };
                self.submit_ticket(FileTicket::with_guards(Work::Shell(job), None, guards.clone()));
            }
            Retry::Recycle(paths, guards) => {
                self.prompt_guarded(Modal::Recycle(paths.clone()), Some(guards.clone()), w, cx);
            }
            Retry::Plan(task) => {
                // Never replay destructive operations by stale catalog row number.
                let page = if matches!(task, space_app::Task::RecycleOne(..)) {
                    SpacePage::Dups
                } else {
                    SpacePage::Plan
                };
                self.space_open(page, w, cx);
                self.space.info(crate::tr!(
                    "請重新確認目前的檔案，再執行整理。",
                    "現在のファイルをもう一度確認してから整理を実行してください。",
                    "Review the current files before running cleanup."
                ));
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{FileTicket, Job, Jobs, PathBuf, Retry, Work};
    #[test]
    fn v012_same_drive_queues_but_distinct_local_disks_can_overlap() {
        use super::Drives;
        let copy = Drives::file(&Work::Shell(Job::Copy(
            vec![r"D:\source".into()],
            r"E:\target".into(),
        )));
        let other = |path: &str| Drives::file(&Work::Shell(Job::Recycle(vec![path.into()])));
        assert!(!copy.disjoint(other(r"d:\read")));
        assert!(!copy.disjoint(other(r"\\?\E:\write")));
        assert!(copy.disjoint(other(r"F:\different")));
        assert!(!copy.disjoint(other(r"\\server\share\unknown")));
        assert!(!copy.disjoint(Drives::ALL));
    }

    #[test]
    fn v012_retry_filters_out_successes_even_for_mixed_results() {
        let a = PathBuf::from("a");
        let b = PathBuf::from("b");
        let mut queue = Jobs::default();
        queue.files.push_back(FileTicket::new(
            Work::Shell(Job::Copy(vec![a.clone(), b.clone()], "dest".into())),
            None,
        ));
        let retry = queue.files.pop_front().unwrap().retry.unwrap();
        let effects = [
            crate::history::Effect::success(Some(a), None),
            crate::history::Effect::failed(Some(b.clone()), None, "busy".into()),
        ];
        let Some(Retry::Copy(todo, ..)) = retry.failed_only(&effects) else {
            panic!("retry missing")
        };
        assert_eq!(todo, vec![b]);
    }
}
