//! Obtain file thumbnails from the same Shell providers used by Explorer.
use std::{marker::PhantomData, mem::size_of, os::windows::ffi::OsStrExt, path::Path, rc::Rc};

use windows::{
    Win32::{
        Foundation::SIZE,
        Graphics::Gdi::{
            BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS,
            DeleteDC, DeleteObject, GetDIBits, GetObjectW, HBITMAP, HDC,
        },
        Storage::FileSystem::{
            FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
            FILE_ATTRIBUTE_RECALL_ON_OPEN, GetFileAttributesW, INVALID_FILE_ATTRIBUTES,
        },
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
            CoCreateInstance, CoInitializeEx, CoUninitialize,
        },
        UI::Shell::{
            IShellItem, IShellItemImageFactory, IThumbnailCache, LocalThumbnailCache,
            SHCreateItemFromParsingName, SIIGBF_INCACHEONLY, SIIGBF_RESIZETOFIT,
            SIIGBF_THUMBNAILONLY, WTS_INCACHEONLY, WTSAT_ARGB,
        },
    },
    core::{Interface, PCWSTR},
};

/// Both the COM apartment and the memory DC belong to this worker thread.
pub struct ShellThumbnails {
    dc: HDC,
    _thread_bound: PhantomData<Rc<()>>,
}

struct OwnedBitmap(HBITMAP);

impl Drop for OwnedBitmap {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.0.into());
        }
    }
}

impl ShellThumbnails {
    pub fn new() -> Option<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)
                .ok()
                .ok()?;
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                CoUninitialize();
                return None;
            }
            Some(Self {
                dc,
                _thread_bound: PhantomData,
            })
        }
    }

    /// Return top-down, tightly packed BGRA8 with straight (unassociated) alpha.
    pub fn load(&self, path: &Path, edge: u32) -> Option<(u32, u32, Vec<u8>)> {
        let side = i32::try_from(edge).ok()?;
        if side == 0 || !path.is_absolute() {
            return None;
        }

        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        if wide.contains(&0) {
            return None;
        }
        wide.push(0);
        let name = PCWSTR(wide.as_ptr());
        let attrs = unsafe { GetFileAttributesW(name) };
        if attrs == INVALID_FILE_ATTRIBUTES {
            return None;
        }

        // RESIZETOFIT preserves the aspect ratio. Never use the generic icon as
        // a successful thumbnail, or force hydration of a cloud placeholder.
        let mut flags = SIIGBF_THUMBNAILONLY | SIIGBF_RESIZETOFIT;
        if attrs
            & (FILE_ATTRIBUTE_OFFLINE.0
                | FILE_ATTRIBUTE_RECALL_ON_OPEN.0
                | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0)
            != 0
        {
            flags |= SIIGBF_INCACHEONLY;
        }

        let factory: IShellItemImageFactory =
            unsafe { SHCreateItemFromParsingName(name, None) }.ok()?;
        let bitmap = unsafe { factory.GetImage(SIZE { cx: side, cy: side }, flags) }.ok()?;
        if bitmap.is_invalid() {
            return None;
        }
        let bitmap = OwnedBitmap(bitmap);
        let mut meta = BITMAP::default();
        let bytes = size_of::<BITMAP>() as i32;
        let read = unsafe { GetObjectW(bitmap.0.into(), bytes, Some((&raw mut meta).cast())) };
        if read != bytes {
            return None;
        }
        let width = meta.bmWidth;
        let height = meta.bmHeight.checked_abs()?;
        if width <= 0 || height <= 0 || width > side || height > side {
            return None;
        }

        // Request a top-down DIB regardless of the provider's storage order.
        // A 32-bit scan line is always DWORD-aligned, so there is no padding.
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let len = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        let mut pixels = Vec::<u8>::new();
        pixels.try_reserve_exact(len).ok()?;
        pixels.resize(len, 0);
        let lines = unsafe {
            GetDIBits(
                self.dc,
                bitmap.0,
                0,
                height as u32,
                Some(pixels.as_mut_ptr().cast()),
                &mut info,
                DIB_RGB_COLORS,
            )
        };
        if lines != height {
            return None;
        }

        if meta.bmBitsPixel != 32 {
            pixels.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
        } else if pixels.chunks_exact(4).all(|p| p[3] == 0) {
            // RGBX providers often zero the reserved byte. Preserve a genuinely
            // transparent thumbnail if the Shell cache explicitly identifies it.
            if !cached_argb(&factory, edge).unwrap_or(false) {
                pixels.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
            }
        } else {
            straighten_alpha(&mut pixels);
        }
        Some((width as u32, height as u32, pixels))
    }
}

impl Drop for ShellThumbnails {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.dc);
            CoUninitialize();
        }
    }
}

// Only needed for an ambiguous all-zero alpha plane. Never extract twice.
fn cached_argb(factory: &IShellItemImageFactory, edge: u32) -> Option<bool> {
    let item: IShellItem = factory.cast().ok()?;
    let cache: IThumbnailCache =
        unsafe { CoCreateInstance(&LocalThumbnailCache, None, CLSCTX_INPROC_SERVER) }.ok()?;
    let mut shared = None;
    unsafe {
        cache
            .GetThumbnail(&item, edge, WTS_INCACHEONLY, Some(&mut shared), None, None)
            .ok()?;
        Some(shared?.GetFormat().ok()? == WTSAT_ARGB)
    }
}

fn straighten_alpha(pixels: &mut [u8]) {
    // Shell thumbnails normally use premultiplied channels. Some third-party
    // handlers supply straight colors, detectable when a channel exceeds alpha.
    let straight = pixels
        .chunks_exact(4)
        .any(|p| p[3] != 0 && p[..3].iter().any(|&c| c > p[3]));
    for pixel in pixels.chunks_exact_mut(4) {
        let alpha = u16::from(pixel[3]);
        if alpha == 0 {
            pixel[..3].fill(0);
        } else if alpha < 255 && !straight {
            for channel in &mut pixel[..3] {
                *channel = ((u16::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
}
