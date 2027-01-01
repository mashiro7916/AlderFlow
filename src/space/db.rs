//! SQLite stores one row per file version. A snapshot is just a revision number.
//! Paths are blobs of Windows UTF-16 code units, including unpaired surrogates.
use crate::space::{Control, IndexStep, Row};
use std::{
    collections::HashSet,
    ffi::{CStr, CString, OsString, c_char, c_int, c_void},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    ptr,
    time::{SystemTime, UNIX_EPOCH},
};

type Result<T> = std::result::Result<T, String>;
type Handle = *mut c_void;
type ExecCallback =
    unsafe extern "C" fn(Handle, c_int, *mut *mut c_char, *mut *mut c_char) -> c_int;

#[link(name = "winsqlite3", kind = "raw-dylib")]
unsafe extern "C" {
    fn sqlite3_open16(name: *const c_void, db: *mut Handle) -> c_int;
    fn sqlite3_close(db: Handle) -> c_int;
    fn sqlite3_busy_timeout(db: Handle, ms: c_int) -> c_int;
    fn sqlite3_errmsg(db: Handle) -> *const c_char;
    fn sqlite3_exec(
        db: Handle,
        sql: *const c_char,
        callback: Option<ExecCallback>,
        ctx: Handle,
        err: *mut *mut c_char,
    ) -> c_int;
    fn sqlite3_prepare_v2(
        db: Handle,
        sql: *const c_char,
        len: c_int,
        stmt: *mut Handle,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_step(stmt: Handle) -> c_int;
    fn sqlite3_reset(stmt: Handle) -> c_int;
    fn sqlite3_finalize(stmt: Handle) -> c_int;
    fn sqlite3_bind_int64(stmt: Handle, index: c_int, value: i64) -> c_int;
    fn sqlite3_bind_null(stmt: Handle, index: c_int) -> c_int;
    fn sqlite3_bind_blob(
        stmt: Handle,
        index: c_int,
        value: *const c_void,
        bytes: c_int,
        destructor: *const c_void,
    ) -> c_int;
    fn sqlite3_column_value(stmt: Handle, col: c_int) -> Handle;
    fn sqlite3_bind_value(stmt: Handle, index: c_int, value: Handle) -> c_int;
    fn sqlite3_column_int64(stmt: Handle, col: c_int) -> i64;
    fn sqlite3_column_type(stmt: Handle, col: c_int) -> c_int;
    fn sqlite3_column_blob(stmt: Handle, col: c_int) -> *const c_void;
    fn sqlite3_column_bytes(stmt: Handle, col: c_int) -> c_int;
    fn sqlite3_changes(db: Handle) -> c_int;
    fn sqlite3_progress_handler(
        db: Handle,
        steps: c_int,
        callback: Option<unsafe extern "C" fn(Handle) -> c_int>,
        ctx: Handle,
    );
}

const APP_ID: i64 = 0x414C4453;
const SCHEMA: &str = "
    PRAGMA application_id = 0x414C4453;
    PRAGMA user_version = 1;
    CREATE TABLE af_state (singleton INTEGER PRIMARY KEY CHECK(singleton=1), rev INTEGER NOT NULL);
    INSERT INTO af_state VALUES (1,0);
    CREATE TABLE af_versions (
        seq INTEGER PRIMARY KEY, path BLOB NOT NULL, is_dir INTEGER NOT NULL,
        size INTEGER NOT NULL, allocated INTEGER NOT NULL, modified INTEGER NOT NULL,
        volume INTEGER, file_id INTEGER, links INTEGER NOT NULL, online INTEGER NOT NULL,
        born INTEGER NOT NULL, dead INTEGER
    );
    CREATE UNIQUE INDEX af_live ON af_versions(path) WHERE dead IS NULL;
    CREATE INDEX af_dead ON af_versions(dead) WHERE dead IS NOT NULL;
    CREATE INDEX af_born ON af_versions(born) WHERE is_dir=0;
    CREATE INDEX af_identity ON af_versions(volume,file_id,born) WHERE is_dir=0 AND volume IS NOT NULL;
    CREATE INDEX af_no_id ON af_versions(path,born) WHERE is_dir=0 AND volume IS NULL;
    CREATE TABLE af_marks (id INTEGER PRIMARY KEY, rev INTEGER NOT NULL, auto_day TEXT UNIQUE);
    CREATE INDEX af_mark_rev ON af_marks(rev);
";
// Some Windows SQLite builds return NULL for the localtime / utc modifiers.
// Keep the daily key and 30-calendar-day retention boundary on the same clock.
fn snapshot_calendar() -> Result<(String, i64)> {
    use windows::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        System::{
            SystemInformation::GetLocalTime,
            Time::{FileTimeToSystemTime, SystemTimeToFileTime, TzSpecificLocalTimeToSystemTime},
        },
    };
    fn ticks(time: &SYSTEMTIME) -> Result<u64> {
        let mut value = FILETIME::default();
        unsafe { SystemTimeToFileTime(time, &mut value) }.map_err(|e| e.to_string())?;
        Ok((u64::from(value.dwHighDateTime) << 32) | u64::from(value.dwLowDateTime))
    }
    let today = unsafe { GetLocalTime() };
    let key = format!("{:04}-{:02}-{:02}", today.wYear, today.wMonth, today.wDay);
    let midnight = SYSTEMTIME {
        wYear: today.wYear,
        wMonth: today.wMonth,
        wDay: today.wDay,
        ..Default::default()
    };
    // Subtract days in the local calendar before converting the boundary to UTC.
    let past = ticks(&midnight)?
        .checked_sub(29 * 86400 * 10_000_000)
        .ok_or(crate::tr!("本機日期超出可用範圍", "日付が範囲外です。", "Local date is out of range."))?;
    let wall = FILETIME {
        dwLowDateTime: past as u32,
        dwHighDateTime: (past >> 32) as u32,
    };
    let mut local = SYSTEMTIME::default();
    let mut utc = SYSTEMTIME::default();
    unsafe {
        FileTimeToSystemTime(&wall, &mut local).map_err(|e| e.to_string())?;
        TzSpecificLocalTimeToSystemTime(None, &local, &mut utc).map_err(|e| e.to_string())?;
    }
    let cutoff = (ticks(&utc)? / 10_000) as i64 - 11_644_473_600_000;
    Ok((key, cutoff))
}

struct Db(Handle);
struct Statement<'a> {
    db: &'a Db,
    raw: Handle,
}

impl Drop for Db {
    fn drop(&mut self) {
        unsafe {
            sqlite3_close(self.0);
        }
    }
}

impl Drop for Statement<'_> {
    fn drop(&mut self) {
        unsafe {
            sqlite3_finalize(self.raw);
        }
    }
}

impl Db {
    fn connect(path: &Path, create: bool) -> Result<Self> {
        if !path.is_absolute() {
            return Err(crate::tr!("空間索引需要完整的資料庫路徑", "データベースの絶対パスが必要です。", "The disk index requires an absolute database path.").into());
        }
        if create {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| crate::tf!("無法建立索引目錄：{e}", "インデックスのフォルダーを作成できません。{e}", "Cannot create the index folder. {e}"))?;
            }
        } else if !exists(path)? {
            return Err(crate::tr!("尚未建立空間索引", "インデックスは未作成です。", "No disk index yet.").into());
        }
        let mut name: Vec<_> = path.as_os_str().encode_wide().collect();
        if name.contains(&0) {
            return Err(crate::tr!("空間索引路徑無效", "インデックスのパスが無効です。", "Invalid disk index path.").into());
        }
        name.push(0);
        let mut raw = ptr::null_mut();
        let rc = unsafe { sqlite3_open16(name.as_ptr().cast(), &mut raw) };
        if raw.is_null() {
            return Err(crate::tf!("無法開啟空間索引（SQLite {rc}）", "インデックスを開けません（SQLite {rc}）。", "Cannot open the disk index (SQLite {rc})."));
        }
        let db = Self(raw);
        db.check(rc)?;
        db.check(unsafe { sqlite3_busy_timeout(raw, 5000) })?;
        db.exec("PRAGMA trusted_schema=OFF;")?;
        Ok(db)
    }

    fn open(path: &Path, create: bool) -> Result<Self> {
        let db = Self::connect(path, create)?;
        if create && db.scalar("PRAGMA application_id")? == 0 {
            db.transaction(true, || {
                if db.scalar("PRAGMA application_id")? == 0
                    && db.scalar("SELECT count(*) FROM sqlite_master")? == 0
                    && db.scalar("PRAGMA user_version")? == 0
                {
                    db.exec(SCHEMA)?;
                }
                Ok(())
            })?;
        }
        if db.scalar("PRAGMA application_id")? != APP_ID
            || db.scalar("PRAGMA user_version")? != 1
            || db.scalar(
                "SELECT count(*) FROM sqlite_master WHERE type IN ('trigger','view')
                         OR (type='table' AND name NOT IN ('af_state','af_marks','af_versions')
                             AND name NOT GLOB 'sqlite_*')",
            )? != 0
        {
            return Err(crate::tr!("資料庫不是支援的 AlderFlow 空間索引，已停止操作", "対応していないインデックスのため、操作を中止しました。", "Unsupported AlderFlow disk index. Operation stopped.").into());
        }
        Ok(db)
    }

    fn error(&self) -> String {
        let msg = unsafe { CStr::from_ptr(sqlite3_errmsg(self.0)) };
        crate::tf!("空間索引：{}", "インデックスのエラー：{}", "Disk index error: {}", msg.to_string_lossy())
    }

    fn check(&self, code: c_int) -> Result<()> {
        if code == 0 { Ok(()) } else { Err(self.error()) }
    }

    fn exec(&self, sql: &str) -> Result<()> {
        let sql = CString::new(sql).map_err(|e| e.to_string())?;
        self.check(unsafe {
            sqlite3_exec(self.0, sql.as_ptr(), None, ptr::null_mut(), ptr::null_mut())
        })
    }

    fn prepare(&self, sql: &str) -> Result<Statement<'_>> {
        let sql = CString::new(sql).map_err(|e| e.to_string())?;
        let mut raw = ptr::null_mut();
        self.check(unsafe {
            sqlite3_prepare_v2(self.0, sql.as_ptr(), -1, &mut raw, ptr::null_mut())
        })?;
        if raw.is_null() {
            return Err(crate::tr!("空的索引查詢", "インデックスのクエリが空です。", "Empty index query.").into());
        }
        Ok(Statement { db: self, raw })
    }

    fn scalar(&self, sql: &str) -> Result<i64> {
        let mut q = self.prepare(sql)?;
        if !q.step()? {
            return Err(crate::tr!("找不到空間索引狀態", "インデックスの状態が不明です。", "Index status unavailable.").into());
        }
        Ok(q.int(0))
    }

    fn transaction<T>(&self, write: bool, action: impl FnOnce() -> Result<T>) -> Result<T> {
        self.exec(if write { "BEGIN IMMEDIATE" } else { "BEGIN" })?;
        let outcome = action().and_then(|value| {
            self.exec("COMMIT")?;
            Ok(value)
        });
        if outcome.is_err() {
            let _ = self.exec("ROLLBACK");
        }
        outcome
    }
}

impl Statement<'_> {
    fn step(&mut self) -> Result<bool> {
        match unsafe { sqlite3_step(self.raw) } {
            100 => Ok(true),
            101 => Ok(false),
            _ => Err(self.db.error()),
        }
    }

    fn reset(&mut self) -> Result<()> {
        self.db.check(unsafe { sqlite3_reset(self.raw) })
    }

    fn run(&mut self) -> Result<()> {
        if self.step()? {
            return Err(crate::tr!("空間索引寫入結果異常", "インデックスの書き込み結果が不正です。", "Unexpected index write result.").into());
        }
        self.reset()
    }

    fn bind(&mut self, n: c_int, value: i64) -> Result<()> {
        self.db
            .check(unsafe { sqlite3_bind_int64(self.raw, n, value) })
    }

    fn bind_path(&mut self, wide: &[u16]) -> Result<()> {
        let bytes = c_int::try_from(std::mem::size_of_val(wide)).map_err(|_| crate::tr!("檔案路徑過長", "ファイルパスが長すぎます。", "File path too long."))?;
        // SQLITE_TRANSIENT copies the blob before returning, so the buffer can be reused.
        self.db.check(unsafe {
            sqlite3_bind_blob(
                self.raw,
                1,
                wide.as_ptr().cast(),
                bytes,
                (-1isize) as *const c_void,
            )
        })
    }

    fn int(&self, n: c_int) -> i64 {
        unsafe { sqlite3_column_int64(self.raw, n) }
    }

    fn identity(&self) -> Option<(u64, u64)> {
        if unsafe { sqlite3_column_type(self.raw, 5) == 5 || sqlite3_column_type(self.raw, 6) == 5 }
        {
            None
        } else {
            Some((self.int(5) as u64, self.int(6) as u64))
        }
    }

    fn matches(&self, row: &Row) -> bool {
        (self.int(1) != 0) == row.dir
            && self.int(2) as u64 == row.size
            && self.int(3) as u64 == row.allocated
            && self.int(4) as u64 == row.modified
            && self.identity() == row.identity
            && self.int(7) as u32 == row.links
            && (self.int(8) != 0) == row.online
    }

    fn row(&self) -> Result<Row> {
        let raw = unsafe { sqlite3_column_blob(self.raw, 0) };
        let bytes = unsafe { sqlite3_column_bytes(self.raw, 0) };
        if raw.is_null() || !(2..=65536).contains(&bytes) || bytes % 2 != 0 {
            return Err(crate::tr!("索引中的檔案路徑無效", "インデックス内のパスが無効です。", "Invalid file path in the index.").into());
        }
        let data = unsafe { std::slice::from_raw_parts(raw.cast::<u8>(), bytes as usize) };
        let wide: Vec<_> = data
            .chunks_exact(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect();
        if wide.contains(&0) {
            return Err(crate::tr!("索引中的檔案路徑含有空字元", "インデックス内のパスにヌル文字があります。", "An indexed path contains a null character.").into());
        }
        Ok(Row {
            path: PathBuf::from(OsString::from_wide(&wide)),
            dir: self.int(1) != 0,
            size: self.int(2) as u64,
            allocated: self.int(3) as u64,
            modified: self.int(4) as u64,
            identity: self.identity(),
            links: self.int(7) as u32,
            online: self.int(8) != 0,
        })
    }

    fn insert(&mut self, wide: &[u16], row: &Row, rev: i64) -> Result<()> {
        self.bind_path(wide)?;
        self.bind(2, row.dir as i64)?;
        self.bind(3, row.size as i64)?;
        self.bind(4, row.allocated as i64)?;
        self.bind(5, row.modified as i64)?;
        if let Some((volume, id)) = row.identity {
            self.bind(6, volume as i64)?;
            self.bind(7, id as i64)?;
        } else {
            self.db.check(unsafe { sqlite3_bind_null(self.raw, 6) })?;
            self.db.check(unsafe { sqlite3_bind_null(self.raw, 7) })?;
        }
        self.bind(8, row.links as i64)?;
        self.bind(9, row.online as i64)?;
        self.bind(10, rev)?;
        self.run()
    }
}

fn exists(path: &Path) -> Result<bool> {
    path.try_exists()
        .map_err(|e| crate::tf!("無法存取空間索引：{e}", "インデックスにアクセスできません。{e}", "Cannot access the disk index. {e}"))
}

const COLUMNS: &str = "path,is_dir,size,allocated,modified,volume,file_id,links,online";

// Preserve the v1 table whitelist when switching update channels. Both
// columns are nullable. Older clients explicitly name columns on insert.
// Coverage uses the same lossless Windows UTF-16 encoding as indexed paths.
fn has_stale(db: &Db) -> Result<bool> {
    Ok(db.scalar("SELECT count(*) FROM pragma_table_info('af_state') WHERE name='stale'")? != 0)
}

fn stale_at(db: &Db, a: i64, b: i64) -> Result<HashSet<PathBuf>> {
    let mut paths = HashSet::new();
    if !has_stale(db)? {
        return Ok(paths);
    }
    let mut q = db.prepare(
        "SELECT stale FROM af_state WHERE rev IN (?1,?2) AND stale IS NOT NULL
         UNION ALL SELECT stale FROM af_marks
         WHERE id IN (SELECT min(id) FROM af_marks
                      WHERE rev IN (?1,?2) AND stale IS NOT NULL GROUP BY rev)",
    )?;
    q.bind(1, a)?;
    q.bind(2, b)?;
    while q.step()? {
        let raw = unsafe { sqlite3_column_blob(q.raw, 0) };
        let bytes = unsafe { sqlite3_column_bytes(q.raw, 0) };
        if raw.is_null() || bytes < 2 || bytes % 2 != 0 {
            return Err(crate::tr!("無法讀取索引涵蓋範圍。", "インデックスの対象範囲を読み取れません。", "Cannot read index coverage.").into());
        }
        let data = unsafe { std::slice::from_raw_parts(raw.cast::<u8>(), bytes as usize) };
        let mut path = Vec::new();
        for unit in data.chunks_exact(2) {
            match u16::from_le_bytes([unit[0], unit[1]]) {
                0 if !path.is_empty() => {
                    paths.insert(PathBuf::from(OsString::from_wide(&path)));
                    path.clear();
                }
                0 => {}
                ch => path.push(ch),
            }
        }
        if !path.is_empty() {
            return Err(crate::tr!("索引涵蓋範圍不完整。", "インデックスの対象範囲が不完全です。", "Incomplete index coverage.").into());
        }
    }
    Ok(paths)
}

pub fn revision_matches(path: &Path, expected: Option<i64>) -> Result<bool> {
    let Some(rev) = expected else {
        return Ok(false);
    };
    Ok(Db::open(path, false)?.scalar("SELECT rev FROM af_state")? == rev)
}

pub fn load(path: &Path, control: &Control) -> Result<(Vec<Row>, i64)> {
    control.check()?;
    if !exists(path)? {
        return Ok((Vec::new(), 0));
    }
    let db = Db::open(path, false)?;
    db.controlled(false, control, || {
        let rev = db.scalar("SELECT rev FROM af_state")?;
        *control.stale.lock().unwrap() = stale_at(&db, rev, rev)?;
        let mut q = db.prepare(&format!(
            "SELECT {COLUMNS} FROM af_versions WHERE dead IS NULL ORDER BY seq"
        ))?;
        let mut rows = Vec::new();
        while q.step()? {
            let row = q.row()?;
            if rows.len() % 512 == 0 {
                control.check()?;
                control.progress(rows.len() as u64 + 1, 0, &row.path);
            }
            rows.push(row);
        }
        Ok((rows, rev))
    })
}

// The SQLite progress callback also covers long DELETE/UPDATE statements.
// It is synchronous on this private connection and is detached before returning.
struct Progress<'a> {
    control: &'a Control,
    error: Option<String>,
}

unsafe extern "C" fn check_progress(ctx: Handle) -> c_int {
    let state = unsafe { &mut *ctx.cast::<Progress<'_>>() };
    if state.error.is_some() {
        return 1;
    }
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| state.control.check())) {
        Ok(Ok(())) => return 0,
        Ok(Err(e)) => state.error = Some(e),
        Err(_) => state.error = Some(crate::tr!("空間索引工作已中斷", "インデックス処理が中断されました。", "Indexing was interrupted.").into()),
    }
    1
}

impl Db {
    // Keep the cancellation callback on the connection only for the action.
    // ROLLBACK and COMMIT must never be interrupted by it.
    fn controlled<T>(
        &self,
        write: bool,
        control: &Control,
        action: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        struct Handler<'a>(&'a Db);
        impl Drop for Handler<'_> {
            fn drop(&mut self) {
                unsafe {
                    sqlite3_progress_handler(self.0.0, 0, None, ptr::null_mut());
                }
            }
        }
        control.check()?;
        self.transaction(write, || {
            let mut progress = Progress {
                control,
                error: None,
            };
            unsafe {
                sqlite3_progress_handler(
                    self.0,
                    40_000,
                    Some(check_progress),
                    ptr::from_mut(&mut progress).cast(),
                );
            }
            let handler = Handler(self);
            let result = action();
            drop(handler);
            if let Some(e) = progress.error {
                return Err(e);
            }
            let value = result?;
            if write {
                control.seal()?;
            } else {
                control.check()?;
            }
            Ok(value)
        })
    }
}

pub fn save(path: &Path, rows: &[Row], control: &Control) -> Result<(Vec<u64>, i64)> {
    control.check()?;
    control.index_step("準備儲存空間索引", rows.len(), IndexStep::Finalizing, None);
    let db = Db::open(path, true)?;
    db.exec("PRAGMA temp_store=MEMORY")?;
    db.controlled(true, control, || {
        update(&db, rows, control)?;
        let ids = snapshot_ids(&db)?;
        control.index_step("提交索引變更", rows.len(), IndexStep::Finalizing, None);
        Ok((ids, db.scalar("SELECT rev FROM af_state")?))
    })
}

fn update(db: &Db, rows: &[Row], control: &Control) -> Result<()> {
    let rev = db
        .scalar("SELECT rev FROM af_state")?
        .checked_add(1)
        .ok_or(crate::tr!("索引版本已達上限", "インデックスのバージョンが上限に達しました。", "Index version limit reached."))?;
    // Keep only integer row IDs in the transient set. Unchanged files generate
    // no writes to the persistent index, regardless of how many snapshots exist.
    db.exec("CREATE TEMP TABLE af_seen (seq INTEGER PRIMARY KEY)")?;
    let mut lookup = db.prepare(
        "SELECT seq,is_dir,size,allocated,modified,volume,file_id,links,online,born
                                 FROM af_versions WHERE path=?1 AND dead IS NULL",
    )?;
    let mut seen = db.prepare("INSERT INTO af_seen VALUES (?1)")?;
    let mut close = db.prepare("UPDATE af_versions SET dead=?1 WHERE seq=?2")?;
    let mut add = db.prepare(&format!(
        "INSERT INTO af_versions({COLUMNS},born)
                                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)"
    ))?;
    let mut wide = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        if i % 256 == 0 {
            control.check()?;
            // i rows have already been processed, including unmodified rows
            // that take the early continue below and require no database write.
            control.index_step(
                "儲存空間索引",
                rows.len(),
                IndexStep::Rows(i),
                Some(&row.path),
            );
        }
        wide.clear();
        wide.extend(row.path.as_os_str().encode_wide());
        if wide.is_empty() || wide.len() > 32768 || wide.contains(&0) {
            return Err(crate::tr!("無法儲存無效的檔案路徑", "無効なパスは保存できません。", "Cannot save an invalid path.").into());
        }
        lookup.bind_path(&wide)?;
        let previous = if lookup.step()? {
            if lookup.int(9) == rev {
                return Err(crate::tr!("空間索引包含重複路徑", "インデックス内に重複したパスがあります。", "The index contains duplicate paths.").into());
            }
            Some((lookup.int(0), lookup.matches(row)))
        } else {
            None
        };
        lookup.reset()?;
        if let Some((seq, unchanged)) = previous {
            seen.bind(1, seq)?;
            seen.run()?;
            if unchanged {
                continue;
            }
            close.bind(1, rev)?;
            close.bind(2, seq)?;
            close.run()?;
        }
        add.insert(&wide, row, rev)?;
    }
    control.check()?;
    control.index_step(
        "更新已移除項目的索引",
        rows.len(),
        IndexStep::Finalizing,
        None,
    );
    let mut remove = db.prepare(
        "UPDATE af_versions SET dead=?1 WHERE dead IS NULL
                                 AND born<?1 AND seq NOT IN (SELECT seq FROM af_seen)",
    )?;
    remove.bind(1, rev)?;
    remove.run()?;
    db.exec("UPDATE af_state SET rev=rev+1")?;
    let stale = control.stale.lock().unwrap();
    if !stale.is_empty() {
        if !has_stale(db)? {
            db.exec("ALTER TABLE af_state ADD COLUMN stale BLOB;
                     ALTER TABLE af_marks ADD COLUMN stale BLOB;")?;
        }
        let mut set = db.prepare("UPDATE af_state SET stale=?1")?;
        wide.clear();
        for path in stale.iter() {
            control.check()?;
            wide.extend(path.as_os_str().encode_wide());
            wide.push(0);
        }
        set.bind_path(&wide)?;
        set.run()?;
    } else if has_stale(db)? {
        db.exec("UPDATE af_state SET stale=NULL")?;
    }
    drop(stale);
    control.index_step("儲存每日容量快照", rows.len(), IndexStep::Finalizing, None);
    control.check()?;
    mark(db, true)?;
    Ok(())
}

fn mark(db: &Db, daily: bool) -> Result<u64> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?;
    let now = i64::try_from(now.as_millis()).map_err(|_| crate::tr!("快照時間無效", "スナップショットの時刻が無効です。", "Invalid snapshot time."))?;
    let last = db.scalar("SELECT coalesce(max(id),0) FROM af_marks")?;
    let id = now.max(last.checked_add(1).ok_or(crate::tr!("快照時間超出上限", "スナップショットの時刻が上限を超えています。", "Snapshot time exceeds the limit."))?);
    let rev = db.scalar("SELECT rev FROM af_state")?;
    if rev == 0 {
        return Err(crate::tr!("尚未儲存空間索引", "インデックスは未保存です。", "Disk index not saved yet.").into());
    }
    // NULL dates are distinct in a UNIQUE index, so manual marks never replace
    // the first successful save on a given local date.
    let (day, cutoff) = snapshot_calendar()?;
    let mut insert = if daily {
        db.prepare(&format!(
            "INSERT OR IGNORE INTO af_marks(id,rev,auto_day) VALUES(?1,?2,'{day}')"
        ))?
    } else {
        db.prepare("INSERT INTO af_marks(id,rev,auto_day) VALUES(?1,?2,NULL)")?
    };
    insert.bind(1, id)?;
    insert.bind(2, rev)?;
    insert.run()?;
    db.exec(&format!("DELETE FROM af_marks WHERE id < {cutoff}"))?;
    let expired = unsafe { sqlite3_changes(db.0) } != 0;
    if expired || daily {
        let filter = if expired {
            "dead IS NOT NULL"
        } else {
            "dead=(SELECT rev FROM af_state)"
        };
        db.exec(&format!(
            "DELETE FROM af_versions WHERE {filter} AND NOT EXISTS (
            SELECT 1 FROM af_marks m WHERE m.rev>=af_versions.born AND m.rev<af_versions.dead)"
        ))?;
    }
    if has_stale(db)? {
        let mut coverage = db.prepare(
            "UPDATE af_marks SET stale=(SELECT stale FROM af_state) WHERE id=?1 AND rev=?2",
        )?;
        coverage.bind(1, id)?;
        coverage.bind(2, rev)?;
        coverage.run()?;
    }
    Ok(id as u64)
}

/// A manual snapshot ID is a Unix millisecond timestamp, advanced if necessary
/// to remain unique under concurrent requests within the same millisecond.
pub fn snapshot(path: &Path, control: &Control) -> Result<Vec<u64>> {
    let db = Db::open(path, false)?;
    db.controlled(true, control, || {
        mark(&db, false)?;
        snapshot_ids(&db)
    })
}

pub fn snapshots(path: &Path, control: &Control) -> Result<Vec<u64>> {
    if !exists(path)? {
        return Ok(Vec::new());
    }
    let db = Db::open(path, false)?;
    db.controlled(false, control, || snapshot_ids(&db))
}

fn snapshot_ids(db: &Db) -> Result<Vec<u64>> {
    let mut q = db.prepare("SELECT id FROM af_marks WHERE id >= ?1 ORDER BY id DESC")?;
    q.bind(1, snapshot_calendar()?.1)?;
    let mut ids = Vec::new();
    while q.step()? {
        ids.push(q.int(0) as u64);
    }
    Ok(ids)
}

fn revision(db: &Db, id: u64) -> Result<i64> {
    let mut q = db.prepare("SELECT rev FROM af_marks WHERE id=?1 AND id >= ?2")?;
    q.bind(2, snapshot_calendar()?.1)?;
    q.bind(1, i64::try_from(id).map_err(|_| crate::tr!("快照時間無效", "スナップショットの時刻が無効です。", "Invalid snapshot time."))?)?;
    if !q.step()? {
        return Err(crate::tr!("快照已超過保存期限或不存在", "スナップショットは期限切れか、存在しません。", "Snapshot expired or unavailable.").into());
    }
    Ok(q.int(0))
}

fn at_version(q: &mut Statement<'_>, rev: i64) -> Result<Option<Row>> {
    q.bind(3, rev)?;
    let row = if q.step()? { Some(q.row()?) } else { None };
    q.reset()?;
    Ok(row)
}

fn delta(old: Option<Row>, new: Option<Row>) -> Result<Option<(PathBuf, i64, bool)>> {
    let (path, bytes, added) = match (old, new) {
        (Some(a), Some(b)) => {
            if a.allocated == b.allocated
                && a.size == b.size
                && a.modified == b.modified
                && a.online == b.online
            {
                // Includes pure renames and adding/removing another hard link.
                return Ok(None);
            }
            (
                b.path,
                i128::from(b.allocated) - i128::from(a.allocated),
                false,
            )
        }
        (Some(a), None) => (a.path, -i128::from(a.allocated), false),
        (None, Some(b)) => (b.path, i128::from(b.allocated), true),
        (None, None) => return Ok(None),
    };
    let bytes = i64::try_from(bytes).map_err(|_| crate::tr!("檔案容量差超出可表示範圍", "ファイルのサイズ差が範囲外です。", "File size difference is out of range."))?;
    Ok(Some((path, bytes, added)))
}

/// Compare only keys whose versions differ. Resolve each key against both full
/// endpoints, so an unchanged second hard link can keep a file alive.
pub fn changes(
    path: &Path,
    older: u64,
    newer: Option<u64>,
    control: &Control,
) -> Result<Vec<(PathBuf, i64, bool)>> {
    let db = Db::open(path, false)?;
    db.controlled(false, control, || {
        let a = revision(&db, older)?;
        let b = match newer {
            Some(id) => revision(&db, id)?,
            None => db.scalar("SELECT rev FROM af_state")?,
        };
        if a > b || newer.is_some_and(|id| id < older) {
            return Err(crate::tr!("請先選較舊的快照，再選較新的快照", "古いスナップショットを先に選択してください。", "Choose the older snapshot first.").into());
        }
        let stale = stale_at(&db, a, b)?;
        *control.stale.lock().unwrap() = stale.clone();
        if a == b {
            return Ok(Vec::new());
        }

        // A file without an ID is keyed by its exact UTF-16 path. UNION folds
        // all aliases of each known (volume, file_id) into one unit of space.
        let mut keys = db.prepare(
            "
            SELECT volume,file_id,CASE WHEN volume IS NULL THEN path END
            FROM af_versions WHERE is_dir=0 AND born<=?1 AND dead>?1 AND dead<=?2
            UNION
            SELECT volume,file_id,CASE WHEN volume IS NULL THEN path END
            FROM af_versions WHERE is_dir=0 AND born>?1 AND born<=?2 AND (dead IS NULL OR dead>?2)",
        )?;
        keys.bind(1, a)?;
        keys.bind(2, b)?;
        let mut by_id = db.prepare(&format!(
            "SELECT {COLUMNS} FROM af_versions WHERE is_dir=0
            AND volume IS NOT NULL AND volume=?1 AND file_id=?2
            AND born<=?3 AND (dead IS NULL OR dead>?3) ORDER BY born,seq LIMIT 1"
        ))?;
        let mut by_path = db.prepare(&format!(
            "SELECT {COLUMNS} FROM af_versions WHERE is_dir=0
            AND volume IS NULL AND path=?1 AND born<=?3 AND (dead IS NULL OR dead>?3) LIMIT 1"
        ))?;
        let mut out = Vec::new();
        while keys.step()? {
            control.check()?;
            let q = if unsafe { sqlite3_column_type(keys.raw, 0) } == 5 {
                // sqlite3_bind_value copies the current column into the lookup statement.
                db.check(unsafe {
                    sqlite3_bind_value(by_path.raw, 1, sqlite3_column_value(keys.raw, 2))
                })?;
                &mut by_path
            } else {
                by_id.bind(1, keys.int(0))?;
                by_id.bind(2, keys.int(1))?;
                &mut by_id
            };
            let before = at_version(q, a)?;
            let after = at_version(q, b)?;
            // Either endpoint can be incomplete. In particular, a file
            // created while a drive was offline is not a known addition.
            if before.iter().chain(after.iter()).any(|r| super::in_stale(&stale, &r.path)) {
                continue;
            }
            if let Some(change) = delta(before, after)? {
                out.push(change);
            }
        }
        Ok(out)
    })
}

pub fn clear(path: &Path, control: &Control) -> Result<()> {
    control.check()?;
    if !exists(path)? {
        return control.seal();
    }
    let db = Db::open(path, false)?;
    control.stage(crate::tr!("清除索引與容量快照", "インデックスとスナップショットを削除中", "Clearing index and snapshots"));
    db.controlled(true, control, || {
        if has_stale(&db)? {
            db.exec("UPDATE af_state SET stale=NULL")?;
        }
        db.exec("DELETE FROM af_marks; DELETE FROM af_versions; UPDATE af_state SET rev=0;")
    })?;
    control.stage(crate::tr!("索引已清除，正在回收資料庫空間", "削除完了。データベース領域を解放中", "Index cleared. Reclaiming database space"));
    if let Err(e) = db.exec("VACUUM") {
        control.warnings.lock().unwrap().push(crate::tf!(
            "未能回收資料庫空間。{e}",
            "データベースの領域を解放できませんでした。{e}",
            "Couldn’t reclaim database space. {e}"
        ));
    }
    Ok(())
}

pub(crate) mod features;
