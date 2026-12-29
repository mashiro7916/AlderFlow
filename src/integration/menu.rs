//! User-initiated Windows 11 Explorer registration. Never run this on startup.
//! Each profile keeps its own ownership record. Only the embedded bridge can
//! request elevation and it accepts neither arbitrary code nor a certificate path.
use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    os::windows::{fs::OpenOptionsExt, process::CommandExt},
    process::Command,
};
use windows::Win32::System::Com::CoCreateGuid;

const BRIDGE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/AlderFlow.Menu.exe"));

pub(crate) enum MenuResult {
    Registered,
    Classic,
    Disabled,
}

pub(crate) fn configure(enabled: bool) -> Result<MenuResult, String> {
    if crate::storage::portable() {
        return Err("攜帶版不修改 Windows 右鍵選單。".into());
    }
    let id = unsafe { CoCreateGuid() }.map_err(|e| e.to_string())?;
    let folder = std::env::temp_dir().join(format!("AlderFlow.Menu-{id:?}"));
    fs::create_dir(&folder).map_err(|e| format!("無法建立選單暫存目錄。{e}"))?;
    let path = folder.join("AlderFlow.Menu.exe");
    let launched = (|| -> io::Result<_> {
        {
            let mut output = OpenOptions::new().create_new(true).write(true).open(&path)?;
            output.write_all(BRIDGE)?;
        }
        // Keep this exact image read-locked through the UAC child, including
        // the gap between staging and starting the .NET executable.
        let mut image = OpenOptions::new().read(true).share_mode(1).open(&path)?;
        let mut data = Vec::with_capacity(BRIDGE.len());
        image.read_to_end(&mut data)?;
        if data.as_slice() != BRIDGE {
            return Err(io::Error::other("選單元件內容不符，已停止註冊。"));
        }
        Command::new(&path)
            .current_dir(&folder)
            .arg(if crate::storage::installed() { "installed" } else { "development" })
            .arg(if enabled { "enable" } else { "disable" })
            .creation_flags(0x08000000) // CREATE_NO_WINDOW
            .output()
    })();
    let _ = fs::remove_file(&path);
    let _ = fs::remove_dir(&folder);
    let output = launched.map_err(|e| format!("無法啟動右鍵選單元件。{e}"))?;
    match output.status.code() {
        Some(0) if enabled => Ok(MenuResult::Registered),
        Some(0) => Ok(MenuResult::Disabled),
        Some(10) => Ok(MenuResult::Classic),
        other => {
            let detail = String::from_utf8_lossy(&output.stderr);
            if detail.trim().is_empty() {
                Err(format!("Windows 未完成選單註冊，錯誤代碼 {}。", other.unwrap_or(-1)))
            } else {
                Err(detail.trim().to_owned())
            }
        }
    }
}
