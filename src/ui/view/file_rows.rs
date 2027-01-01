use super::*;

impl Browser {
    pub(super) fn file_badges(&self, t: &Tab, e: &Entry) -> Vec<(u32, String)> {
        if self.prefs.tags_enabled && t.archive.is_none() {
            self.tags.badges(&e.path)
        } else {
            Vec::new()
        }
    }

    pub(super) fn row(
        &self,
        p: usize,
        i: usize,
        width: f32,
        group: &DragFiles,
        pic: Option<Arc<RenderImage>>,
        cx: &Cx,
    ) -> Stateful<Div> {
        let t = self.panels[p].tab();
        let e = &t.entries[i];
        let selected = t.selected.contains(&i);
        let active = self.active == p;
        let focus = active && t.cursor == Some(i);
        let bg = if !selected {
            PAPER
        } else if active {
            MINT
        } else {
            HOVER
        };
        let cell = |s: String, n: f32| {
            div()
                .w(px(n))
                .pl(px(7.))
                .flex_shrink_0()
                .truncate()
                .text_size(px(12.))
                .text_color(rgb(MUTED))
                .child(s)
        };
        let badges = self.file_badges(t, e);
        let mut row = line()
            .id(("entry", i))
            .h(px(if t.has_locations() { 50. } else { 34. }))
            .w_full()
            .pr(px(11.))
            .pl(px(13.))
            .border_1()
            .border_color(rgb(if focus { ACTIVE_LINE } else { bg }))
            .gap_0()
            .bg(rgb(bg))
            .overflow_hidden()
            .cursor_default()
            .when(!selected, |d| d.hover(|d| d.bg(rgb(SOFT))))
            .when(e.hidden, |d| d.opacity(0.68))
            .tooltip(tip(file_rows::tag_tooltip(e.path.display().to_string(), &badges)))
            .child(
                line()
                    .min_w_0()
                    .flex_1()
                    .gap(px(10.))
                    .pr_1()
                    .child(
                        line()
                            .size(px(22.))
                            .justify_center()
                            .flex_shrink_0()
                            .child(match pic {
                                Some(image) => img(image)
                                    .size(px(22.))
                                    .object_fit(ObjectFit::Contain)
                                    .into_any_element(),
                                None => file_icon(e).into_any_element(),
                            }),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(13.))
                                    .text_color(rgb(if active && selected { TEAL } else { INK }))
                                    .child(e.name.clone()),
                            )
                            .when(t.has_locations(), |d| {
                                d.child(minor(file_rows::parent_label(t, e)).text_ellipsis_start())
                            }),
                    )
                    .when(!badges.is_empty(), |d| {
                        d.child(file_rows::marks(&badges, width >= 650.))
                    }),
            );
        if width >= 665. {
            row = row.child(cell(e.kind.clone(), 95.))
        }
        row = row.child(
            cell(
                if e.dir {
                    "—".into()
                } else {
                    format_bytes(e.size)
                },
                85.,
            )
            .font_family("Segoe UI")
            .pr_2()
            .text_right(),
        );
        if width >= 465. {
            row = row.child(cell(e.date.clone(), 134.).font_family("Segoe UI"))
        }
        self.interactive_item(p, i, group, row, cx)
    }
    pub(super) fn interactive_item(
        &self,
        p: usize,
        i: usize,
        group: &DragFiles,
        row: Stateful<Div>,
        cx: &Cx,
    ) -> Stateful<Div> {
        let t = self.panels[p].tab();
        let selected = t.selected.contains(&i);
        let e = &t.entries[i];
        let folder = e.dir.then(|| e.path.clone());
        let drag = if selected {
            group.clone()
        } else {
            DragFiles(Arc::new(vec![(e.path.clone(), e.dir)]))
        };
        // A background flat listing can finish sorting between paint and click.
        let tab_id = t.id;
        let clicked = e.path.clone();
        let current = move |this: &Browser| {
            let tab = this.panels[p].tab();
            tab.id == tab_id && tab.entries.get(i).is_some_and(|row| row.path == clicked)
        };
        let right_target = current.clone();
        let row = row
            .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
                cx.stop_propagation();
                if !current(this) {
                    return;
                }
                this.activate(p, w, cx);
                let m = event.modifiers();
                if event.click_count() == 2 {
                    this.open_row(p, i, m.control, w, cx)
                } else {
                    this.select(p, i, m.control, m.shift)
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                    cx.stop_propagation();
                    if !right_target(this) {
                        return;
                    }
                    this.activate(p, w, cx);
                    if !this.tab().selected.contains(&i) {
                        this.select(p, i, false, false)
                    }
                    this.menu = Some(FileMenu {
                        at: e.position,
                        folder: folder.clone(),
                        breadcrumb: false,
                    });
                }),
            );
        let row = if e.dir {
            self.file_target(row, p, &e.path, Place::Folder, t.archive.is_some(), cx)
        } else {
            row
        };
        if let Some(index) = t.archive.clone() {
            let payload = ArchiveDrag {
                index,
                base: t.path.clone(),
                files: drag,
            };
            return row.on_drag(payload, |files, _, _, cx| cx.new(|_| files.clone()));
        }
        row.on_drag(drag, |files, _, _, cx| cx.new(|_| files.clone()))
    }
}

pub(super) fn parent_label(tab: &Tab, entry: &Entry) -> String {
    let parent = entry.path.parent().unwrap_or(Path::new(""));
    if tab.flat && let Ok(path) = parent.strip_prefix(&tab.path) {
        if path.as_os_str().is_empty() {
            return crate::tr!("目前資料夾", "現在のフォルダー", "Current folder").into();
        }
        return path.display().to_string();
    }
    parent.display().to_string()
}

pub(super) fn tag_tooltip(mut text: String, badges: &[(u32, String)]) -> String {
    if !badges.is_empty() {
        text.push('\n');
        text.push_str(&badges.iter().map(|(_, label)| label.as_str()).collect::<Vec<_>>().join("  ·  "));
    }
    text
}

// Keep the name column readable even when many tags are assigned.
pub(super) fn marks(badges: &[(u32, String)], show_name: bool) -> Div {
    let shown = if show_name { 1 } else { 3 };
    let mut strip = line().gap_1().flex_shrink_0();
    for (color, label) in badges.iter().take(shown) {
        strip = strip.child(div().size(px(9.)).rounded_full().bg(rgb(*color)))
            .when(show_name, |d| d.child(minor(label.clone()).max_w(px(82.))));
    }
    if badges.len() > shown {
        strip = strip.child(minor(format!("+{}", badges.len() - shown)));
    }
    strip
}
