use super::{Catalog, Control, Duplicates, Output, Settings, Task, run};
use crate::space::IndexStep;
use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

struct Fixture {
    parent: PathBuf,
    path: PathBuf,
}
impl Fixture {
    fn create() -> Self {
        let parent = fs::canonicalize(r"D:\GPT_Report\alderflow\target").unwrap();
        assert!(
            std::env::current_exe()
                .unwrap()
                .canonicalize()
                .unwrap()
                .starts_with(&parent)
        );
        let leaf = format!(
            "index-progress-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let path = parent.join(leaf);
        fs::create_dir(&path).unwrap();
        Self { parent, path }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if let Ok(path) = self.path.canonicalize() {
            if path.parent() == Some(self.parent.as_path())
                && path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("index-progress-test-")
            {
                fs::remove_dir_all(path).expect("release own test folder");
            }
        }
    }
}

fn scan(label: &str, cfg: &Settings, previous: &Catalog, files: u64, bytes: u64) -> Catalog {
    let c = Control::default();
    let Output::Index(index, snaps, true) = run(
        Task::Scan,
        &c,
        cfg,
        previous,
        &Duplicates::default(),
        &[],
        None,
        None,
    )
    .expect("scan and persist") else {
        panic!("no scan")
    };
    let count = files + 1; // the isolated root directory is also an index row
    assert_eq!(index.rows.len() as u64, count);
    assert_eq!(index.grand.files, files);
    assert_eq!(index.grand.logical, bytes);
    assert_eq!(
        snaps.len(),
        1,
        "expected one daily snapshot on the same local date"
    );
    let trace = c.index_trace.lock().unwrap();
    let mut rows = Vec::new();
    for (phase, n, size, step) in trace.iter() {
        assert_eq!((*n, *size), (count, bytes), "{label} reset during {phase}");
        if phase == "儲存空間索引" {
            let Some(IndexStep::Rows(done)) = step else {
                panic!("no row progress")
            };
            rows.push(*done);
        }
    }
    assert!(
        rows.contains(&256) && rows.contains(&512),
        "{label} missing increments: {rows:?}"
    );
    assert!(rows.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(rows.iter().all(|&done| done <= count as usize));
    for name in [
        "彙整容量與搜尋索引",
        "準備儲存空間索引",
        "更新已移除項目的索引",
        "儲存每日容量快照",
        "提交索引變更",
    ] {
        assert!(
            trace.iter().any(|(phase, ..)| phase == name),
            "missing: {name}"
        );
    }
    let status = c.status.lock().unwrap();
    assert_eq!((status.1, status.2), (count, bytes));
    println!(
        "{label}: {count} items, {bytes} bytes; save counters {rows:?}; {} daily snapshot + commit OK",
        snaps.len()
    );
    index
}

#[test]
fn index_scan_progress_retains_totals() {
    let fixture = Fixture::create();
    let root = fixture.path.join("scan");
    fs::create_dir(&root).unwrap();
    for i in 0..600 {
        fs::write(root.join(format!("f{i}.dat")), [7u8; 32]).unwrap();
    }
    let cfg = Settings {
        roots: vec![root.clone()],
        location: Some(fixture.path.clone()),
        ..Settings::default()
    };
    let empty = Catalog::default();
    let _ = scan("fresh", &cfg, &empty, 600, 19_200);
    assert!(cfg.folder().join("journal.json").is_file());
    let unchanged = scan("unchanged from saved DB", &cfg, &empty, 600, 19_200);
    let extra = root.join("追加.dat");
    fs::write(&extra, [9u8; 17]).unwrap();
    let _ = scan("after adding one", &cfg, &unchanged, 601, 19_217);
    let Output::Index(reloaded, snaps, false) = run(
        Task::Load,
        &Control::default(),
        &cfg,
        &empty,
        &Duplicates::default(),
        &[],
        None,
        None,
    )
    .expect("reload") else {
        panic!("no load")
    };
    assert_eq!(reloaded.rows.len(), 602);
    assert_eq!(
        (reloaded.grand.files, reloaded.grand.logical),
        (601, 19_217)
    );
    assert!(
        reloaded
            .rows
            .iter()
            .any(|row| row.path == extra && row.size == 17)
    );
    assert_eq!(snaps.len(), 1);
    println!("reload: 602 rows, 19217 bytes, added file and one saved daily snapshot found");
}

#[test]
fn compare_queue_runs_once_after_scan_or_saved_load() {
    use super::{CompareStart, IndexWork, compare_start, take_queued_compare};
    use crate::media_compare::Delta;
    let fixture = Fixture::create();
    let root = fixture.path.join("queue-files");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("a.txt"), b"queue sample").unwrap();
    fs::write(root.join("b.txt"), b"queue sample").unwrap();
    fs::write(root.join("c.txt"), b"not the same").unwrap();
    let cfg = Settings {
        roots: vec![root],
        location: Some(fixture.path.clone()),
        ..Settings::default()
    };
    let empty = Catalog::default();
    let dups = Duplicates::default();
    assert_eq!(compare_start(None, false, false), CompareStart::Missing);
    assert_eq!(compare_start(None, false, true), CompareStart::LoadFirst);
    assert_eq!(compare_start(None, true, true), CompareStart::Now);
    for (job, task) in [(IndexWork::Scan, Task::Scan), (IndexWork::Load, Task::Load)] {
        assert_eq!(compare_start(Some(job), false, true), CompareStart::Queue);
        // Never use a previously loaded catalog while an update is active.
        assert_eq!(compare_start(Some(job), true, true), CompareStart::Queue);
        let control = Control::default();
        let mut requested = true;
        let output = run(task, &control, &cfg, &empty, &dups, &[], None, None);
        assert!(take_queued_compare(
            &mut requested,
            Some(job),
            &control,
            &output
        ));
        assert!(!take_queued_compare(
            &mut requested,
            Some(job),
            &control,
            &output
        ));
        let Output::Index(data, _, _) = output.unwrap() else {
            panic!("invalid index result");
        };
        let find = Control::default();
        find.begin_compare();
        assert!(matches!(
            run(Task::Find, &find, &cfg, &data, &dups, &[], None, None),
            Ok(Output::Dups)
        ));
        let events = find.events.lock().unwrap();
        let exact: Vec<_> = events
            .iter()
            .filter_map(|d| match d {
                Delta::Exact(g) => Some(g),
                _ => None,
            })
            .collect();
        assert_eq!(exact.len(), 1);
        assert_eq!(exact[0].len(), 2);
        assert!(
            exact[0]
                .iter()
                .all(|&i| data.rows[i].path.ends_with("a.txt")
                    || data.rows[i].path.ends_with("b.txt"))
        );
        println!("{job:?}: one queued comparison, one exact group with a.txt and b.txt");
        let stopped = Control::default();
        stopped.cancel();
        let success = Ok(Output::Index(data, vec![], true));
        requested = true;
        assert!(!take_queued_compare(
            &mut requested,
            Some(job),
            &stopped,
            &success
        ));
        assert!(!requested);
        // A cancelled request must not cancel the index or run on its completion.
        assert!(!take_queued_compare(
            &mut requested,
            Some(job),
            &control,
            &success
        ));
        assert!(control.check().is_ok());
    }
}

#[test]
fn single_duplicate_action_requires_a_real_pair_and_keeps_other_groups() {
    use super::cleanup::forget_duplicate;
    use crate::media_compare::Delta;
    let fixture = Fixture::create();
    let root = fixture.path.join("files");
    let nested = root.join("sub");
    fs::create_dir_all(&nested).unwrap();
    for (name, content) in [
        ("one.txt", "first"),
        ("two.txt", "first"),
        ("three.txt", "second"),
        ("four.txt", "second"),
        ("sub/one.txt", "different"),
        ("unmatched.txt", "not a match"),
    ] {
        fs::write(root.join(name), content).unwrap();
    }
    let mut cfg = Settings {
        roots: vec![root.clone()],
        location: Some(fixture.path.clone()),
        ..Settings::default()
    };
    cfg.compare.names = true;
    let mut d = Duplicates::default();
    let Output::Index(data, _, _) = run(
        Task::Scan,
        &Control::default(),
        &cfg,
        &Catalog::default(),
        &d,
        &[],
        None,
        None,
    )
    .unwrap() else {
        panic!("no index");
    };
    let control = Control::default();
    control.begin_compare();
    run(Task::Find, &control, &cfg, &data, &d, &[], None, None).unwrap();
    for ev in std::mem::take(&mut *control.events.lock().unwrap()) {
        match ev {
            Delta::Exact(g) => d.append(g, &data),
            Delta::Match(p) => d.report.push_match(p),
            _ => {}
        }
    }
    d.report.flush_groups();
    let id = |name: &str| {
        data.rows
            .iter()
            .position(|r| r.path == root.join(name))
            .unwrap()
    };
    let (a, b, peer, unrelated) = (
        id("one.txt"),
        id("two.txt"),
        id("sub/one.txt"),
        id("unmatched.txt"),
    );
    assert_eq!((d.groups.len(), d.report.count()), (2, 1));
    let prepare = |i, other, plan: &[usize], cfg: &Settings, d: &Duplicates| {
        run(
            Task::RecycleOne(i, other),
            &Control::default(),
            cfg,
            &data,
            d,
            plan,
            None,
            None,
        )
    };
    assert!(prepare(a, None, &[b], &cfg, &d).is_err());
    assert!(prepare(a, Some(peer), &[b], &cfg, &d).is_err());
    assert!(prepare(unrelated, Some(a), &[], &cfg, &d).is_err());
    assert!(prepare(peer, None, &[], &cfg, &d).is_err());
    assert!(prepare(peer, Some(a), &[], &cfg, &d).is_ok());
    cfg.protect.push(root.clone());
    assert!(prepare(a, None, &[], &cfg, &d).is_err());
    cfg.protect.clear();
    let Output::Ready(paths, None, _, Some(target)) =
        prepare(a, None, &[a, id("three.txt")], &cfg, &d).unwrap()
    else {
        panic!("no single job")
    };
    assert_eq!(target, a);
    assert_eq!(paths, vec![root.join("one.txt")]);
    // Simulate a successful shell callback without touching the system recycle bin.
    let mut updated = d.clone();
    forget_duplicate(&mut updated, &data, target);
    assert_eq!(updated.groups.len(), 1);
    assert_eq!(updated.mapped.len(), 2);
    assert_eq!(updated.membership.get(&id("three.txt")), Some(&0));
    assert_eq!(updated.report.count(), 0);
    assert!(updated.report.seen.is_empty());
    assert!(prepare(b, None, &[], &cfg, &updated).is_err());
    fs::write(root.join("one.txt"), b"changed after comparison").unwrap();
    assert!(prepare(a, None, &[], &cfg, &d).is_err());
    assert!(prepare(peer, Some(a), &[], &cfg, &d).is_err());
    println!(
        "Single target, paired rows, last copy, protected paths, stale files and result pruning OK"
    );
}

#[test]
fn v011_workspace_switch_preserves_each_scroll_and_last_analysis_section() {
    use super::{Page, UniformListScrollHandle, analysis_section, switch_list};
    let mut saved = std::collections::HashMap::new();
    let mut handle = UniformListScrollHandle::new();
    let first = handle.0.as_ptr();
    switch_list(Page::Find, Page::Dups, &mut handle, &mut saved);
    let second = handle.0.as_ptr();
    assert_ne!(first, second);
    switch_list(Page::Dups, Page::Find, &mut handle, &mut saved);
    assert_eq!(handle.0.as_ptr(), first);
    switch_list(Page::Find, Page::Dups, &mut handle, &mut saved);
    assert_eq!(handle.0.as_ptr(), second);
    assert_eq!(analysis_section(Page::Map, Page::Dups), Page::Map);
    assert_eq!(analysis_section(Page::Tree, Page::Settings), Page::Tree);
    assert_eq!(analysis_section(Page::Tree, Page::Large), Page::Large);
}

#[test]
fn v012_compare_new_folder_without_overwriting_the_saved_index() {
    let fixture = Fixture::create();
    let root = fixture.path.join("selected");
    let old = fixture.path.join("saved");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&old).unwrap();
    fs::write(old.join("other.txt"), b"old").unwrap();
    fs::write(root.join("clip-a.txt"), b"same").unwrap();
    fs::write(root.join("clip-b.txt"), b"same").unwrap();
    let cfg = Settings {
        location: Some(fixture.path.clone()),
        scope: vec![root.clone()],
        roots: vec![old],
        ..Settings::default()
    };
    let d = Duplicates::default();
    let empty = Catalog::default();
    let Output::Index(known, _, _) = run(
        Task::Scan,
        &Control::default(),
        &cfg,
        &empty,
        &d,
        &[],
        None,
        None,
    )
    .unwrap() else {
        panic!("missing base index")
    };
    for (base, n) in [(&empty, 2), (&known, 3)] {
        let control = Control::default();
        assert_eq!(super::missing_scope(&cfg, base), vec![root.clone()]);
        let Output::Index(data, _, false) =
            run(Task::ScopeScan, &control, &cfg, base, &d, &[], None, None).unwrap()
        else {
            panic!("expected a temporary catalog")
        };
        assert_eq!(data.grand.files, n);
        assert!(super::missing_scope(&cfg, &data).is_empty());
        control.begin_compare();
        run(Task::Find, &control, &cfg, &data, &d, &[], None, None).unwrap();
        assert!(
            control
                .events
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, crate::media_compare::Delta::Exact(g) if g.len() == 2))
        );
    }
    let Output::Index(reloaded, _, _) = run(
        Task::Load,
        &Control::default(),
        &cfg,
        &empty,
        &d,
        &[],
        None,
        None,
    )
    .unwrap() else {
        panic!("missing saved catalog")
    };
    assert_eq!(reloaded.grand.files, 1);
    let cancelled = Control::default();
    cancelled.cancel();
    assert!(
        run(
            Task::ScopeScan,
            &cancelled,
            &cfg,
            &empty,
            &d,
            &[],
            None,
            None
        )
        .is_err()
    );
}

#[test]
fn v012_unrelated_completion_must_not_consume_a_waiting_comparison() {
    let mut queued = true;
    let completed = Control::default();
    assert!(!super::take_queued_compare(
        &mut queued,
        None,
        &completed,
        &Ok(Output::Dups)
    ));
    assert!(
        queued,
        "a queued comparison must survive unrelated file or history work"
    );
}

#[test]
fn compare_queue_discards_unusable_index_results() {
    use super::{IndexWork, take_queued_compare};
    for outcome in [
        Err("failure".into()),
        Ok(Output::Index(Catalog::default(), vec![], false)),
        Ok(Output::Cleared),
    ] {
        let mut requested = true;
        assert!(!take_queued_compare(
            &mut requested,
            Some(IndexWork::Scan),
            &Control::default(),
            &outcome
        ));
        assert!(!requested, "failed requests must not leak to the next scan");
    }
}
