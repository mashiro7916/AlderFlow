//! A session-only collection. Removing an entry here never deletes its source.
use super::*;
use super::dialogs::{modal_backdrop, modal_close, modal_footer, modal_header, modal_surface, problem_banner};

#[derive(Copy, Clone, PartialEq)]
enum BasketAction {
    Copy,
    Move,
    Zip,
}

// Keep the drag distinct from pane drags. The full path list is only
// materialized once the pointer reaches a different window.
#[derive(Clone)]
pub(super) enum BasketDrag {
    One(PathBuf),
    Checked(usize),
}

impl Render for BasketDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        drag_preview(match self {
            Self::One(_) => 1,
            Self::Checked(n) => *n,
        })
    }
}

fn basket_check(checked: bool, mixed: bool) -> Div {
    let filled = checked || mixed;
    line()
        .size(px(16.))
        .justify_center()
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(if filled { TEAL } else { CONTROL }))
        .bg(rgb(if filled { TEAL } else { PAPER }))
        .when(checked, |d| d.child(icon("\u{e73e}", PAPER, 11.)))
        .when(mixed, |d| d.child(div().w(px(8.)).h(px(2.)).bg(rgb(PAPER))))
}

impl Browser {
    pub(super) fn basket_drag_files(&self, drag: &BasketDrag) -> DragFiles {
        let Some(Modal::Basket { drag_excluded, .. }) = &self.dialog else {
            return DragFiles(Arc::new(Vec::new()));
        };
        let paths = self.basket.iter().filter(|p| match drag {
            BasketDrag::One(path) => *p == path,
            BasketDrag::Checked(_) => !drag_excluded.contains(*p),
        });
        // CF_HDROP takes absolute paths for both files and folders. Do not
        // query the filesystem here, including for remote or cloud items.
        DragFiles(Arc::new(paths.map(|p| (p.clone(), false)).collect()))
    }

    fn basket_drag_bar(&self, excluded: &HashSet<PathBuf>, cx: &Cx) -> Div {
        let total = self.basket.len();
        let selected = if excluded.is_empty() {
            total
        } else {
            self.basket.iter().filter(|p| !excluded.contains(*p)).count()
        };
        let all = selected == total;
        let enabled = selected > 0;
        let tone = if enabled { TEAL } else { DIM };
        line()
            .w_full()
            .h(px(50.))
            .flex_shrink_0()
            .px(px(16.))
            .gap_3()
            .bg(rgb(SUBTLE))
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(
                line()
                    .id("basket-drag-select-all")
                    .h(px(32.))
                    .gap_2()
                    .flex_shrink_0()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(HOVER)))
                    .child(line().w(px(24.)).justify_center().child(basket_check(all, enabled && !all)))
                    .child(minor(format!("已勾選 {selected} / {total}")).text_color(rgb(INK)))
                    .tooltip(tip(if all { "取消全選" } else { "全選" }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(Modal::Basket { drag_excluded, .. }) = &mut this.dialog {
                            drag_excluded.clear();
                            if all {
                                drag_excluded.extend(this.basket.iter().cloned());
                            }
                            this.problem.clear();
                            cx.notify();
                        }
                    })),
            )
            .child(div().flex_1().min_w_0().child(minor("勾選只影響拖曳。直接拖曳檔名可帶出單一項目。")))
            .child(
                line()
                    .id("basket-drag-out")
                    .h(px(32.))
                    .px_3()
                    .gap_2()
                    .flex_shrink_0()
                    .justify_center()
                    .border_1()
                    .rounded_md()
                    .border_color(rgb(if enabled { ACTIVE_LINE } else { BORDER }))
                    .bg(rgb(if enabled { MINT } else { PAPER }))
                    .text_size(px(13.))
                    .text_color(rgb(tone))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(icon("\u{e7c2}", tone, 15.))
                    .child(if all { "拖曳全部" } else { "拖曳已選" })
                    .tooltip(tip(if enabled {
                        "按住並拖到 Google Drive、郵件或其他支援檔案拖放的程式。原檔會保留。"
                    } else {
                        "先勾選要拖出的項目"
                    }))
                    .when(enabled, |d| {
                        d.cursor(CursorStyle::OpenHand)
                            .hover(|d| d.border_color(rgb(TEAL)))
                            .on_drag(BasketDrag::Checked(selected), |drag, _, _, cx| {
                                cx.new(|_| drag.clone())
                            })
                    }),
            )
    }

    pub(crate) fn collect_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Cx) {
        let old = self.basket.len();
        let mut known: HashSet<PathBuf> = self.basket.iter().cloned().collect();
        for path in paths {
            if path.is_absolute() && known.insert(path.clone()) {
                self.basket.push(path)
            }
        }
        let n = self.basket.len() - old;
        if n == 0 {
            self.info("這些項目已在暫存籃中")
        } else {
            self.info(format!(
                "已加入 {n} 個項目，暫存籃共 {} 個",
                self.basket.len()
            ))
        }
        cx.notify()
    }

    pub(super) fn basket_link(&self, cx: &Cx) -> Stateful<Div> {
        let total = self.basket.len();
        let enabled = self.can(Cmd::Collect);
        line()
            .id("basket")
            .w_full()
            .h(px(36.))
            .px(px(10.))
            .gap(px(10.))
            .rounded_md()
            .border_1()
            .border_color(rgb(if total > 0 { ACTIVE_LINE } else { CHROME }))
            .bg(rgb(if total > 0 { MINT } else { CHROME }))
            .cursor_pointer()
            .text_color(rgb(INK))
            .text_size(px(13.))
            .hover(|d| d.bg(rgb(HOVER)))
            .tooltip(tip("開啟暫存籃   Ctrl+Shift+B\n可直接拖入檔案及資料夾"))
            .drag_over::<DragFiles>(|d, _, _, _| d.bg(rgb(MINT)).border_color(rgb(TEAL)))
            .drag_over::<ExternalPaths>(|d, _, _, _| d.bg(rgb(MINT)).border_color(rgb(TEAL)))
            .on_drop(cx.listener(|this, f: &DragFiles, _, cx| {
                this.collect_paths(f.0.iter().map(|entry| entry.0.clone()).collect(), cx);
            }))
            .on_drop(cx.listener(|this, f: &ExternalPaths, _, cx| {
                this.collect_paths(f.paths().to_vec(), cx)
            }))
            .on_click(cx.listener(|this, _, w, cx| this.act(Cmd::ShowBasket, w, cx)))
            .child(icon("\u{e7bf}", if total > 0 { TEAL } else { MUTED }, 16.))
            .child("暫存籃")
            .when(total > 0, |d| {
                d.child(
                    minor(total.to_string())
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(TEAL)),
                )
            })
            .child(div().flex_1())
            .child(
                line()
                    .id("basket-add")
                    .justify_center()
                    .size(px(24.))
                    .rounded_md()
                    .flex_shrink_0()
                    .tooltip(tip("將選取項目加入暫存籃   Ctrl+B"))
                    .when(enabled, |d| {
                        d.bg(rgb(MINT))
                            .hover(|d| d.border_1().border_color(rgb(TEAL)))
                    })
                    .child(icon("\u{e710}", if enabled { TEAL } else { DISABLED }, 12.))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        cx.stop_propagation();
                        if enabled {
                            this.act(Cmd::Collect, w, cx)
                        } else {
                            this.act(Cmd::ShowBasket, w, cx)
                        }
                    })),
            )
    }

    fn choose_basket_folder(&mut self, cx: &mut Cx) {
        let choosing = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("選擇目的資料夾".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = choosing.await;
            let _ = this.update(cx, |this, cx| {
                let Some(Modal::Basket { dest, .. }) = &mut this.dialog else {
                    return;
                };
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            *dest = path;
                            this.problem.clear();
                        }
                    }
                    Ok(Ok(None)) => {}
                    _ => this.problem = "無法開啟資料夾選擇視窗".into(),
                }
                cx.notify()
            });
        })
        .detach()
    }

    fn basket_apply(&mut self, action: BasketAction, w: &mut Window, cx: &mut Cx) {
        let Some(Modal::Basket { dest: to, .. }) = &self.dialog else {
            return;
        };
        if self.basket.is_empty() || self.pending != 0 {
            return;
        }
        let paths = self.basket.clone();
        let target = to.clone();
        // A parent directory already includes its descendants. Do not schedule
        // an extra move of a path that would disappear partway through the job.
        if action == BasketAction::Move {
            let sources: HashSet<&Path> = paths.iter().map(|p| p.as_path()).collect();
            if let Some(item) = paths
                .iter()
                .find(|p| p.ancestors().skip(1).any(|a| sources.contains(a)))
            {
                self.problem = format!(
                    "已包含上層資料夾，請先從暫存籃移除「{}」或其上層。",
                    title(item)
                );
                cx.notify();
                return;
            }
        }
        match action {
            BasketAction::Copy | BasketAction::Move => {
                self.transfer_files(paths, target, action == BasketAction::Move);
                self.dismiss(w, cx);
            }
            BasketAction::Zip => self.prompt(Modal::Zip(paths, target), w, cx),
        }
    }

    fn basket_entry(&self, i: usize, cx: &Cx) -> Stateful<Div> {
        let p = &self.basket[i];
        let checked = !matches!(&self.dialog, Some(Modal::Basket { drag_excluded, .. }) if drag_excluded.contains(p));
        let key = p.clone();
        let path = p.display().to_string();
        let source = p
            .parent()
            .map(|dir| dir.display().to_string())
            .unwrap_or_default();
        line()
            .id(("basket-item", i))
            .h(px(52.))
            .w_full()
            .gap_3()
            .px(px(16.))
            .border_b_1()
            .border_color(rgb(BORDER))
            .hover(|d| d.bg(rgb(SOFT)))
            .child(
                line()
                    .id(("basket-drag-check", i))
                    .size(px(24.))
                    .justify_center()
                    .flex_shrink_0()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(HOVER)))
                    .child(basket_check(checked, false))
                    .tooltip(tip(if checked { "不加入整批拖曳" } else { "加入整批拖曳" }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(Modal::Basket { drag_excluded, .. }) = &mut this.dialog {
                            if !drag_excluded.remove(&key) {
                                drag_excluded.insert(key.clone());
                            }
                            this.problem.clear();
                            cx.notify();
                        }
                    })),
            )
            .child(
                div()
                    .id(("basket-drag-one", i))
                    .min_w_0()
                    .flex_1()
                    .cursor(CursorStyle::OpenHand)
                    .tooltip(tip(format!("{path}\n拖曳此項目到其他程式")))
                    .on_drag(BasketDrag::One(p.clone()), |drag, _, _, cx| {
                        cx.new(|_| drag.clone())
                    })
                    .child(
                        div()
                            .truncate()
                            .text_ellipsis_middle()
                            .text_color(rgb(INK))
                            .text_size(px(14.))
                            .child(title(p)),
                    )
                    .child(minor(source).text_ellipsis_start()),
            )
            .child(
                line()
                    .id("remove-from-basket")
                    .size(px(32.))
                    .rounded_md()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(HOVER)))
                    .child(icon("\u{e711}", MUTED, 12.))
                    .tooltip(tip("從暫存籃移除，原始檔案不變"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if i < this.basket.len() {
                            let removed = this.basket.remove(i);
                            if let Some(Modal::Basket { drag_excluded, .. }) = &mut this.dialog {
                                drag_excluded.remove(&removed);
                            }
                            this.problem.clear();
                            cx.notify()
                        }
                    })),
            )
    }

    pub(super) fn basket_modal(
        &self,
        dir: &Path,
        drag_excluded: &HashSet<PathBuf>,
        bounds: Size<Pixels>,
        cx: &Cx,
    ) -> Div {
        let count = self.basket.len();
        let ready = count > 0 && self.pending == 0;
        let titlebar = modal_header("\u{e7bf}", "暫存籃", TEAL)
            .child(minor(format!("{count} 個項目")))
            .child(div().flex_1())
            .child(
                line()
                    .id("clear-basket")
                    .h(px(28.))
                    .justify_center()
                    .px_2()
                    .rounded_md()
                    .text_size(px(13.))
                    .text_color(rgb(if count > 0 { MUTED } else { DIM }))
                    .child("清空暫存籃")
                    .tooltip(tip("只清除清單，不刪除原始檔案"))
                    .when(count > 0, |d| {
                        d.cursor_pointer()
                            .hover(|d| d.bg(rgb(HOVER)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.basket.clear();
                                if let Some(Modal::Basket { drag_excluded, .. }) = &mut this.dialog {
                                    drag_excluded.clear();
                                }
                                this.problem.clear();
                                cx.notify()
                            }))
                    }),
            )
            .child(modal_close("close-basket", cx));
        let mut center = div().w_full().flex_1().min_h_0().overflow_hidden();
        if count == 0 {
            center = center
                .flex()
                .flex_col()
                .justify_center()
                .items_center()
                .gap_2()
                .child(icon("\u{e7bf}", MUTED, 28.))
                .child(
                    div()
                        .mt_2()
                        .text_size(px(16.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("暫存籃是空的"),
                )
                .child(minor("選取檔案後按 Ctrl+B，或拖到側欄的「暫存籃」。"));
        } else {
            center = center.child(
                uniform_list(
                    "basket-entries",
                    count,
                    cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                        range
                            .filter(|i| *i < this.basket.len())
                            .map(|i| this.basket_entry(i, cx))
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.basket_scroll)
                .size_full(),
            );
        }
        let target = line()
            .gap_2()
            .w_full()
            .h(px(60.))
            .px(px(20.))
            .bg(rgb(SUBTLE))
            .border_t_1()
            .border_color(rgb(BORDER))
            .flex_shrink_0()
            .child(icon("\u{e8b7}", GOLD, 17.))
            .child(
                div().flex_1().min_w_0().child(minor("目的資料夾")).child(
                    div()
                        .id("basket-target")
                        .text_size(px(13.))
                        .truncate()
                        .text_ellipsis_start()
                        .tooltip(tip(dir.display().to_string()))
                        .child(dir.display().to_string()),
                ),
            )
            .child(
                line()
                    .id("choose-basket-folder")
                    .h(px(32.))
                    .px_3()
                    .border_1()
                    .border_color(rgb(BORDER))
                    .rounded_md()
                    .cursor_pointer()
                    .bg(rgb(PAPER))
                    .hover(|d| d.bg(rgb(HOVER)))
                    .text_size(px(13.))
                    .child("變更位置…")
                    .on_click(cx.listener(|this, _, _, cx| this.choose_basket_folder(cx))),
            );
        let button = |action: BasketAction, name: &'static str, mark: &'static str| {
            let primary = ready && action == BasketAction::Copy;
            let tone = if primary {
                PAPER
            } else if ready {
                TEAL
            } else {
                DIM
            };
            line()
                .id(name)
                .justify_center()
                .flex_shrink_0()
                .gap(px(8.))
                .px_3()
                .h(px(36.))
                .border_1()
                .rounded_md()
                .border_color(rgb(if primary { TEAL } else if ready { CONTROL } else { BORDER }))
                .bg(rgb(if primary { TEAL } else { PAPER }))
                .text_size(px(13.))
                .text_color(rgb(tone))
                .child(icon(mark, tone, 14.))
                .child(name)
                .when(ready, |d| {
                    d.cursor_pointer().hover(|d| d.opacity(0.82)).on_click(
                        cx.listener(move |this, _, w, cx| this.basket_apply(action, w, cx)),
                    )
                })
        };
        let foot = modal_footer()
            .child(div().flex_1().min_w_0().child(minor(if self.pending == 0 {
                "結束程式時會清空暫存籃，原檔不受影響。"
            } else {
                "檔案處理完成後即可操作。"
            })))
            .child(button(BasketAction::Zip, "壓縮成 ZIP…", "\u{f012}"))
            .child(button(BasketAction::Move, "移動全部", "\u{e8de}"))
            .child(button(BasketAction::Copy, "複製全部", "\u{e8c8}"));
        modal_backdrop().child(
            modal_surface()
                .w((bounds.width - px(40.)).min(px(780.)))
                .h((bounds.height - px(40.)).min(px(592.)))
                .child(titlebar)
                .when(count > 0, |d| d.child(self.basket_drag_bar(drag_excluded, cx)))
                .child(center)
                .child(target)
                .when(!self.problem.is_empty(), |d| {
                    d.child(problem_banner("basket-error", self.problem.clone()))
                })
                .child(foot),
        )
    }
}
