//! Single-line GPUI editor. Text services report UTF-16, while shaping and slicing use UTF-8.

use super::theme::{DIM, INK, rgb};
use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId, KeyBinding,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ShapedLine,
    SharedString, Style, TextRun, UTF16Selection, UnderlineStyle, Window, actions, div, fill,
    point, prelude::*, px, relative, size,
};
use unicode_segmentation::UnicodeSegmentation;

actions!(
    alder_input,
    [
        Backspace,
        Delete,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        SelectAll,
        Home,
        End,
        SelectHome,
        SelectEnd,
        Copy,
        Cut,
        Paste,
        Submit,
        Cancel,
    ]
);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputEvent {
    Submit,
    Cancel,
    Changed,
}

pub fn init(cx: &mut App) {
    let context = Some("AlderInput");
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("shift-home", SelectHome, context),
        KeyBinding::new("shift-end", SelectEnd, context),
        KeyBinding::new("ctrl-a", SelectAll, context),
        KeyBinding::new("ctrl-c", Copy, context),
        KeyBinding::new("ctrl-x", Cut, context),
        KeyBinding::new("ctrl-v", Paste, context),
        KeyBinding::new("enter", Submit, context),
        KeyBinding::new("escape", Cancel, context),
    ]);
}

pub struct Input {
    focus_handle: FocusHandle,
    content: SharedString,
    placeholder: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    last_layout: Option<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    scroll_x: Pixels,
    is_selecting: bool,
    pending_text_sync: bool,
    pending_selection_sync: bool,
}

impl EventEmitter<InputEvent> for Input {}

impl Focusable for Input {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn single_line(text: &str) -> String {
    text.replace("\r\n", " ")
        .replace(['\r', '\n', '\u{2028}', '\u{2029}'], " ")
}

impl Input {
    // Only the shared modal editor joins the dialog's tab order. Pane filters
    // retain their own Tab-to-switch-pane and IME behavior.
    pub(super) fn dialog_field(mut self) -> Self {
        self.focus_handle = self.focus_handle.tab_stop(true);
        self
    }

    pub fn new(value: String, placeholder: String, cx: &mut Context<Self>) -> Self {
        let content: SharedString = single_line(&value).into();
        let end = content.len();
        Self {
            focus_handle: cx.focus_handle(),
            content,
            placeholder: single_line(&placeholder).into(),
            selected_range: end..end,
            selection_reversed: false,
            marked_range: None,
            last_layout: None,
            last_bounds: None,
            scroll_x: px(0.),
            is_selecting: false,
            pending_text_sync: false,
            pending_selection_sync: false,
        }
    }

    pub fn set(&mut self, value: String, cx: &mut Context<Self>) {
        self.content = single_line(&value).into();
        let end = self.content.len();
        self.selected_range = end..end;
        self.selection_reversed = false;
        self.marked_range = None;
        self.is_selecting = false;
        self.last_layout = None;
        self.scroll_x = px(0.);
        self.pending_text_sync = true;
        cx.notify();
    }

    pub(super) fn composing(&self) -> bool {
        self.marked_range.is_some()
    }

    pub(super) fn sync_filter(&mut self, text: &str, placeholder: &'static str, changed_tab: bool, cx: &mut Context<Self>) {
        if self.placeholder.as_ref() != placeholder {
            self.placeholder = placeholder.into();
            cx.notify();
        }
        if changed_tab || (self.marked_range.is_none() && self.content.as_ref() != text) {
            self.set(text.to_owned(), cx);
        }
    }

    pub fn value(&self) -> String {
        self.content.to_string()
    }

    pub fn select_all_text(&mut self, cx: &mut Context<Self>) {
        self.selected_range = 0..self.content.len();
        self.selection_reversed = false;
        self.pending_selection_sync = true;
        cx.notify();
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    // Keep the initial end of a selection anchored even when the caret crosses it.
    fn place(&mut self, offset: usize, extend: bool, window: &Window, cx: &mut Context<Self>) {
        let anchor = if !extend {
            offset
        } else if self.selection_reversed {
            self.selected_range.end
        } else {
            self.selected_range.start
        };
        self.selected_range = anchor.min(offset)..anchor.max(offset);
        self.selection_reversed = offset < anchor;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn step(&mut self, right: bool, extend: bool, window: &Window, cx: &mut Context<Self>) {
        let offset = if !extend && !self.selected_range.is_empty() {
            if right {
                self.selected_range.end
            } else {
                self.selected_range.start
            }
        } else if right {
            self.next_boundary(self.cursor_offset())
        } else {
            self.previous_boundary(self.cursor_offset())
        };
        self.place(offset, extend, window, cx);
    }

    fn erase(&mut self, right: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.step(right, true, window, cx);
        }
        if !self.selected_range.is_empty() {
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    fn copy_selection(&self, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            self.copy_selection(cx);
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    fn paste_text(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace_text_in_range(None, &text, window, cx);
        }
    }

    fn index_at(&self, position: Point<Pixels>) -> usize {
        let (Some(bounds), Some(line)) = (self.last_bounds, self.last_layout.as_ref()) else {
            return self.cursor_offset();
        };
        if self.content.is_empty() || line.text != self.content {
            return 0;
        }
        let index = line.closest_index_for_x(position.x - bounds.left() + self.scroll_x);
        if index == self.content.len() {
            return index;
        }
        self.content
            .grapheme_indices(true)
            .take_while(|(start, _)| *start <= index)
            .last()
            .map_or(0, |(start, _)| start)
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        self.is_selecting = true;
        if event.click_count >= 2 {
            self.select_all_text(cx);
        } else {
            self.place(
                self.index_at(event.position),
                event.modifiers.shift,
                window,
                cx,
            );
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_selecting {
            self.place(self.index_at(event.position), true, window, cx);
        }
    }

    // All edits, including provisional IME composition, use the same replacement path.
    fn replace(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        composing: bool,
        selection: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());
        let text = single_line(text);
        let changed = &self.content[range.clone()] != text.as_str();
        let start = range.start;
        let end = start + text.len();
        if changed {
            let mut content = self.content.to_string();
            content.replace_range(range, &text);
            self.content = content.into();
        }
        self.marked_range = (composing && !text.is_empty()).then_some(start..end);
        self.selected_range = if let Some(selected) = selection {
            // The IME selection is relative to the newly inserted composition.
            let base = self.offset_to_utf16(start);
            let len = text.encode_utf16().count();
            self.range_from_utf16(&(base + selected.start.min(len)..base + selected.end.min(len)))
        } else {
            end..end
        };
        self.selection_reversed = false;
        window.notify_text_input_changed(&self.focus_handle);
        if changed {
            cx.emit(InputEvent::Changed);
        }
        cx.notify();
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8_offset = 0;
        let mut utf16_count = 0;

        for ch in self.content.chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count += ch.len_utf16();
            utf8_offset += ch.len_utf8();
        }

        utf8_offset
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;

        for ch in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }

        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }
}

impl EntityInputHandler for Input {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_range = self.range_from_utf16(&range_utf16);
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace(range_utf16, new_text, false, None, window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace(
            range_utf16,
            new_text,
            true,
            new_selected_range_utf16,
            window,
            cx,
        );
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range_utf16);
        let x = |offset| {
            let offset_x = self
                .last_layout
                .as_ref()
                .filter(|line| line.text == self.content)
                .map_or(px(0.), |line| line.x_for_index(offset));
            (bounds.left() + offset_x - self.scroll_x)
                .max(bounds.left())
                .min(bounds.right())
        };
        Some(Bounds::from_corners(
            point(x(range.start), bounds.top()),
            point(x(range.end), bounds.bottom()),
        ))
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range_utf16, bounds, window, cx)
            .into_iter()
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        point: gpui::Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        self.last_bounds?.localize(&point)?;
        Some(self.offset_to_utf16(self.index_at(point)))
    }
}

struct TextElement {
    input: Entity<Input>,
}

struct PrepaintState {
    line: Option<ShapedLine>,
    scroll_x: Pixels,
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.input.read(cx);
        let content = input.content.clone();
        let cursor = input.cursor_offset();
        let style = window.text_style();

        let (display_text, text_color) = if content.is_empty() {
            (input.placeholder.clone(), rgb(DIM).into())
        } else {
            (content, style.color)
        };

        let run = TextRun {
            len: display_text.len(),
            font: style.font(),
            color: text_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs: Vec<TextRun> = if let Some(marked_range) = input.marked_range.as_ref() {
            vec![
                TextRun {
                    len: marked_range.start,
                    ..run.clone()
                },
                TextRun {
                    len: marked_range.end - marked_range.start,
                    underline: Some(UnderlineStyle {
                        color: Some(run.color),
                        thickness: px(1.0),
                        wavy: false,
                    }),
                    ..run.clone()
                },
                TextRun {
                    len: display_text.len() - marked_range.end,
                    ..run
                },
            ]
            .into_iter()
            .filter(|run| run.len > 0)
            .collect()
        } else {
            vec![run]
        };

        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(display_text, font_size, &runs, None);

        // Keep one pixel for the caret at the right edge of the viewport.
        let viewport = (bounds.size.width - px(1.)).max(px(0.));
        let caret_x = line.x_for_index(cursor);
        let scroll_x = input
            .scroll_x
            .min(caret_x)
            .max(caret_x - viewport)
            .min((line.width - viewport).max(px(0.)));
        PrepaintState {
            line: Some(line),
            scroll_x,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let input = self.input.read(cx);
        let focus_handle = input.focus_handle.clone();
        let selection = input.selected_range.clone();
        let focused = focus_handle.is_focused(window);
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );

        let Some(line) = prepaint.line.take() else {
            return;
        };
        let origin = point(bounds.left() - prepaint.scroll_x, bounds.top());
        let x = |index| origin.x + line.x_for_index(index);
        let top = bounds.top() + px(4.);
        let height = px(20.);
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if focused && !selection.is_empty() {
                window.paint_quad(fill(
                    Bounds::from_corners(
                        point(x(selection.start), top),
                        point(x(selection.end), top + height),
                    ),
                    rgb(0xbfdbfe),
                ));
            }
            let _ = line.paint(
                origin,
                bounds.size.height,
                gpui::TextAlign::Left,
                None,
                window,
                cx,
            );
            if focused && selection.is_empty() {
                window.paint_quad(fill(
                    Bounds::new(point(x(selection.start), top), size(px(1.), height)),
                    rgb(INK),
                ));
            }
        });

        self.input.update(cx, |input, _| {
            input.last_layout = Some(line);
            input.last_bounds = Some(bounds);
            input.scroll_x = prepaint.scroll_x;
        });
    }
}

impl Render for Input {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Public setters can be called without a Window. Sync with native services here.
        if self.pending_text_sync {
            window.notify_text_input_changed(&self.focus_handle);
        } else if self.pending_selection_sync {
            window.notify_text_selection_changed(&self.focus_handle);
        }
        self.pending_text_sync = false;
        self.pending_selection_sync = false;

        div()
            .w_full()
            .min_w(px(0.))
            .h(px(28.))
            .key_context("AlderInput")
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .font_family("Microsoft JhengHei UI")
            .text_color(rgb(INK))
            .line_height(px(28.))
            .text_size(px(14.))
            .on_action(cx.listener(|this, _: &Backspace, w, cx| this.erase(false, w, cx)))
            .on_action(cx.listener(|this, _: &Delete, w, cx| this.erase(true, w, cx)))
            .on_action(cx.listener(|this, _: &Left, w, cx| this.step(false, false, w, cx)))
            .on_action(cx.listener(|this, _: &Right, w, cx| this.step(true, false, w, cx)))
            .on_action(cx.listener(|this, _: &SelectLeft, w, cx| this.step(false, true, w, cx)))
            .on_action(cx.listener(|this, _: &SelectRight, w, cx| this.step(true, true, w, cx)))
            .on_action(cx.listener(|this, _: &Home, w, cx| this.place(0, false, w, cx)))
            .on_action(
                cx.listener(|this, _: &End, w, cx| this.place(this.content.len(), false, w, cx)),
            )
            .on_action(cx.listener(|this, _: &SelectHome, w, cx| this.place(0, true, w, cx)))
            .on_action(
                cx.listener(|this, _: &SelectEnd, w, cx| {
                    this.place(this.content.len(), true, w, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| this.select_all_text(cx)))
            .on_action(cx.listener(|this, _: &Copy, _, cx| this.copy_selection(cx)))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste_text))
            .on_action(cx.listener(|this, _: &Submit, _, cx| {
                if this.marked_range.is_none() {
                    cx.emit(InputEvent::Submit);
                }
            }))
            .on_action(cx.listener(|this, _: &Cancel, _, cx| {
                if this.marked_range.is_none() {
                    cx.emit(InputEvent::Cancel);
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .child(TextElement { input: cx.entity() })
    }
}
