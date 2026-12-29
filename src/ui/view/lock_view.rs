use super::*;
use super::dialogs::{modal_action, modal_backdrop, modal_close, modal_footer, modal_header, modal_surface};

fn action(id: &'static str, text: &'static str, color: u32) -> Stateful<Div> {
    line()
        .id(id)
        .justify_center()
        .rounded_md()
        .px_3()
        .h(px(32.))
        .gap_1()
        .text_color(rgb(color))
        .text_size(px(13.))
        .flex_shrink_0()
        .border_1()
        .border_color(rgb(CONTROL))
        .bg(rgb(PAPER))
        .child(text)
}

impl Browser {
    fn owner_row(&self, i: usize, cx: &Cx) -> Stateful<Div> {
        let owner = &self.lock_panel.owners[i];
        let parent = owner
            .path
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf);
        let path = owner
            .path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "無法取得執行檔位置".into());
        let mut end = action("end-owner", "結束處理程序", RED);
        if let Some(reason) = owner.blocked.clone() {
            end = end.text_color(rgb(DIM)).border_color(rgb(BORDER)).tooltip(tip(reason));
        } else {
            end = end
                .cursor_pointer()
                .hover(|d| d.bg(rgb(0xfce9e8)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.lock_panel.busy
                        && this
                            .lock_panel
                            .owners
                            .get(i)
                            .is_some_and(|o| o.blocked.is_none())
                    {
                        this.lock_panel.confirm = Some(i);
                        cx.notify();
                    }
                }));
        }
        let mut open = action("owner-folder", "開啟程式位置", TEAL);
        if let (Some(dir), Some(executable)) = (parent, owner.path.clone()) {
            open = open
                .cursor_pointer()
                .hover(|d| d.bg(rgb(MINT)))
                .on_click(cx.listener(move |this, _, w, cx| {
                    this.dismiss(w, cx);
                    let width = f32::from(w.viewport_size().width);
                    let pane_width = this.pane_width(width);
                    this.navigate(this.active, dir.clone(), cx);
                    this.tab_mut().reveal_program = Some((executable.clone(), pane_width));
                }));
        } else {
            open = open.text_color(rgb(DIM)).border_color(rgb(BORDER));
        }
        let state = owner
            .blocked
            .clone()
            .unwrap_or_else(|| "建議先儲存工作，再關閉占用檔案的程式。".into());
        div()
            .id(("owner", i))
            .w_full()
            .h(px(104.))
            .flex()
            .flex_col()
            .justify_center()
            .border_b_1()
            .border_color(rgb(BORDER))
            .gap(px(4.))
            .px(px(20.))
            .child(
                line()
                    .w_full()
                    .gap_2()
                    .child(icon("\u{e71d}", TEAL, 17.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .id("owner-name")
                            .tooltip(tip(owner.name.clone()))
                            .child(owner.name.clone()),
                    )
                    .child(minor(format!("PID {}", owner.pid)).flex_shrink_0())
                    .child(div().flex_1())
                    .child(open)
                    .child(end),
            )
            .child(
                div()
                    .id("owner-path")
                    .text_size(px(13.))
                    .truncate()
                    .text_ellipsis_start()
                    .tooltip(tip(path.clone()))
                    .child(path),
            )
            .child(minor(state.clone()).id("owner-state").tooltip(tip(state)))
    }

    pub(super) fn locks_modal(&self, bounds: Size<Pixels>, cx: &Cx) -> Div {
        let state = &self.lock_panel;
        let target = state
            .paths
            .first()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let label = if state.paths.len() > 1 {
            format!("{} 個檔案　{}", state.paths.len(), target)
        } else {
            target
        };
        let mut panel = modal_surface()
            .w((bounds.width - px(40.)).min(px(792.)))
            .max_h(bounds.height - px(40.))
            .child(
                modal_header("\u{e72e}", "檔案占用查詢", TEAL)
                    .child(div().flex_1())
                    .when(!state.busy && !state.owners.is_empty(), |d| {
                        d.child(minor(format!("{} 個處理程序", state.owners.len())))
                    })
                    .child(modal_close("close-locks", cx)),
            )
            .child(
                div()
                    .id("lock-target")
                    .bg(rgb(CHROME))
                    .px(px(20.))
                    .py_3()
                    .text_size(px(13.))
                    .truncate()
                    .text_ellipsis_start()
                    .tooltip(tip(label.clone()))
                    .child(label),
            );
        if let Some(owner) = state.confirm.and_then(|i| state.owners.get(i)) {
            let path = owner
                .path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            panel = panel
                .child(
                    div()
                        .id("confirm-owner-details")
                        .min_h_0()
                        .overflow_y_scroll()
                        .p(px(20.))
                        .child(
                            div()
                                .id("confirm-owner-title")
                                .truncate()
                                .text_size(px(16.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .tooltip(tip(owner.name.clone()))
                                .child(format!("結束 {}（PID {}）？", owner.name, owner.pid)),
                        )
                        .child(
                            div()
                                .id("check-owner-path")
                                .mt_1()
                                .text_size(px(13.))
                                .text_color(rgb(SECONDARY))
                                .truncate()
                                .text_ellipsis_start()
                                .tooltip(tip(path.clone()))
                                .child(path),
                        )
                        .child(
                            div()
                                .mt_3()
                                .text_color(rgb(RED))
                                .text_size(px(14.))
                                .child("強制結束可能導致未儲存的變更遺失。建議先儲存工作並自行關閉程式。"),
                        ),
                )
                .child(
                    modal_footer()
                        .child(
                            modal_action("keep-owner", None)
                                .child("取消")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.lock_panel.confirm = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            modal_action("confirm-end", Some(RED))
                                .child("強制結束處理程序")
                                .on_click(cx.listener(|this, _, _, cx| this.end_owner(cx))),
                        ),
                );
        } else {
            if let Some(msg) = &state.notice {
                panel = panel.child(
                    div()
                        .id("lock-alert")
                        .text_size(px(13.))
                        .px_4()
                        .py_2()
                        .truncate()
                        .text_color(rgb(INK))
                        .tooltip(tip(msg.clone()))
                        .child(msg.clone()),
                );
            }
            if state.busy || state.owners.is_empty() {
                let msg = if state.busy {
                    if state.owners.is_empty() {
                        "正在查詢占用程式…"
                    } else {
                        "正在處理結束要求…"
                    }
                } else if state.notice.is_some() {
                    "可重新查詢目前的占用狀態。"
                } else {
                    "Windows 未回報占用程式。部分系統程序可能無法列出。"
                };
                panel = panel.child(line().h(px(105.)).justify_center().child(minor(msg)));
            } else {
                let owners = uniform_list(
                    "owner-list",
                    state.owners.len(),
                    cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                        range.map(|i| this.owner_row(i, cx)).collect::<Vec<_>>()
                    }),
                )
                .w_full()
                .h(px(104. * state.owners.len().min(4) as f32).min(bounds.height - px(260.)));
                panel = panel.child(owners);
            }
            panel = panel.child(
                modal_footer()
                    .child(minor("資訊來源為 Windows Restart Manager"))
                    .child(div().flex_1())
                    .child(
                        action("reload-owners", "重新查詢", TEAL)
                            .h(px(36.))
                            .when(!state.busy, |d| {
                                d.cursor_pointer()
                                    .hover(|d| d.bg(rgb(MINT)))
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        this.show_locks(this.lock_panel.paths.clone(), w, cx)
                                    }))
                            })
                            .when(state.busy, |d| d.opacity(0.42)),
                    )
                    .child(
                        modal_action("dismiss-owners", None)
                            .child("關閉")
                            .on_click(cx.listener(|this, _, w, cx| this.dismiss(w, cx))),
                    ),
            );
        }
        modal_backdrop().child(panel)
    }
}
