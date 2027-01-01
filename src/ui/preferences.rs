use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum NewTabFolder {
    Current,
    Home,
    Desktop,
    Downloads,
    Documents,
    Custom(Vec<u16>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum NewTabView {
    Inherit,
    Auto,
    Fixed(LayoutMode),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum NewTabSort {
    Name,
    Recent,
    Largest,
    Type,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Preferences {
    pub(super) language: crate::language::Language,
    pub(super) new_tab: NewTabFolder,
    pub(super) restore_tabs: bool,
    pub(super) tab_view: NewTabView,
    pub(super) tab_sort: NewTabSort,
    pub(super) frequent_limit: u8,
    pub(super) tags_enabled: bool,
    pub(super) thumbnails: bool,
    pub(super) disk_space: bool,
    pub(super) update_channel: crate::update::github::Channel,
    pub(super) newer_versions_only: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            language: crate::language::Language::default(),
            new_tab: NewTabFolder::Current,
            restore_tabs: true,
            tab_view: NewTabView::Inherit,
            tab_sort: NewTabSort::Name,
            frequent_limit: 5,
            tags_enabled: false,
            thumbnails: true,
            disk_space: true,
            update_channel: crate::update::github::Channel::default(),
            newer_versions_only: true,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum SettingsPage {
    #[default]
    Appearance,
    Tabs,
    Browsing,
    Windows,
    Version,
}

#[derive(Default)]
pub(super) struct SettingsState {
    pub(super) page: SettingsPage,
    pub(super) update: view::version::UpdateState,
    pub(super) original: Option<crate::integration::Options>,
    pub(super) notice: String,
    picker_generation: u64,
}

impl Browser {
    pub(super) fn open_settings(&mut self, page: SettingsPage, w: &mut Window, cx: &mut Cx) {
        self.settings.original = None;
        self.settings.notice.clear();
        self.integration_notice.clear();
        self.menu_retry = false;
        self.settings_page(page, cx);
        self.prompt(Modal::Settings, w, cx);
    }

    pub(super) fn settings_page(&mut self, page: SettingsPage, cx: &mut Cx) {
        self.settings.picker_generation += 1;
        if page != SettingsPage::Version {
            self.settings.update.cancel();
        }
        self.settings.page = page;
        // Keep any uncommitted Windows choices while moving between pages.
        if page == SettingsPage::Windows
            && !crate::storage::portable()
            && self.settings.original.is_none()
        {
            self.integration = crate::integration::reg::read();
            self.settings.original = Some(self.integration.clone());
        }
        cx.notify();
    }

    pub(super) fn save_preferences(&mut self, cx: &mut Cx) {
        self.settings.notice = match self.snapshot(cx).write() {
            Ok(()) => String::new(),
            Err(e) => crate::tf!(
                "這次變更只在目前視窗生效，無法儲存設定。{e}",
                "設定を保存できません。変更はこのウィンドウでのみ有効です。{e}",
                "Couldn’t save settings. Changes apply only to this window. {e}"
            ),
        };
        cx.notify();
    }

    pub(super) fn pick_new_tab_folder(&mut self, cx: &mut Cx) {
        self.settings.picker_generation += 1;
        let generation = self.settings.picker_generation;
        let request = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(crate::tr!("選為新分頁的資料夾", "新しいタブのフォルダーに設定", "Use for new tabs").into()),
        });
        cx.spawn(async move |this, cx| {
            let result = request.await;
            let _ = this.update(cx, |this, cx| {
                if !matches!(this.dialog, Some(Modal::Settings))
                    || this.settings.picker_generation != generation
                    || this.settings.page != SettingsPage::Tabs
                {
                    return;
                }
                match result {
                    Ok(Ok(Some(paths))) if !paths.is_empty() => {
                        let path = paths[0].as_os_str().encode_wide().collect();
                        this.prefs.new_tab = NewTabFolder::Custom(path);
                        this.save_preferences(cx);
                    }
                    Ok(Ok(_)) => {}
                    _ => {
                        this.settings.notice = crate::tr!(
                            "無法開啟資料夾選擇視窗，請再試一次。",
                            "フォルダーの選択画面を開けません。もう一度お試しください。",
                            "Couldn’t open the folder picker. Try again."
                        ).into();
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
}
