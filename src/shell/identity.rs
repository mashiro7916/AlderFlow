//! Immutable, top-level file identities shared by an operation and its retries.
//! In particular, a failed initial read must never turn into permission to use
//! whatever happens to be at that path later.
use crate::history::undo::{Identity, queue_identity};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

type Captured = Result<Identity, String>;

pub(crate) struct Guards {
    sources: HashMap<PathBuf, Captured>,
    destination: Option<(PathBuf, Captured)>,
    // Copy, move and recycle can omit invalid inputs and report them individually.
    individual: bool,
}

impl Guards {
    pub(crate) fn source_tag_key(&self, path: &Path) -> Option<(u64, [u8; 16], u64)> {
        self.sources.get(path)?.as_ref().ok()?.tag_key()
    }

    pub(crate) fn capture<'a>(
        paths: impl IntoIterator<Item = &'a PathBuf>,
        destination: Option<&Path>,
        individual: bool,
    ) -> Arc<Self> {
        let destination = destination.map(|p| (p.to_owned(), queue_identity(p, true)));
        let sources = paths.into_iter()
            .map(|p| (p.clone(), queue_identity(p, false)))
            .collect();
        Arc::new(Self { sources, destination, individual })
    }

    pub(crate) fn subset(&self, paths: &[PathBuf]) -> Arc<Self> {
        let sources = paths.iter().filter_map(|path| {
            Some((path.clone(), self.sources.get(path)?.clone()))
        }).collect();
        Arc::new(Self { sources, destination: self.destination.clone(), individual: self.individual })
    }

    pub(super) fn check_destination(&self) -> Result<(), String> {
        if let Some((path, recorded)) = &self.destination {
            let expected = recorded.as_ref().map_err(Clone::clone)?;
            if queue_identity(path, true)? != *expected {
                return Err(crate::tf!(
                    "目的資料夾已變更，已停止操作。請重新選擇目的地。{}",
                    "保存先フォルダーが変わったため中止しました。保存先を選び直してください。{}",
                    "The destination folder changed. Select it again. {}", path.display()
                ));
            }
        }
        Ok(())
    }

    pub(super) fn check_source(&self, path: &Path) -> Result<(), String> {
        let Some(recorded) = self.sources.get(path) else {
            return Err(crate::tf!(
                "缺少原始檔案識別資料，請重新選取。{}",
                "元の項目を識別できません。選び直してください。{}",
                "Missing original item identity. Select the item again. {}", path.display()
            ));
        };
        let expected = recorded.as_ref().map_err(Clone::clone)?;
        if queue_identity(path, false)? != *expected {
            return Err(crate::tf!(
                "來源已變更或被替換，請重新選取。{}",
                "元の項目が変更または置換されました。選び直してください。{}",
                "The source changed or was replaced. Select it again. {}", path.display()
            ));
        }
        Ok(())
    }

    pub(super) fn check_work(&self) -> Result<(), String> {
        self.check_destination()?;
        if !self.individual {
            for path in self.sources.keys() {
                self.check_source(path)?;
            }
        }
        Ok(())
    }
}
