//! Immutable search views. An in-flight query holds the same rows throughout
//! matching and rendering, even if a filesystem notification arrives meanwhile.
use super::{
    Catalog, Control, MediaInfo, Row, Totals,
    fast_search::{NameIndex, Query},
};
use crate::space::scan::search_watch::Batch;
use rayon::prelude::*;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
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
    super::scan::path_key(path)
}

#[derive(Clone)]
struct Extra {
    row: Row,
    name: String,
    total: Totals,
}

// The watcher is the only writer. Never clone its path tree or walk all
// modified paths for a single change. Queries retain only immutable pages.
#[derive(Default)]
pub struct Editor {
    changed: BTreeMap<PathBuf, usize>,
    free: Vec<usize>,
    children: HashMap<PathBuf, usize>,
    hidden: usize,
}

const FLAGS: usize = 4096;
const PAGE: usize = 128;
const HIDDEN: u8 = 1;
const EMPTY: u8 = 2;
const NONEMPTY: u8 = 4;
type Page = Arc<Vec<Option<Arc<Extra>>>>;

#[derive(Clone, Default)]
struct Live {
    flags: Vec<Arc<[u8; FLAGS]>>,
    pages: Vec<Page>,
    len: usize,
}

impl Live {
    fn flags(&self, id: usize) -> u8 {
        self.flags.get(id / FLAGS).map_or(0, |v| v[id % FLAGS])
    }
    fn flag_mut(&mut self, id: usize) -> &mut u8 {
        &mut Arc::make_mut(&mut self.flags[id / FLAGS])[id % FLAGS]
    }
    fn hide(&mut self, id: usize) -> bool {
        let f = self.flag_mut(id);
        let fresh = *f & HIDDEN == 0;
        *f |= HIDDEN;
        fresh
    }
    fn get(&self, slot: usize) -> Option<&Extra> {
        self.pages.get(slot / PAGE)?.get(slot % PAGE)?.as_deref()
    }
    fn slot(&mut self, slot: usize) -> &mut Option<Arc<Extra>> {
        if slot == self.len {
            if slot % PAGE == 0 {
                self.pages.push(Arc::new(Vec::with_capacity(PAGE)));
            }
            Arc::make_mut(&mut self.pages[slot / PAGE]).push(None);
            self.len += 1;
        }
        &mut Arc::make_mut(&mut self.pages[slot / PAGE])[slot % PAGE]
    }
}

// Hashes avoid keeping a second copy of every full path in memory. Verify
// exact keys on lookup and retain a chain for collisions.
#[derive(Default)]
struct PathIndex {
    heads: HashMap<u64, usize>,
    previous: HashMap<usize, usize>,
}

fn digest(path: &Path) -> u64 {
    let mut state = DefaultHasher::new();
    path.hash(&mut state);
    state.finish()
}

fn empty_state(total: &mut Totals, flags: u8) {
    if flags & EMPTY != 0 {
        *total = Totals::default();
    } else if flags & NONEMPTY != 0 && total.files == 0 && total.dirs == 0 {
        total.files = 1;
    }
}

type MediaCache = Mutex<HashMap<PathBuf, Option<MediaInfo>>>;

#[derive(Clone)]
pub struct Table {
    pub base: Arc<Catalog>,
    index: Arc<OnceLock<NameIndex>>,
    live: Arc<Live>,
    media: Arc<MediaCache>,
    paths: Arc<PathIndex>,
    original: Arc<Catalog>,
    // After compaction a search ID must never address a different cleanup item.
    original_ids: Option<Arc<Vec<usize>>>,
}

impl Table {
    pub fn new(base: Arc<Catalog>, stop: &AtomicBool) -> Result<Self, String> {
        let mut paths = PathIndex::default();
        paths.heads.reserve(base.rows.len());
        for (i, row) in base.rows.iter().enumerate() {
            if i % 4096 == 0 && stop.load(Ordering::Relaxed) {
                return Err("已取消".into());
            }
            if let Some(other) = paths.heads.insert(digest(&key(&row.path)), i) {
                paths.previous.insert(i, other);
            }
        }
        Ok(Self {
            original: base.clone(),
            original_ids: None,
            live: Arc::new(Live {
                flags: vec![Arc::new([0; FLAGS]); base.rows.len().div_ceil(FLAGS)],
                ..Live::default()
            }),
            base,
            index: Arc::default(),
            media: Arc::default(),
            paths: Arc::new(paths),
        })
    }

    pub fn build_index(&self, stop: &AtomicBool) -> Result<(), String> {
        if self.index.get().is_none() {
            let index = NameIndex::build(&self.base.names, stop)?;
            let _ = self.index.set(index);
        }
        Ok(())
    }

    fn lookup(&self, path: &Path) -> Option<usize> {
        let mut i = *self.paths.heads.get(&digest(path))?;
        loop {
            if key(&self.base.rows[i].path) == path {
                return Some(i);
            }
            i = *self.paths.previous.get(&i)?;
        }
    }

    pub fn belongs_to(&self, data: &Arc<Catalog>) -> bool {
        Arc::ptr_eq(&self.original, data)
    }

    pub fn plan_id(&self, id: usize) -> Option<usize> {
        if id >= self.base.rows.len() || self.base.is_stale(id) || self.live.flags(id) & HIDDEN != 0 {
            return None;
        }
        let mapped = self.original_ids.as_ref().map_or(id, |ids| ids[id]);
        (mapped != usize::MAX).then_some(mapped)
    }

    pub fn row(&self, id: usize) -> Option<(&Row, Totals)> {
        if let Some(row) = self.base.rows.get(id) {
            let mut total = self.base.totals[id];
            empty_state(&mut total, self.live.flags(id));
            Some((row, total))
        } else {
            self.live.get(id.checked_sub(self.base.rows.len())?).map(|e| (&e.row, e.total))
        }
    }

    fn name(&self, id: usize) -> &str {
        if id < self.base.rows.len() {
            &self.base.names[id]
        } else {
            self.live.get(id - self.base.rows.len()).map_or("", |e| e.name.as_str())
        }
    }

    fn child_delta(
        &self,
        edit: &mut Editor,
        parents: &mut HashSet<PathBuf>,
        path: &Path,
        added: bool,
    ) {
        let Some(parent) = path.parent() else { return };
        let count = edit.children.entry(parent.to_owned()).or_insert_with(|| {
            self.lookup(parent).map_or(0, |i| self.base.members(Some(i)).len())
        });
        if added {
            *count += 1;
        } else {
            *count = count.saturating_sub(1);
        }
        parents.insert(parent.to_owned());
    }

    pub fn update(&self, batch: Batch, edit: &mut Editor, c: &Control) -> Result<Self, String> {
        c.check()?;
        let mut next = (*self.live).clone();
        let mut parents = HashSet::new();
        let mut invalid = Vec::new();
        for path in batch.removed {
            c.check()?;
            let k = key(&path);
            if k.ancestors().any(|p| self.base.stale.contains(p)) {
                continue;
            }
            if let Some(i) = self.lookup(&k) {
                let mut todo = vec![i];
                while let Some(j) = todo.pop() {
                    if edit.hidden % 1024 == 0 {
                        c.check()?;
                    }
                    let r = &self.base.rows[j];
                    if r.dir {
                        todo.extend_from_slice(self.base.members(Some(j)));
                    }
                    if next.hide(j) {
                        edit.hidden += 1;
                        let removed = key(&r.path);
                        self.child_delta(edit, &mut parents, &removed, false);
                        invalid.push(removed);
                    }
                }
            }
            // Component ordering groups the exact path and its descendants.
            let under: Vec<_> = edit.changed.range(k.clone()..)
                .take_while(|(p, _)| p.starts_with(&k))
                .map(|(p, _)| p.clone()).collect();
            for p in under {
                if let Some(slot) = edit.changed.remove(&p) {
                    *next.slot(slot) = None;
                    edit.free.push(slot);
                    self.child_delta(edit, &mut parents, &p, false);
                    invalid.push(p);
                }
            }
        }
        for row in batch.upsert {
            c.check()?;
            let k = key(&row.path);
            if k.ancestors().any(|p| self.base.stale.contains(p)) {
                continue;
            }
            let mut total = Totals {
                bytes: row.allocated,
                logical: row.size,
                files: u64::from(!row.dir),
                dirs: 0,
            };
            let mut visible = false;
            if let Some(id) = self.lookup(&k) {
                if row.dir && self.base.rows[id].dir {
                    total = self.base.totals[id];
                }
                if next.hide(id) {
                    edit.hidden += 1;
                    visible = true;
                }
            }
            if row.dir {
                parents.insert(k.clone());
            }
            let slot = if let Some(&slot) = edit.changed.get(&k) {
                slot
            } else {
                if !visible {
                    self.child_delta(edit, &mut parents, &k, true);
                }
                let slot = edit.free.pop().unwrap_or(next.len);
                edit.changed.insert(k.clone(), slot);
                slot
            };
            invalid.push(k);
            let name = row.path.file_name().unwrap_or(row.path.as_os_str())
                .to_string_lossy().to_lowercase();
            *next.slot(slot) = Some(Arc::new(Extra { row, name, total }));
        }
        if let Ok(mut cache) = self.media.lock() {
            for path in invalid {
                cache.remove(&path);
            }
        }
        for p in parents {
            let id = self.lookup(&p);
            let count = edit.children.get(&p).copied().unwrap_or_else(|| {
                id.map_or(0, |i| self.base.members(Some(i)).len())
            });
            let state = if count == 0 { EMPTY } else { NONEMPTY };
            if let Some(id) = id {
                let flag = next.flag_mut(id);
                *flag = (*flag & HIDDEN) | state;
            }
            if let Some(&slot) = edit.changed.get(&p) {
                if let Some(entry) = next.slot(slot).as_mut().filter(|e| e.row.dir) {
                    empty_state(&mut Arc::make_mut(entry).total, state);
                }
            }
        }
        let updated = Self {
            live: Arc::new(next),
            ..self.clone()
        };
        // Small changes share pages. Rebase only when drift becomes material
        // or a long sequence of moves has accumulated many parent overrides.
        let limit = (self.base.rows.len() / 8).clamp(8192, 131_072);
        if edit.hidden + updated.live.len + edit.children.len() >= limit {
            let compact = updated.compact(c)?;
            *edit = Editor::default();
            Ok(compact)
        } else {
            Ok(updated)
        }
    }

    fn compact(&self, c: &Control) -> Result<Self, String> {
        let mut rows = Vec::new();
        let mut original_ids = Vec::new();
        for i in 0..self.base.rows.len() + self.live.len {
            if i % 1024 == 0 {
                c.check()?;
            }
            if self.live.flags(i) & HIDDEN != 0 {
                continue;
            }
            if let Some((row, _)) = self.row(i) {
                rows.push(row.clone());
                original_ids.push(self.plan_id(i).unwrap_or(usize::MAX));
            }
        }
        *c.stale.lock().unwrap() = self.base.stale.clone();
        let mut table = Self::new(Arc::new(Catalog::build(rows, c)?), &c.cancelled)?;
        table.original = self.original.clone();
        table.original_ids = Some(Arc::new(original_ids));
        table.media = self.media.clone();
        if self.index.get().is_some() {
            table.build_index(&c.cancelled)?;
        }
        Ok(table)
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
            .and_then(|k| self.lookup(k))
            .filter(|&id| self.base.rows[id].dir)
            .map(|id| &self.base.rows[id].path);
        let base_len = self.base.rows.len();
        let candidates = if let Some(index) = self.index.get() {
            query.candidates(index, stop)?
        } else {
            None
        };
        check()?;
        let allow = |i: usize| -> bool {
            if self.live.flags(i) & HIDDEN != 0 {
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
                if cancelled() || self.base.is_stale(i) {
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
        let length = count + self.live.len;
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
