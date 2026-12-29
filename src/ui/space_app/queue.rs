//! Schedule analysis, stream matches and dispatch completed work back to the UI.
use super::*;

impl SpacePanel {
    fn receive_matches(&mut self, control: &Control) {
        use media_compare::Delta;
        let events = std::mem::take(&mut *control.events.lock().unwrap());
        if events.is_empty() {
            return;
        }
        let mut changed_plan = false;
        for event in events {
            match event {
                Delta::Start => {
                    // Previously marked copies cannot silently become ordinary files.
                    let old = self.plan.len();
                    self.plan
                        .retain(|id| !self.dups.membership.contains_key(id));
                    changed_plan |= old != self.plan.len();
                    self.compared = true;
                    self.review.close();
                    self.review.partial = true;
                    self.review.tab_pinned = false;
                    self.review.tab = 0;
                    if self.page == Page::Dups {
                        self.reset_scroll();
                    }
                    let mut d = Duplicates::default();
                    d.report.rules = self.cfg.compare.clone();
                    d.report.roots = self.cfg.scope.clone();
                    d.report.cross = self.cfg.cross;
                    self.dups = Arc::new(d);
                }
                Delta::Exact(group) => {
                    if group.iter().all(|i| self.plan.contains(i)) {
                        self.plan.remove(&group[0]);
                        changed_plan = true;
                    }
                    Arc::make_mut(&mut self.dups).append(group, &self.data);
                }
                Delta::Match(pair) => Arc::make_mut(&mut self.dups).report.push_match(pair),
                Delta::Issue(i, message) => Arc::make_mut(&mut self.dups)
                    .report
                    .issues
                    .push((i, message)),
            }
        }
        Arc::make_mut(&mut self.dups).report.flush_groups();
        if changed_plan {
            self.plan_totals();
        }
        if !self.review.tab_pinned && self.review.preview.is_none() {
            let d = &self.dups;
            let tab = self.review.tab;
            if !((tab == 0 && !d.groups.is_empty())
                || ((1..=4).contains(&tab) && !d.report.tabs[tab].is_empty()))
            {
                self.review.tab = if !d.groups.is_empty() {
                    0
                } else {
                    (1..=4)
                        .find(|&i| !d.report.tabs[i].is_empty())
                        .unwrap_or(if d.report.issues.is_empty() { 0 } else { 5 })
                };
            }
        }
    }
}

impl Browser {
    pub(crate) fn request_compare(&mut self, cx: &mut Cx) {
        if !self.space.can_request_compare() {
            return;
        }
        let s = &mut self.space;
        if s.cfg.cross && s.cfg.scope.len() < 2 {
            s.error("只比不同位置時，請先加入至少兩個比對資料夾。");
            cx.notify();
            return;
        }
        if let Err(e) = s.cfg.compare.validate() {
            s.error(e);
            cx.notify();
            return;
        }
        if s.data.rows.is_empty()
            && !s.saved_index
            && s.cfg.roots.is_empty()
            && s.cfg.scope.is_empty()
            && !s.index_active()
        {
            self.pick_for_task(List::Scope, true, cx);
            return;
        }
        s.compare_queued = true;
        self.wake_jobs(cx);
        cx.notify();
    }

    // Index writers share a single slot. Only file work on independent
    // volumes can overlap an active analysis.
    pub(in crate::ui) fn wake_jobs(&mut self, cx: &mut Cx) {
        self.dispatch_files();
        if self.space.running() {
            return;
        }
        let s = &mut self.space;
        let task = if s.scan_queued {
            Task::Scan
        } else if space::DUPLICATE_ANALYSIS && s.compare_queued {
            match compare_start(s.index_work, !s.data.rows.is_empty(), s.saved_index) {
                CompareStart::Queue => return,
                CompareStart::LoadFirst => Task::Load,
                _ if !s.cfg.scope.is_empty() && !missing_scope(&s.cfg, &s.data).is_empty() => {
                    Task::ScopeScan
                }
                CompareStart::Missing if !s.cfg.roots.is_empty() => Task::Scan,
                CompareStart::Missing => {
                    s.compare_queued = false;
                    s.info("請加入要比對的資料夾。");
                    return;
                }
                CompareStart::Now => Task::Find,
            }
        } else {
            return;
        };
        if self.conflicts(&task) {
            return;
        }
        if matches!(task, Task::Scan) {
            self.space.scan_queued = false;
        }
        if matches!(task, Task::Find) {
            self.space.compare_queued = false;
        }
        self.space_task(task, cx);
    }

    pub(in crate::ui) fn retry_analysis(&mut self, task: Task, w: &mut Window, cx: &mut Cx) {
        match task {
            Task::Find | Task::ScopeScan => {
                self.space_open(Page::Dups, w, cx);
                self.request_compare(cx);
            }
            Task::Load | Task::Scan | Task::Compare => self.space_task(task, cx),
            _ => (),
        }
    }

    pub(in crate::ui) fn stop_analysis(&mut self, cx: &mut Cx) {
        if self.space.index_active() {
            self.space.compare_queued = false;
        }
        if let Some(c) = &self.space.task {
            c.cancel();
        }
        cx.notify();
    }
    pub(in crate::ui) fn cancel_queued_scan(&mut self, cx: &mut Cx) {
        self.space.scan_queued = false;
        self.space.compare_queued = false;
        self.space.info(if space::DUPLICATE_ANALYSIS {
            "已取消掃描排程及依賴此次掃描的比對。"
        } else {
            "已取消掃描排程。"
        });
        cx.notify();
    }

    pub(crate) fn cancel_queued_compare(&mut self, cx: &mut Cx) {
        if std::mem::take(&mut self.space.compare_queued) {
            self.space.info("已取消比對排程。");
            cx.notify();
        }
    }

    pub(crate) fn space_task(&mut self, task: Task, cx: &mut Cx) {
        if !space::DUPLICATE_ANALYSIS
            && matches!(task, Task::Find | Task::ScopeScan | Task::RecycleOne(..))
        {
            return;
        }
        if matches!(task, Task::Scan) {
            if !self.space.can_request_scan() {
                return;
            }
            if self.space.cfg.roots.is_empty() {
                self.pick_for_task(List::Roots, true, cx);
                return;
            }
            if self.space.running() || self.conflicts(&task) {
                self.space.scan_queued = true;
                self.space.info("掃描已排入背景工作，可在右上角取消。");
                cx.notify();
                return;
            }
        }
        if self.space.running() || self.conflicts(&task) {
            self.space.error("請等候目前的工作完成。");
            cx.notify();
            return;
        }
        self.space.confirm = None;
        if let Task::RecycleOne(target, other) = &task {
            if !self.space.can_delete_duplicate(*target, *other) {
                self.space
                    .error("比對結果已失效或沒有可保留的副本，已停止刪除。");
                cx.notify();
                return;
            }
            self.space.review.preview = None;
        }
        if matches!(task, Task::Find) && self.space.data.rows.is_empty() {
            self.space.info("請選擇要比對的資料夾。");
            cx.notify();
            return;
        }
        if matches!(task, Task::Organize(_))
            && self.space.review.partial
            && !self.space.dups.groups.is_empty()
        {
            self.space
                .error("比對尚未完成，請完成比對後再整理重複檔案。");
            cx.notify();
            return;
        }
        let c = Arc::new(Control::default());
        if matches!(task, Task::Find) {
            c.begin_compare();
        }
        let completed = c.clone();
        let request = task.clone();
        c.stage("準備工作");
        self.space.index_work = match task {
            Task::Load => Some(IndexWork::Load),
            Task::Scan => Some(IndexWork::Scan),
            Task::ScopeScan => Some(IndexWork::Scope),
            _ => None,
        };
        self.space.drives_busy = jobs::Drives::analysis(&task, &self.space);
        self.space.task = Some(c.clone());
        self.space.last_status = space::now();
        let cfg = self.space.cfg.clone();
        let data = self.space.data.clone();
        let dups = self.space.dups.clone();
        let planned = self.space.planned.clone();
        let (start, end) = (self.space.start, self.space.end);
        let progress = c.clone();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(if progress.is_comparing() {
                        500
                    } else {
                        160
                    }))
                    .await;
                if this
                    .update(cx, |this, cx| {
                        if this
                            .space
                            .task
                            .as_ref()
                            .is_some_and(|v| Arc::ptr_eq(v, &progress))
                        {
                            if progress.is_comparing() {
                                this.space.receive_matches(&progress);
                            }
                            if this.space.visible || this.jobs_open {
                                cx.notify()
                            }
                            true
                        } else {
                            false
                        }
                    })
                    .ok()
                    != Some(true)
                {
                    break;
                }
            }
        })
        .detach();
        let bg = cx.background_spawn(async move {
            let result = run(task, &c, &cfg, &data, &dups, &planned, start, end);
            let folder = cfg.folder();
            let used = index_size(&folder);
            (result, c.skipped.load(Ordering::Relaxed), used)
        });
        cx.spawn(async move |this, cx| {
            let (output, skipped, used) = bg.await;
            let _ = this.update(cx, |this, cx| {
                let s = &mut this.space;
                if completed.is_comparing() {
                    s.receive_matches(&completed);
                }
                s.task = None;
                let index_work = s.index_work.take();
                let loading = index_work == Some(IndexWork::Load);
                let was_queued = s.compare_queued;
                let follow_up =
                    take_queued_compare(&mut s.compare_queued, index_work, &completed, &output);
                let stopped = completed.cancelled.load(Ordering::Relaxed);
                // An empty saved snapshot may still be followed by an explicit user scan.
                let empty_load = loading
                    && !stopped
                    && matches!(&output, Ok(Output::Index(data, _, _)) if data.rows.is_empty());
                if follow_up || empty_load && was_queued {
                    s.compare_queued = true;
                }
                let failure = output.as_ref().err().cloned();
                let is_ready = matches!(&output, Ok(Output::Ready(..)));
                s.used = used;
                s.last_status = space::now();
                match output {
                    _ if loading && completed.cancelled.load(Ordering::Relaxed) => {
                        s.info("已取消載入，原有索引保持不變。")
                    }
                    Err(e) if completed.is_comparing() && s.review.partial => {
                        let message = if completed.cancelled.load(Ordering::Relaxed) {
                            "已停止比對"
                        } else {
                            &e
                        };
                        s.error(format!(
                            "{message} · 已保留部分結果，完全相同 {} 組、其他 {} 組",
                            s.dups.groups.len(),
                            s.dups.report.count()
                        ));
                        if s.page == Page::Find {
                            this.space_search(cx)
                        }
                    }
                    Err(e) => s.error(e),
                    Ok(Output::Index(data, snaps, fresh)) => {
                        if index_work == Some(IndexWork::Scope) {
                            let snapshots = s.snapshots.clone();
                            s.set_index(data, snapshots);
                            s.skipped = skipped;
                        } else {
                            s.saved_index = !data.rows.is_empty();
                            s.set_index(data, snaps);
                        }
                        if fresh {
                            if !s.data.rows.is_empty() {
                                s.scope_expanded = false;
                            }
                            s.cfg.last = space::now();
                            s.skipped = skipped;
                            s.save();
                        }
                        if s.data.rows.is_empty() {
                            s.info("選擇磁碟或資料夾後按「掃描」。")
                        } else {
                            s.info(format!(
                                "目前有 {} 個檔案、{} 個資料夾　略過 {} 項",
                                s.data.grand.files, s.data.grand.dirs, s.skipped
                            ))
                        }
                        if s.page == Page::Find {
                            this.space_search(cx)
                        }
                        if fresh {
                            this.space_drives(cx)
                        }
                    }
                    Ok(Output::Dups) => {
                        s.review.partial = false;
                        let details = completed.summary();
                        s.info(format!(
                            "完全相同 {} 組　其他條件符合 {} 組　略過 {skipped} 項　{details}",
                            s.dups.groups.len(),
                            s.dups.report.count()
                        ));
                        if s.page == Page::Find {
                            this.space_search(cx)
                        }
                    }
                    Ok(Output::History(snaps, changes)) => {
                        s.snapshots = snaps;
                        if s.start.is_none() {
                            s.start = s.snapshots.last().copied()
                        }
                        s.reset_scroll();
                        if changes.is_some() {
                            s.info("已比較兩個時間點的檔案占用變化。")
                        } else {
                            s.info("已保存目前索引的快照。")
                        }
                        s.changes = changes;
                    }
                    Ok(Output::Cleared) => {
                        s.set_index(Catalog::default(), vec![]);
                        s.cfg.last = 0;
                        s.saved_index = false;
                        s.skipped = 0;
                        s.cfg.auto = false;
                        s.save();
                        s.info("已清除本機索引、容量快照與比對快取。")
                    }
                    Ok(Output::Ready(paths, to, before, single)) => {
                        if completed.cancelled.load(Ordering::Relaxed) {
                            s.info("已取消，沒有執行檔案操作。");
                            this.wake_jobs(cx);
                            cx.notify();
                            return;
                        }
                        let job = match to {
                            Some(destination) => Job::Move(paths, destination),
                            None => Job::Recycle(paths),
                        };
                        s.info(if single.is_some() {
                            "正在移至資源回收筒…"
                        } else {
                            "正在處理整理清單…"
                        });
                        s.recycling_one = single;
                        s.awaiting = true;
                        s.before = single.is_none().then_some(before);
                        this.queue_work(Work::Shell(job), Some(request.clone()));
                        if this.pending == 0 {
                            this.space.awaiting = false;
                            this.space.recycling_one = None;
                            this.space.before = None;
                            this.space.error("無法啟動檔案操作。")
                        }
                    }
                }
                if !is_ready {
                    let failed = failure.is_some() && !stopped;
                    let retry = if failed {
                        match &request {
                            Task::Load
                            | Task::Scan
                            | Task::ScopeScan
                            | Task::Find
                            | Task::Compare => Some(jobs::Retry::Analysis(request.clone())),
                            Task::Organize(_) | Task::RecycleOne(..) => {
                                Some(jobs::Retry::Plan(request.clone()))
                            }
                            _ => None,
                        }
                    } else {
                        None
                    };
                    let message = if stopped {
                        "工作已停止".to_owned()
                    } else {
                        failure.unwrap_or_else(|| this.space.status.clone())
                    };
                    this.jobs
                        .notice(request.label().into(), message, failed, retry);
                }
                this.wake_jobs(cx);
                cx.notify()
            });
        })
        .detach();
        cx.notify()
    }
}
