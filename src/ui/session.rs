//! Saved window state and restoration of each pane. Windows paths use UTF-16.
use super::*;
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Session {
    #[serde(skip_serializing_if = "Option::is_none")]
    portable_source: Option<PortableSource>,
    pub(super) theme: Theme,
    pub(super) prefs: Preferences,
    pub(super) tree: view::folder_tree::TreePrefs,
    dirs: [Vec<Vec<u16>>; 2],
    indices: [usize; 2],
    pub(super) focused: usize,
    pins: Vec<Vec<u16>>,
    frequent_files: Vec<Vec<u16>>,
    pub(super) single: bool,
    pub(super) hidden: bool,
    options: [Vec<(usize, bool)>; 2],
    layouts: [Vec<Option<LayoutMode>>; 2],
}
pub(super) fn settings_file() -> Option<PathBuf> {
    crate::storage::data_dir().map(|dir| dir.join("session.json"))
}
pub(super) fn encoded(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().collect()
}
pub(super) fn decoded(v: &[u16]) -> PathBuf {
    PathBuf::from(OsString::from_wide(v))
}
// Workspace tabs retain explicit searches and flat listings. A normal launch
// restores only the folder, sort and display mode, avoiding recursive scans.
fn restored_tab(path: &[u16], layout: Option<LayoutMode>, (sort, desc): (usize, bool)) -> Tab {
    let mut tab = Tab::new(decoded(path));
    tab.layout = layout;
    tab.sort = sort.min(3);
    tab.desc = desc;
    tab
}

#[derive(Serialize, Deserialize)]
pub(super) struct SavedTab {
    path: Vec<u16>,
    sort: usize,
    desc: bool,
    layout: Option<LayoutMode>,
    #[serde(default)]
    flat: bool,
    #[serde(default)]
    query: String,
    #[serde(default)]
    recursive: bool,
}

impl SavedTab {
    pub(super) fn capture(tab: &Tab) -> Self {
        Self {
            path: encoded(&tab.path),
            sort: tab.sort,
            desc: tab.desc,
            layout: tab.layout,
            flat: tab.flat,
            query: tab.query.clone(),
            recursive: tab.searching_subfolders(),
        }
    }

    pub(super) fn path(&self) -> PathBuf {
        decoded(&self.path)
    }

    pub(super) fn restore(self) -> Tab {
        let mut tab = restored_tab(&self.path, self.layout, (self.sort, self.desc));
        tab.flat = self.flat;
        // Previous workspace files saved only the text, including in flat view.
        if self.recursive || !self.query.is_empty() {
            tab.restore_folder_search(self.query);
        }
        tab
    }
}

#[derive(Serialize, Deserialize)]
struct PortableSource {
    scope: String,
    volume: Vec<u16>,
    serial: Option<u32>,
}
impl PortableSource {
    fn current() -> Option<Self> {
        let (scope, volume, serial) = crate::storage::portable_context()?;
        Some(Self { scope, volume: encoded(&volume), serial })
    }
}
impl Session {
    // Only navigation state may follow the drive. Never remap a journal entry.
    fn adapt_portable_paths(&mut self) {
        let Some(now) = PortableSource::current() else { return };
        let before = self.portable_source.as_ref();
        if before.is_some_and(|old| old.scope == now.scope) { return; }
        let previous_volume = before
            .filter(|old| old.serial.is_some() && old.serial == now.serial)
            .map(|old| decoded(&old.volume));
        let root = decoded(&now.volume);
        let rebase = |raw: &[u16]| -> Option<Vec<u16>> {
            let path = decoded(raw);
            let relative = path.strip_prefix(previous_volume.as_ref()?).ok()?;
            if relative.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
                return None;
            }
            Some(encoded(&root.join(relative)))
        };
        self.pins = self.pins.iter().filter_map(|p| rebase(p)).collect();
        self.frequent_files = self.frequent_files.iter().filter_map(|p| rebase(p)).collect();
        if let NewTabFolder::Custom(path) = &self.prefs.new_tab {
            self.prefs.new_tab = rebase(path)
                .map(NewTabFolder::Custom)
                .unwrap_or(NewTabFolder::Current);
        }
        self.tree = Default::default();
        for i in 0..2 {
            let paths = std::mem::take(&mut self.dirs[i]);
            let opts = std::mem::take(&mut self.options[i]);
            let layouts = std::mem::take(&mut self.layouts[i]);
            let active = std::mem::take(&mut self.indices[i]);
            for (j, path) in paths.iter().enumerate() {
                if let Some(path) = rebase(path) {
                    if j == active { self.indices[i] = self.dirs[i].len(); }
                    self.dirs[i].push(path);
                    self.options[i].push(opts.get(j).copied().unwrap_or_default());
                    self.layouts[i].push(layouts.get(j).copied().flatten());
                }
            }
        }
    }

    pub(super) fn pinned_paths(&self) -> Vec<PathBuf> {
        self.pins.iter().map(|path| decoded(path)).collect()
    }

    pub(super) fn frequent_files(&self) -> frequent::SavedFiles {
        frequent::SavedFiles::new(self.frequent_files.iter().map(|path| decoded(path)))
    }

    fn read() -> Self {
        settings_file()
            .and_then(|p| fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    pub(super) fn write(&self) -> Result<(), String> {
        let p = settings_file().ok_or(crate::tr!("無法取得本機設定目錄", "設定フォルダーが見つかりません。", "Cannot find the settings folder."))?;
        fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
        let tmp = p.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&tmp, serde_json::to_vec(self).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        fs::rename(tmp, p).map_err(|e| e.to_string())
    }
}
pub(super) fn initial_panes() -> ([Pane; 2], Places, Session) {
    let locations = model::places();
    let fallback = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\"));
    let home = locations.first().map(|x| x.1.clone()).unwrap_or(fallback);
    let downloads = locations
        .iter()
        .find(|x| x.0.contains("下載"))
        .map(|x| x.1.clone())
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| home.clone());
    let mut session = Session::read();
    session.prefs.language.set_current();
    if !session.prefs.restore_tabs {
        session.dirs = Default::default();
    }
    session.adapt_portable_paths();
    // Preserve folders selected in versions that offered known locations as presets.
    let legacy_folder = match &session.prefs.new_tab {
        NewTabFolder::Home => Some("使用者主目錄"),
        NewTabFolder::Desktop => Some("桌面"),
        NewTabFolder::Downloads => Some("下載"),
        NewTabFolder::Documents => Some("文件"),
        NewTabFolder::Current | NewTabFolder::Custom(_) => None,
    };
    if let Some(label) = legacy_folder {
        session.prefs.new_tab = locations
            .iter()
            .find(|(name, _)| name == label)
            .map(|(_, path)| NewTabFolder::Custom(encoded(path)))
            .unwrap_or(NewTabFolder::Current);
    }
    let panes: [Pane; 2] = std::array::from_fn(|i| {
        let mut tabs: Vec<_> = session.dirs[i]
            .iter()
            .enumerate()
            .map(|(j, v)| {
                restored_tab(
                    v,
                    session.layouts[i].get(j).copied().flatten(),
                    session.options[i].get(j).copied().unwrap_or_default(),
                )
            })
            .collect();
        if tabs.is_empty() {
            tabs.push(Tab::new(if i == 0 {
                home.clone()
            } else {
                downloads.clone()
            }));
        }
        Pane {
            at: session.indices[i].min(tabs.len() - 1),
            tabs,
        }
    });
    (panes, locations, session)
}

impl Browser {
    pub(super) fn snapshot(&self, cx: &App) -> Session {
        let mut session = Session {
            portable_source: PortableSource::current(),
            theme: self.theme,
            prefs: Preferences {
                language: crate::language::Language::current(),
                ..self.prefs.clone()
            },
            tree: self.tree_dock.snapshot(cx),
            focused: self.active,
            single: self.single,
            hidden: self.hidden,
            pins: self.pins.iter().map(|p| encoded(p)).collect(),
            frequent_files: self.frequent_files.paths().iter().map(|p| encoded(p)).collect(),
            ..Session::default()
        };
        if self.prefs.restore_tabs {
            for (i, pane) in self.panels.iter().enumerate() {
                session.indices[i] = pane.at;
                for tab in &pane.tabs {
                    session.dirs[i].push(encoded(&tab.path));
                    session.options[i].push((tab.sort, tab.desc));
                    session.layouts[i].push(tab.layout);
                }
            }
        }
        session
    }
}
