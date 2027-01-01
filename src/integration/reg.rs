//! Per-user Shell integration with a recovery record written ahead of changes.
//! Works on Windows installations where transacted registry access is disabled.
use crate::integration::Options;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use windows::{
    Win32::{
        Foundation::{
            CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS, HANDLE,
            WIN32_ERROR,
        },
        System::Registry::*,
        System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
        UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify},
    },
    core::{HSTRING, PCWSTR},
};

const INSTALLED: &str = r"Software\AlderFlow\ShellIntegration";
const DEVELOPMENT: &str = r"Software\AlderFlowDev\ShellIntegration";

fn state() -> &'static str {
    if crate::storage::installed() { INSTALLED } else { DEVELOPMENT }
}
const CLASSES: &str = r"Software\Classes";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const BACKUP: &str = "BackupV1";
const OPTIONS: &str = "Options";

type Result<T> = std::result::Result<T, String>;

// Preserve even non-string defaults and distinguish an absent value from "".
#[derive(Clone, Serialize, Deserialize, PartialEq)]
struct Value {
    kind: u32,
    data: Vec<u8>,
}

impl Value {
    fn string(s: &str) -> Self {
        Self {
            kind: REG_SZ.0,
            data: s
                .encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect(),
        }
    }

    fn text(&self) -> Option<String> {
        if self.kind != REG_SZ.0 || self.data.len() % 2 != 0 {
            return None;
        }
        let words = self
            .data
            .chunks_exact(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .take_while(|&c| c != 0)
            .collect::<Vec<_>>();
        String::from_utf16(&words).ok()
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Saved {
    before: Option<Value>,
    installed: Value,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Backup {
    values: BTreeMap<String, Saved>,
    created_keys: BTreeSet<String>,
}

fn status(code: WIN32_ERROR, path: &str) -> Result<()> {
    if code == ERROR_SUCCESS {
        return Ok(());
    }
    let error = std::io::Error::from_raw_os_error(code.0 as i32);
    Err(crate::tf!(
        r"無法存取 HKCU\{path}（{error}）",
        r"HKCU\{path} にアクセスできません（{error}）。",
        r"Cannot access HKCU\{path}. {error}"
    ))
}

// Update only the uninstall entry belonging to this installed core.
pub(crate) fn record_version(exe: &std::path::Path) {
    const INSTALL: &str = r"Software\AlderFlow\Install";
    const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\AlderFlow";
    let Some(root) = exe.parent().and_then(|app| app.parent()) else { return };
    let matches = |key: &str, name: &str, path: &std::path::Path| {
        Key::get(key, name).ok().flatten().and_then(|v| v.text())
            .is_some_and(|s| path.as_os_str().eq_ignore_ascii_case(std::ffi::OsStr::new(&s)))
    };
    if matches(INSTALL, "Launcher", &root.join("AlderFlow.exe"))
        && matches(UNINSTALL, "InstallLocation", root)
    {
        let _ = Key::put(UNINSTALL, "DisplayVersion", Some(&Value::string(env!("CARGO_PKG_VERSION"))));
    }
}

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

impl Key {
    fn open(path: &str, access: REG_SAM_FLAGS) -> Result<Option<Self>> {
        let subkey = HSTRING::from(path);
        let mut key = HKEY::default();
        let code = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &subkey, None, access, &mut key) };
        if code == ERROR_FILE_NOT_FOUND || code == ERROR_PATH_NOT_FOUND {
            return Ok(None);
        }
        status(code, path)?;
        Ok(Some(Self(key)))
    }

    fn get(path: &str, name: &str) -> Result<Option<Value>> {
        let Some(key) = Self::open(path, KEY_QUERY_VALUE)? else {
            return Ok(None);
        };
        let name = HSTRING::from(name);
        let mut size = 0;
        let mut kind = REG_VALUE_TYPE::default();
        let code = unsafe { RegQueryValueExW(key.0, &name, None, None, None, Some(&mut size)) };
        if code == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        status(code, path)?;
        let mut data = vec![0; size as usize];
        status(
            unsafe {
                RegQueryValueExW(
                    key.0,
                    &name,
                    None,
                    Some(&mut kind),
                    Some(data.as_mut_ptr()),
                    Some(&mut size),
                )
            },
            path,
        )?;
        data.truncate(size as usize);
        Ok(Some(Value { kind: kind.0, data }))
    }

    fn put(path: &str, name: &str, value: Option<&Value>) -> Result<()> {
        let name = HSTRING::from(name);
        let Some(value) = value else {
            let Some(key) = Self::open(path, KEY_SET_VALUE)? else {
                return Ok(());
            };
            let code = unsafe { RegDeleteValueW(key.0, &name) };
            if code == ERROR_FILE_NOT_FOUND {
                return Ok(());
            }
            return status(code, path);
        };
        let mut raw = HKEY::default();
        status(
            unsafe {
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    &HSTRING::from(path),
                    None,
                    PCWSTR::null(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_SET_VALUE,
                    None,
                    &mut raw,
                    None,
                )
            },
            path,
        )?;
        let key = Self(raw);
        status(
            unsafe {
                RegSetValueExW(
                    key.0,
                    &name,
                    None,
                    REG_VALUE_TYPE(value.kind),
                    Some(&value.data),
                )
            },
            path,
        )
    }

    fn remove_if_empty(path: &str) -> Result<()> {
        let Some(key) = Self::open(path, KEY_QUERY_VALUE)? else {
            return Ok(());
        };
        let (mut children, mut values) = (0, 0);
        status(
            unsafe {
                RegQueryInfoKeyW(
                    key.0,
                    None,
                    None,
                    None,
                    Some(&mut children),
                    None,
                    None,
                    Some(&mut values),
                    None,
                    None,
                    None,
                    None,
                )
            },
            path,
        )?;
        drop(key);
        if children == 0 && values == 0 {
            status(
                unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, &HSTRING::from(path)) },
                path,
            )?;
        }
        Ok(())
    }
}

// Shell launches go through the static runtime checker of an installed build.
// Standalone development builds still point directly at their own executable.
fn entry_path() -> Result<std::path::PathBuf> {
    let path = std::env::current_exe().map_err(|e| crate::tf!("無法取得程式路徑（{e}）", "プログラムのパスを取得できません（{e}）。", "Cannot determine the application path. {e}"))?;
    if crate::storage::installed() {
        let root = path.parent().and_then(|d| d.parent()).ok_or(crate::tr!("無法取得安裝位置", "インストール先を取得できません。", "Cannot find the installation folder."))?;
        return Ok(root.join("AlderFlow.exe"));
    }
    Ok(path)
}

fn owner_path(raw: &str) -> std::path::PathBuf {
    let path = raw.trim().trim_matches('"').replace('/', "\\");
    std::path::PathBuf::from(path.strip_prefix(r"\\?\").unwrap_or(&path))
}

fn local_exe(path: &std::path::Path) -> bool {
    use std::path::{Component, Prefix};
    path.is_absolute()
        && matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
        && path.file_name().is_some_and(|s| s.eq_ignore_ascii_case(std::ffi::OsStr::new("AlderFlow.exe")))
}

fn matches_entry(path: &std::path::Path) -> Result<bool> {
    let entry = entry_path()?;
    let matches = |p: &std::path::Path| {
        path.as_os_str().eq_ignore_ascii_case(p.as_os_str())
            || (local_exe(path) && path.canonicalize().ok().is_some_and(|resolved| {
                p.canonicalize().is_ok_and(|actual| actual == resolved)
            }))
    };
    if matches(&entry) {
        return Ok(true);
    }
    // Older builds recorded the inner executable instead of the launcher.
    Ok(crate::storage::installed() && matches(&entry.with_file_name(r"app\AlderFlow.exe")))
}

fn owns_settings() -> Result<bool> {
    match Key::get(state(), "Owner")? {
        Some(owner) => match owner.text() {
            Some(raw) => matches_entry(&owner_path(&raw)),
            None => Ok(false),
        },
        None => Ok(Key::get(state(), BACKUP)?.is_none() && Key::get(state(), OPTIONS)?.is_none()),
    }
}

fn owner_conflict() -> Result<String> {
    let owner = Key::get(state(), "Owner")?.and_then(|v| v.text());
    Ok(match owner.filter(|s| !s.trim().is_empty()) {
        Some(path) => crate::tf!(
            "Windows 整合仍由其他位置管理。\n{path}\n\n請在該版本的「Windows 整合」按「還原整合前的設定」。",
            "別の場所にある AlderFlow が Windows 連携を管理しています。\n{path}\n\nそちらの「Windows 連携」で設定を元に戻してください。",
            "Windows integration is managed by another copy of AlderFlow.\n{path}\n\nOpen Windows integration in that copy and restore the previous settings."
        ),
        None => crate::tr!("舊版的 Windows 整合紀錄沒有程式位置，無法確認還原備份的歸屬。已保留原有設定。", "以前の Windows 連携にパスがなく、復元先を確認できません。元の設定を保持しました。", "An older Windows integration record has no application path. The existing settings were kept because backup ownership could not be determined.").into(),
    })
}

// Both setup and removal must be running the registered installed copy.
// Verify under the integration mutex before staging any registry writes.
fn require_registered_launcher() -> Result<()> {
    let launcher = Key::get(r"Software\AlderFlow\Install", "Launcher")?
        .and_then(|v| v.text())
        .ok_or(crate::tr!("找不到本次安裝登記的 AlderFlow 啟動器。", "登録された AlderFlow ランチャーが見つかりません。", "The registered AlderFlow launcher could not be found."))?;
    if !matches_entry(&owner_path(&launcher))? {
        return Err(crate::tf!(
            "安裝登記的位置與目前啟動器不符。\n登記位置：{launcher}\n目前位置：{}",
            "ランチャーの場所が登録先と一致しません。\n登録先：{launcher}\n現在の場所：{}",
            "The launcher location does not match the installation record.\nRegistered location: {launcher}\nCurrent location: {}",
            entry_path()?.display()
        ));
    }
    Ok(())
}

// Only setup may migrate an unowned pre-split profile.
fn require_setup_launcher() -> Result<()> {
    require_registered_launcher()?;
    if let Some(owner) = Key::get(state(), "Owner")? {
        let raw = owner.text().ok_or(crate::tr!("舊版整合的程式位置格式無效，已保留原有設定。", "以前の連携パスが無効です。元の設定を保持しました。", "The previous integration path is invalid. Existing settings were kept."))?;
        if !raw.trim().is_empty() {
            let path = owner_path(&raw);
            if !local_exe(&path) || !matches!(path.try_exists(), Ok(false)) {
                return Err(owner_conflict()?);
            }
        }
    }
    Ok(())
}

// Compare the executable name and verb, not the old installation directory.
// An unrecognized handler under an AlderFlow verb must never be overwritten.
fn legacy_command(path: &str, value: &Value) -> bool {
    let Some(command) = value.text() else { return false };
    let Some((exe, args)) = command.trim().rsplit_once(" --") else { return false };
    let exe = owner_path(exe);
    if !exe.is_absolute() || !exe.file_name().is_some_and(|name| {
        ["AlderFlow.exe", "AlderFiles.exe"].iter().any(|n| name.eq_ignore_ascii_case(std::ffi::OsStr::new(n)))
    }) {
        return false;
    }
    if path == RUN {
        args == "background"
    } else if path.ends_with(r"\AlderFlow.Open\command") {
        matches!(args, r#"open "%1""# | r#"open "%1\.""# | r#"open "%V""# | r#"open "%V\.""#)
    } else if path.ends_with(r"\AlderFlow.Locate\command") {
        matches!(args, r#"select "%1""# | r#"shortcut "%1""#)
    } else {
        false
    }
}

fn uses_shell(o: &Options) -> bool {
    o.folders || o.drives || o.context || o.resident()
}

// The profiles are separate, but Windows has one default verb, hotkey and
// login entry per user. Hold the shared integration mutex during this check.
fn check_other_profile() -> Result<()> {
    let (other, name) = if crate::storage::installed() {
        (DEVELOPMENT, crate::tr!("開發版", "ローカル版", "local build"))
    } else {
        (INSTALLED, crate::tr!("安裝版", "インストール版", "installed build"))
    };
    let active = Key::get(other, OPTIONS)?.is_some_and(|v| {
        v.text()
            .and_then(|s| serde_json::from_str::<Options>(&s).ok())
            .is_none_or(|o| uses_shell(&o))
    });
    if active || Key::get(other, BACKUP)?.is_some() {
        return Err(crate::tf!("AlderFlow {name}已啟用 Windows 整合。請先在{name}按「還原整合前的設定」，再於此版本啟用。", "AlderFlow の{name}で Windows 連携が有効です。先に{name}で設定を元に戻してください。", "Windows integration is active in the AlderFlow {name}. Restore the previous settings in the {name} first."
        ));
    }
    Ok(())
}

pub fn read() -> Options {
    if crate::storage::portable() || !owns_settings().unwrap_or(false) {
        return Options::default();
    }
    Key::get(state(), OPTIONS)
        .ok()
        .flatten()
        .and_then(|v| v.text())
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default()
}

struct Change {
    path: String,
    name: String,
    old: Option<Value>,
    new: Option<Value>,
}

struct Edits {
    changes: Vec<Change>,
    original: Backup,
    old_record: Option<Value>,
    backup: Backup,
    known: BTreeSet<String>,
    active: BTreeSet<String>,
    shell_changed: bool,
    migrate_legacy: bool,
}

impl Edits {
    fn load() -> Result<Self> {
        let old_record = Key::get(state(), BACKUP)?;
        let backup: Backup = match old_record.as_ref() {
            None => Backup::default(),
            Some(value) if value.kind == REG_BINARY.0 => serde_json::from_slice(&value.data)
                .map_err(|e| crate::tf!("無法讀取 Shell 備份，已取消變更（{e}）", "シェルのバックアップを読み取れないため、変更を中止しました（{e}）。", "Cannot read the shell backup. Changes cancelled. {e}"))?,
            Some(_) => return Err(crate::tr!("Shell 備份格式錯誤，已取消變更", "シェルのバックアップ形式が無効です。変更を中止しました。", "Invalid shell backup. Changes cancelled.").into()),
        };
        Ok(Self {
            changes: Vec::new(),
            original: backup.clone(),
            old_record,
            backup,
            known: BTreeSet::new(),
            active: BTreeSet::new(),
            shell_changed: false,
            migrate_legacy: false,
        })
    }

    // Only paths built below are eligible for cleanup. Never follow key names
    // supplied by the backup, and never remove a pre-existing or nonempty key.
    fn track(&mut self, mut path: &str, enabled: bool) -> Result<()> {
        while path != CLASSES {
            self.known.insert(path.to_owned());
            if enabled
                && self.active.insert(path.to_owned())
                && Key::open(path, KEY_QUERY_VALUE)?.is_none()
            {
                self.backup.created_keys.insert(path.to_owned());
            }
            if path == RUN {
                break;
            }
            let Some((parent, _)) = path.rsplit_once('\\') else {
                break;
            };
            path = parent;
        }
        Ok(())
    }

    fn set(&mut self, path: &str, name: &str, wanted: Option<&str>) -> Result<()> {
        self.track(path, wanted.is_some())?;
        let id = format!("{path}|{name}");
        let saved = self.backup.values.remove(&id);
        if saved.is_none() && wanted.is_none() {
            return Ok(());
        }
        let current = Key::get(path, name)?;
        // Reconcile each known value separately. A previous reset may already
        // have removed some commands, while other entries still need their
        // original rollback values. The old journal remains intact in original.
        let saved = if self.migrate_legacy {
            if (path == RUN || path.ends_with(r"\command"))
                && current.as_ref().is_some_and(|v| !legacy_command(path, v))
            {
                if wanted.is_some() {
                    return Err(crate::tf!(
                        "另一個程式正在使用 AlderFlow 的整合命令，已保留原有設定。\nHKCU\\{path} {name}",
                        "別のアプリが AlderFlow の連携コマンドを使用中です。元の設定を保持しました。\nHKCU\\{path} {name}",
                        "Another app is using the AlderFlow integration command. Existing settings were kept.\nHKCU\\{path} {name}"
                    ));
                }
                return Ok(());
            }
            // A value restored or changed since the old install is the new
            // baseline. An unchanged value keeps its pre-AlderFlow backup.
            saved.filter(|old| current.as_ref() == Some(&old.installed))
        } else {
            saved
        };
        if let Some(old) = &saved {
            if current.as_ref() != Some(&old.installed) {
                // Another application changed this value. Disabling releases
                // ownership without reverting their change. An unrelated Apply
                // must not silently reclaim it either.
                if wanted.is_some() {
                    return Err(crate::tf!(
                        r"HKCU\{path} 已由其他程式變更，請先關閉並套用對應的整合選項",
                        r"別のアプリが HKCU\{path} を変更しました。該当する連携オプションをオフにして設定を適用してください。",
                        r"Another app changed HKCU\{path}. Turn off the corresponding integration option and apply the change first."
                    ));
                }
                return Ok(());
            }
        }
        if let Some(text) = wanted {
            let installed = Value::string(text);
            if current.as_ref() != Some(&installed) {
                self.changes.push(Change {
                    path: path.into(),
                    name: name.into(),
                    old: current.clone(),
                    new: Some(installed.clone()),
                });
                self.shell_changed |= path != RUN;
            }
            let before = match saved {
                Some(old) => old.before,
                None => current,
            };
            self.backup.values.insert(id, Saved { before, installed });
        } else if let Some(old) = saved {
            if old.before != current {
                self.changes.push(Change {
                    path: path.into(),
                    name: name.into(),
                    old: current,
                    new: old.before,
                });
                self.shell_changed |= path != RUN;
            }
        }
        Ok(())
    }

    fn verb(
        &mut self,
        class: &str,
        id: &str,
        title: &str,
        command: Option<&str>,
        as_default: bool,
        filter: Option<&str>,
    ) -> Result<()> {
        let shell = format!(r"{CLASSES}\{class}\shell");
        let verb = format!(r"{shell}\{id}");
        let action = format!(r"{verb}\command");
        if command.is_some() {
            // Reject a foreign command implementation attached to our verb.
            for (key, name) in [
                (&verb, "ExplorerCommandHandler"),
                (&action, "DelegateExecute"),
            ] {
                if Key::get(key, name)?.is_some() {
                    return Err(crate::tf!(
                        r"HKCU\{key} 已有其他處理程式，已取消變更",
                        r"HKCU\{key} には別のハンドラーが登録されているため、変更を中止しました。",
                        r"Another handler is already registered at HKCU\{key}. Changes cancelled."
                    ));
                }
            }
        }
        self.set(&verb, "", command.map(|_| title))?;
        self.set(
            &verb,
            "NeverDefault",
            command.filter(|_| !as_default).map(|_| ""),
        )?;
        self.set(&verb, "AppliesTo", command.and(filter))?;
        self.set(&action, "", command)?;
        if matches!(class, "Directory" | "Drive") {
            self.set(&shell, "", as_default.then_some(id))?;
        }
        Ok(())
    }

    fn configure(&mut self, next: Option<&Options>) -> Result<()> {
        let folders = next.is_some_and(|o| o.folders);
        let drives = next.is_some_and(|o| o.drives);
        let context = next.is_some_and(|o| o.context);
        let startup = next.is_some_and(|o| o.startup);
        // Emergency restore must also work after the executable was moved.
        let exe = if folders || drives || context || startup {
            let path = entry_path()?;
            let path = path.to_str().ok_or(crate::tr!("程式路徑無法轉換成 Windows 命令列", "プログラムのパスを Windows のコマンドラインに変換できません。", "Cannot convert the application path to a Windows command line."))?;
            format!(r#""{path}""#)
        } else {
            String::new()
        };
        let start = format!("{exe} --background");
        if startup && start.encode_utf16().count() > 260 {
            return Err(crate::tr!("登入啟動命令超過 Windows Run 的 260 字元限制，請縮短程式路徑", "起動コマンドが 260 文字を超えています。パスを短くしてください。", "Startup command exceeds the Windows Run limit of 260 characters. Shorten the application path.").into());
        }
        self.set(RUN, "AlderFlow", startup.then_some(start.as_str()))?;

        // Use a single named verb for double-click and the explicit menu item.
        // Do not replace Folder, open, explore, DelegateExecute or any CLSID.
        // A trailing backslash would escape the closing quote for a drive root.
        for (class, default, arg) in [("Directory", folders, "%1"), ("Drive", drives, r"%1\.")] {
            let cmd = format!(r#"{exe} --open "{arg}""#);
            self.verb(
                class,
                "AlderFlow.Open",
                crate::tr!("使用 AlderFlow 開啟", "AlderFlow で開く", "Open with AlderFlow"),
                (default || context).then_some(cmd.as_str()),
                default,
                None,
            )?;
        }
        let cmd = format!(r#"{exe} --open "%V\.""#);
        self.verb(
            r"Directory\Background",
            "AlderFlow.Open",
            crate::tr!("使用 AlderFlow 開啟此資料夾", "このフォルダーを AlderFlow で開く", "Open this folder with AlderFlow"),
            context.then_some(cmd.as_str()),
            false,
            None,
        )?;

        // The extension-specific verb takes precedence over the wildcard.
        // Explicitly filter links out of the wildcard menu as well.
        let cmd = format!(r#"{exe} --select "%1""#);
        self.verb(
            "*",
            "AlderFlow.Locate",
            crate::tr!("在 AlderFlow 中顯示檔案位置", "AlderFlow でファイルの場所を開く", "Show file location in AlderFlow"),
            context.then_some(cmd.as_str()),
            false,
            Some(r#"NOT System.FileExtension:=".lnk""#),
        )?;
        let cmd = format!(r#"{exe} --shortcut "%1""#);
        self.verb(
            r"SystemFileAssociations\.lnk",
            "AlderFlow.Locate",
            crate::tr!("在 AlderFlow 中顯示目標位置", "AlderFlow でリンク先を開く", "Show shortcut target in AlderFlow"),
            context.then_some(cmd.as_str()),
            false,
            None,
        )?;
        Ok(())
    }

    fn finish(mut self, next: Option<&Options>) -> Result<bool> {
        fn encode(b: &Backup) -> Result<Option<Value>> {
            if b.values.is_empty() {
                return Ok(None);
            }
            Ok(Some(Value {
                kind: REG_BINARY.0,
                data: serde_json::to_vec(b).map_err(|e| e.to_string())?,
            }))
        }
        let mut recovery = self.original.clone();
        recovery.values.extend(self.backup.values.clone());
        recovery
            .created_keys
            .extend(self.backup.created_keys.iter().cloned());
        let mut remove = Vec::new();
        for path in self.known.iter().rev() {
            if !self.active.contains(path) && self.backup.created_keys.remove(path) {
                remove.push(path.clone());
            }
        }
        let recovery = encode(&recovery)?;
        let final_record = encode(&self.backup)?;
        let prefs = next
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| e.to_string())?
            .map(|v| Value::string(&v));
        let old_owner = Key::get(state(), "Owner")?;
        let owner = match next {
            Some(_) => Some(Value::string(entry_path()?.to_str().ok_or(crate::tr!("程式路徑無法轉換成 Windows 命令列", "プログラムのパスを Windows のコマンドラインに変換できません。", "Cannot convert the application path to a Windows command line."))?)),
            None => None,
        };
        if old_owner != owner {
            self.changes.push(Change {
                path: state().into(), name: "Owner".into(), old: old_owner, new: owner,
            });
        }
        let old_prefs = Key::get(state(), OPTIONS)?;
        if old_prefs != prefs {
            self.changes.push(Change {
                path: state().into(),
                name: OPTIONS.into(),
                old: old_prefs,
                new: prefs,
            });
        }
        // No Shell change is applied until every requested value has been
        // prepared and the recovery data is available in this user's hive.
        if recovery != self.old_record {
            Key::put(state(), BACKUP, recovery.as_ref())?;
        }
        let mut applied = 0;
        let result = (|| -> Result<()> {
            for c in &self.changes {
                Key::put(&c.path, &c.name, c.new.as_ref())?;
                applied += 1;
            }
            for path in &remove {
                Key::remove_if_empty(path)?;
            }
            if final_record != recovery {
                Key::put(state(), BACKUP, final_record.as_ref())?;
            }
            Ok(())
        })();
        if let Err(reason) = result {
            let mut errors = Vec::new();
            for c in self.changes[..applied].iter().rev() {
                if let Err(e) = Key::put(&c.path, &c.name, c.old.as_ref()) {
                    errors.push(e);
                }
            }
            for path in self.known.iter().rev() {
                if self.backup.created_keys.contains(path)
                    && !self.original.created_keys.contains(path)
                {
                    if let Err(e) = Key::remove_if_empty(path) {
                        errors.push(e);
                    }
                }
            }
            if errors.is_empty() && recovery != self.old_record {
                if let Err(e) = Key::put(state(), BACKUP, self.old_record.as_ref()) {
                    errors.push(e);
                }
            }
            if errors.is_empty() {
                return Err(crate::tf!("{reason}，已回復本次變更。", "{reason} 今回の変更を元に戻しました。", "{reason} Changes rolled back."));
            }
            return Err(crate::tf!("{reason}，部分項目未能回復，已保留復原資料。{}", "{reason} 一部の変更を元に戻せないため、復元データを保持しました。{}", "{reason} Some changes could not be reversed. Recovery data was kept. {}",
                errors.join(crate::tr!("、", "、", ", "))
            ));
        }
        Ok(self.shell_changed)
    }
}

// Applying in the UI and restoring from another invocation must not interleave.
struct Guard(HANDLE);
impl Drop for Guard {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

#[derive(Clone, Copy)]
enum Source {
    Application,
    Setup,
    Uninstall,
}

fn update(mut next: Option<&Options>, source: Source) -> Result<()> {
    if crate::storage::portable() {
        return Err(crate::tr!("攜帶版不修改 Windows 整合設定。", "ポータブル版では Windows 連携設定を変更しません。", "The portable version leaves Windows integration unchanged.").into());
    }
    let handle = unsafe {
        CreateMutexW(
            None,
            false,
            windows::core::w!("Local\\AlderFlow.Integration.Settings"),
        )
    }
    .map_err(|e| e.to_string())?;
    let code = unsafe { WaitForSingleObject(handle, 3000) }.0;
    if code != 0 && code != 128 {
        unsafe {
            let _ = CloseHandle(handle);
        }
        return Err(crate::tr!("其他視窗正在調整 Windows 整合設定，請稍後再試。", "別のウィンドウで Windows 連携を変更中です。後でもう一度お試しください。", "Another window is updating Windows integration. Try again later.").into());
    }
    let lock = Guard(handle);
    if matches!(source, Source::Uninstall) {
        require_registered_launcher()?;
    }
    let owned = owns_settings()?;
    let from_setup = matches!(source, Source::Setup);
    let independent = from_setup && next == Some(&Options::default());
    if independent {
        // A clean install must not create a journal or take over another copy.
        // Changing our own installation to independent mode restores its changes.
        if !owned || Key::get(state(), "Owner")?.is_none() {
            return Ok(());
        }
        next = None;
    }
    if !owned {
        match source {
            Source::Uninstall => return Ok(()),
            Source::Application => return Err(owner_conflict()?),
            Source::Setup => {}
        }
    }
    if next.is_some_and(uses_shell) {
        check_other_profile()?;
    }
    let mut edits = Edits::load()?;
    if !owned {
        require_setup_launcher()?;
        edits.migrate_legacy = true;
    }
    edits.configure(next)?;
    let notify = edits.finish(next)?;
    drop(lock);
    if notify {
        unsafe {
            SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
        }
    }
    Ok(())
}

pub fn apply(next: &Options) -> Result<()> {
    update(Some(next), Source::Application)
}

pub fn apply_from_setup(next: &Options) -> Result<()> {
    update(Some(next), Source::Setup)
}

pub fn restore() -> Result<()> {
    update(None, Source::Application)
}

pub fn restore_installed() -> Result<()> {
    if !crate::storage::installed() || crate::storage::portable() {
        return Err(crate::tr!(
            "只有安裝版能在解除安裝時還原 Windows 整合。",
            "アンインストール時に Windows 連携を元に戻せるのはインストール版のみです。",
            "Only the installed edition can restore Windows integration during uninstall."
        ).into());
    }
    update(None, Source::Uninstall)
}
