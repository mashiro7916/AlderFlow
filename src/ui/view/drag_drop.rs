//! Route every file drop through a single destination and operation decision.
//! A directory under the pointer takes precedence over its enclosing pane.
use super::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::HWND;
use std::{
    path::{Component, Prefix},
    rc::Rc,
    time::Duration,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_SHIFT};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    Pane,
    Folder,
    Tab(u64),
    Breadcrumb,
    Sidebar,
    Tree,
}

#[derive(PartialEq, Eq)]
struct Target {
    pane: usize,
    path: PathBuf,
    place: Place,
    read_only: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Effect {
    Copy,
    Move,
    Extract,
    Blocked(&'static str),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Keys {
    copy: bool,
    move_files: bool,
}

impl Keys {
    fn current() -> Self {
        // GPUI supplies empty event modifiers for Windows Explorer drops.
        unsafe {
            Self {
                copy: GetKeyState(VK_CONTROL.0 as i32) < 0,
                move_files: GetKeyState(VK_SHIFT.0 as i32) < 0,
            }
        }
    }
}

fn same_drive(a: &Path, b: &Path) -> bool {
    fn prefix(path: &Path) -> Option<Prefix<'_>> {
        match path.components().next() {
            Some(Component::Prefix(value)) => Some(value.kind()),
            _ => None,
        }
    }
    match (prefix(a), prefix(b)) {
        (
            Some(Prefix::Disk(x) | Prefix::VerbatimDisk(x)),
            Some(Prefix::Disk(y) | Prefix::VerbatimDisk(y)),
        ) => x.eq_ignore_ascii_case(&y),
        (
            Some(Prefix::UNC(host, share) | Prefix::VerbatimUNC(host, share)),
            Some(Prefix::UNC(other, remote) | Prefix::VerbatimUNC(other, remote)),
        ) => host.eq_ignore_ascii_case(other) && share.eq_ignore_ascii_case(remote),
        _ => false,
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    a == b || a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}

enum Origin {
    Local,
    External,
    Archive(ArchiveDrag),
}

struct Incoming {
    files: DragFiles,
    origin: Origin,
}

impl Incoming {
    fn local(files: &DragFiles) -> Self {
        Self {
            files: files.clone(),
            origin: Origin::Local,
        }
    }

    fn external(files: &ExternalPaths) -> Self {
        Self {
            files: DragFiles(Arc::new(
                files.paths().iter().cloned().map(|p| (p, false)).collect(),
            )),
            origin: Origin::External,
        }
    }

    fn packed(drag: &ArchiveDrag) -> Self {
        Self {
            files: drag.files.clone(),
            origin: Origin::Archive(drag.clone()),
        }
    }

    fn effect(&self, dest: &Target, keys: Keys) -> Effect {
        if dest.read_only {
            return Effect::Blocked(crate::tr!("無法放入此位置", "ここにはドロップできません", "Can’t drop here"));
        }
        if self.files.0.is_empty() {
            return Effect::Blocked(crate::tr!("沒有可拖曳的項目", "ドラッグできる項目がありません", "No items to drag"));
        }
        if matches!(&self.origin, Origin::Archive(_)) {
            return Effect::Extract;
        }
        let items = &self.files.0;
        // These inexpensive checks drive the preview. The shell worker also resolves
        // canonical paths (including junctions) before submitting any file operation.
        if items
            .iter()
            .any(|(path, _)| dest.path.ancestors().any(|p| same_path(p, path)))
        {
            return Effect::Blocked(crate::tr!(
                "不能拖到自己或自己的子資料夾",
                "自分自身やそのサブフォルダーにはドロップできません",
                "Can’t drop an item into itself or a subfolder"
            ));
        }
        // GPUI ExternalPaths only retains paths, not the OLE allowed effects.
        // Neither Shift nor the drive letter grants permission to move originals.
        if matches!(&self.origin, Origin::External)
            || keys.copy
            || (!keys.move_files && !items.iter().all(|(p, _)| same_drive(p, &dest.path)))
        {
            return Effect::Copy;
        }
        if items
            .iter()
            .any(|(p, _)| p.parent().is_some_and(|dir| same_path(dir, &dest.path)))
        {
            return Effect::Blocked(crate::tr!(
                "項目已在這裡，按住 Ctrl 可建立副本",
                "すでにここにあります。Ctrl キーを押しながらコピーできます",
                "Already here. Hold Ctrl to make a copy"
            ));
        }
        Effect::Move
    }
}

struct Hover {
    target: Rc<Target>,
    keys: Keys,
    effect: Effect,
    // Dropping this task cancels a pending spring-open on pointer exit.
    _delay: Option<Task<()>>,
}

#[derive(Default)]
pub(in crate::ui) struct DragSession {
    incoming: Option<Incoming>,
    hover: Option<Hover>,
    // After a spring-open the list under a stationary pointer changes. Do not
    // accidentally land in the first child until the user moves the pointer.
    opened: Option<(usize, Point<Pixels>, PathBuf)>,
}

impl DragSession {
    fn target(&self, hit: &Rc<Target>, pos: Point<Pixels>) -> Rc<Target> {
        if let Some((pane, origin, path)) = &self.opened
            && *pane == hit.pane
            && matches!(hit.place, Place::Folder | Place::Pane)
            && (f32::from(pos.x - origin.x)).abs() < 6.
            && (f32::from(pos.y - origin.y)).abs() < 6.
        {
            return Rc::new(Target {
                pane: *pane,
                path: path.clone(),
                place: Place::Pane,
                read_only: false,
            });
        }
        hit.clone()
    }
}

// Windows GPUI captures the mouse on press but does not export native drags.
fn export_owner(event: &MouseMoveEvent, bounds: Bounds<Pixels>, w: &Window) -> Option<HWND> {
    if event.pressed_button != Some(MouseButton::Left) {
        return None;
    }
    let handle = HasWindowHandle::window_handle(w).ok()?;
    let RawWindowHandle::Win32(native) = handle.as_raw() else {
        return None;
    };
    let owner = HWND(native.hwnd.get() as _);
    (!bounds.contains(&event.position) || shell::drag::over_other_window(owner)).then_some(owner)
}

impl Browser {
    fn export_files(&mut self, owner: HWND, files: DragFiles, w: &mut Window, cx: &mut Cx) {
        self.file_drag = DragSession::default();
        cx.stop_active_drag(w);
        cx.stop_propagation();
        cx.notify();
        if files.0.is_empty() {
            return;
        }
        // Let the mouse callback and App borrow unwind before entering OLE.
        cx.spawn(async move |this, cx| {
            let paths = files.0.iter().map(|(path, _)| path.as_path());
            if let Err(message) = shell::drag::start(owner, paths) {
                let _ = this.update(cx, |this, cx| {
                    if matches!(this.dialog, Some(Modal::Basket { .. })) {
                        this.problem = message;
                    } else {
                        this.error(message);
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(super) fn drag_events(&self, root: Div, cx: &Cx) -> Div {
        root.on_drag_move(cx.listener(|this, e: &DragMoveEvent<DragFiles>, w, cx| {
            if let Some(owner) = export_owner(&e.event, e.bounds, w) {
                this.export_files(owner, e.drag(cx).clone(), w, cx);
            } else if this.file_drag.incoming.is_none() {
                this.file_drag.incoming = Some(Incoming::local(e.drag(cx)));
            }
        }))
        // The basket is an export-only source. Its drag must never match a
        // pane's internal move handler or trigger spring-open behind the modal.
        .on_drag_move(cx.listener(|this, e: &DragMoveEvent<basket_view::BasketDrag>, w, cx| {
            if let Some(owner) = export_owner(&e.event, e.bounds, w) {
                let files = this.basket_drag_files(e.drag(cx));
                this.export_files(owner, files, w, cx);
            }
        }))
        .on_drag_move(
            cx.listener(|this, e: &DragMoveEvent<ExternalPaths>, _, cx| {
                if this.file_drag.incoming.is_none() {
                    this.file_drag.incoming = Some(Incoming::external(e.drag(cx)));
                }
            }),
        )
        .on_drag_move(cx.listener(|this, e: &DragMoveEvent<ArchiveDrag>, _, cx| {
            if this.file_drag.incoming.is_none() {
                this.file_drag.incoming = Some(Incoming::packed(e.drag(cx)));
            }
        }))
        .on_mouse_move(cx.listener(|this, _, _, cx| {
            // Only reached when a child drop target did not consume the move.
            if this.file_drag.hover.take().is_some() {
                this.file_drag.opened = None;
                cx.notify();
            }
        }))
        .on_modifiers_changed(cx.listener(|this, e: &ModifiersChangedEvent, _, cx| {
            if let (Some(hover), Some(incoming)) =
                (&mut this.file_drag.hover, &this.file_drag.incoming)
            {
                hover.keys = Keys {
                    copy: e.modifiers.control,
                    move_files: e.modifiers.shift,
                };
                hover.effect = incoming.effect(&hover.target, hover.keys);
                cx.notify();
            }
        }))
        .on_file_drop_exit(cx.listener(|this, _, _, cx| {
            this.file_drag = DragSession::default();
            cx.notify();
        }))
        .on_mouse_exit(cx.listener(|this, _, _, cx| {
            if this.file_drag.hover.take().is_some() {
                this.file_drag.opened = None;
                cx.notify();
            }
        }))
    }

    pub(super) fn file_target(
        &self,
        element: Stateful<Div>,
        p: usize,
        path: &Path,
        place: Place,
        read_only: bool,
        cx: &Cx,
    ) -> Stateful<Div> {
        let target = Rc::new(Target {
            pane: p,
            path: path.to_owned(),
            place,
            read_only,
        });
        let active = self.file_drag.hover.as_ref().filter(|h| h.target == target);
        let color = if active.is_some_and(|h| matches!(h.effect, Effect::Blocked(_))) {
            RED
        } else {
            TEAL
        };
        let over = target.clone();
        let external = target.clone();
        let packed = target.clone();
        element
            .when(active.is_some(), |d| {
                if place == Place::Pane {
                    d.border_1().border_color(rgb(color))
                } else {
                    d.bg(rgb(MINT)).border_1().border_color(rgb(color))
                }
            })
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, w, cx| {
                if cx.has_active_drag() && this.file_drag.incoming.is_some() {
                    cx.stop_propagation();
                    this.hover_file_target(&over, e.position, w, cx);
                }
            }))
            .on_drop(cx.listener(move |this, files: &DragFiles, w, cx| {
                this.drop_files(&target, Incoming::local(files), w, cx);
            }))
            .on_drop(cx.listener(move |this, files: &ExternalPaths, w, cx| {
                this.drop_files(&external, Incoming::external(files), w, cx);
            }))
            .on_drop(cx.listener(move |this, drag: &ArchiveDrag, w, cx| {
                this.drop_files(&packed, Incoming::packed(drag), w, cx);
            }))
    }

    fn hover_file_target(
        &mut self,
        hit: &Rc<Target>,
        pos: Point<Pixels>,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        let target = self.file_drag.target(hit, pos);
        if Rc::ptr_eq(&target, hit) {
            self.file_drag.opened = None;
        }
        let Some(input) = &self.file_drag.incoming else {
            return;
        };
        let keys = Keys::current();
        if let Some(hover) = &mut self.file_drag.hover
            && hover.target == target
        {
            if hover.keys != keys {
                hover.keys = keys;
                hover.effect = input.effect(&target, keys);
                cx.notify();
            }
            return;
        }
        let effect = input.effect(&target, keys);
        let tab = self.panels[target.pane].tab();
        let tab_id = tab.id;
        let delay_ms = match target.place {
            Place::Tab(id) if id != tab_id => Some(450),
            Place::Folder
                if !target.read_only
                    && !matches!(effect, Effect::Blocked(_))
                    && tab.path != target.path =>
            {
                Some(700)
            }
            _ => None,
        };
        let delay = delay_ms.map(|ms| {
            let wait = cx.background_executor().timer(Duration::from_millis(ms));
            let to = target.clone();
            cx.spawn_in(w, async move |this, cx| {
                wait.await;
                let _ = this.update_in(cx, |this, w, cx| {
                    if !cx.has_active_drag()
                        || this.dialog.is_some()
                        || this.space.visible
                        || !this
                            .file_drag
                            .hover
                            .as_ref()
                            .is_some_and(|h| Rc::ptr_eq(&h.target, &to))
                    {
                        return;
                    }
                    let p = to.pane;
                    if this.panels[p].tab().id != tab_id {
                        return;
                    }
                    match to.place {
                        Place::Tab(id) => {
                            if let Some(i) = this.panels[p]
                                .tabs
                                .iter()
                                .position(|t| t.id == id && t.path == to.path)
                            {
                                this.switch(p, i, cx);
                            }
                        }
                        Place::Folder => {
                            this.navigate(p, to.path.clone(), cx);
                            this.file_drag.opened = Some((p, w.mouse_position(), to.path.clone()));
                        }
                        _ => {}
                    }
                });
            })
        });
        self.file_drag.hover = Some(Hover {
            target,
            keys,
            effect,
            _delay: delay,
        });
        cx.notify();
    }

    fn drop_files(&mut self, hit: &Rc<Target>, input: Incoming, w: &mut Window, cx: &mut Cx) {
        let dest = self.file_drag.target(hit, w.mouse_position());
        self.file_drag = DragSession::default();
        self.activate(dest.pane, w, cx);
        let effect = input.effect(&dest, Keys::current());
        let paths = input
            .files
            .0
            .iter()
            .map(|(path, _)| path.clone())
            .collect::<Vec<_>>();
        match effect {
            Effect::Blocked(reason) => self.error(reason),
            Effect::Copy | Effect::Move => {
                self.transfer_files(paths, dest.path.clone(), effect == Effect::Move);
            }
            Effect::Extract => {
                if let Origin::Archive(drag) = input.origin {
                    let request =
                        Extraction::inside(drag.index, drag.base, paths, dest.path.clone());
                    self.prompt(Modal::Extract(request), w, cx);
                }
            }
        }
        cx.notify();
    }

    pub(super) fn drag_footer(&self) -> Option<Div> {
        let h = self.file_drag.hover.as_ref()?;
        let input = self.file_drag.incoming.as_ref()?;
        let n = input.files.0.len();
        let (label, color) = match h.effect {
            Effect::Copy => (crate::tf!("複製 {n} 項至", "{n} 項目のコピー先", "Copy ({n}) to"), TEAL),
            Effect::Move => (crate::tf!("移動 {n} 項至", "{n} 項目の移動先", "Move ({n}) to"), TEAL),
            Effect::Extract => (crate::tf!("解壓縮 {n} 項至", "{n} 項目の展開先", "Extract ({n}) to"), TEAL),
            Effect::Blocked(reason) => (reason.to_owned(), RED),
        };
        Some(
            line()
                .w_full()
                .h(px(FOOTER_H))
                .flex_shrink_0()
                .px_3()
                .gap_2()
                .border_t_1()
                .border_color(rgb(BORDER))
                .bg(rgb(if color == RED { DANGER_WASH } else { MINT }))
                .text_size(px(13.))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(rgb(color))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(label),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_ellipsis_start()
                        .text_color(rgb(INK))
                        .child(h.target.path.display().to_string()),
                )
                .when(matches!(&input.origin, Origin::External) && h.effect == Effect::Copy, |d| {
                    d.child(minor(crate::tr!(
                        "從外部拖入僅複製",
                        "外部からはコピーのみ",
                        "External drops are copy-only"
                    )))
                })
                .when(matches!(&input.origin, Origin::Local), |d| {
                    d.child(minor(crate::tr!(
                        "Ctrl 複製　Shift 移動",
                        "Ctrl でコピー　Shift で移動",
                        "Ctrl to copy · Shift to move"
                    )))
                }),
        )
    }
}
