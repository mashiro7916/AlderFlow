//! One serial worker owns the operation journal. UI updates stay on the foreground thread.
use super::*;

use crate::history::{Journal, Record};
use std::collections::HashMap;
use std::sync::{OnceLock, atomic::AtomicU64};

type Submission = (Work, Arc<shell::FileProgress>, u64);

enum Request {
    Subscribe(u64, async_channel::Sender<Update>),
    Unsubscribe(u64),
    Run(u64, Submission),
}

// Only the initiating window may finish its ticket, retry, or remap tags.
struct Completion {
    result: Result<String, String>,
    moved: Vec<PathBuf>,
    clearing: bool,
    check_locks: bool,
    new_record: bool,
    undo: Option<u64>,
}

struct Update {
    revision: u64,
    records: Vec<Arc<Record>>,
    notice: Option<String>,
    completion: Option<Completion>,
}

pub(super) struct WorkQueue {
    window: u64,
    service: mpsc::Sender<Request>,
    pub(super) revision: u64,
}

impl WorkQueue {
    pub(super) fn send(&self, submission: Submission) -> Result<(), ()> {
        self.service.send(Request::Run(self.window, submission)).map_err(|_| ())
    }
}

impl Drop for WorkQueue {
    fn drop(&mut self) {
        let _ = self.service.send(Request::Unsubscribe(self.window));
    }
}

fn history_changed() -> &'static str {
    crate::tr!(
        "操作紀錄已變更，請重新選取要復原或清除的項目。",
        "履歴が変更されました。元に戻す操作または消去する履歴をもう一度確認してください。",
        "History changed. Review the entries again before undoing or clearing them."
    )
}

fn snapshot(journal: &Journal, revision: u64, completion: Option<Completion>) -> Update {
    Update {
        revision,
        records: journal.records.clone(),
        notice: journal.warning.clone(),
        completion,
    }
}

// A process runs one profile. Keep its journal alive while the tray host is
// running, even when the final Browser closes. The worker never owns GPUI views.
fn serve(requests: mpsc::Receiver<Request>) {
    let mut journal = Journal::load();
    let mut revision = 0u64;
    let mut subscribers = HashMap::new();
    loop {
        let (owner, mut completion) = match requests.recv_timeout(journal.until_expiry()) {
            Ok(Request::Subscribe(window, listener)) => {
                if listener.try_send(snapshot(&journal, revision, None)).is_ok() {
                    subscribers.insert(window, listener);
                }
                continue;
            }
            Ok(Request::Unsubscribe(window)) => {
                subscribers.remove(&window);
                continue;
            }
            Ok(Request::Run(window, (job, progress, observed))) => {
                let _lease = super::scheduler::files(super::jobs::Drives::file(&job), || progress.cancelled());
                let clearing = matches!(job, Work::ClearHistory);
                let undo = match &job {
                    Work::Undo(id) => Some(*id),
                    _ => None,
                };
                let check_locks = matches!(
                    &job,
                    Work::Batch(_) | Work::Shell(Job::Rename(..) | Job::Recycle(_) | Job::Move(..))
                );
                let previous = journal.records.first().map(|row| row.id);
                let count = journal.records.len();
                // Recheck the revision seen when the user confirmed. Another
                // window may have committed work while this request was queued.
                let stale = (clearing || undo.is_some()) && observed != revision;
                let (result, moved) = if stale {
                    (Err(history_changed().to_owned()), Vec::new())
                } else if progress.cancelled() {
                    // Let the normal begin() path report cancellation without probing paths.
                    journal.run_with_progress(job, progress)
                } else {
                    match progress.validate_sources() {
                        Ok(()) => journal.run_with_progress(job, progress),
                        Err(reason) => (Err(reason), Vec::new()),
                    }
                };
                let newest = journal.records.first().map(|row| row.id);
                let new_record = !clearing && undo.is_none() && newest.is_some() && previous != newest;
                if count != journal.records.len() || new_record || (!stale && undo.is_some()) {
                    revision = revision.wrapping_add(1);
                }
                (Some(window), Some(Completion {
                    result, moved, clearing, check_locks: check_locks && new_record, new_record, undo,
                }))
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if !journal.expire() {
                    continue;
                }
                revision = revision.wrapping_add(1);
                (None, None)
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        // Each receiver is unbounded and consumed in order. A closed window
        // must never stall a different window's operation or receive its result.
        subscribers.retain(|&id, listener| {
            let local = if owner == Some(id) { completion.take() } else { None };
            listener.try_send(snapshot(&journal, revision, local)).is_ok()
        });
    }
}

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
    static SERVICE: OnceLock<mpsc::Sender<Request>> = OnceLock::new();
    static NEXT_WINDOW: AtomicU64 = AtomicU64::new(1);
    let service = SERVICE.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || serve(rx));
        tx
    }).clone();
    let window = NEXT_WINDOW.fetch_add(1, Ordering::Relaxed);
    let (finish, results) = async_channel::unbounded();
    let _ = service.send(Request::Subscribe(window, finish));
    cx.spawn(async move |this, cx| {
        while let Ok(Update { revision, records, notice, completion }) = results.recv().await {
            if this
                .update(cx, |this, cx| {
                    let changed = this.timeline_ready && this.queue.revision != revision;
                    this.queue.revision = revision;
                    let previous = std::mem::replace(&mut this.timeline, records);
                    this.timeline_ready = true;
                    this.timeline_notice = notice;
                    let stale_confirmation = changed && matches!(
                        this.dialog,
                        Some(Modal::ClearHistory | Modal::Timeline { confirm: true, .. })
                    );
                    let missing = matches!(&this.dialog,
                        Some(Modal::Timeline { selected: Some(id), .. })
                        if !this.timeline.iter().any(|r| r.id == *id)
                    );
                    if stale_confirmation || missing {
                        this.dialog = Some(Modal::Timeline { selected: None, confirm: false });
                        this.timeline_scroll = UniformListScrollHandle::new();
                        if stale_confirmation && this.timeline_notice.is_none() {
                            this.timeline_notice = Some(history_changed().to_owned());
                        }
                    }
                    let Some(Completion {
                        result, moved, clearing, check_locks, new_record, undo,
                    }) = completion else {
                        if changed {
                            let added = this.timeline.first().is_some_and(|r| {
                                previous.first().is_none_or(|old| r.id > old.id)
                            });
                            this.tree_after_work(added, cx);
                        }
                        cx.notify();
                        return;
                    };
                    let record = if new_record {
                        this.timeline.first().map(|r| r.as_ref())
                    } else {
                        None
                    };
                    let guards = this.jobs.files.front().map(|job| job.progress.clone());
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
                    let record = record.map(|r| r.id);
                    this.report(result);
                    let record = record.and_then(|id| this.timeline.iter().find(|row| row.id == id).map(|r| r.as_ref()));
                    if this.prefs.tags_enabled && (new_record || undo.is_some()) {
                        let changes = tag_moves(&previous, &this.timeline, new_record, undo);
                        if !changes.is_empty() && let Err(reason) = this.tags.remap(&changes, guards.as_deref(), record) {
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
    WorkQueue { window, service, revision: 0 }
}
