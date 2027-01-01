//! Only the serial operation worker reads or writes the on-disk journal.
//! Never save clipboard payloads, file contents or an inferred rollback path.
mod restore_bin;
pub(crate) mod undo;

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
            Self::Copy => crate::tr!("複製", "コピー", "Copy"),
            Self::Move => crate::tr!("移動", "移動", "Move"),
            Self::Rename => crate::tr!("重新命名", "名前の変更", "Rename"),
            Self::Batch => crate::tr!("批次改名", "一括名前変更", "Batch rename"),
            Self::Recycle => crate::tr!("移到資源回收筒", "ごみ箱に移動", "Move to Recycle Bin"),
            Self::Folder => crate::tr!("新增資料夾", "フォルダー作成", "New folder"),
            Self::Paste => crate::tr!("智慧貼上", "スマート貼り付け", "Smart paste"),
            Self::Archive => crate::tr!("建立 ZIP", "ZIP 作成", "Create ZIP"),
            Self::Extract => crate::tr!("解壓縮", "展開", "Extract"),
        }
    }
    pub fn instruction(self) -> &'static str {
        match self {
            Self::Copy => crate::tr!("把這次建立的副本移到資源回收筒，保留原檔。", "作成したコピーをごみ箱に移動し、元のファイルを残します。", "Move the copies to the Recycle Bin and keep the originals."),
            Self::Move => crate::tr!("將項目移回各自的原始資料夾。", "各項目を元のフォルダーに戻します。", "Move each item back to its original folder."),
            Self::Rename | Self::Batch => crate::tr!("把這次變更的檔名改回原名。", "変更したファイル名を元に戻します。", "Restore the original file names."),
            Self::Recycle => crate::tr!("從資源回收筒還原到原始位置。", "ごみ箱から元の場所に戻します。", "Restore items from the Recycle Bin to their original locations."),
            Self::Folder => crate::tr!("僅將仍為空白的新資料夾移到資源回收筒。", "作成後も空のフォルダーだけをごみ箱に移動します。", "Recycle new folders only if they are still empty."),
            Self::Paste => crate::tr!("將貼上時建立的檔案移到資源回收筒。", "貼り付け時に作成したファイルをごみ箱に移動します。", "Recycle files created by pasting."),
            Self::Archive => crate::tr!("將這次建立的 ZIP 移到資源回收筒，保留原檔。", "作成した ZIP をごみ箱に移動し、元のファイルを残します。", "Recycle the ZIP and keep the original files."),
            Self::Extract => crate::tr!("只將這次解壓縮的項目移到資源回收筒，保留原壓縮檔。", "展開した項目だけをごみ箱に移動し、元のアーカイブを残します。", "Recycle extracted items and keep the original archive."),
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
    // Older journals only recorded a post-batch tree, without proof of ownership.
    #[serde(default)]
    verified_tree: bool,
    pub undone: bool,
    pub undo_issue: Option<String>,
}
impl Effect {
    pub(crate) fn tag_key(&self) -> Option<(u64, [u8; 16], u64)> {
        self.stamp.as_ref()?.tag_key()
    }

    pub fn success(source: Option<PathBuf>, target: Option<PathBuf>) -> Self {
        Self {
            source,
            target,
            ok: true,
            note: None,
            stamp: None,
            verified_tree: false,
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
    pub(crate) fn capture(&mut self, kind: Kind, proof: Option<&undo::Created>) {
        if !self.ok || self.note.is_some() {
            return;
        }
        let snapshot = (|| -> Result<Stamp, String> {
            let p = self.target.as_deref().ok_or(crate::tr!("無法辨識實際目的地", "移動先を特定できません。", "Cannot determine the destination."))?;
            if kind == Kind::Folder {
                empty_folder(p)?;
            }
            if matches!(
                kind,
                Kind::Rename | Kind::Batch | Kind::Move | Kind::Recycle
            ) && self.source.is_none()
            {
                return Err(crate::tr!("缺少原始位置", "元の場所が不明です。", "Original location missing.").into());
            }
            if self.source.as_deref() == Some(p) {
                return Err(crate::tr!("項目位置未改變", "場所は変わっていません。", "Location unchanged.").into());
            }
            undo::completion(p, proof)
        })();
        self.set_snapshot(snapshot, proof.is_some());
    }

    pub(crate) fn set_snapshot(&mut self, snapshot: Result<Stamp, String>, verified: bool) {
        match snapshot {
            Ok(s) => {
                self.verified_tree = verified && s.contains_children();
                self.stamp = Some(s);
            }
            Err(reason) => self.note = Some(crate::tf!("無法安全復原。{reason}", "安全に元に戻せません。{reason}", "Cannot undo safely. {reason}")),
        }
    }
    fn revert(&self, kind: Kind) -> Result<(), String> {
        let current = self.target.as_deref().ok_or(crate::tr!("找不到操作產物", "操作の結果が見つかりません。", "Cannot find the resulting item."))?;
        let stamp = self.stamp.as_ref().ok_or(crate::tr!("缺少檔案識別資料", "ファイルの識別情報がありません。", "File identity missing."))?;
        let original = || self.source.as_deref().ok_or(crate::tr!("缺少原始路徑", "元のパスがありません。", "Original path missing."));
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
        .map_err(|e| crate::tf!("無法讀取資料夾。{e}", "フォルダーを読み取れません。{e}", "Cannot read the folder. {e}"))?
        .next()
    {
        None => Ok(()),
        Some(_) => Err(crate::tr!("資料夾已有內容，已保留。", "フォルダーが空でないため、そのまま残しました。", "The folder is no longer empty and has been kept.").into()),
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
        for e in &mut self.effects {
            if matches!(self.kind, Kind::Copy | Kind::Extract) && e.eligible()
                && !e.verified_tree && e.stamp.as_ref().is_some_and(Stamp::contains_children)
            {
                e.note = Some(crate::tr!(
                    "缺少子項目建立紀錄，無法安全地復原整個資料夾。",
                    "子項目の作成記録がないため、フォルダー全体を安全に元に戻せません。",
                    "Cannot undo this folder because its contents have no creation records."
                ).into());
            }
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
            crate::tr!("已復原", "取り消し済み", "Undone")
        } else if c.undone > 0 {
            crate::tr!("部分復原", "一部取り消し", "Partially undone")
        } else if c.issues > 0 {
            crate::tr!("復原受阻", "取り消し不可", "Undo blocked")
        } else if c.done == 0 {
            crate::tr!("未完成", "未完了", "Incomplete")
        } else if c.done < self.effects.len() || self.error {
            crate::tr!("部分完成", "一部完了", "Partially completed")
        } else {
            crate::tr!("已完成", "完了", "Completed")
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
            return Err(crate::tr!("這筆操作沒有可復原的項目", "元に戻せる項目はありません。", "There are no items to undo.").into());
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
            crate::tf!("已復原「{}」{n} 項", "「{}」を {n} 件取り消しました。", "Undid “{}” for {n} items.", self.kind.label())
        } else {
            crate::tf!("已復原 {n} 項，另有 {kept} 項未復原。請查看時間軸明細。", "{n} 件を取り消し、{kept} 件は変更していません。履歴をご確認ください。", "Undid {n} items. {kept} unchanged. See History for details.")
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
    kind: Kind,
    out: Result<(String, PathBuf), String>,
    source: Option<PathBuf>,
    dest: PathBuf,
) -> (Outcome, Vec<Effect>) {
    match out {
        Ok((msg, path)) => {
            let mut effect = Effect::success(source, Some(path));
            effect.capture(kind, None);
            (Ok(msg), vec![effect])
        }
        Err(msg) => (
            Err(msg.clone()),
            vec![Effect::failed(source, Some(dest), msg)],
        ),
    }
}
fn execute(work: Work, progress: Arc<shell::FileProgress>) -> (Kind, Outcome, Vec<Effect>) {
    match work {
        Work::CopyTree { paths, root, dest } => {
            let (result, effects) = shell::flat_copy::copy(paths, root, dest, progress);
            (Kind::Copy, result, effects)
        }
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
                created(Kind::Paste, crate::shell::paste_file::save(data, dir.clone()), None, dir);
            (Kind::Paste, result, effects)
        }
        Work::Archive(items, dir) => {
            let src = if items.len() == 1 {
                items.first().cloned()
            } else {
                None
            };
            let (result, effects) = created(
                Kind::Archive,
                crate::archive::basket_zip::create(items, dir.clone()),
                src,
                dir,
            );
            (Kind::Archive, result, effects)
        }
        Work::Extract(request) => match request.extract() {
            Ok(paths) => {
                let result = Ok(crate::tf!("已解壓縮 {} 個項目至 {}", "{} 件を {} に展開しました。", "Extracted {} items to {}.",
                    paths.len(),
                    request.dest.display()
                ));
                (Kind::Extract, result, paths)
            }
            Err(reason) => {
                let effect =
                    Effect::failed(Some(request.source), Some(request.dest), reason.clone());
                (Kind::Extract, Err(reason), vec![effect])
            }
        },
        Work::Batch(mut changes) => {
            let mut effects = Vec::new();
            let result = batch::apply(&mut changes, &progress, |change, target| {
                let mut item = Effect::success(Some(change.source.clone()), Some(target.to_owned()));
                item.capture(Kind::Batch, None);
                effects.push(item);
            });
            let completed = effects.len();
            for (i, c) in changes.into_iter().filter(|c| c.changed).enumerate().skip(completed) {
                let target = Some(c.source.with_file_name(&c.name));
                let reason = c.issue
                    .or_else(|| result.as_ref().err().filter(|_| i == completed).cloned())
                    .unwrap_or_else(|| crate::tr!("未執行", "未実行", "Not run").into());
                effects.push(Effect::failed(Some(c.source), target, reason));
            }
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
            journal.warning = Some(crate::tf!("無法載入部分本機操作紀錄。{e}", "一部の履歴を読み込めません。{e}", "Could not load some local history. {e}"));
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
            self.warning = Some(crate::tf!("有 {failed} 筆已過期的紀錄無法從磁碟移除。", "期限切れの履歴 {failed} 件を削除できません。", "Could not remove {failed} expired records."));
        }
        true
    }

    fn clear(&mut self) -> Outcome {
        let (removed, failed) = self.remove_records(None);
        if failed != 0 {
            let reason = crate::tf!("已清除 {removed} 筆，另有 {failed} 筆無法移除，已保留。", "{removed} 件を削除しました。{failed} 件は削除できませんでした。", "Cleared {removed} records. Could not remove {failed}.");
            self.warning = Some(reason.clone());
            return Err(reason);
        }
        self.warning = None;
        Ok(crate::tf!("已清除 {removed} 筆操作紀錄", "履歴を {removed} 件削除しました。", "Cleared {removed} history entries."))
    }

    fn load_entries(&mut self) -> io::Result<()> {
        let folder = self
            .folder
            .as_ref()
            .ok_or_else(|| io::Error::other(crate::tr!("找不到本機設定目錄", "設定フォルダーが見つかりません。", "Cannot find the settings folder.")))?;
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
            self.warning = Some(crate::tf!("{unreadable} 筆紀錄無法讀取，已略過。", "読み取れない履歴 {unreadable} 件をスキップしました。", "Skipped {unreadable} unreadable records."))
        }
        Ok(())
    }
    fn save(&self, idx: usize) -> io::Result<()> {
        let dir = self
            .folder
            .as_ref()
            .ok_or_else(|| io::Error::other(crate::tr!("找不到本機設定目錄", "設定フォルダーが見つかりません。", "Cannot find the settings folder.")))?;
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
            Work::CopyTree { .. } | Work::Shell(Job::Copy(..) | Job::Move(..) | Job::Recycle(_))
        );
        if !progress.begin(cooperative) {
            return (Err(crate::tr!("已取消排隊中的工作，未執行檔案操作。", "待機中のタスクをキャンセルしました。ファイルは変更されていません。", "Queued task cancelled. No files changed.").into()), moved);
        }
        if matches!(work, Work::ClearHistory) {
            return (self.clear(), moved);
        }
        self.expire();
        let (idx, result) = if let Work::Undo(id) = work {
            let Some(idx) = self.records.iter().position(|r| r.id == id) else {
                return (Err(crate::tr!("找不到指定操作", "指定の操作が見つかりません。", "Operation not found.").into()), moved);
            };
            let result = Arc::make_mut(&mut self.records[idx]).undo();
            (idx, result)
        } else {
            let at = now();
            let (kind, mut result, effects) = execute(work, progress);
            for e in &effects {
                if kind == Kind::Move && e.ok {
                    if let Some(source) = &e.source {
                        moved.push(source.clone())
                    }
                }
            }
            if result.is_ok() && effects.iter().any(|e| !e.ok) {
                let count = effects.iter().filter(|e| e.ok).count();
                result = Err(crate::tf!("已確認完成 {count} / {} 項，詳情請查看操作時間軸。", "{count} / {} 件が完了しました。詳細は履歴をご覧ください。", "Completed {count} of {} items. See History for details.",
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
            let warning = crate::tf!("這筆變更只保存在本次工作階段。無法寫入時間軸。{err}", "履歴を書き込めないため、今回のセッションにのみ保存されます。{err}", "This change is saved only for this session. Could not write history. {err}");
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
