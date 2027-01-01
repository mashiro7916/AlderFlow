//! Size-proportional, zoomable view of one directory level.
use super::*;
use std::cell::Cell;

const LABEL: u32 = 0xf9fcff;
const DETAIL: u32 = 0xe1f0f8;
const MIN_ZOOM: f32 = 1.;
const MAX_ZOOM: f32 = 8.;

#[derive(Clone, Copy)]
struct Area {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

struct Tile {
    id: Option<usize>,
    bytes: u64,
    area: Area,
    label: String,
    hint: String,
    detail: String,
    selected: bool,
    planned: bool,
    color: u32,
    glyph: &'static str,
}

// Bisect the long axis close to half the byte weight. Keep coordinates
// fractional until painting so thin adjacent cells share precisely one edge.
fn partition(tiles: &mut [Tile], area: Area, total: f64) {
    if tiles.len() == 1 {
        tiles[0].area = area;
        return;
    }
    let mut weight = tiles[0].bytes as f64;
    let mut n = 1;
    while n + 1 < tiles.len() {
        let next = weight + tiles[n].bytes as f64;
        if (total * 0.5 - next).abs() >= (total * 0.5 - weight).abs() {
            break;
        }
        weight = next;
        n += 1;
    }
    let fraction = (weight / total) as f32;
    let (a, b) = if area.w >= area.h {
        let w = area.w * fraction;
        (
            Area { w, ..area },
            Area {
                x: area.x + w,
                w: area.w - w,
                ..area
            },
        )
    } else {
        let h = area.h * fraction;
        (
            Area { h, ..area },
            Area {
                y: area.y + h,
                h: area.h - h,
                ..area
            },
        )
    };
    let (left, right) = tiles.split_at_mut(n);
    partition(left, a, weight);
    let remaining = right.iter().map(|tile| tile.bytes as f64).sum();
    partition(right, b, remaining);
}

fn style_for(dir: bool, index: usize, category: &str) -> (u32, &'static str) {
    if dir {
        const FOLDERS: [u32; 6] = [0x116e70, 0x345f8c, 0x297971, 0x465787, 0x246783, 0x486d78];
        return (FOLDERS[index % FOLDERS.len()], "\u{e8b7}");
    }
    match category {
        "圖片" => (0x774f9b, "\u{eb9f}"),
        "影片" => (0xa04570, "\u{e714}"),
        "音樂" => (0x5a5ab1, "\u{e8d6}"),
        "壓縮檔" => (0x915c28, "\u{f012}"),
        "文件" => (0x3268a3, "\u{e8a5}"),
        "程式與開發" => (0x277256, "\u{e943}"),
        "磁碟映像" => (0x97523f, "\u{eda2}"),
        _ => (0x556980, "\u{e7c3}"),
    }
}

struct MapState {
    scroll: gpui::ScrollHandle,
    focus: Cell<Option<usize>>,
}

#[derive(gpui::IntoElement)]
struct MapSurface {
    browser: gpui::WeakEntity<Browser>,
    folder: Option<usize>,
    catalog: std::sync::Arc<crate::space::Catalog>,
    tiles: Vec<Tile>,
    width: f32,
    height: f32,
    zoom: f32,
}

impl MapSurface {
    fn tile(&self, tile: &Tile) -> Div {
        let area = tile.area;
        let left = area.x.round();
        let top = area.y.round();
        let width = ((area.x + area.w).round() - left).max(0.);
        let height = ((area.y + area.h).round() - top).max(0.);
        let gap = if width.min(height) >= 10. { 2. } else { 0. };
        let roomy = width >= 156. && height >= 94.;
        let two_lines = width >= 82. && height >= 53.;
        let pad = if roomy {
            11.
        } else if two_lines {
            6.
        } else {
            3.
        };

        let mut label = div()
            .absolute()
            .left(px(gap * 0.5))
            .top(px(gap * 0.5))
            .w(px((width - gap).max(0.)))
            .h(px((height - gap).max(0.)))
            .overflow_hidden()
            .rounded(px(if gap > 0. { 4. } else { 0. }))
            .bg(rgb(tile.color))
            .text_color(rgb(LABEL))
            .font_family(FONT)
            .flex()
            .flex_col()
            .justify_between()
            .when(tile.selected, |d| d.border_2().border_color(rgb(0xffce65)));

        if width >= 38. && height >= 23. {
            let mut heading = line()
                .w_full()
                .min_w_0()
                .gap(px(5.))
                .text_size(px(if roomy { 14. } else { 12. }))
                .line_height(px(if roomy { 19. } else { 16. }))
                .font_weight(gpui::FontWeight::SEMIBOLD);
            if width >= 88. || tile.planned {
                heading = heading.child(if tile.planned {
                    icon("\u{e73e}", 0xffdf91, 14.)
                } else {
                    icon(tile.glyph, DETAIL, if roomy { 16. } else { 13. })
                });
            }
            label = label.p(px(pad)).child(
                heading.child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .child(tile.label.clone()),
                ),
            );
            if two_lines {
                let mut size = div().flex().flex_col().w_full().min_w_0().child(
                    div()
                        .truncate()
                        .text_size(px(if roomy { 20. } else { 12. }))
                        .line_height(px(if roomy { 25. } else { 16. }))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(format_bytes(tile.bytes)),
                );
                if roomy {
                    size = size.child(
                        div()
                            .truncate()
                            .text_color(rgb(DETAIL))
                            .text_size(px(12.))
                            .line_height(px(17.))
                            .child(tile.detail.clone()),
                    );
                }
                label = label.child(size);
            }
        }

        // Keep the hit target separate from the clipped text and its padding.
        let mut hit = div()
            .id(("disk-map-item", tile.id.unwrap_or(usize::MAX)))
            .absolute()
            .left(px(0.))
            .top(px(0.))
            .size_full()
            .tooltip(tip(tile.hint.clone()));
        if let Some(id) = tile.id {
            let view = self.browser.clone();
            let catalog = self.catalog.clone();
            let folder = self.folder;
            let right = view.clone();
            let right_catalog = catalog.clone();
            hit = hit
                .cursor_pointer()
                .hover(|s| s.rounded(px(4.)).border_2().border_color(rgb(0xd0f8f1)))
                .on_mouse_down(MouseButton::Right, move |_, w, cx| {
                    cx.stop_propagation();
                    let _ = right.update(cx, |this, cx| {
                        if this.space.folder == folder
                            && Arc::ptr_eq(&right_catalog, &this.space.data)
                        {
                            this.browse_reveal(id, w, cx);
                        }
                    });
                })
                .on_click(move |e: &ClickEvent, w, cx| {
                    cx.stop_propagation();
                    let _ = view.update(cx, |this, cx| {
                        if this.space.folder == folder && Arc::ptr_eq(&catalog, &this.space.data) {
                            this.browse_pick(id, true, e.click_count() == 2, w, cx);
                        }
                    });
                });
        }
        div()
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .h(px(height))
            .child(label)
            .child(hit)
    }
}

impl gpui::RenderOnce for MapSurface {
    fn render(self, window: &mut Window, cx: &mut App) -> impl gpui::IntoElement {
        let folder = self.folder;
        let key = folder.unwrap_or(usize::MAX);
        let state = window.use_keyed_state(("space-map-state", key), cx, |_, _| MapState {
            scroll: gpui::ScrollHandle::new(),
            focus: Cell::new(None),
        });
        let state = state.read(cx);
        let handle = state.scroll.clone();

        let scroll = handle.clone();
        let browser = self.browser.clone();
        let (width, height) = (self.width, self.height);
        // Bring a selection made in the list into view once. Do not pull the
        // viewport back while the user is panning a magnified map.
        let focus = self.tiles.iter().find(|tile| tile.selected);
        let key_id = focus.map(|tile| tile.id.unwrap_or(usize::MAX));
        if state.focus.replace(key_id) != key_id && self.zoom > 1. {
            if let Some(tile) = focus {
                let area = tile.area;
                let show = |off: Pixels, start: f32, size: f32, view: f32| {
                    if start + off.as_f32() < view && start + size + off.as_f32() > 0. {
                        off
                    } else {
                        px(((view - size) * 0.5 - start).clamp(view * (1. - self.zoom), 0.))
                    }
                };
                let offset = handle.offset();
                handle.set_offset(point(
                    show(offset.x, area.x, area.w, width),
                    show(offset.y, area.y, area.h, height),
                ));
            }
        }
        let mut content = div()
            .relative()
            .flex_shrink_0()
            .w(px(width * self.zoom))
            .h(px(height * self.zoom))
            .on_scroll(move |event: &ScrollEvent, window, cx| {
                let delta = event.delta.pixel_delta(px(18.));
                let dy = if delta.y != px(0.) { delta.y } else { delta.x };
                if dy == px(0.) {
                    return;
                }
                if event.modifiers.control {
                    cx.stop_propagation();
                    let at = event.position - scroll.bounds().origin;
                    let offset = scroll.offset();
                    let _ = browser.update(cx, |this, cx| {
                        if this.space.folder != folder {
                            return;
                        }
                        let old = this.space.zoom.clamp(MIN_ZOOM, MAX_ZOOM);
                        let steps = (dy.as_f32() / 54.).clamp(-1., 1.);
                        let next = (old * 1.2_f32.powf(steps)).clamp(MIN_ZOOM, MAX_ZOOM);
                        if next == old {
                            return;
                        }
                        // Hold the point under the pointer still as the canvas resizes.
                        let ratio = next / old;
                        let left = at.x - (at.x - offset.x) * ratio;
                        let top = at.y - (at.y - offset.y) * ratio;
                        scroll.set_offset(gpui::point(
                            left.max(px(width * (1. - next))).min(px(0.)),
                            top.max(px(height * (1. - next))).min(px(0.)),
                        ));
                        this.space.zoom = next;
                        cx.notify();
                    });
                } else if event.modifiers.shift {
                    let offset = scroll.offset();
                    let x = (offset.x + dy).max(-scroll.max_offset().x).min(px(0.));
                    scroll.set_offset(gpui::point(x, offset.y));
                    cx.stop_propagation();
                    window.refresh();
                }
            });
        for tile in &self.tiles {
            if tile.area.w >= 1. && tile.area.h >= 1. {
                content = content.child(self.tile(tile));
            }
        }
        div()
            .id(("disk-map-viewport", key))
            .w(px(width))
            .h(px(height))
            .overflow_scroll()
            .track_scroll(&handle)
            .child(content)
    }
}

impl Browser {
    pub(super) fn space_map(&self, width: f32, height: f32, cx: &Cx) -> Div {
        let width = width.max(1.);
        let height = height.max(1.);
        let zoom = self.space.zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        let data = &self.space.data;
        let folder = self.space.folder;
        let ids = data.members(folder);
        let viewport = div()
            .w(px(width))
            .h(px(height))
            .flex_shrink_0()
            .overflow_hidden()
            .bg(rgb(SOFT));
        // Entries are already in descending byte order. Zero-sized entries
        // have no area and remain available in list view.
        let count = ids.partition_point(|&id| data.totals[id].bytes > 0);
        let ids = &ids[..count];
        let total = folder.map_or(data.grand, |i| data.totals[i]).bytes;
        if total == 0 {
            return viewport
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(MUTED))
                .text_size(px(14.))
                .child(crate::tr!("這一層沒有可顯示的容量，請切換至清單查看。", "この階層には表示できる使用量がありません。一覧に切り替えてください。", "No disk usage to show at this level. Switch to the list to see items."));
        }
        let area = Area {
            x: 0.,
            y: 0.,
            w: width * zoom,
            h: height * zoom,
        };
        let pixels = (area.w * area.h) as f64;
        let limit = ((pixels / 1800.) as usize).clamp(40, 512);
        let mut tiles = Vec::with_capacity(count.min(limit) + 1);
        let mut remaining = total;
        for (pos, &id) in ids.iter().take(limit).enumerate() {
            let row = &data.rows[id];
            let bytes = data.totals[id].bytes;
            let fraction = bytes as f64 / total as f64;
            if pos >= 8 && pixels * fraction < 100. {
                break;
            }
            remaining = remaining.saturating_sub(bytes);
            let kind = crate::space::category(&row.path);
            let (color, glyph) = style_for(row.dir, pos, kind);
            let selected = self.space.browse_selected == Some(id);
            let planned = self.space.plan.contains(&id);
            let percent = fraction * 100.;
            let detail = if row.dir {
                crate::tf!("{} 個檔案  ·  {percent:.1}%", "{} ファイル  ·  {percent:.1}%", "{} files  ·  {percent:.1}%", data.totals[id].files)
            } else {
                format!("{}  ·  {percent:.1}%", super::space_home::category_label(kind))
            };
            let action = if row.dir {
                crate::tr!("雙擊進入資料夾", "ダブルクリックでフォルダーを開く", "Double-click to open the folder")
            } else if row.online {
                crate::tr!("僅限線上，不會自動下載", "オンラインのみ。自動ダウンロードは行いません", "Online only. This item won’t download automatically.")
            } else {
                crate::tr!("雙擊預覽，右鍵開啟所在位置", "ダブルクリックでプレビュー、右クリックで保存場所を開く", "Double-click to preview, right-click to open the containing folder")
            };
            let hint = format!(
                "{}\n{}  ·  {detail}\n{action}",
                row.path.display(),
                format_bytes(bytes)
            );
            tiles.push(Tile {
                id: Some(id),
                area,
                bytes,
                label: title(&row.path).to_string(),
                hint,
                detail,
                selected,
                planned,
                color,
                glyph,
            });
        }
        if remaining > 0 {
            let grouped = self.space.browse_selected.filter(|&id| {
                data.totals.get(id).is_some_and(|t| t.bytes > 0)
                    && !tiles.iter().any(|tile| tile.id == Some(id))
            });
            let label = crate::tf!("其他 {} 項", "その他 {} 件", "{} other items", count - tiles.len());
            let detail = crate::tf!("占本層 {:.1}%", "この階層の {:.1}%", "{:.1}% of this level", remaining as f64 * 100. / total as f64);
            let hint = crate::tf!("{label}  ·  {}  ·  {detail}\n清單中可查看所有項目。", "{label}  ·  {}  ·  {detail}\n一覧ですべての項目を確認できます。", "{label}  ·  {}  ·  {detail}\nSwitch to the list to see all items.",
                format_bytes(remaining)
            );
            tiles.push(Tile {
                id: None,
                area,
                bytes: remaining,
                label,
                hint,
                detail,
                planned: false,
                selected: grouped.is_some(),
                color: 0x566573,
                glyph: "\u{e712}",
            });
        }
        partition(&mut tiles, area, total as f64);
        viewport.child(MapSurface {
            browser: cx.weak_entity(),
            folder,
            catalog: data.clone(),
            tiles,
            width,
            height,
            zoom,
        })
    }
}

const DIVIDER: f32 = 12.;
const MIN_LIST: f32 = 318.;
const MIN_MAP: f32 = 270.;

fn browse_button(
    id: &'static str,
    glyph: &'static str,
    label: &'static str,
    help: &'static str,
    enabled: bool,
) -> Stateful<Div> {
    line()
        .id(id)
        .h(px(32.))
        .px(px(8.))
        .gap(px(4.))
        .flex_shrink_0()
        .rounded_md()
        .text_size(px(13.))
        .text_color(rgb(SECONDARY))
        .tooltip(tip(help))
        .when(enabled, |d| d.cursor_pointer().hover(|d| d.bg(rgb(HOVER))))
        .when(!enabled, |d| d.opacity(0.43))
        .child(icon(glyph, if enabled { TEAL } else { MUTED }, 14.))
        .when(!label.is_empty(), |d| d.child(label))
}

impl Browser {
    // A selection links the two views. Only the checkbox or an explicit
    // action changes the cleanup plan, including on the first of two clicks.
    fn browse_pick(&mut self, id: usize, from_map: bool, open: bool, w: &mut Window, cx: &mut Cx) {
        let s = &mut self.space;
        let Some(row) = s.data.rows.get(id) else {
            return;
        };
        if s.data.parents[id] != s.folder {
            return;
        }
        s.browse_selected = Some(id);
        if open && row.dir {
            s.enter_folder(Some(id));
        } else if open {
            self.space_preview(id, w, cx);
        } else if from_map {
            if let Some(index) = s.tree_rows.iter().position(|&row| row == id) {
                s.list.scroll_to_item(index, ScrollStrategy::Nearest);
            }
        }
        cx.notify();
    }

    fn browse_reveal(&mut self, id: usize, w: &mut Window, cx: &mut Cx) {
        let Some(row) = self.space.data.rows.get(id) else {
            return;
        };
        if row.dir && row.online {
            self.space.error(crate::tr!("僅限線上的資料夾不會自動下載。", "オンラインのみのフォルダーは自動ダウンロードされません。", "Online-only folders won’t download automatically."));
            cx.notify();
            return;
        }
        self.space_locate(id, w, cx);
    }

    fn browse_row(&self, n: usize, width: f32, cx: &Cx) -> Stateful<Div> {
        let s = &self.space;
        let Some(&id) = s.tree_rows.get(n) else {
            return div().id(("browse-blank", n)).h(px(48.));
        };
        let r = &s.data.rows[id];
        let t = s.data.totals[id];
        let total = s.folder.map_or(s.data.grand, |p| s.data.totals[p]).bytes;
        let ratio = (t.bytes as f64 / total.max(1) as f64).clamp(0., 1.);
        let planned = s.plan.contains(&id);
        let active = s.browse_selected == Some(id);
        let allowed = !s.data.is_stale(id) && s.cfg.can_plan(r);
        let toggle = allowed && !s.running() && !s.scan_queued;
        let kind = crate::space::category(&r.path);
        let info = if s.data.is_stale(id) {
            crate::space::stale_label().to_owned()
        } else if r.dir {
            crate::tf!("{} 個檔案 · {} 個子資料夾", "{} ファイル · {} サブフォルダー", "{} files · {} subfolders", t.files, t.dirs)
        } else if r.online {
            crate::tr!("僅限線上", "オンラインのみ", "Online only").into()
        } else {
            match s.sort {
                2 => crate::space::date(r.modified),
                3 => crate::tf!("大小 {}", "サイズ {}", "Size {}", format_bytes(t.logical)),
                _ => super::space_home::category_label(kind).to_owned(),
            }
        };
        let hint = crate::tf!("{}\n占用 {} · 大小 {} · 本層 {:.1}%\n{} · {}", "{}\n使用量 {} · サイズ {} · この階層の {:.1}%\n{} · {}", "{}\n{} on disk · Size {} · {:.1}% of this level\n{} · {}",
            r.path.display(),
            format_bytes(t.bytes),
            format_bytes(t.logical),
            ratio * 100.,
            info,
            crate::space::date(r.modified)
        );
        let mut row = line()
            .id(("browse-row", id))
            .w_full()
            .h(px(48.))
            .px(px(7.))
            .gap(px(7.))
            .border_b_1()
            .border_color(rgb(BORDER))
            .cursor_pointer()
            .when(active, |d| d.bg(rgb(MINT)))
            .when(!active, |d| d.hover(|d| d.bg(rgb(SOFT))))
            .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                this.browse_pick(id, false, e.click_count() == 2, w, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, w, cx| {
                    cx.stop_propagation();
                    this.browse_reveal(id, w, cx);
                }),
            );
        let entry = line()
            .id(("browse-mark", id))
            .size(px(24.))
            .flex_shrink_0()
            .justify_center()
            .rounded_md();
        row = if r.dir {
            row.child(
                entry
                    .tooltip(tip(crate::tr!("進入資料夾", "フォルダーを開く", "Open folder")))
                    .hover(|d| d.bg(rgb(HOVER)))
                    .child(icon("\u{e8b7}", GOLD, 16.))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        cx.stop_propagation();
                        this.browse_pick(id, false, true, w, cx);
                    })),
            )
        } else if allowed {
            row.child(
                entry
                    .child(icon(
                        if planned { "\u{e73a}" } else { "\u{e739}" },
                        if planned { TEAL } else { MUTED },
                        14.,
                    ))
                    .tooltip(tip(if !toggle {
                        crate::tr!("工作進行中，暫時無法勾選", "作業中は選択できません", "Selection is unavailable while a task is running")
                    } else if planned {
                        crate::tr!("移出整理清單", "整理リストから削除", "Remove from cleanup list")
                    } else {
                        crate::tr!("加入整理清單", "整理リストに追加", "Add to cleanup list")
                    }))
                    .when(toggle, |d| d.hover(|d| d.bg(rgb(HOVER))))
                    .when(!toggle, |d| d.opacity(0.5))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if toggle {
                            this.space.toggle(id);
                            cx.notify();
                        }
                    })),
            )
        } else {
            row.child(
                entry
                    .child(icon(
                        if r.online { "\u{e753}" } else { "\u{e72e}" },
                        DIM,
                        13.,
                    ))
                    .tooltip(tip(if r.online {
                        crate::tr!("僅限線上，不會自動下載", "オンラインのみ。自動ダウンロードは行いません", "Online only. This item won’t download automatically.")
                    } else {
                        crate::tr!("受保護或不適合加入整理清單", "保護されているか、整理リストの対象外です", "Protected or ineligible for the cleanup list")
                    })),
            )
        };
        row.child(
            div()
                .id(("browse-label", id))
                .min_w_0()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(2.))
                .tooltip(tip(hint))
                .child(
                    div()
                        .text_size(px(13.))
                        .truncate()
                        .text_color(rgb(if active { TEAL } else { INK }))
                        .when(active, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .child(title(&r.path)),
                )
                .child(minor(info)),
        )
        .when(width >= 300., |d| {
            d.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .flex_shrink_0()
                    .w(px(if width >= 450. { 80. } else { 50. }))
                    .child(minor(format!("{:.1}%", ratio * 100.)).text_right())
                    .child(
                        div()
                            .w_full()
                            .h(px(4.))
                            .rounded_full()
                            .bg(rgb(BORDER))
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(ratio as f32))
                                    .rounded_full()
                                    .bg(rgb(TEAL)),
                            ),
                    ),
            )
        })
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(12.5))
                .text_right()
                .w(px(78.))
                .child(format_bytes(t.bytes)),
        )
    }

    fn browse_list(&self, width: f32, cx: &Cx) -> Div {
        let s = &self.space;
        let order = [crate::tr!("占用空間", "使用量", "On disk"), crate::tr!("檔案數", "ファイル数", "Files"), crate::tr!("修改日期", "更新日時", "Modified"), crate::tr!("檔案大小", "ファイルサイズ", "File size")][s.sort as usize];
        let list = uniform_list(
            format!("browse-{:?}", s.folder),
            s.tree_rows.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|n| this.browse_row(n, width, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&s.list)
        .size_full();
        div()
            .h_full()
            .w(px(width))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                line()
                    .w_full()
                    .h(px(36.))
                    .px_2()
                    .gap_2()
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .bg(rgb(SUBTLE))
                    .child(
                        minor(crate::tf!("名稱  ·  {} 項", "名前  ·  {} 件", "Name  ·  {} items", s.tree_rows.len()))
                            .flex_1()
                            .min_w_0(),
                    )
                    .when(width >= 415., |d| d.child(minor(crate::tr!("本層占比", "割合", "Share"))))
                    .child(
                        line()
                            .id("browse-sort")
                            .h(px(25.))
                            .px(px(5.))
                            .gap_1()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|d| d.bg(rgb(HOVER)))
                            .tooltip(tip(crate::tr!("切換排序方式，地圖始終按實際占用空間繪製", "並び順を変更します。マップは常に実際の使用量に基づいて表示されます", "Change the sort order. The map always reflects size on disk.")))
                            .child(minor(order).text_color(rgb(TEAL)))
                            .child(icon("\u{e74b}", TEAL, 12.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let s = &mut this.space;
                                let (selected, zoom) = (s.browse_selected, s.zoom);
                                s.sort = (s.sort + 1) % 4;
                                s.enter_folder(s.folder);
                                s.zoom = zoom;
                                s.browse_selected = selected;
                                if let Some(n) = selected
                                    .and_then(|id| s.tree_rows.iter().position(|&i| i == id))
                                {
                                    s.list.scroll_to_item(n, ScrollStrategy::Nearest);
                                }
                                cx.notify();
                            })),
                    ),
            )
            .child(div().flex_1().min_h_0().overflow_hidden().child(list))
    }

    fn browse_map_pane(&self, width: f32, height: f32, cx: &Cx) -> Div {
        let zoomed = self.space.zoom > 1.;
        div()
            .h_full()
            .w(px(width))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                line()
                    .w_full()
                    .h(px(36.))
                    .flex_shrink_0()
                    .gap_2()
                    .px_2()
                    .bg(rgb(SUBTLE))
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(minor(crate::tr!("磁碟地圖", "ディスクマップ", "Disk map")).text_color(rgb(SECONDARY)))
                    .child(div().flex_1())
                    .when(width >= 420., |d| d.child(minor(crate::tr!("面積代表磁碟占用量", "面積はディスク使用量を表します", "Area shows size on disk"))))
                    .child(minor(crate::tr!("Ctrl + 滾輪縮放", "Ctrl + ホイールで拡大縮小", "Ctrl + scroll to zoom")))
                    .when(zoomed, |d| {
                        d.child(
                            line()
                                .id("browse-reset-zoom")
                                .cursor_pointer()
                                .rounded_md()
                                .px_1()
                                .hover(|d| d.bg(rgb(HOVER)))
                                .tooltip(tip(crate::tr!("重設縮放", "ズームをリセット", "Reset zoom")))
                                .child(
                                    minor(crate::tf!("{:.0}%　重設", "{:.0}%　リセット", "{:.0}%　Reset", self.space.zoom * 100.))
                                        .text_color(rgb(TEAL)),
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.space.zoom = MIN_ZOOM;
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(self.space_map(width, (height - 36.).max(1.), cx))
    }

    fn browse_context(&self, width: f32, cx: &Cx) -> Div {
        let s = &self.space;
        let bar = line()
            .h(px(36.))
            .flex_shrink_0()
            .w_full()
            .min_w_0()
            .gap_1()
            .border_t_1()
            .border_color(rgb(BORDER));
        let Some(id) = s.browse_selected.filter(|&i| s.data.rows.get(i).is_some()) else {
            return bar.child(minor(if width >= 610. {
                crate::tr!("點選項目查看詳細資料，雙擊進入資料夾或預覽檔案。右鍵可在 AlderFlow 開啟位置。", "クリックで詳細を表示、ダブルクリックでフォルダーを開くかファイルをプレビューします。右クリックで AlderFlow で場所を開きます。", "Click for details. Double-click to open a folder or preview a file. Right-click to open its location in AlderFlow.")
            } else {
                crate::tr!("點選查看詳細資料，雙擊進入或預覽。", "クリックで詳細、ダブルクリックで開くかプレビューします。", "Click for details. Double-click to open or preview.")
            }));
        };
        let r = &s.data.rows[id];
        let planned = s.plan.contains(&id);
        let toggle = !s.data.is_stale(id) && s.cfg.can_plan(r) && !s.running() && !s.scan_queued;
        let path = r.path.display().to_string();
        let size = format_bytes(s.data.totals[id].bytes);
        let location = if r.dir {
            crate::tr!("開啟資料夾", "フォルダーを開く", "Open folder")
        } else {
            crate::tr!("開啟位置", "場所を開く", "Open location")
        };
        bar.child(
            div()
                .id("browse-selection")
                .flex_1()
                .min_w_0()
                .truncate()
                .text_ellipsis_start()
                .text_size(px(12.5))
                .text_color(rgb(TEAL))
                .tooltip(tip(crate::tf!("{path}\n磁碟占用 {size}", "{path}\nディスク上のサイズ {size}", "{path}\n{size} on disk")))
                .child(path),
        )
        .child(minor(size).flex_shrink_0())
        .child(
            browse_button(
                "browse-reveal",
                "\u{e8da}",
                if width > 690. { location } else { "" },
                crate::tr!("在 AlderFlow 開啟位置", "AlderFlow で場所を開く", "Open location in AlderFlow"),
                !r.online || !r.dir,
            )
            .when(!r.online || !r.dir, |d| {
                d.on_click(cx.listener(move |this, _, w, cx| {
                    this.browse_reveal(id, w, cx);
                }))
            }),
        )
        .child(
            browse_button(
                "browse-basket",
                "\u{e7bf}",
                if width > 690. { crate::tr!("暫存籃", "バスケット", "Basket") } else { "" },
                if r.online {
                    crate::tr!("僅限線上，無法加入暫存籃", "オンラインのみのため、バスケットに追加できません", "Online-only items can’t be added to the basket")
                } else {
                    crate::tr!("加入暫存籃", "バスケットに追加", "Add to basket")
                },
                !r.online && !s.data.is_stale(id),
            )
            .when(!r.online && !s.data.is_stale(id), |d| {
                d.on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(row) = this.space.data.rows.get(id).filter(|row| !row.online && !this.space.data.is_stale(id)) {
                        this.collect_paths(vec![row.path.clone()], cx);
                        this.space.info(this.status.clone());
                        cx.notify();
                    }
                }))
            }),
        )
        .when(!r.dir, |d| {
            let label = if planned {
                crate::tr!("移出整理清單", "整理リストから削除", "Remove from cleanup list")
            } else {
                crate::tr!("加入整理清單", "整理リストに追加", "Add to cleanup list")
            };
            d.child(
                browse_button(
                    "browse-plan",
                    if planned { "\u{e73a}" } else { "\u{e739}" },
                    if width > 470. { label } else { "" },
                    if toggle {
                        label
                    } else if s.running() || s.scan_queued {
                        crate::tr!("請等候目前的工作完成", "現在の作業が終わるまでお待ちください", "Wait for the current task to finish")
                    } else {
                        crate::tr!("這個檔案無法加入整理清單", "このファイルは整理リストに追加できません", "This file can’t be added to the cleanup list")
                    },
                    toggle,
                )
                .when(toggle, |d| {
                    d.on_click(cx.listener(move |this, _, _, cx| {
                        this.space.toggle(id);
                        cx.notify();
                    }))
                }),
            )
        })
    }

    pub(super) fn space_browse(&self, width: f32, height: f32, cx: &Cx) -> Div {
        let s = &self.space;
        let can_split = width >= MIN_LIST + MIN_MAP + DIVIDER;
        let mode = match s.browse_mode {
            2 => 2,
            0 if can_split => 0,
            _ => 1,
        };
        let total = s.folder.map_or(s.data.grand, |id| s.data.totals[id]);
        let here = s
            .folder
            .map(|id| s.data.rows[id].path.display().to_string());
        let mut tabs = line()
            .p(px(2.))
            .gap(px(2.))
            .rounded_md()
            .bg(rgb(CHROME))
            .flex_shrink_0();
        for (i, text) in [(0u8, crate::tr!("並排", "並べて表示", "Split")), (1, crate::tr!("清單", "一覧", "List")), (2, crate::tr!("地圖", "マップ", "Map"))] {
            if i == 0 && !can_split {
                continue;
            }
            let active = i == mode;
            tabs = tabs.child(
                line()
                    .id(("browse-mode", i as usize))
                    .h(px(28.))
                    .px(px(12.))
                    .justify_center()
                    .text_size(px(12.))
                    .rounded_md()
                    .text_color(rgb(if active { TEAL } else { MUTED }))
                    .when(active, |d| {
                        d.bg(rgb(MINT)).font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(!active, |d| d.cursor_pointer().hover(|d| d.bg(rgb(HOVER))))
                    .child(text)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.space.browse_mode = i;
                        this.space.browse_drag = None;
                        cx.notify();
                    })),
            );
        }
        let toolbar = line()
            .h(px(36.))
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .gap(px(6.))
            .child(
                browse_button("browse-up", "\u{e74a}", "", crate::tr!("上一層", "上の階層へ", "Up one level"), here.is_some()).when(
                    here.is_some(),
                    |d| {
                        d.on_click(cx.listener(|this, _, _, cx| {
                            let parent =
                                this.space.folder.and_then(|id| this.space.data.parents[id]);
                            this.space.enter_folder(parent);
                            cx.notify();
                        }))
                    },
                ),
            )
            .child(
                browse_button(
                    "browse-home",
                    "\u{e80f}",
                    if here.is_none() || width > 560. {
                        crate::tr!("所有位置", "すべての場所", "All locations")
                    } else {
                        ""
                    },
                    crate::tr!("回到所有掃描位置", "すべてのスキャン場所に戻る", "Back to all scanned locations"),
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.space.enter_folder(None);
                    cx.notify();
                })),
            )
            .when(here.is_some(), |d| d.child(icon("\u{e76c}", DIM, 11.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .id("browse-path")
                    .truncate()
                    .text_ellipsis_start()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .when_some(here, |d, path| d.tooltip(tip(path.clone())).child(path)),
            )
            .child(
                line()
                    .id("browse-total")
                    .flex_shrink_0()
                    .mr_1()
                    .tooltip(tip(crate::tf!("{} 個檔案 · {} 個資料夾\n磁碟占用 {} · 檔案大小 {}", "{} ファイル · {} フォルダー\nディスク使用量 {} · ファイルサイズ {}", "{} files · {} folders\n{} on disk · File size {}",
                        total.files,
                        total.dirs,
                        format_bytes(total.bytes),
                        format_bytes(total.logical)
                    )))
                    .child(minor(format_bytes(total.bytes)).text_color(rgb(TEAL))),
            )
            .child(tabs);

        // Share a single virtual list and folder selection in all three modes.
        // A narrower window temporarily falls back to list mode without
        // forgetting the user's preferred split position.
        let inner_h = (height - 36. - 36. - 12.).max(1.);
        let mut body = div()
            .w_full()
            .min_w_0()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(6.))
            .overflow_hidden()
            .child(toolbar);
        if s.tree_rows.is_empty() {
            return body.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(minor(crate::tr!("這個資料夾沒有已掃描的項目。", "このフォルダーにスキャン済みの項目はありません。", "This folder has no scanned items."))),
            );
        }
        let mut panes = line()
            .w_full()
            .min_w_0()
            .flex_1()
            .min_h_0()
            .overflow_hidden();
        if mode == 1 {
            panes = panes.child(self.browse_list(width, cx));
        } else if mode == 2 {
            panes = panes.child(self.browse_map_pane(width, inner_h, cx));
        } else {
            let usable = width - DIVIDER;
            let left = (usable * s.browse_ratio)
                .round()
                .clamp(MIN_LIST, usable - MIN_MAP);
            let divider = line()
                .id("browse-divider")
                .h_full()
                .w(px(DIVIDER))
                .flex_shrink_0()
                .justify_center()
                .cursor_col_resize()
                .rounded_md()
                .tooltip(tip(crate::tr!("左右拖曳調整寬度", "左右にドラッグして幅を調整", "Drag left or right to resize")))
                .when(s.browse_drag.is_some(), |d| d.bg(rgb(MINT)))
                .hover(|d| d.bg(rgb(SOFT)))
                .child(div().w(px(2.)).h(px(40.)).rounded_full().bg(rgb(CONTROL)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.space.browse_drag = Some((e.position.x.as_f32(), left));
                        cx.notify();
                    }),
                );
            panes = panes
                .child(self.browse_list(left, cx))
                .child(divider)
                .child(self.browse_map_pane(usable - left, inner_h, cx));
            body = body
                .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                    let Some((x, initial)) = this.space.browse_drag else {
                        return;
                    };
                    if e.dragging() {
                        let position =
                            (initial + e.position.x.as_f32() - x).clamp(MIN_LIST, usable - MIN_MAP);
                        this.space.browse_ratio = position / usable;
                    } else {
                        this.space.browse_drag = None;
                    }
                    cx.notify();
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        if this.space.browse_drag.take().is_some() {
                            cx.notify();
                        }
                    }),
                )
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        if this.space.browse_drag.take().is_some() {
                            cx.notify();
                        }
                    }),
                );
        }
        body.child(panes).child(self.browse_context(width, cx))
    }
}
