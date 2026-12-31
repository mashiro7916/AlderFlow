use std::{
    cmp::{Ordering, Reverse},
    ffi::{OsStr, OsString},
    fs,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::MetadataExt,
    },
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering as AtomicOrdering},
};
use windows::{
    Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        Storage::FileSystem::{
            FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_REPARSE_POINT,
            GetDiskFreeSpaceExW, GetDriveTypeW,
            GetLogicalDrives, GetVolumeInformationW,
        },
        System::{
            Com::CoTaskMemFree,
            Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
        },
        UI::Shell::{
            FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music,
            FOLDERID_Pictures, FOLDERID_Profile, FOLDERID_Videos, KF_FLAG_DONT_VERIFY,
            SHGetKnownFolderPath, StrCmpLogicalW,
        },
    },
    core::PCWSTR,
};

#[derive(Clone, Debug)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub dir: bool,
    pub hidden: bool,
    pub size: u64,
    pub modified: u64,
    pub date: String,
    pub kind: String,
}

fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain(std::iter::once(0)).collect()
}

pub(crate) fn local_date(ticks: u64) -> String {
    if ticks == 0 {
        return String::new();
    }
    let file_time = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    // Convert the timestamp at the file's date, including the local daylight-saving rules.
    unsafe {
        if FileTimeToSystemTime(&file_time, &mut utc).is_err()
            || SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_err()
        {
            return String::new();
        }
    }
    format!(
        "{:04}/{:02}/{:02} {:02}:{:02}",
        local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute,
    )
}

pub(crate) fn file_kind(path: &Path, dir: bool) -> String {
    if dir {
        return crate::tr!("資料夾", "フォルダー", "Folder").into();
    }
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    match ext.as_str() {
        "" => crate::tr!("檔案", "ファイル", "File"),
        "exe" => crate::tr!("應用程式", "アプリケーション", "Application"),
        "msi" => crate::tr!("Windows 安裝套件", "Windows インストーラー", "Windows Installer package"),
        "dll" => crate::tr!("應用程式擴充元件", "アプリケーション拡張", "Application extension"),
        "lnk" => crate::tr!("捷徑", "ショートカット", "Shortcut"),
        "url" => crate::tr!("網際網路捷徑", "インターネット ショートカット", "Internet shortcut"),
        "txt" => crate::tr!("文字文件", "テキスト ドキュメント", "Text document"),
        "md" => crate::tr!("Markdown 文件", "Markdown 文書", "Markdown document"),
        "pdf" => crate::tr!("PDF 文件", "PDF 文書", "PDF document"),
        "doc" | "docx" | "docm" => crate::tr!("Word 文件", "Word 文書", "Word document"),
        "xls" | "xlsx" | "xlsm" => crate::tr!("Excel 工作表", "Excel ワークシート", "Excel worksheet"),
        "ppt" | "pptx" | "pptm" => crate::tr!("PowerPoint 簡報", "PowerPoint プレゼンテーション", "PowerPoint presentation"),
        "csv" => crate::tr!("CSV 檔案", "CSV ファイル", "CSV file"),
        "jpg" | "jpeg" => crate::tr!("JPEG 圖片", "JPEG 画像", "JPEG image"),
        "png" | "webp" | "bmp" | "heic" | "gif" | "ico" | "avif" | "tif" | "tiff" | "svg" => {
            return crate::tf!("{} 圖片", "{} 画像", "{} image", ext.to_ascii_uppercase());
        }
        "mp4" | "mkv" | "mov" | "avi" | "wmv" | "webm" | "m4v" => {
            return crate::tf!("{} 影片", "{} ビデオ", "{} video", ext.to_ascii_uppercase());
        }
        "mp3" | "aac" | "flac" | "wav" | "ogg" | "m4a" | "wma" => {
            return crate::tf!("{} 音訊", "{} オーディオ", "{} audio", ext.to_ascii_uppercase());
        }
        "zip" | "7z" | "rar" | "gz" | "tar" | "xz" | "bz2" => {
            return crate::tf!("{} 壓縮檔", "{} アーカイブ", "{} archive", ext.to_ascii_uppercase());
        }
        "html" | "htm" => crate::tr!("HTML 文件", "HTML 文書", "HTML document"),
        "rs" => crate::tr!("Rust 原始碼", "Rust ソース", "Rust source"),
        "py" => crate::tr!("Python 指令碼", "Python スクリプト", "Python script"),
        "ps1" => crate::tr!("PowerShell 指令碼", "PowerShell スクリプト", "PowerShell script"),
        "bat" | "cmd" => crate::tr!("Windows 批次檔", "Windows バッチ ファイル", "Windows batch file"),
        _ => return crate::tf!("{} 檔案", "{} ファイル", "{} file", ext.to_uppercase()),
    }
    .into()
}

// None lists one directory. Some("") means the user explicitly submitted
// a search without a name restriction (e.g. only an extension is selected).
pub fn scan(
    dir: &Path,
    hidden: bool,
    query: Option<&str>,
    cancel: &AtomicBool,
) -> Result<Vec<Entry>, String> {
    scan_entries(dir, hidden, query, cancel, false, |_| {}).map(|(items, _)| items)
}

/// A flat view represents a directory tree, not a limited search result page.
/// The callback borrows each growing snapshot; only a small preview needs copying.
pub(crate) fn scan_flat(
    dir: &Path,
    hidden: bool,
    query: &str,
    cancel: &AtomicBool,
    progress: impl FnMut(&[Entry]),
) -> Result<(Vec<Entry>, usize), String> {
    scan_entries(dir, hidden, Some(query), cancel, true, progress)
}

fn scan_entries(
    dir: &Path,
    hidden: bool,
    query: Option<&str>,
    cancel: &AtomicBool,
    flat: bool,
    mut progress: impl FnMut(&[Entry]),
) -> Result<(Vec<Entry>, usize), String> {
    const SEARCH_LIMIT: usize = 10_000;
    let recursive = flat || query.is_some();
    let query = query.unwrap_or_default().to_lowercase();
    let mut skipped = 0;
    let mut pending = vec![dir.to_path_buf()];
    let mut result = Vec::new();

    'folders: while let Some(current) = pending.pop() {
        if cancel.load(AtomicOrdering::Relaxed) {
            return Ok((Vec::new(), 0));
        }
        let children = match fs::read_dir(&current) {
            Ok(children) => children,
            Err(err) if current == dir => {
                return Err(crate::tf!("無法開啟「{}」：{err}", "「{}」を開けません。{err}", "Could not open “{}”. {err}", dir.display()));
            }
            // A protected subtree should not hide results from accessible siblings.
            Err(_) => {
                skipped += 1;
                continue;
            }
        };
        for child in children {
            if cancel.load(AtomicOrdering::Relaxed) {
                return Ok((Vec::new(), 0));
            }
            let Ok(child) = child else {
                skipped += 1;
                continue;
            };
            // DirEntry::metadata does not follow links. Windows treats directory
            // junctions and symlinks as name-surrogate reparse points.
            let Ok(meta) = child.metadata() else {
                skipped += 1;
                continue;
            };
            let attrs = meta.file_attributes();
            let is_hidden = attrs & FILE_ATTRIBUTE_HIDDEN.0 != 0;
            if (!hidden && is_hidden) || (recursive && meta.file_type().is_symlink()) {
                continue;
            }
            let is_dir = attrs & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
            if recursive && is_dir {
                // Do not cross junctions, mount points or other reparse directories.
                if attrs & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 {
                    pending.push(child.path());
                }
                if flat {
                    continue;
                }
            }
            let name = child.file_name().to_string_lossy().into_owned();
            if !query.is_empty() && !name.to_lowercase().contains(&query) {
                continue;
            }
            // Never reconstruct a filesystem path from the lossy display name.
            let path = child.path();
            let modified = meta.last_write_time();
            result.push(Entry {
                kind: file_kind(&path, is_dir),
                path,
                name,
                dir: is_dir,
                hidden: is_hidden,
                size: if is_dir { 0 } else { meta.file_size() },
                modified,
                date: local_date(modified),
            });
            if flat {
                progress(&result);
            } else if recursive && result.len() == SEARCH_LIMIT {
                break 'folders;
            }
        }
    }
    Ok((result, skipped))
}

// Cache UTF-16 names once per sort, instead of allocating in every comparison.
#[derive(Eq, PartialEq)]
struct LogicalName(Vec<u16>);

impl Ord for LogicalName {
    fn cmp(&self, other: &Self) -> Ordering {
        // Both buffers have a trailing NUL and remain alive throughout the call.
        let order = unsafe { StrCmpLogicalW(PCWSTR(self.0.as_ptr()), PCWSTR(other.0.as_ptr())) };
        order.cmp(&0).then_with(|| self.0.cmp(&other.0))
    }
}

impl PartialOrd for LogicalName {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn sort_key(item: &Entry, column: usize) -> (u64, String, LogicalName) {
    let number = match column {
        1 => item.size,
        2 => item.modified,
        _ => 0,
    };
    let kind = if column == 3 {
        item.kind.to_lowercase()
    } else {
        String::new()
    };
    let name = item.path.file_name().unwrap_or_else(|| OsStr::new(&item.name));
    (number, kind, LogicalName(wide(name)))
}

pub fn sort(items: &mut [Entry], column: usize, descending: bool) {
    // Reverse only the column key. Folders remain first in both directions.
    if descending {
        items.sort_by_cached_key(|item| (!item.dir, Reverse(sort_key(item, column))));
    } else {
        items.sort_by_cached_key(|item| (!item.dir, sort_key(item, column)));
    }
}

/// Sorting an already loaded tree requires neither another directory walk nor
/// copying every path and display string. The worker only needs the sort keys.
pub(crate) fn flat_order(
    entries: &[Entry],
    column: usize,
    descending: bool,
) -> impl FnOnce() -> Vec<usize> + Send + use<> {
    let keys: Vec<_> = entries.iter().map(|entry| sort_key(entry, column)).collect();
    move || {
        let mut order: Vec<_> = (0..keys.len()).collect();
        order.sort_by(|&a, &b| {
            let cmp = keys[a].cmp(&keys[b]);
            if descending { cmp.reverse() } else { cmp }
        });
        let mut targets = vec![0; order.len()];
        for (new, old) in order.into_iter().enumerate() {
            targets[old] = new;
        }
        targets
    }
}

/// Read just one branch. Do not allocate display metadata for files, or walk links recursively.
pub fn child_directories(
    dir: &Path,
    hidden: bool,
    cancel: &AtomicBool,
) -> Result<Vec<PathBuf>, String> {
    let mut paths = Vec::new();
    let children = fs::read_dir(dir).map_err(|err| err.to_string())?;
    for child in children {
        if cancel.load(AtomicOrdering::Relaxed) {
            return Ok(Vec::new());
        }
        let child = child.map_err(|err| err.to_string())?;
        let Ok(meta) = child.metadata() else { continue };
        let attrs = meta.file_attributes();
        if attrs & FILE_ATTRIBUTE_DIRECTORY.0 != 0
            && (hidden || attrs & FILE_ATTRIBUTE_HIDDEN.0 == 0)
        {
            paths.push(child.path());
        }
    }
    paths.sort_by_cached_key(|path| LogicalName(wide(path.file_name().unwrap_or_default())));
    Ok(paths)
}

pub fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let units = ["KB", "MB", "GB", "TB", "PB", "EB"];
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < units.len() {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", units[unit])
}

pub fn places() -> Vec<(String, PathBuf)> {
    [
        ("使用者主目錄", FOLDERID_Profile),
        ("桌面", FOLDERID_Desktop),
        ("下載", FOLDERID_Downloads),
        ("文件", FOLDERID_Documents),
        ("圖片", FOLDERID_Pictures),
        ("音樂", FOLDERID_Music),
        ("影片", FOLDERID_Videos),
    ]
    .into_iter()
    .filter_map(|(label, id)| {
        // Ask the shell for the current redirected path, including OneDrive.
        let raw = unsafe { SHGetKnownFolderPath(&id, KF_FLAG_DONT_VERIFY, None) }.ok()?;
        let path = unsafe {
            let owned = OsString::from_wide(raw.as_wide());
            CoTaskMemFree(Some(raw.0.cast()));
            PathBuf::from(owned)
        };
        Some((label.into(), path))
    })
    .collect()
}

pub fn drives() -> Vec<(String, PathBuf)> {
    let mask = unsafe { GetLogicalDrives() };
    (b'A'..=b'Z')
        .filter(|letter| mask & (1u32 << (*letter - b'A')) != 0)
        .map(|letter| {
            let letter = letter as char;
            let path = PathBuf::from(format!("{letter}:\\"));
            let root = wide(path.as_os_str());
            let ptr = PCWSTR(root.as_ptr());
            // Only probe labels on fixed drives. Removable and network volumes
            // may be offline or require a media prompt.
            let label = match unsafe { GetDriveTypeW(ptr) } {
                2 => "卸除式磁碟".to_owned(),
                3 => {
                    let mut buffer = [0u16; 261];
                    let status = unsafe {
                        GetVolumeInformationW(ptr, Some(&mut buffer), None, None, None, None)
                    };
                    let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
                    if status.is_ok() && len > 0 {
                        String::from_utf16_lossy(&buffer[..len])
                    } else {
                        "本機磁碟".to_owned()
                    }
                }
                4 => "網路磁碟機".to_owned(),
                5 => "光碟機".to_owned(),
                6 => "記憶體磁碟".to_owned(),
                _ => "磁碟機".to_owned(),
            };
            (format!("{label} ({letter}:)"), path)
        })
        .collect()
}

pub fn disk_space(path: &Path) -> Option<(u64, u64)> {
    // UNC share roots require a trailing separator.
    let mut dir = path.to_path_buf();
    dir.push("");
    let path = wide(dir.as_os_str());
    let mut available = 0;
    let mut total = 0;
    unsafe {
        GetDiskFreeSpaceExW(
            PCWSTR(path.as_ptr()),
            Some(&mut available),
            Some(&mut total),
            None,
        )
    }
    .ok()?;
    Some((available, total))
}

pub fn validate_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() || matches!(name, "." | "..") {
        return Err(crate::tr!("請輸入有效的名稱", "有効な名前を入力してください。", "Enter a valid name.").into());
    }
    if name.encode_utf16().count() > 255 {
        return Err(crate::tr!("名稱不可超過 255 個 UTF-16 字元單位", "名前は UTF-16 で 255 コード単位以内にしてください。", "Names cannot exceed 255 UTF-16 code units.").into());
    }
    if name.chars().any(|c| c < ' ' || r#"<>:"/\|?*"#.contains(c)) {
        return Err(crate::tr!("名稱不可包含控制字元或以下符號：< > : \" / \\ | ? *", "制御文字および次の記号は使えません。< > : \" / \\ | ? *", "Control characters and the following symbols are not allowed: < > : \" / \\ | ? *").into());
    }
    if name.ends_with([' ', '.']) {
        return Err(crate::tr!("名稱不能以空格或句點結尾", "名前の末尾に空白やピリオドは使えません。", "Names cannot end in a space or period.").into());
    }
    // Windows reserves device names even when followed by an extension.
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    let device_number = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"));
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || matches!(
        device_number,
        Some("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
    ) {
        return Err(crate::tr!("這是 Windows 保留的裝置名稱", "Windows の予約済みのデバイス名です。", "This device name is reserved by Windows.").into());
    }
    Ok(())
}
