//! Immutable search views. An in-flight query holds the same rows throughout
//! matching and rendering, even if a filesystem notification arrives meanwhile.
use super::{
    Catalog, MediaInfo, Row, Totals,
    fast_search::{NameIndex, Query},
};
use crate::space::scan::search_watch::Batch;
use rayon::prelude::*;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Instant,
};

#[derive(Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Preset {
    pub text: String,
    pub mode: u8,
    pub scope: Option<PathBuf>,
    pub filters: [u8; 7],
}

pub fn key(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy().replace('/', "\\").to_uppercase();
    PathBuf::from(raw.strip_prefix(r"\\?\").unwrap_or(&raw))
}

struct Extra {
    row: Row,
    name: String,
    total: Totals,
}

#[derive(Default)]
struct Live {
    hidden: HashSet<usize>,
    changed: BTreeMap<PathBuf, Arc<Extra>>,
    tail: Vec<Arc<Extra>>,
    // Only parents affected by notifications need an empty/non-empty override.
    children: HashMap<usize, usize>,
}

type MediaCache = Mutex<HashMap<PathBuf, Option<MediaInfo>>>;

#[derive(Clone)]
pub struct Table {
    pub base: Arc<Catalog>,
    index: Arc<OnceLock<NameIndex>>,
    live: Arc<Live>,
    media: Arc<MediaCache>,
    dirs: Arc<HashMap<PathBuf, usize>>,
}

impl Table {
    pub fn new(base: Arc<Catalog>, stop: &AtomicBool) -> Result<Self, String> {
        let mut dirs = HashMap::new();
        for (i, row) in base.rows.iter().enumerate() {
            if i % 4096 == 0 && stop.load(Ordering::Relaxed) {
                return Err("已取消".into());
            }
            if row.dir {
                dirs.insert(key(&row.path), i);
            }
        }
        Ok(Self {
            base,
            index: Arc::default(),
            live: Arc::default(),
            media: Arc::default(),
            dirs: Arc::new(dirs),
        })
    }

    pub fn build_index(&self, stop: &AtomicBool) -> Result<(), String> {
        if self.index.get().is_none() {
            let index = NameIndex::build(&self.base.names, stop)?;
            let _ = self.index.set(index);
        }
        Ok(())
    }

    pub fn lookup(&self, path: &Path) -> Option<usize> {
        if let Some(&i) = self.dirs.get(path) {
            return Some(i);
        }
        let parent = path.parent().and_then(|p| self.dirs.get(p)).copied();
        let file = path.file_name()?.to_string_lossy().to_lowercase();
        self.base
            .members(parent)
            .iter()
            .copied()
            .find(|&i| self.base.names[i] == file && key(&self.base.rows[i].path) == path)
    }

    pub fn row(&self, id: usize) -> Option<(&Row, Totals)> {
        if let Some(row) = self.base.rows.get(id) {
            let mut total = self.base.totals[id];
            if let Some(&count) = self.live.children.get(&id) {
                if count == 0 {
                    total = Totals::default();
                } else if total.files == 0 && total.dirs == 0 {
                    total.files = count as u64;
                }
            }
            Some((row, total))
        } else {
            self.live
                .tail
                .get(id.checked_sub(self.base.rows.len())?)
                .map(|e| (&e.row, e.total))
        }
    }
    fn name(&self, id: usize) -> &str {
        if id < self.base.rows.len() {
            &self.base.names[id]
        } else {
            &self.live.tail[id - self.base.rows.len()].name
        }
    }
    pub fn update(&self, batch: Batch) -> Self {
        let mut next = Live {
            hidden: self.live.hidden.clone(),
            changed: self.live.changed.clone(),
            children: self.live.children.clone(),
            tail: Vec::new(),
        };
        let mut parents = HashSet::new();
        let mut invalid = Vec::new();
        for path in batch.removed {
            let k = key(&path);
            if let Some(p) = k.parent() {
                parents.insert(p.to_owned());
            }
            if let Some(i) = self.lookup(&k) {
                let mut todo = vec![i];
                while let Some(j) = todo.pop() {
                    next.hidden.insert(j);
                    if self.base.rows[j].dir {
                        todo.extend_from_slice(self.base.members(Some(j)));
                    }
                }
            }
            if next.changed.remove(&k).is_some() {
                invalid.push(k.clone());
            }
            // A file name and its children are adjacent in component ordering.
            let under: Vec<_> = next
                .changed
                .range(k.clone()..)
                .take_while(|(p, _)| p.starts_with(&k))
                .map(|(p, _)| p.clone())
                .collect();
            for p in under {
                next.changed.remove(&p);
                invalid.push(p);
            }
            invalid.push(k);
        }
        for row in batch.upsert {
            let k = key(&row.path);
            if let Some(p) = k.parent() {
                parents.insert(p.to_owned());
            }
            let mut total = Totals {
                bytes: row.allocated,
                logical: row.size,
                files: u64::from(!row.dir),
                dirs: 0,
            };
            if let Some(i) = self.lookup(&k) {
                if row.dir && self.base.rows[i].dir {
                    total = self.base.totals[i];
                }
                next.hidden.insert(i);
            }
            if row.dir {
                parents.insert(k.clone());
            }
            invalid.push(k.clone());
            let name = row
                .path
                .file_name()
                .unwrap_or(row.path.as_os_str())
                .to_string_lossy()
                .to_lowercase();
            next.changed.insert(k, Arc::new(Extra { row, name, total }));
        }
        if let Ok(mut cache) = self.media.lock() {
            for path in invalid {
                cache.remove(&path);
            }
        }
        let mut added = HashMap::new();
        for p in next.changed.keys() {
            if let Some(parent) = p.parent() {
                *added.entry(parent.to_owned()).or_insert(0usize) += 1;
            }
        }
        for p in parents {
            let mut count = added.get(&p).copied().unwrap_or(0);
            if let Some(&id) = self.dirs.get(&p) {
                // Existence is sufficient for empty:; no scan of a huge sibling list.
                if self
                    .base
                    .members(Some(id))
                    .iter()
                    .any(|i| !next.hidden.contains(i))
                {
                    count += 1;
                }
                next.children.insert(id, count);
            }
            if let Some(old) = next.changed.get_mut(&p) {
                if old.row.dir {
                    let mut total = old.total;
                    if count == 0 {
                        total = Totals::default();
                    } else if total.files == 0 && total.dirs == 0 {
                        total.files = count as u64;
                    }
                    *old = Arc::new(Extra {
                        row: old.row.clone(),
                        name: old.name.clone(),
                        total,
                    });
                }
            }
        }
        next.tail = next.changed.values().cloned().collect();
        Self {
            live: Arc::new(next),
            ..self.clone()
        }
    }

    fn media_info(&self, row: &Row) -> Option<MediaInfo> {
        if row.dir
            || row.online
            || crate::media_compare::Kind::of(&row.path) == crate::media_compare::Kind::Other
        {
            return None;
        }
        let k = key(&row.path);
        if let Some(hit) = self.media.lock().ok()?.get(&k).cloned() {
            return hit;
        }
        let info = crate::video_decode::search_media::read(row);
        if let Ok(mut cache) = self.media.lock() {
            if cache.len() >= 100_000 {
                cache.clear();
            }
            cache.insert(k, info.clone());
        }
        info
    }
}

pub struct Found {
    pub ids: Vec<usize>,
    pub bytes: u64,
    pub elapsed: u128,
}

impl Table {
    pub fn search(
        &self,
        query: &Query,
        scope: Option<&Path>,
        sort: u8,
        desc: bool,
        stop: &AtomicBool,
        progress: &AtomicUsize,
    ) -> Result<Found, String> {
        let begin = Instant::now();
        let cancelled = || stop.load(Ordering::Relaxed);
        let check = || {
            if cancelled() {
                Err("已取消搜尋".to_string())
            } else {
                Ok(())
            }
        };
        check()?;
        let scope = scope.map(key);
        let exact = scope
            .as_ref()
            .and_then(|k| self.dirs.get(k))
            .map(|&id| &self.base.rows[id].path);
        let base_len = self.base.rows.len();
        let candidates = if let Some(index) = self.index.get() {
            query.candidates(index, stop)?
        } else {
            None
        };
        check()?;
        let allow = |i: usize| -> bool {
            if !self.live.hidden.is_empty() && self.live.hidden.contains(&i) {
                return false;
            }
            let Some((row, total)) = self.row(i) else {
                return false;
            };
            if let Some(dir) = &scope {
                if let Some(actual) = exact.filter(|_| i < base_len) {
                    if !row.path.starts_with(actual) || row.path == *actual {
                        return false;
                    }
                } else {
                    let path = key(&row.path);
                    if !path.starts_with(dir) || path == *dir {
                        return false;
                    }
                }
            }
            let mut read = None;
            query.matches(row, self.name(i), total, &mut || {
                if cancelled() {
                    return None;
                }
                read.get_or_insert_with(|| {
                    let result = self.media_info(row);
                    if !row.dir {
                        progress.fetch_add(1, Ordering::Relaxed);
                    }
                    result
                })
                .clone()
            })
        };
        let count = candidates.as_ref().map_or(base_len, Vec::len);
        let length = count + self.live.tail.len();
        let id = |i: usize| {
            if i >= count {
                base_len + i - count
            } else {
                candidates.as_ref().map_or(i, |v| v[i])
            }
        };
        let mut ids = if query.needs_media() && length > 32 {
            static POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
            let pool = POOL.get_or_init(|| {
                rayon::ThreadPoolBuilder::new()
                    .num_threads(4)
                    .thread_name(|n| format!("AlderFlow media search {n}"))
                    .build()
                    .ok()
            });
            if let Some(pool) = pool {
                pool.install(|| {
                    (0..length)
                        .into_par_iter()
                        .map(|p| {
                            check()?;
                            let i = id(p);
                            Ok(allow(i).then_some(i))
                        })
                        .collect::<Result<Vec<_>, String>>()
                })?
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
            } else {
                let mut items = Vec::new();
                for p in 0..length {
                    check()?;
                    let i = id(p);
                    if allow(i) {
                        items.push(i);
                    }
                }
                items
            }
        } else {
            let mut items = Vec::new();
            for p in 0..length {
                if p % 512 == 0 {
                    check()?;
                }
                let i = id(p);
                if allow(i) {
                    items.push(i);
                }
            }
            items
        };
        check()?;
        if sort != 0 {
            let cmp = |&i: &usize, &j: &usize| {
                let a = self.row(i).unwrap().0;
                let b = self.row(j).unwrap().0;
                let ord = match sort {
                    1 => self.name(i).cmp(self.name(j)),
                    2 => a.path.cmp(&b.path),
                    3 => a.size.cmp(&b.size),
                    _ => a.modified.cmp(&b.modified),
                };
                (if desc { ord.reverse() } else { ord }).then(i.cmp(&j))
            };
            // Keep cancellation responsive even while sorting very large result sets.
            for chunk in ids.chunks_mut(16384) {
                check()?;
                chunk.sort_unstable_by(cmp);
            }
            let mut width = 16384;
            let mut dst = Vec::new();
            while width < ids.len() {
                dst.clear();
                for block in ids.chunks(width * 2) {
                    let (a, b) = block.split_at(width.min(block.len()));
                    let (mut i, mut j) = (0, 0);
                    while i < a.len() && j < b.len() {
                        if (i + j) % 2048 == 0 {
                            check()?;
                        }
                        if cmp(&a[i], &b[j]).is_le() {
                            dst.push(a[i]);
                            i += 1;
                        } else {
                            dst.push(b[j]);
                            j += 1;
                        }
                    }
                    dst.extend_from_slice(&a[i..]);
                    dst.extend_from_slice(&b[j..]);
                }
                std::mem::swap(&mut ids, &mut dst);
                width *= 2;
            }
        }
        check()?;
        let bytes = ids
            .iter()
            .filter_map(|&i| self.row(i))
            .filter(|(r, _)| !r.dir)
            .fold(0u64, |acc, (r, _)| acc.saturating_add(r.size));
        Ok(Found {
            ids,
            bytes,
            elapsed: begin.elapsed().as_millis(),
        })
    }
}
