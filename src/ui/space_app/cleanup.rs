//! Selection rules, safe removal checks and reconciliation after file operations.
use super::*;

impl SpacePanel {
    pub(crate) fn can_delete_duplicate(&self, target: usize, other: Option<usize>) -> bool {
        if self.running()
            || self.review.partial
            || !self.compared
            || self.confirm.is_some()
            || !allowed_target(&self.data, &self.cfg, target)
        {
            return false;
        }
        if let Some(peer) = other {
            if peer == target
                || self.plan.contains(&peer)
                || !self.dups.report.seen.contains(&target)
                || !self.dups.report.seen.contains(&peer)
            {
                return false;
            }
        }
        (other.is_some() && !self.dups.membership.contains_key(&target))
            || keeper_for(&self.dups, target, |i| self.plan.contains(&i)).is_some()
    }
    pub fn plan_totals(&mut self) {
        self.planned = self.plan.iter().copied().collect();
        self.estimate = self
            .planned
            .iter()
            .map(|&i| {
                if self.data.rows[i].links > 1 {
                    0
                } else {
                    self.data.totals[i].bytes
                }
            })
            .sum();
        self.planned
            .sort_unstable_by_key(|&i| std::cmp::Reverse(self.data.totals[i].bytes));
    }
    pub fn toggle(&mut self, i: usize) {
        if self.running() || self.scan_queued {
            return;
        }
        if self.awaiting || self.confirm.is_some() {
            return;
        }
        if !self.plan.remove(&i) {
            let r = &self.data.rows[i];
            if !self.cfg.can_plan(r) {
                self.error("這個項目受到保護或不在本機。");
                return;
            }
            if let Some(&g) = self.dups.membership.get(&i) {
                if self.dups.groups[g]
                    .iter()
                    .all(|&j| j == i || self.plan.contains(&j))
                {
                    self.error("每組重複檔案至少需要保留一份。");
                    return;
                }
            }
            self.plan.insert(i);
        }
        self.plan_totals();
    }
    pub fn apply_rule(&mut self) {
        if self.review.partial {
            self.error("目前僅有部分結果，請完成比對後再套用整理規則。");
            return;
        }
        if self.busy() {
            return;
        }
        for group in &self.dups.groups {
            let keep = group.iter().copied().min_by_key(|&i| {
                let r = &self.data.rows[i];
                let preferred = self.cfg.prefer.iter().any(|d| r.path.starts_with(d));
                let discard = self.cfg.discard.iter().any(|d| r.path.starts_with(d));
                let key = match self.rule {
                    1 => r.modified,
                    2 => r.path.as_os_str().len() as u64,
                    _ => u64::MAX - r.modified,
                };
                (!self.cfg.protected(&r.path), !preferred, discard, key)
            });
            for &i in group {
                let r = &self.data.rows[i];
                if Some(i) == keep || !self.cfg.can_plan(r) {
                    self.plan.remove(&i);
                } else {
                    self.plan.insert(i);
                }
            }
        }
        self.plan_totals();
        self.info("已依規則勾選副本，請在整理清單確認。受保護的位置一律保留。")
    }
}

// The row action is independent of the batch plan. A kept copy must not
// already be queued for removal, even when the click came from a similar pair.
fn keeper_for(dups: &Duplicates, target: usize, queued: impl Fn(usize) -> bool) -> Option<usize> {
    let &group = dups.membership.get(&target)?;
    dups.groups
        .get(group)?
        .iter()
        .copied()
        .find(|&i| i != target && !queued(i))
}

fn allowed_target(data: &Catalog, cfg: &Settings, target: usize) -> bool {
    data.rows.get(target).is_some_and(|row| {
        !row.dir
            && !row.online
            && row.links <= 1
            && !cfg.protected(&row.path)
            && !crate::space::duplicates::excluded(&row.path)
            && !cfg
                .protect
                .iter()
                .chain(&cfg.exclude)
                .any(|p| crate::space::duplicates::in_root(&row.path, p))
    })
}

pub(super) fn prepare_recycle(
    target: usize,
    other: Option<usize>,
    data: &Catalog,
    dups: &Duplicates,
    cfg: &Settings,
    planned: &[usize],
    c: &Control,
) -> Result<PathBuf, String> {
    c.check()?;
    if !allowed_target(data, cfg, target) {
        return Err("檔案受保護、非本機檔案或索引已失效。".into());
    }
    let row = &data.rows[target];
    if let Some(peer) = other {
        let matched = (1..=4).any(|tab| {
            dups.report.grouped[tab]
                .links(target)
                .iter()
                .any(|&k| dups.report.tabs[tab][k].other(target) == peer)
        });
        if peer == target || !matched || planned.contains(&peer) {
            return Err("配對已失效，或另一個檔案已在整理清單中。".into());
        }
        let reference = data.rows.get(peer).ok_or("找不到配對檔案，請重新比對。")?;
        c.stage("檢查要刪除的檔案及配對檔案");
        crate::space::duplicates::with_source_key(row, |_, a| {
            crate::space::duplicates::with_source_key(reference, |_, b| {
                if a[..2] == b[..2] {
                    return Err("兩個路徑指向同一檔案，已停止刪除。".into());
                }
                c.check()
            })
        })?;
    }
    if other.is_none() || dups.membership.contains_key(&target) {
        let keep = keeper_for(dups, target, |i| planned.contains(&i))
            .ok_or("每組重複檔案至少要保留一份。請檢查整理清單或重新比對。")?;
        // Reuse the exact-match evidence and byte check for this pair only.
        crate::space::duplicates::confirm(
            &data.rows,
            &[vec![target, keep]],
            &std::collections::HashSet::from([row.path.clone()]),
            c,
        )?;
    }
    c.check()?;
    Ok(row.path.clone())
}

pub(super) fn forget_duplicate(dups: &mut Duplicates, data: &Catalog, target: usize) {
    dups.remove_many(data, &BTreeSet::from([target]));
}

impl Duplicates {
    fn remove_many(&mut self, data: &Catalog, targets: &BTreeSet<usize>) {
        if targets.iter().any(|i| self.membership.contains_key(i)) {
            self.mapped.clear();
            self.membership.clear();
            self.potential = 0;
            for mut group in std::mem::take(&mut self.groups) {
                group.retain(|i| !targets.contains(i));
                if group.len() < 2 {
                    continue;
                }
                if self.report.cross {
                    let root = |i: usize| {
                        self.report
                            .roots
                            .iter()
                            .enumerate()
                            .filter(|(_, dir)| {
                                crate::space::duplicates::in_root(&data.rows[i].path, dir)
                            })
                            .max_by_key(|(_, dir)| dir.components().count())
                            .map(|(id, _)| id)
                    };
                    let first = root(group[0]);
                    if group.iter().all(|&i| root(i) == first) {
                        continue;
                    }
                }
                self.append(group, data);
            }
        }
        self.report.remove_files(targets);
    }
}

impl Browser {
    pub(crate) fn ask_delete_duplicate(
        &mut self,
        target: usize,
        other: Option<usize>,
        cx: &mut Cx,
    ) {
        if self.pending != 0 || !self.space.can_delete_duplicate(target, other) {
            self.space
                .error("目前無法刪除此檔案，請確認比對已完成、檔案未受保護且有可保留的副本。");
        } else {
            self.space.confirm = Some(Task::RecycleOne(target, other));
        }
        cx.notify();
    }

    pub(crate) fn space_completed(&mut self, cx: &mut Cx) {
        if !self.space.awaiting {
            return;
        }
        self.space.awaiting = false;
        let single = self.space.recycling_one.take();
        if self.failed {
            self.space.error(self.status.clone());
        } else if let Some(target) = single {
            let s = &mut self.space;
            let formerly_exact: Vec<_> = s
                .plan
                .iter()
                .copied()
                .filter(|i| s.dups.membership.contains_key(i))
                .collect();
            forget_duplicate(Arc::make_mut(&mut s.dups), &s.data, target);
            for i in formerly_exact {
                if !s.dups.membership.contains_key(&i) {
                    s.plan.remove(&i);
                }
            }
            s.plan.remove(&target);
            s.plan_totals();
            if s.find.plan_base {
                s.matches.retain(|&i| i != target);
            }
            s.info(format!(
                "已將「{}」移至資源回收筒。重複清單已更新，容量統計會在更新索引後重算。",
                title(&s.data.rows[target].path)
            ));
        } else {
            let s = &mut self.space;
            let targets = std::mem::take(&mut s.plan);
            let duplicates = Arc::make_mut(&mut s.dups);
            duplicates.remove_many(&s.data, &targets);
            if s.find.plan_base {
                s.matches.retain(|i| !targets.contains(i));
            }
            s.plan_totals();
            s.info(format!("{}　重新掃描後會更新容量統計。", self.status))
        }
        if let Some(before) = self.space.before.take() {
            let task = cx.background_spawn(async move {
                before
                    .iter()
                    .filter_map(|(root, prev)| {
                        space::capacity(root).map(|(free, _)| {
                            let label = if free >= *prev { "增加" } else { "減少" };
                            format!(
                                "{} 可用空間{label} {}",
                                root.display(),
                                format_bytes(free.abs_diff(*prev))
                            )
                        })
                    })
                    .collect::<Vec<_>>()
                    .join("　")
            });
            cx.spawn(async move |this, cx| {
                let message = task.await;
                let _ = this.update(cx, |this, cx| {
                    this.space.free_delta = message;
                    cx.notify()
                });
            })
            .detach()
        }
        self.space_drives(cx);
    }
}
