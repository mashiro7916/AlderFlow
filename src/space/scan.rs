mod ntfs;
pub mod search_catchup;
pub mod search_watch;

use crate::space::{Control, Row};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    hash::{DefaultHasher, Hash, Hasher},
    io::Write,
    mem::size_of,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    ptr,
    sync::Mutex,
};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_COMPRESSED, FILE_ATTRIBUTE_DIRECTORY,
        FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SPARSE_FILE,
        FILE_ATTRIBUTE_TAG_INFO, FILE_COMPRESSION_INFO, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_STANDARD_INFO,
        FileAttributeTagInfo, FileCompressionInfo, FileStandardInfo, GetFileInformationByHandle,
        GetFileInformationByHandleEx,
    },
    System::SystemServices::{
        IO_REPARSE_TAG_CLOUD, IO_REPARSE_TAG_CLOUD_MASK, IO_REPARSE_TAG_ONEDRIVE,
    },
};

const SCHEMA: u32 = 1;

#[derive(Serialize, Deserialize)]
struct Checkpoint {
    schema: u32,
    scope: u64,
    index: [u64; 3],
    volumes: Vec<ntfs::Mark>,
    retry: HashSet<u64>,
}

// A scan only stages its cursor. The database owner commits it after durably
// saving the corresponding rows. Stale or missing state always means a rescan.
static STAGED: Mutex<Option<(PathBuf, Checkpoint)>> = Mutex::new(None);

fn fingerprint<T: Hash + ?Sized>(value: &T) -> u64 {
    let mut h = DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}

fn add_index(index: &mut [u64; 3], row: &Row) {
    let digest = fingerprint(&(
        &row.path,
        row.dir,
        row.size,
        row.allocated,
        row.modified,
        row.identity,
        row.links,
        row.online,
    ));
    // The database may serialize in a different order from the traversal.
    index[0] += 1;
    index[1] = index[1].wrapping_add(digest);
    index[2] ^= digest.rotate_left((digest & 63) as u32);
}

fn previous_checkpoint(
    file: &Path,
    scope: u64,
    previous: &[Row],
    control: &Control,
) -> Result<Option<Checkpoint>, String> {
    if previous.is_empty() {
        return Ok(None);
    }
    let Some(old) = fs::read(file)
        .ok()
        .and_then(|v| serde_json::from_slice::<Checkpoint>(&v).ok())
        .filter(|old| {
            old.schema == SCHEMA && old.scope == scope && old.index[0] == previous.len() as u64
        })
    else {
        return Ok(None);
    };
    let mut index = [0; 3];
    for (n, row) in previous.iter().enumerate() {
        if n % 256 == 0 {
            control.check()?;
        }
        add_index(&mut index, row);
    }
    Ok((old.index == index).then_some(old))
}

pub fn commit(checkpoint: &Path) {
    let Ok(mut staged) = STAGED.lock() else {
        return;
    };
    if !staged.as_ref().is_some_and(|(path, _)| path == checkpoint) {
        return;
    }
    let Some((_, state)) = staged.take() else {
        return;
    };
    let Ok(data) = serde_json::to_vec(&state) else {
        return;
    };
    let temp = checkpoint.with_extension(format!("usn-{}.tmp", std::process::id()));
    let Ok(mut file) = OpenOptions::new().create_new(true).write(true).open(&temp) else {
        return;
    };
    let written = file.write_all(&data).and_then(|_| file.sync_all());
    drop(file);
    if written.and_then(|_| fs::rename(&temp, checkpoint)).is_err() {
        let _ = fs::remove_file(temp);
    }
}

pub(super) fn path_key(path: &Path) -> PathBuf {
    let text = path
        .as_os_str()
        .to_string_lossy()
        .replace('/', "\\")
        .to_uppercase();
    if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{unc}"))
    } else {
        PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
    }
}

fn recycle(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| {
            name.eq_ignore_ascii_case("$Recycle.Bin") || name.eq_ignore_ascii_case("RECYCLER")
        })
}

fn roots_to_scan(roots: &[PathBuf], excluded: &HashSet<PathBuf>) -> Vec<PathBuf> {
    let mut candidates: Vec<_> = roots.iter().filter(|p| p.is_absolute()).collect();
    candidates.sort_by_key(|p| p.components().count());
    let mut accepted = Vec::new();
    let mut covered = Vec::<PathBuf>::new();
    for path in candidates {
        let key = path_key(path);
        if key.ancestors().any(|a| recycle(a) || excluded.contains(a))
            || covered.iter().any(|p| key.starts_with(p))
        {
            continue;
        }
        covered.push(key);
        accepted.push(path.clone());
    }
    accepted
}

fn handle(file: &File) -> HANDLE {
    HANDLE(file.as_raw_handle())
}

fn open_attributes(path: &Path) -> Result<File, String> {
    OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0)
        .custom_flags(
            FILE_FLAG_OPEN_REPARSE_POINT.0
                | FILE_FLAG_OPEN_NO_RECALL.0
                | FILE_FLAG_BACKUP_SEMANTICS.0,
        )
        .open(path)
        .map_err(|e| crate::tf!("無法讀取「{}」：{e}", "「{}」を読み取れません。{e}", "Cannot read “{}”. {e}", path.display()))
}

fn allocation(file: &File, attr: u32, size: u64, online: bool) -> u64 {
    // FileCompressionInfo describes occupied bytes for sparse/compressed
    // streams without opening the stream for data access or following links.
    if online || attr & (FILE_ATTRIBUTE_COMPRESSED.0 | FILE_ATTRIBUTE_SPARSE_FILE.0) != 0 {
        let mut info = FILE_COMPRESSION_INFO::default();
        let ok = unsafe {
            GetFileInformationByHandleEx(
                handle(file),
                FileCompressionInfo,
                ptr::from_mut(&mut info).cast(),
                size_of::<FILE_COMPRESSION_INFO>() as u32,
            )
        };
        if ok.is_ok() && info.CompressedFileSize >= 0 {
            return info.CompressedFileSize as u64;
        }
    }
    let mut info = FILE_STANDARD_INFO::default();
    let ok = unsafe {
        GetFileInformationByHandleEx(
            handle(file),
            FileStandardInfo,
            ptr::from_mut(&mut info).cast(),
            size_of::<FILE_STANDARD_INFO>() as u32,
        )
    };
    if ok.is_ok() && info.AllocationSize >= 0 {
        info.AllocationSize as u64
    } else if online {
        0
    } else {
        // Some network providers only expose logical file sizes.
        size
    }
}

fn inspect(path: PathBuf) -> Result<Option<Row>, String> {
    let file = open_attributes(&path)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(handle(&file), &mut info) }
        .map_err(|e| crate::tf!("無法取得「{}」的檔案資訊：{e}", "「{}」のファイル情報を取得できません。{e}", "Cannot get file information for “{}”. {e}", path.display()))?;
    let attr = info.dwFileAttributes;
    if attr & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        let mut tag = FILE_ATTRIBUTE_TAG_INFO::default();
        unsafe {
            GetFileInformationByHandleEx(
                handle(&file),
                FileAttributeTagInfo,
                ptr::from_mut(&mut tag).cast(),
                size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
            )
        }
        .map_err(|e| crate::tf!("無法辨識「{}」的重新解析點：{e}", "「{}」の再解析ポイントを識別できません。{e}", "Cannot identify the reparse point for “{}”. {e}", path.display()))?;
        // Cloud placeholders are metadata-bearing objects. Never descend
        // through mount points, junctions, symlinks, or unknown providers.
        if tag.ReparseTag & !IO_REPARSE_TAG_CLOUD_MASK != IO_REPARSE_TAG_CLOUD
            && tag.ReparseTag != IO_REPARSE_TAG_ONEDRIVE
        {
            return Ok(None);
        }
    }
    let dir = attr & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
    let online = attr
        & (FILE_ATTRIBUTE_OFFLINE.0
            | FILE_ATTRIBUTE_RECALL_ON_OPEN.0
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0)
        != 0;
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    let identity =
        (index != 0 && index != u64::MAX).then_some((u64::from(info.dwVolumeSerialNumber), index));
    let time = info.ftLastWriteTime;
    let ticks = (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
    let modified = (ticks / 10_000_000).saturating_sub(11_644_473_600);
    let size = if dir {
        0
    } else {
        (u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow)
    };
    let allocated = if dir {
        0
    } else {
        allocation(&file, attr, size, online)
    };
    Ok(Some(Row {
        path,
        dir,
        size,
        allocated,
        modified,
        identity,
        links: info.nNumberOfLinks.max(1),
        online,
    }))
}

struct Delta {
    serial: u64,
    touched: HashSet<u64>,
}

#[derive(Default)]
struct Directory<'a> {
    row: Option<&'a Row>,
    children: Vec<&'a Row>,
    dirty: bool,
}

fn group_previous<'a>(
    rows: &'a [Row],
    changes: &HashMap<u8, Delta>,
    control: &Control,
) -> Result<HashMap<&'a Path, Directory<'a>>, String> {
    let mut map = HashMap::<&Path, Directory<'a>>::new();
    if changes.is_empty() {
        return Ok(map);
    }
    for (i, row) in rows.iter().enumerate() {
        if i % 256 == 0 {
            control.check()?;
        }
        let Some(delta) = ntfs::drive(&row.path).and_then(|d| changes.get(&d)) else {
            continue;
        };
        let touched = !row
            .identity
            .is_some_and(|(vol, id)| vol == delta.serial && !delta.touched.contains(&id));
        if row.dir {
            let folder = map.entry(&row.path).or_default();
            folder.row = Some(row);
            folder.dirty |= touched;
        }
        if let Some(parent) = row.path.parent() {
            let folder = map.entry(parent).or_default();
            // Invalidate all previous names of a changed hard link, including
            // aliases outside the parent named by the journal record.
            folder.dirty |= touched;
            folder.children.push(row);
        }
    }
    Ok(map)
}

struct Scan<'a> {
    control: &'a Control,
    excluded: HashSet<PathBuf>,
    rows: Vec<Row>,
    bytes: u64,
    index: [u64; 3],
    retry: HashSet<u64>,
    // Failed directories already have a row. Other failures (e.g. drive
    // offline, access denied reading a child) need their old row as well.
    stale: HashSet<PathBuf>,
    listed: HashSet<PathBuf>,
}

impl Scan<'_> {
    fn push(&mut self, row: Row, pending: &mut Vec<usize>) {
        add_index(&mut self.index, &row);
        self.bytes = self.bytes.saturating_add(row.size);
        if row.dir && !row.online {
            pending.push(self.rows.len());
        }
        let count = self.rows.len() as u64 + 1;
        if count % 256 == 0 {
            self.control.progress(count, self.bytes, &row.path);
        }
        self.rows.push(row);
    }

    fn unreadable(&mut self, path: &Path, listed: bool) {
        self.control.skip();
        self.retry.insert(fingerprint(path));
        if let Some(parent) = path.parent() {
            self.retry.insert(fingerprint(parent));
        }
        let key = path_key(path);
        if listed {
            self.listed.insert(key.clone());
        }
        self.stale.insert(key);
    }

    fn retain_unreadable(&mut self, previous: &[Row]) -> Result<(), String> {
        if !self.stale.is_empty() {
            for (i, row) in previous.iter().enumerate() {
                if i % 1024 == 0 {
                    self.control.check()?;
                }
                let key = path_key(&row.path);
                if self.listed.contains(&key)
                    || !key.ancestors().any(|p| self.stale.contains(p))
                    || key.ancestors().any(|p| self.excluded.contains(p) || recycle(p))
                {
                    continue;
                }
                // The new USN watermark cannot vouch for a cached subtree.
                // Re-enumerate it entirely the next time it becomes readable.
                if row.dir {
                    self.retry.insert(fingerprint(row.path.as_path()));
                }
                add_index(&mut self.index, row);
                self.bytes = self.bytes.saturating_add(row.size);
                self.rows.push(row.clone());
            }
        }
        *self.control.stale.lock().unwrap() = std::mem::take(&mut self.stale);
        Ok(())
    }

    fn enumerate(&mut self, dir: &Path, pending: &mut Vec<usize>) -> Result<(), String> {
        let Ok(entries) = fs::read_dir(dir) else {
            self.unreadable(dir, true);
            return Ok(());
        };
        // An I/O error mid-listing leaves an unknown suffix. Roll back just
        // this listing and retain the previous children as a coherent unit.
        let before = (self.rows.len(), pending.len(), self.index, self.bytes);
        for (i, entry) in entries.enumerate() {
            if i % 64 == 0 {
                self.control.check()?;
            }
            let Ok(entry) = entry else {
                self.rows.truncate(before.0);
                pending.truncate(before.1);
                self.index = before.2;
                self.bytes = before.3;
                self.unreadable(dir, true);
                break;
            };
            let path = entry.path();
            if recycle(&path)
                || (!self.excluded.is_empty() && self.excluded.contains(&path_key(&path)))
            {
                continue;
            }
            match inspect(path) {
                Ok(Some(row)) => self.push(row, pending),
                Ok(None) => {}
                Err(_) => self.unreadable(&entry.path(), false),
            }
        }
        Ok(())
    }

    fn walk(
        &mut self,
        root: Row,
        cached: &HashMap<&Path, Directory<'_>>,
        old: Option<&Checkpoint>,
        delta: Option<&Delta>,
    ) -> Result<(), String> {
        let mut pending = Vec::new();
        let reuse = delta.is_some_and(|d| {
            root.identity.is_some_and(|(v, _)| v == d.serial)
                && cached
                    .get(root.path.as_path())
                    .and_then(|b| b.row)
                    .is_some_and(|r| r.identity == root.identity)
        });
        self.control.stage(if reuse {
            "依 NTFS 變更日誌更新索引"
        } else {
            "掃描資料夾與檔案"
        });
        self.control
            .progress(self.rows.len() as u64, self.bytes, &root.path);
        self.push(root, &mut pending);
        while let Some(i) = pending.pop() {
            self.control.check()?;
            let dir = self.rows[i].path.clone();
            let folder = if reuse {
                cached.get(dir.as_path()).filter(|bucket| {
                    !bucket.dirty
                        && bucket
                            .row
                            .is_some_and(|r| r.identity == self.rows[i].identity && !r.online)
                        && !old
                            .is_some_and(|state| state.retry.contains(&fingerprint(dir.as_path())))
                })
            } else {
                None
            };
            if let Some(folder) = folder {
                for (n, &row) in folder.children.iter().enumerate() {
                    if n % 256 == 0 {
                        self.control.check()?;
                    }
                    self.push(row.clone(), &mut pending);
                }
            } else {
                self.enumerate(&dir, &mut pending)?;
            }
        }
        Ok(())
    }
}

// A folder search is deliberately independent from the persistent space scan.
// No checkpoint is staged, no configured root is modified, no cache is cleared.
pub fn search_folder(
    path: PathBuf,
    exclude: &[PathBuf],
    control: &Control,
) -> Result<Vec<Row>, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::{Win32::Storage::FileSystem::GetDriveTypeW, core::PCWSTR};
    control.check()?;
    let excluded: HashSet<_> = exclude.iter().map(|p| path_key(p)).collect();
    if !path.is_absolute()
        || ntfs::drive(&path).is_none()
        || path_key(&path)
            .ancestors()
            .any(|p| recycle(p) || excluded.contains(p))
    {
        return Err(crate::tr!("請選擇未排除的本機磁碟或資料夾。", "除外されていないローカルドライブまたはフォルダーを選択してください。", "Choose a local drive or folder that is not excluded.").into());
    }
    let root = path.ancestors().last().ok_or(crate::tr!("無效的磁碟位置。", "ドライブの場所が無効です。", "Invalid drive location."))?;
    let wide: Vec<_> = root.as_os_str().encode_wide().chain(Some(0)).collect();
    if !matches!(unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) }, 2 | 3 | 6) {
        return Err(crate::tr!("暫時搜尋只支援本機磁碟與隨身碟。", "一時検索はローカルドライブと USB ドライブのみ対応しています。", "Temporary search supports local and USB drives only.").into());
    }
    let mut chain: Vec<_> = path.ancestors().collect();
    chain.reverse();
    let mut dir = None;
    for part in chain {
        control.check()?;
        let row = inspect(part.to_path_buf())?
            .filter(|r| r.dir && !r.online)
            .ok_or(crate::tr!("無法搜尋連結、雲端占位資料夾或無效路徑。", "リンク、クラウドのプレースホルダー、無効なパスは検索できません。", "Cannot search links, cloud placeholders or invalid paths."))?;
        dir = Some(row);
    }
    let mut scanner = Scan {
        control,
        excluded,
        rows: Vec::new(),
        bytes: 0,
        index: [0; 3],
        retry: HashSet::new(),
        stale: HashSet::new(),
        listed: HashSet::new(),
    };
    scanner.walk(dir.ok_or(crate::tr!("請選擇資料夾。", "フォルダーを選択してください。", "Choose a folder."))?, &HashMap::new(), None, None)?;
    scanner.retain_unreadable(&[])?;
    control.check()?;
    Ok(scanner.rows)
}

pub fn scan(
    roots: &[PathBuf],
    exclude: &[PathBuf],
    previous: &[Row],
    control: &Control,
    checkpoint: &Path,
) -> Result<Vec<Row>, String> {
    control.check()?;
    control.stage("準備磁碟索引");
    let excluded: HashSet<_> = exclude.iter().map(|p| path_key(p)).collect();
    let roots = roots_to_scan(roots, &excluded);
    if roots.is_empty() {
        return Err(crate::tr!("請選擇至少一個未排除的磁碟或資料夾", "除外されていないドライブまたはフォルダーを選択してください。", "Choose at least one drive or folder that is not excluded.").into());
    }
    let scope = fingerprint(&(&roots, exclude));
    let old = previous_checkpoint(checkpoint, scope, previous, control)?;
    let mut changes = HashMap::new();
    let mut volumes = Vec::new();
    let mut drives = HashSet::new();
    // Take each watermark BEFORE traversing. Changes during this scan will
    // be replayed on the next successful refresh, never skipped over.
    for root in &roots {
        control.check()?;
        let Some(letter) = ntfs::drive(root) else {
            continue;
        };
        if !drives.insert(letter) {
            continue;
        }
        let Some(journal) = ntfs::Journal::open(letter) else {
            continue;
        };
        if let Some(mark) = old
            .as_ref()
            .and_then(|s| s.volumes.iter().find(|m| m.drive == letter))
        {
            control.stage("讀取 NTFS 變更日誌");
            if let Some(touched) = journal.changes(mark, control)? {
                changes.insert(
                    letter,
                    Delta {
                        serial: journal.mark.serial,
                        touched,
                    },
                );
            }
        }
        volumes.push(journal.mark);
    }
    let cached = group_previous(previous, &changes, control)?;
    let mut scan = Scan {
        control,
        excluded,
        rows: Vec::with_capacity(previous.len()),
        bytes: 0,
        index: [0; 3],
        retry: HashSet::new(),
        stale: HashSet::new(),
        listed: HashSet::new(),
    };
    let mut error = None;
    for path in roots {
        control.check()?;
        let delta = ntfs::drive(&path).and_then(|d| changes.get(&d));
        match inspect(path.clone()) {
            Ok(Some(root)) if root.dir && !root.online => {
                scan.walk(root, &cached, old.as_ref(), delta)?;
            }
            Ok(_) => {
                scan.unreadable(&path, false);
                error = Some(crate::tr!("所選位置不是可掃描的資料夾，或是連結與重新解析點", "選択した場所はスキャンできないか、リンクまたは再解析ポイントです。", "This location cannot be scanned or is a link or reparse point.").to_owned());
            }
            Err(reason) => {
                scan.unreadable(&path, false);
                error = Some(reason);
            }
        }
    }
    control.check()?;
    scan.retain_unreadable(previous)?;
    let Some(last) = scan.rows.last() else {
        return Err(error.unwrap_or_else(|| crate::tr!("無法讀取所選位置", "選択した場所を読み取れません。", "Cannot read the selected location.").to_owned()));
    };
    control.progress(scan.rows.len() as u64, scan.bytes, &last.path);
    if let Ok(mut slot) = STAGED.lock() {
        *slot = Some((
            checkpoint.to_path_buf(),
            Checkpoint {
                schema: SCHEMA,
                scope,
                index: scan.index,
                volumes,
                retry: scan.retry,
            },
        ));
    }
    Ok(scan.rows)
}
