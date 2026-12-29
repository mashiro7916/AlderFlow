use std::{
    ffi::{CStr, c_char, c_int, c_void},
    io::Write,
    os::windows::ffi::OsStrExt,
    path::Path,
    ptr,
};
use windows::{
    Win32::{
        Foundation::{FreeLibrary, HMODULE},
        System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    },
    core::{PCSTR, PCWSTR, w},
};

const OK: c_int = 0;
const EOF: c_int = 1;
const REGULAR: u16 = 0o100000;
const DIRECTORY: u16 = 0o040000;
const BLOCK: usize = 64 * 1024;

type Archive = *mut c_void;
type Entry = *mut c_void;
type Operation = unsafe extern "C" fn(Archive) -> c_int;
type EntryFlag = unsafe extern "C" fn(Entry) -> c_int;
type EntryText = unsafe extern "C" fn(Entry) -> *const c_char;
type EntryWide = unsafe extern "C" fn(Entry) -> *const u16;

struct Library(HMODULE);

impl Drop for Library {
    fn drop(&mut self) {
        // Each successful LoadLibraryExW owns one module reference.
        unsafe {
            let _ = FreeLibrary(self.0);
        }
    }
}

// Keep the module alive as long as any of its function pointers can be used.
// The libarchive Windows ABI uses cdecl, UTF-16 wchar_t, and pointer-sized
// la_ssize_t. No import library or external decompression helper is needed.
macro_rules! library_api {
    ($($name:ident: $sig:ty,)+) => {
        struct Api {
            $($name: $sig,)+
            _library: Library,
        }

        impl Api {
            fn load() -> Result<Self, String> {
                let module = Library(unsafe {
                    LoadLibraryExW(w!("archiveint.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
                }.map_err(|e| crate::tf!(
                    "此 Windows 系統不支援內建 ZIP／7z 讀取功能：{e}",
                    "この Windows 環境は ZIP／7z の標準読み取り機能に対応していません。{e}",
                    "Built-in ZIP and 7z reading is unavailable on this Windows system. {e}"
                ))?);
                Ok(Self {
                    $($name: {
                        let name = PCSTR(concat!(stringify!($name), "\0").as_ptr());
                        let proc = unsafe { GetProcAddress(module.0, name) }
                            .ok_or_else(|| crate::tf!(
                                "此 Windows 系統不支援所需的壓縮檔介面：{}",
                                "この Windows 環境は必要な圧縮ファイル API に対応していません。{}",
                                "This Windows system lacks the required archive API. {}", stringify!($name)
                            ))?;
                        // Each declaration below matches the corresponding C export.
                        unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, $sig>(proc) }
                    },)+
                    _library: module,
                })
            }
        }
    };
}

library_api! {
    archive_read_new: unsafe extern "C" fn() -> Archive,
    archive_read_free: Operation,
    archive_read_close: Operation,
    archive_read_support_format_zip_seekable: Operation,
    archive_read_support_format_7zip: Operation,
    archive_read_open_filename_w: unsafe extern "C" fn(Archive, *const u16, usize) -> c_int,
    archive_read_next_header: unsafe extern "C" fn(Archive, *mut Entry) -> c_int,
    archive_read_data_skip: Operation,
    archive_read_data: unsafe extern "C" fn(Archive, *mut c_void, usize) -> isize,
    archive_error_string: unsafe extern "C" fn(Archive) -> *const c_char,
    archive_entry_pathname_w: EntryWide,
    archive_entry_pathname_utf8: EntryText,
    archive_entry_filetype: unsafe extern "C" fn(Entry) -> u16,
    archive_entry_hardlink: EntryText,
    archive_entry_hardlink_w: EntryWide,
    archive_entry_symlink: EntryText,
    archive_entry_symlink_w: EntryWide,
    archive_entry_size_is_set: EntryFlag,
    archive_entry_size: unsafe extern "C" fn(Entry) -> i64,
    archive_entry_is_encrypted: EntryFlag,
}

pub struct Member {
    pub name: String,
    pub dir: bool,
    pub size: u64,
    pub encrypted: bool,
}

#[derive(Clone, Copy)]
enum State {
    Ready,
    Current {
        dir: bool,
        size: u64,
        encrypted: bool,
    },
    Finished,
    Failed,
}

pub struct Reader {
    api: Api,
    raw: Archive,
    state: State,
    buffer: Vec<u8>,
}

impl Drop for Reader {
    fn drop(&mut self) {
        // archive_read_free also closes a reader abandoned before EOF.
        // Rust drops api (and therefore the DLL) after this method returns.
        unsafe {
            (self.api.archive_read_free)(self.raw);
        }
    }
}

impl Reader {
    pub fn open(path: &Path) -> Result<Self, String> {
        let mut filename: Vec<u16> = path.as_os_str().encode_wide().collect();
        if filename.is_empty() || filename.contains(&0) {
            return Err(crate::tr!("壓縮檔路徑無效", "圧縮ファイルのパスが無効です", "Invalid archive path").into());
        }
        filename.push(0);
        let api = Api::load()?;
        let raw = unsafe { (api.archive_read_new)() };
        if raw.is_null() {
            return Err(crate::tr!(
                "無法建立 Windows 壓縮檔讀取器",
                "Windows の圧縮ファイルリーダーを作成できません",
                "Couldn’t create the Windows archive reader"
            ).into());
        }
        let reader = Self {
            api,
            raw,
            state: State::Ready,
            buffer: Vec::new(),
        };
        // A local ZIP must have a central directory. Avoid the stream-only
        // fallback that can accept a truncated ZIP based on local headers.
        unsafe {
            reader.check(
                (reader.api.archive_read_support_format_zip_seekable)(raw),
                crate::tr!("無法啟用 ZIP", "ZIP を有効にできません", "Couldn’t enable ZIP support"),
            )?;
            reader.check(
                (reader.api.archive_read_support_format_7zip)(raw),
                crate::tr!("無法啟用 7z", "7z を有効にできません", "Couldn’t enable 7z support"),
            )?;
            reader.check(
                (reader.api.archive_read_open_filename_w)(raw, filename.as_ptr(), BLOCK),
                crate::tr!(
                    "無法開啟壓縮檔，檔案可能已損毀、加密或格式不受支援",
                    "圧縮ファイルを開けません。破損、暗号化、未対応の形式のいずれかが考えられます",
                    "Can’t open the archive. It may be damaged, encrypted, or in an unsupported format."
                ),
            )?;
        }
        Ok(reader)
    }

    fn error(&self, context: &str) -> String {
        let message = unsafe { (self.api.archive_error_string)(self.raw) };
        if message.is_null() {
            return context.to_owned();
        }
        // The reader owns this diagnostic until the next libarchive call.
        let detail = unsafe { CStr::from_ptr(message) }.to_string_lossy();
        crate::tf!("{context}：{detail}", "{context}。{detail}", "{context} — {detail}")
    }

    fn check(&self, status: c_int, context: &str) -> Result<(), String> {
        // In particular, do not ignore warnings about invalid filename encoding.
        if status == OK {
            Ok(())
        } else {
            Err(self.error(context))
        }
    }

    fn member(&self, entry: Entry) -> Result<Member, String> {
        if entry.is_null() {
            return Err(crate::tr!("壓縮檔中有無效的項目標頭", "圧縮ファイルに無効な項目ヘッダーがあります", "Invalid entry header in archive").into());
        }
        // The entry and strings below are owned by the current header. Copy
        // the name before advancing and preserve its original path separators
        // and components for the caller's relative-path checks.
        let name = unsafe {
            let wide = (self.api.archive_entry_pathname_w)(entry);
            if !wide.is_null() {
                String::from_utf16(PCWSTR(wide).as_wide())
                    .map_err(|_| crate::tr!(
                        "壓縮檔內含無效的 Unicode 名稱",
                        "圧縮ファイルに無効な Unicode 名があります",
                        "Invalid Unicode name in archive"
                    ))?
            } else {
                let utf8 = (self.api.archive_entry_pathname_utf8)(entry);
                if utf8.is_null() {
                    return Err(crate::tr!(
                        "壓縮檔內有無法辨識的項目名稱",
                        "圧縮ファイル内の項目名を識別できません",
                        "Unrecognized entry name in archive"
                    ).into());
                }
                CStr::from_ptr(utf8)
                    .to_str()
                    .map_err(|_| crate::tr!(
                        "壓縮檔內含無效的 UTF-8 名稱",
                        "圧縮ファイルに無効な UTF-8 名があります",
                        "Invalid UTF-8 name in archive"
                    ))?
                    .to_owned()
            }
        };
        if name.is_empty() || name.chars().any(|c| c < ' ') {
            return Err(crate::tr!(
                "壓縮檔內有空白名稱或控制字元",
                "圧縮ファイル内の名前が空か、制御文字が含まれています",
                "The archive contains an empty name or control character"
            ).into());
        }
        let kind = unsafe { (self.api.archive_entry_filetype)(entry) };
        let linked = unsafe {
            !(self.api.archive_entry_hardlink)(entry).is_null()
                || !(self.api.archive_entry_hardlink_w)(entry).is_null()
                || !(self.api.archive_entry_symlink)(entry).is_null()
                || !(self.api.archive_entry_symlink_w)(entry).is_null()
        };
        if linked || !matches!(kind, REGULAR | DIRECTORY) {
            return Err(crate::tf!(
                "不支援壓縮檔內的連結或特殊項目：「{name}」",
                "圧縮ファイル内のリンクや特殊な項目「{name}」には対応していません",
                "Unsupported link or special archive entry “{name}”"
            ));
        }
        let dir = kind == DIRECTORY;
        let encrypted = unsafe { (self.api.archive_entry_is_encrypted)(entry) != 0 };
        let size = if unsafe { (self.api.archive_entry_size_is_set)(entry) != 0 } {
            u64::try_from(unsafe { (self.api.archive_entry_size)(entry) })
                .map_err(|_| crate::tf!(
                    "「{name}」的解壓縮大小無效",
                    "「{name}」の展開後のサイズが無効です",
                    "Invalid uncompressed size for “{name}”"
                ))?
        } else if dir {
            0
        } else {
            return Err(crate::tf!(
                "「{name}」缺少解壓縮大小",
                "「{name}」の展開後のサイズがありません",
                "Missing uncompressed size for “{name}”"
            ));
        };
        if (dir && size != 0) || (!dir && name.ends_with(['/', '\\'])) {
            return Err(crate::tf!(
                "「{name}」的類型與項目資訊不一致",
                "「{name}」の種類が項目情報と一致しません",
                "The type of “{name}” doesn’t match its entry information"
            ));
        }
        Ok(Member {
            name,
            dir,
            size,
            encrypted,
        })
    }

    pub fn next(&mut self) -> Result<Option<Member>, String> {
        let previous = self.state;
        if matches!(previous, State::Finished) {
            return Ok(None);
        }
        if matches!(previous, State::Failed) {
            return Err(crate::tr!(
                "讀取已中止，請重新開啟壓縮檔",
                "読み込みを中止しました。圧縮ファイルを開き直してください",
                "Reading stopped. Reopen the archive."
            ).into());
        }
        self.state = State::Failed;
        if matches!(previous, State::Current { .. }) {
            let skipped = unsafe { (self.api.archive_read_data_skip)(self.raw) };
            self.check(skipped, crate::tr!(
                "無法略過未選取的壓縮項目",
                "選択していない圧縮項目をスキップできません",
                "Couldn’t skip an unselected archive entry"
            ))?;
        }
        let mut entry: Entry = ptr::null_mut();
        let status = unsafe { (self.api.archive_read_next_header)(self.raw, &mut entry) };
        if status == EOF {
            let closed = unsafe { (self.api.archive_read_close)(self.raw) };
            self.check(closed, crate::tr!(
                "結束壓縮檔讀取時發生錯誤",
                "圧縮ファイルの読み込み終了時にエラーが発生しました",
                "Error closing the archive reader"
            ))?;
            self.state = State::Finished;
            return Ok(None);
        }
        self.check(status, crate::tr!(
            "無法讀取壓縮檔標頭，檔案可能已損毀或加密",
            "圧縮ファイルのヘッダーを読み取れません。破損または暗号化されている可能性があります",
            "Can’t read the archive header. The archive may be damaged or encrypted."
        ))?;
        let member = self.member(entry)?;
        self.state = State::Current {
            dir: member.dir,
            size: member.size,
            encrypted: member.encrypted,
        };
        Ok(Some(member))
    }

    pub fn copy_to(&mut self, out: &mut dyn Write, limit: u64) -> Result<u64, String> {
        let State::Current {
            dir,
            size,
            encrypted,
        } = self.state
        else {
            return Err(crate::tr!(
                "目前沒有可讀取的壓縮項目",
                "読み取り可能な圧縮項目がありません",
                "No archive entry is available to read"
            ).into());
        };
        if dir {
            return Err(crate::tr!("無法將資料夾當作檔案讀取", "フォルダーをファイルとして読み取れません", "Can’t read a folder as a file").into());
        }
        if encrypted {
            return Err(crate::tr!(
                "不支援解壓縮加密項目",
                "暗号化された項目の展開には対応していません",
                "Extracting encrypted items is unsupported"
            ).into());
        }
        if size > limit {
            return Err(crate::tf!(
                "項目大小 {size} 位元組超過解壓縮上限 {limit} 位元組",
                "項目のサイズ {size} バイトが展開上限の {limit} バイトを超えています",
                "The item size of {size} bytes exceeds the extraction limit of {limit} bytes"
            ));
        }
        self.state = State::Failed;
        self.buffer.resize(BLOCK, 0);
        let mut total = 0_u64;
        loop {
            // Read one byte beyond the declared length at most. This catches
            // overlong streams and lets the decoder report end-of-stream CRC
            // errors, including for empty files, before we report success.
            let remaining = size - total;
            let request = remaining.saturating_add(1).min(BLOCK as u64) as usize;
            let count = unsafe {
                (self.api.archive_read_data)(self.raw, self.buffer.as_mut_ptr().cast(), request)
            };
            if count < 0 {
                return Err(self.error(crate::tr!(
                    "解壓縮失敗，資料可能損毀或壓縮方式不受支援",
                    "展開できません。データが破損しているか、圧縮方式に対応していません",
                    "Extraction failed. The data may be damaged or the compression method unsupported."
                )));
            }
            if count == 0 {
                if total != size {
                    return Err(crate::tf!(
                        "解壓縮資料不完整，預期 {size} 位元組，實際 {total} 位元組",
                        "展開したデータが不完全です。想定は {size} バイト、実際は {total} バイトです",
                        "Incomplete extraction. Expected {size} bytes and received {total}."
                    ));
                }
                self.state = State::Ready;
                return Ok(total);
            }
            let count = count as usize;
            if count > request || count as u64 > remaining {
                return Err(crate::tr!(
                    "解壓縮資料超過宣告大小，已停止寫入",
                    "展開したデータが宣言されたサイズを超えたため、書き込みを停止しました",
                    "Writing stopped because the extracted data exceeded the declared size"
                ).into());
            }
            out.write_all(&self.buffer[..count])
                .map_err(|e| crate::tf!(
                    "寫入解壓縮資料失敗：{e}",
                    "展開したデータを書き込めません。{e}",
                    "Couldn’t write extracted data. {e}"
                ))?;
            total += count as u64;
        }
    }
}
