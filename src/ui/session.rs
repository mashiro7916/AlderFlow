//! Saved window state and restoration of each pane. Windows paths use UTF-16.
use super::*;
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Session {
    #[serde(skip_serializing_if = "Option::is_none")]
    portable_source: Option<PortableSource>,
    #[serde(skip)]
    pub(super) recovery: Option<String>,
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
        let (mut value, warning) = read_settings::<Self>(settings_file());
        value.recovery = warning;
        value
    }

    pub(super) fn write(&self) -> Result<(), String> {
        let p = settings_file().ok_or(crate::tr!("無法取得本機設定目錄", "設定フォルダーが見つかりません。", "Cannot find the settings folder."))?;
        write_settings(&p, self)
    }
}

// Keep malformed JSON byte-for-byte before allowing a new file to replace
// it. Never silently overwrite either an unreadable file or an older backup.
pub(super) fn read_settings<T: serde::de::DeserializeOwned + Default>(path: Option<PathBuf>) -> (T, Option<String>) {
    let Some(path) = path else { return (T::default(), None) };
    let message = match fs::read(&path) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(value) => return (value, None),
            Err(_) => {
                let backup = path.with_extension("json.bak");
                let saved = preserve(&backup, &bytes).is_ok();
                if saved {
                    crate::tf!("設定損毀，暫用預設值。可修復 {} 後還原。", "設定が破損しています。初期値を使用します。{} を修復して復元できます。", "Settings are damaged. Using defaults. Repair {} to restore them.", backup.display())
                } else {
                    crate::tf!("設定損毀，已保留原檔。請先修復 {}。", "設定が破損しています。元のファイル {} を修復してください。", "Damaged settings preserved. Repair {} before saving.", path.display())
                }
            }
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (T::default(), None),
        Err(e) => crate::tf!("無法讀取設定 {}。{e}", "設定 {} を読み込めません。{e}", "Cannot read settings at {}. {e}", path.display()),
    };
    (T::default(), Some(message))
}

fn preserve(backup: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    if backup.try_exists()? {
        return if fs::read(backup)? == bytes { Ok(()) } else {
            Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, backup.display().to_string()))
        };
    }
    let mut tmp = tempfile::NamedTempFile::new_in(backup.parent().unwrap())?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(backup).map_err(|e| e.error)?;
    Ok(())
}

pub(super) fn write_settings<T: Serialize + serde::de::DeserializeOwned>(path: &Path, data: &T) -> Result<(), String> {
    let dir = path.parent().unwrap();
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    match fs::read(path) {
        Ok(bytes) if serde_json::from_slice::<T>(&bytes).is_err() => {
            preserve(&path.with_extension("json.bak"), &bytes).map_err(|e| crate::tf!(
                "無法備份，原設定未變更。{e}", "バックアップできないため設定は変更されませんでした。{e}",
                "Could not back up settings. The original is unchanged. {e}"
            ))?;
        }
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
        _ => {}
    }
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    serde_json::to_writer(tmp.as_file_mut(), data).map_err(|e| e.to_string())?;
    tmp.as_file().sync_all().map_err(|e| e.to_string())?;
    tmp.persist(path).map_err(|e| e.error.to_string())?;
    Ok(())
}

// The foreground thread owns one profile. Window geometry, open folders,
// selection and the basket are deliberately absent from the shared state.
struct Profile {
    prefs: Preferences,
    theme: Theme,
    hidden: bool,
    pins: Vec<PathBuf>,
    frequent: Vec<PathBuf>,
}

thread_local! {
    static PROFILE: std::cell::RefCell<Option<std::rc::Rc<Profile>>> = const { std::cell::RefCell::new(None) };
}

impl Profile {
    fn apply(&self, session: &mut Session) {
        session.theme = self.theme;
        session.prefs = self.prefs.clone();
        session.hidden = self.hidden;
        session.pins = self.pins.iter().map(|p| encoded(p)).collect();
        session.frequent_files = self.frequent.iter().map(|p| encoded(p)).collect();
    }
}

impl Browser {
    pub(super) fn publish_profile(&mut self, cx: &mut Cx) -> Result<(), String> {
        self.prefs.language = crate::language::Language::current();
        let shared = std::rc::Rc::new(Profile {
            prefs: self.prefs.clone(), theme: self.theme, hidden: self.hidden,
            pins: self.pins.clone(), frequent: self.frequent_files.paths().to_vec(),
        });
        PROFILE.with(|p| p.replace(Some(shared.clone())));
        // Never re-enter a borrowed window in its own input callback.
        cx.spawn(async move |_, app| {
            if !PROFILE.with(|p| p.borrow().as_ref().is_some_and(|s| std::rc::Rc::ptr_eq(s, &shared))) {
                return;
            }
            for h in app.update(|cx| integration_ui::windows_in_order(cx)) {
                let _ = h.update(app, |this, win, cx| {
                    if this.prefs.tags_enabled != shared.prefs.tags_enabled {
                        this.tags = tags::Tags::load(shared.prefs.tags_enabled);
                    }
                    if this.prefs.update_channel != shared.prefs.update_channel
                        || this.prefs.newer_versions_only != shared.prefs.newer_versions_only {
                        this.settings.update.cancel();
                    }
                    this.prefs = shared.prefs.clone();
                    this.theme = shared.theme;
                    this.theme.apply(win);
                    this.pins.clone_from(&shared.pins);
                    this.frequent_files = frequent::SavedFiles::new(shared.frequent.iter().cloned());
                    if this.hidden != shared.hidden {
                        this.hidden = shared.hidden;
                        this.reload_visibility(cx);
                    }
                    cx.notify();
                });
            }
        }).detach();
        // A preference edit must not replace the last saved window layout.
        let mut saved = Session::read();
        saved.adapt_portable_paths();
        saved.portable_source = PortableSource::current();
        shared.apply(&mut saved);
        saved.write()
    }

    pub(super) fn reload_visibility(&mut self, cx: &mut Cx) {
        for pane in &mut self.panels {
            for t in &mut pane.tabs {
                t.cancel.store(true, Ordering::Relaxed);
                t.invalidate_rows();
                t.busy = false;
            }
        }
        self.load(0, cx);
        self.load(1, cx);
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
    session.adapt_portable_paths();
    PROFILE.with(|p| {
        if let Some(shared) = p.borrow().as_ref() { shared.apply(&mut session); }
    });
    session.prefs.language.set_current();
    if !session.prefs.restore_tabs {
        session.dirs = Default::default();
    }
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
        PROFILE.with(|p| {
            if let Some(shared) = p.borrow().as_ref() { shared.apply(&mut session); }
        });
        if session.prefs.restore_tabs {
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
