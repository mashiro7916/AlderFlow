#![windows_subsystem = "windows"]

mod runtime;

use std::{
    env, fs, io,
    path::Path,
    process::{self, Command},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

fn welcome(root: &Path) -> Result<bool, String> {
    let data = root.join("Data");
    let marker = data.join("portable-welcome-v1");
    if marker.try_exists().map_err(|e| format!("無法讀取攜帶版設定。\n{}\n{e}", data.display()))? {
        return Ok(true);
    }
    let message = format!(
        "請先將整個 ZIP 解壓縮至可寫入的資料夾，並保留 app 子資料夾。\n\n\
         設定、操作紀錄和空間索引會留在下列位置，可能包含個人檔名和路徑。\n{}\n\n\
         攜帶版不接管 Win + E、預設資料夾或登入啟動。\n\
         日後若要移除，請先關閉 AlderFlow，備份需要的資料，再刪除整個解壓縮資料夾。\n\n\
         按「確定」開始使用攜帶版。", data.display()
    );
    if !runtime::confirm("歡迎使用 AlderFlow 攜帶版", &message) {
        return Ok(false);
    }
    fs::create_dir_all(&data)
        .and_then(|_| {
            match fs::OpenOptions::new().create_new(true).write(true).open(&marker) {
                Ok(_) => Ok(()),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
                Err(e) => Err(e),
            }
        })
        .map_err(|e| format!(
            "無法寫入攜帶版設定，請將整個 ZIP 解壓縮至可寫入的位置。\n{}\n{e}",
            data.display()
        ))?;
    Ok(true)
}

fn run(entry: Instant, unix_ms: u128) -> Result<i32, String> {
    let exe = env::current_exe().map_err(|e| format!("無法取得啟動器位置。\n{e}"))?;
    let root = exe.parent().ok_or("無法取得 AlderFlow 所在資料夾。")?;
    let app = root.join("app");
    let program = app.join("AlderFlow.exe");
    if !program.is_file() {
        return Err(format!(
            "找不到 AlderFlow 主程式。\n{}\n\n請重新完整解壓縮 ZIP，或重新執行安裝程式。", program.display()
        ));
    }
    if !runtime::ensure_runtime() {
        return Ok(1);
    }
    let runtime_ready = entry.elapsed().as_millis();
    let args: Vec<_> = env::args_os().skip(1).collect();
    let portable = app.join("portable.flag").try_exists()
        .map_err(|e| format!("無法判斷 AlderFlow 的執行模式。\n{e}"))?;
    if portable && args.is_empty() && !welcome(root)? {
        return Ok(0);
    }
    let wait = args.first().is_some_and(|arg| arg == "--restore" || arg == "--enable-all");
    // Inherit the caller's working directory so relative navigation stays intact.
    let mut command = Command::new(&program);
    command.args(&args);
    if args.first().is_some_and(|a| match a.to_str() {
        Some("--open" | "--select" | "--shortcut") => true,
        Some(arg) => !arg.starts_with("--"),
        None => true,
    }) {
        // No log I/O in the launcher. The child owns the profile and log.
        command.env("ALDERFLOW_LAUNCH_TIMING_V1", format!(
            "{}:{unix_ms}:{runtime_ready}:{}", process::id(), entry.elapsed().as_millis()
        ));
    }
    let mut child = command.spawn()
        .map_err(|e| format!("無法啟動 AlderFlow。\n{}\n{e}", program.display()))?;
    if wait {
        return child.wait().map(|s| s.code().unwrap_or(1))
            .map_err(|e| format!("無法取得 AlderFlow 的執行結果。\n{e}"));
    }
    Ok(0)
}

fn main() {
    let entry = Instant::now();
    let unix_ms = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
    match run(entry, unix_ms) {
        Ok(code) => process::exit(code),
        Err(message) => {
            runtime::error(&message);
            process::exit(1);
        }
    }
}
