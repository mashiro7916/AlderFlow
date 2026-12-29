//! Search-only USN replay. Never write a watermark or use the scanner's
//! staging slot: the durable checkpoint still belongs to the saved catalogue.
use super::{
    Delta, fingerprint, handle, inspect, ntfs, path_key, previous_checkpoint, recycle,
    roots_to_scan, search_watch::Batch,
};
use crate::space::{Catalog, Control, Row};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
};
use windows::Win32::Storage::FileSystem::*;

const NO_LOG: &str = "部分位置沒有可用的變更日誌，請重新掃描以補齊離線變更。";
const INCOMPLETE: &str = "部分離線變更無法讀取，請重新掃描以更新搜尋結果。";
const SKIP: u32 = FILE_ATTRIBUTE_REPARSE_POINT.0
    | FILE_ATTRIBUTE_OFFLINE.0
    | FILE_ATTRIBUTE_RECALL_ON_OPEN.0
    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0;

// Hold the directory chain against renames while enumerating it. Do not
// follow a replacement junction, even if the final component looks ordinary.
fn pin_directory(path: &Path) -> io::Result<Vec<File>> {
    if !path.is_absolute() || path.components().any(|p| matches!(p, Component::ParentDir)) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut chain: Vec<_> = path.ancestors().collect();
    let mut pinned = Vec::with_capacity(chain.len());
    while let Some(part) = chain.pop() {
        let file = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES.0)
            .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
            .custom_flags(
                FILE_FLAG_OPEN_REPARSE_POINT.0
                    | FILE_FLAG_OPEN_NO_RECALL.0
                    | FILE_FLAG_BACKUP_SEMANTICS.0,
            )
            .open(part)?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        unsafe { GetFileInformationByHandle(handle(&file), &mut info) }
            .map_err(|_| io::Error::from(io::ErrorKind::PermissionDenied))?;
        if info.dwFileAttributes & SKIP != 0
            || info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 == 0
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        pinned.push(file);
    }
    Ok(pinned)
}

fn changed(old: &Row, new: &Row) -> bool {
    old.identity != new.identity
        || old.size != new.size
        || old.allocated != new.allocated
        || old.dir != new.dir
        || old.modified != new.modified
        || old.links != new.links
        || old.online != new.online
}

pub fn catch_up(
    base: &Catalog,
    roots: &[PathBuf],
    excluded: &[PathBuf],
    checkpoint: &Path,
    c: &Control,
) -> Result<Batch, String> {
    c.check()?;
    let mut result = Batch::default();
    if base.rows.is_empty() {
        return Ok(result);
    }
    let mut excludes = excluded.to_vec();
    if let Some(cache) = checkpoint.parent() {
        if excludes.last().map(PathBuf::as_path) != Some(cache) {
            excludes.push(cache.to_owned());
        }
    }
    let ignored: HashSet<_> = excludes.iter().map(|p| path_key(p)).collect();
    let roots = roots_to_scan(roots, &ignored);
    let scope = fingerprint(&(&roots, excludes.as_slice()));
    let Some(old) = previous_checkpoint(checkpoint, scope, &base.rows, c)? else {
        result.warning = Some("掃描範圍或索引已變更，請重新掃描以補齊離線變更。".into());
        return Ok(result);
    };

    let mut deltas = HashMap::new();
    let mut attempted = HashSet::new();
    let mut missing = false;
    for root in &roots {
        c.check()?;
        let Some(letter) = ntfs::drive(root) else {
            missing = true;
            continue;
        };
        if !attempted.insert(letter) {
            continue;
        }
        let Some(mark) = old.volumes.iter().find(|m| m.drive == letter) else {
            missing = true;
            continue;
        };
        let Some(journal) = ntfs::Journal::open(letter) else {
            missing = true;
            continue;
        };
        let Some(touched) = journal.changes(mark, c)? else {
            missing = true;
            continue;
        };
        if !touched.is_empty() {
            deltas.insert(
                letter,
                Delta {
                    serial: journal.mark.serial,
                    touched,
                },
            );
        }
    }
    if missing {
        result.warning = Some(NO_LOG.into());
    }
    if deltas.is_empty() {
        return Ok(result);
    }

    // Match journal IDs in memory. The journal also supplies parent IDs, so
    // only those immediate directories need listing. Changed hard links can
    // have additional aliases in another directory on the same volume.
    let mut dirty = HashSet::new();
    for (i, r) in base.rows.iter().enumerate() {
        if i % 1024 == 0 {
            c.check()?;
        }
        let Some((serial, id)) = r.identity else {
            continue;
        };
        let Some(delta) = ntfs::drive(&r.path).and_then(|d| deltas.get(&d)) else {
            continue;
        };
        if serial != delta.serial || !delta.touched.contains(&id) {
            continue;
        }
        if r.dir && !r.online {
            dirty.insert(i);
        } else if let Some(parent) = base.parents[i] {
            dirty.insert(parent);
        }
    }
    let root_keys: Vec<_> = roots.iter().map(|p| path_key(p)).collect();
    let mut stack: Vec<_> = dirty
        .into_iter()
        .map(|id| (base.rows[id].path.clone(), Some(id)))
        .collect();
    // Visit ancestors first. Once a subtree has been replaced or removed,
    // journal entries referring to its old descendants must not reopen it.
    stack.sort_unstable_by_key(|(p, _)| std::cmp::Reverse(p.as_os_str().len()));
    let mut replaced = HashSet::<PathBuf>::new();
    let mut incomplete = false;
    while let Some((dir, previous)) = stack.pop() {
        c.check()?;
        let key = path_key(&dir);
        if !root_keys.iter().any(|root| key.starts_with(root))
            || key.ancestors().any(|p| ignored.contains(p) || recycle(p))
            || previous.is_some() && key.ancestors().any(|p| replaced.contains(p))
        {
            continue;
        }
        let Some(delta) = ntfs::drive(&dir).and_then(|d| deltas.get(&d)) else {
            continue;
        };
        let _guards = match pin_directory(&dir) {
            Ok(files) => files,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if previous.is_some() {
                    result.removed.push(dir);
                    replaced.insert(key);
                }
                continue;
            }
            Err(_) => {
                incomplete = true;
                continue;
            }
        };
        if let Some(id) = previous {
            let Ok(Some(current)) = inspect(dir.clone()) else {
                incomplete = true;
                continue;
            };
            let prior = &base.rows[id];
            if current.identity != prior.identity || current.online || !current.dir {
                // A replaced scan root must never cause implicit re-indexing.
                incomplete = true;
                replaced.insert(key);
                continue;
            }
            if base.parents[id].is_none() && changed(prior, &current) {
                result.upsert.push(current);
            }
        }

        let Ok(entries) = fs::read_dir(&dir) else {
            incomplete = true;
            continue;
        };
        let mut before = HashMap::new();
        if let Some(id) = previous {
            for (n, &child) in base.members(Some(id)).iter().enumerate() {
                if n % 512 == 0 {
                    c.check()?;
                }
                before.insert(base.rows[child].path.as_path(), child);
            }
        }
        let mut complete = true;
        for (n, item) in entries.enumerate() {
            if n % 64 == 0 {
                c.check()?;
            }
            let Ok(entry) = item else {
                complete = false;
                continue;
            };
            let path = entry.path();
            let prior = before.remove(path.as_path()).map(|id| &base.rows[id]);
            if recycle(&path) || ignored.contains(&path_key(&path)) {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                incomplete = true;
                continue;
            };
            if meta.file_attributes() & SKIP != 0 {
                if let Some(r) = prior.filter(|r| !r.online) {
                    result.removed.push(r.path.clone());
                    if r.dir {
                        replaced.insert(path_key(&path));
                    }
                }
                continue;
            }
            if prior.is_some_and(|r| {
                !r.online
                    && r.identity
                        .is_some_and(|(v, id)| v == delta.serial && !delta.touched.contains(&id))
            }) {
                continue;
            }
            let row = match inspect(path.clone()) {
                Ok(Some(r)) if !r.online => r,
                Ok(_) => continue,
                Err(_) => {
                    incomplete = true;
                    continue;
                }
            };
            let same_dir = prior.is_some_and(|r| {
                r.dir && row.dir && !r.online && r.identity.is_some() && row.identity == r.identity
            });
            if prior.is_some_and(|r| r.dir && !same_dir) {
                result.removed.push(path.clone());
                replaced.insert(path_key(&path));
            }
            if row.dir && !same_dir {
                // Only descend into genuinely new or moved-in subtrees.
                // Existing unidentifiable directories require an explicit scan.
                if prior.is_some_and(|r| r.dir && (r.identity.is_none() || row.identity.is_none()))
                {
                    incomplete = true;
                } else {
                    stack.push((path, None));
                }
            }
            if prior.is_none_or(|r| changed(r, &row)) {
                result.upsert.push(row);
            }
        }
        if !complete {
            incomplete = true;
            continue;
        }
        for (n, &id) in before.values().enumerate() {
            if n % 512 == 0 {
                c.check()?;
            }
            let prior = &base.rows[id];
            if prior.dir {
                replaced.insert(path_key(&prior.path));
            }
            result.removed.push(prior.path.clone());
        }
    }
    if incomplete && result.warning.is_none() {
        result.warning = Some(INCOMPLETE.into());
    }
    c.check()?;
    Ok(result)
}
