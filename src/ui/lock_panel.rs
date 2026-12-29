use super::*;
use crate::shell::locks::{self, Owner};

#[derive(Default)]
pub(super) struct LockPanel {
    pub paths: Vec<PathBuf>,
    pub owners: Vec<Owner>,
    pub busy: bool,
    pub notice: Option<String>,
    pub confirm: Option<usize>,
    generation: u64,
}

impl Browser {
    pub(super) fn show_locks(&mut self, paths: Vec<PathBuf>, w: &mut Window, cx: &mut Cx) {
        if paths.is_empty() {
            return;
        }
        self.prompt(Modal::Locks, w, cx);
        self.lock_panel = LockPanel {
            generation: self.lock_panel.generation.wrapping_add(1),
            paths,
            busy: true,
            ..Default::default()
        };
        let generation = self.lock_panel.generation;
        let files = self.lock_panel.paths.clone();
        let task = cx.background_spawn(async move {
            // A failed Shell batch may include both folders and files that
            // already moved. Restart Manager only accepts existing files.
            let mut seen = HashSet::new();
            let files = files
                .into_iter()
                .filter(|p| seen.insert(p.clone()) && p.is_file())
                .collect::<Vec<_>>();
            if files.is_empty() {
                return Err(crate::tr!(
                    "沒有可查詢的現存檔案。Windows 不支援直接查詢資料夾。",
                    "確認できるファイルがありません。Windows ではフォルダーを直接確認できません。",
                    "No existing files to check. Windows can’t check folders directly."
                ).to_owned());
            }
            locks::query(&files).map(|owners| (files, owners))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                let panel = &mut this.lock_panel;
                if panel.generation != generation || !matches!(this.dialog, Some(Modal::Locks)) {
                    return;
                }
                panel.busy = false;
                match result {
                    Ok((paths, owners)) => {
                        panel.paths = paths;
                        panel.owners = owners;
                    }
                    Err(reason) => panel.notice = Some(reason),
                }
                cx.notify()
            });
        })
        .detach();
    }

    pub(super) fn end_owner(&mut self, cx: &mut Cx) {
        let panel = &mut self.lock_panel;
        if panel.busy || !matches!(self.dialog, Some(Modal::Locks)) {
            return;
        }
        let Some(i) = panel.confirm.take() else {
            return;
        };
        let Some(owner) = panel.owners.get(i).filter(|o| o.blocked.is_none()).cloned() else {
            return;
        };
        let files = panel.paths.clone();
        let generation = panel.generation;
        panel.busy = true;
        panel.notice = None;
        let task = cx.background_spawn(async move { locks::terminate(&owner, &files) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                let panel = &mut this.lock_panel;
                if panel.generation != generation {
                    return;
                }
                panel.busy = false;
                match result {
                    Ok(()) => {
                        let ended = panel.owners.remove(i);
                        panel.notice = Some(crate::tf!(
                            "已送出結束 {} 的要求，可重新查詢占用狀態。",
                            "{} の終了を要求しました。ファイルの使用状況を再確認できます。",
                            "Requested termination of {}. You can check for file locks again.",
                            ended.name
                        ));
                    }
                    Err(e) => panel.notice = Some(e),
                }
                cx.notify()
            });
        })
        .detach();
        cx.notify();
    }
}
