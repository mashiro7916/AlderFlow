//! Search unopened branches without mutating the tree's lazy expansion state.
use super::*;
use std::{collections::VecDeque, os::windows::fs::MetadataExt};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_REPARSE_POINT,
};

const LIMIT: usize = 200;

pub(super) fn find(
    root: PathBuf,
    archive: Option<Arc<crate::archive::Archive>>,
    hidden: bool,
    query: String,
    cancel: Arc<AtomicBool>,
) -> Result<(Vec<PathBuf>, bool), String> {
    let needle = query.trim().to_lowercase();
    let cancelled = || cancel.load(Ordering::Relaxed);
    if needle.is_empty() || cancelled() {
        return Ok((Vec::new(), false));
    }

    // A tree restored before its tab loads may not have an archive index yet.
    // Open it once and share it with every branch, including virtual subfolders.
    let archive = match archive.filter(|a| root.starts_with(&a.path)) {
        Some(index) => Some(index),
        None => root
            .ancestors()
            .find(|path| archive_ui::supported(path) && path.is_file())
            .map(crate::archive::Archive::open)
            .transpose()?
            .map(Arc::new),
    };
    let mut pending = VecDeque::from([root.clone()]);
    let mut results = Vec::new();
    while let Some(dir) = pending.pop_front() {
        if cancelled() {
            return Ok((Vec::new(), false));
        }
        let mut visit = |path: PathBuf, descend: bool| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if name.to_lowercase().contains(&needle) {
                // Only report truncation when another match actually exists.
                if results.len() == LIMIT {
                    return true;
                }
                results.push(path.clone());
            }
            if descend {
                pending.push_back(path);
            }
            false
        };
        if let Some(index) = &archive {
            for path in archive_ui::folders(&dir, Some(index.clone()), hidden, &cancel)? {
                if cancelled() {
                    return Ok((Vec::new(), false));
                }
                if visit(path, true) {
                    return Ok((results, true));
                }
            }
            continue;
        }

        let children = match fs::read_dir(&dir) {
            Ok(children) => children,
            Err(err) if dir == root => {
                return Err(format!("無法開啟「{}」：{err}", root.display()));
            }
            Err(_) => continue,
        };
        for child in children {
            if cancelled() {
                return Ok((Vec::new(), false));
            }
            let Ok(child) = child else { continue };
            // DirEntry metadata describes the link itself. Show matching junctions,
            // but never enqueue their targets, even if they point back to a parent.
            let Ok(meta) = child.metadata() else { continue };
            let attrs = meta.file_attributes();
            if attrs & FILE_ATTRIBUTE_DIRECTORY.0 == 0
                || (!hidden && attrs & FILE_ATTRIBUTE_HIDDEN.0 != 0)
            {
                continue;
            }
            if visit(child.path(), attrs & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0) {
                return Ok((results, true));
            }
        }
    }
    Ok((results, false))
}
