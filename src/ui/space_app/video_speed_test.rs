use super::{Catalog, Control, Duplicates, Output, Settings, Task, run};
use crate::{
    media_compare::{Delta, Rules},
    video_decode::DECODED_FRAMES,
};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::Ordering,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

struct SampleDir(PathBuf);
impl Drop for SampleDir {
    fn drop(&mut self) {
        let path = &self.0;
        if path.parent() == Some(Path::new(r"D:\GPT_Report\alderflow\target"))
            && path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("video-test-")
        {
            fs::remove_dir_all(path).expect("remove isolated video fixture");
        }
    }
}

fn encode(dir: &Path, args: &[&str], input: &[u8]) {
    let exe = std::env::var_os("ALDERFLOW_TEST_FFMPEG").unwrap_or_else(|| "ffmpeg".into());
    let mut child = Command::new(exe)
        .current_dir(dir)
        .args(["-nostdin", "-v", "error", "-n"])
        .args(args)
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("launch local FFmpeg");
    child.stdin.take().unwrap().write_all(input).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "FFmpeg: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
#[ignore = "requires local FFmpeg with libx264 and Windows Media Foundation"]
fn h264_clip_keeps_original_timeline() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = Path::new(r"D:\GPT_Report\alderflow\target")
        .join(format!("video-test-{}-{nonce}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let dir = SampleDir(path);
    let media = dir.0.join("media");
    fs::create_dir(&media).unwrap();

    // Each second has a distinct, repeatable pattern and starts at a clean keyframe.
    let mut rng = 0x12345678u32;
    let raw: Vec<u8> = (0..150 * 64)
        .map(|_| {
            rng ^= rng << 13;
            rng ^= rng >> 17;
            rng ^= rng << 5;
            (rng >> 24) as u8
        })
        .collect();
    encode(
        &media,
        &[
            "-f",
            "rawvideo",
            "-pixel_format",
            "gray",
            "-video_size",
            "8x8",
            "-framerate",
            "1",
            "-i",
            "pipe:0",
            "-vf",
            "scale=128:128:flags=neighbor,fps=30,format=yuv420p",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-g",
            "30",
            "-keyint_min",
            "30",
            "-sc_threshold",
            "0",
            "-bf",
            "0",
            "-threads",
            "1",
            "long.mp4",
        ],
        &raw,
    );
    encode(
        &media,
        &[
            "-ss", "69", "-i", "long.mp4", "-t", "30", "-c", "copy", "clip.mp4",
        ],
        &[],
    );

    let cfg = Settings {
        roots: vec![media],
        location: Some(dir.0.join("catalog")),
        compare: Rules {
            mode: 2,
            gpu: false,
            exact: false,
            pictures: false,
            others: false,
            cache: true,
            step_ms: 1000,
            clip_secs: 10,
            speed: false,
            ..Rules::default()
        },
        ..Settings::default()
    };
    let dups = Duplicates::default();
    let Output::Index(data, _, _) = run(
        Task::Scan,
        &Control::default(),
        &cfg,
        &Catalog::default(),
        &dups,
        &[],
        None,
        None,
    )
    .unwrap() else {
        panic!("missing video index")
    };
    for pass in ["first", "cached"] {
        let c = Control::default();
        c.begin_compare();
        DECODED_FRAMES.store(0, Ordering::Relaxed);
        let start = Instant::now();
        assert!(matches!(
            run(Task::Find, &c, &cfg, &data, &dups, &[], None, None).unwrap(),
            Output::Dups
        ));
        let frames = DECODED_FRAMES.load(Ordering::Relaxed);
        let hits = c.cache_hits.load(Ordering::Relaxed);
        println!(
            "{pass}: {:?}, {frames} frames read, {hits} cache hits",
            start.elapsed()
        );
        let events = c.events.lock().unwrap();
        let mut found = false;
        for event in events.iter() {
            match event {
                Delta::Issue(i, err) => panic!("{}: {err}", data.rows[*i].path.display()),
                Delta::Match(pair) => {
                    assert_eq!(pair.tab, 3, "partial overlap must not become a full match");
                    let [a, b] = pair.spans.unwrap();
                    let (long, clip) = if data.rows[pair.left].path.ends_with("long.mp4") {
                        (a, b)
                    } else {
                        (b, a)
                    };
                    println!("source {} / clip {}", long.text(), clip.text());
                    assert!(
                        (long.duration - 150.).abs() < 0.1 && (clip.duration - 30.).abs() < 0.1
                    );
                    found |= (long.from - 69.).abs() <= 1.
                        && (long.to - 99.).abs() <= 1.
                        && clip.from <= 1.
                        && (clip.to - 30.).abs() <= 1.;
                }
                _ => {}
            }
        }
        assert!(found, "did not recover 69–99 s on original timeline");
        if pass == "first" {
            assert!(
                frames > 0 && frames < 2 * 180 * 30,
                "expected fewer reads than two full passes"
            );
        } else {
            assert!(hits >= 2, "missing persisted fingerprints");
            assert_eq!(frames, 0, "unchanged media should reuse the cache");
        }
    }
}

#[test]
#[ignore = "requires local FFmpeg and Windows Media Foundation"]
fn balanced_video_throughput() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = Path::new(r"D:\GPT_Report\alderflow\target")
        .join(format!("video-test-{}-{nonce}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let dir = SampleDir(path);
    let mut seed = 1234567u32;
    let raw: Vec<u8> = (0..90 * 64)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed >> 24) as u8
        })
        .collect();
    for gop in ["30", "240"] {
        encode(
            &dir.0,
            &[
                "-f",
                "rawvideo",
                "-pixel_format",
                "gray",
                "-video_size",
                "8x8",
                "-framerate",
                "1",
                "-i",
                "pipe:0",
                "-vf",
                "scale=1920:1080:flags=neighbor,fps=30,format=yuv420p",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-g",
                gop,
                "-keyint_min",
                gop,
                "-sc_threshold",
                "0",
                "-bf",
                "0",
                "-threads",
                "3",
                &format!("{gop}.mp4"),
            ],
            &raw,
        );
        let file = dir.0.join(format!("{gop}.mp4"));
        let c = Control::default();
        DECODED_FRAMES.store(0, Ordering::Relaxed);
        let start = Instant::now();
        std::thread::scope(|scope| {
            for engine in crate::video_decode::engines(true, 12, 4) {
                let (file, c, raw) = (&file, &c, &raw);
                scope.spawn(move || {
                    let begin = Instant::now();
                    let (samples, hw, grid) =
                        crate::video_decode::sample_for_compare(file, 1., c, engine, None, None)
                            .unwrap();
                    assert_eq!(grid, 1.);
                    assert_eq!(samples.times, (0..90).map(|t| t as f64).collect::<Vec<_>>());
                    assert_eq!(samples.frames.len(), 90);
                    for (i, pixels) in samples.frames.iter().enumerate() {
                        assert!(
                            pixels[0].abs_diff(raw[i * 64]) < 12,
                            "incorrect frame at {i}"
                        );
                    }
                    println!("engine={engine:?}, hardware={hw}, {:?}", begin.elapsed());
                });
            }
        });
        println!(
            "GOP {gop}, four 90s 1080p30 streams: {:?} / {} decoded frames",
            start.elapsed(),
            DECODED_FRAMES.load(Ordering::Relaxed)
        );
    }
}
