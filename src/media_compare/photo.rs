//! Offline perceptual comparison. Decoders and COM objects stay on the calling
//! worker. Only the compact, immutable signatures are shared between threads.
use image::{DynamicImage, ImageDecoder, ImageReader, Limits, RgbaImage, metadata::Orientation};
use std::{os::windows::ffi::OsStrExt, path::Path, ptr, sync::Arc};
use windows::{
    Win32::{
        Foundation::{GENERIC_READ, RPC_E_CHANGED_MODE},
        Graphics::Imaging::{
            CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapFrameDecode,
            IWICImagingFactory, WICBitmapInterpolationModeFant, WICConvertBitmapSource,
            WICDecodeMetadataCacheOnDemand,
        },
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize,
            StructuredStorage::{PROPVARIANT, PropVariantClear, PropVariantToUInt16},
        },
    },
    core::{PCWSTR, w},
};

const EDGE: u32 = 128;
const MAX_EDGE: u32 = 32_768;
const MAX_PIXELS: u64 = 64_000_000;
const MAX_BYTES: u64 = 256 * 1024 * 1024;

struct Layout {
    width: u32,
    height: u32,
    dest_w: u32,
    dest_h: u32,
    orientation: Orientation,
}

impl Layout {
    fn new(w: u32, h: u32, orientation: Orientation, preview: bool) -> Result<Self, String> {
        if w == 0
            || h == 0
            || w > MAX_EDGE
            || h > MAX_EDGE
            || u64::from(w) * u64::from(h) > MAX_PIXELS
        {
            return Err(format!("圖片尺寸 {w} × {h} 無效或超過解碼上限"));
        }
        let swap = matches!(
            orientation,
            Orientation::Rotate90
                | Orientation::Rotate270
                | Orientation::Rotate90FlipH
                | Orientation::Rotate270FlipH
        );
        let (width, height) = if swap { (h, w) } else { (w, h) };
        let (dest_w, dest_h) = if preview {
            let scale = (600. / width as f64).min(400. / height as f64).min(1.);
            (
                ((w as f64 * scale).round() as u32).max(1),
                ((h as f64 * scale).round() as u32).max(1),
            )
        } else {
            (EDGE, EDGE)
        };
        Ok(Self {
            width,
            height,
            dest_w,
            dest_h,
            orientation,
        })
    }

    fn finish(self, mut image: DynamicImage) -> Decoded {
        // Orient after reduction to avoid rotating a second full-resolution copy.
        image.apply_orientation(self.orientation);
        Decoded {
            width: self.width,
            height: self.height,
            pixels: image.into_rgba8(),
        }
    }
}

struct Decoded {
    width: u32,
    height: u32,
    // Premultiplied during filtering so invisible RGB values cannot bleed into edges.
    pixels: RgbaImage,
}

fn decode(path: &Path, preview: bool) -> Result<Decoded, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("無法讀取圖片資訊：{e}"))?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return Err("圖片不是一般檔案或檔案超過 256 MiB".into());
    }
    let mut reader = ImageReader::open(path)
        .and_then(|r| r.with_guessed_format())
        .map_err(|e| format!("無法開啟圖片：{e}"))?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_EDGE);
    limits.max_image_height = Some(MAX_EDGE);
    limits.max_alloc = Some(MAX_BYTES);
    reader.limits(limits);
    let mut decoder = match reader.into_decoder() {
        Ok(d) => d,
        Err(image::ImageError::Unsupported(_)) => return wic_decode(path, preview),
        Err(e) => return Err(format!("無法讀取圖片標頭：{e}")),
    };
    let (w, h) = decoder.dimensions();
    if decoder.total_bytes() > MAX_BYTES {
        return Err("圖片解碼後超過 256 MiB".into());
    }
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let layout = Layout::new(w, h, orientation, preview)?;
    let mut image = match DynamicImage::from_decoder(decoder) {
        Ok(image) => image,
        Err(image::ImageError::Unsupported(_)) => return wic_decode(path, preview),
        Err(e) => return Err(format!("無法解碼圖片：{e}")),
    };
    if image.color().has_alpha() {
        let mut pixels = image.into_rgba8();
        for p in pixels.pixels_mut() {
            let a = u16::from(p[3]);
            if a == 255 {
                continue;
            }
            for c in &mut p.0[..3] {
                *c = ((u16::from(*c) * a + 127) / 255) as u8;
            }
        }
        image = DynamicImage::ImageRgba8(pixels);
    }
    let scaled = if (w, h) == (layout.dest_w, layout.dest_h) {
        image
    } else {
        image.thumbnail_exact(layout.dest_w, layout.dest_h)
    };
    Ok(layout.finish(scaled))
}

struct Com;
impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

fn wic_orientation(frame: &IWICBitmapFrameDecode) -> Orientation {
    let Ok(reader) = (unsafe { frame.GetMetadataQueryReader() }) else {
        return Orientation::NoTransforms;
    };
    for key in [
        w!("/app1/ifd/{ushort=274}"),
        w!("/ifd/{ushort=274}"),
        w!("/eXIf/ifd/{ushort=274}"),
        w!("/heif/ifd/{ushort=274}"),
    ] {
        let mut value = PROPVARIANT::default();
        let n = unsafe {
            let result = reader
                .GetMetadataByName(key, &mut value)
                .and_then(|_| PropVariantToUInt16(&value));
            let _ = PropVariantClear(&mut value);
            result
        };
        if let Some(o) = n
            .ok()
            .and_then(|v| u8::try_from(v).ok())
            .and_then(Orientation::from_exif)
        {
            return o;
        }
    }
    Orientation::NoTransforms
}

fn wic_error(e: windows::core::Error) -> String {
    format!("Windows 無法解碼圖片，可能缺少此格式的本機解碼器：{e}")
}

fn wic_decode(path: &Path, preview: bool) -> Result<Decoded, String> {
    let mut name: Vec<_> = path.as_os_str().encode_wide().collect();
    if name.contains(&0) {
        return Err("圖片路徑無效".into());
    }
    name.push(0);
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let _com = if hr == RPC_E_CHANGED_MODE {
        // The worker already has a different apartment. Borrow it without uninitializing it.
        None
    } else {
        hr.ok().map_err(wic_error)?;
        Some(Com)
    };
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                .map_err(wic_error)?;
        let decoder = factory
            .CreateDecoderFromFilename(
                PCWSTR(name.as_ptr()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
            .map_err(wic_error)?;
        let frame = decoder.GetFrame(0).map_err(wic_error)?;
        let (mut width, mut height) = (0, 0);
        frame.GetSize(&mut width, &mut height).map_err(wic_error)?;
        let layout = Layout::new(width, height, wic_orientation(&frame), preview)?;
        let source =
            WICConvertBitmapSource(&GUID_WICPixelFormat32bppPBGRA, &frame).map_err(wic_error)?;
        let scaler = factory.CreateBitmapScaler().map_err(wic_error)?;
        scaler
            .Initialize(
                &source,
                layout.dest_w,
                layout.dest_h,
                WICBitmapInterpolationModeFant,
            )
            .map_err(wic_error)?;
        let output =
            WICConvertBitmapSource(&GUID_WICPixelFormat32bppPBGRA, &scaler).map_err(wic_error)?;
        let mut pixels = RgbaImage::new(layout.dest_w, layout.dest_h);
        output
            .CopyPixels(ptr::null(), layout.dest_w * 4, pixels.as_mut())
            .map_err(wic_error)?;
        for p in pixels.pixels_mut() {
            p.0.swap(0, 2);
        }
        Ok(layout.finish(DynamicImage::ImageRgba8(pixels)))
    }
}

/// Return straight RGBA, with EXIF orientation applied and no enlargement.
pub fn preview(path: &Path) -> Result<RgbaImage, String> {
    let mut pixels = decode(path, true)?.pixels;
    for p in pixels.pixels_mut() {
        let alpha = u32::from(p[3]);
        if alpha == 0 || alpha == 255 {
            continue;
        }
        for c in &mut p.0[..3] {
            *c = ((u32::from(*c) * 255 + alpha / 2) / alpha).min(255) as u8;
        }
    }
    Ok(pixels)
}

// Margins per side on the normalized image. Test a single cropped source
// against the whole other picture; never match two isolated interior patches.
const MARGINS: [(usize, usize); 8] = [
    (0, 0),
    (3, 3),
    (6, 6),
    (10, 10),
    (4, 0),
    (8, 0),
    (0, 4),
    (0, 8),
];
const COUNT: usize = MARGINS.len();
const STRIDE: usize = EDGE as usize + 1;

#[derive(Clone)]
pub struct Fingerprint(Arc<Features>);

pub struct Score {
    pub percent: f32,
    pub reason: String,
}

struct Features {
    width: u32,
    height: u32,
    quick: [Quick; COUNT],
    detail: [Detail; COUNT],
}

#[derive(Default, Clone, Copy)]
struct Quick {
    // Two bit planes per test: positive and negative, with a neutral noise band.
    tone: [u64; 2],
    horizontal: [u64; 2],
    vertical: [u64; 2],
    color_sum: [u16; 4],
    log_ratio: f32,
    cap: f32,
}

struct Detail {
    luma: [u8; 256],
    tiles: [[u8; 4]; 16],
    mean: f32,
    variance_sum: f32,
    gradient_energy: f32,
}

fn integral(pixels: &RgbaImage) -> Vec<[u32; 4]> {
    let mut prefix = vec![[0_u32; 4]; STRIDE * STRIDE];
    for (y, row) in pixels.rows().enumerate() {
        let mut sum = [0_u32; 4];
        for (x, p) in row.enumerate() {
            let dest = (y + 1) * STRIDE + x + 1;
            let above = prefix[dest - STRIDE];
            for c in 0..4 {
                sum[c] += u32::from(p[c]);
                prefix[dest][c] = above[c] + sum[c];
            }
        }
    }
    prefix
}

fn encode(bits: &mut [u64; 2], index: usize, delta: i32) {
    if delta > 4 {
        bits[0] |= 1 << index;
    } else if delta < -4 {
        bits[1] |= 1 << index;
    }
}

fn describe(prefix: &[[u32; 4]], w: u32, h: u32, margins: (usize, usize)) -> (Quick, Detail) {
    let (mx, my) = margins;
    let width = EDGE as usize - 2 * mx;
    let height = EDGE as usize - 2 * my;
    let mut q = Quick {
        log_ratio: ((w as f32 * width as f32) / (h as f32 * height as f32)).ln(),
        cap: 100.,
        ..Quick::default()
    };
    let mut luma = [0_u8; 256];
    let mut coarse = [0_i32; 64];
    let mut tile_sums = [[0_u16; 4]; 16];
    let mut sum = 0_i32;
    let mut squares = 0_i32;
    let mut energy = 0_i32;
    for y in 0..16 {
        let top = my + (y * height + 8) / 16;
        let bottom = my + ((y + 1) * height + 8) / 16;
        for x in 0..16 {
            let left = mx + (x * width + 8) / 16;
            let right = mx + ((x + 1) * width + 8) / 16;
            let n = ((right - left) * (bottom - top)) as u32;
            let mut rgba = [0_u16; 4];
            for c in 0..4 {
                let area = prefix[bottom * STRIDE + right][c] + prefix[top * STRIDE + left][c]
                    - prefix[top * STRIDE + right][c]
                    - prefix[bottom * STRIDE + left][c];
                rgba[c] = ((area + n / 2) / n) as u16;
            }
            // Neutral background, plus an independent alpha channel in each color tile.
            let matte = (255 - rgba[3]) / 2;
            for c in &mut rgba[..3] {
                *c = (*c + matte).min(255);
            }
            let value = ((54 * rgba[0] + 183 * rgba[1] + 19 * rgba[2] + 128) / 256) as i32;
            let i = y * 16 + x;
            luma[i] = value as u8;
            sum += value;
            squares += value * value;
            if x > 0 {
                energy += (value - i32::from(luma[i - 1])).pow(2);
            }
            if y > 0 {
                energy += (value - i32::from(luma[i - 16])).pow(2);
            }
            coarse[(y / 2) * 8 + x / 2] += value;
            let cell = &mut tile_sums[(y / 4) * 4 + x / 4];
            for c in 0..4 {
                cell[c] += rgba[c];
            }
        }
    }
    let mean = sum as f32 / 256.;
    let variance_sum = (squares as f32 - mean * sum as f32).max(0.);
    let mut tiles = [[0_u8; 4]; 16];
    for (tile, sums) in tiles.iter_mut().zip(tile_sums) {
        for c in 0..4 {
            tile[c] = ((sums[c] + 8) / 16) as u8;
            q.color_sum[c] += u16::from(tile[c]);
        }
    }
    for i in 0..64 {
        let v = coarse[i];
        encode(&mut q.tone, i, (v - (sum + 32) / 64) / 4);
        if i % 8 < 7 {
            encode(&mut q.horizontal, i, (v - coarse[i + 1]) / 4);
        }
        if i < 56 {
            encode(&mut q.vertical, i, (v - coarse[i + 8]) / 4);
        }
    }
    // A low-information thumbnail cannot independently establish a close match.
    let deviation = (variance_sum / 256.).sqrt();
    q.cap = if deviation < 2.5 || q.color_sum[3] < 16 * 3 {
        45.
    } else if mean < 11. || mean > 249. || w.min(h) < 5 {
        68.
    } else if deviation < 6. {
        79.
    } else {
        100.
    };
    (
        q,
        Detail {
            luma,
            tiles,
            mean,
            variance_sum,
            gradient_energy: energy as f32,
        },
    )
}

pub fn fingerprint(path: &Path) -> Result<Fingerprint, String> {
    let Decoded {
        width,
        height,
        pixels,
    } = decode(path, false)?;
    let prefix = integral(&pixels);
    let mut quick = [Quick::default(); COUNT];
    let detail = std::array::from_fn(|i| {
        let (q, d) = describe(&prefix, width, height, MARGINS[i]);
        quick[i] = q;
        d
    });
    Ok(Fingerprint(Arc::new(Features {
        width,
        height,
        quick,
        detail,
    })))
}

#[inline]
fn views(crop: bool) -> impl Iterator<Item = (usize, usize)> {
    let n = if crop { COUNT * 2 - 1 } else { 1 };
    (0..n).map(|i| {
        if i & 1 == 0 {
            (0, i / 2)
        } else {
            (i / 2 + 1, 0)
        }
    })
}

#[inline]
fn hamming(a: [u64; 2], b: [u64; 2]) -> u32 {
    (a[0] ^ b[0]).count_ones() + (a[1] ^ b[1]).count_ones()
}

#[inline]
fn proportion_loss(delta: f32) -> f32 {
    ((delta - 0.012).max(0.) * 92.).min(36.)
}

#[inline]
fn color_loss(distance: u32) -> f32 {
    (100. * distance as f32 / (16. * 192.)).min(100.)
}

struct Bounds {
    shape: f32,
    color: f32,
    penalty: f32,
    cap: f32,
}

impl Bounds {
    #[inline]
    fn new(a: &Quick, b: &Quick, crop: bool) -> Self {
        let tone = hamming(a.tone, b.tone);
        let edges = hamming(a.horizontal, b.horizontal) + hamming(a.vertical, b.vertical);
        let shape = 27. * (tone as f32 / 78.).min(1.) + 25. * (edges as f32 / 150.).min(1.);
        // The distance between channel sums is a lower bound on the sum of
        // per-tile distances. Both passes use the same monotone loss function.
        let diff = |i: usize| u32::from(a.color_sum[i].abs_diff(b.color_sum[i]));
        let color = color_loss(diff(0) + diff(1) + diff(2) + 2 * diff(3));
        let penalty =
            proportion_loss((a.log_ratio - b.log_ratio).abs()) + if crop { 0.6 } else { 0. };
        Self {
            shape,
            color,
            penalty,
            cap: a.cap.min(b.cap),
        }
    }

    #[inline]
    fn score(&self, shape: f32, color: f32) -> f32 {
        let weighted = 100. - 0.72 * shape - 0.28 * color;
        let agreement = weighted
            .min(100. - 0.89 * shape)
            .min(100. - 0.78 * (color - 36.).max(0.));
        (agreement - self.penalty).clamp(0., self.cap)
    }

    #[inline]
    fn upper(&self) -> f32 {
        self.score(self.shape, self.color)
    }
}

/// Cheap necessary condition: no decoding, allocation or high-resolution
/// descriptor comparison. The detailed pass only adds nonnegative losses.
pub fn candidate(a: &Fingerprint, b: &Fingerprint, minimum: f32, allow_crop: bool) -> bool {
    if minimum <= 0. {
        return true;
    }
    let (a, b) = (&a.0, &b.0);
    // The largest one-axis crop retains 112/128 of the original dimension.
    let slack = if allow_crop { 0.135 } else { 0. };
    let ratio = (a.quick[0].log_ratio - b.quick[0].log_ratio).abs();
    if 100. - proportion_loss(ratio - slack) + 0.0001 < minimum {
        return false;
    }
    views(allow_crop).any(|(i, j)| {
        let (left, right) = (&a.quick[i], &b.quick[j]);
        left.cap >= minimum
            && right.cap >= minimum
            && Bounds::new(left, right, i != j).upper() + 0.0001 >= minimum
    })
}

struct Match {
    score: f32,
    shape: f32,
    color: f32,
    i: usize,
    j: usize,
    cap: f32,
}

fn evaluate(a: &Detail, b: &Detail, bound: &Bounds, i: usize, j: usize) -> Match {
    // Symmetric contrast-normalized differences on the image and its gradients.
    let (pixel_error, edge_error) = squared_errors(&a.luma, &b.luma);
    let centered = (pixel_error as f32 - 256. * (a.mean - b.mean).powi(2)).max(0.);
    let pixel_loss = (centered / (a.variance_sum + b.variance_sum + 256. * 36.)).min(1.);
    let edge_loss =
        (edge_error as f32 / (a.gradient_energy + b.gradient_energy + 480. * 25.)).min(1.);
    let shape = bound.shape + 30. * pixel_loss + 18. * edge_loss;
    let mut distance = 0_u32;
    for (x, y) in a.tiles.iter().zip(&b.tiles) {
        for c in 0..4 {
            distance += u32::from(x[c].abs_diff(y[c])) * if c == 3 { 2 } else { 1 };
        }
    }
    let color = bound.color + 0.68 * (color_loss(distance) - bound.color).max(0.);
    Match {
        score: bound.score(shape, color),
        shape: (100. - shape).max(0.),
        color: (100. - color).max(0.),
        i,
        j,
        cap: bound.cap,
    }
}

pub fn compare(a: &Fingerprint, b: &Fingerprint, allow_crop: bool) -> Score {
    let (a, b) = (&a.0, &b.0);
    let full = Bounds::new(&a.quick[0], &b.quick[0], false);
    let mut best = evaluate(&a.detail[0], &b.detail[0], &full, 0, 0);
    for (i, j) in views(allow_crop).skip(1) {
        let bound = Bounds::new(&a.quick[i], &b.quick[j], true);
        if bound.upper() <= best.score {
            continue;
        }
        let m = evaluate(&a.detail[i], &b.detail[j], &bound, i, j);
        if m.score > best.score {
            best = m;
        }
    }
    let crop = if best.i == 0 && best.j == 0 {
        "完整畫面，未裁切".to_owned()
    } else {
        let which = if best.i > 0 { "第一張" } else { "第二張" };
        let (x, y) = MARGINS[best.i.max(best.j)];
        let retained = |margin: usize| 100. * (1. - 2. * margin as f32 / EDGE as f32);
        format!(
            "{which}中心裁切，保留寬 {:.1}%、高 {:.1}%",
            retained(x),
            retained(y)
        )
    };
    let note = if best.cap < 100. {
        format!(" · 可辨識細節較少，最高計 {:.0}%", best.cap)
    } else {
        String::new()
    };
    Score {
        percent: best.score,
        reason: format!(
            "{}×{} 與 {}×{} 像素 · 感知結構 {:.1}% · 顏色與透明度 {:.1}% · {crop}{note}",
            a.width, a.height, b.width, b.height, best.shape, best.color,
        ),
    }
}

#[cfg(not(target_arch = "x86_64"))]
fn squared_errors(a: &[u8; 256], b: &[u8; 256]) -> (i32, i32) {
    let mut pixel_error = 0_i32;
    let mut edge_error = 0_i32;
    let mut above = [0_i32; 16];
    for y in 0..16 {
        let mut previous = 0;
        for (x, up) in above.iter_mut().enumerate() {
            let n = y * 16 + x;
            let d = i32::from(a[n]) - i32::from(b[n]);
            pixel_error += d * d;
            if x != 0 {
                edge_error += (d - previous).pow(2);
            }
            if y != 0 {
                edge_error += (d - *up).pow(2);
            }
            *up = d;
            previous = d;
        }
    }
    (pixel_error, edge_error)
}

// The persistent record contains descriptors only. Never serialize an Arc,
// Rust padding, a decoded image or a platform-sized integer.
pub fn pack(sig: &Fingerprint) -> Vec<u8> {
    let f = &sig.0;
    let mut data = Vec::with_capacity(16 + COUNT * 396);
    data.extend_from_slice(b"AFP1");
    data.extend_from_slice(&f.width.to_le_bytes());
    data.extend_from_slice(&f.height.to_le_bytes());
    for (q, d) in f.quick.iter().zip(&f.detail) {
        for pair in [q.tone, q.horizontal, q.vertical] {
            for x in pair {
                data.extend_from_slice(&x.to_le_bytes());
            }
        }
        for x in q.color_sum {
            data.extend_from_slice(&x.to_le_bytes());
        }
        for x in [
            q.log_ratio,
            q.cap,
            d.mean,
            d.variance_sum,
            d.gradient_energy,
        ] {
            data.extend_from_slice(&x.to_le_bytes());
        }
        data.extend_from_slice(&d.luma);
        for tile in d.tiles {
            data.extend_from_slice(&tile);
        }
    }
    let checksum = crc32fast::hash(&data);
    data.extend_from_slice(&checksum.to_le_bytes());
    data
}

pub fn unpack(bytes: &[u8]) -> Option<Fingerprint> {
    if bytes.len() != 16 + COUNT * 396 || !bytes.starts_with(b"AFP1") {
        return None;
    }
    let (data, tail) = bytes.split_at(bytes.len() - 4);
    if crc32fast::hash(data) != u32::from_le_bytes(tail.try_into().ok()?) {
        return None;
    }
    let mut src = &data[4..];
    fn read<const N: usize>(src: &mut &[u8]) -> Option<[u8; N]> {
        let (v, rest) = src.split_at_checked(N)?;
        *src = rest;
        v.try_into().ok()
    }
    let width = u32::from_le_bytes(read(&mut src)?);
    let height = u32::from_le_bytes(read(&mut src)?);
    Layout::new(width, height, Orientation::NoTransforms, false).ok()?;
    let mut quick = [Quick::default(); COUNT];
    let mut detail = Vec::with_capacity(COUNT);
    for q in &mut quick {
        for pair in [&mut q.tone, &mut q.horizontal, &mut q.vertical] {
            for x in pair {
                *x = u64::from_le_bytes(read(&mut src)?);
            }
        }
        for x in &mut q.color_sum {
            *x = u16::from_le_bytes(read(&mut src)?);
            if *x > 4080 {
                return None;
            }
        }
        q.log_ratio = f32::from_le_bytes(read(&mut src)?);
        q.cap = f32::from_le_bytes(read(&mut src)?);
        let mean = f32::from_le_bytes(read(&mut src)?);
        let variance_sum = f32::from_le_bytes(read(&mut src)?);
        let gradient_energy = f32::from_le_bytes(read(&mut src)?);
        if !(-12.0..=12.0).contains(&q.log_ratio)
            || !(0.0..=100.0).contains(&q.cap)
            || !(0.0..=255.0).contains(&mean)
            || !(0.0..=17_000_000.0).contains(&variance_sum)
            || !(0.0..=32_000_000.0).contains(&gradient_energy)
        {
            return None;
        }
        let luma = read(&mut src)?;
        let mut tiles = [[0u8; 4]; 16];
        for tile in &mut tiles {
            *tile = read(&mut src)?;
        }
        detail.push(Detail {
            luma,
            tiles,
            mean,
            variance_sum,
            gradient_energy,
        });
    }
    Some(Fingerprint(Arc::new(Features {
        width,
        height,
        quick,
        detail: detail.try_into().ok()?,
    })))
}

// Multi-table LSH over spatially scattered ternary luminance comparisons.
// A crop is matched against a full frame, never another isolated crop.
#[derive(Default)]
struct PhotoPostings {
    whole: Vec<usize>,
    crop: Vec<usize>,
}

pub struct SearchIndex {
    mode: u32,
    use_crop: bool,
    buckets: std::collections::HashMap<u64, PhotoPostings>,
    exhaustive: Vec<usize>,
}

fn photo_keys(q: &Quick, fast: bool) -> impl Iterator<Item = u64> + '_ {
    // Two staggered colour grids avoid a giant neutral bucket for weak images.
    let weak = (q.tone[0] | q.tone[1]).count_ones() < 5;
    let tables = if weak {
        2
    } else if fast {
        4
    } else {
        8
    };
    (0usize..tables).map(move |table| {
        if weak {
            let mut key = (16 + table as u64) << 32;
            for (c, &value) in q.color_sum.iter().enumerate() {
                key |= ((u64::from(value) + table as u64 * 256) / 512) << (c * 4);
            }
            return key;
        }
        let mut key = (table as u64) << 32;
        let stride = [19, 29, 43, 35, 21, 51, 13, 37][table];
        for n in 0..if fast { 15 } else { 11 } {
            let i = (table * 11 + stride * n) & 63;
            let x = ((q.tone[0] >> i) & 1) | (((q.tone[1] >> i) & 1) << 1);
            key |= x << (2 * n);
        }
        key
    })
}

impl SearchIndex {
    pub fn new(mode: u32) -> Self {
        Self {
            mode,
            use_crop: true,
            buckets: Default::default(),
            exhaustive: Vec::new(),
        }
    }

    pub fn set_crop(&mut self, enabled: bool) {
        self.use_crop = enabled;
    }

    pub fn insert(&mut self, id: usize, sig: &Fingerprint) {
        if self.mode == 0 {
            self.exhaustive.push(id);
            return;
        }
        for (i, q) in sig.0.quick.iter().enumerate() {
            if i != 0 && !self.use_crop {
                break;
            }
            for key in photo_keys(q, self.mode == 2) {
                let lists = self.buckets.entry(key).or_default();
                let dest = if i == 0 {
                    &mut lists.whole
                } else {
                    &mut lists.crop
                };
                if dest.last() != Some(&id) {
                    dest.push(id);
                }
            }
        }
    }

    pub fn candidates(
        &self,
        sig: &Fingerprint,
        control: &crate::space::Control,
    ) -> Result<Vec<usize>, String> {
        control.check()?;
        if self.mode == 0 {
            return Ok(self.exhaustive.clone());
        }
        let mut ids = Vec::new();
        for (i, q) in sig.0.quick.iter().enumerate() {
            if i != 0 && !self.use_crop {
                break;
            }
            for key in photo_keys(q, self.mode == 2) {
                let Some(lists) = self.buckets.get(&key) else {
                    continue;
                };
                ids.extend_from_slice(&lists.whole);
                if i == 0 {
                    ids.extend_from_slice(&lists.crop);
                }
            }
            control.check()?;
        }
        ids.sort_unstable();
        ids.dedup();
        Ok(ids)
    }
}

// x86-64 guarantees SSE2. The two sums are identical to the scalar integer
// metric: adjacent differences are joined across both halves of each row.
#[cfg(target_arch = "x86_64")]
#[inline]
fn squared_errors(a: &[u8; 256], b: &[u8; 256]) -> (i32, i32) {
    use std::arch::x86_64::*;
    // SAFETY: each unaligned load reads one complete 16-byte row. Pixel and
    // gradient deltas fit in i16; the entire sum is below i32::MAX.
    unsafe {
        let zero = _mm_setzero_si128();
        let mut pixels = zero;
        let mut edges = zero;
        let mut above = [zero; 2];
        for y in 0..16 {
            let x = _mm_loadu_si128(a.as_ptr().add(y * 16).cast());
            let z = _mm_loadu_si128(b.as_ptr().add(y * 16).cast());
            let lo = _mm_sub_epi16(_mm_unpacklo_epi8(x, zero), _mm_unpacklo_epi8(z, zero));
            let hi = _mm_sub_epi16(_mm_unpackhi_epi8(x, zero), _mm_unpackhi_epi8(z, zero));
            let left0 = _mm_or_si128(
                _mm_slli_si128::<2>(lo),
                _mm_srli_si128::<14>(_mm_slli_si128::<14>(lo)),
            );
            let left1 = _mm_or_si128(_mm_slli_si128::<2>(hi), _mm_srli_si128::<14>(lo));
            for (i, (val, left)) in [(lo, left0), (hi, left1)].into_iter().enumerate() {
                pixels = _mm_add_epi32(pixels, _mm_madd_epi16(val, val));
                let dx = _mm_sub_epi16(val, left);
                edges = _mm_add_epi32(edges, _mm_madd_epi16(dx, dx));
                if y != 0 {
                    let dy = _mm_sub_epi16(val, above[i]);
                    edges = _mm_add_epi32(edges, _mm_madd_epi16(dy, dy));
                }
                above[i] = val;
            }
        }
        let px: [i32; 4] = std::mem::transmute(pixels);
        let ed: [i32; 4] = std::mem::transmute(edges);
        (px.into_iter().sum(), ed.into_iter().sum())
    }
}
