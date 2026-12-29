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
        Err(format!(
            "{api} 失敗：{}",
            io::Error::from_raw_os_error(code.0 as i32)
        ))
    }
}

fn snapshot(paths: &[PathBuf]) -> Result<Vec<RM_PROCESS_INFO>, String> {
    if paths.is_empty() {
        return Err("請先選取要查詢的檔案".into());
    }
    let mut names = Vec::with_capacity(paths.len());
    for path in paths {
        let mut units: Vec<u16> = path.as_os_str().encode_wide().collect();
        if !path.is_absolute() || units.contains(&0) {
            return Err(format!("檔案路徑無效：{}", path.display()));
        }
        if path.is_dir() {
            return Err(format!(
                "Windows 占用查詢只支援檔案，無法直接查詢資料夾：{}",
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
                return Err("RmGetList 未提供有效的占用清單長度".into());
            }
            entries
                .try_reserve_exact(len - entries.len())
                .map_err(|e| format!("無法配置占用清單：{e}"))?;
            entries.resize(len, RM_PROCESS_INFO::default());
            continue;
        }
        rm_result("RmGetList", status)?;
        if count as usize > entries.len() {
            return Err("RmGetList 傳回的占用清單不完整".into());
        }
        entries.truncate(count as usize);
        return Ok(entries);
    }
    Err("檔案占用狀態持續變動，請重新查詢".into())
}

fn policy(info: &RM_PROCESS_INFO) -> Option<String> {
    let id = info.Process;
    let kind = info.ApplicationType;
    let reason = if id.dwProcessId == std::process::id() {
        "無法從 AlderFlow 終止自身"
    } else if id.dwProcessId <= 4 || kind == RmCritical {
        "系統或關鍵程序，禁止終止"
    } else if kind == RmService || info.strServiceShortName[0] != 0 {
        "Windows 服務，禁止終止"
    } else if kind == RmExplorer {
        "Windows 檔案總管，禁止終止"
    } else if info.TSSessionId == 0 || info.TSSessionId == u32::MAX {
        "系統工作階段或無法識別工作階段，禁止終止"
    } else if ![RmMainWindow, RmOtherWindow, RmConsole, RmUnknownApp].contains(&kind) {
        "無法確認程序類型，禁止終止"
    } else if id.ProcessStartTime == FILETIME::default() {
        "無法確認程序啟動時間，禁止終止"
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
    .map_err(|e| format!("QueryFullProcessImageNameW 無法讀取程式路徑：{e}"))?;
    let path = PathBuf::from(OsString::from_wide(&buffer[..len as usize]));
    if !path.is_absolute() {
        return Err("無法確認程式的完整路徑".into());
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
        .map_err(|e| format!("GetProcessTimes 無法確認程序身分：{e}"))?;
    if created != expected.ProcessStartTime || exited != FILETIME::default() {
        return Err("原程序已結束或 PID 已被重用，請重新查詢".into());
    }
    Ok(())
}

fn logon_id(process: HANDLE) -> Result<LUID, String> {
    let mut raw = HANDLE::default();
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut raw) }
        .map_err(|e| format!("OpenProcessToken 無法確認登入身分：{e}"))?;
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
    .map_err(|e| format!("GetTokenInformation 無法確認登入身分：{e}"))?;
    if len as usize != size_of::<TOKEN_STATISTICS>() {
        return Err("Windows 傳回的登入資訊不完整".into());
    }
    Ok(stats.AuthenticationId)
}

fn check_safety(process: HANDLE, path: &Path) -> Result<(), String> {
    let mut critical = BOOL::default();
    unsafe { IsProcessCritical(process, &mut critical) }
        .map_err(|e| format!("IsProcessCritical 無法確認程序安全性：{e}"))?;
    if critical.as_bool() {
        return Err("Windows 關鍵程序，禁止終止".into());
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
    .map_err(|e| format!("GetProcessInformation 無法確認程序保護等級：{e}"))?;
    if protection.ProtectionLevel != PROTECTION_LEVEL_NONE {
        return Err("Windows 受保護程序，禁止終止".into());
    }
    if logon_id(process)? != logon_id(unsafe { GetCurrentProcess() })? {
        return Err("程序不屬於本次登入，禁止終止".into());
    }
    let mut root = vec![0u16; 32768];
    let len = unsafe { GetSystemWindowsDirectoryW(Some(&mut root)) } as usize;
    if len == 0 {
        return Err(format!(
            "GetSystemWindowsDirectoryW 失敗：{}",
            io::Error::last_os_error()
        ));
    }
    if len >= root.len() {
        return Err("無法確認 Windows 系統目錄".into());
    }
    let windows = OsString::from_wide(&root[..len]);
    if path
        .ancestors()
        .any(|p| p.as_os_str().eq_ignore_ascii_case(&windows))
    {
        return Err("Windows 系統目錄內的程序，禁止終止".into());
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
                .map_err(|e| format!("OpenProcess 無法查詢 PID {pid}：{e}"))?,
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
                Some(reason) => format!("{reason}（{error}）"),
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
        return Err("禁止終止此程序".into());
    }
    if owner.resources.as_ref() != paths {
        return Err("所選檔案已變更，請重新查詢占用狀態".into());
    }

    // Keep this exact process object open across the fresh RM lookup and termination.
    let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE;
    let handle = Handle(
        unsafe { OpenProcess(access, false, owner.pid) }
            .map_err(|e| format!("OpenProcess 無法取得終止 PID {} 的權限：{e}", owner.pid))?,
    );
    check_identity(handle.0, &owner.identity)?;
    let image = image_path(handle.0)?;
    if owner.path.as_deref() != Some(image.as_path()) {
        return Err("程序路徑已變更，請重新查詢".into());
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
        return Err("此程序已不再占用所選檔案，未執行終止".into());
    }
    check_safety(handle.0, &image)?;
    unsafe { TerminateProcess(handle.0, 1) }
        .map_err(|e| format!("TerminateProcess 無法終止 PID {}：{e}", owner.pid))?;

    // TerminateProcess initiates shutdown asynchronously. Wait on the same handle.
    match unsafe { WaitForSingleObject(handle.0, 5000) } {
        WAIT_OBJECT_0 => Ok(()),
        WAIT_TIMEOUT => Err("已送出終止要求，程序在 5 秒內尚未結束".into()),
        WAIT_FAILED => Err(format!(
            "已送出終止要求，但 WaitForSingleObject 失敗：{}",
            io::Error::last_os_error()
        )),
        status => Err(format!(
            "已送出終止要求，等待程序結束時收到未預期的狀態 {}",
            status.0
        )),
    }
}
