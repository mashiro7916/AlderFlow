//! User-selected duplicate rules. Exact equivalence groups remain separate from
//! non-transitive visual matches. A-B and B-C never imply an A-C match.
mod photo;
mod video;

use crate::space::db::features::{self, Client};
use crate::{
    space::{Catalog, Control, Row, Settings, duplicates},
    video_decode,
};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicUsize, Ordering},
};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

pub mod formats;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Kind {
    Picture,
    Video,
    Other,
}
impl Kind {
    pub fn of(path: &Path) -> Self {
        formats::kind(&suffix(path))
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Picture => "圖片",
            Self::Video => "影片",
            Self::Other => "其他檔案",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Rules {
    pub pictures: bool,
    pub videos: bool,
    pub others: bool,
    pub exact: bool,
    pub names: bool,
    pub similar: bool,
    pub whole: bool,
    pub clips: bool,
    pub crop: bool,
    pub speed: bool,
    pub photo_min: u32,
    pub movie_min: u32,
    pub clip_secs: u32,
    pub clip_coverage: u32,
    pub full_coverage: u32,
    pub step_ms: u32,
    // Keep reading the original allowlist until the user saves the new picker.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub extensions: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection: Option<formats::Selection>,
    pub mode: u32,
    pub cpu_percent: u32,
    pub gpu: bool,
    pub cache: bool,
    pub cache_mb: u32,
}
impl Default for Rules {
    fn default() -> Self {
        Self {
            pictures: true,
            videos: true,
            others: true,
            exact: true,
            names: false,
            similar: true,
            whole: true,
            clips: true,
            crop: true,
            speed: false,
            photo_min: 92,
            movie_min: 90,
            clip_secs: 10,
            clip_coverage: 50,
            full_coverage: 90,
            step_ms: 1000,
            extensions: String::new(),
            selection: None,
            mode: 1,
            cpu_percent: 75,
            gpu: true,
            cache: true,
            cache_mb: 2048,
        }
    }
}
impl Rules {
    pub fn selected_formats(&self) -> formats::Selection {
        self.selection.clone().unwrap_or_else(|| {
            formats::Selection::legacy(&self.extensions, self.pictures, self.videos, self.others)
        })
    }
    pub fn set_formats(&mut self, selection: formats::Selection) {
        self.videos = selection.status(0) != Some(false);
        self.pictures = selection.status(1) != Some(false);
        self.others = (2..formats::LABELS.len()).any(|g| selection.status(g) != Some(false));
        self.extensions.clear();
        self.selection = Some(selection);
    }
    pub fn accepts(&self, kind: Kind) -> bool {
        match kind {
            Kind::Picture => self.pictures,
            Kind::Video => self.videos,
            Kind::Other => self.others,
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        let selected = self.selected_formats();
        if !selected.any() {
            return Err("請至少勾選一個檔案類別或副檔名。".into());
        }
        if !(self.exact
            || self.names
            || selected.status(1) != Some(false) && self.similar
            || selected.status(0) != Some(false) && (self.whole || self.clips))
        {
            return Err("所選檔案類別沒有啟用的判定規則。".into());
        }
        if self.mode > 2
            || !(1..=100).contains(&self.cpu_percent)
            || !(64..=8192).contains(&self.cache_mb)
            || !matches!(self.step_ms, 500 | 1000 | 2000)
            || !(1..=100).contains(&self.photo_min)
            || !(1..=100).contains(&self.movie_min)
            || !(1..=100).contains(&self.full_coverage)
            || self.clip_coverage > 100
            || self.clip_secs == 0
        {
            return Err("請將比對規則恢復預設後調整。".into());
        }
        Ok(())
    }
}

pub const LABELS: [&str; 6] = [
    "完全相同",
    "相似圖片",
    "相似影片",
    "片段重疊",
    "同名檔案",
    "未比對",
];
#[derive(Clone, Copy)]
pub struct Span {
    pub from: f64,
    pub to: f64,
    pub duration: f64,
}
impl Span {
    pub fn coverage(&self) -> f64 {
        ((self.to - self.from) * 100. / self.duration.max(0.001)).clamp(0., 100.)
    }
    pub fn text(&self) -> String {
        format!(
            "{}–{} ／ {}（{:.1}%）",
            clock(self.from),
            clock(self.to),
            clock(self.duration),
            self.coverage()
        )
    }
}
pub fn clock(t: f64) -> String {
    let tenths = (t.max(0.) * 10.).round() as u64;
    format!(
        "{:02}:{:02}:{:02}.{}",
        tenths / 36000,
        tenths / 600 % 60,
        tenths / 10 % 60,
        tenths % 10
    )
}

#[derive(Clone)]
pub struct Pair {
    pub left: usize,
    pub right: usize,
    pub tab: usize,
    pub score: Option<f32>,
    pub reason: String,
    pub spans: Option<[Span; 2]>,
}
mod match_groups;

#[derive(Default, Clone)]
pub struct Report {
    pub grouped: [match_groups::MatchGroups; 6],
    pub tabs: [Vec<Pair>; 6],
    pub issues: Vec<(usize, String)>,
    pub rules: Rules,
    pub seen: HashSet<usize>,
    pub roots: Vec<PathBuf>,
    pub cross: bool,
}
impl Report {
    pub fn count(&self) -> usize {
        self.grouped.iter().map(|t| t.groups.len()).sum()
    }
}

// No partial list is promoted to a completed comparison, even on cancellation.
pub enum Delta {
    Start,
    Exact(Vec<usize>),
    Match(Pair),
    Issue(usize, String),
}

fn suffix(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase()
}

pub struct Extensions(formats::Selection);
impl Extensions {
    pub fn allows(&self, path: &Path) -> bool {
        self.0.enabled(&suffix(path))
    }
}

type Member = (usize, usize); // catalog row, most specific comparison root
struct Media {
    copies: Vec<Member>,
}
impl Media {
    fn primary(&self) -> usize {
        self.copies[0].0
    }
    fn overlaps(&self, b: &Self, cross: bool) -> bool {
        !cross
            || self.copies.iter().any(|x| x.1 != b.copies[0].1)
            || b.copies.iter().any(|x| x.1 != self.copies[0].1)
    }
    fn publish(&self, b: &Self, cross: bool, c: &Control, pair: Pair) -> Result<(), String> {
        for &(left, root) in &self.copies {
            for &(right, other) in &b.copies {
                if cross && root == other {
                    continue;
                }
                c.check()?;
                c.matched(Pair {
                    left,
                    right,
                    ..pair.clone()
                })?;
            }
        }
        Ok(())
    }
    fn issue(&self, reason: String, c: &Control) {
        for &(id, _) in &self.copies {
            c.issue(id, reason.clone());
        }
    }
}

fn collapse(list: Vec<Member>, exact: &HashMap<usize, usize>) -> Vec<Media> {
    let mut positions = HashMap::new();
    let mut jobs = Vec::new();
    for pair in list {
        let key = exact.get(&pair.0).copied().unwrap_or(pair.0);
        let slot = *positions.entry(key).or_insert_with(|| {
            jobs.push(Media { copies: Vec::new() });
            jobs.len() - 1
        });
        jobs[slot].copies.push(pair);
    }
    jobs
}

pub fn find(data: &Catalog, cfg: &Settings, cache: &Path, c: &Control) -> Result<(), String> {
    let rules = &cfg.compare;
    rules.validate()?;
    let extensions = Extensions(rules.selected_formats());
    let available = std::thread::available_parallelism().map_or(1, |n| n.get());
    let workers = (available * rules.cpu_percent as usize)
        .div_ceil(100)
        .clamp(1, 64);
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(workers)
        .thread_name(|id| format!("AlderFlow compare {id}"))
        .build()
        .map_err(|e| format!("無法建立比對工作執行緒。{e}"))?;
    c.emit(Delta::Start);
    pool.install(|| scan(data, cfg, cache, &extensions, c))
}

fn scan(
    data: &Catalog,
    cfg: &Settings,
    cache: &Path,
    extensions: &Extensions,
    c: &Control,
) -> Result<(), String> {
    let rules = &cfg.compare;
    let rows = &data.rows;
    let mut exact = HashMap::new();
    if rules.exact {
        let groups = duplicates::find(
            rows,
            &cfg.scope,
            &cfg.exclude,
            cfg.cross,
            cache,
            rules,
            extensions,
            c,
        )?;
        for group in groups {
            let rep = group[0];
            for i in group {
                exact.insert(i, rep);
            }
        }
    }
    if !(rules.names
        || rules.pictures && rules.similar
        || rules.videos && (rules.whole || rules.clips))
    {
        return c.check();
    }
    let mut roots: Vec<_> = cfg.scope.iter().enumerate().collect();
    roots.sort_by_key(|(_, path)| std::cmp::Reverse(path.components().count()));
    let mut names: HashMap<(Kind, String), Vec<(usize, usize)>> = HashMap::new();
    let mut photos: Vec<(usize, usize)> = vec![];
    let mut videos = vec![];
    let mut identities = HashSet::new();
    c.stage("區分圖片、影片與其他檔案");
    for (i, row) in rows.iter().enumerate() {
        if i % 1024 == 0 {
            c.check()?;
        }
        if row.dir
            || row.online
            || row.links > 1
            || row.path == cache
            || !extensions.allows(&row.path)
        {
            continue;
        }
        let kind = Kind::of(&row.path);
        if !rules.accepts(kind)
            || duplicates::excluded(&row.path)
            || cfg
                .exclude
                .iter()
                .any(|p| duplicates::in_root(&row.path, p))
        {
            continue;
        }
        let root = if roots.is_empty() {
            0
        } else if let Some(&(root, _)) = roots
            .iter()
            .find(|(_, path)| duplicates::in_root(&row.path, path))
        {
            root
        } else {
            continue;
        };
        if row.identity.is_some_and(|id| !identities.insert(id)) {
            continue;
        }
        if rules.names {
            let key = (
                kind,
                row.path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_lowercase(),
            );
            let previous = names.entry(key).or_default();
            for &(j, other) in previous.iter() {
                c.check()?;
                if cfg.cross && root == other
                    || exact.get(&i).is_some_and(|g| exact.get(&j) == Some(g))
                {
                    continue;
                }
                let reason = if row.size == rows[j].size {
                    "完整檔名及大小一樣，未以檔名推定內容相同"
                } else {
                    "完整檔名一樣，但大小不同，請人工確認"
                };
                c.matched(Pair {
                    left: j,
                    right: i,
                    tab: 4,
                    score: None,
                    reason: reason.into(),
                    spans: None,
                })?;
            }
            previous.push((i, root))
        }
        if kind == Kind::Picture && rules.similar {
            photos.push((i, root))
        }
        if kind == Kind::Video && (rules.whole || rules.clips) {
            videos.push((i, root))
        }
    }
    drop(names);
    drop(identities);
    let photos = collapse(photos, &exact);
    let videos = collapse(videos, &exact);
    if photos.len() <= 1 && videos.len() <= 1 {
        return c.check();
    }
    let mb = if rules.cache { rules.cache_mb } else { 0 };
    features::using(&cfg.folder(), rows, mb, c, |storage| {
        if photos.len() > 1 {
            compare_images(&photos, rows, cfg, storage, c)?;
        }
        if videos.len() > 1 {
            compare_movies(&videos, rows, cfg, storage, c)?;
        }
        c.check()
    })
}

// Avoid holding the catalogue lock during I/O, decoding, scoring or publishing.
// Each worker inserts exactly once, so just one direction of a pair is tested.
fn run_jobs(
    list: &[Media],
    rows: &[Row],
    cap: usize,
    c: &Control,
    job: impl Fn(usize, usize) -> Result<(), String> + Sync,
) -> Result<(), String> {
    let cursor = AtomicUsize::new(0);
    let n = list.len().min(rayon::current_num_threads()).min(cap);
    let failed = std::sync::atomic::AtomicBool::new(false);
    (0..n).into_par_iter().try_for_each(|lane| {
        while !failed.load(Ordering::Relaxed) {
            c.check()?;
            let i = cursor.fetch_add(1, Ordering::Relaxed);
            if i >= list.len() {
                break;
            }
            if let Err(e) = job(i, lane) {
                failed.store(true, Ordering::Relaxed);
                return Err(e);
            }
            c.advance(&rows[list[i].primary()].path);
        }
        Ok(())
    })
}

fn cached<T>(
    row: &Row,
    variant: u32,
    storage: &Client,
    c: &Control,
    unpack: impl Fn(&[u8]) -> Option<T>,
    pack: fn(&T) -> Vec<u8>,
    make: impl FnOnce(&Path, Option<[u64; 6]>) -> Result<T, String>,
) -> Result<T, String> {
    duplicates::with_source_key(row, |path, key| {
        c.check()?;
        let eligible = key[3] != 0 && key[4] != 0 && key[5] != 0;
        if eligible {
            if let Some(value) = storage.get(key, variant).as_deref().and_then(unpack) {
                c.cache_hits.fetch_add(1, Ordering::Relaxed);
                return Ok(value);
            }
        }
        c.check()?;
        let value = make(path, eligible.then_some(key))?;
        if eligible {
            storage.put(key, variant, || pack(&value));
        }
        Ok(value)
    })
}

fn compare_images(
    list: &[Media],
    rows: &[Row],
    cfg: &Settings,
    storage: &Client,
    c: &Control,
) -> Result<(), String> {
    let r = &cfg.compare;
    c.phase("圖片特徵與構圖", list.len());
    let mut index = photo::SearchIndex::new(r.mode);
    index.set_crop(r.crop);
    let state = Mutex::new((index, Vec::<usize>::new()));
    let stored: Vec<OnceLock<photo::Fingerprint>> =
        (0..list.len()).map(|_| OnceLock::new()).collect();
    run_jobs(list, rows, 8, c, |i, _| {
        let b = &list[i];
        let row = &rows[b.primary()];
        let value = match cached(
            row,
            0x1000_0001,
            storage,
            c,
            photo::unpack,
            photo::pack,
            |path, _| photo::fingerprint(path),
        ) {
            Ok(sig) => sig,
            Err(e) => {
                c.check()?;
                b.issue(e, c);
                return Ok(());
            }
        };
        let image = stored[i].get_or_init(|| value);
        let ids = {
            let mut state = state.lock().unwrap();
            if r.mode == 0 {
                let v = state.1.clone();
                state.1.push(i);
                v
            } else {
                let v = state.0.candidates(image, c)?;
                state.0.insert(i, image);
                v
            }
        };
        ids.par_iter().with_min_len(128).try_for_each(|&j| {
            c.check()?;
            let a = &list[j];
            let prev = stored[j].get().expect("published fingerprint");
            if !a.overlaps(b, cfg.cross)
                || !photo::candidate(prev, image, r.photo_min as f32, r.crop)
            {
                return Ok(());
            }
            let score = photo::compare(prev, image, r.crop);
            if score.percent.is_finite() && score.percent >= r.photo_min as f32 {
                a.publish(
                    b,
                    cfg.cross,
                    c,
                    Pair {
                        left: a.primary(),
                        right: b.primary(),
                        tab: 1,
                        score: Some(score.percent),
                        spans: None,
                        reason: format!("{}，達到 {}% 的圖片門檻", score.reason, r.photo_min),
                    },
                )?;
            }
            Ok(())
        })
    })
}

fn video_features(
    row: &Row,
    storage: &Client,
    c: &Control,
    r: &Rules,
    engine: video_decode::Engine,
    probe_slot: Option<&OnceLock<Option<video::Signature>>>,
    window: Option<video_decode::Window>,
) -> Result<video::Signature, String> {
    let sparse = probe_slot.is_some();
    // Sparse search is only a candidate pass. Every final score uses the user's interval.
    let ms = if sparse {
        if r.step_ms == 2000 { 4000 } else { 3000 }
    } else {
        r.step_ms
    };
    let step = f64::from(ms) / 1000.;
    let full_key = |ms: u32| 0x2000_0000 | (u32::from(r.gpu) << 20) | ms;
    // Partial results never share a cache key with an entire video. A different
    // end time under the same start key is treated as a miss by covers().
    let variant = if let Some(w) = window {
        0x3000_0000 | (u32::from(r.gpu) << 24) | ((ms / 500) << 20) | w.first as u32
    } else {
        full_key(ms)
    };
    cached(
        row,
        variant,
        storage,
        c,
        |bytes| video::unpack(bytes).filter(|sig| window.is_none_or(|w| sig.covers(w, step))),
        video::pack,
        |path, key| {
            // A complete fine grid is also a source for any aligned coarser pass.
            if let Some(key) = key {
                for prior_ms in [2000, 1000, 500] {
                    if prior_ms > ms || prior_ms == ms && window.is_none() || ms % prior_ms != 0 {
                        continue;
                    }
                    c.check()?;
                    if let Some(sig) = storage
                        .get(key, full_key(prior_ms))
                        .as_deref()
                        .and_then(video::unpack)
                    {
                        if let Some(value) = sig.resample(step, window) {
                            if let Some(slot) = probe_slot.filter(|_| prior_ms == r.step_ms) {
                                let _ = slot.set(Some(sig));
                            }
                            c.cache_hits.fetch_add(1, Ordering::Relaxed);
                            return Ok(value);
                        }
                    }
                }
            }
            let fine_step = sparse.then_some(f64::from(r.step_ms) / 1000.);
            let (samples, hw, grid) =
                video_decode::sample_for_compare(path, step, c, engine, window, fine_step)?;
            let meter = if hw { &c.gpu_count } else { &c.cpu_count };
            meter.fetch_add(1, Ordering::Relaxed);
            c.check()?;
            let sig = video::signature(samples, grid)?;
            if let Some(slot) = probe_slot.filter(|_| grid != step) {
                let probe = sig
                    .resample(step, None)
                    .ok_or("影片粗取樣與精比時間軸不一致")?;
                if let Some(key) = key {
                    storage.put(key, full_key(r.step_ms), || video::pack(&sig));
                }
                // This worker has not published its coarse probe yet. Retain the
                // fine grid in memory even when the on-disk cache is disabled.
                let _ = slot.set(Some(sig));
                Ok(probe)
            } else {
                Ok(sig)
            }
        },
    )
}

fn compare_movies(
    list: &[Media],
    rows: &[Row],
    cfg: &Settings,
    storage: &Client,
    c: &Control,
) -> Result<(), String> {
    let rules = &cfg.compare;
    let step = f64::from(rules.step_ms) / 1000.;
    let sparse = rules.mode == 2 && (!rules.clips || rules.clip_secs >= 9);
    c.phase(
        if sparse {
            "影片粗取樣與候選片段精比"
        } else {
            "影片取樣與時間序列比對"
        },
        list.len(),
    );
    let state = Mutex::new((video::SearchIndex::new(rules.mode), Vec::<usize>::new()));
    let stored: Vec<OnceLock<Option<video::Signature>>> =
        (0..list.len()).map(|_| OnceLock::new()).collect();
    let probes: Vec<OnceLock<video::Signature>> =
        (0..list.len()).map(|_| OnceLock::new()).collect();
    let load = |i: usize, coarse: bool, engine: video_decode::Engine| {
        let b = &list[i];
        match video_features(
            &rows[b.primary()],
            storage,
            c,
            rules,
            engine,
            coarse.then_some(&stored[i]),
            None,
        ) {
            Ok(sig) => Some(sig),
            Err(e) => {
                if !c.cancelled.load(Ordering::Relaxed) {
                    b.issue(e, c);
                }
                None
            }
        }
    };
    let get_dense = |i: usize, engine| stored[i].get_or_init(|| load(i, false, engine)).as_ref();
    // Each job owns at most one decoder. No file-ID sharding: available
    // workers need not wait behind another file with the same parity.
    let engines = video_decode::engines(rules.gpu, rayon::current_num_threads(), list.len());
    run_jobs(list, rows, engines.len(), c, |i, lane| {
        let engine = engines[lane];
        let dense = |idx| get_dense(idx, engine);
        let b = &list[i];
        let probe = if sparse {
            let Some(coarse) = load(i, true, engine) else {
                return c.check();
            };
            probes[i].get_or_init(|| coarse)
        } else {
            let Some(fine) = dense(i) else {
                return c.check();
            };
            fine
        };
        let ids = {
            let mut state = state.lock().unwrap();
            if rules.mode == 0 {
                let v = state.1.clone();
                state.1.push(i);
                v
            } else {
                let v = state.0.candidates(probe, c)?;
                state.0.insert(i, probe);
                v
            }
        };
        let compare = |prev: &video::Signature, video: &video::Signature| {
            video::compare(
                prev,
                video,
                rules.movie_min as f32,
                rules.clip_secs as f64,
                rules.clip_coverage as f32,
                rules.full_coverage as f32,
                rules.speed,
                c,
            )
        };
        let check = |&j: &usize| -> Result<(), String> {
            c.check()?;
            let a = &list[j];
            if !a.overlaps(b, cfg.cross) {
                return Ok(());
            }
            let mut confirmed = None;
            if sparse && rules.clips && !rules.speed {
                let prior = probes[j].get().expect("published video probe");
                if let Some((first_short, w)) =
                    video::clip_window(prior, probe, step, rules.movie_min as f32, c)?
                {
                    let (short, long) = if first_short { (j, i) } else { (i, j) };
                    if stored[long].get().is_none() {
                        let Some(short_sig) = dense(short) else {
                            return c.check();
                        };
                        if let Ok(part) = video_features(
                            &rows[list[long].primary()],
                            storage,
                            c,
                            rules,
                            engine,
                            None,
                            Some(w),
                        ) {
                            let hits = if first_short {
                                compare(short_sig, &part)?
                            } else {
                                compare(&part, short_sig)?
                            };
                            if hits.iter().any(|h| !h.full || rules.whole) {
                                confirmed = Some(hits);
                            }
                        }
                        c.check()?;
                    }
                }
            }
            let hits = if let Some(hits) = confirmed {
                hits
            } else {
                let Some(prev) = dense(j) else {
                    return c.check();
                };
                let Some(video) = dense(i) else {
                    return c.check();
                };
                compare(prev, video)?
            };
            for hit in hits {
                if hit.full && !rules.whole
                    || !hit.full && !rules.clips
                    || !hit.percent.is_finite()
                    || hit.percent < rules.movie_min as f32
                {
                    continue;
                }
                let spans = [
                    Span {
                        from: hit.a_start,
                        to: hit.a_end,
                        duration: hit.a_duration,
                    },
                    Span {
                        from: hit.b_start,
                        to: hit.b_end,
                        duration: hit.b_duration,
                    },
                ];
                let label = if hit.full {
                    format!("雙方覆蓋率達 {}%", rules.full_coverage)
                } else {
                    format!(
                        "片段至少 {} 秒、覆蓋短片至少 {}%",
                        rules.clip_secs, rules.clip_coverage
                    )
                };
                a.publish(
                    b,
                    cfg.cross,
                    c,
                    Pair {
                        left: a.primary(),
                        right: b.primary(),
                        tab: if hit.full { 2 } else { 3 },
                        score: Some(hit.percent),
                        spans: Some(spans),
                        reason: format!(
                            "{}。{}，畫面門檻 {}%，每 {step} 秒取樣",
                            hit.reason, label, rules.movie_min
                        ),
                    },
                )?;
            }
            Ok(())
        };
        // Only the sparse path may need additional decoders for candidate
        // pairs. Keep these within the worker cap while scoring dense pairs
        // in parallel using their already published, immutable signatures.
        if sparse {
            ids.iter().try_for_each(check)
        } else {
            ids.par_iter().try_for_each(check)
        }
    })
}

mod duplicate_csv;
pub use duplicate_csv::export;

pub fn preview(row: &Row, t: Option<f64>) -> Result<image::RgbaImage, String> {
    duplicates::with_source(row, |path| match Kind::of(path) {
        Kind::Picture => photo::preview(path),
        Kind::Video => video_decode::still(path, t.unwrap_or(0.)),
        Kind::Other => Err("請從檔案位置開啟這個格式。".into()),
    })
}
