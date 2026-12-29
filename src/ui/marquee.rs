//! Rectangle selection. The origin is stored in content coordinates, so scrolling
//! changes the visible rectangle without losing any rows that have left the screen.
use super::*;
use std::time::Instant;

#[derive(Clone, Copy)]
struct Grid {
    cols: usize,
    row: f32,
    cell: f32,
    mode: LayoutMode,
    width: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Region {
    first_row: usize,
    end_row: usize,
    first_col: usize,
    end_col: usize,
}

impl Grid {
    fn new(tab: &Tab, width: f32) -> Self {
        let mode = tab.mode();
        let cols = mode.cols(width);
        let cell = ((width - 18.) / cols as f32).floor();
        let row = if mode == LayoutMode::Details {
            if tab.query.is_empty() { 34. } else { 50. }
        } else {
            mode.edge() + 53.
        };
        Self {
            mode,
            cols,
            cell,
            row,
            width,
        }
    }

    // Return None over an icon or a filename so GPUI can start a native file drag.
    // Other parts of a row still behave as a click if the pointer does not move.
    fn start_area(&self, x: f32, y: f32, tab: &Tab, w: &Window) -> Option<Option<usize>> {
        let r = (y / self.row).floor() as usize;
        if self.mode == LayoutMode::Details {
            let Some(item) = tab.entries.get(r) else {
                return Some(None);
            };
            let meta = 85.
                + if self.width >= 465. { 134. } else { 0. }
                + if self.width >= 665. { 95. } else { 0. };
            let mut run = w.text_style().to_run(item.name.len());
            run.font = font("Microsoft JhengHei UI");
            let text = w
                .text_system()
                .shape_line(item.name.clone().into(), px(13.), &[run], None);
            let name_end = (53. + f32::from(text.width())).min(self.width - meta - 10.);
            if (9.0..name_end).contains(&x) {
                return None;
            }
            return Some((x >= 9. && x < self.width - 10.).then_some(r));
        }
        if x < 7. || self.cell < 1. {
            return Some(None);
        }
        let col = ((x - 7.) / self.cell) as usize;
        let idx = r * self.cols + col;
        if col >= self.cols || idx >= tab.entries.len() {
            return Some(None);
        }
        let dx = x - 7. - self.cell * col as f32;
        let dy = y - r as f32 * self.row;
        if dx < 2. || dx > self.cell - 2. || dy < 2. || dy > self.row - 2. {
            return Some(None);
        }
        let edge = self.mode.edge();
        let on_image = dy >= 6. && dy <= edge + 9. && (dx - self.cell / 2.).abs() <= edge / 2. + 1.;
        let on_label = dy >= edge + 10. && dy < self.row - 6. && dx >= 7. && dx <= self.cell - 7.;
        if on_image || on_label {
            None
        } else {
            Some(Some(idx))
        }
    }

    fn hits(&self, x0: f32, y0: f32, x1: f32, y1: f32, n: usize) -> Region {
        // Discard the gutters between thumbnail cells when testing intersections.
        fn span(a: f32, b: f32, origin: f32, pitch: f32, pad: f32, count: usize) -> (usize, usize) {
            let lo = a.min(b) - origin;
            let hi = (a.max(b) - origin).max(lo + 0.5);
            let first = ((lo + pad) / pitch).floor().max(0.) as usize;
            let end = ((hi - pad) / pitch).ceil().max(0.) as usize;
            (first.min(count), end.min(count))
        }
        let grid = self.mode != LayoutMode::Details;
        let (first_row, end_row) = span(
            y0,
            y1,
            0.,
            self.row,
            if grid { 2. } else { 0. },
            n.div_ceil(self.cols),
        );
        let (first_col, end_col) = if grid {
            span(x0, x1, 7., self.cell, 2., self.cols)
        } else {
            (0, 1)
        };
        Region {
            first_row,
            end_row,
            first_col,
            end_col,
        }
    }
}

pub(super) struct Marquee {
    pane: usize,
    pub(super) tab: u64,
    grid: Grid,
    press: MouseDownEvent,
    start: (f32, f32),
    pointer: Point<Pixels>,
    click: Option<usize>,
    original: BTreeSet<usize>,
    cursor: Option<usize>,
    anchor: Option<usize>,
    region: Option<Region>,
    tick: Instant,
}

fn coords(p: Point<Pixels>, h: &ScrollHandle) -> (f32, f32) {
    let b = h.bounds();
    let x = f32::from(p.x - b.origin.x).clamp(0., f32::from(b.size.width).max(0.));
    let y = f32::from(p.y - b.origin.y).clamp(0., f32::from(b.size.height).max(0.));
    (x, y - f32::from(h.offset().y))
}
impl Marquee {
    fn update(&mut self, tab: &mut Tab, position: Point<Pixels>) {
        self.pointer = position;
        if self.region.is_none() && (position - self.press.position).magnitude() < 4. {
            return;
        }
        let h = tab.scroll.0.borrow().base_handle.clone();
        let (x, y) = coords(position, &h);
        let (sx, sy) = self.start;
        let region = self.grid.hits(sx, sy, x, y, tab.entries.len());
        if self.region == Some(region) {
            return;
        }
        self.region = Some(region);
        let ctrl = self.press.modifiers.control;
        let shift = self.press.modifiers.shift;
        if ctrl || shift {
            tab.selected.clone_from(&self.original)
        } else {
            tab.selected.clear()
        }
        let mut first = None;
        let mut last = None;
        for row in region.first_row..region.end_row {
            let start = row * self.grid.cols;
            for i in start + region.first_col..(start + region.end_col).min(tab.entries.len()) {
                if ctrl && self.original.contains(&i) {
                    tab.selected.remove(&i);
                } else {
                    tab.selected.insert(i);
                    first.get_or_insert(i);
                    last = Some(i);
                }
            }
        }
        let reverse = y < sy || (y == sy && x < sx);
        tab.cursor = (if reverse { first } else { last }).or_else(|| tab.selected.last().copied());
        tab.anchor = (if reverse { last } else { first }).or(tab.cursor);
    }

    fn speed(&self, h: &ScrollHandle) -> f32 {
        if self.region.is_none() {
            return 0.;
        }
        let b = h.bounds();
        let y = f32::from(self.pointer.y - b.origin.y);
        let height = f32::from(b.size.height);
        let top = -f32::from(h.offset().y);
        let max = f32::from(h.max_offset().y);
        if y < 24. && top > 0. {
            -((24. - y) * 23.).clamp(70., 1100.)
        } else if y > height - 24. && top < max {
            ((y - height + 24.) * 23.).clamp(70., 1100.)
        } else {
            0.
        }
    }
}

impl Browser {
    pub(super) fn start_marquee(
        &mut self,
        p: usize,
        width: f32,
        e: &MouseDownEvent,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        if e.button != MouseButton::Left
            || self.dialog.is_some()
            || self.rename_panel.is_some()
            || self.menu.is_some()
            || self.drag_scroll.is_some()
            || cx.has_active_drag()
        {
            return;
        }
        let tab = self.panels[p].tab();
        if tab.entries.is_empty() {
            self.activate(p, w, cx);
            self.tab_mut().clear();
            return;
        }
        let h = tab.scroll.0.borrow().base_handle.clone();
        let start = coords(e.position, &h);
        let grid = Grid::new(tab, width);
        let Some(click) = grid.start_area(start.0, start.1, tab, w) else {
            return;
        };
        // Capture before the child's on_drag has recorded a pending file drag.
        cx.stop_propagation();
        self.marquee = Some(Marquee {
            pane: p,
            tab: tab.id,
            grid,
            press: e.clone(),
            start,
            pointer: e.position,
            click,
            original: tab.selected.clone(),
            cursor: tab.cursor,
            anchor: tab.anchor,
            region: None,
            tick: Instant::now(),
        });
        self.activate(p, w, cx);
    }

    pub(super) fn finish_marquee(
        &mut self,
        pos: Option<Point<Pixels>>,
        cancel: bool,
        _w: &mut Window,
        cx: &mut Cx,
    ) {
        let Some(mut selection) = self.marquee.take() else {
            return;
        };
        let p = selection.pane;
        let tab = self.panels[p].tab_mut();
        if tab.id != selection.tab {
            cx.notify();
            return;
        }
        let delayed = tab.refresh_pending && !tab.busy;
        if cancel {
            tab.selected = selection.original;
            tab.cursor = selection.cursor;
            tab.anchor = selection.anchor;
        } else if let Some(pos) = pos {
            selection.update(tab, pos);
            if selection.region.is_none() {
                let m = selection.press.modifiers;
                if let Some(i) = selection.click {
                    if selection.press.click_count == 2 {
                        self.open_row(p, i, m.control, _w, cx)
                    } else {
                        self.select(p, i, m.control, m.shift)
                    }
                } else if !m.control && !m.shift {
                    tab.clear()
                }
            }
        }
        if delayed && self.panels[p].tab().id == selection.tab && !self.panels[p].tab().busy {
            self.load(p, cx)
        }
        cx.notify();
    }

    pub(super) fn marquee_box(&self, p: usize) -> Option<Div> {
        let drag = self.marquee.as_ref()?;
        let tab = self.panels[p].tab();
        if p != drag.pane || drag.tab != tab.id || drag.region.is_none() {
            return None;
        }
        let h = tab.scroll.0.borrow().base_handle.clone();
        let (x, y) = coords(drag.pointer, &h);
        let (sx, sy) = drag.start;
        let off = f32::from(h.offset().y);
        let limit = f32::from(h.bounds().size.height).max(0.);
        let top = (y.min(sy) + off).clamp(0., limit);
        let bottom = (y.max(sy) + off).clamp(0., limit);
        Some(
            div()
                .absolute()
                .left(px(x.min(sx)))
                .top(px(top))
                .w(px((x - sx).abs().max(1.)))
                .h(px((bottom - top).max(1.)))
                .bg(rgba(0x477bcf2e))
                .border_1()
                .border_color(rgba(0x477bcff0)),
        )
    }

    pub(super) fn scroll_marquee(&mut self, w: &mut Window, cx: &mut Cx) {
        let Some(drag) = self.marquee.as_mut() else {
            return;
        };
        let tab = self.panels[drag.pane].tab_mut();
        if drag.tab != tab.id {
            return;
        }
        let h = tab.scroll.0.borrow().base_handle.clone();
        let speed = drag.speed(&h);
        if speed == 0. {
            drag.tick = Instant::now();
            if drag.region.is_some() {
                let pointer = drag.pointer;
                drag.update(tab, pointer)
            }
            return;
        }
        let dt = drag.tick.elapsed().as_secs_f32().min(0.04);
        drag.tick = Instant::now();
        let offset = (h.offset().y - px(speed * dt)).clamp(-h.max_offset().y, px(0.));
        h.set_offset(point(px(0.), offset));
        let position = drag.pointer;
        drag.update(tab, position);
        if drag.speed(&h) != 0. {
            cx.on_next_frame(w, |this, _, cx| {
                if this.marquee.is_some() {
                    cx.notify();
                }
            });
        }
    }

    // Win32 captures the mouse during a press. Listen independently of hovered
    // hitboxes so releasing over another pane or outside the window still ends it.
    pub(super) fn marquee_events(&self, cx: &Cx) -> impl IntoElement + use<> {
        let moved = cx.listener(|this, e: &MouseMoveEvent, w, cx| {
            if this.marquee.is_none() {
                return;
            }
            if !e.dragging() {
                this.finish_marquee(None, false, w, cx);
                return;
            }
            if let Some(drag) = this.marquee.as_mut() {
                let tab = this.panels[drag.pane].tab_mut();
                if tab.id == drag.tab {
                    drag.update(tab, e.position);
                    cx.notify()
                }
            }
        });
        let released = cx.listener(|this, e: &MouseUpEvent, w, cx| {
            if e.button == MouseButton::Left && this.marquee.is_some() {
                this.finish_marquee(Some(e.position), false, w, cx)
            }
        });
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
                    if phase == DispatchPhase::Capture {
                        moved(e, w, cx)
                    }
                });
                window.on_mouse_event(move |e: &MouseUpEvent, phase, w, cx| {
                    if phase == DispatchPhase::Capture {
                        released(e, w, cx)
                    }
                });
            },
        )
        .absolute()
        .inset_0()
    }
}
