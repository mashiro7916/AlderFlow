//! These tests only prepare work. The Windows shell never receives a delete or move.
use super::*;
use std::fs;

struct Sample(PathBuf);

impl Sample {
    fn new() -> Self {
        let root = fs::canonicalize(r"D:\GPT_Report\alderflow\target").unwrap();
        assert!(
            std::env::current_exe()
                .unwrap()
                .canonicalize()
                .unwrap()
                .starts_with(&root)
        );
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = root.join(format!("plan-v012-{}-{nonce}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn catalog(&self) -> (Settings, Catalog) {
        let root = self.0.join("files");
        fs::create_dir(&root).unwrap();
        for (name, contents) in [
            ("general.txt", "selected by hand"),
            ("original.txt", "same"),
            ("copy.txt", "same"),
        ] {
            fs::write(root.join(name), contents).unwrap();
        }
        let mut settings = Settings {
            roots: vec![root],
            location: Some(self.0.clone()),
            ..Settings::default()
        };
        settings.compare.pictures = false;
        settings.compare.videos = false;
        let c = Control::default();
        let rows =
            crate::space::scan::scan(&settings.roots, &[], &[], &c, &self.0.join("journal.json"))
                .unwrap();
        (settings, Catalog::build(rows, &c).unwrap())
    }
}

impl Drop for Sample {
    fn drop(&mut self) {
        let root = fs::canonicalize(r"D:\GPT_Report\alderflow\target").unwrap();
        let path = fs::canonicalize(&self.0).unwrap();
        assert_eq!(path.parent(), Some(root.as_path()));
        assert!(
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("plan-v012-")
        );
        fs::remove_dir_all(path).unwrap();
    }
}

fn id(data: &Catalog, name: &str) -> usize {
    data.rows
        .iter()
        .position(|r| r.path.ends_with(name))
        .unwrap()
}

#[test]
fn v012_plain_plan_checks_identity_protection_and_snapshot_without_duplicate_scan() {
    let sample = Sample::new();
    let (mut cfg, mut data) = sample.catalog();
    let file = id(&data, "general.txt");
    let path = data.rows[file].path.clone();
    let d = Duplicates::default();
    let c = Control::default();
    let check = |cfg: &Settings, data: &Catalog| validate_plan(data, &d, cfg, &[file], &c);
    assert_eq!(check(&cfg, &data).unwrap(), [path.clone()]);
    assert!(validate_plan(&data, &d, &cfg, &[usize::MAX], &c).is_err());
    cfg.protect.push(cfg.roots[0].clone());
    assert!(check(&cfg, &data).is_err());
    cfg.exclude = std::mem::take(&mut cfg.protect);
    assert!(check(&cfg, &data).is_err());
    cfg.exclude.clear();
    data.rows[file].online = true;
    assert!(check(&cfg, &data).is_err());
    data.rows[file].online = false;
    let identity = data.rows[file].identity;
    data.rows[file].identity = Some((0, 0));
    assert!(check(&cfg, &data).is_err());
    data.rows[file].identity = identity;
    fs::write(path, b"the file changed after it was indexed").unwrap();
    assert!(check(&cfg, &data).is_err());
}

#[test]
fn v012_mixed_plan_keeps_a_verified_copy_and_rejects_changed_keeper() {
    use crate::media_compare::{self, Delta};
    let sample = Sample::new();
    let (cfg, data) = sample.catalog();
    let c = Control::default();
    c.begin_compare();
    media_compare::find(&data, &cfg, &sample.0.join("hashes.bin"), &c).unwrap();
    let mut d = Duplicates::default();
    for event in std::mem::take(&mut *c.events.lock().unwrap()) {
        if let Delta::Exact(group) = event {
            d.append(group, &data);
        }
    }
    assert_eq!(d.groups.len(), 1);
    let file = id(&data, "general.txt");
    let copy = id(&data, "copy.txt");
    let keep = id(&data, "original.txt");
    let check = |chosen: &[usize]| validate_plan(&data, &d, &cfg, chosen, &Control::default());
    assert_eq!(
        check(&[file, copy, file]).unwrap(),
        [data.rows[file].path.clone(), data.rows[copy].path.clone()]
    );
    assert!(check(&[file, copy, keep]).is_err());
    fs::write(&data.rows[keep].path, b"edit").unwrap();
    assert!(check(&[file, copy]).is_err());
    assert!(check(&[file]).is_ok());
}

#[test]
fn v012_fraction_tracks_each_phase_while_preserving_cumulative_work() {
    let c = Control::default();
    c.begin_compare();
    assert_eq!(c.fraction(), None);
    c.phase("圖片", 2);
    c.advance(Path::new("A.jpg"));
    assert_eq!(c.fraction(), Some(0.5));
    c.advance(Path::new("B.jpg"));
    assert_eq!(c.fraction(), Some(1.0));
    c.stage("準備影片");
    assert_eq!(c.fraction(), None);
    assert!(c.summary().contains("累計處理 2 項次"));
    c.phase("影片", 4);
    c.advance(Path::new("C.mp4"));
    assert_eq!(c.fraction(), Some(0.25));
    assert!(c.summary().contains("累計處理 3 項次"));
}
