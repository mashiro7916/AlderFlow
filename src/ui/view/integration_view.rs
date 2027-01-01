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
        .id(id).keyboard_button()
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
        .child(minor(if checked { crate::tr!("開啟", "オン", "On") } else { crate::tr!("關閉", "オフ", "Off") })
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
                    .child(if opts.context { crate::tr!(
                        "正在註冊 Windows 右鍵選單…",
                        "Windows の右クリックメニューに登録しています…",
                        "Registering the Windows context menu…"
                    ) } else { crate::tr!(
                        "正在移除 Windows 右鍵選單…",
                        "Windows の右クリックメニューから削除しています…",
                        "Removing the Windows context menu…"
                    ) }))
                .child(div().text_size(px(13.)).text_color(rgb(MUTED))
                    .child(crate::tr!(
                        "若 Windows 顯示使用者帳戶控制視窗，請確認是否允許調整選單專用憑證。",
                        "Windows のユーザー アカウント制御が表示されたら、メニュー専用の証明書の変更を許可するかどうかを選んでください。",
                        "If Windows shows a User Account Control prompt, choose whether to allow changes to the menu certificate."
                    )));
        }
        let changed = self.settings.original.as_ref().is_some_and(|o| o.context != opts.context);
        let apply_label = match (opts.context, changed, self.menu_retry) {
            (true, false, true) => crate::tr!("重試註冊", "登録を再試行", "Retry registration"),
            (false, false, true) => crate::tr!("重試移除", "削除を再試行", "Retry removal"),
            (true, true, _) => crate::tr!("套用並註冊", "適用して登録", "Apply and register"),
            (true, false, _) => crate::tr!("套用並重新註冊", "適用して再登録", "Apply and re-register"),
            _ => crate::tr!("套用", "適用", "Apply"),
        };
        let divider = || div().mx_2().mt_2().h(px(1.)).bg(rgb(BORDER));
        let body = div()
            .w_full()
            .px_3()
            .pb_3()
            .child(section(crate::tr!("從其他程式開啟位置時", "他のアプリから場所を開くとき", "Opening locations from other apps")))
            .child(
                div()
                    .px_2()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .text_color(rgb(MUTED))
                    .child(crate::tr!(
                        "在新分頁開啟。若相同路徑已開啟，會切回原分頁。",
                        "新しいタブで開きます。同じパスを開いている場合は、そのタブに切り替えます。",
                        "Open in a new tab. If the path is already open, switch to that tab."
                    )),
            )
            .child(setting(
                "integration-select",
                crate::tr!(
                    "開啟檔案所在位置時，自動選取該檔案",
                    "ファイルの場所を開いたときにそのファイルを選択",
                    "Select the file when opening its location"
                ),
                "",
                opts.select,
                |o| o.select = !o.select,
                cx,
            ))
            .child(divider())
            .child(section(crate::tr!("預設開啟方式與右鍵選單", "既定のアプリと右クリックメニュー", "Defaults and context menu")))
            .child(setting(
                "integration-folders",
                crate::tr!(
                    "預設用 AlderFlow 開啟資料夾",
                    "既定でフォルダーを AlderFlow で開く",
                    "Open folders with AlderFlow by default"
                ),
                "",
                opts.folders,
                |o| o.folders = !o.folders,
                cx,
            ))
            .child(setting(
                "integration-drives",
                crate::tr!("預設用 AlderFlow 開啟磁碟機", "既定でドライブを AlderFlow で開く", "Open drives with AlderFlow by default"),
                "",
                opts.drives,
                |o| o.drives = !o.drives,
                cx,
            ))
            .child(setting(
                "integration-context",
                if changed {
                    crate::tr!(
                        "在右鍵選單加入「使用 AlderFlow 開啟」（待套用）",
                        "右クリックメニューに「AlderFlow で開く」を追加（未適用）",
                        "Add “Open with AlderFlow” to the context menu (pending)"
                    )
                } else {
                    crate::tr!(
                        "在右鍵選單加入「使用 AlderFlow 開啟」",
                        "右クリックメニューに「AlderFlow で開く」を追加",
                        "Add “Open with AlderFlow” to the context menu"
                    )
                },
                if opts.context {
                    crate::tr!(
                        "按下方按鈕套用。Windows 11 會註冊第一層選單，首次安裝可能需要管理員核准專用憑證。",
                        "下のボタンで適用します。Windows 11 ではメニューの最上位に登録されます。初回は専用証明書の管理者承認が必要になる場合があります。",
                        "Apply below to register a top-level menu item on Windows 11. An administrator may need to approve the certificate the first time."
                    )
                } else {
                    crate::tr!(
                        "開啟並套用後，可在桌面、檔案、資料夾與資料夾空白處使用。",
                        "有効にして適用すると、デスクトップ、ファイル、フォルダー、フォルダー内の空白部分で使えます。",
                        "Turn on and apply to use it on the desktop, files, folders and empty space in folders."
                    )
                },
                opts.context,
                |o| o.context = !o.context,
                cx,
            ))
            .child(divider())
            .child(section(crate::tr!("快捷鍵與背景執行", "ショートカットとバックグラウンド動作", "Shortcuts and background activity")))
            .child(setting(
                "integration-hotkey",
                crate::tr!("按 Win + E 開啟 AlderFlow", "Win + E で AlderFlow を開く", "Open AlderFlow with Win + E"),
                "",
                opts.hotkey,
                |o| o.hotkey = !o.hotkey,
                cx,
            ))
            .child(setting(
                "integration-redirect",
                crate::tr!(
                    "在 AlderFlow 開啟檔案位置，並接手新開的檔案總管視窗",
                    "AlderFlow でファイルの場所を開き、新しいエクスプローラーのウィンドウを転送",
                    "Show files in AlderFlow and redirect new Explorer windows"
                ),
                crate::tr!(
                    "優先在目前的資料夾直接定位。若 Windows 改開檔案總管，會嘗試接手新視窗，畫面可能短暫出現。",
                    "現在のフォルダーで直接表示します。Windows がエクスプローラーを開く場合は、新しいウィンドウの転送を試みます。一瞬表示されることがあります。",
                    "Try the active folder first. If Windows opens a new Explorer window, AlderFlow tries to take over. Explorer may appear briefly."
                ),
                opts.redirect,
                |o| o.redirect = !o.redirect,
                cx,
            ))
            .child(setting(
                "integration-startup",
                crate::tr!(
                    "登入 Windows 時在背景啟動 AlderFlow",
                    "Windows へのサインイン時に AlderFlow をバックグラウンドで起動",
                    "Start AlderFlow in the background at Windows sign-in"
                ),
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
                        crate::tr!(
                            "套用後，關閉視窗仍會在背景執行。要完全結束，請在系統匣圖示按右鍵。",
                            "適用するとウィンドウを閉じても動作を続けます。終了するにはシステムトレイのアイコンを右クリックしてください。",
                            "After you apply changes, AlderFlow keeps running when you close the window. Right-click the tray icon to quit."
                        )
                    } else {
                        crate::tr!(
                            "啟用以上任一項後，關閉視窗時 AlderFlow 會留在系統匣。",
                            "いずれかを有効にすると、ウィンドウを閉じても AlderFlow はシステムトレイに残ります。",
                            "With any of these options on, AlderFlow stays in the system tray after you close the window."
                        )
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
                            .id("integration-restore").keyboard_button()
                            .h(px(36.))
                            .px_2()
                            .rounded_md()
                            .cursor_pointer()
                            .text_color(rgb(RED))
                            .hover(|d| d.bg(rgb(DANGER_WASH)))
                            .tooltip(tip(
                                crate::tr!(
                                    "立即還原整合前的設定。移動程式前請先還原，已移動時可執行 AlderFlow.exe --restore。",
                                    "連携前の設定にすぐに戻します。アプリの移動前に実行してください。移動済みの場合は AlderFlow.exe --restore を実行できます。",
                                    "Restore the original settings now, before moving the app. If you’ve already moved it, run AlderFlow.exe --restore."
                                ),
                            ))
                            .child(crate::tr!("還原整合前的設定", "連携前の設定に戻す", "Restore original settings"))
                            .on_click(
                                cx.listener(|this, _, w, cx| this.apply_integration(true, w, cx)),
                            ),
                    )
                    .child(div().flex_1())
                    .child(
                        modal_action("integration-cancel", None)
                            .child(crate::tr!("取消", "キャンセル", "Cancel"))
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
