type UiLabel = (&'static str, &'static str);

// For controls keyed by their original caption, only the displayed text changes.
macro_rules! ui_label {
    ($zh:literal, $ja:literal, $en:literal) => {
        ($zh, crate::tr!($zh, $ja, $en))
    };
}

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
mod frequent_view;
mod tags_view;
mod workspace_view;
mod gallery;
mod lock_view;
mod pane;
mod quick_filter_bar;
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
const COMMAND_MENU_W: f32 = 308.;
const FONT: &str = "Microsoft JhengHei UI";

#[derive(Default)]
pub(super) struct KeyboardNav {
    menu_command: Option<Cmd>,
    menu_scroll: ScrollHandle,
    basket_row: usize,
    basket_focus: Option<FocusHandle>,
}

// Native button activation on key-up keeps mouse, Enter and Space on the
// same click handler. Only enabled controls enter the modal tab sequence.
trait KeyboardButton {
    fn keyboard_button(self) -> Self;
}

impl KeyboardButton for Stateful<Div> {
    fn keyboard_button(self) -> Self {
        self.tab_index(0)
            .focus_visible(|d| d.border_2().border_color(rgb(INK)))
    }
}

fn label_width(w: &Window, label: &'static str, size: f32) -> f32 {
    let run = TextRun {
        len: label.len(),
        font: font(FONT),
        ..Default::default()
    };
    f32::from(w.text_system().layout_line(label.to_owned(), px(size), &[run], None).width).ceil()
}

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
fn empty_state(glyph: &'static str, message: &'static str, failed: bool) -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .justify_center()
        .items_center()
        .px_4()
        .gap_2()
        .child(icon(glyph, if failed { RED } else { MUTED }, 28.))
        .child(
            div()
                .text_center()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(15.))
                .text_color(rgb(if failed { RED } else { SECONDARY }))
                .child(message),
        )
}

fn file_icon(e: &Entry) -> Div {
    if e.dir {
        return icon("\u{e8b7}", GOLD, 17.);
    }
    path_icon(&e.path)
}

fn path_icon(path: &Path) -> Div {
    let ext = path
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
fn desc(c: Cmd) -> (&'static str, UiLabel, &'static str) {
    use Cmd::*;
    match c {
        FolderTree => ("\u{e8b7}", ui_label!("資料夾樹", "フォルダーツリー", "Folder tree"), ""),
        QueryLocks => ("\u{e72e}", ui_label!("查詢檔案占用", "使用中のアプリを確認", "Check file locks"), ""),
        Compress => ("\u{f012}", ui_label!("壓縮成 ZIP", "ZIP に圧縮", "Compress to ZIP"), ""),
        Extract => ("\u{e896}", ui_label!("解壓縮至…", "展開先を選択…", "Extract to…"), ""),
        Timeline => ("\u{e81c}", ui_label!("操作紀錄", "操作履歴", "History"), "Ctrl+Shift+H"),
        Undo => ("\u{e7a7}", ui_label!("復原", "元に戻す", "Undo"), "Ctrl+Z"),
        Workspaces => ("\u{e8a9}", ui_label!("工作空間", "ワークスペース", "Workspaces"), ""),
        BrowseTags => ("\u{e8ec}", ui_label!("檔案標籤", "ファイルタグ", "File tags"), ""),
        EditTags => ("\u{e8ec}", ui_label!("編輯標籤…", "タグを編集…", "Edit tags…"), ""),
        Flat => ("\u{e8fd}", ui_label!("平面檢視", "フラット表示", "Flat view"), "Ctrl+Shift+L"),
        CopyTree => ("\u{e8c8}", ui_label!("保留資料夾結構複製到…", "階層を保ってコピー…", "Copy with folder structure…"), ""),
        FlatFolder => ("\u{e8fd}", ui_label!("以平面檢視開啟", "フラット表示で開く", "Open in flat view"), ""),
        ToggleFrequent => ("\u{e718}", ui_label!("加入常用", "よく使うファイルに追加", "Add to Frequent"), ""),
        Collect => ("\u{e710}", ui_label!("加入暫存籃", "バスケットに追加", "Add to basket"), "Ctrl+B"),
        ShowBasket => ("\u{e7bf}", ui_label!("暫存籃", "バスケット", "Basket"), "Ctrl+Shift+B"),
        Back => ("\u{e72b}", ui_label!("上一頁", "戻る", "Back"), "Alt+←"),
        Forward => ("\u{e72a}", ui_label!("下一頁", "進む", "Forward"), "Alt+→"),
        Up => ("\u{e74a}", ui_label!("上一層", "上へ", "Up"), "Alt+↑"),
        Reload => ("\u{e72c}", ui_label!("重新整理", "更新", "Refresh"), "F5"),
        Address => ("\u{e70f}", ui_label!("輸入路徑", "パスを入力", "Enter path"), "Ctrl+L"),
        Search => ("\u{e721}", ui_label!("搜尋此資料夾", "このフォルダーを検索", "Search this folder"), "Ctrl+F"),
        ClearQuery => ("\u{e711}", ui_label!("結束搜尋", "検索を終了", "Close search"), "Esc"),
        Tab => ("\u{e710}", ui_label!("新增分頁", "新しいタブ", "New tab"), "Ctrl+T"),
        Close => ("\u{e711}", ui_label!("關閉分頁", "タブを閉じる", "Close tab"), "Ctrl+W"),
        Pin => ("\u{e734}", ui_label!("收藏目前資料夾", "お気に入りに追加", "Add to favorites"), "Ctrl+D"),
        Swap => ("\u{e8ab}", ui_label!("交換左右欄", "左右を入れ替え", "Swap panes"), ""),
        New => ("\u{e8f4}", ui_label!("新增資料夾", "新しいフォルダー", "New folder"), "Ctrl+Shift+N"),
        Rename => ("\u{e8ac}", ui_label!("重新命名", "名前の変更", "Rename"), "F2"),
        Copy => ("\u{e8c8}", ui_label!("複製", "コピー", "Copy"), "Ctrl+C"),
        Cut => ("\u{e8c6}", ui_label!("剪下", "切り取り", "Cut"), "Ctrl+X"),
        Paste => ("\u{e77f}", ui_label!("貼上", "貼り付け", "Paste"), "Ctrl+V"),
        Delete => ("\u{e74d}", ui_label!("移到資源回收筒", "ごみ箱に移動", "Move to Recycle Bin"), "Del"),
        SelectAll => ("\u{e8b3}", ui_label!("全選", "すべて選択", "Select all"), "Ctrl+A"),
        Open => ("\u{e8e5}", ui_label!("開啟", "開く", "Open"), "Enter"),
        Preview => ("\u{e890}", ui_label!("預覽", "プレビュー", "Preview"), "Space"),
        Properties => ("\u{e946}", ui_label!("內容", "プロパティ", "Properties"), "Alt+Enter"),
        FullPath => ("\u{e71b}", ui_label!("複製完整路徑", "フルパスをコピー", "Copy full path"), "Ctrl+Shift+C"),
        ToOther => ("\u{e8c8}", ui_label!("複製到對側", "反対側にコピー", "Copy to other pane"), "F8"),
        MoveOther => ("\u{e8de}", ui_label!("移到對側", "反対側に移動", "Move to other pane"), "F6"),
        Split => ("\u{e89f}", ui_label!("雙欄", "2 画面", "Split"), "F9"),
        Hidden => ("\u{ed1a}", ui_label!("隱藏項目", "隠しファイル", "Hidden items"), "Ctrl+H"),
        Explorer => ("\u{e8da}", ui_label!("在檔案總管開啟", "エクスプローラーで開く", "Open in File Explorer"), ""),
        NewFromSelection => ("\u{e8a7}", ui_label!("在新分頁開啟", "新しいタブで開く", "Open in new tab"), ""),
        Parent => ("\u{e838}", ui_label!("開啟所在位置", "保存場所を開く", "Open file location"), ""),
        OtherHere => ("\u{e8b5}", ui_label!("在對側開啟目前位置", "反対側で同じ場所を開く", "Open here in other pane"), ""),
    }
}
#[derive(Clone)]
struct DragFiles(Arc<Vec<(PathBuf, bool)>>);
impl Render for DragFiles {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        drag_preview(self.0.len())
    }
}

fn item_count(n: usize) -> String {
    if n == 1 {
        crate::tr!("1 個項目", "1 項目", "1 item").to_owned()
    } else {
        crate::tf!("{n} 個項目", "{n} 項目", "{n} items")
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
        .child(item_count(count))
}

impl Render for Browser {
    fn render(&mut self, w: &mut Window, cx: &mut Cx) -> impl IntoElement {
        if !cx.has_active_drag() {
            self.file_drag = Default::default();
        }
        self.sync_watchers();
        self.sync_filter_inputs(cx);
        if !self.space.visible {
            self.scroll_marquee(w, cx);
        }
        if matches!(self.dialog, Some(Modal::Basket { .. })) {
            self.keyboard_nav.basket_focus.get_or_insert_with(|| cx.focus_handle().tab_stop(true));
        }
        if !self.more_open && self.menu.is_none() && self.keyboard_nav.menu_command.take().is_some() {
            self.keyboard_nav.menu_scroll = ScrollHandle::new();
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
            .child(self.toolbar(width, w, cx))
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
