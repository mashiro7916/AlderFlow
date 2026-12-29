//! Read-only archive index and staged, no-replace extraction on Windows.
pub(crate) mod basket_zip;
mod reader;

use crate::model::{self, Entry};
use reader::{Member, Reader};
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Write},
    mem::size_of,
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        FILE_RENAME_INFO, FILE_SHARE_READ, FILE_SHARE_WRITE, FileRenameInfo,
        GetFileInformationByHandle, SetFileInformationByHandle,
    },
};

const PREVIEW_LIMIT: u64 = 32 * 1024 * 1024;
const MAX_NODES: usize = 250_000;
const MAX_INDEX_NAMES: usize = 128 * 1024 * 1024;
const CHANGED: &str = "壓縮檔已變更，請重新開啟";
const INVALID: &str = "壓縮檔內含不安全的路徑或檔名";
const TOO_LARGE: &str = "壓縮檔的目錄索引超出安全上限";
const ENCRYPTED: &str = "此項目已加密，目前不支援解密";

#[derive(Debug, PartialEq, Eq)]
struct Stamp {
    volume: u32,
    index: u64,
    length: u64,
    created: u64,
    modified: u64,
}

// Deny concurrent writes and replacements while the reader uses its own handle.
// Do not keep the file locked while the archive tab is idle.
fn hold_source(path: &Path) -> Result<(File, Stamp), String> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(path)
        .map_err(|e| format!("無法讀取或鎖定壓縮檔：{e}"))?;
    let meta = file
        .metadata()
        .map_err(|e| format!("無法讀取壓縮檔資訊：{e}"))?;
    if !meta.is_file() {
        return Err("請選擇壓縮檔".into());
    }
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
        .map_err(|e| format!("無法辨識壓縮檔：{e}"))?;
    let stamp = Stamp {
        volume: info.dwVolumeSerialNumber,
        index: (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
        length: meta.file_size(),
        created: meta.creation_time(),
        modified: meta.last_write_time(),
    };
    Ok((file, stamp))
}

#[derive(Debug, Default)]
struct Node {
    relative: PathBuf,
    children: BTreeMap<String, usize>,
    // An implied directory need not have its own header in the container.
    header: Option<String>,
    dir: bool,
    encrypted: bool,
    size: u64,
}

impl Node {
    fn name(&self) -> &OsStr {
        self.relative.file_name().unwrap_or_default()
    }
}

#[derive(Debug)]
pub struct Archive {
    pub path: PathBuf,
    pub packed: u64,
    pub unpacked: u64,
    stamp: Stamp,
    nodes: Vec<Node>,
    order: Vec<usize>,
}

impl Archive {
    pub fn open(path: &Path) -> Result<Self, String> {
        let path = std::path::absolute(path).map_err(|e| format!("壓縮檔路徑無效：{e}"))?;
        let (_guard, stamp) = hold_source(&path)?;
        let mut reader = Reader::open(&path)?;
        let mut archive = Self {
            path,
            packed: stamp.length,
            unpacked: 0,
            stamp,
            nodes: vec![Node {
                dir: true,
                ..Node::default()
            }],
            order: Vec::new(),
        };
        let mut budget = MAX_INDEX_NAMES;
        while let Some(member) = reader.next()? {
            archive.insert(member, &mut budget)?;
        }
        Ok(archive)
    }

    fn insert(&mut self, member: Member, budget: &mut usize) -> Result<(), String> {
        // Check the original spelling before Path can normalize dots or prefixes.
        // Reader has already rejected links and non-regular filesystem entries.
        let raw = member.name.as_str();
        if raw.is_empty() || raw.starts_with(['/', '\\']) || raw.encode_utf16().count() >= 32767 {
            return Err(INVALID.into());
        }
        *budget = budget.checked_sub(raw.len()).ok_or(TOO_LARGE)?;
        let name = if member.dir {
            raw.strip_suffix(['/', '\\']).unwrap_or(raw)
        } else {
            raw
        };
        let mut parts = name.split(['/', '\\']).peekable();
        let mut id = 0;
        while let Some(part) = parts.next() {
            if part == "." && (parts.peek().is_some() || member.dir) {
                continue;
            }
            model::validate_name(part).map_err(|e| format!("{INVALID}「{part}」：{e}"))?;
            if part
                .split('.')
                .next()
                .unwrap_or_default()
                .trim_end()
                .eq_ignore_ascii_case("CLOCK$")
            {
                return Err(INVALID.into());
            }
            let key = part.to_uppercase();
            let dir = parts.peek().is_some() || member.dir;
            if let Some(&current) = self.nodes[id].children.get(&key) {
                let known = &self.nodes[current];
                if !known.dir || !dir || known.name() != OsStr::new(part) {
                    return Err(format!("壓縮檔內有同名或大小寫衝突：{raw}"));
                }
                id = current;
            } else {
                if self.nodes.len() >= MAX_NODES {
                    return Err(TOO_LARGE.into());
                }
                let relative = self.nodes[id].relative.join(part);
                *budget = budget
                    .checked_sub(relative.as_os_str().len())
                    .ok_or(TOO_LARGE)?;
                let next = self.nodes.len();
                self.nodes[id].children.insert(key, next);
                self.nodes.push(Node {
                    relative,
                    dir,
                    ..Node::default()
                });
                id = next;
            }
        }
        let node = &mut self.nodes[id];
        if node.header.is_some() || node.dir != member.dir {
            return Err(format!("壓縮檔內有重複的項目：{raw}"));
        }
        if !member.dir {
            self.unpacked = self.unpacked.checked_add(member.size).ok_or(TOO_LARGE)?;
        }
        node.header = Some(member.name);
        node.encrypted = member.encrypted;
        node.size = member.size;
        self.order.push(id);
        Ok(())
    }

    fn guard(&self) -> Result<File, String> {
        let (file, stamp) = hold_source(&self.path)?;
        if stamp != self.stamp {
            return Err(CHANGED.into());
        }
        Ok(file)
    }

    fn lookup(&self, path: &Path) -> Result<usize, String> {
        let relative = path.strip_prefix(&self.path).map_err(|_| INVALID)?;
        let mut id = 0;
        for component in relative.components() {
            let Component::Normal(part) = component else {
                return Err(INVALID.into());
            };
            let key = part.to_str().ok_or(INVALID)?.to_uppercase();
            id = *self.nodes[id]
                .children
                .get(&key)
                .ok_or("找不到壓縮檔內的項目")?;
        }
        Ok(id)
    }

    fn directory(&self, path: &Path) -> Result<usize, String> {
        let id = self.lookup(path)?;
        if !self.nodes[id].dir {
            return Err("這個項目不是資料夾".into());
        }
        Ok(id)
    }

    pub fn entries(&self, dir: &Path) -> Result<Vec<Entry>, String> {
        let _guard = self.guard()?;
        let folder = &self.nodes[self.directory(dir)?];
        Ok(folder
            .children
            .values()
            .map(|&id| {
                let node = &self.nodes[id];
                let path = self.path.join(&node.relative);
                let mut kind = model::file_kind(&path, node.dir);
                if node.encrypted {
                    kind.push_str("（已加密）");
                }
                Entry {
                    path,
                    name: node.name().to_string_lossy().into_owned(),
                    dir: node.dir,
                    hidden: false,
                    size: if node.dir { 0 } else { node.size },
                    modified: 0,
                    date: String::new(),
                    kind,
                }
            })
            .collect())
    }

    // Reader is sequential, including solid 7z archives. Never use a new
    // header as an output path; match it against the validated index first.
    fn advance(&self, reader: &mut Reader, id: usize) -> Result<(), String> {
        let member = reader.next()?.ok_or(CHANGED)?;
        let node = &self.nodes[id];
        if node.header.as_deref() != Some(member.name.as_str())
            || node.dir != member.dir
            || node.size != member.size
            || node.encrypted != member.encrypted
        {
            return Err(CHANGED.into());
        }
        Ok(())
    }

    pub fn preview(&self, path: &Path) -> Result<Vec<u8>, String> {
        let target = self.lookup(path)?;
        let node = &self.nodes[target];
        if node.dir {
            return Err("請選擇要預覽的檔案".into());
        }
        if node.encrypted {
            return Err(ENCRYPTED.into());
        }
        if node.size > PREVIEW_LIMIT {
            return Err("壓縮檔內的預覽上限為 32 MiB".into());
        }
        let _guard = self.guard()?;
        let mut reader = Reader::open(&self.path)?;
        for &id in &self.order {
            self.advance(&mut reader, id)?;
            if id == target {
                let mut bytes = Vec::new();
                bytes
                    .try_reserve_exact(node.size as usize)
                    .map_err(|_| "預覽記憶體不足")?;
                let count = reader.copy_to(&mut bytes, node.size)?;
                if count != node.size || bytes.len() as u64 != node.size {
                    return Err("壓縮檔內的資料長度不符".into());
                }
                return Ok(bytes);
            }
        }
        Err(CHANGED.into())
    }

    pub fn extract(
        &self,
        base: &Path,
        selected: &[PathBuf],
        dest: &Path,
    ) -> Result<Vec<PathBuf>, String> {
        let _guard = self.guard()?;
        let base_id = self.directory(base)?;
        let folder = &self.nodes[base_id];
        let mut roots = Vec::new();
        if selected.is_empty() {
            roots.extend(folder.children.values().copied());
        } else {
            for path in selected {
                let id = self.lookup(path)?;
                if self.nodes[id].relative.parent() != Some(folder.relative.as_path()) {
                    return Err("請選擇目前壓縮檔目錄下的直接子項目".into());
                }
                roots.push(id);
            }
        }
        if roots.is_empty() {
            return Ok(Vec::new());
        }
        let mut selected_nodes = vec![false; self.nodes.len()];
        let mut pending = roots.clone();
        let mut required = 0u64;
        while let Some(id) = pending.pop() {
            if std::mem::replace(&mut selected_nodes[id], true) {
                return Err("選取的解壓項目重複".into());
            }
            let node = &self.nodes[id];
            if node.encrypted {
                return Err(ENCRYPTED.into());
            }
            if !node.dir {
                required = required.checked_add(node.size).ok_or(TOO_LARGE)?;
            }
            pending.extend(node.children.values().copied());
        }

        if !dest.is_absolute() || dest.components().any(|c| matches!(c, Component::ParentDir)) {
            return Err("請選擇有效的解壓目的資料夾".into());
        }
        let _destination_guards = hold_destination(dest)?;
        let destination = fs::canonicalize(dest).map_err(|e| format!("無法存取解壓目的地：{e}"))?;
        let outputs: Vec<PathBuf> = roots
            .iter()
            .map(|&id| dest.join(self.nodes[id].name()))
            .collect();
        for output in &outputs {
            match fs::symlink_metadata(output) {
                Ok(_) => return Err(format!("已存在同名項目，不會覆寫：{}", output.display())),
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(format!("無法判斷目的地是否可用：{e}")),
            }
        }
        if model::disk_space(dest).is_some_and(|(free, _)| free < required) {
            return Err("目的磁碟可用空間不足".into());
        }
        let mut stage = Stage::create(&destination)?;
        self.unpack_into(&stage.path, folder, &selected_nodes)?;
        stage.publish(&destination, &outputs)?;
        Ok(outputs)
    }

    fn unpack_into(&self, stage: &Path, base: &Node, selected: &[bool]) -> Result<(), String> {
        let _stage_guard = pin_directory(stage)?;
        let mut folders = Vec::new();
        let output = |node: &Node| -> Result<PathBuf, String> {
            let path = node
                .relative
                .strip_prefix(&base.relative)
                .map_err(|_| INVALID)?;
            if path.as_os_str().is_empty() {
                return Err(INVALID.into());
            }
            Ok(stage.join(path))
        };
        // Parents precede their children even when created implicitly. Never
        // accept an existing directory, including a junction or an 8.3 alias.
        for (id, node) in self.nodes.iter().enumerate() {
            if selected[id] && node.dir {
                let path = output(node)?;
                fs::create_dir(&path)
                    .map_err(|e| format!("無法建立資料夾「{}」：{e}", node.relative.display()))?;
                folders.push(pin_directory(&path)?);
            }
        }
        let mut reader = Reader::open(&self.path)?;
        for &id in &self.order {
            self.advance(&mut reader, id)?;
            let node = &self.nodes[id];
            if !selected[id] || node.dir {
                continue;
            }
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .share_mode(0)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
                .open(output(node)?)
                .map_err(|e| format!("無法建立檔案「{}」：{e}", node.relative.display()))?;
            if reader.copy_to(&mut file, node.size)? != node.size {
                return Err(format!("解壓資料長度不符：{}", node.relative.display()));
            }
            file.flush().map_err(|e| format!("無法完成解壓寫入：{e}"))?;
        }
        if reader.next()?.is_some() {
            return Err(CHANGED.into());
        }
        Ok(())
    }
}

// Prevent a directory from being replaced by a link while it is in use.
fn pin_directory(path: &Path) -> Result<File, String> {
    let handle = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
        .map_err(|e| format!("無法開啟目的資料夾「{}」：{e}", path.display()))?;
    let meta = handle
        .metadata()
        .map_err(|e| format!("無法讀取目的資料夾資訊：{e}"))?;
    if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(format!(
            "解壓路徑不可經過連結或重新解析點：{}",
            path.display()
        ));
    }
    Ok(handle)
}

fn hold_destination(path: &Path) -> Result<Vec<File>, String> {
    let chain: Vec<_> = path.ancestors().collect();
    chain.into_iter().rev().map(pin_directory).collect()
}

// Keep the identity of each output pinned until the whole batch has been
// published. Rollback renames these exact objects, never a later replacement.
struct Publication {
    file: File,
    staged: PathBuf,
    target: PathBuf,
}

impl Publication {
    fn prepare(staged: PathBuf, target: PathBuf) -> Result<Self, String> {
        let file = OpenOptions::new()
            .access_mode(DELETE.0 | FILE_READ_ATTRIBUTES.0)
            .share_mode(FILE_SHARE_READ.0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(&staged)
            .map_err(|e| format!("無法移出解壓暫存項目：{e}"))?;
        let meta = file
            .metadata()
            .map_err(|e| format!("無法讀取解壓項目資訊：{e}"))?;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return Err(INVALID.into());
        }
        Ok(Self {
            file,
            staged,
            target,
        })
    }

    fn rename_to(&self, path: &Path) -> Result<(), String> {
        let name: Vec<u16> = path.as_os_str().encode_wide().collect();
        if name.len() >= 32767 || name.contains(&0) {
            return Err("解壓目的地路徑過長或無效".into());
        }
        let bytes = name.len() * size_of::<u16>();
        // FILE_RENAME_INFO has a variable-length UTF-16 tail. A zeroed,
        // pointer-aligned allocation leaves ReplaceIfExists false and the
        // root directory null for the absolute destination path.
        let len = size_of::<FILE_RENAME_INFO>() + bytes;
        let mut storage = vec![0usize; len.div_ceil(size_of::<usize>())];
        let info = storage.as_mut_ptr().cast::<FILE_RENAME_INFO>();
        unsafe {
            (*info).FileNameLength = bytes as u32;
            let tail = storage
                .as_mut_ptr()
                .cast::<u8>()
                .add(std::mem::offset_of!(FILE_RENAME_INFO, FileName))
                .cast::<u16>();
            std::ptr::copy_nonoverlapping(name.as_ptr(), tail, name.len());
            SetFileInformationByHandle(
                HANDLE(self.file.as_raw_handle()),
                FileRenameInfo,
                info.cast(),
                len as u32,
            )
        }
        .map_err(|e| format!("無法移到「{}」，不會覆寫既有項目：{e}", path.display()))
    }
}

struct Stage {
    path: PathBuf,
    committed: bool,
}

impl Stage {
    fn create(dest: &Path) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let tick = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        for _ in 0..32 {
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = dest.join(format!(
                ".alderflow-{:x}-{tick:x}-{serial:x}",
                std::process::id()
            ));
            match fs::create_dir(&path) {
                Ok(()) => {
                    return Ok(Self {
                        path,
                        committed: false,
                    });
                }
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("無法建立解壓暫存資料夾：{e}")),
            }
        }
        Err("無法取得獨立的解壓暫存資料夾".into())
    }

    fn publish(&mut self, destination: &Path, outputs: &[PathBuf]) -> Result<(), String> {
        let _pin = pin_directory(&self.path)?;
        let mut batch = Vec::with_capacity(outputs.len());
        for output in outputs {
            let name = output.file_name().ok_or(INVALID)?;
            batch.push(Publication::prepare(
                self.path.join(name),
                destination.join(name),
            )?);
        }
        for (index, current) in batch.iter().enumerate() {
            if let Err(mut error) = current.rename_to(&current.target) {
                for prior in batch[..index].iter().rev() {
                    if prior.rename_to(&prior.staged).is_err() {
                        error.push_str(&format!(
                            "。未能移回暫存，已保留「{}」",
                            prior.target.display()
                        ));
                    }
                }
                return Err(error);
            }
        }
        self.committed = true;
        Ok(())
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        // This directory was allocated exclusively by create_dir above.
        // No caller-provided destination is ever recursively removed.
        if self.committed {
            let _ = fs::remove_dir(&self.path);
        } else {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}
