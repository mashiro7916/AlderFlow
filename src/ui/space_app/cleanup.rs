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
            if self.data.is_stale(i) {
                self.error(space::stale_label());
                return;
            }
            if !self.cfg.can_plan(r) {
                self.error(crate::tr!(
                    "這個項目受到保護或不在本機。",
                    "この項目は保護されているか、この PC にありません。",
                    "This item is protected or isn’t stored locally."
                ));
                return;
            }
            if let Some(&g) = self.dups.membership.get(&i) {
                if self.dups.groups[g]
                    .iter()
                    .all(|&j| j == i || self.plan.contains(&j))
                {
                    self.error(crate::tr!(
                        "每組重複檔案至少需要保留一份。",
                        "重複グループごとに 1 つ以上のファイルを残してください。",
                        "Keep at least one copy in each duplicate group."
                    ));
                    return;
                }
            }
            self.plan.insert(i);
        }
        self.plan_totals();
    }
    pub fn apply_rule(&mut self) {
        if self.review.partial {
            self.error(crate::tr!(
                "目前僅有部分結果，請完成比對後再套用整理規則。",
                "結果はまだ一部のみです。比較を完了してから整理ルールを適用してください。",
                "Results are incomplete. Finish comparing before applying cleanup rules."
            ));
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
                if Some(i) == keep || self.data.is_stale(i) || !self.cfg.can_plan(r) {
                    self.plan.remove(&i);
                } else {
                    self.plan.insert(i);
                }
            }
        }
        self.plan_totals();
        self.info(crate::tr!(
            "已依規則勾選副本，請在整理清單確認。受保護的位置一律保留。",
            "ルールに従ってコピーを選択しました。整理リストで確認してください。保護された場所は常に保持されます。",
            "Copies selected by rule. Review the cleanup list. Protected locations are always kept."
        ))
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
    !data.is_stale(target) && data.rows.get(target).is_some_and(|row| {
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
        return Err(crate::tr!(
            "檔案受保護、非本機檔案或索引已失效。",
            "ファイルが保護されているか、この PC にないか、インデックスが古くなっています。",
            "The file is protected, stored remotely or missing from the current index."
        ).into());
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
            return Err(crate::tr!(
                "配對已失效，或另一個檔案已在整理清單中。",
                "組み合わせが無効か、もう一方のファイルがすでに整理リストにあります。",
                "The match is invalid or the other file is already in the cleanup list."
            ).into());
        }
        let reference = data.rows.get(peer).ok_or(crate::tr!(
            "找不到配對檔案，請重新比對。",
            "比較対象のファイルが見つかりません。もう一度比較してください。",
            "The matching file is missing. Run the comparison again."
        ))?;
        c.stage(crate::tr!("檢查要刪除的檔案及配對檔案", "削除するファイルと比較対象を確認中", "Checking the file to delete and its match"));
        crate::space::duplicates::with_source_key(row, |_, a| {
            crate::space::duplicates::with_source_key(reference, |_, b| {
                if a[..2] == b[..2] {
                    return Err(crate::tr!(
                        "兩個路徑指向同一檔案，已停止刪除。",
                        "2 つのパスが同じファイルを指すため、削除を中止しました。",
                        "Both paths point to the same file. Deletion stopped."
                    ).into());
                }
                c.check()
            })
        })?;
    }
    if other.is_none() || dups.membership.contains_key(&target) {
        let keep = keeper_for(dups, target, |i| planned.contains(&i))
            .ok_or(crate::tr!(
                "每組重複檔案至少要保留一份。請檢查整理清單或重新比對。",
                "重複グループごとに 1 つ以上のファイルを残してください。整理リストを確認するか、もう一度比較してください。",
                "Keep at least one copy per duplicate group. Check the cleanup list or compare again."
            ))?;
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
                .error(crate::tr!(
                    "目前無法刪除此檔案，請確認比對已完成、檔案未受保護且有可保留的副本。",
                    "このファイルは削除できません。比較が完了し、ファイルが保護されておらず、残せるコピーがあることを確認してください。",
                    "Can’t delete this file. Make sure the comparison is complete, the file is unprotected and another copy can be kept."
                ));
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
                let find = &s.find;
                s.matches.retain(|&i| find.plan_id(i) != Some(target));
            }
            s.info(crate::tf!(
                "已將「{}」移至資源回收筒。重複清單已更新，容量統計會在更新索引後重算。",
                "「{}」をごみ箱に移動し、重複リストを更新しました。容量はインデックスの更新後に再計算されます。",
                "Moved “{}” to the Recycle Bin and updated the duplicate list. Usage will be recalculated after the index refreshes.",
                title(&s.data.rows[target].path)
            ));
        } else {
            let s = &mut self.space;
            let targets = std::mem::take(&mut s.plan);
            let duplicates = Arc::make_mut(&mut s.dups);
            duplicates.remove_many(&s.data, &targets);
            if s.find.plan_base {
                let find = &s.find;
                s.matches.retain(|&i| find.plan_id(i).is_none_or(|p| !targets.contains(&p)));
            }
            s.plan_totals();
            s.info(crate::tf!(
                "{}　重新掃描後會更新容量統計。",
                "{}　再スキャンすると容量の統計が更新されます。",
                "{} Rescan to update usage statistics.", self.status))
        }
        if let Some(before) = self.space.before.take() {
            let task = cx.background_spawn(async move {
                before
                    .iter()
                    .filter_map(|(root, prev)| {
                        space::capacity(root).map(|(free, _)| {
                            let label = if free >= *prev { crate::tr!("增加", "増加", "increased") } else { crate::tr!(
                                "減少",
                                "減少",
                                "decreased"
                            ) };
                            crate::tf!(
                                "{} 可用空間{label} {}",
                                "{} の空き容量が {} {label}しました",
                                "{} free space {label} by {}",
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
