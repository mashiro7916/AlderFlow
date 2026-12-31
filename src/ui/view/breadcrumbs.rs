//! Per-pane address bar. Each label keeps the original Windows path for navigation.
use super::*;

const CHEVRON: f32 = 18.;
const MORE: f32 = 28.;
const ROW: f32 = 32.;

// The breadcrumb layout and the surrounding toolbar must reserve identical widths.
// Keep room for the deepest folder even when both panes and the tree are open.
pub(super) struct NavLayout {
    pub(super) forward: bool,
    pub(super) reload: bool,
    pub(super) search_label: bool,
    pub(super) filter: bool,
    pub(super) field_width: f32,
}

impl NavLayout {
    pub(super) fn new(width: f32) -> Self {
        let forward = width >= 432.;
        let reload = width >= 380.;
        let search_label = width >= 656.;
        let filter = width >= 335.;
        let icons = 3 + usize::from(forward) + usize::from(reload) + usize::from(filter);
        let search = if search_label { 96. } else { BUTTON_EDGE };
        let field_width = width - 16. - icons as f32 * BUTTON_EDGE - search;
        Self {
            forward,
            reload,
            search_label,
            filter,
            field_width,
        }
    }
}

#[derive(Clone, PartialEq)]
enum Source {
    Drives,
    Parents(usize),
    Children(PathBuf),
}

pub(in crate::ui) struct FolderMenu {
    pane: usize,
    source: Source,
    left: Pixels,
    items: Places,
    message: Option<String>,
    current: Option<usize>,
    scroll: UniformListScrollHandle,
    cancel: Arc<AtomicBool>,
}

impl Drop for FolderMenu {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl FolderMenu {
    fn set_items(&mut self, result: Result<Places, String>, path: &Path) {
        self.message = match result {
            Err(e) => Some(e),
            Ok(items) if items.is_empty() => Some(
                match self.source {
                    Source::Drives => crate::tr!("沒有可用的磁碟機", "利用可能なドライブがありません", "No drives available"),
                    _ => crate::tr!("沒有子資料夾", "サブフォルダーはありません", "No subfolders"),
                }
                .into(),
            ),
            Ok(items) => {
                self.items = items;
                self.current = self.items.iter().position(|(_, dir)| path.starts_with(dir));
                if let Some(i) = self.current {
                    self.scroll.scroll_to_item(i, ScrollStrategy::Nearest);
                }
                None
            }
        };
    }
}

impl Browser {
    fn crumb_label(&self, dir: &Path) -> String {
        if dir.parent().is_none() {
            if let Some((label, _)) = self
                .drives
                .iter()
                .find(|(_, root)| root.as_os_str().eq_ignore_ascii_case(dir.as_os_str()))
            {
                return crate::language::drive_label(label);
            }
            return dir
                .to_string_lossy()
                .trim_end_matches(['\\', '/'])
                .to_owned();
        }
        title(dir)
    }

    fn open_folders(
        &mut self,
        p: usize,
        source: Source,
        left: Pixels,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        self.activate(p, w, cx);
        let tab = self.panels[p].tab();
        let mut menu = FolderMenu {
            pane: p,
            source,
            left,
            items: Vec::new(),
            message: None,
            current: None,
            scroll: UniformListScrollHandle::new(),
            cancel: Arc::new(AtomicBool::new(false)),
        };
        match &menu.source {
            Source::Drives => menu.set_items(Ok(self.drives.clone()), &tab.path),
            Source::Parents(count) => {
                let mut paths = tab
                    .path
                    .ancestors()
                    .filter(|a| !a.as_os_str().is_empty())
                    .collect::<Vec<_>>();
                paths.reverse();
                // The first omitted crumb is the drive picker.
                let mut items = vec![(crate::tr!("本機", "PC", "This PC").to_owned(), PathBuf::new())];
                items.extend(
                    paths
                        .into_iter()
                        .take(count.saturating_sub(1))
                        .map(|dir| (self.crumb_label(dir), dir.to_owned())),
                );
                menu.items = items;
            }
            Source::Children(parent) => {
                let path = parent.clone();
                let archive = tab.archive.clone();
                let hidden = self.hidden;
                let cancel = menu.cancel.clone();
                menu.message = Some(crate::tr!("正在讀取…", "読み込み中…", "Loading…").into());
                let task = cx.background_spawn(async move {
                    archive_ui::folders(&path, archive, hidden, &cancel).map(|paths| {
                        paths
                            .into_iter()
                            .map(|dir| (title(&dir), dir))
                            .collect::<Places>()
                    })
                });
                let token = menu.cancel.clone();
                cx.spawn(async move |this, cx| {
                    let result = task.await;
                    let _ = this.update(cx, |this, cx| {
                        if let Some(menu) = &mut this.crumb_menu
                            && Arc::ptr_eq(&menu.cancel, &token)
                        {
                            menu.set_items(result, &this.panels[p].tab().path);
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
        }
        self.crumb_menu = Some(menu);
        cx.notify();
    }

    fn go_crumb(&mut self, p: usize, path: PathBuf, w: &mut Window, cx: &mut Cx) {
        self.activate(p, w, cx);
        if self.tab().path != path || self.tab().has_locations() {
            self.navigate(p, path, cx);
        }
    }

    fn pick_folder(&mut self, index: usize, w: &mut Window, cx: &mut Cx) {
        let Some(menu) = self.crumb_menu.take() else {
            return;
        };
        let Some((_, path)) = menu.items.get(index) else {
            return;
        };
        if path.as_os_str().is_empty() {
            self.open_folders(menu.pane, Source::Drives, menu.left, w, cx);
        } else {
            self.go_crumb(menu.pane, path.clone(), w, cx);
        }
    }

    pub(in crate::ui) fn folder_menu_key(
        &mut self,
        key: &str,
        w: &mut Window,
        cx: &mut Cx,
    ) -> bool {
        let Some(menu) = &mut self.crumb_menu else {
            return false;
        };
        let n = menu.items.len();
        match key {
            "escape" => self.crumb_menu = None,
            "enter" => {
                if let Some(i) = menu.current {
                    self.pick_folder(i, w, cx);
                }
            }
            "up" | "down" | "home" | "end" if n > 0 => {
                let i = match key {
                    "home" => 0,
                    "end" => n - 1,
                    "up" => menu.current.map_or(n - 1, |i| (i + n - 1) % n),
                    _ => menu.current.map_or(0, |i| (i + 1) % n),
                };
                menu.current = Some(i);
                menu.scroll.scroll_to_item(i, ScrollStrategy::Nearest);
            }
            _ => {}
        }
        cx.notify();
        true
    }

    fn crumb_toggle(&self, p: usize, idx: usize, source: Source, cx: &Cx) -> Stateful<Div> {
        let more = matches!(source, Source::Parents(_));
        let open = self
            .crumb_menu
            .as_ref()
            .is_some_and(|m| m.pane == p && m.source == source);
        let tooltip = match &source {
            Source::Drives => crate::tr!("選擇磁碟機", "ドライブを選択", "Choose a drive").to_owned(),
            Source::Parents(_) => crate::tr!("顯示上層資料夾", "上位フォルダーを表示", "Show parent folders").to_owned(),
            Source::Children(dir) => crate::tf!("展開「{}」的子資料夾", "「{}」のサブフォルダーを表示", "Show subfolders of “{}”", self.crumb_label(dir)),
        };
        line()
            .id(format!("crumb-menu-{p}-{idx}"))
            .h(px(26.))
            .w(px(if more { MORE } else { CHEVRON }))
            .flex_shrink_0()
            .rounded_sm()
            .justify_center()
            .cursor_pointer()
            .tooltip(tip(tooltip))
            .when(open, |d| d.bg(rgb(MINT)))
            .hover(|d| d.bg(rgb(HOVER)))
            .child(icon(
                if more {
                    "\u{e712}"
                } else if open {
                    "\u{e70d}"
                } else {
                    "\u{e76c}"
                },
                if open { TEAL } else { MUTED },
                if more { 14. } else { 10. },
            ))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                    cx.stop_propagation();
                    if open {
                        this.crumb_menu = None;
                        cx.notify();
                    } else {
                        this.open_folders(p, source.clone(), e.position.x - px(9.), w, cx);
                    }
                }),
            )
    }

    pub(super) fn breadcrumbs(&self, p: usize, width: f32, w: &Window, cx: &Cx) -> Stateful<Div> {
        let tab = self.panels[p].tab();
        let bar = line()
            .id(("location", p))
            .flex_1()
            .min_w_0()
            .h(px(FIELD_H))
            .px(px(4.))
            .mx(px(4.))
            .rounded(px(CONTROL_RADIUS))
            .border_1()
            .bg(rgb(SUBTLE))
            .overflow_hidden();
        if matches!(self.dialog, Some(Modal::Address(owner)) if owner == p) {
            let invalid = !self.problem.is_empty();
            return bar
                .pl(px(8.))
                .bg(rgb(PAPER))
                .border_color(rgb(if invalid { RED } else { TEAL }))
                .when(invalid, |d| d.tooltip(tip(self.problem.clone())))
                .on_mouse_down_out(cx.listener(move |this, _, w, cx| {
                    if matches!(this.dialog, Some(Modal::Address(owner)) if owner == p) {
                        this.dismiss(w, cx);
                    }
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .child(self.input.clone()),
                )
                .child(
                    line()
                        .id(("address-go", p))
                        .size(px(25.))
                        .flex_shrink_0()
                        .rounded_sm()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|d| d.bg(rgb(HOVER)))
                        .child(icon("\u{e72a}", TEAL, 14.))
                        .tooltip(tip(crate::tr!("前往　Enter", "移動　Enter", "Go   Enter")))
                        .on_click(cx.listener(|this, _, w, cx| this.submit(w, cx))),
                );
        }

        // Field margins, padding, borders and the blank Ctrl+L click target.
        let available = (width - 8. - 8. - 2. - 24.).max(50.);
        let mut parts = tab
            .path
            .ancestors()
            .filter(|dir| !dir.as_os_str().is_empty())
            .map(Some)
            .collect::<Vec<_>>();
        parts.push(None); // 本機
        parts.reverse();
        let last = parts.len() - 1;
        let has_children =
            tab.busy || tab.has_locations() || tab.entries.all().first().is_some_and(|e| e.dir);
        let mut visible = Vec::new();
        let mut used = 0.;
        for (idx, &dir) in parts.iter().enumerate().rev() {
            let label = dir.map_or_else(|| crate::tr!("本機", "PC", "This PC").into(), |path| self.crumb_label(path));
            let run = TextRun {
                len: label.len(),
                font: font(FONT),
                ..Default::default()
            };
            let natural = f32::from(
                w.text_system()
                    .layout_line(label.clone(), px(13.), &[run], None)
                    .width,
            );
            let arrow = idx != last || has_children;
            let arrow_width = if arrow { CHEVRON } else { 0. };
            let space = available - used - arrow_width - if idx > 0 { MORE } else { 0. };
            let label_width = (natural.ceil() + if idx == last { 19. } else { 13. }).min(240.);
            if idx != last && label_width > space {
                break;
            }
            let label_width = label_width.min(space.max(20.));
            used += label_width + arrow_width;
            visible.push((idx, dir, label, label_width, arrow));
        }

        let mut bar = bar
            .border_color(rgb(if self.active == p { CONTROL } else { BORDER }))
            .hover(|d| d.border_color(rgb(ACTIVE_LINE)));
        let hidden = parts.len() - visible.len();
        if hidden > 0 {
            bar = bar.child(self.crumb_toggle(p, parts.len(), Source::Parents(hidden), cx));
        }
        for (idx, dir, label, label_width, arrow) in visible.into_iter().rev() {
            let button = line()
                .id(format!("crumb-{p}-{idx}"))
                .h(px(26.))
                .w(px(label_width))
                .px(px(6.))
                .rounded_sm()
                .flex_shrink_0()
                .cursor_pointer()
                .text_size(px(13.))
                .text_color(rgb(if idx == last { INK } else { MUTED }))
                .when(idx == last, |d| d.font_weight(FontWeight::SEMIBOLD))
                .hover(|d| d.bg(rgb(HOVER)))
                .child(div().min_w_0().truncate().child(label));
            if let Some(dir) = dir {
                let path = dir.to_owned();
                let root = path.clone();
                let read_only = tab
                    .archive
                    .as_ref()
                    .is_some_and(|a| dir.starts_with(&a.path));
                let button = self.file_target(button, p, dir, Place::Breadcrumb, read_only, cx);
                bar =
                    bar.child(
                        button
                            .tooltip(tip(dir.to_string_lossy()))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                                    cx.stop_propagation();
                                    this.activate(p, w, cx);
                                    this.menu = Some(FileMenu {
                                        at: e.position,
                                        folder: Some(root.clone()),
                                        breadcrumb: true,
                                    });
                                }),
                            )
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.go_crumb(p, path.clone(), w, cx)
                            })),
                    );
                if arrow {
                    bar =
                        bar.child(self.crumb_toggle(p, idx, Source::Children(dir.to_owned()), cx));
                }
            } else {
                bar = bar
                    .child(button.tooltip(tip(crate::tr!("選擇磁碟機", "ドライブを選択", "Choose a drive"))).on_click(cx.listener(
                        move |this, e: &ClickEvent, w, cx| {
                            this.open_folders(p, Source::Drives, e.position().x - px(10.), w, cx);
                        },
                    )))
                    .child(self.crumb_toggle(p, idx, Source::Drives, cx));
            }
        }
        bar.child(
            div()
                .id(("address-edit", p))
                .flex_1()
                .min_w(px(20.))
                .h_full()
                .cursor_text()
                .tooltip(tip(format!("{}    Ctrl+L", tab.path.display())))
                .on_click(cx.listener(move |this, _, w, cx| {
                    this.active = p;
                    this.act(Cmd::Address, w, cx);
                })),
        )
    }

    pub(super) fn folder_popup(&self, bounds: Size<Pixels>, cx: &Cx) -> impl IntoElement {
        let menu = self.crumb_menu.as_ref().unwrap();
        let left = menu.left.min(bounds.width - px(300.)).max(px(4.));
        let top = px(TOOLBAR_H + TAB_STRIP_H + (NAV_H + FIELD_H) * 0.5 + 4.);
        let mut popup = div()
            .id("crumb-popup")
            .absolute()
            .left(left)
            .top(top)
            .w(px(296.))
            .p(px(4.))
            .rounded_lg()
            .border_1()
            .border_color(rgb(BORDER))
            .bg(rgb(PAPER))
            .shadow_md()
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.crumb_menu = None;
                cx.notify();
            }));
        if let Some(message) = &menu.message {
            popup = popup.child(
                div()
                    .px_2()
                    .py_1()
                    .text_size(px(13.))
                    .text_color(rgb(MUTED))
                    .child(message.clone()),
            );
        } else {
            let n = menu.items.len();
            let height = px(ROW * n.min(10) as f32).min(bounds.height - top - px(20.));
            popup = popup.child(
                uniform_list(
                    "crumb-folders",
                    n,
                    cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                        let Some(menu) = &this.crumb_menu else {
                            return Vec::new();
                        };
                        range
                            .filter_map(|i| {
                                let (name, path) = menu.items.get(i)?;
                                let name = if matches!(menu.source, Source::Drives) {
                                    crate::language::drive_label(name)
                                } else {
                                    name.clone()
                                };
                                let (glyph, color) = if path.as_os_str().is_empty() {
                                    ("\u{e7f4}", MUTED)
                                } else if path.parent().is_none() {
                                    ("\u{eda2}", MUTED)
                                } else {
                                    ("\u{e8b7}", GOLD)
                                };
                                Some(
                                    line()
                                        .id(("crumb-choice", i))
                                        .w_full()
                                        .h(px(ROW))
                                        .px_2()
                                        .gap_2()
                                        .rounded_md()
                                        .text_size(px(13.))
                                        .cursor_pointer()
                                        .when(menu.current == Some(i), |d| {
                                            d.bg(rgb(MINT)).text_color(rgb(TEAL))
                                        })
                                        .hover(|d| d.bg(rgb(HOVER)))
                                        .child(icon(glyph, color, 15.))
                                        .child(
                                            div().flex_1().min_w_0().truncate().child(name),
                                        )
                                        .tooltip(tip(if path.as_os_str().is_empty() {
                                            crate::tr!("選擇磁碟機", "ドライブを選択", "Choose a drive").into()
                                        } else {
                                            path.to_string_lossy().into_owned()
                                        }))
                                        .on_click(cx.listener(move |this, _, w, cx| {
                                            this.pick_folder(i, w, cx)
                                        })),
                                )
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&menu.scroll)
                .h(height)
                .w_full(),
            );
        }
        popup
    }
}

#[cfg(test)]
mod tests {
    use super::{Arc, AtomicBool, FolderMenu, PathBuf, Source, UniformListScrollHandle, px};

    #[test]
    fn breadcrumb_selects_the_exact_child_component_and_respects_empty_folders() {
        let root = PathBuf::from(r"D:\專案");
        let mut menu = FolderMenu {
            pane: 0,
            source: Source::Children(root.clone()),
            left: px(0.),
            items: vec![],
            message: None,
            current: None,
            scroll: UniformListScrollHandle::new(),
            cancel: Arc::new(AtomicBool::new(false)),
        };
        let path = root.join(r"影像庫\相機");
        menu.set_items(Ok(Vec::new()), &path);
        assert!(menu.message.is_some());
        menu.set_items(
            Ok(vec![
                ("影像".to_string(), root.join("影像")),
                ("影像庫".to_string(), root.join("影像庫")),
            ]),
            &path,
        );
        assert_eq!(menu.current, Some(1));
        assert!(menu.message.is_none());
    }
}
