//! File owners reported by Windows Restart Manager. No shutdown of whole sessions.

use std::{
    collections::BTreeMap,
    ffi::OsString,
    io,
    mem::size_of,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    sync::Arc,
};
use windows::{
    Win32::{
        Foundation::{
            CloseHandle, ERROR_MORE_DATA, ERROR_SUCCESS, FILETIME, HANDLE, LUID, WAIT_FAILED,
            WAIT_OBJECT_0, WAIT_TIMEOUT, WIN32_ERROR,
        },
        Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_STATISTICS, TokenStatistics},
        System::{
            RestartManager::{
                CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RM_UNIQUE_PROCESS, RmConsole, RmCritical,
                RmEndSession, RmExplorer, RmGetList, RmMainWindow, RmOtherWindow,
                RmRegisterResources, RmService, RmStartSession, RmUnknownApp,
            },
            SystemInformation::GetSystemWindowsDirectoryW,
            Threading::{
                GetCurrentProcess, GetProcessInformation, GetProcessTimes, IsProcessCritical,
                OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
                PROCESS_PROTECTION_LEVEL_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
                PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, PROTECTION_LEVEL_NONE,
                ProcessProtectionLevelInfo, QueryFullProcessImageNameW, TerminateProcess,
                WaitForSingleObject,
            },
        },
    },
    core::{BOOL, PCWSTR, PWSTR},
};

#[derive(Clone, Debug)]
pub struct Owner {
    pub pid: u32,
    pub name: String,
    pub path: Option<PathBuf>,
    pub blocked: Option<String>,
    identity: RM_UNIQUE_PROCESS,
    resources: Arc<[PathBuf]>,
}

struct Session(u32);

impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            let _ = RmEndSession(self.0);
        }
    }
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn rm_result(api: &str, code: WIN32_ERROR) -> Result<(), String> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(crate::tf!(
            "{api} 失敗：{}",
            "{api} が失敗しました。{}",
            "{api} failed. {}",
            io::Error::from_raw_os_error(code.0 as i32)
        ))
    }
}

fn snapshot(paths: &[PathBuf]) -> Result<Vec<RM_PROCESS_INFO>, String> {
    if paths.is_empty() {
        return Err(crate::tr!("請先選取要查詢的檔案", "確認するファイルを選択してください", "Select files to check first").into());
    }
    let mut names = Vec::with_capacity(paths.len());
    for path in paths {
        let mut units: Vec<u16> = path.as_os_str().encode_wide().collect();
        if !path.is_absolute() || units.contains(&0) {
            return Err(crate::tf!("檔案路徑無效：{}", "ファイルのパスが無効です。{}", "Invalid file path. {}", path.display()));
        }
        if path.is_dir() {
            return Err(crate::tf!(
                "Windows 占用查詢只支援檔案，無法直接查詢資料夾：{}",
                "Windows ではフォルダーの使用状況を直接確認できません。ファイルを選択してください。{}",
                "Windows checks file locks on individual files only. Select files inside the folder. {}",
                path.display()
            ));
        }
        units.push(0);
        names.push(units);
    }
    let filenames: Vec<_> = names.iter().map(|v| PCWSTR(v.as_ptr())).collect();
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    let mut id = 0;
    rm_result("RmStartSession", unsafe {
        RmStartSession(&mut id, None, PWSTR(key.as_mut_ptr()))
    })?;
    let session = Session(id);
    rm_result("RmRegisterResources", unsafe {
        RmRegisterResources(session.0, Some(&filenames), None, None)
    })?;

    // The number of owners can change between the size request and the data call.
    let mut entries: Vec<RM_PROCESS_INFO> = Vec::new();
    for _ in 0..8 {
        let mut needed = 0;
        let mut count = entries.len() as u32;
        let mut reasons = 0;
        let buffer = if entries.is_empty() {
            None
        } else {
            Some(entries.as_mut_ptr())
        };
        let status = unsafe { RmGetList(session.0, &mut needed, &mut count, buffer, &mut reasons) };
        if status == ERROR_MORE_DATA {
            let len = needed as usize;
            if len <= entries.len() {
                return Err(crate::tr!(
                    "RmGetList 未提供有效的占用清單長度",
                    "RmGetList から有効なプロセス一覧の長さを取得できません",
                    "RmGetList returned an invalid process list length"
                ).into());
            }
            entries
                .try_reserve_exact(len - entries.len())
                .map_err(|e| crate::tf!(
                    "無法配置占用清單：{e}",
                    "プロセス一覧のメモリを確保できません。{e}",
                    "Couldn’t allocate the process list. {e}"
                ))?;
            entries.resize(len, RM_PROCESS_INFO::default());
            continue;
        }
        rm_result("RmGetList", status)?;
        if count as usize > entries.len() {
            return Err(crate::tr!(
                "RmGetList 傳回的占用清單不完整",
                "RmGetList が返したプロセス一覧が不完全です",
                "RmGetList returned an incomplete process list"
            ).into());
        }
        entries.truncate(count as usize);
        return Ok(entries);
    }
    Err(crate::tr!(
        "檔案占用狀態持續變動，請重新查詢",
        "ファイルの使用状況が変化しています。もう一度確認してください",
        "File locks keep changing. Check again."
    ).into())
}

fn policy(info: &RM_PROCESS_INFO) -> Option<String> {
    let id = info.Process;
    let kind = info.ApplicationType;
    let reason = if id.dwProcessId == std::process::id() {
        crate::tr!("無法從 AlderFlow 終止自身", "AlderFlow から自身を終了することはできません", "AlderFlow can’t end its own process")
    } else if id.dwProcessId <= 4 || kind == RmCritical {
        crate::tr!("系統或關鍵程序，禁止終止", "システムまたは重要なプロセスは終了できません", "System and critical processes can’t be ended")
    } else if kind == RmService || info.strServiceShortName[0] != 0 {
        crate::tr!("Windows 服務，禁止終止", "Windows サービスは終了できません", "Windows services can’t be ended")
    } else if kind == RmExplorer {
        crate::tr!("Windows 檔案總管，禁止終止", "エクスプローラーは終了できません", "File Explorer can’t be ended")
    } else if info.TSSessionId == 0 || info.TSSessionId == u32::MAX {
        crate::tr!(
            "系統工作階段或無法識別工作階段，禁止終止",
            "システムまたは不明なセッションのプロセスは終了できません",
            "Can’t end a process in a system or unknown session"
        )
    } else if ![RmMainWindow, RmOtherWindow, RmConsole, RmUnknownApp].contains(&kind) {
        crate::tr!("無法確認程序類型，禁止終止", "種類を確認できないプロセスは終了できません", "Can’t end a process with an unknown type")
    } else if id.ProcessStartTime == FILETIME::default() {
        crate::tr!(
            "無法確認程序啟動時間，禁止終止",
            "開始時刻を確認できないプロセスは終了できません",
            "Can’t end a process with an unknown start time"
        )
    } else {
        return None;
    };
    Some(reason.to_owned())
}

fn image_path(process: HANDLE) -> Result<PathBuf, String> {
    let mut buffer = vec![0u16; 32768];
    let mut len = buffer.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut len,
        )
    }
    .map_err(|e| crate::tf!(
        "QueryFullProcessImageNameW 無法讀取程式路徑：{e}",
        "QueryFullProcessImageNameW でプログラムのパスを取得できません。{e}",
        "QueryFullProcessImageNameW couldn’t read the program path. {e}"
    ))?;
    let path = PathBuf::from(OsString::from_wide(&buffer[..len as usize]));
    if !path.is_absolute() {
        return Err(crate::tr!("無法確認程式的完整路徑", "プログラムのフルパスを確認できません", "Couldn’t determine the full program path").into());
    }
    Ok(path)
}

// Compare the actual kernel creation time with the value recorded by Restart Manager.
fn check_identity(process: HANDLE, expected: &RM_UNIQUE_PROCESS) -> Result<(), String> {
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe { GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) }
        .map_err(|e| crate::tf!(
            "GetProcessTimes 無法確認程序身分：{e}",
            "GetProcessTimes でプロセスを識別できません。{e}",
            "GetProcessTimes couldn’t identify the process. {e}"
        ))?;
    if created != expected.ProcessStartTime || exited != FILETIME::default() {
        return Err(crate::tr!(
            "原程序已結束或 PID 已被重用，請重新查詢",
            "元のプロセスが終了したか、PID が再利用されました。もう一度確認してください",
            "The original process ended or its PID was reused. Check again."
        ).into());
    }
    Ok(())
}

fn logon_id(process: HANDLE) -> Result<LUID, String> {
    let mut raw = HANDLE::default();
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut raw) }
        .map_err(|e| crate::tf!(
            "OpenProcessToken 無法確認登入身分：{e}",
            "OpenProcessToken でログオン情報を確認できません。{e}",
            "OpenProcessToken couldn’t identify the sign-in session. {e}"
        ))?;
    let token = Handle(raw);
    let mut stats = TOKEN_STATISTICS::default();
    let mut len = 0;
    unsafe {
        GetTokenInformation(
            token.0,
            TokenStatistics,
            Some((&raw mut stats).cast()),
            size_of::<TOKEN_STATISTICS>() as u32,
            &mut len,
        )
    }
    .map_err(|e| crate::tf!(
        "GetTokenInformation 無法確認登入身分：{e}",
        "GetTokenInformation でログオン情報を確認できません。{e}",
        "GetTokenInformation couldn’t identify the sign-in session. {e}"
    ))?;
    if len as usize != size_of::<TOKEN_STATISTICS>() {
        return Err(crate::tr!(
            "Windows 傳回的登入資訊不完整",
            "Windows が返したログオン情報が不完全です",
            "Windows returned incomplete sign-in information"
        ).into());
    }
    Ok(stats.AuthenticationId)
}

fn check_safety(process: HANDLE, path: &Path) -> Result<(), String> {
    let mut critical = BOOL::default();
    unsafe { IsProcessCritical(process, &mut critical) }
        .map_err(|e| crate::tf!(
            "IsProcessCritical 無法確認程序安全性：{e}",
            "IsProcessCritical でプロセスの安全性を確認できません。{e}",
            "IsProcessCritical couldn’t check whether the process is critical. {e}"
        ))?;
    if critical.as_bool() {
        return Err(crate::tr!(
            "Windows 關鍵程序，禁止終止",
            "Windows の重要なプロセスは終了できません",
            "Critical Windows processes can’t be ended"
        ).into());
    }
    let mut protection = PROCESS_PROTECTION_LEVEL_INFORMATION::default();
    unsafe {
        GetProcessInformation(
            process,
            ProcessProtectionLevelInfo,
            (&raw mut protection).cast(),
            size_of::<PROCESS_PROTECTION_LEVEL_INFORMATION>() as u32,
        )
    }
    .map_err(|e| crate::tf!(
        "GetProcessInformation 無法確認程序保護等級：{e}",
        "GetProcessInformation でプロセスの保護レベルを確認できません。{e}",
        "GetProcessInformation couldn’t determine the process protection level. {e}"
    ))?;
    if protection.ProtectionLevel != PROTECTION_LEVEL_NONE {
        return Err(crate::tr!(
            "Windows 受保護程序，禁止終止",
            "Windows の保護されたプロセスは終了できません",
            "Protected Windows processes can’t be ended"
        ).into());
    }
    if logon_id(process)? != logon_id(unsafe { GetCurrentProcess() })? {
        return Err(crate::tr!(
            "程序不屬於本次登入，禁止終止",
            "現在のログオンセッションに属していないプロセスは終了できません",
            "Can’t end a process from another sign-in session"
        ).into());
    }
    let mut root = vec![0u16; 32768];
    let len = unsafe { GetSystemWindowsDirectoryW(Some(&mut root)) } as usize;
    if len == 0 {
        return Err(crate::tf!(
            "GetSystemWindowsDirectoryW 失敗：{}",
            "GetSystemWindowsDirectoryW が失敗しました。{}",
            "GetSystemWindowsDirectoryW failed. {}",
            io::Error::last_os_error()
        ));
    }
    if len >= root.len() {
        return Err(crate::tr!(
            "無法確認 Windows 系統目錄",
            "Windows システムディレクトリを確認できません",
            "Couldn’t identify the Windows system directory"
        ).into());
    }
    let windows = OsString::from_wide(&root[..len]);
    if path
        .ancestors()
        .any(|p| p.as_os_str().eq_ignore_ascii_case(&windows))
    {
        return Err(crate::tr!(
            "Windows 系統目錄內的程序，禁止終止",
            "Windows システムディレクトリ内のプロセスは終了できません",
            "Can’t end processes in the Windows system directory"
        ).into());
    }
    Ok(())
}

fn describe(info: &RM_PROCESS_INFO, resources: Arc<[PathBuf]>) -> Owner {
    let identity = info.Process;
    let pid = identity.dwProcessId;
    let len = info
        .strAppName
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(info.strAppName.len());
    let mut name = String::from_utf16_lossy(&info.strAppName[..len]);
    let mut path = None;
    let mut blocked = policy(info);
    // Read-only access during discovery. Inaccessible owners still appear in the UI.
    let mut inspect = || -> Result<PathBuf, String> {
        let handle = Handle(
            unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
                .map_err(|e| crate::tf!(
                    "OpenProcess 無法查詢 PID {pid}：{e}",
                    "OpenProcess で PID {pid} を確認できません。{e}",
                    "OpenProcess couldn’t query PID {pid}. {e}"
                ))?,
        );
        check_identity(handle.0, &identity)?;
        let path = image_path(handle.0)?;
        if blocked.is_none() {
            blocked = check_safety(handle.0, &path).err();
        }
        Ok(path)
    };
    match inspect() {
        Ok(image) => path = Some(image),
        Err(error) => {
            blocked = Some(match blocked {
                Some(reason) => crate::tf!("{reason}（{error}）", "{reason}（{error}）", "{reason} ({error})"),
                None => error,
            });
        }
    }
    if name.trim().is_empty() {
        name = path
            .as_deref()
            .and_then(Path::file_name)
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| format!("PID {pid}"));
    }
    Owner {
        pid,
        name,
        path,
        blocked,
        identity,
        resources,
    }
}

pub fn query(paths: &[PathBuf]) -> Result<Vec<Owner>, String> {
    let resources: Arc<[PathBuf]> = Arc::from(paths);
    let mut owners = BTreeMap::new();
    for info in snapshot(paths)? {
        let time = info.Process.ProcessStartTime;
        let key = (
            info.Process.dwProcessId,
            time.dwHighDateTime,
            time.dwLowDateTime,
        );
        let owner = owners
            .entry(key)
            .or_insert_with(|| describe(&info, resources.clone()));
        // Multiple services can share one host. A protected entry always wins.
        if owner.blocked.is_none() {
            owner.blocked = policy(&info);
        }
    }
    Ok(owners.into_values().collect())
}

/// Called for one explicitly confirmed owner. Never stop all owners of a resource.
pub fn terminate(owner: &Owner, paths: &[PathBuf]) -> Result<(), String> {
    if let Some(reason) = &owner.blocked {
        return Err(reason.clone());
    }
    if owner.pid != owner.identity.dwProcessId || owner.pid <= 4 || owner.pid == std::process::id()
    {
        return Err(crate::tr!("禁止終止此程序", "このプロセスは終了できません", "This process can’t be ended").into());
    }
    if owner.resources.as_ref() != paths {
        return Err(crate::tr!(
            "所選檔案已變更，請重新查詢占用狀態",
            "選択したファイルが変わりました。使用状況をもう一度確認してください",
            "The selected files changed. Check file locks again."
        ).into());
    }

    // Keep this exact process object open across the fresh RM lookup and termination.
    let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE;
    let handle = Handle(
        unsafe { OpenProcess(access, false, owner.pid) }
            .map_err(|e| crate::tf!(
                "OpenProcess 無法取得終止 PID {} 的權限：{e}",
                "OpenProcess で PID {} の終了権限を取得できません。{e}",
                "OpenProcess couldn’t obtain permission to end PID {}. {e}"
            , owner.pid))?,
    );
    check_identity(handle.0, &owner.identity)?;
    let image = image_path(handle.0)?;
    if owner.path.as_deref() != Some(image.as_path()) {
        return Err(crate::tr!(
            "程序路徑已變更，請重新查詢",
            "プロセスのパスが変わりました。もう一度確認してください",
            "The process path changed. Check again."
        ).into());
    }

    let mut found = false;
    for info in snapshot(paths)? {
        if info.Process == owner.identity {
            if let Some(reason) = policy(&info) {
                return Err(reason);
            }
            found = true;
        }
    }
    if !found {
        return Err(crate::tr!(
            "此程序已不再占用所選檔案，未執行終止",
            "選択したファイルを使用していないため、プロセスは終了しませんでした",
            "This process no longer uses the selected files, so it was left running"
        ).into());
    }
    check_safety(handle.0, &image)?;
    unsafe { TerminateProcess(handle.0, 1) }
        .map_err(|e| crate::tf!(
            "TerminateProcess 無法終止 PID {}：{e}",
            "TerminateProcess で PID {} を終了できません。{e}",
            "TerminateProcess couldn’t end PID {}. {e}"
        , owner.pid))?;

    // TerminateProcess initiates shutdown asynchronously. Wait on the same handle.
    match unsafe { WaitForSingleObject(handle.0, 5000) } {
        WAIT_OBJECT_0 => Ok(()),
        WAIT_TIMEOUT => Err(crate::tr!(
            "已送出終止要求，程序在 5 秒內尚未結束",
            "終了を要求しましたが、5 秒以内にプロセスが終了しませんでした",
            "The process was still running 5 seconds after the request to end it"
        ).into()),
        WAIT_FAILED => Err(crate::tf!(
            "已送出終止要求，但 WaitForSingleObject 失敗：{}",
            "終了を要求しましたが、WaitForSingleObject が失敗しました。{}",
            "The request to end the process was sent, but WaitForSingleObject failed. {}",
            io::Error::last_os_error()
        )),
        status => Err(crate::tf!(
            "已送出終止要求，等待程序結束時收到未預期的狀態 {}",
            "終了を要求しましたが、終了待機中に予期しない状態 {} を受け取りました",
            "The request to end the process was sent. Unexpected status {} while waiting for it to exit.",
            status.0
        )),
    }
}
