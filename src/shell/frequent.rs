//! Read Windows' per-application automatic Jump Lists without resolving shortcuts.
//! Their counters describe shell interactions, not a complete history of opens.
use std::{
    cmp::Reverse,
    collections::BTreeMap,
    ffi::OsString,
    fs::{self, File},
    io::{self, Read},
    os::windows::ffi::OsStringExt,
    path::{Component, Path, PathBuf, Prefix},
};
use windows::{
    Win32::{
        Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY,
        System::Com::{
            CoTaskMemFree, IStream, STATFLAG_NONAME, STATSTG, STGM_READ, STGM_SHARE_EXCLUSIVE,
            StructuredStorage::{CreateILockBytesOnHGlobal, IStorage, StgOpenStorageOnILockBytes},
        },
        UI::Shell::{FOLDERID_Recent, KF_FLAG_DONT_VERIFY, SHGetKnownFolderPath},
    },
    core::{HSTRING, w},
};

#[derive(Clone)]
pub(crate) struct FrequentFile {
    pub path: PathBuf,
    pub count: u32,
}

pub(crate) fn path_key(path: &Path) -> String {
    let key = path.to_string_lossy().replace('/', "\\").to_lowercase();
    if let Some(unc) = key.strip_prefix(r"\\?\unc\") {
        return format!(r"\\{unc}");
    }
    key.strip_prefix(r"\\?\").unwrap_or(&key).to_owned()
}

// A sorted map supplies the final tie-breaker for equal counts and times.
type Ranking = BTreeMap<String, (FrequentFile, u64)>;
const MAX_BYTES: usize = 32 * 1024 * 1024;

pub(crate) fn ranked_files() -> Result<Vec<FrequentFile>, ()> {
    let _apartment = super::Apartment::enter().map_err(|_| ())?;
    let recent = unsafe { SHGetKnownFolderPath(&FOLDERID_Recent, KF_FLAG_DONT_VERIFY, None) }
        .map_err(|_| ())?;
    let root = unsafe {
        let path = PathBuf::from(OsString::from_wide(recent.as_wide()));
        CoTaskMemFree(Some(recent.0.cast()));
        path
    };
    let lists = match fs::read_dir(root.join("AutomaticDestinations")) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(()),
    };
    let mut ranking = Ranking::new();
    let mut found = false;
    let mut readable = false;
    for entry in lists.flatten() {
        let path = entry.path();
        if !path.extension().and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("automaticDestinations-ms"))
            || !entry.file_type().is_ok_and(|kind| kind.is_file())
        {
            continue;
        }
        found = true;
        // A list can be replaced or locked by its owner during this read.
        readable |= read_list(&path, &mut ranking).is_some();
    }
    if found && !readable && ranking.is_empty() {
        return Err(());
    }
    let mut rows: Vec<_> = ranking.into_values().collect();
    rows.sort_by_key(|(file, when)| Reverse((file.count, *when)));
    Ok(rows.into_iter().map(|(file, _)| file).collect())
}

// Give Structured Storage an isolated snapshot. Exclusive access here applies
// only to our memory buffer; Windows can continue updating the original list.
fn snapshot(path: &Path) -> Option<IStorage> {
    let mut data = Vec::new();
    File::open(path).ok()?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut data).ok()?;
    if !(512..=MAX_BYTES).contains(&data.len()) {
        return None;
    }
    // Some writers omit the unused tail of the last compound-file sector.
    let sector = match u16::from_le_bytes([data[30], data[31]]) {
        9 => 512,
        12 => 4096,
        _ => return None,
    };
    data.resize(data.len().next_multiple_of(sector), 0);
    unsafe {
        let bytes = CreateILockBytesOnHGlobal(None, true).ok()?;
        let mut written = 0;
        bytes.WriteAt(0, data.as_ptr().cast(), data.len() as u32, Some(&mut written)).ok()?;
        if written as usize != data.len() {
            return None;
        }
        StgOpenStorageOnILockBytes(&bytes, None, STGM_READ | STGM_SHARE_EXCLUSIVE, None, None).ok()
    }
}

fn read_exact(stream: &IStream, buffer: &mut [u8]) -> Option<()> {
    let mut read = 0;
    unsafe {
        stream.Read(buffer.as_mut_ptr().cast(), buffer.len() as u32, Some(&mut read)).ok().ok()?;
    }
    (read as usize == buffer.len()).then_some(())
}

fn attributes(storage: &IStorage, id: u32) -> Option<u32> {
    let name = HSTRING::from(format!("{id:x}").as_str());
    let stream = unsafe { storage.OpenStream(&name, None, STGM_READ | STGM_SHARE_EXCLUSIVE, 0) }.ok()?;
    let mut header = [0; 28];
    read_exact(&stream, &mut header)?;
    // The embedded Shell Link stores the target's original file attributes.
    if u32_at(&header, 0)? != 0x4c {
        return None;
    }
    u32_at(&header, 24).filter(|&attrs| attrs != 0)
}

fn is_file(storage: &IStorage, id: u32, path: &Path) -> bool {
    if !path.is_absolute() || path.file_name().is_none() {
        return false;
    }
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    if !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::UNC(..)) {
        return false;
    }
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
    if ["lnk", "url", "website"].iter().any(|s| ext.eq_ignore_ascii_case(s)) {
        return false;
    }
    match attributes(storage, id) {
        Some(attrs) => attrs & FILE_ATTRIBUTE_DIRECTORY.0 == 0,
        // Keep plausible files when no attributes are available. Do not stat
        // the target: it can be a network share, cloud placeholder or WSL path.
        None => (1..=14).contains(&ext.len()) && ext.bytes().all(|b| b.is_ascii_alphanumeric()),
    }
}

fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(offset..offset + 4)?.try_into().ok()?))
}

fn read_list(path: &Path, ranking: &mut Ranking) -> Option<()> {
    let storage = snapshot(path)?;
    let stream = unsafe {
        storage.OpenStream(w!("DestList"), None, STGM_READ | STGM_SHARE_EXCLUSIVE, 0)
    }.ok()?;
    let mut stat = STATSTG::default();
    unsafe { stream.Stat(&mut stat, STATFLAG_NONAME) }.ok()?;
    if stat.cbSize == 0 {
        return Some(());
    }
    if stat.cbSize > MAX_BYTES as u64 {
        return None;
    }
    let mut data = vec![0; stat.cbSize as usize];
    read_exact(&stream, &mut data)?;
    // The original v1 layout has no corresponding interaction count.
    match u32_at(&data, 0)? {
        2 | 3 | 4 | 6 => {}
        _ => return None,
    }
    let mut rest = data.get(32..)?;
    for _ in 0..u32_at(&data, 4)? {
        let entry = rest.get(..130)?;
        let units = u16::from_le_bytes([entry[128], entry[129]]) as usize;
        let name = rest.get(130..130 + units * 2)?;
        let extra = rest.get(130 + units * 2..)?;
        rest = extra.get(4 + u32_at(extra, 0)? as usize..)?;

        let count = u32_at(entry, 116)?;
        if count == 0 || count > i32::MAX as u32 {
            continue;
        }
        let utf16: Vec<_> = name.chunks_exact(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect();
        let Ok(text) = String::from_utf16(&utf16) else { continue };
        let text = text.trim_end_matches('\0');
        let path = Path::new(text);
        if text.contains('\0') || !is_file(&storage, u32_at(entry, 88)?, path) {
            continue;
        }

        let when = u64::from_le_bytes(entry[100..108].try_into().ok()?);
        let key = path_key(path);
        // A shell action can appear in several app lists. Never sum those counts.
        if ranking.get(&key).is_none_or(|(prev, t)| (count, when) > (prev.count, *t)) {
            ranking.insert(key, (FrequentFile { path: path.to_owned(), count }, when));
        }
    }
    Some(())
}
