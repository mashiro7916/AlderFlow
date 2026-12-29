//! Each result tab has its own graph. A component is a display group, not
//! permission to treat two files as identical. Only real edges carry evidence.
use super::{Pair, Report};
use std::collections::{HashMap, HashSet};

impl Pair {
    pub fn other(&self, file: usize) -> usize {
        debug_assert!(self.left == file || self.right == file);
        if file == self.left {
            self.right
        } else {
            self.left
        }
    }

    pub fn anchored(&self, file: usize) -> Option<Self> {
        let mut pair = self.clone();
        if file == self.right {
            std::mem::swap(&mut pair.left, &mut pair.right);
            if let Some(spans) = pair.spans.as_mut() {
                spans.swap(0, 1);
            }
        } else if file != self.left {
            return None;
        }
        Some(pair)
    }
}

#[derive(Clone)]
struct Member {
    group: usize,
    pairs: Vec<usize>,
}

#[derive(Clone, Default)]
pub struct MatchGroups {
    pub groups: Vec<Vec<usize>>,
    pub rows: Vec<(usize, usize)>,
    members: HashMap<usize, Member>,
    edges: HashSet<(usize, usize)>,
    edge_counts: Vec<usize>,
    dirty: bool,
}

impl MatchGroups {
    pub fn links(&self, file: usize) -> &[usize] {
        self.members.get(&file).map_or(&[], |m| m.pairs.as_slice())
    }

    pub fn partial(&self, group: usize) -> bool {
        let n = self.groups[group].len() as u64;
        (self.edge_counts[group] as u64) < n * n.saturating_sub(1) / 2
    }

    // Attach a new edge to its existing component, merging only the smaller
    // component when a late match connects two previously separate groups.
    fn add(&mut self, pair: &Pair, index: usize) {
        let (a, b) = (pair.left, pair.right);
        let existing = |id| self.members.get(&id).map(|m| m.group);
        let group = match (existing(a), existing(b)) {
            (None, None) => {
                self.groups.push(Vec::new());
                self.edge_counts.push(0);
                self.groups.len() - 1
            }
            (Some(x), Some(y)) if x != y => {
                let (to, from) = if self.groups[x].len() >= self.groups[y].len() {
                    (x, y)
                } else {
                    (y, x)
                };
                for id in std::mem::take(&mut self.groups[from]) {
                    self.members.get_mut(&id).unwrap().group = to;
                    self.groups[to].push(id);
                }
                self.edge_counts[to] += self.edge_counts[from];
                self.dirty = true;
                to
            }
            (Some(g), _) | (_, Some(g)) => g,
        };
        for id in [a, b] {
            let m = self.members.entry(id).or_insert_with(|| {
                self.dirty = true;
                self.groups[group].push(id);
                Member {
                    group,
                    pairs: Vec::new(),
                }
            });
            m.pairs.push(index);
        }
        // Several matching intervals between the same two movies still
        // constitute one direct relationship, with several reasons to review.
        if self.edges.insert((a.min(b), a.max(b))) {
            self.edge_counts[group] += 1;
        }
    }

    // Flatten once per UI batch. Edges between already grouped members don't
    // invalidate the row layout, even when a video has many matching clips.
    fn flush(&mut self) {
        if !std::mem::take(&mut self.dirty) {
            return;
        }
        self.rows.clear();
        let mut next = 0;
        for old in 0..self.groups.len() {
            if self.groups[old].is_empty() {
                continue;
            }
            if old != next {
                self.groups.swap(old, next);
                self.edge_counts.swap(old, next);
            }
            self.groups[next].sort_unstable();
            for &id in &self.groups[next] {
                if old != next {
                    self.members.get_mut(&id).unwrap().group = next;
                }
                self.rows.push((next, id));
            }
            next += 1;
        }
        self.groups.truncate(next);
        self.edge_counts.truncate(next);
    }
}

impl Report {
    pub fn push_match(&mut self, pair: Pair) {
        if pair.left == pair.right || !(1..=4).contains(&pair.tab) {
            return;
        }
        let tab = pair.tab;
        self.seen.extend([pair.left, pair.right]);
        self.grouped[tab].add(&pair, self.tabs[tab].len());
        self.tabs[tab].push(pair);
    }

    pub fn flush_groups(&mut self) {
        for category in &mut self.grouped {
            category.flush();
        }
    }

    #[cfg(test)]
    pub fn remove_file(&mut self, file: usize) {
        self.remove_files(&std::collections::BTreeSet::from([file]));
    }
    pub fn remove_files(&mut self, files: &std::collections::BTreeSet<usize>) {
        self.issues.retain(|(id, _)| !files.contains(id));
        if !files.iter().any(|id| self.seen.contains(id)) {
            return;
        }
        // A deleted bridge can split a group. Rebuild only the affected tabs
        // from their surviving evidence, without touching any files on disk.
        for tab in 1..=4 {
            if !files
                .iter()
                .any(|id| !self.grouped[tab].links(*id).is_empty())
            {
                continue;
            }
            let pairs = &mut self.tabs[tab];
            pairs.retain(|pair| !files.contains(&pair.left) && !files.contains(&pair.right));
            let groups = &mut self.grouped[tab];
            *groups = MatchGroups::default();
            for (index, pair) in pairs.iter().enumerate() {
                groups.add(pair, index);
            }
            groups.flush();
        }
        self.seen
            .retain(|id| self.grouped.iter().any(|g| g.members.contains_key(id)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media_compare::{Span, duplicate_csv};
    use crate::space::{Catalog, Duplicates, Row};

    fn hit(tab: usize, left: usize, right: usize) -> Pair {
        Pair {
            tab,
            left,
            right,
            score: Some(94.5),
            reason: "相符的畫面".into(),
            spans: None,
        }
    }

    #[test]
    fn three_files_are_one_group_in_every_tab_and_each_csv_path_appears_once() {
        for tab in 1..=4 {
            let mut d = Duplicates::default();
            for (a, b) in [(0, 1), (1, 2), (0, 2)] {
                d.report.push_match(hit(tab, a, b));
                d.report.flush_groups();
            }
            assert_eq!(d.report.count(), 1);
            let g = &d.report.grouped[tab];
            assert_eq!(g.groups, [vec![0, 1, 2]]);
            assert_eq!(g.rows, [(0, 0), (0, 1), (0, 2)]);
            assert!(!g.partial(0));
            assert_eq!(g.links(1).len(), 2);
            let mut data = Catalog::default();
            data.rows = ["A.mp4", "B.mp4", "C.mp4"]
                .into_iter()
                .map(|name| Row {
                    path: name.into(),
                    dir: false,
                    size: 123,
                    allocated: 123,
                    modified: 0,
                    identity: None,
                    links: 1,
                    online: false,
                })
                .collect();
            let mut csv = Vec::new();
            duplicate_csv::write_results(&mut csv, &data, &d).unwrap();
            let csv = String::from_utf8(csv).unwrap();
            assert_eq!(csv.lines().count(), 4);
            for name in ["A.mp4", "B.mp4", "C.mp4"] {
                assert_eq!(csv.matches(name).count(), 1);
            }
            d.report.remove_file(1);
            assert_eq!(d.report.grouped[tab].groups, [vec![0, 2]]);
            assert_eq!(d.report.grouped[tab].links(2), [0]);
            d.report.remove_file(0);
            assert_eq!(d.report.count(), 0);
            assert!(d.report.seen.is_empty());
        }
    }

    #[test]
    fn chained_matches_do_not_invent_an_edge_and_keep_individual_spans() {
        let mut r = Report::default();
        r.push_match(hit(3, 0, 1));
        r.push_match(hit(3, 1, 2));
        let mut segment = hit(3, 1, 0);
        segment.spans = Some([
            Span {
                from: 30.,
                to: 45.,
                duration: 60.,
            },
            Span {
                from: 5.,
                to: 20.,
                duration: 90.,
            },
        ]);
        r.push_match(segment);
        r.flush_groups();
        let g = &r.grouped[3];
        assert!(g.partial(0));
        assert_eq!(g.groups, [vec![0, 1, 2]]);
        assert_eq!(g.links(0).len(), 2);
        assert!(g.links(0).iter().all(|&i| r.tabs[3][i].other(0) == 1));
        let p = r.tabs[3][2].anchored(0).unwrap();
        assert_eq!((p.left, p.right), (0, 1));
        let spans = p.spans.unwrap();
        assert_eq!((spans[0].from, spans[1].from), (5., 30.));
        r.remove_file(1);
        assert!(r.grouped[3].rows.is_empty());
    }

    #[test]
    fn live_merge_and_delete_bridge_only_affect_their_own_category() {
        let mut r = Report::default();
        for (x, y) in [(0, 1), (2, 3), (4, 5), (3, 6)] {
            r.push_match(hit(2, x, y));
        }
        r.push_match(hit(4, 1, 4));
        r.flush_groups();
        assert_eq!(r.count(), 4);
        r.push_match(hit(2, 1, 2));
        r.flush_groups();
        assert_eq!(r.count(), 3);
        assert_eq!(r.grouped[2].groups, [vec![0, 1, 2, 3, 6], vec![4, 5]]);
        assert!(r.grouped[2].partial(0));
        r.push_match(hit(2, 5, 7));
        r.flush_groups();
        assert_eq!(r.grouped[2].groups[1], vec![4, 5, 7]);
        r.remove_file(2);
        assert_eq!(r.count(), 4);
        assert!(r.grouped[2].groups.contains(&vec![0, 1]));
        assert!(r.grouped[2].groups.contains(&vec![3, 6]));
        assert_eq!(r.grouped[4].groups, [vec![1, 4]]);
    }
}
