//! File properties supported by the search expression parser.
use crate::space::{DUPLICATE_ANALYSIS, Row, Totals, category, now, parse_size};
pub(super) enum Term {
    Word(String),
    Ext(String),
    Drive(String),
    Kind(String),
    Min(u64, u64),
    After(u64),
    Before(u64),
    Empty,
    Duplicate,
}
impl Term {
    pub(super) fn parse(raw: &str) -> Result<Self, String> {
        let s = raw.to_lowercase();
        let Some((key, v)) = s.split_once(':') else {
            return Ok(Self::Word(s));
        };
        let invalid = || format!("搜尋條件格式不正確　{raw}");
        Ok(match key {
            "ext" => Self::Ext(v.trim_start_matches('.').into()),
            "drive" => Self::Drive(format!("{}:", v.trim_end_matches(':'))),
            "type" => Self::Kind(
                match v {
                    "image" | "photo" => "圖片",
                    "video" => "影片",
                    "document" | "doc" => "文件",
                    "audio" => "音樂",
                    "archive" => "壓縮檔",
                    "code" => "程式與開發",
                    "folder" | "dir" => "資料夾",
                    "file" => "檔案",
                    _ => v,
                }
                .into(),
            ),
            "size" => {
                if let Some((lo, hi)) = v.split_once("..") {
                    Self::Min(
                        parse_size(lo).ok_or_else(invalid)?,
                        parse_size(hi).ok_or_else(invalid)?,
                    )
                } else {
                    let n =
                        parse_size(v.trim_start_matches(['<', '>', '='])).ok_or_else(invalid)?;
                    match v.chars().next() {
                        Some('>') => {
                            Self::Min(n.saturating_add((!v.starts_with(">=")) as u64), u64::MAX)
                        }
                        Some('<') => Self::Min(0, n.saturating_sub((!v.starts_with("<=")) as u64)),
                        _ => Self::Min(n, n),
                    }
                }
            }
            "modified" | "older" => {
                let days = v
                    .trim_end_matches('d')
                    .parse::<u64>()
                    .map_err(|_| invalid())?;
                let from = now().saturating_sub(days.saturating_mul(86400));
                if key == "modified" {
                    Self::After(from)
                } else {
                    Self::Before(from)
                }
            }
            "empty" => Self::Empty,
            "duplicate" if DUPLICATE_ANALYSIS => Self::Duplicate,
            _ => Self::Word(s),
        })
    }
    pub(super) fn matches(&self, r: &Row, name: &str, t: Totals, duplicate: bool) -> bool {
        match self {
            Self::Word(w) => name.contains(w),
            Self::Ext(x) => {
                !r.dir
                    && match r.path.extension() {
                        None => x == "(無副檔名)",
                        Some(e) => {
                            e.eq_ignore_ascii_case(x.as_str())
                                || (!e.is_ascii() && e.to_string_lossy().to_lowercase() == *x)
                        }
                    }
            }
            Self::Drive(d) => r
                .path
                .as_os_str()
                .to_string_lossy()
                .get(..2)
                .is_some_and(|v| v.eq_ignore_ascii_case(d)),
            Self::Kind(k) => {
                if r.dir {
                    k == "資料夾"
                } else {
                    k == "檔案" || category(&r.path) == k
                }
            }
            Self::Min(lo, hi) => !r.dir && (*lo..=*hi).contains(&r.size),
            Self::After(n) => r.modified >= *n,
            Self::Before(n) => !r.dir && r.modified > 0 && r.modified < *n,
            Self::Empty => t.logical == 0 && (!r.dir || (t.dirs == 0 && t.files == 0)),
            Self::Duplicate => duplicate,
        }
    }
}
