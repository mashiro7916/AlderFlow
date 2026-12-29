mod basket_view;
mod history_view;
mod integration_view;
mod settings;
pub(super) mod version;
mod jobs_view;
mod rename_view;
use super::theme::{
    ACCENT as TEAL, ACTIVE_LINE, BORDER, CHROME, CONTROL, DANGER_WASH, DIM, DISABLED, GOLD, HOVER,
    INK, METER, MUTED, PAPER, RED, SECONDARY, SELECTION as MINT, SOFT, SUBTLE, SUCCESS, rgb,
};
mod archive_view;
pub(super) mod breadcrumbs;
mod context_menu;
mod dialogs;
pub(super) mod drag_drop;
mod file_rows;
pub(super) mod folder_tree;
mod gallery;
mod lock_view;
mod pane;
pub(crate) mod search_filters;
mod search_results;
mod search_view;
mod sidebar;
mod space_home;
mod space_map;
mod space_preferences;
mod space_view;
mod toolbar;

use super::*;
use archive_view::ArchiveDrag;
use drag_drop::Place;
use gpui::StyledImage;
// Shared geometry is also used for positioning popups and the analysis viewport.
const TOOLBAR_H: f32 = 54.;
const TAB_STRIP_H: f32 = 40.;
const NAV_H: f32 = 48.;
const FIELD_H: f32 = 32.;
const BUTTON_EDGE: f32 = 32.;
const FOOTER_H: f32 = 40.;
const CONTROL_RADIUS: f32 = 6.;
const COMMAND_MENU_W: f32 = 268.;
const FONT: &str = "Microsoft JhengHei UI";

fn icon(g: &'static str, color: u32, n: f32) -> Div {
    div()
        .font_family("Segoe MDL2 Assets")
        .text_size(px(n))
        .line_height(px(n + 3.))
        .text_color(rgb(color))
        .flex_shrink_0()
        .child(g)
}
fn line() -> Div {
    div().flex().flex_row().items_center()
}
fn sep() -> Div {
    div()
        .mx(px(6.))
        .w(px(1.))
        .h(px(20.))
        .bg(rgb(BORDER))
        .flex_shrink_0()
}
fn minor(s: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.))
        .text_color(rgb(MUTED))
        .truncate()
        .child(s.into())
}
fn file_icon(e: &Entry) -> Div {
    if e.dir {
        return icon("\u{e8b7}", GOLD, 17.);
    }
    let ext = e
        .path
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let (symbol, c) = match ext.as_str() {
        "jpeg" | "jpg" | "png" | "bmp" | "webp" | "heic" | "svg" | "gif" => ("\u{eb9f}", 0x9b60c4),
        "mp4" | "avi" | "mkv" | "webm" | "mov" => ("\u{e714}", 0xcc6e96),
        "mp3" | "m4a" | "flac" | "wav" | "ogg" => ("\u{e8d6}", 0x6675cf),
        "7z" | "rar" | "tar" | "zip" | "gz" => ("\u{f012}", 0xb68648),
        "pdf" => ("\u{ea90}", 0xd95044),
        "doc" | "docx" | "odt" => ("\u{e8a5}", 0x3a7dcc),
        "xls" | "csv" | "xlsx" => ("\u{e80a}", 0x239364),
        "exe" | "msi" => ("\u{e71d}", 0x3d83bf),
        "rs" | "py" | "html" | "js" | "json" | "toml" | "cpp" | "md" => ("\u{e943}", 0x446e9c),
        _ => ("\u{e7c3}", 0x8292a8),
    };
    icon(symbol, c, 16.)
}
struct Hint(String);
impl Render for Hint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .bg(rgb(INK))
            .text_color(rgb(PAPER))
            .font_family(FONT)
            .text_size(px(12.))
            .py(px(6.))
            .px(px(10.))
            .max_w(px(620.))
            .rounded(px(CONTROL_RADIUS))
            .shadow_sm()
            .child(self.0.clone())
    }
}
fn tip(s: impl Into<String>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = s.into();
    move |_, cx| cx.new(|_| Hint(text.clone())).into()
}
fn desc(c: Cmd) -> (&'static str, &'static str, &'static str) {
    use Cmd::*;
    match c {
        FolderTree => ("\u{e8b7}", "資料夾樹", ""),
        QueryLocks => ("\u{e72e}", "查詢檔案占用", ""),
        Compress => ("\u{f012}", "壓縮成 ZIP", ""),
        Extract => ("\u{e896}", "解壓縮至…", ""),
        Timeline => ("\u{e81c}", "操作紀錄", "Ctrl+Shift+H"),
        Undo => ("\u{e7a7}", "復原", "Ctrl+Z"),
        Collect => ("\u{e710}", "加入暫存籃", "Ctrl+B"),
        ShowBasket => ("\u{e7bf}", "暫存籃", "Ctrl+Shift+B"),
        Back => ("\u{e72b}", "上一頁", "Alt+←"),
        Forward => ("\u{e72a}", "下一頁", "Alt+→"),
        Up => ("\u{e74a}", "上一層", "Alt+↑"),
        Reload => ("\u{e72c}", "重新整理", "F5"),
        Address => ("\u{e70f}", "輸入路徑", "Ctrl+L"),
        Search => ("\u{e721}", "搜尋此資料夾", "Ctrl+F"),
        ClearQuery => ("\u{e711}", "結束搜尋", "Esc"),
        Tab => ("\u{e710}", "新增分頁", "Ctrl+T"),
        Close => ("\u{e711}", "關閉分頁", "Ctrl+W"),
        Pin => ("\u{e734}", "收藏目前資料夾", "Ctrl+D"),
        Swap => ("\u{e8ab}", "交換左右欄", ""),
        New => ("\u{e8f4}", "新增資料夾", "Ctrl+Shift+N"),
        Rename => ("\u{e8ac}", "重新命名", "F2"),
        Copy => ("\u{e8c8}", "複製", "Ctrl+C"),
        Cut => ("\u{e8c6}", "剪下", "Ctrl+X"),
        Paste => ("\u{e77f}", "貼上", "Ctrl+V"),
        Delete => ("\u{e74d}", "移到資源回收筒", "Del"),
        SelectAll => ("\u{e8b3}", "全選", "Ctrl+A"),
        Open => ("\u{e8e5}", "開啟", "Enter"),
        Preview => ("\u{e890}", "預覽", "Space"),
        Properties => ("\u{e946}", "內容", "Alt+Enter"),
        FullPath => ("\u{e71b}", "複製完整路徑", "Ctrl+Shift+C"),
        ToOther => ("\u{e8c8}", "複製到對側", "F8"),
        MoveOther => ("\u{e8de}", "移到對側", "F6"),
        Split => ("\u{e89f}", "雙欄", "F9"),
        Hidden => ("\u{ed1a}", "隱藏項目", "Ctrl+H"),
        Explorer => ("\u{e8da}", "在檔案總管開啟", ""),
        NewFromSelection => ("\u{e8a7}", "在新分頁開啟", ""),
        Parent => ("\u{e838}", "開啟所在位置", ""),
        OtherHere => ("\u{e8b5}", "在對側開啟目前位置", ""),
    }
}
#[derive(Clone)]
struct DragFiles(Arc<Vec<(PathBuf, bool)>>);
impl Render for DragFiles {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        drag_preview(self.0.len())
    }
}

fn drag_preview(count: usize) -> Div {
    line()
        .rounded_md()
        .bg(rgb(TEAL))
        .px_3()
        .py_2()
        .gap_2()
        .text_color(rgb(PAPER))
        .child(icon("\u{e8b7}", PAPER, 15.))
        .child(format!("{count} 個項目"))
}

impl Render for Browser {
    fn render(&mut self, w: &mut Window, cx: &mut Cx) -> impl IntoElement {
        if !cx.has_active_drag() {
            self.file_drag = Default::default();
        }
        self.sync_watchers();
        if !self.space.visible {
            self.scroll_marquee(w, cx);
        }
        let bounds = w.viewport_size();
        let width = f32::from(bounds.width);
        self.sync_tree(cx);
        let side = self.rail_width(width);
        let tree_width = self.dock_width(width);
        let panel_width = self.pane_width(width);
        let mut body = div()
            .flex()
            .flex_row()
            .w_full()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .when(side > 0., |d| d.child(self.sidebar(side, cx)))
            .when(tree_width > 0., |d| {
                d.child(self.tree_panel(tree_width, cx))
            });
        if self.space.visible {
            body = body.child(self.space_workspace(
                width - side,
                f32::from(bounds.height) - TOOLBAR_H,
                cx,
            ));
        } else {
            for p in 0..2 {
                if !self.single || self.active == p {
                    body = body.child(self.pane(p, panel_width, w, cx))
                }
            }
        }
        let mut root = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(PAPER))
            .font_family(FONT)
            .text_size(px(14.))
            .text_color(rgb(INK))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, w, cx| {
                this.resize_tree(e, w, cx);
                if let Some((p, last, ratio)) = this.drag_scroll {
                    if e.dragging() {
                        let handle = this.panels[p].tab().scroll.0.borrow().base_handle.clone();
                        let off = handle.offset().y - (e.position.y - last) * ratio;
                        handle
                            .set_offset(point(px(0.), off.min(px(0.)).max(-handle.max_offset().y)));
                        this.drag_scroll = Some((p, e.position.y, ratio));
                        cx.notify()
                    } else {
                        this.drag_scroll = None
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.end_tree_resize();
                    this.drag_scroll = None;
                }),
            )
            .child(self.toolbar(width, cx))
            .child(body)
            .when(!self.space.visible, |d| {
                d.child(self.footer(cx)).child(self.marquee_events(cx))
            });
        root = self.drag_events(root, cx);
        if !self.space.visible {
            if self.crumb_menu.is_some() {
                root = root.child(self.folder_popup(bounds, cx));
            } else if self.more_open {
                root = root.child(self.popup(
                    point(bounds.width - px(COMMAND_MENU_W + 148.), px(TOOLBAR_H - 4.)),
                    bounds,
                    cx,
                ));
            } else if let Some(menu) = &self.menu {
                root = root.child(self.popup(menu.at, bounds, cx));
            }
        }
        if self.jobs_open {
            root = root.child(self.jobs_panel(cx));
        }
        if self.space.visible
            && (self.space.review.draft.is_some()
                || self.space.review.preview.is_some()
                || self.space.confirm.is_some())
        {
            root = root.child(self.space_overlay(bounds, cx));
        }
        if let Some(dialog) = &self.dialog {
            root = root.child(self.modal(dialog, bounds, cx))
        }
        if let Some(panel) = &self.rename_panel {
            root = root.child(self.batch_window(panel, w, cx))
        }
        root
    }
}
