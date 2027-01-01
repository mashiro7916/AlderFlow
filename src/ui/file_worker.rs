//! One serial worker owns the operation journal. UI updates stay on the foreground thread.
use super::*;

pub(super) type WorkQueue = mpsc::Sender<(Work, Arc<shell::FileProgress>)>;

// Use actual Shell destinations (including any conflict renames), never the
// requested target. A partially successful undo changes only newly reverted rows.
fn tag_moves(
    before: &[Arc<crate::history::Record>],
    after: &[Arc<crate::history::Record>],
    new_record: bool,
    undo: Option<u64>,
) -> Vec<(PathBuf, PathBuf)> {
    use crate::history::Kind;

    let (record, prior) = if let Some(id) = undo {
        let Some(old) = before.iter().find(|r| r.id == id) else { return Vec::new() };
        let Some(new) = after.iter().find(|r| r.id == id) else { return Vec::new() };
        (new, Some(old))
    } else if new_record {
        let Some(new) = after.first() else { return Vec::new() };
        if before.first().is_some_and(|old| new.id <= old.id) {
            return Vec::new();
        }
        (new, None)
    } else {
        return Vec::new();
    };
    if !matches!(record.kind, Kind::Move | Kind::Rename | Kind::Batch) {
        return Vec::new();
    }
    record.effects.iter().enumerate().filter_map(|(index, effect)| {
        if !effect.ok {
            return None;
        }
        let from = effect.source.as_ref()?;
        let to = effect.target.as_ref()?;
        match prior {
            Some(old) if effect.undone && !old.effects.get(index)?.undone => {
                Some((to.clone(), from.clone()))
            }
            None if !effect.undone => Some((from.clone(), to.clone())),
            _ => None,
        }
    }).collect()
}

pub(super) fn start(cx: &mut Cx) -> WorkQueue {
    let (tx, rx) = mpsc::channel::<(Work, Arc<shell::FileProgress>)>();
    let (finish, results) = async_channel::unbounded();
    std::thread::spawn(move || {
        let mut journal = crate::history::Journal::load();
        if finish
            .send_blocking((journal.records.clone(), journal.warning.clone(), None))
            .is_err()
        {
            return;
        }
        loop {
            let outcome = match rx.recv_timeout(journal.until_expiry()) {
                Ok((job, progress)) => {
                    let clearing = matches!(job, Work::ClearHistory);
                    let undo = match &job {
                        Work::Undo(id) => Some(*id),
                        _ => None,
                    };
                    let check_locks = matches!(
                        &job,
                        Work::Batch(_)
                            | Work::Shell(Job::Rename(..) | Job::Recycle(_) | Job::Move(..))
                    );
                    let previous = journal.records.first().map(|row| row.id);
                    let result = journal.run_with_progress(job, progress);
                    let new_record = previous != journal.records.first().map(|row| row.id);
                    Some((result, clearing, check_locks && new_record, new_record, undo))
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if !journal.expire() {
                        continue;
                    }
                    None
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };
            if finish
                .send_blocking((journal.records.clone(), journal.warning.clone(), outcome))
                .is_err()
            {
                break;
            }
        }
    });
    cx.spawn(async move |this, cx| {
        while let Ok((records, notice, outcome)) = results.recv().await {
            if this
                .update(cx, |this, cx| {
                    let previous = std::mem::replace(&mut this.timeline, records);
                    this.timeline_ready = true;
                    this.timeline_notice = notice;
                    if let Some(Modal::Timeline {
                        selected: Some(id), ..
                    }) = &this.dialog
                    {
                        if !this.timeline.iter().any(|r| r.id == *id) {
                            this.dialog = Some(Modal::Timeline {
                                selected: None,
                                confirm: false,
                            });
                            this.timeline_scroll = UniformListScrollHandle::new();
                        }
                    }
                    let Some(((result, moved), clearing, check_locks, new_record, undo)) = outcome else {
                        cx.notify();
                        return;
                    };
                    let record = if new_record {
                        this.timeline.first().map(|r| r.as_ref())
                    } else {
                        None
                    };
                    let planned = this.jobs.complete(&result, record);
                    this.pending = this.jobs.files.len();
                    if clearing {
                        this.report(result);
                        this.timeline_scroll = UniformListScrollHandle::new();
                        this.wake_jobs(cx);
                        cx.notify();
                        return;
                    }
                    if !moved.is_empty() && !this.basket.is_empty() {
                        let moved: HashSet<_> = moved.into_iter().collect();
                        this.basket.retain(|path| !moved.contains(path));
                    }
                    this.report(result);
                    if this.prefs.tags_enabled && (new_record || undo.is_some()) {
                        let changes = tag_moves(&previous, &this.timeline, new_record, undo);
                        if !changes.is_empty() && let Err(reason) = this.tags.remap(&changes) {
                            this.status.push_str(&crate::tf!(
                                "　標籤路徑無法更新。{reason}",
                                "　タグのパスを更新できません。{reason}",
                                "  Could not update tag paths. {reason}"
                            ));
                            this.failed = true;
                        }
                    }
                    if planned {
                        this.space_completed(cx);
                    }
                    this.wake_jobs(cx);
                    if this.failed && check_locks {
                        if let Some(record) = this.timeline.first() {
                            this.failed_paths = record
                                .effects
                                .iter()
                                .filter(|e| !e.ok)
                                .flat_map(|e| [e.source.clone(), e.target.clone()])
                                .flatten()
                                .collect();
                        }
                    }
                    this.tree_after_work(new_record, cx);
                    for i in 0..2 {
                        this.load(i, cx)
                    }
                    let ids = [this.panels[0].tab().id, this.panels[1].tab().id];
                    for t in this.panels.iter_mut().flat_map(|p| p.tabs.iter_mut()) {
                        if !ids.contains(&t.id) {
                            t.cancel.store(true, Ordering::Relaxed);
                            t.invalidate_rows();
                            t.busy = false;
                        }
                    }
                    cx.notify();
                })
                .is_err()
            {
                break;
            }
        }
    })
    .detach();
    tx
}
