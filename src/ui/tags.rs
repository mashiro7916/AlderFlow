//! File tags are path references in the current profile, never file metadata.
//! A portable copy keeps a separate catalogue for each device.
use super::*;
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    io::{BufWriter, ErrorKind, Write},
    rc::{Rc, Weak},
};

pub(super) const COLORS: [u32; 8] = [
    0xd95044, 0xb68648, 0x239364, 0x3a7dcc, 0x6675cf, 0x9b60c4, 0xcc6e96, 0x7e939e,
];

fn key(path: &Path) -> String {
    if path.to_str().is_none() {
        // Do not merge distinct unpaired UTF-16 surrogates through a lossy conversion.
        return format!("\0{:?}", path.as_os_str().encode_wide().collect::<Vec<_>>());
    }
    crate::shell::frequent::path_key(path)
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Item {
    raw: Vec<u16>,
    pub(super) folder: bool,
}

impl Item {
    fn new(path: &Path, folder: bool) -> Self {
        Self { raw: path.as_os_str().encode_wide().collect(), folder }
    }

    pub(super) fn path(&self) -> PathBuf {
        PathBuf::from(OsString::from_wide(&self.raw))
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Tag {
    pub(super) name: String,
    pub(super) color: u32,
    pub(super) items: Vec<Item>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Library {
    last_id: u64,
    tags: BTreeMap<u64, Tag>,
}

#[derive(Default)]
pub(super) struct Index {
    data: Library,
    by_path: HashMap<String, Vec<u64>>,
}

impl Index {
    pub(super) fn tags(&self) -> &BTreeMap<u64, Tag> {
        &self.data.tags
    }

    fn build(data: Library) -> Self {
        let mut by_path = HashMap::<String, Vec<u64>>::new();
        for (&id, tag) in &data.tags {
            for item in &tag.items {
                by_path.entry(key(&item.path())).or_default().push(id);
            }
        }
        Self { data, by_path }
    }

    fn read() -> Result<Self, String> {
        let file = match fs::File::open(location()?) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e.to_string()),
        };
        let library: Library = serde_json::from_reader(std::io::BufReader::new(file))
            .map_err(|e| e.to_string())?;
        if library.tags.iter().any(|(&id, tag)| {
            id > library.last_id || !COLORS.contains(&tag.color) ||
            tag.items.iter().any(|i| i.raw.contains(&0) || !i.path().is_absolute())
        }) {
            return Err(crate::tr!("標籤資料無效", "タグデータが無効です", "Invalid tag data").into());
        }
        Ok(Self::build(library))
    }

    pub(super) fn counts(&self, panel: &Panel) -> HashMap<u64, usize> {
        let mut counts = HashMap::new();
        for path in panel.selection.keys() {
            for id in self.by_path.get(path).into_iter().flatten() {
                *counts.entry(*id).or_default() += 1;
            }
        }
        counts
    }
}

fn location() -> Result<PathBuf, String> {
    crate::storage::device_dir().map(|dir| dir.join("tags.json"))
        .ok_or_else(|| crate::tr!(
            "無法取得標籤設定目錄", "タグの保存先が見つかりません", "Cannot locate the tags folder"
        ).to_owned())
}

fn save(data: &Library) -> Result<(), String> {
    let path = location()?;
    let dir = path.parent().unwrap();
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    {
        let mut out = BufWriter::new(tmp.as_file_mut());
        serde_json::to_writer(&mut out, data).map_err(|e| e.to_string())?;
        out.flush().map_err(|e| e.to_string())?;
    }
    tmp.persist(path).map_err(|e| e.error.to_string())?;
    Ok(())
}

// Every Browser lives on GPUI's foreground thread. Share the latest immutable
// index between windows and release it when the last enabled window closes.
type Shared = RefCell<Result<Rc<Index>, String>>;
thread_local! {
    static CURRENT: RefCell<Weak<Shared>> = RefCell::new(Weak::new());
}

#[derive(Default)]
pub(super) struct Tags(Option<Rc<Shared>>);

impl Tags {
    pub(super) fn load(enabled: bool) -> Self {
        if !enabled {
            return Self::default();
        }
        CURRENT.with(|slot| {
            let mut slot = slot.borrow_mut();
            let shared = slot.upgrade().unwrap_or_else(|| {
                let shared = Rc::new(RefCell::new(Index::read().map(Rc::new)));
                *slot = Rc::downgrade(&shared);
                shared
            });
            Self(Some(shared))
        })
    }

    pub(super) fn index(&self) -> Option<Rc<Index>> {
        self.0.as_ref()?.borrow().as_ref().ok().cloned()
    }

    pub(super) fn badges(&self, path: &Path) -> Vec<(u32, String)> {
        let Some(index) = self.index() else { return Vec::new() };
        if index.by_path.is_empty() {
            return Vec::new();
        }
        index.by_path.get(&key(path)).into_iter().flatten()
            .filter_map(|id| index.tags().get(id))
            .map(|tag| (tag.color, tag.name.clone())).collect()
    }

    fn update(&self, change: impl FnOnce(&mut Library) -> Result<(), String>) -> Result<(), String> {
        let Some(shared) = &self.0 else { return Ok(()) };
        let mut state = shared.borrow_mut();
        let mut data = state.as_ref().map_err(Clone::clone)?.data.clone();
        change(&mut data)?;
        save(&data)?;
        *state = Ok(Rc::new(Index::build(data)));
        Ok(())
    }

    // Match the closest moved ancestor, using original names for the entire
    // batch. In particular, renaming A to B and B to C must not turn A into C.
    pub(super) fn remap(&mut self, pairs: &[(PathBuf, PathBuf)]) -> Result<(), String> {
        if pairs.is_empty() || self.index().is_none_or(|i| i.by_path.is_empty()) {
            return Ok(());
        }
        let moves: HashMap<_, _> = pairs.iter()
            .filter(|(from, to)| from.is_absolute() && to.is_absolute())
            .map(|(from, to)| (key(from), to.as_path())).collect();
        let mut replacements = HashMap::new();
        let Some(index) = self.index() else { return Ok(()) };
        for item in index.tags().values().flat_map(|tag| &tag.items) {
            let path = item.path();
            for ancestor in path.ancestors() {
                let Some(&to) = moves.get(&key(ancestor)) else { continue };
                let Ok(tail) = path.strip_prefix(ancestor) else { continue };
                let next = if tail.as_os_str().is_empty() { to.to_owned() } else { to.join(tail) };
                replacements.insert(key(&path), next);
                break;
            }
        }
        if replacements.is_empty() {
            return Ok(());
        }
        self.update(|data| {
            for tag in data.tags.values_mut() {
                let mut seen = HashSet::new();
                tag.items.retain_mut(|item| {
                    let old = key(&item.path());
                    if let Some(next) = replacements.get(&old) {
                        *item = Item::new(next, item.folder);
                        seen.insert(key(next))
                    } else {
                        seen.insert(old)
                    }
                });
            }
            Ok(())
        })
    }
}

#[derive(Clone, Copy)]
pub(super) enum Page {
    List,
    Files(u64),
    Edit(Option<u64>, u32),
    Delete(u64),
}

#[derive(Clone)]
pub(super) struct Panel {
    pub(super) page: Page,
    pub(super) selection: Rc<BTreeMap<String, Item>>,
}

fn missing() -> String {
    crate::tr!("此標籤已移除", "このタグは削除されました", "This tag was deleted").into()
}

impl Browser {
    pub(super) fn show_tags(&mut self, paths: Vec<PathBuf>, w: &mut Window, cx: &mut Cx) {
        if !self.prefs.tags_enabled {
            return;
        }
        let tab = self.tab();
        let mut selection = BTreeMap::new();
        if !paths.is_empty() {
            if tab.archive.is_some() {
                return;
            }
            let folders: HashSet<_> = tab.selected.iter().filter_map(|i| tab.entries.get(*i))
                .filter(|entry| entry.dir).map(|e| e.path.as_path()).collect();
            for path in paths.into_iter().filter(|p| p.is_absolute()) {
                selection.insert(key(&path), Item::new(&path, folders.contains(path.as_path())));
            }
            if selection.is_empty() {
                return;
            }
        }
        self.prompt(Modal::Tags(Panel { page: Page::List, selection: Rc::new(selection) }), w, cx);
        if let Some(state) = &self.tags.0 {
            if let Err(error) = &*state.borrow() {
                self.problem = error.clone();
            }
        }
    }

    pub(super) fn tag_page(&mut self, page: Page, w: &mut Window, cx: &mut Cx) {
        let Some(Modal::Tags(panel)) = &mut self.dialog else { return };
        panel.page = page;
        self.problem.clear();
        if let Page::Edit(id, _) = page {
            let name = id.and_then(|id| self.tags.index()?.tags().get(&id).map(|t| t.name.clone()))
                .unwrap_or_default();
            self.input.update(cx, |field, cx| {
                field.set(name, cx);
                field.select_all_text(cx);
            });
            self.input.focus_handle(cx).focus(w, cx);
        } else {
            self.focus.focus(w, cx);
        }
        cx.notify();
    }

    pub(super) fn submit_tag(&mut self, w: &mut Window, cx: &mut Cx) {
        let Some(Modal::Tags(Panel { page: Page::Edit(id, color), selection })) = self.dialog.clone()
            else { return };
        let name = self.input.read(cx).value().trim().to_owned();
        if name.is_empty() || name.chars().count() > 40 || name.chars().any(char::is_control) {
            self.problem = crate::tr!(
                "標籤名稱請輸入 1 到 40 個字元。", "タグ名は 1 ～ 40 文字で入力してください。",
                "Enter a tag name between 1 and 40 characters."
            ).into();
            cx.notify();
            return;
        }
        let lower = name.to_lowercase();
        let result = self.tags.update(|data| {
            if data.tags.iter().any(|(&k, tag)| Some(k) != id && tag.name.to_lowercase() == lower) {
                return Err(crate::tr!("已有同名標籤", "同じ名前のタグがあります", "That tag already exists").into());
            }
            if let Some(id) = id {
                let tag = data.tags.get_mut(&id).ok_or_else(missing)?;
                tag.name = name;
                tag.color = color;
            } else {
                data.last_id = data.last_id.checked_add(1).ok_or_else(|| {
                    crate::tr!("無法建立更多標籤", "タグの上限に達しました", "Tag limit reached").to_owned()
                })?;
                let items = selection.values().cloned().collect();
                data.tags.insert(data.last_id, Tag { name, color, items });
            }
            Ok(())
        });
        match result {
            Ok(()) => self.tag_page(Page::List, w, cx),
            Err(error) => { self.problem = error; cx.notify(); }
        }
    }

    pub(super) fn toggle_tag(&mut self, id: u64, cx: &mut Cx) {
        let Some(Modal::Tags(panel)) = &self.dialog else { return };
        let selected = &panel.selection;
        if selected.is_empty() { return; }
        let result = self.tags.update(|data| {
            let tag = data.tags.get_mut(&id).ok_or_else(missing)?;
            let mut missing: BTreeMap<&str, _> = selected.iter().map(|(k, v)| (k.as_str(), v)).collect();
            for item in &tag.items {
                missing.remove(key(&item.path()).as_str());
            }
            if missing.is_empty() {
                tag.items.retain(|item| !selected.contains_key(&key(&item.path())));
            } else {
                tag.items.extend(missing.into_values().cloned());
            }
            Ok(())
        });
        self.problem = result.err().unwrap_or_default();
        cx.notify();
    }

    pub(super) fn untag_item(&mut self, id: u64, path: &Path, cx: &mut Cx) {
        let target = key(path);
        let result = self.tags.update(|data| {
            let tag = data.tags.get_mut(&id).ok_or_else(missing)?;
            tag.items.retain(|item| key(&item.path()) != target);
            Ok(())
        });
        self.problem = result.err().unwrap_or_default();
        cx.notify();
    }

    pub(super) fn delete_tag(&mut self, id: u64, w: &mut Window, cx: &mut Cx) {
        if !matches!(self.dialog, Some(Modal::Tags(Panel { page: Page::Delete(k), .. })) if k == id) {
            return;
        }
        let result = self.tags.update(|data| {
            data.tags.remove(&id).ok_or_else(missing).map(|_| ())
        });
        match result {
            Ok(()) => self.tag_page(Page::List, w, cx),
            Err(error) => { self.problem = error; cx.notify(); }
        }
    }
}
