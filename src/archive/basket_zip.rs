use crc32fast::Hasher;
use flate2::{Compression, write::DeflateEncoder};
use std::{
    collections::{HashMap, VecDeque},
    fs::{self, File, OpenOptions},
    io::{self, BufWriter, Read, Seek, SeekFrom, Write},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};
use windows::{
    Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS, FILETIME, SYSTEMTIME},
        Storage::FileSystem::{
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, MoveFileW,
        },
        System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
    },
    core::{HRESULT, PCWSTR},
};

const MAX_ENTRIES: usize = u16::MAX as usize - 1;
const UTF8: u16 = 1 << 11;
const VERSION: u16 = 20;
fn size_limit() -> &'static str {
    crate::tr!(
        "超過一般 ZIP 的大小上限，單一檔案與壓縮檔均須小於 4 GiB（不支援 ZIP64）",
        "通常の ZIP のサイズ上限を超えています。各ファイルと ZIP 全体は 4 GiB 未満にしてください（ZIP64 非対応）",
        "ZIP size limit exceeded. Each file and the archive must be under 4 GiB. ZIP64 is unsupported."
    )
}

fn count_limit() -> &'static str {
    crate::tr!(
        "超過一般 ZIP 的項目上限，檔案與資料夾合計最多 65,534 項（不支援 ZIP64）",
        "通常の ZIP の項目数はファイルとフォルダー合計で最大 65,534 件です（ZIP64 非対応）",
        "ZIP files can contain up to 65,534 files and folders in total. ZIP64 is unsupported."
    )
}


struct Member {
    source: PathBuf,
    name: String,
    dir: bool,
    stamp: u32,
    offset: u32,
    crc: u32,
    compressed: u32,
    original: u32,
}

impl Member {
    fn method(&self) -> u16 {
        if self.dir { 0 } else { 8 }
    }
}

fn dos_stamp(ticks: u64) -> u32 {
    let time = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    // ZIP stores local wall time to the nearest two seconds.
    unsafe {
        if FileTimeToSystemTime(&time, &mut utc).is_err()
            || SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_err()
            || !(1980..=2107).contains(&local.wYear)
        {
            return 0x0021_0000; // 1980-01-01
        }
    }
    let date = ((local.wYear - 1980) << 9) | (local.wMonth << 5) | local.wDay;
    let time = (local.wHour << 11) | (local.wMinute << 5) | (local.wSecond / 2);
    (u32::from(date) << 16) | u32::from(time)
}

// Use one namespace for file and directory names. Duplicate roots only need
// a suffix in the archive, so their source paths stay untouched.
fn unique_name(used: &mut HashMap<String, usize>, prefix: &str, leaf: &str, dir: bool) -> String {
    let original = format!("{prefix}{leaf}");
    let key = original.to_uppercase();
    let Some(next) = used.get(&key).copied() else {
        used.insert(key, 2);
        return original;
    };
    let (stem, ext) = match leaf.rfind('.') {
        Some(i) if i > 0 && !dir => leaf.split_at(i),
        _ => (leaf, ""),
    };
    let mut n = next;
    loop {
        let candidate = format!("{prefix}{stem} ({n}){ext}");
        let candidate_key = candidate.to_uppercase();
        n += 1;
        if !used.contains_key(&candidate_key) {
            used.insert(candidate_key, 2);
            used.insert(key, n);
            return candidate;
        }
    }
}

fn collect(items: Vec<PathBuf>) -> Result<(Vec<Member>, usize), String> {
    if items.is_empty() {
        return Err(crate::tr!(
            "暫存籃是空的，請先加入檔案或資料夾",
            "バスケットが空です。ファイルかフォルダーを追加してください",
            "The basket is empty. Add files or folders first."
        ).into());
    }
    let mut pending: VecDeque<_> = items.into_iter().map(|p| (p, String::new())).collect();
    let mut members = Vec::new();
    let mut used = HashMap::new();
    let mut skipped = 0;
    while let Some((source, prefix)) = pending.pop_front() {
        let meta = fs::symlink_metadata(&source)
            .map_err(|err| crate::tf!("無法讀取「{}」：{err}", "「{}」を読み取れません。{err}", "Couldn’t read “{}”. {err}", source.display()))?;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            if prefix.is_empty() {
                return Err(crate::tf!(
                    "「{}」是連結或重新解析點，請改選實際來源",
                    "「{}」はリンクまたは再解析ポイントです。実際の参照先を選んでください",
                    "“{}” is a link or reparse point. Choose the actual source.",
                    source.display()
                ));
            }
            skipped += 1;
            continue;
        }
        if members.len() >= MAX_ENTRIES {
            return Err(count_limit().into());
        }
        if !meta.is_dir() && meta.len() >= u64::from(u32::MAX) {
            return Err(crate::tf!("「{}」{}", "「{}」が{}", "“{}” — {}", source.display(), size_limit()));
        }
        let leaf = source
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty() && !s.contains(['/', '\\', ':', '\0']))
            .ok_or_else(|| crate::tf!(
                "無法使用此 ZIP 項目名稱：「{}」",
                "ZIP の項目名として「{}」は使用できません",
                "Invalid ZIP entry name “{}”"
            , source.display()))?;
        let mut name = unique_name(&mut used, &prefix, leaf, meta.is_dir());
        if meta.is_dir() {
            name.push('/');
        }
        if name.len() > usize::from(u16::MAX) {
            return Err(crate::tf!("ZIP 內的路徑過長：「{}」", "ZIP 内のパス「{}」が長すぎます", "Path in ZIP is too long. “{}”", source.display()));
        }
        if meta.is_dir() {
            let children = fs::read_dir(&source)
                .map_err(|err| crate::tf!(
                    "無法開啟資料夾「{}」：{err}",
                    "フォルダー「{}」を開けません。{err}",
                    "Couldn’t open folder “{}”. {err}"
                , source.display()))?;
            for child in children {
                let child =
                    child.map_err(|err| crate::tf!(
                        "無法列舉「{}」：{err}",
                        "「{}」の内容を一覧表示できません。{err}",
                        "Couldn’t list the contents of “{}”. {err}"
                    , source.display()))?;
                if child
                    .file_type()
                    .map_err(|err| err.to_string())?
                    .is_symlink()
                {
                    skipped += 1;
                    continue;
                }
                if members.len() + pending.len() + 1 >= MAX_ENTRIES {
                    return Err(count_limit().into());
                }
                pending.push_back((child.path(), name.clone()));
            }
        }
        members.push(Member {
            source,
            name,
            dir: meta.is_dir(),
            stamp: dos_stamp(meta.last_write_time()),
            offset: 0,
            crc: 0,
            compressed: 0,
            original: 0,
        });
    }
    Ok((members, skipped))
}

fn zip32(value: u64) -> io::Result<u32> {
    if value >= u64::from(u32::MAX) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, size_limit()));
    }
    Ok(value as u32)
}

trait ZipOutput: Write {
    fn word(&mut self, value: u16) -> io::Result<()> {
        self.write_all(&value.to_le_bytes())
    }
    fn dword(&mut self, value: u32) -> io::Result<()> {
        self.write_all(&value.to_le_bytes())
    }
    fn sizes(&mut self, member: &Member) -> io::Result<()> {
        self.dword(member.crc)?;
        self.dword(member.compressed)?;
        self.dword(member.original)
    }
    fn header(&mut self, member: &Member) -> io::Result<()> {
        self.word(VERSION)?;
        self.word(UTF8)?;
        self.word(member.method())?;
        self.dword(member.stamp)?;
        self.sizes(member)?;
        self.word(member.name.len() as u16)?;
        self.word(0) // No extra fields.
    }
}
impl<W: Write> ZipOutput for W {}

fn write_member(
    output: &mut BufWriter<File>,
    member: &mut Member,
    buffer: &mut [u8],
) -> io::Result<()> {
    member.offset = zip32(output.stream_position()?)?;
    output.dword(0x0403_4b50)?;
    output.header(member)?;
    output.write_all(member.name.as_bytes())?;
    if member.dir {
        return Ok(());
    }

    let mut input = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(&member.source)?;
    let meta = input.metadata()?;
    if meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            crate::tr!(
                "壓縮期間來源已變更為資料夾或連結",
                "圧縮中に元の項目がフォルダーまたはリンクに変わりました",
                "The source became a folder or link during compression"
            ),
        ));
    }
    zip32(meta.len())?;
    let start = output.stream_position()?;
    let mut encoder = DeflateEncoder::new(&mut *output, Compression::default());
    let mut hash = Hasher::new();
    let mut count = 0_u64;
    loop {
        let read = input.read(buffer)?;
        if read == 0 {
            break;
        }
        count += read as u64;
        zip32(count)?;
        hash.update(&buffer[..read]);
        encoder.write_all(&buffer[..read])?;
    }
    encoder.finish()?;
    let end = output.stream_position()?;
    zip32(end)?;
    member.crc = hash.finalize();
    member.original = zip32(count)?;
    member.compressed = zip32(end - start)?;
    // Backpatch the local header with the actual sizes instead of relying on
    // data descriptors or retaining the compressed contents in memory.
    output.seek(SeekFrom::Start(u64::from(member.offset) + 14))?;
    output.sizes(member)?;
    output.seek(SeekFrom::Start(end))?;
    Ok(())
}

fn finish(output: &mut BufWriter<File>, members: &[Member]) -> io::Result<()> {
    let start = zip32(output.stream_position()?)?;
    for member in members {
        output.dword(0x0201_4b50)?;
        output.word(VERSION)?;
        output.header(member)?;
        output.word(0)?; // Comment length
        output.word(0)?; // Disk number
        output.word(0)?; // Internal attributes
        output.dword(if member.dir { 0x10 } else { 0x20 })?;
        output.dword(member.offset)?;
        output.write_all(member.name.as_bytes())?;
    }
    let end = output.stream_position()?;
    zip32(end + 22)?;
    output.dword(0x0605_4b50)?;
    output.word(0)?;
    output.word(0)?;
    output.word(members.len() as u16)?;
    output.word(members.len() as u16)?;
    output.dword(zip32(end - u64::from(start))?)?;
    output.dword(start)?;
    output.word(0)?;
    output.flush()?;
    output.get_ref().sync_all()
}

fn temporary(dir: &Path) -> Result<(PathBuf, File), String> {
    let pid = std::process::id();
    for n in 1_u64.. {
        let path = dir.join(format!(".AlderFlow_{pid}_{n}.part"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(&path)
        {
            Ok(file) => return Ok((path, file)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(crate::tf!(
                "無法在「{}」建立壓縮檔：{err}",
                "「{}」に圧縮ファイルを作成できません。{err}",
                "Couldn’t create an archive in “{}”. {err}"
            , dir.display())),
        }
    }
    unreachable!()
}

fn publish(part: &Path, dir: &Path) -> Result<String, String> {
    let wide = |path: &Path| -> Vec<u16> {
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    };
    let from = wide(part);
    for n in 1_u64.. {
        let name = format!("AlderFlow_{n:03}.zip");
        let dest = dir.join(&name);
        let to = wide(&dest);
        // Same-directory MoveFileW never replaces an existing file, including
        // one another background job creates while this archive is written.
        match unsafe { MoveFileW(PCWSTR(from.as_ptr()), PCWSTR(to.as_ptr())) } {
            Ok(()) => return Ok(name),
            Err(err)
                if err.code() == HRESULT::from_win32(ERROR_ALREADY_EXISTS.0)
                    || err.code() == HRESULT::from_win32(ERROR_FILE_EXISTS.0) =>
            {
                continue;
            }
            Err(err) => return Err(crate::tf!("無法儲存「{}」：{err}", "「{}」を保存できません。{err}", "Couldn’t save “{}”. {err}", dest.display())),
        }
    }
    unreachable!()
}

pub fn create(items: Vec<PathBuf>, dest_dir: PathBuf) -> Result<(String, PathBuf), String> {
    // Complete enumeration before creating any output, including when the
    // destination is itself inside a directory from the basket.
    let (mut members, skipped) = collect(items)?;
    let (part, file) = temporary(&dest_dir)?;
    let result = (|| {
        let mut output = BufWriter::with_capacity(128 * 1024, file);
        let mut buffer = vec![0_u8; 128 * 1024];
        for member in &mut members {
            write_member(&mut output, member, &mut buffer)
                .map_err(|err| crate::tf!("壓縮「{}」失敗：{err}", "「{}」を圧縮できません。{err}", "Couldn’t compress “{}”. {err}", member.source.display()))?;
        }
        finish(&mut output, &members).map_err(|err| crate::tf!(
            "無法完成 ZIP：{err}",
            "ZIP の作成を完了できません。{err}",
            "Couldn’t finish creating the ZIP. {err}"
        ))?;
        drop(output);
        publish(&part, &dest_dir)
    })();
    match result {
        Ok(name) => {
            let mut message = crate::tf!(
                "已建立 {name}，共 {} 個項目",
                "{name} を作成しました（合計 {} 項目）",
                "Created {name} · Total items {}"
            , members.len());
            if skipped > 0 {
                message.push_str(&crate::tf!(
                    "，略過 {skipped} 個連結或重新解析點",
                    "。リンクまたは再解析ポイントを {skipped} 件スキップしました",
                    " · Links or reparse points skipped {skipped}"
                ));
            }
            Ok((message, dest_dir.join(name)))
        }
        Err(reason) => match fs::remove_file(&part) {
            Ok(()) => Err(reason),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Err(reason),
            Err(err) => Err(crate::tf!(
                "{reason}。無法移除暫存檔「{}」：{err}",
                "{reason}。一時ファイル「{}」を削除できません。{err}",
                "{reason} Couldn’t remove temporary file “{}”. {err}",
                part.display()
            )),
        },
    }
}
