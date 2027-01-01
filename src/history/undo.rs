use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    hash::{DefaultHasher, Hash, Hasher},
    io,
    mem::size_of,
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Component, Path, PathBuf},
    ptr,
};
use windows::{
    Win32::{
        Foundation::{ERROR_NOT_SAME_DEVICE, FILETIME, HANDLE},
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_DIRECTORY,
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_TAG_INFO, FILE_FLAG_BACKUP_SEMANTICS,
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_INFO, FILE_READ_ATTRIBUTES, FILE_RENAME_INFO,
            FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FileAttributeTagInfo, FileIdInfo, FileRenameInfo,
            GetFileInformationByHandle, GetFileInformationByHandleEx, MOVEFILE_COPY_ALLOWED,
            MOVEFILE_WRITE_THROUGH, MoveFileExW, SetFileInformationByHandle,
        },
    },
    core::{HRESULT, PCWSTR},
};

// Exclude access time and NTFS ChangeTime: reading a file or undoing a later
// rename must not by itself invalidate the preceding entry in the undo stack.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub(crate) struct Identity {
    volume: u64,
    id: [u8; 16],
    created: u64,
    modified: u64,
    size: u64,
    attributes: u32,
    links: u32,
    reparse_tag: u32,
}

impl Identity {
    pub(crate) fn tag_key(&self) -> Option<(u64, [u8; 16], u64)> {
        (self.id != [0; 16]).then_some((self.volume, self.id, self.created))
    }

    fn directory(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0
    }

    fn link(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Stamp {
    root: Identity,
    descendants: u64,
    tree: u64,
}

impl Stamp {
    pub(crate) fn tag_key(&self) -> Option<(u64, [u8; 16], u64)> {
        self.root.tag_key()
    }

    pub(super) fn contains_children(&self) -> bool {
        self.descendants != 0
    }
}

// Queued work needs a cheap handle-based identity, not a recursive undo snapshot.
// A destination represents the actual folder, including a redirected one.
// Adding an unrelated file to that folder must not invalidate a queued transfer.
pub(crate) fn queue_identity(path: &Path, destination: bool) -> Result<Identity, String> {
    let mut flags = FILE_FLAG_BACKUP_SEMANTICS.0;
    if !destination {
        flags |= FILE_FLAG_OPEN_REPARSE_POINT.0;
    }
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0)
        .custom_flags(flags)
        .open(path)
        .map_err(|e| crate::tf!(
            "無法辨識「{}」。{e}",
            "「{}」を識別できません。{e}",
            "Cannot identify “{}”. {e}", path.display()
        ))?;
    let mut value = identity(path, &file)?;
    if destination {
        if !value.directory() {
            return Err(crate::tr!(
                "目的地已不是資料夾。", "保存先がフォルダーではなくなりました。",
                "The destination is no longer a folder."
            ).into());
        }
        value.modified = 0;
        value.size = 0;
        value.links = 0;
        value.attributes = FILE_ATTRIBUTE_DIRECTORY.0;
        value.reparse_tag = 0;
    }
    Ok(value)
}

// Tags follow an item across edits, but never rely on an unavailable file ID.
pub(crate) fn tag_key(path: &Path) -> Option<(u64, [u8; 16], u64)> {
    queue_identity(path, false).ok()?.tag_key()
}

// Transient proof of creation. Keep the first observation of each output.
// An unknown descendant can never acquire ownership through a later tree walk.
#[derive(Default)]
pub(crate) struct Created(HashMap<PathBuf, Identity>);

impl Created {
    pub(crate) fn observe(&mut self, path: &Path) {
        if let Ok(item) = queue_identity(path, false) {
            self.0.entry(path.to_owned()).or_insert(item);
        }
    }

    fn check(&self, path: &Path, current: &Identity) -> Result<(), String> {
        if self.0.get(path).is_some_and(|recorded| {
            if recorded.directory() && !recorded.link() {
                // Creating children updates directory timestamps.
                current.directory() && !current.link() && recorded.volume == current.volume
                    && recorded.id == current.id && recorded.created == current.created
            } else {
                current == recorded
            }
        }) {
            return Ok(());
        }
        Err(crate::tf!(
            "無法確認「{}」由本次操作建立且未變更，已保留整個項目。",
            "「{}」が今回作成され変更されていないことを確認できないため、項目全体を保持しました。",
            "Cannot confirm that “{}” was created by this operation and remains unchanged. The whole item was kept.",
            path.display()
        ))
    }
}

fn check_path(path: &Path) -> Result<(), String> {
    if !path.is_absolute()
        || path.file_name().is_none()
        || path.components().any(|c| matches!(c, Component::ParentDir))
        || path.as_os_str().encode_wide().any(|c| c == 0)
    {
        return Err(crate::tf!("無法安全復原此路徑：{}", "このパスを安全に元に戻せません。{}", "Cannot safely undo changes to this path. {}", path.display()));
    }
    Ok(())
}

fn open_item(path: &Path, rename: bool, allow_delete: bool) -> Result<File, String> {
    let access = FILE_READ_ATTRIBUTES.0 | if rename { DELETE.0 } else { 0 };
    let share = FILE_SHARE_READ.0 | if allow_delete { FILE_SHARE_DELETE.0 } else { 0 };
    OpenOptions::new()
        .access_mode(access)
        .share_mode(share)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
        .map_err(|e| crate::tf!("無法安全開啟「{}」：{e}", "「{}」を安全に開けません。{e}", "Cannot safely open “{}”. {e}", path.display()))
}

fn ticks(t: FILETIME) -> u64 {
    (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
}

fn identity(path: &Path, file: &File) -> Result<Identity, String> {
    let handle = HANDLE(file.as_raw_handle());
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // The File owns the handle for all of these calls. No path-based lookup
    // of the link target is needed, including for junctions and broken links.
    unsafe { GetFileInformationByHandle(handle, &mut info) }
        .map_err(|e| crate::tf!("無法讀取「{}」的檔案身分。{e}", "「{}」のファイル識別情報を読み取れません。{e}", "Cannot read the identity of “{}”. {e}", path.display()))?;
    let mut full = FILE_ID_INFO::default();
    let full_id = unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileIdInfo,
            ptr::from_mut(&mut full).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )
    };
    let (volume, id) = if full_id.is_ok() && full.FileId.Identifier != [0; 16] {
        (full.VolumeSerialNumber, full.FileId.Identifier)
    } else {
        // Older volumes may only expose the 64-bit file index.
        let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
        if index == 0 || index == u64::MAX {
            return Err(crate::tf!("「{}」沒有可用的檔案識別碼", "「{}」に有効なファイル ID がありません。", "No usable file ID for “{}”.", path.display()));
        }
        let mut id = [0; 16];
        id[..8].copy_from_slice(&index.to_le_bytes());
        (u64::from(info.dwVolumeSerialNumber), id)
    };
    let mut tag = FILE_ATTRIBUTE_TAG_INFO::default();
    if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        unsafe {
            GetFileInformationByHandleEx(
                handle,
                FileAttributeTagInfo,
                ptr::from_mut(&mut tag).cast(),
                size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
            )
        }
        .map_err(|e| crate::tf!("無法辨識重新解析點「{}」。{e}", "再解析ポイント「{}」を識別できません。{e}", "Cannot identify reparse point “{}”. {e}", path.display()))?;
        // A name surrogate is an opaque leaf. Other reparse directories may
        // contain mutable data, so never pretend they are empty directories.
        if info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0
            && tag.ReparseTag & 0x2000_0000 == 0
        {
            return Err(crate::tf!(
                "無法安全追蹤重新解析資料夾「{}」的內容",
                "再解析フォルダー「{}」の内容を安全に追跡できません。",
                "Cannot safely track the contents of reparse folder “{}”.", path.display()
            ));
        }
    }
    Ok(Identity {
        volume,
        id,
        created: ticks(info.ftCreationTime),
        modified: ticks(info.ftLastWriteTime),
        size: (u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow),
        attributes: info.dwFileAttributes,
        links: info.nNumberOfLinks,
        reparse_tag: tag.ReparseTag,
    })
}

fn children(path: &Path) -> Result<std::vec::IntoIter<PathBuf>, String> {
    let mut paths = fs::read_dir(path)
        .and_then(|iter| {
            iter.map(|item| item.map(|e| e.path()))
                .collect::<io::Result<Vec<_>>>()
        })
        .map_err(|e| crate::tf!("無法完整讀取「{}」的內容：{e}", "「{}」の内容をすべて読み込めません。{e}", "Could not read all contents of “{}”. {e}", path.display()))?;
    paths.sort_unstable();
    Ok(paths.into_iter())
}

pub(crate) fn snapshot(path: &Path, file: &File, proof: Option<&Created>) -> Result<Stamp, String> {
    let root = identity(path, file)?;
    if let Some(created) = proof {
        created.check(path, &root)?;
    }
    let mut result = Stamp {
        root,
        descendants: 0,
        tree: 0,
    };
    if !result.root.directory() || result.root.link() {
        return Ok(result);
    }

    // Keep a directory handle alive while visiting its descendants, without
    // retaining one handle per file or using recursive calls for deep trees.
    let mut stack = vec![(children(path)?, None::<File>)];
    let mut tree = DefaultHasher::new();
    while let Some((iter, _guard)) = stack.last_mut() {
        let Some(child) = iter.next() else {
            stack.pop();
            continue;
        };
        let child_file = open_item(&child, false, false)?;
        let item = identity(&child, &child_file)?;
        if let Some(created) = proof {
            created.check(&child, &item)?;
        }
        let relative = child
            .strip_prefix(path)
            .map_err(|_| crate::tr!("子項目不在原資料夾內", "子項目が元のフォルダーの外にあります。", "A child item is outside the original folder."))?;
        relative.as_os_str().hash(&mut tree);
        item.hash(&mut tree);
        result.descendants += 1;
        if item.directory() && !item.link() {
            stack.push((children(&child)?, Some(child_file)));
        }
    }
    result.tree = tree.finish();
    Ok(result)
}

pub fn stamp(path: &Path) -> Result<Stamp, String> {
    check_path(path)?;
    let file = open_item(path, false, false)?;
    snapshot(path, &file, None)
}

pub(crate) fn completion(path: &Path, proof: Option<&Created>) -> Result<Stamp, String> {
    check_path(path)?;
    // Post* may still hold a handle with DELETE access until the callback returns.
    let file = open_item(path, false, true)?;
    snapshot(path, &file, proof)
}

fn check_destination(from: &Path, to: &Path) -> Result<(), String> {
    check_path(to)?;
    match fs::symlink_metadata(to) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(crate::tf!("無法確認原位置「{}」：{e}", "元の場所「{}」を確認できません。{e}", "Cannot verify the original location “{}”. {e}", to.display())),
        Ok(_) => {}
    }
    // A case-only rename can resolve to the same directory entry. Require
    // the exact source spelling and reject a second, distinct destination.
    if let (Some(parent), Some(old), Some(new)) = (from.parent(), from.file_name(), to.file_name())
    {
        if Some(parent) == to.parent()
            && old != new
            && old.to_string_lossy().to_uppercase() == new.to_string_lossy().to_uppercase()
        {
            let mut source_present = false;
            let mut target_present = false;
            let entries = fs::read_dir(parent).map_err(|e| crate::tf!("無法確認原檔名：{e}", "元のファイル名を確認できません。{e}", "Cannot verify the original file name. {e}"))?;
            for entry in entries {
                let name = entry
                    .map_err(|e| crate::tf!("無法確認原檔名：{e}", "元のファイル名を確認できません。{e}", "Cannot verify the original file name. {e}"))?
                    .file_name();
                source_present |= name == old;
                target_present |= name == new;
            }
            if source_present && !target_present {
                return Ok(());
            }
        }
    }
    Err(crate::tf!(
        "原位置「{}」已有項目，已保留雙方，不會覆寫",
        "元の場所「{}」に項目が存在するため、上書きせず両方を保持しました。",
        "An item already exists at “{}”. Both items were kept without overwriting.",
        to.display()
    ))
}

fn rename_handle(file: &File, to: &Path) -> windows::core::Result<()> {
    let name: Vec<u16> = to.as_os_str().encode_wide().collect();
    let bytes = name.len() * size_of::<u16>();
    let size = size_of::<FILE_RENAME_INFO>() + bytes;
    // FILE_RENAME_INFO has a variable-sized UTF-16 tail. Allocate aligned
    // storage and leave both ReplaceIfExists and RootDirectory zeroed.
    let mut storage = vec![0usize; size.div_ceil(size_of::<usize>())];
    let info = storage.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    unsafe {
        (*info).FileNameLength = bytes as u32;
        ptr::copy_nonoverlapping(
            name.as_ptr(),
            ptr::addr_of_mut!((*info).FileName).cast(),
            name.len(),
        );
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileRenameInfo,
            info.cast(),
            size as u32,
        )
    }
}

fn changed(path: &Path) -> String {
    crate::tf!(
        "「{}」或其內容已變更，已保留現況，未執行復原",
        "「{}」またはその内容が変更されたため、元に戻さず現在の状態を保持しました。",
        "“{}” or its contents changed. Undo was skipped to keep the changes.",
        path.display()
    )
}

fn move_across_volumes(from: &Path, to: &Path, expected: &Stamp) -> Result<(), String> {
    if expected.root.directory() || expected.root.link() {
        return Err(crate::tr!("無法安全跨磁碟復原資料夾或連結，已保留現況", "フォルダーやリンクを別のドライブに安全に戻せないため、現在の状態を保持しました。", "Folders and links cannot be safely restored across drives. No changes were made.").into());
    }
    // The handle-based rename cannot cross volumes. Reacquire the source
    // without write sharing and check its identity before allowing the copy.
    let guard = open_item(from, false, true)?;
    if identity(from, &guard)? != expected.root {
        return Err(changed(from));
    }
    let wide = |p: &Path| {
        p.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>()
    };
    let source = wide(from);
    let target = wide(to);
    unsafe {
        MoveFileExW(
            PCWSTR(source.as_ptr()),
            PCWSTR(target.as_ptr()),
            MOVEFILE_COPY_ALLOWED | MOVEFILE_WRITE_THROUGH,
        )
    }
    .map_err(|e| crate::tf!("無法跨磁碟移回「{}」：{e}", "別のドライブの「{}」に戻せません。{e}", "Cannot move the item back to “{}” on another drive. {e}", to.display()))?;
    drop(guard);
    // MoveFileExW may report success after copying even if Windows could not
    // remove the source. Never delete that remaining item ourselves.
    match fs::symlink_metadata(from) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Ok(_) => Err(crate::tf!(
            "已複製回「{}」，但「{}」仍存在，請保留兩份",
            "「{}」にコピーしましたが、「{}」も残っています。両方を保持してください。",
            "Copied back to “{}”, but “{}” still exists. Keep both copies.",
            to.display(),
            from.display()
        )),
        Err(e) => Err(crate::tf!(
            "已複製回「{}」，無法判斷來源是否仍保留：{e}",
            "「{}」にコピーしましたが、コピー元が残っているか確認できません。{e}",
            "Copied back to “{}”, but could not check whether the source still exists. {e}",
            to.display()
        )),
    }
}

pub fn restore(from: &Path, to: Option<&Path>, expected: &Stamp) -> Result<(), String> {
    check_path(from)?;
    if let Some(to) = to {
        check_destination(from, to)?;
    }
    let file = open_item(from, to.is_some(), false)?;
    if snapshot(from, &file, None)? != *expected {
        return Err(changed(from));
    }
    let Some(to) = to else {
        // The shell needs delete sharing and performs its own recycling
        // eligibility check. Never fall back to permanent deletion.
        drop(file);
        return crate::shell::perform(crate::shell::Job::Recycle(vec![from.to_path_buf()]))
            .map(|_| ());
    };

    // Rename the exact object checked above, with no replace-existing flag.
    match rename_handle(&file, to) {
        Ok(()) => Ok(()),
        Err(e) if e.code() == HRESULT::from_win32(ERROR_NOT_SAME_DEVICE.0) => {
            drop(file);
            move_across_volumes(from, to, expected)
        }
        Err(e) => Err(crate::tf!(
            "無法將「{}」移回「{}」：{e}",
            "「{}」を「{}」に戻せません。{e}",
            "Cannot move “{}” back to “{}”. {e}",
            from.display(),
            to.display()
        )),
    }
}

// A flat-view copy contains multiple Shell file operations. Reuse their
// original callback identities, never the paths' state at batch completion.
impl Created {
    pub(crate) fn include_copy(&mut self, effect: &super::Effect) {
        if effect.eligible()
            && let (Some(path), Some(stamp)) = (&effect.target, &effect.stamp)
            && !stamp.root.directory()
        {
            self.0.entry(path.clone()).or_insert_with(|| stamp.root.clone());
        }
    }
}
