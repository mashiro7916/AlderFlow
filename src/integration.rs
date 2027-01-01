//! Entry points used by the Windows shell. File paths are data only.
use serde::{Deserialize, Serialize};
use std::{
    ffi::{OsStr, OsString},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    sync::mpsc,
};
use windows::{
    Win32::{
        System::Com::*,
        UI::{
            Shell::{IShellLinkW, ShellLink},
            WindowsAndMessaging::*,
        },
    },
    core::{HSTRING, Interface, w},
};
pub(crate) mod host;
pub(crate) mod menu;
mod redirect;
pub(crate) mod shell_window;
pub(crate) mod reg;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Options {
    pub folders: bool,
    pub drives: bool,
    pub context: bool,
    pub hotkey: bool,
    pub startup: bool,
    pub redirect: bool,
    pub select: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            folders: false,
            drives: false,
            context: false,
            hotkey: false,
            startup: false,
            redirect: false,
            select: true,
        }
    }
}
impl Options {
    pub fn resident(&self) -> bool {
        self.hotkey || self.redirect || self.startup
    }
}

#[derive(Clone, Default)]
pub struct Request {
    pub dir: Option<PathBuf>,
    pub item: Option<PathBuf>,
    pub right: Option<PathBuf>,
    pub settings: bool,
}
pub type Receipt = mpsc::SyncSender<bool>;
// The UI acknowledges the listing first. The watcher then decides whether it
// still owns the Explorer window before allowing AlderFlow to take focus.
pub struct Handoff {
    pub ready: Receipt,
    pub done: async_channel::Receiver<()>,
}
pub(super) struct Forwarded {
    pub loaded: bool,
    pub done: async_channel::Sender<()>,
}
pub enum Event {
    Open(Request, Option<Handoff>),
    ShellSelect(u64, PathBuf),
    Reload,
    Exit,
    Warning(String),
}

impl Request {
    pub fn pack(&self) -> Vec<u8> {
        let encode = |p: &Option<PathBuf>| -> Vec<u16> {
            p.as_ref()
                .map(|p| p.as_os_str().encode_wide().collect())
                .unwrap_or_default()
        };
        serde_json::to_vec(&(
            encode(&self.dir),
            encode(&self.item),
            encode(&self.right),
            self.settings,
        ))
        .unwrap_or_default()
    }
    pub fn unpack(bytes: &[u8]) -> Option<Self> {
        let (a, b, c, settings): (Vec<u16>, Vec<u16>, Vec<u16>, bool) =
            serde_json::from_slice(bytes).ok()?;
        fn decode(raw: Vec<u16>) -> Option<Option<PathBuf>> {
            if raw.is_empty() {
                return Some(None);
            }
            if raw.len() > 32767 || raw.contains(&0) {
                return None;
            }
            let path = PathBuf::from(OsString::from_wide(&raw));
            path.is_absolute().then_some(Some(path))
        }
        let (dir, item, right) = (decode(a)?, decode(b)?, decode(c)?);
        if let Some(p) = &item {
            if p.file_name().is_none() || p.parent() != dir.as_deref() {
                return None;
            }
        }
        Some(Self {
            dir,
            item,
            right,
            settings,
        })
    }
}

fn shortcut(path: &Path) -> Result<PathBuf, String> {
    if !path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("lnk"))
    {
        return Err("只能解析 Windows 捷徑。".into());
    }
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|e| e.to_string())?;
        let result = (|| -> windows::core::Result<PathBuf> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            let file: IPersistFile = link.cast()?;
            file.Load(&HSTRING::from(path.as_os_str()), STGM_READ)?;
            let mut buf = vec![0u16; 32768];
            // Reading the target does not execute the link, its arguments or its icon.
            link.GetPath(&mut buf, std::ptr::null_mut(), 0)?;
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            Ok(PathBuf::from(OsString::from_wide(&buf[..end])))
        })();
        CoUninitialize();
        result
            .ok()
            .filter(|p| p.is_absolute() && p.exists())
            .ok_or_else(|| "這個捷徑沒有可用的檔案路徑，或目標已移動。".to_owned())
    }
}

fn request(args: &[OsString]) -> Result<Request, String> {
    let mut r = Request::default();
    let Some(first) = args.first() else {
        return Ok(r);
    };
    let select = first == "--select" || first == "--shortcut";
    let explicit = select || first == "--open";
    let arg = if explicit {
        args.get(1).ok_or("未指定要開啟的路徑。")?
    } else {
        first
    };
    let absolute = |s: &OsStr| std::path::absolute(s).map_err(|e| e.to_string());
    let mut path = absolute(arg)?;
    if first == "--shortcut" {
        path = shortcut(&path)?;
    }
    if select || path.is_file() {
        if !path.exists() {
            return Err(format!("找不到指定項目\n{}", path.display()));
        }
        if let Some(parent) = path.parent() {
            r.dir = Some(parent.to_owned());
            r.item = Some(path);
        } else {
            r.dir = Some(path);
        }
    } else if path.is_dir() {
        r.dir = Some(path);
    } else {
        return Err(format!("無法開啟資料夾\n{}", path.display()));
    }
    if !explicit && let Some(extra) = args.get(1) {
        r.right = absolute(extra).ok().filter(|p| p.is_dir());
    }
    Ok(r)
}

pub fn alert(text: &str) {
    unsafe {
        let _ = MessageBoxW(
            None,
            &HSTRING::from(text),
            w!("AlderFlow"),
            MB_OK | MB_ICONWARNING,
        );
    }
}

// Keep the leading digit for compatibility with old installers. External paths
// always use a new or matching tab, regardless of the old preference.
// A complete all-off selection must also release this installation's old verbs.
fn setup_options(args: &[OsString]) -> Result<Options, String> {
    let [raw] = args else {
        return Err(crate::tr!("安裝精靈必須提供一組 Windows 整合設定。", "セットアップには Windows 連携設定が必要です。", "Setup must provide a set of Windows integration settings.").into());
    };
    let value = raw.to_str().ok_or(crate::tr!("安裝精靈傳入的 Windows 整合設定編碼無效。", "セットアップから渡された Windows 連携設定の文字コードが無効です。", "The Windows integration settings from setup have an invalid encoding."))?.as_bytes();
    if value.len() != 8
        || !matches!(value[0], b'0'..=b'2')
        || !value[1..].iter().all(|&b| matches!(b, b'0' | b'1'))
    {
        return Err(crate::tr!("安裝精靈傳入的 Windows 整合選項無效。", "セットアップから渡された Windows 連携オプションが無効です。", "Setup supplied invalid Windows integration options.").into());
    }
    Ok(Options {
        folders: value[1] == b'1',
        drives: value[2] == b'1',
        context: value[3] == b'1',
        hotkey: value[4] == b'1',
        startup: value[5] == b'1',
        redirect: value[6] == b'1',
        select: value[7] == b'1',
    })
}

pub fn run() -> Result<(), String> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let verb = args.first().and_then(|s| s.to_str()).unwrap_or("");
    // Setup runs without loading a window or the user's saved preferences.
    if matches!(verb, "--setup-apply" | "--uninstall-restore")
        && let Ok(code) = std::env::var("ALDERFLOW_SETUP_LANGUAGE")
        && let Some(language) = crate::language::Language::from_code(&code)
    {
        language.set_current();
    }
    if crate::storage::portable() && matches!(verb, "--restore" | "--enable-all" | "--background" | "--settings" | "--setup-apply") {
        return Err(crate::tr!("攜帶版不修改 Windows 設定。需要系統整合時請使用安裝版。", "ポータブル版では Windows の設定を変更できません。Windows 連携にはインストール版を使用してください。", "The portable edition cannot change Windows settings. Use the installed edition for Windows integration.").into());
    }
    crate::storage::prepare()?;
    if verb == "--setup-apply" {
        if !crate::storage::installed() || crate::storage::portable() {
            return Err(crate::tr!("只有安裝版能套用安裝精靈的 Windows 整合設定。", "セットアップの Windows 連携設定を適用できるのはインストール版のみです。", "Only the installed edition can apply Windows integration settings from setup.").into());
        }
        let options = setup_options(&args[1..])?;
        reg::apply_from_setup(&options)?;
        host::signal_reload();
        return Ok(());
    }
    if verb == "--uninstall-restore" {
        reg::restore_installed()?;
        host::signal_reload();
        return Ok(());
    }
    if verb == "--restore" || verb == "--enable-all" {
        if verb == "--restore" {
            reg::restore()?;
        } else {
            let opt = Options {
                folders: true,
                drives: true,
                context: true,
                hotkey: true,
                startup: true,
                redirect: true,
                select: true,
            };
            reg::apply(&opt)?;
        }
        host::signal_reload();
        return Ok(());
    }
    let background = verb == "--background";
    if background && !reg::read().resident() {
        return Ok(());
    }
    let first = if background {
        None
    } else if verb == "--settings" {
        Some(Request { settings: true, ..Default::default() })
    } else {
        Some(request(&args)?)
    };
    if let Some((guard, rx)) = host::connect(first)? {
        if background { crate::update::ready(); }
        crate::ui::run(rx);
        shell_window::shutdown();
        drop(guard);
    }
    Ok(())
}

pub fn main_entry() {
    if let Err(e) = run() {
        // A noninteractive caller receives an exit code and the backend's error text.
        if std::env::args_os()
            .nth(1)
            .is_some_and(|v| v == "--enable-all" || v == "--setup-apply")
        {
            eprintln!("{e}");
        } else {
            alert(&e);
        }
        std::process::exit(1);
    }
}
