//! Files inside archives are virtual rows. They never go to the Shell clipboard,
//! native file drags or the filesystem watcher.
use super::*;
use crate::archive::Archive;

pub(super) fn supported(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip") || ext.eq_ignore_ascii_case("7z"))
}

fn archive_for(
    path: &Path,
    previous: Option<Arc<Archive>>,
) -> Result<Option<Arc<Archive>>, String> {
    if let Some(cached) = previous.filter(|archive| path.starts_with(&archive.path)) {
        return Ok(Some(cached));
    }
    let Some(root) = path
        .ancestors()
        .find(|part| supported(part) && part.is_file())
    else {
        return Ok(None);
    };
    Archive::open(root)
        .map(|archive| Some(Arc::new(archive)))
        .map_err(|err| crate::tf!("無法開啟壓縮檔。{err}", "圧縮ファイルを開けません。{err}", "Couldn’t open the archive. {err}"))
}

// Both path navigation controls use the same immediate children and natural ordering.
pub(super) fn folders(
    path: &Path,
    previous: Option<Arc<Archive>>,
    hidden: bool,
    cancel: &AtomicBool,
) -> Result<Vec<PathBuf>, String> {
    let Some(archive) = archive_for(path, previous)? else {
        return model::child_directories(path, hidden, cancel);
    };
    let mut entries = archive.entries(path)?;
    entries.retain(|entry| entry.dir);
    model::sort(&mut entries, 0, false);
    Ok(entries.into_iter().map(|entry| entry.path).collect())
}

pub(super) fn listing(
    path: &Path,
    previous: Option<Arc<Archive>>,
    hidden: bool,
    query: Option<&str>,
    cancel: &AtomicBool,
) -> (Result<Vec<Entry>, String>, Option<Arc<Archive>>) {
    let archive = match archive_for(path, previous) {
        Ok(Some(archive)) => archive,
        Ok(None) => return (model::scan(path, hidden, query, cancel), None),
        Err(error) => return (Err(error), None),
    };
    (archive.entries(path), Some(archive))
}

#[derive(Clone)]
pub(crate) struct Extraction {
    pub source: PathBuf,
    pub base: PathBuf,
    pub selected: Vec<PathBuf>,
    pub dest: PathBuf,
    pub index: Option<Arc<Archive>>,
}
impl Extraction {
    pub(super) fn inside(
        index: Arc<Archive>,
        dir: PathBuf,
        selected: Vec<PathBuf>,
        dest: PathBuf,
    ) -> Self {
        let source = index.path.clone();
        let base = if selected.is_empty() {
            source.clone()
        } else {
            dir
        };
        Self {
            source,
            base,
            selected,
            dest,
            index: Some(index),
        }
    }

    pub(crate) fn extract(&self) -> Result<Vec<crate::history::Effect>, String> {
        match &self.index {
            Some(index) => index.extract(&self.base, &self.selected, &self.dest),
            None => Archive::open(&self.source)?.extract(&self.base, &self.selected, &self.dest),
        }
    }
}

impl Browser {
    pub(super) fn choose_extraction(&mut self, only: Option<PathBuf>, cx: &mut Cx) {
        let tab = self.tab();
        let mut request = if let Some(archive) = tab.archive.clone() {
            let selected = only.map(|path| vec![path]).unwrap_or_else(|| tab.paths());
            Extraction::inside(archive, tab.path.clone(), selected, PathBuf::new())
        } else {
            let Some(source) = tab.paths().into_iter().next() else {
                return;
            };
            Extraction {
                base: source.clone(),
                source,
                selected: vec![],
                index: None,
                dest: PathBuf::new(),
            }
        };
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(crate::tr!("選擇解壓縮目的資料夾", "展開先のフォルダーを選択", "Choose a folder to extract to").into()),
        });
        cx.spawn(async move |this, cx| {
            let result = picker.await;
            let _ = this.update(cx, |this, cx| {
                if this.dialog.is_some() || this.rename_panel.is_some() {
                    return;
                }
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(dir) = paths.into_iter().next() {
                            request.dest = dir;
                            this.problem.clear();
                            this.menu = None;
                            this.detail = None;
                            this.dialog = Some(Modal::Extract(request));
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => this.error(crate::tr!("無法開啟資料夾選擇視窗", "フォルダーの選択画面を開けません", "Couldn’t open the folder picker")),
                }
                cx.notify()
            });
        })
        .detach();
    }

    pub(super) fn archive_preview(&mut self, index: Arc<Archive>, e: &Entry, cx: &mut Cx) {
        let path = e.path.clone();
        let file = path.clone();
        let task = cx.background_spawn(async move {
            match image_preview(&index, &file) {
                Ok(image) => Preview::Embedded(image),
                Err(reason) => Preview::Info(reason),
            }
        });
        cx.spawn(async move |this, cx| {
            let detail = task.await;
            let _ = this.update(cx, |this, cx| {
                if matches!(&this.dialog,Some(Modal::Preview(item)) if item.path==path)
                    && this.tab().archive.is_some()
                {
                    this.detail = Some(detail);
                    cx.notify()
                }
            });
        })
        .detach();
    }
}

fn image_preview(index: &Archive, path: &Path) -> Result<Arc<RenderImage>, String> {
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    if !matches!(
        ext.as_str(),
        "png"
            | "apng"
            | "jpeg"
            | "jpg"
            | "jpe"
            | "jfif"
            | "bmp"
            | "webp"
            | "gif"
            | "ico"
            | "tif"
            | "tiff"
    ) {
        return Err(crate::tr!(
            "此格式請先解壓縮，再使用預設應用程式開啟。",
            "この形式は展開してから既定のアプリで開いてください。",
            "Extract this file first, then open it with the default app."
        ).into());
    }
    let bytes = index.preview(path)?;
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(192 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader
        .into_decoder()
        .map_err(|e| crate::tf!("無法預覽圖片。{e}", "画像をプレビューできません。{e}", "Couldn’t preview the image. {e}"))?;
    use image::ImageDecoder;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > 40_000_000
        || decoder.total_bytes() > 192 * 1024 * 1024
    {
        return Err(crate::tr!(
            "圖片尺寸過大，請先解壓縮再開啟。",
            "画像が大きすぎます。展開してから開いてください。",
            "The image is too large to preview. Extract it before opening."
        ).into());
    }
    let orientation = decoder.orientation().ok();
    let mut image =
        image::DynamicImage::from_decoder(decoder).map_err(|e| crate::tf!(
            "無法解碼圖片。{e}",
            "画像をデコードできません。{e}",
            "Couldn’t decode the image. {e}"
        ))?;
    if let Some(direction) = orientation {
        image.apply_orientation(direction)
    }
    if width > 2000 || height > 2000 {
        image = image.thumbnail(2000, 2000)
    }
    let mut pixels = image.into_rgba8();
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Ok(Arc::new(RenderImage::new([image::Frame::new(pixels)])))
}
