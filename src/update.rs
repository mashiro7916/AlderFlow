//! User-approved, in-place updates of the running Windows x64 core.
//! The launcher, profile markers, uninstaller and user data stay in place.
pub(crate) mod github;

use github::Release;
use sha2::{Digest, Sha256};
use std::{
    env, ffi::OsStr, fs::{self, File, OpenOptions},
    io::Read, os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf}, process::{self, Command}, thread, time::Duration,
};
use tempfile::{Builder, TempDir};
use windows::Win32::{
    Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, WAIT_OBJECT_0},
    Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT,
    System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
};

const PREFIX: &str = ".alderflow-update-";
const HELPER: &str = "AlderFlow.Update.exe";
const NEXT: &str = "AlderFlow.new";
const CLEANUP: &str = "ALDERFLOW_UPDATE_FINISHED";
const SWITCH: &str = "--apply-alderflow-update";

pub(crate) struct Staged {
    dir: TempDir,
    digest: String,
}

fn file_name_ok(path: &Path) -> bool {
    path.file_name().is_some_and(|s| s.eq_ignore_ascii_case("AlderFlow.exe"))
}

fn stage_name(name: &str) -> bool {
    name.strip_prefix(PREFIX).is_some_and(|suffix| {
        suffix.len() == 20 && suffix.bytes().all(|b| b.is_ascii_alphanumeric())
    })
}

fn plain(path: &Path, directory: bool) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| {
        m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
            && if directory { m.is_dir() } else { m.is_file() }
    })
}

pub(crate) fn prepare(release: &Release, progress: impl Fn(u64) -> bool) -> Result<Staged, String> {
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    if !file_name_ok(&exe) || !plain(&exe, false) {
        return Err("無法辨識主程式。請使用原始名稱 AlderFlow.exe 再更新。".into());
    }
    let parent = exe.parent().ok_or("找不到程式位置。")?;
    let dir = Builder::new().prefix(PREFIX).rand_bytes(20).tempdir_in(parent)
        .map_err(|e| format!("無法在程式目錄暫存更新，請確認寫入權限和可用空間。{e}"))?;
    let mut out = File::create_new(dir.path().join(NEXT)).map_err(|e| e.to_string())?;
    github::download(release, &mut out, &progress)?;
    out.sync_all().map_err(|e| format!("無法儲存更新檔。{e}"))?;
    drop(out);
    if !progress(release.size) {
        return Err("已取消下載。".into());
    }
    // A copy of the running, trusted version can wait for the image lock to
    // be released and can also restore the old core if launching fails.
    fs::copy(&exe, dir.path().join(HELPER))
        .map_err(|e| format!("無法準備更新程式。{e}"))?;
    Ok(Staged { dir, digest: release.digest.clone() })
}

impl Staged {
    pub(crate) fn launch(self) -> Result<(), String> {
        let helper = self.dir.path().join(HELPER);
        Command::new(&helper)
            .current_dir(self.dir.path())
            .arg(SWITCH)
            .arg(process::id().to_string())
            .arg(self.digest)
            .spawn()
            .map_err(|e| format!("無法啟動更新程式，已保留目前版本。{e}"))?;
        let _ = self.dir.keep();
        Ok(())
    }
}

fn wait_for_exit(pid: u32) -> Result<(), String> {
    let handle = match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) } {
        Ok(handle) => handle,
        Err(e) if e.code() == ERROR_INVALID_PARAMETER.to_hresult() => return Ok(()),
        Err(e) => return Err(format!("無法等候程式結束。{e}")),
    };
    let status = unsafe { WaitForSingleObject(handle, 60_000) };
    let _ = unsafe { CloseHandle(handle) };
    if status != WAIT_OBJECT_0 {
        return Err("AlderFlow 尚未結束，未替換主程式。".into());
    }
    Ok(())
}

fn locked_digest(path: &Path) -> Result<(File, String), String> {
    // Deny writers until the verified image has been moved into place.
    let mut file = OpenOptions::new().read(true).share_mode(1 | 4)
        .open(path).map_err(|e| format!("無法讀取更新所需檔案。{e}"))?;
    let mut sha = Sha256::new();
    let mut block = [0u8; 65536];
    loop {
        let n = file.read(&mut block).map_err(|e| e.to_string())?;
        if n == 0 { break; }
        sha.update(&block[..n]);
    }
    let digest = sha.finalize().iter().map(|b| format!("{b:02x}")).collect();
    Ok((file, digest))
}

fn apply(pid: u32, expected: &str) -> Result<(), String> {
    let helper = env::current_exe().map_err(|e| e.to_string())?;
    let dir = helper.parent().ok_or("無法辨識更新目錄。")?;
    let name = dir.file_name().and_then(OsStr::to_str).filter(|s| stage_name(s))
        .ok_or("更新目錄名稱不符。")?;
    let root = dir.parent().ok_or("找不到原本的程式目錄。")?;
    let target = root.join("AlderFlow.exe");
    let next = dir.join(NEXT);
    if helper.file_name() != Some(OsStr::new(HELPER)) || !plain(dir, true)
        || !plain(&target, false) || !plain(&next, false) || !plain(&helper, false)
    {
        return Err("程式位置已變更，已停止更新。".into());
    }
    // Only this running build's own copy may replace its sibling core.
    let (_, previous) = locked_digest(&helper)?;
    let (old, installed) = locked_digest(&target)?;
    if previous != installed {
        return Err("主程式已變更，請重新開啟並檢查版本。".into());
    }
    let (_image, digest) = locked_digest(&next)?;
    if digest != expected {
        return Err("更新檔內容不符，已停止更新。".into());
    }
    wait_for_exit(pid)?;
    drop(old);
    // Same-volume replacement keeps the old target intact if the rename fails.
    let replace = fs::rename(&next, &target);
    let restart = || Command::new(&target).current_dir(root).env(CLEANUP, name).spawn();
    if let Err(e) = replace {
        let _ = restart();
        return Err(format!("無法替換主程式，已保留原版本。{e}"));
    }
    if let Err(e) = restart() {
        fs::copy(&helper, &next).and_then(|_| fs::rename(&next, &target))
            .map_err(|rollback| format!("新版啟動失敗，無法還原。舊版保留於 {}。{rollback}", helper.display()))?;
        let _ = restart();
        return Err(format!("新版啟動失敗，已還原原版本。{e}"));
    }
    Ok(())
}

fn finish(name: String) {
    let Ok(exe) = env::current_exe() else { return };
    let Some(parent) = exe.parent() else { return };
    if !file_name_ok(&exe) || !stage_name(&name) { return; }
    let dir = parent.join(name);
    if !plain(&dir, true) { return; }
    if crate::storage::installed() {
        crate::integration::reg::record_version(&exe);
    }
    thread::spawn(move || remove_stage(dir));
}

fn remove_stage(dir: PathBuf) {
    // Never walk or recursively delete a directory supplied by another process.
    for _ in 0..80 {
        if !plain(&dir, true) { return; }
        let helper = dir.join(HELPER);
        if !plain(&helper, false) || fs::remove_file(&helper).is_ok() {
            let next = dir.join(NEXT);
            if plain(&next, false) {
                let _ = fs::remove_file(next);
            }
            let _ = fs::remove_dir(&dir);
            return;
        }
        thread::sleep(Duration::from_millis(100));
    }
}

/// Called before profile detection or single-instance routing. The helper must
/// never acquire the old process's tray icon, integration settings or mutex.
pub(crate) fn handle_startup() -> bool {
    let mut args = env::args_os().skip(1);
    if args.next().as_deref() == Some(OsStr::new(SWITCH)) {
        let Some(pid) = args.next().and_then(|v| v.to_str()?.parse::<u32>().ok()) else { return true };
        let Some(digest) = args.next().and_then(|v| v.into_string().ok()) else { return true };
        if let Err(e) = apply(pid, &digest) {
            crate::integration::alert(&e);
        }
        return true;
    }
    if let Ok(name) = env::var(CLEANUP) {
        finish(name);
    }
    false
}
