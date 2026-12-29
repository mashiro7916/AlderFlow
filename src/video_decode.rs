//! Synchronous Media Foundation decoding for the analysis and preview workers.
//! All Media Foundation objects stay on the calling worker and die before MFShutdown.
mod gpu;
pub mod search_media;
use crate::space::Control;
use std::{
    fs,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    path::{Component, Path, Prefix},
    ptr,
};
use windows::{
    Win32::{
        Media::MediaFoundation::*,
        Storage::FileSystem::{
            FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
            FILE_ATTRIBUTE_RECALL_ON_OPEN, GetDriveTypeW,
        },
        System::Com::{
            COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize,
            StructuredStorage::{PROPVARIANT, PropVariantToInt64, PropVariantToUInt64},
        },
    },
    core::{GUID, Interface, PCWSTR},
};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const TICKS: i64 = 10_000_000;
const MAX_SAMPLES: usize = 24_000;
const MAX_DECODED: usize = 5_000_000;
const MAX_PREVIEW_DECODED: usize = 20_000;

#[cfg(test)]
pub(crate) static DECODED_FRAMES: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// A half-open range on the original, zero-based sample grid.
#[derive(Clone, Copy)]
pub(crate) struct Window {
    pub first: usize,
    pub end: usize,
    pub duration: f64,
}

pub struct Samples {
    pub duration: f64,
    pub times: Vec<f64>,
    pub frames: Vec<Vec<u8>>,
}

fn mf<T>(value: windows::core::Result<T>, action: &str) -> Result<T, String> {
    value.map_err(|e| format!("{}失敗（{}）", action, e))
}

struct Runtime;

impl Runtime {
    fn start() -> Result<Self, String> {
        unsafe {
            mf(
                CoInitializeEx(None, COINIT_MULTITHREADED).ok(),
                "初始化影片解碼執行緒",
            )?;
            if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) {
                CoUninitialize();
                return Err(format!("無法啟動 Windows Media Foundation（{}）", e));
            }
        }
        Ok(Self)
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}

// Reject URLs, device paths, UNC shares and mapped network drives before opening.
// Walk parents in order, so a junction or symbolic link cannot silently redirect
// the remainder of an ordinary local path to a network location.
fn local_drive(path: &Path) -> Result<(), String> {
    let mut parts = path.components();
    let letter = match parts.next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(ch) | Prefix::VerbatimDisk(ch) => ch,
            _ => return Err("僅支援本機磁碟上的影片".into()),
        },
        _ => return Err("影片必須使用本機磁碟的完整路徑".into()),
    };
    if !matches!(parts.next(), Some(Component::RootDir))
        || parts.any(|part| match part {
            Component::Normal(s) => s.encode_wide().any(|c| c == 0 || c == b':' as u16),
            _ => true,
        })
    {
        return Err("影片路徑無效或含有替代資料串流".into());
    }
    let root = [letter as u16, b':' as u16, 0x005c_u16, 0];
    if !matches!(
        unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) },
        2 | 3 | 5 | 6
    ) {
        return Err("無法從網路磁碟或未知磁碟讀取影片".into());
    }
    Ok(())
}

fn local_file(path: &Path) -> Result<Vec<u16>, String> {
    local_drive(path)?;
    let recall = FILE_ATTRIBUTE_OFFLINE.0
        | FILE_ATTRIBUTE_RECALL_ON_OPEN.0
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0;
    let ancestors: Vec<_> = path.ancestors().collect();
    for part in ancestors.into_iter().rev() {
        let meta = fs::symlink_metadata(part).map_err(|e| format!("無法存取本機影片（{}）", e))?;
        if meta.file_type().is_symlink() || meta.file_attributes() & recall != 0 {
            return Err("不讀取連結或需要下載的雲端影片".into());
        }
        if part == path && !meta.is_file() {
            return Err("指定的影片並非一般檔案".into());
        }
    }
    let resolved = fs::canonicalize(path).map_err(|e| format!("無法解析影片位置（{}）", e))?;
    local_drive(&resolved)?;
    let ext = resolved
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(
        ext.as_str(),
        "m3u" | "m3u8" | "mpd" | "asx" | "wax" | "wvx" | "wpl" | "pls" | "url" | "ism" | "ismc"
    ) {
        return Err("不支援播放清單或串流網址".into());
    }
    Ok(resolved.as_os_str().encode_wide().chain(Some(0)).collect())
}

#[derive(Clone, Copy)]
struct Format {
    width: usize,
    height: usize,
    left: usize,
    top: usize,
    visible_w: usize,
    visible_h: usize,
    aspect: f64,
    rotation: u32,
    stride: i32,
    nv12: bool,
    full_range: bool,
    matrix: u32,
    frame_ticks: i64,
}

fn dimensions(size: u64) -> Result<(usize, usize), String> {
    let w = (size >> 32) as usize;
    let h = size as u32 as usize;
    if w == 0 || h == 0 || w > 16_384 || h > 16_384 || w * h > 40_000_000 {
        return Err(format!(
            "影片解析度 {} × {} 無效或超過 4,000 萬像素安全上限",
            w, h
        ));
    }
    Ok((w, h))
}

fn ratio(value: u64) -> Option<f64> {
    let a = (value >> 32) as u32;
    let b = value as u32;
    (a != 0 && b != 0).then(|| a as f64 / b as f64)
}

impl Format {
    fn coefficients(self) -> (i32, i32, i32, i32) {
        match (self.matrix, self.full_range) {
            (1, false) => (459, 55, 136, 541),
            (1, true) => (403, 48, 120, 475),
            (4 | 5, false) => (430, 48, 167, 548),
            (4 | 5, true) => (377, 42, 146, 482),
            (_, true) => (359, 88, 183, 454),
            _ => (409, 100, 208, 516),
        }
    }

    fn current(reader: &IMFSourceReader, rotation: u32) -> Result<Self, String> {
        unsafe {
            let mt = mf(reader.GetCurrentMediaType(VIDEO), "取得影片輸出格式")?;
            let subtype = mf(mt.GetGUID(&MF_MT_SUBTYPE), "取得影片像素格式")?;
            let nv12 = subtype == MFVideoFormat_NV12;
            if !nv12 && subtype != MFVideoFormat_RGB32 {
                return Err("Windows 未能輸出 NV12 或 RGB32 影片畫面".into());
            }
            let (width, height) = dimensions(mf(mt.GetUINT64(&MF_MT_FRAME_SIZE), "讀取影片尺寸")?)?;
            if nv12 && (width % 2 != 0 || height % 2 != 0) {
                return Err("NV12 畫面尺寸必須為偶數".into());
            }
            let stride = mt
                .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                .map(|v| v as i32)
                .unwrap_or_else(|_| {
                    if nv12 {
                        width as i32
                    } else {
                        MFGetStrideForBitmapInfoHeader(subtype.data1, width as u32)
                            .unwrap_or(-((width * 4) as i32))
                    }
                });
            let mut area = (0, 0, width, height);
            for key in [&MF_MT_MINIMUM_DISPLAY_APERTURE, &MF_MT_GEOMETRIC_APERTURE] {
                // MFVideoArea contains two 16.16 offsets and a signed SIZE.
                let mut blob = [0u8; 16];
                if mt.GetBlob(key, &mut blob, None).is_ok() {
                    let x = u16::from_le_bytes([blob[2], blob[3]]) as usize;
                    let y = u16::from_le_bytes([blob[6], blob[7]]) as usize;
                    let w = u32::from_le_bytes([blob[8], blob[9], blob[10], blob[11]]) as usize;
                    let h = u32::from_le_bytes([blob[12], blob[13], blob[14], blob[15]]) as usize;
                    if w > 0
                        && h > 0
                        && w <= width
                        && h <= height
                        && x <= width - w
                        && y <= height - h
                    {
                        area = (x, y, w, h);
                        break;
                    }
                }
            }
            let fps = mt
                .GetUINT64(&MF_MT_FRAME_RATE)
                .ok()
                .and_then(ratio)
                .filter(|r| *r > 0.0 && *r <= 1000.0)
                .unwrap_or(30.0);
            let aspect = mt
                .GetUINT64(&MF_MT_PIXEL_ASPECT_RATIO)
                .ok()
                .and_then(ratio)
                .filter(|r| (0.01..=100.0).contains(r))
                .unwrap_or(1.0);
            let matrix = mt.GetUINT32(&MF_MT_YUV_MATRIX).unwrap_or(0);
            Ok(Self {
                width,
                height,
                left: area.0,
                top: area.1,
                visible_w: area.2,
                visible_h: area.3,
                aspect,
                rotation,
                stride,
                nv12,
                full_range: mt.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE).unwrap_or(0) == 1,
                matrix: if matrix == 0 {
                    if height >= 720 { 1 } else { 2 }
                } else {
                    matrix
                },
                frame_ticks: (TICKS as f64 / fps).round().max(1.0) as i64,
            })
        }
    }

    fn output_size(self, preview: bool) -> (usize, usize) {
        if !preview {
            return (32, 32);
        }
        let mut w = self.visible_w as f64 * self.aspect;
        let mut h = self.visible_h as f64;
        if matches!(self.rotation, 90 | 270) {
            std::mem::swap(&mut w, &mut h);
        }
        let scale = (600.0 / w).min(400.0 / h).min(1.0);
        (
            (w * scale).round().max(1.0) as usize,
            (h * scale).round().max(1.0) as usize,
        )
    }
}

struct Frame {
    sample: IMFSample,
    time: i64,
    duration: i64,
    format: Format,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Engine {
    Cpu,
    Primary,
    Secondary,
    System,
    Assist,
}

// All workers take their next movie from the same queue. A busy or slower
// engine naturally receives fewer jobs. Never opt into hardware in CPU mode.
pub(crate) fn engines(hardware: bool, workers: usize, files: usize) -> Vec<Engine> {
    if !hardware {
        return vec![Engine::Cpu; workers.div_ceil(3).clamp(1, 4).min(files)];
    }
    let count = workers.div_ceil(2).clamp(1, 4).min(files);
    let mut engines = vec![Engine::Primary; count];
    if count >= 3 && gpu::Gpu::has_secondary() {
        engines[count - 1] = Engine::Secondary;
    }
    if count == 4 && workers >= 10 {
        engines[2] = Engine::Assist;
    }
    engines
}

// Windows SDK mfidl.h / mfuuid.lib. The Rust bindings omit this data symbol.
const MF_SCRUBBING_SERVICE: GUID = GUID::from_u128(0xdd0ac3d8_40e3_4128_ac48_c0add067b714);

// The MP4 source can expose its sync-sample table. Skip an interval only
// when a real keyframe before the requested timestamp saves enough frames.
// The returned time is a hint, never a replacement for the displayed frame.
struct Keyframes {
    info: IMFSeekInfo,
    next: i64,
}

impl Keyframes {
    fn open(reader: &IMFSourceReader) -> Option<Self> {
        let mut raw = ptr::null_mut();
        unsafe {
            reader
                .GetServiceForStream(
                    MF_SOURCE_READER_MEDIASOURCE.0 as u32,
                    &MF_SCRUBBING_SERVICE,
                    &IMFSeekInfo::IID,
                    &mut raw,
                )
                .ok()?;
            if raw.is_null() {
                return None;
            }
            Some(Self {
                info: IMFSeekInfo::from_raw(raw),
                next: 0,
            })
        }
    }

    fn would_skip(&mut self, current: i64, target: i64, minimum: i64) -> Option<bool> {
        if self.next > target {
            return Some(false);
        }
        let (mut before, mut after) = (PROPVARIANT::default(), PROPVARIANT::default());
        unsafe {
            self.info
                .GetNearestKeyFrames(
                    &GUID::from_u128(0),
                    &PROPVARIANT::from(target),
                    &mut before,
                    &mut after,
                )
                .ok()?;
            let left = PropVariantToInt64(&before).ok()?;
            let right = PropVariantToInt64(&after).unwrap_or(0);
            self.next = right;
            let key = if right == target { right } else { left };
            Some(key <= target && key.saturating_sub(current) >= minimum)
        }
    }
}

struct Decoder {
    reader: IMFSourceReader,
    format: Format,
    duration: Option<i64>,
    ended: bool,
    decoded: usize,
    gpu: Option<gpu::Gpu>,
    _runtime: Runtime,
}

impl Decoder {
    fn open(path: &Path) -> Result<Self, String> {
        Self::open_path(path, Engine::Cpu)
    }

    fn open_path(path: &Path, engine: Engine) -> Result<Self, String> {
        let hardware = !matches!(engine, Engine::Cpu | Engine::Assist);
        let name = local_file(path)?;
        let runtime = Runtime::start()?;
        unsafe {
            // Use a read-only local byte stream. No URL is given to a source resolver.
            let stream = mf(
                MFCreateFile(
                    MF_ACCESSMODE_READ,
                    MF_OPENMODE_FAIL_IF_NOT_EXIST,
                    MF_FILEFLAGS_NONE,
                    PCWSTR(name.as_ptr()),
                ),
                "開啟影片檔案",
            )?;
            let mut attrs = None;
            mf(MFCreateAttributes(&mut attrs, 2), "建立影片解碼設定")?;
            let attrs = attrs.ok_or("無法建立影片解碼設定")?;
            let gpu = if hardware {
                Some(match engine {
                    Engine::Secondary => gpu::Gpu::attach_secondary(&attrs)?,
                    Engine::System => gpu::Gpu::attach_default(&attrs)?,
                    _ => gpu::Gpu::attach(&attrs)?,
                })
            } else {
                mf(
                    attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1),
                    "啟用色彩轉換",
                )?;
                mf(
                    attrs.SetUINT32(&MF_SOURCE_READER_DISABLE_DXVA, 1),
                    "設定 CPU 影片解碼",
                )?;
                None
            };
            let reader = mf(
                MFCreateSourceReaderFromByteStream(&stream, &attrs),
                "辨識本機影片格式",
            )?;
            mf(
                reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false),
                "停用其他媒體串流",
            )?;
            mf(reader.SetStreamSelection(VIDEO, true), "選取影片串流")?;
            let native = mf(reader.GetNativeMediaType(VIDEO, 0), "讀取影片格式")?;
            if let Ok(size) = native.GetUINT64(&MF_MT_FRAME_SIZE) {
                dimensions(size)?;
            }
            let rotation = native.GetUINT32(&MF_MT_VIDEO_ROTATION).unwrap_or(0);
            let duration = reader
                .GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
                .and_then(|v| PropVariantToUInt64(&v))
                .ok()
                .and_then(|n| i64::try_from(n).ok())
                .filter(|n| *n > 0);
            // Leave ordinary YUV videos in NV12. Convert only pixels actually used
            // by the thumbnail. The MF RGB32 converter covers other decoder outputs.
            let mut format = Err("Windows 找不到相容的影片解碼器".to_string());
            for subtype in [&MFVideoFormat_NV12, &MFVideoFormat_RGB32] {
                if hardware && *subtype != MFVideoFormat_NV12 {
                    break;
                }
                let request = mf(MFCreateMediaType(), "建立影片輸出格式")?;
                mf(
                    request.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video),
                    "設定影片輸出",
                )?;
                mf(request.SetGUID(&MF_MT_SUBTYPE, subtype), "設定影片像素格式")?;
                format = mf(
                    reader.SetCurrentMediaType(VIDEO, None, &request),
                    "選取 Windows 影片解碼器",
                )
                .and_then(|_| Format::current(&reader, rotation));
                if format.is_ok() {
                    break;
                }
            }
            Ok(Self {
                reader,
                format: format?,
                duration,
                ended: false,
                decoded: 0,
                gpu,
                _runtime: runtime,
            })
        }
    }

    fn seek_before(&mut self, absolute: i64, control: &Control) -> Result<Frame, String> {
        control.check()?;
        if absolute <= 0
            || unsafe {
                self.reader
                    .SetCurrentPosition(&GUID::from_u128(0), &PROPVARIANT::from(absolute))
            }
            .is_err()
        {
            return Err(SEEK_RETRY.into());
        }
        self.ended = false;
        // Never substitute a keyframe for the requested sample. The caller
        // continues decoding from this frame until it brackets the exact time.
        self.read(Some(control))
            .map_err(|_| SEEK_RETRY.to_owned())?
            .filter(|f| f.time <= absolute)
            .ok_or_else(|| SEEK_RETRY.to_owned())
    }

    fn read(&mut self, control: Option<&Control>) -> Result<Option<Frame>, String> {
        for _ in 0..4096 {
            if let Some(c) = control {
                c.check()?;
            }
            if self.ended {
                return Ok(None);
            }
            let mut flags = 0u32;
            let mut time = 0i64;
            let mut sample: Option<IMFSample> = None;
            unsafe {
                mf(
                    self.reader.ReadSample(
                        VIDEO,
                        0,
                        None,
                        Some(&mut flags),
                        Some(&mut time),
                        Some(&mut sample),
                    ),
                    "解碼影片",
                )?;
                if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
                    return Err("Windows 影片解碼器回報串流錯誤".into());
                }
                self.ended = flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0;
                if flags
                    & (MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32
                        | MF_SOURCE_READERF_NATIVEMEDIATYPECHANGED.0 as u32)
                    != 0
                {
                    self.format = Format::current(&self.reader, self.format.rotation)?;
                }
                if let Some(sample) = sample {
                    self.decoded += 1;
                    #[cfg(test)]
                    DECODED_FRAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let bound = if control.is_some() {
                        MAX_DECODED
                    } else {
                        MAX_PREVIEW_DECODED
                    };
                    if self.decoded > bound {
                        return Err(format!("解碼超過 {} 幀安全上限", bound));
                    }
                    let duration = sample
                        .GetSampleDuration()
                        .ok()
                        .filter(|d| *d > 0)
                        .unwrap_or(self.format.frame_ticks);
                    return Ok(Some(Frame {
                        sample,
                        time,
                        duration,
                        format: self.format,
                    }));
                }
            }
        }
        Err("影片串流持續未輸出可用畫面".into())
    }
}

enum Lock<'a> {
    Linear(&'a IMFMediaBuffer),
    Surface(IMF2DBuffer2),
}

impl Drop for Lock<'_> {
    fn drop(&mut self) {
        unsafe {
            match self {
                Self::Linear(b) => {
                    let _ = b.Unlock();
                }
                Self::Surface(b) => {
                    let _ = b.Unlock2D();
                }
            }
        }
    }
}

struct Pixels<'a> {
    _lock: Lock<'a>,
    base: *const u8,
    first: usize,
    pitch: usize,
    flipped: bool,
    format: Format,
}

impl<'a> Pixels<'a> {
    fn lock(buffer: &'a IMFMediaBuffer, f: Format) -> Result<Self, String> {
        let mut base = ptr::null_mut();
        let mut len = 0u32;
        let mut signed = f.stride;
        let mut first = 0usize;
        let lock;
        let mut surface = None;
        if !f.nv12 {
            if let Ok(two) = buffer.cast::<IMF2DBuffer2>() {
                let mut row = ptr::null_mut();
                if unsafe {
                    two.Lock2DSize(
                        MF2DBuffer_LockFlags_Read,
                        &mut row,
                        &mut signed,
                        &mut base,
                        &mut len,
                    )
                }
                .is_ok()
                {
                    surface = Some((Lock::Surface(two), row));
                }
            }
        }
        let packed = f.width * if f.nv12 { 1 } else { 4 };
        if let Some((guard, row)) = surface {
            lock = guard;
            first = (row as usize)
                .checked_sub(base as usize)
                .ok_or("影片首列位置無效")?;
        } else {
            // IMFMediaBuffer::Lock on a 2D buffer supplies a contiguous copy.
            // NV12's second plane starts immediately after the stored Y rows.
            mf(
                unsafe { buffer.Lock(&mut base, None, Some(&mut len)) },
                "鎖定影片畫面",
            )?;
            lock = Lock::Linear(buffer);
            signed = f.stride;
            let rows = if f.nv12 {
                f.height + f.height / 2
            } else {
                f.height
            };
            if len as usize == packed * rows {
                signed = if signed < 0 {
                    -(packed as i32)
                } else {
                    packed as i32
                };
            }
            if signed < 0 {
                first = (signed.unsigned_abs() as usize)
                    .checked_mul(f.height - 1)
                    .ok_or("影片列偏移超出範圍")?;
            }
        }
        let pitch = signed.unsigned_abs() as usize;
        if base.is_null() || pitch < packed || (f.nv12 && signed < 0) {
            return Err("影片畫面的記憶體排列無效".into());
        }
        let rows = if f.nv12 {
            f.height + f.height / 2
        } else {
            f.height
        };
        let span = pitch.checked_mul(rows - 1).ok_or("影片緩衝區過大")?;
        let last = if signed < 0 {
            first.checked_sub(span).ok_or("影片倒序列超出範圍")?;
            first
        } else {
            first.checked_add(span).ok_or("影片列超出範圍")?
        };
        if last
            .checked_add(packed)
            .filter(|n| *n <= len as usize && *n <= isize::MAX as usize)
            .is_none()
        {
            return Err("影片緩衝區不足，畫面可能已損毀".into());
        }
        Ok(Self {
            _lock: lock,
            base,
            first,
            pitch,
            flipped: signed < 0,
            format: f,
        })
    }

    fn rgb(&self, sx: usize, sy: usize) -> [u8; 3] {
        let f = self.format;
        let (x, y) = match f.rotation {
            90 => (sy, f.visible_h - 1 - sx),
            180 => (f.visible_w - 1 - sx, f.visible_h - 1 - sy),
            270 => (f.visible_w - 1 - sy, sx),
            _ => (sx, sy),
        };
        let (x, y) = (x + f.left, y + f.top);
        let line = if self.flipped {
            self.first - y * self.pitch
        } else {
            self.first + y * self.pitch
        };
        // The aperture is contained in the decoded frame. Lock validated the
        // first and last rows of all planes and remains alive during these reads.
        unsafe {
            if !f.nv12 {
                let p = self.base.add(line + x * 4);
                return [*p.add(2), *p.add(1), *p];
            }
            let luma = *self.base.add(line + x) as i32;
            let uv = self.base.add((f.height + y / 2) * self.pitch + (x / 2) * 2);
            let u = *uv as i32 - 128;
            let v = *uv.add(1) as i32 - 128;
            let y = if f.full_range {
                luma * 256
            } else {
                (luma - 16) * 298
            };
            let (rv, gu, gv, bu) = f.coefficients();
            let byte = |v: i32| ((v + 128) >> 8).clamp(0, 255) as u8;
            [
                byte(y + rv * v),
                byte(y - gu * u - gv * v),
                byte(y + bu * u),
            ]
        }
    }
}

impl Frame {
    fn render(&self, preview: bool) -> Result<Vec<u8>, String> {
        let f = self.format;
        let buffer = unsafe {
            if mf(self.sample.GetBufferCount(), "讀取影片緩衝區數量")? == 1 {
                mf(self.sample.GetBufferByIndex(0), "取得影片畫面")?
            } else {
                mf(self.sample.ConvertToContiguousBuffer(), "合併影片畫面")?
            }
        };
        let pixels = Pixels::lock(&buffer, f)?;
        let (w, h) = f.output_size(preview);
        let (sw, sh) = if matches!(f.rotation, 90 | 270) {
            (f.visible_h, f.visible_w)
        } else {
            (f.visible_w, f.visible_h)
        };
        // Stratified box samples reduce aliasing without expanding full-size
        // video frames into a second RGB allocation.
        let taps = if preview { 2 } else { 6 };
        let nx = (sw / w).clamp(1, taps);
        let ny = (sh / h).clamp(1, taps);
        let count = (nx * ny) as u32;
        let mut data = Vec::with_capacity(w * h * if preview { 4 } else { 3 });
        for y in 0..h {
            for x in 0..w {
                let mut sum = [0u32; 3];
                for j in 0..ny {
                    let sy = ((y * ny + j) * 2 + 1) * sh / (2 * h * ny);
                    for i in 0..nx {
                        let sx = ((x * nx + i) * 2 + 1) * sw / (2 * w * nx);
                        let rgb = pixels.rgb(sx, sy);
                        for c in 0..3 {
                            sum[c] += rgb[c] as u32;
                        }
                    }
                }
                data.extend(sum.map(|n| ((n + count / 2) / count) as u8));
                if preview {
                    data.push(255);
                }
            }
        }
        Ok(data)
    }
}

fn sample_limit() -> String {
    "影片超過單支 24,000 個取樣點的安全上限，請加大取樣間隔".into()
}

const SEEK_RETRY: &str = "影片不支援精準跳轉，改用循序讀取";

/// Report actual DXGI usage and the grid produced by this pass. When decoding
/// sequentially we can collect the fine grid without another decoder pass.
pub(crate) fn sample_for_compare(
    path: &Path,
    step: f64,
    control: &Control,
    engine: Engine,
    window: Option<Window>,
    fine_step: Option<f64>,
) -> Result<(Samples, bool, f64), String> {
    let run = |target| {
        let result = sample_pass(path, step, control, target, true, window, fine_step);
        if window.is_none() && matches!(&result, Err(e) if e == SEEK_RETRY) {
            control.check()?;
            sample_pass(path, step, control, target, false, None, fine_step)
        } else {
            result
        }
    };
    // A software worker may need the GPU for an unsupported format. Keep the
    // first error so a failed GPU fallback never repeats the same CPU pass.
    let mut cpu_error = None;
    let mut attempt = |target| match run(target) {
        Ok((samples, grid)) => Ok(Some((
            samples,
            !matches!(target, Engine::Cpu | Engine::Assist),
            grid,
        ))),
        Err(e) if e == sample_limit() => Err(e),
        Err(e) => {
            control.check()?;
            if target == Engine::Assist {
                cpu_error = Some(e);
            }
            Ok(None)
        }
    };
    if engine != Engine::Cpu {
        if engine == Engine::Assist || engine == Engine::Secondary {
            if let Some(done) = attempt(engine)? {
                return Ok(done);
            }
        }
        if let Some(done) = attempt(Engine::Primary)? {
            return Ok(done);
        }
        if gpu::Gpu::prefers_alternative() && engine != Engine::Secondary {
            if let Some(done) = attempt(Engine::System)? {
                return Ok(done);
            }
        }
    }
    if let Some(e) = cpu_error {
        return Err(e);
    }
    run(Engine::Cpu).map(|(samples, grid)| (samples, false, grid))
}

/// Sample the displayed video frame at 0, step, 2*step, ... on the video timeline.
/// The caller supplies an analysis worker. No COM interface escapes the worker.
fn sample_pass(
    path: &Path,
    step: f64,
    control: &Control,
    engine: Engine,
    jumps: bool,
    window: Option<Window>,
    fine_step: Option<f64>,
) -> Result<(Samples, f64), String> {
    control.check()?;
    if !step.is_finite() || step <= 0.0 || step > 86_400.0 {
        return Err("影片取樣間隔無效".into());
    }
    let mut decoder = Decoder::open_path(path, engine)?;
    let mut seek = jumps && step >= 1. && decoder.duration.is_some_and(|d| d >= 60 * TICKS);
    // Only upgrade a probe when the entire fine grid will fit. Never treat a
    // partial grid as a complete fingerprint or reduce the coarse length limit.
    let fine = fine_step.filter(|&f| {
        decoder
            .duration
            .is_some_and(|d| d <= (f * TICKS as f64).round() as i64 * MAX_SAMPLES as i64)
    });
    let step = if seek { step } else { fine.unwrap_or(step) };
    let interval = (step * TICKS as f64).round() as i64;
    if interval < 1 {
        return Err("影片取樣間隔過短".into());
    }
    let max_ticks = interval.saturating_mul(MAX_SAMPLES as i64);
    if window.is_none() && decoder.duration.is_some_and(|t| t > max_ticks) {
        return Err(sample_limit());
    }
    let mut frame = decoder
        .read(Some(control))?
        .ok_or("影片中沒有可解碼的畫面")?;
    let origin = frame.time;
    let mut result = Samples {
        duration: 0.0,
        times: Vec::new(),
        frames: Vec::new(),
    };
    let mut target = 0i64;
    if let Some(w) = window {
        if w.first >= w.end || w.end - w.first > MAX_SAMPLES {
            return Err(sample_limit());
        }
        target = interval.saturating_mul(w.first as i64);
        if target > 0 {
            frame = decoder.seek_before(origin.saturating_add(target), control)?;
        }
    }
    let mut keyframes = if seek {
        Keyframes::open(&decoder.reader)
    } else {
        None
    };
    let mut clock = std::time::Instant::now();
    let mut baseline = None;
    let mut last_jump = false;
    let mut slow_jumps = 0;
    loop {
        let next = decoder.read(Some(control))?;
        let end = match next.as_ref() {
            Some(n) if n.time < frame.time => return Err("影片畫面時間戳順序異常".into()),
            Some(n) => n.time.saturating_sub(origin),
            None => frame
                .time
                .saturating_sub(origin)
                .saturating_add(frame.duration),
        };
        if window.is_none() && end > max_ticks {
            return Err(sample_limit());
        }
        let sampled = target < end;
        if sampled {
            control.check()?;
            let rgb = match &mut decoder.gpu {
                Some(gpu) => gpu.render(&frame.sample, frame.format)?,
                None => frame.render(false)?,
            };
            while target < end {
                control.check()?;
                if result.frames.len() >= MAX_SAMPLES {
                    return Err(sample_limit());
                }
                result.times.push(target as f64 / TICKS as f64);
                result.frames.push(rgb.clone());
                target = target.saturating_add(interval);
                if let Some(w) = window {
                    if result.frames.len() == w.end - w.first {
                        result.duration = w.duration;
                        return Ok((result, step));
                    }
                }
            }
        }
        if let Some(n) = next {
            frame = n;
            if sampled
                && seek
                && target.saturating_sub(end) >= TICKS / 2
                && decoder
                    .duration
                    .is_some_and(|d| target < d.saturating_sub(TICKS))
            {
                let cost = clock.elapsed();
                clock = std::time::Instant::now();
                if result.frames.len() < 2 {
                    continue;
                }
                if last_jump {
                    if baseline.is_some_and(|base| cost > base) {
                        slow_jumps += 1;
                        if slow_jumps >= 3 {
                            seek = false;
                        }
                    } else {
                        slow_jumps = 0;
                    }
                } else {
                    baseline = Some(cost + cost / 8);
                }
                last_jump = false;
                let absolute = origin.saturating_add(target);
                let hint = keyframes.as_mut().and_then(|k| {
                    k.would_skip(frame.time, absolute, (interval / 2).max(TICKS / 2))
                });
                if hint.is_none() {
                    keyframes = None;
                }
                if seek && hint != Some(false) {
                    let jumped = decoder.seek_before(absolute, control)?;
                    if jumped.time.saturating_sub(frame.time) < TICKS / 2 {
                        // Some sources always seek back to the very same GOP.
                        seek = false;
                    }
                    frame = jumped;
                    last_jump = true;
                }
                if !seek && fine.is_some() && result.frames.len() <= 3 {
                    return Err(SEEK_RETRY.into());
                }
            }
        } else {
            if window.is_some() {
                return Err(SEEK_RETRY.into());
            }
            result.duration = end as f64 / TICKS as f64;
            return Ok((result, step));
        }
    }
}

/// Seek to the requested time, then decode forward from the preceding keyframe.
/// Call from a preview worker. The returned image is top-down, opaque RGBA.
pub fn still(path: &Path, seconds: f64) -> Result<image::RgbaImage, String> {
    if !seconds.is_finite() || seconds < 0.0 || seconds > i64::MAX as f64 / TICKS as f64 {
        return Err("影片預覽時間無效".into());
    }
    let mut decoder = Decoder::open(path)?;
    let first = decoder.read(None)?.ok_or("影片中沒有可預覽的畫面")?;
    let mut offset = (seconds * TICKS as f64).round() as i64;
    if let Some(duration) = decoder.duration {
        offset = offset.min(duration - 1);
    }
    let target = first.time.saturating_add(offset);
    let mut frame = first;
    if offset > 0 {
        if offset > 2 * TICKS && target > 0 {
            let position = PROPVARIANT::from(target);
            let seek = unsafe {
                decoder
                    .reader
                    .SetCurrentPosition(&GUID::from_u128(0), &position)
            };
            if seek.is_ok() {
                decoder.ended = false;
                frame = decoder.read(None)?.ok_or("無法取得指定時間的影片畫面")?;
            } else if offset > 60 * TICKS {
                return Err("此影片無法跳轉至指定的預覽時間".into());
            }
        }
        while frame.time <= target {
            let Some(next) = decoder.read(None)? else {
                break;
            };
            if next.time < frame.time {
                return Err("影片畫面時間戳順序異常".into());
            }
            if next.time > target {
                break;
            }
            frame = next;
        }
    }
    let (w, h) = frame.format.output_size(true);
    image::RgbaImage::from_raw(w as u32, h as u32, frame.render(true)?)
        .ok_or_else(|| "無法建立影片預覽畫面".into())
}
