//! Copy selected flat-view files under a fresh, independently undoable tree.
use super::{FileProgress, Job, events, execute_with_tree, item};
use crate::history::{Effect, Kind, undo::Created};
use std::{
    cell::RefCell,
    rc::Rc,
    collections::HashMap,
    ffi::OsStr,
    fs,
    io::ErrorKind,
    os::windows::fs::MetadataExt,
    path::{Component, Path, PathBuf},
    sync::Arc,
};
use windows::Win32::{Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT, UI::Shell::IShellItem};

fn new_root(root: &Path, dest: &Path) -> Result<PathBuf, String> {
    let stem = root.file_name().unwrap_or(OsStr::new("Files"));
    for index in 1..=10000 {
        let mut name = stem.to_os_string();
        if index > 1 {
            name.push(format!(" ({index})"));
        }
        let output = dest.join(name);
        match fs::create_dir(&output) {
            Ok(()) => return Ok(output),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("{} — {e}", output.display())),
        }
    }
    Err(crate::tr!("找不到可用的資料夾名稱", "使用可能なフォルダー名がありません。", "No available folder name.").into())
}

pub(super) struct Targets {
    root: PathBuf,
    output: PathBuf,
    folders: HashMap<PathBuf, IShellItem>,
    created: Rc<RefCell<Created>>,
}

impl Targets {
    pub(super) fn for_file(&mut self, path: &Path) -> Result<IShellItem, String> {
        let invalid = || crate::tf!(
            "來源已變更或不在目前資料夾內。{}", "コピー元が変更されたか対象外です。{}",
            "Source changed or is outside this folder. {}", path.display()
        );
        let relative = path.strip_prefix(&self.root).map_err(|_| invalid())?;
        if relative.file_name().is_none()
            || !relative.components().all(|part| matches!(part, Component::Normal(_)))
        {
            return Err(invalid());
        }
        let meta = fs::symlink_metadata(path).map_err(|e| format!("{} — {e}", path.display()))?;
        if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return Err(invalid());
        }
        let parent = relative.parent().ok_or_else(invalid)?;
        if let Some(target) = self.folders.get(parent) {
            return Ok(target.clone());
        }
        let mut to = self.output.clone();
        let mut from = self.root.clone();
        for part in parent.components() {
            from.push(part.as_os_str());
            to.push(part.as_os_str());
            let source = fs::symlink_metadata(&from).map_err(|e| format!("{} — {e}", from.display()))?;
            if !source.is_dir() || source.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
                return Err(invalid());
            }
            match fs::create_dir(&to) {
                Ok(()) => self.created.borrow_mut().observe(&to),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                    let meta = fs::symlink_metadata(&to).map_err(|e| format!("{} — {e}", to.display()))?;
                    if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
                        return Err(format!("{} — {e}", to.display()));
                    }
                }
                Err(e) => return Err(format!("{} — {e}", to.display())),
            }
        }
        let target = item(&to)?;
        self.folders.insert(parent.to_owned(), target.clone());
        Ok(target)
    }
}

pub(crate) fn copy(
    paths: Vec<PathBuf>,
    root: PathBuf,
    dest: PathBuf,
    progress: Arc<FileProgress>,
) -> (Result<String, String>, Vec<Effect>) {
    let output = match new_root(&root, &dest) {
        Ok(dir) => dir,
        Err(reason) => {
            progress.finish();
            let failed = Effect::failed(Some(root), Some(dest), reason.clone());
            return (Err(reason), vec![failed]);
        }
    };
    let created = Rc::new(RefCell::new(Created::default()));
    created.borrow_mut().observe(&output);
    let entries = events::plan_flat(&paths, &root, &output);
    let tree = Targets {
        root: root.clone(), output: output.clone(), folders: HashMap::new(),
        created: created.clone(),
    };
    // One Shell operation keeps pause/cancel and progress shared across all subfolders.
    let mut outcome = execute_with_tree(
        Job::Copy(paths, output.clone()), &entries, Some(progress.clone()), Some(tree)
    );
    progress.finish();
    let mut proof = created.borrow_mut();
    for item in events::finish(entries, &mut outcome) {
        proof.include_copy(&item);
    }
    let mut effect = Effect::success(None, Some(output.clone()));
    effect.capture(Kind::Copy, Some(&proof));
    let mut effects = vec![effect];
    let result = match outcome {
        Ok(message) => Ok(format!("{message}  ·  {}", output.display())),
        Err(reason) => {
            // Keep the new root in the journal even on partial completion.
            effects.push(Effect::failed(Some(root), None, reason.clone()));
            Err(format!("{reason}  ·  {}", output.display()))
        }
    };
    (result, effects)
}
