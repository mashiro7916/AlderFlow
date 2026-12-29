use super::*;
use crate::archive::Archive;

#[derive(Clone)]
pub(super) struct ArchiveDrag {
    pub index: Arc<Archive>,
    pub base: PathBuf,
    pub files: DragFiles,
}

impl Render for ArchiveDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        line()
            .rounded_md()
            .gap_2()
            .px_3()
            .py_2()
            .bg(rgb(TEAL))
            .text_color(rgb(PAPER))
            .child(icon("\u{f012}", PAPER, 15.))
            .child(crate::tf!("解壓縮 {} 項", "{} 項目を展開", "Extract ({})", self.files.0.len()))
    }
}

impl Browser {
    pub(super) fn archive_bar(&self, p: usize, archive: &Archive, cx: &Cx) -> Div {
        let t = self.panels[p].tab();
        let ratio = if archive.unpacked == 0 {
            "—".to_owned()
        } else {
            format!(
                "{:.1}%",
                100. * archive.packed as f64 / archive.unpacked as f64
            )
        };
        let sizes = crate::tf!(
            "原始 {}　壓縮後 {}　壓縮率 {}",
            "元のサイズ {}　圧縮後 {}　圧縮率 {}",
            "Original {} · Compressed {} · Ratio {}",
            format_bytes(archive.unpacked),
            format_bytes(archive.packed),
            ratio
        );
        let label = if t.selected.is_empty() {
            crate::tr!("全部解壓縮…", "すべて展開…", "Extract all…")
        } else {
            crate::tr!("解壓縮選取項目…", "選択項目を展開…", "Extract selected…")
        };
        let format = archive
            .path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_uppercase();
        line()
            .w_full()
            .px_3()
            .h(px(50.))
            .flex_shrink_0()
            .bg(rgb(SUBTLE))
            .border_b_1()
            .border_color(rgb(BORDER))
            .gap_2()
            .child(icon("\u{f012}", GOLD, 18.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        div()
                            .truncate()
                            .text_color(rgb(INK))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(13.))
                            .id(("archive-name", p))
                            .tooltip(tip(archive.path.display().to_string()))
                            .child(crate::tf!("{format} 唯讀　·　{}", "{format} 読み取り専用　·　{}", "{format} read-only · {}", title(&archive.path))),
                    )
                    .child(
                        div()
                            .id(("archive-info", p))
                            .truncate()
                            .text_size(px(12.))
                            .text_color(rgb(SECONDARY))
                            .tooltip(tip(crate::tf!("{sizes}\n壓縮率為壓縮後大小除以原始大小。", "{sizes}\n圧縮率は圧縮後のサイズを元のサイズで割った値です。", "{sizes}\nThe ratio is the compressed size divided by the original size.")))
                            .child(sizes),
                    ),
            )
            .child(
                line()
                    .id(("archive-out", p))
                    .flex_shrink_0()
                    .rounded_md()
                    .h(px(32.))
                    .px_2()
                    .cursor_pointer()
                    .bg(rgb(TEAL))
                    .hover(|d| d.opacity(0.87))
                    .text_size(px(13.))
                    .text_color(rgb(PAPER))
                    .child(label)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.active = p;
                        this.act(Cmd::Extract, w, cx)
                    })),
            )
    }
}
