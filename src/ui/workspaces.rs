//! Named snapshots are separate from startup preferences. They never save
//! settings, file contents, or pending operations.
use super::*;
use session::{SavedTab, decoded, encoded};

#[derive(Default, Clone, Copy)]
pub(super) enum WorkspacePage {
    #[default]
    List,
    Create,
    Rename(usize),
    Update(usize),
    Delete(usize),
}

#[derive(Default)]
pub(super) struct WorkspaceState {
    book: Book,
    pub(super) previous: Option<SavedLayout>,
    pub(super) page: WorkspacePage,
}

#[derive(Default, Serialize, Deserialize)]
struct Book {
    revision: u64,
    items: Vec<NamedLayout>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct NamedLayout {
    pub(super) name: String,
    pub(super) layout: SavedLayout,
}

#[derive(Serialize, Deserialize)]
pub(super) struct SavedLayout {
    tabs: [Vec<SavedTab>; 2],
    indices: [usize; 2],
    active: usize,
    single: bool,
    tree: view::folder_tree::TreePrefs,
    basket: Vec<Vec<u16>>,
}

impl SavedLayout {
    fn capture(browser: &Browser, cx: &App) -> Self {
        Self {
            tabs: std::array::from_fn(|i| {
                browser.panels[i].tabs.iter().map(SavedTab::capture).collect()
            }),
            indices: std::array::from_fn(|i| browser.panels[i].at),
            active: browser.active,
            single: browser.single,
            tree: browser.tree_dock.snapshot(cx),
            basket: browser.basket.iter().map(|p| encoded(p)).collect(),
        }
    }

    pub(super) fn summary(&self) -> String {
        let mode = if self.single {
            crate::tr!("單欄", "単一ペイン", "Single pane")
        } else {
            crate::tr!("雙欄", "デュアルペイン", "Dual pane")
        };
        let tabs = self.tabs[0].len() + self.tabs[1].len();
        let files = self.basket.len();
        crate::tf!(
            "{mode}  ·  {tabs} 個分頁  ·  暫存籃 {files} 項",
            "{mode}  ·  {tabs} タブ  ·  バスケット {files} 件",
            "{mode}  ·  Tabs {tabs}  ·  Basket {files}"
        )
    }

    pub(super) fn location(&self) -> String {
        let p = self.active.min(1);
        self.tabs[p].get(self.indices[p])
            .map(|t| t.path().display().to_string())
            .unwrap_or_default()
    }

    fn valid(&self) -> bool {
        self.tabs.iter().all(|tabs| !tabs.is_empty() && tabs.iter().all(|tab| tab.path().is_absolute()))
            && self.basket.iter().all(|path| !path.contains(&0) && decoded(path).is_absolute())
    }
}

impl Book {
    // A removable copy must not open paths from an unrelated PC or account.
    fn path() -> Result<PathBuf, String> {
        crate::storage::device_dir().map(|p| p.join("workspaces.json"))
            .ok_or_else(|| crate::tr!("無法取得工作空間目錄", "ワークスペースの保存先が見つかりません。", "Workspace storage unavailable.").into())
    }

    fn read() -> Result<Self, String> {
        let bytes = match fs::read(Self::path()?) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e.to_string()),
        };
        serde_json::from_slice(&bytes).map_err(|e| e.to_string())
    }

    fn save(&mut self) -> Result<(), String> {
        self.revision = self.revision.wrapping_add(1);
        let path = Self::path()?;
        fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&tmp, serde_json::to_vec(self).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        fs::rename(tmp, path).map_err(|e| e.to_string())
    }
}

impl WorkspaceState {
    pub(super) fn items(&self) -> &[NamedLayout] {
        &self.book.items
    }
}

impl Browser {
    pub(super) fn show_workspaces(&mut self, w: &mut Window, cx: &mut Cx) {
        self.crumb_menu = None;
        self.prompt(Modal::Workspaces, w, cx);
        self.workspaces.page = WorkspacePage::List;
        self.workspaces.book = Book::read().unwrap_or_else(|e| {
            self.problem = crate::tf!(
                "無法讀取工作空間。{e}", "ワークスペースを読み込めません。{e}", "Cannot load workspaces. {e}"
            );
            Book::default()
        });
    }

    pub(super) fn workspace_page(&mut self, page: WorkspacePage, w: &mut Window, cx: &mut Cx) {
        use WorkspacePage::*;
        let text = match page {
            Create => Some(String::new()),
            Rename(i) => self.workspaces.items().get(i).map(|entry| entry.name.clone()),
            _ => None,
        };
        self.workspaces.page = page;
        self.problem.clear();
        if let Some(text) = text {
            self.input.update(cx, |field, cx| {
                field.set(text, cx);
                field.select_all_text(cx);
            });
            self.input.focus_handle(cx).focus(w, cx);
        } else {
            self.focus.focus(w, cx);
        }
        cx.notify();
    }

    fn edit_workspace(&mut self, cx: &App) -> Result<(), String> {
        use WorkspacePage::*;
        // Use the current revision before applying an index-based edit. A second
        // window may have renamed or removed an item while this dialog was open.
        let mut book = Book::read()?;
        if book.revision != self.workspaces.book.revision {
            self.workspaces.book = book;
            self.workspaces.page = List;
            return Err(crate::tr!(
                "其他視窗已修改清單，請重新選取。",
                "別のウィンドウで変更されました。もう一度選択してください。",
                "Workspaces changed in another window. Select an item again."
            ).into());
        }
        let page = self.workspaces.page;
        let missing = crate::tr!("找不到工作空間", "ワークスペースが見つかりません。", "Workspace not found.");
        match page {
            List => return Ok(()),
            Create | Rename(_) => {
                let name = self.input.read(cx).value().trim().to_owned();
                if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
                    return Err(crate::tr!(
                        "請輸入 1 至 64 個字的名稱。",
                        "名前は 1～64 文字で入力してください。",
                        "Use a name between 1 and 64 characters."
                    ).into());
                }
                let key = name.to_lowercase();
                if book.items.iter().enumerate().any(|(i, item)| {
                    !matches!(page, Rename(j) if i == j) && item.name.to_lowercase() == key
                }) {
                    return Err(crate::tr!("已有相同名稱的工作空間。", "この名前は使用中です。", "This name is already taken.").into());
                }
                if let Rename(i) = page {
                    book.items.get_mut(i).ok_or(missing)?.name = name;
                } else {
                    book.items.push(NamedLayout { name, layout: SavedLayout::capture(self, cx) });
                }
            }
            Update(i) => {
                book.items.get_mut(i).ok_or(missing)?.layout = SavedLayout::capture(self, cx);
            }
            Delete(i) => {
                if i >= book.items.len() {
                    return Err(missing.into());
                }
                book.items.remove(i);
            }
        }
        book.save()?;
        self.workspaces.book = book;
        Ok(())
    }

    pub(super) fn submit_workspace(&mut self, w: &mut Window, cx: &mut Cx) {
        if matches!(self.workspaces.page, WorkspacePage::List) {
            return;
        }
        match self.edit_workspace(cx) {
            Ok(()) => self.workspace_page(WorkspacePage::List, w, cx),
            Err(e) => {
                self.problem = e;
                if matches!(self.workspaces.page, WorkspacePage::List) {
                    self.focus.focus(w, cx);
                }
                cx.notify();
            }
        }
    }

    pub(super) fn switch_workspace(&mut self, index: Option<usize>, w: &mut Window, cx: &mut Cx) {
        if self.pending != 0 {
            self.problem = crate::tr!(
                "請等檔案操作完成後再切換。",
                "ファイル操作が完了してから切り替えてください。",
                "Wait for file operations to finish before switching."
            ).into();
            cx.notify();
            return;
        }
        let state = &mut self.workspaces;
        let Some(target) = (match index {
            Some(i) => state.book.items.get(i).map(|it| &it.layout),
            None => state.previous.as_ref(),
        }) else { return };
        if !target.valid() {
            self.problem = crate::tr!(
                "工作空間的路徑不完整，已保留目前的分頁。",
                "パスが無効です。現在のタブは変更されません。",
                "Invalid workspace paths. Your current tabs were kept."
            ).into();
            cx.notify();
            return;
        }
        // Saved entries are read afresh whenever the dialog opens. Moving one
        // here does not modify the saved snapshot, even when its paths are offline.
        let layout = match index {
            Some(i) => state.book.items.swap_remove(i).layout,
            None => state.previous.take().unwrap(),
        };
        self.workspaces.previous = Some(SavedLayout::capture(self, cx));
        let mut side = 0;
        self.panels = layout.tabs.map(|saved| {
            let at = layout.indices[side].min(saved.len() - 1);
            side += 1;
            Pane { at, tabs: saved.into_iter().map(SavedTab::restore).collect() }
        });
        self.single = layout.single;
        self.basket = layout.basket.iter().map(|p| decoded(p)).collect();
        self.basket_scroll = UniformListScrollHandle::new();
        self.tree_dock = view::folder_tree::Dock::new(w, cx);
        self.space.visible = false;
        self.route_generation = self.route_generation.wrapping_add(1);
        self.marquee = None;
        self.drag_scroll = None;
        self.file_drag = Default::default();
        self.dismiss(w, cx);
        self.activate(layout.active.min(1), w, cx);
        self.restore_tree(layout.tree, cx);
        self.load(self.active, cx);
        if !self.single {
            self.load(1 - self.active, cx);
        }
        self.info(crate::tr!("已切換工作空間", "ワークスペースを切り替えました", "Workspace switched"));
    }
}
