use super::*;
use crate::{
    space::scan::{
        self,
        search_watch::{self, Watch},
    },
    space::{
        Catalog, Control, Row, Totals,
        fast_search::Query,
        search_data::{Editor, Preset, Table, key},
    },
};
use std::{sync::atomic::AtomicUsize, time::Duration};

pub(super) struct Source {
    pub table: Option<Table>,
    pub life: Arc<Control>,
    _watch: Watch,
    pub warning: Option<String>,
    pub failure: Option<String>,
    pub pending: bool,
    pub scope: Option<PathBuf>,
}
impl Drop for Source {
    fn drop(&mut self) {
        self.life.cancel();
    }
}

pub(super) struct SearchPanel {
    pub mode: u8,
    pub sort: u8,
    pub desc: bool,
    pub thumbs: bool,
    pub filters: [u8; 7],
    pub scope: Option<PathBuf>,
    pub menu: u8,
    pub main: Option<Source>,
    pub temporary: Option<Source>,
    pub use_temp: bool,
    pub viewed: Option<Table>,
    pub plan_base: bool,
    pub elapsed: u128,
    pub bytes: u64,
    pub progress: Arc<AtomicUsize>,
    pub error: Option<String>,
    pub media: bool,
    pub rerun: bool,
    pub hold: bool,
}
impl Default for SearchPanel {
    fn default() -> Self {
        Self {
            mode: 0,
            sort: 0,
            desc: false,
            thumbs: true,
            filters: [0; 7],
            scope: None,
            menu: 0,
            main: None,
            temporary: None,
            use_temp: false,
            viewed: None,
            plan_base: false,
            elapsed: 0,
            bytes: 0,
            progress: Arc::default(),
            error: None,
            media: false,
            rerun: false,
            hold: false,
        }
    }
}
impl SearchPanel {
    pub fn source(&self) -> Option<&Source> {
        if self.use_temp {
            self.temporary.as_ref()
        } else {
            self.main.as_ref()
        }
    }
    fn slot(&mut self, temp: bool) -> &mut Option<Source> {
        if temp {
            &mut self.temporary
        } else {
            &mut self.main
        }
    }
    pub fn reset_base(&mut self) {
        self.main = None;
        self.viewed = None;
        self.plan_base = false;
        self.hold = false;
    }
    pub fn result_row(&self, id: usize) -> Option<(&Row, Totals)> {
        self.viewed.as_ref()?.row(id)
    }
    pub fn plan_id(&self, id: usize) -> Option<usize> {
        if !self.plan_base {
            return None;
        }
        self.viewed.as_ref()?.plan_id(id)
    }
    pub fn stale(&self, id: usize) -> bool {
        self.viewed.as_ref().is_some_and(|t| t.base.is_stale(id))
    }
    pub fn preset(&self, text: String) -> Preset {
        Preset {
            text,
            mode: self.mode,
            scope: self.scope.clone(),
            filters: self.filters,
        }
    }
}

impl Browser {
    pub(super) fn load_saved_search(&mut self, preset: Preset, w: &mut Window, cx: &mut Cx) {
        let f = &mut self.space.find;
        f.menu = 0;
        f.mode = preset.mode.min(2);
        f.scope = preset.scope;
        f.filters = preset.filters;
        self.space.query.update(cx, |q, cx| q.set(preset.text, cx));
        self.space.query.focus_handle(cx).focus(w, cx);
        self.space_search(cx);
    }

    pub(super) fn pick_search_folder(&mut self, cx: &mut Cx) {
        let request = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(crate::tr!("搜尋此資料夾及子資料夾", "このフォルダーとサブフォルダーを検索", "Search this folder and subfolders").into()),
        });
        cx.spawn(async move |this, cx| {
            let result = request.await;
            let _ = this.update(cx, |this, cx| {
                if !this.space.visible || this.space.page != SpacePage::Find {
                    return;
                }
                match result {
                    Ok(Ok(Some(paths))) if !paths.is_empty() => {
                        this.search_scope(Some(paths[0].clone()), cx)
                    }
                    Ok(Ok(_)) => {}
                    _ => {
                        this.space.error(crate::tr!("無法選擇資料夾。", "フォルダーを選択できません。", "Couldn’t select the folder."));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn search_scope(&mut self, path: Option<PathBuf>, cx: &mut Cx) {
        self.space.find.scope = path;
        self.space.find.menu = 0;
        self.space_search(cx);
    }

    pub(super) fn refresh_search(&mut self, cx: &mut Cx) {
        if self.space.find.use_temp {
            self.space.find.temporary = None;
            self.space_search(cx);
        } else if self.space.can_request_scan() {
            self.space_task(space_app::Task::Scan, cx);
        }
    }

    pub(super) fn cancel_search(&mut self, cx: &mut Cx) {
        let s = &mut self.space;
        s.stop.store(true, Ordering::Relaxed);
        s.searching = false;
        s.find.hold = true;
        s.find.rerun = false;
        let temp = s.find.use_temp;
        if s.find
            .source()
            .is_some_and(|source| source.table.is_none() && source.pending)
        {
            *s.find.slot(temp) = None;
        }
        s.find.error = Some(crate::tr!(
            "搜尋已停止。可調整條件或按 Enter 再次搜尋。",
            "検索を停止しました。条件を変更するか、Enter キーでもう一度検索できます。",
            "Search stopped. Adjust the filters or press Enter to search again."
        ).into());
        cx.notify();
    }

    fn prepare_search_source(&mut self, temp: bool, cx: &mut Cx) {
        let s = &mut self.space;
        let scope = if temp { s.find.scope.clone() } else { None };
        let roots = if let Some(path) = &scope {
            vec![path.clone()]
        } else {
            s.cfg.roots.clone()
        };
        let mut exclude = s.cfg.exclude.clone();
        exclude.push(s.cfg.folder());
        let checkpoint = s.cfg.folder().join("journal.json");
        let base = s.data.clone();
        // Follow the roots from the saved catalogue, not unsaved changes
        // to the next space-analysis scan.
        let watched = if temp {
            roots.clone()
        } else {
            base.roots
                .iter()
                .filter_map(|&i| base.rows.get(i))
                .filter(|r| r.dir && !r.online)
                .map(|r| r.path.clone())
                .collect()
        };
        let (watch, rx) = search_watch::start(watched, exclude.clone());
        let life = Arc::new(Control::default());
        *s.find.slot(temp) = Some(Source {
            table: None,
            life: life.clone(),
            _watch: watch,
            warning: None,
            failure: None,
            pending: true,
            scope: scope.clone(),
        });
        let c = life.clone();
        let init = cx.background_spawn(async move {
            let data = if let Some(root) = scope {
                let rows = scan::search_folder(root, &exclude, &c)?;
                Arc::new(Catalog::build(rows, &c)?)
            } else {
                base
            };
            let mut table = Table::new(data.clone(), &c.cancelled)?;
            let mut editor = Editor::default();
            let mut note = None;
            if !temp {
                match scan::search_catchup::catch_up(&data, &roots, &exclude, &checkpoint, &c) {
                    Ok(changes) => {
                        note = changes.warning.clone();
                        if !changes.removed.is_empty() || !changes.upsert.is_empty() {
                            table = table.update(changes, &mut editor, &c)?;
                        }
                    }
                    Err(e) => note = Some(e),
                }
            } else if c.skipped.load(Ordering::Relaxed) > 0 {
                note = Some(crate::tf!(
                    "部分項目無法讀取，已略過 {} 項。",
                    "読み取れなかった {} 件をスキップしました。",
                    "Skipped {} unreadable items.",
                    c.skipped.load(Ordering::Relaxed)
                ));
            }
            c.check()?;
            Ok::<_, String>((table, editor, note))
        });
        let pulse = life.clone();
        cx.spawn(async move |this, cx| {
            while !pulse.cancelled.load(Ordering::Relaxed) {
                cx.background_executor()
                    .timer(Duration::from_millis(280))
                    .await;
                if !this
                    .update(cx, |this, cx| {
                        let current = this
                            .space
                            .find
                            .slot(temp)
                            .as_ref()
                            .is_some_and(|q| Arc::ptr_eq(&pulse, &q.life) && q.pending);
                        if current && this.space.visible && this.space.page == SpacePage::Find {
                            cx.notify();
                        }
                        current
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let loaded = init.await;
            if life.cancelled.load(Ordering::Relaxed) {
                return;
            }
            let (mut table, mut editor) = match loaded {
                Err(e) => {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(src) = this
                            .space
                            .find
                            .slot(temp)
                            .as_mut()
                            .filter(|src| Arc::ptr_eq(&src.life, &life))
                        {
                            src.failure = Some(e);
                            src.pending = false;
                            if this.space.find.use_temp == temp {
                                this.space.searching = false;
                            }
                            cx.notify();
                        }
                    });
                    return;
                }
                Ok((table, editor, warning)) => {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(src) = this
                            .space
                            .find
                            .slot(temp)
                            .as_mut()
                            .filter(|src| Arc::ptr_eq(&src.life, &life))
                        {
                            src.table = Some(table.clone());
                            src.warning = warning;
                            if this.space.find.use_temp == temp
                                && this.space.visible
                                && this.space.page == SpacePage::Find
                                && !this.space.find.hold
                            {
                                this.run_search(false, cx);
                            }
                            cx.notify();
                        }
                    });
                    (table, editor)
                }
            };
            let work = table.clone();
            let c = life.clone();
            let build = cx
                .background_executor()
                .spawn(async move { work.build_index(&c.cancelled) });
            let warm = life.clone();
            let listener = this.clone();
            cx.spawn(async move |cx| {
                let result = build.await;
                if warm.cancelled.load(Ordering::Relaxed) {
                    return;
                }
                let _ = listener.update(cx, |this, cx| {
                    if let Some(src) = this
                        .space
                        .find
                        .slot(temp)
                        .as_mut()
                        .filter(|src| Arc::ptr_eq(&src.life, &warm))
                    {
                        src.pending = false;
                        if let Err(e) = result {
                            src.warning = Some(e);
                        }
                        cx.notify();
                    }
                });
            })
            .detach();
            while let Ok(batch) = rx.recv().await {
                if life.cancelled.load(Ordering::Relaxed) {
                    break;
                }
                let warning = batch.warning.clone();
                let changed = !batch.removed.is_empty() || !batch.upsert.is_empty();
                if changed {
                    let before = table.clone();
                    let control = life.clone();
                    let (updated, next) = cx
                        .background_executor()
                        .spawn(async move {
                            let updated = before.update(batch, &mut editor, &control);
                            (updated, editor)
                        })
                        .await;
                    editor = next;
                    match updated {
                        Ok(updated) => table = updated,
                        Err(e) => {
                            if !life.cancelled.load(Ordering::Relaxed) {
                                let _ = this.update(cx, |this, cx| {
                                    if let Some(src) = this.space.find.slot(temp).as_mut()
                                        .filter(|src| Arc::ptr_eq(&src.life, &life))
                                    {
                                        src.warning = Some(e);
                                        cx.notify();
                                    }
                                });
                            }
                            break;
                        }
                    }
                }
                if life.cancelled.load(Ordering::Relaxed) {
                    break;
                }
                if !this
                    .update(cx, |this, cx| {
                        let s = &mut this.space;
                        let Some(src) = s
                            .find
                            .slot(temp)
                            .as_mut()
                            .filter(|src| Arc::ptr_eq(&src.life, &life))
                        else {
                            return false;
                        };
                        if let Some(warning) = warning {
                            src.warning = Some(warning);
                        }
                        src.table = Some(table.clone());
                        if s.find.use_temp == temp
                            && s.visible
                            && s.page == SpacePage::Find
                            && !s.find.hold
                        {
                            if changed && s.searching {
                                s.find.rerun = true;
                            } else if changed {
                                this.run_search(true, cx);
                            }
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn space_search(&mut self, cx: &mut Cx) {
        self.run_search(false, cx);
    }

    fn run_search(&mut self, live: bool, cx: &mut Cx) {
        let s = &mut self.space;
        s.stop.store(true, Ordering::Relaxed);
        s.find.error = None;
        s.find.hold = false;
        s.find.rerun = false;
        s.find.media = false;
        if !live {
            s.matches.clear();
            s.find.viewed = None;
            if s.page == SpacePage::Find {
                s.reset_scroll();
            }
        }
        s.searching = false;
        let scope = s.find.scope.clone();
        let temp = scope.as_ref().is_some_and(|path| {
            let k = key(path);
            !s.data
                .roots
                .iter()
                .any(|&i| s.data.rows[i].dir && k.starts_with(key(&s.data.rows[i].path)))
        });
        s.find.use_temp = temp;
        if s.find
            .temporary
            .as_ref()
            .is_some_and(|t| !temp || t.scope != scope)
        {
            s.find.temporary = None;
        }
        if !temp && s.data.rows.is_empty() {
            cx.notify();
            return;
        }
        if s.find.source().is_none() {
            s.searching = true;
            self.prepare_search_source(temp, cx);
            cx.notify();
            return;
        }
        let Some(table) = s.find.source().and_then(|src| src.table.clone()) else {
            s.searching = s.find.source().is_some_and(|src| src.pending);
            cx.notify();
            return;
        };
        let plan_base = table.belongs_to(&s.data);
        let spec = s.find.preset(s.query.read(cx).value());
        let filters = super::view::search_filters::filter_query(&spec.filters);
        let (sort, desc) = (s.find.sort, s.find.desc);
        let stop = Arc::new(AtomicBool::new(false));
        s.stop = stop.clone();
        s.searching = true;
        s.find.progress = Arc::default();
        let progress = s.find.progress.clone();
        let media = filters.contains("width:")
            || filters.contains("height:")
            || filters.contains("codec:")
            || filters.contains("duration:")
            || ["width:", "height:", "codec:", "duration:"]
                .iter()
                .any(|term| spec.text.to_lowercase().contains(term));
        s.find.media = media;
        if media {
            let active = stop.clone();
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(250))
                        .await;
                    if active.load(Ordering::Relaxed)
                        || !this
                            .update(cx, |this, cx| {
                                if this.space.searching {
                                    cx.notify();
                                }
                                this.space.searching
                            })
                            .unwrap_or(false)
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        cx.spawn(async move |this, cx| {
            if !live {
                cx.background_executor()
                    .timer(Duration::from_millis(if media { 180 } else { 48 }))
                    .await;
            }
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let work = table.clone();
            let cancel = stop.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let query = Query::parse_with_filters(&spec.text, spec.mode, &filters)?;
                    work.search(
                        &query,
                        if temp { None } else { spec.scope.as_deref() },
                        sort,
                        desc,
                        &cancel,
                        &progress,
                    )
                })
                .await;
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                let s = &mut this.space;
                if !Arc::ptr_eq(&s.stop, &stop) {
                    return;
                }
                s.searching = false;
                match result {
                    Ok(found) => {
                        s.matches = found.ids;
                        s.find.viewed = Some(table);
                        s.find.plan_base = plan_base;
                        s.find.bytes = found.bytes;
                        s.find.elapsed = found.elapsed;
                    }
                    Err(e) => {
                        s.find.error = Some(e);
                        s.matches.clear();
                    }
                }
                if s.find.rerun && s.visible && s.page == SpacePage::Find {
                    this.run_search(true, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn search_locate(&mut self, id: usize, w: &mut Window, cx: &mut Cx) {
        if self.space.find.stale(id) {
            self.space.error(crate::space::stale_label());
            cx.notify();
            return;
        }
        let Some((row, _)) = self.space.find.result_row(id) else {
            return;
        };
        if row.dir && row.online {
            self.space.error(crate::tr!(
                "僅限線上的資料夾不會自動下載。",
                "オンラインのみのフォルダーは自動ダウンロードされません。",
                "Online-only folders aren’t downloaded automatically."
            ));
            cx.notify();
            return;
        }
        self.space_locate_path(row.path.clone(), row.dir, w, cx);
    }
    pub(crate) fn search_preview(&mut self, id: usize, w: &mut Window, cx: &mut Cx) {
        if self.space.find.stale(id) {
            self.space.error(crate::space::stale_label());
            cx.notify();
            return;
        }
        let Some((row, _)) = self.space.find.result_row(id) else {
            return;
        };
        if row.dir {
            self.search_locate(id, w, cx);
            return;
        }
        if row.online {
            self.space.error(crate::tr!(
                "僅限線上的項目不會自動下載。",
                "オンラインのみの項目は自動ダウンロードされません。",
                "Online-only items aren’t downloaded automatically."
            ));
            cx.notify();
            return;
        }
        let item = Entry {
            path: row.path.clone(),
            name: title(&row.path),
            dir: false,
            hidden: false,
            size: row.size,
            modified: row.modified,
            date: crate::space::date(row.modified),
            kind: model::file_kind(&row.path, false),
        };
        self.space.return_preview = true;
        self.prompt(Modal::Preview(item), w, cx);
    }
}
