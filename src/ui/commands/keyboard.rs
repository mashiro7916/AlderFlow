use super::*;

impl Browser {
    pub(in crate::ui) fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Cx) {
        let k = event.keystroke.key.to_ascii_lowercase();
        if k == "escape" && cx.stop_active_drag(w) {
            self.file_drag = Default::default();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let m = event.keystroke.modifiers;
        if self.dialog.is_none() {
            if self.jobs_open {
                if k == "escape" {
                    self.jobs_open = false;
                    self.focus.focus(w, cx);
                    cx.notify();
                } else {
                    Self::dialog_navigation(&k, m.shift, w, cx);
                }
                cx.stop_propagation();
                return;
            }
            let crumb = match k.as_str() {
                "space" => "enter",
                "left" => "up",
                "right" => "down",
                "tab" if m.shift => "up",
                "tab" => "down",
                _ => &k,
            };
            if self.folder_menu_key(crumb, w, cx) {
                cx.stop_propagation();
                return;
            }
            if self.menu.is_some() || self.more_open {
                self.menu_key(&k, event, w, cx);
                return;
            }
            if !self.space.visible && self.tree_dock.focused(w, cx) {
                return;
            }
        }
        if self.marquee.is_some() {
            if k == "escape" {
                self.finish_marquee(None, true, w, cx);
            }
            cx.stop_propagation();
            return;
        }
        if self.rename_panel.is_some() {
            if k == "escape" {
                self.finish_batch(w, cx);
            } else if k == "tab" {
                self.move_batch_focus(event.keystroke.modifiers.shift, w, cx);
                cx.stop_propagation()
            }
            return;
        }
        if self.space.visible && self.dialog.is_none() {
            self.space_key(&k, event, w, cx);
            return;
        }
        if let Some(Modal::FolderTree(tree)) = &self.dialog {
            tree.update(cx, |tree, cx| tree.key(&k, event.is_held, cx));
            cx.stop_propagation();
            return;
        }
        if self.dialog.is_some() {
            if self.input.focus_handle(cx).is_focused(w) {
                // Leave normal text editing and IME composition to AlderInput.
                if k == "tab" && !self.input.read(cx).composing() {
                    Self::dialog_navigation(&k, m.shift, w, cx);
                    cx.stop_propagation();
                }
                return;
            }
            // Focusable buttons activate natively on key-up. The window's
            // default action only applies while no button owns the focus.
            let default = self.focus.is_focused(w);
            match k.as_str() {
                "escape"
                    if matches!(self.dialog, Some(Modal::Locks))
                        && self.lock_panel.confirm.is_some() =>
                {
                    self.lock_panel.confirm = None;
                    cx.notify();
                }
                "escape" if matches!(self.dialog, Some(Modal::Timeline { confirm: true, .. })) => {
                    if let Some(Modal::Timeline { confirm, .. }) = &mut self.dialog {
                        *confirm = false;
                    }
                    cx.notify();
                }
                "escape" => self.dismiss(w, cx),
                "enter" if default && !event.is_held => self.submit(w, cx),
                "space" if default && matches!(self.dialog, Some(Modal::Preview(_))) => self.dismiss(w, cx),
                _ => Self::dialog_navigation(&k, m.shift, w, cx),
            }
            cx.stop_propagation();
            return;
        }
        let p = self.active;
        use Cmd::*;
        let editor = &self.filter_inputs[p];
        if editor.focus_handle(cx).is_focused(w) {
            // Let the native text service and AlderInput own editing shortcuts,
            // including Delete, Ctrl+A, Backspace and IME candidate navigation.
            if editor.read(cx).composing() {
                return;
            }
            if !m.control && !m.shift && !m.alt && matches!(k.as_str(), "down" | "up") {
                self.focus_filter_results(p, k == "up", w, cx);
                cx.stop_propagation();
                return;
            }
            if !m.alt && (k == "tab" || k == "f5" || (m.control && matches!(k.as_str(), "f" | "l" | "w" | "t"))) {
                self.activate(p, w, cx);
            } else {
                return;
            }
        }
        if !m.control && !m.alt && ((m.shift && k == "f10") || k == "contextmenu") {
            if !event.is_held {
                self.keyboard_menu(w, cx);
            }
            cx.stop_propagation();
            return;
        }
        if m.control && m.shift && !m.alt {
            let mode = match k.as_str() {
                "1" | "!" => Some(LayoutMode::ExtraLarge),
                "2" | "@" => Some(LayoutMode::Large),
                "3" | "#" => Some(LayoutMode::Medium),
                "6" | "^" => Some(LayoutMode::Details),
                _ => None,
            };
            if let Some(mode) = mode {
                self.layout(p, mode, w, cx);
                cx.stop_propagation();
                return;
            }
        }
        let command = match (m.control, m.alt, m.shift, k.as_str()) {
            (true, false, true, "f") => {
                if !event.is_held {
                    self.space_open(SpacePage::Find, w, cx);
                }
                return;
            }
            (true, false, false, "z") => Undo,
            (true, false, true, "h") => Timeline,
            (true, false, false, "b") => Collect,
            (true, false, true, "b") => ShowBasket,
            (true, false, false, "a") => SelectAll,
            (true, false, false, "c") => Copy,
            (true, false, false, "x") => Cut,
            (true, false, false, "v") => Paste,
            (true, false, true, "c") => FullPath,
            (true, false, true, "n") => New,
            (true, false, true, "l") => Flat,
            (true, false, false, "l") => Address,
            (true, false, false, "f") => Search,
            (true, false, false, "t") => Tab,
            (true, false, false, "w") => Close,
            (true, false, false, "d") => Pin,
            (true, false, false, "h") => Hidden,
            (true, false, false, "r") => Reload,
            (false, true, _, "left") => Back,
            (false, true, _, "right") => Forward,
            (false, true, _, "up") | (_, false, false, "backspace") => Up,
            (false, true, _, "enter") => Properties,
            (false, true, _, "d") => Address,
            (false, false, false, "enter") => Open,
            (false, false, false, "space") => Preview,
            (false, false, false, "f2") => Rename,
            (false, false, false, "f3") => Search,
            (false, false, false, "f5") => Reload,
            (false, false, false, "f6") => MoveOther,
            (false, false, false, "f7") => New,
            (false, false, false, "f8") => ToOther,
            (false, false, false, "f9") => Split,
            (false, false, false, "delete") => Delete,
            (true, false, _, "tab") => {
                let pane = &self.panels[p];
                let n = pane.tabs.len();
                let i = (pane.at + if m.shift { n - 1 } else { 1 }) % n;
                self.switch(p, i, cx);
                return;
            }
            (false, false, _, "tab") => {
                if !self.single {
                    self.activate(1 - p, w, cx)
                }
                return;
            }
            (false, false, _, "escape") => {
                if self.tab().entries.filtering() {
                    self.clear_quick_filter(p, w, cx);
                } else if self.tab().flat && self.tab().selected.is_empty() {
                    self.act(Flat, w, cx)
                } else {
                    self.tab_mut().clear();
                    cx.notify()
                }
                return;
            }
            (
                false,
                false,
                _,
                "left" | "right" | "up" | "down" | "home" | "end" | "pageup" | "pagedown",
            ) => {
                self.move_cursor(&k, m.shift, w, cx);
                return;
            }
            _ => return,
        };
        // Handled keys must not also generate native text (notably Space).
        // Printable keys take the unmatched path above and reach the IME.
        cx.stop_propagation();
        if !event.is_held || matches!(command, Back | Forward | Up) {
            self.act(command, w, cx)
        }
    }

    fn dialog_navigation(k: &str, shift: bool, w: &mut Window, cx: &mut Cx) {
        match k {
            "tab" if shift => w.focus_prev(cx),
            "left" | "up" => w.focus_prev(cx),
            "tab" | "right" | "down" => w.focus_next(cx),
            _ => {}
        }
    }

    fn space_key(&mut self, k: &str, event: &KeyDownEvent, w: &mut Window, cx: &mut Cx) {
        if self.space.confirm.is_some() {
            if k == "escape" {
                self.space.confirm = None;
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if self.space.review.draft.is_some() || self.space.review.preview.is_some() {
            if k == "escape" {
                self.space.review.close();
                cx.notify();
            }
            return;
        }
        if self.space.page == SpacePage::Find && k == "escape" && self.space.find.menu != 0 {
            self.space.find.menu = 0;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.space.page == SpacePage::Find && k == "f5" {
            self.refresh_search(cx);
            cx.stop_propagation();
            return;
        }
        if self.space.query.focus_handle(cx).is_focused(w)
            || self.space.goal.focus_handle(cx).is_focused(w)
        {
            return;
        }
        match k {
            "escape" => match self.space.page {
                SpacePage::Settings => self.space_page(self.space.settings_return, w, cx),
                SpacePage::Types => self.space_page(SpacePage::Home, w, cx),
                SpacePage::Plan => self.space_page(SpacePage::Large, w, cx),
                _ => self.show_files(w, cx),
            },
            "f" if event.keystroke.modifiers.control => self.space_open(SpacePage::Find, w, cx),
            "f5" if self.space.can_request_scan() && self.space.page != SpacePage::Dups => {
                self.space_task(space_app::Task::Scan, cx)
            }
            _ => {}
        }
    }

    fn move_cursor(&mut self, key: &str, shift: bool, w: &Window, cx: &mut Cx) {
        let p = self.active;
        let t = self.tab();
        let n = t.entries.len();
        if n == 0 {
            return;
        }
        let mode = t.mode();
        let width = f32::from(w.viewport_size().width);
        let pane = self.pane_width(width);
        let cols = mode.cols(pane);
        let height = f32::from(t.scroll.0.borrow().base_handle.bounds().size.height);
        let row_h = if mode == LayoutMode::Details {
            if t.has_locations() { 50. } else { 34. }
        } else {
            mode.edge() + 53.
        };
        let page = ((height / row_h).floor() as usize).max(1) * cols;
        let i = match key {
            "home" => 0,
            "end" => n - 1,
            "left" | "right" if mode == LayoutMode::Details => return,
            "left" => t.cursor.unwrap_or(0).saturating_sub(1),
            "right" => t.cursor.map(|i| i + 1).unwrap_or(0).min(n - 1),
            "up" => t.cursor.unwrap_or(0).saturating_sub(cols),
            "down" => t.cursor.map(|i| i + cols).unwrap_or(0).min(n - 1),
            "pageup" => t.cursor.unwrap_or(0).saturating_sub(page),
            _ => (t.cursor.unwrap_or(0) + page).min(n - 1),
        };
        self.select(p, i, false, shift);
        self.tab()
            .scroll
            .scroll_to_item(i / cols, ScrollStrategy::Nearest);
        cx.notify();
    }
}
