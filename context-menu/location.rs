//! Shared by the COM command and package activation. Never resolve a bare
//! executable name through Explorer's current directory or PATH.
use std::{
    ffi::{c_void, OsString},
    os::windows::ffi::OsStringExt,
    path::{Component, PathBuf, Prefix},
    ptr::null_mut,
};

#[link(name = "advapi32")]
extern "system" {
    fn RegGetValueW(
        key: isize, subkey: *const u16, name: *const u16, flags: u32,
        kind: *mut u32, data: *mut c_void, size: *mut u32,
    ) -> i32;
}

pub(super) fn setting(key: &str, name: &str) -> Option<OsString> {
    const USER: isize = 0x80000001u32 as i32 as isize;
    const STRING_ONLY: u32 = 0x10000002; // RRF_NOEXPAND | RRF_RT_REG_SZ
    let key: Vec<_> = key.encode_utf16().chain([0]).collect();
    let name: Vec<_> = name.encode_utf16().chain([0]).collect();
    let mut bytes = 0u32;
    let read = |out: *mut c_void, size: &mut u32| unsafe {
        RegGetValueW(USER, key.as_ptr(), name.as_ptr(), STRING_ONLY, null_mut(), out, size)
    };
    if read(null_mut(), &mut bytes) != 0 || !(2..=65536).contains(&bytes) || bytes % 2 != 0 {
        return None;
    }
    let mut buffer = vec![0u16; bytes as usize / 2];
    if read(buffer.as_mut_ptr().cast(), &mut bytes) != 0 || bytes % 2 != 0 {
        return None;
    }
    let words = buffer.get(..bytes as usize / 2)?.strip_suffix(&[0])?;
    if words.is_empty() || words.contains(&0) { return None; }
    Some(OsString::from_wide(words))
}

const INSTALLED: &str = r"Software\AlderFlow\ShellIntegration";
const DEVELOPMENT: &str = r"Software\AlderFlowDev\ShellIntegration";

fn local_launcher(raw: OsString) -> Option<PathBuf> {
    // Accept the same quoted, verbatim and legacy entries as the app and setup.
    let normalized = raw.to_str()?.trim().trim_matches('"').replace('/', "\\");
    let path = PathBuf::from(normalized.strip_prefix(r"\\?\").unwrap_or(&normalized));
    if !path.is_absolute()
        || !matches!(path.components().next(), Some(Component::Prefix(p))
            if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
        || !path.file_name()?.eq_ignore_ascii_case("AlderFlow.exe")
    {
        return None;
    }
    Some(path)
}

// Both the menu state and Invoke must resolve the *same* explicit opt-in.
// Options is a flat object of booleans and one mode digit written by reg.rs.
fn resolve(read: impl Fn(&str, &str) -> Option<OsString>) -> Option<PathBuf> {
    let opted_in = |key| {
        read(key, "Options").is_some_and(|value| {
            let json = value.to_string_lossy();
            let Some(fields) = json.trim().strip_prefix('{').and_then(|s| s.strip_suffix('}')) else {
                return false;
            };
            fields.split(',').any(|field| {
                field.split_once(':').is_some_and(|(name, value)| {
                    name.trim() == "\"context\"" && value.trim() == "true"
                })
            })
        })
    };
    match (opted_in(INSTALLED), opted_in(DEVELOPMENT)) {
        (false, true) => local_launcher(read(DEVELOPMENT, "Owner")?),
        (true, false) => {
            let launcher = local_launcher(read(r"Software\AlderFlow\Install", "Launcher")?)?;
            let owner = local_launcher(read(INSTALLED, "Owner")?)?;
            let same = |other: &std::path::Path| {
                owner.as_os_str().eq_ignore_ascii_case(other.as_os_str())
                    || owner.canonicalize().is_ok_and(|resolved| {
                        other.canonicalize().is_ok_and(|path| path == resolved)
                    })
            };
            (same(&launcher) || same(&launcher.with_file_name(r"app\AlderFlow.exe"))).then_some(launcher)
        }
        // Missing preferences after Restore, or conflicting ownership.
        _ => None,
    }
}

pub(super) fn launcher() -> Option<PathBuf> {
    resolve(setting).filter(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    const APP: &str = r"C:\Programs\AlderFlow\AlderFlow.exe";
    const DEV: &str = r"D:\工作區\target\release\alderflow.exe";
    fn choose(installed: Option<bool>, dev: Option<bool>, owner: &str) -> Option<PathBuf> {
        resolve(|key, name| match (key, name) {
            (INSTALLED, "Options") => installed.map(|on| format!(r#"{{"context":{on}}}"#).into()),
            (DEVELOPMENT, "Options") => dev.map(|on| format!(r#"{{"mode":0, "context": {on}, "select":true}}"#).into()),
            (INSTALLED, "Owner") => Some(APP.into()),
            (DEVELOPMENT, "Owner") => Some(owner.into()),
            (r"Software\AlderFlow\Install", "Launcher") if installed.is_some() => Some(APP.into()),
            _ => None,
        })
    }
    #[test]
    fn standalone_menu_uses_development_owner_without_installation() {
        assert_eq!(choose(None, Some(true), DEV), Some(PathBuf::from(DEV)));
        assert_eq!(choose(Some(false), Some(true), DEV), Some(PathBuf::from(DEV)));
    }
    #[test]
    fn installed_menu_uses_the_outer_launcher() {
        assert_eq!(choose(Some(true), Some(false), DEV), Some(PathBuf::from(APP)));
    }
    #[test]
    fn explicit_disable_restore_and_ambiguous_ownership_hide_command() {
        assert_eq!(choose(None, None, DEV), None);
        assert_eq!(choose(Some(false), None, DEV), None);
        assert_eq!(choose(Some(true), Some(true), DEV), None);
        assert_eq!(choose(None, Some(true), "AlderFlow.exe"), None);
        assert_eq!(choose(None, Some(true), r"C:\Other.exe"), None);
    }
}
