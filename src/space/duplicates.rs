//! Exact duplicate detection. Only the dedicated hash cache is writable.
//! A matching digest narrows the candidates; byte comparison decides equality.

use crate::media_compare::{Kind, Rules};
use crate::space::{Control, Row};
use rayon::prelude::*;
use std::{
    collections::{HashMap, HashSet},
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    mem::size_of,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
use windows::Win32::{
    Foundation::{HANDLE, NTSTATUS},
    Security::Cryptography::{
        BCRYPT_HASH_HANDLE, BCRYPT_SHA256_ALG_HANDLE, BCryptCreateHash, BCryptDestroyHash,
        BCryptFinishHash, BCryptHashData,
    },
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DEVICE, FILE_ATTRIBUTE_DIRECTORY,
        FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
        FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_UNPINNED,
        FILE_BASIC_INFO, FILE_FLAG_OPEN_NO_RECALL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        FileBasicInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
    },
};

const CHUNK: usize = 256 * 1024;
const SAMPLE: u64 = 16 * 1024;
const MAGIC: &[u8; 8] = b"AFDUPS01";
const UNSAFE_ATTRIBUTES: u32 = FILE_ATTRIBUTE_DEVICE.0
    | FILE_ATTRIBUTE_DIRECTORY.0
    | FILE_ATTRIBUTE_OFFLINE.0
    | FILE_ATTRIBUTE_REPARSE_POINT.0
    | FILE_ATTRIBUTE_RECALL_ON_OPEN.0
    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0
    | FILE_ATTRIBUTE_UNPINNED.0;

type Digest = [u8; 32];
// Volume, file index, size, creation, last write and change time (100 ns ticks).
type Key = [u64; 6];
type Cache = HashMap<Key, (Digest, Digest)>;
type Evidence = HashMap<PathBuf, (Key, Digest)>;

// Row timestamps have second precision. Keep the exact evidence for the last
// completed result in memory so cleanup cannot trust a stale or edited disk cache.
static LAST: LazyLock<Mutex<Arc<Evidence>>> =
    LazyLock::new(|| Mutex::new(Arc::new(HashMap::new())));

#[derive(Clone, Copy)]
struct Candidate {
    index: usize,
    root: usize,
    key: Key,
}

pub(crate) fn in_root(path: &Path, root: &Path) -> bool {
    path.starts_with(root)
        || path
            .ancestors()
            .any(|p| p.as_os_str().eq_ignore_ascii_case(root.as_os_str()))
}

pub(crate) fn excluded(path: &Path) -> bool {
    path.components().any(|c| {
        let name = c.as_os_str();
        name.eq_ignore_ascii_case(OsStr::new("Windows"))
            || name.eq_ignore_ascii_case(OsStr::new("$Recycle.Bin"))
            || name.eq_ignore_ascii_case(OsStr::new("RECYCLER"))
            || name.eq_ignore_ascii_case(OsStr::new("OneDrive"))
            || name
                .as_encoded_bytes()
                .get(..11)
                .is_some_and(|s| s.eq_ignore_ascii_case(b"OneDrive - "))
    })
}

fn eligible(group: &[Candidate], cross_only: bool) -> bool {
    group.len() >= 2 && (!cross_only || group.iter().any(|c| c.root != group[0].root))
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "檔案已變更、為雲端佔位檔或無法確認身分",
    )
}

fn file_key(file: &File) -> io::Result<Key> {
    let h = HANDLE(file.as_raw_handle());
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let mut basic = FILE_BASIC_INFO::default();
    unsafe {
        GetFileInformationByHandle(h, &mut info).map_err(|e| io::Error::other(e.to_string()))?;
        GetFileInformationByHandleEx(
            h,
            FileBasicInfo,
            (&raw mut basic).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        )
        .map_err(|e| io::Error::other(e.to_string()))?;
    }
    let id = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    if (info.dwFileAttributes | basic.FileAttributes) & UNSAFE_ATTRIBUTES != 0
        || id == 0
        || info.nNumberOfLinks != 1
    {
        return Err(invalid());
    }
    Ok([
        u64::from(info.dwVolumeSerialNumber),
        id,
        (u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow),
        basic.CreationTime as u64,
        basic.LastWriteTime as u64,
        basic.ChangeTime as u64,
    ])
}

fn open(row: &Row, expected: Option<Key>) -> io::Result<(File, Key)> {
    if row.dir
        || row.online
        || row.links > 1
        || !row.path.is_absolute()
        || fs::symlink_metadata(&row.path)?.file_attributes() & UNSAFE_ATTRIBUTES != 0
    {
        return Err(invalid());
    }
    // Refuse shared writers/deleters and never follow a final reparse point.
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0 | FILE_FLAG_OPEN_NO_RECALL.0)
        .open(&row.path)?;
    let key = file_key(&file)?;
    let modified = key[4].saturating_sub(116_444_736_000_000_000) / 10_000_000;
    if row.size != key[2]
        || row.modified != modified
        || row.identity.is_some_and(|id| id != (key[0], key[1]))
        || expected.is_some_and(|old| old != key)
    {
        return Err(invalid());
    }
    Ok((file, key))
}

pub(crate) fn with_source<T>(
    row: &Row,
    read: impl FnOnce(&Path) -> Result<T, String>,
) -> Result<T, String> {
    with_source_key(row, |path, _| read(path))
}

pub(crate) fn with_source_key<T>(
    row: &Row,
    read: impl FnOnce(&Path, [u64; 6]) -> Result<T, String>,
) -> Result<T, String> {
    let (file, key) = open(row, None).map_err(|e| format!("無法安全讀取或索引已過期。{e}"))?;
    let content = read(&row.path, key)?;
    unchanged(&file, key).map_err(|_| "讀取期間檔案已改變，請更新索引。".to_owned())?;
    Ok(content)
}

fn unchanged(file: &File, key: Key) -> io::Result<()> {
    if file_key(file)? == key {
        Ok(())
    } else {
        Err(invalid())
    }
}

struct Sha(BCRYPT_HASH_HANDLE);

fn status(code: NTSTATUS) -> Result<(), String> {
    if code.is_ok() {
        Ok(())
    } else {
        Err(format!("Windows SHA-256 失敗（0x{:08X}）", code.0))
    }
}

impl Sha {
    fn start() -> Result<Self, String> {
        let mut hash = BCRYPT_HASH_HANDLE::default();
        unsafe {
            status(BCryptCreateHash(
                BCRYPT_SHA256_ALG_HANDLE,
                &mut hash,
                None,
                None,
                0,
            ))?;
        }
        Ok(Self(hash))
    }

    fn append(&self, bytes: &[u8]) -> Result<(), String> {
        unsafe { status(BCryptHashData(self.0, bytes, 0)) }
    }

    fn finish(self) -> Result<Digest, String> {
        let mut digest = [0; 32];
        unsafe {
            status(BCryptFinishHash(self.0, &mut digest, 0))?;
        }
        Ok(digest)
    }
}

impl Drop for Sha {
    fn drop(&mut self) {
        unsafe {
            let _ = BCryptDestroyHash(self.0);
        }
    }
}

enum Failure {
    Read(io::Error),
    Stop(String),
}

impl From<io::Error> for Failure {
    fn from(e: io::Error) -> Self {
        Self::Read(e)
    }
}

impl From<String> for Failure {
    fn from(e: String) -> Self {
        Self::Stop(e)
    }
}

fn optional<T>(r: Result<T, Failure>, control: &Control) -> Result<Option<T>, String> {
    match r {
        Ok(value) => Ok(Some(value)),
        Err(Failure::Stop(e)) => Err(e),
        Err(Failure::Read(_)) => {
            control.skip();
            Ok(None)
        }
    }
}

struct Reader<'a> {
    control: &'a Control,
    files: u64,
    bytes: u64,
    left: Vec<u8>,
    right: Vec<u8>,
}

impl<'a> Reader<'a> {
    fn new(control: &'a Control) -> Self {
        Self {
            control,
            files: 0,
            bytes: 0,
            left: vec![0; CHUNK],
            right: vec![0; CHUNK],
        }
    }

    fn report(&mut self, path: &Path, bytes: u64) {
        self.bytes = self.bytes.saturating_add(bytes);
        if self.control.is_comparing() {
            if let Ok(mut stat) = self.control.status.lock() {
                stat.2 = stat.2.saturating_add(bytes);
                if stat.3 != path {
                    stat.3 = path.to_owned();
                }
            }
        } else {
            self.control.progress(self.files, self.bytes, path);
        }
    }

    fn hash(
        &mut self,
        file: &mut File,
        row: &Row,
        key: Key,
        sample: bool,
    ) -> Result<Digest, Failure> {
        let hash = Sha::start()?;
        let short = sample && row.size > 2 * SAMPLE;
        let mut remaining = if short { 2 * SAMPLE } else { row.size };
        while remaining > 0 {
            self.control.check()?;
            if short && remaining == SAMPLE {
                file.seek(SeekFrom::Start(row.size - SAMPLE))?;
            }
            let len = remaining.min(if short { SAMPLE } else { CHUNK as u64 }) as usize;
            file.read_exact(&mut self.left[..len])?;
            hash.append(&self.left[..len])?;
            self.report(&row.path, len as u64);
            remaining -= len as u64;
        }
        unchanged(file, key)?;
        Ok(hash.finish()?)
    }

    fn equal(&mut self, a: &mut File, b: &mut File, row: &Row, key: Key) -> Result<bool, Failure> {
        a.rewind()?;
        b.rewind()?;
        let mut remaining = row.size;
        while remaining > 0 {
            self.control.check()?;
            let len = remaining.min(CHUNK as u64) as usize;
            a.read_exact(&mut self.left[..len])?;
            b.read_exact(&mut self.right[..len])?;
            self.report(&row.path, 2 * len as u64);
            if self.left[..len] != self.right[..len] {
                return Ok(false);
            }
            remaining -= len as u64;
        }
        unchanged(b, key)?;
        Ok(true)
    }
}

// Records contain no filenames and have a fixed width. Ignore a truncated cache.
fn load_cache(path: &Path, control: &Control) -> Result<Cache, Failure> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_NO_RECALL.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    let meta = file.metadata()?;
    if meta.file_attributes() & UNSAFE_ATTRIBUTES != 0
        || meta.len() < 8
        || (meta.len() - 8) % 112 != 0
    {
        return Ok(Cache::new());
    }
    let mut reader = BufReader::new(file);
    let mut header = [0; 8];
    reader.read_exact(&mut header)?;
    if &header != MAGIC {
        return Ok(Cache::new());
    }
    let mut out = Cache::new();
    for i in 0..(meta.len() - 8) / 112 {
        if i % 256 == 0 {
            control.check()?;
        }
        let mut key = [0; 6];
        for part in &mut key {
            let mut bytes = [0; 8];
            reader.read_exact(&mut bytes)?;
            *part = u64::from_le_bytes(bytes);
        }
        let mut sample = [0; 32];
        let mut full = [0; 32];
        reader.read_exact(&mut sample)?;
        reader.read_exact(&mut full)?;
        out.insert(key, (sample, full));
    }
    Ok(out)
}

fn save_cache(path: &Path, entries: &Cache, control: &Control) -> Result<(), Failure> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let parent = path.parent().ok_or_else(invalid)?;
    fs::create_dir_all(parent)?;
    let id = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{}.{}.tmp", std::process::id(), id));
    let temp = PathBuf::from(name);
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let write = || -> Result<(), Failure> {
        let mut writer = BufWriter::new(file);
        writer.write_all(MAGIC)?;
        for (i, (key, (sample, full))) in entries.iter().enumerate() {
            if i % 256 == 0 {
                control.check()?;
            }
            for part in key {
                writer.write_all(&part.to_le_bytes())?;
            }
            writer.write_all(sample)?;
            writer.write_all(full)?;
        }
        writer.flush()?;
        drop(writer);
        control.check()?;
        fs::rename(&temp, path)?;
        Ok(())
    };
    let result = write();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

pub fn find(
    rows: &[Row],
    scope: &[PathBuf],
    exclude: &[PathBuf],
    cross_only: bool,
    cache: &Path,
    rules: &Rules,
    extensions: &crate::media_compare::Extensions,
    control: &Control,
) -> Result<Vec<Vec<usize>>, String> {
    if !cache.is_absolute() || cache.file_name().is_none() {
        return Err("雜湊快取路徑無效".into());
    }
    control.stage("依檔案大小分組");
    let mut sizes: HashMap<(Kind, u64), Vec<(usize, usize)>> = HashMap::new();
    let mut roots: Vec<_> = scope.iter().enumerate().collect();
    // Use the most specific matching scope. Repeated or nested roots must
    // not make a single directory count as two different sources.
    roots.sort_by_key(|(_, path)| std::cmp::Reverse(path.components().count()));
    for (index, row) in rows.iter().enumerate() {
        if index % 256 == 0 {
            control.check()?;
        }
        if row.dir
            || !extensions.allows(&row.path)
            || row.path.as_os_str().eq_ignore_ascii_case(cache.as_os_str())
        {
            continue;
        }
        let root = if roots.is_empty() {
            0
        } else if let Some(&(root, _)) = roots.iter().find(|(_, path)| in_root(&row.path, path)) {
            root
        } else {
            continue;
        };
        if excluded(&row.path) || exclude.iter().any(|p| in_root(&row.path, p)) {
            continue;
        }
        if row.online || row.links > 1 {
            control.skip();
            continue;
        }
        let kind = Kind::of(&row.path);
        if rules.accepts(kind) {
            sizes
                .entry((kind, row.size))
                .or_default()
                .push((index, root));
        }
    }

    // Parallelize independent size buckets, publish each byte-confirmed group
    // immediately, and keep per-thread read buffers bounded.
    sizes.retain(|_, g| g.len() > 1 && (!cross_only || g.iter().any(|r| r.1 != g[0].1)));
    let total = sizes.values().map(Vec::len).sum();
    let old = match load_cache(cache, control) {
        Ok(records) => records,
        Err(Failure::Read(_)) => Cache::new(),
        Err(Failure::Stop(e)) => return Err(e),
    };
    let combined = Mutex::new((Cache::new(), Evidence::new(), Vec::new()));
    control.phase("檔案取樣、SHA-256 與逐位元組比對", total);
    let mut buckets: Vec<_> = sizes.into_iter().collect();
    buckets.sort_unstable_by_key(|((_, size), _)| *size);
    buckets.into_par_iter().try_for_each_init(
        || Reader::new(control),
        |reader, ((_, size), group)| -> Result<(), String> {
            control.check()?;
            let mut samples: HashMap<Digest, Vec<Candidate>> = HashMap::new();
            let mut identities = HashSet::new();
            for &(index, root) in &group {
                control.check()?;
                let row = &rows[index];
                let Ok((mut file, key)) = open(row, None) else {
                    control.skip();
                    continue;
                };
                if !identities.insert((key[0], key[1])) {
                    continue;
                }
                let Some(sample) = optional(reader.hash(&mut file, row, key, true), control)?
                else {
                    continue;
                };
                samples
                    .entry(sample)
                    .or_default()
                    .push(Candidate { index, root, key });
            }
            let mut fresh = Cache::new();
            let mut hashes: HashMap<Digest, Vec<Candidate>> = HashMap::new();
            for (sample, candidates) in samples {
                if !eligible(&candidates, cross_only) {
                    continue;
                }
                for c in candidates {
                    control.check()?;
                    let row = &rows[c.index];
                    let digest = if size <= SAMPLE * 2 {
                        sample
                    } else if let Some((_, full)) = old
                        .get(&c.key)
                        .copied()
                        .filter(|(cached, _)| *cached == sample && c.key[5] != 0)
                    {
                        full
                    } else {
                        let Ok((mut file, _)) = open(row, Some(c.key)) else {
                            control.skip();
                            continue;
                        };
                        let Some(full) =
                            optional(reader.hash(&mut file, row, c.key, false), control)?
                        else {
                            continue;
                        };
                        full
                    };
                    if size > SAMPLE * 2 && c.key[5] != 0 {
                        fresh.insert(c.key, (sample, digest));
                    }
                    hashes.entry(digest).or_default().push(c);
                }
            }
            let mut groups = Vec::new();
            let mut evidence = Evidence::new();
            for (digest, mut pending) in hashes {
                // Partition even a colliding hash bucket by its actual contents.
                while eligible(&pending, cross_only) {
                    control.check()?;
                    let first = pending.pop().unwrap();
                    let Ok((mut base, _)) = open(&rows[first.index], Some(first.key)) else {
                        control.skip();
                        continue;
                    };
                    let mut matches = vec![first];
                    let mut different = Vec::new();
                    for c in pending.drain(..) {
                        control.check()?;
                        let row = &rows[c.index];
                        let Ok((mut file, _)) = open(row, Some(c.key)) else {
                            control.skip();
                            continue;
                        };
                        match optional(reader.equal(&mut base, &mut file, row, c.key), control)? {
                            Some(true) => matches.push(c),
                            Some(false) => {
                                // Avoid perpetuating inconsistent cache data.
                                fresh.remove(&first.key);
                                fresh.remove(&c.key);
                                different.push(c);
                            }
                            None => {}
                        }
                    }
                    pending = different;
                    if !eligible(&matches, cross_only) {
                        continue;
                    }
                    if unchanged(&base, first.key).is_err() {
                        control.skip();
                        continue;
                    }
                    let mut indices = Vec::with_capacity(matches.len());
                    for c in matches {
                        evidence.insert(rows[c.index].path.clone(), (c.key, digest));
                        indices.push(c.index);
                    }
                    indices.sort_unstable();
                    control.emit(crate::media_compare::Delta::Exact(indices.clone()));
                    groups.push(indices);
                }
            }
            for &(i, _) in &group {
                control.advance(&rows[i].path);
            }
            let mut all = combined.lock().unwrap();
            all.0.extend(fresh);
            all.1.extend(evidence);
            all.2.extend(groups);
            Ok(())
        },
    )?;
    let (fresh, evidence, mut groups) = combined.into_inner().unwrap();
    control.check()?;
    groups.sort_unstable_by_key(|g| (std::cmp::Reverse(rows[g[0]].size), g[0]));
    // Cache failures must not discard byte-confirmed results.
    if !fresh.is_empty() {
        optional(save_cache(cache, &fresh, control), control)?;
    }
    control.check()?;
    *LAST.lock().map_err(|_| "無法保存比對狀態")? = Arc::new(evidence);
    Ok(groups)
}

fn describe(e: Failure, path: &Path) -> String {
    match e {
        Failure::Stop(reason) => reason,
        Failure::Read(error) => format!("無法確認 {}：{error}", path.display()),
    }
}

/// Read-only guard immediately before cleanup. No cache access or filesystem writes.
pub fn confirm(
    rows: &[Row],
    groups: &[Vec<usize>],
    selected: &HashSet<PathBuf>,
    control: &Control,
) -> Result<(), String> {
    control.check()?;
    if selected.is_empty() {
        return Err("請先選取要整理的重複檔案".into());
    }
    let evidence = LAST.lock().map_err(|_| "無法取得比對狀態")?.clone();
    let mut pending = selected.clone();
    let mut reader = Reader::new(control);
    control.stage("整理前確認重複檔案");
    for group in groups {
        control.check()?;
        let mut touched = false;
        let mut keep = None;
        for &index in group {
            let row = rows.get(index).ok_or("重複檔案清單已失效，請重新比對")?;
            if selected.contains(&row.path) {
                touched = true;
                if !pending.remove(&row.path) {
                    return Err("重複檔案清單有重疊，請重新比對".into());
                }
            } else {
                keep = Some(index);
            }
        }
        if !touched {
            continue;
        }
        let keep = keep.ok_or("每組重複檔案至少要保留一份，請取消勾選其中一份")?;
        let keeper = &rows[keep];
        let &(key, digest) = evidence
            .get(&keeper.path)
            .ok_or("保留檔案的比對狀態已失效，請重新比對")?;
        let (mut base, _) = open(keeper, Some(key))
            .map_err(|e| format!("無法確認保留檔案 {}：{e}", keeper.path.display()))?;
        reader.files += 1;
        if reader
            .hash(&mut base, keeper, key, false)
            .map_err(|e| describe(e, &keeper.path))?
            != digest
        {
            return Err(format!(
                "保留檔案已變更，已停止整理：{}",
                keeper.path.display()
            ));
        }
        let mut ids = HashSet::from([(key[0], key[1])]);
        for &index in group {
            if index == keep {
                continue;
            }
            control.check()?;
            let row = &rows[index];
            let &(other, hash) = evidence
                .get(&row.path)
                .ok_or("檔案比對狀態已失效，請重新比對")?;
            if hash != digest || other[2] != key[2] || !ids.insert((other[0], other[1])) {
                return Err("檔案內容或身分不符，請重新比對".into());
            }
            let (mut file, _) = open(row, Some(other))
                .map_err(|e| format!("無法確認 {}：{e}", row.path.display()))?;
            reader.files += 1;
            if !reader
                .equal(&mut base, &mut file, row, other)
                .map_err(|e| describe(e, &row.path))?
            {
                return Err(format!(
                    "檔案內容已不同，已停止整理：{}",
                    row.path.display()
                ));
            }
        }
        unchanged(&base, key).map_err(|e| format!("保留檔案已變更：{e}"))?;
    }
    if !pending.is_empty() {
        return Err("所選項目不在重複檔案清單中，請重新比對".into());
    }
    control.check()
}
