//! A fixed selection and its live, read-only rename preview. The only operation that
//! mutates files is the explicit Apply command, routed through the file worker.
use super::*;
use std::time::Duration;

pub(super) struct BatchPanel {
    pub(super) fields: [Entity<Input>; 6],
    pub(super) items: Arc<Vec<Entry>>,
    pub(super) numbered: bool,
    pub(super) dated: bool,
    pub(super) changes: Vec<Change>,
    pub(super) errors: usize,
    pub(super) affected: usize,
    pub(super) problem: Option<String>,
    pub(super) waiting: bool,
    pub(super) scroll: UniformListScrollHandle,
    existing: Arc<HashSet<String>>,
    sequence: usize,
    planning: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl BatchPanel {
    pub(super) fn enabled(&self) -> bool {
        !self.waiting && self.problem.is_none() && self.errors == 0 && self.affected > 0
    }
    fn rule(&self, cx: &Cx) -> Result<Rule, String> {
        let text = |i: usize| self.fields[i].read(cx).value();
        let (start, digits) = if self.numbered {
            let start = text(4)
                .trim()
                .parse::<u32>()
                .map_err(|_| crate::tr!(
                    "起始號碼請輸入非負整數",
                    "開始番号には 0 以上の整数を入力してください",
                    "Enter a nonnegative integer for the starting number"
                ))?;
            let digits = text(5)
                .trim()
                .parse::<u32>()
                .map_err(|_| crate::tr!(
                    "位數請輸入 1 到 9 的整數",
                    "桁数には 1～9 の整数を入力してください",
                    "Enter a digit count from 1 to 9"
                ))?;
            if !(1..=9).contains(&digits) {
                return Err(crate::tr!("位數請設定為 1 到 9", "桁数は 1～9 に設定してください", "Set the number of digits to 1–9").into());
            }
            if start
                .checked_add(self.items.len().saturating_sub(1) as u32)
                .is_none()
            {
                return Err(crate::tr!(
                    "流水號超出範圍，請調低起始號碼",
                    "連番が範囲を超えています。開始番号を小さくしてください",
                    "The sequence exceeds the limit. Use a lower starting number."
                ).into());
            }
            (start, digits)
        } else {
            (1, 3)
        };
        let rule = Rule {
            find: text(0),
            replace: text(1),
            prefix: text(2),
            suffix: text(3),
            numbering: self.numbered,
            start,
            digits,
            date: self.dated,
        };
        if rule.find.is_empty() && !rule.replace.is_empty() {
            return Err(crate::tr!("請先輸入要尋找的文字", "検索する文字列を入力してください", "Enter the text to find").into());
        }
        if [&rule.find, &rule.replace, &rule.prefix, &rule.suffix]
            .iter()
            .any(|v| v.encode_utf16().count() > 255)
        {
            return Err(crate::tr!(
                "單一欄位最多 255 個 UTF-16 字元",
                "各欄は UTF-16 で 255 文字までです",
                "Each field allows up to 255 UTF-16 code units"
            ).into());
        }
        Ok(rule)
    }
}

impl Browser {
    pub(super) fn show_batch(&mut self, win: &mut Window, cx: &mut Cx) {
        let tab = self.tab();
        let items: Vec<Entry> = tab
            .selected
            .iter()
            .filter_map(|&i| tab.entries.get(i).cloned())
            .collect();
        if items.len() < 2 {
            return;
        }
        let existing = tab
            .entries
            .all()
            .iter()
            .map(|e| e.path.to_string_lossy().to_lowercase())
            .collect();
        let defaults = [
            ("", crate::tr!("要尋找的文字", "検索する文字列", "Text to find")),
            ("", crate::tr!("留空即可移除", "空欄にすると削除", "Leave blank to remove")),
            ("", crate::tr!("例如 旅行_", "例　旅行_", "e.g. Trip_")),
            ("", crate::tr!("例如 _精選", "例　_厳選", "e.g. _Picks")),
            ("1", "1"),
            ("3", "3"),
        ];
        let fields =
            defaults.map(|(value, hint)| cx.new(|cx| Input::new(value.into(), hint.into(), cx)));
        let subscriptions = fields
            .iter()
            .map(|field| {
                cx.subscribe_in(field, win, |this, _, event, win, cx| match event {
                    InputEvent::Cancel => this.finish_batch(win, cx),
                    InputEvent::Submit => this.move_batch_focus(false, win, cx),
                    InputEvent::Changed => this.replan(cx),
                })
            })
            .collect();
        fields[0].focus_handle(cx).focus(win, cx);
        self.menu = None;
        self.rename_panel = Some(BatchPanel {
            fields,
            items: Arc::new(items),
            numbered: false,
            dated: false,
            changes: Vec::new(),
            errors: 0,
            affected: 0,
            problem: None,
            waiting: false,
            sequence: 0,
            planning: None,
            scroll: UniformListScrollHandle::new(),
            existing: Arc::new(existing),
            _subscriptions: subscriptions,
        });
        self.replan(cx);
    }

    pub(super) fn move_batch_focus(&mut self, back: bool, w: &mut Window, cx: &mut Cx) {
        let Some(panel) = self.rename_panel.as_ref() else {
            return;
        };
        let len = if panel.numbered { 6 } else { 4 };
        let pos = panel
            .fields
            .iter()
            .position(|field| field.focus_handle(cx).is_focused(w));
        let next = pos
            .map(|i| (i + if back { len - 1 } else { 1 }) % len)
            .unwrap_or(0);
        panel.fields[next].focus_handle(cx).focus(w, cx);
        cx.notify();
    }
    pub(super) fn finish_batch(&mut self, w: &mut Window, cx: &mut Cx) {
        self.rename_panel = None;
        self.focus.focus(w, cx);
        cx.notify()
    }
    pub(super) fn replan(&mut self, cx: &mut Cx) {
        let Some(panel) = self.rename_panel.as_mut() else {
            return;
        };
        panel.planning.take();
        panel.sequence = panel.sequence.wrapping_add(1);
        let seq = panel.sequence;
        panel.waiting = false;
        panel.problem = None;
        let rule = match panel.rule(cx) {
            Ok(rule) => rule,
            Err(e) => {
                panel.problem = Some(e);
                panel.changes.clear();
                panel.errors = 0;
                panel.affected = 0;
                cx.notify();
                return;
            }
        };
        panel.waiting = true;
        let items = Arc::clone(&panel.items);
        let identity = Arc::clone(&items);
        let existing = Arc::clone(&panel.existing);
        let delay = cx.background_executor().timer(Duration::from_millis(85));
        panel.planning = Some(cx.spawn(async move |this, cx| {
            delay.await;
            let (changes, errors, affected) = cx
                .background_spawn(async move {
                    let mut changes = batch::plan(&items, &rule);
                    for c in &mut changes {
                        if c.issue.is_some() || !c.changed {
                            continue;
                        }
                        let dest = c
                            .source
                            .with_file_name(&c.name)
                            .to_string_lossy()
                            .to_lowercase();
                        if dest != c.source.to_string_lossy().to_lowercase()
                            && existing.contains(&dest)
                        {
                            c.issue = Some(crate::tr!(
                                "資料夾已有同名項目",
                                "フォルダーに同名の項目があります",
                                "An item with this name already exists in the folder"
                            ).into());
                        }
                    }
                    let errors = changes.iter().filter(|c| c.issue.is_some()).count();
                    let affected = changes
                        .iter()
                        .filter(|c| c.changed && c.issue.is_none())
                        .count();
                    (changes, errors, affected)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(panel) = this.rename_panel.as_mut() else {
                    return;
                };
                if panel.sequence != seq || !Arc::ptr_eq(&panel.items, &identity) {
                    return;
                }
                panel.changes = changes;
                panel.errors = errors;
                panel.affected = affected;
                panel.waiting = false;
                cx.notify();
            });
        }));
        cx.notify();
    }
    pub(super) fn apply_batch(&mut self, w: &mut Window, cx: &mut Cx) {
        let Some(panel) = self.rename_panel.as_mut() else {
            return;
        };
        if !panel.enabled() {
            return;
        }
        let changes = std::mem::take(&mut panel.changes);
        self.finish_batch(w, cx);
        self.start_job(Work::Batch(changes));
        cx.notify()
    }
}
