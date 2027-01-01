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
            s.error(crate::tr!(
                "只比不同位置時，請先加入至少兩個比對資料夾。",
                "異なる場所だけを比較するには、フォルダーを 2 つ以上追加してください。",
                "Add at least two folders to compare different locations only."
            ));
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
                    s.info(crate::tr!("請加入要比對的資料夾。", "比較するフォルダーを追加してください。", "Add the folders to compare."));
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
            crate::tr!(
                "已取消掃描排程及依賴此次掃描的比對。",
                "待機中のスキャンとその結果を使う比較をキャンセルしました。",
                "Canceled the queued scan and the comparison that depended on it."
            )
        } else {
            crate::tr!("已取消掃描排程。", "待機中のスキャンをキャンセルしました。", "Queued scan canceled.")
        });
        cx.notify();
    }

    pub(crate) fn cancel_queued_compare(&mut self, cx: &mut Cx) {
        if std::mem::take(&mut self.space.compare_queued) {
            self.space.info(crate::tr!("已取消比對排程。", "待機中の比較をキャンセルしました。", "Queued comparison canceled."));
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
                self.space.info(crate::tr!(
                    "掃描已排入背景工作，可在右上角取消。",
                    "スキャンをバックグラウンドタスクに追加しました。右上からキャンセルできます。",
                    "Scan queued in Background tasks. Cancel it in the upper right."
                ));
                cx.notify();
                return;
            }
        }
        if self.space.running() || self.conflicts(&task) {
            self.space.error(crate::tr!(
                "請等候目前的工作完成。",
                "現在のタスクが完了するまでお待ちください。",
                "Wait for the current task to finish."
            ));
            cx.notify();
            return;
        }
        self.space.confirm = None;
        if let Task::RecycleOne(target, other) = &task {
            if !self.space.can_delete_duplicate(*target, *other) {
                self.space
                    .error(crate::tr!(
                        "比對結果已失效或沒有可保留的副本，已停止刪除。",
                        "比較結果が古いか、残せるコピーがないため、削除を中止しました。",
                        "Deletion stopped because the results are outdated or no copy can be kept."
                    ));
                cx.notify();
                return;
            }
            self.space.review.preview = None;
        }
        if matches!(task, Task::Find) && self.space.data.rows.is_empty() {
            self.space.info(crate::tr!("請選擇要比對的資料夾。", "比較するフォルダーを選択してください。", "Choose folders to compare."));
            cx.notify();
            return;
        }
        if matches!(task, Task::Organize(_))
            && self.space.review.partial
            && !self.space.dups.groups.is_empty()
        {
            self.space
                .error(crate::tr!(
                    "比對尚未完成，請完成比對後再整理重複檔案。",
                    "比較が完了してから重複ファイルを整理してください。",
                    "Finish comparing before cleaning up duplicates."
                ));
            cx.notify();
            return;
        }
        let c = Arc::new(Control::default());
        if matches!(task, Task::Find) {
            c.begin_compare();
        }
        let completed = c.clone();
        let request = task.clone();
        c.stage(crate::tr!("準備工作", "準備中", "Preparing"));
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
        let drives = self.space.drives_busy;
        let bg = cx.background_spawn(async move {
            let result = match super::super::scheduler::analysis(drives, || c.cancelled.load(Ordering::Relaxed)) {
                Some(_slot) => run(task, &c, &cfg, &data, &dups, &planned, start, end),
                None => Err(crate::tr!("工作已取消", "タスクをキャンセルしました。", "Task canceled.").into()),
            };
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
                let warnings = std::mem::take(&mut *completed.warnings.lock().unwrap());
                let warning = !warnings.is_empty();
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
                    _ if loading && stopped => {
                        s.info(crate::tr!(
                            "已取消載入，原有索引保持不變。",
                            "読み込みをキャンセルしました。既存のインデックスは変更されていません。",
                            "Loading canceled. The existing index is unchanged."
                        ))
                    }
                    Err(e) if completed.is_comparing() && s.review.partial => {
                        let message = if completed.cancelled.load(Ordering::Relaxed) {
                            crate::tr!("已停止比對", "比較を停止しました", "Comparison stopped")
                        } else {
                            &e
                        };
                        s.error(crate::tf!(
                            "{message} · 已保留部分結果，完全相同 {} 組、其他 {} 組",
                            "{message} · 部分的な結果を保持しました。完全一致 {} グループ、その他 {} グループ",
                            "{message} · Partial results kept. {} exact groups, {} other groups",
                            s.dups.groups.len(),
                            s.dups.report.count()
                        ));
                        if s.page == Page::Find {
                            this.space_search(cx)
                        }
                    }
                    _ if stopped && !completed.is_comparing() => {
                        s.info(crate::tr!(
                            "已取消，沒有套用變更。",
                            "キャンセルしました。変更は適用されていません。",
                            "Canceled. No changes were applied."
                        ))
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
                        s.info(crate::tf!(
                            "完全相同 {} 組　其他條件符合 {} 組　略過 {skipped} 項　{details}",
                            "完全一致 {} グループ　その他の一致 {} グループ　スキップ {skipped} 件　{details}",
                            "{} exact groups · {} other matching groups · {skipped} skipped · {details}",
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
                        let excluded = completed.stale.lock().unwrap().len();
                        if changes.is_some() && excluded > 0 {
                            s.info(crate::tf!(
                                "已完成比對，排除 {excluded} 個無法讀取的位置。",
                                "比較が完了しました。読み取れない {excluded} か所を除外しました。",
                                "Compared usage excluding {excluded} unreadable locations."
                            ))
                        } else if changes.is_some() {
                            s.info(crate::tr!(
                                "已比較兩個時間點的檔案占用變化。",
                                "2 つの時点のファイル使用量を比較しました。",
                                "Compared file usage at the two selected times."
                            ))
                        } else {
                            s.info(crate::tr!(
                                "已保存目前索引的快照。",
                                "現在のインデックスのスナップショットを保存しました。",
                                "Snapshot of the current index saved."
                            ))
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
                        if warning {
                            s.error(crate::tf!(
                                "已清除本機索引與容量快照，部分後續清理失敗。{}",
                                "インデックスとスナップショットを削除しました。一部の後処理に失敗しました。{}",
                                "Index and snapshots cleared. Some cleanup failed. {}",
                                warnings.join(" · ")
                            ))
                        } else {
                            s.info(crate::tr!(
                                "已清除本機索引、容量快照與比對快取。",
                                "ローカルインデックス、容量のスナップショット、比較キャッシュを消去しました。",
                                "Cleared the local index, usage snapshots and comparison cache."
                            ))
                        }
                    }
                    Ok(Output::Ready(paths, to, before, single)) => {
                        if completed.cancelled.load(Ordering::Relaxed) {
                            s.info(crate::tr!(
                                "已取消，沒有執行檔案操作。",
                                "キャンセルしました。ファイル操作は行われませんでした。",
                                "Canceled. No file operations were performed."
                            ));
                            this.wake_jobs(cx);
                            cx.notify();
                            return;
                        }
                        let job = match to {
                            Some(destination) => Job::Move(paths, destination),
                            None => Job::Recycle(paths),
                        };
                        s.info(if single.is_some() {
                            crate::tr!("正在移至資源回收筒…", "ごみ箱に移動しています…", "Moving to the Recycle Bin…")
                        } else {
                            crate::tr!("正在處理整理清單…", "整理リストを処理しています…", "Processing the cleanup list…")
                        });
                        s.recycling_one = single;
                        s.awaiting = true;
                        s.before = single.is_none().then_some(before);
                        this.queue_work(Work::Shell(job), Some(request.clone()));
                        if this.pending == 0 {
                            this.space.awaiting = false;
                            this.space.recycling_one = None;
                            this.space.before = None;
                            this.space.error(crate::tr!(
                                "無法啟動檔案操作。",
                                "ファイル操作を開始できません。",
                                "Couldn’t start the file operation."
                            ))
                        }
                    }
                }
                if !is_ready {
                    let failed = (failure.is_some() && !stopped) || warning;
                    let retry = if failed && !warning {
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
                        crate::tr!("工作已停止", "タスクを停止しました", "Task stopped").to_owned()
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
