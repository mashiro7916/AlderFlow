//! One SQLite connection owned by a dedicated writer. Workers never share
//! SQLite handles, and only compact fingerprints (no paths or frames) persist.
use super::{
    Db, Result, Statement, c_int, c_void, sqlite3_bind_blob, sqlite3_column_blob,
    sqlite3_column_bytes,
};
use crate::space::{Control, Row};
use std::{
    path::Path,
    sync::{
        atomic::Ordering,
        mpsc::{self, RecvTimeoutError, SyncSender},
    },
    time::Duration,
};

const APP: i64 = 0x41464d31;
const MAX_PAYLOAD: usize = 64 * 1024 * 1024;
const NAME: &str = "media.sqlite3";
type Key = [u64; 6];
enum Request {
    Get(Key, u32, mpsc::Sender<Option<Vec<u8>>>),
    Put(Key, u32, Vec<u8>),
}
pub(crate) struct Client(Option<SyncSender<Request>>);

impl Client {
    pub fn get(&self, key: Key, variant: u32) -> Option<Vec<u8>> {
        let worker = self.0.as_ref()?;
        let (tx, rx) = mpsc::channel();
        worker.send(Request::Get(key, variant, tx)).ok()?;
        rx.recv().ok().flatten()
    }
    pub fn put(&self, key: Key, variant: u32, pack: impl FnOnce() -> Vec<u8>) {
        if let Some(worker) = &self.0 {
            let data = pack();
            if !data.is_empty() && data.len() <= MAX_PAYLOAD {
                let _ = worker.send(Request::Put(key, variant, data));
            }
        }
    }
}

pub fn using<T>(
    folder: &Path,
    rows: &[Row],
    mb: u32,
    c: &Control,
    f: impl FnOnce(&Client) -> T,
) -> T {
    if mb == 0 {
        return f(&Client(None));
    }
    std::thread::scope(|scope| {
        let (tx, rx) = mpsc::sync_channel(8);
        let child = std::thread::Builder::new()
            .name("AlderFlow media cache".into())
            .spawn_scoped(scope, move || {
                if serve(folder, rows, mb, rx, c).is_err() {
                    c.cache_failed.store(true, Ordering::Relaxed);
                }
            });
        if child.is_err() {
            c.cache_failed.store(true, Ordering::Relaxed);
            return f(&Client(None));
        }
        let client = Client(Some(tx));
        let result = f(&client);
        drop(client);
        result
    })
}

fn open(folder: &Path, create: bool) -> Result<Db> {
    let db = Db::connect(&folder.join(NAME), create)?;
    if create
        && db.scalar("PRAGMA application_id")? == 0
        && db.scalar("SELECT count(*) FROM sqlite_master")? == 0
    {
        db.exec(
            "PRAGMA auto_vacuum=INCREMENTAL;
            BEGIN IMMEDIATE;
            PRAGMA application_id=0x41464d31;
            PRAGMA user_version=1;
            CREATE TABLE features(
                vol INTEGER, id INTEGER, variant INTEGER, size INTEGER, created INTEGER,
                written INTEGER, changed INTEGER, used INTEGER, payload BLOB NOT NULL,
                UNIQUE(vol,id,variant));
            CREATE INDEX by_age ON features(used);
            COMMIT;",
        )?;
    }
    if db.scalar("PRAGMA application_id")? != APP
        || db.scalar("PRAGMA user_version")? != 1
        || db.scalar(
            "SELECT count(*) FROM sqlite_master WHERE type IN ('trigger','view')
            OR (type='table' AND name!='features' AND name NOT GLOB 'sqlite_*')",
        )? != 0
    {
        return Err("無法識別媒體快取".into());
    }
    Ok(db)
}

pub fn clear(folder: &Path) -> Result<()> {
    let path = folder.join(NAME);
    if !super::exists(&path)? {
        return Ok(());
    }
    drop(open(folder, false)?);
    std::fs::remove_file(path).map_err(|e| e.to_string())
}

fn bind_key(q: &mut Statement<'_>, key: Key, variant: u32) -> Result<()> {
    for (n, x) in [
        key[0],
        key[1],
        u64::from(variant),
        key[2],
        key[3],
        key[4],
        key[5],
    ]
    .into_iter()
    .enumerate()
    {
        q.bind(n as i32 + 1, x as i64)?;
    }
    Ok(())
}

fn reserve(db: &Db, page: i64, limit: i64, bytes: usize) -> Result<()> {
    let need = (bytes as i64 + page - 1) / page + 8;
    while db.scalar("PRAGMA page_count")? - db.scalar("PRAGMA freelist_count")? + need > limit {
        db.exec(
            "DELETE FROM features WHERE rowid IN
            (SELECT rowid FROM features ORDER BY used LIMIT 32)",
        )?;
        if db.scalar("SELECT changes()")? == 0 {
            break;
        }
    }
    Ok(())
}

fn serve(
    folder: &Path,
    rows: &[Row],
    mb: u32,
    rx: mpsc::Receiver<Request>,
    c: &Control,
) -> Result<()> {
    let db = open(folder, true)?;
    db.exec("PRAGMA synchronous=NORMAL; PRAGMA journal_mode=DELETE;")?;
    let page = db.scalar("PRAGMA page_size")?;
    let limit = i64::from(mb.clamp(64, 8192)) * 1024 * 1024 / page;
    reserve(&db, page, limit, 0)?;
    if db.scalar("PRAGMA page_count")? > limit {
        db.exec("PRAGMA incremental_vacuum;")?;
    }
    db.exec(&format!("PRAGMA max_page_count={limit};"))?;
    // Reconcile only with the already available catalogue, never walk the disk.
    if db.scalar("SELECT EXISTS(SELECT 1 FROM features)")? != 0 {
        let mut cached = std::collections::HashSet::new();
        {
            let mut q = db.prepare("SELECT DISTINCT vol,id FROM features")?;
            while q.step()? {
                cached.insert((q.int(0) as u64, q.int(1) as u64));
            }
        }
        for row in rows {
            if let Some(id) = row.identity {
                cached.remove(&id);
            }
            if cached.is_empty() || c.cancelled.load(Ordering::Relaxed) {
                break;
            }
        }
        if !cached.is_empty() && !c.cancelled.load(Ordering::Relaxed) {
            db.transaction(true, || {
                let mut q = db.prepare("DELETE FROM features WHERE vol=?1 AND id=?2")?;
                for (vol, id) in cached {
                    q.bind(1, vol as i64)?;
                    q.bind(2, id as i64)?;
                    q.run()?;
                }
                Ok(())
            })?;
        }
    }
    let mut get = db.prepare(
        "SELECT payload, used, rowid FROM features WHERE vol=?1 AND id=?2
        AND variant=?3 AND size=?4 AND created=?5 AND written=?6 AND changed=?7",
    )?;
    let mut put = db.prepare("INSERT OR REPLACE INTO features
        (vol,id,variant,size,created,written,changed,used,payload) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)")?;
    let mut touch = db.prepare("UPDATE features SET used=?1 WHERE rowid=?2")?;
    let mut count = 0;
    loop {
        let msg = rx.recv_timeout(Duration::from_millis(300));
        if count > 0 && (count >= 64 || msg.is_err()) {
            db.exec("COMMIT")?;
            count = 0;
        }
        let request = match msg {
            Ok(msg) => msg,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        let now = crate::space::now() as i64;
        match request {
            Request::Get(key, variant, reply) => {
                bind_key(&mut get, key, variant)?;
                let mut payload = None;
                let mut update = None;
                if get.step()? {
                    let len = unsafe { sqlite3_column_bytes(get.raw, 0) };
                    if len > 0 && len as usize <= MAX_PAYLOAD {
                        let raw = unsafe { sqlite3_column_blob(get.raw, 0) };
                        if !raw.is_null() {
                            payload = Some(
                                unsafe {
                                    std::slice::from_raw_parts(raw.cast::<u8>(), len as usize)
                                }
                                .to_vec(),
                            );
                        }
                    }
                    if get.int(1) < now - 3600 {
                        update = Some(get.int(2));
                    }
                }
                get.reset()?;
                let _ = reply.send(payload);
                if let Some(id) = update {
                    if count == 0 {
                        db.exec("BEGIN IMMEDIATE")?;
                    }
                    touch.bind(1, now)?;
                    touch.bind(2, id)?;
                    touch.run()?;
                    count += 1;
                }
            }
            Request::Put(key, variant, data) => {
                if count == 0 {
                    db.exec("BEGIN IMMEDIATE")?;
                }
                reserve(&db, page, limit, data.len())?;
                bind_key(&mut put, key, variant)?;
                put.bind(8, now)?;
                db.check(unsafe {
                    sqlite3_bind_blob(
                        put.raw,
                        9,
                        data.as_ptr().cast(),
                        data.len() as c_int,
                        (-1isize) as *const c_void,
                    )
                })?;
                put.run()?;
                count += 1;
            }
        }
    }
    if db.scalar("PRAGMA freelist_count")? > 1024 {
        db.exec("PRAGMA incremental_vacuum(1024)")?;
    }
    Ok(())
}
