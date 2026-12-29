//! Clipboard access is explicit: only the paste command reads the clipboard.
//! Copy native memory while the clipboard is open. Encoding and writes happen on
//! the same background queue as AlderFlow's other file operations.
use super::*;
use crate::shell::{
    clip_image,
    paste_file::{self, Payload},
};
use windows::{
    Win32::{
        Foundation::HGLOBAL,
        System::{
            DataExchange::{
                CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
                RegisterClipboardFormatW,
            },
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
            Ole::{CF_HDROP, CF_UNICODETEXT},
        },
    },
    core::w,
};

fn available(format: u32) -> bool {
    format != 0 && unsafe { IsClipboardFormatAvailable(format) }.is_ok()
}

struct Clipboard;
impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}
struct Locked(HGLOBAL);
impl Drop for Locked {
    fn drop(&mut self) {
        unsafe {
            let _ = GlobalUnlock(self.0);
        }
    }
}
fn unicode_text() -> Result<Option<String>, String> {
    let fmt = u32::from(CF_UNICODETEXT.0);
    if !available(fmt) {
        return Ok(None);
    }
    unsafe {
        OpenClipboard(None).map_err(|_| crate::tr!(
            "剪貼簿使用中，請稍後再試",
            "クリップボードが使用中です。しばらくしてから再試行してください",
            "The clipboard is busy. Try again shortly."
        ))?;
        let _close = Clipboard;
        let handle = GetClipboardData(fmt).map_err(|_| crate::tr!(
            "無法讀取剪貼簿文字",
            "クリップボードのテキストを読み取れません",
            "Couldn’t read clipboard text"
        ))?;
        let h = HGLOBAL(handle.0);
        let len = GlobalSize(h);
        if len == 0 {
            return Ok(None);
        }
        if len > 128 * 1024 * 1024 {
            return Err(crate::tr!("剪貼簿文字超過 128 MB", "クリップボードのテキストが 128 MB を超えています", "Clipboard text exceeds 128 MB").into());
        }
        let data = GlobalLock(h);
        if data.is_null() {
            return Err(crate::tr!("無法取得剪貼簿文字", "クリップボードのテキストを取得できません", "Couldn’t retrieve clipboard text").into());
        }
        let _locked = Locked(h);
        let words = std::slice::from_raw_parts(data.cast::<u16>(), len / 2);
        let end = words.iter().position(|&ch| ch == 0).unwrap_or(words.len());
        if end == 0 {
            return Ok(None);
        }
        String::from_utf16(&words[..end])
            .map(Some)
            .map_err(|_| crate::tr!("剪貼簿文字編碼無效", "クリップボードのテキストの文字コードが無効です", "Clipboard text has invalid encoding").into())
    }
}

fn snapshot() -> Result<Payload, String> {
    // Excel publishes tabular text and a bitmap at the same time. Prefer the
    // table for cell selections, but keep image-only copies as PNG.
    let excel = unsafe {
        [
            w!("Biff12"),
            w!("Biff8"),
            w!("Biff5"),
            w!("XML Spreadsheet"),
        ]
        .into_iter()
        .any(|fmt| available(RegisterClipboardFormatW(fmt)))
    };
    let text = unicode_text();
    if let Ok(Some(value)) = &text {
        if excel || paste_file::is_table(value) {
            return Ok(Payload::Table(value.clone()));
        }
    }
    if let Some(image) = clip_image::read_image()? {
        return Ok(Payload::Image(image));
    }
    text?
        .map(Payload::Text)
        .ok_or_else(|| crate::tr!(
            "剪貼簿沒有可貼上的檔案、圖片或文字",
            "クリップボードに貼り付け可能なファイル、画像、テキストがありません",
            "No files, images or text to paste from the clipboard"
        ).into())
}

impl Browser {
    pub(super) fn paste_here(&mut self, dest: PathBuf) {
        if available(u32::from(CF_HDROP.0)) {
            match shell::get_files() {
                Ok((paths, cut)) if !paths.is_empty() => self.transfer_files(paths, dest, cut),
                Ok(_) => self.error(crate::tr!("剪貼簿沒有檔案", "クリップボードにファイルがありません", "No files on the clipboard")),
                Err(e) => self.error(e),
            }
            return;
        }
        match snapshot() {
            Ok(data) => self.start_job(Work::Paste(data, dest)),
            Err(err) => self.error(err),
        }
    }
}
