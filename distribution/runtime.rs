//! Shared by the statically linked setup and launcher. These prompts must work
//! before Windows can load the dynamically linked application.
use std::{ffi::OsStr, os::windows::ffi::OsStrExt, ptr};

const VC_REDIST: &str = "https://aka.ms/vc14/vc_redist.x64.exe";
const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x800;
const MB_OKCANCEL: u32 = 1;
const MB_YESNO: u32 = 4;
const MB_RETRYCANCEL: u32 = 5;
const MB_ICONERROR: u32 = 0x10;
const MB_ICONWARNING: u32 = 0x30;
const MB_ICONINFORMATION: u32 = 0x40;
const MB_DEFBUTTON2: u32 = 0x100;
const IDYES: i32 = 6;
const IDRETRY: i32 = 4;
const IDOK: i32 = 1;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryExW(name: *const u16, file: isize, flags: u32) -> isize;
    fn FreeLibrary(module: isize) -> i32;
    fn GetUserDefaultUILanguage() -> u16;
}

#[link(name = "user32")]
extern "system" {
    fn SetProcessDPIAware() -> i32;
    fn MessageBoxW(owner: isize, text: *const u16, caption: *const u16, flags: u32) -> i32;
}

#[link(name = "shell32")]
extern "system" {
    fn ShellExecuteW(
        owner: isize, operation: *const u16, file: *const u16,
        params: *const u16, directory: *const u16, show: i32,
    ) -> isize;
}

pub fn initialize() {
    unsafe { SetProcessDPIAware() };
}

// The static launcher runs before the app can read a profile or load the CRT.
pub fn tr<'a>(zh: &'a str, ja: &'a str, en: &'a str) -> &'a str {
    match unsafe { GetUserDefaultUILanguage() } & 0x03ff {
        0x04 => zh,
        0x11 => ja,
        _ => en,
    }
}

fn wide(text: &str) -> Vec<u16> {
    OsStr::new(text).encode_wide().chain([0]).collect()
}

fn dialog(title: &str, message: &str, flags: u32) -> i32 {
    let caption = wide(title);
    let text = wide(message);
    unsafe { MessageBoxW(0, text.as_ptr(), caption.as_ptr(), flags) }
}

pub fn error(message: &str) {
    dialog("AlderFlow", message, MB_ICONERROR);
}

pub fn confirm(title: &str, message: &str) -> bool {
    dialog(title, message, MB_OKCANCEL | MB_ICONINFORMATION) == IDOK
}

fn runtime_available() -> bool {
    let name = wide("VCRUNTIME140.dll");
    // Never resolve the runtime in the current directory or through PATH.
    let module = unsafe { LoadLibraryExW(name.as_ptr(), 0, LOAD_LIBRARY_SEARCH_SYSTEM32) };
    if module == 0 {
        return false;
    }
    unsafe { FreeLibrary(module) };
    true
}

pub fn ensure_runtime() -> bool {
    if runtime_available() {
        return true;
    }
    let title = tr(
        "AlderFlow 需要 Microsoft Visual C++ 執行階段",
        "AlderFlow に必要な Microsoft Visual C++ ランタイム",
        "AlderFlow requires the Microsoft Visual C++ runtime",
    );
    let message = tr(
        "Windows 找不到或無法載入 VCRUNTIME140.dll。\n\n請下載並安裝或修復 Microsoft Visual C++ Redistributable（x64）。下載後請自行執行安裝程式。\n\n要開啟微軟官方下載連結嗎？",
        "VCRUNTIME140.dll が見つからないか、読み込めません。\n\nMicrosoft Visual C++ 再頒布可能パッケージ (x64) をダウンロードし、インストーラーを実行してインストールまたは修復してください。\n\nMicrosoft の公式ダウンロードリンクを開きますか？",
        "Windows could not find or load VCRUNTIME140.dll.\n\nDownload the Microsoft Visual C++ Redistributable (x64), then run the installer to install or repair it.\n\nOpen the official Microsoft download link?",
    );
    if dialog(title, &format!("{message}\n{VC_REDIST}"), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) != IDYES {
        return false;
    }
    let open = wide("open");
    let url = wide(VC_REDIST);
    let result = unsafe {
        ShellExecuteW(0, open.as_ptr(), url.as_ptr(), ptr::null(), ptr::null(), 1)
    };
    let mut status = if result <= 32 {
        tr(
            "無法開啟瀏覽器，請手動前往微軟官方下載連結。",
            "ブラウザーを開けませんでした。次の Microsoft 公式リンクをブラウザーで開いてください。",
            "Could not open a browser. Visit this Microsoft download link manually.",
        )
    } else {
        tr(
            "請開啟已下載的 vc_redist.x64.exe，依照畫面指示完成安裝或修復。",
            "ダウンロードした vc_redist.x64.exe を実行し、インストールまたは修復してください。",
            "Run the downloaded vc_redist.x64.exe and follow the steps to install or repair the runtime.",
        )
    };
    let retry = tr(
        "完成後按「重試」繼續。若 Windows 要求重新開機，請按「取消」，重新開機後再執行。",
        "完了したら「再試行」を選んでください。再起動が必要な場合は「キャンセル」を選び、再起動後にもう一度実行してください。",
        "Select Retry when done. If Windows needs to restart, select Cancel and try again after restarting.",
    );
    loop {
        let message = format!("{status}\n{VC_REDIST}\n\n{retry}");
        if dialog(title, &message, MB_RETRYCANCEL | MB_ICONINFORMATION) != IDRETRY {
            return false;
        }
        if runtime_available() {
            return true;
        }
        status = tr(
            "仍無法載入 VCRUNTIME140.dll，請確認已完成 x64 版本的安裝或修復。",
            "VCRUNTIME140.dll をまだ読み込めません。x64 版のインストールまたは修復を完了してください。",
            "VCRUNTIME140.dll still cannot be loaded. Make sure you installed or repaired the x64 version.",
        );
    }
}
