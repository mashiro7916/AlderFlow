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
const TRIAL: &str = "ALDERFLOW_UPDATE_TRIAL";
const PENDING: &str = "pending";
const READY: &str = "ready";
const SWITCH: &str = "--apply-alderflow-update";

pub(crate) struct Staged {
    dir: TempDir,
    digest: String,
    downgrade: bool,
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
        return Err(crate::tr!(
            "無法辨識主程式。請使用原始名稱 AlderFlow.exe 再更新。",
            "実行ファイルを認識できません。元の名前 AlderFlow.exe に戻してから更新してください。",
            "Couldn’t identify the app. Restore the original name AlderFlow.exe before updating."
        ).into());
    }
    let parent = exe.parent().ok_or(crate::tr!("找不到程式位置。", "アプリの場所が見つかりません。", "Couldn’t find the app’s location."))?;
    let dir = Builder::new().prefix(PREFIX).rand_bytes(20).tempdir_in(parent)
        .map_err(|e| crate::tf!(
            "無法在程式目錄暫存更新，請確認寫入權限和可用空間。{e}",
            "アプリのフォルダーに更新ファイルを一時保存できません。書き込み権限と空き容量を確認してください。{e}",
            "Couldn’t stage the update in the app folder. Check write permissions and free space. {e}"
        ))?;
    let mut out = File::create_new(dir.path().join(NEXT)).map_err(|e| e.to_string())?;
    github::download(release, &mut out, &progress)?;
    out.sync_all().map_err(|e| crate::tf!("無法儲存更新檔。{e}", "更新ファイルを保存できません。{e}", "Couldn’t save the update file. {e}"))?;
    drop(out);
    if !progress(release.size) {
        return Err(crate::tr!("已取消下載。", "ダウンロードを中止しました。", "Download canceled.").into());
    }
    // A copy of the running, trusted version can wait for the image lock to
    // be released and can also restore the old core if launching fails.
    fs::copy(&exe, dir.path().join(HELPER))
        .map_err(|e| crate::tf!("無法準備更新程式。{e}", "更新プログラムを準備できません。{e}", "Couldn’t prepare the updater. {e}"))?;
    Ok(Staged { dir, digest: release.digest.clone(), downgrade: release.is_downgrade })
}

impl Staged {
    pub(crate) fn launch(self) -> Result<(), String> {
        let helper = self.dir.path().join(HELPER);
        Command::new(&helper)
            .current_dir(self.dir.path())
            .env_remove(CLEANUP)
            .env_remove(TRIAL)
            .arg(SWITCH)
            .arg(process::id().to_string())
            .arg(self.digest)
            .arg(crate::language::Language::current().code())
            .arg(if self.downgrade { "downgrade" } else { "update" })
            .spawn()
            .map_err(|e| crate::tf!(
                "無法啟動更新程式，已保留目前版本。{e}",
                "更新プログラムを起動できません。現在のバージョンを保持しました。{e}",
                "Couldn’t start the updater. Your current version was kept. {e}"
            ))?;
        let _ = self.dir.keep();
        Ok(())
    }
}

fn wait_for_exit(pid: u32) -> Result<(), String> {
    let handle = match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) } {
        Ok(handle) => handle,
        Err(e) if e.code() == ERROR_INVALID_PARAMETER.to_hresult() => return Ok(()),
        Err(e) => return Err(crate::tf!(
            "無法等候程式結束。{e}",
            "アプリの終了を待機できません。{e}",
            "Couldn’t wait for the app to close. {e}"
        )),
    };
    let status = unsafe { WaitForSingleObject(handle, 60_000) };
    let _ = unsafe { CloseHandle(handle) };
    if status != WAIT_OBJECT_0 {
        return Err(crate::tr!(
            "AlderFlow 尚未結束，未替換主程式。",
            "AlderFlow がまだ実行中のため、実行ファイルを置き換えませんでした。",
            "AlderFlow is still running. The executable was left unchanged."
        ).into());
    }
    Ok(())
}

fn locked_digest(path: &Path) -> Result<(File, String), String> {
    // Deny writers until the verified image has been moved into place.
    let mut file = OpenOptions::new().read(true).share_mode(1 | 4)
        .open(path).map_err(|e| crate::tf!(
            "無法讀取更新所需檔案。{e}",
            "更新に必要なファイルを読み取れません。{e}",
            "Couldn’t read a file required for the update. {e}"
        ))?;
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

// Older releases do not implement the handshake. Only an explicit downgrade
// can use this fallback, and only a main window owned by the child counts.
fn legacy_window(pid: u32) -> bool {
    use windows::{core::BOOL, Win32::{Foundation::{HWND, LPARAM}, UI::WindowsAndMessaging::*}};
    struct Probe { pid: u32, found: bool }
    unsafe extern "system" fn visit(w: HWND, arg: LPARAM) -> BOOL {
        let probe = unsafe { &mut *(arg.0 as *mut Probe) };
        let mut owner = 0;
        let mut text = [0u16; 128];
        unsafe {
            GetWindowThreadProcessId(w, Some(&mut owner));
            if owner == probe.pid && IsWindowVisible(w).as_bool()
                && GetWindow(w, GW_OWNER).is_err() && GetClassNameW(w, &mut text) > 0
                && !text.starts_with(&[35, 51, 50, 55, 55, 48]) {
                let len = GetWindowTextW(w, &mut text);
                probe.found = len > 0 && String::from_utf16_lossy(&text[..len as usize]).contains("AlderFlow");
            }
        }
        BOOL(i32::from(!probe.found))
    }
    let mut probe = Probe { pid, found: false };
    let _ = unsafe { EnumWindows(Some(visit), LPARAM(std::ptr::from_mut(&mut probe) as isize)) };
    probe.found
}

fn start_trial(target: &Path, root: &Path, dir: &Path, name: &str, downgrade: bool) -> std::io::Result<()> {
    let pending = dir.join(PENDING);
    let ready = dir.join(READY);
    drop(File::create_new(&pending)?);
    let mut cmd = Command::new(target);
    cmd.current_dir(root).env(TRIAL, name);
    if downgrade { cmd.env(CLEANUP, name); }
    let mut child = cmd.spawn()?;
    let limit = std::time::Instant::now() + Duration::from_secs(45);
    loop {
        if let Some(status) = child.try_wait()? {
            return Err(std::io::Error::other(status.to_string()));
        }
        if plain(&ready, false) || (downgrade && legacy_window(child.id())) {
            return Ok(());
        }
        if std::time::Instant::now() >= limit {
            // The child renames pending to ready. Removing pending wins only
            // if it has not acknowledged startup, including on the deadline.
            if fs::remove_file(&pending).is_err() && plain(&ready, false) {
                return Ok(());
            }
            child.kill()?;
            child.wait()?;
            return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, crate::tr!(
                "等待啟動超過 45 秒。", "起動の待機が 45 秒を超えました。", "Startup exceeded 45 seconds."
            )));
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn apply(pid: u32, expected: &str, downgrade: bool) -> Result<(), String> {
    let helper = env::current_exe().map_err(|e| e.to_string())?;
    let dir = helper.parent().ok_or(crate::tr!(
        "無法辨識更新目錄。",
        "更新フォルダーを認識できません。",
        "Couldn’t identify the update folder."
    ))?;
    let name = dir.file_name().and_then(OsStr::to_str).filter(|s| stage_name(s))
        .ok_or(crate::tr!("更新目錄名稱不符。", "更新フォルダーの名前が一致しません。", "The update folder name doesn’t match."))?;
    let root = dir.parent().ok_or(crate::tr!(
        "找不到原本的程式目錄。",
        "元のアプリのフォルダーが見つかりません。",
        "Couldn’t find the original app folder."
    ))?;
    let target = root.join("AlderFlow.exe");
    let next = dir.join(NEXT);
    if helper.file_name() != Some(OsStr::new(HELPER)) || !plain(dir, true)
        || !plain(&target, false) || !plain(&next, false) || !plain(&helper, false)
    {
        return Err(crate::tr!(
            "程式位置已變更，已停止更新。",
            "アプリの場所が変わったため、更新を中止しました。",
            "The app’s location changed. The update stopped."
        ).into());
    }
    // Only this running build's own copy may replace its sibling core.
    let (_, previous) = locked_digest(&helper)?;
    let (old, installed) = locked_digest(&target)?;
    if previous != installed {
        return Err(crate::tr!(
            "主程式已變更，請重新開啟並檢查版本。",
            "実行ファイルが変更されました。アプリを開き直してバージョンを確認してください。",
            "The executable changed. Reopen the app and check the version."
        ).into());
    }
    let (_image, digest) = locked_digest(&next)?;
    if digest != expected {
        return Err(crate::tr!(
            "更新檔內容不符，已停止更新。",
            "更新ファイルの内容が一致しないため、更新を中止しました。",
            "The update file didn’t match the expected contents. The update stopped."
        ).into());
    }
    wait_for_exit(pid)?;
    drop(old);
    // Same-volume replacement keeps the old target intact if the rename fails.
    let replace = fs::rename(&next, &target);
    let restart = || Command::new(&target).current_dir(root).env(CLEANUP, name).spawn();
    if let Err(e) = replace {
        let _ = restart();
        return Err(crate::tf!(
            "無法替換主程式，已保留原版本。{e}",
            "実行ファイルを置き換えられません。元のバージョンを保持しました。{e}",
            "Couldn’t replace the executable. Your original version was kept. {e}"
        ));
    }
    if let Err(e) = start_trial(&target, root, dir, name, downgrade) {
        drop(_image);
        if !plain(&target, false) || !plain(dir, true) || locked_digest(&target)?.1 != expected {
            return Err(crate::tf!(
                "主程式已變更。保留舊版於 {}。", "実行ファイルが変更されました。旧版は {} にあります。",
                "The executable changed. Your previous version is at {}.", helper.display()
            ));
        }
        File::create_new(&next).and_then(|mut file| {
            std::io::copy(&mut File::open(&helper)?, &mut file)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&next, &target)
        })
            .map_err(|rollback| crate::tf!(
                "新版啟動失敗，無法還原。舊版保留於 {}。{rollback}",
                "新しいバージョンを起動できず、復元にも失敗しました。以前のバージョンは {} にあります。{rollback}",
                "The new version failed to start and rollback failed. The previous version is at {}. {rollback}", helper.display()))?;
        let _ = restart();
        return Err(crate::tf!(
            "新版啟動失敗，已還原原版本。{e}",
            "新しいバージョンを起動できないため、元のバージョンに戻しました。{e}",
            "The new version failed to start. Your previous version was restored. {e}"
        ));
    }
    Ok(())
}

// Called only after the first window has been initialized and routed.
// A legacy updater sets CLEANUP alone and still benefits from delayed cleanup.
pub(crate) fn ready() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if let Ok(name) = env::var(TRIAL) {
            let Ok(exe) = env::current_exe() else { return };
            if !stage_name(&name) || !file_name_ok(&exe) { return; }
            let Some(root) = exe.parent() else { return };
            let dir = root.join(&name);
            if !plain(&dir, true) || !plain(&dir.join(PENDING), false)
                || fs::rename(dir.join(PENDING), dir.join(READY)).is_err() { return; }
            finish(name);
        } else if let Ok(name) = env::var(CLEANUP) {
            finish(name);
        }
    });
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
            for file in [NEXT, PENDING, READY] {
                let path = dir.join(file);
                if plain(&path, false) { let _ = fs::remove_file(path); }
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
        // The helper runs before the session preferences are loaded.
        if let Some(language) = args.next().and_then(|s| crate::language::Language::from_code(s.to_str()?)) {
            language.set_current();
        }
        let downgrade = args.next().as_deref() == Some(OsStr::new("downgrade"));
        if let Err(e) = apply(pid, &digest, downgrade) {
            crate::integration::alert(&e);
        }
        return true;
    }
    false
}
