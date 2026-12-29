//! Only the serial operation worker reads or writes the on-disk journal.
//! Never save clipboard payloads, file contents or an inferred rollback path.
mod restore_bin;
mod undo;

use crate::{
    shell::{self, Job, batch},
    ui::Work,
};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    fs, io,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use undo::Stamp;

mod optional_path {
    use super::*;
    pub fn serialize<S: serde::Serializer>(p: &Option<PathBuf>, s: S) -> Result<S::Ok, S::Error> {
        p.as_ref()
            .map(|p| p.as_os_str().encode_wide().collect::<Vec<_>>())
            .serialize(s)
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        d: D,
    ) -> Result<Option<PathBuf>, D::Error> {
        Ok(Option::<Vec<u16>>::deserialize(d)?.map(|w| PathBuf::from(OsString::from_wide(&w))))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Copy,
    Move,
    Rename,
    Batch,
    Recycle,
    Folder,
    Paste,
    Archive,
    Extract,
}
impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Copy => "複製",
            Self::Move => "移動",
            Self::Rename => "重新命名",
            Self::Batch => "批次改名",
            Self::Recycle => "移到資源回收筒",
            Self::Folder => "新增資料夾",
            Self::Paste => "智慧貼上",
            Self::Archive => "建立 ZIP",
            Self::Extract => "解壓縮",
        }
    }
    pub fn instruction(self) -> &'static str {
        match self {
            Self::Copy => "把這次建立的副本移到資源回收筒，保留原檔。",
            Self::Move => "將項目移回各自的原始資料夾。",
            Self::Rename | Self::Batch => "把這次變更的檔名改回原名。",
            Self::Recycle => "從資源回收筒還原到原始位置。",
            Self::Folder => "僅將仍為空白的新資料夾移到資源回收筒。",
            Self::Paste => "將貼上時建立的檔案移到資源回收筒。",
            Self::Archive => "將這次建立的 ZIP 移到資源回收筒，保留原檔。",
            Self::Extract => "只將這次解壓縮的項目移到資源回收筒，保留原壓縮檔。",
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Effect {
    #[serde(with = "optional_path")]
    pub source: Option<PathBuf>,
    #[serde(with = "optional_path")]
    pub target: Option<PathBuf>,
    pub ok: bool,
    pub note: Option<String>,
    stamp: Option<Stamp>,
    pub undone: bool,
    pub undo_issue: Option<String>,
}
impl Effect {
    pub fn success(source: Option<PathBuf>, target: Option<PathBuf>) -> Self {
        Self {
            source,
            target,
            ok: true,
            note: None,
            stamp: None,
            undone: false,
            undo_issue: None,
        }
    }
    pub fn failed(source: Option<PathBuf>, target: Option<PathBuf>, reason: String) -> Self {
        Self {
            ok: false,
            note: Some(reason),
            ..Self::success(source, target)
        }
    }
    pub fn block(mut self, reason: String) -> Self {
        self.note = Some(reason);
        self
    }
    pub fn eligible(&self) -> bool {
        self.ok && self.note.is_none() && !self.undone && self.stamp.is_some()
    }
    fn capture(&mut self, kind: Kind) {
        if !self.ok || self.note.is_some() {
            return;
        }
        let snapshot = (|| -> Result<Stamp, String> {
            let p = self.target.as_deref().ok_or("無法辨識實際目的地")?;
            if kind == Kind::Folder {
                empty_folder(p)?;
            }
            if matches!(
                kind,
                Kind::Rename | Kind::Batch | Kind::Move | Kind::Recycle
            ) && self.source.is_none()
            {
                return Err("缺少原始位置".into());
            }
            if self.source.as_deref() == Some(p) {
                return Err("項目位置未改變".into());
            }
            undo::stamp(p)
        })();
        match snapshot {
            Ok(s) => self.stamp = Some(s),
            Err(reason) => self.note = Some(format!("無法安全復原。{reason}")),
        }
    }
    fn revert(&self, kind: Kind) -> Result<(), String> {
        let current = self.target.as_deref().ok_or("找不到操作產物")?;
        let stamp = self.stamp.as_ref().ok_or("缺少檔案識別資料")?;
        let original = || self.source.as_deref().ok_or("缺少原始路徑");
        match kind {
            Kind::Recycle => restore_bin::restore(current, original()?, stamp),
            Kind::Move | Kind::Rename | Kind::Batch => {
                undo::restore(current, Some(original()?), stamp)
            }
            Kind::Copy | Kind::Folder | Kind::Paste | Kind::Archive | Kind::Extract => {
                if kind == Kind::Folder {
                    empty_folder(current)?;
                }
                undo::restore(current, None, stamp)
            }
        }
    }
}

fn empty_folder(path: &Path) -> Result<(), String> {
    match fs::read_dir(path)
        .map_err(|e| format!("無法讀取資料夾。{e}"))?
        .next()
    {
        None => Ok(()),
        Some(_) => Err("資料夾已有內容，已保留。".into()),
    }
}

#[derive(Clone, Default)]
pub struct Counts {
    pub done: usize,
    pub undone: usize,
    pub eligible: usize,
    pub issues: usize,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Record {
    pub id: u64,
    pub at: String,
    pub kind: Kind,
    pub effects: Vec<Effect>,
    pub message: String,
    pub error: bool,
    pub last_undo: Option<String>,
    #[serde(skip)]
    pub counts: Counts,
}
impl Record {
    fn summarize(&mut self) {
        let mut c = Counts::default();
        for e in &self.effects {
            c.done += usize::from(e.ok);
            c.undone += usize::from(e.undone);
            c.eligible += usize::from(e.eligible());
            c.issues += usize::from(e.undo_issue.is_some());
        }
        self.counts = c
    }
    pub fn state(&self) -> &'static str {
        let c = &self.counts;
        if c.undone > 0 && c.undone == c.done {
            "已復原"
        } else if c.undone > 0 {
            "部分復原"
        } else if c.issues > 0 {
            "復原受阻"
        } else if c.done == 0 {
            "未完成"
        } else if c.done < self.effects.len() || self.error {
            "部分完成"
        } else {
            "已完成"
        }
    }
    pub fn first_name(&self) -> String {
        self.effects
            .first()
            .and_then(|e| e.source.as_ref().or(e.target.as_ref()))
            .and_then(|path| path.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.message.clone())
    }
    fn undo(&mut self) -> Result<String, String> {
        if self.counts.eligible == 0 {
            return Err("這筆操作沒有可復原的項目".into());
        }
        let mut n = 0;
        let mut kept = 0;
        for effect in self.effects.iter_mut().rev().filter(|e| e.eligible()) {
            match effect.revert(self.kind) {
                Ok(()) => {
                    effect.undone = true;
                    effect.undo_issue = None;
                    n += 1;
                }
                Err(error) => {
                    effect.undo_issue = Some(error);
                    kept += 1;
                }
            }
        }
        self.summarize();
        let message = if kept == 0 {
            format!("已復原「{}」{n} 項", self.kind.label())
        } else {
            format!("已復原 {n} 項，另有 {kept} 項未復原。請查看時間軸明細。")
        };
        self.last_undo = Some(format!("{}　{message}", now()));
        if kept == 0 { Ok(message) } else { Err(message) }
    }
}
fn now() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!(
        "{:04}/{:02}/{:02}  {:02}:{:02}:{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

type Outcome = Result<String, String>;
fn created(
    out: Result<(String, PathBuf), String>,
    source: Option<PathBuf>,
    dest: PathBuf,
) -> (Outcome, Vec<Effect>) {
    match out {
        Ok((msg, path)) => (Ok(msg), vec![Effect::success(source, Some(path))]),
        Err(msg) => (
            Err(msg.clone()),
            vec![Effect::failed(source, Some(dest), msg)],
        ),
    }
}
fn execute(work: Work, progress: Arc<shell::FileProgress>) -> (Kind, Outcome, Vec<Effect>) {
    match work {
        Work::Shell(job) => {
            let kind = match &job {
                Job::Move(..) => Kind::Move,
                Job::Copy(..) => Kind::Copy,
                Job::Recycle(..) => Kind::Recycle,
                Job::NewFolder(..) => Kind::Folder,
                Job::Rename(..) => Kind::Rename,
            };
            let (result, effects) = shell::perform_tracked(job, progress);
            (kind, result, effects)
        }
        Work::Paste(data, dir) => {
            let (result, effects) =
                created(crate::shell::paste_file::save(data, dir.clone()), None, dir);
            (Kind::Paste, result, effects)
        }
        Work::Archive(items, dir) => {
            let src = if items.len() == 1 {
                items.first().cloned()
            } else {
                None
            };
            let (result, effects) = created(
                crate::archive::basket_zip::create(items, dir.clone()),
                src,
                dir,
            );
            (Kind::Archive, result, effects)
        }
        Work::Extract(request) => match request.extract() {
            Ok(paths) => {
                let result = Ok(format!(
                    "已解壓縮 {} 個項目至 {}",
                    paths.len(),
                    request.dest.display()
                ));
                let effects = paths
                    .into_iter()
                    .map(|path| Effect::success(Some(request.source.clone()), Some(path)))
                    .collect();
                (Kind::Extract, result, effects)
            }
            Err(reason) => {
                let effect =
                    Effect::failed(Some(request.source), Some(request.dest), reason.clone());
                (Kind::Extract, Err(reason), vec![effect])
            }
        },
        Work::Batch(mut changes) => {
            let mut completed = 0;
            let result = batch::apply(&mut changes, &mut completed);
            let effects = changes
                .into_iter()
                .filter(|c| c.changed)
                .enumerate()
                .map(|(i, c)| {
                    let target = Some(c.source.with_file_name(&c.name));
                    if i < completed {
                        Effect::success(Some(c.source), target)
                    } else {
                        let reason = c.issue.unwrap_or_else(|| {
                            if i == completed {
                                result
                                    .as_ref()
                                    .err()
                                    .cloned()
                                    .unwrap_or_else(|| "未執行".into())
                            } else {
                                "未執行".into()
                            }
                        });
                        Effect::failed(Some(c.source), target, reason)
                    }
                })
                .collect();
            (Kind::Batch, result, effects)
        }
        Work::Undo(_) | Work::ClearHistory => unreachable!(),
    }
}

// Record IDs are the original completion time, in UTC nanoseconds. An undo
// rewrites a record without extending the lifetime of that operation.
const RETENTION_NS: u64 = 30 * 24 * 60 * 60 * 1_000_000_000;

fn epoch_ns() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64
}

pub struct Journal {
    pub records: Vec<Arc<Record>>,
    pub warning: Option<String>,
    folder: Option<PathBuf>,
}
impl Journal {
    pub fn load() -> Self {
        let folder = crate::storage::device_dir().map(|dir| dir.join("history"));
        let mut journal = Self {
            folder,
            records: Vec::new(),
            warning: None,
        };
        if let Err(e) = journal.load_entries() {
            journal.warning = Some(format!("無法載入部分本機操作紀錄。{e}"));
        }
        journal.expire();
        journal
    }

    pub fn until_expiry(&self) -> Duration {
        let maximum = Duration::from_secs(3600);
        let Some(oldest) = self.records.last() else {
            return maximum;
        };
        let remaining = oldest
            .id
            .saturating_add(RETENTION_NS)
            .saturating_sub(epoch_ns());
        Duration::from_nanos(remaining).min(maximum)
    }

    // Delete only the journal's own record files. No source or destination
    // path stored inside a record is ever passed to remove_file.
    fn remove_records(&mut self, cutoff: Option<u64>) -> (usize, usize) {
        let before = self.records.len();
        let folder = self.folder.as_deref();
        let mut failed = 0;
        self.records.retain(|r| {
            if cutoff.is_some_and(|end| r.id > end) {
                return true;
            }
            let Some(dir) = folder else { return false };
            match fs::remove_file(dir.join(format!("{}.json", r.id))) {
                Ok(()) => false,
                Err(e) if e.kind() == io::ErrorKind::NotFound => false,
                Err(_) => {
                    failed += 1;
                    // Keep manual failures visible. Expired entries must never
                    // become undo targets, even if file permissions changed.
                    cutoff.is_none()
                }
            }
        });
        (before - self.records.len(), failed)
    }

    pub fn expire(&mut self) -> bool {
        let cutoff = epoch_ns().saturating_sub(RETENTION_NS);
        if !self.records.last().is_some_and(|r| r.id <= cutoff) {
            return false;
        }
        let (_, failed) = self.remove_records(Some(cutoff));
        if failed != 0 {
            self.warning = Some(format!("有 {failed} 筆已過期的紀錄無法從磁碟移除。"));
        }
        true
    }

    fn clear(&mut self) -> Outcome {
        let (removed, failed) = self.remove_records(None);
        if failed != 0 {
            let reason = format!("已清除 {removed} 筆，另有 {failed} 筆無法移除，已保留。");
            self.warning = Some(reason.clone());
            return Err(reason);
        }
        self.warning = None;
        Ok(format!("已清除 {removed} 筆操作紀錄"))
    }

    fn load_entries(&mut self) -> io::Result<()> {
        let folder = self
            .folder
            .as_ref()
            .ok_or_else(|| io::Error::other("找不到本機設定目錄"))?;
        let entries = match fs::read_dir(folder) {
            Ok(v) => v,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        let mut unreadable = 0usize;
        for entry in entries {
            let Ok(entry) = entry else {
                unreadable += 1;
                continue;
            };
            let p = entry.path();
            if p.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let Some(id) = p
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| s.parse::<u64>().ok())
            else {
                continue;
            };
            if p.file_name() != Some(std::ffi::OsStr::new(&format!("{id}.json"))) {
                continue;
            }
            let record = fs::read(p)
                .ok()
                .and_then(|b| serde_json::from_slice::<Record>(&b).ok());
            if let Some(mut record) = record.filter(|r| r.id == id) {
                record.summarize();
                self.records.push(Arc::new(record));
            } else {
                unreadable += 1
            }
        }
        self.records
            .sort_unstable_by_key(|r| std::cmp::Reverse(r.id));
        if unreadable > 0 {
            self.warning = Some(format!("{unreadable} 筆紀錄無法讀取，已略過。"))
        }
        Ok(())
    }
    fn save(&self, idx: usize) -> io::Result<()> {
        let dir = self
            .folder
            .as_ref()
            .ok_or_else(|| io::Error::other("找不到本機設定目錄"))?;
        fs::create_dir_all(dir)?;
        let record = self.records[idx].as_ref();
        let tmp = dir.join(format!("{}.{}.tmp", record.id, std::process::id()));
        let bytes = serde_json::to_vec(record).map_err(io::Error::other)?;
        fs::write(&tmp, bytes)?;
        fs::rename(tmp, dir.join(format!("{}.json", record.id)))
    }
    pub fn run_with_progress(
        &mut self,
        work: Work,
        progress: Arc<shell::FileProgress>,
    ) -> (Outcome, Vec<PathBuf>) {
        let mut moved = Vec::new();
        let cooperative = matches!(
            &work,
            Work::Shell(Job::Copy(..) | Job::Move(..) | Job::Recycle(_))
        );
        if !progress.begin(cooperative) {
            return (Err("已取消排隊中的工作，未執行檔案操作。".into()), moved);
        }
        if matches!(work, Work::ClearHistory) {
            return (self.clear(), moved);
        }
        self.expire();
        let (idx, result) = if let Work::Undo(id) = work {
            let Some(idx) = self.records.iter().position(|r| r.id == id) else {
                return (Err("找不到指定操作".into()), moved);
            };
            let result = Arc::make_mut(&mut self.records[idx]).undo();
            (idx, result)
        } else {
            let at = now();
            let (kind, mut result, mut effects) = execute(work, progress);
            for e in &mut effects {
                if kind == Kind::Move && e.ok {
                    if let Some(source) = &e.source {
                        moved.push(source.clone())
                    }
                }
                e.capture(kind);
            }
            if result.is_ok() && effects.iter().any(|e| !e.ok) {
                let count = effects.iter().filter(|e| e.ok).count();
                result = Err(format!(
                    "已確認完成 {count} / {} 項，詳情請查看操作時間軸。",
                    effects.len()
                ));
            }
            let nanos = epoch_ns();
            let id = nanos.max(self.records.first().map_or(0, |r| r.id.saturating_add(1)));
            let mut record = Record {
                id,
                at,
                kind,
                effects,
                message: result.clone().unwrap_or_else(|e| e),
                error: result.is_err(),
                last_undo: None,
                counts: Counts::default(),
            };
            record.summarize();
            self.records.insert(0, Arc::new(record));
            (0, result)
        };
        if let Err(err) = self.save(idx) {
            let warning = format!("這筆變更只保存在本次工作階段。無法寫入時間軸。{err}");
            self.warning = Some(warning.clone());
            let message = result.unwrap_or_else(|e| e);
            return (Err(format!("{message}　{warning}")), moved);
        }
        (result, moved)
    }
}

#[cfg(test)]
mod progress_tests {
    use super::*;

    #[test]
    fn v012_cancelled_queued_operation_never_enters_the_journal() {
        let mut journal = Journal {
            records: Vec::new(),
            warning: None,
            folder: None,
        };
        let p = Arc::new(shell::FileProgress::default());
        p.cancel();
        let (result, moved) = journal.run_with_progress(
            Work::Shell(Job::Copy(Vec::new(), PathBuf::new())),
            p.clone(),
        );
        assert!(result.unwrap_err().contains("已取消排隊"));
        assert!(!p.started() && moved.is_empty() && journal.records.is_empty());
        assert!(journal.warning.is_none());
    }
}
