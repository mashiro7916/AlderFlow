//! The portable marker is next to the *inner* executable. Never fall back to
//! another installation's profile if a portable location cannot be opened.
use std::{
    collections::hash_map::DefaultHasher,
    env, fs,
    hash::{Hash, Hasher},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::PathBuf,
    sync::OnceLock,
};
use windows::{
    Win32::Storage::FileSystem::{FILE_FLAG_DELETE_ON_CLOSE, GetVolumeInformationW},
    core::HSTRING,
};

struct Portable {
    data: PathBuf,
    device: PathBuf,
    root: PathBuf,
    serial: Option<u32>,
}

fn portable_layout() -> &'static Result<Option<Portable>, String> {
    static LAYOUT: OnceLock<Result<Option<Portable>, String>> = OnceLock::new();
    LAYOUT.get_or_init(|| {
        let exe = env::current_exe().map_err(|e| format!("找不到 AlderFlow 的執行位置。{e}"))?;
        let app = exe.parent().ok_or("缺少 AlderFlow 程式目錄")?;
        if !app.join("portable.flag").try_exists()
            .map_err(|e| format!("無法讀取攜帶版標記。{e}"))? {
            return Ok(None);
        }
        let data = app.parent().ok_or("請先完整解壓縮攜帶版")?.join("Data");
        let root = data.ancestors().last().ok_or("無法取得攜帶版磁碟")?.to_owned();
        let mut serial = 0;
        let serial = unsafe {
            GetVolumeInformationW(
                &HSTRING::from(root.as_os_str()), None, Some(&mut serial), None, None, None,
            )
        }.ok().map(|_| serial);

        // Scope undo records and index snapshots to the same computer, account
        // and drive assignment. Absolute paths in these files must not be rebased.
        let mut id = DefaultHasher::new();
        for key in ["COMPUTERNAME", "USERDOMAIN", "USERNAME", "USERPROFILE", "SystemRoot"] {
            let value = env::var_os(key);
            value.hash(&mut id);
            if matches!(key, "SystemRoot" | "USERPROFILE") {
                value.and_then(|path| fs::metadata(path).ok())
                    .map(|m| m.creation_time()).hash(&mut id);
            }
        }
        root.hash(&mut id);
        serial.hash(&mut id);
        let device = data.join("Devices").join(format!("{:016x}", id.finish()));
        Ok(Some(Portable { data, device, root, serial }))
    })
}

pub(crate) fn portable() -> bool {
    matches!(portable_layout(), Ok(Some(_)))
}

// Setup writes this marker next to its inner executable. The standalone
// development binary must never read an installed profile, even in release mode.
fn installed_layout() -> &'static Result<bool, String> {
    static INSTALLED: OnceLock<Result<bool, String>> = OnceLock::new();
    INSTALLED.get_or_init(|| {
        let exe = env::current_exe().map_err(|e| format!("無法辨識 AlderFlow 安裝位置。{e}"))?;
        let app = exe.parent().ok_or("缺少 AlderFlow 程式目錄")?;
        let flag = app.join("installed.flag");
        if !flag.try_exists().map_err(|e| format!("無法讀取安裝版標記。{e}"))? {
            return Ok(false);
        }
        let tag = fs::read_to_string(&flag).map_err(|e| format!("無法讀取安裝版標記。{e}"))?;
        if tag.trim_start_matches('\u{feff}').trim() != "AlderFlow.Windows.x64.1" || portable() {
            return Err("安裝版標記無效或與攜帶版混用。請將兩個版本放在不同資料夾。".into());
        }
        Ok(true)
    })
}

pub(crate) fn installed() -> bool {
    matches!(installed_layout(), Ok(true))
}

pub(crate) fn data_dir() -> Option<PathBuf> {
    match portable_layout().as_ref().ok()? {
        Some(p) => Some(p.data.clone()),
        None => {
            let dir = if installed() { "AlderFlow" } else { "AlderFlowDev" };
            env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join(dir))
        }
    }
}

pub(crate) fn device_dir() -> Option<PathBuf> {
    match portable_layout().as_ref().ok()? {
        Some(p) => Some(p.device.clone()),
        None => data_dir(),
    }
}

pub(crate) fn portable_context() -> Option<(String, PathBuf, Option<u32>)> {
    let p = portable_layout().as_ref().ok()?.as_ref()?;
    Some((p.device.file_name()?.to_str()?.to_owned(), p.root.clone(), p.serial))
}

pub(crate) fn prepare() -> Result<(), String> {
    installed_layout().as_ref().map_err(Clone::clone)?;
    if !portable() && data_dir().is_none_or(|p| !p.is_absolute()) {
        return Err("無法取得本機使用者的設定目錄。".into());
    }
    let Some(p) = portable_layout().as_ref().map_err(Clone::clone)? else { return Ok(()) };
    let prepare = || -> std::io::Result<()> {
        fs::create_dir_all(&p.device)?;
        for dir in [&p.data, &p.device] {
            // create_dir_all also succeeds for existing read-only directories.
            let path = dir.join(format!(".alderflow-write-{}.tmp", std::process::id()));
            fs::OpenOptions::new().write(true).create_new(true)
                .custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0).open(path)?;
        }
        Ok(())
    };
    prepare().map_err(|e| format!(
        "攜帶版無法寫入 {}。\n請將整個 ZIP 解壓縮到有寫入權限的資料夾，再從最外層開啟 AlderFlow.exe。\n{e}",
        p.data.display()
    ))
}
