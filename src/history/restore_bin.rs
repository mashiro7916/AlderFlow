//! Restore the exact Shell item captured by PostDeleteItem.
//! Never reopen the recycled file as a plain filesystem source: its Recycle
//! Bin handler owns the bookkeeping that goes with the file or directory.

use std::{ffi::OsStr, fs, io::ErrorKind, os::windows::ffi::OsStrExt, path::Path, thread};
use windows::{
    Win32::{
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize},
        UI::Shell::{
            BHID_EnumItems, BHID_Transfer, FOLDERID_RecycleBinFolder, IEnumShellItems, IShellItem,
            ITransferSource, KF_FLAG_DEFAULT, SHCreateItemFromParsingName, SHGetKnownFolderItem,
            SIGDN_FILESYSPATH, TSF_FAIL_EXIST,
        },
    },
    core::PCWSTR,
};

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

fn wide(value: &OsStr) -> Result<Vec<u16>, String> {
    let mut words: Vec<_> = value.encode_wide().collect();
    if words.is_empty() || words.contains(&0) {
        return Err("還原路徑無效".into());
    }
    words.push(0);
    Ok(words)
}

fn matches_path(item: &IShellItem, recorded: &Path) -> bool {
    // Compare the full path as UTF-16, without lossy conversion, basename
    // matching, resolving links, or relying on the Shell's display label.
    let Ok(path) = (unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }) else {
        return false;
    };
    if path.is_null() {
        return false;
    }
    unsafe {
        let same = path
            .as_wide()
            .iter()
            .copied()
            .eq(recorded.as_os_str().encode_wide());
        CoTaskMemFree(Some(path.as_ptr().cast()));
        same
    }
}

fn find_item(bin: &IShellItem, recycled: &Path) -> Result<IShellItem, String> {
    let items: IEnumShellItems = unsafe { bin.BindToHandler(None, &BHID_EnumItems) }
        .map_err(|e| format!("無法讀取回收筒：{e}"))?;
    loop {
        let mut entry = [None];
        let mut count = 0;
        unsafe { items.Next(&mut entry, Some(&mut count)) }
            .map_err(|e| format!("無法列舉回收筒項目：{e}"))?;
        if count == 0 {
            return Err(format!("回收筒內找不到原先的項目：{}", recycled.display()));
        }
        let item = entry[0].take().ok_or("Windows 未傳回回收筒項目")?;
        if matches_path(&item, recycled) {
            return Ok(item);
        }
    }
}

fn restore_in_sta(
    recycled: &Path,
    original: &Path,
    expected: &super::undo::Stamp,
) -> Result<(), String> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
        .ok()
        .map_err(|e| format!("無法初始化 Windows Shell：{e}"))?;
    let _apartment = Apartment;

    if !original.is_absolute() || !recycled.is_absolute() {
        return Err("還原需要完整的原始路徑及回收筒路徑".into());
    }
    let parent = original.parent().ok_or("原始資料夾路徑無效")?;
    let name = original.file_name().ok_or("原始檔名無效")?;
    if name.as_encoded_bytes().ends_with(b".")
        || name.as_encoded_bytes().ends_with(b" ")
        || name.as_encoded_bytes().contains(&b':')
    {
        return Err("Windows Shell 無法安全還原此名稱".into());
    }
    let parent_path = wide(parent.as_os_str())?;
    let filename = wide(name)?;
    if !parent.is_dir() {
        return Err(format!("原始資料夾無法使用：{}", parent.display()));
    }

    let bin: IShellItem =
        unsafe { SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None) }
            .map_err(|e| format!("無法開啟回收筒：{e}"))?;
    let item = find_item(&bin, recycled)?;
    let source: ITransferSource = unsafe { bin.BindToHandler(None, &BHID_Transfer) }
        .map_err(|e| format!("回收筒不支援安全移回，已保留項目：{e}"))?;
    let destination: IShellItem =
        unsafe { SHCreateItemFromParsingName(PCWSTR(parent_path.as_ptr()), None) }
            .map_err(|e| format!("無法開啟原始資料夾：{e}"))?;

    // Include dangling symlinks in the conflict check. The Shell also enforces
    // fail-if-present during the move if the name is taken after this check.
    match fs::symlink_metadata(original) {
        Ok(_) => {
            return Err(format!(
                "原位置已有同名項目，無法還原：{}",
                original.display()
            ));
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(format!("無法確認原位置可用：{e}")),
    }
    if super::undo::stamp(recycled)? != *expected {
        return Err(format!(
            "回收筒項目已變更，已停止還原：{}",
            original.display()
        ));
    }

    // Do not retry as a copy/delete, a merge, a rename-on-collision, or an
    // overwrite. Only a successful transfer yielding a new item is accepted.
    unsafe {
        source.MoveItem(
            &item,
            &destination,
            PCWSTR(filename.as_ptr()),
            TSF_FAIL_EXIST.0 as u32,
        )
    }
    .map(|_| ())
    .map_err(|e| format!("Windows 無法安全還原 {}：{e}", original.display()))
}

/// Called by the background undo job. A dedicated apartment also works when
/// the surrounding executor has already initialized its worker threads as MTA.
pub fn restore(
    recycled: &Path,
    original: &Path,
    expected: &super::undo::Stamp,
) -> Result<(), String> {
    thread::scope(|scope| {
        thread::Builder::new()
            .name("alderflow-restore".into())
            .spawn_scoped(scope, || restore_in_sta(recycled, original, expected))
            .map_err(|e| format!("無法啟動還原工作：{e}"))?
            .join()
            .map_err(|_| "回收筒還原工作意外中止".to_owned())?
    })
}
