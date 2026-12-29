//! Windows Shell supplies thumbnails. GPUI owns only a bounded set of decoded pixels.
use super::*;
mod native;
use image::{Frame, RgbaImage};
use native::ShellThumbnails;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{Condvar, Mutex},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum LayoutMode {
    Details,
    Medium,
    Large,
    ExtraLarge,
}
impl LayoutMode {
    pub(super) fn edge(self) -> f32 {
        match self {
            Self::Details => 22.,
            Self::Medium => 64.,
            Self::Large => 110.,
            Self::ExtraLarge => 194.,
        }
    }
    pub(super) fn cols(self, width: f32) -> usize {
        if self == Self::Details {
            return 1;
        }
        let min = match self {
            Self::Medium => 90.,
            Self::Large => 129.,
            _ => 216.,
        };
        (((width - 18.) / min).floor() as usize).max(1)
    }
    pub(super) fn step(self, bigger: bool) -> Self {
        use LayoutMode::*;
        match (self, bigger) {
            (Details, true) | (Large, false) => Medium,
            (Medium, true) | (ExtraLarge, false) => Large,
            (Medium, false) | (Details, false) => Details,
            (Large, true) | (ExtraLarge, true) => ExtraLarge,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Media {
    Photo,
    Movie,
}
pub(super) fn media(file: &Entry) -> Option<Media> {
    if file.dir {
        return None;
    }
    let ext = file.path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" | "jpe" | "png" | "apng" | "gif" | "bmp" | "dib" | "webp" | "tif"
        | "tiff" | "avif" | "heif" | "heic" | "jfif" | "ico" | "jxr" | "wdp" | "hif" | "jxl"
        | "svg" | "psd" | "dng" | "cr2" | "cr3" | "arw" | "nef" | "nrw" | "raw" | "raf" | "rw2"
        | "orf" | "pef" | "srw" | "crw" | "tga" => Some(Media::Photo),
        "mp4" | "mov" | "mkv" | "avi" | "webm" | "wmv" | "m4v" | "mpg" | "mpeg" | "3gp" | "3g2"
        | "mts" | "m2ts" | "m2v" | "mpe" | "vob" | "asf" | "flv" | "f4v" | "ogv" | "divx"
        | "mxf" | "ts" | "mpv" | "hevc" | "h264" | "h265" => Some(Media::Movie),
        _ => None,
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    path: PathBuf,
    modified: u64,
    bytes: u64,
    edge: u32,
}
type Picture = Arc<RenderImage>;
struct Cached {
    image: Option<Picture>,
    bytes: usize,
    last_use: u64,
    created: Instant,
}

#[derive(Default)]
struct Requests {
    waiting: VecDeque<Key>,
    inflight: HashSet<Key>,
    shutdown: bool,
}

#[derive(Default)]
struct Scheduler {
    requests: Mutex<Requests>,
    ready: Condvar,
}
impl Scheduler {
    fn request(&self, key: Key) {
        let mut q = self.requests.lock().unwrap_or_else(|e| e.into_inner());
        if !q.inflight.insert(key.clone()) {
            return;
        }
        // Scrolling rapidly should not enqueue the entire folder.
        if q.waiting.len() >= 320 {
            if let Some(skipped) = q.waiting.pop_front() {
                q.inflight.remove(&skipped);
            }
        }
        q.waiting.push_back(key);
        self.ready.notify_one();
    }
    fn next(&self) -> Option<Key> {
        let mut q = self.requests.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if q.shutdown {
                return None;
            }
            // Most recently drawn rows take precedence over older off-screen requests.
            if let Some(k) = q.waiting.pop_back() {
                return Some(k);
            }
            q = self.ready.wait(q).unwrap_or_else(|e| e.into_inner());
        }
    }
    fn finished(&self, key: &Key) {
        self.requests
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .inflight
            .remove(key);
    }
}
fn work(queue: Arc<Scheduler>, send: async_channel::Sender<(Key, Option<Picture>)>) {
    let shell = ShellThumbnails::new();
    while let Some(key) = queue.next() {
        let image = shell
            .as_ref()
            .and_then(|s| s.load(&key.path, key.edge))
            .and_then(|(w, h, pixels)| RgbaImage::from_raw(w, h, pixels))
            // Frame is only a byte container here. Both GPUI and Shell use BGRA.
            .map(|buffer| Arc::new(RenderImage::new([Frame::new(buffer)])));
        if send.send_blocking((key, image)).is_err() {
            break;
        }
    }
}

pub(super) struct Thumbnails {
    queue: Arc<Scheduler>,
    cache: HashMap<Key, Cached>,
    usage: usize,
    clock: u64,
}
impl Thumbnails {
    pub(super) fn new(cx: &mut Cx) -> Self {
        let queue = Arc::new(Scheduler::default());
        let (send, recv) = async_channel::bounded(24);
        for i in 0..2 {
            let jobs = queue.clone();
            let channel = send.clone();
            let _ = std::thread::Builder::new()
                .name(format!("AlderFlow thumbnail {i}"))
                .spawn(move || work(jobs, channel));
        }
        cx.spawn(async move |app, cx| {
            while let Ok(first) = recv.recv().await {
                if app
                    .update(cx, |app, cx| {
                        app.thumbs.save(first, cx);
                        for _ in 0..20 {
                            let Ok(next) = recv.try_recv() else { break };
                            app.thumbs.save(next, cx);
                        }
                        cx.notify()
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            queue,
            cache: HashMap::new(),
            usage: 0,
            clock: 0,
        }
    }

    pub(super) fn picture(
        &mut self,
        file: &Entry,
        mode: LayoutMode,
        scale: f32,
    ) -> Option<Picture> {
        media(file)?;
        let device_px = (mode.edge() * scale).ceil() as u32;
        let edge = device_px.next_multiple_of(32).clamp(32, 512);
        let key = Key {
            path: file.path.clone(),
            modified: file.modified,
            bytes: file.size,
            edge,
        };
        self.clock += 1;
        if let Some(saved) = self.cache.get_mut(&key) {
            if saved.image.is_some() || saved.created.elapsed() < Duration::from_secs(45) {
                saved.last_use = self.clock;
                return saved.image.clone();
            }
            self.cache.remove(&key);
        }
        self.queue.request(key);
        None
    }
    fn save(&mut self, (key, image): (Key, Option<Picture>), cx: &mut Cx) {
        self.queue.finished(&key);
        let bytes = image
            .as_ref()
            .and_then(|v| v.as_bytes(0))
            .map_or(0, |v| v.len());
        self.clock += 1;
        self.usage += bytes;
        self.cache.insert(
            key,
            Cached {
                image,
                bytes,
                last_use: self.clock,
                created: Instant::now(),
            },
        );
        while self.usage > 96 * 1024 * 1024 || self.cache.len() > 1500 {
            let Some(old) = self
                .cache
                .iter()
                .min_by_key(|(_, v)| v.last_use)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some(removed) = self.cache.remove(&old) {
                self.usage -= removed.bytes;
                if let Some(pic) = removed.image {
                    cx.drop_image(pic, None)
                }
            }
        }
    }
}
impl Drop for Thumbnails {
    fn drop(&mut self) {
        let mut q = self
            .queue
            .requests
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        q.shutdown = true;
        self.queue.ready.notify_all();
    }
}

impl Tab {
    pub(super) fn mode(&self) -> LayoutMode {
        self.layout.unwrap_or(if self.media_folder {
            LayoutMode::Large
        } else {
            LayoutMode::Details
        })
    }
}

impl Browser {
    pub(super) fn layout(&mut self, p: usize, mode: LayoutMode, win: &mut Window, cx: &mut Cx) {
        self.activate(p, win, cx);
        let w = f32::from(win.viewport_size().width);
        let width = self.pane_width(w);
        let tab = self.panels[p].tab_mut();
        let previous = tab.mode();
        tab.layout = Some(mode);
        if mode == previous {
            return;
        }
        let old_cols = previous.cols(width);
        let new_cols = mode.cols(width);
        let base = tab.scroll.0.borrow().base_handle.clone();
        let old_row = if previous == LayoutMode::Details {
            if tab.query.is_empty() { 34. } else { 50. }
        } else {
            previous.edge() + 53.
        };
        let top = (-f32::from(base.offset().y) / old_row).floor() as usize * old_cols;
        let last =
            top + ((f32::from(base.bounds().size.height) / old_row).ceil() as usize + 1) * old_cols;
        let target = tab
            .cursor
            .filter(|i| (top..last).contains(i))
            .unwrap_or(top);
        tab.scroll = UniformListScrollHandle::new();
        if !tab.entries.is_empty() {
            tab.scroll.scroll_to_item_strict(
                target.min(tab.entries.len() - 1) / new_cols,
                ScrollStrategy::Top,
            );
        }
        cx.notify()
    }
}
