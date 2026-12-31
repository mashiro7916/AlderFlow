use super::*;

/// A row in the virtualized list represents a row of thumbnails, not a single file.
/// Height and column count also drive keyboard navigation and zoom anchoring.
impl Browser {
    pub(super) fn gallery_rows(
        &mut self,
        p: usize,
        width: f32,
        rows: std::ops::Range<usize>,
        win: &mut Window,
        cx: &mut Cx,
    ) -> Vec<Div> {
        let tab = self.panels[p].tab();
        let mode = tab.mode();
        let cols = mode.cols(width);
        let group = DragFiles(Arc::new(
            tab.selected
                .iter()
                .filter_map(|i| tab.entries.get(*i))
                .map(|e| (e.path.clone(), e.dir))
                .collect(),
        ));
        let cell_width = ((width - 18.) / cols as f32).floor();
        let scale = win.scale_factor();
        let total = tab.entries.len();
        let mut result = Vec::with_capacity(rows.len());
        for row in rows {
            let start = row * cols;
            if start >= total {
                break;
            }
            if mode == LayoutMode::Details {
                let pic = if !self.prefs.thumbnails || tab.archive.is_some() {
                    None
                } else {
                    self.thumbs.picture(&tab.entries[start], mode, scale)
                };
                result.push(
                    div()
                        .w_full()
                        .h(px(if tab.has_locations() { 50. } else { 34. }))
                        .child(self.row(p, start, width, &group, pic, cx)),
                );
                continue;
            }
            let mut strip = line()
                .h(px(mode.edge() + 53.))
                .w_full()
                .pl(px(7.))
                .overflow_hidden();
            for i in start..(start + cols).min(total) {
                let pic = if !self.prefs.thumbnails || tab.archive.is_some() {
                    None
                } else {
                    self.thumbs.picture(&tab.entries[i], mode, scale)
                };
                let cell = self.thumb_cell(p, i, cell_width, mode.edge(), pic);
                strip = strip.child(self.interactive_item(p, i, &group, cell, cx));
            }
            result.push(strip)
        }
        result
    }

    fn thumb_cell(
        &self,
        p: usize,
        i: usize,
        width: f32,
        edge: f32,
        image: Option<Arc<RenderImage>>,
    ) -> Stateful<Div> {
        let t = self.panels[p].tab();
        let e = &t.entries[i];
        let selected = t.selected.contains(&i);
        let active = p == self.active;
        let color = if !selected {
            PAPER
        } else if active {
            MINT
        } else {
            HOVER
        };
        let tooltip = if e.dir {
            e.path.display().to_string()
        } else {
            format!(
                "{}\n{}   ·   {}   ·   {}",
                e.path.display(),
                e.kind,
                format_bytes(e.size),
                e.date
            )
        };
        let badges = self.file_badges(t, e);
        let art = line()
            .relative()
            .flex_shrink_0()
            .w_full()
            .h(px(edge))
            .justify_center()
            .child(match image {
                Some(pic) => picture(pic, edge, media(e) == Some(Media::Movie)),
                None => placeholder(e, edge),
            })
            .when(!badges.is_empty(), |d| d.child(
                line().absolute().top_0().right_0().bg(rgb(PAPER))
                    .border_1().border_color(rgb(BORDER)).rounded_md().px_1().py(px(3.))
                    .child(file_rows::marks(&badges, false)),
            ));
        div()
            .id(("entry", i))
            .w(px(width - 4.))
            .mx(px(2.))
            .h(px(edge + 49.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(5.))
            .px(px(4.))
            .gap(px(4.))
            .rounded_md()
            .border_1()
            .border_color(rgb(if active && t.cursor == Some(i) {
                ACTIVE_LINE
            } else {
                color
            }))
            .bg(rgb(color))
            .overflow_hidden()
            .cursor_default()
            .tooltip(tip(file_rows::tag_tooltip(tooltip, &badges)))
            .when(!selected, |d| {
                d.hover(|d| d.bg(rgb(SOFT)).border_color(rgb(BORDER)))
            })
            .when(e.hidden, |d| d.opacity(0.68))
            .child(art)
            .child(
                div()
                    .w_full()
                    .h(px(34.))
                    .text_center()
                    .text_size(px(13.))
                    .text_color(rgb(if selected && active { TEAL } else { INK }))
                    .line_height(px(16.))
                    .when(!t.flat, |d| d.line_clamp(2).text_ellipsis().child(e.name.clone()))
                    .when(t.flat, |d| d
                        .child(div().truncate().child(e.name.clone()))
                        .child(minor(file_rows::parent_label(t, e)).text_ellipsis_start())),
            )
    }

    pub(super) fn layout_buttons(&self, p: usize, cx: &Cx) -> Div {
        use LayoutMode::*;
        let t = self.panels[p].tab();
        let options = [
            (Details, ui_label!("詳細", "詳細", "List"), crate::tr!("詳細資料   Ctrl+Shift+6", "詳細   Ctrl+Shift+6", "Details   Ctrl+Shift+6")),
            (Medium, ui_label!("中", "中", "M"), crate::tr!("中圖示   Ctrl+Shift+3", "中アイコン   Ctrl+Shift+3", "Medium icons   Ctrl+Shift+3")),
            (Large, ui_label!("大", "大", "L"), crate::tr!("大圖示   Ctrl+Shift+2", "大アイコン   Ctrl+Shift+2", "Large icons   Ctrl+Shift+2")),
            (ExtraLarge, ui_label!("特大", "特大", "XL"), crate::tr!(
                "特大圖示   Ctrl+Shift+1",
                "特大アイコン   Ctrl+Shift+1",
                "Extra large icons   Ctrl+Shift+1"
            )),
        ];
        line()
            .gap(px(2.))
            .flex_shrink_0()
            .children(options.into_iter().map(|(layout, (id, label), help)| {
                let active = layout == t.mode();
                line()
                    .id(format!("layout-{p}-{id}"))
                    .justify_center()
                    .rounded_md()
                    .h(px(26.))
                    .w(px(if label.chars().count() > 1 { 36. } else { 28. }))
                    .text_size(px(12.))
                    .cursor_pointer()
                    .text_color(rgb(if active { TEAL } else { MUTED }))
                    .tooltip(tip(help))
                    .when(active, |d| {
                        d.bg(rgb(MINT)).font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(!active, |d| d.hover(|d| d.bg(rgb(HOVER))))
                    .child(label)
                    .on_click(cx.listener(move |this, _, win, cx| this.layout(p, layout, win, cx)))
            }))
    }
}

fn picture(pic: Arc<RenderImage>, edge: f32, film: bool) -> Div {
    // Size the frame to the actual aspect ratio. Portrait photos remain portrait.
    let size = pic.size(0);
    let rail = if film {
        if edge >= 110. { 7. } else { 5. }
    } else {
        0.
    };
    let factor = ((edge - 2. * rail - 2.) / size.width.0.max(1) as f32)
        .min((edge - 2.) / size.height.0.max(1) as f32);
    let w = (size.width.0 as f32 * factor).round().max(1.);
    let h = (size.height.0 as f32 * factor).round().max(1.);
    let picture = img(pic)
        .w(px(w))
        .h(px(h))
        .flex_shrink_0()
        .object_fit(ObjectFit::Contain);
    let mut frame = line()
        .flex_shrink_0()
        .border_1()
        .border_color(rgb(if film { 0x26313a } else { BORDER }))
        .bg(rgb(if film { 0x26313a } else { PAPER }))
        .rounded_sm()
        .overflow_hidden();
    if film {
        frame = frame.child(perforations(rail, h))
    }
    frame = frame.child(picture);
    if film {
        frame = frame.child(perforations(rail, h))
    }
    frame
}

fn perforations(w: f32, h: f32) -> Div {
    let count = ((h / 9.).floor() as usize).max(1);
    let unit = h / count as f32;
    div()
        .flex()
        .flex_col()
        .items_center()
        .w(px(w))
        .h(px(h))
        .flex_shrink_0()
        .overflow_hidden()
        .children((0..count).map(|_| {
            line().justify_center().h(px(unit)).w_full().child(
                div()
                    .w(px(w - 3.))
                    .h(px(3.))
                    .rounded(px(0.7))
                    .bg(rgb(0xe3e8ec)),
            )
        }))
}

fn placeholder(e: &Entry, edge: f32) -> Div {
    if !e.dir {
        let sz = (edge * 0.57).min(75.);
        return line()
            .justify_center()
            .size(px(edge))
            .child(file_icon(e).text_size(px(sz)).line_height(px(sz + 5.)));
    }
    let w = (edge * 0.9).min(153.);
    let h = w * 0.74;
    div()
        .relative()
        .w(px(w))
        .h(px(h))
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .w(px(w * 0.46))
                .h(px(h * 0.4))
                .rounded_t_md()
                .bg(rgb(0xe9a729)),
        )
        .child(
            div()
                .absolute()
                .top(px(h * 0.15))
                .left_0()
                .w_full()
                .h(px(h * 0.8))
                .rounded_md()
                .bg(rgb(0xf3b846)),
        )
        .child(
            div()
                .absolute()
                .left(px(w * 0.055))
                .top(px(h * 0.235))
                .w(px(w * 0.89))
                .h(px(h * 0.56))
                .rounded_sm()
                .bg(rgb(0xfff9e6)),
        )
        .child(
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .w_full()
                .h(px(h * 0.64))
                .rounded_md()
                .bg(rgb(0xffcf60))
                .border_b_2()
                .border_color(rgb(0xebb244)),
        )
}
