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
        return Err("請選擇要比對的資料夾。".into());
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
            return Err(format!(
                "無法讀取比對範圍，請確認位置及排除設定。{}",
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
    match task {
        Task::Load => {
            if !file.exists() {
                return Ok(Output::Index(Catalog::default(), vec![], false));
            }
            c.stage("載入上次索引");
            let rows = db::load(&file, c)?;
            let index = Catalog::build(rows, c)?;
            c.check()?;
            let snapshots = db::snapshots(&file)?;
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
                return Err("請先選取磁碟或加入資料夾。".into());
            }
            fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
            let mut excluded = cfg.exclude.clone();
            excluded.push(folder.clone());
            // Preserve incremental updates even if "Update" was the first manual action.
            let previous = if data.rows.is_empty() && file.is_file() && checkpoint.is_file() {
                c.stage("準備增量更新，讀取上次索引");
                Some(db::load(&file, c)?)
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
            let catalog = Catalog::build(rows, c)?;
            c.check()?;
            db::save(&file, &catalog.rows, c)?;
            scan::commit(&checkpoint);
            Ok(Output::Index(catalog, db::snapshots(&file)?, true))
        }
        Task::Find => {
            if data.rows.is_empty() {
                return Err("請先選擇要比對的資料夾。".into());
            }
            if cfg.cross && cfg.scope.len() < 2 {
                return Err("跨資料夾比對至少要指定兩個範圍。".into());
            }
            if !missing_scope(cfg, data).is_empty() {
                return Err("部分比對範圍無法讀取，請檢查資料夾後重試。".into());
            }
            media_compare::find(data, cfg, &hash, c)?;
            Ok(Output::Dups)
        }
        Task::Compare | Task::Save => {
            if !file.exists() {
                return Err("尚無可比較的索引。".into());
            }
            c.stage("讀取容量快照");
            let diff = if matches!(task, Task::Save) {
                db::snapshot(&file)?;
                None
            } else {
                let from = start.ok_or("請選擇基準快照")?;
                if end.is_some_and(|e| e <= from) {
                    return Err("結束時間必須晚於基準快照。".into());
                }
                Some(Changes::build(db::changes(&file, from, end)?))
            };
            Ok(Output::History(db::snapshots(&file)?, diff))
        }
        Task::Clear => {
            if file.exists() {
                db::clear(&file)?;
            }
            db::features::clear(&folder)?;
            for p in [hash, checkpoint] {
                if let Err(e) = fs::remove_file(&p) {
                    if e.kind() != std::io::ErrorKind::NotFound {
                        return Err(e.to_string());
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
            c.stage("檢查整理清單與保留副本");
            let paths = space::validate_plan(data, dups, cfg, planned, c)?;
            let before = space::free_space(&paths);
            c.check()?;
            Ok(Output::Ready(paths, to, before, None))
        }
    }
}
