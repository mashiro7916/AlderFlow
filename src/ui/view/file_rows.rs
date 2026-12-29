use super::*;

impl Browser {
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
        let mut row = line()
            .id(("entry", i))
            .h(px(if t.query.is_empty() { 34. } else { 50. }))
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
            .tooltip(tip(e.path.to_string_lossy()))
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
                            .when(!t.query.is_empty(), |d| {
                                d.child(
                                    minor(
                                        e.path
                                            .parent()
                                            .unwrap_or(Path::new(""))
                                            .to_string_lossy()
                                            .into_owned(),
                                    )
                                    .text_ellipsis_start(),
                                )
                            }),
                    ),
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
        let row = row
            .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
                cx.stop_propagation();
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
            .external_drag_payload(|files: &DragFiles, _, _| {
                Some(ExternalDragPayload::Files(FileDragPaths::new(
                    files.0.iter().cloned(),
                )))
            })
    }
}
