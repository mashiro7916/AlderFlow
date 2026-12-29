use super::*;
use super::dialogs::{
    modal_action, modal_footer, modal_surface, problem_banner,
};
use crate::integration::Options;

pub(super) fn section(label: &'static str) -> Div {
    div()
        .w_full()
        .px_2()
        .pt(px(12.))
        .pb_1()
        .text_size(px(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(SECONDARY))
        .child(label)
}

fn setting(
    id: &'static str,
    label: &'static str,
    note: &'static str,
    checked: bool,
    toggle: fn(&mut Options),
    cx: &Cx,
) -> Stateful<Div> {
    switch_row(id, label, note, checked)
        .on_click(cx.listener(move |this, _, _, cx| {
            toggle(&mut this.integration);
            cx.notify();
        }))
}

pub(super) fn switch_row(
    id: &'static str,
    label: &'static str,
    note: &'static str,
    checked: bool,
) -> Stateful<Div> {
    line()
        .id(id)
        .w_full()
        .px_2()
        .py_2()
        .gap_3()
        .rounded_md()
        .cursor_pointer()
        .hover(|d| d.bg(rgb(HOVER)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .line_height(px(20.))
                .child(label)
                .when(!note.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .line_height(px(18.))
                            .child(note),
                    )
                }),
        )
        .child(minor(if checked { "開啟" } else { "關閉" })
            .flex_shrink_0()
            .text_color(rgb(if checked { TEAL } else { MUTED })))
        .child(
            line()
                .w(px(36.))
                .h(px(20.))
                .px(px(3.))
                .flex_shrink_0()
                .rounded_full()
                .bg(rgb(if checked { TEAL } else { DIM }))
                .when(checked, |d| d.justify_end())
                .child(div().size(px(14.)).rounded_full().bg(rgb(PAPER))),
        )
}

impl Browser {
    pub(super) fn integration_view(&self, bounds: Size<Pixels>, cx: &Cx) -> Div {
        let opts = &self.integration;
        if self.menu_busy {
            return modal_surface()
                .w((bounds.width - px(40.)).min(px(460.)))
                .p_5()
                .gap_2()
                .child(line().gap_2()
                    .child(icon("\u{e895}", TEAL, 16.))
                    .child(if opts.context { "正在註冊 Windows 右鍵選單…" } else { "正在移除 Windows 右鍵選單…" }))
                .child(div().text_size(px(13.)).text_color(rgb(MUTED))
                    .child("若 Windows 顯示使用者帳戶控制視窗，請確認是否允許調整選單專用憑證。"));
        }
        let changed = self.settings.original.as_ref().is_some_and(|o| o.context != opts.context);
        let apply_label = match (opts.context, changed, self.menu_retry) {
            (true, false, true) => "重試註冊",
            (false, false, true) => "重試移除",
            (true, true, _) => "套用並註冊",
            (true, false, _) => "套用並重新註冊",
            _ => "套用",
        };
        let divider = || div().mx_2().mt_2().h(px(1.)).bg(rgb(BORDER));
        let body = div()
            .w_full()
            .px_3()
            .pb_3()
            .child(section("從其他程式開啟位置時"))
            .child(
                div()
                    .px_2()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(rgb(MUTED))
                    .child("在新分頁開啟。若相同路徑已開啟，會切回原分頁。"),
            )
            .child(setting(
                "integration-select",
                "開啟檔案所在位置時，自動選取該檔案",
                "",
                opts.select,
                |o| o.select = !o.select,
                cx,
            ))
            .child(divider())
            .child(section("預設開啟方式與右鍵選單"))
            .child(setting(
                "integration-folders",
                "預設用 AlderFlow 開啟資料夾",
                "",
                opts.folders,
                |o| o.folders = !o.folders,
                cx,
            ))
            .child(setting(
                "integration-drives",
                "預設用 AlderFlow 開啟磁碟機",
                "",
                opts.drives,
                |o| o.drives = !o.drives,
                cx,
            ))
            .child(setting(
                "integration-context",
                if changed {
                    "在右鍵選單加入「使用 AlderFlow 開啟」（待套用）"
                } else {
                    "在右鍵選單加入「使用 AlderFlow 開啟」"
                },
                if opts.context {
                    "按下方按鈕套用。Windows 11 會註冊第一層選單，首次安裝可能需要管理員核准專用憑證。"
                } else {
                    "開啟並套用後，可在桌面、檔案、資料夾與資料夾空白處使用。"
                },
                opts.context,
                |o| o.context = !o.context,
                cx,
            ))
            .child(divider())
            .child(section("快捷鍵與背景執行"))
            .child(setting(
                "integration-hotkey",
                "按 Win + E 開啟 AlderFlow",
                "",
                opts.hotkey,
                |o| o.hotkey = !o.hotkey,
                cx,
            ))
            .child(setting(
                "integration-redirect",
                "將新開的檔案總管視窗轉到 AlderFlow",
                "從 Chrome 開啟時，檔案總管可能短暫出現。沿用現有視窗時可能無法轉交。",
                opts.redirect,
                |o| o.redirect = !o.redirect,
                cx,
            ))
            .child(setting(
                "integration-startup",
                "登入 Windows 時在背景啟動 AlderFlow",
                "",
                opts.startup,
                |o| o.startup = !o.startup,
                cx,
            ))
            .child(
                div()
                    .px_2()
                    .pt_1()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(rgb(if opts.resident() { TEAL } else { MUTED }))
                    .child(if opts.resident() {
                        "套用後，關閉視窗仍會在背景執行。要完全結束，請在系統匣圖示按右鍵。"
                    } else {
                        "啟用以上任一項後，關閉視窗時 AlderFlow 會留在系統匣。"
                    }),
            );
        div()
            .flex()
            .flex_col()
            .flex_1()
            .h_full()
            .min_w_0()
            .min_h_0()
            .child(
                div()
                    .id("integration-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
            .when(!self.integration_notice.is_empty(), |d| {
                d.child(problem_banner("integration-notice", self.integration_notice.clone()))
            })
            .child(
                modal_footer()
                    .child(
                        line()
                            .id("integration-restore")
                            .h(px(36.))
                            .px_2()
                            .rounded_md()
                            .cursor_pointer()
                            .text_color(rgb(RED))
                            .hover(|d| d.bg(rgb(0xfce9e8)))
                            .tooltip(tip(
                                "立即還原整合前的設定。移動程式前請先還原，已移動時可執行 AlderFlow.exe --restore。",
                            ))
                            .child("還原整合前的設定")
                            .on_click(
                                cx.listener(|this, _, w, cx| this.apply_integration(true, w, cx)),
                            ),
                    )
                    .child(div().flex_1())
                    .child(
                        modal_action("integration-cancel", None)
                            .child("取消")
                            .on_click(cx.listener(|this, _, w, cx| this.dismiss(w, cx))),
                    )
                    .child(
                        modal_action("integration-apply", Some(TEAL))
                            .child(apply_label)
                            .on_click(
                                cx.listener(|this, _, w, cx| this.apply_integration(false, w, cx)),
                            ),
                    ),
            )
    }
}
