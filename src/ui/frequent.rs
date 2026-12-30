//! Pinned paths belong to the session. Windows rankings only live while the list is open.
use super::*;
use crate::shell::frequent::{FrequentFile, path_key, ranked_files};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct SavedFiles {
    paths: Vec<PathBuf>,
    keys: HashSet<String>,
}

impl SavedFiles {
    pub(super) fn new(paths: impl Iterator<Item = PathBuf>) -> Self {
        let mut saved = Self::default();
        saved.extend(paths);
        saved
    }

    fn extend(&mut self, paths: impl Iterator<Item = PathBuf>) {
        for path in paths {
            if path.is_absolute() && self.keys.insert(path_key(&path)) {
                self.paths.push(path);
            }
        }
    }

    pub(super) fn paths(&self) -> &[PathBuf] {
        &self.paths
    }

    fn contains(&self, path: &Path) -> bool {
        self.keys.contains(&path_key(path))
    }

    // A mixed selection adds only the missing files. Never unpin existing ones by accident.
    fn toggle(&mut self, paths: Vec<PathBuf>) -> bool {
        let remove = paths.iter().all(|path| self.contains(path));
        if remove {
            for path in paths {
                self.keys.remove(&path_key(&path));
            }
            self.paths.retain(|path| self.keys.contains(&path_key(path)));
        } else {
            self.extend(paths.into_iter());
        }
        !remove
    }
}

pub(super) enum Ranking {
    Off,
    Loading,
    Unavailable,
    Ready {
        files: Vec<FrequentFile>,
        counts: HashMap<String, u32>,
    },
}

impl Ranking {
    fn read() -> Self {
        let Ok(files) = ranked_files() else { return Self::Unavailable };
        let counts = files.iter().map(|f| (path_key(&f.path), f.count)).collect();
        Self::Ready { files, counts }
    }

    pub(super) fn count(&self, path: &Path) -> Option<u32> {
        match self {
            Self::Ready { counts, .. } => counts.get(&path_key(path)).copied(),
            _ => None,
        }
    }

    pub(super) fn top(&self, saved: &SavedFiles, limit: u8) -> Vec<FrequentFile> {
        let Self::Ready { files, .. } = self else { return Vec::new() };
        files.iter()
            .filter(|file| !saved.contains(&file.path))
            .take(usize::from(limit))
            .cloned()
            .collect()
    }
}

impl Browser {
    pub(super) fn selection_is_frequent(&self) -> bool {
        let tab = self.tab();
        !tab.selected.is_empty() && tab.selected.iter().all(|&i| {
            tab.entries.get(i).is_some_and(|e| self.frequent_files.contains(&e.path))
        })
    }

    pub(super) fn toggle_frequent(&mut self, paths: Vec<PathBuf>, cx: &mut Cx) {
        if paths.is_empty() {
            return;
        }
        let added = self.frequent_files.toggle(paths);
        let save = self.snapshot(cx).write();
        if matches!(self.dialog, Some(Modal::Frequent(_))) {
            self.problem = save.err().unwrap_or_default();
        } else if let Err(e) = save {
            self.error(e);
        } else if added {
            self.info(crate::tr!("已加入常用", "よく使うファイルに追加しました", "Added to Frequent"));
        } else {
            self.info(crate::tr!("已從常用取消固定", "固定を解除しました", "Unpinned from Frequent"));
        }
        cx.notify();
    }

    pub(super) fn show_frequent(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.prefs.frequent_limit == 0 {
            self.prompt(Modal::Frequent(Arc::new(Ranking::Off)), w, cx);
            return;
        }
        let request = Arc::new(Ranking::Loading);
        self.prompt(Modal::Frequent(request.clone()), w, cx);

        // Use a fresh COM apartment rather than changing a GPUI worker's apartment.
        let (tx, rx) = async_channel::bounded(1);
        let _ = std::thread::Builder::new()
            .name("alderflow-frequent".into())
            .spawn(move || {
                let _ = tx.try_send(Ranking::read());
            });
        cx.spawn(async move |this, cx| {
            let result = rx.recv().await.unwrap_or(Ranking::Unavailable);
            let _ = this.update(cx, |this, cx| {
                let Some(Modal::Frequent(current)) = &mut this.dialog else { return };
                // A later opening has its own snapshot, even when it is still loading.
                if Arc::ptr_eq(current, &request) {
                    *current = Arc::new(result);
                    cx.notify();
                }
            });
        }).detach();
    }

    pub(super) fn open_frequent(&mut self, path: &Path, w: &mut Window, cx: &mut Cx) {
        if archive_ui::supported(path) {
            self.dismiss(w, cx);
            self.show_files(w, cx);
            self.navigate(self.active, path.to_owned(), cx);
        } else {
            match shell::open(path) {
                Ok(()) => self.dismiss(w, cx),
                Err(error) => {
                    self.problem = error;
                    cx.notify();
                }
            }
        }
    }
}
