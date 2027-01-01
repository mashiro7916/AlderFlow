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
    Checked(usize),
}

impl Render for BasketDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        drag_preview(match self {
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
    // Selection is scoped to a basket session. All four actions resolve the
    // same ordered subset; a row drag cannot silently include unchecked items.
    fn basket_selection(&self) -> impl Iterator<Item = &PathBuf> {
        let excluded = match &self.dialog {
            Some(Modal::Basket { drag_excluded, .. }) => Some(drag_excluded),
            _ => None,
        };
        self.basket.iter().filter(move |p| excluded.is_some_and(|set| !set.contains(*p)))
    }

    pub(super) fn basket_drag_files(&self, _: &BasketDrag) -> DragFiles {
        let paths = self.basket_selection();
        // CF_HDROP takes absolute paths for both files and folders. Do not
        // query the filesystem here, including for remote or cloud items.
        DragFiles(Arc::new(paths.map(|p| (p.clone(), false)).collect()))
    }

    fn toggle_basket_item(&mut self, index: usize, cx: &mut Cx) {
        let Some(path) = self.basket.get(index) else { return };
        if let Some(Modal::Basket { drag_excluded, .. }) = &mut self.dialog {
            if !drag_excluded.remove(path) {
                drag_excluded.insert(path.clone());
            }
            self.keyboard_nav.basket_row = index;
            self.problem.clear();
            cx.notify();
        }
    }

    fn basket_list_key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Cx) {
        let Some(last) = self.basket.len().checked_sub(1) else { return };
        let current = self.keyboard_nav.basket_row.min(last);
        let row = match e.keystroke.key.as_str() {
            "home" => 0,
            "end" => last,
            "up" => current.saturating_sub(1),
            "down" => (current + 1).min(last),
            "enter" | "space" => {
                if !e.is_held {
                    self.toggle_basket_item(current, cx);
                }
                current
            }
            "delete" => {
                if !e.is_held {
                    self.remove_basket_item(current, cx);
                }
                current.min(self.basket.len().saturating_sub(1))
            }
            _ => return,
        };
        self.keyboard_nav.basket_row = row;
        if !self.basket.is_empty() {
            self.basket_scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn remove_basket_item(&mut self, i: usize, cx: &mut Cx) {
        if i < self.basket.len() {
            let removed = self.basket.remove(i);
            if let Some(Modal::Basket { drag_excluded, .. }) = &mut self.dialog {
                drag_excluded.remove(&removed);
            }
            self.keyboard_nav.basket_row = self.keyboard_nav.basket_row.min(self.basket.len().saturating_sub(1));
            self.problem.clear();
            cx.notify();
        }
    }

    fn basket_drag_bar(&self, selected: usize, cx: &Cx) -> Div {
        let total = self.basket.len();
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
                    .keyboard_button()
                    .h(px(32.))
                    .gap_2()
                    .flex_shrink_0()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(HOVER)))
                    .child(line().w(px(24.)).justify_center().child(basket_check(all, enabled && !all)))
                    .child(minor(crate::tf!("已勾選 {selected} / {total}", "{selected} / {total} 件を選択", "{selected} of {total} checked")).text_color(rgb(INK)))
                    .tooltip(tip(if all { crate::tr!("取消全選", "選択を解除", "Clear selection") } else { crate::tr!("全選", "すべて選択", "Select all") }))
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
            .child(div().flex_1().min_w_0().child(minor(crate::tr!(
                "拖曳、壓縮、移動與複製只套用到勾選項目。",
                "ドラッグ、圧縮、移動、コピーは選択した項目だけが対象です。",
                "Drag, ZIP, move and copy use the checked items."
            ))))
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
                    .child(crate::tf!("拖曳 ({selected})", "ドラッグ ({selected})", "Drag ({selected})"))
                    .tooltip(tip(if enabled {
                        crate::tr!(
                            "按住並拖到 Google Drive、郵件或其他支援檔案拖放的程式。原檔會保留。",
                            "Google ドライブ、メールなど、対応するアプリにドラッグできます。元のファイルは残ります。",
                            "Drag to Google Drive, email, or another app that accepts files. Originals are kept."
                        )
                    } else {
                        crate::tr!("先勾選要拖出的項目", "先にドラッグする項目を選択してください", "Check the items to drag first")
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
            self.info(crate::tr!("這些項目已在暫存籃中", "すでにバスケットに入っています", "These items are already in the basket"))
        } else {
            self.info(crate::tf!(
                "已加入 {n} 個項目，暫存籃共 {} 個",
                "{n} 件追加しました。バスケットは合計 {} 件です",
                "Added {n} · {} in basket",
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
            .tooltip(tip(crate::tr!(
                "開啟暫存籃   Ctrl+Shift+B\n可直接拖入檔案及資料夾",
                "バスケットを開く   Ctrl+Shift+B\nファイルやフォルダーをここにドラッグできます",
                "Open basket   Ctrl+Shift+B\nDrop files and folders here"
            )))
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
            .child(crate::tr!("暫存籃", "バスケット", "Basket"))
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
                    .tooltip(tip(crate::tr!(
                        "將選取項目加入暫存籃   Ctrl+B",
                        "選択項目をバスケットに追加   Ctrl+B",
                        "Add selection to basket   Ctrl+B"
                    )))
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
            prompt: Some(crate::tr!("選擇目的資料夾", "保存先フォルダーを選択", "Choose destination folder").into()),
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
                    _ => this.problem = crate::tr!(
                        "無法開啟資料夾選擇視窗",
                        "フォルダー選択画面を開けません",
                        "Couldn’t open the folder picker"
                    ).into(),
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
        let paths: Vec<_> = self.basket_selection().cloned().collect();
        if paths.is_empty() || self.pending != 0 {
            return;
        }
        let target = to.clone();
        // A parent directory already includes its descendants. Do not schedule
        // an extra move of a path that would disappear partway through the job.
        if action == BasketAction::Move {
            let sources: HashSet<&Path> = paths.iter().map(|p| p.as_path()).collect();
            if let Some(item) = paths
                .iter()
                .find(|p| p.ancestors().skip(1).any(|a| sources.contains(a)))
            {
                self.problem = crate::tf!(
                    "請取消勾選「{}」或其上層資料夾，避免重複移動。",
                    "「{}」または親フォルダーの選択を解除してください。",
                    "Uncheck “{}” or its parent folder to avoid moving the same item twice.",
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

    fn basket_entry(&self, i: usize, selected: usize, w: &Window, cx: &Cx) -> Stateful<Div> {
        let p = &self.basket[i];
        let checked = !matches!(&self.dialog, Some(Modal::Basket { drag_excluded, .. }) if drag_excluded.contains(p));
        let current = self.keyboard_nav.basket_row == i
            && self.keyboard_nav.basket_focus.as_ref().is_some_and(|f| f.is_focused(w));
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
            .when(current, |d| d.bg(rgb(MINT)).border_1().border_color(rgb(TEAL)))
            .when(!current, |d| d.hover(|d| d.bg(rgb(SOFT))))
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
                    .tooltip(tip(if checked {
                        crate::tr!("取消勾選", "選択を解除", "Uncheck item")
                    } else {
                        crate::tr!("勾選項目", "項目を選択", "Check item")
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_basket_item(i, cx))),
            )
            .child(
                div()
                    .id(("basket-drag-selected", i))
                    .min_w_0()
                    .flex_1()
                    .when(checked && selected > 0, |d| {
                        d.cursor(CursorStyle::OpenHand)
                            .tooltip(tip(crate::tf!(
                                "{path}\n拖曳勾選的 {selected} 個項目",
                                "{path}\n選択した {selected} 件をドラッグ",
                                "{path}\nDrag checked items ({selected})"
                            )))
                            .on_drag(BasketDrag::Checked(selected), |drag, _, _, cx| cx.new(|_| drag.clone()))
                    })
                    .when(!checked, |d| d.tooltip(tip(path)))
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
                    .tooltip(tip(crate::tr!(
                        "從暫存籃移除，原始檔案不變",
                        "元のファイルを残してバスケットから外す",
                        "Remove from basket and keep the original"
                    )))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.remove_basket_item(i, cx);
                    })),
            )
    }

    pub(super) fn basket_modal(
        &self,
        dir: &Path,
        bounds: Size<Pixels>,
        cx: &Cx,
    ) -> Div {
        let count = self.basket.len();
        let selected = self.basket_selection().count();
        let ready = selected > 0 && self.pending == 0;
        let titlebar = modal_header("\u{e7bf}", crate::tr!("暫存籃", "バスケット", "Basket"), TEAL)
            .child(minor(item_count(count)))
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
                    .child(crate::tr!("清空暫存籃", "バスケットを空にする", "Clear basket"))
                    .tooltip(tip(crate::tr!(
                        "只清除清單，不刪除原始檔案",
                        "リストのみを消去し、元のファイルは残します",
                        "Clear the list and keep the original files"
                    )))
                    .when(count > 0, |d| {
                        d.keyboard_button().cursor_pointer()
                            .hover(|d| d.bg(rgb(HOVER)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.basket.clear();
                                this.keyboard_nav.basket_row = 0;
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
            center = center.child(
                empty_state("\u{e7bf}", crate::tr!("暫存籃是空的", "バスケットは空です", "The basket is empty"), false)
                .child(minor(crate::tr!(
                    "選取檔案後按 Ctrl+B，或拖到側欄的「暫存籃」。",
                    "ファイルを選んで Ctrl+B を押すか、サイドバーの「バスケット」にドラッグします。",
                    "Select files and press Ctrl+B, or drag them to Basket in the sidebar."
                ))),
            );
        } else {
            center = center
                .when_some(self.keyboard_nav.basket_focus.as_ref(), |d, f| {
                    d.track_focus(f).on_key_down(cx.listener(Self::basket_list_key))
                })
                .child(
                uniform_list(
                    "basket-entries",
                    count,
                    cx.processor(move |this, range: std::ops::Range<usize>, w, cx| {
                        range
                            .filter(|i| *i < this.basket.len())
                            .map(|i| this.basket_entry(i, selected, w, cx))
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
                div().flex_1().min_w_0().child(minor(crate::tr!("目的資料夾", "保存先フォルダー", "Destination folder"))).child(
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
                    .keyboard_button()
                    .h(px(32.))
                    .px_3()
                    .border_1()
                    .border_color(rgb(BORDER))
                    .rounded_md()
                    .cursor_pointer()
                    .bg(rgb(PAPER))
                    .hover(|d| d.bg(rgb(HOVER)))
                    .text_size(px(13.))
                    .child(crate::tr!("變更位置…", "場所を変更…", "Change location…"))
                    .on_click(cx.listener(|this, _, _, cx| this.choose_basket_folder(cx))),
            );
        let button = |action: BasketAction, (id, name): UiLabel, mark: &'static str| {
            let primary = ready && action == BasketAction::Copy;
            let tone = if primary {
                PAPER
            } else if ready {
                TEAL
            } else {
                DIM
            };
            line()
                .id(id)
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
                .child(format!("{name} ({selected})"))
                .when(ready, |d| {
                    d.keyboard_button().cursor_pointer().hover(|d| d.opacity(0.82)).on_click(
                        cx.listener(move |this, _, w, cx| this.basket_apply(action, w, cx)),
                    )
                })
        };
        let foot = modal_footer()
            .child(div().flex_1().min_w_0().child(minor(if self.pending == 0 {
                crate::tr!(
                    "結束程式時會清空暫存籃，原檔不受影響。",
                    "終了時にバスケットを空にします。元のファイルは残ります。",
                    "The basket clears on exit. Originals are kept."
                )
            } else {
                crate::tr!("檔案處理完成後即可操作。", "処理が終わるまでお待ちください。", "Available when file operations finish.")
            })))
            .child(button(BasketAction::Zip, ui_label!("壓縮 ZIP", "ZIP 圧縮", "ZIP"), "\u{f012}"))
            .child(button(BasketAction::Move, ui_label!("移動", "移動", "Move"), "\u{e8de}"))
            .child(button(BasketAction::Copy, ui_label!("複製", "コピー", "Copy"), "\u{e8c8}"));
        modal_backdrop().child(
            modal_surface()
                .w((bounds.width - px(40.)).min(px(780.)))
                .h((bounds.height - px(40.)).min(px(592.)))
                .child(titlebar)
                .when(count > 0, |d| d.child(self.basket_drag_bar(selected, cx)))
                .child(center)
                .child(target)
                .when(!self.problem.is_empty(), |d| {
                    d.child(problem_banner("basket-error", self.problem.clone()))
                })
                .child(foot),
        )
    }
}
