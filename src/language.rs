//! Process-wide display language. OS paths and persistent identifiers are never translated.
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub(crate) enum Language {
    #[default]
    #[serde(rename = "zh-TW")]
    ZhTw,
    #[serde(rename = "ja")]
    Ja,
    #[serde(rename = "en")]
    En,
}

static CURRENT: AtomicU8 = AtomicU8::new(Language::ZhTw as u8);

impl Language {
    pub(crate) fn current() -> Self {
        match CURRENT.load(Ordering::Relaxed) {
            1 => Self::Ja,
            2 => Self::En,
            _ => Self::ZhTw,
        }
    }

    pub(crate) fn set_current(self) {
        CURRENT.store(self as u8, Ordering::Relaxed);
    }

    pub(crate) fn code(self) -> &'static str {
        self.pick("zh-TW", "ja", "en")
    }

    pub(crate) fn from_code(code: &str) -> Option<Self> {
        [Self::ZhTw, Self::Ja, Self::En].into_iter().find(|lang| lang.code() == code)
    }

    pub(crate) fn pick<'a>(self, zh: &'a str, ja: &'a str, en: &'a str) -> &'a str {
        match self {
            Self::ZhTw => zh,
            Self::Ja => ja,
            Self::En => en,
        }
    }
}

#[macro_export]
macro_rules! tr {
    ($zh:expr, $ja:expr, $en:expr $(,)?) => {
        $crate::language::Language::current().pick($zh, $ja, $en)
    };
}

// Each locale is checked by Rust's format! macro, including named captures.
// Only the selected branch evaluates the arguments.
#[macro_export]
macro_rules! tf {
    ($zh:literal, $ja:literal, $en:literal $(, $($args:tt)*)?) => {{
        use $crate::language::Language;
        match Language::current() {
            Language::ZhTw => format!($zh $(, $($args)*)?),
            Language::Ja => format!($ja $(, $($args)*)?),
            Language::En => format!($en $(, $($args)*)?),
        }
    }};
}

// The original known-folder labels also identify older saved tab choices.
pub(crate) fn place_label(label: &str) -> &str {
    match label {
        "使用者主目錄" => crate::tr!("使用者主目錄", "ホーム", "Home"),
        "桌面" => crate::tr!("桌面", "デスクトップ", "Desktop"),
        "下載" => crate::tr!("下載", "ダウンロード", "Downloads"),
        "文件" => crate::tr!("文件", "ドキュメント", "Documents"),
        "圖片" => crate::tr!("圖片", "ピクチャ", "Pictures"),
        "音樂" => crate::tr!("音樂", "ミュージック", "Music"),
        "影片" => crate::tr!("影片", "ビデオ", "Videos"),
        other => other,
    }
}

pub(crate) fn drive_label(label: &str) -> String {
    let Some((kind, letter)) = label.rsplit_once(" (") else { return label.to_owned() };
    let name = match kind {
        "卸除式磁碟" => crate::tr!("卸除式磁碟", "リムーバブル ディスク", "Removable disk"),
        "本機磁碟" => crate::tr!("本機磁碟", "ローカル ディスク", "Local disk"),
        "網路磁碟機" => crate::tr!("網路磁碟機", "ネットワーク ドライブ", "Network drive"),
        "光碟機" => crate::tr!("光碟機", "光学ドライブ", "Optical drive"),
        "記憶體磁碟" => crate::tr!("記憶體磁碟", "RAM ディスク", "RAM disk"),
        "磁碟機" => crate::tr!("磁碟機", "ドライブ", "Drive"),
        _ => return label.to_owned(),
    };
    format!("{name} ({letter}")
}
