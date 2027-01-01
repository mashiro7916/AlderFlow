//! Explorer-compatible file operations and clipboard interchange.
pub(crate) mod batch;
pub(crate) mod clip_image;
pub(crate) mod drag;
pub(crate) mod frequent;
pub(crate) mod identity;
pub(crate) mod locks;
pub(crate) mod paste_file;
pub(crate) mod watch;
use std::{
    ffi::OsString,
    fs,
    mem::{self, size_of},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicI32, Ordering},
    },
};
use windows::{
    Win32::{
        Foundation::{E_ABORT, ERROR_CANCELLED, GlobalFree, HANDLE, HGLOBAL, HWND},
        Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, GetDriveTypeW, GetVolumePathNameW},
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize,
            },
            DataExchange::{
                CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard,
                RegisterClipboardFormatW, SetClipboardData,
            },
            Memory::{GHND, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
            Ole::{CF_HDROP, DROPEFFECT_COPY, DROPEFFECT_MOVE},
        },
        UI::{
            Input::KeyboardAndMouse::GetActiveWindow,
            Shell::{
                CFSTR_PREFERREDDROPEFFECT, COPYENGINE_E_USER_CANCELLED, COPYENGINE_S_USER_IGNORED,
                DROPFILES, DragQueryFileW, FOF_NO_CONNECTED_ELEMENTS, FOF_RENAMEONCOLLISION,
                FOF_WANTNUKEWARNING, FOFX_ADDUNDORECORD, FOFX_PRESERVEFILEEXTENSIONS,
                FOFX_RECYCLEONDELETE, FileOperation, HDROP, IFileOperation,
                IFileOperationProgressSink, IFileOperationProgressSink_Impl, IShellItem,
                SHCreateItemFromParsingName, SHOP_FILEPATH, SHObjectProperties, SHQUERYRBINFO,
                SHQueryRecycleBinW, ShellExecuteW, TSF_DELETE_RECYCLE_IF_POSSIBLE,
            },
            WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, HWND_MESSAGE, SW_SHOWNORMAL, WINDOW_EX_STYLE,
                WINDOW_STYLE,
            },
        },
    },
    core::{BOOL, Error, HRESULT, PCWSTR, Ref, Result as WinResult, implement, w},
};

mod file_progress;
pub(crate) mod flat_copy;
pub use file_progress::FileProgress;

pub enum Job {
    Copy(Vec<PathBuf>, PathBuf),
    Move(Vec<PathBuf>, PathBuf),
    Recycle(Vec<PathBuf>),
    Rename(PathBuf, String),
    NewFolder(PathBuf, String),
}

fn wide_path(path: &Path) -> Result<Vec<u16>, String> {
    if !path.is_absolute() {
        return Err(crate::tf!("請使用完整路徑：{}", "絶対パスを指定してください。{}", "Use an absolute path. {}", path.display()));
    }
    let mut units: Vec<u16> = path.as_os_str().encode_wide().collect();
    if units.contains(&0) {
        return Err(crate::tr!("路徑含有無效的空字元", "パスに無効なヌル文字が含まれています。", "The path contains a null character.").into());
    }
    units.push(0);
    Ok(units)
}

fn wide_name(name: &str) -> Result<Vec<u16>, String> {
    if name.is_empty()
        || name.ends_with([' ', '.'])
        || name.chars().any(|c| c < ' ' || r#"\/:*?"<>|"#.contains(c))
    {
        return Err(crate::tr!("名稱不可為空白、包含路徑或保留字元，也不可用句點或空格結尾", "名前にパスや予約文字は使えません。空の名前や末尾の空白、ピリオドも使えません。", "Enter a name without paths, reserved characters, trailing spaces or trailing periods.").into());
    }
    Ok(name.encode_utf16().chain([0]).collect())
}

fn shell_error(err: Error) -> String {
    if err.code() == E_ABORT
        || err.code() == COPYENGINE_E_USER_CANCELLED
        || err.code() == HRESULT::from_win32(ERROR_CANCELLED.0)
    {
        crate::tr!("已取消操作，部分項目可能已完成", "操作をキャンセルしました。一部は完了している可能性があります。", "Cancelled. Some items may have completed.").into()
    } else {
        crate::tf!("Windows 檔案操作失敗：{err}", "Windows のファイル操作に失敗しました。{err}", "Windows file operation failed. {err}")
    }
}

struct Apartment;

impl Apartment {
    fn enter() -> Result<Self, String> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
            .ok()
            .map_err(|e| crate::tf!("無法初始化 Windows Shell：{e}", "Windows シェルを初期化できません。{e}", "Cannot initialize the Windows shell. {e}"))?;
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

fn item(path: &Path) -> Result<IShellItem, String> {
    let name = wide_path(path)?;
    unsafe { SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None) }
        .map_err(|e| crate::tf!("無法存取 {}：{e}", "{} にアクセスできません。{e}", "Cannot access {}. {e}", path.display()))
}

fn source_parent(path: &Path) -> Result<&Path, String> {
    path.parent()
        .filter(|_| path.file_name().is_some())
        .ok_or_else(|| crate::tf!("無法對根目錄執行這個操作：{}", "ルートフォルダーには実行できません。{}", "This operation is unavailable on a root folder. {}", path.display()))
}

fn canonical(path: &Path) -> Result<PathBuf, String> {
    fs::canonicalize(path).map_err(|e| crate::tf!("無法解析 {}：{e}", "{} のパスを解決できません。{e}", "Cannot resolve {}. {e}", path.display()))
}

fn same_path(a: &Path, b: &Path) -> bool {
    a == b || a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}

fn check_recycle(path: &Path) -> Result<(), String> {
    // Query the volume containing the entry, not the target of a directory link.
    let parent = wide_path(source_parent(path)?)?;
    let mut volume = vec![0u16; 32768];
    let unavailable = || crate::tf!("無法確認回收筒可用，已停止刪除：{}", "ごみ箱の利用を確認できないため、削除を中止しました。{}", "Deletion stopped because the Recycle Bin may be unavailable. {}", path.display());
    unsafe {
        GetVolumePathNameW(PCWSTR(parent.as_ptr()), &mut volume).map_err(|_| unavailable())?;
        let root = PCWSTR(volume.as_ptr());
        // Only local fixed or removable volumes may support a local Recycle Bin.
        if !matches!(GetDriveTypeW(root), 2 | 3) {
            return Err(unavailable());
        }
        let mut info = SHQUERYRBINFO {
            cbSize: size_of::<SHQUERYRBINFO>() as u32,
            ..Default::default()
        };
        SHQueryRecycleBinW(root, &mut info).map_err(|_| unavailable())?;
    }
    Ok(())
}

mod events;
use events::{Entry, Kind};

pub fn perform(job: Job) -> Result<String, String> {
    execute(job, &[], None)
}

pub fn perform_tracked(
    mut job: Job,
    progress: Arc<FileProgress>,
) -> (Result<String, String>, Vec<crate::history::Effect>) {
    // Skip replaced items without preventing independent siblings from running.
    // The original identity stays with the retry, even on a second failure.
    let mut skipped = Vec::new();
    let mut first_reason = None;
    let remaining = match &mut job {
        Job::Copy(paths, _) | Job::Move(paths, _) | Job::Recycle(paths) => {
            paths.retain(|path| {
                if !progress.checkpoint() {
                    return false;
                }
                if let Err(reason) = progress.validate_path(path) {
                    first_reason.get_or_insert_with(|| reason.clone());
                    skipped.push(crate::history::Effect::failed(Some(path.clone()), None, reason));
                    return false;
                }
                true
            });
            !paths.is_empty()
        }
        _ => true,
    };
    let entries = events::plan(&job);
    let mut result = if !progress.checkpoint() {
        Err(shell_error(Error::from_hresult(E_ABORT)))
    } else if remaining {
        execute(job, &entries, Some(progress.clone()))
    } else {
        Err(crate::tr!("沒有可操作的項目。", "操作できる項目がありません。", "No eligible items.").into())
    };
    progress.finish();
    let mut effects = events::finish(entries, &mut result);
    if let Some(reason) = first_reason {
        let skipped_count = skipped.len();
        let message = crate::tf!(
            "略過 {skipped_count} 項。{reason}",
            "{skipped_count} 件をスキップしました。{reason}",
            "Skipped {skipped_count} items. {reason}"
        );
        result = match result {
            Err(other) if remaining => Err(format!("{message}  {other}")),
            _ => Err(message),
        };
        effects.extend(skipped);
    }
    (result, effects)
}

fn execute(
    job: Job,
    entries: &[Arc<Entry>],
    control: Option<Arc<FileProgress>>,
) -> Result<String, String> {
    execute_with_tree(job, entries, control, None)
}

fn execute_with_tree(
    job: Job,
    entries: &[Arc<Entry>],
    control: Option<Arc<FileProgress>>,
    tree: Option<flat_copy::Targets>,
) -> Result<String, String> {
    let _sta = Apartment::enter()?;
    // Release cached Shell folder interfaces before leaving the COM apartment.
    let mut tree = tree;
    let operation: IFileOperation =
        unsafe { CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER) }
            .map_err(shell_error)?;
    let mut flags = FOFX_ADDUNDORECORD | FOF_NO_CONNECTED_ELEMENTS;
    let moving = matches!(&job, Job::Move(..));
    let recycling = matches!(&job, Job::Recycle(..));
    let report = Arc::new(Report {
        control,
        ..Report::default()
    });
    report.checkpoint().map_err(shell_error)?;
    let progress = |index: usize| -> Option<IFileOperationProgressSink> {
        entries.get(index).map(|entry| {
            Progress {
                recycling,
                report: Arc::clone(&report),
                entry: Some(Arc::clone(entry)),
            }
            .into()
        })
    };
    let message = match job {
        Job::Copy(paths, destination) | Job::Move(paths, destination) => {
            if paths.is_empty() {
                return Err(crate::tr!("請先選取檔案或資料夾", "ファイルまたはフォルダーを選択してください。", "Select files or folders first.").into());
            }
            if !destination.is_dir() {
                return Err(crate::tf!("目的資料夾無法使用：{}", "保存先を利用できません。{}", "Destination unavailable. {}", destination.display()));
            }
            let target = item(&destination)?;
            let actual_target = canonical(&destination)?;
            if tree.is_some() {
                flags |= FOF_RENAMEONCOLLISION | FOFX_PRESERVEFILEEXTENSIONS;
            }
            for (index, path) in paths.iter().enumerate() {
                report.checkpoint().map_err(shell_error)?;
                let sink = progress(index);
                if let Some(layout) = tree.as_mut() {
                    let folder = layout.for_file(path)?;
                    let source = item(path)?;
                    unsafe { operation.CopyItem(&source, &folder, PCWSTR::null(), sink.as_ref()) }
                        .map_err(shell_error)?;
                    continue;
                }
                let parent = canonical(source_parent(path)?)?;
                if same_path(&parent, &actual_target) {
                    if moving {
                        return Err(crate::tf!("項目已在目的資料夾：{}", "項目はすでに移動先にあります。{}", "Item already in the destination. {}", path.display()));
                    }
                    flags |= FOF_RENAMEONCOLLISION | FOFX_PRESERVEFILEEXTENSIONS;
                }
                if path.is_dir() {
                    let source = canonical(path)?;
                    if actual_target.ancestors().any(|p| same_path(p, &source)) {
                        return Err(crate::tf!("無法將資料夾放進自身或其子目錄：{}", "フォルダー自体やそのサブフォルダーには入れられません。{}", "A folder cannot be placed inside itself or its subfolders. {}",
                            path.display()
                        ));
                    }
                }
                let source = item(path)?;
                unsafe {
                    if moving {
                        operation.MoveItem(&source, &target, PCWSTR::null(), sink.as_ref())
                    } else {
                        operation.CopyItem(&source, &target, PCWSTR::null(), sink.as_ref())
                    }
                }
                .map_err(shell_error)?;
            }
            crate::tf!("已{} {} 個項目", "{1} 件を{0}しました。", "{} {} items.",
                if moving { crate::tr!("移動", "移動", "Moved") } else { crate::tr!("複製", "コピー", "Copied") },
                paths.len()
            )
        }
        Job::Recycle(paths) => {
            if paths.is_empty() {
                return Err(crate::tr!("請先選取要移到回收筒的項目", "ごみ箱に移す項目を選択してください。", "Select the items to recycle.").into());
            }
            flags |= FOFX_RECYCLEONDELETE | FOF_WANTNUKEWARNING;
            for (index, path) in paths.iter().enumerate() {
                report.checkpoint().map_err(shell_error)?;
                let sink = progress(index);
                check_recycle(path)?;
                let source = item(path)?;
                unsafe { operation.DeleteItem(&source, sink.as_ref()) }.map_err(shell_error)?;
            }
            crate::tf!("已將 {} 個項目移到回收筒", "{} 件をごみ箱に移動しました。", "Moved {} items to the Recycle Bin.", paths.len())
        }
        Job::Rename(path, name) => {
            source_parent(&path)?;
            let source = item(&path)?;
            let new_name = wide_name(&name)?;
            let sink = progress(0);
            unsafe { operation.RenameItem(&source, PCWSTR(new_name.as_ptr()), sink.as_ref()) }
                .map_err(shell_error)?;
            crate::tf!("已重新命名為「{name}」", "「{name}」に名前を変更しました。", "Renamed to “{name}”.")
        }
        Job::NewFolder(parent, name) => {
            let folder = item(&parent)?;
            let new_name = wide_name(&name)?;
            let sink = progress(0);
            unsafe {
                operation.NewItem(
                    &folder,
                    FILE_ATTRIBUTE_DIRECTORY.0,
                    PCWSTR(new_name.as_ptr()),
                    PCWSTR::null(),
                    sink.as_ref(),
                )
            }
            .map_err(shell_error)?;
            crate::tf!("已新增資料夾「{name}」", "フォルダー「{name}」を作成しました。", "Created folder “{name}”.")
        }
    };

    unsafe {
        operation.SetOperationFlags(flags).map_err(shell_error)?;
        report.checkpoint().map_err(shell_error)?;
        // Per-item sinks retain exact top-level history attribution. Advise a
        // separate aggregate observer for overall Shell work estimates.
        let cookie = if entries.is_empty() || report.control.as_ref().is_some_and(|p| p.can_pause())
        {
            let sink: IFileOperationProgressSink = Progress {
                recycling,
                report: Arc::clone(&report),
                entry: None,
            }
            .into();
            Some(operation.Advise(&sink).map_err(shell_error)?)
        } else {
            None
        };
        let result = operation.PerformOperations();
        let aborted = operation.GetAnyOperationsAborted();
        if let Some(cookie) = cookie {
            let _ = operation.Unadvise(cookie);
        }
        if let Some(reason) = report.identity_error.get() {
            return Err(reason.clone());
        }
        if report.blocked.load(Ordering::Relaxed) {
            return Err(
                crate::tr!("Windows 無法回收此項目，已阻止永久刪除。先前完成的項目可能已移到回收筒", "ごみ箱に移せないため、完全な削除を防ぎました。先に処理した項目はごみ箱にある可能性があります。", "Permanent deletion blocked because Windows could not recycle this item. Earlier items may be in the Recycle Bin.").into(),
            );
        }
        result.map_err(shell_error)?;
        let code = HRESULT(report.problem.load(Ordering::Relaxed));
        if code.is_err() {
            return Err(shell_error(Error::from_hresult(code)));
        }
        if aborted.map_err(shell_error)?.as_bool() || code == COPYENGINE_S_USER_IGNORED {
            return Err(crate::tr!("已取消或略過部分操作，先前完成的項目不會自動還原", "一部の操作がキャンセルまたはスキップされました。完了済みの操作は自動では元に戻りません。", "Some operations were cancelled or skipped. Completed operations will not be undone automatically.").into());
        }
    }
    Ok(message)
}

#[derive(Default)]
struct Report {
    control: Option<Arc<FileProgress>>,
    blocked: AtomicBool,
    identity_error: std::sync::OnceLock<String>,
    problem: AtomicI32,
}

impl Report {
    fn checkpoint(&self) -> WinResult<()> {
        if self.control.as_ref().is_some_and(|p| !p.checkpoint()) {
            return Err(Error::from_hresult(E_ABORT));
        }
        Ok(())
    }
    fn record(&self, hr: HRESULT) -> WinResult<()> {
        if hr.is_err() || hr == COPYENGINE_S_USER_IGNORED {
            let _ = self
                .problem
                .compare_exchange(0, hr.0, Ordering::Relaxed, Ordering::Relaxed);
        }
        Ok(())
    }
}

// The Shell may fall back to permanent deletion when the bin is unavailable.
// Returning a failed HRESULT in PreDeleteItem cancels the remaining work.
#[implement(IFileOperationProgressSink)]
struct Progress {
    recycling: bool,
    report: Arc<Report>,
    entry: Option<Arc<Entry>>,
}

impl Progress_Impl {
    // Shell may wait on a collision dialog, a pause or earlier items long
    // after initial validation. Recheck the top-level object after any pause.
    fn check_item(&self, kind: Kind, source: Option<&IShellItem>) -> WinResult<()> {
        self.report.checkpoint()?;
        let (Some(entry), Some(progress)) = (&self.entry, &self.report.control) else {
            return Ok(());
        };
        if !entry.belongs(kind, source) {
            return Ok(());
        }
        let result = progress.validate_destination().and_then(|()| {
            entry.source().map_or(Ok(()), |path| progress.validate_path(path))
        });
        if let Err(reason) = result {
            let _ = self.report.identity_error.set(reason);
            return Err(Error::from_hresult(E_ABORT));
        }
        Ok(())
    }
}

#[allow(non_snake_case)]
impl IFileOperationProgressSink_Impl for Progress_Impl {
    fn PreDeleteItem(&self, flags: u32, source: Ref<IShellItem>) -> WinResult<()> {
        if self.recycling && flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 {
            self.report.blocked.store(true, Ordering::Relaxed);
            return Err(Error::from_hresult(E_ABORT));
        }
        self.check_item(Kind::Recycle, source.as_ref())
    }

    fn StartOperations(&self) -> WinResult<()> {
        self.report.checkpoint()
    }
    fn FinishOperations(&self, hr: HRESULT) -> WinResult<()> {
        self.report.record(hr)
    }
    fn PreRenameItem(&self, flags: u32, source: Ref<IShellItem>, name: &PCWSTR) -> WinResult<()> {
        self.check_item(Kind::Rename, source.as_ref())?;
        if let Some(entry) = &self.entry {
            entry.pre(Kind::Rename, flags, source.as_ref(), name);
        }
        Ok(())
    }
    fn PostRenameItem(
        &self,
        flags: u32,
        source: Ref<IShellItem>,
        _: &PCWSTR,
        hr: HRESULT,
        created: Ref<IShellItem>,
    ) -> WinResult<()> {
        if let Some(entry) = &self.entry {
            entry.post(Kind::Rename, flags, source.as_ref(), hr, created.as_ref());
        }
        self.report.record(hr)
    }
    fn PreMoveItem(
        &self,
        flags: u32,
        source: Ref<IShellItem>,
        _: Ref<IShellItem>,
        name: &PCWSTR,
    ) -> WinResult<()> {
        self.check_item(Kind::Move, source.as_ref())?;
        if let Some(entry) = &self.entry {
            entry.pre(Kind::Move, flags, source.as_ref(), name);
        }
        Ok(())
    }
    fn PostMoveItem(
        &self,
        flags: u32,
        source: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        hr: HRESULT,
        created: Ref<IShellItem>,
    ) -> WinResult<()> {
        if let Some(entry) = &self.entry {
            entry.post(Kind::Move, flags, source.as_ref(), hr, created.as_ref());
        }
        self.report.record(hr)
    }
    fn PreCopyItem(
        &self,
        flags: u32,
        source: Ref<IShellItem>,
        _: Ref<IShellItem>,
        name: &PCWSTR,
    ) -> WinResult<()> {
        self.check_item(Kind::Copy, source.as_ref())?;
        if let Some(entry) = &self.entry {
            entry.pre(Kind::Copy, flags, source.as_ref(), name);
        }
        Ok(())
    }
    fn PostCopyItem(
        &self,
        flags: u32,
        source: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        hr: HRESULT,
        created: Ref<IShellItem>,
    ) -> WinResult<()> {
        if let Some(entry) = &self.entry {
            entry.post(Kind::Copy, flags, source.as_ref(), hr, created.as_ref());
        }
        self.report.record(hr)
    }
    fn PostDeleteItem(
        &self,
        flags: u32,
        source: Ref<IShellItem>,
        hr: HRESULT,
        created: Ref<IShellItem>,
    ) -> WinResult<()> {
        if let Some(entry) = &self.entry {
            entry.post(Kind::Recycle, flags, source.as_ref(), hr, created.as_ref());
        }
        self.report.record(hr)
    }
    fn PreNewItem(&self, flags: u32, _: Ref<IShellItem>, name: &PCWSTR) -> WinResult<()> {
        self.check_item(Kind::NewFolder, None)?;
        if let Some(entry) = &self.entry {
            entry.pre(Kind::NewFolder, flags, None, name);
        }
        Ok(())
    }
    fn PostNewItem(
        &self,
        flags: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        hr: HRESULT,
        created: Ref<IShellItem>,
    ) -> WinResult<()> {
        if let Some(entry) = &self.entry {
            entry.post(Kind::NewFolder, flags, None, hr, created.as_ref());
        }
        self.report.record(hr)
    }
    fn UpdateProgress(&self, total: u32, completed: u32) -> WinResult<()> {
        if self.entry.is_none() {
            if let Some(control) = &self.report.control {
                control.report(total, completed);
            }
            if total == 0 || completed < total {
                self.report.checkpoint()?;
            }
        }
        Ok(())
    }
    fn ResetTimer(&self) -> WinResult<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> WinResult<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> WinResult<()> {
        Ok(())
    }
}

pub fn open(path: &Path) -> Result<(), String> {
    let name = wide_path(path)?;
    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR::null(),
            PCWSTR(name.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (result.0 as isize) > 32 {
        Ok(())
    } else {
        Err(crate::tf!("無法開啟 {}（Shell 錯誤 {}）", "{} を開けません（シェル エラー {}）。", "Cannot open {} (shell error {}).",
            path.display(),
            result.0 as isize
        ))
    }
}

pub fn properties(path: &Path) -> Result<(), String> {
    let name = wide_path(path)?;
    if unsafe { SHObjectProperties(None, SHOP_FILEPATH, PCWSTR(name.as_ptr()), PCWSTR::null()) }
        .as_bool()
    {
        Ok(())
    } else {
        Err(crate::tf!("無法顯示 {} 的內容", "{} のプロパティを表示できません。", "Cannot display properties for {}.", path.display()))
    }
}

// Always give EmptyClipboard a real owner. A message-only window handles
// background calls where the current thread has no active application window.
struct Clipboard {
    temporary: Option<HWND>,
}

impl Clipboard {
    fn acquire(writing: bool) -> Result<Self, String> {
        let active = unsafe { GetActiveWindow() };
        let temporary = if writing && active.is_invalid() {
            Some(
                unsafe {
                    CreateWindowExW(
                        WINDOW_EX_STYLE::default(),
                        w!("STATIC"),
                        PCWSTR::null(),
                        WINDOW_STYLE::default(),
                        0,
                        0,
                        0,
                        0,
                        Some(HWND_MESSAGE),
                        None,
                        None,
                        None,
                    )
                }
                .map_err(|e| crate::tf!("無法建立剪貼簿視窗：{e}", "クリップボードのウィンドウを作成できません。{e}", "Cannot create the clipboard window. {e}"))?,
            )
        } else {
            None
        };
        let owner = if writing {
            Some(temporary.unwrap_or(active))
        } else {
            None
        };
        if let Err(e) = unsafe { OpenClipboard(owner) } {
            if let Some(hwnd) = temporary {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            }
            return Err(crate::tf!("無法開啟剪貼簿，可能正由其他程式使用：{e}", "クリップボードを開けません。別のアプリが使用中の可能性があります。{e}", "Cannot open the clipboard. It may be in use. {e}"));
        }
        Ok(Self { temporary })
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
            if let Some(hwnd) = self.temporary {
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

struct ClipboardBlock(HGLOBAL);

impl ClipboardBlock {
    fn create(size: usize, write: impl FnOnce(*mut u8)) -> Result<Self, String> {
        unsafe {
            let block =
                Self(GlobalAlloc(GHND, size).map_err(|e| crate::tf!("無法配置剪貼簿記憶體：{e}", "クリップボードのメモリを確保できません。{e}", "Cannot allocate clipboard memory. {e}"))?);
            let p = GlobalLock(block.0);
            if p.is_null() {
                return Err(crate::tr!("無法寫入剪貼簿記憶體", "クリップボードのメモリに書き込めません。", "Cannot write to clipboard memory.").into());
            }
            write(p.cast());
            let _ = GlobalUnlock(block.0);
            Ok(block)
        }
    }

    fn publish(self, format: u32) -> Result<(), String> {
        unsafe { SetClipboardData(format, Some(HANDLE(self.0.0))) }
            .map_err(|e| crate::tf!("無法設定剪貼簿資料：{e}", "クリップボードにデータを設定できません。{e}", "Cannot set clipboard data. {e}"))?;
        // On success the clipboard owns the allocation, even after we close it.
        mem::forget(self);
        Ok(())
    }
}

impl Drop for ClipboardBlock {
    fn drop(&mut self) {
        unsafe {
            let _ = GlobalFree(Some(self.0));
        }
    }
}

fn effect_format() -> Result<u32, String> {
    let id = unsafe { RegisterClipboardFormatW(CFSTR_PREFERREDDROPEFFECT) };
    if id == 0 {
        Err(crate::tr!("無法註冊剪貼簿的檔案傳送格式", "クリップボードにファイル転送形式を登録できません。", "Cannot register the clipboard file transfer format.").into())
    } else {
        Ok(id)
    }
}

// Both the clipboard and an OLE drag use a Unicode CF_HDROP file list.
// Constructing it does not open or modify the system clipboard.
fn file_drop_block<'a>(paths: impl Iterator<Item = &'a Path>) -> Result<ClipboardBlock, String> {
    let mut names = Vec::<u16>::new();
    for path in paths {
        names.extend(wide_path(path)?);
    }
    if names.is_empty() {
        return Err(crate::tr!("請先選取檔案或資料夾", "ファイルまたはフォルダーを選択してください。", "Select files or folders first.").into());
    }
    names.push(0); // CF_HDROP uses a double-NUL-terminated UTF-16 list.
    let offset = size_of::<DROPFILES>();
    let bytes = mem::size_of_val(names.as_slice());
    ClipboardBlock::create(offset + bytes, |data| unsafe {
        data.cast::<DROPFILES>().write_unaligned(DROPFILES {
            pFiles: offset as u32,
            fWide: BOOL(1),
            ..Default::default()
        });
        ptr::copy_nonoverlapping(names.as_ptr().cast::<u8>(), data.add(offset), bytes);
    })
}

pub fn put_files(paths: &[PathBuf], cut: bool) -> Result<(), String> {
    let files = file_drop_block(paths.iter().map(PathBuf::as_path))?;
    let effect_id = effect_format()?;
    let effect = if cut {
        DROPEFFECT_MOVE.0
    } else {
        DROPEFFECT_COPY.0
    };
    let preferred = ClipboardBlock::create(size_of::<u32>(), |data| unsafe {
        data.cast::<u32>().write_unaligned(effect);
    })?;

    let _clipboard = Clipboard::acquire(true)?;
    unsafe { EmptyClipboard() }.map_err(|e| crate::tf!("無法更新剪貼簿：{e}", "クリップボードを更新できません。{e}", "Cannot update the clipboard. {e}"))?;
    files.publish(u32::from(CF_HDROP.0))?;
    if let Err(e) = preferred.publish(effect_id) {
        // Do not leave an ambiguous cut operation on the clipboard.
        unsafe {
            let _ = EmptyClipboard();
        }
        return Err(e);
    }
    Ok(())
}

fn preferred_move(format: u32) -> bool {
    // No preferred effect, or an ambiguous set of effects, means copy.
    unsafe {
        let Ok(handle) = GetClipboardData(format) else {
            return false;
        };
        let global = HGLOBAL(handle.0);
        if GlobalSize(global) < size_of::<u32>() {
            return false;
        }
        let p = GlobalLock(global);
        if p.is_null() {
            return false;
        }
        let effect = p.cast::<u32>().read_unaligned();
        let _ = GlobalUnlock(global);
        effect == DROPEFFECT_MOVE.0
    }
}

pub fn get_files() -> Result<(Vec<PathBuf>, bool), String> {
    let format = effect_format()?;
    let _clipboard = Clipboard::acquire(false)?;
    // CF_HDROP belongs to the clipboard. Never call DragFinish on this handle.
    let raw = unsafe { GetClipboardData(u32::from(CF_HDROP.0)) }
        .map_err(|_| crate::tr!("剪貼簿中沒有可貼上的檔案或資料夾", "クリップボードに貼り付け可能なファイルやフォルダーがありません。", "No files or folders to paste from the clipboard.").to_string())?;
    let hdrop = HDROP(raw.0);
    let count = unsafe { DragQueryFileW(hdrop, u32::MAX, None) };
    if count == 0 {
        return Err(crate::tr!("剪貼簿中沒有可貼上的檔案或資料夾", "クリップボードに貼り付け可能なファイルやフォルダーがありません。", "No files or folders to paste from the clipboard.").into());
    }
    let mut paths = Vec::new();
    for i in 0..count {
        let len = unsafe { DragQueryFileW(hdrop, i, None) };
        if len == 0 || len > 32767 {
            return Err(crate::tr!("剪貼簿中的檔案路徑無效或過長", "クリップボードのパスが無効か、長すぎます。", "Clipboard path is invalid or too long.").into());
        }
        let mut buffer = vec![0u16; len as usize + 1];
        let copied = unsafe { DragQueryFileW(hdrop, i, Some(&mut buffer)) };
        if copied != len {
            return Err(crate::tr!("無法完整讀取剪貼簿中的檔案路徑", "クリップボードから完全なパスを取得できません。", "Cannot read the full path from the clipboard.").into());
        }
        buffer.truncate(copied as usize);
        let path = PathBuf::from(OsString::from_wide(&buffer));
        if !path.is_absolute() {
            return Err(crate::tr!("剪貼簿中的檔案路徑不完整", "クリップボードのパスが不完全です。", "The clipboard path is incomplete.").into());
        }
        paths.push(path);
    }
    Ok((paths, preferred_move(format)))
}
