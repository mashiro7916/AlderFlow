//! Read the native headers only when an explicit media predicate needs them.
//! No preview, thumbnail generation, frame sampling or duplicate matching.
use super::{Runtime, TICKS, VIDEO, local_drive};
use crate::{
    media_compare::Kind,
    space::{MediaInfo, Row},
};
use std::{
    fs::{File, OpenOptions},
    io::{BufReader, Seek},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
};
use windows::{
    Win32::{
        Foundation::{HANDLE, RPC_E_CHANGED_MODE},
        Graphics::Imaging::*,
        Media::MediaFoundation::*,
        Storage::FileSystem::*,
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize, StructuredStorage::PropVariantToUInt64,
        },
    },
    core::{GUID, PCWSTR},
};

// Inspect components in order, keeping the ancestors open without delete
// sharing while the decoder is using the name. A junction encountered anywhere
// in the path must not redirect a metadata search to another volume or network.
fn local_handles(row: &Row) -> Option<Vec<File>> {
    local_drive(&row.path).ok()?;
    let skip = FILE_ATTRIBUTE_OFFLINE.0
        | FILE_ATTRIBUTE_RECALL_ON_OPEN.0
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0
        | FILE_ATTRIBUTE_REPARSE_POINT.0;
    let mut chain = row.path.ancestors().collect::<Vec<_>>();
    let mut handles = Vec::with_capacity(chain.len());
    while let Some(path) = chain.pop() {
        let leaf = chain.is_empty();
        let mut opts = OpenOptions::new();
        opts.share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
            .custom_flags(
                FILE_FLAG_BACKUP_SEMANTICS.0
                    | FILE_FLAG_OPEN_NO_RECALL.0
                    | FILE_FLAG_OPEN_REPARSE_POINT.0,
            );
        if leaf {
            opts.read(true);
        } else {
            opts.access_mode(FILE_READ_ATTRIBUTES.0);
        }
        let file = opts.open(path).ok()?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }.ok()?;
        if info.dwFileAttributes & skip != 0
            || (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0) == leaf
        {
            return None;
        }
        if leaf {
            let id = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
            let size = (u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow);
            let ft = info.ftLastWriteTime;
            let ticks = (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime);
            let modified = (ticks / 10_000_000).saturating_sub(11_644_473_600);
            if row.size != size
                || row.modified != modified
                || row
                    .identity
                    .is_some_and(|key| key != (u64::from(info.dwVolumeSerialNumber), id))
            {
                return None;
            }
        }
        handles.push(file);
    }
    Some(handles)
}

fn video_codec(subtype: GUID) -> String {
    if [MFVideoFormat_H264_ES, MFVideoFormat_H264_HDCP].contains(&subtype) {
        return "H264".into();
    }
    if [MFVideoFormat_HEVC_ES, MFVideoFormat_HEVC_HDCP].contains(&subtype) {
        return "HEVC".into();
    }
    if subtype == MFVideoFormat_MPEG2 {
        return "MPEG2".into();
    }
    // Only interpret the low field as a FOURCC for the standard subtype base.
    let base = MFVideoFormat_H264;
    if (subtype.data2, subtype.data3, subtype.data4) != (base.data2, base.data3, base.data4) {
        return String::new();
    }
    let raw = subtype.data1.to_le_bytes();
    if !raw.iter().all(|b| b.is_ascii_graphic() || *b == b' ') {
        return String::new();
    }
    let code = String::from_utf8_lossy(&raw).trim().to_ascii_uppercase();
    match code.as_str() {
        "H264" | "AVC1" | "AVC3" | "X264" => "H264".into(),
        "HEVC" | "H265" | "HVC1" | "HEV1" => "HEVC".into(),
        "AV01" => "AV1".into(),
        "VP80" => "VP8".into(),
        "VP90" => "VP9".into(),
        "MPG1" => "MPEG1".into(),
        "MP4V" | "MP4S" | "M4S2" => "MPEG4".into(),
        "MJPG" => "MJPEG".into(),
        "WVC1" => "VC1".into(),
        _ => code,
    }
}

fn video(row: &Row) -> Option<MediaInfo> {
    let path = std::fs::canonicalize(&row.path).ok()?;
    local_drive(&path).ok()?;
    let name: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let _runtime = Runtime::start().ok()?;
    unsafe {
        let stream = MFCreateFile(
            MF_ACCESSMODE_READ,
            MF_OPENMODE_FAIL_IF_NOT_EXIST,
            MF_FILEFLAGS_NONE,
            PCWSTR(name.as_ptr()),
        )
        .ok()?;
        let reader = MFCreateSourceReaderFromByteStream(&stream, None::<&IMFAttributes>).ok()?;
        let native = reader.GetNativeMediaType(VIDEO, 0).ok()?;
        // Report the stored dimensions, independent of player rotation.
        let size = native.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
        let (width, height) = ((size >> 32) as u32, size as u32);
        let duration = reader
            .GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
            .and_then(|v| PropVariantToUInt64(&v))
            .ok()
            .filter(|&t| t > 0 && t < i64::MAX as u64)
            .map_or(0., |t| t as f64 / TICKS as f64);
        let codec = native
            .GetGUID(&MF_MT_SUBTYPE)
            .ok()
            .map(video_codec)
            .unwrap_or_default();
        (width != 0 || height != 0 || duration > 0. || !codec.is_empty()).then_some(MediaInfo {
            width,
            height,
            duration,
            codec,
        })
    }
}

fn image_header(file: &File) -> Option<MediaInfo> {
    let reader = image::ImageReader::new(BufReader::new(file))
        .with_guessed_format()
        .ok()?;
    let format = reader.format()?;
    let (width, height) = reader.into_dimensions().ok()?;
    Some(MediaInfo {
        width,
        height,
        duration: 0.,
        codec: format!("{format:?}").to_ascii_uppercase(),
    })
}

// Installed Windows image codecs can expose further formats such as HEIF.
// Keep the stream open until the WIC frame has released it.
fn wic_header(file: &mut File) -> Option<MediaInfo> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe {
                CoUninitialize();
            }
        }
    }
    file.rewind().ok()?;
    unsafe {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _com = if hr == RPC_E_CHANGED_MODE {
            None
        } else {
            hr.ok().ok()?;
            Some(Apartment)
        };
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let decoder = factory
            .CreateDecoderFromFileHandle(
                file.as_raw_handle() as usize,
                std::ptr::null(),
                WICDecodeMetadataCacheOnDemand,
            )
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let (mut width, mut height) = (0, 0);
        frame.GetSize(&mut width, &mut height).ok()?;
        let codec = decoder
            .GetContainerFormat()
            .ok()
            .and_then(|id| {
                [
                    (GUID_ContainerFormatJpeg, "JPEG"),
                    (GUID_ContainerFormatPng, "PNG"),
                    (GUID_ContainerFormatBmp, "BMP"),
                    (GUID_ContainerFormatGif, "GIF"),
                    (GUID_ContainerFormatIco, "ICO"),
                    (GUID_ContainerFormatTiff, "TIFF"),
                    (GUID_ContainerFormatHeif, "HEIF"),
                    (GUID_ContainerFormatWebp, "WEBP"),
                    (GUID_ContainerFormatWmp, "JPEGXR"),
                    (GUID_ContainerFormatRaw, "RAW"),
                ]
                .into_iter()
                .find_map(|(known, name)| (known == id).then_some(name))
            })
            .unwrap_or_default()
            .to_owned();
        Some(MediaInfo {
            width,
            height,
            duration: 0.,
            codec,
        })
    }
}

pub fn read(row: &Row) -> Option<MediaInfo> {
    if row.dir || row.online || row.size == 0 {
        return None;
    }
    let kind = Kind::of(&row.path);
    if kind == Kind::Other {
        return None;
    }
    let mut handles = local_handles(row)?;
    match kind {
        Kind::Video => video(row),
        Kind::Picture => {
            let file = handles.last_mut()?;
            image_header(file).or_else(|| wic_header(file))
        }
        Kind::Other => None,
    }
}
