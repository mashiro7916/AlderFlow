use super::*;

impl Browser {
    pub(in crate::ui) fn prompt(&mut self, dialog: Modal, w: &mut Window, cx: &mut Cx) {
        self.prompt_guarded(dialog, None, w, cx);
    }

    pub(in crate::ui) fn prompt_guarded(
        &mut self,
        dialog: Modal,
        retry: Option<Arc<shell::identity::Guards>>,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        use shell::identity::Guards;
        self.keyboard_nav = Default::default();
        self.jobs.confirming = retry.or_else(|| match &dialog {
            Modal::Recycle(paths) => Some(Guards::capture(paths, None, true)),
            Modal::Rename(path) => Some(Guards::capture([path], path.parent(), false)),
            Modal::Create(dir) => Some(Guards::capture([], Some(dir), false)),
            _ => None,
        });
        self.more_open = false;
        self.jobs_open = false;
        self.problem.clear();
        self.detail = None;
        self.menu = None;
        let value = match &dialog {
            Modal::Address(p) => Some(self.panels[*p].tab().path.to_string_lossy().into_owned()),
            Modal::Rename(path) => Some(title(path)),
            Modal::Create(_) => Some(crate::tr!("新增資料夾", "新しいフォルダー", "New folder").to_owned()),
            _ => None,
        };
        if let Modal::Preview(e) = &dialog {
            self.preview(e, cx)
        }
        self.dialog = Some(dialog);
        if let Some(text) = value {
            self.input.update(cx, |field, cx| {
                field.set(text, cx);
                field.select_all_text(cx)
            });
            self.input.focus_handle(cx).focus(w, cx);
        } else {
            self.focus.focus(w, cx)
        }
        cx.notify();
    }
    pub(in crate::ui) fn dismiss(&mut self, w: &mut Window, cx: &mut Cx) {
        self.keyboard_nav = Default::default();
        self.jobs.confirming = None;
        if self.menu_busy && matches!(self.dialog, Some(Modal::Settings)) {
            return;
        }
        if matches!(self.dialog, Some(Modal::Settings)) {
            self.settings.update.cancel();
        }
        if self.space.return_preview && matches!(self.dialog, Some(Modal::Preview(_))) {
            self.space.return_preview = false;
            self.dialog = None;
        } else if matches!(self.dialog, Some(Modal::ClearHistory)) {
            self.timeline_scroll = UniformListScrollHandle::new();
            self.dialog = Some(Modal::Timeline {
                selected: None,
                confirm: false,
            });
        } else {
            self.dialog = None;
        }
        self.detail = None;
        self.problem.clear();
        self.menu = None;
        self.focus.focus(w, cx);
        cx.notify();
    }
    pub(in crate::ui) fn submit(&mut self, w: &mut Window, cx: &mut Cx) {
        let Some(dialog) = self.dialog.clone() else {
            return;
        };
        let v = self.input.read(cx).value();
        if matches!(dialog, Modal::Create(_) | Modal::Rename(_)) {
            if let Err(e) = model::validate_name(&v) {
                self.problem = e;
                cx.notify();
                return;
            }
        }
        match dialog {
            Modal::Timeline { selected, confirm } => {
                if let (Some(id), true) = (selected, confirm) {
                    if self.pending == 0
                        && self
                            .timeline
                            .iter()
                            .any(|r| r.id == id && r.counts.eligible > 0)
                    {
                        self.start_job(Work::Undo(id));
                    }
                    self.dialog = Some(Modal::Timeline {
                        selected,
                        confirm: false,
                    });
                    cx.notify();
                }
                return;
            }
            Modal::ClearHistory => {
                if self.timeline_ready && self.pending == 0 && !self.timeline.is_empty() {
                    self.start_job(Work::ClearHistory);
                }
            }
            Modal::Workspaces => return self.submit_workspace(w, cx),
            Modal::Tags(_) => return self.submit_tag(w, cx),
            Modal::Frequent(_) | Modal::Settings | Modal::Basket { .. } | Modal::Locks | Modal::FolderTree(_) => return,
            Modal::Extract(request) => self.start_job(Work::Extract(request)),
            Modal::Zip(items, dir) => self.start_job(Work::Archive(items, dir)),
            Modal::Address(p) => {
                let raw = v.trim().trim_matches('"');
                if raw.is_empty() {
                    self.problem = crate::tr!("請輸入資料夾路徑", "フォルダーのパスを入力してください", "Enter a folder path").into();
                    cx.notify();
                    return;
                }
                let path = if raw == "~" {
                    std::env::var_os("USERPROFILE")
                        .map(PathBuf::from)
                        .unwrap_or_default()
                } else if raw.len() == 2 && raw.ends_with(':') {
                    PathBuf::from(format!("{raw}\\"))
                } else {
                    self.panels[p].tab().path.join(raw)
                };
                match std::path::absolute(&path) {
                    Ok(path) => self.navigate(p, path, cx),
                    Err(e) => {
                        self.problem = e.to_string();
                        cx.notify();
                        return;
                    }
                }
            }
            Modal::Rename(path) => {
                if path.file_name().is_some_and(|n| n != v.as_str()) {
                    self.queue_confirmed(Job::Rename(path, v))
                }
            }
            Modal::Create(path) => self.queue_confirmed(Job::NewFolder(path, v)),
            Modal::Recycle(paths) => self.queue_confirmed(Job::Recycle(paths)),
            Modal::Preview(e) => {
                if e.dir {
                    self.navigate(self.active, e.path, cx)
                } else if self.tab().archive.is_some() && !self.space.return_preview {
                    self.dismiss(w, cx);
                    self.choose_extraction(Some(e.path), cx);
                    return;
                } else if let Err(e) = shell::open(&e.path) {
                    self.error(e)
                }
            }
        }
        self.dismiss(w, cx)
    }
}
