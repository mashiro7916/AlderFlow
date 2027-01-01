//! Shared local catalogue. Directory totals never overwrite the file records used
//! for identity checks, change tracking and subsequent incremental scans.
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub(crate) mod db;
pub(crate) mod duplicates;
pub mod fast_search;
mod progress;
pub(crate) mod scan;
pub mod search_data;
pub use progress::{Control, IndexStep};

#[derive(Clone, Default)]
pub struct MediaInfo {
    pub width: u32,
    pub height: u32,
    pub duration: f64,
    pub codec: String,
}

pub(crate) const DUPLICATE_ANALYSIS: bool = cfg!(feature = "duplicate-analysis");

pub(crate) fn search_available(text: &str) -> bool {
    DUPLICATE_ANALYSIS
        || !text.split_whitespace().any(|part| {
            part.split_once(':')
                .is_some_and(|(key, _)| key.eq_ignore_ascii_case("duplicate"))
        })
}

#[derive(Clone, Debug)]
pub struct Row {
    pub path: PathBuf,
    pub dir: bool,
    pub size: u64,
    pub allocated: u64,
    pub modified: u64,
    pub identity: Option<(u64, u64)>,
    pub links: u32,
    pub online: bool,
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub fn date(seconds: u64) -> String {
    if seconds == 0 {
        return "—".into();
    }
    crate::model::local_date(
        seconds
            .saturating_add(11644473600)
            .saturating_mul(10_000_000),
    )
}
pub fn category(p: &Path) -> &'static str {
    let ext = p
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" | "webp" | "gif" | "png" | "heic" | "bmp" | "tiff" | "tif" | "avif"
        | "svg" | "raw" | "dng" | "ico" | "psd" | "cr2" | "nef" => "圖片",
        "mp4" | "mkv" | "mov" | "webm" | "avi" | "wmv" | "m4v" | "flv" | "mts" | "mpeg" | "mpg" => {
            "影片"
        }
        "aac" | "wav" | "mp3" | "flac" | "ogg" | "m4a" | "wma" => "音樂",
        "zip" | "7z" | "rar" | "tgz" | "gz" | "bz2" | "xz" | "tar" | "zst" => "壓縮檔",
        "doc" | "docx" | "xls" | "xlsx" | "pdf" | "md" | "txt" | "ppt" | "pptx" | "csv"
        | "epub" | "rtf" | "odt" => "文件",
        "exe" | "msi" | "dll" | "pdb" | "obj" | "lib" | "rlib" | "rs" | "c" | "cpp" | "java"
        | "py" | "js" | "ts" | "html" | "cs" | "h" | "json" | "wasm" => "程式與開發",
        "iso" | "vhd" | "vhdx" | "vmdk" | "wim" | "img" | "vdi" => "磁碟映像",
        _ => "其他",
    }
}
pub fn ext(p: &Path) -> String {
    p.extension()
        .map(|x| x.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_else(|| "(無副檔名)".to_owned())
}
#[derive(Default, Clone, Copy)]
pub struct Totals {
    pub bytes: u64,
    pub logical: u64,
    pub files: u64,
    pub dirs: u64,
}
impl Totals {
    fn add(&mut self, v: Self) {
        self.bytes = self.bytes.saturating_add(v.bytes);
        self.logical = self.logical.saturating_add(v.logical);
        self.files += v.files;
        self.dirs += v.dirs;
    }
}

#[derive(Default)]
pub struct Catalog {
    pub revision: Option<i64>,
    pub stale: HashSet<PathBuf>,
    stale_rows: Vec<bool>,
    pub rows: Vec<Row>,
    pub totals: Vec<Totals>,
    pub grand: Totals,
    pub children: HashMap<usize, Vec<usize>>,
    pub roots: Vec<usize>,
    pub parents: Vec<Option<usize>>,
    pub types: BTreeMap<&'static str, Totals>,
    pub extensions: BTreeMap<&'static str, BTreeMap<String, Totals>>,
    names: Vec<String>,
    pub large: Vec<usize>,
    pub old: u64,
    pub old_files: Vec<usize>,
    pub empty_items: Vec<usize>,
}
pub(crate) fn in_stale(paths: &HashSet<PathBuf>, path: &Path) -> bool {
    !paths.is_empty() && scan::path_key(path).ancestors().any(|p| paths.contains(p))
}

pub(crate) fn stale_label() -> &'static str {
    crate::tr!("上次資料 · 請重新掃描", "前回の情報 · 再スキャンしてください", "Last known data · Rescan to refresh")
}

impl Catalog {
    pub fn is_stale(&self, id: usize) -> bool {
        self.stale_rows.get(id).copied().unwrap_or(false)
    }

    pub fn build(rows: Vec<Row>, c: &Control) -> Result<Self, String> {
        c.index_step("整理資料夾結構", rows.len(), IndexStep::Finalizing, None);
        let mut out = Self {
            stale: c.stale.lock().unwrap().clone(),
            ..Self::default()
        };
        let mut seen = HashSet::new();
        let dirs: HashMap<&Path, usize> = rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.dir)
            .map(|(i, r)| (r.path.as_path(), i))
            .collect();
        let threshold = now().saturating_sub(365 * 86400);
        for (i, r) in rows.iter().enumerate() {
            if i % 4096 == 0 {
                c.check()?;
                c.index_step(
                    "彙整容量與搜尋索引",
                    rows.len(),
                    IndexStep::Rows(i),
                    Some(&r.path),
                );
            }
            if !out.stale.is_empty() {
                out.stale_rows.push(in_stale(&out.stale, &r.path));
            }
            let parent = r.path.parent().and_then(|path| dirs.get(path).copied());
            out.parents.push(parent);
            if let Some(p) = parent {
                out.children.entry(p).or_default().push(i)
            } else {
                out.roots.push(i)
            }
            let count = !r.dir && (r.links <= 1 || r.identity.is_none_or(|id| seen.insert(id)));
            let t = Totals {
                bytes: if count { r.allocated } else { 0 },
                logical: r.size,
                files: (!r.dir) as u64,
                dirs: 0,
            };
            out.totals.push(t);
            out.names.push(
                r.path
                    .file_name()
                    .unwrap_or(r.path.as_os_str())
                    .to_string_lossy()
                    .to_lowercase(),
            );
            if !r.dir {
                if !out.is_stale(i) && r.modified > 0 && r.modified < threshold {
                    out.old = out.old.saturating_add(t.bytes);
                    out.old_files.push(i);
                }
                let cat = category(&r.path);
                out.types.entry(cat).or_default().add(t);
                out.extensions
                    .entry(cat)
                    .or_default()
                    .entry(ext(&r.path))
                    .or_default()
                    .add(t);
                if !out.is_stale(i) && r.size >= 100 * 1024 * 1024 {
                    out.large.push(i)
                }
            }
        }
        c.index_step("彙總資料夾容量", rows.len(), IndexStep::Finalizing, None);
        let mut order: Vec<_> = (0..rows.len()).collect();
        order.sort_unstable_by_key(|&i| std::cmp::Reverse(rows[i].path.as_os_str().len()));
        for (n, i) in order.into_iter().enumerate() {
            if n % 4096 == 0 {
                c.check()?;
            }
            let mut value = out.totals[i];
            // Descendants have already been counted. Zero-byte children do
            // not make their parent an empty directory.
            if !out.is_stale(i) && value.logical == 0 && value.files == (!rows[i].dir) as u64 && value.dirs == 0 {
                out.empty_items.push(i);
            }
            value.dirs += rows[i].dir as u64;
            if let Some(p) = out.parents[i] {
                out.totals[p].add(value)
            } else {
                out.grand.add(value)
            }
        }
        c.index_step("排序索引資料", rows.len(), IndexStep::Finalizing, None);
        for list in out
            .children
            .values_mut()
            .chain(std::iter::once(&mut out.roots))
        {
            if list.len() >= 4096 {
                c.check()?;
            }
            list.sort_unstable_by_key(|&i| std::cmp::Reverse(out.totals[i].bytes))
        }
        out.large
            .sort_unstable_by_key(|&i| std::cmp::Reverse(rows[i].size));
        out.old_files
            .sort_unstable_by_key(|&i| std::cmp::Reverse(out.totals[i].bytes));
        out.empty_items.sort_unstable();
        c.check()?;
        out.rows = rows;
        Ok(out)
    }
    pub fn members(&self, folder: Option<usize>) -> &[usize] {
        match folder {
            Some(i) => self.children.get(&i).map(Vec::as_slice).unwrap_or(&[]),
            None => &self.roots,
        }
    }
}

pub fn parse_size(s: &str) -> Option<u64> {
    let s = s.trim().to_ascii_lowercase();
    let n = s
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(s.len());
    let number: f64 = s[..n].parse().ok()?;
    let pow = match &s[n..] {
        "" | "b" => 0,
        "kb" | "k" | "kib" => 1,
        "mb" | "m" | "mib" => 2,
        "gb" | "g" | "gib" => 3,
        "tb" | "t" | "tib" => 4,
        _ => return None,
    };
    Some((number * 1024f64.powi(pow)) as u64)
}
#[derive(Default)]
pub struct Changes {
    pub files: Vec<(PathBuf, i64, bool)>,
    pub folders: Vec<(PathBuf, i64, bool)>,
    pub net: i64,
    pub added: u64,
    pub added_indices: Vec<usize>,
}
impl Changes {
    pub fn build(mut files: Vec<(PathBuf, i64, bool)>, c: &Control) -> Result<Self, String> {
        let mut grouped: HashMap<PathBuf, i64> = HashMap::new();
        let mut net = 0i64;
        let mut added = 0;
        for (i, (path, value, new)) in files.iter().enumerate() {
            if i % 2048 == 0 {
                c.check()?;
            }
            net = net.saturating_add(*value);
            if *new {
                added += 1;
            }
            if let Some(dir) = path.parent() {
                *grouped.entry(dir.to_owned()).or_default() += *value;
            }
        }
        let mut folders: Vec<_> = grouped.into_iter().map(|(p, v)| (p, v, false)).collect();
        for list in [&mut files, &mut folders] {
            c.check()?;
            list.sort_unstable_by_key(|x| std::cmp::Reverse(x.1))
        }
        let added_indices = files
            .iter()
            .enumerate()
            .filter_map(|(i, row)| row.2.then_some(i))
            .collect();
        c.check()?;
        Ok(Self {
            files,
            folders,
            added_indices,
            net,
            added,
        })
    }
}

#[derive(Clone, serde::Deserialize, serde::Serialize, Default)]
#[serde(default)]
pub struct Settings {
    pub compare: crate::media_compare::Rules,
    pub roots: Vec<PathBuf>,
    pub exclude: Vec<PathBuf>,
    pub protect: Vec<PathBuf>,
    pub prefer: Vec<PathBuf>,
    pub discard: Vec<PathBuf>,
    pub scope: Vec<PathBuf>,
    pub saved: Vec<String>,
    pub searches: Vec<search_data::Preset>,
    pub cross: bool,
    pub auto: bool,
    pub last: u64,
    pub target: u64,
    pub location: Option<PathBuf>,
    // Only index storage locations belong here. Scan roots are never uninstall targets.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub previous_index_locations: Vec<PathBuf>,
}
impl Settings {
    pub fn folder(&self) -> PathBuf {
        // Even if both versions select the same custom parent, each owns
        // its own database, snapshots and cache. Portable never uses overrides.
        if !crate::storage::portable() && let Some(parent) = &self.location {
            return parent.join(if crate::storage::installed() {
                "SpaceIndex"
            } else {
                "AlderFlowDev-SpaceIndex"
            });
        }
        crate::storage::device_dir()
            .expect("profile directory initialized at startup")
            .join("SpaceIndex")
    }
    pub fn protected(&self, p: &Path) -> bool {
        self.protect
            .iter()
            .any(|r| crate::space::duplicates::in_root(p, r))
            || std::env::var_os("SystemRoot")
                .is_some_and(|w| crate::space::duplicates::in_root(p, Path::new(&w)))
    }
    pub fn can_plan(&self, row: &Row) -> bool {
        !row.dir
            && !row.online
            && row.links <= 1
            && row.identity.is_some()
            && !self.protected(&row.path)
            && !crate::space::duplicates::excluded(&row.path)
            && !self
                .exclude
                .iter()
                .any(|dir| crate::space::duplicates::in_root(&row.path, dir))
    }
}

#[derive(Default, Clone)]
pub struct Duplicates {
    pub report: crate::media_compare::Report,
    pub groups: Vec<Vec<usize>>,
    pub mapped: Vec<(usize, usize)>,
    pub membership: HashMap<usize, usize>,
    pub potential: u64,
}
impl Duplicates {
    pub fn append(&mut self, group: Vec<usize>, data: &Catalog) {
        let n = self.groups.len();
        let (mut total, mut least) = (0u64, u64::MAX);
        for &i in &group {
            self.mapped.push((n, i));
            self.membership.insert(i, n);
            let size = if data.rows[i].links <= 1 {
                data.totals[i].bytes
            } else {
                0
            };
            total = total.saturating_add(size);
            least = least.min(size);
        }
        self.potential = self.potential.saturating_add(total.saturating_sub(least));
        self.groups.push(group);
    }
}

pub fn capacity(p: &Path) -> Option<(u64, u64)> {
    crate::model::disk_space(p)
}
pub fn free_space(paths: &[PathBuf]) -> BTreeMap<PathBuf, u64> {
    let mut result = BTreeMap::new();
    for p in paths {
        if let Some(root) = p.ancestors().last() {
            if !result.contains_key(root) {
                if let Some((free, _)) = capacity(root) {
                    result.insert(root.to_owned(), free);
                }
            }
        }
    }
    result
}

pub fn validate_plan(
    data: &Catalog,
    dups: &Duplicates,
    options: &Settings,
    selection: &[usize],
    control: &Control,
) -> Result<Vec<PathBuf>, String> {
    control.check()?;
    if selection.is_empty() {
        return Err(crate::tr!("請先選擇檔案", "ファイルを選択してください。", "Select files first.").into());
    }
    let mut selected = HashSet::with_capacity(selection.len());
    let mut paths = Vec::with_capacity(selection.len());
    for &i in selection {
        control.check()?;
        if !selected.insert(i) {
            continue;
        }
        let row = data.rows.get(i).ok_or(crate::tr!("整理清單已失效，請重新選取檔案。", "整理リストが古くなりました。ファイルを選択し直してください。", "The cleanup list is out of date. Select files again."))?;
        if data.is_stale(i) || !options.can_plan(row) {
            return Err(crate::tf!("受保護、排除或無法安全整理的項目，請先移出清單。{}", "保護対象、除外対象、または安全に処理できない項目をリストから外してください。{}", "Remove protected, excluded or unsafe items from the list first. {}",
                row.path.display()
            ));
        }
        paths.push(row.path.clone());
    }

    // A plan can mix manually chosen files with confirmed copies. Only the
    // exact subset is required to have byte evidence and a surviving keeper.
    // Use the groups themselves as the source of truth, even if an old
    // membership lookup was cleared during a results refresh.
    let mut exact = HashSet::new();
    for group in &dups.groups {
        control.check()?;
        for &id in group {
            if selected.remove(&id) {
                exact.insert(data.rows[id].path.clone());
            }
        }
    }
    if !exact.is_empty() {
        crate::space::duplicates::confirm(&data.rows, &dups.groups, &exact, control)?;
    }

    // Reopen general files with the same Windows no-recall, no-reparse,
    // identity, link-count, size and timestamp guard as media comparison.
    // No shell operation can start unless the whole selection succeeds.
    if !selected.is_empty() {
        control.stage("確認整理清單中的一般檔案");
        for id in selected {
            control.check()?;
            if dups.membership.contains_key(&id) {
                return Err(crate::tr!("重複檔案清單已失效，請重新比對。", "重複ファイルのリストが古くなりました。再度比較してください。", "The duplicate list is out of date. Compare again.").into());
            }
            let row = &data.rows[id];
            crate::space::duplicates::with_source(row, |_| Ok(()))
                .map_err(|e| format!("{}　{e}", row.path.display()))?;
        }
    }
    control.check()?;
    Ok(paths)
}

#[cfg(test)]
pub(crate) mod test_fixture {
    use std::sync::{Mutex, MutexGuard};

    // These tests exercise the same single analysis slot as the app. A scan
    // stages one checkpoint until commit, and duplicate checks consume the
    // most recent comparison. Keep both isolated for a fixture's lifetime.
    static ANALYSIS: Mutex<()> = Mutex::new(());

    pub(crate) struct Fixture {
        dir: tempfile::TempDir,
        _slot: MutexGuard<'static, ()>,
    }

    impl Fixture {
        pub(crate) fn new() -> Self {
            let slot = ANALYSIS.lock().unwrap_or_else(|err| err.into_inner());
            let exe = std::env::current_exe().expect("locate the test executable");
            let dir = tempfile::Builder::new()
                .prefix("alderflow-space-")
                .tempdir_in(exe.parent().expect("locate the test output directory"))
                .expect("create an isolated analysis test directory");
            Self { dir, _slot: slot }
        }

        pub(crate) fn path(&self) -> &std::path::Path {
            self.dir.path()
        }
    }
}

#[cfg(test)]
mod space_plan_test;
