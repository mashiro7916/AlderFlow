//! Per-request Shell observations. One sink is bound to each queued top-level
//! item, so walking a folder cannot turn its children into extra history rows.
use super::{Job, same_path, shell_error};
use crate::history::{Effect, Kind as HistoryKind, undo::Created};
use std::{
    ffi::OsString,
    fs,
    io::ErrorKind,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use windows::{
    Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{
            COPYENGINE_S_ALREADY_DONE, COPYENGINE_S_KEEP_BOTH, COPYENGINE_S_MERGE,
            COPYENGINE_S_USER_IGNORED, IShellItem, SIGDN, SIGDN_DESKTOPABSOLUTEPARSING,
            SIGDN_FILESYSPATH, TSF_OVERWRITE_EXIST, TSF_RENAME_EXIST,
        },
    },
    core::{Error, HRESULT, PCWSTR},
};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Copy,
    Move,
    Recycle,
    Rename,
    NewFolder,
}

pub(super) struct Entry {
    kind: Kind,
    source: Option<PathBuf>,
    expected: Option<PathBuf>,
    initially_free: bool,
    directory: bool,
    seen: Mutex<Observed>,
}

#[derive(Default)]
struct Observed {
    before: Option<PathBuf>,
    free_before: bool,
    flags: u32,
    actual: Option<PathBuf>,
    completed: bool,
    effect: Option<Effect>,
    created: Created,
    failure: Option<String>,
    unsafe_reason: Option<&'static str>,
}

pub(super) fn plan(job: &Job) -> Vec<Arc<Entry>> {
    match job {
        Job::Copy(paths, to) | Job::Move(paths, to) => {
            let kind = if matches!(job, Job::Copy(..)) {
                Kind::Copy
            } else {
                Kind::Move
            };
            paths
                .iter()
                .map(|path| {
                    Entry::new(
                        kind,
                        Some(path.clone()),
                        path.file_name().map(|name| to.join(name)),
                    )
                })
                .collect()
        }
        Job::Recycle(paths) => paths
            .iter()
            .map(|path| Entry::new(Kind::Recycle, Some(path.clone()), None))
            .collect(),
        Job::Rename(path, name) => vec![Entry::new(
            Kind::Rename,
            Some(path.clone()),
            path.parent().map(|parent| parent.join(name)),
        )],
        Job::NewFolder(parent, name) => {
            vec![Entry::new(Kind::NewFolder, None, Some(parent.join(name)))]
        }
    }
}

pub(super) fn plan_flat(paths: &[PathBuf], root: &Path, output: &Path) -> Vec<Arc<Entry>> {
    paths.iter().map(|source| {
        let target = source.strip_prefix(root).ok().map(|rel| output.join(rel));
        Entry::new(Kind::Copy, Some(source.clone()), target)
    }).collect()
}

fn definitely_free(path: &Path) -> bool {
    matches!(fs::symlink_metadata(path), Err(e) if e.kind() == ErrorKind::NotFound)
}

fn display_path(item: &IShellItem, format: SIGDN) -> Option<PathBuf> {
    let text = unsafe { item.GetDisplayName(format) }.ok()?;
    if text.is_null() {
        return None;
    }
    let name = unsafe { OsString::from_wide(text.as_wide()) };
    unsafe { CoTaskMemFree(Some(text.0.cast())) };
    let path = PathBuf::from(name);
    path.is_absolute().then_some(path)
}

fn recycle_path(path: &Path) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    let Some(bin) = parent.parent().and_then(Path::file_name) else {
        return false;
    };
    bin.eq_ignore_ascii_case(std::ffi::OsStr::new("$Recycle.Bin"))
        && parent
            .file_name()
            .is_some_and(|s| s.to_string_lossy().starts_with("S-1-"))
        && path.file_name().is_some_and(|s| {
            let bytes = s.as_encoded_bytes();
            bytes.len() > 2 && bytes[..2].eq_ignore_ascii_case(b"$R")
        })
}

fn actual_path(item: &IShellItem, recycle: bool) -> Option<PathBuf> {
    [SIGDN_FILESYSPATH, SIGDN_DESKTOPABSOLUTEPARSING]
        .into_iter()
        .filter_map(|kind| display_path(item, kind))
        .find(|path| !recycle || recycle_path(path))
}

fn proposed_name(name: &PCWSTR) -> Option<OsString> {
    if name.is_null() {
        return None;
    }
    let name = unsafe { OsString::from_wide(name.as_wide()) };
    let path = Path::new(&name);
    (path.file_name() == Some(name.as_os_str())).then_some(name)
}

impl Entry {
    fn new(kind: Kind, source: Option<PathBuf>, expected: Option<PathBuf>) -> Arc<Self> {
        let initially_free = expected.as_deref().is_some_and(definitely_free);
        let directory = source.as_deref().is_some_and(Path::is_dir);
        Arc::new(Self {
            kind,
            source,
            expected,
            initially_free,
            directory,
            seen: Mutex::new(Observed::default()),
        })
    }

    pub(super) fn source(&self) -> Option<&Path> {
        self.source.as_deref()
    }

    pub(super) fn belongs(&self, kind: Kind, source: Option<&IShellItem>) -> bool {
        if self.kind != kind {
            return false;
        }
        // A moved/deleted item may have lost its display name by Post*.
        // The binding to a single operation still identifies the source.
        match (
            &self.source,
            source.and_then(|s| display_path(s, SIGDN_FILESYSPATH)),
        ) {
            (Some(expected), Some(actual)) => same_path(expected, &actual),
            _ => true,
        }
    }

    pub(super) fn pre(&self, kind: Kind, flags: u32, source: Option<&IShellItem>, name: &PCWSTR) {
        if !self.belongs(kind, source) || kind == Kind::Recycle {
            return;
        }
        let proposed = self
            .expected
            .as_ref()
            .map(|path| match proposed_name(name) {
                Some(name) => path.with_file_name(name),
                None => path.clone(),
            });
        let free = proposed.as_deref().is_some_and(definitely_free);
        let mut state = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        state.flags |= flags;
        state.before = proposed;
        state.free_before = free;
    }

    pub(super) fn post(
        &self,
        kind: Kind,
        flags: u32,
        source: Option<&IShellItem>,
        hr: HRESULT,
        created: Option<&IShellItem>,
    ) {
        let skipped =
            hr == COPYENGINE_S_USER_IGNORED || hr == COPYENGINE_S_ALREADY_DONE || hr.0 == 1;
        if !self.belongs(kind, source) {
            let mut state = self.seen.lock().unwrap_or_else(|e| e.into_inner());
            if hr.is_err() || skipped || hr == COPYENGINE_S_MERGE
                || flags & TSF_OVERWRITE_EXIST.0 as u32 != 0
            {
                state.unsafe_reason = Some(crate::tr!(
                    "子項目可能只完成部分操作或已合併。",
                    "子項目が一部しか処理されていないか、統合されています。",
                    "Some child items may have been skipped, overwritten, or merged."
                ));
            } else if self.kind == Kind::Copy && self.directory
                && matches!(kind, Kind::Copy | Kind::NewFolder)
                && (hr.0 == 0 || hr == COPYENGINE_S_KEEP_BOTH)
                && let Some(path) = created.and_then(|item| actual_path(item, false))
            {
                state.created.observe(&path);
            }
            return;
        }
        let actual = created.and_then(|item| actual_path(item, kind == Kind::Recycle));
        let mut state = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        state.flags |= flags;
        if hr.is_err() || skipped {
            state.failure = Some(if skipped {
                crate::tr!("Windows 已略過此項目", "Windows がこの項目をスキップしました。", "Windows skipped this item.").into()
            } else {
                shell_error(Error::from_hresult(hr))
            });
            return;
        }
        if state.completed {
            if state.actual != actual {
                state.unsafe_reason = Some(crate::tr!("Windows 回報多個不同的目的地", "Windows から異なる複数の保存先が報告されました。", "Windows reported multiple destinations."));
            }
            // A duplicate notification must not replace the original stamp.
            return;
        }
        state.completed = true;
        state.actual = actual;
        if hr == COPYENGINE_S_MERGE || state.flags & TSF_OVERWRITE_EXIST.0 as u32 != 0 {
            state.unsafe_reason = Some(crate::tr!("目的地可能覆寫或合併既有項目", "保存先の既存項目が上書きまたは統合された可能性があります。", "An existing item at the destination may have been overwritten or merged."));
        } else if hr.0 != 0 && hr != COPYENGINE_S_KEEP_BOTH {
            state.unsafe_reason = Some(crate::tr!("Windows 回報的完成狀態無法安全復原", "Windows の完了報告からは安全に元に戻せません。", "The status reported by Windows does not allow a safe undo."));
        } else if hr == COPYENGINE_S_KEEP_BOTH {
            state.flags |= TSF_RENAME_EXIST.0 as u32;
        }
        // Freeze this item before the Shell advances to the next one. Any
        // later merge/interruption may revoke the stamp, never refresh it.
        let mut effect = Effect::success(self.source.clone(), state.actual.clone());
        if self.block_reason(&state, false).is_none() {
            let kind = match self.kind {
                Kind::Copy => HistoryKind::Copy,
                Kind::Move => HistoryKind::Move,
                Kind::Recycle => HistoryKind::Recycle,
                Kind::Rename => HistoryKind::Rename,
                Kind::NewFolder => HistoryKind::Folder,
            };
            let proof = if self.kind == Kind::Copy {
                if let Some(path) = &effect.target {
                    state.created.observe(path);
                }
                Some(&state.created)
            } else {
                None
            };
            effect.capture(kind, proof);
        }
        state.created = Created::default();
        state.effect = Some(effect);
    }

    fn block_reason(&self, state: &Observed, interrupted: bool) -> Option<&'static str> {
        if state.unsafe_reason.is_some() {
            return state.unsafe_reason;
        }
        if state.failure.is_some() || (interrupted && self.directory && self.kind != Kind::Recycle)
        {
            return Some(crate::tr!("操作中斷，無法確認資料夾內所有項目的完成狀態", "操作が中断されたため、フォルダー内の全項目の完了を確認できません。", "The operation was interrupted. Completion could not be confirmed for every item in the folder."));
        }
        if self.kind == Kind::Recycle {
            return state
                .actual
                .is_none()
                .then_some(crate::tr!("Windows 未提供回收筒內的實際檔案路徑", "Windows からごみ箱内のファイルの実際のパスが提供されませんでした。", "Windows did not provide the actual file path in the Recycle Bin."));
        }
        let (Some(actual), Some(expected)) = (&state.actual, &self.expected) else {
            return Some(crate::tr!("Windows 未提供可辨識的目的地", "Windows から識別可能な保存先が提供されませんでした。", "Windows did not provide a recognizable destination."));
        };
        let parents_match = actual
            .parent()
            .zip(expected.parent())
            .is_some_and(|(a, b)| same_path(a, b));
        if !parents_match
            || actual.file_name().is_none()
            || self
                .source
                .as_ref()
                .is_some_and(|src| same_path(src, actual))
        {
            return Some(crate::tr!("無法安全辨識來源與目的地", "コピー元とコピー先を安全に識別できません。", "The source and destination could not be identified safely."));
        }
        if same_path(expected, actual) && !self.initially_free {
            return Some(crate::tr!("目的地原已存在或無法確認，可能覆寫或合併", "保存先が既に存在していたか、確認できません。上書きまたは統合された可能性があります。", "The destination already existed or could not be verified. An overwrite or merge may have occurred."));
        }
        if state
            .before
            .as_ref()
            .is_some_and(|before| same_path(before, actual))
        {
            return (!state.free_before).then_some(crate::tr!("操作前目的地已存在或無法確認", "操作前に保存先が既に存在していたか、確認できません。", "The destination existed before the operation or could not be verified."));
        }
        // Shell may only reveal a collision-free duplicate name in PostCopyItem.
        let duplicate = self.kind == Kind::Copy
            && self
                .source
                .as_ref()
                .is_some_and(|src| same_path(src, expected));
        if !same_path(expected, actual)
            && (duplicate || state.flags & TSF_RENAME_EXIST.0 as u32 != 0)
        {
            return None;
        }
        Some(crate::tr!("無法確認目的地在操作前為空", "操作前に保存先が空だったことを確認できません。", "Could not confirm that the destination was empty before the operation."))
    }
}

pub(super) fn finish(entries: Vec<Arc<Entry>>, result: &mut Result<String, String>) -> Vec<Effect> {
    let interrupted = result.is_err();
    let mut first_error = None;
    let effects: Vec<Effect> = entries
        .into_iter()
        .map(|entry| {
            let mut state = entry.seen.lock().unwrap_or_else(|e| e.into_inner());
            if !state.completed {
                let reason = state
                    .failure
                    .clone()
                    .or_else(|| result.as_ref().err().cloned())
                    .unwrap_or_else(|| crate::tr!("Windows 未回報此項目完成，無法確認結果", "Windows から完了報告がないため、結果を確認できません。", "Windows did not report completion for this item. The result is unknown.").into());
                first_error.get_or_insert_with(|| reason.clone());
                return Effect::failed(entry.source.clone(), entry.expected.clone(), reason);
            }
            let effect = state.effect.take().unwrap_or_else(|| {
                Effect::success(entry.source.clone(), state.actual.clone()).block(crate::tr!(
                    "未記錄完成時的檔案身分。",
                    "完了時のファイル識別情報がありません。",
                    "No file identity was recorded at completion."
                ).into())
            });
            if let Some(reason) = entry.block_reason(&state, interrupted) {
                effect.block(reason.into())
            } else {
                effect
            }
        })
        .collect();
    if result.is_ok() {
        if let Some(error) = first_error {
            *result = Err(error);
        }
    }
    effects
}
