//! A single jobs popover for catalogue work and the serial file worker.
use super::*;
use crate::ui::jobs::Retry;
use std::sync::{Arc, atomic::Ordering};

fn action(id: impl Into<ElementId>, text: &'static str) -> Stateful<Div> {
    line()
        .id(id)
        .keyboard_button()
        .h(px(32.))
        .px_3()
        .justify_center()
        .flex_shrink_0()
        .text_size(px(13.))
        .text_color(rgb(INK))
        .bg(rgb(PAPER))
        .border_1()
        .border_color(rgb(CONTROL))
        .rounded_md()
        .cursor_pointer()
        .hover(|d| d.bg(rgb(HOVER)))
        .child(text)
}

fn heading(label: String, state: &'static str, color: u32) -> Div {
    line()
        .w_full()
        .gap_2()
        .child(
            div()
                .id("job-title")
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .tooltip(tip(label.clone()))
                .child(label),
        )
        .child(minor(state).flex_shrink_0().text_color(rgb(color)))
}

fn job_row(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_col()
        .w_full()
        .flex_shrink_0()
        .gap(px(6.))
        .px_4()
        .py_3()
        .border_b_1()
        .border_color(rgb(BORDER))
}

fn detail(id: &'static str, text: String) -> Stateful<Div> {
    minor(text.clone())
        .id(id)
        .w_full()
        .min_w_0()
        .tooltip(tip(text))
}

fn meter(fraction: f32) -> Div {
    let fraction = fraction.clamp(0., 1.);
    line()
        .w_full()
        .gap_2()
        .child(
            div()
                .flex_1()
                .h(px(4.))
                .bg(rgb(HOVER))
                .rounded_full()
                .child(
                    div()
                        .h_full()
                        .w(relative(fraction))
                        .bg(rgb(TEAL))
                        .rounded_full(),
                ),
        )
        .child(
            line()
                .w(px(40.))
                .justify_end()
                .flex_shrink_0()
                .child(
                    minor(format!("{}%", (fraction * 100.) as u32))
                        .font_family("Segoe UI")
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(TEAL)),
                ),
        )
}

impl Browser {
    pub(super) fn task_message(&self) -> Option<String> {
        let job = self.jobs.files.front()?;
        let p = &job.progress;
        let (done, total) = p.progress();
        let state = if p.cancelled() {
            crate::tr!("取消中", "キャンセル中", "Canceling").to_owned()
        } else if !p.started() {
            crate::tr!("排隊中", "待機中", "Queued").to_owned()
        } else if p.paused() {
            crate::tr!("暫停中", "一時停止中", "Paused").to_owned()
        } else if total != 0 {
            format!("{}%", (u64::from(done) * 100 / u64::from(total)).min(100))
        } else {
            crate::tr!("處理中", "処理中", "Running").to_owned()
        };
        Some(format!("{state}  ·  {}", job.label))
    }

    fn job_count(&self) -> usize {
        self.jobs.files.len()
            + usize::from(self.space.task.is_some())
            + usize::from(self.space.scan_queued)
            + usize::from(self.space.compare_queued)
    }

    pub(super) fn jobs_button(&self, cx: &Cx) -> Stateful<Div> {
        let count = self.job_count();
        let progress = self.jobs.files.front().and_then(|job| {
            let (done, total) = job.progress.progress();
            (job.progress.started() && total > 0).then(|| format!("{}%", (100 * u64::from(done) / u64::from(total)).min(100)))
        });
        let color = if count > 0 || self.jobs_open {
            TEAL
        } else {
            MUTED
        };
        line()
            .id("jobs-button")
            .h(px(32.))
            .max_w(px(120.))
            .px_2()
            .gap(px(4.))
            .flex_shrink_0()
            .rounded_md()
            .cursor_pointer()
            .text_size(px(13.))
            .text_color(rgb(color))
            .hover(|d| d.bg(rgb(HOVER)))
            .when(self.jobs_open || count > 0, |d| d.bg(rgb(MINT)))
            .tooltip(tip(crate::tf!("背景工作　執行中及排隊共 {count} 項", "バックグラウンド処理　実行中・待機中 {count} 件", "Background tasks · {count} running or queued")))
            .child(icon("\u{e895}", color, 15.))
            .child(crate::tr!("背景工作", "タスク", "Tasks"))
            .when(count > 0, |d| {
                d.child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(if let Some(value) = progress { value } else if count > 99 {
                            "99+".to_owned()
                        } else {
                            count.to_string()
                        }),
                )
            })
            .on_click(cx.listener(|this, _, _, cx| this.toggle_jobs(cx)))
    }

    pub(super) fn jobs_panel(&self, cx: &Cx) -> Div {
        let s = &self.space;
        let count = self.job_count();
        let mut rows = div()
            .id("jobs-list")
            .flex()
            .flex_col()
            .w_full()
            .min_h_0()
            .overflow_y_scroll();
        if count == 0 {
            rows = rows.child(
                line()
                    .w_full()
                    .px_4()
                    .py_4()
                    .gap_2()
                    .flex_shrink_0()
                    .child(icon("\u{e930}", TEAL, 15.))
                    .child(minor(crate::tr!("目前沒有背景工作", "実行中のタスクはありません", "No background tasks"))),
            );
        }
        if let Some(c) = &s.task {
            let key = Arc::as_ptr(c) as usize;
            let stopping = c.cancelled.load(Ordering::Relaxed);
            let paused = c.paused();
            let (stage, n, bytes, path, step) =
                c.status.lock().map(|v| v.clone()).unwrap_or_default();
            let state = if stopping {
                crate::tr!("正在停止", "停止中", "Stopping")
            } else if paused {
                crate::tr!("已暫停", "一時停止中", "Paused")
            } else {
                crate::tr!("處理中", "処理中", "Running")
            };
            let comparing = c.is_comparing();
            let mut row = job_row(("analysis-job", key)).child(heading(
                stage,
                state,
                if paused || stopping { MUTED } else { TEAL },
            ));
            if comparing {
                let summary = c.summary();
                if !summary.is_empty() {
                    row = row.child(detail("job-summary", summary));
                }
                row = row.child(detail(
                    "job-results",
                    crate::tf!(
                        "完全相同 {} 組　其他符合 {} 組",
                        "完全一致 {} 組　その他の一致 {} 組",
                        "Exact groups {} · Other matches {}",
                        s.dups.groups.len(),
                        s.dups.report.count()
                    ),
                ));
            } else if n > 0 || bytes > 0 {
                let amount = if s.loading() || bytes == 0 {
                    crate::tf!("已處理 {n} 項", "{n} 項目を処理済み", "Processed {n}")
                } else {
                    crate::tf!("已掃描 {n} 項　{}", "{n} 項目をスキャン済み　{}", "Scanned {n} · {}", format_bytes(bytes))
                };
                row = row.child(detail("job-amount", amount));
            }
            let fraction = match step {
                Some(crate::space::IndexStep::Rows(done)) if n > 0 => Some(done as f32 / n as f32),
                _ => c.fraction(),
            };
            if let Some(f) = fraction {
                row = row.child(meter(f));
            }
            if !path.as_os_str().is_empty() {
                row =
                    row.child(detail("job-path", path.display().to_string()).text_ellipsis_start());
            }
            if !stopping && c.can_interrupt() {
                let pause = Arc::clone(c);
                let stop = Arc::clone(c);
                row = row.child(
                    line()
                        .gap_2()
                        .justify_end()
                        .child(
                            action(
                                ("pause-analysis", key),
                                if paused { crate::tr!("繼續", "再開", "Resume") } else { crate::tr!("暫停", "一時停止", "Pause") },
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if this
                                        .space
                                        .task
                                        .as_ref()
                                        .is_some_and(|t| Arc::ptr_eq(t, &pause))
                                    {
                                        pause.toggle_pause();
                                        cx.notify();
                                    }
                                },
                            )),
                        )
                        .child(
                            action(
                                ("stop-analysis", key),
                                if comparing {
                                    crate::tr!("停止並保留結果", "結果を残して停止", "Stop and keep results")
                                } else {
                                    crate::tr!("取消", "キャンセル", "Cancel")
                                },
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if this
                                        .space
                                        .task
                                        .as_ref()
                                        .is_some_and(|t| Arc::ptr_eq(t, &stop))
                                    {
                                        this.stop_analysis(cx);
                                    }
                                },
                            )),
                        ),
                );
            }
            rows = rows.child(row);
        }

        for (i, queued, label) in [
            (0usize, s.scan_queued, crate::tr!("掃描資料夾", "フォルダーをスキャン", "Scan folders")),
            (1usize, s.compare_queued, crate::tr!("重複檔案比對", "重複ファイルを比較", "Compare duplicates")),
        ] {
            if !queued {
                continue;
            }
            rows = rows.child(
                job_row(("queued-analysis", i))
                    .child(heading(label.to_owned(), crate::tr!("排隊中", "待機中", "Queued"), MUTED))
                    .child(
                        line()
                            .gap_2()
                            .child(minor(crate::tr!(
                                "前一項工作結束後開始",
                                "前のタスクの完了後に開始",
                                "Starts when the previous task finishes"
                            )).flex_1())
                            .child(action(("dequeue-analysis", i), crate::tr!("取消排程", "待機を解除", "Remove from queue")).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    if i == 0 {
                                        this.cancel_queued_scan(cx);
                                    } else {
                                        this.cancel_queued_compare(cx);
                                    }
                                }),
                            )),
                    ),
            );
        }

        for file in &self.jobs.files {
            let p = &file.progress;
            let key = Arc::as_ptr(p) as usize;
            let queued = file.work.is_some() || !p.started();
            let stopping = p.cancelled();
            let paused = p.paused();
            let controllable = p.can_pause();
            let (done, total) = p.progress();
            let state = if stopping {
                crate::tr!("正在取消", "キャンセル中", "Canceling")
            } else if queued {
                crate::tr!("排隊中", "待機中", "Queued")
            } else if paused && p.waiting() {
                crate::tr!("已暫停", "一時停止中", "Paused")
            } else if paused {
                crate::tr!("等待暫停", "一時停止待ち", "Pausing")
            } else {
                crate::tr!("處理中", "処理中", "Running")
            };
            let mut row = job_row(("file-job", key)).child(heading(
                file.label.clone(),
                state,
                if queued || paused || stopping {
                    MUTED
                } else {
                    TEAL
                },
            ));
            for path in &file.paths {
                row = row.child(detail(if path == &file.paths[0] { "file-path" } else { "file-dest" }, path.clone()));
            }
            if !queued && total > 0 {
                row = row.child(meter(done as f32 / total as f32));
            }
            if !queued && (controllable || stopping) {
                let msg = if stopping {
                    crate::tr!(
                        "等待 Windows 停止，已完成的項目會保留。",
                        "Windows による停止を待っています。完了した項目は残ります。",
                        "Waiting for Windows to stop. Completed items will be kept."
                    )
                } else if paused && !p.waiting() {
                    crate::tr!(
                        "Windows 到達下一個可中斷點時會暫停。",
                        "Windows が次に中断できる時点で一時停止します。",
                        "Windows will pause at the next safe point."
                    )
                } else if paused {
                    crate::tr!(
                        "工作已暫停，可繼續或取消剩餘項目。",
                        "一時停止中です。残りを再開またはキャンセルできます。",
                        "Task paused. Resume or cancel the remaining items."
                    )
                } else if total == 0 {
                    crate::tr!(
                        "等候 Windows 回報進度。暫停與取消會在可中斷點生效。",
                        "Windows からの進捗報告を待っています。一時停止とキャンセルは中断できる時点で有効になります。",
                        "Waiting for Windows to report progress. Pauses and cancellations take effect at the next safe point."
                    )
                } else {
                    crate::tr!(
                        "進度由 Windows 估算，暫停與取消會在可中斷點生效。",
                        "進捗は Windows の推定値です。一時停止とキャンセルは中断できる時点で有効になります。",
                        "Windows estimates progress. Pauses and cancellations take effect at the next safe point."
                    )
                };
                row = row.child(
                    div()
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(rgb(MUTED))
                        .child(msg),
                );
            }
            if !stopping && (queued || controllable) {
                let pause = Arc::clone(p);
                let cancel = Arc::clone(p);
                let mut buttons = line().gap_2().justify_end();
                if !queued {
                    buttons = buttons.child(
                        action(("pause-file", key), if paused { crate::tr!("繼續", "再開", "Resume") } else { crate::tr!("暫停", "一時停止", "Pause") }).on_click(
                            cx.listener(move |_, _, _, cx| {
                                pause.toggle_pause();
                                cx.notify();
                            }),
                        ),
                    );
                }
                row = row.child(
                    buttons.child(
                        action(("stop-file", key), if queued { crate::tr!("取消排程", "待機を解除", "Remove from queue") } else { crate::tr!("取消", "キャンセル", "Cancel") })
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.cancel_file(&cancel, cx)),
                            ),
                    ),
                );
            }
            rows = rows.child(row);
        }

        if !self.jobs.notices.is_empty() {
            rows = rows.child(
                div()
                    .px_4()
                    .py_2()
                    .flex_shrink_0()
                    .bg(rgb(CHROME))
                    .child(minor(crate::tr!("最近結果", "最近の結果", "Recent results")).font_weight(FontWeight::SEMIBOLD)),
            );
            for notice in &self.jobs.notices {
                let key = Arc::as_ptr(notice) as usize;
                let mut row = job_row(("job-result", key))
                    .child(heading(
                        notice.label.clone(),
                        if notice.failed {
                            crate::tr!("未完成", "未完了", "Incomplete")
                        } else {
                            crate::tr!("已結束", "終了", "Finished")
                        },
                        if notice.failed { RED } else { MUTED },
                    ))
                    .child(
                        div()
                            .id("job-note")
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .text_color(rgb(if notice.failed { RED } else { MUTED }))
                            .tooltip(tip(notice.message.clone()))
                            .when(!notice.failed, |d| d.truncate())
                            .child(notice.message.clone()),
                    );
                for (i, path) in notice.paths.iter().enumerate() {
                    row = row.child(detail(if i == 0 { "result-path" } else { "result-dest" }, path.clone()));
                }
                if let Some(id) = notice.record
                    && self.pending == 0 && self.timeline_ready
                    && self.timeline.iter().any(|r| r.id == id && r.counts.eligible > 0 && r.counts.issues == 0)
                {
                    row = row.child(line().justify_end().child(
                        action(("undo-job", key), crate::tr!("復原", "元に戻す", "Undo"))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                if this.pending == 0 && this.timeline.iter().any(|r| r.id == id
                                    && r.counts.eligible > 0 && r.counts.issues == 0) {
                                    this.prompt(Modal::Timeline { selected: Some(id), confirm: true }, w, cx);
                                }
                            })),
                    ));
                }
                if let Some(retry) = notice.retry.as_ref() {
                    let label = if matches!(retry, Retry::Plan(_)) {
                        crate::tr!("重新檢視", "再表示", "View again")
                    } else {
                        crate::tr!("重試", "再試行", "Retry")
                    };
                    let record = Arc::clone(notice);
                    row = row.child(
                        line().justify_end().child(
                            action(("retry-job", key), label)
                                .text_color(rgb(TEAL))
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.retry_work(&record, w, cx)
                                })),
                        ),
                    );
                }
                rows = rows.child(row);
            }
        }
        let panel = div()
            .absolute()
            .top(px(52.))
            .right(px(12.))
            .w(px(456.))
            .max_h(relative(0.84))
            .occlude()
            .flex()
            .flex_col()
            .rounded_lg()
            .overflow_hidden()
            .bg(rgb(PAPER))
            .border_1()
            .border_color(rgb(CONTROL))
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .child(
                line()
                    .w_full()
                    .h(px(48.))
                    .px_4()
                    .gap_2()
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(icon("\u{e895}", TEAL, 16.))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(15.))
                            .child(crate::tr!("背景工作", "タスク", "Tasks")),
                    )
                    .child(div().flex_1())
                    .when(count > 0, |d| d.child(minor(crate::tf!("執行與排隊中　{count} 項", "実行中・待機中 {count} 件", "{count} running or queued"))))
                    .child(
                        line()
                            .id("jobs-close")
                            .keyboard_button()
                            .size(px(32.))
                            .tooltip(tip(crate::tr!("關閉背景工作面板", "タスクパネルを閉じる", "Close tasks panel")))
                            .justify_center()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|d| d.bg(rgb(HOVER)))
                            .child(icon("\u{e711}", MUTED, 13.))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_jobs(cx))),
                    ),
            )
            .child(rows);
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x0e192e12))
            .on_any_mouse_down(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_jobs(cx);
            }))
            .child(panel)
    }
}
