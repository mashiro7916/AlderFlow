use super::*;
use crate::media_compare::{self as compare, Pair, Rules, formats};

pub(crate) struct SideBySide {
    pub pair: Pair,
    pub context: Option<(usize, usize)>,
    pub position: usize,
    pub frames: [Option<Result<Arc<RenderImage>, String>>; 2],
}
#[derive(Default)]
pub(crate) struct CompareState {
    pub tab: usize,
    pub tab_pinned: bool,
    pub partial: bool,
    pub editor_page: usize,
    pub format_group: usize,
    pub format_groups: Vec<Vec<(String, u64)>>,
    pub draft: Option<Rules>,
    pub preview: Option<SideBySide>,
    pub saving: bool,
    pub generation: u64,
}
impl CompareState {
    pub fn close(&mut self) -> bool {
        if self.draft.take().is_some() {
            self.format_groups.clear();
            return true;
        }
        self.preview.take().is_some()
    }
}
impl Browser {
    pub(crate) fn edit_compare_rules(&mut self, w: &mut Window, cx: &mut Cx) {
        if !self.space.can_configure_compare() {
            return;
        }
        let mut rules = self.space.cfg.compare.clone();
        let selection = rules.selected_formats();
        let mut counts = std::collections::BTreeMap::<String, u64>::new();
        for by_ext in self.space.data.extensions.values() {
            for (ext, totals) in by_ext {
                let key = if ext == "(無副檔名)" {
                    String::new()
                } else {
                    ext.to_lowercase()
                };
                *counts.entry(key).or_default() += totals.files;
            }
        }
        // Preserve formats from an older saved allowlist even when absent in this index.
        for ext in selection.extras() {
            counts.entry(ext).or_default();
        }
        let mut groups = Vec::with_capacity(formats::LABELS.len());
        for g in 0..formats::LABELS.len() {
            let mut entries = Vec::new();
            for &ext in formats::builtins(g) {
                entries.push((ext.to_owned(), counts.remove(ext).unwrap_or(0)));
            }
            groups.push(entries);
        }
        for (ext, count) in counts {
            groups[formats::group(&ext)].push((ext, count));
        }
        for entries in &mut groups {
            // Stable sort leaves common formats first for an empty index.
            entries.sort_by_key(|x| std::cmp::Reverse(x.1));
        }
        let state = &mut self.space.review;
        state.format_group = (0..groups.len())
            .find(|&i| selection.status(i).is_none())
            .or_else(|| (0..groups.len()).find(|&i| selection.status(i) == Some(true)))
            .unwrap_or(0);
        state.format_groups = groups;
        rules.set_formats(selection);
        state.draft = Some(rules);
        state.editor_page = 0;
        self.focus.focus(w, cx);
        cx.notify()
    }

    pub(crate) fn change_formats(
        &mut self,
        edit: impl FnOnce(&mut formats::Selection),
        cx: &mut Cx,
    ) {
        if let Some(rules) = &mut self.space.review.draft {
            let mut selection = rules
                .selection
                .take()
                .unwrap_or_else(|| rules.selected_formats());
            edit(&mut selection);
            rules.set_formats(selection);
            cx.notify();
        }
    }

    pub(crate) fn preview_group_match(
        &mut self,
        tab: usize,
        file: usize,
        index: usize,
        position: usize,
        cx: &mut Cx,
    ) {
        let Some(pair) = self
            .space
            .dups
            .report
            .tabs
            .get(tab)
            .and_then(|v| v.get(index))
            .and_then(|pair| pair.anchored(file))
        else {
            return;
        };
        self.space.review.tab_pinned = true;
        let state = &mut self.space.review;
        state.generation = state.generation.wrapping_add(1);
        let ticket = state.generation;
        for (side, i) in [pair.left, pair.right].into_iter().enumerate() {
            let row = self.space.data.rows[i].clone();
            let time = pair.spans.map(|spans| {
                let range = spans[side];
                range.from + (range.to - range.from) * [0.12, 0.5, 0.88][position]
            });
            let task = cx.background_spawn(async move {
                compare::preview(&row, time).map(|mut pixels| {
                    for p in pixels.pixels_mut() {
                        p.0.swap(0, 2)
                    }
                    Arc::new(RenderImage::new([image::Frame::new(pixels)]))
                })
            });
            cx.spawn(async move |this, cx| {
                let frame = task.await;
                let _ = this.update(cx, |this, cx| {
                    let s = &mut this.space.review;
                    if s.generation == ticket {
                        if let Some(view) = s.preview.as_mut() {
                            view.frames[side] = Some(frame);
                            cx.notify()
                        }
                    }
                });
            })
            .detach()
        }
        state.preview = Some(SideBySide {
            pair,
            context: Some((file, index)),
            position,
            frames: [None, None],
        });
        cx.notify()
    }
    pub(crate) fn export_duplicates(&mut self, cx: &mut Cx) {
        if self.space.busy() || self.space.review.saving || !self.space.compared {
            return;
        }
        self.space.review.saving = true;
        let data = self.space.data.clone();
        let dups = self.space.dups.clone();
        let task = cx.background_spawn(async move { compare::export(&data, &dups) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.space.review.saving = false;
                match result {
                    Ok(p) => this.space.info(crate::tf!(
                        "比對原因已匯出至 {}",
                        "比較の判定理由を {} にエクスポートしました",
                        "Match reasons exported to {}", p.display())),
                    Err(e) => this.space.error(crate::tf!("匯出失敗。{e}", "エクスポートに失敗しました。{e}", "Export failed. {e}")),
                }
                cx.notify()
            });
        })
        .detach();
        cx.notify()
    }
}
