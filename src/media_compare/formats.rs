//! Extension groups for the comparison dialog and its file filter.
//! The category indexes are persisted: keep the ordering stable.
use super::Kind;
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    collections::{BTreeSet, HashMap},
    sync::LazyLock,
};

pub const LABELS: [&str; 13] = [
    "影片",
    "圖片",
    "音訊",
    "文件",
    "試算表",
    "簡報",
    "壓縮檔",
    "程式與開發",
    "執行檔與安裝包",
    "磁碟映像",
    "設計與 3D",
    "字型",
    "其他檔案",
];
const OTHER: usize = LABELS.len() - 1;

// Media classification and checkbox presets must agree. The last category is
// open ended and also covers indexed suffixes that have no preset.
const FORMATS: [&[&str]; LABELS.len()] = [
    &[
        "mp4", "mkv", "mov", "avi", "wmv", "webm", "m4v", "mpg", "mpeg", "flv", "mts", "m2ts",
        "ts", "3gp", "rmvb", "vob", "mxf", "mk3d", "mpe", "mpv", "m1v", "m2v", "3gpp", "3g2",
        "3gpp2", "f4v", "ogv", "wm", "asf", "qt", "rm", "m2t", "m4p", "mp4v", "mpv4", "divx",
        "xvid", "h264", "264", "h265", "265", "hevc", "av1", "avc", "dv", "dvr-ms", "wtv", "mjpg",
        "mjpeg", "y4m", "vobsub", "bik", "yuv", "mod", "tod", "f4p", "vob2", "vdr", "m4s", "vro",
        "ogm",
    ],
    &[
        "jpg", "jpeg", "png", "webp", "gif", "heic", "heif", "bmp", "avif", "tif", "tiff", "svg",
        "ico", "psd", "raw", "dng", "cr2", "cr3", "nef", "arw", "raf", "jpe", "jfif", "jif", "jfi",
        "apng", "dib", "rle", "cur", "hif", "heifs", "heics", "avifs", "svgz", "psb", "nrw", "crw",
        "rw2", "orf", "srw", "pef", "x3f", "tga", "jxl", "jp2", "jpx", "jxr", "wdp", "hdp", "dds",
        "emf", "wmf", "qoi", "hdr", "exr", "ppm", "pgm", "pbm", "pcx", "icns", "eps", "xcf", "dcr",
        "3fr", "mos", "mrw", "erf", "rwl", "iiq", "kdc", "mef", "gpr", "sr2", "srf", "pnm", "pam",
        "pfm", "j2k", "jpf", "jpm", "ora",
    ],
    &[
        "mp3", "wav", "flac", "m4a", "aac", "ogg", "wma", "opus", "aiff", "aif", "alac", "amr",
        "ape", "ac3", "eac3", "dts", "mka", "mid", "midi", "m4b", "m4r", "oga", "caf", "au", "wv",
        "dsf", "dff", "mp2", "aifc", "weba",
    ],
    &[
        "pdf", "docx", "doc", "txt", "md", "rtf", "odt", "epub", "pages", "docm", "dot", "dotx",
        "dotm", "wps", "wpd", "tex", "xps", "oxps", "mobi", "azw", "azw3", "djvu", "chm", "one",
        "eml", "msg", "srt", "vtt", "ass", "lrc",
    ],
    &[
        "xlsx", "xls", "csv", "xlsm", "xlsb", "ods", "tsv", "numbers", "xlt", "xltx", "xltm", "et",
    ],
    &[
        "pptx", "ppt", "pptm", "key", "odp", "pps", "ppsx", "ppsm", "pot", "potx", "potm", "dps",
    ],
    &[
        "zip", "7z", "rar", "tar", "gz", "tgz", "bz2", "xz", "zst", "cab", "lz", "lz4", "lzma",
        "tbz", "tbz2", "txz", "tzst", "gzip", "bzip2", "br", "arj", "lzh", "lha", "ace", "cpio",
        "z", "zipx", "cbz", "cbr",
    ],
    &[
        "rs", "py", "js", "jsx", "tsx", "html", "css", "json", "xml", "yaml", "yml", "toml", "c",
        "cpp", "h", "hpp", "cs", "java", "go", "php", "sql", "swift", "kt", "dart", "rb", "lua",
        "vue", "svelte", "mjs", "cjs", "htm", "scss", "sass", "less", "ipynb", "r", "sh", "bash",
        "ps1", "bat", "cmd", "vbs", "ini", "cfg", "conf", "env", "gradle", "sln", "csproj",
        "vcxproj", "asm", "cc", "cxx", "hxx", "m", "mm", "kts", "scala", "pl", "rlib", "lib",
        "pdb", "o", "a", "wasm", "lock", "jsonl",
    ],
    &[
        "exe",
        "msi",
        "msix",
        "appx",
        "msixbundle",
        "appxbundle",
        "dll",
        "sys",
        "com",
        "msp",
        "msu",
        "apk",
        "aab",
        "ipa",
        "pkg",
        "deb",
        "rpm",
        "jar",
        "war",
        "bin",
    ],
    &[
        "iso", "img", "vhd", "vhdx", "vmdk", "vdi", "dmg", "wim", "esd", "qcow", "qcow2", "nrg",
        "mdf", "mds", "cue", "ccd", "cso", "vfd", "ffu", "udf",
    ],
    &[
        "dwg", "dxf", "step", "stp", "stl", "obj", "fbx", "blend", "glb", "gltf", "3mf", "3ds",
        "iges", "igs", "sldprt", "sldasm", "slddrw", "skp", "3dm", "ifc", "rvt", "ipt", "iam",
        "f3d", "fcstd", "usd", "usda", "usdc", "usdz", "dae", "ply", "abc", "max", "c4d", "ai",
        "indd", "cdr", "fig", "sketch", "xd",
    ],
    &[
        "ttf", "otf", "ttc", "woff", "woff2", "otc", "eot", "fon", "fnt", "pfb",
    ],
    &[
        "", "dat", "bak", "tmp", "log", "db", "sqlite", "sqlite3", "mdb", "accdb", "lnk", "url",
    ],
];

static LOOKUP: LazyLock<HashMap<&'static str, usize>> = LazyLock::new(|| {
    FORMATS
        .iter()
        .enumerate()
        .flat_map(|(index, formats)| formats.iter().map(move |&ext| (ext, index)))
        .collect()
});

fn normalized(raw: &str) -> Cow<'_, str> {
    let ext = raw
        .strip_prefix("*.")
        .or_else(|| raw.strip_prefix('.'))
        .unwrap_or(raw);
    if ext.is_ascii() && !ext.bytes().any(|b| b.is_ascii_uppercase()) {
        Cow::Borrowed(ext)
    } else {
        Cow::Owned(ext.to_lowercase())
    }
}

fn index(ext: &str) -> usize {
    LOOKUP.get(ext).copied().unwrap_or(OTHER)
}

pub fn group(ext: &str) -> usize {
    index(&normalized(ext))
}
pub fn builtins(g: usize) -> &'static [&'static str] {
    FORMATS.get(g).copied().unwrap_or(&[])
}
pub fn kind(ext: &str) -> Kind {
    match group(ext) {
        0 => Kind::Video,
        1 => Kind::Picture,
        _ => Kind::Other,
    }
}

// Inversion from the group default keeps both "all except X" and "only X"
// compact, including future suffixes that appear after another index update.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct Selection {
    off: [bool; LABELS.len()],
    exceptions: BTreeSet<String>,
}

impl Selection {
    pub fn legacy(text: &str, pictures: bool, videos: bool, others: bool) -> Self {
        let mut choice = Self::default();
        let allowed = |g: usize| match g {
            0 => videos,
            1 => pictures,
            _ => others,
        };
        if text.trim().is_empty() {
            for g in 0..LABELS.len() {
                choice.off[g] = !allowed(g);
            }
        } else {
            choice.set_all(false);
            for part in text.split(|c: char| c.is_whitespace() || ",;，；、".contains(c)) {
                if !normalized(part).is_empty() && allowed(group(part)) {
                    choice.set_ext(part, true);
                }
            }
        }
        choice
    }

    pub fn enabled(&self, ext: &str) -> bool {
        let ext = normalized(ext);
        !self.off[index(&ext)] ^ self.exceptions.contains(ext.as_ref())
    }

    pub fn set_all(&mut self, on: bool) {
        self.off.fill(!on);
        self.exceptions.clear();
    }

    pub fn set_group(&mut self, g: usize, on: bool) {
        if g >= LABELS.len() {
            return;
        }
        self.off[g] = !on;
        self.exceptions.retain(|ext| index(ext) != g);
    }

    pub fn set_ext(&mut self, ext: &str, on: bool) {
        let ext = normalized(ext);
        let g = index(&ext);
        if on == self.off[g] {
            self.exceptions.insert(ext.into_owned());
            if g != OTHER && FORMATS[g].iter().all(|&s| self.exceptions.contains(s)) {
                self.set_group(g, on);
            }
        } else {
            self.exceptions.remove(ext.as_ref());
        }
    }

    pub fn extras(&self) -> Vec<String> {
        self.exceptions.iter().cloned().collect()
    }

    pub fn status(&self, g: usize) -> Option<bool> {
        if g >= LABELS.len() {
            return Some(false);
        }
        if self.exceptions.iter().any(|ext| index(ext) == g) {
            None
        } else {
            Some(!self.off[g])
        }
    }

    pub fn any(&self) -> bool {
        self.off.iter().any(|off| !off) || !self.exceptions.is_empty()
    }

    pub fn summary(&self) -> String {
        if !self.any() {
            return "尚未勾選副檔名".into();
        }
        if self.off.iter().all(|off| !off) && self.exceptions.is_empty() {
            return "全部副檔名".into();
        }
        if self.off.iter().all(|off| *off) && self.exceptions.len() <= 5 {
            let list = self
                .exceptions
                .iter()
                .map(|s| {
                    if s.is_empty() {
                        "無副檔名".into()
                    } else {
                        format!(".{s}")
                    }
                })
                .collect::<Vec<_>>()
                .join("、");
            if list.chars().count() <= 56 {
                return list;
            }
        }
        let mut except = [0usize; LABELS.len()];
        for suffix in &self.exceptions {
            except[index(suffix)] += 1;
        }
        let mut parts = Vec::new();
        for (g, name) in LABELS.iter().enumerate() {
            if self.off[g] {
                if except[g] > 0 {
                    parts.push(format!("{name} {} 種", except[g]));
                }
            } else if except[g] == 0 {
                parts.push(format!("{name}全部"));
            } else if g == OTHER {
                parts.push(format!("{name}排除 {} 種", except[g]));
            } else {
                parts.push(format!(
                    "{name} {} 種",
                    FORMATS[g].len().saturating_sub(except[g])
                ));
            }
        }
        if parts.len() > 4 {
            format!("{}，另 {} 類", parts[..4].join("、"), parts.len() - 4)
        } else {
            parts.join("、")
        }
    }
}
