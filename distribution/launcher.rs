#![windows_subsystem = "windows"]

mod runtime;

use runtime::tr;
use std::{
    env, fs, io,
    path::Path,
    process::{self, Command},
};

fn welcome(root: &Path) -> Result<bool, String> {
    let data = root.join("Data");
    let marker = data.join("portable-welcome-v1");
    let read_error = tr(
        "無法讀取攜帶版設定。",
        "ポータブル版の設定を読み込めません。",
        "Could not read portable settings.",
    );
    if marker.try_exists().map_err(|e| format!("{read_error}\n{}\n{e}", data.display()))? {
        return Ok(true);
    }
    let title = tr(
        "歡迎使用 AlderFlow 攜帶版",
        "AlderFlow ポータブル版へようこそ",
        "Welcome to AlderFlow Portable",
    );
    let storage = tr(
        "請將整個 ZIP 解壓縮到可寫入的資料夾，保留 app 子資料夾。\n\n設定、操作紀錄和空間索引會儲存在下列位置，可能包含個人檔名和路徑。",
        "ZIP を書き込み可能なフォルダーにすべて展開し、app フォルダーを残してください。\n\n設定、操作履歴、インデックスは次の場所に保存されます。個人のファイル名やパスが含まれることがあります。",
        "Extract the entire ZIP to a writable folder and keep the app subfolder.\n\nSettings, operation history and indexes are stored here and may contain personal file names and paths.",
    );
    let removal = tr(
        "攜帶版不會接管 Win + E、預設資料夾或登入啟動。\n\n移除時請先關閉 AlderFlow，備份需要的資料，再刪除整個解壓縮資料夾。按「確定」開始使用。",
        "ポータブル版では Win + E、フォルダーを開く既定のアプリ、ログイン時の起動設定を変更しません。\n\n削除するには AlderFlow を終了し、必要なデータをバックアップしてから展開先のフォルダーを削除してください。「OK」で開始します。",
        "The portable edition leaves Win + E, default folder handling and sign-in settings unchanged.\n\nTo remove it, close AlderFlow, back up any data you need and delete the extracted folder. Select OK to start.",
    );
    if !runtime::confirm(title, &format!("{storage}\n{}\n\n{removal}", data.display())) {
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
        .map_err(|e| {
            let message = tr(
                "無法寫入攜帶版設定。請將整個 ZIP 解壓縮到可寫入的位置。",
                "ポータブル版の設定を書き込めません。ZIP を書き込み可能な場所にすべて展開してください。",
                "Could not save portable settings. Extract the entire ZIP to a writable location.",
            );
            format!("{message}\n{}\n{e}", data.display())
        })?;
    Ok(true)
}

fn run() -> Result<i32, String> {
    let exe = env::current_exe().map_err(|e| format!("{}\n{e}", tr(
        "無法取得啟動器位置。", "ランチャーの場所を取得できません。", "Could not locate the launcher.",
    )))?;
    let root = exe.parent().ok_or(tr(
        "無法取得 AlderFlow 所在資料夾。", "AlderFlow のフォルダーが見つかりません。", "Could not locate the AlderFlow folder.",
    ))?;
    let app = root.join("app");
    let program = app.join("AlderFlow.exe");
    if !program.is_file() {
        let message = tr(
            "找不到 AlderFlow 主程式。請重新完整解壓縮 ZIP，或重新執行安裝程式。",
            "AlderFlow 本体が見つかりません。ZIP をもう一度すべて展開するか、インストーラーを再実行してください。",
            "The AlderFlow application is missing. Extract the entire ZIP again or rerun the installer.",
        );
        return Err(format!("{message}\n{}", program.display()));
    }
    if !runtime::ensure_runtime() {
        return Ok(1);
    }
    let args: Vec<_> = env::args_os().skip(1).collect();
    let portable = app.join("portable.flag").try_exists().map_err(|e| format!("{}\n{e}", tr(
        "無法判斷 AlderFlow 的執行模式。", "AlderFlow の起動モードを判別できません。", "Could not determine the AlderFlow launch mode.",
    )))?;
    if portable && args.is_empty() && !welcome(root)? {
        return Ok(0);
    }
    let wait = args.first().is_some_and(|arg| arg == "--restore" || arg == "--enable-all");
    // Inherit the caller's working directory so relative navigation stays intact.
    let mut child = Command::new(&program).args(&args).spawn().map_err(|e| format!(
        "{}\n{}\n{e}",
        tr("無法啟動 AlderFlow。", "AlderFlow を起動できません。", "Could not start AlderFlow."),
        program.display()
    ))?;
    if wait {
        return child.wait().map(|s| s.code().unwrap_or(1)).map_err(|e| format!("{}\n{e}", tr(
            "無法取得 AlderFlow 的執行結果。", "AlderFlow の終了コードを取得できません。", "Could not read the AlderFlow exit code.",
        )));
    }
    Ok(0)
}

fn main() {
    runtime::initialize();
    match run() {
        Ok(code) => process::exit(code),
        Err(message) => {
            runtime::error(&message);
            process::exit(1);
        }
    }
}
