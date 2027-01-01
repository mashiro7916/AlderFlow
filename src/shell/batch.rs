use crate::model::{Entry, validate_name};
use std::{
    collections::{HashMap, HashSet},
    ffi::{OsStr, OsString},
    fs, io,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
};
use windows::{Win32::Storage::FileSystem::MoveFileW, core::PCWSTR};

#[derive(Clone, Default)]
pub struct Rule {
    pub find: String,
    pub replace: String,
    pub prefix: String,
    pub suffix: String,
    pub numbering: bool,
    pub start: u32,
    pub digits: u32,
    pub date: bool,
}

#[derive(Clone)]
pub struct Change {
    pub source: PathBuf,
    pub name: String,
    pub issue: Option<String>,
    pub changed: bool,
}

// These keys are only for conservative conflict detection. Always pass the
// original OsStr to Windows, never the case-folded display string.
fn key(path: &Path) -> String {
    path.as_os_str()
        .to_string_lossy()
        .replace('/', "\\")
        .to_uppercase()
}

fn mark(changes: &mut [Change], i: usize, message: &str) {
    changes[i].issue.get_or_insert_with(|| message.to_owned());
}

fn check_batch(changes: &mut [Change]) {
    let mut sources = HashMap::with_capacity(changes.len());
    let mut targets = HashMap::with_capacity(changes.len());
    for i in 0..changes.len() {
        if let Some(previous) = sources.insert(key(&changes[i].source), i) {
            mark(changes, previous, crate::tr!(
                "來源項目重複或僅大小寫不同",
                "元の項目が重複しているか、大文字と小文字だけが異なります",
                "Source items are identical or differ only by case"
            ));
            mark(changes, i, crate::tr!(
                "來源項目重複或僅大小寫不同",
                "元の項目が重複しているか、大文字と小文字だけが異なります",
                "Source items are identical or differ only by case"
            ));
        }
    }

    for i in 0..changes.len() {
        if let Err(reason) = validate_name(&changes[i].name) {
            mark(changes, i, &reason);
            continue;
        }
        let target = key(&changes[i].source.with_file_name(&changes[i].name));
        if let Some(previous) = targets.insert(target.clone(), i) {
            mark(changes, previous, crate::tr!(
                "同一資料夾內有重複的目標名稱",
                "同じフォルダー内で変更後の名前が重複しています",
                "Duplicate target names in the same folder"
            ));
            mark(changes, i, crate::tr!(
                "同一資料夾內有重複的目標名稱",
                "同じフォルダー内で変更後の名前が重複しています",
                "Duplicate target names in the same folder"
            ));
        }
        if !changes[i].changed {
            continue;
        }
        if let Some(&other) = sources.get(&target) {
            if other != i && changes[other].changed {
                mark(
                    changes,
                    i,
                    crate::tr!(
                        "目標是另一個來源，請分批改名，避免連鎖或循環改名",
                        "変更先が別の変更元と重複しています。連鎖や循環を避けるため、分けて変更してください",
                        "A target is also a source. Rename in separate batches to avoid chains or cycles."
                    ),
                );
            }
        }
        let parent = changes[i]
            .source
            .ancestors()
            .skip(1)
            .filter_map(|ancestor| sources.get(&key(ancestor)).copied())
            .find(|&index| changes[index].changed);
        if let Some(parent) = parent {
            mark(changes, parent, crate::tr!(
                "請分開重新命名資料夾及其內容",
                "フォルダーとその中の項目は別々に名前を変更してください",
                "Rename the folder and its contents separately"
            ));
            mark(changes, i, crate::tr!(
                "請分開重新命名資料夾及其內容",
                "フォルダーとその中の項目は別々に名前を変更してください",
                "Rename the folder and its contents separately"
            ));
        }
    }
}

pub fn plan(items: &[Entry], rule: &Rule) -> Vec<Change> {
    let mut changes: Vec<_> = items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            // A leading dot by itself is part of a filename, not an extension.
            let (stem, extension) = match item.name.rfind('.') {
                Some(split) if !item.dir && split > 0 => item.name.split_at(split),
                _ => (item.name.as_str(), ""),
            };
            let mut issue = None;
            if item.path.file_name().and_then(OsStr::to_str) != Some(item.name.as_str()) {
                issue = Some(crate::tr!(
                    "無法完整辨識原始檔名，請單獨處理",
                    "元のファイル名を正しく読み取れません。個別に処理してください",
                    "Can’t read the full original name. Rename this item separately."
                ).to_owned());
            }
            let mut name = String::new();
            if rule.date {
                match item.date.split_whitespace().next() {
                    Some(date) => {
                        name.push_str(&date.replace('/', "-"));
                        name.push('_');
                    }
                    None => issue = Some(crate::tr!("無法取得修改日期", "更新日を取得できません", "Date modified is unavailable").into()),
                }
            }
            name.push_str(&rule.prefix);
            if rule.find.is_empty() {
                name.push_str(stem);
            } else {
                name.push_str(&stem.replace(&rule.find, &rule.replace));
            }
            name.push_str(&rule.suffix);
            if rule.numbering {
                if rule.digits > 255 {
                    issue = Some(crate::tr!(
                        "序號位數超過檔名上限",
                        "連番の桁数がファイル名の長さの上限を超えています",
                        "Sequence digits exceed the file name length limit"
                    ).into());
                } else {
                    let number = u64::from(rule.start) + index as u64;
                    let width = rule.digits as usize;
                    name.push_str(&format!("_{number:0width$}"));
                }
            }
            name.push_str(extension);
            Change {
                source: item.path.clone(),
                changed: name != item.name,
                name,
                issue,
            }
        })
        .collect();
    check_batch(&mut changes);
    changes
}

// On a case-insensitive volume an existing target can be the source itself.
// Inspect the directory's exact spellings once to distinguish this from two
// different names in a case-sensitive directory. Do not follow symlinks.
fn check_target(
    change: &Change,
    spellings: &mut HashMap<PathBuf, HashSet<OsString>>,
) -> Result<(), String> {
    fs::symlink_metadata(&change.source).map_err(|err| crate::tf!(
        "無法存取來源：{err}",
        "元の項目にアクセスできません。{err}",
        "Can’t access the source. {err}"
    ))?;
    let target = change.source.with_file_name(&change.name);
    match fs::symlink_metadata(&target) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(crate::tf!(
            "無法確認目標是否存在：{err}",
            "変更先がすでに存在するか確認できません。{err}",
            "Couldn’t check whether the target exists. {err}"
        )),
        Ok(_) => {}
    }
    if key(&target) == key(&change.source) {
        let parent = change.source.parent().ok_or(crate::tr!(
            "找不到上層資料夾",
            "親フォルダーが見つかりません",
            "Parent folder not found"
        ))?;
        if !spellings.contains_key(parent) {
            let entries = fs::read_dir(parent).map_err(|err| crate::tf!(
                "無法讀取資料夾：{err}",
                "フォルダーを読み取れません。{err}",
                "Can’t read the folder. {err}"
            ))?;
            let names = entries
                .map(|entry| entry.map(|e| e.file_name()))
                .collect::<io::Result<HashSet<_>>>()
                .map_err(|err| crate::tf!(
                    "無法確認檔名大小寫：{err}",
                    "ファイル名の大文字と小文字を確認できません。{err}",
                    "Couldn’t check file name capitalization. {err}"
                ))?;
            spellings.insert(parent.to_path_buf(), names);
        }
        let names = &spellings[parent];
        if change
            .source
            .file_name()
            .is_some_and(|name| names.contains(name))
            && !names.contains(OsStr::new(&change.name))
        {
            return Ok(());
        }
    }
    Err(crate::tf!("「{}」已存在，不能覆寫", "「{}」はすでに存在するため上書きできません", "“{}” already exists and can’t be overwritten", change.name))
}

fn move_without_replacing(source: &Path, target: &Path) -> windows::core::Result<()> {
    let wide = |path: &Path| -> Vec<u16> {
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    };
    let from = wide(source);
    let to = wide(target);
    // MoveFileW also refuses collisions created after the preflight check.
    // Both UTF-16 buffers remain alive until the synchronous call returns.
    unsafe { MoveFileW(PCWSTR(from.as_ptr()), PCWSTR(to.as_ptr())) }
}

pub fn apply(
    changes: &mut [Change],
    progress: &super::FileProgress,
    mut completed: impl FnMut(&Change, &Path),
) -> Result<String, String> {
    check_batch(changes);
    let mut spellings = HashMap::new();
    for change in changes.iter_mut() {
        if change.changed && change.issue.is_none() {
            change.issue = check_target(change, &mut spellings).err();
        }
    }

    let mut issues = changes
        .iter()
        .filter_map(|c| c.issue.as_deref().map(|issue| (&c.source, issue)));
    if let Some((source, issue)) = issues.next() {
        let count = 1 + issues.count();
        return Err(crate::tf!(
            "未重新命名任何項目，共 {count} 項有問題。{}：{issue}",
            "名前は変更されませんでした。{count} 件に問題があります。{}（{issue}）",
            "No items were renamed. Issues found ({count}). {} — {issue}",
            source.display()
        ));
    }

    let total = changes.iter().filter(|change| change.changed).count();
    if total == 0 {
        return Ok(crate::tr!("沒有需要重新命名的項目", "名前を変更する項目はありません", "No items need renaming").into());
    }
    for (done, change) in changes.iter().filter(|change| change.changed).enumerate() {
        let target = change.source.with_file_name(&change.name);
        progress.validate_path(&change.source)?;
        if let Err(err) = move_without_replacing(&change.source, &target) {
            return Err(crate::tf!(
                "已重新命名 {done} 項，1 項失敗，另有 {} 項未執行。{} → {}：{err}",
                "{done} 件を変更し、1 件失敗、{} 件は未処理です。{} → {}（{err}）",
                "Renamed {done} · Failed 1 · Unprocessed {}. {} → {} — {err}",
                total - done - 1,
                change.source.display(),
                change.name,
            ));
        }
        completed(change, &target);
    }
    Ok(crate::tf!(
        "已重新命名 {total} 項，{} 項維持原名",
        "{total} 件を変更し、{} 件は元の名前を維持しました",
        "Renamed {total} · Unchanged {}",
        changes.len() - total
    ))
}
