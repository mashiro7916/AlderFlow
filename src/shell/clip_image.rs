//! Read a bounded snapshot on the UI thread. All pixel work runs in encode_png.
use image::{
    ExtendedColorType, ImageDecoder, ImageEncoder, Limits,
    codecs::png::{PngDecoder, PngEncoder},
};
use std::io::Cursor;
use windows::{
    Win32::{
        Foundation::HGLOBAL,
        Graphics::Gdi::{BI_BITFIELDS, BI_RGB},
        System::{
            DataExchange::{
                CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
                RegisterClipboardFormatW,
            },
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
            Ole::{CF_DIB, CF_DIBV5},
        },
    },
    core::w,
};

const MAX_INPUT: usize = 256 * 1024 * 1024;
const MAX_DECODED: usize = 192 * 1024 * 1024;
const MAX_SIDE: u32 = 32_768;
const INVALID: &str = "剪貼簿圖片格式錯誤或資料不完整";
const TOO_LARGE: &str = "剪貼簿圖片太大，無法安全處理";
const UNSUPPORTED: &str = "不支援這種剪貼簿點陣圖格式";

pub struct ClipboardImage {
    data: Vec<u8>,
    layout: Layout,
}

enum Layout {
    Png,
    Dib(Dib),
}

struct Open;
impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

struct Locked(HGLOBAL);
impl Drop for Locked {
    fn drop(&mut self) {
        unsafe {
            let _ = GlobalUnlock(self.0);
        }
    }
}

pub fn read_image() -> Result<Option<ClipboardImage>, String> {
    let formats = [
        (unsafe { RegisterClipboardFormatW(w!("PNG")) }, true),
        (unsafe { RegisterClipboardFormatW(w!("image/png")) }, true),
        (u32::from(CF_DIBV5.0), false),
        (u32::from(CF_DIB.0), false),
    ];
    unsafe { OpenClipboard(None) }.map_err(|e| format!("無法開啟剪貼簿：{e}"))?;
    let _open = Open;
    let mut problem = None;
    for (format, png) in formats {
        if format == 0 || unsafe { IsClipboardFormatAvailable(format) }.is_err() {
            continue;
        }
        match snapshot(format, png) {
            Ok(image) => return Ok(Some(image)),
            Err(error) => problem = Some(error),
        }
    }
    match problem {
        Some(error) => Err(error),
        None => Ok(None),
    }
}

fn snapshot(format: u32, png: bool) -> Result<ClipboardImage, String> {
    let handle =
        unsafe { GetClipboardData(format) }.map_err(|e| format!("無法讀取剪貼簿圖片：{e}"))?;
    let global = HGLOBAL(handle.0);
    let len = unsafe { GlobalSize(global) };
    if len == 0 {
        return Err(INVALID.into());
    }
    if len > MAX_INPUT {
        return Err(TOO_LARGE.into());
    }
    let addr = unsafe { GlobalLock(global) };
    if addr.is_null() {
        return Err("無法鎖定剪貼簿圖片".into());
    }
    let _lock = Locked(global);
    // The clipboard owns the HGLOBAL. No pointer escapes this lock or OpenClipboard.
    let bytes = unsafe { std::slice::from_raw_parts(addr.cast::<u8>(), len) };
    let layout = if png {
        if !bytes.starts_with(b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR") || len < 33 {
            return Err(INVALID.into());
        }
        check_size(
            dword(bytes, 16)?.swap_bytes(),
            dword(bytes, 20)?.swap_bytes(),
        )?;
        Layout::Png
    } else {
        Layout::Dib(Dib::parse(bytes)?)
    };
    let mut data = Vec::new();
    data.try_reserve_exact(len).map_err(|_| TOO_LARGE)?;
    data.extend_from_slice(bytes);
    Ok(ClipboardImage { data, layout })
}

fn check_size(width: u32, height: u32) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err(INVALID.into());
    }
    if width > MAX_SIDE
        || height > MAX_SIDE
        || u64::from(width) * u64::from(height) > (MAX_DECODED / 4) as u64
    {
        return Err(TOO_LARGE.into());
    }
    Ok(())
}

fn buffer(len: usize) -> Result<Vec<u8>, String> {
    if len > MAX_DECODED {
        return Err(TOO_LARGE.into());
    }
    let mut data = Vec::new();
    data.try_reserve_exact(len).map_err(|_| TOO_LARGE)?;
    data.resize(len, 0);
    Ok(data)
}

pub fn encode_png(image: ClipboardImage) -> Result<Vec<u8>, String> {
    let ClipboardImage { data, layout } = image;
    let (width, height, color, pixels) = match layout {
        Layout::Png => {
            // Decode and re-encode instead of writing arbitrary clipboard bytes
            // or allocator padding to disk. Keep PNG's native bit depth and alpha.
            let mut limits = Limits::default();
            limits.max_image_width = Some(MAX_SIDE);
            limits.max_image_height = Some(MAX_SIDE);
            limits.max_alloc = Some(MAX_DECODED as u64);
            let decoder = PngDecoder::with_limits(Cursor::new(data.as_slice()), limits)
                .map_err(|e| format!("無法解析剪貼簿 PNG：{e}"))?;
            let (width, height) = decoder.dimensions();
            let color = ExtendedColorType::from(decoder.color_type());
            let mut pixels =
                buffer(usize::try_from(decoder.total_bytes()).map_err(|_| TOO_LARGE)?)?;
            decoder
                .read_image(&mut pixels)
                .map_err(|e| format!("PNG 圖片解碼失敗：{e}"))?;
            (width, height, color, pixels)
        }
        Layout::Dib(dib) => (
            dib.width,
            dib.height,
            ExtendedColorType::Rgba8,
            dib.rgba(&data)?,
        ),
    };
    drop(data);
    let mut encoded = Vec::new();
    PngEncoder::new(&mut encoded)
        .write_image(&pixels, width, height, color)
        .map_err(|e| format!("無法將剪貼簿圖片轉成 PNG：{e}"))?;
    Ok(encoded)
}

fn dword(bytes: &[u8], offset: usize) -> Result<u32, String> {
    let field = bytes.get(offset..offset + 4).ok_or(INVALID)?;
    Ok(u32::from_le_bytes(field.try_into().map_err(|_| INVALID)?))
}

const BGRX: [u32; 4] = [0xff0000, 0xff00, 0xff, 0];
const BGRA: [u32; 4] = [0xff0000, 0xff00, 0xff, 0xff000000];
const ALPHA_BITFIELDS: u32 = 6;

struct Dib {
    width: u32,
    height: u32,
    top_down: bool,
    bits: usize,
    stride: usize,
    offset: usize,
    palette: usize,
    colors: usize,
    masks: [u32; 4],
    implicit_alpha: bool,
}

impl Dib {
    fn parse(bytes: &[u8]) -> Result<Self, String> {
        let header = dword(bytes, 0)? as usize;
        if !matches!(header, 40 | 52 | 56 | 108 | 124) {
            return Err(UNSUPPORTED.into());
        }
        if bytes.len() < header {
            return Err(INVALID.into());
        }
        let width = dword(bytes, 4)?;
        let signed_height = dword(bytes, 8)? as i32;
        let height = signed_height.unsigned_abs();
        check_size(width, height)?;
        let planes_and_bits = dword(bytes, 12)?;
        if planes_and_bits & 0xffff != 1 {
            return Err(INVALID.into());
        }
        let bits = (planes_and_bits >> 16) as usize;
        let compression = dword(bytes, 16)?;
        let fields = compression == BI_BITFIELDS.0 || compression == ALPHA_BITFIELDS;
        if !(compression == BI_RGB.0 && matches!(bits, 1 | 4 | 8 | 16 | 24 | 32)
            || fields && matches!(bits, 16 | 32))
        {
            return Err(UNSUPPORTED.into());
        }

        let mut palette = header;
        let mut masks = if bits == 16 {
            [0x7c00, 0x03e0, 0x001f, 0]
        } else {
            BGRX
        };
        if fields {
            // BITMAPINFOHEADER stores masks after its 40 bytes. In V2 and
            // later headers the masks are already part of the header itself.
            let alpha = compression == ALPHA_BITFIELDS || header >= 56;
            if header == 40 {
                palette += if alpha { 16 } else { 12 };
            } else if alpha && header < 56 {
                return Err(INVALID.into());
            }
            masks = [
                dword(bytes, 40)?,
                dword(bytes, 44)?,
                dword(bytes, 48)?,
                if alpha { dword(bytes, 52)? } else { 0 },
            ];
        } else if bits == 32 && header >= 56 {
            masks[3] = dword(bytes, 52)?;
        }
        let implicit_alpha = !fields && bits == 32 && masks[3] == 0;
        if implicit_alpha {
            masks = BGRA;
        }
        if bits == 16 || bits == 32 {
            let mut used = 0;
            for (index, &mask) in masks.iter().enumerate() {
                if index == 3 && mask == 0 && compression != ALPHA_BITFIELDS {
                    continue;
                }
                if mask == 0 || (mask & used) != 0 || (bits < 32 && mask >> bits != 0) {
                    return Err(INVALID.into());
                }
                let normalized = mask >> mask.trailing_zeros();
                if normalized & normalized.wrapping_add(1) != 0 {
                    return Err(INVALID.into());
                }
                used |= mask;
            }
        }

        let mut colors = dword(bytes, 32)? as usize;
        if bits <= 8 {
            if colors == 0 {
                colors = 1 << bits;
            }
            if colors > 1 << bits {
                return Err(INVALID.into());
            }
        }
        let mut offset = palette
            .checked_add(colors.checked_mul(4).ok_or(INVALID)?)
            .ok_or(INVALID)?;
        // check_size bounds width and height, and depth is at most 32.
        let stride = (width as usize * bits).div_ceil(32) * 4;
        let pixel_bytes = stride.checked_mul(height as usize).ok_or(TOO_LARGE)?;
        if header == 124 && matches!(dword(bytes, 56)?, 0x4c494e4b | 0x4d424544) {
            // Never follow linked profiles. Packed DIBs normally place the
            // profile after pixels, but some producers put it before them.
            let start = dword(bytes, 112)? as usize;
            let size = dword(bytes, 116)? as usize;
            let end = start.checked_add(size).ok_or(INVALID)?;
            if size == 0 || end > bytes.len() || start < offset {
                return Err(INVALID.into());
            }
            if start == offset {
                offset = end.div_ceil(4) * 4;
            } else if start < offset.checked_add(pixel_bytes).ok_or(INVALID)? {
                return Err(INVALID.into());
            }
        }
        if offset.checked_add(pixel_bytes).ok_or(INVALID)? > bytes.len() {
            return Err(INVALID.into());
        }
        Ok(Self {
            width,
            height,
            top_down: signed_height < 0,
            bits,
            stride,
            offset,
            palette,
            colors,
            masks,
            implicit_alpha,
        })
    }

    fn rgba(&self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        let row_len = self.width as usize * 4;
        let mut output = buffer(row_len * self.height as usize)?;
        for (y, dst) in output.chunks_exact_mut(row_len).enumerate() {
            let src_y = if self.top_down {
                y
            } else {
                self.height as usize - 1 - y
            };
            let start = self.offset + self.stride * src_y;
            let row = &bytes[start..start + self.stride];
            for (x, out) in dst.chunks_exact_mut(4).enumerate() {
                let pixel = match self.bits {
                    1 | 4 | 8 => {
                        let bit = x * self.bits;
                        let shift = 8 - self.bits - (bit % 8);
                        let index = usize::from(row[bit / 8] >> shift) & ((1 << self.bits) - 1);
                        if index >= self.colors {
                            return Err(INVALID.into());
                        }
                        let i = self.palette + index * 4;
                        [bytes[i + 2], bytes[i + 1], bytes[i], 255]
                    }
                    24 => {
                        let i = x * 3;
                        [row[i + 2], row[i + 1], row[i], 255]
                    }
                    32 if self.masks == BGRA || self.masks == BGRX => {
                        let i = x * 4;
                        let alpha = if self.masks[3] == 0 { 255 } else { row[i + 3] };
                        [row[i + 2], row[i + 1], row[i], alpha]
                    }
                    16 | 32 => {
                        let value = if self.bits == 16 {
                            u32::from(u16::from_le_bytes([row[x * 2], row[x * 2 + 1]]))
                        } else {
                            dword(row, x * 4)?
                        };
                        self.masks.map(|mask| channel(value, mask))
                    }
                    _ => return Err(UNSUPPORTED.into()),
                };
                out.copy_from_slice(&pixel);
            }
        }
        if self.bits == 32 && self.masks[3] != 0 {
            normalize_alpha(&mut output, self.implicit_alpha);
        }
        Ok(output)
    }
}

fn channel(value: u32, mask: u32) -> u8 {
    if mask == 0 {
        return 255;
    }
    let shift = mask.trailing_zeros();
    let max = u64::from(mask >> shift);
    let component = u64::from((value & mask) >> shift);
    ((component * 255 + max / 2) / max) as u8
}

fn normalize_alpha(pixels: &mut [u8], implicit: bool) {
    // Classic BI_RGB reserves the high byte. Only trust it when it contains
    // usable premultiplied alpha. Explicit masks may also hold straight RGBA.
    let mut all_zero = true;
    let mut premultiplied = true;
    let mut partial = false;
    for pixel in pixels.chunks_exact(4) {
        let a = pixel[3];
        all_zero &= a == 0;
        partial |= a > 0 && a < 255;
        if pixel[0] > a || pixel[1] > a || pixel[2] > a {
            premultiplied = false;
        }
    }
    if implicit && (all_zero || !premultiplied) {
        pixels.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
    } else if partial && premultiplied {
        for pixel in pixels.chunks_exact_mut(4) {
            let a = u16::from(pixel[3]);
            if a > 0 && a < 255 {
                for color in &mut pixel[..3] {
                    *color = ((u16::from(*color) * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
    }
}
