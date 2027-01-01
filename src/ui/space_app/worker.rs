//! Background tasks operate on snapshots and return results without touching GPUI.
use super::cleanup::prepare_recycle;
use super::*;

pub(super) fn missing_scope(cfg: &Settings, data: &Catalog) -> Vec<PathBuf> {
    cfg.scope
        .iter()
        .filter(|path| {
            !data
                .rows
                .iter()
                .any(|row| row.dir && row.path.as_os_str().eq_ignore_ascii_case(path.as_os_str()))
        })
        .cloned()
        .collect()
}

// Freshly selected locations are indexed in memory for this session, without
// replacing the saved drive list, the NTFS checkpoint or historical snapshots.
fn scan_scope(cfg: &Settings, data: &Catalog, c: &Control) -> Result<Catalog, String> {
    let missing = missing_scope(cfg, data);
    if missing.is_empty() {
        return Err(crate::tr!("請選擇要比對的資料夾。", "比較するフォルダーを選択してください。", "Choose folders to compare.").into());
    }
    let mut excluded = cfg.exclude.clone();
    excluded.push(cfg.folder());
    let mut rows = scan::scan(
        &missing,
        &excluded,
        &[],
        c,
        &cfg.folder().join("scope-preview.json"),
    )?;
    for path in &missing {
        if !rows
            .iter()
            .any(|row| row.dir && row.path.as_os_str().eq_ignore_ascii_case(path.as_os_str()))
        {
            return Err(crate::tf!(
                "無法讀取比對範圍，請確認位置及排除設定。{}",
                "比較範囲を読み取れません。場所と除外設定を確認してください。{}",
                "Couldn’t read the comparison scope. Check the location and exclusions. {}",
                path.display()
            ));
        }
    }
    for (i, row) in data.rows.iter().enumerate() {
        if i % 2048 == 0 {
            c.check()?;
        }
        if !missing
            .iter()
            .any(|root| crate::space::duplicates::in_root(&row.path, root))
        {
            rows.push(row.clone());
        }
    }
    c.stale.lock().unwrap().extend(data.stale.iter().cloned());
    Catalog::build(rows, c)
}

pub(super) fn index_size(folder: &Path) -> u64 {
    [
        "catalog.sqlite3",
        "catalog.sqlite3-wal",
        "catalog.sqlite3-shm",
        "hashes.bin",
        "media.sqlite3",
        "media.sqlite3-journal",
        "journal.json",
    ]
    .iter()
    .filter_map(|name| fs::metadata(folder.join(name)).ok())
    .map(|m| m.len())
    .sum::<u64>()
}

pub(super) fn run(
    task: Task,
    c: &Control,
    cfg: &Settings,
    data: &Catalog,
    dups: &Duplicates,
    planned: &[usize],
    start: Option<u64>,
    end: Option<u64>,
) -> Result<Output, String> {
    let folder = cfg.folder();
    let file = folder.join("catalog.sqlite3");
    let hash = folder.join("hashes.bin");
    let checkpoint = folder.join("journal.json");
    c.check()?;
    match task {
        Task::Load => {
            if !file.exists() {
                return Ok(Output::Index(Catalog::default(), vec![], false));
            }
            c.stage(crate::tr!("載入上次索引", "前回のインデックスを読み込み中", "Loading the previous index"));
            let (rows, rev) = db::load(&file, c)?;
            let mut index = Catalog::build(rows, c)?;
            index.revision = Some(rev);
            c.check()?;
            let snapshots = db::snapshots(&file, c)?;
            c.check()?;
            Ok(Output::Index(index, snapshots, false))
        }
        Task::ScopeScan => {
            let catalog = scan_scope(cfg, data, c)?;
            c.check()?;
            Ok(Output::Index(catalog, Vec::new(), false))
        }
        Task::Scan => {
            if cfg.roots.is_empty() {
                return Err(crate::tr!(
                    "請先選取磁碟或加入資料夾。",
                    "先にドライブを選択するか、フォルダーを追加してください。",
                    "Select a drive or add a folder first."
                ).into());
            }
            fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
            let mut excluded = cfg.exclude.clone();
            excluded.push(folder.clone());
            // Another window may have refreshed the shared index since this
            // panel loaded it. Recover unreadable subtrees from durable rows,
            // even when no USN checkpoint exists.
            let previous = if file.try_exists().map_err(|e| e.to_string())?
                && !db::revision_matches(&file, data.revision)?
            {
                c.stage("準備增量更新，讀取上次索引");
                Some(db::load(&file, c)?.0)
            } else {
                None
            };
            let rows = scan::scan(
                &cfg.roots,
                &excluded,
                previous.as_deref().unwrap_or(&data.rows),
                c,
                &checkpoint,
            )?;
            drop(previous);
            c.check()?;
            let mut catalog = Catalog::build(rows, c)?;
            c.check()?;
            let (ids, rev) = db::save(&file, &catalog.rows, c)?;
            catalog.revision = Some(rev);
            scan::commit(&checkpoint);
            Ok(Output::Index(catalog, ids, true))
        }
        Task::Find => {
            if data.rows.is_empty() {
                return Err(crate::tr!("請先選擇要比對的資料夾。", "先に比較するフォルダーを選択してください。", "Choose folders to compare first.").into());
            }
            if cfg.cross && cfg.scope.len() < 2 {
                return Err(crate::tr!(
                    "跨資料夾比對至少要指定兩個範圍。",
                    "フォルダー間の比較には 2 つ以上の範囲を指定してください。",
                    "Select at least two locations to compare across folders."
                ).into());
            }
            if !missing_scope(cfg, data).is_empty() {
                return Err(crate::tr!(
                    "部分比對範圍無法讀取，請檢查資料夾後重試。",
                    "比較範囲の一部を読み取れません。フォルダーを確認して再試行してください。",
                    "Some comparison locations couldn’t be read. Check the folders and try again."
                ).into());
            }
            media_compare::find(data, cfg, &hash, c)?;
            Ok(Output::Dups)
        }
        Task::Compare | Task::Save => {
            if !file.exists() {
                return Err(crate::tr!("尚無可比較的索引。", "比較できるインデックスがまだありません。", "No index is available to compare yet.").into());
            }
            c.stage(crate::tr!("讀取容量快照", "容量のスナップショットを読み込み中", "Loading usage snapshots"));
            if matches!(task, Task::Save) {
                return Ok(Output::History(db::snapshot(&file, c)?, None));
            }
            let diff = {
                let from = start.ok_or(crate::tr!("請選擇基準快照", "基準のスナップショットを選択してください", "Select a baseline snapshot"))?;
                if end.is_some_and(|e| e <= from) {
                    return Err(crate::tr!(
                        "結束時間必須晚於基準快照。",
                        "終了時刻は基準のスナップショットより後にしてください。",
                        "The end time must be later than the baseline snapshot."
                    ).into());
                }
                Some(Changes::build(db::changes(&file, from, end, c)?, c)?)
            };
            Ok(Output::History(db::snapshots(&file, c)?, diff))
        }
        Task::Clear => {
            db::clear(&file, c)?;
            // Deletion is durable now. Report cache failures separately,
            // and still reset the panel to match the database on disk.
            c.stage(crate::tr!("索引已清除，正在移除快取", "削除完了。キャッシュを削除中", "Index cleared. Removing caches"));
            if let Err(e) = db::features::clear(&folder) {
                c.warnings.lock().unwrap().push(e);
            }
            for p in [hash, checkpoint] {
                if let Err(e) = fs::remove_file(&p) {
                    if e.kind() != std::io::ErrorKind::NotFound {
                        c.warnings.lock().unwrap().push(format!("{} · {e}", p.display()));
                    }
                }
            }
            Ok(Output::Cleared)
        }
        Task::RecycleOne(target, other) => {
            let path = prepare_recycle(target, other, data, dups, cfg, planned, c)?;
            Ok(Output::Ready(
                vec![path],
                None,
                BTreeMap::new(),
                Some(target),
            ))
        }
        Task::Organize(to) => {
            c.stage(crate::tr!("檢查整理清單與保留副本", "整理リストと残すコピーを確認中", "Checking the cleanup list and retained copies"));
            let paths = space::validate_plan(data, dups, cfg, planned, c)?;
            let before = space::free_space(&paths);
            c.check()?;
            Ok(Output::Ready(paths, to, before, None))
        }
    }
}
