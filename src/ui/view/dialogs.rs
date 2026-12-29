use super::*;

// A shared frame keeps the title and the actions in view when the body scrolls.
pub(super) fn modal_backdrop() -> Div {
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .occlude()
        .bg(rgba(0x0e192e66))
}

pub(super) fn modal_surface() -> Div {
    div()
        .occlude()
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded_lg()
        .bg(rgb(PAPER))
        .border_1()
        .border_color(rgb(CONTROL))
}

pub(super) fn modal_header(glyph: &'static str, title: &'static str, tone: u32) -> Div {
    line()
        .w_full()
        .h(px(56.))
        .px(px(20.))
        .flex_shrink_0()
        .gap(px(12.))
        .border_b_1()
        .border_color(rgb(BORDER))
        .child(icon(glyph, tone, 18.))
        .child(
            div()
                .text_size(px(17.))
                .font_weight(FontWeight::SEMIBOLD)
                .flex_shrink_0()
                .child(title),
        )
}

pub(super) fn modal_close(id: &'static str, cx: &Cx) -> Stateful<Div> {
    line()
        .id(id)
        .size(px(32.))
        .flex_shrink_0()
        .justify_center()
        .rounded_md()
        .cursor_pointer()
        .hover(|d| d.bg(rgb(HOVER)))
        .tooltip(tip("關閉　Esc"))
        .child(icon("\u{e711}", SECONDARY, 14.))
        .on_click(cx.listener(|this, _, w, cx| this.dismiss(w, cx)))
}

pub(super) fn modal_footer() -> Div {
    line()
        .w_full()
        .flex_shrink_0()
        .justify_end()
        .h(px(60.))
        .px(px(20.))
        .gap(px(8.))
        .border_t_1()
        .border_color(rgb(BORDER))
        .bg(rgb(SUBTLE))
}

pub(super) fn modal_action(id: &'static str, fill: Option<u32>) -> Stateful<Div> {
    line()
        .id(id)
        .justify_center()
        .flex_shrink_0()
        .min_w(px(84.))
        .h(px(36.))
        .px(px(16.))
        .gap_2()
        .rounded_md()
        .cursor_pointer()
        .text_size(px(13.))
        .border_1()
        .border_color(rgb(fill.unwrap_or(CONTROL)))
        .bg(rgb(fill.unwrap_or(PAPER)))
        .text_color(rgb(if fill.is_some() { PAPER } else { INK }))
        .when(fill.is_some(), |d| {
            d.font_weight(FontWeight::SEMIBOLD).hover(|d| d.opacity(0.88))
        })
        .when(fill.is_none(), |d| d.hover(|d| d.bg(rgb(HOVER))))
}

pub(super) fn problem_banner(id: &'static str, message: String) -> Stateful<Div> {
    div()
        .id(id)
        .max_h(px(76.))
        .overflow_y_scroll()
        .bg(rgb(0xfce9e8))
        .text_color(rgb(RED))
        .px(px(20.))
        .py_2()
        .line_height(px(20.))
        .text_size(px(13.))
        .child(message)
}

fn path_line(id: &'static str, label: &'static str, path: String) -> Div {
    line()
        .gap_2()
        .w_full()
        .flex_shrink_0()
        .child(minor(label).flex_shrink_0())
        .child(
            div()
                .id(id)
                .min_w_0()
                .flex_1()
                .truncate()
                .text_ellipsis_start()
                .text_size(px(13.))
                .tooltip(tip(path.clone()))
                .child(path),
        )
}

impl Browser {
    pub(super) fn modal(&self, m: &Modal, bounds: Size<Pixels>, cx: &Cx) -> Div {
        let mut note = None;
        let mut destination = None;
        let mut source = None;
        let mut items = None;
        let mut input_label = None;
        let preview = matches!(m, Modal::Preview(_));
        let danger = matches!(m, Modal::Recycle(_) | Modal::ClearHistory);
        let (heading, action, symbol) = match m {
            Modal::Timeline { selected, confirm } => {
                return self.timeline_modal(*selected, *confirm, bounds, cx);
            }
            Modal::Settings => {
                return modal_backdrop().child(self.settings_view(bounds, cx));
            }
            Modal::Locks => return self.locks_modal(bounds, cx),
            Modal::FolderTree(tree) => return modal_backdrop().child(tree.clone()),
            Modal::Extract(request) => {
                if !request.selected.is_empty() {
                    items = Some(&request.selected);
                }
                source = Some(("來源", request.source.display().to_string()));
                destination = Some(&request.dest);
                note = Some("原有的同名項目不會被覆寫。".to_owned());
                (
                    if request.selected.is_empty() {
                        "全部解壓縮"
                    } else {
                        "解壓縮選取的項目"
                    },
                    "解壓縮",
                    "\u{e896}",
                )
            }
            Modal::ClearHistory => {
                note = Some(format!(
                    "清除後就不能再復原這 {} 筆操作。原始檔案和資源回收筒的內容不受影響。",
                    self.timeline.len()
                ));
                ("清除全部操作紀錄？", "清除紀錄", "\u{e74d}")
            }
            Modal::Basket { dest, drag_excluded } => {
                return self.basket_modal(dest, drag_excluded, bounds, cx);
            }
            Modal::Zip(files, to) => {
                items = Some(files);
                destination = Some(to);
                note = Some("在目的資料夾建立 ZIP，保留原有的同名檔案。".to_owned());
                ("壓縮成 ZIP", "建立 ZIP", "\u{f012}")
            }
            Modal::Address(_) => return div(),
            Modal::Search(p) => {
                source = Some(("搜尋範圍", self.panels[*p].tab().path.display().to_string()));
                input_label = Some("檔案或資料夾名稱（包含子資料夾）");
                ("搜尋目前資料夾", "搜尋", "\u{e721}")
            }
            Modal::Rename(path) => {
                source = Some(("原始名稱", title(path)));
                input_label = Some("新名稱");
                ("重新命名", "儲存", "\u{e8ac}")
            }
            Modal::Create(dir) => {
                source = Some(("建立位置", dir.display().to_string()));
                input_label = Some("資料夾名稱");
                ("新增資料夾", "建立", "\u{e8f4}")
            }
            Modal::Recycle(files) => {
                items = Some(files);
                note = Some("僅支援可回收的本機項目。遇到無法回收的項目時會停止。".to_owned());
                ("移到資源回收筒？", "移到回收筒", "\u{e74d}")
            }
            Modal::Preview(e)
                if !e.dir && self.tab().archive.is_some() && !self.space.return_preview =>
            {
                ("壓縮檔預覽", "解壓縮至…", "\u{f012}")
            }
            Modal::Preview(_) => ("快速預覽", "開啟", "\u{e890}"),
        };
        let size = if preview {
            (bounds.width - px(64.)).min(px(980.))
        } else {
            (bounds.width - px(40.)).min(px(536.))
        };
        let tone = if danger { RED } else { TEAL };
        let mut header = modal_header(symbol, heading, tone);
        if let Modal::Preview(entry) = m {
            header = header.child(
                div()
                    .id("preview-file")
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_ellipsis_middle()
                    .text_color(rgb(SECONDARY))
                    .text_size(px(14.))
                    .tooltip(tip(entry.path.display().to_string()))
                    .child(entry.name.clone()),
            );
        } else {
            header = header.child(div().flex_1());
        }
        let mut body = div()
            .id("file-dialog-content")
            .w_full()
            .min_h_0()
            .overflow_y_scroll()
            .when(!preview, |d| d.p(px(20.)));
        let mut fields = div().w_full().flex().flex_col().gap(px(12.));
        if let Some((label, value)) = source {
            fields = fields.child(path_line("dialog-source", label, value));
        }
        if let Some(files) = items {
            let mut block = div()
                .w_full()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap(px(4.))
                .text_size(px(13.))
                .child(
                    div()
                        .text_color(rgb(SECONDARY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("共 {} 個項目", files.len())),
                );
            for (index, file) in files.iter().take(3).enumerate() {
                block = block.child(
                    div()
                        .id(("dialog-file", index))
                        .truncate()
                        .text_ellipsis_start()
                        .tooltip(tip(file.display().to_string()))
                        .child(file.display().to_string()),
                );
            }
            if files.len() > 3 {
                block = block.child(minor(format!("另有 {} 個項目", files.len() - 3)));
            }
            fields = fields.child(block);
        }
        if let Some(path) = destination {
            fields = fields.child(path_line("target", "目的資料夾", path.display().to_string()));
        }
        if let Some(message) = note {
            fields = fields.child(
                div()
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .text_color(rgb(SECONDARY))
                    .child(message),
            );
        }
        if let Some(label) = input_label {
            fields = fields.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .child(minor(label).mb_1())
                    .child(
                        line()
                            .h(px(40.))
                            .w_full()
                            .px_2()
                            .border_1()
                            .rounded_md()
                            .border_color(rgb(if self.problem.is_empty() { TEAL } else { RED }))
                            .overflow_hidden()
                            .child(self.input.clone()),
                    ),
            );
        }
        let mut footer = modal_footer();
        if let Modal::Preview(e) = m {
            let h = (bounds.height - px(180.)).min(px(620.)).max(px(120.));
            let content = div()
                .id("preview-body")
                .relative()
                .w_full()
                .h(h)
                .p_3()
                .bg(rgb(SUBTLE));
            body = body.child(match &self.detail {
                Some(Preview::Embedded(image)) => content.child(
                    img(image.clone()).size_full().object_fit(ObjectFit::Contain),
                ),
                Some(Preview::Picture(path)) => {
                    content.child(img(path.clone()).size_full().object_fit(ObjectFit::Contain))
                }
                Some(Preview::Text(s)) => content.overflow_scroll().child(
                    div()
                        .font_family("Consolas")
                        .text_size(px(14.))
                        .line_height(px(21.))
                        .child(s.clone()),
                ),
                Some(Preview::Info(s)) => content
                    .flex()
                    .flex_col()
                    .justify_center()
                    .items_center()
                    .gap_3()
                    .child(file_icon(e))
                    .child(s.clone()),
                None => content.flex().items_center().justify_center().child(minor("正在載入預覽…")),
            });
            let meta = if e.dir {
                format!("資料夾　·　{}", e.date)
            } else {
                format!("{}　·　{}　·　{}", e.kind, format_bytes(e.size), e.date)
            };
            footer = footer.child(minor(meta).min_w_0().flex_1());
        } else {
            body = body.child(fields);
        }
        let panel = modal_surface()
            .w(size)
            .max_h(bounds.height - px(40.))
            .child(header.child(modal_close("dismiss", cx)))
            .child(body)
            .when(!self.problem.is_empty(), |d| {
                d.child(problem_banner("dialog-error", self.problem.clone()))
            })
            .child(
                footer
                    .child(
                        modal_action("cancel", None)
                            .child(if preview { "關閉" } else { "取消" })
                            .on_click(cx.listener(|this, _, w, cx| this.dismiss(w, cx))),
                    )
                    .child(
                        modal_action("ok", Some(tone))
                            .child(action)
                            .on_click(cx.listener(|this, _, w, cx| this.submit(w, cx))),
                    ),
            );
        modal_backdrop().child(panel)
    }
}
