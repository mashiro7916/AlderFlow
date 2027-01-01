//! Window composition and shared state for the two file panes.
mod input;
mod preferences;
mod quick_filter;
mod theme;

use preferences::{NewTabFolder, NewTabSort, NewTabView, Preferences, SettingsPage, SettingsState};

use crate::{
    model::{self, Entry, format_bytes},
    shell::{
        self, Job,
        batch::{self, Change, Rule},
        watch::Watcher,
    },
};
use gpui::{prelude::*, *};
use input::{Input, InputEvent};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashSet},
    ffi::OsString,
    fs,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};
use theme::Theme;
mod compare_panel;
mod jobs;
mod scheduler;
mod search_controller;
mod space_app;
use space_app::{Page as SpacePage, SpacePanel};
mod archive_ui;
use archive_ui::Extraction;
mod lock_panel;
use lock_panel::LockPanel;
mod thumbnails;
use thumbnails::{LayoutMode, Media, Thumbnails, media};
mod renamer;
use renamer::BatchPanel;
mod commands;
mod frequent;
mod tags;
mod workspaces;
mod integration_ui;
mod marquee;
mod smart_paste;
pub(crate) use integration_ui::run;
mod view;

type Cx<'a> = Context<'a, Browser>;
type Places = Vec<(String, PathBuf)>;

mod directories;
mod file_worker;
mod session;
mod tabs;

use session::{Session, initial_panes, settings_file};
use tabs::{Pane, Tab};

fn sidebar_width(width: f32) -> f32 {
    match width {
        w if w >= 1440. => 212.,
        w if w >= 1090. => 192.,
        _ => 160.,
    }
}

impl Browser {
    fn pane_width(&self, width: f32) -> f32 {
        (width - self.rail_width(width) - self.dock_width(width)) / if self.single { 1. } else { 2. }
    }
}

fn title(p: &Path) -> String {
    p.file_name()
        .unwrap_or_else(|| p.as_os_str())
        .to_string_lossy()
        .into_owned()
}

struct FileMenu {
    at: Point<Pixels>,
    folder: Option<PathBuf>,
    breadcrumb: bool,
}

#[derive(Clone)]
enum Modal {
    FolderTree(Entity<view::folder_tree::FolderTree>),
    Settings,
    Frequent(Arc<frequent::Ranking>),
    Workspaces,
    Tags(tags::Panel),
    Locks,
    Extract(Extraction),
    ClearHistory,
    Timeline {
        selected: Option<u64>,
        confirm: bool,
    },
    Basket {
        dest: PathBuf,
        drag_excluded: HashSet<PathBuf>,
    },
    Zip(Vec<PathBuf>, PathBuf),
    Address(usize),
    Rename(PathBuf),
    Create(PathBuf),
    Recycle(Vec<PathBuf>),
    Preview(Entry),
}
#[derive(Clone)]
enum Preview {
    Text(String),
    Picture(PathBuf),
    Embedded(Arc<RenderImage>),
    Info(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cmd {
    FolderTree,
    QueryLocks,
    Compress,
    Extract,
    Timeline,
    Undo,
    Collect,
    ToggleFrequent,
    Workspaces,
    BrowseTags,
    EditTags,
    Flat,
    FlatFolder,
    CopyTree,
    ShowBasket,
    Back,
    Forward,
    Up,
    Reload,
    Address,
    Search,
    ClearQuery,
    Tab,
    Close,
    Pin,
    Swap,
    New,
    Rename,
    Copy,
    Cut,
    Paste,
    Delete,
    SelectAll,
    Open,
    Preview,
    Properties,
    FullPath,
    ToOther,
    MoveOther,
    Split,
    Hidden,
    Explorer,
    NewFromSelection,
    Parent,
    OtherHere,
}
// Route single and batch changes through the same serial worker.
pub(crate) enum Work {
    CopyTree { paths: Vec<PathBuf>, root: PathBuf, dest: PathBuf },
    Extract(Extraction),
    ClearHistory,
    Undo(u64),
    Paste(crate::shell::paste_file::Payload, PathBuf),
    Archive(Vec<PathBuf>, PathBuf),
    Shell(Job),
    Batch(Vec<Change>),
}
struct Browser {
    shell: crate::integration::shell_window::Binding,
    route_generation: u64,
    integration: crate::integration::Options,
    integration_notice: String,
    prefs: Preferences,
    settings: SettingsState,
    menu_busy: bool,
    menu_retry: bool,
    space: SpacePanel,
    lock_panel: LockPanel,
    failed_paths: Vec<PathBuf>,
    timeline: Vec<Arc<crate::history::Record>>,
    timeline_ready: bool,
    timeline_notice: Option<String>,
    timeline_scroll: UniformListScrollHandle,
    basket: Vec<PathBuf>,
    basket_scroll: UniformListScrollHandle,
    theme: Theme,
    watcher: Watcher,
    rename_panel: Option<BatchPanel>,
    panels: [Pane; 2],
    thumbs: Thumbnails,
    active: usize,
    single: bool,
    hidden: bool,
    pins: Vec<PathBuf>,
    frequent_files: frequent::SavedFiles,
    tags: tags::Tags,
    workspaces: workspaces::WorkspaceState,
    places: Places,
    drives: Places,
    focus: FocusHandle,
    input: Entity<Input>,
    filter_inputs: [Entity<Input>; 2],
    filter_owners: [u64; 2],
    dialog: Option<Modal>,
    detail: Option<Preview>,
    problem: String,
    menu: Option<FileMenu>,
    crumb_menu: Option<view::breadcrumbs::FolderMenu>,
    status: String,
    failed: bool,
    pending: usize,
    queue: file_worker::WorkQueue,
    keyboard_nav: view::KeyboardNav,
    jobs: jobs::Jobs,
    jobs_open: bool,
    job_generation: u64,
    progress_watch: bool,
    more_open: bool,
    drag_scroll: Option<(usize, Pixels, f32)>,
    file_drag: view::drag_drop::DragSession,
    tree_dock: view::folder_tree::Dock,
    marquee: Option<marquee::Marquee>,
}

impl Browser {
    fn new(panels: [Pane; 2], places: Places, s: Session, win: &mut Window, cx: &mut Cx) -> Self {
        let focus = cx.focus_handle();
        focus.focus(win, cx);
        let input = cx.new(|cx| Input::new(String::new(), String::new(), cx).dialog_field());
        cx.subscribe_in(&input, win, |this, _, event, win, cx| match event {
            InputEvent::Submit => this.submit(win, cx),
            InputEvent::Cancel => this.dismiss(win, cx),
            InputEvent::Changed => {
                if !this.problem.is_empty() {
                    this.problem.clear();
                    cx.notify();
                }
            }
        })
        .detach();
        s.theme.apply(win);
        cx.observe_window_appearance(win, |this, window, cx| {
            this.theme.apply(window);
            cx.notify();
        })
        .detach();
        cx.observe_window_activation(win, |this, w, cx| {
            if !w.is_window_active() && this.crumb_menu.take().is_some() {
                cx.notify();
            }
            if !w.is_window_active() && this.marquee.is_some() {
                this.finish_marquee(None, false, w, cx);
            }
        })
        .detach();
        let (watcher, events) = Watcher::new();
        cx.spawn(async move |this, cx| {
            while let Ok(id) = events.recv().await {
                if this
                    .update(cx, |this, cx| this.directory_changed(id, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let tx = file_worker::start(cx);
        let weak = cx.weak_entity();
        win.on_window_should_close(cx, move |_, cx| {
            weak.update(cx, |this, cx| {
                if this.pending > 0 {
                    this.error(crate::tr!("仍有檔案工作，請在「背景工作」中繼續或取消後再關閉。",
                        "ファイル操作が進行中です。完了を待つか、バックグラウンドタスクからキャンセルしてください。",
                        "Wait for file operations to finish or cancel them in Background tasks before closing."));
                    cx.notify();
                    return false;
                }
                if let Some(task) = &this.space.task {
                    task.cancel();
                }
                if cx.windows().len() <= 1 {
                    let _ = this.snapshot(cx).write();
                }
                true
            })
            .unwrap_or(true)
        });
        cx.observe_self(|this, cx| {
            this.sync_shell_location();
            // The jobs popover owns its own timer. Refresh the compact status
            // only while a file operation is pending outside that popover.
            if this.pending == 0 || this.progress_watch || this.jobs_open { return; }
            this.progress_watch = true;
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(std::time::Duration::from_millis(300)).await;
                    if !this.update(cx, |this, cx| {
                        this.progress_watch = this.pending > 0 && !this.jobs_open;
                        cx.notify();
                        this.progress_watch
                    }).unwrap_or(false) { break; }
                }
            }).detach();
        }).detach();
        let mut this = Self {
            shell: crate::integration::shell_window::Binding::new(integration_ui::window_id(win)),
            route_generation: 0,
            integration: crate::integration::Options::default(),
            integration_notice: String::new(),
            prefs: s.prefs.clone(),
            settings: SettingsState::default(),
            menu_busy: false,
            menu_retry: false,
            space: SpacePanel::new(cx),
            lock_panel: LockPanel::default(),
            failed_paths: Vec::new(),
            timeline: Vec::new(),
            timeline_ready: false,
            timeline_notice: None,
            timeline_scroll: UniformListScrollHandle::new(),
            basket: Vec::new(),
            basket_scroll: UniformListScrollHandle::new(),
            panels,
            theme: s.theme,
            watcher,
            rename_panel: None,
            thumbs: Thumbnails::new(cx),
            active: s.focused.min(1),
            single: s.single,
            hidden: s.hidden,
            pins: s.pinned_paths(),
            frequent_files: s.frequent_files(),
            tags: tags::Tags::load(s.prefs.tags_enabled),
            workspaces: Default::default(),
            places,
            drives: vec![],
            focus,
            input,
            filter_inputs: Self::new_filter_inputs(win, cx),
            filter_owners: [0; 2],
            dialog: None,
            detail: None,
            problem: String::new(),
            menu: None,
            crumb_menu: None,
            status: crate::tr!("就緒", "準備完了", "Ready").into(),
            failed: false,
            pending: 0,
            queue: tx,
            keyboard_nav: Default::default(),
            jobs: jobs::Jobs::default(),
            jobs_open: false,
            job_generation: 0,
            progress_watch: false,
            more_open: false,
            drag_scroll: None,
            file_drag: Default::default(),
            tree_dock: view::folder_tree::Dock::new(win, cx),
            marquee: None,
        };
        if let Some(warning) = s.recovery { this.error(warning); }
        this.restore_tree(s.tree, cx);
        this.bind_space(win, cx);
        this.devices(cx);
        for p in 0..2 {
            this.load(p, cx)
        }
        this
    }
    fn tab(&self) -> &Tab {
        self.panels[self.active].tab()
    }
    fn tab_mut(&mut self) -> &mut Tab {
        self.panels[self.active].tab_mut()
    }
    fn report(&mut self, r: Result<String, String>) {
        self.failed_paths.clear();
        self.failed = r.is_err();
        self.status = r.unwrap_or_else(|e| e);
    }
    fn error(&mut self, text: impl Into<String>) {
        self.report(Err(text.into()))
    }
    fn info(&mut self, text: impl Into<String>) {
        self.report(Ok(text.into()))
    }
}
